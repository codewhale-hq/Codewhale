use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{
    AutomationManager, AutomationMissedPolicy, AutomationMissedState, AutomationRecord,
    AutomationRunRecord, AutomationRunStatus, AutomationSchedule, AutomationStatus,
    MissedRunDecider, MissedRunOutcome, MissedRunOutcomeKind, OwedOccurrence,
    check_expected_revision, default_missed_policy, push_missed_outcome,
    required_automation_schema_version,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ForeignBlockingRun {
    pub run_id: String,
    pub status: AutomationRunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub scheduled_for: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct PersistedScheduleBlock {
    pub(super) reason: String,
    pub(super) blocking_runs: Vec<ForeignBlockingRun>,
    pub(super) recorded_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) logged_run_ids: Vec<String>,
}

fn run_status_word(status: AutomationRunStatus) -> &'static str {
    match status {
        AutomationRunStatus::Queued => "queued",
        AutomationRunStatus::Running => "running",
        AutomationRunStatus::Completed => "completed",
        AutomationRunStatus::Failed => "failed",
        AutomationRunStatus::Canceled => "canceled",
    }
}

/// Reason recorded on a foreign unfinished run settled by explicit user
/// action after its owning runtime store was lost (#7916).
pub const AUTOMATION_OWNER_LOST_REASON: &str = "owner lost";

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct RunOwnerUnverified(String);

pub(super) fn collect_foreign_unfinished_runs(
    runs: &[AutomationRunRecord],
    local_scope: &str,
) -> Vec<ForeignBlockingRun> {
    let mut blocking: Vec<ForeignBlockingRun> = runs
        .iter()
        .filter(|run| {
            matches!(
                run.status,
                AutomationRunStatus::Queued | AutomationRunStatus::Running
            ) && run
                .dispatch
                .as_ref()
                .and_then(|dispatch| dispatch.execution_scope.as_deref())
                != Some(local_scope)
        })
        .map(|run| ForeignBlockingRun {
            run_id: run.id.clone(),
            status: run.status,
            execution_scope: run
                .dispatch
                .as_ref()
                .and_then(|dispatch| dispatch.execution_scope.clone()),
            task_id: run.task_id.clone(),
            scheduled_for: run.scheduled_for,
        })
        .collect();
    blocking.sort_by(|left, right| {
        left.scheduled_for
            .cmp(&right.scheduled_for)
            .then_with(|| left.run_id.cmp(&right.run_id))
    });
    blocking
}

pub(super) fn format_foreign_block_reason(blocking: &[ForeignBlockingRun]) -> String {
    let scopes: BTreeSet<&str> = blocking
        .iter()
        .map(|run| run.execution_scope.as_deref().unwrap_or("unbound"))
        .collect();
    let scopes = scopes.into_iter().collect::<Vec<_>>().join(", ");
    let runs = blocking
        .iter()
        .map(|run| format!("{} ({})", run.run_id, run_status_word(run.status)))
        .collect::<Vec<_>>()
        .join(", ");
    let noun = if blocking.len() == 1 {
        "1 unfinished run"
    } else {
        "unfinished runs"
    };
    if blocking.len() == 1 {
        format!(
            "Scheduled runs are blocked by {noun} from another runtime store ({scopes}): {runs}"
        )
    } else {
        format!(
            "Scheduled runs are blocked by {} {noun} from another runtime store ({scopes}): {runs}",
            blocking.len()
        )
    }
}

fn ensure_run_owner_dead(run: &AutomationRunRecord) -> Result<()> {
    let (Some(dispatch), Some(task_id)) = (&run.dispatch, &run.task_id) else {
        bail!("its owner cannot be determined because the run has no task binding");
    };
    let scope = dispatch
        .execution_scope
        .as_deref()
        .context("its owner cannot be determined because the run does not name one")?;
    crate::task_manager::ensure_execution_owner_dead(&dispatch.task_data_dir, scope, task_id)
}

