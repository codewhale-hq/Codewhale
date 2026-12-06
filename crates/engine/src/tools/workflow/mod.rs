//! Model-facing Workflow runner over the live sub-agent runtime.
//!
//! The Python VM stays in `codewhale-workflow-py`; this module supplies the TUI
//! driver that turns each `task(...)` call into a real `SubAgentManager` spawn.

#[cfg(test)]
mod shortlist_tests;
mod verified_candidate;

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use codewhale_workflow::{FleetRoleMap, resolve_workflow_agent};
use codewhale_workflow_py::{
    DriverError, ProgressEvent, SCHEMA_RAW_PREVIEW_CHARS, SpawnedTask, TaskCompletion, TaskRequest,
    WORKFLOW_MAX_CONCURRENT, WorkflowDriver, WorkflowRunCancel, WorkflowVm,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::core::events::Event;
use crate::tools::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec,
    optional_bool, optional_str,
};
use crate::tools::subagent::{
    SharedSubAgentManager, SubAgentCompletion, SubAgentManager, SubAgentResult, SubAgentRuntime,
    SubAgentStatus, WorkflowTaskSpawnIdentity, WorkflowTaskSpawnMetadata, send_terminal_event,
    spawn_workflow_task,
};
use crate::tools::verifier::run_workflow_completion_gates;
use crate::tools::workflow_plan_approval::{
    WorkflowPlanApprovalReceipt, analyze_workflow_plan_approval, workflow_approval_requirement_for,
};
use crate::work_graph::{
    CancelOutcome, EvidenceKind, EvidenceRef, OperationIntent, OperationObservation,
    OperationOwnerSnapshot, OwnerState, SharedWorkRuntime,
};
use codewhale_agent_contract::role::public_role_label;
use codewhale_util::utils::spawn_supervised;
use verified_candidate::{VerifiedCandidateEvaluator, authorized_workflow_source};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum IrWorkflowRunStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    BudgetExceeded,
}

/// Keep promoted artifacts compact without clipping ordinary evidence reports.
/// A 900-character cap cut six-line source receipts in half during live Fleet
/// acceptance, so downstream roles could not evaluate evidence the host had
/// already approved.

/// Model-facing run-record payloads carry only the newest events; the full
/// stream persists per-event in `.codewhale/workflow-runs.jsonl` (#2974).
const WORKFLOW_RESULT_EVENTS_TAIL: usize = 50;
/// Bounded tail for free-form progress lines in model-facing payloads.
const WORKFLOW_RESULT_PROGRESS_TAIL: usize = 20;
/// Bounded tail for rejected child dispatches in the model-facing payload.
/// The durable run journal retains the complete failure ledger.
const WORKFLOW_RESULT_DISPATCH_FAILURES_TAIL: usize = 12;
/// Per-field cap for one model-facing dispatch-failure receipt.
const WORKFLOW_RESULT_DISPATCH_FAILURE_FIELD_MAX_CHARS: usize = 320;
/// Char cap for the VM `result` / `verification` values in model-facing
/// payloads (matches the handoff compaction budget); oversized values
/// collapse to a preview plus a journal pointer.
const WORKFLOW_RESULT_VALUE_MAX_CHARS: usize = 4_000;
/// Char cap per leaf output preview inside the model-facing execution
/// receipt; full child output stays retrievable via the worker ledger and
/// the journal.
const WORKFLOW_RESULT_LEAF_OUTPUT_MAX_CHARS: usize = 500;
const WORKFLOW_COMPLETION_MAX_BYTES: usize = 8 * 1024;
const WORKFLOW_SOURCE_MAX_BYTES: usize = 1024 * 1024;
/// Stated upper bound for a bounded model-facing run-record payload; the
/// payload tests assert every `start`/`run`/`status` result stays below it.
const WORKFLOW_RESULT_MAX_CHARS: usize = 24_000;
/// In-memory (and snapshot) event retention per run: only the newest events
/// are kept; older ones remain in the per-event journal lines (#2974).
const WORKFLOW_RUN_EVENTS_MAX_RETAINED: usize = 1_000;
/// In-memory progress retention per run. Progress is journaled line-by-line,
/// so the owner record only needs a bounded newest tail for status/history.
const WORKFLOW_RUN_PROGRESS_MAX_RETAINED: usize = 1_000;
/// In-memory structured dispatch-failure retention per run. The exact count
/// is stored separately and each rejection remains durable as a typed event.
const WORKFLOW_RUN_DISPATCH_FAILURES_MAX_RETAINED: usize = WORKFLOW_RESULT_DISPATCH_FAILURES_TAIL;
/// Progress lines the host detail projection keeps for the run manager's
/// detail pane — the newest few, matching what a human scans at a glance.
const HOST_RUN_PROGRESS_TAIL: usize = 3;

#[derive(Clone)]
pub struct WorkflowTool {
    manager: SharedSubAgentManager,
    runtime: SubAgentRuntime,
    approval_decision: &'static str,
}

impl WorkflowTool {
    #[must_use]
    pub fn new(manager: SharedSubAgentManager, runtime: SubAgentRuntime) -> Self {
        Self {
            manager,
            runtime,
            approval_decision: "approved",
        }
    }

    /// Mark execution as approved by the user's explicit `workflow run`
    /// command rather than by an Engine tool-call approval gate.
    #[must_use]
    pub fn with_explicit_cli_approval(mut self) -> Self {
        self.approval_decision = "approved_explicit_cli_command";
        self
    }
}

type SharedWorkflowRuns = Arc<Mutex<HashMap<String, WorkflowRunRecord>>>;
type SharedWorkflowControllers = Arc<Mutex<HashMap<String, Arc<WorkflowRunController>>>>;
type SharedWorkflowLifecycles = Arc<Mutex<HashMap<String, WorkflowWorkLifecycle>>>;

#[derive(Clone)]
struct WorkflowWorkLifecycle {
    work: SharedWorkRuntime,
    session_id: String,
    external: String,
}

impl WorkflowWorkLifecycle {
    fn register(
        context: &ToolContext,
        run_id: &str,
        title: &str,
    ) -> Result<Option<Self>, ToolError> {
        let Some(work) = context.runtime.work.clone() else {
            return Ok(None);
        };
        let lifecycle = Self {
            work,
            session_id: context.state_namespace.clone(),
            external: format!("workflow:{run_id}"),
        };
        // Work-graph registration is observability bookkeeping: a transiently
        // busy To-do/Plan state must not veto the run. Unbound workflows keep
        // every later reconcile skipped (`if let Some(lifecycle)` at the call
        // sites, and `attach_bound_workflow_lifecycles` binds by lookup).
        if let Err(err) = lifecycle.work.register_operation(
            &lifecycle.session_id,
            OperationIntent::new(
                lifecycle.external.clone(),
                title,
                true,
                "workflow",
                format!("workflow:{run_id}:start"),
            ),
        ) {
            tracing::warn!(
                run_id = %run_id,
                error = %err,
                "workflow work-graph registration skipped; running unbound"
            );
            return Ok(None);
        }
        Ok(Some(lifecycle))
    }

    fn for_bound(context: &ToolContext, run_id: &str) -> Option<Self> {
        let work = context.runtime.work.clone()?;
        let external = format!("workflow:{run_id}");
        work.has_operation_binding(Some(&context.state_namespace), &external)
            .then(|| Self {
                work,
                session_id: context.state_namespace.clone(),
                external,
            })
    }

    fn reconcile_record(&self, record: &WorkflowRunRecord) -> Result<bool, String> {
        let output = record.result.as_ref().and_then(|result| {
            serde_json::to_vec(result).ok().and_then(|bytes| {
                EvidenceRef::new(
                    EvidenceKind::Receipt {
                        owner: "workflow".to_string(),
                    },
                    format!("workflow:{}:result", record.run_id),
                    Some(u64::try_from(bytes.len()).unwrap_or(u64::MAX)),
                    false,
                )
                .ok()
            })
        });
        let state = owner_state_for_run_status(record.status);
        let mut snapshot = OperationOwnerSnapshot::new(
            self.external.clone(),
            state,
            record.lifecycle_seq,
            i64::try_from(record.completed_at_ms.unwrap_or(record.started_at_ms))
                .unwrap_or(i64::MAX),
        );
        if let Some(output) = output {
            snapshot = snapshot.with_output(output);
        }
        self.work.reconcile_operation(&self.session_id, snapshot)
    }

    fn reconcile_cancel(&self, outcome: CancelOutcome) -> Result<bool, String> {
        self.work.reconcile_observation(
            &self.session_id,
            &self.external,
            OperationObservation::CancelUpdate {
                outcome,
                at: i64::try_from(now_ms()).unwrap_or(i64::MAX),
            },
        )
    }

    fn reconcile_spawn_failure(&self) {
        let _ = self.work.reconcile_operation(
            &self.session_id,
            OperationOwnerSnapshot::new(
                self.external.clone(),
                OwnerState::Failed,
                1,
                i64::try_from(now_ms()).unwrap_or(i64::MAX),
            ),
        );
    }

    fn reconcile_missing(&self) {
        let _ = self.work.reconcile_observation(
            &self.session_id,
            &self.external,
            OperationObservation::OwnerMissing {
                checked_at: i64::try_from(now_ms()).unwrap_or(i64::MAX),
            },
        );
    }
}

/// Owner-snapshot projection of a workflow run status. Total and lossless
/// for terminal truth: Degraded stays Degraded — collapsing it into
/// Completed let dashboards and automation read a partial workflow as an
/// ordinary success (#5582). The run record and report keep the per-slot
/// detail either way.
fn owner_state_for_run_status(status: WorkflowRunStatus) -> OwnerState {
    match status {
        WorkflowRunStatus::Running => OwnerState::Running,
        WorkflowRunStatus::Completed => OwnerState::Completed,
        WorkflowRunStatus::Degraded => OwnerState::Degraded,
        WorkflowRunStatus::Failed => OwnerState::Failed,
        WorkflowRunStatus::Cancelled => OwnerState::Cancelled,
    }
}

struct WorkflowRunController {
    driver: Arc<SubAgentWorkflowDriver>,
    vm_cancel: WorkflowRunCancel,
    run_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Only detached starts wake the parent; `run` already returns the result.
    parent_completion_tx: Option<mpsc::Sender<SubAgentCompletion>>,
}

impl WorkflowRunController {
    fn new(driver: Arc<SubAgentWorkflowDriver>, vm_cancel: WorkflowRunCancel) -> Self {
        Self {
            driver,
            vm_cancel,
            run_handle: Mutex::new(None),
            parent_completion_tx: None,
        }
    }

    fn with_parent_completion(mut self, detached: bool) -> Self {
        if detached {
            self.parent_completion_tx = self.driver.runtime.parent_completion_tx.clone();
        }
        self
    }

    fn set_run_handle(&self, handle: tokio::task::JoinHandle<()>) {
        if let Ok(mut guard) = self.run_handle.lock() {
            *guard = Some(handle);
        }
    }

    fn cancel(&self) {
        self.vm_cancel.cancel();
        self.driver.finalize_running_tasks_cancelled();
        self.driver.force_cancel_all();
        if let Ok(mut guard) = self.run_handle.lock()
            && let Some(handle) = guard.take()
        {
            handle.abort();
        }
    }
}

/// Queue the terminal receipt before releasing the live controller. The
/// headless settlement probe observes this same map, so it cannot see an idle
/// Workflow before the receipt is in the existing Engine completion inbox.
fn finish_workflow_controller(state: &WorkflowWorkspaceState, record: &WorkflowRunRecord) {
    let mut controllers = state
        .controllers
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(controller) = controllers.get(&record.run_id)
        && let Some(tx) = &controller.parent_completion_tx
    {
        // A racing explicit cancel is authoritative even if the VM captured
        // its successful snapshot just before the cancellation was recorded.
        let cancelled = state
            .runs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&record.run_id)
            .filter(|current| current.status == WorkflowRunStatus::Cancelled)
            .cloned();
        let record = cancelled.as_ref().unwrap_or(record);
        let mut receipt = json!({
            "event": if record.status == WorkflowRunStatus::Completed {
                "workflow.completed"
            } else {
                "workflow.failed"
            },
            "agent_id": truncate_chars(&record.run_id, 64),
            "agent_type": "workflow",
            "run_id": truncate_chars(&record.run_id, 64),
            "status": record.status,
            "child_count": record.child_ids.len(),
            "detail": { "tool": "workflow", "action": "status", "run_id": truncate_chars(&record.run_id, 64) },
        });
        let report = written_run_report(&controller.driver.workspace, &record.run_id);
        if let Some(report) = &report {
            receipt["report"] = json!(report);
        }
        let summary = workflow_receipt_summary(
            record,
            &controller.driver.task_records_snapshot(),
            report.as_deref(),
        );
        let payload =
            format!("{summary}\n<codewhale:subagent.done>{receipt}</codewhale:subagent.done>");
        debug_assert!(payload.len() <= WORKFLOW_COMPLETION_MAX_BYTES);
        send_terminal_event(
            tx,
            SubAgentCompletion {
                owner_session_id: controller.driver.owner_session_id.clone(),
                agent_id: record.run_id.clone(),
                payload,
            },
        );
    }
    controllers.remove(&record.run_id);
}

/// The plain-language half of a workflow's parent receipt: what ended, how
/// many agents finished and why the others stopped, where the report is, and
/// a bounded result preview. Event names and the JSON receipt carry the
/// machine-readable status; this is for the reader. `tasks` is the driver's
/// per-task ledger, which counts the agents once the run's retained event
/// tail has been trimmed.
fn workflow_receipt_summary(
    record: &WorkflowRunRecord,
    tasks: &[RuntimeTaskRecord],
    report: Option<&str>,
) -> String {
    let name = record
        .workflow_goal
        .as_deref()
        .map(str::trim)
        .filter(|goal| !goal.is_empty())
        .map(|goal| format!("Workflow \"{}\"", truncate_chars(goal, 160)))
        .unwrap_or_else(|| format!("Workflow {}", truncate_chars(&record.run_id, 64)));
    // Counts come from the driver's ledger; the retained events (at most
    // WORKFLOW_RUN_EVENTS_MAX_RETAINED) only name the agents that stopped.
    let mut tally = WorkflowTally::from_events(&record.events);
    tally.count_from_ledger(
        tasks.iter().map(|task| task.status),
        record.dispatch_failure_count,
    );
    let mut summary = format!(
        "{name} {}: {}.",
        view::run_outcome_phrase(record.status),
        // Bounded so the whole receipt stays under the completion cap.
        truncate_chars(&tally.agents_sentence(), 600)
    );
    if let Some(error) = &record.error {
        summary.push_str(&format!("\nError: {}", truncate_chars(error, 512)));
    }
    match report {
        Some(report) => summary.push_str(&format!("\nReport: {report}")),
        None => summary.push_str(&format!(
            "\nNo report file was written; `workflow status {}` has the run record.",
            truncate_chars(&record.run_id, 64)
        )),
    }
    if let Some(result) = &record.result {
        summary.push_str(&format!(
            "\nResult preview: {}",
            truncate_chars(&result.to_string(), 512)
        ));
    }
    summary.push_str(
        "\nRead the report or the recorded result before summarizing the outcome and remaining work.",
    );
    summary
}

/// Active controllers, including gaps between child phases. This reads only
/// existing live state and never hydrates a journal or creates a workspace.
pub fn live_workflow_count(workspace: &Path, owner_session_id: &str) -> usize {
    let Some(state) = peek_shared_workflow_state(workspace) else {
        return 0;
    };
    state
        .controllers
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .values()
        .filter(|controller| controller.driver.owner_session_id == owner_session_id)
        .count()
}

#[derive(Debug, Clone, Serialize)]
struct WorkflowRunSummary {
    run_id: String,
    status: WorkflowRunStatus,
    lifecycle_seq: u64,
    started_at_ms: u64,
    completed_at_ms: Option<u64>,
    source_path: Option<PathBuf>,
    workflow_id: Option<String>,
    workflow_goal: Option<String>,
    child_count: usize,
    schema_error_count: usize,
    /// Failed `responseSchema` decodes a bounded repair followed (#5583),
    /// including succeeded ones.
    #[serde(default)]
    schema_repair_count: u64,
    dispatch_failure_count: u64,
    progress_count: u64,
    last_progress: Option<String>,
    event_count: usize,
    last_event_type: Option<String>,
    error: Option<String>,
    usage: Option<WorkflowRunUsage>,
    events_dropped: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WorkflowSchemaError {
    task_id: String,
    message: String,
    /// Which decode stage failed (#5583): `json_parse` or
    /// `schema_validation`. Journals written before the split existed
    /// default to the validation bucket — the common failure shape.
    #[serde(default = "legacy_schema_failure_kind")]
    kind: String,
    /// 1-based attempt that failed terminally (1 = no repair was tried).
    #[serde(default = "legacy_schema_failure_attempt")]
    attempt: u32,
    /// Bounded preview of the raw reply; the full text lives in `artifact`
    /// when one was written.
    #[serde(default)]
    raw_preview: String,
    /// True when the carried raw text was capped at the carry limit.
    #[serde(default)]
    raw_truncated: bool,
    /// Path of the durable raw-output artifact, when the reply exceeded the
    /// preview bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact: Option<String>,
}

/// One failed `responseSchema` decode that a bounded repair followed
/// (#5583). Recorded even when the repair succeeds, so a repaired run shows
/// exactly what was repaired and why.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WorkflowSchemaRepairAttempt {
    task_id: String,
    #[serde(default = "legacy_schema_failure_kind")]
    kind: String,
    /// 1-based number of the attempt that failed.
    attempt: u32,
    message: String,
    #[serde(default)]
    raw_preview: String,
    #[serde(default)]
    raw_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact: Option<String>,
}

fn legacy_schema_failure_kind() -> String {
    "schema_validation".to_string()
}

fn legacy_schema_failure_attempt() -> u32 {
    1
}

/// One `task()` dispatch the driver rejected before any child agent existed.
/// Inside `parallel()` the JS throw collapses into a `null` slot, so without
/// this ledger a run whose fan-out never dispatched anything still reads as
/// successful orchestration (#5035).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WorkflowDispatchFailure {
    at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase: Option<String>,
    message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WorkflowUiEvent {
    at_ms: u64,
    /// Conversation that owns this event. Legacy journal entries omit it and
    /// therefore fail closed at every session-facing projection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_session_id: Option<String>,
    #[serde(flatten)]
    kind: WorkflowUiEventKind,
}

impl WorkflowUiEvent {
    fn new(owner_session_id: &str, kind: WorkflowUiEventKind) -> Self {
        Self {
            at_ms: now_ms(),
            owner_session_id: Some(owner_session_id.to_string()),
            kind,
        }
    }

    fn at(at_ms: u64, owner_session_id: &str, kind: WorkflowUiEventKind) -> Self {
        Self {
            at_ms,
            owner_session_id: Some(owner_session_id.to_string()),
            kind,
        }
    }

