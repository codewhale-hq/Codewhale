use super::{RuntimeApiState, mcp_management_config};
use sha2::{Digest, Sha256};
use std::io::{BufRead, Read, Write};
use std::sync::Weak;

const PREFIX: &str = "codewhale-connector-pipe-v1";
const LIMIT: u64 = 16 * 1024;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Delivery {
    id: String,
    workspace: std::path::PathBuf,
    server: String,
    url: String,
    revision: String,
    token: Option<String>,
    plugin_binding: Option<String>,
    plugin_lease: Option<String>,
}

pub(super) fn requested() -> bool {
    std::env::var("CODEWHALE_DESKTOP_CONNECTOR_PIPE").as_deref() == Ok("1")
        && std::env::var("CODEWHALE_DESKTOP_CONNECTORS").as_deref() == Ok("1")
}

pub(super) fn clear(state: &RuntimeApiState, server: &str) {
    state
        .runtime_threads
        .set_workspace_mcp_bearer(&state.workspace, server, "", "", None);
}

pub(super) fn env_name(server: &str) -> String {
    use std::fmt::Write as _;
    let mut name = String::from("CODEWHALE_MCP_TOKEN_");
    for byte in &Sha256::digest(server.as_bytes())[..6] {
        write!(&mut name, "{byte:02X}").expect("writing to String");
    }
    name
}

pub(super) fn active(
    auth: &dyn codewhale_runtime::credentials::AuthContext,
    server: &str,
    entry: &codewhale_mcp::config::McpServerConfig,
) -> bool {
    let Some(url) = entry.url.as_deref() else {
        return false;
    };
    let env = env_name(server);
    eligible(entry, &env) && auth.mcp_bearer_generation(server, url, &env).is_some()
}

fn selected_profile(state: &RuntimeApiState) -> bool {
    let config = state.config.read();
    !config.session_provider_keys_only && config.account_profile == state.config_profile
}

pub(super) fn describe(
    state: &RuntimeApiState,
    detail: &mut super::McpServerDetail,
    entry: &codewhale_mcp::config::McpServerConfig,
) {
    if detail.writable && detail.desktop_bearer {
        let auth = state
            .runtime_threads
            .workspace_mcp_auth_context(&state.workspace);
        detail.desktop_bearer_active = active(auth.as_ref(), &detail.name, entry);
    } else if detail.origin == "plugin" && requested() && selected_profile(state) {
        let auth = state
            .runtime_threads
            .workspace_mcp_auth_context(&state.workspace);
        detail.plugin_bearer =
            codewhale_engine::mcp::plugin_bearer::review(auth.as_ref(), &detail.name, entry);
    }
}

fn accepts(delivery: &Delivery, entry: &codewhale_mcp::config::McpServerConfig, env: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(&delivery.url) else {
        return false;
    };
    let secure = url.scheme() == "https"
        || (url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]")));
    secure
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && !delivery.url.contains('$')
        && delivery.token.as_ref().is_some_and(|value| {
            !value.is_empty() && value.len() <= 8192 && value.bytes().all(|b| b.is_ascii_graphic())
        })
        && entry.url.as_deref() == Some(delivery.url.as_str())
        && eligible(entry, env)
}

fn eligible(entry: &codewhale_mcp::config::McpServerConfig, env: &str) -> bool {
    entry.bearer_token_env_var.as_deref() == Some(env)
        && entry.is_enabled()
        && !entry.runtime_added
        && entry.reviewed_plugin.is_none()
        && entry.command.is_none()
        && entry.transport.is_none()
        && entry.env.is_empty()
        && entry.env_headers.is_empty()
        && entry.headers.is_empty()
        && entry.oauth.is_none()
        && entry.oauth_resource.is_none()
        && entry.scopes.is_empty()
}

