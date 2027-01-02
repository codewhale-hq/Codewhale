use super::*;
use crate::core::engine::Engine;
use crate::mcp::{McpCallBinding, McpPool, McpToolCallStep, process_mcp_auth_context};
use codewhale_mcp::config::{McpConfig, McpServerConfig};
use codewhale_net::network_policy::{DecisionToml, NetworkPolicy, NetworkPolicyDecider};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Default)]
struct FixtureState {
    extra_metadata: serde_json::Map<String, Value>,
    custom_metadata_trace: Option<Vec<String>>,
    revocation_status: u16,
    revocations: Vec<HashMap<String, String>>,
    userinfo: Option<Value>,
    id_token_claims: HashMap<String, Value>,
    tools_by_token: HashMap<String, Vec<String>>,
    default_tools: Vec<String>,
    calls: Vec<String>,
    resources: Vec<String>,
    registrations: usize,
    token_requests: Vec<HashMap<String, String>>,
}

struct MockServer {
    addr: std::net::SocketAddr,
    state: Arc<StdMutex<FixtureState>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockServer {
    fn issuer(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    async fn spawn(fixture: FixtureState) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(StdMutex::new(fixture));
        let server_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let state = Arc::clone(&server_state);
                tokio::spawn(async move {
                    handle_connection(&mut socket, addr, &state).await;
                });
            }
        });
        Self { addr, state, task }
    }
}

