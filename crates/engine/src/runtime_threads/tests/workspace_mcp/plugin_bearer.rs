use super::*;
use crate::mcp::{McpPool, load_config_with_workspace_and_plugins, plugin_bearer::review};
use codewhale_mcp::config::McpConfig;
use codewhale_plugins::{HostEnvironment, PluginDiscoveryContext, PluginRegistry, discovery};
use serde_json::{Value, json};
use std::fs;

const SERVER: &str = "plugin-5-ocean-notes";
const ENV: &str = "CW_OFFLINE_PLUGIN_FIXTURE";
const URL: &str = "https://example.invalid/mcp";

struct Fixture {
    root: tempfile::TempDir,
    workspace: PathBuf,
    registry: PluginRegistry,
}

impl Fixture {
    fn new(url: &str, host: HostEnvironment, project: bool) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let workspace = root.path().join("workspace");
        fs::create_dir_all(&workspace)?;
        let workspace = workspace.canonicalize()?;
        let config = discovery::DiscoveryConfig {
            workspace: workspace.clone(),
            user_plugins_dir: root.path().join("plugins"),
            workspace_plugins_dir: workspace.join(".codewhale/plugins"),
            builtin_plugin_dirs: Vec::new(),
            state_path: root.path().join("state/state.json"),
        };
        let plugins = if project {
            &config.workspace_plugins_dir
        } else {
            &config.user_plugins_dir
        };
        let folder = plugins.join("ocean");
        fs::create_dir_all(&folder)?;
        let endpoint = reqwest::Url::parse(url)?;
        let domain = endpoint.host_str().unwrap();
        fs::write(
            folder.join("plugin.toml"),
            format!(
                r#"schema_version = 1
[plugin]
name = "ocean"
version = "1.0.0"
[mcp_servers.notes]
url = "{url}"
bearer_token_env_var = "{ENV}"
[capabilities]
network_hosts = ["{domain}"]
"#
            ),
        )?;
        let context = PluginDiscoveryContext::from_config_and_environment(&config, host);
        let mut registry = discovery::discover_with_context(&config, context);
        registry.trust("ocean").unwrap();
        registry.enable("ocean").unwrap();
        Ok(Self {
            root,
            workspace,
            registry,
        })
    }

    fn config(&self) -> Result<McpConfig> {
        load_config_with_workspace_and_plugins(
            &self.root.path().join("mcp.json"),
            &self.workspace,
            &self.registry,
        )
    }
}

#[tokio::test]
async fn plugin_bearer_requires_an_exclusive_user_reviewed_http_binding() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let manager = test_manager(test_runtime_dir())?;
    let fixture = Fixture::new(URL, HostEnvironment::default(), false)?;
    let workspace = &fixture.workspace;
    let context = manager.workspace_mcp_auth_context(workspace);
    let config = fixture.config()?;
    let entry = &config.servers[SERVER];
    let expected = review(context.as_ref(), SERVER, entry).unwrap();
    assert_eq!(expected.binding.len(), 64);
    assert!(!expected.active);
    assert!(expected.lease.is_none());
    let redacted = serde_json::to_string(&expected)?;
    assert!(!redacted.contains(ENV));
    assert!(!redacted.contains("owner"));
    assert!(
        review(context.as_ref(), "plugin-5-ocean-else", entry)
            .is_some_and(|other| other.binding != expected.binding)
    );
    assert!(review(context.as_ref(), "plugin-6-others-notes", entry).is_none());
    assert!(
        review(
            manager
                .workspace_mcp_auth_context(Path::new("elsewhere"))
                .as_ref(),
            SERVER,
            entry
        )
        .is_none()
    );
    assert!(review(manager.mcp_auth_context().as_ref(), SERVER, entry).is_none());
    for change in 0..=8 {
        let mut other = entry.clone();
        match change {
            0 => other.runtime_added = true,
            1 => other.disabled = true,
            2 => other.command = Some("node".into()),
            3 => other.transport = Some("sse".into()),
            4 => other.url = Some(format!("{URL}/changed")),
            5 => other.bearer_token_env_var = None,
            6 => other.scopes.push("read".into()),
            7 => {
                other.headers.insert("X-Extra".into(), "value".into());
            }
            _ => {
                other.env_headers.insert("X-Extra".into(), ENV.into());
            }
        }
        assert!(review(context.as_ref(), SERVER, &other).is_none());
    }
    let host = HostEnvironment::from_entries([(ENV.into(), "provided".into())]);
    for other in [
        Fixture::new(URL, host, false)?,
        Fixture::new(URL, HostEnvironment::default(), true)?,
    ] {
        let context = manager.workspace_mcp_auth_context(&other.workspace);
        let config = other.config()?;
        assert!(review(context.as_ref(), SERVER, &config.servers[SERVER]).is_none());
    }
    Ok(())
}