impl AutomationManager {
    pub fn adopt_automation_if(
        &self,
        id: &str,
        expected_revision: Option<u64>,
    ) -> Result<AutomationRecord> {
        self.with_transaction(|| {
            let scope = self
                .execution_scope()
                .context("Automation execution ownership is unverified")?
                .to_string();
            let mut existing = self.get_automation(id)?;
            check_expected_revision(&existing, expected_revision)?;
            if existing.execution_scope.as_deref() == Some(scope.as_str()) {
                return Ok(existing);
            }
            let now = Utc::now();
            existing.execution_scope = Some(scope.clone());
            existing.schema_version =
                existing
                    .schema_version
                    .max(required_automation_schema_version(
                        &existing.disallowed_tools,
                    ));
            existing.updated_at = now;
            existing.revision = existing.revision.saturating_add(1);
            let mut state = self.read_missed_state(&existing.id)?;
            let foreign_blocking = self.foreign_unfinished_runs(&existing.id, &scope)?;
            let mut missed_state_dirty =
                self.apply_foreign_schedule_block(&mut state, &foreign_blocking, now);
            let mut missed_event: Option<&'static str> = None;
            let mut saved = false;
            if existing.status == AutomationStatus::Active
                && let Some(due_at) = existing.next_run_at
                && due_at < now
                && !state
                    .owed
                    .as_ref()
                    .is_some_and(|owed| owed.due_at == due_at)
            {
                match state
                    .policy
                    .unwrap_or_else(|| default_missed_policy(&existing))
                {
                    AutomationMissedPolicy::RunOnce => {}
                    AutomationMissedPolicy::Skip => {
                        let schedule = AutomationSchedule::parse_rrule(&existing.rrule)?;
                        state.owed = None;
                        push_missed_outcome(
                            &mut state,
                            MissedRunOutcome {
                                due_at,
                                decided_at: now,
                                outcome: MissedRunOutcomeKind::Skipped,
                                decided_by: MissedRunDecider::Policy,
                                run_id: None,
                            },
                        );
                        self.save_missed_state(&existing.id, &state)?;
                        missed_state_dirty = false;
                        self.advance_automation_after_slot(&mut existing, &schedule, due_at, now)?;
                        saved = true;
                        missed_event = Some("automation.missed_skipped");
                    }
                    AutomationMissedPolicy::Ask => {
                        state.owed = Some(OwedOccurrence {
                            due_at,
                            detected_at: now,
                        });
                        missed_state_dirty = true;
                        missed_event = Some("automation.missed");
                    }
                }
            }
            if missed_state_dirty {
                self.save_missed_state(&existing.id, &state)?;
            }
            if !saved {
                self.save_automation_unlocked(&existing)?;
            }
            self.emit_automation_event_with_block(
                "automation.updated",
                &existing,
                &foreign_blocking,
            );
            if let Some(event) = missed_event {
                self.emit_automation_event_with_block(event, &existing, &foreign_blocking);
            }
            Ok(existing)
        })
    }

    fn run_owner_is_foreign(&self, run: &AutomationRunRecord) -> bool {
        let Some(scope) = self.execution_scope() else {
            return false;
        };
        run.dispatch
            .as_ref()
            .and_then(|dispatch| dispatch.execution_scope.as_deref())
            != Some(scope)
    }

    /// Explicit user action (#7916): mark one unfinished foreign run failed
    /// with reason `owner lost` so scheduling and deletion resume. The run is
    /// never settled automatically: only a caller naming this `run_id` can
    /// trigger it. A run bound to this live runtime scope, to an owner whose
    /// execution lease is still held, or to an owner that cannot be determined
    /// is refused.
    pub fn settle_owner_lost_run(
        &self,
        automation_id: &str,
        run_id: &str,
        expected_revision: Option<u64>,
    ) -> Result<AutomationRunRecord> {
        self.settle_run_with(automation_id, run_id, expected_revision, false)
    }

    pub fn settle_confirmed_lost_run(
        &self,
        automation_id: &str,
        run_id: &str,
        expected_revision: Option<u64>,
    ) -> Result<AutomationRunRecord> {
        self.settle_run_with(automation_id, run_id, expected_revision, true)
    }

