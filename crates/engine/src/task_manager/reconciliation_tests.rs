use super::*;
use crate::llm_client::mock::{MockLlmClient, canned};
use std::sync::atomic::Ordering;

async fn test_runtime_with_mock(
    root: &Path,
    mock: Arc<MockLlmClient>,
) -> Result<Arc<RuntimeThreadManager>> {
    let mut cfg = Config::default().with_legacy_root(
        Some("task-reconciliation-test-key".to_string()),
        Some("http://127.0.0.1:1/v1".to_string()),
    );
    cfg.set_feature("mcp", false).unwrap();
    cfg.set_feature("subagents", false).unwrap();
    let runtime = Arc::new(RuntimeThreadManager::open(
        cfg,
        root.to_path_buf(),
        RuntimeThreadManagerConfig::from_task_data_dir(root.join("runtime")),
    )?);
    runtime.set_test_model_client(mock);
    Ok(runtime)
}

async fn wait_for_runtime_turn_settled_with_event(
    runtime: &RuntimeThreadManager,
    thread_id: &str,
    turn_id: &str,
) -> Result<crate::runtime_threads::TurnRecord> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let turn = runtime.load_turn_record(turn_id)?;
        let has_terminal_event = runtime
            .events_since(thread_id, None)?
            .iter()
            .any(|ev| ev.event == "turn.completed" && ev.turn_id.as_deref() == Some(turn_id));
        if !turn.status.is_active_work() && has_terminal_event {
            return Ok(turn);
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "turn {turn_id} did not settle with turn.completed before timeout"
        );
        sleep(Duration::from_millis(10)).await;
    }
}

struct LinkedStallingExecutor {
    thread_id: String,
    turn_id: String,
}

#[async_trait]
impl TaskExecutor for LinkedStallingExecutor {
    async fn execute(
        &self,
        _task: ExecutionTask,
        events: mpsc::Sender<TaskExecutionEvent>,
        _cancel: CancellationToken,
    ) -> TaskExecutionResult {
        let _ = events
            .send(TaskExecutionEvent::ThreadLinked {
                thread_id: self.thread_id.clone(),
                turn_id: self.turn_id.clone(),
            })
            .await;
        std::future::pending::<()>().await;
        unreachable!()
    }
}

struct CompleteDuringWallGraceExecutor {
    result_text: String,
}

#[async_trait]
impl TaskExecutor for CompleteDuringWallGraceExecutor {
    async fn execute(
        &self,
        _task: ExecutionTask,
        events: mpsc::Sender<TaskExecutionEvent>,
        cancel: CancellationToken,
    ) -> TaskExecutionResult {
        loop {
            tokio::select! {
                () = cancel.cancelled() => {
                    return TaskExecutionResult {
                        status: TaskStatus::Completed,
                        result_text: Some(self.result_text.clone()),
                        error: None,
                        terminal_reason: TaskTerminalReason::Completed,
                    };
                }
                () = sleep(Duration::from_millis(20)) => {
                    let _ = events
                        .send(TaskExecutionEvent::MessageDelta {
                            content: "working ".to_string(),
                        })
                        .await;
                }
            }
        }
    }
}

struct DeltaBurstExecutor {
    delta_count: usize,
}

#[async_trait]
impl TaskExecutor for DeltaBurstExecutor {
    async fn execute(
        &self,
        _task: ExecutionTask,
        events: mpsc::Sender<TaskExecutionEvent>,
        _cancel: CancellationToken,
    ) -> TaskExecutionResult {
        for idx in 0..self.delta_count {
            let _ = events
                .send(TaskExecutionEvent::RuntimeEvent {
                    seq: (idx + 1) as u64,
                    event: "item.delta".to_string(),
                    summary: format!("chunk-{idx}"),
                })
                .await;
            let _ = events
                .send(TaskExecutionEvent::ToolProgress {
                    id: "tool_burst".to_string(),
                    output: format!("chunk-{idx}"),
                })
                .await;
        }
        TaskExecutionResult {
            status: TaskStatus::Completed,
            result_text: Some("burst finished".to_string()),
            error: None,
            terminal_reason: TaskTerminalReason::Completed,
        }
    }
}