    fn event_type(&self) -> &'static str {
        self.kind.event_type()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WorkflowUiEventKind {
    RunStarted {
        workflow_id: Option<String>,
        workflow_goal: Option<String>,
        source_path: Option<PathBuf>,
        /// Agents this run may have live at once. Absent on journals written
        /// before the field existed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_concurrent: Option<u32>,
    },
    RunCompleted {
        status: WorkflowRunStatus,
        error: Option<String>,
        /// Run-wide usage totals reconciled from per-task telemetry (#2974).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<WorkflowRunUsage>,
        /// One readable line naming what the run returned, so the transcript's
        /// finish line can state the result without the full record.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result_preview: Option<String>,
    },
    RunCancelled {
        reason: String,
    },
    PhaseStarted {
        title: String,
    },
    /// A `task()` is waiting for one of the run's concurrent slots. The
    /// matching `task_started` carries the same `queue_ticket`.
    TaskQueued {
        ticket: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phase: Option<String>,
    },
    TaskStarted(Box<WorkflowTaskStartedEvent>),
    TaskCompleted {
        task_id: String,
        status: IrWorkflowRunStatus,
        /// One bounded line saying why the agent did not finish. Absent when
        /// it finished, and on journals written before the field existed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<WorkflowTaskStopKind>,
        /// Per-worker telemetry captured at terminal delivery (#2974).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<WorkflowTaskUsage>,
    },
    /// A settled `parallel()`/`pipeline()` slot resolved to `null`. The
    /// per-slot log line carries the message.
    SlotDropped {
        construct: String,
        index: u32,
        kind: String,
    },
    GateUpdated {
        gate_id: String,
        role: String,
        gate: String,
        state: String,
        blocked_role: Option<String>,
        blocked_reason: Option<String>,
    },
    HandoffPromoted {
        artifact_id: String,
        gate_id: String,
        kind: String,
        from_role: String,
        to_role: String,
        producer_task_id: String,
    },
    HandoffConsumed {
        artifact_id: String,
        kind: String,
        from_role: String,
        to_role: String,
        consumer_task_id: String,
    },
    TaskSchemaValidationFailed {
        task_id: String,
        message: String,
    },
    TaskDispatchFailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phase: Option<String>,
        message: String,
        /// Ticket of the `task_queued` wait this refusal ends, when the task
        /// was refused after waiting for a slot.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_ticket: Option<u64>,
    },
    BudgetUpdated {
        total: Option<u64>,
        spent: Option<u64>,
        remaining: Option<u64>,
        #[serde(default)]
        metered: bool,
    },
    Log {
        message: String,
    },
}

mod usage;
mod view;

use usage::{WorkflowRunUsage, WorkflowTaskUsage, WorkflowTokenSource};
use view::{WorkflowTally, WorkflowTaskStopKind};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WorkflowTaskStartedEvent {
    task_id: String,
    label: Option<String>,
    /// Fleet role declared on the step, if any (#4177).
    role: Option<String>,
    profile: Option<String>,
    model: Option<String>,
    strength: Option<String>,
    thinking: Option<String>,
    /// Reasoning the task requested, verbatim (`inherit`/`auto`/effort) (#4039).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requested_reasoning: Option<String>,
    /// Reasoning the child runtime was actually installed with (#4039). Absent
    /// when the resolved route carries no reasoning control; consumers render
    /// that as unknown rather than inventing an effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effective_reasoning: Option<String>,
    /// Resolved fleet role after roster lookup (#4177).
    resolved_role: Option<String>,
    /// Resolved AgentProfile id after fleet resolution (#4177).
    resolved_profile: Option<String>,
    resolved_provider: String,
    resolved_model: String,
    route_source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    child_route: Option<crate::tools::subagent::ChildRouteReceipt>,
    worktree: bool,
    workspace: Option<PathBuf>,
    git_branch: Option<String>,
    parent_task_id: Option<String>,
    depth: u32,
    /// Workflow run that admitted this child (#4119).
    workflow_run_id: Option<String>,
    /// Phase title/id active (or declared on the task) at spawn (#4119).
    workflow_phase_id: Option<String>,
    /// Typed task label — UI must prefer this over prompt text (#4119).
    workflow_task_label: Option<String>,
    /// 0-based admission order among children of this run (#4119).
    workflow_child_index: Option<u32>,
    /// Ticket of the `task_queued` event this start ends, when the task had
    /// to wait for a slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    queue_ticket: Option<u64>,
    /// Durable exact-Fleet routing receipt: the fixed member identity, its
    /// exact provider/model, the requested vs. selector vs. provider-effective
    /// reasoning, where the decision came from, and the Router's exact identity
    /// when a Router made it. `default` keeps events written before this field
    /// existed — and every legacy/non-fleet task — readable unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fleet_receipt: Option<codewhale_workflow::FleetTaskReceipt>,
}

