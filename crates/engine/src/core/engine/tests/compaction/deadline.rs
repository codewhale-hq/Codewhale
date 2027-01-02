use super::*;
use crate::compaction::gate_next_history_write;
use crate::core::engine::compaction::{
    AutoCompactionStep, COMPACTION_PROGRESS_LIMIT, COMPACTION_TOPOLOGY_CAPTURE,
    gate_next_compaction_audit,
};
use crate::llm_client::mock::MockLlmClient;
use codewhale_models::{MessageRequest, MessageResponse};
use codewhale_runtime::stall_report::set_test_stall_record_dir;
use std::future::Future;
use std::pin::{Pin, pin};
use turn_heartbeat::{PREPARING_PHASE_BOUND, STALL_BOUND_GRACE, TurnPhase};
use wiremock::MockServer;

struct StallRecords(PathBuf);

impl StallRecords {
    fn in_workspace(workspace: &Path) -> Self {
        let dir = workspace.join("crashes");
        set_test_stall_record_dir(Some(dir.clone()));
        Self(dir)
    }

    async fn assert_compaction_timeout(&self, id: &str, turn_id: Option<&str>) {
        let dir = self.0.clone();
        let body = tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                match fs::read_dir(&dir) {
                    Ok(entries) => {
                        let entries = entries.collect::<std::io::Result<Vec<_>>>().unwrap();
                        if let Some(entry) = entries.first() {
                            assert_eq!(entries.len(), 1);
                            let body = fs::read_to_string(entry.path()).unwrap();
                            if body.contains("\nPhase bound: ") && body.ends_with('\n') {
                                break body;
                            }
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => panic!("cannot read stall records: {error}"),
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "missing complete stall record in {dir:?}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        })
        .await
        .unwrap();
        assert!(
            body.contains("Kind: turn-stall\nSource: engine\n"),
            "{body}"
        );
        assert!(body.contains("Phase: while compacting context\n"), "{body}");
        assert!(body.contains(&format!("Detail: {id}\n")), "{body}");
        let turn_id = turn_id.unwrap_or("-");
        assert!(body.contains(&format!("Turn: {turn_id}\n")), "{body}");
    }
}

impl Drop for StallRecords {
    fn drop(&mut self) {
        set_test_stall_record_dir(None);
    }
}

fn offline_route(base_url: &str) -> Config {
    let mut config: Config = toml::from_str(&format!(
        r#"
provider = "deepseek"
[providers.deepseek]
api_key = "fixture-key"
base_url = "{base_url}"
max_concurrency = 1
"#
    ))
    .unwrap();
    config.runtime_chat_isolated = true;
    config
}

fn seed_compactable_history(engine: &mut Engine) {
    engine.config.compaction.enabled = true;
    engine.config.compaction.token_threshold = 40_000;
    engine.session.system_prompt = None;
    engine.session.messages = (0..13)
        .map(|index| {
            let (role, text) = if index % 2 == 0 {
                (
                    Role::User,
                    format!("Preserve the verified findings {index}."),
                )
            } else {
                (Role::Assistant, " previous evidence".repeat(3_000))
            };
            Message {
                role,
                content: vec![ContentBlock::Text {
                    text,
                    cache_control: None,
                }],
            }
        })
        .collect::<Vec<_>>()
        .into();
}

fn push_usable_summary(client: &MockLlmClient) {
    client.push_message_response(
        serde_json::from_value(json!({
            "id": "summary", "type": "message", "role": "assistant", "model": "test",
            "content": [{"type": "text", "text": "Primary request: preserve the verified findings. Completed: inspected the session and collected evidence from prior turns. Next: finish the report using that evidence."}],
            "usage": {"input_tokens": 32, "output_tokens": 20}
        }))
        .unwrap(),
    );
}

fn assert_preparing(heartbeat: &turn_heartbeat::TurnHeartbeat) {
    let snapshot = heartbeat.snapshot();
    assert_eq!(snapshot.phase, TurnPhase::Preparing);
    assert_eq!(snapshot.bound, Some(PREPARING_PHASE_BOUND));
}

async fn until_pass_waits<F: Future, S: Future>(pass: Pin<&mut F>, signal: S) -> S::Output {
    tokio::select! {
        biased;
        _ = pass => panic!("compaction settled before reaching the test gate"),
        value = signal => value,
    }
}

async fn advance_past(limit: Duration) {
    let mut elapsed = pin!(tokio::time::sleep(limit + Duration::from_millis(1)));
    assert!(futures_util::poll!(elapsed.as_mut()).is_pending());
    tokio::time::advance(limit + Duration::from_secs(1)).await;
    elapsed.await;
}

async fn drain(handle: &EngineHandle) -> Vec<Event> {
    let mut rx = handle.rx_event.write().await;
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

fn failure_receipt(events: &[Event], expected_auto: bool) -> (&str, &str) {
    let started = events.iter().find_map(|event| match event {
        Event::CompactionStarted { id, auto, .. } if *auto == expected_auto => Some(id),
        _ => None,
    });
    let mut failed = events.iter().filter_map(|event| match event {
        Event::CompactionFailed { id, auto, message } if *auto == expected_auto => {
            Some((id, message))
        }
        _ => None,
    });
    let (id, message) = failed.next().expect("compaction failure receipt");
    assert_eq!(started, Some(id));
    assert!(failed.next().is_none());
    assert!(message.contains("compaction deadline expired"), "{message}");
    assert!(!events.iter().any(|event| matches!(
        event,
        Event::CompactionCompleted { .. } | Event::CompactionCancelled { .. }
    )));
    (id, message)
}

#[tokio::test(start_paused = true)]
async fn auto_compaction_deadline_stops_turn_waiting_for_provider_permit() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let server = MockServer::start().await;
    let base_url = format!("{}/v1", server.uri());
    let config = offline_route(&base_url);
    let (mut engine, handle) = Engine::new(deterministic_engine_config(workspace.path()), &config);
    let provider = engine.codewhale_client.clone().expect("loopback client");
    assert_eq!(provider.base_url().trim_end_matches('/'), base_url);
    assert_eq!(provider.provider_request_concurrency_limit(), Some(1));
    let release_permit = provider.hold_provider_request_permit_for_test().await;
    let queued = provider.provider_permit_queue_for_test();
    seed_compactable_history(&mut engine);
    let before = engine.session.messages.clone();
    let mut turn = TurnContext::new(4);
    let registry = crate::tools::ToolRegistry::new(crate::tools::ToolContext::new(
        workspace.path().to_path_buf(),
    ));
    let surface = test_tool_surface(&engine, registry, None, AppMode::Agent);

    let (status, error) = {
        let mut run = Box::pin(engine.run_turn(&mut turn, surface, None, None));
        until_pass_waits(run.as_mut(), queued.notified()).await;
        assert_eq!(provider.active_provider_requests(), 1);
        let heartbeat = handle.turn_heartbeat.snapshot();
        assert_eq!(heartbeat.phase, TurnPhase::Compacting);
        assert_eq!(
            heartbeat.bound,
            Some(COMPACTION_PROGRESS_LIMIT + STALL_BOUND_GRACE)
        );
        advance_past(COMPACTION_PROGRESS_LIMIT).await;
        tokio::time::timeout(Duration::from_secs(1), run)
            .await
            .expect("turn must end while the provider permit is still held")
    };
    assert_preparing(&handle.turn_heartbeat);
    assert_eq!(status, TurnOutcomeStatus::Failed);
    assert_eq!(turn.terminal_error_source, Some(TurnErrorSource::Runtime));
    assert_eq!(engine.session.messages.as_slice(), before.as_slice());
    assert!(engine.session.compaction_summary_prompt.is_none());
    let events = drain(&handle).await;
    let (id, message) = failure_receipt(&events, true);
    assert_eq!(error.as_deref(), Some(message));
    records.assert_compaction_timeout(id, Some(&turn.id)).await;
    assert_eq!(provider.active_provider_requests(), 1);
    assert!(
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|request| request.method.as_str() != "POST")
    );
    release_permit();
}

#[tokio::test(start_paused = true)]
async fn auto_compaction_deadline_releases_lifecycle_before_stalled_audit() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &offline_route("http://127.0.0.1:1/v1"),
    );
    seed_compactable_history(&mut engine);
    let before = engine.session.messages.clone();
    let client = MockLlmClient::new(vec![]);
    let mut turn = TurnContext::new(1);
    let mut suppressed = false;
    let (entered, release, worker_exited) = gate_next_history_write();
    let (audit_entered, release_audit, audit_exited) = gate_next_compaction_audit();

