//! Streaming response state and guardrails.
//!
//! This module owns the local state used while decoding one model stream:
//! content block kind tracking, streamed tool-use buffers, retry observations,
//! and scrubbers for text that looks like a forged tool-call wrapper.

use crate::core::events::TurnOutcomeStatus;
use codewhale_models::ToolCaller;

/// A send that did not enter the existing event queue. Cancellation is not
/// evidence that the consumer closed, and neither is user-visible delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EventSendError {
    Cancelled,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EventReservationPolicy {
    /// Cancellation wins before admitting work or a new stream observation.
    Strict,
    /// Preserve a completed observation when capacity is already available.
    Receipt,
}

/// Reserve from the one event queue. Lifecycle and terminal handoff permits
/// are held locally; ordinary receipts consume theirs immediately. Receipts
/// may enter available capacity after cancellation, but cancellation always
/// releases a wait on a full queue. Idle sends have no turn token to cancel.
pub(super) async fn reserve_event_capacity(
    tx: &tokio::sync::mpsc::Sender<super::Event>,
    cancel: Option<&tokio_util::sync::CancellationToken>,
    policy: EventReservationPolicy,
) -> Result<tokio::sync::mpsc::OwnedPermit<super::Event>, EventSendError> {
    if policy == EventReservationPolicy::Receipt {
        match tx.clone().try_reserve_owned() {
            Ok(permit) => return Ok(permit),
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                return Err(EventSendError::Closed);
            }
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {}
        }
    }
    let reserve = tx.clone().reserve_owned();
    match cancel {
        Some(cancel) => tokio::select! {
            biased;
            () = cancel.cancelled() => Err(EventSendError::Cancelled),
            result = reserve => result.map_err(|_| EventSendError::Closed),
        },
        None => reserve.await.map_err(|_| EventSendError::Closed),
    }
}

/// Selective quiet affects only attempt observations; completed summaries and
/// counters survive. Admission and delivery use the same existing queue guard.
async fn emit_retry_status(
    tx: &tokio::sync::mpsc::Sender<super::Event>,
    cancel: &tokio_util::sync::CancellationToken,
    quiet: bool,
    message: String,
) -> Result<(), EventSendError> {
    let attempt = message.starts_with("Retry attempt:");
    if quiet && attempt {
        return Ok(());
    }
    let policy = if attempt {
        EventReservationPolicy::Strict
    } else {
        EventReservationPolicy::Receipt
    };
    let permit = reserve_event_capacity(tx, Some(cancel), policy).await?;
    permit.send(super::Event::status(message));
    Ok(())
}