impl WorkflowUiEventKind {
    fn event_type(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "run_started",
            Self::RunCompleted { .. } => "run_completed",
            Self::RunCancelled { .. } => "run_cancelled",
            Self::PhaseStarted { .. } => "phase_started",
            Self::TaskQueued { .. } => "task_queued",
            Self::TaskStarted(_) => "task_started",
            Self::TaskCompleted { .. } => "task_completed",
            Self::SlotDropped { .. } => "slot_dropped",
            Self::GateUpdated { .. } => "gate_updated",
            Self::HandoffPromoted { .. } => "handoff_promoted",
            Self::HandoffConsumed { .. } => "handoff_consumed",
            Self::TaskSchemaValidationFailed { .. } => "task_schema_validation_failed",
            Self::TaskDispatchFailed { .. } => "task_dispatch_failed",
            Self::BudgetUpdated { .. } => "budget_updated",
            Self::Log { .. } => "log",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WorkflowRunRecord {
    run_id: String,
    /// Conversation that created the run. `None` means a legacy journal entry
    /// with unknown ownership and is intentionally invisible/non-mutable from
    /// every session-facing control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_session_id: Option<String>,
    status: WorkflowRunStatus,
    #[serde(default)]
    lifecycle_seq: u64,
    started_at_ms: u64,
    completed_at_ms: Option<u64>,
    source_path: Option<PathBuf>,
    workflow_id: Option<String>,
    workflow_goal: Option<String>,
    child_ids: Vec<String>,
    /// Exact progress-line count, including entries older than `progress`'s
    /// bounded in-memory tail. Legacy snapshots are repaired on hydration.
    #[serde(default)]
    progress_count: u64,
    progress: Vec<String>,
    #[serde(default)]
    events: Vec<WorkflowUiEvent>,
    schema_errors: Vec<WorkflowSchemaError>,
    /// Failed `responseSchema` decodes that a bounded repair followed
    /// (#5583), including repairs that succeeded. Structured tail of a
    /// monotonic `schema_repair_count`.
    #[serde(default)]
    schema_repairs: Vec<WorkflowSchemaRepairAttempt>,
    #[serde(default)]
    schema_repair_count: u64,
    /// Task dispatches the driver rejected before any child ran (#5035).
    /// This is the exact, saturating total; `dispatch_failures` is only the
    /// newest structured tail.
    #[serde(default)]
    dispatch_failure_count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dispatch_failures: Vec<WorkflowDispatchFailure>,
    result: Option<Value>,
    error: Option<String>,
    #[serde(default)]
    verify_on_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verification: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plan_approval: Option<WorkflowPlanApprovalReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usage: Option<WorkflowRunUsage>,
    /// Total events recorded for this run (monotonic; survives the bounded
    /// `events` tail retention) (#2974).
    #[serde(default)]
    events_total: u64,
    /// Events evicted from the in-memory tail; available in the journal.
    #[serde(default)]
    events_dropped: u64,
}

impl WorkflowRunRecord {
    fn new(run_id: String, owner_session_id: Option<String>, source_path: Option<PathBuf>) -> Self {
        Self {
            run_id,
            owner_session_id,
            status: WorkflowRunStatus::Running,
            lifecycle_seq: 1,
            started_at_ms: now_ms(),
            completed_at_ms: None,
            source_path,
            workflow_id: None,
            workflow_goal: None,
            child_ids: Vec::new(),
            progress_count: 0,
            progress: Vec::new(),
            events: Vec::new(),
            schema_errors: Vec::new(),
            schema_repairs: Vec::new(),
            schema_repair_count: 0,
            dispatch_failure_count: 0,
            dispatch_failures: Vec::new(),
            result: None,
            error: None,
            verify_on_complete: false,
            verification: None,
            plan_approval: None,
            usage: None,
            events_total: 0,
            events_dropped: 0,
        }
    }

    /// Record one event, bounding retention to the newest
    /// `WORKFLOW_RUN_EVENTS_MAX_RETAINED` entries (#2974). Every event is
    /// journaled per-line at record time, so evicted entries remain
    /// available in `.codewhale/workflow-runs.jsonl`.
    fn push_event(&mut self, event: WorkflowUiEvent) {
        self.events_total = self.events_total.saturating_add(1);
        self.events.push(event);
        if self.events.len() > WORKFLOW_RUN_EVENTS_MAX_RETAINED {
            let overflow = self.events.len() - WORKFLOW_RUN_EVENTS_MAX_RETAINED;
            self.events.drain(..overflow);
            self.events_dropped = self
                .events_dropped
                .saturating_add(u64::try_from(overflow).unwrap_or(u64::MAX));
        }
    }

    /// Retain only the newest progress lines while preserving an exact,
    /// saturating total for summaries and payload truncation receipts.
    fn push_progress(&mut self, message: String) {
        self.progress_count = self.progress_count.saturating_add(1);
        self.progress.push(message);
        if self.progress.len() > WORKFLOW_RUN_PROGRESS_MAX_RETAINED {
            let overflow = self.progress.len() - WORKFLOW_RUN_PROGRESS_MAX_RETAINED;
            self.progress.drain(..overflow);
        }
    }

    /// Record one rejected task slot without allowing a malformed workflow's
    /// rejection loop to grow the owner record without bound.
    fn push_dispatch_failure(&mut self, failure: WorkflowDispatchFailure) {
        self.dispatch_failure_count = self.dispatch_failure_count.saturating_add(1);
        self.dispatch_failures.push(failure);
        if self.dispatch_failures.len() > WORKFLOW_RUN_DISPATCH_FAILURES_MAX_RETAINED {
            let overflow =
                self.dispatch_failures.len() - WORKFLOW_RUN_DISPATCH_FAILURES_MAX_RETAINED;
            self.dispatch_failures.drain(..overflow);
        }
    }

    /// Repair legacy or malformed snapshot counters before exposing them.
    /// A declared count may exceed the retained tail, but never trail it.
    fn normalize_bounded_ledgers(&mut self) {
        self.progress_count = self
            .progress_count
            .max(u64::try_from(self.progress.len()).unwrap_or(u64::MAX));
        if self.progress.len() > WORKFLOW_RUN_PROGRESS_MAX_RETAINED {
            let overflow = self.progress.len() - WORKFLOW_RUN_PROGRESS_MAX_RETAINED;
            self.progress.drain(..overflow);
        }

        self.dispatch_failure_count = self
            .dispatch_failure_count
            .max(u64::try_from(self.dispatch_failures.len()).unwrap_or(u64::MAX));
        if self.dispatch_failures.len() > WORKFLOW_RUN_DISPATCH_FAILURES_MAX_RETAINED {
            let overflow =
                self.dispatch_failures.len() - WORKFLOW_RUN_DISPATCH_FAILURES_MAX_RETAINED;
            self.dispatch_failures.drain(..overflow);
        }
    }

    fn summary(&self) -> WorkflowRunSummary {
        WorkflowRunSummary {
            run_id: self.run_id.clone(),
            status: self.status,
            lifecycle_seq: self.lifecycle_seq,
            started_at_ms: self.started_at_ms,
            completed_at_ms: self.completed_at_ms,
            source_path: self.source_path.clone(),
            workflow_id: self.workflow_id.clone(),
            workflow_goal: self.workflow_goal.clone(),
            child_count: self.child_ids.len(),
            schema_error_count: self.schema_errors.len(),
            schema_repair_count: self.schema_repairs.len() as u64,
            dispatch_failure_count: self.dispatch_failure_count,
            progress_count: self.progress_count,
            last_progress: self.progress.last().cloned(),
            event_count: usize::try_from(self.events_total.max(self.events.len() as u64))
                .unwrap_or(usize::MAX),
            last_event_type: self
                .events
                .last()
                .map(|event| event.event_type().to_string()),
            error: self.error.clone(),
            usage: self.usage.clone(),
            events_dropped: self.events_dropped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WorkflowRunStatus {
    Running,
    Completed,
    /// The script returned a value, but at least one requested task slot
    /// failed or was rejected without the script declaring a partial-failure
    /// contract. The output is preserved; the status refuses to call a run
    /// with dropped slots a plain success (receipt honesty, morning-report
    /// issue #2).
    Degraded,
    Failed,
    Cancelled,
}

/// The per-slot outcome ledger a finished run is classified against.
///
/// A workflow script can return a perfectly good-looking value while every
/// task it fanned out died — `parallel()`'s settled default resolves a failed
/// slot to `null`, so the script never sees a throw. Terminal status is
/// therefore decided from what actually ran, not from the script's return.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SlotLedger {
    /// Task records the driver holds for this run (children who were admitted).
    tasks: usize,
    /// How many of those records ended in a failed terminal state — a
    /// subagent failure, a budget-exhausted stop, or a replay divergence.
    /// A budget-dead child produced no result either; counting only plain
    /// `Failed` let an all-budget fan-out classify as a clean completion.
    failed_tasks: usize,
    /// Requested slots refused before a child existed — driver admission
    /// refusals plus `ProgressEvent::TaskRejected`.
    rejected: u64,
    /// Fan-outs (`parallel()`/`pipeline()`) that resolved with every slot
    /// failed and nothing surviving, script throws included. Those leave no
    /// task record at all, so only the structured
    /// `ProgressEvent::FanoutAllSlotsFailed` count makes them visible here.
    dead_fanouts: u32,
    /// Individual slots a settled fan-out dropped to null while other slots
    /// survived (`ProgressEvent::FanoutSlotDropped`). A partial loss with
    /// surviving work: Degraded, never a clean Completed.
    dropped_slots: u32,
    /// Whether any child agent was ever admitted for this run.
    any_child_ran: bool,
    /// First retained dispatch-failure message, for the all-rejected receipt.
    retained_detail: Option<String>,
}

impl SlotLedger {
    /// The terminal status a `Completed` script run should actually record,
    /// with the receipt line, or `None` when every slot came back clean.
    fn classify(&self) -> Option<(WorkflowRunStatus, String)> {
        let dead_fanouts = if self.dead_fanouts > 0 {
            format!(
                " and {} fan-out(s) lost every slot (no work survived them)",
                self.dead_fanouts
            )
        } else {
            String::new()
        };
        if !self.any_child_ran && self.rejected > 0 {
            // #5035: every dispatch was rejected before a child ran.
            let retained = self
                .retained_detail
                .as_ref()
                .map(|message| format!("; retained detail: {message}"))
                .unwrap_or_default();
            return Some((
                WorkflowRunStatus::Failed,
                format!(
                    "no child agents ran: all {} task dispatch(es) were rejected{retained}{dead_fanouts}",
                    self.rejected
                ),
            ));
        }
        // R9: a run whose every task failed produced nothing. Reporting that
        // as a partial success let a workflow that lost all its work read as
        // "completed with caveats"; it is a failure with a preserved output.
        // `failed_tasks` counts every failure-ish terminal state, so a
        // fan-out that died entirely of budget exhaustion lands here too.
        if self.tasks > 0 && self.failed_tasks == self.tasks {
            let rejected = if self.rejected > 0 {
                format!(" and {} dispatch(es) were rejected", self.rejected)
            } else {
                String::new()
            };
            return Some((
                WorkflowRunStatus::Failed,
                format!(
                    "no task produced a result: all {} task(s) failed{rejected}{dead_fanouts}; \
                     the recorded result reflects no completed work",
                    self.tasks
                ),
            ));
        }
        // R9: a fan-out can die without a single task record — thunks that
        // throw before (or instead of) calling `task()` resolve to null slots
        // and leave only the dead-fan-out count behind. When no child
        // anywhere survived, that run also produced nothing.
        if self.dead_fanouts > 0 && self.tasks == 0 {
            let rejected = if self.rejected > 0 {
                format!(" and {} dispatch(es) were rejected", self.rejected)
            } else {
                String::new()
            };
            return Some((
                WorkflowRunStatus::Failed,
                format!(
                    "no work survived: {} fan-out(s) lost every slot{rejected}; \
                     the recorded result reflects no completed work",
                    self.dead_fanouts
                ),
            ));
        }
        if self.failed_tasks > 0
            || self.rejected > 0
            || self.dead_fanouts > 0
            || self.dropped_slots > 0
        {
            let mut parts = Vec::new();
            if self.failed_tasks > 0 {
                parts.push(format!(
                    "{} of {} task(s) failed",
                    self.failed_tasks, self.tasks
                ));
            }
            if self.rejected > 0 {
                parts.push(format!("{} dispatch(es) were rejected", self.rejected));
            }
            if self.dead_fanouts > 0 {
                parts.push(format!("{} fan-out(s) lost every slot", self.dead_fanouts));
            }
            if self.dropped_slots > 0 {
                parts.push(format!(
                    "{} fan-out slot(s) dropped while others survived",
                    self.dropped_slots
                ));
            }
            return Some((
                WorkflowRunStatus::Degraded,
                format!(
                    "completed with dropped slots: {}; the recorded result may be partial",
                    parts.join(" and ")
                ),
            ));
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkflowAction {
    Start,
    Run,
    Status,
    Cancel,
}

fn parse_workflow_action(input: &Value) -> Result<WorkflowAction, ToolError> {
    let Some(action) = optional_str(input, "action")? else {
        return Ok(WorkflowAction::Start);
    };
    match action.trim().to_ascii_lowercase().as_str() {
        "" | "start" | "spawn" => Ok(WorkflowAction::Start),
        "run" | "wait" => Ok(WorkflowAction::Run),
        "status" | "list" | "inspect" => Ok(WorkflowAction::Status),
        "cancel" | "stop" | "abort" => Ok(WorkflowAction::Cancel),
        other => Err(ToolError::invalid_input(format!(
            "Invalid workflow action '{other}'. Use start, run, status, or cancel."
        ))),
    }
}

#[async_trait]
impl ToolSpec for WorkflowTool {
    fn name(&self) -> &'static str {
        "workflow"
    }

    fn description(&self) -> &'static str {
        concat!(
            "Run a sandboxed Python workflow script that orchestrates sub-agents, parallel fan-outs, staged pipelines, and result aggregation. ",
            "Use `script` for inline Python or `source_path` for a checked-in `.workflow.py` file (exactly one is accepted). ",
            "The sandbox provides `args`, `await task(...)`, `await parallel([...], mode='settled'|'fail-fast'|'partial')`, `await asyncio.gather(...)`, `await pipeline(items, stages)`, `phase(title)`, `log(...)`/`print(...)`, and `await verify_candidate(...)`, with safe stdlib (`json`, `re`, `collections`, `itertools`, `math`) and zero OS/filesystem/network access. ",
            "agent(action=\"roster\") lists the saved Fleet models and roles that tasks can target. ",
            "action=start runs detached and action=status inspects progress; action=run waits and returns the final result."
        )
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["start", "run", "status", "cancel"],
                    "description": "start (default) launches a Workflow in the background. run waits for completion. status lists runs or inspects run_id. cancel stops a run and its child agents."
                },
                "run_id": {
                    "type": "string",
                    "description": "Workflow run id for action=status or action=cancel."
                },
                "script": {
                    "type": "string",
                    "description": "Python workflow source executed in the sandboxed Monty VM. Provides args, await task(prompt=..., label=..., role=..., worktree=..., response_schema=...), await parallel([task(...), ...]), await asyncio.gather(...), await pipeline(items, stages), phase(title), log(...)/print(...), and await verify_candidate(...). Return a JSON-serializable value via top-level `return ...`, `result = ...`, or `async def main(args): return ...`."
                },
                "source_path": {
                    "type": "string",
                    "description": "Path to a .workflow.py script inside the workspace or ~/.codewhale/workflows. Use instead of script for checked-in workflows."
                },
                "fleet": {
                    "type": "string",
                    "description": "Named Fleet from $CODEWHALE_HOME/fleets/, <workspace>/.codewhale/fleets/, or checked-in <workspace>/fleets/; qualified origin/name accepted (codewhale_home, workspace, workspace_root). Exact Fleets freeze member identity, route, and reasoning. Runtime derives authority from role and live parent; per-task route/authority overrides are rejected."
                },
                "args": {
                    "anyOf": [
                        { "type": "null" },
                        { "type": "boolean" },
                        { "type": "integer" },
                        { "type": "number" },
                        { "type": "string" },
                        { "type": "array" },
                        {
                            "type": "object",
                            "additionalProperties": {}
                        }
                    ],
                    "description": "JSON value exposed to the script as args. Defaults to null."
                },
                "wait": {
                    "type": "boolean",
                    "description": "For action=start, wait for completion instead of returning immediately."
                },
                "verify": {
                    "type": "boolean",
                    "default": false,
                    "description": "After a successful workflow completion, run quick workspace verifier gates (auto/quick profile), plus cargo check in a Rust workspace."
                }
            },
            "required": [],
            "additionalProperties": false
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![
            ToolCapability::ExecutesCode,
            ToolCapability::RequiresApproval,
        ]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        // Default posture: elevated starts require approval. Concrete inputs
        // refine this via `approval_requirement_for` (#4126).
        ApprovalRequirement::Required
    }

    fn approval_requirement_for(&self, input: &Value) -> ApprovalRequirement {
        // The session's `[workflow]` table decides read-only auto-start and
        // write approval; product defaults apply only when the runtime never
        // threaded a config. YOLO/bypass still short-circuit upstream.
        let config = workflow_config_for(&self.runtime);
        workflow_approval_requirement_for(input, &config)
    }

    fn starts_detached_for(&self, input: &Value) -> bool {
        // A scheduling hint, not an authority decision, and this trait method
        // cannot report an error. A malformed `wait` reads as "not detached"
        // so the call stays in the foreground; `execute` then refuses it with
        // the named-parameter error rather than running anything.
        matches!(parse_workflow_action(input), Ok(WorkflowAction::Start))
            && !optional_bool(input, "wait", false).unwrap_or(true)
    }

    fn supports_parallel_for(&self, input: &Value) -> bool {
        matches!(parse_workflow_action(input), Ok(WorkflowAction::Status))
    }

    fn is_read_only_for(&self, input: &Value) -> bool {
        matches!(parse_workflow_action(input), Ok(WorkflowAction::Status))
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let state = shared_workflow_state(&context.workspace);
        attach_bound_workflow_lifecycles(context, &state)?;
        // Keyed off the parsed `WorkflowAction` discriminant, never off
        // `input["action"]`. The JSON Schema published to the model is a
        // declaration, not a guard: the real parse also accepts `spawn`,
        // `wait`, `list`, `inspect`, `stop`, and `abort`, and its reject arm
        // embeds the model's string verbatim.
        let action = parse_workflow_action(&input)?;
        codewhale_telemetry::session_counters().bump(codewhale_telemetry::Counter::WorkflowRun);
        match action {
            WorkflowAction::Start => {
                let wait = optional_bool(&input, "wait", false)?;
                start_workflow(
                    input,
                    context,
                    self.manager.clone(),
                    self.runtime.clone(),
                    state,
                    wait,
                    self.approval_decision,
                )
                .await
            }
            WorkflowAction::Run => {
                start_workflow(
                    input,
                    context,
                    self.manager.clone(),
                    self.runtime.clone(),
                    state,
                    true,
                    self.approval_decision,
                )
                .await
            }
            WorkflowAction::Status => status_workflow(input, state, &context.state_namespace),
            WorkflowAction::Cancel => cancel_workflow(input, state, &context.state_namespace).await,
        }
    }
}

fn attach_bound_workflow_lifecycles(
    context: &ToolContext,
    state: &Arc<WorkflowWorkspaceState>,
) -> Result<(), ToolError> {
    let records = lock_mutex(&state.runs)?
        .values()
        .filter(|record| {
            record.owner_session_id.as_deref() == Some(context.state_namespace.as_str())
        })
        .cloned()
        .collect::<Vec<_>>();
    for record in records {
        if let Some(lifecycle) = WorkflowWorkLifecycle::for_bound(context, &record.run_id) {
            state.attach_lifecycle(&record.run_id, lifecycle);
            state.reconcile_snapshot(&record);
        }
    }
    Ok(())
}

fn fail_workflow_start(state: &Arc<WorkflowWorkspaceState>, run_id: &str, message: String) {
    let snapshot = state.runs.lock().ok().and_then(|mut runs| {
        let record = runs.get_mut(run_id)?;
        record.status = WorkflowRunStatus::Failed;
        record.lifecycle_seq = record.lifecycle_seq.saturating_add(1);
        record.completed_at_ms = Some(now_ms());
        record.error = Some(message);
        Some(record.clone())
    });
    let Some(snapshot) = snapshot else {
        state.mark_owner_missing(run_id);
        return;
    };
    if state.try_record_snapshot(&snapshot).is_ok() {
        state.reconcile_snapshot(&snapshot);
    } else {
        state.mark_owner_missing(run_id);
    }
}

fn fail_workflow_after_controller_registration(
    state: &Arc<WorkflowWorkspaceState>,
    run_id: &str,
    controller: &Arc<WorkflowRunController>,
    message: String,
) {
    controller.cancel();
    if let Ok(mut controllers) = state.controllers.lock() {
        controllers.remove(run_id);
    }
    fail_workflow_start(state, run_id, message);
}

#[allow(clippy::too_many_arguments)]
async fn start_workflow(
    input: Value,
    context: &ToolContext,
    manager: SharedSubAgentManager,
    runtime: SubAgentRuntime,
    state: Arc<WorkflowWorkspaceState>,
    wait: bool,
    approval_decision: &str,
) -> Result<ToolResult, ToolError> {
    if runtime.cancel_token.is_cancelled() {
        return Err(ToolError::execution_failed(
            "Workflow parent session is cancelled",
        ));
    }
    crate::tools::execution_envelope::enforce_tool_denial(context, "workflow", &input)?;
    let source = workflow_source(&input, context)?;
    let workflow_cfg = workflow_config_for(&runtime);
    if workflow_cfg.max_concurrent == 0 {
        return Err(ToolError::invalid_input(
            "workflow.max_concurrent must be greater than zero",
        ));
    }
    let args = input.get("args").cloned().unwrap_or(Value::Null);
    let verify_on_complete = optional_bool(&input, "verify", false)?;
    let fleet = if let Some(name) = workflow_fleet_name(&input)? {
        let workspace = context.workspace.clone();
        let api_config = runtime.api_config.clone();
        let accounting_origin = context.accounting_origin.clone();
        tokio::task::spawn_blocking(move || {
            workflow_fleet_binding(&name, &workspace, api_config.as_deref(), accounting_origin)
        })
        .await
        .map_err(|error| ToolError::execution_failed(format!("Fleet loading failed: {error}")))??
    } else {
        WorkflowFleetBinding::None
    };
    let run_id = format!("workflow_{}", &Uuid::new_v4().to_string()[..8]);
    let evaluator = if let Some(request) = args.get("evaluator") {
        if args.get("strategy").and_then(Value::as_str) != Some("search")
            || !authorized_workflow_source(&source.source)
        {
            return Err(ToolError::invalid_input(
                "verified evaluator requires the checked-in search Workflow",
            ));
        }
        let manifest = request
            .get("manifestPath")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::invalid_input("evaluator.manifestPath is required"))?;
        let brief = args
            .get("brief")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::invalid_input("evaluator requires an explicit brief"))?;
        let path = PathBuf::from(manifest);
        let workspace = context.workspace.clone();
        let id = run_id.clone();
        let brief = brief.to_owned();
        Some(
            tokio::task::spawn_blocking(move || {
                VerifiedCandidateEvaluator::freeze(&path, &workspace, &id, &brief)
            })
            .await
            .map_err(|error| ToolError::execution_failed(error.to_string()))?
            .map_err(ToolError::invalid_input)?,
        )
    } else {
        None
    };
    let summary = analyze_workflow_plan_approval(&input);
    let approval_decision = if summary.is_read_only_envelope() {
        "auto_read_only"
    } else {
        approval_decision
    };
    let plan_approval = summary.to_receipt(approval_decision, now_ms());
    let workflow_title = source
        .path
        .as_ref()
        .and_then(|path| path.file_name()?.to_str())
        .unwrap_or("Workflow run");
    let lifecycle = WorkflowWorkLifecycle::register(context, &run_id, workflow_title)?;

    {
        let mut runs_guard = match lock_mutex(&state.runs) {
            Ok(guard) => guard,
            Err(err) => {
                if let Some(lifecycle) = lifecycle.as_ref() {
                    lifecycle.reconcile_spawn_failure();
                }
                return Err(err);
            }
        };
        let mut record = WorkflowRunRecord::new(
            run_id.clone(),
            Some(context.state_namespace.clone()),
            source.path.clone(),
        );
        record.verify_on_complete = verify_on_complete;
        record.plan_approval = Some(plan_approval.clone());
        let started = WorkflowUiEvent::at(
            record.started_at_ms,
            &context.state_namespace,
            WorkflowUiEventKind::RunStarted {
                workflow_id: record.workflow_id.clone(),
                workflow_goal: record.workflow_goal.clone(),
                source_path: record.source_path.clone(),
                max_concurrent: Some(
                    workflow_cfg
                        .max_concurrent
                        .min(WORKFLOW_MAX_CONCURRENT as u32),
                ),
            },
        );
        record.push_event(started.clone());
        runs_guard.insert(run_id.clone(), record.clone());
        if let Err(err) = state.try_record_snapshot(&record) {
            runs_guard.remove(&run_id);
            if let Some(lifecycle) = lifecycle.as_ref() {
                lifecycle.reconcile_spawn_failure();
            }
            return Err(ToolError::execution_failed(format!(
                "workflow journal snapshot failed before launch: {err}"
            )));
        }
        // #4122: emit RunStarted immediately so the panel + history card open
        // before the first task/phase (including wait:false fire-and-forget).
        if let Some(tx) = runtime.event_tx.as_ref()
            && let Ok(mut value) = serde_json::to_value(&started)
        {
            if let Some(obj) = value.as_object_mut() {
                obj.insert("run_id".to_string(), json!(run_id));
            }
            let _ = tx.try_send(Event::WorkflowUi {
                owner_session_id: context.state_namespace.clone(),
                run_id: run_id.clone(),
                event: value,
            });
        }
    }
    if let Some(lifecycle) = lifecycle {
        state.attach_lifecycle(&run_id, lifecycle);
    }

    let mut runtime = runtime;
    let read_only_envelope = summary.is_read_only_envelope();
    if read_only_envelope {
        runtime.allow_shell = false;
        runtime.accept_edits = false;
        runtime.context.shell_policy = codewhale_agent_contract::worker_profile::ShellPolicy::None;
        runtime.context.elevated_sandbox_policy =
            Some(codewhale_sandbox::SandboxPolicy::ReadOnly {
                network_access: false,
            });
        runtime.context.auto_approve = false;
        runtime.context.trust_mode = false;
    }
    // Children share the spawn runtime; the driver keeps the exact Fleet
    // binding frozen for this run, including native model selectors.
    let driver = SubAgentWorkflowDriver::new(
        run_id.clone(),
        context.state_namespace.clone(),
        manager,
        runtime,
        state.clone(),
        fleet,
        context.workspace.clone(),
        read_only_envelope,
    );
    if let Some(evaluator) = evaluator {
        *driver
            .evaluator
            .lock()
            .map_err(|_| ToolError::execution_failed("evaluator lock poisoned"))? =
            Some(Arc::new(Mutex::new(evaluator)));
    }
    let vm_cancel = WorkflowRunCancel::new();
    let controller = Arc::new(
        WorkflowRunController::new(driver.clone(), vm_cancel.clone()).with_parent_completion(!wait),
    );
    if let Err(err) = lock_mutex(&state.controllers).map(|mut controllers_guard| {
        controllers_guard.insert(run_id.clone(), controller.clone());
    }) {
        fail_workflow_start(&state, &run_id, err.to_string());
        return Err(err);
    }
    let running_snapshot = {
        let mut runs_guard = match lock_mutex(&state.runs) {
            Ok(guard) => guard,
            Err(err) => {
                fail_workflow_after_controller_registration(
                    &state,
                    &run_id,
                    &controller,
                    err.to_string(),
                );
                return Err(err);
            }
        };
        let Some(record) = runs_guard.get_mut(&run_id) else {
            drop(runs_guard);
            fail_workflow_after_controller_registration(
                &state,
                &run_id,
                &controller,
                "workflow owner record disappeared before launch".to_string(),
            );
            return Err(ToolError::execution_failed(
                "workflow owner record disappeared before launch",
            ));
        };
        record.lifecycle_seq = record.lifecycle_seq.saturating_add(1);
        record.clone()
    };
    if let Err(err) = state.try_record_snapshot(&running_snapshot) {
        fail_workflow_after_controller_registration(
            &state,
            &run_id,
            &controller,
            format!("workflow journal failed while activating owner: {err}"),
        );
        return Err(ToolError::execution_failed(format!(
            "workflow journal failed while activating owner: {err}"
        )));
    }
    state.reconcile_snapshot(&running_snapshot);

    let run = run_workflow_vm(
        run_id.clone(),
        source.source,
        args,
        driver,
        state.clone(),
        context.clone(),
        vm_cancel,
    );
    if wait {
        run.await;
    } else {
        let handle = spawn_supervised("workflow-run", std::panic::Location::caller(), run);
        controller.set_run_handle(handle);
    }

    workflow_result_for(&run_id, state, &context.state_namespace)
}

fn status_workflow(
    input: Value,
    state: Arc<WorkflowWorkspaceState>,
    owner_session_id: &str,
) -> Result<ToolResult, ToolError> {
    if let Some(run_id) = optional_str(&input, "run_id")? {
        return workflow_result_for(run_id, state, owner_session_id);
    }
    let mut summaries = {
        let runs_guard = lock_mutex(&state.runs)?;
        runs_guard
            .values()
            .filter(|record| record.owner_session_id.as_deref() == Some(owner_session_id))
            .map(WorkflowRunRecord::summary)
            .collect::<Vec<_>>()
    };
    summaries.sort_by_key(|record| record.started_at_ms);
    ToolResult::json(&json!({
        "action": "status",
        "count": summaries.len(),
        "runs": summaries,
    }))
    .map_err(|err| ToolError::execution_failed(err.to_string()))
}

async fn cancel_workflow(
    input: Value,
    state: Arc<WorkflowWorkspaceState>,
    owner_session_id: &str,
) -> Result<ToolResult, ToolError> {
    let run_id =
        optional_str(&input, "run_id")?.ok_or_else(|| ToolError::missing_field("run_id"))?;
    cancel_workflow_run(run_id, state, owner_session_id)
}

/// Synchronous cancellation core shared by the model-facing tool action and
/// the host `/workflow cancel` command. When a live controller exists this
/// signals the VM, aborts the run task, journals the terminal snapshot, and
/// streams the cancelled event. When the journal has a running line but no
/// controller (typical after a restart), the journal is still marked
/// cancelled with an honest nothing-live receipt. Nothing here waits on the
/// network.
fn cancel_workflow_run(
    run_id: &str,
    state: Arc<WorkflowWorkspaceState>,
    owner_session_id: &str,
) -> Result<ToolResult, ToolError> {
    // Resolve ownership before touching the controller map or disclosing
    // status. Foreign and legacy-ownerless ids are indistinguishable from an
    // unknown run.
    {
        let runs_guard = lock_mutex(&state.runs)?;
        let record = runs_guard
            .get(run_id)
            .filter(|record| record.owner_session_id.as_deref() == Some(owner_session_id));
        record.ok_or_else(|| {
            ToolError::invalid_input(format!("Unknown workflow run_id '{run_id}'"))
        })?;
    };
    // Terminal publication and a cancel claim share this lock. If cancellation
    // claims a live controller first, no success receipt can pass that claim.
    let controllers_guard = lock_mutex(&state.controllers)?;
    let controller = controllers_guard.get(run_id).cloned();
    let current_status = lock_mutex(&state.runs)?
        .get(run_id)
        .map(|record| record.status)
        .ok_or_else(|| ToolError::invalid_input(format!("Unknown workflow run_id '{run_id}'")))?;
    if current_status != WorkflowRunStatus::Running && controller.is_none() {
        drop(controllers_guard);
        state.reconcile_cancel(run_id, CancelOutcome::AlreadyFinished);
        if let Ok(runs_guard) = state.runs.lock()
            && let Some(record) = runs_guard.get(run_id)
        {
            state.reconcile_snapshot(record);
        }
        return workflow_result_for(run_id, state, owner_session_id);
    }
    let live = controller.is_some();
    let reason = if live {
        "cancelled by workflow tool"
    } else {
        "cancelled; no live process to stop"
    }
    .to_string();
    let cancelled_event = WorkflowUiEvent::new(
        owner_session_id,
        WorkflowUiEventKind::RunCancelled {
            reason: reason.clone(),
        },
    );
    let snapshot = {
        let mut runs_guard = lock_mutex(&state.runs)?;
        let record = runs_guard.get_mut(run_id).ok_or_else(|| {
            ToolError::invalid_input(format!("Unknown workflow run_id '{run_id}'"))
        })?;
        record.status = WorkflowRunStatus::Cancelled;
        record.lifecycle_seq = record.lifecycle_seq.saturating_add(1);
        record.completed_at_ms = Some(now_ms());
        record.error = Some(reason);
        record.push_event(cancelled_event.clone());
        record.clone()
    };
    drop(controllers_guard);
    state.reconcile_cancel(
        run_id,
        if live {
            CancelOutcome::Requested
        } else {
            CancelOutcome::Acknowledged
        },
    );
    if let Some(controller) = controller.as_ref() {
        controller.cancel();
    }
    if let Err(err) = state.try_record_snapshot(&snapshot) {
        state.mark_owner_missing(run_id);
        let mut failed = snapshot;
        failed.error = Some(format!("workflow cancellation journal failed: {err}"));
        if let Some(controller) = controller.as_ref() {
            write_run_report_artifact(&controller.driver.workspace, &failed);
        }
        finish_workflow_controller(&state, &failed);
        return Err(ToolError::execution_failed(format!(
            "workflow cancellation journal failed: {err}"
        )));
    }
    state.reconcile_snapshot(&snapshot);
    // The VM may publish its terminal `run_completed` event while cancellation
    // is racing it. Always stream the authoritative cancellation afterward so
    // the live panel finalizes running rows and cannot remain visually failed.
    if let Some(controller) = controller {
        controller.driver.emit_ui_event(&cancelled_event);
        // The receipt links the report, so write it first; the VM's own
        // terminal path may rewrite it moments later.
        write_run_report_artifact(&controller.driver.workspace, &snapshot);
    }
    finish_workflow_controller(&state, &snapshot);
    workflow_result_for(run_id, state, owner_session_id)
}

fn workflow_fleet_name(input: &Value) -> Result<Option<String>, ToolError> {
    let named = match optional_str(input, "fleet")? {
        Some(name) => Some(name),
        None => match input.get("args") {
            Some(args) => optional_str(args, "fleet")?,
            None => None,
        },
    };
    Ok(named
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string))
}

/// How a Workflow run is bound to a named Fleet.
///
/// The two saved forms share one store and one `fleet: "<name>"` option. Legacy
/// role maps keep their exact previous behavior; an exact fleet is frozen into
/// an immutable Workflow snapshot at start and drives every task launch from
/// that snapshot.
#[derive(Debug, Clone, Default)]
enum WorkflowFleetBinding {
    #[default]
    None,
    Legacy {
        name: String,
        roles: FleetRoleMap,
    },
    Exact(Arc<crate::fleet::exact::ExactFleetWorkflow>),
}

impl WorkflowFleetBinding {
    fn name(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Legacy { name, .. } => Some(name.clone()),
            Self::Exact(operation) => Some(operation.snapshot().fleet().qualified()),
        }
    }

    fn legacy_roles(&self) -> Option<&FleetRoleMap> {
        match self {
            Self::Legacy { roles, .. } => Some(roles),
            Self::None | Self::Exact(_) => None,
        }
    }

    fn exact(&self) -> Option<&Arc<crate::fleet::exact::ExactFleetWorkflow>> {
        match self {
            Self::Exact(operation) => Some(operation),
            Self::None | Self::Legacy { .. } => None,
        }
    }
}

