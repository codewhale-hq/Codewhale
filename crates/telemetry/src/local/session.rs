//! In-process sums for one session: turn outcomes, recovery after failure,
//! first-output and wall-time buckets, tool counts and picker counts.
//!
//! Nothing here touches disk. The sums leave the process once, in the schema 7
//! batch built at a flush point.

use std::time::{Duration, Instant};

use super::schema::{
    FailureClass, LOCAL_MAX_MODEL_ROWS, LocalEvent, ModelOutcomeCounters, OutcomeCounters,
    PICKER_MAX_OPENS, PickerCounters, RunClass,
};
use crate::counters::TurnOutcome;

/// After a failed turn, a turn that starts within this window resolves it.
pub const RECOVERY_WINDOW: Duration = Duration::from_secs(600);

const MAX_FAILED_TOOLS: usize = 64;

/// How one tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolEnd {
    /// Returned a result.
    Ok,
    /// Returned an error.
    Failed,
    /// Was cancelled before it finished.
    Cancelled,
}

/// What a call site knows about one finished top-level turn.
#[derive(Debug, Clone, Copy)]
pub struct TurnReport<'a> {
    /// How the turn ended.
    pub outcome: TurnOutcome,
    /// Additional transport attempts observed for this turn.
    pub auto_retries: u32,
    /// Why it failed, falling back to `other` for unclassified errors.
    pub failure_class: Option<FailureClass>,
    /// Time from request start to first visible output, when there was output.
    pub first_output: Option<Duration>,
    /// Wall-clock time of the whole turn.
    pub wall: Duration,
    /// The provider the turn was routed to.
    pub provider: codewhale_config::ProviderKind,
    /// The model id as configured. Reduced to a public catalog id or `other`.
    pub model: &'a str,
}

#[derive(Debug)]
struct ModelRow {
    provider: &'static str,
    model: String,
    counters: ModelOutcomeCounters,
}

#[derive(Debug)]
pub(crate) struct Session {
    started: Instant,
    outcome: OutcomeCounters,
    models: Vec<ModelRow>,
    picker: PickerCounters,
    any_turn: bool,
    first_ok: Option<Duration>,
    last_turn_failed: bool,
    pending_failure: Option<(FailureClass, Instant)>,
    resolving: Option<FailureClass>,
    failed_tools: Vec<u64>,
    code_mode_offered: bool,
    code_mode_used: bool,
    code_mode_succeeded: bool,
}

fn bump(counter: &mut u32) {
    *counter = counter.saturating_add(1);
}