async fn read_request(socket: &mut TcpStream) -> String {
    let mut request = Vec::new();
    let mut buf = [0; 2048];
    let header_end = loop {
        let n = socket.read(&mut buf).await.unwrap();
        assert!(n > 0, "client closed before headers completed");
        request.extend_from_slice(&buf[..n]);
        if let Some(pos) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = String::from_utf8_lossy(&request[..header_end]);
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    let total_len = header_end + content_length;
    while request.len() < total_len {
        let n = socket.read(&mut buf).await.unwrap();
        assert!(n > 0, "client closed before body completed");
        request.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&request).into_owned()
}

async fn write_json(socket: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(response.as_bytes()).await.unwrap();
}

async fn write_empty(socket: &mut TcpStream, status: &str) {
    socket
        .write_all(
            format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
}

async fn write_mcp_sse(socket: &mut TcpStream, id: Value, result: Value) {
    let payload = json!({"jsonrpc": "2.0", "id": id, "result": result});
    let body = format!("event: message\ndata: {payload}\n\n");
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(response.as_bytes()).await.unwrap();
}

fn form_map(body: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(body.as_bytes())
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

fn make_id_token(claims: &Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
    format!("{header}.{payload}.")
}

async fn handle_connection(
    socket: &mut TcpStream,
    addr: std::net::SocketAddr,
    state: &StdMutex<FixtureState>,
) {
    let request = read_request(socket).await;
    let first_line = request.lines().next().unwrap_or("").to_string();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let path_only = path.split('?').next().unwrap_or("").to_string();
    let body = request.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    let issuer = format!("http://{addr}");
    let custom_metadata = {
        let mut fixture = state.lock().unwrap();
        if let Some(trace) = fixture.custom_metadata_trace.as_mut() {
            trace.push(format!("{method} {path_only}"));
            true
        } else {
            false
        }
    };
    if custom_metadata && method == "POST" && path_only == "/mcp" {
        let challenge = format!(
            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer resource_metadata=\"{issuer}/tenant/protected.json\"\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        socket.write_all(challenge.as_bytes()).await.unwrap();
        return;
    }
    if custom_metadata && method == "GET" && path_only == "/tenant/protected.json" {
        let metadata = json!({
            "resource": format!("{issuer}/mcp"),
            "authorization_servers": [issuer],
        });
        write_json(socket, "200 OK", &metadata.to_string()).await;
        return;
    }
    if method == "GET" && path_only == "/.well-known/oauth-authorization-server" {
        let metadata = {
            let state = state.lock().unwrap();
            let mut base = json!({
                "issuer": issuer,
                "authorization_endpoint": format!("http://{addr}/authorize"),
                "token_endpoint": format!("http://{addr}/token"),
                "registration_endpoint": format!("http://{addr}/register"),
                "response_types_supported": ["code"],
                "authorization_response_iss_parameter_supported": true,
            });
            if let Some(object) = base.as_object_mut() {
                for (key, value) in &state.extra_metadata {
                    object.insert(key.clone(), value.clone());
                }
            }
            let rendered = base.to_string().replace("{addr}", &addr.to_string());
            serde_json::from_str::<Value>(&rendered)
                .unwrap()
                .to_string()
        };
        write_json(socket, "200 OK", &metadata).await;
    } else if method == "GET" && path_only.starts_with("/.well-known/") {
        write_empty(socket, "404 Not Found").await;
    } else if method == "POST" && path_only == "/register" {
        state.lock().unwrap().registrations += 1;
        write_json(
            socket,
            "200 OK",
            r#"{"client_id":"fixture-client","redirect_uris":[]}"#,
        )
        .await;
    } else if method == "POST" && path_only == "/token" {
        let form = form_map(&body);
        state.lock().unwrap().token_requests.push(form.clone());
        let code = form.get("code").cloned().unwrap_or_default();
        let mut response = json!({
            "access_token": format!("access-{code}"),
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": format!("refresh-{code}"),
        });
        let id_token = {
            let state = state.lock().unwrap();
            state.id_token_claims.get(&code).map(make_id_token)
        };
        if let Some(id_token) = id_token {
            response["id_token"] = Value::String(id_token);
        }
        write_json(socket, "200 OK", &response.to_string()).await;
    } else if method == "POST" && path_only == "/revoke" {
        let form = form_map(&body);
        let status = {
            let mut state = state.lock().unwrap();
            state.revocations.push(form);
            state.revocation_status
        };
        if status == 0 || status == 200 {
            write_json(socket, "200 OK", "{}").await;
        } else {
            write_json(socket, &format!("{status} Bad Request"), "{}").await;
        }
    } else if method == "GET" && path_only == "/userinfo" {
        let userinfo = state.lock().unwrap().userinfo.clone();
        match userinfo {
            Some(userinfo) => write_json(socket, "200 OK", &userinfo.to_string()).await,
            None => write_empty(socket, "401 Unauthorized").await,
        }
    } else if path_only == "/mcp" {
        if method == "GET" {
            write_empty(socket, "405 Method Not Allowed").await;
            return;
        }
        let token = request.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().strip_prefix("Bearer ").map(str::to_owned))
                .flatten()
        });
        let tools = {
            let state = state.lock().unwrap();
            token.as_deref().and_then(|token| {
                state.tools_by_token.get(token).cloned().or_else(|| {
                    (token.starts_with("access-") && !state.default_tools.is_empty())
                        .then(|| state.default_tools.clone())
                })
            })
        };
        let Some(tools) = tools else {
            write_empty(socket, "401 Unauthorized").await;
            return;
        };
        let frame: Value = serde_json::from_str(&body).unwrap();
        let rpc_method = frame["method"].as_str().unwrap_or("");
        if rpc_method == "notifications/initialized" {
            write_empty(socket, "202 Accepted").await;
            return;
        }
        let id = frame["id"].clone();
        let resources = state.lock().unwrap().resources.clone();
        let result = match rpc_method {
            "initialize" => {
                let mut capabilities = json!({"tools": {}});
                if !resources.is_empty() {
                    capabilities["resources"] = json!({});
                }
                json!({
                    "protocolVersion": "2024-11-05",
                    "serverInfo": {"name": "fixture-oauth", "version": "1.0.0"},
                    "capabilities": capabilities
                })
            }
            "resources/list" => json!({
                "resources": resources
                    .iter()
                    .map(|uri| json!({"uri": uri, "name": uri}))
                    .collect::<Vec<_>>()
            }),
            "tools/list" => json!({
                "tools": tools.iter().map(|name| json!({
                    "name": name,
                    "description": "Fixture tool",
                    "inputSchema": {"type": "object"}
                })).collect::<Vec<_>>()
            }),
            "tools/call" | "resources/read" => {
                state.lock().unwrap().calls.extend(token);
                json!({})
            }
            _ => json!({}),
        };
        write_mcp_sse(socket, id, result).await;
    } else {
        write_empty(socket, "404 Not Found").await;
    }
}

fn allow_policy() -> NetworkPolicyDecider {
    NetworkPolicyDecider::new(
        NetworkPolicy {
            default: DecisionToml::Allow,
            ..NetworkPolicy::default()
        },
        None,
    )
}

fn server_config(url: &str) -> McpServerConfig {
    serde_json::from_value(json!({"url": url})).unwrap()
}

fn seed_tokens(name: &str, url: &str, access: &str, refresh: &str) {
    let tokens: StoredMcpOAuthTokens = serde_json::from_value(json!({
        "server_name": name,
        "url": url,
        "client_id": "fixture-client",
        "binding": {
            "issuer": Url::parse(url).unwrap().origin().ascii_serialization(),
            "resource": Url::parse(url).unwrap().to_string()
        },
        "token_response": {
            "access_token": access,
            "token_type": "Bearer",
            "refresh_token": refresh,
            "expires_in": 3600
        }
    }))
    .unwrap();
    save_oauth_tokens(&tokens).unwrap();
}

fn flow_parts(login: &McpOAuthToolLogin) -> (String, String) {
    let auth_url = Url::parse(login.authorization_url()).unwrap();
    let mut state = None;
    let mut redirect_uri = None;
    for (key, value) in auth_url.query_pairs() {
        let value = value.into_owned();
        if key == "state" {
            state = Some(value);
        } else if key == "redirect_uri" {
            redirect_uri = Some(value);
        }
    }
    (
        state.expect("authorization URL carries state"),
        redirect_uri.expect("authorization URL carries redirect_uri"),
    )
}

fn prompt_params(login: &McpOAuthToolLogin) -> Vec<String> {
    Url::parse(login.authorization_url())
        .unwrap()
        .query_pairs()
        .filter(|(key, _)| key == "prompt")
        .map(|(_, value)| value.into_owned())
        .collect()
}

fn callback_url(redirect_uri: &str, params: &[(&str, &str)]) -> String {
    let mut url = Url::parse(redirect_uri).unwrap();
    {
        let mut pairs = url.query_pairs_mut();
        for (key, value) in params {
            pairs.append_pair(key, value);
        }
    }
    url.to_string()
}

fn env_setup() -> (
    crate::test_support::TestEnvLock,
    tempfile::TempDir,
    crate::test_support::EnvVarGuard,
    crate::test_support::EnvVarGuard,
    crate::test_support::EnvVarGuard,
) {
    let lock = crate::test_support::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let home_guard = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let backend = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let proxy = crate::test_support::EnvVarGuard::set("NO_PROXY", "*");
    (lock, home, home_guard, backend, proxy)
}

fn http() -> reqwest::Client {
    codewhale_release::tls::reqwest_client()
}

#[test]
fn prompt_selection_prefers_provider_values_then_oidc_then_consent() {
    let mut discovery = McpOAuthDiscovery {
        prompt_values_supported: Some(vec!["select_account".to_string()]),
        ..Default::default()
    };
    assert_eq!(
        choose_login_prompt(McpOAuthIntent::SwitchAccount, &discovery),
        "select_account"
    );
    assert_eq!(
        choose_login_prompt(McpOAuthIntent::Reconnect, &discovery),
        "select_account"
    );
    assert_eq!(
        choose_login_prompt(McpOAuthIntent::Login, &discovery),
        "consent"
    );
    discovery.prompt_values_supported = Some(vec!["login".to_string()]);
    assert_eq!(
        choose_login_prompt(McpOAuthIntent::SwitchAccount, &discovery),
        "login"
    );
    discovery.prompt_values_supported = None;
    discovery.oidc = true;
    assert_eq!(
        choose_login_prompt(McpOAuthIntent::SwitchAccount, &discovery),
        "select_account"
    );
    discovery.oidc = false;
    assert_eq!(
        choose_login_prompt(McpOAuthIntent::SwitchAccount, &discovery),
        "consent"
    );
}

#[test]
fn prompt_query_param_is_replaced_not_duplicated() {
    let replaced = set_query_param(
        "https://auth.example/authorize?client_id=one&prompt=consent&state=x",
        "prompt",
        Some("select_account"),
    );
    let parsed = Url::parse(&replaced).unwrap();
    let prompts: Vec<String> = parsed
        .query_pairs()
        .filter(|(key, _)| key == "prompt")
        .map(|(_, value)| value.into_owned())
        .collect();
    assert_eq!(prompts, vec!["select_account".to_string()]);
    assert!(replaced.contains("client_id=one"));
    assert!(replaced.contains("state=x"));
    assert_eq!(
        set_query_param("https://auth.example/authorize", "prompt", None),
        "https://auth.example/authorize"
    );
}

#[test]
fn revocation_endpoint_requires_https_or_loopback_http() {
    assert!(revocation_endpoint_allowed("https://auth.example/revoke"));
    assert!(revocation_endpoint_allowed("http://127.0.0.1:8080/revoke"));
    assert!(revocation_endpoint_allowed("http://localhost:8080/revoke"));
    assert!(revocation_endpoint_allowed("http://[::1]:8080/revoke"));
    assert!(!revocation_endpoint_allowed("http://auth.example/revoke"));
    assert!(!revocation_endpoint_allowed("ftp://auth.example/revoke"));
    assert!(!revocation_endpoint_allowed("not a url"));
    assert!(!revocation_endpoint_allowed(
        "https://user:pass@auth.example/revoke"
    ));
    assert!(!revocation_endpoint_allowed(
        "https://auth.example/revoke#fragment"
    ));
    assert!(userinfo_endpoint_allowed("https://auth.example/userinfo"));
    assert!(!userinfo_endpoint_allowed("http://auth.example/userinfo"));
    assert!(!userinfo_endpoint_allowed(
        "https://user@auth.example/userinfo"
    ));
    assert!(!userinfo_endpoint_allowed(
        "https://auth.example/userinfo#fragment"
    ));
}

#[test]
fn oversized_jwt_claims_payload_is_rejected() {
    let valid = make_id_token(&json!({"email": "alice@example.com"}));
    assert!(decode_jwt_claims(&valid).is_some());
    let payload = URL_SAFE_NO_PAD.encode(vec![b'a'; MAX_OAUTH_JWT_CLAIMS_BYTES + 1]);
    let token = format!("e30.{payload}.sig");
    assert!(decode_jwt_claims(&token).is_none());
    let oversized_json =
        json!({"email": "alice@example.com", "pad": "x".repeat(MAX_OAUTH_JWT_CLAIMS_BYTES)});
    let token = format!(
        "e30.{}.sig",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&oversized_json).unwrap())
    );
    assert!(decode_jwt_claims(&token).is_none());
}