// Reads Fleet/profile files; the runtime caller must use spawn_blocking.
fn workflow_fleet_binding(
    name: &str,
    workspace: &std::path::Path,
    api_config: Option<&codewhale_runtime::config::Config>,
    accounting_origin: Option<crate::cost_status::NativeUsageOrigin>,
) -> Result<WorkflowFleetBinding, ToolError> {
    let roots = crate::fleet::exact::fleet_search_roots(workspace);
    let (document, id) = crate::fleet::exact::load_fleet_document(name, workspace, api_config)
        .map_err(|err| {
            ToolError::invalid_input(format!(
                "Failed to load workflow Fleet '{name}' from {}: {err}",
                roots
                    .iter()
                    .map(|root| format!("{}/{}", root.origin, root.root.display()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })?;

    if let Some(legacy) = document.legacy() {
        let roles = FleetRoleMap::from_pairs(
            legacy
                .roles
                .iter()
                .map(|(role, profile)| (role.as_str(), profile.as_str())),
        )
        .map_err(|err| ToolError::invalid_input(err.to_string()))?;
        return Ok(WorkflowFleetBinding::Legacy {
            name: name.to_owned(),
            roles,
        });
    }

    // Exact: freeze the definition now. Everything the run launches afterwards
    // comes from this value, so editing the file mid-run cannot move a route.
    // The same labelled roots resolve the Fleet *and* the Reasoning Router
    // profile it references, so a Router is qualified (`workspace/luna-low`)
    // exactly the way a Fleet is and cannot be resolved by shadowing.
    let operation = crate::fleet::exact::ExactFleetWorkflow::capture(
        &document,
        id,
        chrono::Utc::now().to_rfc3339(),
        api_config,
        &roots,
        accounting_origin,
    )
    .map_err(ToolError::invalid_input)?;
    Ok(WorkflowFleetBinding::Exact(Arc::new(operation)))
}

fn apply_named_fleet_to_task_request(
    fleet_roles: Option<&FleetRoleMap>,
    request: &mut TaskRequest,
) -> Result<(), DriverError> {
    let Some(fleet_roles) = fleet_roles else {
        return Ok(());
    };
    let resolved = resolve_workflow_agent(
        request.role.as_deref(),
        request.profile.as_deref(),
        fleet_roles,
        true,
    )
    .map_err(|err| DriverError::Rejected(err.to_string()))?;
    request.role = resolved.resolved_role.as_deref().map(public_role_label);
    request.profile = Some(resolved.resolved_profile);
    Ok(())
}

/// **Phase one** of an exact-Fleet task: resolve the member and stamp its
/// Runtime-derived authority onto the request, contacting nobody.
///
/// This runs *before* gate evaluation and before a concurrency slot is taken,
/// which is what makes it safe: a task that is about to be rejected or queued
/// must not have spent a router call or disclosed a summary to another
/// provider. Everything that can cost money lives in
/// [`route_admitted_exact_task`].
fn bind_exact_fleet_task_request(
    operation: &crate::fleet::exact::ExactFleetWorkflow,
    session: codewhale_protocol::fleet::PermissionCeiling,
    request: &mut TaskRequest,
) -> Result<crate::fleet::exact::ExactMemberBinding, DriverError> {
    let fleet = operation.snapshot().fleet().qualified();

    // The exact Fleet owns member identity, route, and reasoning. Runtime owns
    // authority: after selection it derives the closed role posture and
    // intersects it with the live parent. Tasks may narrow that authority, as
    // native read-only plans do, but cannot replace identity or widen posture.
    for (field, present) in [
        ("model", request.model.is_some()),
        ("model_strength", request.model_strength.is_some()),
        ("thinking", request.thinking.is_some()),
        ("subagent_type", request.subagent_type.is_some()),
    ] {
        if present {
            return Err(DriverError::Rejected(format!(
                "Fleet `{fleet}` is an exact Fleet: task option `{field}` is not allowed. Every \
                 member's identity, provider, model, and reasoning are fixed by the saved Fleet, \
                 while Runtime derives authority from its role and the live parent. Switch \
                 Fleets/edit the Fleet for identity or route changes; do not override either \
                 contract per task."
            )));
        }
    }

    let mut binding = operation
        .bind_member(request.profile.as_deref(), request.role.as_deref(), session)
        .map_err(|err| DriverError::Rejected(format!("Fleet `{fleet}`: {err}")))?;
    if request.write_authority.as_deref() == Some("worktree_write") && !request.worktree {
        return Err(DriverError::Rejected(format!(
            "Fleet `{fleet}`: worktree_write requires worktree isolation"
        )));
    }
    binding
        .narrow_for_task(
            request.write_authority.as_deref(),
            request.allowed_tools.as_deref(),
            &request.disallowed_tools,
            request.max_depth,
        )
        .map_err(|err| DriverError::Rejected(format!("Fleet `{fleet}`: {err}")))?;

    // Id and role are stamped **separately and semantically**. The member id
    // addresses the run-scoped roster profile projected from the snapshot,
    // which carries the exact provider pin and canonical wire model. The role
    // stays the Fleet's semantic role, because that is what gates, handoffs,
    // and records key on — overwriting it with the profile id (as an earlier
    // pass did) silently broke every gate whose member id differs from its
    // role.
    request.profile = Some(binding.member_id.clone());
    request.role = Some(binding.member_role.clone());

    // `subagent_type` is cleared rather than defaulted so the selected roster
    // profile's Runtime role is what picks the child posture.
    request.subagent_type = None;
    // The Runtime/parent intersection becomes an actual tool policy the child
    // enforces, not a Fleet identity label.
    request.allowed_tools = binding.authority.allowed_tools.clone();
    request.disallowed_tools = binding.authority.disallowed_tools.clone();
    request.write_authority = Some(binding.authority.write_authority.to_string());
    request.max_depth = Some(
        request
            .max_depth
            .map_or(binding.authority.max_depth, |asked| {
                asked.min(binding.authority.max_depth)
            }),
    );

    // A member that resolves read-only under the live posture cannot hold a
    // write claim, so any scope the script declared is dropped here rather
    // than refused: the script cannot predict every member's resolved
    // posture, and `validate_spawn_write_contract` would otherwise refuse the
    // task after the Router had been paid. A write-capable member with no
    // declared scope is left alone; the spawn boundary defaults it to the
    // workspace root exactly as it does for a plain Agent spawn.
    if binding.authority.write_authority == "read_only" {
        request.write_roots.clear();
        request.exact_files.clear();
        request.coordination_contracts.clear();
    }
    Ok(binding)
}

/// Which role a `task_started` event displays.
///
/// An exact-Fleet receipt wins over the spawn metadata, because the metadata's
/// role is the roster profile's **Runtime posture** — the closed role policy
/// selected after identity resolution — and rendering that where the member's role belongs
/// renames the operator's `auditor` to `scout` in the panel, the history card,
/// and the journal. The posture is not lost: it rides the same receipt in its
/// own field. Non-Fleet tasks keep the previous metadata-then-request order
/// exactly.
fn displayed_resolved_role(
    fleet_receipt: Option<&codewhale_workflow::FleetTaskReceipt>,
    metadata_role: Option<&str>,
    request_role: Option<&str>,
) -> Option<String> {
    fleet_receipt
        .map(|receipt| receipt.member_role.clone())
        .or_else(|| metadata_role.map(str::to_string))
        .or_else(|| request_role.map(str::to_string))
}

/// The visible line for a routing decision whose spawn then failed.
///
/// Kept separate from the recorder so the wording is testable without a live
/// driver, and so the receipt's own content-free `line()` stays the single
/// source of what a receipt may say.
fn orphaned_fleet_receipt_line(
    receipt: &codewhale_workflow::FleetTaskReceipt,
    error: &str,
) -> String {
    format!(
        "Fleet route {} spawn_failed=true reason={}",
        receipt.line(),
        error.replace('\n', " ")
    )
}

/// **Phase two**: route an already admitted task.
///
/// Only reachable once the task has passed its gates and holds a concurrency
/// slot, so this is the one place a reasoning router call — and any
/// cross-provider disclosure — can happen.
async fn route_admitted_exact_task(
    operation: &crate::fleet::exact::ExactFleetWorkflow,
    binding: &crate::fleet::exact::ExactMemberBinding,
    request: &mut TaskRequest,
) -> Result<codewhale_workflow::FleetTaskReceipt, DriverError> {
    let fleet = operation.snapshot().fleet().qualified();
    let launch = operation
        .route_admitted_task(binding, &request.description)
        .await
        .map_err(|err| DriverError::Rejected(format!("Fleet `{fleet}`: {err}")))?;

    request.thinking = Some(launch.thinking.clone());
    // **The launch authority is what the child runs under.** Binding stamped a
    // provisional copy so the write-scope contract could be checked for free;
    // this re-stamps from the value `route_admitted_task` recomputed and
    // verified, so the request that reaches the spawn boundary carries the
    // launched envelope and not an older one. Without this the launch's
    // `authority` was computed, put on a struct, and never read — a ceiling
    // that existed only as a field.
    apply_launch_authority(&fleet, &launch, request)?;
    Ok(launch.receipt)
}

/// Stamp the launched authority onto the request and refuse any drift.
///
/// Two things happen here and both are load-bearing. The envelope fields are
/// overwritten from `launch.authority`, so the spawn input is built from the
/// launched value rather than the admitted one. And `max_depth` is intersected
/// rather than replaced, because a task may legitimately ask for *less* nesting
/// than its ceiling allows — but never more.
fn apply_launch_authority(
    fleet: &str,
    launch: &crate::fleet::exact::ExactMemberLaunch,
    request: &mut TaskRequest,
) -> Result<(), DriverError> {
    let authority = &launch.authority;

    // Identity first: an envelope stamped onto the wrong member's request is a
    // widening as surely as a wider envelope would be.
    if request.profile.as_deref() != Some(launch.member_id.as_str())
        || request.role.as_deref() != Some(launch.member_role.as_str())
    {
        return Err(DriverError::Rejected(format!(
            "fleet `{fleet}`: task identity drifted between admission and launch (request \
             profile={:?} role={:?}, launch member `{}` role `{}`); the launch is refused rather \
             than run under an envelope resolved for a different member.",
            request.profile, request.role, launch.member_id, launch.member_role,
        )));
    }

    request.allowed_tools = authority.allowed_tools.clone();
    request.disallowed_tools = authority.disallowed_tools.clone();
    request.write_authority = Some(authority.write_authority.to_string());
    request.subagent_type = None;
    request.max_depth = Some(
        request
            .max_depth
            .map_or(authority.max_depth, |asked| asked.min(authority.max_depth)),
    );

    // The receipt records the fingerprint; the request now carries the envelope
    // it names. Recomputing the fingerprint from what was just stamped is the
    // check that the two describe each other — a mismatch here means a field
    // was added to the envelope and not to the stamping, which is exactly the
    // silent-gap failure this whole seam exists to prevent.
    let expected = authority.fingerprint();
    if launch.receipt.authority_fingerprint.as_deref() != Some(expected.as_str()) {
        return Err(DriverError::Rejected(format!(
            "fleet `{fleet}`: member `{}` produced a receipt whose authority fingerprint does not \
             match the envelope being installed (receipt={:?} envelope={expected}). Failing \
             closed.",
            launch.member_id, launch.receipt.authority_fingerprint,
        )));
    }
    Ok(())
}

// Pre-existing spawn signature that grew `vm_cancel` for the cancel-interrupt
// wiring; the args mirror one workflow run's context and are consumed once.
#[allow(clippy::too_many_arguments)]
async fn run_workflow_vm(
    run_id: String,
    source: String,
    args: Value,
    driver: Arc<SubAgentWorkflowDriver>,
    state: Arc<WorkflowWorkspaceState>,
    context: ToolContext,
    vm_cancel: WorkflowRunCancel,
) {
    let vm = WorkflowVm::new();
    let run = vm.run_script_with_cancel(&source, args, driver.clone(), vm_cancel.clone());
    tokio::pin!(run);
    let result = tokio::select! {
        biased;
        () = driver.parent_cancel_token.cancelled() => {
            vm_cancel.cancel();
            driver.force_cancel_all();
            Err(codewhale_workflow_py::WorkflowPyError::Cancelled)
        }
        result = &mut run => result,
    };
    let mut status = WorkflowRunStatus::Completed;
    let mut output = None;
    let mut error = None;
    match result {
        Ok(value) => {
            output = Some(value);
        }
        Err(err) => {
            status = WorkflowRunStatus::Failed;
            error = Some(err.to_string());
        }
    }
    if driver.parent_cancel_token.is_cancelled() {
        driver.finalize_running_tasks_cancelled();
        status = WorkflowRunStatus::Cancelled;
        output = None;
        error = Some("Workflow cancelled by its parent session".to_string());
    }
    let snapshot = {
        let mut runs_guard = match state.runs.lock() {
            Ok(guard) => guard,
            Err(_) => {
                state.mark_owner_missing(&run_id);
                return;
            }
        };
        let Some(record) = runs_guard.get_mut(&run_id) else {
            state.mark_owner_missing(&run_id);
            return;
        };
        if record.status != WorkflowRunStatus::Cancelled {
            // Receipt honesty: a script that returns a value has not
            // necessarily orchestrated anything. Classify against the slot
            // ledger — every requested task either became a child with a
            // terminal record or landed in `dispatch_failures` (driver
            // rejections and, via `ProgressEvent::TaskRejected`, VM-level
            // rejections that previously vanished into null slots), and a
            // fan-out whose every slot failed — script throws included —
            // arrives via the dead-fan-out counter.
            if status == WorkflowRunStatus::Completed {
                let task_records = driver.task_records_snapshot();
                let ledger = SlotLedger {
                    tasks: task_records.len(),
                    failed_tasks: task_records
                        .iter()
                        .filter(|task| task.failed_for_ledger())
                        .count(),
                    rejected: record.dispatch_failure_count,
                    dead_fanouts: driver.dead_fanout_count(),
                    dropped_slots: driver.dropped_slot_count(),
                    any_child_ran: !record.child_ids.is_empty(),
                    retained_detail: record
                        .dispatch_failures
                        .first()
                        .map(|failure| failure.message.clone()),
                };
                if let Some((slot_status, slot_error)) = ledger.classify() {
                    status = slot_status;
                    error = Some(slot_error);
                }
            }
            record.status = status;
            record.result = output;
            record.error = error.clone();
            if status == WorkflowRunStatus::Cancelled {
                let cancelled = WorkflowUiEvent::new(
                    &driver.owner_session_id,
                    WorkflowUiEventKind::RunCancelled {
                        reason: error
                            .clone()
                            .unwrap_or_else(|| "Workflow cancelled".to_string()),
                    },
                );
                record.push_event(cancelled.clone());
                driver.emit_ui_event(&cancelled);
            }
            record.completed_at_ms = Some(now_ms());
        }
        record.clone()
    };
    let verify_on_complete = state
        .runs
        .lock()
        .ok()
        .and_then(|guard| guard.get(&run_id).map(|record| record.verify_on_complete))
        .unwrap_or(false);
    if snapshot.status == WorkflowRunStatus::Completed && verify_on_complete {
        let verification = tokio::select! {
            biased;
            () = driver.parent_cancel_token.cancelled() => {
                if let Ok(mut runs_guard) = state.runs.lock()
                    && let Some(record) = runs_guard.get_mut(&run_id)
                {
                    record.status = WorkflowRunStatus::Cancelled;
                    record.error = Some("Workflow cancelled during completion verification".to_string());
                }
                None
            }
            verification = run_workflow_completion_gates(&context) => Some(verification),
        };
        match verification {
            Some(Ok(verification)) => {
                if let Ok(mut runs_guard) = state.runs.lock()
                    && let Some(record) = runs_guard.get_mut(&run_id)
                    && record.status != WorkflowRunStatus::Cancelled
                {
                    record.verification = Some(verification);
                }
            }
            Some(Err(err)) => {
                if let Ok(mut runs_guard) = state.runs.lock()
                    && let Some(record) = runs_guard.get_mut(&run_id)
                    && record.status != WorkflowRunStatus::Cancelled
                {
                    record.status = WorkflowRunStatus::Failed;
                    record.error = Some(format!("verification gates failed: {err}"));
                }
            }
            None => {}
        }
    }
    // Reconcile run-wide usage totals from per-task telemetry (#2974).
    let run_usage = run_usage_totals(&driver.task_records_snapshot());
    let snapshot = state
        .runs
        .lock()
        .ok()
        .and_then(|mut guard| {
            let record = guard.get_mut(&run_id)?;
            if record.status != WorkflowRunStatus::Cancelled {
                record.lifecycle_seq = record.lifecycle_seq.saturating_add(1);
                if run_usage.is_some() {
                    record.usage = run_usage.clone();
                }
                let completed = WorkflowUiEvent::new(
                    &driver.owner_session_id,
                    WorkflowUiEventKind::RunCompleted {
                        status: record.status,
                        error: record.error.clone(),
                        usage: run_usage.clone(),
                        result_preview: record.result.as_ref().and_then(workflow_result_preview),
                    },
                );
                record.push_event(completed.clone());
                // Live stream terminal events even when recorded outside the
                // driver helper (completion path).
                driver.emit_ui_event(&completed);
            }
            Some(record.clone())
        })
        .unwrap_or(snapshot);
    let mut terminal = snapshot;
    if let Err(err) = state.try_record_snapshot(&terminal) {
        // Status reads and the parent receipt must agree when the final
        // journal append fails. Keep completed child output as evidence and
        // preserve any cancellation recorded while the append was attempted.
        terminal = {
            let mut runs = state
                .runs
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let record = runs.entry(run_id.clone()).or_insert(terminal);
            if record.status != WorkflowRunStatus::Cancelled {
                record.status = WorkflowRunStatus::Failed;
            }
            let persistence_error =
                format!("workflow terminal journal snapshot could not be persisted: {err}");
            let error = match record.error.take() {
                Some(error) => format!("{persistence_error}; prior outcome: {error}"),
                None => persistence_error,
            };
            record.error = Some(error.clone());
            record.lifecycle_seq = record.lifecycle_seq.saturating_add(1);
            let event = WorkflowUiEvent::new(
                &driver.owner_session_id,
                if record.status == WorkflowRunStatus::Cancelled {
                    WorkflowUiEventKind::RunCancelled { reason: error }
                } else {
                    WorkflowUiEventKind::RunCompleted {
                        status: record.status,
                        error: record.error.clone(),
                        usage: record.usage.clone(),
                        result_preview: record.result.as_ref().and_then(workflow_result_preview),
                    }
                },
            );
            record.push_event(event.clone());
            driver.emit_ui_event(&event);
            record.clone()
        };
        state.mark_owner_missing(&run_id);
    } else {
        state.reconcile_snapshot(&terminal);
    }
    write_run_report_artifact(&context.workspace, &terminal);
    finish_workflow_controller(&state, &terminal);
}

mod report;

use report::{
    bounded_raw_preview, write_run_report_artifact, write_schema_raw_artifact, written_run_report,
};

fn session_workflow_config_store()
-> &'static Mutex<HashMap<PathBuf, codewhale_config::WorkflowConfigToml>> {
    static STORE: OnceLock<Mutex<HashMap<PathBuf, codewhale_config::WorkflowConfigToml>>> =
        OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn workflow_session_key(workspace: &Path) -> PathBuf {
    workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf())
}

/// Install the session `[workflow]` table after a config.toml reload (or a
/// test mutation). `/workflow settings` and the workflow tool both read this
/// so a refresh cannot leave the two surfaces disagreeing.
pub fn set_session_workflow_config(workspace: &Path, config: codewhale_config::WorkflowConfigToml) {
    session_workflow_config_store()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(workflow_session_key(workspace), config);
}

/// The refreshed session `[workflow]` table, if a reload (or test) installed
/// one for this workspace.
pub fn session_workflow_config(workspace: &Path) -> Option<codewhale_config::WorkflowConfigToml> {
    session_workflow_config_store()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&workflow_session_key(workspace))
        .cloned()
}

/// The effective `[workflow]` table: the refreshed session table when one has
/// been installed, otherwise the runtime snapshot, otherwise product defaults.
fn workflow_config_for(runtime: &SubAgentRuntime) -> codewhale_config::WorkflowConfigToml {
    session_workflow_config(&runtime.context.workspace).unwrap_or_else(|| {
        runtime
            .api_config
            .as_deref()
            .map(codewhale_runtime::config::Config::workflow_config)
            .unwrap_or_default()
    })
}

fn workflow_result_for(
    run_id: &str,
    state: Arc<WorkflowWorkspaceState>,
    owner_session_id: &str,
) -> Result<ToolResult, ToolError> {
    let record = {
        let runs_guard = lock_mutex(&state.runs)?;
        runs_guard
            .get(run_id)
            .filter(|record| record.owner_session_id.as_deref() == Some(owner_session_id))
            .cloned()
            .ok_or_else(|| {
                ToolError::invalid_input(format!("Unknown workflow run_id '{run_id}'"))
            })?
    };
    let journal_path = state.journal_path().to_path_buf();
    let (payload, bounds) = bounded_run_record_value(&record, &journal_path);
    let mut result =
        ToolResult::json(&payload).map_err(|err| ToolError::execution_failed(err.to_string()))?;
    let summary = record.summary();
    result.metadata = Some(json!({
        "run_id": summary.run_id,
        "status": summary.status,
        "terminal": summary.status != WorkflowRunStatus::Running,
        "child_count": summary.child_count,
        "schema_error_count": summary.schema_error_count,
        "schema_repair_count": summary.schema_repair_count,
        "dispatch_failure_count": summary.dispatch_failure_count,
        "event_count": summary.event_count,
        "events_returned": bounds.events_returned,
        "events_omitted": bounds.events_omitted,
        "dispatch_failures_returned": bounds.dispatch_failures_returned,
        "dispatch_failures_omitted": bounds.dispatch_failures_omitted,
        "events_dropped": summary.events_dropped,
        "last_event_type": summary.last_event_type,
        "truncated": bounds.truncated(),
        "payload_budget_chars": WORKFLOW_RESULT_MAX_CHARS,
        "journal_path": journal_path.display().to_string(),
        // #4126: durable plan-approval receipt for audit/receipt consumers.
        "plan_approval": record.plan_approval,
    }));
    Ok(result)
}

/// What `bounded_run_record_value` clipped out of the model-facing payload.
#[derive(Debug, Default)]
struct RunPayloadBounds {
    events_returned: usize,
    events_omitted: usize,
    progress_returned: usize,
    progress_omitted: u64,
    dispatch_failures_returned: usize,
    dispatch_failures_omitted: u64,
    dispatch_failure_fields_truncated: usize,
    result_truncated: bool,
    leaf_outputs_truncated: usize,
}

impl RunPayloadBounds {
    fn truncated(&self) -> bool {
        self.events_omitted > 0
            || self.progress_omitted > 0
            || self.dispatch_failures_omitted > 0
            || self.dispatch_failure_fields_truncated > 0
            || self.result_truncated
            || self.leaf_outputs_truncated > 0
    }
}

/// Build the model-facing view of a run record (#2974). The JSON shape is
/// identical to the full record (panel hydration and history cards keep
/// working unchanged), but the unbounded parts are clipped:
///
/// - `events`: newest `WORKFLOW_RESULT_EVENTS_TAIL` entries.
/// - `progress`: newest `WORKFLOW_RESULT_PROGRESS_TAIL` lines.
/// - `dispatch_failures`: newest `WORKFLOW_RESULT_DISPATCH_FAILURES_TAIL`
///   entries with bounded string fields.
/// - `result` / `verification`: collapsed to a preview + journal pointer
///   when the serialized value exceeds `WORKFLOW_RESULT_VALUE_MAX_CHARS`.
/// - `execution.leaf_results[*].output`: per-leaf preview capped at
///   `WORKFLOW_RESULT_LEAF_OUTPUT_MAX_CHARS`.
///
/// Full detail remains available in `.codewhale/workflow-runs.jsonl`; every
/// clip adds an explicit note/pointer so the model can fetch more on demand.
fn bounded_run_record_value(
    record: &WorkflowRunRecord,
    journal_path: &Path,
) -> (Value, RunPayloadBounds) {
    let mut bounds = RunPayloadBounds::default();
    let journal = journal_path.display().to_string();
    let mut value = serde_json::to_value(record).unwrap_or_else(|_| json!({}));
    let Some(obj) = value.as_object_mut() else {
        return (value, bounds);
    };

    // The structured failure tail below is intentionally clipped, but panel
    // summaries still need the exact saturating total to remain truthful
    // after replay.
    obj.insert(
        "dispatch_failure_count".to_string(),
        json!(record.dispatch_failure_count),
    );
    obj.insert("progress_count".to_string(), json!(record.progress_count));

    if let Some(events) = obj.get_mut("events").and_then(Value::as_array_mut) {
        if events.len() > WORKFLOW_RESULT_EVENTS_TAIL {
            let omitted = events.len() - WORKFLOW_RESULT_EVENTS_TAIL;
            events.drain(..omitted);
            bounds.events_omitted = omitted;
        }
        bounds.events_returned = events.len();
    }
    if bounds.events_omitted > 0 {
        obj.insert(
            "events_note".to_string(),
            json!(format!(
                "showing the newest {} of {} events; full stream: {journal}",
                bounds.events_returned,
                bounds.events_returned + bounds.events_omitted,
            )),
        );
    }

    if let Some(progress) = obj.get_mut("progress").and_then(Value::as_array_mut) {
        if progress.len() > WORKFLOW_RESULT_PROGRESS_TAIL {
            let omitted = progress.len() - WORKFLOW_RESULT_PROGRESS_TAIL;
            progress.drain(..omitted);
        }
        bounds.progress_returned = progress.len();
        let returned = u64::try_from(bounds.progress_returned).unwrap_or(u64::MAX);
        bounds.progress_omitted = record.progress_count.saturating_sub(returned);
    }
    if bounds.progress_omitted > 0 {
        obj.insert(
            "progress_note".to_string(),
            json!(format!(
                "showing the newest {} of {} progress lines; full log: {journal}",
                bounds.progress_returned, record.progress_count,
            )),
        );
    }

    if let Some(failures) = obj
        .get_mut("dispatch_failures")
        .and_then(Value::as_array_mut)
    {
        if failures.len() > WORKFLOW_RESULT_DISPATCH_FAILURES_TAIL {
            let omitted = failures.len() - WORKFLOW_RESULT_DISPATCH_FAILURES_TAIL;
            failures.drain(..omitted);
        }
        bounds.dispatch_failures_returned = failures.len();
        for failure in failures {
            let Some(fields) = failure.as_object_mut() else {
                continue;
            };
            for key in ["label", "phase", "message"] {
                let Some(slot) = fields.get_mut(key) else {
                    continue;
                };
                let Some(raw) = slot.as_str() else {
                    continue;
                };
                if raw.chars().count() > WORKFLOW_RESULT_DISPATCH_FAILURE_FIELD_MAX_CHARS {
                    *slot = Value::String(truncate_chars(
                        raw,
                        WORKFLOW_RESULT_DISPATCH_FAILURE_FIELD_MAX_CHARS,
                    ));
                    bounds.dispatch_failure_fields_truncated += 1;
                }
            }
        }
    }
    bounds.dispatch_failures_omitted = record
        .dispatch_failure_count
        .saturating_sub(u64::try_from(bounds.dispatch_failures_returned).unwrap_or(u64::MAX));
    if bounds.dispatch_failures_omitted > 0 || bounds.dispatch_failure_fields_truncated > 0 {
        obj.insert(
            "dispatch_failures_note".to_string(),
            json!(format!(
                "showing {} of {} dispatch failures with bounded fields; full record: {journal}",
                bounds.dispatch_failures_returned, record.dispatch_failure_count,
            )),
        );
    }

    for key in ["result", "verification"] {
        let Some(raw) = obj.get(key).filter(|value| !value.is_null()) else {
            continue;
        };
        let text = raw.to_string();
        if text.chars().count() > WORKFLOW_RESULT_VALUE_MAX_CHARS {
            obj.insert(
                key.to_string(),
                json!({
                    "truncated": true,
                    "omitted_chars": text.chars().count() - WORKFLOW_RESULT_VALUE_MAX_CHARS,
                    "preview": truncate_chars(&text, WORKFLOW_RESULT_VALUE_MAX_CHARS),
                    "full_detail": journal,
                }),
            );
            bounds.result_truncated = true;
        }
    }

    if let Some(leaves) = obj
        .get_mut("execution")
        .and_then(|execution| execution.get_mut("leaf_results"))
        .and_then(Value::as_array_mut)
    {
        for leaf in leaves {
            let too_long = leaf
                .get("output")
                .and_then(Value::as_str)
                .is_some_and(|output| {
                    output.chars().count() > WORKFLOW_RESULT_LEAF_OUTPUT_MAX_CHARS
                });
            if too_long
                && let Some(slot) = leaf.get_mut("output")
                && let Some(output) = slot.as_str()
            {
                let clipped = format!(
                    "{} [leaf output truncated to {WORKFLOW_RESULT_LEAF_OUTPUT_MAX_CHARS} chars; full text: {journal}]",
                    truncate_chars(output, WORKFLOW_RESULT_LEAF_OUTPUT_MAX_CHARS),
                );
                *slot = Value::String(clipped);
                bounds.leaf_outputs_truncated += 1;
            }
        }
    }

    (value, bounds)
}

/// One readable line for what a run returned: the text itself, an object's
/// own `summary`/`message`/`text`, or the slot names with the empty ones
/// named — never raw JSON and never a bare "N field(s)". Bounded.
pub fn workflow_result_preview(value: &Value) -> Option<String> {
    const MAX: usize = 200;
    let preview = match value {
        Value::Null => return None,
        Value::String(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => {
            let empty = items.iter().filter(|item| item.is_null()).count();
            let noun = if items.len() == 1 { "item" } else { "items" };
            if empty > 0 {
                format!("{} {noun}, {empty} empty", items.len())
            } else {
                format!("{} {noun}", items.len())
            }
        }
        Value::Object(map) => {
            if let Some(text) = ["summary", "message", "text"]
                .iter()
                .find_map(|key| map.get(*key).and_then(Value::as_str))
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|text| !text.is_empty())
            {
                text
            } else {
                let filled: Vec<&str> = map
                    .iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, _)| k.as_str())
                    .collect();
                let empty: Vec<&str> = map
                    .iter()
                    .filter(|(_, v)| v.is_null())
                    .map(|(k, _)| k.as_str())
                    .collect();
                match (filled.is_empty(), empty.is_empty()) {
                    (true, true) => return None,
                    (false, true) => filled.join(", "),
                    (true, false) => format!("empty: {}", empty.join(", ")),
                    (false, false) => {
                        format!("{} · empty: {}", filled.join(", "), empty.join(", "))
                    }
                }
            }
        }
    };
    let preview = preview.trim();
    (!preview.is_empty()).then(|| truncate_chars(preview, MAX))
}

