use serde_json::{Value, json};

use codewhale_engine::fleet::ledger::{FleetLedgerState, FleetTaskLedgerStatus};
use codewhale_engine::fleet::manager::{
    FleetManager, FleetStatusSnapshot, FleetWorkerInspection, FleetWorkerRuntimeProjection,
};
use codewhale_protocol::fleet::{FleetArtifactKind, FleetRun, FleetWorkerStatus};

use super::ApiError;

pub(super) fn fleet_run_summary_json(
    manager: &FleetManager,
    run: &FleetRun,
    ledger_state: &FleetLedgerState,
) -> Result<Value, ApiError> {
    let status = manager
        .run_status(&run.id)
        .map_err(|err| ApiError::internal(format!("Failed to read Fleet run status: {err}")))?;
    let task_statuses = ledger_state
        .tasks
        .values()
        .filter(|task| task.entry.run_id == run.id)
        .map(|task| {
            json!({
                "task_id": task.entry.task_id.clone(),
                "name": run
                    .task_specs
                    .iter()
                    .find(|spec| spec.id == task.entry.task_id)
                    .map(|spec| spec.name.clone()),
                "status": fleet_task_status_label(task.status),
                "leased_to": task.leased_to.clone(),
                "attempts": task.entry.attempts,
            })
        })
        .collect::<Vec<_>>();
    let mut agents = std::collections::BTreeMap::new();
    for worker_id in run
        .worker_specs
        .iter()
        .map(|worker| worker.id.as_str())
        .chain(
            ledger_state
                .tasks
                .values()
                .filter(|task| task.entry.run_id == run.id)
                .filter_map(|task| task.leased_to.as_deref()),
        )
    {
        agents.entry(worker_id).or_insert_with(|| {
            codewhale_engine::fleet::manager::present_worker(ledger_state, worker_id)
        });
    }
    let active_agents = agents.values().filter(|agent| agent.is_active()).count();
    let available_agents = agents
        .values()
        .filter(|agent| agent.lifecycle == "waiting" && agent.status == FleetWorkerStatus::Online)
        .count();
    Ok(json!({
        "id": run.id.0.clone(),
        "name": run.name.clone(),
        "lifecycle_status": ledger_state
            .run_status_overrides
            .get(&run.id.0)
            .unwrap_or(&run.status),
        "status": fleet_status_json(&status),
        "target": run.target,
        "workflow": run.workflow.clone(),
        "roles": run.roles.clone(),
        "coordinator_thread_id": run.coordinator_thread_id.as_deref(),
        "task_count": run.task_specs.len(),
        "worker_count": run.worker_specs.len(),
        "agent_counts": {
            "total": agents.len(),
            "active": active_agents,
            "available": available_agents,
        },
        "tasks": task_statuses,
        "labels": run.labels.clone(),
        "created_at": run.created_at.clone(),
        "updated_at": run.updated_at.clone(),
        "completed_at": run.completed_at.clone(),
    }))
}

pub(super) fn fleet_run_detail_json(
    manager: &FleetManager,
    run: &FleetRun,
    ledger_state: &FleetLedgerState,
) -> Result<Value, ApiError> {
    let mut value = fleet_run_summary_json(manager, run, ledger_state)?;
    if let Some(map) = value.as_object_mut() {
        let mut task_specs = run.task_specs.clone();
        for task in &mut task_specs {
            task.metadata
                .remove(codewhale_engine::fleet::worker_runtime::FROZEN_FLEET_MEMBER_METADATA_KEY);
        }
        map.insert("task_specs".to_string(), json!(task_specs));
        map.insert("worker_specs".to_string(), json!(run.worker_specs.clone()));
    }
    Ok(value)
}