impl super::Engine {
    pub(super) fn request_retry_observation(&self) -> crate::llm_client::RequestRetryObservation {
        let tx = self.tx_event.clone();
        let cancel = self.cancel_token.clone();
        let quiet = self.api_config.notifications_config().quiet;
        crate::llm_client::RequestRetryObservation {
            request_id: format!("primary:{}", uuid::Uuid::new_v4().simple()),
            wire_observations: Default::default(),
            retries: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)),
            emit: std::sync::Arc::new(move |message| {
                let tx = tx.clone();
                let cancel = cancel.clone();
                Box::pin(async move {
                    let _ = emit_retry_status(&tx, &cancel, quiet, message).await;
                })
            }),
        }
    }

    // The existing turn owns these cumulative counters. Closing observations
    // describe its actual outcome, without attributing a later tool failure
    // to an earlier provider response or changing any recovery budget.
    pub(super) async fn send_answer_retry_summary(
        &self,
        diagnostics: &crate::tool_inspection::TurnStopDiagnostics,
        status: TurnOutcomeStatus,
    ) {
        let (prefix, outcome) = match status {
            TurnOutcomeStatus::Completed => ("Retry recovery", "turn completed"),
            TurnOutcomeStatus::Failed => ("Retry stopped", "turn failed"),
            TurnOutcomeStatus::Interrupted => ("Retry interrupted", "turn interrupted"),
        };
        let reasoning_kind = if self.config.reasoning_only_on_output_limit {
            codewhale_localization::tr(
                codewhale_localization::resolve_locale(&self.config.locale_tag),
                codewhale_localization::MessageId::AnswerRetryCounter,
            )
            .into_owned()
        } else {
            "reasoning-only".to_string()
        };
        for (kind, retries, limit) in [
            (
                reasoning_kind.as_str(),
                diagnostics.reasoning_only_reprompts,
                self.config.reasoning_only_max_reprompts,
            ),
            (
                "empty-stop",
                diagnostics.empty_stop_retries,
                super::turn_loop::EMPTY_STOP_MAX_RETRIES,
            ),
        ] {
            if retries > 0 {
                let _ = self
                    .send_retry_status(format!(
                        "{prefix}: per-kind counter {kind} used {retries}/{limit} retries; {outcome}"
                    ))
                    .await;
            }
        }
    }

    pub(super) async fn send_retry_status(&self, message: String) -> Result<(), EventSendError> {
        emit_retry_status(
            &self.tx_event,
            &self.cancel_token,
            self.api_config.notifications_config().quiet,
            message,
        )
        .await
    }

    /// Stream observations always belong to the decoder's current turn,
    /// including direct test/embedding calls that do not enqueue an Op.
    pub(super) async fn send_stream_event(&self, event: super::Event) -> bool {
        match reserve_event_capacity(
            &self.tx_event,
            Some(&self.cancel_token),
            EventReservationPolicy::Strict,
        )
        .await
        {
            Ok(permit) => {
                permit.send(event);
                true
            }
            Err(_) => false,
        }
    }

    /// Every instance emitter uses the same queue authority. Available
    /// capacity preserves post-cancel usage/status receipts; cancellation
    /// releases a wait for capacity. An idle refresh must not inherit the
    /// token of an earlier interrupted turn. Stream/admission/terminal handoff
    /// reservations retain their strict cancellation floor.
    pub(super) async fn send_event(&self, event: super::Event) -> Result<(), EventSendError> {
        let cancel = self
            .turn_controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
            .as_ref()
            .map(|control| control.cancel.clone());
        let permit = reserve_event_capacity(
            &self.tx_event,
            cancel.as_ref(),
            EventReservationPolicy::Receipt,
        )
        .await?;
        permit.send(event);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ContentBlockKind {
    Text,
    Thinking,
    ToolUse,
}

#[derive(Debug, Clone)]
pub(super) struct ToolUseState {
    pub(super) id: String,
    pub(super) execution_id: String,
    pub(super) name: String,
    pub(super) input: serde_json::Value,
    pub(super) caller: Option<ToolCaller>,
    /// Google thought signature captured on the tool call; replayed with the
    /// assistant tool-call message on later turns.
    pub(super) thought_signature: Option<String>,
    pub(super) input_buffer: String,
    pub(super) input_parse_error: Option<String>,
}

impl ToolUseState {
    pub(super) fn model_call(&self) -> crate::core::events::ModelToolCall {
        crate::core::events::ModelToolCall {
            provider_id: self.id.clone(),
            caller: self.caller.clone(),
            thought_signature: self.thought_signature.clone(),
        }
    }
}

/// A response can contain many empty tool starts without spending the byte
/// budget. Bound that batch before any call is retained or admitted. A lower
/// configured per-turn tool budget remains authoritative at execution.
pub(super) const MAX_TOOL_CALLS_PER_RESPONSE: usize = 256;

pub(super) fn tool_call_limit_error() -> codewhale_error_taxonomy::ErrorEnvelope {
    codewhale_error_taxonomy::ErrorEnvelope::new(
        codewhale_error_taxonomy::ErrorCategory::InvalidInput,
        codewhale_error_taxonomy::ErrorSeverity::Error,
        false,
        "response_tool_call_limit",
        format!(
            "Model response exceeded the maximum of {MAX_TOOL_CALLS_PER_RESPONSE} tool calls; no call from this response was executed"
        ),
    )
}

/// Bounded authorization for re-sending a request before any output is streamed.
/// The turn loop holds separate budgets for proven pre-dispatch connection
/// failures (`stream.max_resumes`), response-header timeouts
/// (`stream.open_retries`), and pre-output unknown-outcome transport/stream
/// failures (`stream.unknown_outcome_retries`).
///
/// Mechanism, not comment: [`StreamRetryBudget::authorize`] is the only way
/// to spend a resume and it returns `None` once `limit` resumes (default
/// [`DEFAULT_STREAM_MAX_RESUMES`]) have been issued, so no call site can loop past
/// the budget even if a guard predicate is relaxed. A healthy stream round
/// resets it.
///
/// Not covered: a header-timeout or unknown-outcome re-send does not know
/// whether the provider processed (and billed) the first request, so that
/// request's usage stays recorded as unknown. A stream that emitted output is
/// never re-sent, and neither is an RLM completion request.
#[derive(Debug)]
pub(super) struct StreamRetryBudget {
    spent: u32,
    limit: u32,
}

impl Default for StreamRetryBudget {
    fn default() -> Self {
        Self::with_limit(codewhale_runtime::turn_budget::DEFAULT_STREAM_MAX_RESUMES)
    }
}

impl StreamRetryBudget {
    /// A fresh budget allowing at most `limit` resumes.
    pub(super) fn with_limit(limit: u32) -> Self {
        Self { spent: 0, limit }
    }

    /// The configured resume ceiling.
    pub(super) fn limit(&self) -> u32 {
        self.limit
    }

    /// Safe stream-open retries already issued without a healthy round in between.
    pub(super) fn spent(&self) -> u32 {
        self.spent
    }

    /// Spend one resume and return its 1-based attempt number, or `None`
    /// when the budget is exhausted.
    pub(super) fn authorize(&mut self) -> Option<u32> {
        if self.spent >= self.limit {
            return None;
        }
        self.spent = self.spent.saturating_add(1);
        Some(self.spent)
    }

    /// A healthy round clears the chain: the next drop starts a fresh,
    /// still-bounded budget.
    pub(super) fn reset(&mut self) {
        self.spent = 0;
    }
}

fn is_excluded_from_unknown_outcome_retry(error: &anyhow::Error, message: &str) -> bool {
    if error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<crate::llm_client::LlmError>(),
            Some(
                crate::llm_client::LlmError::QuotaExhausted(_)
                    | crate::llm_client::LlmError::QuotaWindow { .. }
                    | crate::llm_client::LlmError::RateLimited { .. }
                    | crate::llm_client::LlmError::AuthenticationError(_)
                    | crate::llm_client::LlmError::AuthorizationError(_)
                    | crate::llm_client::LlmError::InvalidRequest { .. }
                    | crate::llm_client::LlmError::ModelError(_)
                    | crate::llm_client::LlmError::ContentPolicyError(_)
                    | crate::llm_client::LlmError::ContextLengthError(_)
                    | crate::llm_client::LlmError::ServerError { .. }
                    | crate::llm_client::LlmError::HeaderTimeout { .. }
                    | crate::llm_client::LlmError::ConnectError { .. }
                    | crate::llm_client::LlmError::Other(_)
            )
        )
    }) {
        return true;
    }
    let full_chain = format!("{error:#}");
    for text in [message, full_chain.as_str()] {
        if matches!(
            codewhale_error_taxonomy::classify_error_message(text),
            codewhale_error_taxonomy::ErrorCategory::Authentication
                | codewhale_error_taxonomy::ErrorCategory::Authorization
                | codewhale_error_taxonomy::ErrorCategory::Budget
                | codewhale_error_taxonomy::ErrorCategory::RateLimit
                | codewhale_error_taxonomy::ErrorCategory::InvalidInput
        ) {
            return true;
        }
        let lower = text.to_ascii_lowercase();
        if [
            "quota",
            "credit",
            "billing",
            "subscription",
            "insufficient balance",
            "insufficient_quota",
            "payment required",
            "plan limit",
            "plan expired",
            "upgrade your plan",
            "unauthorized",
            "forbidden",
            "invalid api key",
            "http 401",
            "http 402",
            "http 403",
            "http 429",
            "status 401",
            "status 402",
            "status 403",
            "status 429",
            "(401",
            "(402",
            "(403",
            "(429",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
        {
            return true;
        }
    }
    false
}