#[tokio::test]
async fn begin_switch_refuses_reviewed_plugin_servers() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mut server = server_config("https://auth.example/mcp");
    server.reviewed_plugin = Some(codewhale_mcp::config::McpProvenance::new(()));
    let error = match begin_oauth_switch_for_server_with_auth_context(
        "plugin",
        &server,
        None,
        McpOAuthIntent::SwitchAccount,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    {
        Ok(_) => panic!("plugin-contributed MCP servers must refuse OAuth switching"),
        Err(error) => error,
    };
    assert!(
        error.to_string().contains("plugin-contributed"),
        "{error:#}"
    );
}

#[test]
fn account_claims_keep_only_display_identity() {
    let account = account_from_claims(&json!({
        "email": "alice@example.com",
        "workspace": {"name": "Acme"},
        "access_token": "never-used"
    }))
    .unwrap();
    assert_eq!(
        account,
        McpOAuthAccount {
            label: "alice@example.com".to_string(),
            workspace: Some("Acme".to_string()),
        }
    );
    let serialized = serde_json::to_string(&account).unwrap();
    assert!(!serialized.contains("never-used"));
    assert!(account_from_claims(&json!({"sub": "opaque"})).is_none());
}

#[tokio::test]
async fn switch_clears_stored_grant_and_starts_fresh_sign_in() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mock = MockServer::spawn(FixtureState::default()).await;
    let url = mock.url();
    seed_tokens("clearing", &url, "old-access", "old-refresh");
    assert!(load_oauth_tokens("clearing", &url).unwrap().is_some());
    let server = server_config(&url);
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "clearing",
        &server,
        None,
        McpOAuthIntent::SwitchAccount,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    .unwrap();
    assert!(begin.previous_grant_cleared);
    assert_eq!(begin.revocation, McpOAuthRevocation::SkippedUnsupported);
    assert_eq!(begin.prompt, "consent");
    assert!(
        load_oauth_tokens("clearing", &url).unwrap().is_none(),
        "the previous grant is cleared before the fresh sign-in"
    );
    drop(begin);
}

#[tokio::test]
async fn cancelled_switch_leaves_the_server_signed_out_without_partial_tokens() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mock = MockServer::spawn(FixtureState::default()).await;
    let url = mock.url();
    seed_tokens("cancelled", &url, "old-access", "old-refresh");
    let server = server_config(&url);
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "cancelled",
        &server,
        None,
        McpOAuthIntent::Reconnect,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    .unwrap();
    assert!(begin.previous_grant_cleared);
    let cancel = CancellationToken::new();
    let cancel_for_task = cancel.clone();
    let login = begin.login;
    let cancelled = tokio::spawn(async move {
        tokio::select! {
            biased;
            () = cancel_for_task.cancelled() => None,
            result = login.finish() => Some(result),
        }
    });
    cancel.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(2), cancelled)
        .await
        .expect("cancelled switch returns promptly")
        .unwrap();
    assert!(
        outcome.is_none() || outcome.unwrap().is_err(),
        "cancelled switch must not complete"
    );
    assert!(
        load_oauth_tokens("cancelled", &url).unwrap().is_none(),
        "a cancelled switch never saves half a grant"
    );
}

