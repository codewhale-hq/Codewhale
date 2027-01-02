use super::*;
use axum::response::IntoResponse;
use codewhale_engine::mcp::oauth::{self, McpOAuthAccount, StoredMcpOAuthTokens};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

fn fixture_host(
    directory: &std::path::Path,
) -> (
    Arc<codewhale_engine::extension_host::ExtensionHostManager>,
    codewhale_engine::extension_host::TestManagerGuard,
) {
    let fixture_manager = Arc::new(codewhale_engine::extension_host::ExtensionHostManager::new(
        codewhale_engine::extension_host::ExtensionHostOptions {
            root: Some(directory.join("host-home")),
            ..Default::default()
        },
    ));
    let guard =
        codewhale_engine::extension_host::TestManagerGuard::install(Arc::clone(&fixture_manager));
    (fixture_manager, guard)
}

struct FixtureServer {
    addr: SocketAddr,
    discovery_enabled: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FixtureServer {
    fn issuer(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn mcp_url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    fn set_discovery_enabled(&self, enabled: bool) {
        self.discovery_enabled.store(enabled, Ordering::SeqCst);
    }
}

async fn fixture_mcp(headers: axum::http::HeaderMap, body: String) -> axum::response::Response {
    let authorized = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("Bearer "));
    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let frame: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let method = frame["method"].as_str().unwrap_or("");
    if method == "notifications/initialized" {
        return StatusCode::ACCEPTED.into_response();
    }
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2024-11-05",
            "serverInfo": {"name": "fixture", "version": "1.0.0"},
            "capabilities": {"tools": {}}
        }),
        "tools/list" => json!({
            "tools": [{
                "name": "old_account_tool",
                "description": "Fixture tool",
                "inputSchema": {"type": "object"}
            }]
        }),
        _ => json!({}),
    };
    let payload = json!({"jsonrpc": "2.0", "id": frame["id"], "result": result});
    let sse = format!("event: message\ndata: {payload}\n\n");
    (
        [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
        sse,
    )
        .into_response()
}

async fn token_handler(body: String) -> axum::Json<Value> {
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let code = form.get("code").cloned().unwrap_or_default();
    axum::Json(json!({
        "access_token": format!("access-{code}"),
        "token_type": "Bearer",
        "expires_in": 3600,
        "refresh_token": format!("refresh-{code}"),
    }))
}

async fn spawn_fixture() -> Result<FixtureServer> {
    spawn_fixture_with(json!({})).await
}

async fn spawn_fixture_with(change: Value) -> Result<FixtureServer> {
    use axum::routing::{get, post};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let mut metadata = json!({
        "issuer": format!("http://{addr}"),
        "authorization_endpoint": format!("http://{addr}/authorize"),
        "token_endpoint": format!("http://{addr}/token"),
        "registration_endpoint": format!("http://{addr}/register"),
        "response_types_supported": ["code"],
        "authorization_response_iss_parameter_supported": true,
        "prompt_values_supported": ["select_account"],
    });
    for (key, value) in change.as_object().unwrap() {
        metadata[key] = value.clone();
    }
    let discovery_enabled = Arc::new(AtomicBool::new(true));
    let metadata_flag = Arc::clone(&discovery_enabled);
    let app = axum::Router::new()
        .route(
            "/.well-known/oauth-authorization-server",
            get(move || {
                let metadata = metadata.clone();
                let flag = Arc::clone(&metadata_flag);
                async move {
                    if flag.load(Ordering::SeqCst) {
                        axum::Json(metadata).into_response()
                    } else {
                        StatusCode::NOT_FOUND.into_response()
                    }
                }
            }),
        )
        .route(
            "/register",
            post(|| async {
                axum::Json(json!({
                    "client_id": "fixture-client",
                    "redirect_uris": [],
                }))
            }),
        )
        .route("/token", post(token_handler))
        .route("/mcp", post(fixture_mcp))
        .fallback(|| async { StatusCode::NOT_FOUND });
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(FixtureServer {
        addr,
        discovery_enabled,
        task,
    })
}