pub(super) fn fleet_status_json(status: &FleetStatusSnapshot) -> Value {
    json!({
        "runs": status.runs,
        "queued": status.queued,
        "running": status.running,
        "completed": status.completed,
        "checks": {
            "passed": status.checks.passed,
            "failed": status.checks.failed,
            "unchecked": status.checks.unchecked,
        },
        "partial": status.partial,
        "failed": status.failed,
        "restarted": status.restarted,
        "escalated": status.escalated,
        "transport_failed": status.transport_failed,
        "task_failed": status.task_failed,
        "verifier_failed": status.verifier_failed,
        "cancelled": status.cancelled,
        "stale": status.stale,
        "workers": status
            .workers
            .iter()
            .map(|(worker_id, status)| {
                (
                    worker_id.clone(),
                    Value::String(worker_status_label(status).to_string()),
                )
            })
            .collect::<serde_json::Map<String, Value>>(),
    })
}

pub(super) fn fleet_worker_external_agent(
    ledger_state: Option<&codewhale_engine::fleet::ledger::FleetLedgerState>,
    inspection: &FleetWorkerInspection,
) -> (Option<String>, Option<String>) {
    let (Some(ledger), Some(run_id), Some(task_id)) = (
        ledger_state,
        inspection.current_run_id.as_ref(),
        inspection.current_task_id.as_deref(),
    ) else {
        return (None, None);
    };
    let receipt_key = format!("{}:{task_id}", run_id.0);
    if let Some(route) = ledger
        .receipts
        .get(&receipt_key)
        .and_then(|receipt| receipt.resolved_route.as_ref())
        && route.external_agent.is_some()
    {
        return (
            route.external_agent.clone(),
            route.external_agent_transport.clone(),
        );
    }
    if let Some(task_spec) = ledger
        .runs
        .get(&run_id.0)
        .and_then(|run| run.task_specs.iter().find(|task| task.id == task_id))
    {
        return codewhale_engine::fleet::worker_runtime::fleet_worker_launch_external_agent(
            task_spec,
            &[],
        );
    }
    (None, None)
}

pub(super) fn fleet_worker_json(
    inspection: &FleetWorkerInspection,
    ledger_state: Option<&codewhale_engine::fleet::ledger::FleetLedgerState>,
) -> Value {
    let (external_agent, external_agent_transport) =
        fleet_worker_external_agent(ledger_state, inspection);
    json!({
        "worker_id": inspection.worker_id.clone(),
        "status": worker_status_label(&inspection.status),
        "run_id": inspection.current_run_id.as_ref().map(|run_id| run_id.0.clone()),
        "task_id": inspection.current_task_id.clone(),
        "objective": inspection.objective.clone(),
        "objective_kind": "brief",
        "display_name": inspection.presentation.display_name.clone(),
        "assignment_name": inspection.presentation.assignment_name.clone(),
        "file_scope": inspection.presentation.file_scope.clone(),
        "title": inspection.presentation.title.clone(),
        "lifecycle": inspection.presentation.lifecycle,
        "role": inspection.role.clone(),
        "host": inspection.host.clone(),
        "external_agent": external_agent,
        "external_agent_transport": external_agent_transport,
        "latest_heartbeat_at": inspection.latest_heartbeat_at.clone(),
        "latest_event": inspection.latest_event.as_ref().map(fleet_event_json),
        "artifacts": inspection.artifacts.iter().map(fleet_artifact_json).collect::<Vec<_>>(),
        "last_error": inspection.last_error.clone(),
        "alert_state": inspection.alert_state.clone(),
        "runtime_state": inspection.runtime_state.as_ref().map(fleet_worker_runtime_json),
    })
}

fn fleet_worker_runtime_json(runtime: &FleetWorkerRuntimeProjection) -> Value {
    json!({
        "agent_status": runtime.agent_status.clone(),
        "steps_taken": runtime.steps_taken,
        "latest_message": runtime.latest_message.clone(),
        "error": runtime.error.clone(),
        "result_summary": runtime.result_summary.clone(),
        "has_session": runtime.has_session,
    })
}

fn fleet_artifact_json(artifact: &codewhale_protocol::fleet::FleetArtifactRef) -> Value {
    json!({
        "kind": artifact_kind_label(&artifact.kind),
        "path": artifact.path.clone(),
        "checksum": artifact.checksum.clone(),
        "mime_type": artifact.mime_type.clone(),
        "size_bytes": artifact.size_bytes,
    })
}

