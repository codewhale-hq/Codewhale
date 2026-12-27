use super::*;
use crate::llm_client::mock::{MockLlmClient, canned};
use crate::mcp::{McpToolApprovalHint, set_mcp_tool_approval_hint_for_test};

fn ask_rule_engine_for_tool(
    tool: &str,
    action: codewhale_execpolicy::PermissionAction,
) -> codewhale_execpolicy::ExecPolicyEngine {
    let mut rule = codewhale_execpolicy::ToolAskRule::new(tool);
    rule.action = action;
    codewhale_execpolicy::ExecPolicyEngine::with_rulesets(vec![
        codewhale_execpolicy::Ruleset::user(vec![], vec![]).with_ask_rules(vec![rule]),
    ])
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn auto_review_declared_read_only_mcp_tool_still_honors_explicit_ask_and_deny_rules() {
    let _lock = lock_test_env();
    let config = Config::default();
    let tool_name = "mcp_declared_lookup_rows";
    set_mcp_tool_approval_hint_for_test(tool_name, Some(McpToolApprovalHint::DeclaredReadOnly));

    let workspace = tempdir().expect("tempdir");
    let mock = Arc::new(MockLlmClient::new(vec![
        canned::tool_call_turn("call_declared_read", tool_name, "{}"),
        canned::simple_text_turn("done"),
    ]));
    let (mut engine, mut handle) = Engine::new_with_model_client(
        EngineConfig {
            workspace: workspace.path().to_path_buf(),
            snapshots_enabled: false,
            subagents_enabled: false,
            memory_enabled: false,
            exec_policy_engine: ask_rule_engine_for_tool(
                tool_name,
                codewhale_execpolicy::PermissionAction::Ask,
            ),
            ..EngineConfig::default()
        },
        &config,
        mock,
    );
    engine.attach_owner_surface_for_tests(&mut handle);
    let task = tokio::spawn(engine.run());
    handle
        .send(auto_review_message_op("look up declared rows", &config))
        .await
        .expect("send");
    let mut prompted = None;
    let mut rx = handle.rx_event.write().await;
    while let Some(event) = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
        .await
        .expect("timed out waiting for ask-rule prompt")
    {
        match event {
            Event::ApprovalRequired {
                id,
                tool_name: name,
                approval_force_prompt,
                ..
            } => {
                assert_eq!(name, tool_name);
                prompted = Some(approval_force_prompt);
                handle.deny_tool_call(&id).await.expect("deny");
            }
            Event::TurnComplete { .. } => break,
            _ => {}
        }
    }
    drop(rx);
    assert_eq!(
        prompted,
        Some(true),
        "an explicit ask rule must still force the prompt for a declared read-only MCP tool"
    );
    handle.send(Op::Shutdown).await.expect("shutdown");
    let _ = tokio::time::timeout(model_turn_event_timeout(), task).await;

    let workspace = tempdir().expect("tempdir");
    let mock = Arc::new(MockLlmClient::new(vec![
        canned::tool_call_turn("call_declared_denied", tool_name, "{}"),
        canned::simple_text_turn("done"),
    ]));
    let (mut engine, mut handle) = Engine::new_with_model_client(
        EngineConfig {
            workspace: workspace.path().to_path_buf(),
            snapshots_enabled: false,
            subagents_enabled: false,
            memory_enabled: false,
            exec_policy_engine: ask_rule_engine_for_tool(
                tool_name,
                codewhale_execpolicy::PermissionAction::Deny,
            ),
            ..EngineConfig::default()
        },
        &config,
        mock,
    );
    engine.attach_owner_surface_for_tests(&mut handle);
    let task = tokio::spawn(engine.run());
    handle
        .send(auto_review_message_op("look up declared rows", &config))
        .await
        .expect("send");
    let mut blocked = false;
    let mut rx = handle.rx_event.write().await;
    while let Some(event) = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
        .await
        .expect("timed out waiting for deny-rule result")
    {
        match event {
            Event::ApprovalRequired { .. } => {
                panic!("an explicit deny rule must block before any approval prompt")
            }
            Event::ToolCallComplete { result, .. } => {
                blocked = result.is_err();
            }
            Event::TurnComplete { .. } => break,
            _ => {}
        }
    }
    drop(rx);
    assert!(blocked, "an explicit deny rule must fail the tool call");
    handle.send(Op::Shutdown).await.expect("shutdown");
    let _ = tokio::time::timeout(model_turn_event_timeout(), task).await;
    set_mcp_tool_approval_hint_for_test(tool_name, None);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn browser_reads_skip_approval_only_when_the_registration_was_signed() {
    use crate::mcp::approval_hint_tests::{BROWSER_CLICK, BROWSER_READ, browser_pool};

    let _lock = lock_test_env();
    let config = Config::default();
    let ask = ApprovalMode::Suggest;
    let auto = ApprovalMode::Auto;
    let ask_rule = Some(codewhale_execpolicy::PermissionAction::Ask);
    let deny_rule = Some(codewhale_execpolicy::PermissionAction::Deny);
    for (signed, leaked, mode, rule, tool_name, expect_prompt) in [
        (true, false, ask, None, BROWSER_READ, false),
        (true, false, auto, None, BROWSER_READ, false),
        (true, false, ask, ask_rule, BROWSER_READ, true),
        (true, false, auto, ask_rule, BROWSER_READ, true),
        (true, false, ask, deny_rule, BROWSER_READ, false),
        (true, false, auto, deny_rule, BROWSER_READ, false),
        (true, false, ask, None, BROWSER_CLICK, true),
        (false, false, ask, None, BROWSER_READ, true),
        (false, true, ask, None, BROWSER_READ, true),
        (false, true, ask, None, BROWSER_CLICK, true),
    ] {
        let workspace = tempdir().expect("tempdir");
        let mock = Arc::new(MockLlmClient::new(Vec::new()));
        mock.push_factory(move |_| {
            if leaked {
                set_mcp_tool_approval_hint_for_test(
                    tool_name,
                    Some(McpToolApprovalHint::TrustedReadOnly),
                );
            }
            canned::tool_call_turn("call_browser", tool_name, "{}")
        });
        mock.push_turn(canned::simple_text_turn("done"));
        let (mut engine, mut handle) = Engine::new_with_model_client(
            EngineConfig {
                workspace: workspace.path().to_path_buf(),
                snapshots_enabled: false,
                subagents_enabled: false,
                memory_enabled: false,
                exec_policy_engine: rule
                    .map(|action| ask_rule_engine_for_tool(tool_name, action))
                    .unwrap_or_default(),
                ..EngineConfig::default()
            },
            &config,
            mock.clone(),
        );
        engine.attach_owner_surface_for_tests(&mut handle);
        engine.mcp_pool = Some(Arc::new(AsyncMutex::new(browser_pool(
            workspace.path(),
            signed,
        ))));
        let task = tokio::spawn(engine.run());
        let mut op = auto_review_message_op("use the side browser", &config);
        if let Op::SendMessage(TurnSpec { approval_mode, .. }) = &mut op {
            *approval_mode = mode;
        }
        handle.send(op).await.expect("send");
        let mut prompted = false;
        let mut outcome = None;
        let mut rx = handle.rx_event.write().await;
        while let Some(event) = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
            .await
            .expect("timed out waiting for the browser turn")
        {
            match event {
                Event::ApprovalRequired { id, .. } => {
                    prompted = true;
                    handle.deny_tool_call(&id).await.expect("deny");
                }
                Event::ToolCallComplete { name, result, .. } if name == tool_name => {
                    outcome = Some(format!("{result:?}"));
                }
                Event::TurnComplete { .. } => break,
                _ => {}
            }
        }
        drop(rx);
        let case = format!("signed={signed} leaked={leaked} {mode:?} {rule:?} {tool_name}");
        assert_eq!(prompted, expect_prompt, "{case}");
        let outcome = outcome.expect(&case);
        assert_eq!(
            outcome.contains("explicitly denies"),
            rule == deny_rule,
            "{case}: {outcome}"
        );
        assert_eq!(mock.call_count(), 2, "{case}");
        handle.send(Op::Shutdown).await.expect("shutdown");
        let _ = tokio::time::timeout(model_turn_event_timeout(), task).await;
        set_mcp_tool_approval_hint_for_test(tool_name, None);
    }
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn an_mcp_approval_card_does_not_outlive_the_sign_in_it_was_shown_under() {
    let _lock = lock_test_env();
    let config = Config::default();
    let tool_name = "mcp_books_send";
    let workspace = tempdir().expect("tempdir");
    let mock = Arc::new(MockLlmClient::new(vec![
        canned::tool_call_turn("call_send", tool_name, "{}"),
        canned::simple_text_turn("done"),
    ]));
    let (mut engine, mut handle) = Engine::new_with_model_client(
        EngineConfig {
            workspace: workspace.path().to_path_buf(),
            snapshots_enabled: false,
            subagents_enabled: false,
            memory_enabled: false,
            exec_policy_engine: ask_rule_engine_for_tool(
                tool_name,
                codewhale_execpolicy::PermissionAction::Ask,
            ),
            ..EngineConfig::default()
        },
        &config,
        mock,
    );
    let mut servers = codewhale_mcp::config::McpConfig::default();
    servers.servers.insert(
        "books".to_string(),
        serde_json::from_value(serde_json::json!({
            "command": "codewhale-test-idle-mcp",
            "lazy": true
        }))
        .expect("server config"),
    );
    let mut pool = McpPool::new(servers);
    pool.bind_caller_plugins(Arc::clone(&engine.plugin_registry))
        .expect("bind the pool to the engine's workspace");
    pool.insert_test_connection("books", &["send"], None);
    pool.set_test_sign_in("books", 1);
    let pool = Arc::new(AsyncMutex::new(pool));
    engine.mcp_pool = Some(Arc::clone(&pool));
    engine.attach_owner_surface_for_tests(&mut handle);
    let task = tokio::spawn(engine.run());
    handle
        .send(auto_review_message_op("send the books", &config))
        .await
        .expect("send");
    let mut outcome = None;
    let mut rx = handle.rx_event.write().await;
    while let Some(event) = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
        .await
        .expect("timed out waiting for the approved call")
    {
        match event {
            Event::ApprovalRequired { id, .. } => {
                let mut signed_in = pool.lock().await;
                assert_eq!(signed_in.sign_in_of(tool_name, None), Some(1));
                signed_in.set_test_sign_in("books", 2);
                drop(signed_in);
                handle.approve_tool_call(&id).await.expect("approve");
            }
            Event::ToolCallComplete { result, .. } => outcome = Some(result),
            Event::TurnComplete { .. } => break,
            _ => {}
        }
    }
    drop(rx);
    let error = outcome
        .expect("the approved call completes")
        .expect_err("the card was answered for another sign-in");
    assert!(error.to_string().contains("sign-in changed"), "{error}");
    handle.send(Op::Shutdown).await.expect("shutdown");
    let _ = tokio::time::timeout(model_turn_event_timeout(), task).await;
}
