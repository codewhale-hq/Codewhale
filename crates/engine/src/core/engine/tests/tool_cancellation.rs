use super::*;
use crate::llm_client::mock::{MockLlmClient, canned};
use crate::tools::spec::{PreparedToolCall, ResourceClaim, ToolCapability, ToolContext, ToolSpec};

#[cfg(unix)]
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn engine_cancel_stops_started_foreground_descendants_and_preserves_background() {
    let _env = lock_test_env();
    let workspace = tempdir().expect("workspace");
    let pid_file = workspace.path().join("descendant.pid");
    let command = format!(
        "printf 'foreground-started\\n'; CODEWHALE_SHELL_DESCENDANT_HELPER=1 \
         CODEWHALE_SHELL_DESCENDANT_PID_FILE={} {} --exact \
         tools::shell::tests::shell_descendant_helper_process --nocapture",
        shell_words::quote(&pid_file.display().to_string()),
        shell_words::quote(&std::env::current_exe().unwrap().display().to_string()),
    );
    let arguments = json!({"command": command, "timeout": 3600}).to_string();
    let mock = Arc::new(MockLlmClient::new(vec![
        tool_batch_turn(&[
            ("call-foreground", "bash", &arguments),
            (
                "call-skipped",
                "bash",
                r#"{"command":"touch must-not-start"}"#,
            ),
        ]),
        canned::simple_text_turn("Next user turn completed."),
    ]));
    let config = Config::default();
    let (engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &config,
        mock.clone(),
    );
    let shell_manager = engine.shell_manager.clone();
    let session_id = engine.session.id.clone();
    let background_id = shell_manager
        .lock()
        .unwrap()
        .execute_with_options_env_for_session(
            "sleep 30",
            None,
            30_000,
            true,
            None,
            false,
            None,
            HashMap::new(),
            &session_id,
        )
        .expect("start intentionally backgrounded control")
        .task_id
        .unwrap();
    let task = tokio::spawn(engine.run());
    let mut op = external_user_message_op("Run the foreground fixture.", AppMode::Agent, &config);
    if let Op::SendMessage(TurnSpec {
        trust_mode,
        auto_approve,
        approval_mode,
        ..
    }) = &mut op
    {
        *trust_mode = true;
        *auto_approve = true;
        *approval_mode = ApprovalMode::Bypass;
    }
    handle.send(op).await.expect("dispatch real shell tool");
    let descendant: libc::pid_t = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(raw) = fs::read_to_string(&pid_file)
                && let Ok(pid) = raw.trim().parse()
            {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the actual descendant must start before cancellation");
    handle.cancel();

    let mut receipts = Vec::new();
    let mut foreground_execution_id = None;
    let mut skipped = false;
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut events = handle.rx_event.write().await;
        loop {
            match events.recv().await.expect("engine remains alive") {
                Event::ToolCallComplete {
                    id,
                    result,
                    model_call: Some(model_call),
                    ..
                } if model_call.provider_id == "call-foreground" => {
                    foreground_execution_id = Some(id);
                    receipts.push(result.expect("model-visible cancellation receipt"));
                }
                Event::ToolCallComplete {
                    model_call: Some(model_call),
                    result,
                    ..
                } if model_call.provider_id == "call-skipped" => {
                    let result = result.unwrap();
                    assert_eq!(result.metadata.unwrap()["executed"], false);
                    assert!(result.content.contains("before this tool ran"));
                    skipped = true;
                }
                Event::TurnComplete { status, error, .. } => {
                    assert_eq!(status, TurnOutcomeStatus::Interrupted, "{error:?}");
                    break;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("the cancelled turn must settle");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            // This is the PID written by the isolated helper, not an ambient process.
            if unsafe { libc::kill(descendant, 0) } == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("foreground descendant must be gone before recovery");
    assert_eq!(receipts.len(), 1);
    assert!(
        skipped,
        "the unstarted call must have its own truthful receipt"
    );
    assert!(!workspace.path().join("must-not-start").exists());
    assert!(!receipts[0].success);
    assert!(receipts[0].content.contains("after shell work started"));
    assert!(receipts[0].content.contains("Killed"));
    assert!(!receipts[0].content.contains("before this tool ran"));
    assert_eq!(receipts[0].metadata.as_ref().unwrap()["executed"], true);
    {
        let mut manager = shell_manager.lock().unwrap();
        let jobs = manager.list_jobs_for_session(&session_id);
        let foreground = jobs
            .iter()
            .find(|job| job.origin_tool_call_id.as_deref() == foreground_execution_id.as_deref())
            .expect("the exact foreground owner remains inspectable");
        assert_eq!(foreground.status, crate::tools::shell::ShellStatus::Killed);
        assert!(foreground.stdout_tail.contains("foreground-started"));
        assert_eq!(
            manager.inspect_job(&background_id).unwrap().snapshot.status,
            crate::tools::shell::ShellStatus::Running
        );
        assert!(
            !manager.has_finished_unreported_jobs_for_session(&session_id),
            "cancelled foreground work must not wake an unsolicited model turn"
        );
    }
    assert_eq!(mock.call_count(), 1);
    let snapshot = tokio::time::timeout(Duration::from_secs(10), handle.get_session_snapshot())
        .await
        .expect("cancelled session must remain inspectable")
        .unwrap();
    let manager =
        crate::session_manager::SessionManager::new(workspace.path().join("checkpoints")).unwrap();
    let saved = crate::session_manager::create_saved_session_with_id_and_mode(
        session_id.clone(),
        &snapshot.messages,
        "mock-model",
        workspace.path(),
        0,
        None,
        Some("agent"),
    );
    manager.save_checkpoint(&saved).unwrap();
    let restored = manager
        .load_session_checkpoint(&session_id)
        .unwrap()
        .unwrap();
    assert!(restored.messages.iter().flat_map(|message| &message.content).any(|block| matches!(
        block, ContentBlock::ToolResult { tool_use_id, content, is_error: Some(true), .. }
            if tool_use_id == "call-foreground" && content.contains("after shell work started")
    )));

    handle
        .send(external_user_message_op(
            "Continue after cancellation.",
            AppMode::Agent,
            &config,
        ))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), handle.get_session_snapshot())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        mock.call_count(),
        2,
        "only the next explicit user turn may resume"
    );
    assert_eq!(
        guardian_tool_results(&mock.captured_requests()[1], "call-foreground")[0].1,
        Some(true)
    );
    shell_manager.lock().unwrap().kill(&background_id).unwrap();
    handle.send(Op::Shutdown).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("engine must stop after shutdown")
        .unwrap();
}

struct ReturnedResultTool;

#[async_trait::async_trait]
impl ToolSpec for ReturnedResultTool {
    fn name(&self) -> &str {
        "returned_result"
    }
    fn description(&self) -> &str {
        "Return the selected success or failure fixture."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","properties":{"fail":{"type":"boolean"}},"required":["fail"]})
    }
    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly]
    }
    async fn execute(&self, input: Value, _context: &ToolContext) -> Result<ToolResult, ToolError> {
        Ok(if input["fail"] == true {
            ToolResult::error("fixture failure")
        } else {
            ToolResult::success("fixture success")
        })
    }
}