pub(super) fn unknown_outcome_open_retry_reason(
    error: &anyhow::Error,
    message: &str,
) -> Option<&'static str> {
    if is_excluded_from_unknown_outcome_retry(error, message) {
        return None;
    }
    error.chain().find_map(|cause| {
        if let Some(llm) = cause.downcast_ref::<crate::llm_client::LlmError>() {
            return match llm {
                crate::llm_client::LlmError::NetworkError(_) => {
                    Some("transport error with unknown outcome")
                }
                crate::llm_client::LlmError::Timeout(_) => {
                    Some("transport timeout with unknown outcome")
                }
                _ => None,
            };
        }
        cause.downcast_ref::<reqwest::Error>().and_then(|err| {
            match crate::llm_client::LlmError::from_reqwest(err) {
                crate::llm_client::LlmError::NetworkError(_) => {
                    Some("transport error with unknown outcome")
                }
                crate::llm_client::LlmError::Timeout(_) => {
                    Some("transport timeout with unknown outcome")
                }
                _ => None,
            }
        })
    })
}

pub(super) fn unknown_outcome_stream_retry_reason(
    error: &anyhow::Error,
    message: &str,
) -> Option<&'static str> {
    if is_excluded_from_unknown_outcome_retry(error, message) {
        return None;
    }
    let full_chain = format!("{error:#}");
    let combined_lower = format!(
        "{}\n{}",
        message.to_ascii_lowercase(),
        full_chain.to_ascii_lowercase()
    );
    if [
        "anthropic stream error",
        "responses api error",
        "anthropic api error",
        "server error",
        "http 5",
    ]
    .iter()
    .any(|needle| combined_lower.contains(needle))
    {
        return None;
    }
    if combined_lower.contains("stream closed before") {
        return Some("stream closed before completion marker with no output");
    }
    if unknown_outcome_open_retry_reason(error, message).is_some() {
        return Some("stream transport failed before any output");
    }
    if [
        "stream read error",
        "error decoding response body",
        "chunk decode error",
        "body decode",
        "error reading a body from connection",
    ]
    .iter()
    .any(|needle| combined_lower.contains(needle))
    {
        return Some("stream dropped before any output");
    }
    None
}