    let (result, events) = {
        let mut run =
            Box::pin(engine.run_auto_compaction(&client, None, &mut turn, &mut suppressed));
        until_pass_waits(run.as_mut(), entered)
            .await
            .expect("checkpoint worker entered");
        let heartbeat = handle.turn_heartbeat.snapshot();
        assert_eq!(heartbeat.phase, TurnPhase::Compacting);
        assert_eq!(
            heartbeat.bound,
            Some(COMPACTION_PROGRESS_LIMIT + STALL_BOUND_GRACE)
        );
        advance_past(COMPACTION_PROGRESS_LIMIT).await;
        until_pass_waits(run.as_mut(), audit_entered)
            .await
            .expect("compaction failure audit writer entered");
        assert_preparing(&handle.turn_heartbeat);
        let events = drain(&handle).await;
        let (id, _) = failure_receipt(&events, true);
        assert!(
            handle
                .compaction_cancellation
                .lock()
                .unwrap()
                .active
                .is_none(),
            "{id}"
        );
        advance_past(Duration::from_millis(250)).await;
        tokio::time::resume();
        let result = tokio::time::timeout(Duration::from_secs(1), run)
            .await
            .expect("turn must fail without waiting for the audit writer");
        (result, events)
    };
    let AutoCompactionStep::EndTurn(TurnOutcomeStatus::Failed, Some(error)) = result else {
        panic!("a stalled checkpoint must fail the turn");
    };
    assert_eq!(client.call_count(), 0);
    assert_eq!(engine.session.messages.as_slice(), before.as_slice());
    assert!(engine.session.compaction_summary_prompt.is_none());
    let (id, message) = failure_receipt(&events, true);
    assert_eq!(error, message);
    records.assert_compaction_timeout(id, Some(&turn.id)).await;