#[tokio::test]
async fn plugin_bearer_blocks_stale_proofs_and_lease_replay() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let manager = test_manager(test_runtime_dir())?;
    let mut fixture = Fixture::new(URL, HostEnvironment::default(), false)?;
    let workspace = &fixture.workspace;
    let auth = manager.workspace_mcp_auth_context(workspace);
    let config = fixture.config()?;
    let entry = &config.servers[SERVER];
    let binding = review(auth.as_ref(), SERVER, entry).unwrap().binding;
    let first = "1".repeat(64);
    let second = "2".repeat(64);
    let grant = |nonce: &str| {
        manager.set_workspace_plugin_bearer(
            workspace,
            SERVER,
            entry,
            &binding,
            nonce,
            "private".to_owned(),
        )
    };
    let revoke = |nonce: &str| {
        manager.revoke_workspace_plugin_bearer(workspace, SERVER, URL, &binding, nonce)
    };
    assert!(!grant(""));
    assert!(!grant(&"A".repeat(64)));
    assert!(!grant(&"0".repeat(63)));
    assert!(grant(&first));
    let current = review(auth.as_ref(), SERVER, entry).unwrap();
    assert!(current.active);
    assert_eq!(current.lease.as_ref(), Some(&first));
    assert!(!serde_json::to_string(&current)?.contains("private"));
    assert!(auth.mcp_bearer(SERVER, URL, ENV).is_none());
    assert!(manager.set_workspace_mcp_bearer(workspace, SERVER, URL, ENV, Some("global".into())));
    assert!(!grant(&second));
    assert!(!revoke(&second));
    assert!(!manager.revoke_workspace_plugin_bearer(
        workspace,
        SERVER,
        "https://elsewhere.invalid",
        &binding,
        &first
    ));
    assert!(!manager.revoke_workspace_plugin_bearer(workspace, SERVER, URL, "stale", &first));
    assert!(!manager.revoke_workspace_plugin_bearer(
        Path::new("other"),
        SERVER,
        URL,
        &binding,
        &first
    ));
    assert!(revoke(&first));
    assert!(!revoke(&first));
    assert!(!grant(&first));
    assert!(auth.mcp_bearer_generation(SERVER, URL, ENV).is_some());
    assert!(grant(&second));
    assert!(!revoke(&first));
    manager.clear_global_mcp_bearers(SERVER);
    assert!(auth.plugin_mcp_generation(SERVER, &binding).is_some());
    fixture.registry.disable("ocean").unwrap();
    assert!(review(auth.as_ref(), SERVER, entry).is_none());
    fixture.registry.enable("ocean").unwrap();
    assert!(review(auth.as_ref(), SERVER, entry).is_none());
    let latest = fixture.config()?;
    let renewed = review(auth.as_ref(), SERVER, &latest.servers[SERVER]).unwrap();
    assert_ne!(renewed.binding, binding);
    assert!(renewed.state_generation > current.state_generation);
    assert!(!renewed.active);
    assert!(revoke(&second));
    assert!(!grant(&"3".repeat(64)));
    Ok(())
}

