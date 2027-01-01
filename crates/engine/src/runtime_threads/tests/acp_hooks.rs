use super::*;
use crate::llm_client::mock::{MockLlmClient, canned};
use codewhale_config::hooks::{Hook, HookEvent, HooksConfig};

#[test]
fn acp_gate_scope_survives_rebinding_without_enabling_observers() {
    let dir = tempfile::tempdir().unwrap();
    let config = HooksConfig {
        enabled: true,
        hooks: vec![
            Hook::new(HookEvent::ToolCallBefore, "gate"),
            Hook::new(HookEvent::ToolCallBefore, "observer").background(),
            Hook::new(HookEvent::ShellEnv, "shell"),
            Hook::new(HookEvent::ToolCallAfter, "after"),
        ],
        ..HooksConfig::default()
    };
    let original = crate::hooks::HookExecutor::new(config.clone(), dir.path().into());
    let gates = original.tool_gates_only().rebind(config, dir.path().into());
    assert!(gates.has_hooks_for_event(HookEvent::ToolCallBefore));
    assert!(!gates.has_background_hooks_for_event(HookEvent::ToolCallBefore));
    assert!(!gates.has_hooks_for_event(HookEvent::ShellEnv));
    assert!(!gates.has_hooks_for_event(HookEvent::ToolCallAfter));
    assert!(original.has_background_hooks_for_event(HookEvent::ToolCallBefore));
    assert!(original.has_hooks_for_event(HookEvent::ShellEnv));
}

#[tokio::test]
async fn acp_turn_propagates_thread_hooks_and_denies_tool_before_effects() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let workspace = dir.path().join("workspace");
    fs::create_dir(&workspace)?;
    let hook_log = workspace.join("hook.log");
    let after_log = workspace.join("after.log");
    let error_log = workspace.join("error.log");
    let target = workspace.join("denied.txt");
    let command = format!(
        "printf '%s %s\\n' \"$DEEPSEEK_TOOL_NAME\" \"$CODEWHALE_TOOL_CALL_ID\" >> {}; printf '%s' '{{\"decision\":\"deny\",\"reason\":\"ACP gate denied\"}}'",
        hook_log.display()
    );
    let mut config = Config::default().with_legacy_root(Some("acp-hook-fixture-key".into()), None);
    config.hooks = Some(HooksConfig {
        enabled: true,
        hooks: vec![
            Hook::new(
                HookEvent::ToolCallBefore,
                &format!("touch {}", workspace.join("observer").display()),
            )
            .background(),
            Hook::new(HookEvent::ToolCallBefore, &command),
            Hook::new(
                HookEvent::ToolCallAfter,
                &format!(
                    "printf '%s %s\\n' \"$DEEPSEEK_TOOL_NAME\" \"$CODEWHALE_TOOL_CALL_ID\" >> {}",
                    after_log.display()
                ),
            ),
            Hook::new(
                HookEvent::OnError,
                &format!(
                    "printf '%s %s %s\\n' \"$DEEPSEEK_TOOL_NAME\" \"$CODEWHALE_TOOL_CALL_ID\" \"$DEEPSEEK_TOOL_SUCCESS\" >> {}",
                    error_log.display()
                ),
            ),
        ],
        ..HooksConfig::default()
    });
    config.set_feature("mcp", false)?;
    config.set_feature("subagents", false)?;
    let manager = RuntimeThreadManager::open(
        config.clone(),
        workspace.clone(),
        test_manager_config(dir.path().join("runtime")),
    )?;
    let model = Arc::new(MockLlmClient::new(vec![
        canned::tool_call_turn(
            "call_acp_denied",
            "write_file",
            &json!({"path": "denied.txt", "content": "must not be written"}).to_string(),
        ),
        canned::simple_text_turn("the hook denied the write"),
    ]));
    manager.set_test_model_client(model);
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let turn = manager
        .start_acp_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "write denied.txt".into(),
                ..Default::default()
            },
        )
        .await?;
    let terminal = wait_for_terminal_turn(&manager, &turn.id).await?;
    assert_eq!(
        terminal.status,
        RuntimeTurnStatus::Completed,
        "{terminal:?}"
    );
    let hook_entries = fs::read_to_string(&hook_log)?;
    let mut hook_fields = hook_entries.split_whitespace();
    assert_eq!(hook_fields.next(), Some("write_file"));
    let hook_call_id = hook_fields.next().context("hook call id")?;
    assert!(!hook_call_id.is_empty());
    assert!(hook_fields.next().is_none());
    assert!(!target.exists(), "denied tool call produced a file");
    let items = manager.store.list_items_for_turn(&turn.id)?;
    let denied = items
        .iter()
        .find(|item| {
            item.status == TurnItemLifecycleStatus::Failed
                && item.detail.as_deref().is_some_and(|detail| {
                    detail.contains("ToolCallBefore hook denied tool 'write_file'")
                })
        })
        .expect("denied tool call receipt");
    assert!(
        denied
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("ACP gate denied")
    );
    manager.shutdown_and_wait().await?;
    let after = fs::read_to_string(&after_log).unwrap_or_default();
    let error = fs::read_to_string(&error_log).unwrap_or_default();
    assert!(!workspace.join("observer").exists());
    assert!(after.is_empty(), "ACP fired completion hook: {after}");
    assert!(error.is_empty(), "ACP fired error hook: {error}");
    Ok(())
}