    release_audit
        .send(())
        .expect("audit writer was still blocked");
    audit_exited
        .await
        .expect_err("the audit writer dropped its exit signal");
    release
        .send(())
        .expect("checkpoint worker was still blocked");
    worker_exited
        .await
        .expect_err("the worker dropped its exit signal");
}

#[tokio::test(start_paused = true)]
async fn auto_compaction_deadline_covers_topology_capture_after_the_summary() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &offline_route("http://127.0.0.1:1/v1"),
    );
    seed_compactable_history(&mut engine);
    let before = engine.session.messages.clone();
    let client = MockLlmClient::new(vec![]);
    push_usable_summary(&client);
    let mut turn = TurnContext::new(1);
    let mut suppressed = false;
    let manager = handle.subagent_manager();
    let topology_guard = manager.write().await;
    let capturing = Arc::new(tokio::sync::Notify::new());

    let result = {
        let mut run = Box::pin(COMPACTION_TOPOLOGY_CAPTURE.scope(
            capturing.clone(),
            engine.run_auto_compaction(&client, None, &mut turn, &mut suppressed),
        ));
        until_pass_waits(run.as_mut(), capturing.notified()).await;
        assert_eq!(
            handle.turn_heartbeat.snapshot().phase,
            TurnPhase::Compacting
        );
        advance_past(COMPACTION_PROGRESS_LIMIT).await;
        tokio::time::timeout(Duration::from_secs(1), run)
            .await
            .expect("turn must fail while topology capture is blocked")
    };
    assert!(matches!(
        result,
        AutoCompactionStep::EndTurn(TurnOutcomeStatus::Failed, _)
    ));
    assert_preparing(&handle.turn_heartbeat);
    assert_eq!(engine.session.messages.as_slice(), before.as_slice());
    assert!(engine.session.compaction_summary_prompt.is_none());
    assert_eq!(
        (turn.usage.input_tokens, turn.usage.output_tokens),
        (32, 20)
    );
    let events = drain(&handle).await;
    let (id, _) = failure_receipt(&events, true);
    records.assert_compaction_timeout(id, Some(&turn.id)).await;
    drop(topology_guard);
}