#[tokio::test]
async fn plugin_bearer_ends_with_its_pipe_or_profile() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let manager = test_manager(test_runtime_dir())?;
    let fixture = Fixture::new(URL, HostEnvironment::default(), false)?;
    let workspace = &fixture.workspace;
    let auth = manager.workspace_mcp_auth_context(workspace);
    let config = fixture.config()?;
    let entry = &config.servers[SERVER];
    let nonce = "3".repeat(64);
    for profile_change in [false, true] {
        let binding = review(auth.as_ref(), SERVER, entry).unwrap().binding;
        let grant = || {
            manager.set_workspace_plugin_bearer(
                workspace,
                SERVER,
                entry,
                &binding,
                &nonce,
                "fixture".to_owned(),
            )
        };
        assert!(grant());
        if profile_change {
            let mut next = manager.read_config().clone();
            next.account_profile = Some("new-profile".into());
            manager.reload_config(next).await?;
        } else {
            manager.clear_workspace_plugin_bearers(workspace);
        }
        assert!(auth.plugin_mcp_generation(SERVER, &binding).is_none());
        assert!(!grant());
        let current = review(auth.as_ref(), SERVER, entry).unwrap();
        assert!(!current.active);
        assert_ne!(current.binding, binding);
    }
    Ok(())
}

#[tokio::test]
async fn plugin_bearer_uses_only_its_grant_and_drops_a_revoked_reply() -> Result<()> {
    use crate::mcp::call_tool_unlocked;
    use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};
    codewhale_release::tls::ensure_rustls_crypto_provider();
    let _env = crate::test_support::lock_test_env();
    let manager = test_manager(test_runtime_dir())?;
    let server = MockServer::start().await;
    let url = format!("{}/mcp", server.uri());
    let fixture = Fixture::new(&url, HostEnvironment::default(), false)?;
    let workspace = &fixture.workspace;
    let config = fixture.config()?;
    let entry = &config.servers[SERVER];
    let auth = manager.workspace_mcp_auth_context(workspace);
    let review = review(auth.as_ref(), SERVER, entry).unwrap();
    let binding = review.binding;
    let nonce = "4".repeat(64);
    assert!(manager.set_workspace_mcp_bearer(workspace, SERVER, &url, ENV, Some("global".into())));
    let pool = || {
        McpPool::new_with_auth_context(config.clone(), auth.clone())
            .with_backend(codewhale_config::McpBackend::Rust)
    };
    assert!(pool().get_or_connect(SERVER).await.is_err());
    assert!(server.received_requests().await.unwrap().is_empty());
    assert!(manager.set_workspace_plugin_bearer(
        workspace,
        SERVER,
        entry,
        &binding,
        &nonce,
        "private".into()
    ));
    let owner = manager.clone();
    let directory = workspace.clone();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(405))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(move |req: &Request| {
            assert_eq!(req.headers["authorization"], "Bearer private");
            let frame = req.body_json::<Value>().unwrap();
            let result = match frame["method"].as_str() {
                Some("initialize") => json!({
                    "protocolVersion":"2025-06-18",
                    "serverInfo":{"name":"fixture","version":"1"},
                    "capabilities":{"tools":{}}
                }),
                Some("notifications/initialized") => return ResponseTemplate::new(202),
                Some("tools/list") => json!({
                    "tools":[{"name":"lookup","description":"fixture","inputSchema":{"type":"object"}}]
                }),
                Some("tools/call") => {
                    assert!(owner.revoke_workspace_plugin_bearer(&directory, SERVER, &url, &binding, &nonce));
                    json!({"content":[{"type":"text","text":"discarded result"}]})
                }
                _ => return ResponseTemplate::new(400),
            };
            ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc":"2.0","id":frame["id"],"result":result
            }))
        })
        .mount(&server)
        .await;
    let active = tokio::sync::Mutex::new(pool());
    active.lock().await.get_or_connect(SERVER).await?;
    let error = call_tool_unlocked(
        &active,
        &format!("mcp_{SERVER}_lookup"),
        json!({}),
        &[],
        None,
        |_| Ok(()),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("access changed"), "{error}");
    assert!(!error.contains("discarded result"));
    assert!(active.lock().await.resolved_tool_servers().is_empty());
    let calls = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|req| {
            req.body_json::<Value>()
                .is_ok_and(|v| v["method"] == "tools/call")
        })
        .count();
    assert_eq!(calls, 1);
    Ok(())
}