#[tokio::test]
async fn returned_tool_failure_reaches_next_model_request_as_error() {
    let workspace = tempdir().unwrap();
    let mock = Arc::new(MockLlmClient::new(vec![
        tool_batch_turn(&[
            ("call-failure", "returned_result", r#"{"fail":true}"#),
            ("call-success", "returned_result", r#"{"fail":false}"#),
        ]),
        canned::simple_text_turn("Both tool results received."),
    ]));
    let (mut engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &Config::default(),
        mock.clone(),
    );
    let mut registry = crate::tools::ToolRegistry::new(ToolContext::new(workspace.path()));
    registry.register(Arc::new(ReturnedResultTool));
    let tools = Some(registry.to_api_tools_with_cache(true));
    let surface = test_tool_surface(&engine, registry, tools, AppMode::Agent);
    let mut turn = TurnContext::new(4);
    let (status, error) = engine.run_turn(&mut turn, surface, None, None).await;
    assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
    let requests = mock.captured_requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        guardian_tool_results(&requests[1], "call-failure"),
        vec![("fixture failure", Some(true))]
    );
    assert_eq!(
        guardian_tool_results(&requests[1], "call-success"),
        vec![("fixture success", Some(false))]
    );
    let mut events = handle.rx_event.write().await;
    let results = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::ToolCallComplete {
                model_call: Some(model_call),
                result,
                ..
            } => Some((model_call.provider_id, result)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        results.iter().any(|(id, result)| id == "call-failure"
            && result.as_ref().is_ok_and(|output| !output.success)),
        "this must cover Ok(ToolResult::error), not Err(ToolError)"
    );
}

struct SteerableReadTool {
    entered: Arc<tokio::sync::Notify>,
    reports_output: bool,
}

#[async_trait::async_trait]
impl ToolSpec for SteerableReadTool {
    fn name(&self) -> &str {
        "steerable_read"
    }
    fn description(&self) -> &str {
        "Wait for cancellation or return at once."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","properties":{"wait":{"type":"boolean"}}})
    }
    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly]
    }
    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        if input["wait"] != true {
            return Ok(ToolResult::success("ran"));
        }
        self.entered.notify_one();
        context
            .cancel_token
            .as_ref()
            .expect("call cancellation token")
            .cancelled()
            .await;
        if self.reports_output {
            Ok(ToolResult::success("partial output"))
        } else {
            Err(ToolError::cancelled("stopped"))
        }
    }
}

