use super::*;

#[tokio::test]
async fn workspace_mcp_bearers_retain_scope_and_revoke_across_live_contexts() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let first = Path::new("one");
    let second = Path::new("two");
    let url = "https://example.invalid/mcp";
    let env = "CW_TEST_PRIVATE_BEARER";
    let a = manager.workspace_mcp_auth_context(first);
    let b = manager.workspace_mcp_auth_context(second);
    assert!(Arc::ptr_eq(
        &a,
        &manager.clone().workspace_mcp_auth_context(first)
    ));
    assert!(!Arc::ptr_eq(&a, &b));
    manager.set_workspace_mcp_bearer(first, "service", url, env, Some("one".into()));
    assert_eq!(
        a.mcp_bearer("service", url, env)
            .map(|(_, token)| token)
            .as_deref(),
        Some("one")
    );
    assert_eq!(a.env(env), manager.mcp_auth_context().env(env));
    assert_eq!(a.mcp_bearer("other", url, env), None);
    assert_eq!(a.mcp_bearer("service", url, "OTHER"), None);
    assert_eq!(
        a.mcp_bearer("service", "https://example.invalid/other", env),
        None
    );
    assert_eq!(b.mcp_bearer("service", url, env), None);
    manager.set_workspace_mcp_bearer(first, "service", url, "NEW", Some("new".into()));
    assert_eq!(a.mcp_bearer("service", url, env), None);
    assert_eq!(
        a.mcp_bearer("service", url, "NEW")
            .map(|(_, token)| token)
            .as_deref(),
        Some("new")
    );
    assert!(manager.set_workspace_mcp_bearer(first, "service", "", "", None));
    assert_eq!(a.mcp_bearer("service", url, "NEW"), None);
    for workspace in [first, second] {
        manager.set_workspace_mcp_bearer(workspace, "service", url, env, Some("grant".into()));
        manager.set_workspace_mcp_bearer(workspace, "other", url, env, Some("keep".into()));
    }
    manager.clone().clear_global_mcp_bearers("service");
    for context in [&a, &b] {
        assert_eq!(context.mcp_bearer("service", url, env), None);
        assert_eq!(
            context
                .mcp_bearer("other", url, env)
                .map(|(_, token)| token)
                .as_deref(),
            Some("keep")
        );
    }
    let mut acp = manager.clone();
    acp.host_profile = crate::core::engine::EngineHostProfile::Acp;
    assert!(!acp.set_workspace_mcp_bearer(first, "service", url, env, Some("no".into())));
    assert!(Arc::ptr_eq(
        &acp.workspace_mcp_auth_context(first),
        &manager.mcp_auth_context()
    ));
    assert!(!acp.set_workspace_mcp_bearer(first, "other", "", "", None));
    assert_eq!(a.mcp_bearer("other", url, env), None);
    let mut config = manager.read_config().clone();
    config.runtime_chat_isolated = true;
    manager.reload_config(config).await?;
    assert_eq!(b.mcp_bearer("other", url, env), None);
    assert!(!manager.set_workspace_mcp_bearer(first, "service", url, env, Some("no".into())));
    assert!(Arc::ptr_eq(
        &manager.workspace_mcp_auth_context(first),
        &manager.mcp_auth_context()
    ));
    Ok(())
}