#[tokio::test]
async fn structured_review_suppresses_pre_tool_and_completion_hooks() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let workspace = dir.path().join("workspace");
    fs::create_dir(&workspace)?;
    let hook_log = workspace.join("hook.log");
    let before_command = format!(
        "printf '%s %s\\n' \"$DEEPSEEK_EVENT\" \"$DEEPSEEK_TOOL_NAME\" >> {}; printf '%s' '{{\"decision\":\"deny\",\"reason\":\"review hook must not run\"}}'",
        hook_log.display()
    );
    let completion_command = |event: &str| {
        format!(
            "printf '%s %s\\n' {event} \"$DEEPSEEK_TOOL_NAME\" >> {}",
            hook_log.display()
        )
    };
    let mut config =
        Config::default().with_legacy_root(Some("review-hook-fixture-key".into()), None);
    config.hooks = Some(HooksConfig {
        enabled: true,
        hooks: vec![
            Hook::new(HookEvent::ToolCallBefore, &before_command),
            Hook::new(HookEvent::ToolCallAfter, &completion_command("after")),
            Hook::new(HookEvent::OnError, &completion_command("error")),
        ],
        ..HooksConfig::default()
    });
    config.set_feature("mcp", false)?;
    config.set_feature("subagents", false)?;
    let manager = RuntimeThreadManager::open(
        config,
        workspace.clone(),
        test_manager_config(dir.path().join("runtime")),
    )?;
    let model = Arc::new(MockLlmClient::new(vec![canned::simple_text_turn(
        r#"{"summary":"No findings.","issues":[],"suggestions":[],"overall_assessment":"No issues in this pass."}"#,
    )]));
    manager.set_test_model_client(model);
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let diff = "diff --git a/reviewed.txt b/reviewed.txt\n--- a/reviewed.txt\n+++ b/reviewed.txt\n@@ -1 +1 @@\n-old\n+new\n";
    let (turn, _) = manager
        .start_review_turn(
            &thread.id,
            StartReviewRequest {
                operation_key: "review-hooks-suppressed".into(),
                model: thread.model.clone(),
                max_output_tokens: std::num::NonZeroU32::new(1024).expect("nonzero"),
                account_model_owner: None,
                model_provider: None,
                model_provider_id: None,
                reasoning_effort: None,
                review: serde_json::from_value(json!({
                    "version": 1,
                    "repository": "owner/repo",
                    "pr_number": 1,
                    "head_sha": "b".repeat(40),
                    "base_sha": "a".repeat(40),
                    "diff": diff,
                    "intent": {
                        "title": "Review hooks",
                        "description": "",
                        "commits": "",
                        "linked_issue": ""
                    },
                    "guidance": "",
                    "max_claims": 3,
                    "max_nits": 0,
                    "max_chars": 60_000
                }))?,
            },
        )
        .await?;
    let terminal = wait_for_terminal_turn(&manager, &turn.id).await?;
    assert_eq!(
        terminal.status,
        RuntimeTurnStatus::Completed,
        "{terminal:?}"
    );
    manager.shutdown_and_wait().await?;
    let hook_log = fs::read_to_string(&hook_log).unwrap_or_default();
    assert!(
        hook_log.is_empty(),
        "structured review fired hooks: {hook_log}"
    );
    Ok(())
}