/// Failures in a row, on one model with one upstream HTTP status, at which the
/// error starts saying so (#6889). Every counted failure has already spent its
/// transport retries, so two means two full rounds of them.
pub(super) const REPEATED_UPSTREAM_FAILURE_NOTICE_AT: u32 = 2;

/// Model requests that failed the same way with nothing succeeding in
/// between: same model, same upstream HTTP status (#6889). One 502 is a
/// transient fault worth retrying. The same 502 on every request is a model
/// that is listed but not serving, and no amount of retrying fixes that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RepeatedUpstreamFailure {
    model: String,
    status: u16,
    count: u32,
}

/// Record one upstream failure for `model`. Returns the line to add to its
/// error once the same failure has repeated
/// [`REPEATED_UPSTREAM_FAILURE_NOTICE_AT`] times. A different model or status
/// starts a new count; the caller clears the streak when a request succeeds
/// or fails some other way.
pub(super) fn note_upstream_failure(
    streak: &mut Option<RepeatedUpstreamFailure>,
    model: &str,
    status: u16,
) -> Option<String> {
    let count = match streak {
        Some(prior) if prior.model == model && prior.status == status => {
            prior.count = prior.count.saturating_add(1);
            prior.count
        }
        _ => {
            *streak = Some(RepeatedUpstreamFailure {
                model: model.to_string(),
                status,
                count: 1,
            });
            1
        }
    };
    (count >= REPEATED_UPSTREAM_FAILURE_NOTICE_AT).then(|| {
        format!(
            "`{model}` has now failed {count} times in a row with HTTP {status}, after retries each time. A provider can list a model that is not serving requests. If this keeps happening, choose another model with /model."
        )
    })
}

