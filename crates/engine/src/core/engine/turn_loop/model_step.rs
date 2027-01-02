//! One private phase of the existing Engine turn loop.

use super::*;
use crate::llm_client::rate_limit;
use anyhow::anyhow;

impl Engine {
    pub(super) async fn run_model_step(
        &mut self,
        turn: &mut TurnContext,
        progress: &mut TurnLoopProgress,
        client: &SharedModelClient,
        prepared: PreparedModelStep,
        registry: &crate::tools::ToolRegistry,
    ) -> PhaseResult<AcceptedModelStep> {
        let _timing = codewhale_runtime::logging::PhaseTimer::start("model_step");
        let PreparedModelStep {
            request_nudge,
            prefix_check,
            request: stream_request,
            zero_tool_turn,
            fleet_report_response,
        } = prepared;
        let child_job = self.child_job();
        if let Some(job) = child_job.as_ref() {
            if let Err(error) = job.project(&self.session.messages, job.steps()).await {
                // Local child-state persistence failed before any dispatch.
                turn.latch_terminal_error_source(TurnErrorSource::Runtime);
                return PhaseResult::Return((
                    TurnOutcomeStatus::Failed,
                    Some(format!(
                        "child checkpoint failed before dispatch: {error:#}"
                    )),
                ));
            }
            if job.authority.runtime.cancel_token.is_cancelled() {
                return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
            }
        }
        if let Some(nudge) = request_nudge {
            if let Some(job) = child_job.as_ref()
                && let Err(error) = job
                    .record_request_nudge(
                        &turn.id,
                        turn.stop_diagnostics
                            .model_requests_started
                            .saturating_add(1),
                        &nudge,
                        &self.cancel_token,
                    )
                    .await
            {
                if self.cancel_token.is_cancelled()
                    || job.authority.runtime.cancel_token.is_cancelled()
                {
                    return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
                }
                // Local child-receipt bookkeeping failed before any dispatch.
                turn.latch_terminal_error_source(TurnErrorSource::Runtime);
                return PhaseResult::Return((
                    TurnOutcomeStatus::Failed,
                    Some(format!(
                        "child request receipt failed before dispatch: {error:#}"
                    )),
                ));
            }
            if self.cancel_token.is_cancelled() {
                return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
            }
            if let Err(error) = self
                .send_event(Event::status(format!(
                    "{}{nudge}",
                    crate::core::events::REQUEST_NUDGE_RECEIPT_PREFIX
                )))
                .await
            {
                if self.cancel_token.is_cancelled() {
                    return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
                }
                // Local event delivery failed before any dispatch.
                turn.latch_terminal_error_source(TurnErrorSource::Runtime);
                return PhaseResult::Return((
                    TurnOutcomeStatus::Failed,
                    Some(format!(
                        "request nudge receipt could not be delivered before dispatch: {error:?}"
                    )),
                ));
            }
        }
        // Session metrics: the model call is measured from this dispatch
        // instant (connection setup included), and time-to-first-token is
        // the gap to the first content-bearing stream event.
        let request_dispatched_at = Instant::now();
        turn.first_dispatch.get_or_insert(request_dispatched_at);
        super::super::turn_telemetry::note_offered_tools(
            stream_request
                .tools
                .iter()
                .flatten()
                .map(|tool| tool.name.as_str()),
        );
        let awaiting_detail = format!(
            "{} / {}",
            self.api_provider_identity
                .as_ref()
                .map_or("unavailable", |identity| {
                    identity
                        .compatibility()
                        .map_or(identity.key.as_str(), |row| row.label)
                }),
            stream_request.model
        );
        self.turn_heartbeat.enter_declared(
            super::turn_heartbeat::TurnPhase::AwaitingModel,
            Some(awaiting_detail.clone()),
            Some(self.config.stream_open_timeout),
            Some(awaiting_model_bound(&self.config)),
        );
        let mut rlm_dispatch = None;
        let request_cancel = self.cancel_token.clone();
        let mut child_dispatch = None;
        let child_logical_step = child_job
            .as_ref()
            .map(|_| turn.steps_used().saturating_add(1));
        let retry_observation = self.request_retry_observation();
        let transport_retries = retry_observation.retries.clone();
        let request_route =
            client.effective_route_envelope(&stream_request.model, chrono::Utc::now());
        let accounting_origin = self.turn_accounting_origin();
        let accounting_source = crate::cost_status::NativeUsageSource::capture_with_origin(
            retry_observation.request_id.clone(),
            crate::cost_status::UsageSpendOwner::Primary,
            accounting_origin
                .clone()
                .filter(|_| self.child_host.is_none() && self.rlm_host.is_none()),
        );
        let mut request_receipt = Some(PendingProviderRequestReceipt {
            request_id: retry_observation.request_id.clone(),
            accounting_source,
            accounting_scope: accounting_origin.as_ref().map_or_else(
                crate::cost_status::scope_token,
                crate::cost_status::NativeUsageOrigin::scope,
            ),
            accounting_origin,
            route: request_route,
            primary: self.child_host.is_none() && self.rlm_host.is_none(),
            accounting_owned_elsewhere: false,
            invoked: false,
            turn_id: turn.id.clone(),
            request_index: turn
                .stop_diagnostics
                .model_requests_started
                .saturating_add(1),
            prefix_check,
            reused_preparation: false,
            wire: retry_observation.wire_observations.clone(),
            transport_retries: transport_retries.clone(),
            started_at: request_dispatched_at,
        });
        let rlm_request = tokio::select! {
            biased;
            () = request_cancel.cancelled() => {
                let _ = self.settle_provider_request_receipt(&mut request_receipt, None, "cancelled_before_stream").await;
                let _ = self.send_event(Event::status("Request cancelled")).await;
                return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
            }
            result = self.rlm_provider_request(client, &stream_request) => result.map_err(|error| anyhow!(error)),
        };
        let mut opening_steer = None;
        let mut request_started = false;
        let stream_result = match rlm_request {
            Err(error) => Some(Err(error)),
            Ok(request) => {
                rlm_dispatch = request;
                let opening =
                    crate::llm_client::observe_request_retries(Some(retry_observation), async {
                        request_started = true;
                        if let Some(receipt) = request_receipt.as_mut() {
                            receipt.invoked = true;
                        }
                        turn.stop_diagnostics.model_requests_started = turn
                            .stop_diagnostics
                            .model_requests_started
                            .saturating_add(1);
                        if let Some(job) = child_job.as_ref() {
                            let child = &job.authority;
                            let route = client.effective_route_envelope(
                                &stream_request.model,
                                chrono::Utc::now(),
                            );
                            let source = format!(
                                "child:{}:turn:{}:request:{}:dispatch:{}",
                                child.owner_agent_id,
                                turn.id,
                                turn.stop_diagnostics.model_requests_started,
                                route
                                    .dispatched_at
                                    .timestamp_nanos_opt()
                                    .unwrap_or_default()
                            );
                            child_dispatch = Some(job.dispatched(
                                child_logical_step.expect("captured child step"),
                                source,
                                route,
                            ));
                        }
                        if let Some(job) = child_job.as_ref() {
                            open_with_child_budget(
                                job.authority.runtime.step_api_timeout,
                                client.create_message_stream(stream_request.clone()),
                            )
                            .await
                        } else {
                            client.create_message_stream(stream_request.clone()).await
                        }
                    });
                let opening = rate_limit::observe_waits(self.turn_heartbeat.clone(), opening);
                let opening = crate::client::attempt_telemetry::observe(opening);
                tokio::pin!(opening);
                tokio::select! {
                    biased;
                    () = request_cancel.cancelled() => None,
                    pending = self.wait_turn_steer() => {
                        opening_steer = Some(pending);
                        None
                    },
                    (result, failure) = &mut opening => {
                        turn.request_failure = failure;
                        Some(result)
                    },
                }
            }
        };
        turn.stop_diagnostics.transport_retries = turn
            .stop_diagnostics
            .transport_retries
            .saturating_add(transport_retries.load(std::sync::atomic::Ordering::Relaxed));
        let Some(stream_result) = stream_result else {
            let _ = self
                .settle_provider_request_receipt(
                    &mut request_receipt,
                    None,
                    if opening_steer.is_some() {
                        "steered_before_stream"
                    } else {
                        "cancelled_before_stream"
                    },
                )
                .await;
            if let Some(dispatch) = rlm_dispatch.as_mut() {
                if request_started {
                    dispatch.settle(&Usage::default(), false).await;
                } else {
                    dispatch.cancel_unexecuted().await;
                    if let Some(state) = self.rlm_host.as_mut() {
                        state.model_rounds = state.model_rounds.saturating_sub(1);
                    }
                }
            }
            if let Some(dispatch) = child_dispatch.as_mut() {
                dispatch.settle(&Usage::default(), false).await;
            }
            drop(child_dispatch.take());
            if let Some(pending) = opening_steer {
                return self
                    .resume_after_model_steer(turn, progress, vec![pending], request_started)
                    .await;
            }
            let _ = self.send_event(Event::status("Request cancelled")).await;
            return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
        };
        let stream = match stream_result {
            Ok(s) => {
                self.turn_heartbeat.enter_declared(
                    super::turn_heartbeat::TurnPhase::AwaitingModel,
                    Some(awaiting_detail),
                    Some(first_stream_event_timeout(&self.config)),
                    Some(awaiting_model_bound(&self.config)),
                );
                let open_timeout_retries = progress.stream_open_timeout_retry_budget.spent();
                if open_timeout_retries > 0 {
                    progress.stream_open_timeout_retry_budget.reset();
                    let _ = self
                        .send_retry_status(format!(
                            "Retry recovery: stream-open-timeout recovered after {open_timeout_retries} retries"
                        ))
                        .await;
                }
                if let Some(job) = child_job.as_ref() {
                    job.provider_responded();
                }
                progress.context_recovery_attempts = 0;
                // The route answered, so any run of identical upstream
                // failures is over (#6889).
                self.repeated_upstream_failure = None;
                // A model has the question now; a later credential
                // failure in this turn (a token expiring mid-turn, say)
                // must not take it back (#6566).
                turn.unanswered_user_message = None;
                s
            }
            Err(mut e) => {
                let open_cause = crate::llm_error_envelope::ProviderFailureCause::from_llm_error(
                    &e,
                    Some("open"),
                );
                let _ = self
                    .settle_provider_request_receipt_with_cause(
                        &mut request_receipt,
                        None,
                        "open_failed",
                        Some(&open_cause),
                    )
                    .await;
                if let Some(dispatch) = rlm_dispatch.as_mut() {
                    dispatch.settle_open_error(&e).await;
                }
                if let Some(job) = child_job.as_ref() {
                    job.provider_refused(&e);
                    job.response_settled(false);
                    if let Some(dispatch) = child_dispatch.as_mut() {
                        dispatch.settle_open_error(&e).await;
                    }
                    drop(child_dispatch.take());
                }
                // Replacement is permitted only if Core can still retract
                // this exact unsent user message. A runtime note or rewrite
                // cannot be silently replayed as the original task.
                if let Some(mark) = turn.unanswered_user_message.clone()
                    && self.can_retract_unanswered_user_message(&mark)
                {
                    match self.admit_child_first_request_replacement(&e).await {
                        Ok(true) => match self.retract_child_unsent_message(mark).await {
                            Ok(true) => {
                                turn.unanswered_user_message = None;
                                self.emit_session_updated().await;
                                // The provider rejection stays the primary cause.
                                turn.latch_terminal_error_source(TurnErrorSource::Model);
                                return PhaseResult::Return((
                                    TurnOutcomeStatus::Failed,
                                    Some(codewhale_config::persistence::redact_secrets(&format!(
                                        "{e:#}; approved captured replacement queued"
                                    ))),
                                ));
                            }
                            Ok(false) => {
                                self.clear_child_pending_route();
                            }
                            Err(error) => {
                                turn.latch_terminal_error_source(TurnErrorSource::Model);
                                return PhaseResult::Return((
                                    TurnOutcomeStatus::Failed,
                                    Some(codewhale_config::persistence::redact_secrets(&format!(
                                        "{e:#}; unsent child checkpoint failed: {error:#}"
                                    ))),
                                ));
                            }
                        },
                        Err(error) => {
                            turn.latch_terminal_error_source(TurnErrorSource::Model);
                            return PhaseResult::Return((
                                TurnOutcomeStatus::Failed,
                                Some(codewhale_config::persistence::redact_secrets(&format!(
                                    "{e:#}; {error:#}"
                                ))),
                            ));
                        }
                        Ok(false) => {}
                    }
                }
                let body_size_rejection = matches!(
                    e.downcast_ref::<LlmError>(),
                    Some(LlmError::InvalidRequest { status: 413, .. })
                );
                let refusal_proven =
                    crate::tools::subagent::engine::provider_request_refusal_proven(&e);
                if refusal_proven
                    && !body_size_rejection
                    && self.rlm_host.is_none()
                    && let Some(rejection) =
                        crate::llm_client::image_count_rejection(&format!("{e:#}").to_lowercase())
                    && let Some(result) = self
                        .recover_image_count_rejection(progress, &stream_request, rejection, &e)
                        .await
                {
                    return result;
                }
                if let Some(waited) = crate::client::stream_open_header_timeout(&e) {
                    let waited = waited.as_secs();
                    if self.rlm_host.is_none()
                        && !self.cancel_token.is_cancelled()
                        && child_job
                            .as_ref()
                            .is_none_or(|job| !job.authority.runtime.cancel_token.is_cancelled())
                        && let Some(attempt) = progress.stream_open_timeout_retry_budget.authorize()
                    {
                        turn.stop_diagnostics.stream_resumes =
                            turn.stop_diagnostics.stream_resumes.saturating_add(1);
                        let limit = progress.stream_open_timeout_retry_budget.limit();
                        let _ = self
                            .send_retry_status(format!(
                                "Retry attempt: stream-open-timeout {attempt}/{limit}; provider sent no response headers in {waited}s; sending the request again"
                            ))
                            .await;
                        codewhale_runtime::logging::warn(format!(
                            "No response headers after {waited}s (retry {attempt}/{limit}); sending the request again"
                        ));
                        return PhaseResult::Retry;
                    }
                    let retried = progress.stream_open_timeout_retry_budget.spent();
                    if retried > 0 {
                        if let Some(LlmError::HeaderTimeout {
                            retried: marked, ..
                        }) = e.downcast_mut::<LlmError>()
                        {
                            *marked = retried;
                        }
                        let _ = self
                            .send_retry_status(format!(
                                "Retry exhaustion: stream-open-timeout stopped after {retried} retries; provider sent no response headers in {waited}s"
                            ))
                            .await;
                    }
                }
                if let Some(recovery) = self.recover_child_request(progress, &e).await {
                    return recovery;
                }
                // Recovery/classification keeps its existing input. Expanding
                // diagnostics must not introduce another model request.
                let message = self.decorate_auth_error_message(e.to_string());
                if refusal_proven
                    && !body_size_rejection
                    && self.rlm_host.is_none()
                    && is_context_length_error_message(&message)
                    && progress.context_recovery_attempts < MAX_CONTEXT_RECOVERY_ATTEMPTS
                    && self
                        .recover_context_overflow(
                            client.as_ref(),
                            stream_request.tools.as_deref(),
                            "provider context-length rejection",
                            turn,
                        )
                        .await
                {
                    progress.context_recovery_attempts =
                        progress.context_recovery_attempts.saturating_add(1);
                    return PhaseResult::Retry;
                }
                if self.cancel_token.is_cancelled() {
                    return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
                }
                if let Some(message) = self.report_context_recovery_failure(turn).await {
                    return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(message)));
                }
                if refusal_proven
                    && !body_size_rejection
                    && self.rlm_host.is_none()
                    && is_image_input_rejection_message(&message)
                    && self.active_route_capabilities.image_input != CapabilityState::Unsupported
                    && !progress.image_rejection_recovered
                    && codewhale_models::image_window::count_request_images(
                        &stream_request.messages,
                    ) > 0
                {
                    return self.resend_without_images(progress).await;
                }
                let display_message = self.decorate_auth_error_message(
                    initial_stream_error_user_message(&self.config.locale_tag, &e),
                );
                let display_message = if self.child_host.is_none()
                    && self.rlm_host.is_none()
                    && stream_request
                        .tools
                        .as_ref()
                        .is_some_and(|tools| !tools.is_empty())
                {
                    crate::llm_client::tool_support::lead_with_next_step(
                        display_message,
                        &e,
                        &stream_request.model,
                        codewhale_localization::resolve_locale(&self.config.locale_tag),
                    )
                } else {
                    display_message
                };
                // Classified from the error's types across its whole
                // context chain, before `e` moves into the envelope: an
                // adapter's outer context must not hide a connect error,
                // and a provider's HTTP rejection must not pass for one
                // because its body text mentions a timeout (#6711).
                let open_transport_failure = crate::client::is_stream_open_transport_failure(&e);
                let unknown_outcome_open_reason =
                    super::streaming::unknown_outcome_open_retry_reason(&e, &message);
                // #6889: read the upstream status before `e` moves, so a 5xx
                // that keeps repeating on this model can be told apart from
                // a transient one below.
                let upstream_status =
                    e.chain()
                        .find_map(|cause| match cause.downcast_ref::<LlmError>() {
                            Some(LlmError::ServerError { status, .. }) => Some(*status),
                            _ => None,
                        });
                let upstream_refusal =
                    e.chain()
                        .find_map(|cause| match cause.downcast_ref::<LlmError>() {
                            Some(LlmError::ServerError {
                                status,
                                retry_after,
                                retry_refused,
                                ..
                            }) if (500..=599).contains(status) => {
                                Some((*status, *retry_after, *retry_refused))
                            }
                            _ => None,
                        });
                let mut envelope =
                    crate::llm_error_envelope::envelope_for_llm_error(e, message.clone());
                if let Some((status, retry_after, retry_refused)) = upstream_refusal
                    && self.rlm_host.is_none()
                    && self.child_host.is_none()
                    && !self.cancel_token.is_cancelled()
                {
                    let policy = self.api_config.retry_policy();
                    let budget = Duration::from_secs(policy.rate_limit.recovery_budget_secs)
                        .min(codewhale_runtime::retry_status::MAX_PROVIDER_PAUSE);
                    let wait_too_long = retry_after.is_some_and(|wait| wait > budget);
                    if !retry_refused
                        && !wait_too_long
                        && let Some(attempt) = progress.stream_server_error_retry_budget.authorize()
                    {
                        let limit = progress.stream_server_error_retry_budget.limit();
                        let delay = crate::llm_client::RetryConfig::from(policy)
                            .delay_for_attempt(attempt.saturating_sub(1))
                            .min(budget)
                            .max(retry_after.unwrap_or_default());
                        turn.stop_diagnostics.stream_resumes =
                            turn.stop_diagnostics.stream_resumes.saturating_add(1);
                        let _ = self
                            .send_retry_status(format!(
                                "Retry attempt: stream-server-error {attempt}/{limit}; upstream answered {status}; waiting {:.1}s before sending the request again",
                                delay.as_secs_f64()
                            ))
                            .await;
                        codewhale_runtime::logging::warn(format!(
                            "Stream request rejected by upstream {status} (attempt {attempt}/{limit}); retrying request: {message}"
                        ));
                        return tokio::select! {
                            biased;
                            () = self.cancel_token.cancelled() => PhaseResult::Return((TurnOutcomeStatus::Interrupted, None)),
                            () = rate_limit::observe_waits(self.turn_heartbeat.clone(), rate_limit::wait(delay)) => PhaseResult::Retry,
                        };
                    }
                    let spent = progress.stream_server_error_retry_budget.spent();
                    if spent > 0 {
                        let _ = self
                            .send_retry_status(format!(
                                "Retry exhaustion: stream-server-error stopped after {spent} retries"
                            ))
                            .await;
                    }
                }
                if self.rlm_host.is_none()
                    && open_transport_failure
                    && !self.cancel_token.is_cancelled()
                    && let Some(attempt) = progress.stream_retry_budget.authorize()
                {
                    turn.stop_diagnostics.stream_resumes =
                        turn.stop_diagnostics.stream_resumes.saturating_add(1);
                    let _ = self.send_retry_status(format!(
                        "Retry attempt: stream-open {attempt}/{}; connection failed before request dispatch",
                        progress.stream_retry_budget.limit()
                    )).await;
                    codewhale_runtime::logging::warn(format!(
                        "Stream failed to open (attempt {attempt}/{}); retrying request: {message}",
                        progress.stream_retry_budget.limit()
                    ));
                    return PhaseResult::Retry;
                }
                if open_transport_failure && progress.stream_retry_budget.spent() > 0 {
                    let _ = self.send_retry_status(format!(
                        "Retry exhaustion: stream-open stopped after {} retries; connection failed before request dispatch",
                        progress.stream_retry_budget.spent()
                    )).await;
                }
                if self.rlm_host.is_none()
                    && self.child_host.is_none()
                    && !self.cancel_token.is_cancelled()
                    && let Some(reason) = unknown_outcome_open_reason
                {
                    if let Some(attempt) = progress.stream_unknown_outcome_retry_budget.authorize()
                    {
                        turn.stop_diagnostics.stream_resumes =
                            turn.stop_diagnostics.stream_resumes.saturating_add(1);
                        let limit = progress.stream_unknown_outcome_retry_budget.limit();
                        let _ = self
                            .send_retry_status(format!(
                                "Retry attempt: stream-unknown-outcome {attempt}/{limit}; {reason}; sending the request again"
                            ))
                            .await;
                        codewhale_runtime::logging::warn(format!(
                            "Stream request failed with unknown outcome (attempt {attempt}/{limit}); {reason}; retrying request: {message}"
                        ));
                        return PhaseResult::Retry;
                    }
                    let retried = progress.stream_unknown_outcome_retry_budget.spent();
                    if retried > 0 {
                        let _ = self
                            .send_retry_status(format!(
                                "Retry exhaustion: stream-unknown-outcome stopped after {retried} retries; {reason}"
                            ))
                            .await;
                    }
                }
                let display_message = if unknown_outcome_open_reason.is_some()
                    && self.rlm_host.is_none()
                    && self.child_host.is_none()
                    && !self.cancel_token.is_cancelled()
                    && progress.stream_unknown_outcome_retry_budget.limit() == 0
                {
                    format!(
                        "{display_message}\n{}",
                        crate::diagnostics_messages::stream_unknown_outcome_retries_off_note(
                            &self.config.locale_tag
                        )
                    )
                } else {
                    display_message
                };
                // #6889: this request is not being re-issued. When the same
                // model has now failed the same way more than once, say so
                // and name the way out; the provider's own text stays first.
                let display_message = match upstream_status {
                    Some(status) => match super::streaming::note_upstream_failure(
                        &mut self.repeated_upstream_failure,
                        &stream_request.model,
                        status,
                    ) {
                        Some(notice) => format!("{display_message}\n{notice}"),
                        None => display_message,
                    },
                    None => {
                        self.repeated_upstream_failure = None;
                        display_message
                    }
                };
                envelope.message = display_message.clone();
                // #6566: no model saw the question. Take it back out of
                // the session before reporting, so the next request does
                // not send it twice and a resumed session does not show
                // it twice; the code tells the host to hand the text back.
                if envelope.category == ErrorCategory::Authentication
                    && let Some(mark) = turn.unanswered_user_message.take()
                {
                    match self.retract_child_unsent_message(mark).await {
                        Ok(true) => {
                            envelope.code =
                                codewhale_error_taxonomy::CREDENTIAL_REJECTED_UNSENT_CODE
                                    .to_string();
                            self.emit_session_updated().await;
                        }
                        Ok(false) => {}
                        Err(error) => {
                            turn.latch_terminal_error_source(TurnErrorSource::Model);
                            return PhaseResult::Return((
                                TurnOutcomeStatus::Failed,
                                Some(format!(
                                    "{display_message}; unsent child checkpoint failed: {error:#}"
                                )),
                            ));
                        }
                    }
                }
                // Terminal stream-open failure after every retry budget is
                // spent: the provider/model transport is the producer.
                progress.turn_error = Some(display_message);
                turn.latch_terminal_error_source(TurnErrorSource::Model);
                if envelope.severity == codewhale_error_taxonomy::ErrorSeverity::Warning {
                    envelope.severity = codewhale_error_taxonomy::ErrorSeverity::Error;
                }
                let _ = self.send_event(Event::error(envelope)).await;
                return PhaseResult::Return((
                    TurnOutcomeStatus::Failed,
                    progress.turn_error.take(),
                ));
            }
        };
        let mut continuation = continued_text::ContinuedText::new(
            &self.session.messages,
            progress.stream_partial_output_retry_budget.spent(),
        );
        let StreamOutcome {
            current_text_raw,
            current_text_visible,
            current_thinking,
            current_thinking_signature,
            current_thinking_state,
            mut completed_thinking,
            server_blocks,
            mut tool_uses,
            usage,
            usage_reported,
            accounting,
            stop_reason,
            refusal_text,
            pending_message_complete,
            last_text_index,
            stream_errors,
            steer_preempted,
            pending_steers,
            stream_start,
            first_token_at,
            first_visible_at,
            request_dispatched_at,
            mut stream_error,
            stream_failure,
            deferred_partial_error,
            deferred_unknown_outcome_error,
        } = self
            .process_continued_stream(
                &mut continuation,
                stream,
                &stream_request,
                request_dispatched_at,
                request_receipt,
            )
            .await;
        if stream_error.is_some() || stream_errors > 0 {
            turn.request_failure = stream_failure;
        }
        self.session.total_usage.record_spend(accounting.as_ref());
        if turn.first_output.is_none() {
            turn.first_output = first_visible_at
                .zip(turn.first_dispatch)
                .map(|(at, start)| at.saturating_duration_since(start));
        }
        self.turn_heartbeat.enter(
            super::turn_heartbeat::TurnPhase::Preparing,
            None,
            Some(super::turn_heartbeat::PREPARING_PHASE_BOUND),
        );
        if let Some(dispatch) = rlm_dispatch.as_mut() {
            dispatch
                .settle(
                    &usage,
                    !steer_preempted && stream_error.is_none() && stream_errors == 0,
                )
                .await;
        }
        if let Some((mut envelope, reason)) = deferred_unknown_outcome_error {
            if !steer_preempted
                && self.rlm_host.is_none()
                && self.child_host.is_none()
                && !self.cancel_token.is_cancelled()
                && let Some(attempt) = progress.stream_unknown_outcome_retry_budget.authorize()
            {
                turn.stop_diagnostics.stream_resumes =
                    turn.stop_diagnostics.stream_resumes.saturating_add(1);
                let limit = progress.stream_unknown_outcome_retry_budget.limit();
                let _ = self
                    .send_retry_status(format!(
                        "Retry attempt: stream-unknown-outcome {attempt}/{limit}; {reason}; sending the request again"
                    ))
                    .await;
                codewhale_runtime::logging::warn(format!(
                    "Provider stream failed before any output (attempt {attempt}/{limit}); {reason}; retrying request"
                ));
                return PhaseResult::Retry;
            }
            let retried = progress.stream_unknown_outcome_retry_budget.spent();
            if !steer_preempted
                && !self.cancel_token.is_cancelled()
                && self.rlm_host.is_none()
                && self.child_host.is_none()
                && retried > 0
            {
                let _ = self
                    .send_retry_status(format!(
                        "Retry exhaustion: stream-unknown-outcome stopped after {retried} retries; {reason}"
                    ))
                    .await;
            }
            if progress.stream_unknown_outcome_retry_budget.limit() == 0
                && !steer_preempted
                && !self.cancel_token.is_cancelled()
                && self.rlm_host.is_none()
                && self.child_host.is_none()
            {
                envelope.message = format!(
                    "{}\n{}",
                    envelope.message,
                    crate::diagnostics_messages::stream_unknown_outcome_retries_off_note(
                        &self.config.locale_tag
                    )
                );
                stream_error = Some(envelope.message.clone());
            }
            let _ = self.send_stream_event(Event::error(envelope)).await;
        }
        let response_stream_failed = steer_preempted || stream_error.is_some();
        let prior_error = progress.turn_error.is_some();
        progress.turn_error = progress.turn_error.take().or(stream_error.clone());
        turn.stop_diagnostics
            .observe_provider_response(stop_reason.as_deref(), tool_uses.len());
        // Counts and terminal metadata only: never log messages, tool
        // arguments, credentials, or raw provider bodies.
        tracing::debug!(
            target: "provider_response_diagnostics",
            model_request = turn.stop_diagnostics.model_requests_started,
            prepared_output_limit_tokens = stream_request.max_tokens,
            finish_reason = ?turn.stop_diagnostics.last_provider_finish_reason,
            reported_usage = usage_reported,
            input_tokens = usage.input_tokens,
            output_tokens = usage.output_tokens,
            cached_input_tokens = ?usage.prompt_cache_hit_tokens,
            reasoning_tokens = ?usage.reasoning_tokens,
            decoded_tool_calls = tool_uses.len(),
            visible_text_chars = current_text_visible.chars().count(),
            "parent model response settled"
        );
        // #6889: a Chat Completions `stop` whose own usage equals the output
        // ceiling this request asked for was cut at that ceiling. From here
        // on it is the `length` stop it should have been, so it takes the
        // one output-limit path below (continue from the partial answer, or
        // fail by name when there is none) instead of passing for a finished
        // answer or being re-requested unchanged. The diagnostics above keep
        // the reason the provider sent.
        let provider_finish_reason = stop_reason.clone();
        let stop_reason = if stop_contradicts_output_ceiling(
            stop_reason.as_deref(),
            usage_reported.then_some(usage.output_tokens),
            stream_request.max_tokens,
        ) {
            codewhale_runtime::logging::warn(format!(
                "Provider reported stop reason `stop`, but its usage shows the whole requested output allowance was used ({} tokens, reasoning tokens: {:?}); treating the response as cut at the output limit.",
                usage.output_tokens, usage.reasoning_tokens
            ));
            Some(OUTPUT_CEILING_STOP_REASON.to_string())
        } else {
            stop_reason
        };
        if let Some(job) = self.child_job() {
            job.record_activation_provider_stop(stop_reason.as_deref(), response_stream_failed);
        }
        // These belong to post-stream response assembly, not stream
        // consumption: blocks are built from the completed stream state,
        // and truncation is derived from its terminal stop reason below.
        let mut content_blocks: Vec<ContentBlock> = Vec::new();
        let mut output_limit_truncated: Option<String> = None;

        // Account for every provider response before deciding whether to
        // retry or accept it. A terminal stop reason followed by a
        // transport error is still a billed, incomplete response; it must
        // not be discarded and re-issued.
        if let Some(dispatch) = child_dispatch.as_mut() {
            dispatch
                .settle(
                    &usage,
                    !response_stream_failed && !self.cancel_token.is_cancelled(),
                )
                .await;
        }
        drop(child_dispatch.take());
        if let Some(job) = child_job.as_ref() {
            job.response_settled(!response_stream_failed);
        }
        turn.add_parent_usage(&usage);
        turn.note_parent_prompt_len(
            self.session.messages.len(),
            crate::compaction::estimate_request_input_tokens(
                &stream_request.messages,
                stream_request.system.as_ref(),
                stream_request.tools.as_deref(),
            ),
        );
        self.session.latest_parent_input_tokens = turn.latest_parent_input_tokens;
        if usage_reported {
            let _ = self
                .send_event(Event::TurnUsage {
                    accounting,
                    max_output_tokens: turn.max_output_tokens.map(|_| stream_request.max_tokens),
                    usage: usage.clone(),
                    duration_ms: u64::try_from(stream_start.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    first_token_ms: first_token_at.map(|at| {
                        u64::try_from(
                            at.saturating_duration_since(request_dispatched_at)
                                .as_millis(),
                        )
                        .unwrap_or(u64::MAX)
                    }),
                    request_ms: Some(
                        u64::try_from(request_dispatched_at.elapsed().as_millis())
                            .unwrap_or(u64::MAX),
                    ),
                    finish_reason: provider_finish_reason,
                })
                .await;
        }

        if steer_preempted {
            self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                .await;
            return self
                .resume_after_model_steer(turn, progress, pending_steers, true)
                .await;
        }

        if response_stream_failed && let Some(state) = self.child_host.as_mut() {
            state.request_stop_reason = Some("request_outcome_unknown");
        }

        if let Some(state) = self.rlm_host.as_mut() {
            state.usage.record_nested_event(serde_json::json!({"run_id": state.run_id, "depth_remaining": match state.mode { rlm_host::RlmMode::Completion => 0, rlm_host::RlmMode::Recursive { depth_remaining } => depth_remaining }, "kind":"code", "content":current_text_visible})).await;
            if is_incomplete_stop_reason(stop_reason.as_deref())
                || stream_error.is_some()
                || stream_errors > 0
                || !tool_uses.is_empty()
            {
                let error = if !tool_uses.is_empty() {
                    "RLM provider emitted a structured tool call outside its pure Python surface"
                        .to_string()
                } else {
                    format!(
                        "Model response incomplete: {}",
                        stream_error
                            .as_deref()
                            .unwrap_or_else(|| stop_reason_detail(stop_reason.as_deref()))
                    )
                };
                self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                    .await;
                // The provider stream produced an unusable response.
                turn.latch_terminal_error_source(TurnErrorSource::Model);
                return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
            }
            // Rejected fragments remain in the interrupted Session/code receipt,
            // but cannot replace the last admitted answer or execute FINAL/REPL.
            state.last_response = current_text_visible.clone();
        }

        // The injected Child transport owns its response grammar, including
        // an explicitly configured Custom wire or an approved replacement.
        let protocol = self
            .child_request_protocol()
            .or_else(|| {
                self.active_route_endpoint
                    .as_ref()
                    .map(|endpoint| endpoint.protocol)
            })
            .unwrap_or(codewhale_config::provider::WireFormat::ChatCompletions);
        // No tool observation or replayable tool history is published before
        // this whole-response admission. Usage and visible text remain real.
        if let Err(error) = crate::client::validate_tool_call_ids_for_protocol(
            protocol,
            tool_uses.iter().map(|tool| tool.id.as_str()),
        ) {
            self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                .await;
            // The model produced tool-call ids the wire protocol cannot admit.
            turn.latch_terminal_error_source(TurnErrorSource::Model);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error.to_string())));
        }

        if self.cancel_token.is_cancelled() {
            let _ = self.send_event(Event::status("Request cancelled")).await;
            self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                .await;
            return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
        }

        let retry_empty_child_output = self.child_host.is_some()
            && self.config.reasoning_only_on_output_limit
            && is_output_limit_stop_reason(stop_reason.as_deref())
            && current_text_visible.trim().is_empty()
            && stream_errors == 0
            && progress.reasoning_only_reprompts < self.config.reasoning_only_max_reprompts
            && should_fail_no_sendable_content(
                tool_uses.is_empty(),
                progress.turn_error.is_none(),
                self.cancel_token.is_cancelled(),
                !pending_steers.is_empty(),
                false,
            );
        if is_incomplete_stop_reason(stop_reason.as_deref()) && !retry_empty_child_output {
            let reason = stop_reason_detail(stop_reason.as_deref());
            if self.child_host.is_none()
                && is_output_limit_stop_reason(stop_reason.as_deref())
                && stream_errors == 0
            {
                // Degrade, don't kill the turn — but only when the stream
                // finished cleanly. A `max_tokens` stop followed by a
                // transport error is a billed incomplete response: charge
                // it and fail closed instead of continuing into a second
                // request. A generation limit on a complete stream is a
                // normal provider outcome, not an unrecoverable error:
                // accept whatever complete tool call or content was
                // produced and continue. The truncation is surfaced as a
                // bounded observation after the partial assistant message
                // is committed (and, for a tool-call response, after the
                // tool result is appended) so the transcript stays
                // well-formed.
                codewhale_runtime::logging::warn(format!(
                    "Model output truncated: provider stop reason `{reason}`; accepting partial response and continuing the turn."
                ));
                output_limit_truncated = Some(reason.to_string());
                // Fall through to the normal content/tool dispatch below.
            } else {
                self.settle_unadmitted_tool_calls(&tool_uses, &incomplete_tool_result(reason))
                    .await;
                if codewhale_models::is_refusal_stop_reason(stop_reason.as_deref()) {
                    let _ = self
                        .send_event(Event::ContentFilterRefusal {
                            reason: reason.to_string(),
                            refusal: refusal_text.clone(),
                        })
                        .await;
                } else {
                    self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                        .await;
                }
                let error = if self.child_host.is_some() {
                    crate::tools::subagent::incomplete_subagent_response_failure(
                        stop_reason.as_deref(),
                    )
                } else {
                    format!(
                        "Model response incomplete: provider stop reason `{reason}`; no complete response or tool call was accepted."
                    )
                };
                codewhale_runtime::logging::warn(&error);
                // The provider stopped without a complete response or accepted
                // tool call.
                turn.latch_terminal_error_source(TurnErrorSource::Model);
                return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
            }
        }

        let recovering = progress.stream_partial_output_retry_budget.spent() > 0
            || progress.stream_unknown_outcome_retry_budget.spent() > 0;
        let mut final_text = current_text_visible.clone();
        if tool_uses.is_empty() && tool_parser::has_tool_call_markers(&current_text_raw) {
            let parsed = tool_parser::parse_tool_calls(&current_text_raw);
            if parsed.tool_calls.len() > super::streaming::MAX_TOOL_CALLS_PER_RESPONSE {
                let envelope = super::streaming::tool_call_limit_error();
                let error = envelope.message.clone();
                turn.stop_diagnostics.last_response_tool_calls_suppressed =
                    Some(parsed.tool_calls.len());
                let _ = self.send_stream_event(Event::error(envelope)).await;
                self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                    .await;
                // The model emitted more calls than the admission gate allows.
                turn.latch_terminal_error_source(TurnErrorSource::Model);
                return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
            }
            final_text = parsed.clean_text;
            for call in parsed.tool_calls {
                tool_uses.push(ToolUseState {
                    execution_id: self.new_tool_execution_id(),
                    id: call.id,
                    name: call.name,
                    input: call.args,
                    caller: None,
                    thought_signature: None,
                    input_buffer: String::new(),
                    input_parse_error: None,
                });
            }
            if let Err(error) = crate::client::validate_tool_call_ids_for_protocol(
                protocol,
                tool_uses.iter().map(|tool| tool.id.as_str()),
            ) {
                self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                    .await;
                turn.latch_terminal_error_source(TurnErrorSource::Model);
                return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error.to_string())));
            }
        }

        // C02-05: the one admission authority for a failed stream. Calls
        // collected before the failure are announced with an explicit
        // not-executed result and never reach planning, approval or a
        // handler; the visible text is kept as an interrupted fragment
        // and no tool_use enters history, so the transcript stays paired.
        if response_stream_failed && !tool_uses.is_empty() {
            let error = progress
                .turn_error
                .clone()
                .unwrap_or_else(|| "provider stream failed".to_string());
            self.settle_unadmitted_tool_calls(
                &tool_uses,
                &stream_failed_tool_result(&summarize_text(&error, 200)),
            )
            .await;
            self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                .await;
            turn.stop_diagnostics.last_response_tool_calls_suppressed = Some(tool_uses.len());
            if let Some(envelope) = deferred_partial_error {
                if !prior_error
                    && self
                        .retry_dropped_step(
                            turn,
                            progress,
                            "the unfinished tool call did not run; asking for the step again",
                        )
                        .await
                {
                    return PhaseResult::Retry;
                }
                let _ = self.send_stream_event(Event::error(envelope)).await;
            }
            // The error (and its paired source, when the producer classified
            // it) was latched where the stream failed.
            if let Some(source) = progress.turn_error_source {
                turn.latch_terminal_error_source(source);
            }
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error)));
        }

        // Schema-directed argument repair uses the spelling dispatch will
        // resolve: a Moonshot minted `_<digit>` wire name normalizes against
        // its unprefixed registry tool's schema. The minted spelling never
        // sits in the catalog — the request path refuses to advertise a mint
        // whose encoded name collides with a catalog sibling — so without
        // this recovery the owner's schema-directed repair would silently
        // not run while the same call under its registry name would.
        let moonshot_wire = matches!(self.api_provider, codewhale_config::ProviderKind::Moonshot);
        for tool in &mut tool_uses {
            let mut repair_name = tool.name.as_str();
            if moonshot_wire
                && !progress
                    .tool_catalog
                    .iter()
                    .any(|candidate| candidate.name.as_str() == repair_name)
                && let Some(unprefixed) = moonshot_digit_led_wire_recovery_name(repair_name)
            {
                repair_name = unprefixed;
            }
            let Some(schema) = progress
                .tool_catalog
                .iter()
                .find(|candidate| candidate.name.as_str() == repair_name)
                .map(|candidate| &candidate.input_schema)
            else {
                continue;
            };
            normalize_schema_json_containers(&mut tool.input, schema);
        }

        if recovering
            && !tool_uses.is_empty()
            && progress.completed_actions.overlaps(
                &tool_uses,
                registry,
                &progress.tool_catalog,
                moonshot_wire,
            )
        {
            let error = "Stopped recovery because the model repeated a tool action that may have run or reused its call ID. No tools from this response ran. Check the earlier result before retrying.";
            self.settle_unadmitted_tool_calls(&tool_uses, &ToolResult {
                content: error.into(),
                success: false,
                metadata: Some(json!({"side_effect_status":"not_started","error_category":"repeated_tool_action"})),
            }).await;
            self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                .await;
            turn.stop_diagnostics.last_response_tool_calls_suppressed = Some(tool_uses.len());
            turn.latch_terminal_error_source(TurnErrorSource::Runtime);
            return PhaseResult::Return((TurnOutcomeStatus::Failed, Some(error.into())));
        }

        for tool in &tool_uses {
            let _ = self
                .send_event(Event::ToolCallStarted {
                    id: tool.execution_id.clone(),
                    model_call: Some(tool.model_call()),
                    name: tool.name.clone(),
                    input: final_tool_input(tool),
                })
                .await;
        }

        // Persist only reasoning the provider actually emitted. Some chat
        // wires require a non-empty `reasoning_content` field when an
        // assistant message carries tool calls; the route serializer adds
        // that compatibility value to the outgoing JSON only. Persisting
        // it here leaked an invented "(reasoning omitted)" block into the
        // transcript and every provider-neutral session replay.
        // `completed_thinking` holds every thinking/redacted block the
        // stream already terminated, in wire order; the guard below keeps
        // a trailing block whose stop event never arrived. Both must
        // survive — Anthropic replays the whole thinking sequence
        // unmodified.
        content_blocks.append(&mut completed_thinking);
        let thinking_is_placeholder_only =
            crate::client::is_reasoning_replay_placeholder(&current_thinking);
        if (!current_thinking.is_empty() && !thinking_is_placeholder_only)
            || current_thinking_state.is_some()
        {
            content_blocks.push(ContentBlock::Thinking {
                thinking: current_thinking.clone(),
                signature: current_thinking_signature.clone(),
                state: current_thinking_state.clone(),
                redacted_data: None,
            });
        }

        // A worker may cooperate with the strategy notice by immediately
        // reporting its blocker. No intervening useful work means that
        // report must not become a false Completed result.
        let fleet_no_progress_report = fleet_report_response
            || tool_uses.is_empty()
                && progress
                    .fleet_denial_guard
                    .as_ref()
                    .is_some_and(FleetDenialGuard::awaiting_strategy_change);

        // A protocol-level tool stop promises a call, unlike ordinary
        // text that merely describes an intended action. Keep that
        // distinction factual; never synthesize a tool or another request.
        if tool_uses.is_empty()
            && !fleet_no_progress_report
            && progress.turn_error.is_none()
            && matches!(stop_reason.as_deref(), Some("tool_calls" | "tool_use"))
        {
            turn.stop_diagnostics.reason = Some(TurnStopReason::ProviderToolCallMissing);
            turn.stop_diagnostics.last_response_tool_calls_suppressed = Some(0);
            self.add_interrupted_assistant_text(continuation.suffix(&current_text_visible))
                .await;
            let reason = stop_reason.as_deref().expect("matched tool stop");
            // The provider promised a tool call and delivered none.
            turn.latch_terminal_error_source(TurnErrorSource::Model);
            return PhaseResult::Return((
                TurnOutcomeStatus::Failed,
                Some(
                    codewhale_localization::tr(
                        codewhale_localization::resolve_locale(&self.config.locale_tag),
                        codewhale_localization::MessageId::ProviderToolCallMissing,
                    )
                    .replace("{reason}", reason),
                ),
            ));
        }

        // A zero-tool turn (plain `exec`) has no tool channel, yet a model
        // can still answer with nothing but a tool call written as text
        // (DeepSeek's DSML). The stream filter strips the markup and leaves
        // at most whitespace, which is not an answer: persisting it would
        // end the run "successfully" on a blank line, and re-requesting
        // only reproduces the call. It is failed once below, by name.
        let zero_tool_text_call = zero_tool_turn
            && tool_uses.is_empty()
            && final_text.trim().is_empty()
            && contains_fake_tool_wrapper(&current_text_raw);
        let repeated_answer = server_blocks.is_empty()
            && continuation.remove_from_answer(&mut final_text)
            && tool_uses.is_empty();
        if !repeated_answer && !final_text.is_empty() && !zero_tool_text_call {
            content_blocks.push(ContentBlock::Text {
                text: final_text,
                cache_control: None,
            });
        }
        content_blocks.extend(server_blocks);
        for tool in &tool_uses {
            content_blocks.push(ContentBlock::ToolUse {
                execution_id: Some(tool.execution_id.clone()),
                id: tool.id.clone(),
                name: tool.name.clone(),
                input: tool.input.clone(),
                caller: tool.caller.clone(),
                thought_signature: tool.thought_signature.clone(),
            });
        }

        if pending_message_complete && !response_stream_failed {
            let index = last_text_index.unwrap_or(0);
            let _ = self.send_event(Event::MessageComplete { index }).await;
        }

        // RLM is a structured tool call (`rlm_query`) handled by the
        // normal tool dispatch path; a ```repl fence in prose is never
        // executed outside an RLM host turn.
        // DeepSeek chat API rejects assistant messages that contain only
        // Keep thinking for UI stream events, but persist only sendable
        // assistant turns in the conversation state.
        let has_sendable_assistant_content = repeated_answer
            || content_blocks.iter().any(|block| match block {
                ContentBlock::Text { text, .. } => !text.trim().is_empty(),
                ContentBlock::ToolUse { .. } => true,
                _ => false,
            });
        let has_provider_reasoning = content_blocks.iter().any(|block| {
            matches!(
                block,
                ContentBlock::Thinking {
                    thinking,
                    state,
                    redacted_data,
                    ..
                } if !thinking.trim().is_empty() || state.is_some() || redacted_data.is_some()
            )
        });

        // Issue #1727: did this turn produce ONLY a reasoning/thinking
        // block — empty content, no tool calls (e.g. gpt-oss via ollama's
        // harmony→OpenAI shim mapping to `reasoning_content`)? We do NOT
        // surface anything here: after this point the same turn can still
        // CONTINUE for pending steers (~below) or sub-agent completions,
        // and emitting now would show a spurious "turn ended" notice right
        // before the turn resumes. Capture the fact and decide later, at
        // the point the turn is certain to be finishing with no sendable
        // content (see the `tool_uses.is_empty()` tail).
        let no_sendable_assistant_content = !has_sendable_assistant_content;

        // Add assistant message to session
        if repeated_answer {
            if !response_stream_failed
                && let Some(previous) = self.session.messages.last_mut()
                && previous.role == Role::InterruptedAssistant
            {
                previous.role = Role::Assistant;
                content_blocks.append(&mut previous.content);
                previous.content = content_blocks;
                self.emit_session_updated().await;
            }
        } else if has_sendable_assistant_content {
            self.add_session_message(Message {
                role: if response_stream_failed {
                    Role::InterruptedAssistant
                } else {
                    Role::Assistant
                },
                content: content_blocks,
            })
            .await;
        }

        if response_stream_failed {
            let Some(envelope) = deferred_partial_error else {
                return PhaseResult::Break;
            };
            if self.cancel_token.is_cancelled() {
                return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
            }
            let detail = if has_sendable_assistant_content {
                "partial output was kept as context; continuing the response"
            } else {
                "no answer had arrived; asking for the step again"
            };
            if !prior_error && self.retry_dropped_step(turn, progress, detail).await {
                return PhaseResult::Retry;
            }
            if self.cancel_token.is_cancelled() {
                return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
            }
            let _ = self.send_stream_event(Event::error(envelope)).await;
            return PhaseResult::Break;
        }

        if stream_errors == 0 && has_sendable_assistant_content {
            progress.child_request_retries = Default::default();
            progress.stream_retry_budget.reset();
            let partial_output_retries = progress.stream_partial_output_retry_budget.spent();
            if partial_output_retries > 0 {
                progress.stream_partial_output_retry_budget.reset();
                let _ = self
                    .send_retry_status(format!(
                        "Retry recovery: stream-partial-output recovered after {partial_output_retries} retries"
                    ))
                    .await;
            }
            let unknown_outcome_retries = progress.stream_unknown_outcome_retry_budget.spent();
            if unknown_outcome_retries > 0 {
                progress.stream_unknown_outcome_retry_budget.reset();
                let _ = self
                    .send_retry_status(format!(
                        "Retry recovery: stream-unknown-outcome recovered after {unknown_outcome_retries} retries"
                    ))
                    .await;
            }
            // Reset per successful step, like its siblings: one gateway blip per
            // step must not exhaust a whole turn's budget before later steps get
            // their share.
            let server_error_retries = progress.stream_server_error_retry_budget.spent();
            if server_error_retries > 0 {
                progress.stream_server_error_retry_budget.reset();
                let _ = self
                    .send_retry_status(format!(
                        "Retry recovery: stream-server-error recovered after {server_error_retries} retries"
                    ))
                    .await;
            }
        }

        PhaseResult::Ready(AcceptedModelStep {
            current_text_visible,
            tool_uses,
            pending_steers,
            output_limit_truncated,
            zero_tool_turn,
            zero_tool_text_call,
            fleet_report_response,
            fleet_no_progress_report,
            has_sendable_assistant_content,
            has_provider_reasoning,
            no_sendable_assistant_content,
            stop_reason,
            stream_errors,
            prepared_output_tokens: stream_request.max_tokens,
        })
    }
    async fn retry_dropped_step(
        &self,
        turn: &mut TurnContext,
        progress: &mut TurnLoopProgress,
        detail: &str,
    ) -> bool {
        if self.cancel_token.is_cancelled() {
            return false;
        }
        let limit = progress.stream_partial_output_retry_budget.limit();
        let Some(attempt) = progress.stream_partial_output_retry_budget.authorize() else {
            let retried = progress.stream_partial_output_retry_budget.spent();
            if retried > 0 {
                let _ = self
                    .send_retry_status(format!(
                        "Retry exhaustion: stream-partial-output stopped after {retried} retries; partial output stays in the conversation"
                    ))
                    .await;
            }
            return false;
        };
        let _ = self
            .send_retry_status(format!(
                "Retry attempt: stream-partial-output {attempt}/{limit}; {detail}"
            ))
            .await;
        if self.cancel_token.is_cancelled() {
            return false;
        }
        turn.stop_diagnostics.stream_resumes =
            turn.stop_diagnostics.stream_resumes.saturating_add(1);
        progress.turn_error = None;
        true
    }

    async fn resume_after_model_steer(
        &mut self,
        turn: &mut TurnContext,
        progress: &mut TurnLoopProgress,
        mut pending_steers: Vec<handle::PendingSteer>,
        request_started: bool,
    ) -> PhaseResult<AcceptedModelStep> {
        while let Some(pending) = self.next_turn_steer() {
            if pending.content.trim().is_empty() {
                continue;
            }
            if pending.replace_pending {
                pending_steers.clear();
            }
            pending_steers.push(pending);
        }
        if self.cancel_token.is_cancelled() {
            return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
        }
        for pending in pending_steers {
            if self.cancel_token.is_cancelled() {
                return PhaseResult::Return((TurnOutcomeStatus::Interrupted, None));
            }
            let (raw_steer, person_text, images) = self.commit_pending_steer_with_intent(pending);
            let steer = raw_steer.trim().to_string();
            self.session
                .working_set
                .observe_user_message(&steer, &self.session.workspace);
            self.add_session_message(self.steer_user_message(steer, images))
                .await;
            if let Some(person_text) = person_text {
                let index = self.session.messages.len().saturating_sub(1);
                self.session.record_person_message(person_text, Some(index));
            }
        }
        if let Some(guard) = progress.fleet_denial_guard.as_mut() {
            guard.reset();
            turn.stop_diagnostics
                .permission_denial_rounds_without_progress = 0;
        }
        progress.turn_error = None;
        progress.turn_error_source = None;
        let _ = self
            .send_event(Event::status("Continuing — queued steer input"))
            .await;
        if request_started {
            turn.next_step();
        }
        PhaseResult::Retry
    }

    async fn resend_without_images(
        &mut self,
        progress: &mut TurnLoopProgress,
    ) -> PhaseResult<AcceptedModelStep> {
        progress.image_rejection_recovered = true;
        // This path tells the user itself; the resend must
        // not announce the same omission a second time.
        progress.image_omission_notified = true;
        self.active_route_capabilities.image_input = CapabilityState::Unsupported;
        codewhale_runtime::logging::warn(format!(
            "model {} rejected image content; resending with images replaced by text",
            self.session.model
        ));
        let status = codewhale_localization::tr(
            codewhale_localization::resolve_locale(&self.config.locale_tag),
            codewhale_localization::MessageId::ImageInputRejectedResent,
        )
        .replace("{model}", &self.session.model);
        let _ = self.send_event(Event::status(status)).await;
        PhaseResult::Retry
    }

    async fn recover_image_count_rejection(
        &mut self,
        progress: &mut TurnLoopProgress,
        request: &codewhale_models::MessageRequest,
        rejection: crate::llm_client::ImageCountRejection,
        error: &anyhow::Error,
    ) -> Option<PhaseResult<AcceptedModelStep>> {
        let sent = codewhale_models::image_window::count_request_images(&request.messages);
        let model = self.session.model.clone();
        let cap = self.learn_image_cap(&model, sent, rejection)?;
        if cap == 0 {
            if self.active_route_capabilities.image_input != CapabilityState::Unsupported
                && !progress.image_rejection_recovered
            {
                return Some(self.resend_without_images(progress).await);
            }
        } else if progress.image_count_recoveries < MAX_IMAGE_COUNT_RECOVERIES {
            progress.image_count_recoveries = progress.image_count_recoveries.saturating_add(1);
            return Some(PhaseResult::Retry);
        }
        let hint = codewhale_localization::tr(
            codewhale_localization::resolve_locale(&self.config.locale_tag),
            codewhale_localization::MessageId::ImageCountRejected,
        )
        .replace("{model}", &model)
        .replace("{count}", &sent.to_string());
        let detail = self.decorate_auth_error_message(initial_stream_error_user_message(
            &self.config.locale_tag,
            error,
        ));
        let display_message = format!("{hint}\n{detail}");
        progress.turn_error = Some(display_message.clone());
        // The provider rejected the request's image count.
        progress.turn_error_source = Some(TurnErrorSource::Model);
        let _ = self
            .send_event(Event::error(
                codewhale_error_taxonomy::ErrorEnvelope::image_count_exceeded(display_message),
            ))
            .await;
        Some(PhaseResult::Return((
            TurnOutcomeStatus::Failed,
            progress.turn_error.take(),
        )))
    }

    async fn recover_child_request(
        &mut self,
        progress: &mut TurnLoopProgress,
        error: &anyhow::Error,
    ) -> Option<PhaseResult<AcceptedModelStep>> {
        use crate::tools::subagent::engine::ChildRequestRecovery;
        let job = self.child_job()?;
        let decision = progress
            .child_request_retries
            .decide(&job.authority.runtime, error)?;
        match decision {
            ChildRequestRecovery::Interrupted {
                checkpoint_reason,
                message,
            } => {
                self.child_host
                    .as_mut()
                    .expect("captured child recovery")
                    .request_stop_reason = Some(checkpoint_reason);
                Some(PhaseResult::Return((
                    TurnOutcomeStatus::Interrupted,
                    Some(
                        job.authority
                            .runtime
                            .client
                            .redact_model_bound_text(&message),
                    ),
                )))
            }
            ChildRequestRecovery::Retry { delay, note } => {
                let _ = self
                    .send_event(Event::status(
                        job.authority.runtime.client.redact_model_bound_text(&note),
                    ))
                    .await;
                if !child_retry_elapsed(
                    self.turn_heartbeat.clone(),
                    &self.cancel_token,
                    &job.authority.runtime.cancel_token,
                    delay,
                )
                .await
                {
                    return Some(PhaseResult::Return((TurnOutcomeStatus::Interrupted, None)));
                }
                progress.turn_error = None;
                progress.turn_error_source = None;
                Some(PhaseResult::Retry)
            }
        }
    }
}