    fn settle_run_with(
        &self,
        automation_id: &str,
        run_id: &str,
        expected_revision: Option<u64>,
        owner_confirmed_gone: bool,
    ) -> Result<AutomationRunRecord> {
        // Serialize with every scheduler dispatch and reconcile pass: a live
        // runtime holds this lock while an enqueue await is in flight. Settling
        // a run whose old owner is still admitting it would let the late
        // receipt overwrite this failure and admit a task alongside the new
        // scheduled occurrence.
        let mut lock = self.open_lock("dispatch.lock")?;
        let _dispatch = match lock.try_write() {
            Ok(guard) => guard,
            Err(error) if super::dispatch_lock_busy(&error) => {
                bail!(
                    "Automation dispatcher is busy; retry settling the run once active dispatch is idle"
                )
            }
            Err(error) => return Err(error).context("settle automation run"),
        };
        self.with_transaction(|| {
            let scope = self
                .execution_scope()
                .context("Automation execution ownership is unverified")?;
            let mut automation = self.get_automation(automation_id)?;
            check_expected_revision(&automation, expected_revision)?;
            if automation.execution_scope.as_deref() != Some(scope) {
                bail!("Automation belongs to another Runtime execution scope");
            }
            let mut run = self
                .list_runs_with_visibility(automation_id, None, true)?
                .into_iter()
                .find(|run| run.id == run_id)
                .with_context(|| format!("Automation run {run_id} not found"))?;
            if !matches!(
                run.status,
                AutomationRunStatus::Queued | AutomationRunStatus::Running
            ) {
                bail!("Automation run {run_id} is not unfinished");
            }
            if !self.run_owner_is_foreign(&run) {
                bail!("Automation run {run_id} belongs to this live runtime");
            }
            if let Err(error) = ensure_run_owner_dead(&run) {
                let message = format!("Automation run {run_id} was not settled: {error:#}");
                if !error.is::<crate::task_manager::MissingExecutionStore>() {
                    bail!(message);
                }
                if !owner_confirmed_gone {
                    return Err(RunOwnerUnverified(message).into());
                }
                tracing::warn!(automation_id, run_id, "settled on confirmation: {error:#}");
            }
            let now = Utc::now();
            run.status = AutomationRunStatus::Failed;
            run.ended_at = Some(now);
            run.error = Some(AUTOMATION_OWNER_LOST_REASON.to_string());
            self.save_run(&run)?;
            automation.last_run_at = Some(
                automation
                    .last_run_at
                    .map_or(now, |previous| previous.max(now)),
            );
            self.save_automation_unlocked(&automation)?;
            // Recompute the remaining blockers: settling one of two
            // unfinished foreign runs must leave the other holding the
            // schedule and reported on the automation.
            let remaining = self.foreign_unfinished_runs(automation_id, scope)?;
            let mut state = self.read_missed_state(automation_id)?;
            if self.apply_foreign_schedule_block(&mut state, &remaining, Utc::now()) {
                self.save_missed_state(automation_id, &state)?;
            }
            Ok(run)
        })
    }

    pub(super) fn foreign_unfinished_runs(
        &self,
        automation_id: &str,
        local_scope: &str,
    ) -> Result<Vec<ForeignBlockingRun>> {
        let runs = self.list_runs_with_visibility(automation_id, None, true)?;
        Ok(collect_foreign_unfinished_runs(&runs, local_scope))
    }

    pub(super) fn apply_foreign_schedule_block(
        &self,
        state: &mut AutomationMissedState,
        blocking: &[ForeignBlockingRun],
        now: DateTime<Utc>,
    ) -> bool {
        if blocking.is_empty() {
            return state.schedule_block.take().is_some();
        }
        let reason = format_foreign_block_reason(blocking);
        let mut logged_run_ids = state
            .schedule_block
            .as_ref()
            .map(|existing| existing.logged_run_ids.clone())
            .unwrap_or_default();
        logged_run_ids.retain(|id| blocking.iter().any(|run| run.run_id == *id));
        if state.schedule_block.as_ref().is_some_and(|existing| {
            existing.reason == reason
                && existing.blocking_runs == blocking
                && existing.logged_run_ids == logged_run_ids
        }) {
            return false;
        }
        state.schedule_block = Some(PersistedScheduleBlock {
            reason,
            blocking_runs: blocking.to_vec(),
            recorded_at: now,
            logged_run_ids,
        });
        true
    }