#[tokio::test]
async fn stale_callback_for_the_old_state_is_rejected_by_the_new_flow() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mock = MockServer::spawn(FixtureState::default()).await;
    let url = mock.url();
    let server = server_config(&url);
    let first = begin_oauth_login_for_server_tool_with_auth_context(
        "stale",
        &server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    let (old_state, _) = flow_parts(&first);
    drop(first);
    let second = begin_oauth_login_for_server_tool_with_auth_context(
        "stale",
        &server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    let (new_state, redirect_uri) = flow_parts(&second);
    let issuer = mock.issuer();
    let flow = tokio::spawn(second.finish());
    let stale = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "stale-code"),
                ("state", &old_state),
                ("iss", &issuer),
            ],
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(
        load_oauth_tokens("stale", &url).unwrap().is_none(),
        "stale callback must not save tokens"
    );
    let fresh = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "fresh-code"),
                ("state", &new_state),
                ("iss", &issuer),
            ],
        ))
        .send()
        .await
        .unwrap();
    assert!(fresh.status().is_success());
    flow.await.unwrap().expect("fresh callback completes");
    assert!(
        load_oauth_tokens("stale", &url)
            .unwrap()
            .is_some_and(
                |tokens| tokens.token_response.0.access_token().secret() == "access-fresh-code"
            )
    );
}

#[tokio::test]
async fn switch_prompt_selection_and_provider_rejection_falls_back_to_consent() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mut state = FixtureState::default();
    state.extra_metadata.insert(
        "prompt_values_supported".to_string(),
        json!(["select_account"]),
    );
    let mock = MockServer::spawn(state).await;
    let url = mock.url();
    let server = server_config(&url);
    let plain = begin_oauth_login_for_server_tool_with_auth_context(
        "prompt",
        &server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    assert_eq!(plain.prompt(), "consent");
    assert_eq!(prompt_params(&plain), vec!["consent".to_string()]);
    drop(plain);
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "prompt",
        &server,
        None,
        McpOAuthIntent::SwitchAccount,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    .unwrap();
    assert_eq!(begin.prompt, "select_account");
    assert_eq!(
        prompt_params(&begin.login),
        vec!["select_account".to_string()]
    );
    let (state_value, redirect_uri) = flow_parts(&begin.login);
    let issuer = mock.issuer();
    let (url_tx, mut url_rx) = tokio::sync::mpsc::unbounded_channel();
    let login = begin.login;
    let flow = tokio::spawn(async move {
        login
            .finish_with_authorization_notice(move |url, prompt| {
                let _ = url_tx.send((url.to_string(), prompt.to_string()));
            })
            .await
    });
    let rejected = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("error", "invalid_request"),
                ("error_description", "unsupported prompt value"),
                ("state", &state_value),
                ("iss", &issuer),
            ],
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), reqwest::StatusCode::BAD_REQUEST);
    let (retry_url, retry_prompt) = tokio::time::timeout(Duration::from_secs(5), url_rx.recv())
        .await
        .expect("prompt rejection retries")
        .expect("retry URL notice");
    assert_eq!(retry_prompt, "consent");
    let parsed = Url::parse(&retry_url).unwrap();
    let prompts: Vec<String> = parsed
        .query_pairs()
        .filter(|(key, _)| key == "prompt")
        .map(|(_, value)| value.into_owned())
        .collect();
    assert_eq!(prompts, vec!["consent".to_string()]);
    let mut retry_state = None;
    let mut retry_redirect = None;
    for (key, value) in parsed.query_pairs() {
        let value = value.into_owned();
        if key == "state" {
            retry_state = Some(value);
        } else if key == "redirect_uri" {
            retry_redirect = Some(value);
        }
    }
    let accepted = http()
        .get(callback_url(
            &retry_redirect.unwrap(),
            &[
                ("code", "consent-code"),
                ("state", &retry_state.unwrap()),
                ("iss", &issuer),
            ],
        ))
        .send()
        .await
        .unwrap();
    assert!(accepted.status().is_success());
    flow.await
        .unwrap()
        .expect("consent retry completes the login");
    assert!(load_oauth_tokens("prompt", &url).unwrap().is_some());
}

#[tokio::test]
async fn revocation_is_best_effort_for_supported_loopback_and_failed_endpoints() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mut state = FixtureState::default();
    state.extra_metadata.insert(
        "revocation_endpoint".to_string(),
        json!("http://{addr}/revoke"),
    );
    let mock = MockServer::spawn(state).await;
    let url = mock.url();
    let server = server_config(&url);
    seed_tokens("revoke-ok", &url, "old-access", "old-refresh");
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "revoke-ok",
        &server,
        None,
        McpOAuthIntent::Reconnect,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    .unwrap();
    assert_eq!(begin.revocation, McpOAuthRevocation::Revoked);
    assert!(begin.previous_grant_cleared);
    {
        let state = mock.state.lock().unwrap();
        assert_eq!(state.revocations.len(), 1);
        let revocation = &state.revocations[0];
        assert_eq!(
            revocation.get("token").map(String::as_str),
            Some("old-refresh")
        );
        assert_eq!(
            revocation.get("token_type_hint").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            revocation.get("client_id").map(String::as_str),
            Some("fixture-client")
        );
    }
    drop(begin);

    mock.state.lock().unwrap().revocation_status = 500;
    seed_tokens("revoke-fail", &url, "old-access-2", "old-refresh-2");
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "revoke-fail",
        &server,
        None,
        McpOAuthIntent::Reconnect,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    .unwrap();
    assert!(matches!(
        begin.revocation,
        McpOAuthRevocation::Failed(ref message) if message.contains("500")
    ));
    assert!(begin.previous_grant_cleared);
    assert!(load_oauth_tokens("revoke-fail", &url).unwrap().is_none());
    drop(begin);

    let mut state = FixtureState::default();
    state.extra_metadata.insert(
        "revocation_endpoint".to_string(),
        json!("http://auth.example/revoke"),
    );
    let public_http = MockServer::spawn(state).await;
    let url = public_http.url();
    let server = server_config(&url);
    seed_tokens("revoke-http", &url, "old-access-3", "old-refresh-3");
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "revoke-http",
        &server,
        None,
        McpOAuthIntent::Reconnect,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    .unwrap();
    assert_eq!(
        begin.revocation,
        McpOAuthRevocation::SkippedEndpointNotAllowed
    );
    assert!(begin.previous_grant_cleared);
    drop(begin);
}