async fn open_with_child_budget<T>(
    limit: Duration,
    opening: impl std::future::Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    rate_limit::active_timeout_total(limit, opening)
        .await
        .unwrap_or_else(|()| Err(anyhow::Error::new(LlmError::Timeout(limit))))
}

async fn child_retry_elapsed(
    heartbeat: Arc<super::turn_heartbeat::TurnHeartbeat>,
    turn: &CancellationToken,
    child: &CancellationToken,
    delay: Duration,
) -> bool {
    tokio::select! {
        biased;
        () = turn.cancelled() => false,
        () = child.cancelled() => false,
        () = rate_limit::observe_waits(heartbeat, rate_limit::wait(delay)) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::super::turn_heartbeat::{TurnHeartbeat, TurnPhase};
    use super::*;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn child_api_budget_skips_a_long_admitted_wait() {
        let limit = Duration::from_secs(30);
        let response = open_with_child_budget(
            limit,
            rate_limit::with_recovery_clock(async {
                rate_limit::new_attempt();
                tokio::time::sleep(Duration::from_secs(10)).await;
                rate_limit::wait(Duration::from_secs(45)).await;
                rate_limit::new_attempt();
                tokio::time::sleep(Duration::from_secs(10)).await;
                Ok("recovered")
            }),
        )
        .await;
        assert_eq!(response.unwrap(), "recovered");
    }

    #[tokio::test(start_paused = true)]
    async fn child_api_budget_does_not_restart_on_a_new_attempt() {
        let limit = Duration::from_secs(30);
        let started = Instant::now();
        let error = open_with_child_budget(
            limit,
            rate_limit::with_recovery_clock(async {
                rate_limit::new_attempt();
                tokio::time::sleep(Duration::from_secs(18)).await;
                rate_limit::wait(Duration::from_secs(45)).await;
                rate_limit::new_attempt();
                tokio::time::sleep(Duration::from_secs(18)).await;
                Ok(())
            }),
        )
        .await
        .expect_err("36s of active work must exceed one 30s child budget");
        assert!(
            matches!(error.downcast_ref::<LlmError>(), Some(LlmError::Timeout(actual)) if *actual == limit)
        );
        assert!((Duration::from_secs(75)..Duration::from_secs(76)).contains(&started.elapsed()));
    }

    #[tokio::test(start_paused = true)]
    async fn child_retry_outlasts_the_first_response_bound_then_restores_it() {
        let heartbeat = TurnHeartbeat::new();
        let turn = CancellationToken::new();
        let worker = CancellationToken::new();
        let bound = Duration::from_secs(45);
        heartbeat.enter(TurnPhase::AwaitingModel, None, Some(bound));
        let retry = child_retry_elapsed(heartbeat.clone(), &turn, &worker, Duration::from_secs(55));
        tokio::pin!(retry);
        assert!(
            tokio::time::timeout(Duration::from_secs(50), retry.as_mut())
                .await
                .is_err()
        );
        assert!(heartbeat.detect_stall_at(Instant::now()).is_none());
        assert!(retry.await);
        assert_eq!(heartbeat.snapshot().bound, Some(bound));
        assert!(
            heartbeat
                .detect_stall_at(Instant::now() + Duration::from_secs(46))
                .is_some()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn child_retry_stops_immediately_on_either_cancellation() {
        for cancel_turn in [true, false] {
            let heartbeat = TurnHeartbeat::new();
            let turn = CancellationToken::new();
            let worker = CancellationToken::new();
            heartbeat.enter(
                TurnPhase::AwaitingModel,
                None,
                Some(Duration::from_secs(45)),
            );
            let start = Instant::now();
            let retry =
                child_retry_elapsed(heartbeat.clone(), &turn, &worker, Duration::from_secs(55));
            tokio::pin!(retry);
            assert!(
                tokio::time::timeout(Duration::from_secs(1), retry.as_mut())
                    .await
                    .is_err()
            );
            let cancel = if cancel_turn { &turn } else { &worker };
            cancel.cancel();
            assert!(!retry.await);
            assert!(!child_retry_elapsed(heartbeat.clone(), &turn, &worker, Duration::ZERO).await);
            assert_eq!(start.elapsed(), Duration::from_secs(1));
            assert!(
                heartbeat
                    .detect_stall_at(Instant::now() + Duration::from_secs(46))
                    .is_some()
            );
        }
    }
}