/// Char-boundary-safe truncation with an ellipsis (precedent:
/// `cargo_failure_summary::truncate_chars`).
fn truncate_chars(text: &str, max_chars: usize) -> String {
    if let Some((idx, _)) = text.char_indices().nth(max_chars) {
        if max_chars < 3 {
            return text[..idx].to_string();
        }
        let truncate_at = text
            .char_indices()
            .nth(max_chars - 3)
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        format!("{}...", &text[..truncate_at])
    } else {
        text.to_string()
    }
}

#[derive(Debug)]
struct WorkflowSource {
    source: String,
    path: Option<PathBuf>,
}

fn workflow_source(input: &Value, context: &ToolContext) -> Result<WorkflowSource, ToolError> {
    let script = match optional_str(input, "script")? {
        Some(script) => Some(script),
        None => optional_str(input, "source")?,
    };
    let source_path = match optional_str(input, "source_path")? {
        Some(path) => Some(path),
        None => optional_str(input, "path")?,
    };

    let provided = [
        script.as_ref().is_some_and(|s| !s.trim().is_empty()),
        source_path.is_some(),
    ]
    .into_iter()
    .filter(|present| *present)
    .count();
    if provided > 1 {
        return Err(ToolError::invalid_input(
            "Use exactly one of script or source_path",
        ));
    }
    if script.is_some_and(|source| source.len() > WORKFLOW_SOURCE_MAX_BYTES) {
        return Err(ToolError::invalid_input(format!(
            "workflow source exceeds {WORKFLOW_SOURCE_MAX_BYTES} bytes"
        )));
    }
    let script = script.map(str::to_string);

    match (script, source_path) {
        (Some(source), None) if !source.trim().is_empty() => workflow_source_from_raw(source, None),
        (None, Some(path)) => read_workflow_source_path(path, context),
        _ => Err(ToolError::missing_field("script")),
    }
}

fn read_workflow_source_path(
    path: &str,
    context: &ToolContext,
) -> Result<WorkflowSource, ToolError> {
    let raw = Path::new(path);
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        context.workspace.join(raw)
    };
    let canonical = joined.canonicalize().map_err(|err| {
        ToolError::invalid_input(format!(
            "Failed to resolve workflow source_path '{path}': {err}"
        ))
    })?;
    if !context.trust_mode {
        let workspace = context
            .workspace
            .canonicalize()
            .unwrap_or_else(|_| context.workspace.clone());
        let home_store = codewhale_paths::user_home()
            .map(|home| home.join(".codewhale").join("workflows"))
            .and_then(|dir| dir.canonicalize().ok());
        let inside_home_store = home_store
            .as_deref()
            .is_some_and(|dir| canonical.starts_with(dir));
        if !canonical.starts_with(&workspace) && !inside_home_store {
            return Err(ToolError::permission_denied(format!(
                "workflow source_path must stay inside the workspace or ~/.codewhale/workflows: {}",
                canonical.display()
            )));
        }
    }
    let file = std::fs::File::open(&canonical).map_err(|err| {
        ToolError::execution_failed(format!(
            "Failed to read workflow source_path '{}': {err}",
            canonical.display()
        ))
    })?;
    if file
        .metadata()
        .is_ok_and(|metadata| metadata.len() > WORKFLOW_SOURCE_MAX_BYTES as u64)
    {
        return Err(ToolError::invalid_input(format!(
            "workflow source_path '{}' exceeds {WORKFLOW_SOURCE_MAX_BYTES} bytes",
            canonical.display()
        )));
    }
    let mut source = String::new();
    let mut reader = file.take(WORKFLOW_SOURCE_MAX_BYTES as u64 + 1);
    reader.read_to_string(&mut source).map_err(|err| {
        ToolError::execution_failed(format!(
            "Failed to read workflow source_path '{}': {err}",
            canonical.display()
        ))
    })?;
    if source.len() > WORKFLOW_SOURCE_MAX_BYTES {
        return Err(ToolError::invalid_input(format!(
            "workflow source_path '{}' exceeds {WORKFLOW_SOURCE_MAX_BYTES} bytes",
            canonical.display()
        )));
    }
    workflow_source_from_raw(source, Some(canonical))
}

fn workflow_source_from_raw(
    source: String,
    path: Option<PathBuf>,
) -> Result<WorkflowSource, ToolError> {
    codewhale_workflow_py::validate_workflow_source(&source).map_err(|err| {
        ToolError::invalid_input(format!("Invalid Python workflow source: {err}"))
    })?;
    Ok(WorkflowSource { source, path })
}

#[derive(Debug, Clone)]
struct RuntimeTaskRecord {
    agent_id: String,
    label: Option<String>,
    status: IrWorkflowRunStatus,
    output: Option<String>,
    schema_error: Option<String>,
    usage: Option<WorkflowTaskUsage>,
}

impl RuntimeTaskRecord {
    /// Whether this record ended in a terminal state that produced no usable
    /// result — the states the slot ledger counts as a failed task.
    ///
    /// `BudgetExceeded` is the named gap this exists to close: a child that
    /// dies of budget exhaustion is a failed task for the all-failed rule,
    /// not an invisible one. `Cancelled` is
    /// deliberately excluded: it is the run's own stop, not lost work, and
    /// run-level cancellation is finalized before this ledger is consulted.
    fn failed_for_ledger(&self) -> bool {
        matches!(
            self.status,
            IrWorkflowRunStatus::Failed | IrWorkflowRunStatus::BudgetExceeded
        )
    }
}

/// Bound on the workflow completion pump inbox (#6147): one completion per
/// terminated workflow child, drained by the pump task.
const WORKFLOW_COMPLETION_CHANNEL_CAPACITY: usize = 64;

struct SubAgentWorkflowDriver {
    run_id: String,
    owner_session_id: String,
    manager: SharedSubAgentManager,
    runtime: SubAgentRuntime,
    owner_runtime: Option<tokio::runtime::Handle>,
    parent_cancel_token: CancellationToken,
    state: Arc<WorkflowWorkspaceState>,
    completion_tx: mpsc::Sender<SubAgentCompletion>,
    completion_state: Arc<Mutex<CompletionState>>,
    child_ids: Arc<Mutex<Vec<String>>>,
    /// Monotonic 0-based child admission counter for `workflow_child_index`.
    child_counter: AtomicU32,
    /// Tickets for `task_queued` events, so a start can name the wait it ends.
    queue_tickets: AtomicU64,
    max_children: u32,
    /// Latest `phase(...)` title observed on this run (used when a task omits
    /// an explicit `phase` option).
    current_phase: Mutex<Option<String>>,
    task_records: Arc<Mutex<HashMap<String, RuntimeTaskRecord>>>,
    /// Fan-outs that resolved with every slot failed (`ProgressEvent::FanoutAllSlotsFailed`),
    /// script throws included. Consulted by the terminal slot ledger: those
    /// fan-outs can leave no task record at all.
    dead_fanouts: AtomicU32,
    dropped_slots: AtomicU32,
    concurrent_gate: Arc<Semaphore>,
    /// Held permits for in-flight children; released on completion/cancel.
    spawn_permits: Mutex<HashMap<String, OwnedSemaphorePermit>>,
    /// Optional named Fleet roster for resolving Workflow task roles (#4177/#4178).
    fleet_name: Option<String>,
    /// The Fleet this Workflow is bound to, frozen at start. For an exact
    /// fleet this holds the immutable snapshot every task launch reads from,
    /// which is why editing `fleets/<name>.toml` mid-run cannot move a route.
    fleet: WorkflowFleetBinding,
    /// Workspace root, for durable `responseSchema` raw-output artifacts
    /// written beside the run report (#5583).
    workspace: PathBuf,
    evaluator: Mutex<Option<Arc<Mutex<VerifiedCandidateEvaluator>>>>,
    read_only_envelope: bool,
}

impl SubAgentWorkflowDriver {
    #[allow(clippy::too_many_arguments)]
    fn new(
        run_id: String,
        owner_session_id: String,
        manager: SharedSubAgentManager,
        mut runtime: SubAgentRuntime,
        state: Arc<WorkflowWorkspaceState>,
        fleet: WorkflowFleetBinding,
        workspace: PathBuf,
        read_only_envelope: bool,
    ) -> Arc<Self> {
        let fleet_name = fleet.name();
        let workflow_cfg = workflow_config_for(&runtime);
        let parent_cancel_token = runtime.cancel_token.clone();
        runtime.cancel_token = runtime.cancel_token.child_token();
        runtime.context.cancel_token = Some(runtime.cancel_token.clone());
        let (completion_tx, completion_rx) = mpsc::channel(WORKFLOW_COMPLETION_CHANNEL_CAPACITY);
        let driver = Arc::new(Self {
            run_id,
            owner_session_id,
            manager,
            runtime,
            owner_runtime: tokio::runtime::Handle::try_current().ok(),
            parent_cancel_token,
            state,
            completion_tx,
            completion_state: Arc::new(Mutex::new(CompletionState::default())),
            child_ids: Arc::new(Mutex::new(Vec::new())),
            child_counter: AtomicU32::new(0),
            queue_tickets: AtomicU64::new(0),
            max_children: workflow_cfg.max_children,
            current_phase: Mutex::new(None),
            task_records: Arc::new(Mutex::new(HashMap::new())),
            dead_fanouts: AtomicU32::new(0),
            dropped_slots: AtomicU32::new(0),
            concurrent_gate: Arc::new(Semaphore::new(
                (workflow_cfg.max_concurrent as usize).min(WORKFLOW_MAX_CONCURRENT),
            )),
            spawn_permits: Mutex::new(HashMap::new()),
            fleet_name,
            fleet,
            workspace,
            evaluator: Mutex::new(None),
            read_only_envelope,
        });
        spawn_completion_pump(driver.clone(), completion_rx);
        driver
    }