#[tokio::test(start_paused = true)]
async fn auto_compaction_deadline_restores_preparing_on_success_and_error() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    for successful in [true, false] {
        let (mut engine, handle) = Engine::new(
            deterministic_engine_config(workspace.path()),
            &offline_route("http://127.0.0.1:1/v1"),
        );
        seed_compactable_history(&mut engine);
        let before = engine.session.messages.clone();
        let client = MockLlmClient::new(vec![]);
        if successful {
            push_usable_summary(&client);
        }
        let mut turn = TurnContext::new(1);
        let mut suppressed = false;
        let result = engine
            .run_auto_compaction(&client, None, &mut turn, &mut suppressed)
            .await;
        assert_preparing(&handle.turn_heartbeat);
        let events = drain(&handle).await;
        if successful {
            let AutoCompactionStep::Proceed(pressure) = result else {
                panic!("{events:?}")
            };
            assert_eq!(
                pressure,
                turn.input_pressure(
                    &engine.session.messages,
                    engine.session.system_prompt.as_ref(),
                    engine.session.latest_parent_input_tokens,
                )
            );
            assert!(engine.session.compaction_summary_prompt.is_some());
            let completed = events
                .iter()
                .position(|event| matches!(event, Event::CompactionCompleted { auto: true, .. }))
                .expect("compaction completed");
            let projected = events
                .iter()
                .position(|event| matches!(event, Event::SessionUpdated { .. }))
                .expect("compacted history projected");
            assert!(projected < completed);
        } else {
            assert!(
                matches!(
                    result,
                    AutoCompactionStep::EndTurn(TurnOutcomeStatus::Failed, Some(ref error))
                        if !error.contains("compaction deadline expired")
                ),
                "{events:?}"
            );
            assert_eq!(engine.session.messages.as_slice(), before.as_slice());
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, Event::CompactionFailed { auto: true, .. }))
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn auto_compaction_cancellation_beats_simultaneous_deadline_without_stall() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &offline_route("http://127.0.0.1:1/v1"),
    );
    seed_compactable_history(&mut engine);
    let before = engine.session.messages.clone();
    let client = MockLlmClient::new(vec![]);
    let mut turn = TurnContext::new(1);
    let mut suppressed = false;
    let (entered, release, worker_exited) = gate_next_history_write();
    let cancel = engine.cancel_token.clone();
    let result = {
        let mut run =
            Box::pin(engine.run_auto_compaction(&client, None, &mut turn, &mut suppressed));
        until_pass_waits(run.as_mut(), entered)
            .await
            .expect("checkpoint worker entered");
        cancel.cancel();
        advance_past(COMPACTION_PROGRESS_LIMIT).await;
        tokio::time::resume();
        tokio::time::timeout(Duration::from_secs(1), run)
            .await
            .expect("cancellation must settle while checkpoint is blocked")
    };
    assert!(matches!(
        result,
        AutoCompactionStep::EndTurn(TurnOutcomeStatus::Interrupted, None)
    ));
    assert_preparing(&handle.turn_heartbeat);
    assert_eq!(engine.session.messages.as_slice(), before.as_slice());
    assert!(
        drain(&handle)
            .await
            .iter()
            .any(|event| matches!(event, Event::CompactionCancelled { auto: true, .. }))
    );
    assert!(!records.0.exists());
    release
        .send(())
        .expect("checkpoint worker was still blocked");
    worker_exited
        .await
        .expect_err("the worker dropped its exit signal");
}