#[cfg(test)]
mod repeated_upstream_failure_tests {
    use super::{REPEATED_UPSTREAM_FAILURE_NOTICE_AT, note_upstream_failure};

    #[test]
    fn the_same_upstream_failure_is_named_once_it_repeats() {
        let mut streak = None;
        for _ in 1..REPEATED_UPSTREAM_FAILURE_NOTICE_AT {
            assert_eq!(note_upstream_failure(&mut streak, "model-a", 502), None);
        }
        let notice = note_upstream_failure(&mut streak, "model-a", 502)
            .expect("a repeated identical failure is named");
        assert!(notice.contains("`model-a`"), "{notice}");
        assert!(notice.contains("HTTP 502"), "{notice}");
        assert!(
            notice.contains(&format!(
                "{REPEATED_UPSTREAM_FAILURE_NOTICE_AT} times in a row"
            )),
            "{notice}"
        );
        assert!(notice.contains("/model"), "{notice}");

        // It keeps counting while nothing changes.
        let next = note_upstream_failure(&mut streak, "model-a", 502).expect("still repeating");
        assert!(
            next.contains(&format!(
                "{} times in a row",
                REPEATED_UPSTREAM_FAILURE_NOTICE_AT + 1
            )),
            "{next}"
        );
    }

    #[test]
    fn a_different_model_or_status_or_a_success_starts_over() {
        let mut streak = None;
        assert_eq!(note_upstream_failure(&mut streak, "model-a", 502), None);
        // Another status is another failure, not a repeat of the first.
        assert_eq!(note_upstream_failure(&mut streak, "model-a", 503), None);
        // So is another model.
        assert_eq!(note_upstream_failure(&mut streak, "model-b", 503), None);
        // The caller clears the streak on a success.
        streak = None;
        assert_eq!(note_upstream_failure(&mut streak, "model-b", 503), None);
        assert!(note_upstream_failure(&mut streak, "model-b", 503).is_some());
    }
}

/// Convert low-level reqwest/hyper stream read errors into an operator-facing
/// message. The raw provider error remains attached, but the lead sentence
/// retains the interrupted output and the unknown provider outcome.
pub(super) fn stream_read_error_user_message(message: &str, any_content_received: bool) -> String {
    let lower = message.to_ascii_lowercase();
    let is_stream_read = lower.contains("stream read error")
        || lower.contains("error decoding response body")
        || lower.contains("chunk decode error")
        || lower.contains("body decode");
    if !is_stream_read {
        return message.to_string();
    }

    let retry_note = if any_content_received {
        "Some output had already streamed, so Codewhale is surfacing the warning instead of replaying the request and risking duplicated output."
    } else {
        "No output had streamed yet; the provider request outcome is unknown and Codewhale will not replay it automatically."
    };
    format!(
        "Provider stream connection dropped while reading the response body. {retry_note} Details: {message}"
    )
}