fn recovery_slot(
    counters: &mut OutcomeCounters,
    class: FailureClass,
    resolution: Resolution,
) -> &mut u32 {
    match (class, resolution) {
        (FailureClass::Provider, Resolution::Recovered) => &mut counters.recovered_provider,
        (FailureClass::Provider, Resolution::Repeat) => &mut counters.repeat_failure_provider,
        (FailureClass::Provider, Resolution::Unresolved) => &mut counters.unresolved_provider,
        (FailureClass::Network, Resolution::Recovered) => &mut counters.recovered_network,
        (FailureClass::Network, Resolution::Repeat) => &mut counters.repeat_failure_network,
        (FailureClass::Network, Resolution::Unresolved) => &mut counters.unresolved_network,
        (FailureClass::Auth, Resolution::Recovered) => &mut counters.recovered_auth,
        (FailureClass::Auth, Resolution::Repeat) => &mut counters.repeat_failure_auth,
        (FailureClass::Auth, Resolution::Unresolved) => &mut counters.unresolved_auth,
        (FailureClass::Other, Resolution::Recovered) => &mut counters.recovered_other,
        (FailureClass::Other, Resolution::Repeat) => &mut counters.repeat_failure_other,
        (FailureClass::Other, Resolution::Unresolved) => &mut counters.unresolved_other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resolution {
    Recovered,
    Repeat,
    Unresolved,
}

impl Session {
    pub(crate) fn new(started: Instant) -> Self {
        Self {
            started,
            outcome: OutcomeCounters::default(),
            models: Vec::new(),
            picker: PickerCounters::default(),
            any_turn: false,
            first_ok: None,
            last_turn_failed: false,
            pending_failure: None,
            resolving: None,
            failed_tools: Vec::new(),
            code_mode_offered: false,
            code_mode_used: false,
            code_mode_succeeded: false,
        }
    }

    pub(crate) fn turn_submitted(&mut self, now: Instant) {
        bump(&mut self.outcome.turns_submitted);
        self.any_turn = true;
        self.failed_tools.clear();
        if let Some(class) = self.resolving.take() {
            bump(recovery_slot(
                &mut self.outcome,
                class,
                Resolution::Unresolved,
            ));
        }
        if let Some((class, failed_at)) = self.pending_failure.take() {
            if now.saturating_duration_since(failed_at) <= RECOVERY_WINDOW {
                self.resolving = Some(class);
            } else {
                bump(recovery_slot(
                    &mut self.outcome,
                    class,
                    Resolution::Unresolved,
                ));
            }
        }
    }

    pub(crate) fn turn_finished(&mut self, report: &TurnReport<'_>, now: Instant) {
        let retried = report.auto_retries;
        self.outcome.auto_retries = self.outcome.auto_retries.saturating_add(retried);
        let resolution = match report.outcome {
            TurnOutcome::Ok => {
                bump(&mut self.outcome.turns_ok);
                if retried > 0 {
                    bump(&mut self.outcome.turns_ok_after_retry);
                }
                if self.first_ok.is_none() {
                    self.first_ok = Some(now.saturating_duration_since(self.started));
                }
                self.last_turn_failed = false;
                Resolution::Recovered
            }
            TurnOutcome::Failed => {
                bump(&mut self.outcome.turns_failed);
                self.last_turn_failed = true;
                Resolution::Repeat
            }
            TurnOutcome::Interrupted => {
                bump(&mut self.outcome.turns_interrupted);
                self.last_turn_failed = false;
                Resolution::Unresolved
            }
        };
        if let Some(class) = self.resolving.take() {
            bump(recovery_slot(&mut self.outcome, class, resolution));
        }
        if report.outcome == TurnOutcome::Failed {
            let class = report.failure_class.unwrap_or(FailureClass::Other);
            self.pending_failure = Some((class, now));
        }
        let first_output = report
            .first_output
            .map(|elapsed| match elapsed.as_millis() {
                0..1000 => 0u8,
                1000..3000 => 1,
                3000..10_000 => 2,
                _ => 3,
            });
        if let Some(bucket) = first_output {
            bump(match bucket {
                0 => &mut self.outcome.ttft_lt_1s,
                1 => &mut self.outcome.ttft_1_3s,
                2 => &mut self.outcome.ttft_3_10s,
                _ => &mut self.outcome.ttft_gte_10s,
            });
        }
        let Some(row) = self.model_row(report.provider.as_str(), report.model) else {
            return;
        };
        match report.outcome {
            TurnOutcome::Ok => bump(&mut row.turns_ok),
            TurnOutcome::Failed => bump(&mut row.turns_failed),
            TurnOutcome::Interrupted => bump(&mut row.turns_interrupted),
        }
        row.auto_retries = row.auto_retries.saturating_add(retried);
        if let Some(bucket) = first_output {
            bump(match bucket {
                0 => &mut row.ttft_lt_1s,
                1 => &mut row.ttft_1_3s,
                2 => &mut row.ttft_3_10s,
                _ => &mut row.ttft_gte_10s,
            });
        }
        bump(match report.wall.as_secs() {
            0..5 => &mut row.wall_lt_5s,
            5..30 => &mut row.wall_5_30s,
            30..120 => &mut row.wall_30_120s,
            _ => &mut row.wall_gte_120s,
        });
    }

    fn model_row(
        &mut self,
        provider: &'static str,
        model: &str,
    ) -> Option<&mut ModelOutcomeCounters> {
        let model = crate::event::reported_model_id(model);
        let position = |rows: &[ModelRow], model: &str| {
            rows.iter()
                .position(|row| row.provider == provider && row.model == model)
        };
        let index = if let Some(index) = position(&self.models, &model) {
            index
        } else if self.models.len() < LOCAL_MAX_MODEL_ROWS {
            self.models.push(ModelRow {
                provider,
                model,
                counters: ModelOutcomeCounters::default(),
            });
            self.models.len() - 1
        } else if let Some(index) = position(&self.models, "other") {
            index
        } else {
            let index = self
                .models
                .iter()
                .rposition(|row| row.provider == provider)?;
            self.models[index].model = "other".to_string();
            index
        };
        Some(&mut self.models[index].counters)
    }

    pub(crate) fn tool_finished(&mut self, tool: u64, end: ToolEnd, code_mode: bool) {
        bump(&mut self.outcome.tool_calls);
        if code_mode {
            self.code_mode_used = true;
            self.code_mode_succeeded |= end == ToolEnd::Ok;
        }
        match end {
            ToolEnd::Ok => {
                if let Some(index) = self.failed_tools.iter().position(|seen| *seen == tool) {
                    self.failed_tools.swap_remove(index);
                    bump(&mut self.outcome.tool_errors_recovered);
                }
            }
            ToolEnd::Failed => {
                bump(&mut self.outcome.tool_errors);
                if self.failed_tools.len() < MAX_FAILED_TOOLS {
                    self.failed_tools.push(tool);
                }
            }
            ToolEnd::Cancelled => bump(&mut self.outcome.tool_cancelled),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_tool_calls_for_test(&mut self, tool_calls: u32) {
        self.outcome.tool_calls = tool_calls;
    }

    pub(crate) fn code_mode_offered(&mut self) {
        self.code_mode_offered = true;
    }

    pub(crate) fn picker_closed(&mut self, selected: bool) {
        if self.picker.opens >= PICKER_MAX_OPENS {
            return;
        }
        bump(&mut self.picker.opens);
        if selected {
            bump(&mut self.picker.selections);
        }
    }

    /// The sum events for this session as it stands at `now`.
    pub(crate) fn events(&self, run_class: RunClass, picker_allowed: bool) -> Vec<LocalEvent> {
        let mut counters = self.outcome;
        counters.sessions = 1;
        counters.sessions_with_turn = u32::from(self.any_turn);
        counters.sessions_ended_on_failure = u32::from(self.last_turn_failed);
        for class in self
            .resolving
            .into_iter()
            .chain(self.pending_failure.map(|(class, _)| class))
        {
            bump(recovery_slot(&mut counters, class, Resolution::Unresolved));
        }
        bump(match self.first_ok.map(|elapsed| elapsed.as_secs()) {
            Some(0..30) => &mut counters.first_response_lt_30s,
            Some(30..120) => &mut counters.first_response_30_120s,
            Some(120..600) => &mut counters.first_response_2_10m,
            Some(_) => &mut counters.first_response_gte_10m,
            None => &mut counters.first_response_none,
        });
        counters.code_mode_offered = u32::from(self.code_mode_offered);
        counters.code_mode_used = u32::from(self.code_mode_used);
        counters.code_mode_succeeded = u32::from(self.code_mode_succeeded);
        let mut events = vec![LocalEvent::OutcomeUsage {
            run_class,
            counters: counters.capped(),
        }];
        events.extend(self.models.iter().map(|row| LocalEvent::ModelOutcome {
            provider: row.provider.to_string(),
            model: row.model.clone(),
            counters: row.counters.capped(),
        }));
        if picker_allowed && self.picker.opens > 0 {
            events.push(LocalEvent::ProviderPickerUsage {
                counters: self.picker,
            });
        }
        events
    }
}