#[tokio::test(start_paused = true)]
async fn compaction_cancelled_while_delivering_timeout_usage_does_not_record_a_stall() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &offline_route("http://127.0.0.1:1/v1"),
    );
    seed_compactable_history(&mut engine);
    let before = engine.session.messages.clone();
    let client = MockLlmClient::new(vec![]);
    push_usable_summary(&client);
    let mut turn = TurnContext::new(1);
    let mut suppressed = false;
    let manager = handle.subagent_manager();
    let topology_guard = manager.write().await;
    let capturing = Arc::new(tokio::sync::Notify::new());
    let tx = engine.tx_event.clone();
    let (result, id) = {
        let mut run = Box::pin(COMPACTION_TOPOLOGY_CAPTURE.scope(
            capturing.clone(),
            engine.run_auto_compaction(&client, None, &mut turn, &mut suppressed),
        ));
        until_pass_waits(run.as_mut(), capturing.notified()).await;
        let id = drain(&handle)
            .await
            .into_iter()
            .find_map(|event| match event {
                Event::CompactionStarted { id, auto: true, .. } => Some(id),
                _ => None,
            })
            .expect("compaction started");
        for _ in 0..tx.capacity() {
            tx.try_send(Event::status("held event capacity")).unwrap();
        }
        advance_past(COMPACTION_PROGRESS_LIMIT).await;
        assert!(futures_util::poll!(run.as_mut()).is_pending());
        assert_preparing(&handle.turn_heartbeat);
        handle.cancel_compaction(id.clone()).unwrap();
        drain(&handle).await;
        tokio::time::resume();
        (
            tokio::time::timeout(Duration::from_secs(1), run)
                .await
                .expect("cancellation must settle after usage delivery"),
            id,
        )
    };
    drop(topology_guard);
    assert!(matches!(result, AutoCompactionStep::Restart));
    assert!(suppressed);
    assert_eq!(engine.session.messages.as_slice(), before.as_slice());
    let events = drain(&handle).await;
    assert!(events.iter().any(|event| matches!(
        event, Event::CompactionCancelled { id: cancelled, auto: true, .. } if cancelled == &id
    )));
    assert!(events.iter().any(|event| matches!(
        event, Event::RoutedTurnUsage { usage, .. } if usage.input_tokens == 32 && usage.output_tokens == 20
    )));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::CompactionFailed { .. }))
    );
    assert!(!records.0.exists());
}

#[tokio::test(start_paused = true)]
async fn manual_compaction_settles_while_the_todo_list_is_locked() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let mut config = offline_route("http://127.0.0.1:1/v1");
    config.runtime_chat_isolated = false;
    let (mut engine, handle) = Engine::new(deterministic_engine_config(workspace.path()), &config);
    seed_compactable_history(&mut engine);
    let before = engine.session.messages.clone();
    let todos = engine.config.todos.clone();
    let todo_guard = todos.lock().await;
    for cancelled in [true, false] {
        let id = if cancelled {
            "compact-todo-cancel"
        } else {
            "compact-todo-expire"
        };
        let route = resolve_runtime_route(
            &config,
            ProviderKind::Deepseek,
            Some(&config.default_model()),
        )
        .unwrap()
        .preflight_async()
        .await
        .unwrap();
        let compaction = engine.config.compaction.clone();
        let mut run =
            Box::pin(engine.handle_manual_compaction_op(id.to_owned(), route, compaction));
        assert!(futures_util::poll!(run.as_mut()).is_pending());
        let mut events = drain(&handle).await;
        assert!(events.iter().any(|event| matches!(
            event, Event::CompactionStarted { id: started, auto: false, .. } if started == id
        )));
        if cancelled {
            handle.cancel_compaction(id).unwrap();
        } else {
            advance_past(COMPACTION_PROGRESS_LIMIT).await;
        }
        tokio::time::resume();
        tokio::time::timeout(Duration::from_secs(1), run)
            .await
            .expect("compaction must settle without the To-do lock");
        tokio::time::pause();
        events.extend(drain(&handle).await);
        if cancelled {
            assert!(events.iter().any(|event| matches!(
                event, Event::CompactionCancelled { id: stopped, auto: false, .. } if stopped == id
            )));
            assert!(!records.0.exists());
        } else {
            assert_eq!(failure_receipt(&events, false).0, id);
            records.assert_compaction_timeout(id, None).await;
        }
        assert_eq!(engine.session.messages.as_slice(), before.as_slice());
    }
    drop(todo_guard);
}