#[tokio::test]
async fn manual_login_presents_the_exact_link_and_only_finishes_after_the_callback() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mock = MockServer::spawn(FixtureState::default()).await;
    let url = mock.url();
    let server = server_config(&url);
    let login = begin_oauth_login_for_server_tool_with_auth_context(
        "manual",
        &server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    let (state, redirect) = flow_parts(&login);
    let expected = login.authorization_url().to_owned();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let flow = tokio::spawn(login.finish_without_browser(move |url| {
        tx.send(url.to_owned()).unwrap();
    }));
    assert_eq!(rx.recv().await.unwrap(), expected);
    assert!(load_oauth_tokens("manual", &url).unwrap().is_none());
    http()
        .get(callback_url(
            &redirect,
            &[
                ("code", "manual"),
                ("state", &state),
                ("iss", &mock.issuer()),
            ],
        ))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    flow.await.unwrap().unwrap();
    assert!(rx.recv().await.is_none());
    assert!(load_oauth_tokens("manual", &url).unwrap().is_some());
}

#[tokio::test]
async fn account_identity_comes_from_id_token_claims_or_https_userinfo() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mut state = FixtureState::default();
    state.id_token_claims.insert(
        "claims".to_string(),
        json!({"email": "claims@example.com", "workspace": "Claims Org"}),
    );
    state.userinfo =
        Some(json!({"email": "userinfo@example.com", "organization": {"slug": "ui-org"}}));
    state.extra_metadata.insert(
        "userinfo_endpoint".to_string(),
        json!("http://{addr}/userinfo"),
    );
    let mock = MockServer::spawn(state).await;
    let url = mock.url();
    let server = server_config(&url);
    let login = begin_oauth_login_for_server_tool_with_auth_context(
        "identity",
        &server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    let (state_value, redirect_uri) = flow_parts(&login);
    let flow = tokio::spawn(login.finish());
    let _ = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "claims"),
                ("state", &state_value),
                ("iss", &mock.issuer()),
            ],
        ))
        .send()
        .await
        .unwrap();
    flow.await.unwrap().expect("claims login completes");
    let stored = load_oauth_tokens("identity", &url).unwrap().unwrap();
    assert_eq!(
        stored.account,
        Some(McpOAuthAccount {
            label: "claims@example.com".to_string(),
            workspace: Some("Claims Org".to_string()),
        })
    );
    assert_eq!(
        oauth_account_for_server("identity", &server),
        stored.account
    );
    let login = begin_oauth_login_for_server_tool_with_auth_context(
        "identity",
        &server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    let (state_value, redirect_uri) = flow_parts(&login);
    let flow = tokio::spawn(login.finish());
    let _ = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "userinfo"),
                ("state", &state_value),
                ("iss", &mock.issuer()),
            ],
        ))
        .send()
        .await
        .unwrap();
    flow.await.unwrap().expect("userinfo login completes");
    let stored = load_oauth_tokens("identity", &url).unwrap().unwrap();
    assert_eq!(
        stored.account,
        Some(McpOAuthAccount {
            label: "userinfo@example.com".to_string(),
            workspace: Some("ui-org".to_string()),
        })
    );
    let account_json = serde_json::to_string(&stored.account).unwrap();
    assert!(!account_json.contains("access-"));
    assert!(!account_json.contains("refresh-"));
}

#[tokio::test]
async fn new_account_tools_replace_the_old_account_catalog_after_pool_reconnect() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mut state = FixtureState::default();
    state.tools_by_token.insert(
        "access-account-a".to_string(),
        vec!["account_a_tool".to_string()],
    );
    state.tools_by_token.insert(
        "access-account-b".to_string(),
        vec!["account_b_tool".to_string()],
    );
    let mock = MockServer::spawn(state).await;
    let url = mock.url();
    let server = server_config(&url);
    let login = begin_oauth_login_for_server_tool_with_auth_context(
        "switching",
        &server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    let (state_value, redirect_uri) = flow_parts(&login);
    let flow = tokio::spawn(login.finish());
    let _ = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "account-a"),
                ("state", &state_value),
                ("iss", &mock.issuer()),
            ],
        ))
        .send()
        .await
        .unwrap();
    flow.await.unwrap().expect("first account login completes");
    let mut mcp_config = McpConfig::default();
    mcp_config
        .servers
        .insert("switching".to_string(), server.clone());
    let mut pool = McpPool::new(mcp_config)
        .with_backend(codewhale_config::McpBackend::Rust)
        .with_network_policy(allow_policy());
    pool.get_or_connect("switching").await.unwrap();
    let first_tools: Vec<String> = pool
        .connections
        .get("switching")
        .unwrap()
        .tools()
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(first_tools, vec!["account_a_tool".to_string()]);
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "switching",
        &server,
        None,
        McpOAuthIntent::SwitchAccount,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    .unwrap();
    assert!(begin.previous_grant_cleared);
    let (state_value, redirect_uri) = flow_parts(&begin.login);
    let flow = tokio::spawn(begin.login.finish());
    let _ = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "account-b"),
                ("state", &state_value),
                ("iss", &mock.issuer()),
            ],
        ))
        .send()
        .await
        .unwrap();
    flow.await.unwrap().expect("second account login completes");
    pool.retry_connection("switching").await.unwrap();
    let second_tools: Vec<String> = pool
        .connections
        .get("switching")
        .unwrap()
        .tools()
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(second_tools, vec!["account_b_tool".to_string()]);
    assert!(!second_tools.contains(&"account_a_tool".to_string()));
}