#[tokio::test]
async fn steer_settles_the_running_read_and_refunds_the_calls_it_skips() {
    for reports_output in [true, false] {
        let workspace = tempdir().unwrap();
        let mock = Arc::new(MockLlmClient::new(vec![
            tool_batch_turn(&[
                ("call-running", "steerable_read", r#"{"wait":true}"#),
                ("call-queued", "steerable_read", "{}"),
            ]),
            canned::tool_call_turn("call-after", "steerable_read", "{}"),
            canned::simple_text_turn("Steer applied."),
        ]));
        let mut engine_config = deterministic_engine_config(workspace.path());
        engine_config.max_tool_calls = Some(2);
        let (mut engine, handle) =
            Engine::new_with_model_client(engine_config, &Config::default(), mock.clone());
        let entered = Arc::new(tokio::sync::Notify::new());
        let mut registry = crate::tools::ToolRegistry::new(ToolContext::new(workspace.path()));
        registry.register(Arc::new(SteerableReadTool {
            entered: Arc::clone(&entered),
            reports_output,
        }));
        let tools = Some(registry.to_api_tools_with_cache(true));
        let surface = test_tool_surface(&engine, registry, tools, AppMode::Agent);
        let mut turn = TurnContext::new(8);
        let steer = steer_once_entered(&handle, &entered);
        let ((status, error), ()) = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::join!(
                Box::pin(engine.run_turn(&mut turn, surface, None, None)),
                steer
            )
        })
        .await
        .expect("a steered turn must settle");
        assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
        assert!(
            serde_json::to_string(&mock.captured_requests()[1].messages)
                .unwrap()
                .contains("Follow the new instruction.")
        );
        let mut events = handle.rx_event.write().await;
        let results = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                Event::ToolCallComplete {
                    model_call: Some(model_call),
                    result: Ok(result),
                    ..
                } => Some((model_call.provider_id, result)),
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        let running = &results["call-running"];
        if reports_output {
            assert!(running.success);
            assert_eq!(running.content, "partial output");
        } else {
            let metadata = running.metadata.as_ref().unwrap();
            assert!(!running.success);
            assert!(running.content.contains("had started"));
            assert_eq!(metadata["steered"], true);
            assert!(metadata.get("executed").is_none());
        }
        let queued = results["call-queued"].metadata.as_ref().unwrap();
        assert_eq!(queued["steered"], true);
        assert_eq!(queued["executed"], false);
        assert_eq!(results["call-after"].content, "ran");
    }
}