#[tokio::test]
async fn item_delta_burst_overflowing_broadcast_and_channel_completes_without_timeout() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let runtime = Arc::new(RuntimeThreadManager::open(
        Config::default(),
        root.path().to_path_buf(),
        RuntimeThreadManagerConfig::from_task_data_dir(root.path().join("runtime")),
    )?);
    let thread = runtime
        .create_thread(CreateThreadRequest::default())
        .await?;
    let turn_id = "turn_delta_burst_lag";
    let mut subscriber = runtime.subscribe_events();
    let burst_count = 1_100usize;
    for idx in 0..burst_count {
        runtime
            .emit_event_for_test(
                &thread.id,
                Some(turn_id),
                "item.delta",
                json!({
                    "kind": "tool_call",
                    "delta": format!("chunk-{idx}\n"),
                }),
            )
            .await?;
    }
    runtime
        .emit_event_for_test(
            &thread.id,
            Some(turn_id),
            "item.completed",
            json!({
                "item": {
                    "id": "item_final_msg",
                    "kind": "agent_message",
                    "detail": "final burst report",
                }
            }),
        )
        .await?;
    runtime
        .emit_event_for_test(
            &thread.id,
            Some(turn_id),
            "turn.completed",
            json!({ "turn": { "status": "completed" } }),
        )
        .await?;
    assert!(matches!(
        subscriber.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_))
    ));

    let (tx, mut rx) = mpsc::channel(8);
    let slow_consumer = tokio::spawn(async move {
        while rx.recv().await.is_some() {
            sleep(Duration::from_millis(5)).await;
        }
    });
    let result = drive_engine_turn(
        runtime.as_ref(),
        &thread.id,
        turn_id,
        tx,
        CancellationToken::new(),
        TaskExecutionLimits {
            wall_time: Duration::from_millis(120),
            idle_progress: Duration::from_secs(5),
            cancel_grace: Duration::from_millis(60),
            persist_debounce: Duration::from_millis(10),
            human_wait_cap: Duration::from_secs(60),
        },
        false,
    )
    .await;
    slow_consumer.abort();
    assert_eq!(result.status, TaskStatus::Completed, "{result:?}");
    assert_eq!(result.terminal_reason, TaskTerminalReason::Completed);
    assert_eq!(result.result_text.as_deref(), Some("final burst report"));
    assert!(result.error.is_none());
    runtime.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn drive_engine_turn_reconciles_completed_turn_record_on_wall_timeout() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mock = Arc::new(MockLlmClient::new(vec![canned::simple_text_turn(
        "persisted turn answer",
    )]));
    let runtime = test_runtime_with_mock(root.path(), mock).await?;
    let thread = runtime
        .create_thread(CreateThreadRequest {
            workspace: Some(root.path().to_path_buf()),
            ..Default::default()
        })
        .await?;
    let turn = Box::pin(runtime.start_turn(
        &thread.id,
        StartTurnRequest {
            prompt: "complete before deadline".to_string(),
            ..Default::default()
        },
    ))
    .await?;
    let settled =
        wait_for_runtime_turn_settled_with_event(runtime.as_ref(), &thread.id, &turn.id).await?;
    assert_eq!(settled.status, RuntimeTurnStatus::Completed);

    let events_path = runtime.events_path_for_test(&thread.id)?;
    let raw = fs::read_to_string(&events_path)?;
    let filtered = raw
        .lines()
        .filter(|line| !line.contains("\"turn.completed\""))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&events_path, format!("{filtered}\n"))?;

    let (tx, mut rx) = mpsc::channel(64);
    let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let result = drive_engine_turn(
        runtime.as_ref(),
        &thread.id,
        &turn.id,
        tx,
        CancellationToken::new(),
        TaskExecutionLimits {
            wall_time: Duration::from_millis(80),
            idle_progress: Duration::from_secs(5),
            cancel_grace: Duration::from_millis(40),
            persist_debounce: Duration::from_millis(10),
            human_wait_cap: Duration::from_secs(60),
        },
        false,
    )
    .await;
    drain.abort();
    assert_eq!(result.status, TaskStatus::Completed, "{result:?}");
    assert_eq!(result.terminal_reason, TaskTerminalReason::Completed);
    assert_eq!(result.result_text.as_deref(), Some("persisted turn answer"));
    assert!(result.error.is_none());
    runtime.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn wall_time_deadline_reconciles_already_completed_turn_in_task_manager() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mock = Arc::new(MockLlmClient::new(vec![canned::simple_text_turn(
        "authoritative turn report",
    )]));
    let runtime = test_runtime_with_mock(root.path(), mock).await?;
    let thread = runtime
        .create_thread(CreateThreadRequest {
            workspace: Some(root.path().to_path_buf()),
            ..Default::default()
        })
        .await?;
    let turn = Box::pin(runtime.start_turn(
        &thread.id,
        StartTurnRequest {
            prompt: "produce authoritative report".to_string(),
            ..Default::default()
        },
    ))
    .await?;
    let settled =
        wait_for_runtime_turn_settled_with_event(runtime.as_ref(), &thread.id, &turn.id).await?;
    assert_eq!(settled.status, RuntimeTurnStatus::Completed);

    let cfg = TaskManagerConfig {
        data_dir: root.path().join("tasks"),
        worker_count: 1,
        default_workspace: root.path().to_path_buf(),
        default_model: "mock-model".to_string(),
        default_mode: "agent".to_string(),
        allow_shell: false,
        trust_mode: false,
        execution_limits: TaskExecutionLimits {
            wall_time: Duration::from_millis(120),
            idle_progress: Duration::from_secs(5),
            cancel_grace: Duration::from_millis(50),
            persist_debounce: Duration::from_millis(10),
            human_wait_cap: Duration::from_secs(60),
        },
        human_waits_answerable: false,
    };
    let identity = runtime.task_execution_identity();
    let manager = Box::pin(TaskManager::start_with_executor_and_runtime(
        cfg,
        Arc::new(LinkedStallingExecutor {
            thread_id: thread.id.clone(),
            turn_id: turn.id.clone(),
        }),
        Some(Arc::clone(&runtime)),
        identity,
    ))
    .await?;

    let task = manager
        .add_task(NewTaskRequest::from_prompt("reconcile completed turn"))
        .await?;
    let finished = wait_for_terminal_state(&manager, &task.id, Duration::from_secs(10)).await?;
    assert_eq!(finished.status, TaskStatus::Completed, "{finished:?}");
    assert_eq!(finished.terminal_reason.as_deref(), Some("completed"));
    assert!(finished.error.is_none());
    assert_eq!(
        finished.result_summary.as_deref(),
        Some("authoritative turn report")
    );
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn completed_result_during_wall_timeout_grace_is_not_overwritten_as_canceled() -> Result<()> {
    let root = tempfile::tempdir()?;
    let cfg = TaskManagerConfig {
        data_dir: root.path().join("tasks"),
        worker_count: 1,
        default_workspace: root.path().to_path_buf(),
        default_model: "mock-model".to_string(),
        default_mode: "agent".to_string(),
        allow_shell: false,
        trust_mode: false,
        execution_limits: TaskExecutionLimits {
            wall_time: Duration::from_millis(120),
            idle_progress: Duration::from_secs(5),
            cancel_grace: Duration::from_millis(500),
            persist_debounce: Duration::from_millis(10),
            human_wait_cap: Duration::from_secs(60),
        },
        human_waits_answerable: false,
    };
    let manager = Box::pin(TaskManager::start_with_executor(
        cfg,
        Arc::new(CompleteDuringWallGraceExecutor {
            result_text: "finished right on deadline".to_string(),
        }),
    ))
    .await?;

    let task = manager
        .add_task(NewTaskRequest::from_prompt("finish during wall grace"))
        .await?;
    let finished = wait_for_terminal_state(&manager, &task.id, Duration::from_secs(10)).await?;
    assert_eq!(finished.status, TaskStatus::Completed, "{finished:?}");
    assert_eq!(finished.terminal_reason.as_deref(), Some("completed"));
    assert!(finished.error.is_none());
    assert_eq!(
        finished.result_summary.as_deref(),
        Some("finished right on deadline")
    );
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn genuine_wall_time_timeout_still_fails_when_turn_remains_in_progress() -> Result<()> {
    let root = tempfile::tempdir()?;
    let runtime = Arc::new(RuntimeThreadManager::open(
        Config::default(),
        root.path().to_path_buf(),
        RuntimeThreadManagerConfig::from_task_data_dir(root.path().join("runtime")),
    )?);
    let thread = runtime
        .create_thread(CreateThreadRequest::default())
        .await?;
    let cfg = TaskManagerConfig {
        data_dir: root.path().join("tasks"),
        worker_count: 1,
        default_workspace: root.path().to_path_buf(),
        default_model: "mock-model".to_string(),
        default_mode: "agent".to_string(),
        allow_shell: false,
        trust_mode: false,
        execution_limits: TaskExecutionLimits {
            wall_time: Duration::from_millis(120),
            idle_progress: Duration::from_secs(5),
            cancel_grace: Duration::from_millis(50),
            persist_debounce: Duration::from_millis(10),
            human_wait_cap: Duration::from_secs(60),
        },
        human_waits_answerable: false,
    };
    let identity = runtime.task_execution_identity();
    let manager = Box::pin(TaskManager::start_with_executor_and_runtime(
        cfg,
        Arc::new(LinkedStallingExecutor {
            thread_id: thread.id.clone(),
            turn_id: "turn_still_running".to_string(),
        }),
        Some(Arc::clone(&runtime)),
        identity,
    ))
    .await?;

    let task = manager
        .add_task(NewTaskRequest::from_prompt("genuine wall timeout"))
        .await?;
    let finished = wait_for_terminal_state(&manager, &task.id, Duration::from_secs(10)).await?;
    assert_eq!(finished.status, TaskStatus::Failed, "{finished:?}");
    assert_eq!(finished.terminal_reason.as_deref(), Some("wall_timeout"));
    assert_eq!(
        finished.error.as_deref(),
        Some("Task exceeded its wall-time deadline without completing")
    );
    manager.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn task_manager_batches_high_volume_delta_burst_without_per_event_reloads() -> Result<()> {
    let root = tempfile::tempdir()?;
    let delta_count = 1_200usize;
    let cfg = TaskManagerConfig {
        data_dir: root.path().join("tasks"),
        worker_count: 1,
        default_workspace: root.path().to_path_buf(),
        default_model: "mock-model".to_string(),
        default_mode: "agent".to_string(),
        allow_shell: false,
        trust_mode: false,
        execution_limits: TaskExecutionLimits {
            wall_time: Duration::from_secs(15),
            idle_progress: Duration::from_secs(10),
            cancel_grace: Duration::from_millis(200),
            persist_debounce: Duration::from_millis(50),
            human_wait_cap: Duration::from_secs(60),
        },
        human_waits_answerable: false,
    };
    let manager = Box::pin(TaskManager::start_with_executor(
        cfg,
        Arc::new(DeltaBurstExecutor { delta_count }),
    ))
    .await?;
    manager.store_loads.store(0, Ordering::Relaxed);

    let task = manager
        .add_task(NewTaskRequest::from_prompt("high volume streaming deltas"))
        .await?;
    let finished = wait_for_terminal_state(&manager, &task.id, Duration::from_secs(15)).await?;
    let loads = manager.store_loads.load(Ordering::Relaxed);
    assert_eq!(finished.status, TaskStatus::Completed, "{finished:?}");
    assert_eq!(finished.terminal_reason.as_deref(), Some("completed"));
    assert_eq!(finished.runtime_event_count, delta_count);
    assert!(
        loads < delta_count / 4,
        "expected batched event ingestion to avoid reloading the task store on every event (loads={loads}, delta_count={delta_count})"
    );
    manager.shutdown_and_wait().await?;
    Ok(())
}