fn seed_tokens(server_name: &str, url: &str, access: &str, refresh: &str) {
    let tokens: StoredMcpOAuthTokens = serde_json::from_value(json!({
        "server_name": server_name,
        "url": url,
        "client_id": "fixture-client",
        "binding": {
            "issuer": reqwest::Url::parse(url).unwrap().origin().ascii_serialization(),
            "resource": reqwest::Url::parse(url).unwrap().to_string(),
        },
        "token_response": {
            "access_token": access,
            "token_type": "Bearer",
            "refresh_token": refresh,
            "expires_in": 3600,
        },
        "account": McpOAuthAccount {
            label: "old@example.com".to_string(),
            workspace: Some("OldOrg".to_string()),
        },
    }))
    .unwrap();
    oauth::save_oauth_tokens(&tokens).unwrap();
}

fn auth_url_parts(url: &str) -> (String, String) {
    let parsed = reqwest::Url::parse(url).expect("authorization URL");
    let mut state = None;
    let mut redirect_uri = None;
    for (key, value) in parsed.query_pairs() {
        let value = value.into_owned();
        if key == "state" {
            state = Some(value);
        } else if key == "redirect_uri" {
            redirect_uri = Some(value);
        }
    }
    (state.expect("state"), redirect_uri.expect("redirect_uri"))
}