async fn steer_once_entered(handle: &EngineHandle, entered: &tokio::sync::Notify) {
    entered.notified().await;
    let turn_id = handle
        .turn_controls
        .lock()
        .unwrap()
        .active
        .as_ref()
        .map(|control| control.id);
    handle
        .tx_steer
        .send(handle::SteerInput {
            turn_id,
            replace_pending: false,
            content: "Follow the new instruction.".to_string(),
            fleet_coordination: None,
            person_text: None,
            outcome: None,
            owner_steer: false,
        })
        .await
        .expect("steer channel open");
}

struct ParallelSteerableRead {
    entered: Arc<tokio::sync::Notify>,
}

#[async_trait::async_trait]
impl ToolSpec for ParallelSteerableRead {
    fn name(&self) -> &str {
        "memory_search"
    }
    fn description(&self) -> &str {
        "Wait for cancellation or return at once."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","properties":{"wait":{"type":"boolean"}}})
    }
    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly]
    }
    fn supports_parallel(&self) -> bool {
        true
    }
    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        if input["wait"] != true {
            return Ok(ToolResult::success("ran"));
        }
        self.entered.notify_one();
        context
            .cancel_token
            .as_ref()
            .expect("call cancellation token")
            .cancelled()
            .await;
        Err(ToolError::cancelled("stopped"))
    }
}

#[tokio::test]
async fn steer_stops_a_running_parallel_read_instead_of_waiting_for_it() {
    let workspace = tempdir().unwrap();
    let mock = Arc::new(MockLlmClient::new(vec![
        tool_batch_turn(&[
            ("call-slow", "memory_search", r#"{"wait":true}"#),
            ("call-fast", "memory_search", "{}"),
        ]),
        canned::simple_text_turn("Steer applied."),
    ]));
    let (mut engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &Config::default(),
        mock.clone(),
    );
    let entered = Arc::new(tokio::sync::Notify::new());
    let mut registry = crate::tools::ToolRegistry::new(ToolContext::new(workspace.path()));
    registry.register(Arc::new(ParallelSteerableRead {
        entered: Arc::clone(&entered),
    }));
    let tools = Some(registry.to_api_tools_with_cache(true));
    let surface = test_tool_surface(&engine, registry, tools, AppMode::Agent);
    let mut turn = TurnContext::new(8);
    let ((status, error), ()) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(
            Box::pin(engine.run_turn(&mut turn, surface, None, None)),
            steer_once_entered(&handle, &entered)
        )
    })
    .await
    .expect("a steer must not wait for a running parallel read");
    assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
    let mut events = handle.rx_event.write().await;
    let results = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::ToolCallComplete {
                model_call: Some(model_call),
                result: Ok(result),
                ..
            } => Some((model_call.provider_id, result)),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    assert_eq!(results["call-fast"].content, "ran");
    let slow = &results["call-slow"];
    assert!(slow.content.contains("had started"), "{}", slow.content);
    assert_eq!(slow.metadata.as_ref().unwrap()["steered"], true);
}

struct ParallelProbeTool {
    events: Arc<tokio::sync::RwLock<tokio::sync::mpsc::Receiver<Event>>>,
}

fn search_settled(event: &Event) -> bool {
    matches!(event, Event::ToolCallComplete { name, .. } if name == "tool_search")
}

