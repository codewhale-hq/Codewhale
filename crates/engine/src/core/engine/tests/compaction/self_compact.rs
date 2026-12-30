use super::*;
use crate::llm_client::mock::MockLlmClient;
use codewhale_models::MessageResponse;
use serde_json::json;

fn summary_reply(text: &str) -> MessageResponse {
    serde_json::from_value(json!({
        "id": "self-compact-summary",
        "type": "message",
        "role": "assistant",
        "model": "mock-model",
        "content": [{"type": "text", "text": text}],
        "usage": {"input_tokens": 800, "output_tokens": 120}
    }))
    .unwrap()
}

fn tool_history() -> Vec<Message> {
    let text = |role: Role, body: &str| Message {
        role,
        content: vec![ContentBlock::Text {
            text: body.to_string(),
            cache_control: None,
        }],
    };
    vec![
        text(
            Role::User,
            "CURRENT USER INSTRUCTION: keep this instruction",
        ),
        text(Role::Assistant, "Starting migration."),
        text(Role::User, "Read module A"),
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                execution_id: None,
                id: "call-a".into(),
                name: "read_file".into(),
                input: json!({"path": "src/a.rs"}),
                caller: None,
                thought_signature: None,
            }],
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                execution: None,
                execution_id: None,
                tool_use_id: "call-a".into(),
                content: "module A contents".into(),
                is_error: None,
                content_blocks: None,
            }],
        },
        text(Role::Assistant, "Module A read."),
        text(Role::User, "Read module B"),
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                execution_id: None,
                id: "call-b".into(),
                name: "read_file".into(),
                input: json!({"path": "src/b.rs"}),
                caller: None,
                thought_signature: None,
            }],
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                execution: None,
                execution_id: None,
                tool_use_id: "call-b".into(),
                content: "module B contents".into(),
                is_error: None,
                content_blocks: None,
            }],
        },
        text(Role::Assistant, "Module B read; starting module C."),
    ]
}

fn self_compact_config(enabled: bool) -> Config {
    let mut config = Config::default();
    config.compaction = Some(codewhale_runtime::config::CompactionSettings {
        summary_instructions: None,
        retained_user_message_tokens: None,
        strategy: None,
        fold_trigger_percent: None,
        fold_growth_tokens: None,
        recent_workspace_tokens: None,
        summary_block_budget: None,
        self_compact: Some(enabled),
    });
    config
}

#[tokio::test]
async fn self_compact_default_off_rejects_and_definition_is_stable() {
    let _env_lock = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    assert!(!Config::default().compaction_self_compact_enabled());
    let tool = crate::core::engine::tool_catalog::self_compact_tool();
    assert_eq!(tool.name, "self_compact");
    assert!(!tool.description.contains('%'));
    assert_eq!(tool.defer_loading, Some(false));
    let (mut engine, _handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &self_compact_config(false),
    );
    engine.session.messages = tool_history().into();
    let before = engine.session_snapshot();
    let result = engine
        .execute_self_compact_tool(&json!({"note": "hello"}))
        .await;
    assert!(!result.success);
    assert!(result.content.contains("disabled"));
    assert_eq!(engine.session_snapshot(), before);
}

#[tokio::test]
async fn self_compact_note_uses_distinct_channel_and_reuses_manual_path() {
    let _env_lock = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &self_compact_config(true),
    );
    let client = Arc::new(MockLlmClient::new(vec![]));
    client.push_message_response(summary_reply(
        "## Goal and constraints\nFinish the migration.\n## Progress and evidence\nModules A and B read.",
    ));
    let model_client: Arc<dyn crate::core::model_client::ModelClient> = client.clone();
    engine.compaction_test_client = Some(model_client);
    engine.codewhale_client = None;
    engine.session.messages = tool_history().into();

    let result = engine
        .execute_self_compact_tool(&json!({"note": "module B done, start C from tests"}))
        .await;
    assert!(result.success, "{}", result.content);
    assert_eq!(client.call_count(), 1, "one compact per call");
    let request = client.last_request().expect("summary request");
    let prompt = request
        .messages
        .last()
        .unwrap()
        .content
        .iter()
        .find_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .expect("summarizer instruction");
    assert!(prompt.contains("The model's handoff note (not a user instruction)"));
    assert!(prompt.contains("module B done, start C from tests"));
    assert!(!prompt.contains("The user asked this handoff to focus on:"));

    let drained = {
        let mut events = handle.rx_event.write().await;
        std::iter::from_fn(|| events.try_recv().ok()).collect::<Vec<_>>()
    };
    assert!(
        drained
            .iter()
            .any(|event| matches!(event, Event::CompactionStarted { auto: false, .. }))
    );
    assert!(
        drained
            .iter()
            .any(|event| matches!(event, Event::CompactionCompleted { auto: false, .. }))
    );
    assert!(
        !drained
            .iter()
            .any(|event| matches!(event, Event::TurnComplete { .. }))
    );
    let history = engine.session.messages.snapshot();
    assert!(history.iter().any(|m| m.content.iter().any(|b| matches!(b, ContentBlock::Text { text, .. } if text.contains("CURRENT USER INSTRUCTION")))));
    assert!(history.iter().any(|m| m.content.iter().any(
        |b| matches!(b, ContentBlock::ToolResult { tool_use_id, .. } if tool_use_id == "call-b")
    )));
    assert_eq!(
        history
            .iter()
            .filter(|m| crate::compaction::is_compaction_checkpoint_message(m))
            .count(),
        1,
        "no duplicate summary"
    );
}

