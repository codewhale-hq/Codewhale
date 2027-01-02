use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

use crate::runtime_threads::{
    RUNTIME_STORE_FAILURE_EVENT, RuntimeEventRecord, RuntimeTurnStatus, TurnItemKind,
    TurnItemLifecycleStatus, TurnRecord, manager::RuntimeThreadManager,
    manager::SharedRuntimeThreadManager, manager::summarize_text,
};

use super::{
    DESTINATION_BUSY_RETRY, EVENT_CURSOR_BATCH, ExecutionGuard, ExecutionTask, GuardAction,
    TIMELINE_SUMMARY_LIMIT, TaskExecutionEvent, TaskExecutionLimits, TaskExecutionResult,
    TaskExecutor, TaskStatus, TaskTerminalReason, deny_rules_cover,
};

const MAX_RECONCILE_SCAN_BATCHES: usize = 4_096;

pub struct EngineTaskExecutor {
    runtime_threads: SharedRuntimeThreadManager,
    limits: TaskExecutionLimits,
    answerable_waits: bool,
}

impl EngineTaskExecutor {
    #[must_use]
    pub fn new(
        runtime_threads: SharedRuntimeThreadManager,
        limits: TaskExecutionLimits,
        answerable_waits: bool,
    ) -> Self {
        Self {
            runtime_threads,
            limits,
            answerable_waits,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn answerable_waits(&self) -> bool {
        self.answerable_waits
    }
}

#[async_trait]
impl TaskExecutor for EngineTaskExecutor {
    async fn execute(
        &self,
        task: ExecutionTask,
        events: mpsc::Sender<TaskExecutionEvent>,
        cancel: CancellationToken,
    ) -> TaskExecutionResult {
        if cancel.is_cancelled() {
            return TaskExecutionResult::from_reason(TaskTerminalReason::Canceled, None);
        }
        let (thread_id, turn) = if let Some(destination) = task.destination_thread_id.clone() {
            if !task.disallowed_tools.is_empty() {
                match self.runtime_threads.get_thread(&destination).await {
                    Ok(thread)
                        if deny_rules_cover(&thread.disallowed_tools, &task.disallowed_tools) => {}
                    Ok(_) => {
                        return TaskExecutionResult::failed(format!(
                            "Destination thread {destination} does not run under the deny rules this task was created with"
                        ));
                    }
                    Err(err) => {
                        return TaskExecutionResult::failed(format!(
                            "Destination thread {destination} cannot take this turn: {err}"
                        ));
                    }
                }
            }
            let deadline = Instant::now() + self.limits.wall_time;
            let turn = loop {
                match self
                    .runtime_threads
                    .start_scheduled_turn(&destination, &task.prompt, &task.id, &task.workspace)
                    .await
                {
                    Ok(Some(turn)) => break turn,
                    Ok(None) if Instant::now() < deadline => {
                        tokio::select! {
                            () = cancel.cancelled() => {
                                return TaskExecutionResult::from_reason(
                                    TaskTerminalReason::Canceled,
                                    None,
                                );
                            }
                            () = tokio::time::sleep(DESTINATION_BUSY_RETRY) => {}
                        }
                    }
                    Ok(None) => {
                        return TaskExecutionResult::failed(format!(
                            "Destination thread {destination} stayed busy past the task wall-time budget"
                        ));
                    }
                    Err(err) => {
                        return TaskExecutionResult::failed(format!(
                            "Destination thread {destination} cannot take this turn: {err}"
                        ));
                    }
                }
            };
            (destination, turn)
        } else {
            let thread = match self
                .runtime_threads
                .create_thread_with_origin(task.thread_request(), task.thread_origin)
                .await
            {
                Ok(thread) => thread,
                Err(err) => {
                    return TaskExecutionResult::failed(format!(
                        "Failed to create runtime thread: {err}"
                    ));
                }
            };

            if cancel.is_cancelled() {
                return TaskExecutionResult::from_reason(TaskTerminalReason::Canceled, None);
            }
            match self
                .runtime_threads
                .start_task_turn(&thread.id, task.turn_request(), &task.id)
                .await
            {
                Ok(turn) => (thread.id, turn),
                Err(err) => {
                    return TaskExecutionResult::failed(format!("Failed to start task: {err}"));
                }
            }
        };

        emit_task_event(
            &events,
            TaskExecutionEvent::ThreadLinked {
                thread_id: thread_id.clone(),
                turn_id: turn.id.clone(),
            },
        )
        .await;
        emit_task_event(
            &events,
            TaskExecutionEvent::Status {
                message: format!("Task {} started", task.id),
            },
        )
        .await;

        drive_engine_turn(
            self.runtime_threads.as_ref(),
            &thread_id,
            &turn.id,
            events,
            cancel,
            self.limits,
            self.answerable_waits,
        )
        .await
    }

    async fn destination_workspace(&self, thread_id: &str) -> Option<PathBuf> {
        let thread = self.runtime_threads.get_thread(thread_id).await.ok()?;
        Some(thread.workspace)
    }

    #[cfg(any(test, feature = "test-support"))]
    fn as_engine_executor(&self) -> Option<&EngineTaskExecutor> {
        Some(self)
    }
}

fn belongs_to_task_turn(event: &RuntimeEventRecord, thread_id: &str, turn_id: &str) -> bool {
    if event.thread_id != thread_id {
        return false;
    }
    let nested = event
        .payload
        .pointer("/turn/id")
        .or_else(|| event.payload.pointer("/item/turn_id"))
        .and_then(Value::as_str);
    if nested.is_some_and(|id| id != turn_id) {
        return false;
    }
    match event.turn_id.as_deref().or(nested) {
        Some(id) => id == turn_id,
        None => event.event == RUNTIME_STORE_FAILURE_EVENT,
    }
}

pub(super) async fn drive_engine_turn(
    runtime_threads: &RuntimeThreadManager,
    thread_id: &str,
    turn_id: &str,
    events: mpsc::Sender<TaskExecutionEvent>,
    cancel: CancellationToken,
    limits: TaskExecutionLimits,
    answerable_waits: bool,
) -> TaskExecutionResult {
    let mut subscription = runtime_threads.subscribe_events();
    let mut subscription_open = true;
    let guard_started_at = Instant::now();
    let guard_started_wall = Utc::now();
    let mut guard = ExecutionGuard::new(limits, guard_started_at);
    let mut final_text = RuntimeTaskOutput::default();
    let mut cursor = 0u64;
    let mut terminal_status: Option<RuntimeTurnStatus> = None;
    let mut terminal_error: Option<String> = None;
    let mut pending_approvals: HashMap<String, Instant> = HashMap::new();
    let mut running_tools: HashSet<String> = HashSet::new();

    loop {
        let batch = match runtime_threads
            .events_from_offset_async(thread_id, cursor, Some(EVENT_CURSOR_BATCH))
            .await
        {
            Ok((batch, next_cursor)) => {
                cursor = next_cursor;
                batch
            }
            Err(err) => {
                return TaskExecutionResult {
                    status: TaskStatus::Failed,
                    result_text: final_text.into_result(true),
                    error: Some(format!("Failed to read runtime events: {err}")),
                    terminal_reason: TaskTerminalReason::Failed,
                };
            }
        };

        let more_pending = batch.len() >= EVENT_CURSOR_BATCH;
        let mut forward_aborted = false;
        for event in batch {
            if !belongs_to_task_turn(&event, thread_id, turn_id) {
                continue;
            }
            match event.event.as_str() {
                "item.started" => {
                    if event.payload.get("tool").is_some()
                        && let Some(item_id) = journal_item_id(&event)
                    {
                        running_tools.insert(item_id);
                    }
                }
                "item.completed" | "item.failed" => {
                    if let Some(item_id) = journal_item_id(&event) {
                        running_tools.remove(&item_id);
                    }
                }
                _ => {}
            }
            match event.event.as_str() {
                "approval.required" => {
                    let approval_id = event
                        .payload
                        .get("approval_id")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                        .unwrap_or_else(|| format!("approval-{}", event.seq));
                    let until = match runtime_threads.approval_decision_timeout() {
                        Some(wait) => Instant::now() + wait,
                        None => Instant::now() + limits.wall_time,
                    };
                    pending_approvals.insert(approval_id, until);
                }
                "approval.decided" => {
                    if let Some(approval_id) =
                        event.payload.get("approval_id").and_then(Value::as_str)
                    {
                        pending_approvals.remove(approval_id);
                    }
                }
                _ => {}
            }
            match event.event.as_str() {
                "approval.required" | "user_input.required" if answerable_waits => {
                    guard.begin_human_wait(journal_instant(
                        guard_started_at,
                        guard_started_wall,
                        event.timestamp,
                        Instant::now(),
                    ));
                    if !forward_aborted
                        && !emit_task_event_bounded(
                            &events,
                            TaskExecutionEvent::HumanWaitStarted {
                                at: event.timestamp,
                            },
                            &cancel,
                            guard.active_wall_deadline(),
                        )
                        .await
                    {
                        forward_aborted = true;
                    }
                }
                "approval.decided"
                | "approval.timeout"
                | "user_input.answered"
                | "user_input.canceled"
                    if answerable_waits =>
                {
                    guard.end_human_wait(journal_instant(
                        guard_started_at,
                        guard_started_wall,
                        event.timestamp,
                        Instant::now(),
                    ));
                    if !forward_aborted
                        && !emit_task_event_bounded(
                            &events,
                            TaskExecutionEvent::HumanWaitEnded {
                                at: event.timestamp,
                            },
                            &cancel,
                            guard.active_wall_deadline(),
                        )
                        .await
                    {
                        forward_aborted = true;
                    }
                }
                _ => {}
            }
            if runtime_event_is_progress(&event) {
                guard.note_progress(Instant::now());
            }
            let (maybe_terminal, forwarded) = ingest_runtime_event_bounded(
                &event,
                &mut final_text,
                &events,
                &cancel,
                guard.active_wall_deadline(),
                !forward_aborted,
            )
            .await;
            if !forwarded {
                forward_aborted = true;
            }
            if let Some((status, error)) = maybe_terminal {
                if event.event.as_str() == "approval.timeout" {
                    let _ = runtime_threads.interrupt_turn(thread_id, turn_id).await;
                }
                terminal_status = Some(status);
                terminal_error = error;
            }
        }

        if terminal_status.is_some() {
            break;
        }

        let now = Instant::now();
        pending_approvals.retain(|_, until| now < *until);
        if !pending_approvals.is_empty() {
            guard.note_progress(now);
        }

        if !running_tools.is_empty() {
            guard.note_progress(now);
            let _ = emit_task_event_bounded(
                &events,
                TaskExecutionEvent::ToolHeartbeat,
                &cancel,
                guard.active_wall_deadline(),
            )
            .await;
        }

        match guard.evaluate(now, cancel.is_cancelled(), false) {
            GuardAction::Interrupt { reason } => {
                if let Some((status, error, reconciled_text)) = reconcile_terminal_turn(
                    runtime_threads,
                    thread_id,
                    turn_id,
                    cursor,
                    Some(&mut final_text),
                )
                .await
                {
                    let result = task_result_from_turn_outcome(
                        status,
                        error,
                        reconciled_text.or_else(|| {
                            final_text.into_result(status != RuntimeTurnStatus::Completed)
                        }),
                    );
                    return guard.preserve_timeout_reason(result);
                }
                let _ = runtime_threads.interrupt_turn(thread_id, turn_id).await;
                let _ = emit_task_event_bounded(
                    &events,
                    TaskExecutionEvent::Status {
                        message: reason.receipt_message(),
                    },
                    &cancel,
                    guard.active_wall_deadline(),
                )
                .await;
                guard.note_interrupt(Instant::now(), reason);
            }
            GuardAction::Terminalize { reason } => {
                if let Some((status, error, reconciled_text)) = reconcile_terminal_turn(
                    runtime_threads,
                    thread_id,
                    turn_id,
                    cursor,
                    Some(&mut final_text),
                )
                .await
                {
                    let result = task_result_from_turn_outcome(
                        status,
                        error,
                        reconciled_text.or_else(|| {
                            final_text.into_result(status != RuntimeTurnStatus::Completed)
                        }),
                    );
                    return guard.preserve_timeout_reason(result);
                }
                return TaskExecutionResult::from_reason(reason, final_text.into_result(true));
            }
            GuardAction::Run { wait } => {
                if more_pending {
                    continue;
                }
                tokio::select! {
                    _ = cancel.cancelled(), if !cancel.is_cancelled() => {}
                    recv = subscription.recv(), if subscription_open => {
                        if matches!(recv, Err(RecvError::Closed)) {
                            subscription_open = false;
                        }
                    }
                    _ = sleep(wait) => {}
                }
            }
        }
    }

    let result = task_result_from_turn_outcome(
        terminal_status.unwrap_or(RuntimeTurnStatus::Failed),
        terminal_error,
        final_text.into_result(terminal_status != Some(RuntimeTurnStatus::Completed)),
    );
    guard.preserve_timeout_reason(result)
}

pub(super) async fn reconcile_terminal_turn(
    runtime_threads: &RuntimeThreadManager,
    thread_id: &str,
    turn_id: &str,
    start_cursor: u64,
    final_text: Option<&mut RuntimeTaskOutput>,
) -> Option<(RuntimeTurnStatus, Option<String>, Option<String>)> {
    if let Some(outcome) = load_terminal_turn_outcome(runtime_threads, thread_id, turn_id).await {
        return Some(outcome);
    }
    let mut cursor = start_cursor;
    let mut local_text = RuntimeTaskOutput::default();
    let text_sink = final_text.unwrap_or(&mut local_text);
    for _ in 0..MAX_RECONCILE_SCAN_BATCHES {
        let Ok((batch, next_cursor)) = runtime_threads
            .events_from_offset_async(thread_id, cursor, Some(EVENT_CURSOR_BATCH))
            .await
        else {
            break;
        };
        let more_pending = batch.len() >= EVENT_CURSOR_BATCH && next_cursor > cursor;
        cursor = next_cursor;
        let mut found: Option<(RuntimeTurnStatus, Option<String>)> = None;
        for event in batch {
            if !belongs_to_task_turn(&event, thread_id, turn_id) {
                continue;
            }
            update_runtime_task_output(&event, text_sink);
            if let Some(terminal) = parse_terminal_runtime_event(&event) {
                found = Some(terminal);
            }
        }
        if let Some((status, error)) = found {
            let text = text_sink.snapshot_result(status != RuntimeTurnStatus::Completed);
            return Some((status, error, text));
        }
        if !more_pending {
            break;
        }
    }
    load_terminal_turn_outcome(runtime_threads, thread_id, turn_id).await
}

async fn load_terminal_turn_outcome(
    runtime_threads: &RuntimeThreadManager,
    thread_id: &str,
    turn_id: &str,
) -> Option<(RuntimeTurnStatus, Option<String>, Option<String>)> {
    let runtime = runtime_threads.clone();
    let thread_id = thread_id.to_string();
    let turn_id = turn_id.to_string();
    tokio::task::spawn_blocking(move || {
        let turn = runtime.load_turn_record(&turn_id).ok()?;
        if turn.thread_id != thread_id || turn.status.is_active_work() {
            return None;
        }
        let result_text = extract_turn_final_message(&runtime, &turn);
        Some((turn.status, turn.error, result_text))
    })
    .await
    .ok()
    .flatten()
}

fn extract_turn_final_message(
    runtime_threads: &RuntimeThreadManager,
    turn: &TurnRecord,
) -> Option<String> {
    let allow_partial = turn.status != RuntimeTurnStatus::Completed;
    for item_id in turn.item_ids.iter().rev() {
        let Ok(item) = runtime_threads.load_item_record(item_id) else {
            continue;
        };
        if item.turn_id != turn.id || item.kind != TurnItemKind::AgentMessage {
            continue;
        }
        if !allow_partial && item.status != TurnItemLifecycleStatus::Completed {
            continue;
        }
        let raw = item.detail.unwrap_or(item.summary);
        if let Some(text) = optional_nonzero_text(raw) {
            return Some(text);
        }
    }
    None
}

pub(super) fn task_result_from_turn_outcome(
    status: RuntimeTurnStatus,
    error: Option<String>,
    result_text: Option<String>,
) -> TaskExecutionResult {
    match status {
        RuntimeTurnStatus::Completed => TaskExecutionResult {
            status: TaskStatus::Completed,
            result_text,
            error: None,
            terminal_reason: TaskTerminalReason::Completed,
        },
        RuntimeTurnStatus::Interrupted | RuntimeTurnStatus::Canceled => TaskExecutionResult {
            status: TaskStatus::Canceled,
            result_text,
            error: None,
            terminal_reason: TaskTerminalReason::Canceled,
        },
        RuntimeTurnStatus::Queued | RuntimeTurnStatus::InProgress | RuntimeTurnStatus::Failed => {
            TaskExecutionResult {
                status: TaskStatus::Failed,
                result_text,
                error: error.or_else(|| Some(TaskTerminalReason::Failed.receipt_message())),
                terminal_reason: TaskTerminalReason::Failed,
            }
        }
    }
}

pub(super) fn journal_instant(
    anchor: Instant,
    anchor_wall: DateTime<Utc>,
    timestamp: DateTime<Utc>,
    now: Instant,
) -> Instant {
    let mapped = match timestamp.signed_duration_since(anchor_wall).to_std() {
        Ok(offset) => anchor.checked_add(offset).unwrap_or(now),
        Err(_) => anchor,
    };
    mapped.min(now)
}

async fn emit_task_event(events: &mpsc::Sender<TaskExecutionEvent>, event: TaskExecutionEvent) {
    let _ = events.send(event).await;
}

async fn emit_task_event_bounded(
    events: &mpsc::Sender<TaskExecutionEvent>,
    event: TaskExecutionEvent,
    cancel: &CancellationToken,
    wall_deadline: Option<Instant>,
) -> bool {
    match wall_deadline {
        Some(deadline) => tokio::select! {
            biased;
            sent = events.send(event) => sent.is_ok(),
            () = cancel.cancelled() => false,
            () = tokio::time::sleep_until(deadline) => false,
        },
        None => tokio::select! {
            biased;
            sent = events.send(event) => sent.is_ok(),
            () = cancel.cancelled() => false,
        },
    }
}

pub(super) fn optional_nonzero_text(text: String) -> Option<String> {
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

#[derive(Default)]
pub(super) struct RuntimeTaskOutput {
    text: String,
    completed: bool,
}

impl RuntimeTaskOutput {
    pub(super) fn into_result(self, allow_partial: bool) -> Option<String> {
        (self.completed || allow_partial)
            .then(|| optional_nonzero_text(self.text))
            .flatten()
    }

    fn snapshot_result(&self, allow_partial: bool) -> Option<String> {
        (self.completed || allow_partial)
            .then(|| optional_nonzero_text(self.text.clone()))
            .flatten()
    }
}

pub(super) fn append_message_delta(result_text: &mut String, event: &TaskExecutionEvent) {
    if let TaskExecutionEvent::MessageDelta { content } = event {
        result_text.push_str(content);
    }
}

fn runtime_event_is_progress(event: &RuntimeEventRecord) -> bool {
    matches!(
        event.event.as_str(),
        "item.delta" | "item.started" | "item.completed" | "item.failed" | "turn.completed"
    )
}

fn journal_item_id(event: &RuntimeEventRecord) -> Option<String> {
    event
        .payload
        .get("item")
        .and_then(|item| item.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn update_runtime_task_output(event: &RuntimeEventRecord, final_text: &mut RuntimeTaskOutput) {
    match event.event.as_str() {
        "item.delta" => {
            if event.payload.get("kind").and_then(Value::as_str) == Some("agent_message")
                && let Some(content) = event.payload.get("delta").and_then(Value::as_str)
            {
                final_text.text.push_str(content);
                final_text.completed = false;
            }
        }
        "item.started" => {
            if event.payload.pointer("/item/kind").and_then(Value::as_str) == Some("agent_message")
            {
                *final_text = RuntimeTaskOutput::default();
            }
        }
        "item.completed" | "item.failed" => {
            if let Some(item) = event.payload.get("item")
                && item.get("kind").and_then(Value::as_str) == Some("agent_message")
            {
                final_text.text = item
                    .get("detail")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("summary").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_string();
                final_text.completed = event.event == "item.completed";
            }
        }
        _ => {}
    }
}

fn parse_terminal_runtime_event(
    event: &RuntimeEventRecord,
) -> Option<(RuntimeTurnStatus, Option<String>)> {
    match event.event.as_str() {
        "turn.completed" => {
            if let Some(turn_payload) = event.payload.get("turn") {
                let status = turn_payload
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("failed");
                let terminal_status = match status {
                    "completed" => RuntimeTurnStatus::Completed,
                    "interrupted" => RuntimeTurnStatus::Interrupted,
                    "canceled" => RuntimeTurnStatus::Canceled,
                    _ => RuntimeTurnStatus::Failed,
                };
                let terminal_error = turn_payload
                    .get("error")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                Some((terminal_status, terminal_error))
            } else {
                Some((RuntimeTurnStatus::Completed, None))
            }
        }
        RUNTIME_STORE_FAILURE_EVENT => {
            let message = event
                .payload
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Session runtime store failure")
                .to_string();
            event
                .payload
                .get("terminal")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                .then_some((RuntimeTurnStatus::Failed, Some(message)))
        }
        "approval.timeout" => Some((
            RuntimeTurnStatus::Failed,
            Some(
                "Tool approval was not answered within the decision window; the runtime denied the tool and the run stopped."
                    .to_string(),
            ),
        )),
        _ => None,
    }
}

#[cfg(test)]
pub(super) async fn ingest_runtime_event(
    event: &RuntimeEventRecord,
    final_text: &mut RuntimeTaskOutput,
    events: &mpsc::Sender<TaskExecutionEvent>,
) -> Option<(RuntimeTurnStatus, Option<String>)> {
    ingest_runtime_event_bounded(
        event,
        final_text,
        events,
        &CancellationToken::new(),
        None,
        true,
    )
    .await
    .0
}

async fn ingest_runtime_event_bounded(
    event: &RuntimeEventRecord,
    final_text: &mut RuntimeTaskOutput,
    events: &mpsc::Sender<TaskExecutionEvent>,
    cancel: &CancellationToken,
    wall_deadline: Option<Instant>,
    forward_events: bool,
) -> (Option<(RuntimeTurnStatus, Option<String>)>, bool) {
    let mut forwarded = forward_events;
    if forwarded {
        forwarded = emit_task_event_bounded(
            events,
            TaskExecutionEvent::RuntimeEvent {
                seq: event.seq,
                event: event.event.clone(),
                summary: summarize_text(&event.payload.to_string(), TIMELINE_SUMMARY_LIMIT),
            },
            cancel,
            wall_deadline,
        )
        .await;
    }

    update_runtime_task_output(event, final_text);

    match event.event.as_str() {
        "item.delta" => {
            let kind = event
                .payload
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if kind == "agent_message" {
                if forwarded
                    && let Some(content) = event.payload.get("delta").and_then(Value::as_str)
                {
                    forwarded = emit_task_event_bounded(
                        events,
                        TaskExecutionEvent::MessageDelta {
                            content: content.to_string(),
                        },
                        cancel,
                        wall_deadline,
                    )
                    .await;
                }
            } else if kind == "tool_call" && forwarded {
                let output = event
                    .payload
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                forwarded = emit_task_event_bounded(
                    events,
                    TaskExecutionEvent::ToolProgress {
                        id: event.item_id.clone().unwrap_or_default(),
                        output,
                    },
                    cancel,
                    wall_deadline,
                )
                .await;
            }
            (None, forwarded)
        }
        "item.started" => {
            if forwarded && let Some(tool) = event.payload.get("tool") {
                let id = tool
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let name = tool
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let input = tool.get("input").cloned().unwrap_or_else(|| json!({}));
                forwarded = emit_task_event_bounded(
                    events,
                    TaskExecutionEvent::ToolStarted { id, name, input },
                    cancel,
                    wall_deadline,
                )
                .await;
            }
            (None, forwarded)
        }
        "item.completed" | "item.failed" => {
            if forwarded && let Some(item) = event.payload.get("item") {
                let kind = item.get("kind").and_then(Value::as_str).unwrap_or_default();
                if kind == "tool_call" || kind == "file_change" || kind == "command_execution" {
                    let metadata = item.get("metadata");
                    let id = metadata
                        .and_then(|meta| {
                            meta.get("tool_result_for")
                                .or_else(|| meta.get("tool_use_id"))
                                .or_else(|| meta.get("tool_call_id"))
                        })
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .or_else(|| item.get("id").and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_string();
                    let name = metadata
                        .and_then(|meta| meta.get("tool_name"))
                        .and_then(Value::as_str)
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| {
                            item.get("summary")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .split(':')
                                .next()
                                .unwrap_or("tool")
                                .trim()
                        })
                        .to_string();
                    let output = item
                        .get("detail")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    forwarded = emit_task_event_bounded(
                        events,
                        TaskExecutionEvent::ToolCompleted {
                            id,
                            name,
                            success: event.event == "item.completed",
                            output,
                            metadata: metadata.cloned(),
                        },
                        cancel,
                        wall_deadline,
                    )
                    .await;
                } else if kind == "status" {
                    let message = item
                        .get("detail")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("summary").and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_string();
                    forwarded = emit_task_event_bounded(
                        events,
                        TaskExecutionEvent::Status { message },
                        cancel,
                        wall_deadline,
                    )
                    .await;
                } else if kind == "error" {
                    let message = item
                        .get("detail")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("summary").and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_string();
                    forwarded = emit_task_event_bounded(
                        events,
                        TaskExecutionEvent::Error { message },
                        cancel,
                        wall_deadline,
                    )
                    .await;
                }
            }
            (None, forwarded)
        }
        RUNTIME_STORE_FAILURE_EVENT => {
            if forwarded {
                let message = event
                    .payload
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Session runtime store failure")
                    .to_string();
                forwarded = emit_task_event_bounded(
                    events,
                    TaskExecutionEvent::Error { message },
                    cancel,
                    wall_deadline,
                )
                .await;
            }
            (parse_terminal_runtime_event(event), forwarded)
        }
        _ => (parse_terminal_runtime_event(event), forwarded),
    }
}

#[cfg(test)]
mod task_turn_filter_tests {
    use super::*;

    #[test]
    fn unscoped_or_conflicting_completions_cannot_settle_a_different_turn() {
        let mut event = RuntimeEventRecord {
            schema_version: 1,
            seq: 1,
            timestamp: Utc::now(),
            thread_id: "thread".into(),
            turn_id: None,
            item_id: None,
            event: "turn.completed".into(),
            payload: json!({}),
        };
        assert!(!belongs_to_task_turn(&event, "thread", "current"));
        event.payload = json!({"turn": {"id": "earlier"}});
        event.turn_id = Some("current".into());
        assert!(!belongs_to_task_turn(&event, "thread", "current"));
        event.turn_id = None;
        assert!(belongs_to_task_turn(&event, "thread", "earlier"));
        assert!(!belongs_to_task_turn(&event, "other", "earlier"));
        event.event = RUNTIME_STORE_FAILURE_EVENT.into();
        event.payload = json!({"terminal": true});
        assert!(belongs_to_task_turn(&event, "thread", "current"));
    }
}