#[tokio::test]
async fn a_service_nobody_checked_is_refused_with_its_reason_and_a_code() -> Result<()> {
    let _env = lock_test_env();
    let fixture = spawn_fixture_with(json!({
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": false,
        "registration_endpoint": null,
    }))
    .await?;
    let dir = tempfile::tempdir()?;
    let home = dir.path().join("home");
    let root = dir.path().join("server");
    let workspace = dir.path().join("workspace");
    for folder in [&home, &root, &workspace] {
        fs::create_dir_all(folder)?;
    }
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &home);
    let _backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let _proxy = EnvVarGuard::set("NO_PROXY", "*,127.0.0.1");
    fs::write(
        root.join("mcp.json"),
        json!({"servers": {"ledger": {"url": fixture.mcp_url()}}}).to_string(),
    )?;
    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace(
        root,
        dir.path().join("sessions"),
        None,
        false,
        workspace,
    )
    .await?
    .context("loopback runtime server required")?;
    let refused = codewhale_release::tls::reqwest_client()
        .post(format!("http://{addr}/v1/apps/mcp/servers/ledger/auth"))
        .json(&json!({"command": "start"}))
        .send()
        .await?;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let body: Value = refused.json().await?;
    assert_eq!(body["error"]["code"], "mcp_sign_in_service_unchecked");
    let message = body["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("has not checked this service"), "{body}");
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn mcp_auth_routes_start_status_cancel_logout_and_reject_stale_callbacks() -> Result<()> {
    let _env = lock_test_env();
    let fixture = spawn_fixture().await?;
    let dir = tempfile::tempdir()?;
    let home = dir.path().join("home");
    let root = dir.path().join("server");
    let workspace = dir.path().join("workspace");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&root)?;
    fs::create_dir_all(&workspace)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &home);
    let _backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let _proxy = EnvVarGuard::set("NO_PROXY", "*,127.0.0.1");
    let url = fixture.mcp_url();
    fs::write(
        root.join("mcp.json"),
        json!({"servers": {"supa": {"url": url}}}).to_string(),
    )?;
    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace(
        root,
        dir.path().join("sessions"),
        None,
        false,
        workspace,
    )
    .await?
    .context("loopback runtime server required")?;
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/mcp/servers/supa");
    seed_tokens("supa", &url, "old-access-secret", "old-refresh-secret");

    let start = mcp_test_success(
        client
            .post(format!("{base}/auth"))
            .json(&json!({"command": "start", "intent": "switch_account"}))
            .send()
            .await?,
    )
    .await?;
    let start_text = start.text().await?;
    assert!(!start_text.contains("old-access-secret"), "{start_text}");
    assert!(!start_text.contains("old-refresh-secret"), "{start_text}");
    let started: Value = serde_json::from_str(&start_text)?;
    assert_eq!(started["state"], "awaiting_browser", "{started}");
    assert_eq!(started["prompt"], "select_account", "{started}");
    assert_eq!(started["previous_grant_cleared"], true, "{started}");
    let auth_url = started["authorization_url"].as_str().context("auth URL")?;
    assert!(auth_url.contains("prompt=select_account"), "{started}");
    let (old_state, old_redirect) = auth_url_parts(auth_url);
    assert!(oauth::load_oauth_tokens("supa", &url)?.is_none());

    let status = mcp_test_success(
        client
            .post(format!("{base}/auth"))
            .json(&json!({"command": "status"}))
            .send()
            .await?,
    )
    .await?
    .text()
    .await?;
    assert!(!status.contains("old-access-secret"), "{status}");
    let status_json: Value = serde_json::from_str(&status)?;
    assert_eq!(status_json["state"], "awaiting_browser", "{status_json}");
    assert_eq!(status_json["prompt"], "select_account");
    assert!(status_json["authorization_url"].is_string());

    let restarted = mcp_test_success(
        client
            .post(format!("{base}/auth"))
            .json(&json!({"command": "start", "intent": "reconnect"}))
            .send()
            .await?,
    )
    .await?
    .json::<Value>()
    .await?;
    assert_eq!(restarted["state"], "awaiting_browser", "{restarted}");
    assert_eq!(
        restarted["previous_grant_cleared"], false,
        "a second start cancels the first flow"
    );
    let new_url = restarted["authorization_url"]
        .as_str()
        .context("new auth URL")?;
    let (_, new_redirect) = auth_url_parts(new_url);
    let stale_callback = client
        .get(format!(
            "{new_redirect}?code=old&state={old_state}&iss={}",
            fixture.issuer()
        ))
        .send()
        .await?;
    assert_eq!(stale_callback.status(), StatusCode::BAD_REQUEST);
    let _ = old_redirect;

    let cancel = mcp_test_success(
        client
            .post(format!("{base}/auth"))
            .json(&json!({"command": "cancel"}))
            .send()
            .await?,
    )
    .await?
    .text()
    .await?;
    assert!(!cancel.contains("old-access-secret"));
    let cancel_json: Value = serde_json::from_str(&cancel)?;
    assert_eq!(cancel_json["state"], "idle", "{cancel_json}");
    assert_eq!(cancel_json["had_grant"], false, "{cancel_json}");
    assert!(oauth::load_oauth_tokens("supa", &url)?.is_none());

    let repeat_cancel: Value = mcp_test_success(
        client
            .post(format!("{base}/auth"))
            .json(&json!({"command": "cancel"}))
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    assert_eq!(repeat_cancel["state"], "idle", "{repeat_cancel}");
    assert_eq!(repeat_cancel["had_grant"], false, "{repeat_cancel}");
    assert!(oauth::load_oauth_tokens("supa", &url)?.is_none());

    seed_tokens(
        "supa",
        &url,
        "logout-access-secret",
        "logout-refresh-secret",
    );
    let logout = mcp_test_success(client.post(format!("{base}/logout")).send().await?)
        .await?
        .text()
        .await?;
    assert!(!logout.contains("logout-access-secret"));
    assert!(!logout.contains("logout-refresh-secret"));
    let logout_json: Value = serde_json::from_str(&logout)?;
    assert_eq!(logout_json["signed_out"], true, "{logout_json}");
    assert_eq!(logout_json["had_grant"], true, "{logout_json}");
    assert!(oauth::load_oauth_tokens("supa", &url)?.is_none());

    let bad_command = client
        .post(format!("{base}/auth"))
        .json(&json!({"command": "bogus"}))
        .send()
        .await?;
    assert_eq!(bad_command.status(), StatusCode::BAD_REQUEST);

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn mcp_detail_and_list_report_oauth_support_account_and_state_without_tokens() -> Result<()> {
    let _env = lock_test_env();
    let fixture = spawn_fixture().await?;
    let dir = tempfile::tempdir()?;
    let home = dir.path().join("home");
    let root = dir.path().join("server");
    let workspace = dir.path().join("workspace");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&root)?;
    fs::create_dir_all(&workspace)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &home);
    let _backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let _proxy = EnvVarGuard::set("NO_PROXY", "*,127.0.0.1");
    let url = fixture.mcp_url();
    fs::write(
        root.join("mcp.json"),
        json!({"servers": {"supa": {"url": url}}}).to_string(),
    )?;
    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace(
        root,
        dir.path().join("sessions"),
        None,
        false,
        workspace,
    )
    .await?
    .context("loopback runtime server required")?;
    let client = codewhale_release::tls::reqwest_client();
    seed_tokens(
        "supa",
        &url,
        "detail-access-secret",
        "detail-refresh-secret",
    );

    let detail_text = mcp_test_success(
        client
            .get(format!("http://{addr}/v1/apps/mcp/servers/supa"))
            .send()
            .await?,
    )
    .await?
    .text()
    .await?;
    assert!(
        !detail_text.contains("detail-access-secret"),
        "{detail_text}"
    );
    assert!(
        !detail_text.contains("detail-refresh-secret"),
        "{detail_text}"
    );
    let detail: Value = serde_json::from_str(&detail_text)?;
    assert_eq!(detail["oauth_supported"], true, "{detail}");
    assert_eq!(
        detail["oauth_account"]["label"], "old@example.com",
        "{detail}"
    );
    assert_eq!(detail["oauth_account"]["workspace"], "OldOrg", "{detail}");
    assert_eq!(detail["auth_state"], "connected", "{detail}");

    let list_text = mcp_test_success(
        client
            .get(format!("http://{addr}/v1/apps/mcp/servers"))
            .send()
            .await?,
    )
    .await?
    .text()
    .await?;
    assert!(!list_text.contains("detail-access-secret"), "{list_text}");
    assert!(!list_text.contains("detail-refresh-secret"), "{list_text}");
    let listing: Value = serde_json::from_str(&list_text)?;
    let row = listing["servers"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["name"] == "supa"))
        .context("supa in listing")?;
    assert_eq!(row["oauth_supported"], true, "{row}");
    assert_eq!(row["oauth_account"]["label"], "old@example.com", "{row}");
    assert_eq!(row["auth_state"], "connected", "{row}");

    let logout: Value = mcp_test_success(
        client
            .post(format!("http://{addr}/v1/apps/mcp/servers/supa/logout"))
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    assert_eq!(logout["signed_out"], true, "{logout}");
    assert_eq!(logout["had_grant"], true, "{logout}");
    let detail: Value = mcp_test_success(
        client
            .get(format!("http://{addr}/v1/apps/mcp/servers/supa"))
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    assert_eq!(detail["auth_state"], "signed_out", "{detail}");
    assert!(detail["oauth_account"].is_null(), "{detail}");

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn mcp_auth_start_failure_after_clearing_grant_drops_live_connection() -> Result<()> {
    let _env = lock_test_env();
    let fixture = spawn_fixture().await?;
    let dir = tempfile::tempdir()?;
    let home = dir.path().join("home");
    let root = dir.path().join("server");
    let workspace = dir.path().join("workspace");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&root)?;
    fs::create_dir_all(&workspace)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &home);
    let _backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let _proxy = EnvVarGuard::set("NO_PROXY", "*,127.0.0.1");
    let url = fixture.mcp_url();
    fs::write(
        root.join("mcp.json"),
        json!({"servers": {"supa": {"url": url}}}).to_string(),
    )?;
    let (fixture_manager, _fixture_manager_guard) = fixture_host(dir.path());
    let shutdown = RuntimeServerShutdown::default();
    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace_and_overrides(
        root,
        dir.path().join("sessions"),
        None,
        false,
        workspace,
        TestServerOverrides {
            shutdown: Some(shutdown.clone()),
            ..Default::default()
        },
    )
    .await?
    .context("loopback runtime server required")?;
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/mcp/servers/supa");
    seed_tokens("supa", &url, "access-account-a", "refresh-account-a");

    let reconnect: Value = mcp_test_success(client.post(format!("{base}/reconnect")).send().await?)
        .await?
        .json()
        .await?;
    let detail: Value = mcp_test_success(client.get(&base).send().await?)
        .await?
        .json()
        .await?;
    assert_eq!(
        detail["connected"], true,
        "{detail}, reconnect action={}, ok={}, error={}",
        reconnect["action"], reconnect["ok"], reconnect["connection"]["error"]
    );

    fixture.set_discovery_enabled(false);
    let failed = client
        .post(format!("{base}/auth"))
        .json(&json!({"command": "start", "intent": "switch_account"}))
        .send()
        .await?;
    assert_eq!(failed.status(), StatusCode::BAD_REQUEST);
    let body = failed.text().await?;
    assert!(!body.contains("access-account-a"), "{body}");
    assert!(!body.contains("refresh-account-a"), "{body}");
    assert!(oauth::load_oauth_tokens("supa", &url)?.is_none());

    let detail: Value = mcp_test_success(client.get(&base).send().await?)
        .await?
        .json()
        .await?;
    assert_eq!(detail["connected"], false, "{detail}");
    assert_eq!(detail["auth_state"], "signed_out", "{detail}");

    fixture_manager.shutdown().await;
    assert!(shutdown.drain(ci_scaled(Duration::from_secs(10))).await);
    handle.abort();
    let _ = handle.await;
    Ok(())
}