#[tokio::test]
async fn workspace_mcp_rotation_retires_sessions_and_tool_lists_in_every_pool() -> Result<()> {
    use crate::mcp::McpPool;
    use codewhale_config::McpBackend;
    use codewhale_mcp::config::McpConfig;
    use serde_json::{Value, json};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};

    codewhale_release::tls::ensure_rustls_crypto_provider();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(405))
        .mount(&server)
        .await;
    Mock::given(method("POST")).respond_with(|request: &Request| {
        let Ok(frame) = request.body_json::<Value>() else {
            return ResponseTemplate::new(400);
        };
        let account = match request.headers.get("authorization").and_then(|v| v.to_str().ok()) {
            Some("Bearer first") => "one",
            Some("Bearer second") => "two",
            _ => return ResponseTemplate::new(401),
        };
        let session = request.headers.get("mcp-session-id").and_then(|v| v.to_str().ok());
        let result = match frame["method"].as_str() {
            Some("initialize") if session.is_none() => json!({
                "protocolVersion":"2025-06-18",
                "serverInfo":{"name":"fixture","version":"1"},
                "capabilities":{"tools":{}}
            }),
            Some("notifications/initialized") if session == Some(account) => return ResponseTemplate::new(202),
            Some("tools/list") if session == Some(account) => json!({
                "tools":[{"name":account, "description":"fixture", "inputSchema":{"type":"object"}}]
            }),
            _ => return ResponseTemplate::new(403),
        };
        ResponseTemplate::new(200).insert_header("mcp-session-id",account)
            .set_body_json(json!({"jsonrpc":"2.0","id":frame["id"],"result":result}))
    }).mount(&server).await;
    let manager = test_manager(test_runtime_dir())?;
    let workspace = Path::new("one");
    let url = format!("{}/mcp", server.uri());
    let env = "CW_TEST_PRIVATE_BEARER_ROTATION";
    let mut config = McpConfig::default();
    config.servers.insert(
        "service".into(),
        serde_json::from_value(json!({
            "url":url, "bearer_token_env_var":env
        }))?,
    );
    let pool = || {
        McpPool::new_with_auth_context(
            config.clone(),
            manager.workspace_mcp_auth_context(workspace),
        )
        .with_backend(McpBackend::Rust)
    };
    let mut pools = [pool(), pool()];
    for (token, tool) in [("first", "one"), ("second", "two")] {
        assert!(manager.set_workspace_mcp_bearer(
            workspace,
            "service",
            &url,
            env,
            Some(token.into())
        ));
        for pool in &mut pools {
            assert!(pool.connected_servers().is_empty());
            assert!(pool.resolved_tool_servers().is_empty());
            let connection = pool.get_or_connect("service").await?;
            assert_eq!(connection.tools()[0].name, tool);
            assert_eq!(pool.resolved_tool_servers().len(), 1);
        }
    }
    manager.clear_global_mcp_bearers("service");
    for pool in &mut pools {
        assert!(pool.connected_servers().is_empty());
        assert!(pool.resolved_tool_servers().is_empty());
        assert!(pool.get_or_connect("service").await.is_err());
        assert!(pool.resolved_tool_servers().is_empty());
    }
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r
                .body_json::<Value>()
                .is_ok_and(|body| body["method"] == "initialize"))
            .count(),
        4
    );
    Ok(())
}

#[tokio::test]
async fn workspace_mcp_in_flight_replies_follow_the_dispatching_grant() -> Result<()> {
    use crate::mcp::{McpPool, call_tool_unlocked};
    use codewhale_config::McpBackend;
    use codewhale_mcp::config::McpConfig;
    use serde_json::{Value, json};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};

    codewhale_release::tls::ensure_rustls_crypto_provider();
    let manager = test_manager(test_runtime_dir())?;
    let workspace = Path::new("project");
    let server = MockServer::start().await;
    let url = format!("{}/mcp", server.uri());
    let env = "CW_TEST_GRANT_RESPONSE";
    let credentials = manager.clone();
    let target = url.clone();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(405))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(move |request: &Request| {
            let frame = request.body_json::<Value>().unwrap();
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
                    let token = request.headers["authorization"].to_str().unwrap();
                    let action = frame["params"]["arguments"]["action"].as_str().unwrap();
                    match action {
                        "switch" => {
                            assert_eq!(token, "Bearer first");
                            assert!(credentials.set_workspace_mcp_bearer(
                                workspace, "service", &target, env, Some("second".into())
                            ));
                        }
                        "disconnect" => {
                            assert_eq!(token, "Bearer second");
                            credentials.clear_global_mcp_bearers("service");
                            return ResponseTemplate::new(200).set_body_json(json!({
                                "jsonrpc":"2.0","id":frame["id"],
                                "error":{"code":-32000,"message":"private second account detail"}
                            }));
                        }
                        "read" => assert_eq!(token, "Bearer second"),
                        _ => return ResponseTemplate::new(400),
                    }
                    json!({"content":[{"type":"text","text":format!("private {action} result")}]})
                }
                _ => return ResponseTemplate::new(405),
            };
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc":"2.0","id":frame["id"],"result":result}))
        })
        .mount(&server)
        .await;
    let mut config = McpConfig::default();
    config.servers.insert(
        "service".into(),
        serde_json::from_value(json!({"url":url, "bearer_token_env_var":env}))?,
    );
    let pool = tokio::sync::Mutex::new(
        McpPool::new_with_auth_context(config, manager.workspace_mcp_auth_context(workspace))
            .with_backend(McpBackend::Rust),
    );
    assert!(manager.set_workspace_mcp_bearer(
        workspace,
        "service",
        &url,
        env,
        Some("first".into())
    ));
    for action in ["switch", "read", "disconnect"] {
        pool.lock().await.get_or_connect("service").await?;
        let reply = call_tool_unlocked(
            &pool,
            "mcp_service_lookup",
            json!({"action":action}),
            &[],
            None,
            |_| Ok(()),
        )
        .await;
        if action == "read" {
            assert_eq!(reply?["content"][0]["text"], "private read result");
        } else {
            let error = reply.unwrap_err().to_string();
            assert!(error.contains("access changed"), "{error}");
            assert!(!error.contains("private"));
            assert!(pool.lock().await.resolved_tool_servers().is_empty());
        }
    }
    let calls = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| {
            request
                .body_json::<Value>()
                .is_ok_and(|body| body["method"] == "tools/call")
        })
        .count();
    assert_eq!(calls, 3);
    Ok(())
}

mod plugin_bearer;