#[tokio::test]
async fn cancelled_switch_after_clear_leaves_no_live_connection_or_tools() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mut state = FixtureState::default();
    state.tools_by_token.insert(
        "access-account-a".to_string(),
        vec!["account_a_tool".to_string()],
    );
    let mock = MockServer::spawn(state).await;
    let url = mock.url();
    let server = server_config(&url);
    let login = begin_oauth_login_for_server_tool_with_auth_context(
        "switching",
        &server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    let (state_value, redirect_uri) = flow_parts(&login);
    let flow = tokio::spawn(login.finish());
    let _ = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "account-a"),
                ("state", &state_value),
                ("iss", &mock.issuer()),
            ],
        ))
        .send()
        .await
        .unwrap();
    flow.await.unwrap().expect("first account login completes");
    let mut mcp_config = McpConfig::default();
    mcp_config
        .servers
        .insert("switching".to_string(), server.clone());
    let mut pool = McpPool::new(mcp_config)
        .with_backend(codewhale_config::McpBackend::Rust)
        .with_network_policy(allow_policy());
    pool.get_or_connect("switching").await.unwrap();
    let first_tools: Vec<String> = pool
        .connections
        .get("switching")
        .unwrap()
        .tools()
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(first_tools, vec!["account_a_tool".to_string()]);
    let cleared = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&cleared);
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "switching",
        &server,
        None,
        McpOAuthIntent::SwitchAccount,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        move || observed.store(true, Ordering::SeqCst),
    )
    .await
    .unwrap();
    assert!(begin.previous_grant_cleared);
    assert!(cleared.load(Ordering::SeqCst));
    drop(begin);
    assert!(load_oauth_tokens("switching", &url).unwrap().is_none());
    pool.drop_connection_for_auth_change("switching");
    assert!(!pool.connections.contains_key("switching"));
    let error = match pool.retry_connection("switching").await {
        Ok(_) => panic!("reconnect without a stored grant must fail"),
        Err(error) => error,
    };
    assert!(error_looks_auth_required(&error), "{error:#}");
    assert!(
        !pool.connections.contains_key("switching"),
        "a cancelled switch after clearing must not keep old-account tools live"
    );
}

#[tokio::test]
async fn switch_reports_when_no_stored_grant_was_cleared() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mock = MockServer::spawn(FixtureState::default()).await;
    let url = mock.url();
    let server = server_config(&url);
    let cleared = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&cleared);
    let begin = begin_oauth_switch_for_server_with_auth_context(
        "no-grant",
        &server,
        None,
        McpOAuthIntent::SwitchAccount,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        move || observed.store(true, Ordering::SeqCst),
    )
    .await
    .unwrap();
    assert!(!begin.previous_grant_cleared);
    assert!(!cleared.load(Ordering::SeqCst));
}

async fn sign_in(mock: &MockServer, server: &McpServerConfig, code: &str) {
    let login = begin_oauth_login_for_server_tool_with_auth_context(
        "books",
        server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .unwrap();
    let (state_value, redirect_uri) = flow_parts(&login);
    let flow = tokio::spawn(login.finish());
    let params = [
        ("code", code),
        ("state", &state_value),
        ("iss", &mock.issuer()),
    ];
    let callback = callback_url(&redirect_uri, &params);
    http().get(callback).send().await.unwrap();
    flow.await.unwrap().expect("sign-in completes");
}

#[tokio::test]
async fn custom_metadata_is_read_again_without_mcp_posts_on_restore_and_revoke() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let mut fixture = FixtureState {
        custom_metadata_trace: Some(Vec::new()),
        ..FixtureState::default()
    };
    fixture.extra_metadata.insert(
        "revocation_endpoint".to_string(),
        json!("http://{addr}/revoke"),
    );
    let mock = MockServer::spawn(fixture).await;
    let server = server_config(&mock.url());
    sign_in(&mock, &server, "account-a").await;
    let stored = load_oauth_tokens_for_server("books", &server)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.binding.unwrap().resource_metadata_path.as_deref(),
        Some("/tenant/protected.json")
    );
    mock.state
        .lock()
        .unwrap()
        .custom_metadata_trace
        .as_mut()
        .unwrap()
        .clear();
    assert!(
        McpOAuthRuntime::from_server_config("books", &server, HeaderMap::new())
            .await
            .unwrap()
            .is_some()
    );
    let revoked = revoke_stored_grant_for_server_with_auth_context(
        "books",
        &server,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await;
    assert_eq!(revoked, McpOAuthRevocation::Revoked);
    let fixture = mock.state.lock().unwrap();
    let trace = fixture.custom_metadata_trace.as_ref().unwrap();
    assert_eq!(
        trace
            .iter()
            .filter(|s| s.as_str() == "GET /tenant/protected.json")
            .count(),
        2
    );
    assert_eq!(
        trace
            .iter()
            .filter(|s| s.starts_with("POST "))
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["POST /revoke"]
    );
}

async fn pool_signed_in_as_account_a() -> (MockServer, McpServerConfig, McpPool) {
    let mut state = FixtureState {
        resources: vec!["books://ledger".to_string()],
        ..FixtureState::default()
    };
    for token in ["access-account-a", "access-account-b"] {
        state
            .tools_by_token
            .insert(token.to_string(), vec!["send".to_string()]);
    }
    let mock = MockServer::spawn(state).await;
    let server = server_config(&mock.url());
    sign_in(&mock, &server, "account-a").await;
    let mut config = McpConfig::default();
    config.servers.insert("books".to_string(), server.clone());
    let mut pool = McpPool::new(config)
        .with_backend(codewhale_config::McpBackend::Rust)
        .with_network_policy(allow_policy());
    pool.get_or_connect("books").await.unwrap();
    (mock, server, pool)
}

async fn log_out_and_sign_in_as_account_b(mock: &MockServer, server: &McpServerConfig) {
    assert!(delete_oauth_tokens_for_server("books", server).unwrap());
    sign_in(mock, server, "account-b").await;
}