#[async_trait::async_trait]
impl ToolSpec for ParallelProbeTool {
    fn name(&self) -> &str {
        "memory_search"
    }
    fn description(&self) -> &str {
        "Report whether a sibling search overlaps this call."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object"})
    }
    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly]
    }
    fn supports_parallel(&self) -> bool {
        true
    }
    fn prepare(&self, input: Value, _context: &ToolContext) -> Result<PreparedToolCall, ToolError> {
        Ok(PreparedToolCall {
            name: self.name().to_string(),
            description: self.description().to_string(),
            read_only: true,
            supports_parallel: true,
            starts_detached: false,
            approval: self.approval_requirement_for(&input),
            resources: vec![ResourceClaim::ReadOnly],
            input,
        })
    }
    async fn execute(
        &self,
        _input: Value,
        _context: &ToolContext,
    ) -> Result<ToolResult, ToolError> {
        let mut events = self.events.write().await;
        while let Ok(event) = events.try_recv() {
            if search_settled(&event) {
                return Ok(ToolResult::error("the search settled first"));
            }
        }
        let overlapped = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(event) = events.recv().await {
                if search_settled(&event) {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        Ok(if overlapped {
            ToolResult::success("overlapped")
        } else {
            ToolResult::error("the search waited for its sibling")
        })
    }
}

#[tokio::test]
async fn tool_search_overlaps_its_parallel_siblings() {
    let workspace = tempdir().unwrap();
    let mock = Arc::new(MockLlmClient::new(vec![
        tool_batch_turn(&[
            ("call-probe", "memory_search", "{}"),
            ("call-search", "tool_search", r#"{"query":"probe"}"#),
        ]),
        canned::simple_text_turn("Done."),
    ]));
    let mut engine_config = deterministic_engine_config(workspace.path());
    engine_config.features.disable(Feature::Mcp);
    let (mut engine, handle) =
        Engine::new_with_model_client(engine_config, &Config::default(), mock.clone());
    let mut registry = crate::tools::ToolRegistry::new(ToolContext::new(workspace.path()));
    registry.register(Arc::new(ParallelProbeTool {
        events: Arc::clone(&handle.rx_event),
    }));
    let tools = Some(registry.to_api_tools_with_cache(true));
    let surface = test_tool_surface(&engine, registry, tools, AppMode::Agent);
    let mut turn = TurnContext::new(4);
    let (status, error) = engine.run_turn(&mut turn, surface, None, None).await;
    assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
    let requests = mock.captured_requests();
    assert_eq!(
        guardian_tool_results(&requests[1], "call-probe"),
        vec![("overlapped", Some(false))]
    );
}

#[tokio::test]
async fn program_discovery_does_not_spend_the_turn_tool_budget() {
    let workspace = tempdir().unwrap();
    let program = json!({
        "code": "await tools.search('steerable')\nreturn (await tools.call('steerable_read', {}))['content']"
    })
    .to_string();
    let mock = Arc::new(MockLlmClient::new(vec![
        canned::tool_call_turn("call-program", "execute_tools", &program),
        canned::simple_text_turn("Done."),
    ]));
    let mut engine_config = deterministic_engine_config(workspace.path());
    engine_config.max_tool_calls = Some(2);
    engine_config.features.disable(Feature::Mcp);
    let (mut engine, handle) =
        Engine::new_with_model_client(engine_config, &Config::default(), mock);
    engine.session.approval_mode = ApprovalMode::Suggest;
    let mut registry = crate::tools::ToolRegistry::new(ToolContext::new(workspace.path()));
    registry.register(Arc::new(SteerableReadTool {
        entered: Arc::new(tokio::sync::Notify::new()),
        reports_output: true,
    }));
    let tools = Some(registry.to_api_tools_with_cache(true));
    let surface = test_tool_surface(&engine, registry, tools, AppMode::Agent);
    let mut turn = TurnContext::new(4);
    let (status, error) = engine.run_turn(&mut turn, surface, None, None).await;
    assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
    let mut events = handle.rx_event.write().await;
    let receipt = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            Event::ToolCallComplete {
                name,
                result: Ok(result),
                ..
            } if name == "execute_tools" => Some(result.content),
            _ => None,
        })
        .expect("program receipt");
    let receipt: Value = serde_json::from_str(&receipt).expect("program receipt JSON");
    assert_eq!(receipt["body"]["return"], "ran", "{receipt}");
}

