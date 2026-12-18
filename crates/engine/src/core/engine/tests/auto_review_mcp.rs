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