fn accepted_calls(mock: &MockServer) -> Vec<String> {
    mock.state.lock().unwrap().calls.clone()
}

#[tokio::test]
async fn a_resolved_call_is_refused_after_another_account_signs_in() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let (mock, server, mut pool) = pool_signed_in_as_account_a().await;
    let route = pool.resolve_tool_call("mcp_books_send").await.unwrap();
    pool.retry_connection("books").await.unwrap();
    assert!(
        route.permits(&pool.connections["books"], pool.config.timeouts),
        "a reconnect under the same sign-in keeps the call"
    );

    log_out_and_sign_in_as_account_b(&mock, &server).await;
    pool.retry_connection("books").await.unwrap();

    let step = pool.lease_route(route, &json!({}), None, None, true).await;
    assert!(step.is_err(), "account A's call must not run as account B");
}

#[tokio::test]
async fn a_queued_call_is_refused_after_another_account_signs_in() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let (mock, server, mut pool) = pool_signed_in_as_account_a().await;
    let running = pool.connections.get_mut("books").unwrap();
    let Ok(running) = running.lease_for_call(None).await else {
        panic!("an idle connection is leased");
    };
    let input = json!({});
    let step = pool
        .begin_tool_call("mcp_books_send", &input, &[], None, None, None)
        .await
        .unwrap();
    let McpToolCallStep::Wait(queue) = step else {
        panic!("the second call waits behind the first");
    };

    log_out_and_sign_in_as_account_b(&mock, &server).await;
    pool.retry_connection("books").await.unwrap();
    drop(running);
    let (turn, retry) = queue.wait().await;

    let step = pool
        .begin_tool_call("mcp_books_send", &input, &[], None, Some(turn), retry)
        .await;
    assert!(step.is_err(), "account A's call must not run as account B");
}

#[tokio::test]
async fn an_approved_call_is_refused_after_another_account_signs_in() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let (mock, server, mut pool) = pool_signed_in_as_account_a().await;
    let binding = McpCallBinding {
        sign_in: pool.sign_in_of("mcp_books_send", None),
        ..Default::default()
    };
    assert!(binding.sign_in.is_some());
    assert_eq!(
        pool.sign_in_of("mcp_read_resource", Some("books")),
        binding.sign_in,
        "a helper tool is bound to the server it names"
    );

    log_out_and_sign_in_as_account_b(&mock, &server).await;
    pool.retry_connection("books").await.unwrap();

    let pool = Arc::new(tokio::sync::Mutex::new(pool));
    let (tx_event, _events) = tokio::sync::mpsc::channel(8);
    let result = Engine::execute_mcp_tool_with_pool(
        pool,
        &tx_event,
        "mcp_books_send",
        json!({}),
        &[],
        None,
        None,
        binding,
        None,
    )
    .await;
    let error = result.expect_err("an approval given to account A must not run as account B");
    assert!(error.to_string().contains("sign-in changed"), "{error}");
    assert!(accepted_calls(&mock).is_empty());
}

#[tokio::test]
async fn an_open_connection_never_sends_another_sign_ins_token() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let (mock, server, mut pool) = pool_signed_in_as_account_a().await;
    log_out_and_sign_in_as_account_b(&mock, &server).await;
    mock.state
        .lock()
        .unwrap()
        .tools_by_token
        .remove("access-account-a");

    let result = pool.call_tool("mcp_books_send", json!({})).await;
    assert!(result.is_err(), "{result:?}");
    assert!(accepted_calls(&mock).is_empty());
    let stored = load_oauth_tokens("books", &mock.url()).unwrap().unwrap();
    assert_eq!(
        stored.token_response.0.access_token().secret(),
        "access-account-b"
    );

    pool.call_tool("mcp_books_send", json!({})).await.unwrap();
    assert_eq!(accepted_calls(&mock), ["access-account-b"]);
}

#[tokio::test]
async fn an_approved_resource_read_is_refused_when_its_reconnect_is_another_sign_in() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let (mock, server, mut pool) = pool_signed_in_as_account_a().await;
    let binding = McpCallBinding {
        sign_in: pool.sign_in_of("mcp_read_resource", Some("books")),
        ..Default::default()
    };
    assert!(binding.sign_in.is_some());

    pool.connections.get_mut("books").unwrap().close();
    log_out_and_sign_in_as_account_b(&mock, &server).await;

    let pool = Arc::new(tokio::sync::Mutex::new(pool));
    let (tx_event, _events) = tokio::sync::mpsc::channel(8);
    let result = Engine::execute_mcp_tool_with_pool(
        pool,
        &tx_event,
        "mcp_read_resource",
        json!({"server": "books", "uri": "books://ledger"}),
        &[],
        None,
        None,
        binding,
        None,
    )
    .await;
    let error = result.expect_err("a read approved for account A must not run as account B");
    assert!(error.to_string().contains("sign-in changed"), "{error}");
    assert!(accepted_calls(&mock).is_empty());
}

async fn try_books_login(
    server: &McpServerConfig,
    document: Option<String>,
) -> Result<McpOAuthToolLogin> {
    crate::mcp::oauth::client_identity::DOCUMENT_FIXTURE
        .scope(
            document,
            begin_oauth_login_for_server_tool_with_auth_context(
                "books",
                server,
                None,
                None,
                None,
                Some(&allow_policy()),
                process_mcp_auth_context(),
            ),
        )
        .await
}

async fn begin_books_login(
    server: &McpServerConfig,
    document: Option<String>,
) -> McpOAuthToolLogin {
    try_books_login(server, document).await.unwrap()
}