#[test]
fn engine_handle_cancel_turn_only_fires_the_named_turns_token() {
    let _env = lock_test_env();
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(tempdir().expect("tempdir").path()),
        &Config::default(),
    );
    assert!(!handle.cancel_turn("turn-1", CancelReason::User));
    assert!(!handle.is_cancelled());

    let _first = engine.begin_turn_control();
    install_turn_cancel_slot_in(
        &engine.shared_cancel_token,
        Some("turn-1".to_string()),
        &engine.cancel_token,
    );
    assert!(handle.cancel_turn("turn-1", CancelReason::User));
    assert!(engine.cancel_token.is_cancelled());

    let _followup = engine.begin_turn_control();
    install_turn_cancel_slot_in(
        &engine.shared_cancel_token,
        Some("turn-2".to_string()),
        &engine.cancel_token,
    );
    let followup_token = engine.cancel_token.clone();
    assert!(!handle.cancel_turn("turn-1", CancelReason::User));
    assert!(
        !followup_token.is_cancelled(),
        "stale turn-bound cancel must not fire the follow-up turn's token"
    );
    assert!(
        engine
            .cancel_reason
            .lock()
            .expect("cancel reason latch")
            .is_none(),
        "stale turn-bound cancel must not latch a cancel reason"
    );
    assert!(handle.cancel_turn("turn-2", CancelReason::User));
    assert!(followup_token.is_cancelled());
}

#[test]
fn engine_handle_cancel_turn_ignores_a_retired_turn_identity() {
    let _env = lock_test_env();
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(tempdir().expect("tempdir").path()),
        &Config::default(),
    );
    let _control = engine.begin_turn_control();
    install_turn_cancel_slot_in(
        &engine.shared_cancel_token,
        Some("turn-1".to_string()),
        &engine.cancel_token,
    );

    // Settlement retires the identity the same way the begin path installs
    // it: turn id back to `None`, token kept.
    install_turn_cancel_slot_in(&engine.shared_cancel_token, None, &engine.cancel_token);

    assert!(
        !handle.cancel_turn("turn-1", CancelReason::User),
        "a turn-bound cancel must not match a retired identity"
    );
    assert!(
        !engine.cancel_token.is_cancelled(),
        "a turn-bound cancel fired the token of the retired turn"
    );
    assert!(
        engine
            .cancel_reason
            .lock()
            .expect("cancel reason latch")
            .is_none(),
        "a turn-bound cancel against a retired identity must not latch a cancel reason"
    );

    // The unscoped stop entry must keep firing the installed token.
    handle.cancel_with_reason(CancelReason::User);
    assert!(engine.cancel_token.is_cancelled());
    assert_eq!(
        *engine.cancel_reason.lock().expect("cancel reason latch"),
        Some(CancelReason::User),
        "cancel_with_reason must latch the cancel reason"
    );
}

#[test]
fn engine_handle_stop_disposition_publishes_without_firing_any_token() {
    let _env = lock_test_env();
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(tempdir().expect("tempdir").path()),
        &Config::default(),
    );
    let _turn = engine.begin_turn_control();
    install_turn_cancel_slot_in(
        &engine.shared_cancel_token,
        Some("turn-1".to_string()),
        &engine.cancel_token,
    );
    let token = engine.cancel_token.clone();

    handle.publish_stop_disposition(CancelReason::User);
    assert!(
        !token.is_cancelled(),
        "disposition-only stop fired the installed turn's token"
    );
    assert!(!handle.is_cancelled());
    assert_eq!(
        *handle.cancel_reason.lock().expect("cancel reason latch"),
        Some(CancelReason::User),
        "disposition-only stop must latch the cancel reason"
    );
}