pub(super) fn fleet_receipt_json(receipt: &codewhale_protocol::fleet::FleetReceipt) -> Value {
    use codewhale_protocol::fleet::{FleetTaskFailureKind, FleetTaskResult};

    let result_label = match receipt.result {
        FleetTaskResult::Pass => "pass",
        FleetTaskResult::Partial => "partial",
        FleetTaskResult::Fail => "fail",
        FleetTaskResult::Skip => "skip",
        FleetTaskResult::Timeout => "timeout",
    };
    let (failure_kind_label, failure_class, retry_eligible) = match receipt.failure_kind.as_ref() {
        Some(FleetTaskFailureKind::Transport) => (
            Some("transport"),
            Some("Infrastructure or network failure during task transport"),
            true,
        ),
        Some(FleetTaskFailureKind::Task) => (
            Some("task"),
            Some("Task logic exited unsuccessfully"),
            false,
        ),
        Some(FleetTaskFailureKind::Verifier) => (
            Some("verifier"),
            Some("Verifier rejected the task output; manual review or code change required"),
            false,
        ),
        None => (None, None, false),
    };
    let evidence_available = receipt
        .artifacts
        .iter()
        .any(|a| a.kind == FleetArtifactKind::Receipt);
    let score_json = receipt.score.as_ref().map(|s| {
        json!({
            "value": s.value,
            "max": s.max,
            "notes": s.notes,
        })
    });
    json!({
        "run_id": receipt.run_id.0.clone(),
        "task_id": receipt.task_id.clone(),
        "worker_id": receipt.worker_id.clone(),
        "attempt": receipt.attempt,
        "terminal_seq": receipt.terminal_seq,
        "outcome": receipt.outcome.as_ref(),
        "completed_at": receipt.completed_at.clone(),
        "result": result_label,
        "failure_kind": failure_kind_label,
        "failure_class": failure_class,
        "retry_eligible": retry_eligible,
        "score": score_json,
        "artifacts": receipt.artifacts.iter().map(fleet_artifact_json).collect::<Vec<_>>(),
        "resolved_route": receipt.resolved_route.as_ref(),
        "saved_session_id": receipt.saved_session_id.clone(),
        "evidence_available": evidence_available,
    })
}

fn fleet_event_json(event: &codewhale_protocol::fleet::FleetWorkerEvent) -> Value {
    json!({
        "seq": event.seq,
        "run_id": event.run_id.0.clone(),
        "worker_id": event.worker_id.clone(),
        "task_id": event.task_id.clone(),
        "timestamp": event.timestamp.clone(),
        "label": codewhale_engine::fleet::control::event_label(&event.payload),
        "payload": event.payload.clone(),
    })
}

fn worker_status_label(status: &FleetWorkerStatus) -> &'static str {
    match status {
        FleetWorkerStatus::Unknown => "unknown",
        FleetWorkerStatus::Online => "online",
        FleetWorkerStatus::Busy => "busy",
        FleetWorkerStatus::Offline => "offline",
        FleetWorkerStatus::Unhealthy => "unhealthy",
        FleetWorkerStatus::Draining => "draining",
        FleetWorkerStatus::Retired => "retired",
    }
}

fn fleet_task_status_label(status: FleetTaskLedgerStatus) -> &'static str {
    match status {
        FleetTaskLedgerStatus::Enqueued => "enqueued",
        FleetTaskLedgerStatus::Leased => "leased",
        FleetTaskLedgerStatus::Completed => "completed",
        FleetTaskLedgerStatus::Failed => "failed",
        FleetTaskLedgerStatus::Cancelled => "cancelled",
    }
}

fn artifact_kind_label(kind: &FleetArtifactKind) -> String {
    match kind {
        FleetArtifactKind::Log => "log".to_string(),
        FleetArtifactKind::Patch => "patch".to_string(),
        FleetArtifactKind::TestResult => "test_result".to_string(),
        FleetArtifactKind::Report => "report".to_string(),
        FleetArtifactKind::Checkpoint => "checkpoint".to_string(),
        FleetArtifactKind::Receipt => "receipt".to_string(),
        FleetArtifactKind::Other(value) => value.clone(),
    }
}