#[tokio::test]
async fn plugin_browser_sign_in_connects_and_signs_out_without_sharing_the_grant() -> Result<()> {
    let _env = lock_test_env();
    let fixture = spawn_fixture().await?;
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("runtime");
    let workspace = dir.path().join("workspace");
    let bundle = root.join("plugins/books");
    fs::create_dir_all(&bundle)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("plugins"), fs::Permissions::from_mode(0o700))?;
    }
    fs::create_dir_all(&workspace)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &root);
    let _backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let _proxy = EnvVarGuard::set("NO_PROXY", "*,127.0.0.1");
    let url = fixture.mcp_url();
    fs::write(
        bundle.join("plugin.toml"),
        format!(
            r#"schema_version = 1
[plugin]
name = "books"
version = "1.0.0"
[mcp_servers.library]
url = "{url}"
[capabilities]
network_hosts = ["127.0.0.1"]
"#
        ),
    )?;
    let discovery = isolated_plugin_discovery(&root, &workspace);
    let mut plugins = discovery.registry_for_workspace(&workspace);
    let plugins = Arc::make_mut(&mut plugins);
    plugins.trust("books").map_err(anyhow::Error::msg)?;
    plugins.enable("books").map_err(anyhow::Error::msg)?;
    let (fixture_manager, _fixture_manager_guard) = fixture_host(dir.path());
    let (addr, handle) = spawn_plugin_api_server(root, workspace)
        .await?
        .context("loopback plugin runtime required")?;
    let client = codewhale_release::tls::reqwest_client();
    let name = "plugin-5-books-library";
    let base = format!("http://{addr}/v1/apps/mcp/servers/{name}");
    seed_tokens(name, &url, "other-access", "other-refresh");
    let detail: Value = mcp_test_success(client.get(&base).send().await?)
        .await?
        .json()
        .await?;
    assert_eq!(detail["origin"], "plugin", "{detail}");
    assert_eq!(detail["oauth_supported"], true, "{detail}");
    assert!(detail["oauth_account"].is_null(), "{detail}");
    let started: Value = mcp_test_success(
        client
            .post(format!("{base}/auth"))
            .json(&json!({"command": "start", "intent": "login"}))
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    assert_eq!(started["state"], "awaiting_browser", "{started}");
    let (state, redirect) = auth_url_parts(
        started["authorization_url"]
            .as_str()
            .context("browser URL")?,
    );
    let mut callback = reqwest::Url::parse(&redirect)?;
    callback
        .query_pairs_mut()
        .append_pair("code", "books-fixture")
        .append_pair("state", &state)
        .append_pair("iss", &fixture.issuer());
    client.get(callback).send().await?.error_for_status()?;
    let poll = async {
        loop {
            let result: Value = mcp_test_success(
                client
                    .post(format!("{base}/auth"))
                    .json(&json!({"command": "status"}))
                    .send()
                    .await?,
            )
            .await?
            .json()
            .await?;
            if result["state"] != "awaiting_browser" {
                return Ok::<_, anyhow::Error>(result);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    let status = tokio::time::timeout(Duration::from_secs(20), poll).await??;
    assert_eq!(status["state"], "connected", "{status}");
    let detail: Value = mcp_test_success(client.get(&base).send().await?)
        .await?
        .json()
        .await?;
    assert_eq!(detail["connected"], true, "{detail}");
    assert_eq!(detail["auth_state"], "connected", "{detail}");
    let logout: Value = mcp_test_success(client.post(format!("{base}/logout")).send().await?)
        .await?
        .json()
        .await?;
    assert_eq!(logout["had_grant"], true, "{logout}");
    let after: Value = mcp_test_success(client.get(&base).send().await?)
        .await?
        .json()
        .await?;
    assert_eq!(after["auth_state"], "signed_out", "{after}");
    assert_eq!(after["connected"], false, "{after}");
    for payload in [status, detail, logout, after] {
        let payload = payload.to_string();
        assert!(!payload.contains("access-books-fixture"));
        assert!(!payload.contains("refresh-books-fixture"));
        assert!(!payload.contains("other-access"));
        assert!(!payload.contains("old@example.com"));
    }
    assert!(oauth::load_oauth_tokens(name, &url)?.is_some());
    fixture_manager.shutdown().await;
    handle.abort();
    let _ = handle.await;
    Ok(())
}
