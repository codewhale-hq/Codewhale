use super::*;
#[cfg(unix)]
use crate::llm_client::mock::{MockLlmClient, canned};
use codewhale_config::hooks::HooksConfig;
#[cfg(unix)]
use codewhale_config::hooks::{Hook, HookEvent};

#[cfg(unix)]
#[tokio::test]
async fn runtime_thread_tool_hooks_report_thread_id_across_before_after_and_error() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let workspace = dir.path().join("workspace");
    fs::create_dir(&workspace)?;
    fs::write(workspace.join("existing.txt"), "hello\n")?;
    let log = dir.path().join("hook-ids.log");
    let append = |label: &str| {
        format!(
            "printf '%s %s %s %s\\n' {label} \"$CODEWHALE_SESSION_ID\" \"$DEEPSEEK_SESSION_ID\" \"$CODEWHALE_TOOL_CALL_ID\" >> {}",
            log.display()
        )
    };
    let mut config =
        Config::default().with_legacy_root(Some("hook-session-id-fixture-key".into()), None);
    config.hooks = Some(HooksConfig {
        enabled: true,
        hooks: vec![
            Hook::new(HookEvent::ToolCallBefore, &append("before")),
            Hook::new(HookEvent::ToolCallAfter, &append("after")),
            Hook::new(HookEvent::OnError, &append("error")),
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
    let base_session_id = manager
        .hook_executor_for_workspace(&config, &workspace, None)
        .session_id()
        .to_string();
    assert!(
        base_session_id.starts_with("sess_"),
        "expected server hook_base id to start with sess_, got {base_session_id}"
    );
    let model = Arc::new(MockLlmClient::new(vec![
        canned::tool_call_turn(
            "call_a_ok",
            "read_file",
            &json!({"path": "existing.txt"}).to_string(),
        ),
        canned::tool_call_turn(
            "call_a_err",
            "read_file",
            &json!({"path": "missing.txt"}).to_string(),
        ),
        canned::simple_text_turn("thread a finished"),
        canned::tool_call_turn(
            "call_b_ok",
            "read_file",
            &json!({"path": "existing.txt"}).to_string(),
        ),
        canned::simple_text_turn("thread b finished"),
    ]));
    manager.set_test_model_client(model);
    let thread_a = manager
        .create_thread(CreateThreadRequest {
            auto_approve: Some(true),
            ..Default::default()
        })
        .await?;
    let thread_b = manager
        .create_thread(CreateThreadRequest {
            auto_approve: Some(true),
            ..Default::default()
        })
        .await?;
    assert_ne!(thread_a.id, thread_b.id);

    let turn_a = manager
        .start_turn(
            &thread_a.id,
            StartTurnRequest {
                prompt: "read existing and missing files".into(),
                ..Default::default()
            },
        )
        .await?;
    let terminal_a = wait_for_terminal_turn(&manager, &turn_a.id).await?;
    assert_eq!(
        terminal_a.status,
        RuntimeTurnStatus::Completed,
        "{terminal_a:?}"
    );

    let turn_b = manager
        .start_turn(
            &thread_b.id,
            StartTurnRequest {
                prompt: "read existing file on second thread".into(),
                ..Default::default()
            },
        )
        .await?;
    let terminal_b = wait_for_terminal_turn(&manager, &turn_b.id).await?;
    assert_eq!(
        terminal_b.status,
        RuntimeTurnStatus::Completed,
        "{terminal_b:?}"
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    let text = loop {
        let text = fs::read_to_string(&log).unwrap_or_default();
        if text.lines().count() >= 7 || Instant::now() >= deadline {
            break text;
        }
        sleep(Duration::from_millis(20)).await;
    };
    manager.shutdown_and_wait().await?;

    let mut entries: Vec<(String, String, String)> = text
        .lines()
        .map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(parts.len(), 4, "unexpected hook log line: {line}");
            assert_eq!(
                parts[1], parts[2],
                "CODEWHALE_SESSION_ID and DEEPSEEK_SESSION_ID differed: {line}"
            );
            (
                parts[0].to_string(),
                parts[1].to_string(),
                parts[3].to_string(),
            )
        })
        .collect();
    entries.sort();

    let before_a_ids: Vec<&str> = entries
        .iter()
        .filter(|(label, _, _)| label == "before")
        .map(|(_, sid, _)| sid.as_str())
        .collect();
    let mut expected_before = vec![
        thread_a.id.as_str(),
        thread_a.id.as_str(),
        thread_b.id.as_str(),
    ];
    expected_before.sort_unstable();
    let mut actual_before = before_a_ids;
    actual_before.sort_unstable();
    assert_eq!(
        actual_before, expected_before,
        "tool_call_before must report each thread's id, not {base_session_id}: {text}"
    );

    let mut actual_after: Vec<&str> = entries
        .iter()
        .filter(|(label, _, _)| label == "after")
        .map(|(_, sid, _)| sid.as_str())
        .collect();
    actual_after.sort_unstable();
    assert_eq!(
        actual_after, expected_before,
        "tool_call_after must report each thread's id: {text}"
    );

    let actual_error: Vec<&str> = entries
        .iter()
        .filter(|(label, _, _)| label == "error")
        .map(|(_, sid, _)| sid.as_str())
        .collect();
    assert_eq!(
        actual_error,
        vec![thread_a.id.as_str()],
        "on_error must report thread_a's id: {text}"
    );

    let by_call = |call_id: &str| -> Vec<(&str, &str)> {
        let mut rows: Vec<(&str, &str)> = entries
            .iter()
            .filter(|(_, _, cid)| cid == call_id)
            .map(|(label, sid, _)| (label.as_str(), sid.as_str()))
            .collect();
        rows.sort_unstable();
        rows
    };
    let unique_call_ids: std::collections::BTreeSet<&str> =
        entries.iter().map(|(_, _, cid)| cid.as_str()).collect();
    assert_eq!(unique_call_ids.len(), 3, "expected 3 tool calls: {text}");
    for cid in unique_call_ids {
        let rows = by_call(cid);
        let first_sid = rows[0].1;
        assert!(
            rows.iter().all(|(_, sid)| *sid == first_sid),
            "hooks for call {cid} disagreed on session id: {rows:?}"
        );
    }

    assert_eq!(
        manager
            .hook_executor_for_workspace(&config, &workspace, None)
            .session_id(),
        base_session_id
    );
    Ok(())
}

#[test]
fn hook_executor_for_thread_binds_distinct_ids_without_mutating_hook_base_or_rebind() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let manager = test_manager(test_runtime_dir())?;
    let config = Config::default();

    let base = manager.hook_executor_for_workspace(&config, dir.path(), None);
    let base_id = base.session_id().to_string();
    assert!(base_id.starts_with("sess_"), "{base_id}");

    let thread_a = manager.hook_executor_for_thread(&config, dir.path(), None, "thr_alpha");
    let thread_b = manager.hook_executor_for_thread(&config, dir.path(), None, "thr_beta");
    assert_eq!(thread_a.session_id(), "thr_alpha");
    assert_eq!(thread_b.session_id(), "thr_beta");
    assert_ne!(thread_a.session_id(), base_id);
    assert_ne!(thread_a.session_id(), thread_b.session_id());

    assert_eq!(
        thread_a
            .rebind(HooksConfig::default(), dir.path().to_path_buf())
            .session_id(),
        "thr_alpha"
    );
    assert_eq!(thread_a.tool_gates_only().session_id(), "thr_alpha");
    assert_eq!(
        base.rebind(HooksConfig::default(), dir.path().to_path_buf())
            .session_id(),
        base_id
    );
    assert_eq!(
        manager
            .hook_executor_for_workspace(&config, dir.path(), None)
            .session_id(),
        base_id
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn fire_runtime_tool_completion_hooks_reads_executor_session_id() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("completion-ids.log");
    let append = |label: &str| {
        format!(
            "printf '%s %s %s\\n' {label} \"$CODEWHALE_SESSION_ID\" \"$CODEWHALE_TOOL_CALL_ID\" >> {}",
            log.display()
        )
    };
    let manager = test_manager(test_runtime_dir())?;
    let mut config = Config::default();
    config.hooks = Some(HooksConfig {
        enabled: true,
        hooks: vec![
            Hook::new(HookEvent::ToolCallAfter, &append("after")),
            Hook::new(HookEvent::OnError, &append("error")),
        ],
        ..HooksConfig::default()
    });
    let hooks = manager.hook_executor_for_thread(&config, dir.path(), None, "thr_bound_42");
    fire_runtime_tool_completion_hooks(
        &hooks,
        "turn-1",
        "call-fail",
        "read_file",
        None,
        &Ok(crate::tools::spec::ToolResult::error("boom")),
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    let text = loop {
        let text = fs::read_to_string(&log).unwrap_or_default();
        if text.lines().count() >= 2 || Instant::now() >= deadline {
            break text;
        }
        sleep(Duration::from_millis(20)).await;
    };
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        vec![
            "after thr_bound_42 call-fail",
            "error thr_bound_42 call-fail",
        ],
        "{text}"
    );
    Ok(())
}