fn apply(state: &RuntimeApiState, mut delivery: Delivery) -> bool {
    if delivery.workspace != state.workspace
        || delivery.server.is_empty()
        || (delivery.plugin_lease.is_some() && delivery.plugin_binding.is_none())
    {
        return false;
    }
    if let Some(binding) = delivery.plugin_binding.as_deref() {
        match (delivery.token.is_some(), delivery.plugin_lease.as_deref()) {
            (false, Some(lease)) => {
                return state.runtime_threads.revoke_workspace_plugin_bearer(
                    &state.workspace,
                    &delivery.server,
                    &delivery.url,
                    binding,
                    lease,
                );
            }
            (true, Some(_)) => {}
            _ => return false,
        }
    }
    let path = state.config.read().mcp_config_path();
    codewhale_config::with_config_write_lock(&path, |path| {
        state.workspace_scope.validate_sync()?;
        if codewhale_engine::mcp::read_config_revision(path)? != delivery.revision {
            return Ok(false);
        }
        if delivery.token.is_none() && delivery.plugin_binding.is_none() {
            clear(state, &delivery.server);
            return Ok(true);
        }
        let Ok((config, origins)) = mcp_management_config(state) else {
            return Ok(false);
        };
        let env = env_name(&delivery.server);
        let dynamic = state.workspace_scope.dynamic_servers.read();
        if dynamic.contains_key(&delivery.server) {
            return Ok(false);
        }
        if let Some(binding) = delivery.plugin_binding.as_deref() {
            let (Some(entry), Some(token)) =
                (config.servers.get(&delivery.server), delivery.token.take())
            else {
                return Ok(false);
            };
            if !selected_profile(state)
                || origins.get(&delivery.server) != Some(&"plugin")
                || entry.url.as_deref() != Some(delivery.url.as_str())
            {
                return Ok(false);
            }
            return Ok(state.runtime_threads.set_workspace_plugin_bearer(
                &state.workspace,
                &delivery.server,
                entry,
                binding,
                delivery.plugin_lease.as_deref().unwrap_or_default(),
                token,
            ));
        }
        if origins.get(&delivery.server) != Some(&"global")
            || !config
                .servers
                .get(&delivery.server)
                .is_some_and(|entry| accepts(&delivery, entry, &env))
        {
            return Ok(false);
        }
        let applied = state.runtime_threads.set_workspace_mcp_bearer(
            &state.workspace,
            &delivery.server,
            &delivery.url,
            &env,
            delivery.token.take(),
        );
        Ok(applied)
    })
    .unwrap_or(false)
}

fn receive(reader: &mut impl BufRead) -> Option<Delivery> {
    let mut data = Vec::new();
    let size = reader.take(LIMIT + 1).read_until(b'\n', &mut data).ok()?;
    if size as u64 > LIMIT || !data.ends_with(b"\n") {
        return None;
    }
    let delivery: Delivery = serde_json::from_slice(&data).ok()?;
    uuid::Uuid::parse_str(&delivery.id).ok()?;
    Some(delivery)
}