    fn force_cancel_all(&self) {
        self.concurrent_gate.close();
        self.runtime.cancel_token.cancel();
        let ids = self
            .child_ids
            .lock()
            .map(|ids| ids.clone())
            .unwrap_or_default();
        if let Ok(mut permits) = self.spawn_permits.lock() {
            permits.clear();
        }
        cancel_child_agents(
            self.manager.clone(),
            self.owner_session_id.clone(),
            ids,
            self.owner_runtime.clone(),
            self.runtime.event_tx.clone(),
        );
        if let Ok(mut state) = self.completion_state.lock() {
            for (_, waiter) in state.waiters.drain() {
                let _ = waiter.send(TaskCompletion::Cancelled);
            }
        }
    }

    fn ensure_admission_open(&self) -> Result<(), DriverError> {
        if self.concurrent_gate.is_closed() || self.runtime.cancel_token.is_cancelled() {
            Err(DriverError::Rejected("workflow admission cancelled".into()))
        } else {
            Ok(())
        }
    }

    fn finalize_running_tasks_cancelled(&self) {
        let ids = self
            .child_ids
            .lock()
            .map(|ids| ids.clone())
            .unwrap_or_default();
        for id in &ids {
            self.record_task_completion(id, &TaskCompletion::Cancelled, None);
        }
    }

    fn record_child(&self, agent_id: &str) {
        if let Ok(mut ids) = self.child_ids.lock()
            && !ids.iter().any(|id| id == agent_id)
        {
            ids.push(agent_id.to_string());
        }
        if let Ok(mut runs) = self.state.runs.lock()
            && let Some(record) = runs.get_mut(&self.run_id)
            && !record.child_ids.iter().any(|id| id == agent_id)
        {
            record.child_ids.push(agent_id.to_string());
        }
    }

    fn record_run_event(&self, event: WorkflowUiEvent) {
        let recorded = if let Ok(mut runs) = self.state.runs.lock()
            && let Some(record) = runs.get_mut(&self.run_id)
        {
            // A terminal run's event list is the cancel/complete receipt.
            // Racing VM and child completions must not append after that.
            if record.status != WorkflowRunStatus::Running {
                return;
            }
            record.push_event(event.clone());
            true
        } else {
            false
        };
        if recorded {
            self.state.record_event(&self.run_id, &event);
        }
        // #4122: stream typed events live into the panel + history card.
        self.emit_ui_event(&event);
    }

    /// Publish a flattened WorkflowUiEvent on the engine event bus so the TUI
    /// can hydrate the panel while the tool is still running.
    fn emit_ui_event(&self, event: &WorkflowUiEvent) {
        let Some(tx) = self.runtime.event_tx.as_ref() else {
            return;
        };
        let Ok(mut value) = serde_json::to_value(event) else {
            return;
        };
        if let Some(obj) = value.as_object_mut() {
            obj.insert("run_id".to_string(), json!(self.run_id));
        }
        let ui_event = Event::WorkflowUi {
            owner_session_id: self.owner_session_id.clone(),
            run_id: self.run_id.clone(),
            event: value,
        };
        // A lost terminal event leaves a row or a whole run looking live
        // forever; those wait for capacity. Progress stays lossy.
        if matches!(
            event.kind,
            WorkflowUiEventKind::RunCompleted { .. }
                | WorkflowUiEventKind::RunCancelled { .. }
                | WorkflowUiEventKind::TaskCompleted { .. }
        ) {
            send_terminal_event(tx, ui_event);
        } else {
            let _ = tx.try_send(ui_event);
        }
    }

    fn record_task_started(
        &self,
        agent_id: &str,
        request: &TaskRequest,
        metadata: &WorkflowTaskSpawnMetadata,
        result: &crate::tools::subagent::SubAgentResult,
        fleet_receipt: Option<codewhale_workflow::FleetTaskReceipt>,
        queue_ticket: Option<u64>,
    ) {
        // Prefer typed spawn metadata over request fields so panel/history never
        // need to re-derive labels from the child prompt (#4119).
        let label = metadata
            .workflow_task_label
            .clone()
            .or_else(|| request.label.clone());
        self.record_run_event(WorkflowUiEvent::new(
            &self.owner_session_id,
            WorkflowUiEventKind::TaskStarted(Box::new(WorkflowTaskStartedEvent {
                task_id: agent_id.to_string(),
                label,
                role: request.role.as_deref().map(public_role_label),
                profile: request.profile.clone(),
                model: request.model.clone(),
                strength: request.model_strength.clone(),
                thinking: request.thinking.clone(),
                // #4039: both sides of the reasoning receipt come from the
                // spawn metadata the runtime minted, never from the request or
                // from current session config.
                requested_reasoning: metadata
                    .requested_reasoning
                    .clone()
                    .or_else(|| request.thinking.clone()),
                effective_reasoning: metadata.effective_reasoning.clone(),
                // Prefer spawn metadata (fleet-resolved); fall back to request.
                //
                // An exact-Fleet receipt overrides both, because the spawn
                // metadata's role is the roster profile's **Runtime posture** —
                // the closed role policy selected after member identity — and displaying
                // that where the member's role belongs silently renames the
                // operator's `auditor` to `scout`. The posture is not lost: it
                // rides the receipt as its own field.
                resolved_role: displayed_resolved_role(
                    fleet_receipt.as_ref(),
                    metadata.resolved_role.as_deref(),
                    request.role.as_deref(),
                ),
                resolved_profile: metadata
                    .resolved_profile
                    .clone()
                    .or_else(|| request.profile.clone()),
                resolved_provider: metadata.resolved_provider.clone(),
                resolved_model: metadata.resolved_model.clone(),
                route_source: metadata.route_source.clone(),
                child_route: Some(metadata.child_route.clone()),
                worktree: request.worktree,
                workspace: result.workspace.clone(),
                git_branch: result.git_branch.clone(),
                parent_task_id: metadata.parent_task_id.clone(),
                depth: metadata.depth,
                workflow_run_id: metadata.workflow_run_id.clone(),
                workflow_phase_id: metadata.workflow_phase_id.clone(),
                workflow_task_label: metadata.workflow_task_label.clone(),
                workflow_child_index: metadata.workflow_child_index,
                queue_ticket,
                fleet_receipt: fleet_receipt.clone(),
            })),
        ));
        // Also surface the decision as a run log line, so the receipt is
        // *visible* in the panel and transcript rather than only structured on
        // an event a UI has to know to unpack.
        if let Some(receipt) = fleet_receipt {
            self.record_run_event(WorkflowUiEvent::new(
                &self.owner_session_id,
                WorkflowUiEventKind::Log {
                    message: format!("Fleet route {}", receipt.line()),
                },
            ));
        }
    }

    /// Preserve a routing receipt whose task never became a child.
    ///
    /// A receipt normally rides the `task_started` event, which a failed spawn
    /// never emits. Recording it here keeps the run's history complete: the
    /// decision happened, the tokens were spent, and — if the Router ran on
    /// another provider — a bounded summary already left the host. Silence
    /// would make all three unrecoverable.
    fn record_orphaned_fleet_receipt(
        &self,
        receipt: &codewhale_workflow::FleetTaskReceipt,
        error: &str,
    ) {
        self.record_run_event(WorkflowUiEvent::new(
            &self.owner_session_id,
            WorkflowUiEventKind::Log {
                message: orphaned_fleet_receipt_line(receipt, error),
            },
        ));
    }

    fn record_task_request(&self, agent_id: &str, request: &TaskRequest) {
        if let Ok(mut records) = self.task_records.lock() {
            records
                .entry(agent_id.to_string())
                .or_insert_with(|| RuntimeTaskRecord {
                    agent_id: agent_id.to_string(),
                    label: request.label.clone(),
                    status: IrWorkflowRunStatus::Running,
                    output: None,
                    schema_error: None,
                    usage: None,
                });
        }
        let pending_completion = self
            .completion_state
            .lock()
            .ok()
            .and_then(|state| state.pending.get(agent_id).cloned());
        if let Some(completion) = pending_completion {
            self.record_task_completion(agent_id, &completion.completion, completion.usage);
        } else if self.runtime.cancel_token.is_cancelled() {
            self.record_task_completion(agent_id, &TaskCompletion::Cancelled, None);
        }
    }

    fn record_task_completion(
        &self,
        agent_id: &str,
        completion: &TaskCompletion,
        usage: Option<WorkflowTaskUsage>,
    ) {
        let mut terminal_event = None;
        if let Ok(mut records) = self.task_records.lock()
            && let Some(record) = records.get_mut(agent_id)
        {
            if usage.is_some() {
                record.usage = usage;
            }
            if record.status == IrWorkflowRunStatus::Running {
                let (status, output) = task_completion_status(completion);
                let (reason, kind) = view::task_stop(completion);
                record.status = status;
                record.output = output;
                terminal_event = Some(WorkflowUiEvent::new(
                    &self.owner_session_id,
                    WorkflowUiEventKind::TaskCompleted {
                        task_id: agent_id.to_string(),
                        status,
                        reason,
                        kind,
                        usage: record.usage.clone(),
                    },
                ));
            }
        }
        if let Some(event) = terminal_event {
            self.record_run_event(event);
        }
    }

    /// A rejected dispatch never produces a child agent, and inside
    /// `parallel()` the JS throw collapses to a `null` slot; this ledger keeps
    /// the rejection visible on the run record and result payload (#5035).
    fn record_dispatch_failure(
        &self,
        label: Option<String>,
        phase: Option<String>,
        message: String,
        queue_ticket: Option<u64>,
    ) {
        let failure = WorkflowDispatchFailure {
            at_ms: now_ms(),
            label,
            phase,
            message,
        };
        let slot = failure
            .label
            .as_deref()
            .or(failure.phase.as_deref())
            .unwrap_or("task");
        let progress_line = format!("dispatch failed for {slot}: {}", failure.message);
        let ui_event = WorkflowUiEvent::new(
            &self.owner_session_id,
            WorkflowUiEventKind::TaskDispatchFailed {
                label: failure.label.clone(),
                phase: failure.phase.clone(),
                message: failure.message.clone(),
                queue_ticket,
            },
        );
        if let Ok(mut runs) = self.state.runs.lock()
            && let Some(record) = runs.get_mut(&self.run_id)
        {
            if record.status != WorkflowRunStatus::Running {
                return;
            }
            record.push_progress(progress_line.clone());
            record.push_event(ui_event.clone());
            record.push_dispatch_failure(failure);
        }
        self.state.record_progress(&self.run_id, &progress_line);
        self.state.record_event(&self.run_id, &ui_event);
        self.emit_ui_event(&ui_event);
    }

    fn record_schema_validation_failure(&self, agent_id: &str, message: String) {
        if let Ok(mut records) = self.task_records.lock()
            && let Some(record) = records.get_mut(agent_id)
        {
            record.status = IrWorkflowRunStatus::Failed;
            record.schema_error = Some(message.clone());
            record.output = Some(message);
        }
    }

    /// Bounded preview + durable artifact for a failed `responseSchema`
    /// attempt's raw reply (#5583). The record keeps a preview; the full
    /// text goes to a `.txt` artifact beside the run report when it is
    /// larger than the preview, so the journal stays small while the
    /// evidence stays durable.
    fn schema_raw_receipt(
        &self,
        task_id: &str,
        attempt: u32,
        raw: &str,
    ) -> (String, Option<String>) {
        let preview = bounded_raw_preview(raw);
        let artifact = if raw.chars().count() > SCHEMA_RAW_PREVIEW_CHARS {
            write_schema_raw_artifact(&self.workspace, &self.run_id, task_id, attempt, raw)
        } else {
            None
        };
        (preview, artifact)
    }

    fn task_records_snapshot(&self) -> Vec<RuntimeTaskRecord> {
        self.task_records
            .lock()
            .map(|records| records.values().cloned().collect())
            .unwrap_or_default()
    }

    /// Count a fan-out that resolved with every slot failed. The prelude's
    /// run-log breadcrumb already names it for operators; this counter is
    /// what lets the terminal slot ledger act on it.
    fn record_dead_fanout(&self) {
        self.dead_fanouts.fetch_add(1, Ordering::SeqCst);
    }

    fn dead_fanout_count(&self) -> u32 {
        self.dead_fanouts.load(Ordering::SeqCst)
    }

    /// Count one slot a settled fan-out dropped while others survived; the
    /// per-slot breadcrumb already narrates it, this counter makes the loss
    /// visible to the terminal slot ledger.
    fn record_dropped_slot(&self) {
        self.dropped_slots.fetch_add(1, Ordering::SeqCst);
    }

    fn dropped_slot_count(&self) -> u32 {
        self.dropped_slots.load(Ordering::SeqCst)
    }

    fn add_waiter_or_complete(&self, agent_id: String, waiter: oneshot::Sender<TaskCompletion>) {
        let mut state = self
            .completion_state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(completion) = state.pending.remove(&agent_id) {
            drop(state);
            // The child may have completed before its permit was registered.
            // Consume that receipt and release the late-installed permit too.
            if let Ok(mut permits) = self.spawn_permits.lock() {
                permits.remove(&agent_id);
            }
            // Its receipt may also have arrived just after record_task_request
            // checked pending state. Replaying here closes that same race for
            // the durable task status; terminal transitions are idempotent.
            self.record_task_completion(&agent_id, &completion.completion, completion.usage);
            let _ = waiter.send(completion.completion);
        } else if self.runtime.cancel_token.is_cancelled() {
            if let Ok(mut permits) = self.spawn_permits.lock() {
                permits.remove(&agent_id);
            }
            let _ = waiter.send(TaskCompletion::Cancelled);
        } else {
            state.waiters.insert(agent_id, waiter);
        }
    }

    fn deliver_completion(
        &self,
        agent_id: String,
        completion: TaskCompletion,
        usage: Option<WorkflowTaskUsage>,
    ) {
        self.record_task_completion(&agent_id, &completion, usage.clone());
        if let Ok(mut permits) = self.spawn_permits.lock() {
            permits.remove(&agent_id);
        }
        let mut state = self
            .completion_state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(waiter) = state.waiters.remove(&agent_id) {
            let _ = waiter.send(completion);
        } else {
            state
                .pending
                .insert(agent_id, PendingCompletion { completion, usage });
        }
    }
}

#[derive(Clone)]
struct PendingCompletion {
    completion: TaskCompletion,
    usage: Option<WorkflowTaskUsage>,
}

#[derive(Default)]
struct CompletionState {
    waiters: HashMap<String, oneshot::Sender<TaskCompletion>>,
    pending: HashMap<String, PendingCompletion>,
}

impl SubAgentWorkflowDriver {
    /// The admission half of [`WorkflowDriver::spawn_task`]; every `Err` it
    /// returns is recorded as a dispatch failure by the trait wrapper.
    async fn spawn_task_admitted(
        &self,
        mut request: TaskRequest,
        queue_ticket: &mut Option<u64>,
    ) -> Result<SpawnedTask, DriverError> {
        self.ensure_admission_open()?;
        if self.read_only_envelope {
            if request.worktree
                || !request.write_roots.is_empty()
                || !request.exact_files.is_empty()
                || request
                    .write_authority
                    .as_deref()
                    .is_some_and(|w| !w.eq_ignore_ascii_case("read_only"))
                || request.subagent_type.as_deref().is_some_and(|t| {
                    !matches!(
                        t.to_ascii_lowercase().as_str(),
                        "explore"
                            | "plan"
                            | "review"
                            | "reviewer"
                            | "research"
                            | "search"
                            | "read_only"
                    )
                })
            {
                return Err(DriverError::Rejected(
                    "read_only workflow cannot spawn a task with worktree, write authority, or a write-capable role".into(),
                ));
            }
            request.write_authority = Some("read_only".to_string());
            if self.fleet.exact().is_none() && request.subagent_type.is_none() {
                request.subagent_type = Some("explore".to_string());
            }
            for tool in [
                "write",
                "edit",
                "patch",
                "fim_edit",
                "bash",
                "shell",
                "web_search",
                "web_fetch",
                "fetch_url",
            ] {
                if !request
                    .disallowed_tools
                    .iter()
                    .any(|existing| existing == tool)
                {
                    request.disallowed_tools.push(tool.to_string());
                }
            }
        }
        // Exact fleets resolve from the frozen snapshot; legacy role maps keep
        // their previous path unchanged.
        //
        // The exact path is deliberately split in two. **Binding** resolves the
        // member, its frozen route, and its clamped authority, and contacts
        // nobody. **Routing** — the half that may call the fleet's reasoning
        // router, spend the operator's tokens, and disclose a bounded summary
        // to another provider — happens only after this task has passed its
        // gates and holds a concurrency slot. A task that is rejected or
        // capacity-blocked therefore costs nothing and reveals nothing.
        let exact_binding = if let Some(operation) = self.fleet.exact() {
            // The depth budget is the other failure the spawn boundary can be
            // predicted to raise, and it does not depend on the member. Check
            // it here so an over-deep task is refused for free rather than
            // after a routing request has already been paid for.
            if self.runtime.would_exceed_depth() {
                return Err(DriverError::Rejected(format!(
                    "fleet `{}`: sub-agent depth limit reached (depth {}, max {}); this task \
                     cannot spawn a child, so it is refused before the reasoning router is asked \
                     anything.",
                    operation.snapshot().fleet().qualified(),
                    self.runtime.spawn_depth,
                    self.runtime.max_spawn_depth,
                )));
            }
            Some(bind_exact_fleet_task_request(
                operation,
                crate::tools::subagent::session_permission_ceiling(&self.runtime),
                &mut request,
            )?)
        } else {
            apply_named_fleet_to_task_request(self.fleet.legacy_roles(), &mut request).map_err(
                |err| {
                    if let Some(fleet) = self.fleet_name.as_deref() {
                        DriverError::Rejected(format!(
                            "Fleet `{fleet}` role resolution failed: {err}"
                        ))
                    } else {
                        err
                    }
                },
            )?;
            None
        };
        // Take a concurrent slot (`max_concurrent` live children per run). A task that
        // has to wait is announced first, so a surface can show it queued
        // instead of leaving it invisible until a slot frees.
        let permit = match self.concurrent_gate.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(tokio::sync::TryAcquireError::Closed) => {
                return Err(DriverError::Rejected(
                    "workflow concurrent admission closed".into(),
                ));
            }
            Err(tokio::sync::TryAcquireError::NoPermits) => {
                let ticket = self.queue_tickets.fetch_add(1, Ordering::SeqCst);
                *queue_ticket = Some(ticket);
                self.record_run_event(WorkflowUiEvent::new(
                    &self.owner_session_id,
                    WorkflowUiEventKind::TaskQueued {
                        ticket,
                        label: request
                            .label
                            .as_deref()
                            .map(str::trim)
                            .filter(|label| !label.is_empty())
                            .map(str::to_string),
                        phase: request
                            .phase
                            .as_deref()
                            .map(str::trim)
                            .filter(|phase| !phase.is_empty())
                            .map(str::to_string)
                            .or_else(|| {
                                self.current_phase
                                    .lock()
                                    .ok()
                                    .and_then(|phase| phase.clone())
                            }),
                    },
                ));
                self.concurrent_gate
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| {
                        DriverError::Rejected("workflow concurrent admission closed".into())
                    })?
            }
        };
        self.ensure_admission_open()?;
        // A plain compare-exchange loop: `fetch_update` is deprecated from
        // Rust 1.99 and its `try_update` replacement is newer than the MSRV.
        let mut count = self.child_counter.load(Ordering::SeqCst);
        let workflow_child_index = loop {
            if self.max_children > 0 && count >= self.max_children {
                return Err(DriverError::Rejected(format!(
                    "workflow.max_children limit ({}) reached; reduce remaining work or start a new reviewed plan",
                    self.max_children
                )));
            }
            match self.child_counter.compare_exchange_weak(
                count,
                count + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(reserved) => break reserved,
                Err(current) => count = current,
            }
        };
        let fleet_receipt = match (self.fleet.exact(), exact_binding.as_ref()) {
            (Some(operation), Some(binding)) => {
                match route_admitted_exact_task(operation, binding, &mut request).await {
                    Ok(receipt) => Some(receipt),
                    Err(err) => {
                        drop(permit);
                        return Err(err);
                    }
                }
            }
            _ => None,
        };
        if let Err(err) = self.ensure_admission_open() {
            if let Some(receipt) = &fleet_receipt {
                self.record_orphaned_fleet_receipt(receipt, &err.to_string());
            }
            return Err(err);
        }

        let runtime = self
            .runtime
            .clone()
            .with_parent_completion_tx(self.completion_tx.clone());
        let request_record = request.clone();
        let workflow_phase_id = request
            .phase
            .as_ref()
            .map(|phase| phase.trim())
            .filter(|phase| !phase.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.current_phase
                    .lock()
                    .ok()
                    .and_then(|phase| phase.clone())
            });
        let workflow_task_label = request
            .label
            .as_ref()
            .map(|label| label.trim())
            .filter(|label| !label.is_empty())
            .map(str::to_string);
        let identity = WorkflowTaskSpawnIdentity {
            workflow_run_id: self.run_id.clone(),
            workflow_phase_id,
            workflow_task_label,
            workflow_child_index,
            exact_fleet_binding: exact_binding.clone(),
            // The Fleet decision travels to the spawn boundary as a value that
            // boundary re-checks, rather than as trust in the caller.
            fleet_authority_fingerprint: fleet_receipt
                .as_ref()
                .and_then(|receipt| receipt.authority_fingerprint.clone()),
        };
        let result =
            match spawn_workflow_task(request, self.manager.clone(), runtime, identity).await {
                Ok(result) => result,
                Err(err) => {
                    drop(permit);
                    // The Router decision was already made and already paid
                    // for. Dropping the receipt with the failed spawn would
                    // erase the only record that a routing request was spent —
                    // and, when a bounded summary crossed to another provider,
                    // the only disclosure that it did. It survives the failure.
                    if let Some(receipt) = fleet_receipt {
                        self.record_orphaned_fleet_receipt(&receipt, &err.to_string());
                    }
                    return Err(DriverError::Rejected(err.to_string()));
                }
            };
        let task_id = result.result.agent_id.clone();
        if let Err(err) = self.ensure_admission_open() {
            let manager = self.manager.clone();
            let session = self.owner_session_id.clone();
            let target = task_id.clone();
            let cancelled = codewhale_runtime::runtime_control::owner_work(move || {
                manager
                    .blocking_write()
                    .cancel_agent_for_session(&session, &target)
                    .map(|_| ())
            })
            .await;
            let err = match cancelled {
                Ok(()) => err,
                Err(error) => DriverError::Rejected(format!(
                    "{err}; cancellation of child {task_id} is uncertain: {error}"
                )),
            };
            if let Some(receipt) = &fleet_receipt {
                self.record_orphaned_fleet_receipt(receipt, &err.to_string());
            }
            return Err(err);
        }
        if let Ok(mut permits) = self.spawn_permits.lock() {
            permits.insert(task_id.clone(), permit);
        }
        self.record_child(&task_id);
        self.record_task_started(
            &task_id,
            &request_record,
            &result.metadata,
            &result.result,
            fleet_receipt,
            // Started: a later refusal no longer ends this wait.
            queue_ticket.take(),
        );
        self.record_task_request(&task_id, &request_record);
        let (tx, rx) = oneshot::channel();
        self.add_waiter_or_complete(task_id.clone(), tx);
        Ok(SpawnedTask {
            task_id,
            completion: rx,
        })
    }
}

