use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use codewhale_account_cli::device_connector::ACCOUNT_CONNECTOR_URL;
use codewhale_mcp::config::McpServerConfig;
use codewhale_runtime::{credentials::AuthContext, runtime_control::owner_work};
use reqwest::{Request, Response, StatusCode, header};

use super::http_client::McpHttpAuth;

pub(crate) const SERVER: &str = "codewhale-account";
const UNAVAILABLE: &str = "Codewhale account connector access is unavailable. Check device sign-in and project MCP approval.";

pub(crate) fn validate_definition(name: &str, server: &McpServerConfig) -> Result<()> {
    if name != SERVER {
        return Ok(());
    }
    ensure!(
        server.url.as_deref() == Some(ACCOUNT_CONNECTOR_URL)
            && server.is_enabled()
            && !server.runtime_added
            && server.reviewed_plugin.is_none()
            && server.command.is_none()
            && server.cwd.is_none()
            && server.args.is_empty()
            && server.transport.is_none()
            && !server.allow_private_network
            && server.always_allow_tools.is_empty()
            && server.headers.is_empty()
            && server.env_headers.is_empty()
            && server.env.is_empty()
            && server.bearer_token_env_var.is_none()
            && server.oauth.is_none()
            && server.oauth_resource.is_none()
            && server.scopes.is_empty(),
        "{UNAVAILABLE}"
    );
    Ok(())
}

pub(super) async fn bind(context: &Arc<dyn AuthContext>, server: &McpServerConfig) -> Result<u64> {
    validate_definition(SERVER, server)?;
    let definition = serde_json::to_value(server)?;
    let context = Arc::clone(context);
    owner_work(move || {
        context
            .mcp_account_connector()
            .and_then(|grant| grant.bind(&definition))
            .context(UNAVAILABLE)
    })
    .await
}

pub(super) async fn check(context: &Arc<dyn AuthContext>, generation: Option<u64>) -> Result<()> {
    let generation = generation.context(UNAVAILABLE)?;
    let context = Arc::clone(context);
    owner_work(move || {
        let grant = context.mcp_account_connector().context(UNAVAILABLE)?;
        ensure!(grant.current(generation), "{UNAVAILABLE}");
        Ok(())
    })
    .await
}

pub(super) fn catalog_current(context: &Arc<dyn AuthContext>, generation: Option<u64>) -> bool {
    let Some(generation) = generation else {
        return false;
    };
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return context
            .mcp_account_connector()
            .is_some_and(|grant| grant.current(generation));
    };
    if runtime.runtime_flavor() != tokio::runtime::RuntimeFlavor::MultiThread {
        return false;
    }
    tokio::task::block_in_place(|| runtime.block_on(check(context, Some(generation))).is_ok())
}

pub(super) fn validate_target(request: &Request) -> Result<()> {
    ensure!(
        request.url().as_str() == ACCOUNT_CONNECTOR_URL
            && request.method() == reqwest::Method::POST
            && request.headers().keys().all(|name| matches!(
                name.as_str(),
                "accept"
                    | "content-type"
                    | "content-length"
                    | "mcp-session-id"
                    | "mcp-protocol-version"
                    | "mcp-method"
                    | "mcp-name"
            )),
        "{UNAVAILABLE}"
    );
    Ok(())
}

async fn authorize(auth: &McpHttpAuth, request: &mut Request) -> Result<u64> {
    validate_target(request)?;
    let generation = auth.workspace_generation.context(UNAVAILABLE)?;
    let context = Arc::clone(&auth.auth_context);
    let mut value = owner_work(move || {
        context
            .mcp_account_connector()
            .and_then(|grant| grant.authorization(generation, ACCOUNT_CONNECTOR_URL))
            .context(UNAVAILABLE)
    })
    .await?;
    ensure!(
        auth.auth_context
            .mcp_account_connector()
            .and_then(|grant| grant.generation())
            == Some(generation),
        "{UNAVAILABLE}"
    );
    value.set_sensitive(true);
    request.headers_mut().insert(header::AUTHORIZATION, value);
    Ok(generation)
}

