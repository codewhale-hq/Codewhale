use super::*;
#[test]
fn native_payload_uses_actual_caller_and_bounded_canonical_input() {
    let caller = HookCaller {
        workspace: PathBuf::from("/actual"),
        plugins: None,
        session_id: Some("actual-session".into()),
        agent_id: Some("child".into()),
        origin_turn_id: Some("turn".into()),
        origin_call_id: Some("call".into()),
    };
    let context = HookContext::new()
        .with_session_id("legacy-alias")
        .with_caller(caller)
        .with_tool_name("write")
        .with_tool_call_id("call")
        .with_tool_args(&json!({"text":"你好"}));
    let payload = context.native_payload("PreToolUse", None).unwrap();
    assert_eq!(payload["session_id"], "actual-session");
    assert_eq!(payload["cwd"], "/actual");
    assert_eq!(payload["tool_input"], json!({"text":"你好"}));
    let oversized = context.with_tool_args(&json!({"text":"x".repeat(32769)}));
    assert!(oversized.native_payload("PreToolUse", None).is_err());
}
#[test]
fn native_submit_block_preserves_real_process_exit_semantics() {
    assert_eq!(
        parse_message_submit_stdout(r#"{"block":true,"reason":"stop"}"#),
        MessageSubmitStdout::Blocked("stop".into())
    );
    assert_eq!(
        parse_message_submit_stdout(r#"{"text":"new"}"#),
        MessageSubmitStdout::Replaced("new".into())
    );
}
#[cfg(unix)]
#[test]
fn admitted_std_driver_cancels_and_reaps_before_late_side_effect() {
    let home = tempfile::tempdir().unwrap();
    let marker = home.path().join("late");
    let executor = HookExecutor::new(HooksConfig::default(), home.path().to_path_buf());
    let hook = Hook::new(
        HookEvent::SessionStart,
        &format!("sleep 2; touch '{}'", marker.display()),
    )
    .with_timeout(5);
    let token = tokio_util::sync::CancellationToken::new();
    let to_cancel = token.clone();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        to_cancel.cancel();
    });
    let started = Instant::now();
    let result = executor.execute_sync_legacy(&hook, &HashMap::new(), None, Some(&token));
    worker.join().unwrap();
    assert!(!result.success);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!marker.exists());
}