#[async_trait]
impl WorkflowDriver for SubAgentWorkflowDriver {
    async fn spawn_task(&self, mut request: TaskRequest) -> Result<SpawnedTask, DriverError> {
        if request.max_depth.take().is_some() {
            self.progress(ProgressEvent::Log {
                message: "Ignored model task maxDepth; trusted Fleet, role and parent delegation constraints apply.".to_string(),
            });
        }
        let label = request
            .label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_string);
        let phase = request
            .phase
            .as_deref()
            .map(str::trim)
            .filter(|phase| !phase.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.current_phase
                    .lock()
                    .ok()
                    .and_then(|phase| phase.clone())
            });
        let mut queue_ticket = None;
        let result = self.spawn_task_admitted(request, &mut queue_ticket).await;
        if let Err(err) = &result {
            self.record_dispatch_failure(label, phase, err.to_string(), queue_ticket);
        }
        result
    }

    async fn verify_candidate(&self, request: Value) -> Result<Value, DriverError> {
        let evaluator = self
            .evaluator
            .lock()
            .map_err(|_| DriverError::Unavailable("evaluator lock poisoned".to_string()))?
            .clone()
            .ok_or_else(|| {
                DriverError::Rejected("evaluator was not frozen before Workflow start".to_string())
            })?;
        let action = request
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| DriverError::Rejected("evaluator action is required".to_string()))?;
        if action == "summary" {
            return evaluator
                .lock()
                .map_err(|_| DriverError::Unavailable("evaluator lock poisoned".to_string()))
                .map(|evaluator| evaluator.summary());
        }
        if action != "evaluate" && action != "replay" {
            return Err(DriverError::Rejected(
                "unsupported evaluator action".to_string(),
            ));
        }
        let id = request
            .get("candidate_id")
            .and_then(Value::as_str)
            .ok_or_else(|| DriverError::Rejected("candidate_id is required".to_string()))?
            .to_owned();
        let record = if action == "evaluate" {
            let records = self
                .task_records
                .lock()
                .map_err(|_| DriverError::Unavailable("task ledger lock poisoned".to_string()))?;
            let matches = records
                .values()
                .filter(|record| record.label.as_deref() == Some(id.as_str()))
                .collect::<Vec<_>>();
            if matches.len() != 1 || matches[0].status != IrWorkflowRunStatus::Succeeded {
                return Err(DriverError::Rejected(
                    "candidate task did not complete uniquely".to_string(),
                ));
            }
            Some(matches[0].clone())
        } else {
            None
        };
        let manager = self.manager.clone();
        let cancel = self.runtime.cancel_token.clone();
        tokio::task::spawn_blocking(move || {
            let mut evaluator = evaluator
                .lock()
                .map_err(|_| "evaluator lock poisoned".to_string())?;
            if let Some(record) = record {
                let result = manager
                    .blocking_read()
                    .get_result(&record.agent_id)
                    .map_err(|error| error.to_string())?;
                let workspace = result
                    .workspace
                    .as_ref()
                    .ok_or("completed worker has no worktree receipt")?;
                evaluator.evaluate(
                    &id,
                    workspace,
                    matches!(result.status, SubAgentStatus::Completed),
                    &cancel,
                )
            } else {
                evaluator.replay(&id, &cancel)
            }
        })
        .await
        .map_err(|error| DriverError::Unavailable(error.to_string()))?
        .map_err(DriverError::Rejected)
    }

    fn cancel_all(&self) {
        self.force_cancel_all();
    }

    fn cancel_task(&self, task_id: &str) {
        let running = self
            .completion_state
            .lock()
            .is_ok_and(|state| state.waiters.contains_key(task_id));
        if !running {
            return;
        }
        cancel_child_agents(
            self.manager.clone(),
            self.owner_session_id.clone(),
            vec![task_id.to_string()],
            self.owner_runtime.clone(),
            self.runtime.event_tx.clone(),
        );
        self.deliver_completion(task_id.to_string(), TaskCompletion::Cancelled, None);
    }

    fn workspace_root(&self) -> Option<PathBuf> {
        Some(self.runtime.context.workspace.clone())
    }

    fn progress(&self, event: ProgressEvent) {
        let mut schema_error = None;
        let mut schema_repair = None;
        let (message, ui_event) = match event {
            // Pre-spawn rejections share the dispatch-failure ledger so the
            // completion classifier sees every requested slot, whether the VM
            // or the driver refused it.
            ProgressEvent::TaskRejected {
                label,
                phase,
                message,
            } => {
                self.record_dispatch_failure(label, phase, message, None);
                return;
            }
            // R9: a dead fan-out is a status signal, not a narrated line —
            // the prelude already logged the operator breadcrumb. Counted on
            // the driver so the terminal slot ledger can refuse to record a
            // run where nothing survived as a plain success.
            ProgressEvent::FanoutAllSlotsFailed { .. } => {
                self.record_dead_fanout();
                return;
            }
            ProgressEvent::FanoutSlotDropped {
                construct,
                kind,
                slot,
            } => {
                self.record_dropped_slot();
                // The per-slot log line already narrates the drop; this is
                // its typed twin for surfaces that show slots.
                self.record_run_event(WorkflowUiEvent::new(
                    &self.owner_session_id,
                    WorkflowUiEventKind::SlotDropped {
                        construct,
                        index: slot,
                        kind,
                    },
                ));
                return;
            }
            ProgressEvent::Log { message } => (
                format!("log: {message}"),
                WorkflowUiEvent::new(&self.owner_session_id, WorkflowUiEventKind::Log { message }),
            ),
            ProgressEvent::Phase { title } => {
                if let Ok(mut current) = self.current_phase.lock() {
                    *current = Some(title.clone());
                }
                (
                    format!("phase: {title}"),
                    WorkflowUiEvent::new(
                        &self.owner_session_id,
                        WorkflowUiEventKind::PhaseStarted { title },
                    ),
                )
            }
            ProgressEvent::TaskSchemaValidationFailed {
                task_id,
                kind,
                attempt,
                message,
                raw,
                raw_truncated,
            } => {
                self.record_schema_validation_failure(&task_id, message.clone());
                let (raw_preview, artifact) = self.schema_raw_receipt(&task_id, attempt, &raw);
                schema_error = Some(WorkflowSchemaError {
                    task_id: task_id.clone(),
                    message: message.clone(),
                    kind,
                    attempt,
                    raw_preview,
                    raw_truncated,
                    artifact,
                });
                (
                    format!(
                        "schema validation failed for {task_id} (attempt {attempt}): {message}"
                    ),
                    WorkflowUiEvent::new(
                        &self.owner_session_id,
                        WorkflowUiEventKind::TaskSchemaValidationFailed { task_id, message },
                    ),
                )
            }
            // #5583: a failed decode with a repair still to come. Receipted
            // on the schema-repair ledger (visible even when the repair
            // succeeds); the live surfaces see it as a progress line so
            // operators know a bounded re-ask is happening.
            ProgressEvent::TaskSchemaRepairAttempted {
                task_id,
                kind,
                attempt,
                message,
                raw,
                raw_truncated,
            } => {
                let (raw_preview, artifact) = self.schema_raw_receipt(&task_id, attempt, &raw);
                schema_repair = Some(WorkflowSchemaRepairAttempt {
                    task_id: task_id.clone(),
                    kind,
                    attempt,
                    message: message.clone(),
                    raw_preview,
                    raw_truncated,
                    artifact,
                });
                let note = format!(
                    "schema decode failed for {task_id} (attempt {attempt}): {message}; \
                     dispatching a bounded repair"
                );
                (
                    format!("log: {note}"),
                    WorkflowUiEvent::new(
                        &self.owner_session_id,
                        WorkflowUiEventKind::Log { message: note },
                    ),
                )
            }
        };
        if let Ok(mut runs) = self.state.runs.lock()
            && let Some(record) = runs.get_mut(&self.run_id)
        {
            if record.status != WorkflowRunStatus::Running {
                return;
            }
            record.push_progress(message.clone());
            record.push_event(ui_event.clone());
            if let Some(schema_error) = schema_error {
                record.schema_errors.push(schema_error);
            }
            if let Some(schema_repair) = schema_repair {
                record.schema_repair_count = record.schema_repair_count.saturating_add(1);
                record.schema_repairs.push(schema_repair);
            }
        }
        self.state.record_progress(&self.run_id, &message);
        self.state.record_event(&self.run_id, &ui_event);
        // #4122: phase/schema/log progress streams into the live panel path.
        self.emit_ui_event(&ui_event);
    }
}

fn task_completion_status(completion: &TaskCompletion) -> (IrWorkflowRunStatus, Option<String>) {
    match completion {
        TaskCompletion::Completed { text } => (IrWorkflowRunStatus::Succeeded, Some(text.clone())),
        TaskCompletion::Failed { message } => (IrWorkflowRunStatus::Failed, Some(message.clone())),
        TaskCompletion::Cancelled => (IrWorkflowRunStatus::Cancelled, None),
        TaskCompletion::BudgetExhausted { message } => {
            (IrWorkflowRunStatus::BudgetExceeded, Some(message.clone()))
        }
    }
}

/// Sum per-task telemetry into run-wide totals for `run_completed` (#2974).
/// Returns `None` when no task contributed telemetry (e.g. a plan that ran
/// zero children) so the event stays byte-identical to its pre-#2974 shape.
fn run_usage_totals(records: &[RuntimeTaskRecord]) -> Option<WorkflowRunUsage> {
    let mut usages = records.iter().filter_map(|record| record.usage.as_ref());
    let mut totals = WorkflowRunUsage::from_task(usages.next()?);
    for usage in usages {
        totals.add_task(usage);
    }
    Some(totals)
}

fn spawn_completion_pump(
    driver: Arc<SubAgentWorkflowDriver>,
    mut rx: mpsc::Receiver<SubAgentCompletion>,
) {
    spawn_supervised(
        "workflow-completion-pump",
        std::panic::Location::caller(),
        async move {
            loop {
                let completion = tokio::select! {
                    biased;
                    _ = driver.runtime.cancel_token.cancelled() => break,
                    completion = rx.recv() => completion,
                };
                let Some(completion) = completion else {
                    break;
                };
                let agent_id = completion.agent_id.clone();
                let (task_completion, usage) =
                    completion_from_manager(driver.manager.clone(), &agent_id, completion.payload)
                        .await;
                // A worker that ran somewhere other than its requested route
                // says so in the run itself, not only on its receipt.
                if let Some(note) = rerouted_task_note(&driver.manager, &agent_id).await {
                    driver.record_run_event(WorkflowUiEvent::new(
                        &driver.owner_session_id,
                        WorkflowUiEventKind::Log {
                            message: format!("Route fallback ({agent_id}): {note}"),
                        },
                    ));
                }
                driver.deliver_completion(agent_id, task_completion, usage);
            }
        },
    );
}

/// The fallback note of a child that ran on a replacement or parent route
/// instead of the one it requested, if it did.
async fn rerouted_task_note(manager: &SharedSubAgentManager, agent_id: &str) -> Option<String> {
    let route = manager
        .read()
        .await
        .get_result(agent_id)
        .ok()?
        .child_route?;
    matches!(
        route.route_source.as_str(),
        "session.fallback" | "role.replacement"
    )
    .then_some(route.fallback_note)
    .flatten()
}

/// Resolve a child's terminal completion from the manager, reading it exactly
/// once.
///
/// Every production path that publishes a child's completion does so inside
/// `SubAgentManager::finish_terminal_result`, which calls
/// `SubAgentTerminalDeliveryContext::deliver` (`subagent/mod.rs:2241`; the
/// `try_send` that wakes this pump is at `:2254`) and then commits the terminal
/// status through `update_from_result_with_persist` — both within the same
/// `&mut self` call, so its caller holds the write guard on this same
/// `Arc<RwLock<_>>` across the pair. See the six call sites at
/// `subagent/mod.rs:4761`, `:5883`, `:6592`, `:8025`, `:11453` (the panic path,
/// guarded at `:11442`) and `:11734` (guarded at `:11705`). A reader therefore
/// cannot acquire the lock between the wake and the commit, so the first read
/// after a completion arrives already observes the terminal status. Polling for
/// it bought nothing and cost the serial pump up to a second of head-of-line
/// blocking per child (#6211).
///
/// Known limitation: this does not cover ids the manager never records —
/// notably the workflow `run_id` that `finish_workflow_controller` sends for a
/// detached nested workflow. Those fail closed here rather than being waited
/// on.
fn is_failed_delivery_verification_status(status: &str) -> bool {
    matches!(
        status,
        "deliverable_missing" | "claim_mismatch" | "verification_incomplete"
    )
}

async fn completion_from_manager(
    manager: SharedSubAgentManager,
    agent_id: &str,
    fallback_payload: String,
) -> (TaskCompletion, Option<WorkflowTaskUsage>) {
    let snapshot_and_usage = {
        let manager = manager.read().await;
        let snapshot = manager.get_result(agent_id).ok();
        let usage = snapshot
            .as_ref()
            .filter(|snapshot| snapshot.status != SubAgentStatus::Running)
            .map(|snapshot| task_usage_from_manager(&manager, agent_id, snapshot));
        let verification = manager
            .get_worker_record(agent_id)
            .map(|record| record.verification);
        (snapshot, usage, verification)
    };
    if let (Some(snapshot), usage, verification) = snapshot_and_usage
        && snapshot.status != SubAgentStatus::Running
    {
        let completion = match snapshot.status {
            SubAgentStatus::Completed
                if verification.as_ref().is_some_and(|receipt| {
                    is_failed_delivery_verification_status(&receipt.status)
                }) =>
            {
                TaskCompletion::Failed {
                    message: format!(
                        "Sub-agent delivery verification failed: {}",
                        truncate_chars(
                            &verification.expect("matched failed receipt").summary,
                            1_000
                        )
                    ),
                }
            }
            SubAgentStatus::Completed => TaskCompletion::Completed {
                text: snapshot.result.clone().unwrap_or(fallback_payload),
            },
            SubAgentStatus::Failed(ref message) => TaskCompletion::Failed {
                message: message.clone(),
            },
            SubAgentStatus::Interrupted(ref message) => TaskCompletion::Failed {
                message: message.clone(),
            },
            SubAgentStatus::Cancelled => TaskCompletion::Cancelled,
            // The checkpoint reason names the limit that stopped the agent
            // (steps or wall time); the tally and panel read it from here.
            SubAgentStatus::BudgetExhausted => TaskCompletion::BudgetExhausted {
                message: snapshot
                    .checkpoint
                    .as_ref()
                    .map(|checkpoint| checkpoint.reason.trim())
                    .filter(|reason| !reason.is_empty())
                    .unwrap_or("agent stopped at a step or time limit")
                    .to_string(),
            },
            SubAgentStatus::Running => unreachable!("guarded above"),
        };
        return (completion, usage);
    }
    (
        TaskCompletion::Failed {
            message: format!(
                "sub-agent '{agent_id}' had no terminal manager record when its completion was delivered"
            ),
        },
        None,
    )
}

/// Capture per-worker telemetry at terminal delivery (#2974): provider-reported
/// tokens from the worker ledger, the model/tool step count and duration from
/// the agent snapshot, and a durable artifact reference for the full output.
fn task_usage_from_manager(
    manager: &SubAgentManager,
    agent_id: &str,
    snapshot: &SubAgentResult,
) -> WorkflowTaskUsage {
    let record = manager.get_worker_record(agent_id);
    let usage = record.as_ref().map(|record| &record.usage);
    let result_ref = record.as_ref().and_then(|record| {
        record
            .artifacts
            .iter()
            .find(|artifact| artifact.kind == "transcript")
            .or_else(|| record.artifacts.last())
            .map(|artifact| artifact.target.clone())
    });
    let input_tokens = usage.and_then(|usage| usage.input_tokens);
    let output_tokens = usage.and_then(|usage| usage.output_tokens);
    let total_tokens = usage.and_then(|usage| usage.total_tokens);
    // #4039: the worker ledger leaves these fields `None` until it receives a
    // typed provider usage envelope. Presence, not magnitude, is the receipt:
    // a provider-reported zero is still a real observation and must survive.
    let reported = provider_usage_was_reported(input_tokens, output_tokens, total_tokens);
    WorkflowTaskUsage {
        input_tokens: reported.then_some(input_tokens).flatten(),
        output_tokens: reported.then_some(output_tokens).flatten(),
        total_tokens: reported.then_some(total_tokens).flatten(),
        cost_microusd: usage.and_then(|usage| usage.cost_microusd),
        tool_calls: Some(snapshot.steps_taken),
        duration_ms: Some(snapshot.duration_ms),
        result_ref,
        token_source: reported.then_some(WorkflowTokenSource::ProviderReported),
    }
}

fn provider_usage_was_reported(
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
) -> bool {
    [input_tokens, output_tokens, total_tokens]
        .iter()
        .any(Option::is_some)
}