pub(super) async fn dispatch(
    auth: &McpHttpAuth,
    send: impl AsyncFnOnce(Request) -> reqwest::Result<Response>,
    mut request: Request,
    validate: &mut (dyn FnMut() -> Result<()> + Send),
) -> Result<Response> {
    let generation = authorize(auth, &mut request).await?;
    validate()?;
    let response = send(request)
        .await
        .map_err(|_| anyhow::anyhow!(UNAVAILABLE))?;
    let grant = auth
        .auth_context
        .mcp_account_connector()
        .context(UNAVAILABLE)?;
    let status = response.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        grant.revoke(generation);
    }
    ensure!(status.is_success(), "{UNAVAILABLE}");
    check(&auth.auth_context, Some(generation)).await?;
    validate()?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_runtime::credentials::context::McpAccountConnector;
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Grant {
        active: AtomicBool,
        owner_matches: AtomicBool,
        change_during_issue: bool,
    }

    impl AuthContext for Grant {
        fn env(&self, _: &str) -> Option<String> {
            panic!("ambient credentials must never be consulted")
        }

        fn mcp_account_connector(&self) -> Option<&dyn McpAccountConnector> {
            Some(self)
        }
    }

    impl McpAccountConnector for Grant {
        fn bind(&self, definition: &Value) -> Option<u64> {
            assert_eq!(definition["url"], ACCOUNT_CONNECTOR_URL);
            self.generation()
        }

        fn generation(&self) -> Option<u64> {
            self.active.load(Ordering::SeqCst).then_some(12)
        }

        fn authorization(&self, generation: u64, target: &str) -> Option<header::HeaderValue> {
            assert_eq!(target, ACCOUNT_CONNECTOR_URL);
            if !self.current(generation) {
                return None;
            }
            if self.change_during_issue {
                self.revoke(generation);
            }
            Some(header::HeaderValue::from_static(
                "Bearer synthetic-connector-proof",
            ))
        }

        fn current(&self, generation: u64) -> bool {
            self.owner_matches.load(Ordering::SeqCst) && self.generation() == Some(generation)
        }

        fn revoke(&self, generation: u64) {
            if self.current(generation) {
                self.active.store(false, Ordering::SeqCst);
            }
        }
    }

    fn definition() -> McpServerConfig {
        serde_json::from_value(json!({"url": ACCOUNT_CONNECTOR_URL})).unwrap()
    }

    fn request() -> Request {
        Request::new(
            reqwest::Method::POST,
            ACCOUNT_CONNECTOR_URL.parse().unwrap(),
        )
    }

    fn reply(status: u16) -> Response {
        http::Response::builder()
            .status(status)
            .header("location", "https://example.invalid/redirect")
            .body("synthetic-private-body")
            .unwrap()
            .into()
    }

    fn auth_for(grant: Arc<Grant>) -> McpHttpAuth {
        McpHttpAuth::from_config_with_auth_context(SERVER, &definition(), None, grant)
    }

    fn cached_catalog() -> (Arc<Grant>, crate::mcp::McpPool) {
        let grant = Arc::new(Grant {
            active: true.into(),
            owner_matches: true.into(),
            change_during_issue: true,
        });
        let mut config = codewhale_mcp::config::McpConfig::default();
        config.servers.insert(SERVER.to_owned(), definition());
        let mut pool = crate::mcp::McpPool::new_with_auth_context(config, grant.clone());
        pool.insert_test_connection(SERVER, &["private_tool"], Some("private instructions"));
        let connection = pool.connections.get_mut(SERVER).unwrap();
        connection.workspace_generation = grant.generation();
        connection.config = definition();
        (grant, pool)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn account_connector_catalog_rechecks_owner_before_exposing_cached_descriptions() {
        let (grant, pool) = cached_catalog();
        let snapshot = || {
            crate::mcp::snapshot_from_config(
                std::path::Path::new("mcp.json"),
                true,
                false,
                &pool.config,
                Some((&pool, &Default::default())),
            )
        };
        assert_eq!(pool.all_tools().len(), 1);
        assert_eq!(snapshot().servers[0].tools.len(), 1);
        grant.owner_matches.store(false, Ordering::SeqCst);
        assert_eq!(grant.generation(), Some(12));
        assert!(pool.all_tools().is_empty());
        assert!(pool.all_operator_tools().is_empty());
        assert!(pool.resolved_tool_servers().is_empty());
        assert!(pool.model_server_instructions(|_| true).is_empty());
        let stale = snapshot();
        assert!(!stale.servers[0].connected);
        assert!(stale.servers[0].tools.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn account_connector_catalog_fails_closed_without_a_blocking_boundary() {
        let (_, mut pool) = cached_catalog();
        assert!(pool.all_tools().is_empty());
        pool.insert_test_connection("ordinary", &["visible"], None);
        assert_eq!(pool.all_tools().len(), 1);
        assert_eq!(pool.all_tools()[0].1.name, "visible");
    }

    #[test]
    fn account_connector_only_accepts_the_reserved_configuration_and_exact_post() {
        let definition = definition();
        assert!(validate_definition(SERVER, &definition).is_ok());
        assert!(!crate::mcp::oauth::server_supports_oauth_login(&definition));
        let mut cloud = definition.clone();
        cloud.bearer_token_env_var = Some("CODEWHALE_PLUGINS_TOKEN".into());
        assert!(validate_definition("codewhale-plugins", &cloud).is_ok());
        assert!(validate_definition(SERVER, &cloud).is_err());
        let grant = Grant {
            active: AtomicBool::new(true),
            owner_matches: true.into(),
            change_during_issue: false,
        };
        assert_eq!(
            McpHttpAuth::generation(&grant, "codewhale-plugins", &cloud),
            None
        );
        assert!(McpHttpAuth::generation(&grant, SERVER, &definition).is_some());
        let mut runtime = definition;
        runtime.runtime_added = true;
        assert!(validate_definition(SERVER, &runtime).is_err());
        for field in [
            json!({"url":format!("{ACCOUNT_CONNECTOR_URL}?a=1")}),
            json!({"command":"tool"}),
            json!({"transport":"sse"}),
            json!({"headers":{"X":"custom"}}),
            json!({"env_headers":{"X":"ENV"}}),
            json!({"bearer_token_env_var":"SECRET"}),
            json!({"oauth":{}}),
            json!({"scopes":["test"]}),
            json!({"allow_private_network":true}),
            json!({"always_allow_tools":["write"]}),
        ] {
            let mut config = json!({"url": ACCOUNT_CONNECTOR_URL});
            config
                .as_object_mut()
                .unwrap()
                .extend(field.as_object().unwrap().clone());
            assert!(validate_definition(SERVER, &serde_json::from_value(config).unwrap()).is_err());
        }
        let mut wrong = request();
        wrong.url_mut().set_query(Some("alternate"));
        assert!(validate_target(&wrong).is_err());
        let mut wrong = request();
        *wrong.method_mut() = reqwest::Method::GET;
        assert!(validate_target(&wrong).is_err());
        let mut wrong = request();
        wrong.headers_mut().insert(
            header::AUTHORIZATION,
            header::HeaderValue::from_static("other"),
        );
        assert!(validate_target(&wrong).is_err());
    }

    #[tokio::test]
    async fn account_connector_dispatch_is_sensitive_and_never_follows_redirects_or_replays() {
        let process: Arc<dyn AuthContext> =
            Arc::new(codewhale_runtime::credentials::context::ProcessAuthContext);
        assert!(bind(&process, &definition()).await.is_err());
        for status in [200, 301, 307, 401, 403, 503] {
            let grant = Arc::new(Grant {
                active: true.into(),
                owner_matches: true.into(),
                change_during_issue: false,
            });
            let auth = auth_for(grant.clone());
            assert_eq!(bind(&auth.auth_context, &definition()).await.unwrap(), 12);
            let result = dispatch(
                &auth,
                async |sent: Request| {
                    let value = &sent.headers()[header::AUTHORIZATION];
                    assert!(value.is_sensitive());
                    assert!(value == "Bearer synthetic-connector-proof");
                    assert!(!format!("{sent:?}").contains("synthetic-connector-proof"));
                    Ok(reply(status))
                },
                request(),
                &mut || Ok(()),
            )
            .await;
            assert_eq!(result.is_ok(), status == 200);
            assert_eq!(grant.current(12), !matches!(status, 401 | 403));
            if let Err(error) = result {
                assert_eq!(error.to_string(), UNAVAILABLE);
            }
        }
    }

    #[tokio::test]
    async fn account_connector_discards_changes_during_issuance_and_late_replies() {
        let grant = Arc::new(Grant {
            active: true.into(),
            owner_matches: true.into(),
            change_during_issue: true,
        });
        let auth = auth_for(grant);
        assert!(
            dispatch(
                &auth,
                async |_| panic!("stale proof dispatched"),
                request(),
                &mut || Ok(())
            )
            .await
            .is_err()
        );
        let grant = Arc::new(Grant {
            active: true.into(),
            owner_matches: true.into(),
            change_during_issue: false,
        });
        let auth = auth_for(grant.clone());
        let result = dispatch(
            &auth,
            async |_| {
                grant.revoke(12);
                Ok(reply(200))
            },
            request(),
            &mut || Ok(()),
        )
        .await;
        assert_eq!(result.unwrap_err().to_string(), UNAVAILABLE);
    }
}