#[tokio::test]
async fn a_hosted_client_signs_in_without_registering_and_requires_the_issuer() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let hosted = crate::mcp::oauth::client_identity::HOSTED_CLIENT_METADATA_URL;
    let document = json!({"client_id": hosted, "redirect_uris": ["http://127.0.0.1/callback"]});
    let mut fixture = FixtureState::default();
    fixture.extra_metadata.insert(
        "client_id_metadata_document_supported".to_string(),
        json!(true),
    );
    let mock = MockServer::spawn(fixture).await;
    let server = server_config(&mock.url());

    let login = begin_books_login(&server, Some(document.to_string())).await;
    let authorize = Url::parse(login.authorization_url()).unwrap();
    assert!(
        authorize
            .query_pairs()
            .any(|(key, value)| key == "client_id" && value == hosted)
    );
    let (state_value, redirect_uri) = flow_parts(&login);
    assert_eq!(Url::parse(&redirect_uri).unwrap().path(), "/callback");
    let flow = tokio::spawn(login.finish());
    for issuer in [None, Some("https://another-server.example")] {
        let mut params = vec![("code", "stolen"), ("state", state_value.as_str())];
        params.extend(issuer.map(|issuer| ("iss", issuer)));
        let refused = http()
            .get(callback_url(&redirect_uri, &params))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), 400, "iss={issuer:?}");
    }
    let issuer = mock.issuer();
    let params = [("code", "own"), ("state", &state_value), ("iss", &issuer)];
    http()
        .get(callback_url(&redirect_uri, &params))
        .send()
        .await
        .unwrap();
    flow.await.unwrap().expect("sign-in completes");

    {
        let state = mock.state.lock().unwrap();
        assert_eq!(state.registrations, 0);
        assert_eq!(state.token_requests.len(), 1);
        assert_eq!(state.token_requests[0]["client_id"], hosted);
        assert_eq!(state.token_requests[0]["code"], "own");
        assert_eq!(state.token_requests[0]["redirect_uri"], redirect_uri);
    }
    let stored = load_oauth_tokens("books", &mock.url()).unwrap().unwrap();
    assert_eq!(stored.client_id, hosted);
}

#[tokio::test]
async fn sign_in_registers_when_the_hosted_client_cannot_be_used() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    for (documents, issuer, served) in [
        (true, true, false),
        (true, false, true),
        (false, true, true),
    ] {
        let hosted = crate::mcp::oauth::client_identity::HOSTED_CLIENT_METADATA_URL;
        let document = json!({"client_id": hosted, "redirect_uris": ["http://127.0.0.1/callback"]});
        let mut fixture = FixtureState::default();
        for (key, value) in [
            ("client_id_metadata_document_supported", documents),
            ("authorization_response_iss_parameter_supported", issuer),
        ] {
            fixture.extra_metadata.insert(key.to_string(), json!(value));
        }
        let mock = MockServer::spawn(fixture).await;
        let server = server_config(&mock.url());
        let login = begin_books_login(&server, served.then(|| document.to_string())).await;
        let (_, redirect_uri) = flow_parts(&login);
        assert_eq!(mock.state.lock().unwrap().registrations, 1);
        assert!(
            Url::parse(&redirect_uri)
                .unwrap()
                .path()
                .starts_with("/callback/")
        );
        assert!(
            login
                .authorization_url()
                .contains("client_id=fixture-client")
        );
    }
}

#[tokio::test]
async fn a_service_that_registers_nobody_signs_in_only_once_it_was_checked() {
    let (_lock, _home, _home_guard, _backend, _proxy) = env_setup();
    let hosted = crate::mcp::oauth::client_identity::HOSTED_CLIENT_METADATA_URL;
    let document =
        json!({"client_id": hosted, "redirect_uris": ["http://127.0.0.1/callback"]}).to_string();
    let mut fixture = FixtureState::default();
    for (key, value) in [
        ("client_id_metadata_document_supported", json!(true)),
        (
            "authorization_response_iss_parameter_supported",
            json!(false),
        ),
        ("registration_endpoint", Value::Null),
    ] {
        fixture.extra_metadata.insert(key.to_string(), value);
    }
    let mock = MockServer::spawn(fixture).await;
    let server = server_config(&mock.url());

    let books = json!([crate::mcp::connector_catalog::tests::connection(
        "books",
        &mock.url()
    )]);
    let checked = json!([{
        "id": "books", "url": mock.url(), "issuer": mock.issuer()
    }]);
    let listed_only = crate::mcp::connector_catalog::tests::shipped_with(books.clone(), json!([]));
    for case in ["listed", "downloaded"] {
        let attempt = crate::mcp::connector_catalog::SHIPPED_FIXTURE
            .scope(
                listed_only,
                try_books_login(&server, Some(document.clone())),
            )
            .await;
        let Err(refused) = attempt else {
            panic!("a {case} service may not use the shared document without the issuer");
        };
        let refused = refused.to_string();
        for part in [
            "cannot complete an OAuth login",
            "has not checked this service",
            "a response from another service could pass as its own",
            "bearer_token_env_var",
        ] {
            assert!(refused.contains(part), "{case}: {part}: {refused}");
        }
        crate::mcp::connector_catalog::tests::hold_served_copy(books.clone(), checked.clone());
    }
    let login = crate::mcp::connector_catalog::SHIPPED_FIXTURE
        .scope(
            crate::mcp::connector_catalog::tests::shipped_with(books, checked),
            begin_books_login(&server, Some(document)),
        )
        .await;
    let (state_value, redirect_uri) = flow_parts(&login);
    assert_eq!(Url::parse(&redirect_uri).unwrap().path(), "/callback");
    let flow = tokio::spawn(login.finish());
    let refused = http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "stolen"),
                ("state", &state_value),
                ("iss", "https://another-server.example"),
            ],
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    http()
        .get(callback_url(
            &redirect_uri,
            &[("code", "own"), ("state", &state_value)],
        ))
        .send()
        .await
        .unwrap();
    flow.await.unwrap().expect("sign-in completes");

    let state = mock.state.lock().unwrap();
    assert_eq!(state.registrations, 0);
    assert_eq!(state.token_requests.len(), 1);
    assert_eq!(state.token_requests[0]["client_id"], hosted);
    assert_eq!(state.token_requests[0]["code"], "own");
}

mod plugin_signin;