fn cancel_child_agents(
    manager: SharedSubAgentManager,
    session: String,
    ids: Vec<String>,
    owner_runtime: Option<tokio::runtime::Handle>,
    event_tx: Option<mpsc::Sender<Event>>,
) {
    if ids.is_empty() {
        return;
    }
    if let Some(owner_runtime) =
        owner_runtime.or_else(|| tokio::runtime::Handle::try_current().ok())
    {
        let _runtime = owner_runtime.enter();
        spawn_supervised(
            "workflow-cancel-children",
            std::panic::Location::caller(),
            async move {
                let cancelled = codewhale_runtime::runtime_control::owner_work(move || {
                    let mut manager = manager.blocking_write();
                    let mut failure = None;
                    for id in ids {
                        if let Err(error) = manager.cancel_agent_for_session(&session, &id) {
                            failure.get_or_insert(error);
                        }
                    }
                    failure.map_or(Ok(()), Err)
                })
                .await;
                if let Err(error) = cancelled {
                    let message = format!("Workflow child cancellation is uncertain: {error}");
                    tracing::error!(%message);
                    if let Some(event_tx) = event_tx {
                        let _ = event_tx
                            .send(Event::error(
                                codewhale_error_taxonomy::ErrorEnvelope::transient(message),
                            ))
                            .await;
                    }
                }
            },
        );
    } else {
        let message = "Workflow child cancellation is uncertain: no runtime is available";
        tracing::error!(%message);
        if let Some(event_tx) = event_tx {
            let _ = event_tx.try_send(Event::error(
                codewhale_error_taxonomy::ErrorEnvelope::transient(message),
            ));
        }
    }
}

fn lock_mutex<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, ToolError> {
    mutex
        .lock()
        .map_err(|_| ToolError::execution_failed("workflow state lock poisoned"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

mod journal;

use journal::{WorkflowWorkspaceState, peek_shared_workflow_state, shared_workflow_state};

/// Bounded, read-only projection of one workflow run for the human-only
/// `/structcopy` command (#2033).
///
/// Built on the existing [`WorkflowRunSummary`] projection so retention and
/// truncation accounting (`events_total` / `events_dropped`) stay in exactly
/// one place. Two extra constraints beyond the model-facing summary:
/// `source_path` collapses to a bare file-name label so no filesystem path
/// leaves the process, and raw event/hook payloads never enter the
/// projection. Returns `None` when `run_id` is unknown to this session;
/// never creates workspace state or touches the journal.
pub fn structcopy_run_projection(
    workspace: &Path,
    run_id: &str,
    owner_session_id: Option<&str>,
) -> Option<Value> {
    let owner_session_id = owner_session_id?;
    let state = peek_shared_workflow_state(workspace)?;
    let runs = state
        .runs
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let record = runs
        .get(run_id)
        .filter(|record| record.owner_session_id.as_deref() == Some(owner_session_id))?;
    let mut value = serde_json::to_value(record.summary()).ok()?;
    if let Some(object) = value.as_object_mut() {
        let source_file = record
            .source_path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(|name| Value::String(name.to_string()))
            .unwrap_or(Value::Null);
        object.remove("source_path");
        object.insert("source_file".to_string(), source_file);
        object.insert("leaf_count".to_string(), Value::Null);
        object.insert("branch_count".to_string(), Value::Null);
        object.insert("control_count".to_string(), Value::Null);
    }
    Some(value)
}

pub use codewhale_command_contract::workflow::HostWorkflowRunLine;

fn host_workflow_stage(record: &WorkflowRunRecord) -> &'static str {
    match record.status {
        WorkflowRunStatus::Completed => return "completed",
        WorkflowRunStatus::Degraded => return "degraded",
        WorkflowRunStatus::Failed => return "failed",
        WorkflowRunStatus::Cancelled => return "cancelled",
        WorkflowRunStatus::Running => {}
    }

    // The owner journal remains the sole lifecycle source. These finer
    // nonterminal stages come only from its typed event stream: before the VM
    // reports real activity the accepted run is queued; while one or more
    // children remain open the VM is waiting on those agents; otherwise it is
    // actively running host/script work. A truncated tail may forget a child's
    // start event, in which case we safely show the coarser `running` state.
    let mut open_children = HashSet::new();
    let mut work_started = !record.progress.is_empty();
    for event in &record.events {
        match &event.kind {
            WorkflowUiEventKind::TaskStarted(started) => {
                work_started = true;
                open_children.insert(started.task_id.clone());
            }
            WorkflowUiEventKind::TaskCompleted { task_id, .. } => {
                work_started = true;
                open_children.remove(task_id);
            }
            WorkflowUiEventKind::RunStarted { .. }
            | WorkflowUiEventKind::RunCompleted { .. }
            | WorkflowUiEventKind::RunCancelled { .. } => {}
            _ => work_started = true,
        }
    }
    if !open_children.is_empty() {
        "waiting"
    } else if work_started {
        "running"
    } else {
        "queued"
    }
}

fn host_run_line(record: &WorkflowRunRecord) -> HostWorkflowRunLine {
    let summary = record.summary();
    let label = summary
        .workflow_goal
        .clone()
        .or_else(|| summary.workflow_id.clone())
        .or_else(|| {
            summary
                .source_path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "workflow".to_string());
    HostWorkflowRunLine {
        run_id: summary.run_id,
        status: host_workflow_stage(record),
        active: summary.status == WorkflowRunStatus::Running,
        label,
        started_at_ms: summary.started_at_ms,
        completed_at_ms: summary.completed_at_ms,
        child_count: summary.child_count,
        last_progress: summary.last_progress,
        error: summary.error,
    }
}

/// Live workspace state if this process already has it, otherwise the
/// existing run journal. Never creates `.codewhale/` or the ledger.
fn host_workflow_state(workspace: &Path) -> Option<Arc<WorkflowWorkspaceState>> {
    if let Some(state) = peek_shared_workflow_state(workspace) {
        return Some(state);
    }
    // No live state yet: hydrate only if a journal already exists so
    // status/cancel can see runs from a previous process without creating
    // files in a workspace that never ran a workflow.
    workflow_journal_exists(workspace)
        .then(|| WorkflowWorkspaceState::open_preserving_running(workspace))
}

/// Cancel hydrates an on-disk journal without the restart-orphan Failed
/// rewrite so a running line with no live controller can still be cancelled.
fn host_workflow_state_for_cancel(workspace: &Path) -> Option<Arc<WorkflowWorkspaceState>> {
    if let Some(state) = peek_shared_workflow_state(workspace) {
        return Some(state);
    }
    workflow_journal_exists(workspace)
        .then(|| WorkflowWorkspaceState::open_preserving_running(workspace))
}

fn workflow_journal_exists(workspace: &Path) -> bool {
    workspace
        .join(journal::CODEWHALE_DIR)
        .join(journal::WORKFLOW_RUNS_FILE)
        .is_file()
}

/// Every workflow run this workspace knows about (live and journaled),
/// oldest first. Read-only: never creates the journal or workspace state.
/// The `/workflow status` command reads this directly so status never costs
/// a model turn.
pub fn host_workflow_runs(
    workspace: &Path,
    owner_session_id: Option<&str>,
) -> Vec<HostWorkflowRunLine> {
    let Some(owner_session_id) = owner_session_id else {
        return Vec::new();
    };
    let Some(state) = host_workflow_state(workspace) else {
        return Vec::new();
    };
    let runs = state
        .runs
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut lines: Vec<HostWorkflowRunLine> = runs
        .values()
        .filter(|record| record.owner_session_id.as_deref() == Some(owner_session_id))
        .map(host_run_line)
        .collect();
    lines.sort_by_key(|line| line.started_at_ms);
    lines
}

/// One child-agent row of a workflow run as the host reads it: the typed
/// spawn label, the resolved role/model, the phase it was admitted under,
/// and a terminal state derived from the task-completed event (`running`
/// until one exists). Same bounded projection rules as
/// [`HostWorkflowRunLine`]: no raw event payloads, no filesystem paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostWorkflowChildRow {
    pub task_id: String,
    pub label: Option<String>,
    pub role: Option<String>,
    pub model: Option<String>,
    pub phase: Option<String>,
    pub state: &'static str,
}

/// Expanded host projection for the `/workflows` run manager: the run line
/// plus the phase order, the child-agent roster, and the retained progress
/// tail, all derived from the same run record the journal persists. Derived
/// from the bounded event tail, so a long run shows the newest phases and
/// children, not the whole history. Read-only: never creates the journal or
/// workspace state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostWorkflowRunDetail {
    pub line: HostWorkflowRunLine,
    pub phases: Vec<String>,
    pub children: Vec<HostWorkflowChildRow>,
    pub progress_tail: Vec<String>,
    pub has_result: bool,
}

fn host_task_state(status: IrWorkflowRunStatus) -> &'static str {
    match status {
        IrWorkflowRunStatus::Pending => "pending",
        IrWorkflowRunStatus::Running => "running",
        IrWorkflowRunStatus::Succeeded => "succeeded",
        IrWorkflowRunStatus::Failed => "failed",
        IrWorkflowRunStatus::Cancelled => "cancelled",
        IrWorkflowRunStatus::BudgetExceeded => "budget_exceeded",
    }
}

fn host_run_detail(record: &WorkflowRunRecord) -> HostWorkflowRunDetail {
    let line = host_run_line(record);
    let mut phases: Vec<String> = Vec::new();
    let mut children: Vec<HostWorkflowChildRow> = Vec::new();
    for event in &record.events {
        match &event.kind {
            WorkflowUiEventKind::PhaseStarted { title } => {
                if phases.last().map(String::as_str) != Some(title.as_str()) {
                    phases.push(title.clone());
                }
            }
            WorkflowUiEventKind::TaskStarted(started) => children.push(HostWorkflowChildRow {
                task_id: started.task_id.clone(),
                label: started
                    .workflow_task_label
                    .clone()
                    .or_else(|| started.label.clone()),
                role: started
                    .resolved_role
                    .clone()
                    .or_else(|| started.role.clone()),
                model: if started.resolved_model.is_empty() {
                    None
                } else {
                    Some(started.resolved_model.clone())
                },
                phase: started.workflow_phase_id.clone(),
                state: "running",
            }),
            WorkflowUiEventKind::TaskCompleted {
                task_id, status, ..
            } => {
                if let Some(row) = children.iter_mut().find(|row| row.task_id == *task_id) {
                    row.state = host_task_state(*status);
                }
            }
            _ => {}
        }
    }
    HostWorkflowRunDetail {
        line,
        phases,
        children,
        progress_tail: record
            .progress
            .iter()
            .rev()
            .take(HOST_RUN_PROGRESS_TAIL)
            .rev()
            .cloned()
            .collect(),
        has_result: record.result.is_some(),
    }
}

/// Every workflow run this workspace knows about (live and journaled) with
/// the detail the `/workflows` manager renders, oldest first. Read-only:
/// never creates the journal or workspace state.
pub fn host_workflow_run_details(
    workspace: &Path,
    owner_session_id: Option<&str>,
) -> Vec<HostWorkflowRunDetail> {
    let Some(owner_session_id) = owner_session_id else {
        return Vec::new();
    };
    let Some(state) = host_workflow_state(workspace) else {
        return Vec::new();
    };
    let runs = state
        .runs
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut details: Vec<HostWorkflowRunDetail> = runs
        .values()
        .filter(|record| record.owner_session_id.as_deref() == Some(owner_session_id))
        .map(host_run_detail)
        .collect();
    details.sort_by_key(|detail| detail.line.started_at_ms);
    details
}

/// Cancel a running workflow directly from the host (the `/workflow cancel`
/// command and the panel's cancel control), without a model turn. Returns
/// the run's projection after cancellation, or a plain reason when the run
/// is unknown. A run that already finished is reported as it is. After a
/// restart, a journaled running line with no live controller is cancelled
/// in the journal rather than rejected as unknown or controller-missing.
pub fn host_cancel_workflow(
    workspace: &Path,
    run_id: &str,
    owner_session_id: Option<&str>,
) -> Result<HostWorkflowRunLine, String> {
    let Some(owner_session_id) = owner_session_id else {
        return Err(format!("Unknown workflow run '{run_id}'."));
    };
    let Some(state) = host_workflow_state_for_cancel(workspace) else {
        return Err(format!("Unknown workflow run '{run_id}'."));
    };
    match cancel_workflow_run(run_id, state.clone(), owner_session_id) {
        Ok(_) => {
            let runs = state
                .runs
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            runs.get(run_id)
                .map(host_run_line)
                .ok_or_else(|| format!("Unknown workflow run '{run_id}'."))
        }
        Err(err) => Err(err.to_string()),
    }
}

/// Seed a minimal run record so `/structcopy` tests can exercise the
/// workflow projection without standing up the Python VM.
#[cfg(any(test, feature = "test-support"))]
pub fn structcopy_test_seed_run(workspace: &Path, run_id: &str, owner_session_id: &str) {
    let state = shared_workflow_state(workspace);
    let record =
        WorkflowRunRecord::new(run_id.to_string(), Some(owner_session_id.to_string()), None);
    state
        .runs
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(run_id.to_string(), record);
}

/// Reconcile workflow bindings after the journal has replayed restart
/// recovery. The journal owns lifecycle truth; the graph only receives its
/// monotonic projection.
pub fn reconcile_persisted_workflow_bindings(
    work: &SharedWorkRuntime,
    session_id: &str,
    workspace: &Path,
) -> Result<usize, String> {
    let state = shared_workflow_state(workspace);
    let records = state
        .runs
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .values()
        .cloned()
        .collect::<Vec<_>>();
    let candidates = work
        .reconcilable_durable_bindings(Some(session_id))
        .into_iter()
        .filter(|external| external.starts_with("workflow:"))
        .collect::<std::collections::HashSet<_>>();
    let mut seen = std::collections::HashSet::new();
    let mut changed = 0usize;
    for record in records {
        if record.owner_session_id.as_deref() != Some(session_id) {
            continue;
        }
        let external = format!("workflow:{}", record.run_id);
        if !candidates.contains(&external) {
            continue;
        }
        seen.insert(external.clone());
        let lifecycle = WorkflowWorkLifecycle {
            work: work.clone(),
            session_id: session_id.to_string(),
            external,
        };
        changed += usize::from(lifecycle.reconcile_record(&record)?);
    }
    for external in candidates.difference(&seen) {
        changed += usize::from(work.reconcile_observation(
            session_id,
            external,
            OperationObservation::OwnerMissing {
                checked_at: i64::try_from(now_ms()).unwrap_or(i64::MAX),
            },
        )?);
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::CodewhaleClient;
    use crate::tools::subagent::new_shared_subagent_manager;
    use axum::{Json, Router, routing::post};
    use std::sync::atomic::AtomicUsize;

    fn fake_chat_response(stream: bool, id: String, text: &str) -> axum::response::Response {
        use axum::response::IntoResponse;
        let usage = json!({"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2});
        if stream {
            let content = json!({
                "id": id,
                "model": "deepseek-v4-flash",
                "choices": [{"index": 0, "delta": {"role": "assistant", "content": text}, "finish_reason": null}],
            });
            let terminal = json!({
                "id": id,
                "model": "deepseek-v4-flash",
                "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                "usage": usage,
            });
            (
                [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                format!("data: {content}\n\ndata: {terminal}\n\ndata: [DONE]\n\n"),
            )
                .into_response()
        } else {
            Json(json!({
                "id": id,
                "model": "deepseek-v4-flash",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
                "usage": usage,
            }))
            .into_response()
        }
    }

    pub(super) async fn fake_chat_client_capturing(
        response_text: &str,
    ) -> (
        CodewhaleClient,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<Value>>>,
        codewhale_runtime::config::Config,
    ) {
        let calls = Arc::new(AtomicUsize::new(0));
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let response_text = response_text.to_string();
        let app = Router::new().route(
            "/{*path}",
            post({
                let calls = Arc::clone(&calls);
                let bodies = Arc::clone(&bodies);
                move |Json(body): Json<Value>| {
                    let calls = Arc::clone(&calls);
                    let bodies = Arc::clone(&bodies);
                    let response_text = response_text.clone();
                    async move {
                        let stream = body["stream"].as_bool().unwrap_or(false);
                        bodies.lock().expect("capture body").push(body);
                        let attempt = calls.fetch_add(1, Ordering::SeqCst) + 1;
                        fake_chat_response(
                            stream,
                            format!("chatcmpl-workflow-test-{attempt}"),
                            &response_text,
                        )
                    }
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake chat server");
        let addr = listener.local_addr().expect("fake chat server addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let config = codewhale_runtime::config::Config::default().with_legacy_root(
            Some("test-key".to_string()),
            Some(format!("http://{addr}/v1")),
        );
        (
            CodewhaleClient::new(&config).expect("fake chat client"),
            calls,
            bodies,
            config,
        )
    }

    pub(super) fn workflow_test_retry_guard() -> std::sync::MutexGuard<'static, ()> {
        let guard = codewhale_runtime::retry_status::test_guard();
        codewhale_runtime::retry_status::clear();
        codewhale_runtime::retry_status::clear_rate_limit();
        guard
    }

    #[test]
    fn workflow_tool_schema_exposes_python_script_and_source_path_without_plan() {
        let tmp = tempfile::tempdir().unwrap();
        let config = codewhale_runtime::config::Config::default()
            .with_legacy_root(Some("test-key".into()), None);
        let client = CodewhaleClient::new(&config).unwrap();
        let manager = new_shared_subagent_manager(tmp.path().to_path_buf(), 4);
        let runtime = SubAgentRuntime::new(
            client,
            "deepseek-v4-pro".into(),
            ToolContext::new(tmp.path().to_path_buf()),
            true,
            None,
            manager.clone(),
        );
        let tool = WorkflowTool::new(manager, runtime);
        let schema = tool.input_schema();
        let props = schema["properties"].as_object().unwrap();
        assert!(props.contains_key("script"));
        assert!(props.contains_key("source_path"));
        assert!(!props.contains_key("plan"));
    }

    #[test]
    fn workflow_source_rejects_invalid_python_and_outside_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_file = outside.path().join("outside.workflow.py");
        std::fs::write(&outside_file, "return 1\n").unwrap();
        let ctx = ToolContext::new(tmp.path().to_path_buf());

        assert!(workflow_source(&json!({"script": "def broken(:\n"}), &ctx).is_err());
        assert!(
            workflow_source(
                &json!({"source_path": outside_file.display().to_string()}),
                &ctx
            )
            .is_err()
        );
        assert!(
            workflow_source(
                &json!({"script": "return 1", "source_path": "a.workflow.py"}),
                &ctx
            )
            .is_err()
        );

        let inside = tmp.path().join("ok.workflow.py");
        std::fs::write(&inside, "async def main(args):\n    return {'ok': True}\n").unwrap();
        let loaded = workflow_source(&json!({"source_path": "ok.workflow.py"}), &ctx).unwrap();
        assert!(loaded.source.contains("async def main"));
    }

    #[tokio::test]
    async fn workflow_tool_runs_python_script_end_to_end() {
        let _retry = workflow_test_retry_guard();
        let tmp = tempfile::tempdir().unwrap();
        let (client, calls, _, config) = fake_chat_client_capturing("worker-ok").await;
        let manager = new_shared_subagent_manager(tmp.path().to_path_buf(), 4);
        let context = ToolContext::new(tmp.path().to_path_buf()).with_state_namespace("sess-py");
        let runtime = SubAgentRuntime::new(
            client,
            "deepseek-v4-pro".into(),
            context.clone(),
            true,
            None,
            manager.clone(),
        )
        .with_api_config(config);
        let tool = WorkflowTool::new(manager, runtime);

        let out = tool
            .execute(
                json!({
                    "action": "run",
                    "args": {"label": "alpha"},
                    "script": "async def main(args):\n    phase('Check')\n    r = await task(prompt='say hi', label=args['label'], type='explore')\n    return {'reply': r}\n"
                }),
                &context,
            )
            .await
            .expect("python workflow run should succeed");

        let parsed: Value = serde_json::from_str(&out.content).unwrap();
        assert_eq!(parsed["status"], json!("completed"), "{parsed}");
        assert_eq!(parsed["result"], json!({"reply": "worker-ok"}));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