#[tokio::test]
async fn cancel_turn_binding_spares_unnamed_turns_and_hits_the_observed_turn() {
    let _env = lock_test_env();
    let workspace = tempdir().expect("tempdir");
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let request_dropped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let client: crate::core::model_client::SharedModelClient =
        std::sync::Arc::new(BlockingModelClient {
            entered: std::sync::Arc::clone(&entered),
            request_dropped: std::sync::Arc::clone(&request_dropped),
        });
    let (engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &Config::default(),
        client,
    );
    let task = tokio::spawn(engine.run());
    handle
        .send(external_user_message_op(
            "Cancel must bind to the observed turn id.",
            AppMode::Agent,
            &Config::default(),
        ))
        .await
        .expect("send turn");
    let turn_id = {
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .expect("timed out waiting for TurnStarted")
                .expect("engine event");
            if let Event::TurnStarted { turn_id, .. } = event {
                break turn_id;
            }
        }
    };
    tokio::time::timeout(model_turn_event_timeout(), entered.notified())
        .await
        .expect("model request was never entered");

    assert!(!handle.cancel_turn("turn-that-never-ran", CancelReason::User));
    assert!(
        !handle.is_cancelled(),
        "turn-bound cancel with a foreign turn id fired the live token"
    );
    assert!(!request_dropped.load(std::sync::atomic::Ordering::SeqCst));

    assert!(handle.cancel_turn(&turn_id, CancelReason::User));
    let mut rx = handle.rx_event.write().await;
    while let Some(event) = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
        .await
        .expect("timed out waiting for cancellation")
    {
        if let Event::TurnComplete { status, error, .. } = event {
            assert_eq!(status, TurnOutcomeStatus::Interrupted, "{error:?}");
            break;
        }
    }
    drop(rx);
    assert!(
        request_dropped.load(std::sync::atomic::Ordering::SeqCst),
        "turn-bound cancellation must drop the active provider future"
    );
    handle.send(Op::Shutdown).await.expect("shutdown engine");
    task.await.expect("engine task");
}

struct CompleteTwiceThenBlockModelClient {
    calls: std::sync::atomic::AtomicUsize,
    entered: std::sync::Arc<tokio::sync::Notify>,
    request_dropped: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl crate::core::model_client::ModelClient for CompleteTwiceThenBlockModelClient {
    fn provider_name(&self) -> &str {
        "deterministic-complete-twice-then-block"
    }

    fn model(&self) -> &str {
        "deterministic-complete-then-block-model"
    }

    async fn create_message(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<codewhale_models::MessageResponse> {
        std::future::pending().await
    }

    async fn create_message_stream(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
        use crate::llm_client::mock::canned;

        // The first two requests complete canned end_turn streams (the user
        // turn and the first idle self-start); third and later block so a
        // cancel has a live request to drop.
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 {
            let events = vec![
                canned::message_start("completed_turn"),
                canned::text_block_start(0),
                canned::text_delta(0, "this turn completes"),
                canned::block_stop(0),
                canned::message_delta("end_turn", None),
                canned::message_stop(),
            ];
            return Ok(Box::pin(futures_util::stream::iter(
                events.into_iter().map(Ok),
            )));
        }
        let _drop_signal = DropSignal(std::sync::Arc::clone(&self.request_dropped));
        self.entered.notify_one();
        std::future::pending().await
    }

    async fn health_check(&self) -> anyhow::Result<bool> {
        Ok(true)
    }
}

#[tokio::test]
async fn idle_subagent_completion_self_start_ignores_a_stale_previous_turn_cancel() {
    let _env = lock_test_env();
    let workspace = tempdir().expect("tempdir");
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let request_dropped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let client: crate::core::model_client::SharedModelClient =
        std::sync::Arc::new(CompleteTwiceThenBlockModelClient {
            calls: std::sync::atomic::AtomicUsize::new(0),
            entered: std::sync::Arc::clone(&entered),
            request_dropped: std::sync::Arc::clone(&request_dropped),
        });
    let (engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &Config::default(),
        client,
    );
    let completion_tx = engine.tx_subagent_completion.clone();
    let owner_session_id = engine.session.id.clone();
    let task = tokio::spawn(engine.run());
    handle
        .send(external_user_message_op(
            "Watch the child agent.",
            AppMode::Agent,
            &Config::default(),
        ))
        .await
        .expect("send turn");
    let first_turn_id = {
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .expect("timed out waiting for the first turn")
                .expect("engine event");
            if let Event::TurnStarted { turn_id, .. } = event {
                break turn_id;
            }
        }
    };
    {
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .expect("timed out waiting for the first turn to settle")
                .expect("engine event");
            if let Event::TurnComplete { status, error, .. } = event {
                assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
                break;
            }
        }
    }
    // The first turn has settled: its identity install is retired before
    // TurnComplete published the terminal, so a stale turn-bound cancel
    // must not match — and must not fire the token the idle handoff below
    // is about to reuse.
    assert!(!handle.cancel_turn(&first_turn_id, CancelReason::User));
    assert!(
        !handle.is_cancelled(),
        "stale cancel fired a token after the first turn settled"
    );
    assert!(!request_dropped.load(std::sync::atomic::Ordering::SeqCst));