#[tokio::test(start_paused = true)]
async fn manual_compaction_deadline_fails_the_operation_without_replacing_history() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let config = offline_route("http://127.0.0.1:1/v1");
    let route = resolve_runtime_route(
        &config,
        ProviderKind::Deepseek,
        Some(&config.default_model()),
    )
    .expect("resolve manual compaction route");
    let (mut engine, handle) = Engine::new(deterministic_engine_config(workspace.path()), &config);
    seed_compactable_history(&mut engine);
    engine.session.last_request_tools = Some(vec![]);
    let before = engine.session.messages.clone();
    let compaction = engine.config.compaction.clone();
    let id = "compact-manual-deadline";
    let (entered, release, worker_exited) = gate_next_history_write();

    {
        let mut run =
            Box::pin(engine.handle_manual_compaction_op(id.to_owned(), route, compaction));
        until_pass_waits(run.as_mut(), entered)
            .await
            .expect("checkpoint worker entered");
        advance_past(COMPACTION_PROGRESS_LIMIT).await;
        tokio::time::resume();
        tokio::time::timeout(Duration::from_secs(1), run)
            .await
            .expect("manual compaction must settle while checkpoint is blocked");
        records.assert_compaction_timeout(id, None).await;
    }
    assert_eq!(engine.session.messages.as_slice(), before.as_slice());
    assert!(engine.session.compaction_summary_prompt.is_none());
    let events = drain(&handle).await;
    let (failed_id, message) = failure_receipt(&events, false);
    assert_eq!(failed_id, id);
    assert!(events.iter().any(|event| matches!(
        event,
        Event::TurnComplete {
            compaction_id: Some(terminal),
            status: TurnOutcomeStatus::Failed,
            error: Some(error),
            error_source: Some(TurnErrorSource::Runtime),
            ..
        } if terminal == id && error == message
    )));
    release
        .send(())
        .expect("checkpoint worker was still blocked");
    worker_exited
        .await
        .expect_err("the worker dropped its exit signal");
}

#[tokio::test(start_paused = true)]
async fn auto_compaction_keeps_a_slow_retry_that_outlasts_one_limit() {
    struct SlowClient(MockLlmClient);

    #[async_trait::async_trait]
    impl crate::core::model_client::ModelClient for SlowClient {
        fn provider_name(&self) -> &str {
            crate::core::model_client::ModelClient::provider_name(&self.0)
        }

        fn model(&self) -> &str {
            crate::core::model_client::ModelClient::model(&self.0)
        }

        async fn create_message(&self, request: MessageRequest) -> anyhow::Result<MessageResponse> {
            tokio::time::sleep(COMPACTION_PROGRESS_LIMIT - Duration::from_secs(60)).await;
            crate::core::model_client::ModelClient::create_message(&self.0, request).await
        }

        async fn create_message_stream(
            &self,
            request: MessageRequest,
        ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
            crate::core::model_client::ModelClient::create_message_stream(&self.0, request).await
        }

        async fn health_check(&self) -> anyhow::Result<bool> {
            Ok(true)
        }
    }

    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let (mut engine, handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &offline_route("http://127.0.0.1:1/v1"),
    );
    seed_compactable_history(&mut engine);
    let client = SlowClient(MockLlmClient::new(vec![]));
    client.0.push_message_response(
        serde_json::from_value(json!({
            "id": "unusable", "type": "message", "role": "assistant", "model": "test",
            "content": [{"type": "text", "text": ""}],
            "usage": {"input_tokens": 32, "output_tokens": 1}
        }))
        .unwrap(),
    );
    push_usable_summary(&client.0);
    let mut turn = TurnContext::new(1);
    let mut suppressed = false;
    let started = tokio::time::Instant::now();
    let result = engine
        .run_auto_compaction(&client, None, &mut turn, &mut suppressed)
        .await;
    let events = drain(&handle).await;
    let AutoCompactionStep::Proceed(pressure) = result else {
        panic!("{events:?}")
    };
    assert_eq!(
        pressure,
        turn.input_pressure(
            &engine.session.messages,
            engine.session.system_prompt.as_ref(),
            engine.session.latest_parent_input_tokens,
        )
    );
    assert!(started.elapsed() > COMPACTION_PROGRESS_LIMIT);
    assert_eq!(client.0.call_count(), 2);
    assert!(engine.session.compaction_summary_prompt.is_some());
    assert!(!records.0.exists());
}