/// Wrapper shapes a model may emit as plain text instead of using the API tool
/// channel. Each pair is `(start, end)`; the tables below are projections of
/// this one and must stay in sync with it.
///
/// Three families are covered:
///
/// 1. Generic/Anthropic-style (`[TOOL_CALL]`, `<invoke …>`, `<function_calls>`).
/// 2. DSML wrappers, in fullwidth `｜` (U+FF5C) and ASCII `|` delimiters, upper
///    and lower case. DeepSeek also emits a doubled-delimiter form
///    (`<｜｜DSML｜｜ calls>`) when a request offers no tools; one-shot
///    `codewhale exec` printed it verbatim as the answer.
/// 3. **DeepSeek's native tool-call tokens** (#3880). DeepSeek's chat template
///    separates words with `▁` (U+2581 LOWER ONE EIGHTH BLOCK), not a space or
///    underscore, so `<｜tool▁calls▁begin｜>` does not match any DSML entry and
///    leaked into visible output. Both the `▁` and `_` separators are listed
///    because a partially-normalizing tokenizer can emit either, and both
///    delimiter forms because the ASCII fallback shows up in some renderings.
///
/// When adding a shape, add it here and to the two marker tables below.
/// `marker_tables_are_consistent` enforces that they agree.
pub const TOOL_CALL_MARKER_PAIRS: [(&str, &str); 30] = [
    ("[TOOL_CALL]", "[/TOOL_CALL]"),
    ("<codewhale:tool_call", "</codewhale:tool_call>"),
    ("<tool_call", "</tool_call>"),
    ("<invoke ", "</invoke>"),
    ("<function_calls>", "</function_calls>"),
    ("<｜DSML｜tool_calls>", "</｜DSML｜tool_calls>"),
    ("<｜DSML｜invoke ", "</｜DSML｜invoke>"),
    ("<|DSML|tool_calls>", "</|DSML|tool_calls>"),
    ("<|DSML|invoke ", "</|DSML|invoke>"),
    ("<|dsml|tool_calls>", "</|dsml|tool_calls>"),
    ("<|dsml|invoke ", "</|dsml|invoke>"),
    ("<｜｜DSML｜｜ calls>", "</｜｜DSML｜｜ calls>"),
    ("<｜｜DSML｜｜ invoke ", "</｜｜DSML｜｜ invoke>"),
    ("<|tool_calls>", "</|tool_calls>"),
    // DeepSeek native, fullwidth delimiters, U+2581 separator.
    ("<｜tool▁calls▁begin｜>", "<｜tool▁calls▁end｜>"),
    ("<｜tool▁call▁begin｜>", "<｜tool▁call▁end｜>"),
    ("<｜tool▁outputs▁begin｜>", "<｜tool▁outputs▁end｜>"),
    ("<｜tool▁output▁begin｜>", "<｜tool▁output▁end｜>"),
    // DeepSeek native, ASCII delimiters, U+2581 separator.
    ("<|tool▁calls▁begin|>", "<|tool▁calls▁end|>"),
    ("<|tool▁call▁begin|>", "<|tool▁call▁end|>"),
    ("<|tool▁outputs▁begin|>", "<|tool▁outputs▁end|>"),
    ("<|tool▁output▁begin|>", "<|tool▁output▁end|>"),
    // DeepSeek native, underscore separator.
    ("<｜tool_calls_begin｜>", "<｜tool_calls_end｜>"),
    ("<｜tool_call_begin｜>", "<｜tool_call_end｜>"),
    ("<｜tool_outputs_begin｜>", "<｜tool_outputs_end｜>"),
    ("<｜tool_output_begin｜>", "<｜tool_output_end｜>"),
    ("<|tool_calls_begin|>", "<|tool_calls_end|>"),
    ("<|tool_call_begin|>", "<|tool_call_end|>"),
    ("<|tool_outputs_begin|>", "<|tool_outputs_end|>"),
    ("<|tool_output_begin|>", "<|tool_output_end|>"),
];