    pub(super) fn view_foreign_block(
        &self,
        automation_id: &str,
    ) -> (Vec<ForeignBlockingRun>, Option<String>) {
        let Some(local_scope) = self.execution_scope() else {
            return (Vec::new(), None);
        };
        let state = match self.read_missed_state(automation_id) {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!(
                    "Failed to read schedule block state for automation {automation_id}: {error:#}"
                );
                return (Vec::new(), None);
            }
        };
        let Some(block) = state.schedule_block else {
            return (Vec::new(), None);
        };
        match self.foreign_unfinished_runs(automation_id, local_scope) {
            Ok(blocking) if blocking.is_empty() => (Vec::new(), None),
            Ok(blocking) => {
                let reason = format_foreign_block_reason(&blocking);
                (blocking, Some(reason))
            }
            Err(error) => {
                tracing::warn!(
                    "Failed to verify blocking foreign runs for automation {automation_id}: {error:#}"
                );
                (block.blocking_runs, Some(block.reason))
            }
        }
    }

    pub(super) fn record_foreign_schedule_block_on_hold(
        &self,
        automation_id: &str,
        history: &[AutomationRunRecord],
        now: DateTime<Utc>,
    ) -> Result<()> {
        let Some(local_scope) = self.execution_scope() else {
            return Ok(());
        };
        let blocking = collect_foreign_unfinished_runs(history, local_scope);
        let mut state = self.read_missed_state(automation_id)?;
        if blocking.is_empty() {
            if state.schedule_block.take().is_some() {
                self.save_missed_state(automation_id, &state)?;
            }
            return Ok(());
        }
        let reason = format_foreign_block_reason(&blocking);
        let mut logged_run_ids = state
            .schedule_block
            .as_ref()
            .map(|existing| existing.logged_run_ids.clone())
            .unwrap_or_default();
        logged_run_ids.retain(|id| blocking.iter().any(|run| run.run_id == *id));
        let mut logged_any = false;
        for run in &blocking {
            if !logged_run_ids.iter().any(|id| id == &run.run_id) {
                tracing::warn!(
                    automation_id = %automation_id,
                    run_id = %run.run_id,
                    status = run_status_word(run.status),
                    execution_scope = run.execution_scope.as_deref().unwrap_or("unbound"),
                    "{reason}"
                );
                logged_run_ids.push(run.run_id.clone());
                logged_any = true;
            }
        }
        let unchanged = !logged_any
            && state.schedule_block.as_ref().is_some_and(|existing| {
                existing.reason == reason
                    && existing.blocking_runs == blocking
                    && existing.logged_run_ids == logged_run_ids
            });
        if !unchanged {
            state.schedule_block = Some(PersistedScheduleBlock {
                reason,
                blocking_runs: blocking,
                recorded_at: now,
                logged_run_ids,
            });
            self.save_missed_state(automation_id, &state)?;
        }
        Ok(())
    }

    pub(super) fn clear_stale_schedule_block(&self, automation_id: &str) -> Result<()> {
        if !self.missed_path(automation_id)?.try_exists()? {
            return Ok(());
        }
        let mut state = self.read_missed_state(automation_id)?;
        if state.schedule_block.take().is_some() {
            self.save_missed_state(automation_id, &state)?;
        }
        Ok(())
    }

    pub(super) fn emit_automation_event_with_block(
        &self,
        event: &'static str,
        record: &AutomationRecord,
        blocking: &[ForeignBlockingRun],
    ) {
        let mut payload = serde_json::json!({
            "automation_id": record.id,
            "name": record.name,
            "rrule": record.rrule,
            "status": record.status,
            "next_run_at": record.next_run_at,
            "paused_reason": serde_json::Value::Null,
        });
        if !blocking.is_empty()
            && let Some(object) = payload.as_object_mut()
        {
            object.insert(
                "blocking_foreign_runs".to_string(),
                serde_json::to_value(blocking).unwrap_or(serde_json::Value::Null),
            );
            object.insert(
                "schedule_block_reason".to_string(),
                serde_json::Value::String(format_foreign_block_reason(blocking)),
            );
        }
        self.emit_thread_event(record.destination_thread_id.as_deref(), event, payload);
    }
}