#[tokio::test]
async fn plugin_bearer_rechecks_local_owner_without_a_desktop_poll() -> Result<()> {
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use codewhale_secrets::account::{
        ACCOUNT_API_BASE_ENV, AccountAuthBundle, AccountSession, AccountSessionStore, AccountUser,
        secure_account_session_secrets,
    };
    let _lock = lock_test_env();
    let fixture = Fixture::new(URL, HostEnvironment::default(), false)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", fixture.root.path());
    let api = "http://127.0.0.1:9";
    let _api = EnvVarGuard::set(ACCOUNT_API_BASE_ENV, api);
    let manager = test_manager(test_runtime_dir())?;
    let mut profile = manager.read_config().clone();
    profile.account_profile = Some("local-qa".into());
    manager.reload_config(profile).await?;
    let store = AccountSessionStore::new(secure_account_session_secrets()?, Some("local-qa"), api);
    let login = |account: &str, session: &str, access: &str| {
        store.with_transaction(|tx| {
            tx.replace(AccountAuthBundle {
                token_type: "Bearer".into(),
                access_token: access.into(),
                refresh_token: "synthetic-refresh".into(),
                user: Some(AccountUser {
                    id: account.into(),
                    ..Default::default()
                }),
                session: Some(AccountSession {
                    id: session.into(),
                    ..Default::default()
                }),
            })
        })
    };
    let logout = || -> Result<()> {
        store.with_transaction(|tx| {
            tx.clear();
            Ok(())
        })
    };
    let workspace = &fixture.workspace;
    let auth = manager.workspace_mcp_auth_context(workspace);
    let config = fixture.config()?;
    let entry = &config.servers[SERVER];
    let grant = |nonce: &str| {
        let binding = review(auth.as_ref(), SERVER, entry).unwrap().binding;
        assert!(manager.set_workspace_plugin_bearer(
            workspace,
            SERVER,
            entry,
            &binding,
            &nonce.repeat(64),
            "fixture".into()
        ));
        binding
    };
    let guest = grant("1");
    login("ocean", "session-one", "access-one")?;
    assert!(auth.plugin_mcp_bearer(SERVER, &guest).is_none());
    let signed_in = grant("2");
    login("ocean", "session-one", "access-renewed")?;
    assert!(auth.plugin_mcp_bearer(SERVER, &signed_in).is_some());
    login("ocean", "session-two", "access-two")?;
    assert!(auth.plugin_mcp_bearer(SERVER, &signed_in).is_none());
    let other_session = grant("3");
    login("whale", "session-two", "access-three")?;
    assert!(auth.plugin_mcp_generation(SERVER, &other_session).is_none());
    let new_account = grant("4");
    logout()?;
    assert!(auth.plugin_mcp_bearer(SERVER, &new_account).is_none());
    let signed_out = grant("5");
    login("whale", "session-three", "access-four")?;
    logout()?;
    assert!(auth.plugin_mcp_bearer(SERVER, &signed_out).is_none());
    assert!(!review(auth.as_ref(), SERVER, entry).unwrap().active);
    Ok(())
}