pub const TOOL_CALL_START_MARKERS: [&str; 30] = [
    "[TOOL_CALL]",
    "<codewhale:tool_call",
    "<tool_call",
    "<invoke ",
    "<function_calls>",
    "<｜DSML｜tool_calls>",
    "<｜DSML｜invoke ",
    "<|DSML|tool_calls>",
    "<|DSML|invoke ",
    "<|dsml|tool_calls>",
    "<|dsml|invoke ",
    "<｜｜DSML｜｜ calls>",
    "<｜｜DSML｜｜ invoke ",
    "<|tool_calls>",
    "<｜tool▁calls▁begin｜>",
    "<｜tool▁call▁begin｜>",
    "<｜tool▁outputs▁begin｜>",
    "<｜tool▁output▁begin｜>",
    "<|tool▁calls▁begin|>",
    "<|tool▁call▁begin|>",
    "<|tool▁outputs▁begin|>",
    "<|tool▁output▁begin|>",
    "<｜tool_calls_begin｜>",
    "<｜tool_call_begin｜>",
    "<｜tool_outputs_begin｜>",
    "<｜tool_output_begin｜>",
    "<|tool_calls_begin|>",
    "<|tool_call_begin|>",
    "<|tool_outputs_begin|>",
    "<|tool_output_begin|>",
];

pub const TOOL_CALL_END_MARKERS: [&str; 30] = [
    "[/TOOL_CALL]",
    "</codewhale:tool_call>",
    "</tool_call>",
    "</invoke>",
    "</function_calls>",
    "</｜DSML｜tool_calls>",
    "</｜DSML｜invoke>",
    "</|DSML|tool_calls>",
    "</|DSML|invoke>",
    "</|dsml|tool_calls>",
    "</|dsml|invoke>",
    "</｜｜DSML｜｜ calls>",
    "</｜｜DSML｜｜ invoke>",
    "</|tool_calls>",
    "<｜tool▁calls▁end｜>",
    "<｜tool▁call▁end｜>",
    "<｜tool▁outputs▁end｜>",
    "<｜tool▁output▁end｜>",
    "<|tool▁calls▁end|>",
    "<|tool▁call▁end|>",
    "<|tool▁outputs▁end|>",
    "<|tool▁output▁end|>",
    "<｜tool_calls_end｜>",
    "<｜tool_call_end｜>",
    "<｜tool_outputs_end｜>",
    "<｜tool_output_end｜>",
    "<|tool_calls_end|>",
    "<|tool_call_end|>",
    "<|tool_outputs_end|>",
    "<|tool_output_end|>",
];

#[derive(Debug, Default)]
pub struct ToolCallDeltaFilterState {
    in_tool_call: bool,
    marker_carry: String,
    active_end_marker: Option<&'static str>,
}

/// Compact one-shot notice emitted when a model attempts to forge a tool-call
/// wrapper in plain text instead of using the API tool channel. The visible
/// content is still scrubbed; this exists so the user can see why their text
/// shrank.
pub const FAKE_WRAPPER_NOTICE: &str =
    "Stripped non-API tool-call wrapper from model output (use the API tool channel)";

/// True if `text` contains any of the known fake-wrapper start markers. Used by
/// the streaming loop to decide whether to emit `FAKE_WRAPPER_NOTICE`.
pub fn contains_fake_tool_wrapper(text: &str) -> bool {
    TOOL_CALL_START_MARKERS.iter().any(|m| text.contains(m))
}

fn find_first_marker(text: &str, markers: &[&str]) -> Option<(usize, usize)> {
    markers
        .iter()
        .filter_map(|marker| text.find(marker).map(|idx| (idx, marker.len())))
        .min_by_key(|(idx, _)| *idx)
}

fn find_first_start_marker(text: &str) -> Option<(usize, usize, &'static str)> {
    TOOL_CALL_MARKER_PAIRS
        .iter()
        .filter_map(|(start, end)| text.find(start).map(|idx| (idx, start.len(), *end)))
        .min_by_key(|(idx, _, _)| *idx)
}