#[tokio::test(start_paused = true)]
async fn automatic_compaction_settles_while_the_todo_list_is_locked() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let records = StallRecords::in_workspace(workspace.path());
    let mut config = offline_route("http://127.0.0.1:1/v1");
    config.runtime_chat_isolated = false;
    for emergency in [false, true] {
        let (mut engine, handle) =
            Engine::new(deterministic_engine_config(workspace.path()), &config);
        seed_compactable_history(&mut engine);
        let before = engine.session.messages.clone();
        let todos = engine.config.todos.clone();
        let todo_guard = todos.lock().await;
        let client = MockLlmClient::new(vec![]);
        let mut turn = TurnContext::new(1);
        let mut suppressed = false;
        {
            let mut run = Box::pin(async {
                if emergency {
                    let recovered = engine
                        .recover_context_overflow(&client, None, "test overflow", &mut turn)
                        .await;
                    assert!(!recovered);
                } else {
                    let step = engine
                        .run_auto_compaction(&client, None, &mut turn, &mut suppressed)
                        .await;
                    assert!(matches!(
                        step,
                        AutoCompactionStep::EndTurn(TurnOutcomeStatus::Failed, Some(_))
                    ));
                }
            });
            assert!(futures_util::poll!(run.as_mut()).is_pending());
            advance_past(COMPACTION_PROGRESS_LIMIT).await;
            tokio::time::resume();
            tokio::time::timeout(Duration::from_secs(1), run)
                .await
                .expect("compaction must settle without the To-do lock");
            tokio::time::pause();
        }
        let events = drain(&handle).await;
        let (id, _) = failure_receipt(&events, true);
        records.assert_compaction_timeout(id, Some(&turn.id)).await;
        fs::remove_dir_all(&records.0).unwrap();
        assert_eq!(client.call_count(), 0);
        assert_eq!(engine.session.messages.as_slice(), before.as_slice());
        drop(todo_guard);
    }
}

#[tokio::test(start_paused = true)]
async fn automatic_threshold_keeps_the_one_shot_path_even_when_folding_is_enabled() {
    let _env = lock_test_env();
    let workspace = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", workspace.path());
    let (mut engine, _handle) = Engine::new(
        deterministic_engine_config(workspace.path()),
        &offline_route("http://127.0.0.1:1/v1"),
    );
    seed_compactable_history(&mut engine);
    engine.config.compaction.strategy = crate::compaction::fold::CompactionStrategy::Fold;
    engine.config.compaction.effective_context_window = Some(50_000);
    engine.config.compaction.fold.recent_workspace_tokens = 10_000;
    engine.config.compaction.fold.growth_tokens = 10_000;
    let client = MockLlmClient::new(vec![]);
    push_usable_summary(&client);
    let mut turn = TurnContext::new(1);
    let mut suppressed = false;
    let step = engine
        .run_auto_compaction(&client, None, &mut turn, &mut suppressed)
        .await;
    assert!(matches!(step, AutoCompactionStep::Proceed(_)));
    let summary = engine.session.compaction_summary_prompt.as_ref().unwrap();
    assert!(
        !crate::compaction::summary_prompt_text(summary)
            .contains(crate::compaction::fold::FOLD_BLOCK_PROVENANCE_PREFIX)
    );
    assert_eq!(client.call_count(), 1);
}
