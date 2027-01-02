use codewhale_config::ProviderKind;
use codewhale_telemetry::{FailureClass, SessionCounters, TurnOutcome, TurnReport, TurnTokens};

use crate::core::events::{TurnErrorSource, TurnOutcomeStatus};
use crate::core::ops::UserInputProvenance;
use crate::core::turn::TurnContext;

pub(super) fn turn_submitted(provenance: UserInputProvenance, nested: bool) -> bool {
    if nested || provenance != UserInputProvenance::ExternalUser {
        return false;
    }
    codewhale_telemetry::local::turn_submitted();
    true
}

fn record_session_turn(counters: &SessionCounters, report: TurnReport<'_>) {
    counters.bump(codewhale_telemetry::Counter::Turns);
    counters.observe_turn_secs(report.wall.as_secs());
    codewhale_telemetry::local::turn_finished(report);
}

pub(super) fn record_unconfigured_turn(
    counters: &SessionCounters,
    provider: ProviderKind,
    model: &str,
    turn: &TurnContext,
    status: TurnOutcomeStatus,
) {
    let failed = status == TurnOutcomeStatus::Failed;
    if failed {
        counters.bump_error(codewhale_telemetry::ErrorCounter::AuthPreflightFailed);
    }
    record_session_turn(
        counters,
        TurnReport {
            provider,
            model,
            outcome: if failed {
                TurnOutcome::Failed
            } else {
                TurnOutcome::Interrupted
            },
            auto_retries: 0,
            failure_class: failed.then_some(FailureClass::Auth),
            first_output: None,
            wall: turn.started_at.elapsed(),
        },
    );
}

pub(super) fn record_model_turn_telemetry(
    counters: &SessionCounters,
    provider: ProviderKind,
    model: &str,
    turn: &TurnContext,
    status: TurnOutcomeStatus,
    counts_as_session_turn: bool,
) {
    let outcome = match status {
        TurnOutcomeStatus::Completed => TurnOutcome::Ok,
        TurnOutcomeStatus::Failed => TurnOutcome::Failed,
        TurnOutcomeStatus::Interrupted => TurnOutcome::Interrupted,
    };
    let wall = turn.started_at.elapsed();
    if counts_as_session_turn {
        record_session_turn(
            counters,
            TurnReport {
                outcome,
                auto_retries: turn.stop_diagnostics.transport_retries,
                failure_class: local_failure_class(status, turn.terminal_error_source)
                    .or(turn.request_failure),
                first_output: turn.first_output,
                wall,
                provider,
                model,
            },
        );
    }
    let usage = &turn.parent_route_usage;
    counters.record_model_turn(
        provider,
        model,
        outcome,
        TurnTokens {
            input: u64::from(usage.input_tokens),
            output: u64::from(usage.output_tokens),
            cache_read: u64::from(usage.prompt_cache_hit_tokens.unwrap_or(0)),
            cache_write: u64::from(usage.prompt_cache_write_tokens.unwrap_or(0)),
        },
        wall.as_secs(),
    );
}

pub(super) fn note_offered_tools<'a>(mut names: impl Iterator<Item = &'a str>) {
    if names.any(offers_code_mode) {
        codewhale_telemetry::local::code_mode_offered();
    }
}

fn offers_code_mode(name: &str) -> bool {
    matches!(
        name,
        super::tool_catalog::CODE_EXECUTION_TOOL_NAME
            | super::tool_catalog::EXECUTE_TOOLS_TOOL_NAME
    )
}

pub(super) fn stream_failure_class(
    cause: &crate::llm_error_envelope::ProviderFailureCause,
) -> Option<FailureClass> {
    use codewhale_error_taxonomy::ErrorCategory;
    match cause.category {
        ErrorCategory::Network => Some(FailureClass::Network),
        ErrorCategory::Authentication | ErrorCategory::Authorization => Some(FailureClass::Auth),
        ErrorCategory::RateLimit => Some(FailureClass::Provider),
        _ => None,
    }
}

fn local_failure_class(
    status: TurnOutcomeStatus,
    source: Option<TurnErrorSource>,
) -> Option<FailureClass> {
    (status == TurnOutcomeStatus::Failed && source == Some(TurnErrorSource::Runtime))
        .then_some(FailureClass::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_and_nested_turns_do_not_open_a_session_turn() {
        use UserInputProvenance as Source;
        assert!(!turn_submitted(Source::ExternalUser, true));
        for source in [
            Source::Runtime,
            Source::GoalContinuation,
            Source::SubAgentHandoff,
            Source::AgentMail,
            Source::ImportedTranscript,
            Source::MemoryRecall,
            Source::AssistantGenerated,
        ] {
            assert!(!turn_submitted(source, false));
        }
        assert!(turn_submitted(Source::ExternalUser, false));
    }

    #[test]
    fn a_missing_client_closes_the_turn_without_counting_a_cancel_as_auth_failure() {
        for (status, failed) in [
            (TurnOutcomeStatus::Failed, 1),
            (TurnOutcomeStatus::Interrupted, 0),
        ] {
            let counters = SessionCounters::default();
            record_unconfigured_turn(
                &counters,
                ProviderKind::Deepseek,
                "deepseek-v4-flash",
                &TurnContext::new(1),
                status,
            );
            assert_eq!(counters.counters().turns, 1);
            assert_eq!(counters.errors().auth_preflight_failed, failed);
            assert!(counters.usage_events().is_empty());
        }
    }

    #[test]
    fn only_the_two_code_mode_tools_count_as_offered() {
        assert!(offers_code_mode("execute_tools"));
        assert!(offers_code_mode("code_execution"));
        assert!(!offers_code_mode("bash"));
        assert!(!offers_code_mode("mcp__server__execute_tools"));
    }

    #[test]
    fn a_local_runtime_failure_is_never_blamed_on_the_provider() {
        assert_eq!(
            local_failure_class(TurnOutcomeStatus::Failed, Some(TurnErrorSource::Runtime)),
            Some(FailureClass::Other)
        );
        for source in [Some(TurnErrorSource::Model), None] {
            assert_eq!(
                local_failure_class(TurnOutcomeStatus::Failed, source),
                None,
                "the request layer's last outcome decides"
            );
        }
        assert_eq!(
            local_failure_class(TurnOutcomeStatus::Completed, Some(TurnErrorSource::Runtime)),
            None
        );
    }
}