pub(super) fn start(owner: Weak<RuntimeApiState>) {
    if let Err(error) = std::thread::Builder::new()
        .name("desktop-connectors".into())
        .spawn(move || {
            let mut input = std::io::stdin().lock();
            let reply = |message: &str| -> std::io::Result<()> {
                let mut out = std::io::stdout().lock();
                writeln!(out, "{PREFIX} {message}")?;
                out.flush()
            };
            if reply("ready").is_err() {
                return;
            }
            let mut active = std::collections::HashSet::<String>::new();
            while let Some(delivery) = receive(&mut input) {
                let Some(state) = owner.upgrade() else { break };
                let id = delivery.id.clone();
                let server = delivery.server.clone();
                let set = delivery.token.is_some();
                let global = delivery.plugin_binding.is_none();
                let status = if apply(&state, delivery) {
                    if global {
                        if set {
                            active.insert(server);
                        } else {
                            active.remove(&server);
                        }
                    }
                    "ok"
                } else {
                    "rejected"
                };
                if reply(&format!("{id} {status}")).is_err() {
                    break;
                }
            }
            if let Some(state) = owner.upgrade() {
                state
                    .runtime_threads
                    .clear_workspace_plugin_bearers(&state.workspace);
                for server in active {
                    clear(&state, &server);
                }
            }
        })
    {
        tracing::warn!(%error, "Desktop connector channel could not start");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn frame() -> serde_json::Value {
        serde_json::json!({
            "id": "e028df80-c1d1-4f8d-b271-6d26a178293a", "workspace": "/project",
            "server": "github", "url": "https://fixture.example/mcp",
            "revision": "mcp-v1-absent", "token": "fixture"
        })
    }

    #[test]
    fn connector_delivery_requires_bounded_complete_records() {
        let value = frame();
        let text = format!("{value}\n");
        let mut stream = Cursor::new(text.repeat(2));
        assert!(receive(&mut stream).is_some());
        assert!(receive(&mut stream).is_some());
        assert!(receive(&mut stream).is_none());
        assert!(receive(&mut Cursor::new(value.to_string())).is_none());
        for (key, field) in [("id", "diagnostic\nok"), ("unknown", "x")] {
            let mut invalid = value.clone();
            invalid[key] = field.into();
            assert!(receive(&mut Cursor::new(format!("{invalid}\n"))).is_none());
        }
        let mut oversized = value;
        oversized["token"] = "x".repeat(LIMIT as usize).into();
        assert!(receive(&mut Cursor::new(format!("{oversized}\n"))).is_none());
    }

    #[test]
    fn plugin_bearer_delivery_distinguishes_install_and_revoke() {
        let binding = "a".repeat(64);
        let lease = "b".repeat(64);
        let mut value = frame();
        value["plugin_binding"] = binding.clone().into();
        value["plugin_lease"] = lease.clone().into();
        for token in [Some("fixture"), None] {
            value["token"] = serde_json::json!(token);
            let delivery = receive(&mut Cursor::new(format!("{value}\n"))).unwrap();
            assert_eq!(delivery.plugin_binding.as_deref(), Some(binding.as_str()));
            assert_eq!(delivery.plugin_lease.as_deref(), Some(lease.as_str()));
            assert_eq!(delivery.token.as_deref(), token);
        }
        value["plugin_lease"] = 42.into();
        assert!(receive(&mut Cursor::new(format!("{value}\n"))).is_none());
    }

    #[test]
    fn connector_delivery_distinguishes_cli_and_desktop_bearer_ownership() {
        let mut server = serde_json::from_value::<codewhale_mcp::config::McpServerConfig>(
            serde_json::json!({"url":"https://fixture.example/mcp","bearer_token_env_var":"CLI_TOKEN"}),
        ).unwrap();
        let detail = |server: &codewhale_mcp::config::McpServerConfig| {
            let row =
                super::super::McpServerDetail::from_config("github", server, false, String::new());
            assert!(row.has_bearer_token_env_var);
            row.desktop_bearer
        };
        assert!(!detail(&server));
        server.bearer_token_env_var = Some(env_name("github-team"));
        assert!(!detail(&server));
        server.bearer_token_env_var = Some(env_name("github"));
        assert!(detail(&server));
    }

    #[test]
    fn connector_delivery_reports_only_an_exact_active_grant() {
        struct Grant;
        impl codewhale_runtime::credentials::AuthContext for Grant {
            fn env(&self, _: &str) -> Option<String> {
                None
            }

            fn mcp_bearer_generation(&self, server: &str, url: &str, env: &str) -> Option<u64> {
                (server == "github"
                    && url == "https://fixture.example/mcp"
                    && env == env_name("github"))
                .then_some(7)
            }
        }
        let mut server = serde_json::from_value::<codewhale_mcp::config::McpServerConfig>(
            serde_json::json!({"url":"https://fixture.example/mcp","bearer_token_env_var":env_name("github")}),
        ).unwrap();
        assert!(active(&Grant, "github", &server));
        assert!(!active(&Grant, "other", &server));
        assert!(!active(
            &codewhale_runtime::credentials::context::ProcessAuthContext,
            "github",
            &server
        ));
        server.disabled = true;
        assert!(!active(&Grant, "github", &server));
        server.disabled = false;
        server.url = Some("https://fixture.example/other".to_owned());
        assert!(!active(&Grant, "github", &server));
    }

    #[test]
    fn connector_delivery_binds_to_one_enabled_http_target() {
        let mut delivery = serde_json::from_value::<Delivery>(frame()).unwrap();
        let env = env_name("github");
        assert_eq!(env, "CODEWHALE_MCP_TOKEN_C0B0109D9439");
        let mut server = serde_json::from_value::<codewhale_mcp::config::McpServerConfig>(
            serde_json::json!({"url":delivery.url,"bearer_token_env_var":env}),
        )
        .unwrap();
        assert!(accepts(&delivery, &server, &env));
        assert!(!accepts(&delivery, &server, "ANOTHER_VARIABLE"));
        server.transport = Some("sse".into());
        assert!(!accepts(&delivery, &server, &env));
        server.transport = None;
        server.disabled = true;
        assert!(!accepts(&delivery, &server, &env));
        server.disabled = false;
        for url in [
            "https://fixture.example/other",
            "http://fixture.example/mcp",
            "https://a:b@fixture.example/mcp",
            "https://fixture.example/${URL}",
        ] {
            delivery.url = url.into();
            assert!(!accepts(&delivery, &server, &env));
            if !url.ends_with("other") {
                server.url = Some(url.into());
                assert!(!accepts(&delivery, &server, &env));
            }
        }
        delivery.url = "http://127.0.0.1:4000/mcp".into();
        server.url = Some(delivery.url.clone());
        assert!(accepts(&delivery, &server, &env));
        for token in ["".to_string(), "x\nxx".into(), "x".repeat(8193)] {
            delivery.token = Some(token);
            assert!(!accepts(&delivery, &server, &env));
        }
    }
}