    completion_tx
        .send(crate::tools::subagent::SubAgentCompletion {
            owner_session_id: owner_session_id.clone(),
            agent_id: "idle-child".to_string(),
            payload: "child finished its work".to_string(),
        })
        .await
        .expect("inject idle sub-agent completion");
    let second_turn_id = {
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .expect("timed out waiting for the self-started turn")
                .expect("engine event");
            if let Event::TurnStarted { turn_id, .. } = event {
                break turn_id;
            }
        }
    };
    assert_ne!(
        first_turn_id, second_turn_id,
        "the idle child completion must self-start a new turn"
    );
    {
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .expect("timed out waiting for the self-started turn to settle")
                .expect("engine event");
            if let Event::TurnComplete { status, error, .. } = event {
                assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
                break;
            }
        }
    }
    assert!(!handle.cancel_turn(&second_turn_id, CancelReason::User));
    assert!(
        !handle.is_cancelled(),
        "stale cancel fired a token after the second settlement"
    );
    assert!(!request_dropped.load(std::sync::atomic::Ordering::SeqCst));

    // A third completion self-starts a follow-up turn that blocks inside
    // its model request, so a matched cancel still has a live provider
    // future to drop.
    completion_tx
        .send(crate::tools::subagent::SubAgentCompletion {
            owner_session_id: owner_session_id.clone(),
            agent_id: "idle-child-2".to_string(),
            payload: "child finished more work".to_string(),
        })
        .await
        .expect("inject the third idle sub-agent completion");
    let third_turn_id = {
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .expect("timed out waiting for the third turn")
                .expect("engine event");
            if let Event::TurnStarted { turn_id, .. } = event {
                break turn_id;
            }
        }
    };
    tokio::time::timeout(model_turn_event_timeout(), entered.notified())
        .await
        .expect("self-started turn never entered its model request");

    assert!(!handle.cancel_turn(&second_turn_id, CancelReason::User));
    assert!(
        !handle.is_cancelled(),
        "stale cancel fired the live third turn's token"
    );
    assert!(!request_dropped.load(std::sync::atomic::Ordering::SeqCst));

    assert!(handle.cancel_turn(&third_turn_id, CancelReason::User));
    let mut rx = handle.rx_event.write().await;
    while let Some(event) = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
        .await
        .expect("timed out waiting for cancellation")
    {
        if let Event::TurnComplete { status, error, .. } = event {
            assert_eq!(status, TurnOutcomeStatus::Interrupted, "{error:?}");
            break;
        }
    }
    drop(rx);
    assert!(
        request_dropped.load(std::sync::atomic::Ordering::SeqCst),
        "turn-bound cancellation must drop the active provider future"
    );
    handle.send(Op::Shutdown).await.expect("shutdown engine");
    task.await.expect("engine task");
}