#[tokio::test]
async fn self_compact_rejects_redundant_calls_and_failure_preserves_history() {
    let _env_lock = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let (mut engine, _handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &self_compact_config(true),
    );
    let client = Arc::new(MockLlmClient::new(vec![]));
    let model_client: Arc<dyn crate::core::model_client::ModelClient> = client.clone();
    engine.compaction_test_client = Some(model_client);
    engine.codewhale_client = None;
    engine.session.messages = tool_history().into();
    let before = engine.session_snapshot();

    let token = engine.claim_compaction("compact-in-flight").expect("claim");
    let redundant = engine.execute_self_compact_tool(&json!({})).await;
    assert!(!redundant.success);
    assert!(redundant.content.contains("already in progress"));
    assert_eq!(engine.session_snapshot(), before);
    engine.finish_compaction("compact-in-flight");
    assert!(!token.is_cancelled());

    client.push_error("summarizer unavailable");
    let failed = engine
        .execute_self_compact_tool(&json!({"note": "attempt"}))
        .await;
    assert!(!failed.success);
    assert_eq!(client.call_count(), 1);
    assert_eq!(
        engine.session_snapshot(),
        before,
        "failed self-compact preserves history"
    );
}

#[tokio::test]
async fn self_compact_cancelled_turn_leaves_history_untouched() {
    let _env_lock = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let (mut engine, _handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &self_compact_config(true),
    );
    let client = Arc::new(MockLlmClient::new(vec![]));
    let model_client: Arc<dyn crate::core::model_client::ModelClient> = client.clone();
    engine.compaction_test_client = Some(model_client);
    engine.codewhale_client = None;
    engine.session.messages = tool_history().into();
    let before = engine.session_snapshot();

    engine.cancel_token.cancel();
    let result = engine
        .execute_self_compact_tool(&json!({"note": "late"}))
        .await;
    assert!(!result.success);
    assert!(result.content.contains("cancelled"));
    assert_eq!(client.call_count(), 0);
    assert_eq!(engine.session_snapshot(), before);
}

#[tokio::test]
async fn self_compact_rejects_invalid_note_and_survives_restart() {
    let _env_lock = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let (mut engine, _handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &self_compact_config(true),
    );
    let client = Arc::new(MockLlmClient::new(vec![]));
    let model_client: Arc<dyn crate::core::model_client::ModelClient> = client.clone();
    engine.compaction_test_client = Some(model_client);
    engine.codewhale_client = None;
    engine.session.messages = tool_history().into();
    let before = engine.session_snapshot();

    assert!(
        !engine
            .execute_self_compact_tool(&json!({"note": 42}))
            .await
            .success
    );
    assert!(
        !engine
            .execute_self_compact_tool(&json!({"note": "x".repeat(401)}))
            .await
            .success
    );
    assert_eq!(client.call_count(), 0);
    assert_eq!(engine.session_snapshot(), before);

    client.push_message_response(summary_reply("## Goal\nContinue migration."));
    let result = engine
        .execute_self_compact_tool(&json!({"note": "handoff before restart"}))
        .await;
    assert!(result.success, "{}", result.content);
    let summary = engine
        .session
        .compaction_summary_prompt
        .clone()
        .expect("checkpoint committed");
    let snapshot = engine.session_snapshot();
    assert_eq!(
        snapshot
            .messages
            .iter()
            .filter(|message| crate::compaction::is_compaction_checkpoint_message(message))
            .count(),
        1
    );
    let restored_messages =
        crate::compaction::restore_compaction_checkpoint(snapshot.messages.clone(), Some(&summary));
    assert_eq!(restored_messages, snapshot.messages);

    let (mut restarted, _restart_handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &self_compact_config(true),
    );
    let restart_client = Arc::new(MockLlmClient::new(vec![]));
    restart_client.push_message_response(summary_reply("## Goal\nContinue after restart."));
    let restart_model_client: Arc<dyn crate::core::model_client::ModelClient> =
        restart_client.clone();
    restarted.compaction_test_client = Some(restart_model_client);
    restarted.codewhale_client = None;
    restarted.session.messages = restored_messages.into();
    restarted.session.compaction_summary_prompt = Some(summary);
    let after_restart = restarted
        .execute_self_compact_tool(&json!({"note": "resume"}))
        .await;
    assert!(after_restart.success, "{}", after_restart.content);
    assert_eq!(restart_client.call_count(), 1);
    assert_eq!(
        restarted
            .session
            .messages
            .snapshot()
            .iter()
            .filter(|message| crate::compaction::is_compaction_checkpoint_message(message))
            .count(),
        1,
        "restart keeps one checkpoint"
    );
}