/// Cheap rejection: every marker prefix ends with the marker's own first
/// byte, so a text without any marker's first byte cannot end with one.
/// Every tool-call marker starts with `<` or `[`, so this is one scan of a
/// usually short delta and keeps per-token `ends_with` probing off the hot
/// path for plain prose deltas.
fn fast_reject_marker_text(text: &str) -> bool {
    !text.bytes().any(|b| b == b'<' || b == b'[')
}

fn trailing_marker_prefix_len(text: &str, markers: &[&str]) -> usize {
    if fast_reject_marker_text(text) {
        return 0;
    }
    markers
        .iter()
        .flat_map(|marker| {
            marker
                .char_indices()
                .map(|(idx, _)| idx)
                .filter(|idx| *idx > 0)
                .chain(std::iter::once(marker.len()))
                .filter(|idx| *idx < marker.len())
                .filter(|idx| {
                    let prefix = &marker[..*idx];
                    text.ends_with(prefix)
                })
        })
        .max()
        .unwrap_or(0)
}

#[cfg(any(test, feature = "test-support"))]
pub fn filter_tool_call_delta(delta: &str, in_tool_call: &mut bool) -> String {
    let mut state = ToolCallDeltaFilterState {
        in_tool_call: *in_tool_call,
        ..ToolCallDeltaFilterState::default()
    };
    let output = filter_tool_call_delta_with_state(delta, &mut state);
    *in_tool_call = state.in_tool_call;
    output
}

pub fn filter_tool_call_delta_with_state(
    delta: &str,
    state: &mut ToolCallDeltaFilterState,
) -> String {
    if delta.is_empty() {
        return String::new();
    }

    let chunk;
    let mut rest = if state.marker_carry.is_empty() {
        delta
    } else {
        chunk = format!("{}{delta}", state.marker_carry);
        state.marker_carry.clear();
        &chunk
    };
    let mut output = String::new();

    loop {
        if state.in_tool_call {
            // Close only on the opener's own end marker when it is known.
            // Falling back to any end marker let a nested closer inside a
            // DSML block (`</｜DSML｜invoke>`) end the block whenever a delta
            // lacked the outer closer, leaking `</｜DSML｜tool_calls>`.
            let active_end_marker = state.active_end_marker;
            let found = match active_end_marker {
                Some(marker) => rest.find(marker).map(|idx| (idx, marker.len())),
                None => find_first_marker(rest, &TOOL_CALL_END_MARKERS),
            };
            let Some((idx, len)) = found else {
                let keep = active_end_marker.map_or_else(
                    || trailing_marker_prefix_len(rest, &TOOL_CALL_END_MARKERS),
                    |marker| trailing_marker_prefix_len(rest, &[marker]),
                );
                if keep > 0 {
                    state.marker_carry.push_str(&rest[rest.len() - keep..]);
                }
                break;
            };
            rest = &rest[idx + len..];
            state.in_tool_call = false;
            state.active_end_marker = None;
        } else {
            let Some((idx, len, end_marker)) = find_first_start_marker(rest) else {
                let keep = trailing_marker_prefix_len(rest, &TOOL_CALL_START_MARKERS);
                if keep > 0 {
                    let split = rest.len() - keep;
                    output.push_str(&rest[..split]);
                    state.marker_carry.push_str(&rest[split..]);
                } else {
                    output.push_str(rest);
                }
                break;
            };
            output.push_str(&rest[..idx]);
            rest = &rest[idx + len..];
            state.in_tool_call = true;
            state.active_end_marker = Some(end_marker);
        }
    }

    output
}

pub fn flush_tool_call_delta_state(state: &mut ToolCallDeltaFilterState) -> String {
    if state.in_tool_call {
        state.marker_carry.clear();
        return String::new();
    }
    std::mem::take(&mut state.marker_carry)
}