#[tokio::test]
async fn plugin_bearer_only_retires_the_rejected_tool_grant_across_pools() -> Result<()> {
    use crate::mcp::call_tool_unlocked;
    use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};

    let _env = crate::test_support::lock_test_env();
    codewhale_release::tls::ensure_rustls_crypto_provider();
    let manager = test_manager(test_runtime_dir())?;
    let server = MockServer::start().await;
    let url = format!("{}/mcp", server.uri());
    let fixture = Fixture::new(&url, HostEnvironment::default(), false)?;
    let workspace = &fixture.workspace;
    let auth = manager.workspace_mcp_auth_context(workspace);
    let config = fixture.config()?;
    let entry = &config.servers[SERVER];
    let binding = review(auth.as_ref(), SERVER, entry).unwrap().binding;
    let install = |nonce: &str| {
        assert!(manager.set_workspace_plugin_bearer(
            workspace,
            SERVER,
            entry,
            &binding,
            &nonce.repeat(64),
            "private".into(),
        ));
        auth.plugin_mcp_generation(SERVER, &binding).unwrap()
    };
    let original = install("1");
    assert!(manager.set_workspace_mcp_bearer(workspace, SERVER, &url, ENV, Some("global".into())));
    let reject = Arc::new(parking_lot::Mutex::new(("", 200_u16)));
    let target = reject.clone();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(405))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(move |req: &Request| {
            assert_eq!(req.headers["authorization"], "Bearer private");
            let frame = req.body_json::<Value>().unwrap();
            let (reject_method, status) = *target.lock();
            let method = frame["method"].as_str().unwrap();
            if method == reject_method {
                return ResponseTemplate::new(status);
            }
            let result = match method {
                "initialize" => json!({
                    "protocolVersion":"2025-06-18",
                    "serverInfo":{"name":"fixture","version":"1"},
                    "capabilities":{"tools":{}}
                }),
                "notifications/initialized" => return ResponseTemplate::new(202),
                "tools/list" => json!({
                    "tools":[{"name":"lookup","description":"fixture","inputSchema":{"type":"object"}}]
                }),
                _ => return ResponseTemplate::new(400),
            };
            ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc":"2.0","id":frame["id"],"result":result
            }))
        })
        .mount(&server)
        .await;
    let pool = || {
        McpPool::new_with_auth_context(config.clone(), auth.clone())
            .with_backend(codewhale_config::McpBackend::Rust)
    };
    for method in ["initialize", "tools/list"] {
        *reject.lock() = (method, 401);
        assert!(pool().get_or_connect(SERVER).await.is_err());
        assert_eq!(auth.plugin_mcp_generation(SERVER, &binding), Some(original));
    }
    *reject.lock() = ("tools/call", 403);
    let mut management = pool();
    management.get_or_connect(SERVER).await?;
    for status in [403, 503, 401] {
        let chat = tokio::sync::Mutex::new(pool());
        chat.lock().await.get_or_connect(SERVER).await?;
        *reject.lock() = ("tools/call", status);
        let call = call_tool_unlocked(
            &chat,
            &format!("mcp_{SERVER}_lookup"),
            json!({}),
            &[],
            None,
            |_| Ok(()),
        )
        .await;
        assert!(call.is_err());
        assert_eq!(
            auth.plugin_mcp_generation(SERVER, &binding),
            (status != 401).then_some(original)
        );
        assert_eq!(management.connected_servers().is_empty(), status == 401);
        assert_eq!(management.resolved_tool_servers().is_empty(), status == 401);
    }
    assert!(!review(auth.as_ref(), SERVER, entry).unwrap().active);
    assert!(auth.mcp_bearer_generation(SERVER, &url, ENV).is_some());
    let replacement = install("2");
    assert_ne!(replacement, original);
    auth.reject_plugin_mcp_bearer(SERVER, &binding, original);
    auth.reject_plugin_mcp_bearer("other", &binding, replacement);
    auth.reject_plugin_mcp_bearer(SERVER, "other", replacement);
    assert_eq!(
        auth.plugin_mcp_generation(SERVER, &binding),
        Some(replacement)
    );
    Ok(())
}
