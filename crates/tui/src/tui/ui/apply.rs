//! `apply_*` helpers: committing an already-resolved choice to `App`, the
//! engine, and persisted settings.
//!
//! Moved verbatim out of `ui.rs`.

use super::observer_hooks::{
    execute_subagent_observer_hook, subagent_failure_notice,
    surface_observer_hook_submission_failure,
};
use super::task_projection::refresh_active_task_panel;
use super::*;

pub(super) fn apply_approve_auto_review_retry(
    app: &mut App,
    engine_handle: &EngineHandle,
    target: &str,
) {
    match engine_handle.approve_auto_review_retry(target) {
        Ok(grant) => {
            app.mark_auto_review_receipt_approved(&grant.receipt_id);
            let msg = tr(app.ui_locale, MessageId::AutoReviewRetryApprovedStatus)
                .replace("{tool}", &grant.tool_name)
                .replace("{id}", &grant.receipt_id);
            app.add_message(HistoryCell::System {
                content: msg.clone(),
            });
            app.show_command_result(msg, StatusToastLevel::Success);
            app.needs_redraw = true;
        }
        Err(error) => {
            let msg = tr(app.ui_locale, MessageId::AutoReviewRetryFailedStatus)
                .replace("{id}", target)
                .replace("{error}", &error.to_string());
            app.push_status_toast(msg, StatusToastLevel::Warning, Some(8_000));
        }
    }
}

/// Record the model frozen into a child's runtime at spawn time.
///
/// This is child-route evidence, not an inference from the parent session. A
/// later usage envelope may confirm or replace it with the provider's
/// effective route while also adding provider and token facts.
pub(crate) fn record_agent_spawned_route(app: &mut App, agent_id: &str, model: &str) {
    let model = bound_agent_activity_text(
        &codewhale_runtime::safe_label::sanitize_persisted_route_label(model),
    );
    app.agent_progress_meta
        .entry(agent_id.to_string())
        .or_default()
        .resolved_model = Some(model).filter(|model| !model.trim().is_empty());
}

/// Apply the normal spawn status first, then submit its observer event.
/// Submission diagnostics go to the independent toast queue, so they remain
/// visible without replacing the agent's authoritative lifecycle status.
pub(crate) fn apply_agent_spawned_status_and_observer(
    app: &mut App,
    agent_id: &str,
    prompt: &str,
    prompt_summary: &str,
) {
    let label = app.ensure_agent_label(agent_id);
    app.push_status_toast_record(
        StatusToast::new(
            format!(
                "{} · {label} · {}",
                app.tr(MessageId::SubagentsStatusRunning),
                bound_agent_activity_text(prompt_summary)
            ),
            StatusToastLevel::Info,
            Some(4_000),
        )
        .for_event(format!("subagent-start:{agent_id}")),
    );
    if let Err(error) =
        execute_subagent_observer_hook(app, HookEvent::SubagentSpawn, agent_id, "prompt", prompt)
    {
        surface_observer_hook_submission_failure(app, error);
    }
}

/// Completion counterpart to [`apply_agent_spawned_status_and_observer`].
pub(crate) fn apply_agent_complete_status_and_observer(
    app: &mut App,
    agent_id: &str,
    result: &str,
    status: &SubAgentStatus,
) {
    let label = app.agent_display_label(agent_id);
    let level = match status {
        SubAgentStatus::Completed => StatusToastLevel::Success,
        SubAgentStatus::Failed(_) | SubAgentStatus::BudgetExhausted => StatusToastLevel::Error,
        SubAgentStatus::Interrupted(_) | SubAgentStatus::Cancelled => StatusToastLevel::Warning,
        SubAgentStatus::Running => StatusToastLevel::Info,
    };
    let failure = subagent_failure_notice(result);
    let detail = failure.as_deref().unwrap_or(result);
    let message = format!(
        "{} · {label} · {}",
        app.tr(notifications::subagent_terminal_label(status)),
        bound_agent_activity_text(detail)
    );
    if level == StatusToastLevel::Error {
        app.set_sticky_status(message, level, Some(App::STICKY_ERROR_TTL_MS));
    } else {
        app.push_status_toast_record(
            StatusToast::new(message, level, Some(5_000))
                .for_event(format!("subagent-terminal:{agent_id}")),
        );
    }
    if let Err(error) =
        execute_subagent_observer_hook(app, HookEvent::SubagentComplete, agent_id, "result", result)
    {
        surface_observer_hook_submission_failure(app, error);
    }
}

const COORDINATION_LOCK_NOTICE: &str = "coordination-lock";

pub(crate) fn apply_coordination_detail_projection(
    app: &mut App,
    projection: codewhale_engine::tools::subagent::CoordinationDetailProjection,
) {
    let changed = app.coordination_detail.as_ref().is_none_or(|previous| {
        previous.process_lock_held != projection.process_lock_held
            || previous.process_lock_note != projection.process_lock_note
    });
    if changed {
        app.retire_event_notices(COORDINATION_LOCK_NOTICE);
        if !projection.process_lock_held {
            let note = projection.process_lock_note.as_deref().unwrap_or_default();
            let same_process_handover = note
                .starts_with(codewhale_engine::tools::subagent::COORDINATION_SAME_PROCESS_HANDOVER);
            if !same_process_handover {
                let message = if note.starts_with(
                    codewhale_engine::tools::subagent::COORDINATION_LOCK_TIMEOUT_MARKER,
                ) {
                    "Timed out claiming delegated coordination — see Work for the reason."
                } else if note
                    .starts_with("Runtime coordination was opened without its writer lock")
                {
                    "Delegated coordination is read-only — resolve the lock issue and restart this Runtime. Details in Work."
                } else if note
                    .starts_with(codewhale_engine::tools::subagent::SESSION_PRIVATE_COORDINATION)
                {
                    "Sub-agents here keep private state while another Codewhale session uses this folder — see Work."
                } else {
                    "Delegated coordination unavailable — see Work for the reason."
                };
                app.push_status_toast_record(
                    StatusToast::new(message, StatusToastLevel::Info, Some(5_000))
                        .for_event(COORDINATION_LOCK_NOTICE),
                );
            }
        }
    }
    app.needs_redraw |= changed;
    app.coordination_detail = Some(projection);
}

pub(crate) fn apply_alt_4_shortcut(app: &mut App, _modifiers: KeyModifiers) {
    rail_panel_shortcut(app, crate::tui::work_surface::RailPanel::Files);
}

pub(crate) fn apply_alt_0_shortcut(app: &mut App, modifiers: KeyModifiers) {
    // Ctrl+Alt+0 toggles the rail off and back to the default bottom
    // placement. Plain Alt+0 is unbound: it used to select the retired
    // auto-collapse mode.
    if modifiers.contains(KeyModifiers::CONTROL) {
        if app.work_surface.placement == crate::tui::work_surface::WorkSurfacePlacement::Off {
            app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::Bottom;
            app.show_command_result(
                "Workbar: bottom placement".to_string(),
                StatusToastLevel::Info,
            );
        } else {
            app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::Off;
            app.show_command_result("Workbar is off".to_string(), StatusToastLevel::Info);
        }
        app.needs_redraw = true;
    }
}

pub(crate) fn apply_picker_session_rename_to_active_app(
    app: &mut App,
    metadata: codewhale_engine::session_manager::SessionMetadata,
) -> bool {
    if app.current_session_id.as_deref() != Some(metadata.id.as_str()) {
        return false;
    }
    app.adopt_session_mutation(&metadata);
    app.session_title = Some(metadata.title.clone());
    app.current_session_metadata = Some(metadata);
    true
}

/// Translate an `EngineEvent::Error` into UI state updates.
///
/// The engine's `recoverable` flag (mirrored on `ErrorEnvelope`) decides
/// whether an active turn stays live. Only an environment-only authentication
/// failure enables offline queueing here while reopening provider setup.
///
/// `severity` drives transcript color: red for `Error`/`Critical`, amber for
/// `Warning`, dim for `Info`.
pub(crate) fn apply_engine_error_to_app(
    app: &mut App,
    envelope: codewhale_error_taxonomy::ErrorEnvelope,
) {
    let recoverable = envelope.recoverable;
    let message = envelope.message.clone();
    let history_message = envelope.request_transmission.map_or_else(
        || message.clone(),
        |transmission| format!("{message} [{transmission}]"),
    );
    let severity = envelope.severity;
    let turn_was_in_progress =
        app.is_loading || matches!(app.runtime_turn_status.as_deref(), Some("in_progress"));
    // A recoverable error can precede tool decisions in the same turn. Keep
    // routing those events until TurnComplete; marking the UI idle here drops
    // ApprovalRequired and leaves the engine waiting for an invisible decision.
    // An idle or locally cancelled turn must never be reactivated by an error.
    let turn_remains_active =
        recoverable && turn_was_in_progress && !app.suppress_stream_events_until_turn_complete;
    // The engine decides whether the question was taken back out of the
    // session; the host only follows, so the two cannot disagree (#6566).
    let credential_rejected_before_output = turn_was_in_progress
        && envelope.code == codewhale_error_taxonomy::CREDENTIAL_REJECTED_UNSENT_CODE;
    streaming_thinking::finalize_current(app);
    if turn_was_in_progress {
        app.finalize_streaming_assistant_as_interrupted();
        app.finalize_active_cell_as_interrupted();
        if !turn_remains_active {
            app.runtime_turn_status = Some("failed".to_string());
        }
    }
    app.streaming_state.reset();
    app.streaming_message_index = None;
    app.streaming_thinking_active_entry = None;
    // Before the error line lands, so the question's bubble is still the last
    // cell and can come out with it. A draft the person already started in
    // the composer is left alone, and so is the bubble that holds their text.
    let unsent_message = if credential_rejected_before_output && app.input.is_empty() {
        take_back_unsent_submission(app)
    } else {
        None
    };

    // #455 (observer-only): fire `on_error` hooks so operators can
    // page on auth / billing / invalid-request failures without
    // tailing the audit log. Read-only — the hook can react but not
    // suppress the error from reaching the transcript. Fast-path
    // skip when no hooks configured.
    if app
        .hooks
        .has_hooks_for_event(codewhale_config::hooks::HookEvent::OnError)
    {
        let context = app.base_hook_context().with_error(&message);
        if let Err(error) = app.submit_hooks(codewhale_config::hooks::HookEvent::OnError, context) {
            surface_observer_hook_submission_failure(app, error);
        }
    }

    let turn_error_notice = history_message.clone();
    app.add_message(HistoryCell::Error {
        message: history_message,
        severity,
        code: crate::tui::history::normalize_error_code(&envelope.code),
    });
    app.is_loading = turn_remains_active;
    if !turn_remains_active {
        app.dispatch_started_at = None;
    }
    app.turn_error_posted = true;
    app.turn_error_notice = Some(turn_error_notice);
    app.turn_error_cause = Some(
        codewhale_engine::llm_error_envelope::ProviderFailureCause::from_envelope(&envelope, None),
    );
    if credential_rejected_before_output {
        // #6566: the provider refused the key before any model output, so the
        // engine takes the question back out of the session. Give it back to
        // the person with the one next step, instead of an error with no way
        // forward and a message they must retype. The whole message comes
        // back, a skill it invoked included.
        match unsent_message {
            Some(message) => app.restore_unsent_message(message),
            None => {
                app.restore_last_submitted_prompt_if_empty();
            }
        }
        app.add_message(HistoryCell::System {
            content: app.tr(MessageId::AuthRejectedRecovery).into_owned(),
        });
    }
    if matches!(
        envelope.category,
        codewhale_error_taxonomy::ErrorCategory::Authentication
    ) && app.api_key_env_only
    {
        app.offline_mode = true;
        app.onboarding_needs_api_key = true;
        // The key was rejected, not missing: Esc returns to the composer and
        // the picker focuses the configured route, as missing-key recovery
        // does, instead of walking back through first-run screens.
        app.onboarding_missing_key_recovery = true;
        app.onboarding = OnboardingState::Provider;
        let provider = app.api_provider;
        let config_path =
            match codewhale_runtime::config::resolve_load_config_path(app.config_path.clone()) {
                Ok(Some(path)) => path.display().to_string(),
                Ok(None) => "~/.codewhale/config.toml".to_string(),
                Err(error) => error.to_string(),
            };
        let notice = tr(app.ui_locale, MessageId::OnboardApiKeyRejectedEnv)
            .replace("{provider}", provider.as_str())
            .replace("{env}", &provider.provider().env_vars().join(" / "))
            .replace("{path}", &config_path);
        // The setup screen covers the transcript, so it must say why it
        // opened. The log records the reason without the provider's message,
        // which the transcript already carries.
        codewhale_runtime::logging::warn(format!(
            "{} rejected the environment API key; opening provider setup",
            provider.as_str()
        ));
        app.onboarding_key_rejected = Some(notice.clone());
        app.push_status_toast(
            notice,
            StatusToastLevel::Error,
            Some(App::STICKY_ERROR_TTL_MS),
        );
        return;
    }
    if recoverable
        && matches!(
            envelope.category,
            codewhale_error_taxonomy::ErrorCategory::Network
                | codewhale_error_taxonomy::ErrorCategory::RateLimit
                | codewhale_error_taxonomy::ErrorCategory::Timeout
        )
        && app.advance_fallback(message.clone()).is_some()
    {
        let position = app.fallback_chain_position().unwrap_or(0);
        let total = app.fallback_chain_len();
        app.push_status_toast(
            app.tr(MessageId::NotificationProviderFallback)
                .replace("{provider}", app.api_provider.as_str())
                .replace("{position}", &position.to_string())
                .replace("{total}", &total.saturating_sub(1).to_string()),
            StatusToastLevel::Warning,
            Some(8_000),
        );
    }
    // Error is already in the transcript as HistoryCell::Error above;
    // don't emit a redundant notice that would become a sticky
    // toast in the footer — that duplicates the transcript entry.
}

pub(crate) fn apply_message_submit_outcome(
    app: &mut App,
    message: &mut QueuedMessage,
    outcome: codewhale_engine::hooks::MessageSubmitOutcome,
) -> Result<(), String> {
    if let Some(warning) = outcome.warning() {
        app.push_status_toast(warning, StatusToastLevel::Warning, Some(6_000));
    }
    match outcome {
        codewhale_engine::hooks::MessageSubmitOutcome::Unchanged { .. } => Ok(()),
        codewhale_engine::hooks::MessageSubmitOutcome::Replaced { text, .. } => {
            message.apply_submit_rewrite(text);
            Ok(())
        }
        codewhale_engine::hooks::MessageSubmitOutcome::Blocked { reason } => Err(reason),
    }
}

fn visible_goal_as_durable(
    app: &App,
) -> Result<Option<codewhale_engine::session_manager::SessionGoalState>, String> {
    let Some(objective) = app.goal.objective.as_deref() else {
        return Ok(None);
    };
    let elapsed_seconds = app
        .goal
        .started_at
        .map(|started| started.elapsed().as_secs())
        .unwrap_or(app.goal.time_used_seconds)
        .max(app.goal.time_used_seconds);
    codewhale_engine::session_manager::SessionGoalState::from_runtime(&GoalSnapshot {
        objective: Some(objective.to_string()),
        status: app.goal.status.as_str().to_string(),
        token_budget: app.goal.token_budget,
        tokens_used: app.goal.tokens_used,
        time_used_seconds: app.goal.time_used_seconds,
        continuation_count: app.goal.continuation_count,
        elapsed_seconds: Some(elapsed_seconds),
        pause_reason: app.goal.pause_reason,
        ..Default::default()
    })
    .map_err(|error| error.to_string())
}

fn desired_goal_state(
    app: &App,
    intent: &GoalControlIntent,
) -> Result<Option<codewhale_engine::session_manager::SessionGoalState>, String> {
    let mut base = if app.pending_goal_controls.is_empty() {
        match app.last_known_goal_state.clone() {
            Some(goal) => Some(goal),
            None => visible_goal_as_durable(app)?,
        }
    } else {
        // Accepted controls compose over the latest durable target, not the
        // older visible projection that is still waiting on GoalUpdated.
        app.last_known_goal_state.clone()
    };
    match intent {
        GoalControlIntent::SetStatus { clear: true, .. } => Ok(None),
        GoalControlIntent::SetStatus {
            status,
            clear: false,
        } => {
            let goal = base
                .as_mut()
                .ok_or_else(|| "No goal is available for this control.".to_string())?;
            let was_active =
                goal.status == codewhale_engine::session_manager::SessionGoalStatus::Active;
            goal.status = match status {
                GoalStatus::Active => codewhale_engine::session_manager::SessionGoalStatus::Active,
                GoalStatus::Paused => codewhale_engine::session_manager::SessionGoalStatus::Paused,
                GoalStatus::Complete => {
                    codewhale_engine::session_manager::SessionGoalStatus::Complete
                }
                GoalStatus::Blocked => {
                    codewhale_engine::session_manager::SessionGoalStatus::Blocked
                }
            };
            if *status == GoalStatus::Active && !was_active {
                goal.goal_id = Some(uuid::Uuid::new_v4().to_string());
                goal.last_gap_fingerprint = None;
                goal.repeated_gap_count = 0;
                goal.last_gap_pass = None;
            }
            goal.pause_reason = (*status == GoalStatus::Paused)
                .then_some(codewhale_engine::tools::goal::GoalPauseReason::User);
            Ok(base)
        }
        GoalControlIntent::SetObjective {
            objective,
            token_budget,
        } => codewhale_engine::session_manager::SessionGoalState::from_runtime(&GoalSnapshot {
            goal_id: Some(uuid::Uuid::new_v4().to_string()),
            objective: Some(objective.clone()),
            status: GoalStatus::Active.as_str().to_string(),
            token_budget: *token_budget,
            elapsed_seconds: Some(0),
            ..Default::default()
        })
        .map_err(|error| error.to_string()),
    }
}

fn persist_accepted_goal_state(
    app: &mut App,
    desired: Option<&codewhale_engine::session_manager::SessionGoalState>,
) -> Result<(), String> {
    let manager = SessionManager::default_location()
        .map_err(|error| format!("could not open the session store: {error}"))?;
    if app.current_session_id.is_none() {
        let session = build_session_snapshot(app, &manager)?;
        let session_id = session.metadata.id.clone();
        if !super::session_state::try_persist_session(
            app,
            PersistRequest::SaveCheckpoint { session },
        ) {
            return Err("the persistence worker is unavailable".to_string());
        }
        app.set_current_session_id(Some(session_id));
    }
    let session_id = app
        .current_session_id
        .as_deref()
        .ok_or_else(|| "session id is not established".to_string())?;
    manager
        .save_session_goal(session_id, desired)
        .map_err(|error| error.to_string())
}

fn goal_control_op(intent: &GoalControlIntent, goal_id: Option<String>) -> Op {
    match intent {
        GoalControlIntent::SetStatus { status, clear } => Op::SetGoalStatus {
            goal_id,
            status: *status,
            clear: *clear,
        },
        GoalControlIntent::SetObjective {
            objective,
            token_budget,
        } => Op::SetGoalObjective {
            goal_id,
            objective: objective.clone(),
            token_budget: *token_budget,
        },
    }
}

/// Retry accepted goal controls without ever awaiting mailbox capacity on the
/// input loop. FIFO order is retained until each authoritative receipt lands.
pub(crate) fn flush_pending_goal_controls(app: &mut App, engine_handle: &EngineHandle) -> bool {
    for pending in &mut app.pending_goal_controls {
        if pending.dispatched {
            continue;
        }
        if engine_handle
            .try_send(goal_control_op(&pending.intent, pending.goal_id.clone()))
            .is_err()
        {
            return engine_handle.tx_op.is_closed();
        }
        pending.dispatched = true;
    }
    false
}

fn goal_control_matches(
    intent: &GoalControlIntent,
    durable: Option<&codewhale_engine::session_manager::SessionGoalState>,
) -> bool {
    match intent {
        GoalControlIntent::SetStatus { clear: true, .. } => durable.is_none(),
        GoalControlIntent::SetStatus {
            status,
            clear: false,
        } => durable.is_some_and(|goal| {
            goal.status
                == match status {
                    GoalStatus::Active => {
                        codewhale_engine::session_manager::SessionGoalStatus::Active
                    }
                    GoalStatus::Paused => {
                        codewhale_engine::session_manager::SessionGoalStatus::Paused
                    }
                    GoalStatus::Complete => {
                        codewhale_engine::session_manager::SessionGoalStatus::Complete
                    }
                    GoalStatus::Blocked => {
                        codewhale_engine::session_manager::SessionGoalStatus::Blocked
                    }
                }
        }),
        GoalControlIntent::SetObjective {
            objective,
            token_budget,
        } => durable.is_some_and(|goal| {
            goal.objective == *objective
                && goal.status == codewhale_engine::session_manager::SessionGoalStatus::Active
                && goal.token_budget == *token_budget
        }),
    }
}

fn accept_goal_control(app: &mut App, engine_handle: &EngineHandle, intent: GoalControlIntent) {
    let desired = match desired_goal_state(app, &intent) {
        Ok(desired) => desired,
        Err(error) => {
            surface_goal_persistence_failure(app, &error);
            return;
        }
    };
    if let Err(error) = persist_accepted_goal_state(app, desired.as_ref()) {
        surface_goal_persistence_failure(app, &error);
        return;
    }

    if matches!(
        intent,
        GoalControlIntent::SetStatus {
            status: GoalStatus::Complete,
            clear: false
        }
    ) {
        codewhale_runtime::audit::log_sensitive_event(
            "goal.user_completed",
            serde_json::json!({ "accepted": true }),
        );
    }
    app.last_known_goal_state = desired;
    app.pending_goal_controls.push_back(PendingGoalControl {
        goal_id: app
            .last_known_goal_state
            .as_ref()
            .and_then(|goal| goal.goal_id.clone()),
        intent,
        dispatched: false,
    });
    let runtime_closed = flush_pending_goal_controls(app, engine_handle);
    app.add_message(HistoryCell::System {
        content: app.tr(MessageId::GoalControlAccepted).to_string(),
    });
    if runtime_closed {
        app.push_status_toast(
            app.tr(MessageId::GoalControlRuntimeUnavailable).to_string(),
            StatusToastLevel::Warning,
            None,
        );
    }
}

pub(crate) fn apply_goal_snapshot_to_app(app: &mut App, snapshot: &GoalSnapshot) -> bool {
    let durable_goal =
        match codewhale_engine::session_manager::SessionGoalState::from_runtime(snapshot) {
            Ok(goal) => goal,
            Err(error) => {
                tracing::warn!("ignoring invalid runtime goal snapshot: {error}");
                return false;
            }
        };
    let pending_desired = app.last_known_goal_state.clone();
    let matched_pending = app.pending_goal_controls.front().is_some_and(|pending| {
        pending.dispatched
            && pending.goal_id.as_deref().is_none_or(|id| {
                Some(id)
                    == durable_goal
                        .as_ref()
                        .and_then(|goal| goal.goal_id.as_deref())
            })
            && goal_control_matches(&pending.intent, durable_goal.as_ref())
    });
    // Accepted controls own the durable target until their exact revision's
    // receipt arrives. An earlier pass cannot restore pre-resume stall state.
    if !app.pending_goal_controls.is_empty() && !matched_pending {
        return false;
    }
    let durable_changed = app.last_known_goal_state != durable_goal;
    if matched_pending {
        app.pending_goal_controls.pop_front();
    }
    // An explicit engine-side clear is represented by the one canonical empty
    // state emitted by GoalState::snapshot. Require both fields so a malformed
    // objective-less Active/Blocked update cannot erase valid visible state.
    if snapshot.objective.is_none() && snapshot.status.trim() == "none" {
        let changed = app.goal.objective.is_some()
            || app.goal.token_budget.is_some()
            || app.goal.tokens_used != 0
            || app.goal.time_used_seconds != 0
            || app.goal.continuation_count != 0
            || app.goal.started_at.is_some()
            || app.goal.finished_at.is_some()
            || app.goal.status != GoalStatus::default();
        app.goal = crate::tui::app::HostGoalState::default();
        app.last_known_goal_state = if app.pending_goal_controls.is_empty() {
            None
        } else {
            pending_desired
        };
        return changed || matched_pending || durable_changed;
    }

    let Some(objective) = snapshot
        .objective
        .as_deref()
        .map(str::trim)
        .filter(|objective| !objective.is_empty())
    else {
        tracing::warn!(
            "ignoring objective-less runtime goal snapshot with non-clear status: {}",
            snapshot.status
        );
        return false;
    };
    let Some(status) = goal_status_from_snapshot(snapshot) else {
        tracing::warn!("ignoring unknown runtime goal status: {}", snapshot.status);
        return false;
    };
    let verdict = status;
    let objective_changed = app.goal.objective.as_deref() != Some(objective);
    let progress_changed = app.goal.progress != snapshot.progress;
    let changed = objective_changed
        || app.goal.token_budget != snapshot.token_budget
        || app.goal.tokens_used != snapshot.tokens_used
        || app.goal.time_used_seconds != snapshot.time_used_seconds
        || app.goal.continuation_count != snapshot.continuation_count
        || app.goal.pause_reason != snapshot.pause_reason
        || progress_changed
        || app.goal.status != verdict;
    if !changed {
        app.last_known_goal_state = if app.pending_goal_controls.is_empty() {
            durable_goal
        } else {
            pending_desired
        };
        return matched_pending || durable_changed;
    }

    // The runtime introduced a new active objective (the model called
    // `create_goal`, or a restored session carried one): say so once, in one
    // line, so the user knows a persistent goal is now driving turns and how
    // to stop it. `/goal <objective>` sets the objective before this snapshot lands,
    // so a user-declared goal does not repeat its own receipt.
    if objective_changed && verdict == GoalStatus::Active {
        let content = app
            .tr(codewhale_localization::MessageId::GoalReceiptSet)
            .replace("{objective}", objective);
        app.add_message(crate::tui::history::HistoryCell::System { content });
    }
    // A fresh reported-progress receipt reads like the model's own status
    // line: percent with a bar, then the optional now/next lines it wrote.
    // Paused/complete goals keep their last report silent — the lifecycle
    // receipt already spoke — except a yield, whose progress is the stage
    // report the user is handed back with.
    if progress_changed
        && (verdict == GoalStatus::Active
            || snapshot.pause_reason
                == Some(codewhale_engine::tools::goal::GoalPauseReason::Yielded))
        && let Some(progress) = snapshot.progress.as_ref()
    {
        let mut content = app
            .tr(codewhale_localization::MessageId::GoalProgressReceipt)
            .replace("{percent}", &progress.percent.to_string())
            .replace(
                "{bar}",
                &codewhale_engine::tools::goal::goal_progress_bar(progress.percent),
            );
        if let Some(now) = progress.now.as_deref() {
            content.push('\n');
            content.push_str(
                &app.tr(codewhale_localization::MessageId::GoalProgressNow)
                    .replace("{note}", now),
            );
        }
        if let Some(next) = progress.next.as_deref() {
            content.push('\n');
            content.push_str(
                &app.tr(codewhale_localization::MessageId::GoalProgressNext)
                    .replace("{note}", next),
            );
        }
        app.add_message(crate::tui::history::HistoryCell::System { content });
    }
    app.goal.progress = snapshot.progress.clone();
    app.goal.objective = Some(objective.to_string());
    app.goal.token_budget = snapshot.token_budget;
    app.goal.tokens_used = snapshot.tokens_used;
    app.goal.time_used_seconds = snapshot.time_used_seconds;
    app.goal.continuation_count = snapshot.continuation_count;
    app.goal.pause_reason = snapshot.pause_reason;
    app.goal.status = verdict;
    if objective_changed || app.goal.started_at.is_none() {
        let now = Instant::now();
        let elapsed = std::time::Duration::from_secs(snapshot.elapsed_seconds.unwrap_or_default());
        app.goal.started_at = now.checked_sub(elapsed).or(Some(now));
    }
    // Freeze the elapsed timer the first time a goal leaves the active state.
    // Paused (Wounded) goals freeze too — usage snapshots keep arriving while
    // paused, and clearing here would silently un-freeze a timer the user just
    // paused (matching close_hunt, which records the pause instant). Only an
    // explicit resume back to Hunting re-arms the timer.
    match verdict {
        GoalStatus::Complete | GoalStatus::Blocked | GoalStatus::Paused => {
            if app.goal.finished_at.is_none() {
                app.goal.finished_at = Some(Instant::now());
            }
        }
        GoalStatus::Active => app.goal.finished_at = None,
    }
    app.last_known_goal_state = if app.pending_goal_controls.is_empty() {
        durable_goal
    } else {
        pending_desired
    };
    true
}

/// Apply an explicit mode selection from a user shortcut (Alt+A/P/Y).
///
/// Uses `select_mode`, not `set_mode`, so an explicitly chosen mode is also the
/// startup default next launch – matching the permission dial and hotbar paths.
pub(crate) async fn apply_mode_update(
    app: &mut App,
    engine_handle: &EngineHandle,
    mode: AppMode,
) -> bool {
    let outcome = app.select_mode(mode);
    app.report_mode_selection(mode, outcome);
    if outcome.changed_live_state() {
        sync_mode_update(app, engine_handle).await;
        true
    } else {
        false
    }
}

pub(crate) async fn apply_model_and_compaction_update(
    engine_handle: &EngineHandle,
    compaction: codewhale_engine::compaction::CompactionConfig,
    mode: AppMode,
    route_limits: Option<codewhale_config::route::RouteLimits>,
) {
    let _ = engine_handle
        .send(Op::SetModel {
            model: compaction.model.clone(),
            mode,
            route_limits,
        })
        .await;
    let _ = engine_handle
        .send(Op::SetCompaction { config: compaction })
        .await;
}

/// Apply the choice made in the `/model` picker (#39): mutate App state so
/// the next turn uses the new model/effort, push the change to the running
/// engine via `Op::SetModel`/`Op::SetCompaction`, and surface a one-line
/// status describing what changed. Startup persistence is intentionally owned
/// by the picker's explicit Shift+D action in the view-event handler.
// The model/effort transition needs both the previous and next model+effort
// plus the engine, app, and config handles; bundling them into a struct here
// would only obscure a straightforward orchestration step.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn apply_model_picker_choice(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    model: String,
    target_identity: Option<codewhale_runtime::config::ProviderIdentity>,
    effort: codewhale_engine::reasoning_preference::ReasoningEffort,
    previous_model: String,
    previous_effort: codewhale_engine::reasoning_preference::ReasoningEffort,
    save_as_startup_default: bool,
) -> bool {
    app.clear_setup_notice();
    if app.is_loading {
        let message = app.setting_locked_message(
            codewhale_localization::MessageId::SettingSubjectModelAndThinking,
        );
        app.show_route_receipt(message, StatusToastLevel::Warning);
        note_startup_default_not_saved(app, save_as_startup_default);
        return false;
    }
    let Some(target_identity) = target_identity else {
        app.show_route_receipt(
            "The selected model has no admitted provider route.",
            StatusToastLevel::Error,
        );
        note_startup_default_not_saved(app, save_as_startup_default);
        return false;
    };
    if let Err(reason) = config.verify_provider_identity(&target_identity) {
        app.show_route_receipt(reason, StatusToastLevel::Error);
        note_startup_default_not_saved(app, save_as_startup_default);
        return false;
    }
    let target_provider = target_identity.provider;
    let target_key = target_identity.key.to_string();
    let model_is_auto =
        !config.literal_auto_for(&target_identity) && model.trim().eq_ignore_ascii_case("auto");
    let preserve_auto_effort =
        app.reasoning_effort_preference.is_some() || effort != previous_effort;
    if app.admitted_provider_identity().ok() != Some(&target_identity) {
        switch_provider(
            app,
            engine_handle,
            config,
            target_identity.clone(),
            (!model_is_auto).then_some(model.clone()),
        )
        .await;
        if app.api_provider != target_provider
            || app.provider_identity_for_persistence() != target_key
        {
            // The switch was refused (missing credentials, bad route). The
            // live route is still the old one, so persisting it as the startup
            // default would silently pin the route the user just tried to leave.
            note_startup_default_not_saved(app, save_as_startup_default);
            return false;
        }
        if !model_is_auto {
            apply_picker_effort_choice(app, engine_handle, effort, previous_effort).await;
            if save_as_startup_default {
                save_picker_route_as_default(app, config, effort);
            }
            return true;
        }
    }

    let current_identity = match app.admitted_provider_identity().cloned() {
        Ok(identity) => identity,
        Err(reason) => {
            app.show_route_receipt(reason, StatusToastLevel::Error);
            note_startup_default_not_saved(app, save_as_startup_default);
            return false;
        }
    };
    let model_changed = model != previous_model || app.auto_model != model_is_auto;
    let mut resolved_model = model.clone();
    let mut route_base_url = config.active_route_base_url();
    let mut resolved_budget = None;
    if !model_is_auto {
        match codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
            config,
            &current_identity,
            Some(&model),
        ) {
            Ok(resolution) => {
                resolved_model = resolution.candidate.wire_model_id().as_str().to_string();
                route_base_url = resolution.candidate.endpoint().base_url.clone();
                if model_changed {
                    resolved_budget =
                        Some((resolution.candidate.limits(), resolution.context_window));
                }
            }
            Err(reason) => {
                app.show_route_receipt(reason, StatusToastLevel::Error);
                note_startup_default_not_saved(app, save_as_startup_default);
                return false;
            }
        }
    }

    let effective_effort = if model_is_auto {
        effort
    } else {
        effort.normalize_for_route_identity(
            app.api_provider,
            current_identity.key.as_str(),
            &route_base_url,
            &resolved_model,
        )
    };
    let effort_changed = effort != previous_effort;

    if model_changed {
        app.set_model_selection(resolved_model.clone());
        app.set_active_context_window_override(config, &current_identity);
        if let Some((limits, context_window)) = resolved_budget {
            app.set_active_route_resolution(route_base_url.clone(), limits, context_window);
        } else {
            app.active_route_limits = app.context_window_override_limits();
            app.active_route_base_url = route_base_url.clone();
            app.active_context_window_source = app.active_context_window.map_or(
                codewhale_engine::route_runtime::ContextWindowSource::Fallback,
                |window| window.source,
            );
        }
        let provider_identity = app.provider_identity_for_persistence().to_string();
        app.provider_models
            .insert(provider_identity.clone(), resolved_model.clone());
        app.note_route_used(&provider_identity, &resolved_model);
        app.clear_model_scoped_telemetry();
    }
    let preference_changed = if model_is_auto && !preserve_auto_effort {
        app.reasoning_effort_preference.take().is_some()
    } else {
        let changed = app.reasoning_effort_preference != Some(effort);
        app.reasoning_effort_preference = Some(effort);
        changed
    };
    let live_effort_changed = effective_effort != app.reasoning_effort;
    if preference_changed || effort_changed {
        let chosen = app
            .reasoning_effort_preference
            .map_or("default", |e| e.as_setting());
        app.session_setting_overrides
            .insert("reasoning_effort".into(), chosen.into());
    }
    if !model_is_auto || preserve_auto_effort {
        app.reasoning_effort = effective_effort;
    } else {
        app.reasoning_effort = ReasoningEffort::Auto;
    }
    if live_effort_changed || preference_changed {
        app.invalidate_route_receipts_for_reasoning_change();
    }
    if model_changed || live_effort_changed || preference_changed {
        app.update_model_compaction_budget();
        maybe_warn_context_pressure(app);
    }

    // A model pick is session-local by default. Keep the exact live route in
    // memory and offer an explicit save decision; only Shift+D in the picker
    // writes a startup default.
    let route_provider = app.provider_identity_for_persistence().to_string();
    app.note_session_route_change(&route_provider, &resolved_model);

    if model_changed {
        apply_model_and_compaction_update(
            engine_handle,
            app.compaction_config(),
            app.mode,
            app.active_route_limits,
        )
        .await;
    }

    let model_summary = if model_is_auto {
        "auto (per-turn model)".to_string()
    } else {
        resolved_model.clone()
    };
    let previous_effort_summary = previous_effort.display_label_for_provider(app.api_provider);
    let applied_effort = app.reasoning_effort;
    let effort_summary = if applied_effort == ReasoningEffort::Auto {
        "auto (per-turn thinking)".to_string()
    } else {
        applied_effort
            .display_label_for_provider(app.api_provider)
            .to_string()
    };

    let summary = match (model_changed, effort_changed) {
        (true, true) => format!(
            "Model: {previous_model} → {model_summary} · thinking: {previous_effort_summary} → {effort_summary}"
        ),
        (true, false) => {
            format!("Model: {previous_model} → {model_summary} · thinking {effort_summary}")
        }
        (false, true) => format!(
            "Thinking: {previous_effort_summary} → {effort_summary} · model {model_summary}"
        ),
        (false, false) => {
            format!("Model unchanged: {model_summary} · thinking {effort_summary}")
        }
    };
    app.show_route_receipt(summary, StatusToastLevel::Info);
    // Setup progress records that a concrete route was selected successfully;
    // it is a local receipt, not a claim that the route became the default.
    if model_changed || !model_is_auto {
        record_provider_model_setup_progress(app, config);
    }
    if save_as_startup_default {
        save_picker_route_as_default(app, config, effort);
    }
    true
}

fn save_picker_route_as_default(app: &mut App, config: &Config, effort: ReasoningEffort) {
    use codewhale_localization::MessageId;
    if config.project_model.as_deref() == Some(app.model.as_str()) {
        app.finish_route_step(
            app.tr(MessageId::ProjectModelNotSavedAsDefault)
                .replace("{model}", &app.model),
            StatusToastLevel::Warning,
        );
        return;
    }
    let (mut receipt, mut level) = match app.try_save_live_route_as_startup_default() {
        Ok(receipt) => (receipt, StatusToastLevel::Success),
        Err(err) => (
            app.tr(MessageId::RouteSaveFailed)
                .replace("{error}", &err.to_string()),
            StatusToastLevel::Error,
        ),
    };
    if let Err(error) = app.startup_defaults.apply_blocking(
        crate::tui::startup_defaults::StartupDefaults::reasoning_effort(effort.as_setting()),
    ) {
        level = StatusToastLevel::Error;
        receipt.push_str(" · ");
        receipt.push_str(
            &app.tr(MessageId::StartupDefaultNotSaved)
                .replace("{setting}", &app.tr(MessageId::SettingSubjectThinking))
                .replace("{error}", &error.to_string()),
        );
    } else {
        app.session_setting_overrides.remove("reasoning_effort");
        app.fleet_reasoning_applied = false;
    }
    if let Some(project_model) = config.project_model.as_deref() {
        receipt.push_str(" · ");
        receipt.push_str(
            &app.tr(MessageId::ProjectConfigStillPinsModel)
                .replace("{model}", project_model),
        );
    }
    app.finish_route_step(receipt, level);
}

pub(crate) async fn apply_picker_effort_choice(
    app: &mut App,
    engine_handle: &EngineHandle,
    effort: ReasoningEffort,
    previous_effort: ReasoningEffort,
) {
    if app
        .reject_setting_change_while_busy(codewhale_localization::MessageId::SettingSubjectThinking)
    {
        return;
    }
    let effective_effort = if app.auto_model {
        effort
    } else {
        effort.normalize_for_route(app.api_provider, &app.active_route_base_url, &app.model)
    };
    let live_changed = effective_effort != app.reasoning_effort;
    let preference_changed = app.reasoning_effort_preference != Some(effort);
    let selection_changed = effort != previous_effort || live_changed;
    app.session_setting_overrides
        .insert("reasoning_effort".into(), effort.as_setting().into());

    if live_changed || preference_changed {
        app.reasoning_effort = effective_effort;
        app.reasoning_effort_preference = Some(effort);
    }
    if selection_changed {
        app.invalidate_route_receipts_for_reasoning_change();
        app.update_model_compaction_budget();
    }

    if live_changed {
        apply_model_and_compaction_update(
            engine_handle,
            app.compaction_config(),
            app.mode,
            app.active_route_limits,
        )
        .await;
    }

    let summary = if selection_changed {
        format!(
            "Thinking: {} → {} · model {}",
            previous_effort.display_label_for_provider(app.api_provider),
            effort.display_label_for_provider(app.api_provider),
            app.model_display_label()
        )
    } else {
        format!(
            "Thinking unchanged: {} · model {}",
            effort.display_label_for_provider(app.api_provider),
            app.model_display_label()
        )
    };
    app.finish_route_step(summary, StatusToastLevel::Info);
}

pub(crate) async fn apply_provider_fallback_switch(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    rollback: ProviderFallbackRollback,
) {
    let ProviderFallbackRollback {
        identity: previous_identity,
        chain: previous_chain,
    } = rollback;
    let previous_provider = previous_identity.provider;
    let target = app.api_provider;
    let previous_model = app.model.clone();

    let target_capture = match app.admitted_provider_identity().cloned() {
        Ok(identity) => identity,
        Err(reason) => {
            app.set_provider_identity_record(previous_identity);
            app.provider_chain = previous_chain;
            app.show_route_receipt(reason, StatusToastLevel::Error);
            return;
        }
    };
    let resolved_route = match resolve_runtime_route_for_identity(config, &target_capture, None) {
        Ok(route) => route,
        Err(reason) => {
            app.set_provider_identity_record(previous_identity.clone());
            app.provider_chain = previous_chain.clone();
            app.last_fallback_reason = Some(format!(
                "Fallback provider {} route was rejected: {reason}",
                target.as_str()
            ));
            app.show_route_receipt(
                format!(
                    "Fallback provider {} rejected; provider remains {}.",
                    target.as_str(),
                    previous_provider.as_str()
                ),
                StatusToastLevel::Error,
            );
            return;
        }
    };
    let engine_route = resolved_route.clone();
    let target_identity = resolved_route.identity.clone();
    let resolved_endpoint = resolved_route.candidate.endpoint().base_url.clone();
    let next_config = resolved_route.config;
    let new_model = resolved_route.model;
    let context_window = resolved_route.context_window;

    if let Err(err) = CodewhaleClient::from_candidate(&next_config, &resolved_route.candidate) {
        app.set_provider_identity_record(previous_identity);
        app.provider_chain = previous_chain;
        app.last_fallback_reason = Some(format!(
            "Fallback provider {} was unavailable: {err}",
            target.as_str()
        ));
        app.show_route_receipt(
            format!(
                "Fallback provider {} unavailable; provider remains {}.",
                target.as_str(),
                previous_provider.as_str()
            ),
            StatusToastLevel::Error,
        );
        return;
    }
    *config = *next_config;
    app.refresh_notification_settings(config);
    app.set_provider_identity_record(target_identity.clone());
    app.billing_presentation = codewhale_engine::route_billing::for_route(config, &target_identity);

    let new_base_url = resolved_endpoint;
    let new_endpoint = display_base_url_host(&new_base_url);
    let cache_scope_changed = previous_provider != target || previous_model != new_model;
    app.model_ids_passthrough = config.model_ids_pass_through();
    app.set_model_selection(new_model.clone());
    app.apply_provider_switch_reasoning_effort(target, &new_base_url, None);
    app.set_active_context_window_override(config, &target_identity);
    app.set_active_route_resolution(
        new_base_url.clone(),
        resolved_route.candidate.limits(),
        context_window,
    );
    app.update_model_compaction_budget();
    if cache_scope_changed {
        app.clear_model_scoped_telemetry();
    } else {
        app.session.last_prompt_tokens = None;
        app.session.last_completion_tokens = None;
    }
    maybe_warn_context_pressure(app);

    let _ = engine_handle
        .send(Op::SetRoute {
            route: Box::new(engine_route),
            mode: app.mode,
        })
        .await;
    let _ = engine_handle
        .send(Op::SetCompaction {
            config: app.compaction_config(),
        })
        .await;

    app.add_message(HistoryCell::System {
        content: format!(
            "Provider fallback: {} -> {}\nModel: {} -> {}\nEndpoint: {}",
            previous_provider.as_str(),
            target.as_str(),
            previous_model,
            new_model,
            new_endpoint
        ),
    });
    app.show_route_receipt(
        format!(
            "Fallback provider: {} via {}",
            target.as_str(),
            new_endpoint
        ),
        StatusToastLevel::Warning,
    );
}

pub(super) fn reject_inline_inference_while_runtime_chat_owns_run(
    app: &mut App,
    result: &commands::CommandResult,
) -> bool {
    let blocked_inline_inference = matches!(
        result.action.as_ref(),
        Some(AppAction::VoiceCapture | AppAction::CacheWarmup)
    ) && app.remote_control.runtime_chat_blocks_local_dispatch();
    if !blocked_inline_inference {
        return false;
    }
    if matches!(result.action.as_ref(), Some(AppAction::VoiceCapture)) {
        // `/voice` toggles this before returning the action. Restore the state
        // so a retry after relay settlement starts capture rather than merely
        // toggling the stale flag off.
        app.voice_enabled = false;
    }
    let notice = app
        .tr(MessageId::SettingLockedDuringTurn)
        .replace("{setting}", "Codewhale Runtime");
    app.push_status_toast(notice, crate::tui::app::StatusToastLevel::Info, Some(6_000));
    true
}

pub(crate) fn apply_notification_update(
    app: &mut App,
    config: &mut Config,
    update: codewhale_config::notifications::NotificationConfigUpdate,
) -> Result<()> {
    let mut notifications = config.notifications_config();
    let setting = update.setting();
    notifications.apply_update(update).map_err(|_| {
        anyhow::anyhow!(
            app.tr(MessageId::ConfigCommandInvalidValue)
                .replace("{key}", &format!("notifications.{}", setting.key()))
                .replace("{value}", &app.tr(MessageId::ConfigUnavailable))
                .replace("{choices}", setting.choices())
        )
    })?;
    config.notifications = Some(notifications);
    app.refresh_notification_settings(config);
    Ok(())
}

pub(super) enum ConversationRewind {
    Command(codewhale_command_contract::facets::SessionSyncPayload),
    Backtrack(usize),
    FileRange(usize),
}

/// Roll back only this idle Engine conversation, then require a durability
/// receipt before a retry can reach inference. A save failure leaves the
/// acknowledged undo visible, reports the error, and sends no replacement turn.
pub(super) async fn apply_conversation_undo(
    app: &mut App,
    engine: &EngineHandle,
    target: ConversationRewind,
) -> Result<Option<anyhow::Error>> {
    anyhow::ensure!(
        !app.is_loading
            && !app.dispatch_in_flight
            && !app.remote_control.runtime_chat_blocks_local_dispatch(),
        "wait for the active turn to finish before undoing its conversation"
    );
    let control = codewhale_engine::core::ops::SessionControlId::new();
    let captured_source = app.session_write_receipt.clone();
    let captured_owner = app.session_write_owner.clone();
    let backtrack = !matches!(target, ConversationRewind::Command(_));
    let before = if backtrack {
        let (tx, receive) = tokio::sync::oneshot::channel();
        engine.try_send(Op::GetSessionSnapshot {
            tx: Arc::new(std::sync::Mutex::new(Some(tx))),
        })?;
        receive.await?
    } else {
        engine.get_session_snapshot().await?
    };
    let before_prompt =
        codewhale_engine::compaction::strip_compaction_summaries(before.system_prompt.as_ref());
    let changed = || {
        app.tr(MessageId::ConversationChangedBeforeUndo)
            .into_owned()
    };
    anyhow::ensure!(
        app.current_session_id
            .as_deref()
            .is_none_or(|id| id == before.session_id)
            && app.workspace == before.workspace
            && app.model == before.model
            && before.mode == app.mode.as_setting()
            && codewhale_engine::compaction::strip_compaction_summaries(app.system_prompt.as_ref())
                == before_prompt
            && before.messages.as_slice() == app.api_messages.as_slice()
            && captured_owner
                .as_ref()
                .zip(before.source.as_ref())
                .is_some_and(|(owner, source)| owner.matches_source(source)),
        "{}",
        changed()
    );
    let (messages, backtrack_depth) = match target {
        ConversationRewind::Command(sync) => {
            anyhow::ensure!(
                sync.session_id == app.current_session_id
                    && sync.workspace == before.workspace
                    && sync.model == before.model
                    && codewhale_engine::compaction::strip_compaction_summaries(
                        sync.system_prompt.as_ref()
                    ) == before_prompt,
                "{}",
                changed()
            );
            (sync.messages, None)
        }
        ConversationRewind::Backtrack(depth) | ConversationRewind::FileRange(depth) => {
            let cut =
                backtrack_api_cut_index(app, depth).ok_or_else(|| anyhow::anyhow!(changed()))?;
            (app.api_messages[..cut].to_vec(), Some(depth))
        }
    };
    anyhow::ensure!(
        messages.len() < before.messages.len() && before.messages.starts_with(&messages),
        "{}",
        changed()
    );
    let id = before.session_id.clone();
    // A live rewind retains the checkpoint already owned by these messages.
    // The Engine alone restores it and invalidates dependent caches.
    let expected =
        codewhale_engine::runtime_handoff::project_owned_messages_for_restore(messages.clone());
    let (tx, receive) = tokio::sync::oneshot::channel();
    let rewind = Op::RewindConversation {
        control: control.clone(),
        expected: Box::new(before),
        messages,
        tx,
    };
    if backtrack {
        engine.try_send(rewind)?;
    } else {
        engine.send(rewind).await?;
    }
    // This receipt comes from the same Engine operation that compares and
    // installs history. A queued update between preflight and rewind refuses.
    let installed = receive.await?.ok_or_else(|| {
        anyhow::anyhow!(
            app.tr(MessageId::ConversationChangedBeforeUndo)
                .into_owned()
        )
    })?;
    anyhow::ensure!(
        installed.session_id == id
            && installed.messages == expected
            && installed.source.as_ref()
                == Some(
                    &codewhale_engine::core::ops::SessionSnapshotSource::control(control.clone())
                ),
        "the Engine did not acknowledge the conversation rollback"
    );
    if let Some(depth) = backtrack_depth {
        apply_backtrack(app, depth);
    } else {
        while !app.history.is_empty() {
            let last_is_user = matches!(app.history.last(), Some(HistoryCell::User { .. }));
            app.pop_history();
            if last_is_user {
                break;
            }
        }
    }
    app.session_write_owner =
        Some(codewhale_engine::session_manager::SessionWriteOwner::Control(control));
    app.session_write_receipt = captured_source;
    let previous_had_messages = !app.api_messages.is_empty();
    let has_journal_entries = !app.session_journal.entries.is_empty();
    let rollback_empty = installed.messages.is_empty();
    let exact = app.set_api_messages(Arc::new(installed.messages));
    if previous_had_messages || has_journal_entries {
        if rollback_empty {
            app.window_reroot_cause = Some("rollback_to_empty");
        } else if exact == 0 {
            app.window_reroot_cause = Some("rollback");
        }
    }
    maybe_warn_context_pressure(app);
    app.set_current_session_id(Some(id));
    app.tool_cells.clear();
    app.tool_details_by_cell.clear();
    app.exploring_entries.clear();
    app.ignored_tool_calls.clear();
    app.mark_history_updated();
    let persistence = async {
        #[cfg(test)]
        let env_scope = crate::test_support::env_scope_ticket();
        let manager = tokio::task::spawn_blocking(move || {
            #[cfg(test)]
            let _env_scope = crate::test_support::join_env_scope(env_scope);
            SessionManager::default_location()
        })
        .await??;
        let session = build_session_snapshot(app, &manager).map_err(anyhow::Error::msg)?;
        let projection = saved_work_projection(app, &session);
        anyhow::ensure!(
            super::session_state::try_persist_session(
                app,
                PersistRequest::CompletedCommit { session }
            ),
            "the session persistence worker is unavailable"
        );
        let (reply, receive) = tokio::sync::oneshot::channel();
        anyhow::ensure!(
            persistence_actor::try_persist(PersistRequest::FlushAndReport { reply }),
            "could not request the session save receipt"
        );
        let report = receive.await?;
        anyhow::ensure!(
            report.failures.is_empty(),
            "the session save failed: {:?}",
            report.failures
        );
        if publish_saved_work_projection(app, &projection)
            .await
            .map_err(anyhow::Error::msg)?
            .is_pending()
        {
            app.surface_work_projection_pending();
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    Ok(persistence.err())
}

pub(super) async fn apply_range_undo(
    terminal: &mut AppTerminal,
    app: &mut App,
    engine: &EngineHandle,
    config: &Config,
    depth: usize,
) -> Result<()> {
    anyhow::ensure!(
        !app.is_loading
            && !app.is_compacting
            && !app.dispatch_in_flight
            && !app.remote_control.runtime_chat_blocks_local_dispatch(),
        "Wait for all active work in this workspace to finish; nothing was undone."
    );
    let restore_guard = app
        .remote_control
        .workspace_restore_guard(&app.workspace)
        .await
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        engine.get_subagent_settlement().await?.is_settled(),
        "Wait for delegated work to settle; nothing was undone."
    );
    anyhow::ensure!(
        app.goal.objective.is_none()
            || app.goal.status != codewhale_engine::tools::goal::GoalStatus::Active,
        "Pause the active goal before undoing workspace files; nothing was undone."
    );
    if let Some(shells) = app.runtime_services.shell_manager.clone() {
        let session_id = app.current_session_id.clone().unwrap_or_default();
        let running = tokio::task::spawn_blocking(move || {
            shells
                .lock()
                .map(|mut manager| {
                    let running = manager.list_jobs().iter().any(|job| {
                        job.status == codewhale_engine::tools::shell::ShellStatus::Running
                    });
                    running || manager.may_have_undelivered_completion_for_session(&session_id)
                })
                .map_err(|_| anyhow::anyhow!("Shell tracking is unavailable; nothing was undone."))
        })
        .await??;
        anyhow::ensure!(
            !running,
            "Wait for background shell work and pending completion receipts to settle before undoing files; nothing was undone."
        );
    }
    let cut = backtrack_api_cut_index(app, depth).ok_or_else(|| {
        anyhow::anyhow!(
            "The selected request no longer matches the conversation; nothing was undone."
        )
    })?;
    let before = engine.get_session_snapshot().await?;
    anyhow::ensure!(
        before.messages == *app.api_messages
            && before.workspace == app.workspace
            && before.model == app.model
            && before.mode == app.mode.as_setting()
            && codewhale_engine::compaction::strip_compaction_summaries(
                before.system_prompt.as_ref()
            ) == codewhale_engine::compaction::strip_compaction_summaries(
                app.system_prompt.as_ref()
            )
            && app.current_session_id.as_deref() == Some(before.session_id.as_str()),
        "The conversation changed before undo; nothing was undone."
    );
    if app.view_stack.top_kind() == Some(ModalKind::LiveTranscript) {
        app.view_stack.pop();
    }
    let progress = format!("Checking restore points for {} requests…", depth + 1);

    app.push_status_toast_record(
        StatusToast::new(progress, StatusToastLevel::Info, Some(4_000)).for_command_receipt(),
    );
    draw_app_frame_inner(terminal, app, config, FrameRepaint::Diff)?;
    let input = commands::undo_range_input(app, cut)?;
    #[cfg(test)]
    let env_scope = crate::test_support::env_scope_ticket();
    let plan = tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _env_scope = crate::test_support::join_env_scope(env_scope);
        commands::plan_undo_range(input)
    })
    .await??;
    let undone_turn_seqs = plan.undone_turn_seqs.clone();
    anyhow::ensure!(
        engine.get_session_snapshot().await? == before,
        "The conversation changed during undo preparation; nothing was undone."
    );
    let progress = format!("Restoring workspace files for {} requests…", depth + 1);

    app.push_status_toast_record(
        StatusToast::new(progress, StatusToastLevel::Info, Some(4_000)).for_command_receipt(),
    );
    draw_app_frame_inner(terminal, app, config, FrameRepaint::Diff)?;
    #[cfg(test)]
    let env_scope = crate::test_support::env_scope_ticket();
    let (restored, _restore_guard) = tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _env_scope = crate::test_support::join_env_scope(env_scope);
        (commands::restore_undo_range(plan), restore_guard)
    })
    .await?;
    let summary = restored?;
    let removed_delegated_writes: Vec<((String, u64), std::collections::BTreeSet<String>)> =
        if let Some(session_id) = app.current_session_id.as_deref() {
            undone_turn_seqs
                .iter()
                .filter_map(|seq| {
                    let key = (session_id.to_string(), *seq);
                    app.delegated_writes.remove(&key).map(|paths| (key, paths))
                })
                .collect()
        } else {
            Vec::new()
        };
    let progress = format!("Saving conversation rewind for {} requests…", depth + 1);

    app.push_status_toast_record(
        StatusToast::new(progress, StatusToastLevel::Info, Some(4_000)).for_command_receipt(),
    );
    let _ = draw_app_frame_inner(terminal, app, config, FrameRepaint::Diff);
    match apply_conversation_undo(app, engine, ConversationRewind::FileRange(depth)).await {
        Ok(None) => {
            let message = format!("Undid {} request(s). {summary}", depth + 1);
            app.add_message(HistoryCell::System {
                content: message.clone(),
            });

            app.push_status_toast_record(
                StatusToast::new(message, StatusToastLevel::Success, Some(4_000))
                    .for_command_receipt(),
            );
            app.needs_redraw = true;
            Ok(())
        }
        Ok(Some(error)) => anyhow::bail!(
            "{summary} Conversation rewound, but could not be saved: {error:#}. The pre-restore safety snapshot retains the former workspace files."
        ),
        Err(error) => {
            app.delegated_writes.extend(removed_delegated_writes);
            anyhow::bail!(
                "{summary} Conversation rewind failed: {error:#}. The original conversation and pre-restore safety snapshot retain recovery evidence."
            )
        }
    }
}

// The event loop awaits this dispatcher at several call sites. In debug
// builds, embedding its entire state machine at each site gives the caller
// separate large stack slots even though only one action runs at a time.
// Construct it here so callers carry one pointer, as modal dispatch already does.
pub(crate) fn apply_command_result<'a>(
    terminal: &'a mut AppTerminal,
    app: &'a mut App,
    engine_handle: &'a mut EngineHandle,
    config: &'a mut Config,
    result: commands::CommandResult,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + 'a>> {
    Box::pin(async move {
        let outcome =
            apply_command_result_inner(terminal, app, engine_handle, config, result).await;
        // A save the command made may have moved legacy top-level `base_url` /
        // `api_key` into their provider tables (#6394); say so once.
        for notice in codewhale_config::legacy_root::take_notices() {
            app.push_status_toast(notice, StatusToastLevel::Info, Some(10_000));
        }
        outcome
    })
}

async fn apply_command_result_inner(
    terminal: &mut AppTerminal,
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    result: commands::CommandResult,
) -> Result<bool> {
    // Read the slot for this dispatch. Only the task actions below consume it,
    // and they each report their own failure, so a host between managers
    // (`None`) must not swallow an unrelated command such as `/quit`. A switch
    // cannot land between these reads and their use: the dispatcher owns the
    // command result being applied.
    let task_manager = app.task_manager();
    if app.pending_fresh_session.is_some()
        && !matches!(
            result.action.as_ref(),
            None | Some(
                AppAction::Quit
                    | AppAction::CancelSubAgent { .. }
                    | AppAction::TaskCancel { .. }
                    | AppAction::ShellJob(
                        crate::tui::app::ShellJobAction::Cancel { .. }
                            | crate::tui::app::ShellJobAction::CancelAll
                    )
                    | AppAction::RemoteControl(
                        codewhale_app_server::remote_control::RemoteControlAction::Stop
                    )
                    | AppAction::Automation(crate::tui::app::AutomationAction::Pause(_))
                    | AppAction::SetGoalStatus {
                        status: GoalStatus::Paused,
                        clear: false,
                    }
                    | AppAction::SetAdvisorEnabled { enabled: false }
            )
        )
    {
        app.show_command_result("A new session is awaiting Engine confirmation; the current draft and transcript are preserved.".to_string(), StatusToastLevel::Warning);
        return Ok(false);
    }
    // These two actions await participant inference inline on the UI event
    // loop. Waiting behind Runtime Chat's exclusive writer here would
    // deadlock: this same loop must drain the terminal projection/server
    // cursor that releases the writer. Fail closed before displaying the
    // command's optimistic message or invoking recorder/provider code.
    if reject_inline_inference_while_runtime_chat_owns_run(app, &result) {
        return Ok(false);
    }
    let conversation_message = matches!(result.action, Some(AppAction::ConversationUndo { .. }))
        .then(|| result.message.clone())
        .flatten();
    if let Some(msg) = result.message
        && !matches!(
            result.action,
            Some(AppAction::OpenCommandReview { .. } | AppAction::ConversationUndo { .. })
        )
    {
        app.add_message(HistoryCell::System { content: msg });
    }

    if let Some(action) = result.action {
        match action {
            AppAction::Quit => {
                let _ = engine_handle.send(Op::Shutdown).await;
                return Ok(true);
            }
            AppAction::LoadSession(path) => {
                // Session files can be large; this is the UI action path, so
                // the read must not park a Tokio worker (blocking-call
                // convention, #6149).
                use crate::commands::contract::MAX_LOAD_SESSION_BYTES;
                let read = async {
                    let len = tokio::fs::metadata(&path)
                        .await
                        .map_err(|err| err.to_string())?
                        .len();
                    if len > MAX_LOAD_SESSION_BYTES {
                        return Err(format!(
                            "session file is {len} bytes, over the {MAX_LOAD_SESSION_BYTES}-byte load limit"
                        ));
                    }
                    let mut raw = String::new();
                    tokio::io::AsyncReadExt::read_to_string(
                        &mut tokio::io::AsyncReadExt::take(
                            tokio::fs::File::open(&path)
                                .await
                                .map_err(|err| err.to_string())?,
                            MAX_LOAD_SESSION_BYTES + 1,
                        ),
                        &mut raw,
                    )
                    .await
                    .map_err(|err| err.to_string())?;
                    if raw.len() as u64 > MAX_LOAD_SESSION_BYTES {
                        return Err(format!(
                            "session file is over the {MAX_LOAD_SESSION_BYTES}-byte load limit"
                        ));
                    }
                    serde_json::from_str::<SavedSession>(&raw).map_err(|err| err.to_string())
                };
                let parsed: SavedSession = match read.await {
                    Ok(session) => session,
                    Err(err) => {
                        crate::tui::ui::session_state::surface_session_load_failure(
                            app,
                            format!("Failed to load session from {}: {err}", path.display()),
                        );
                        return Ok(false);
                    }
                };
                // `/load` shares the attach contract of `resume` and the
                // picker (`SessionManager::attach_session_file`); the lease is
                // committed only once the session is applied.
                let attached = SessionManager::default_location()
                    .and_then(|manager| manager.attach_session_file(parsed, &path));
                let (session, lease) = match attached {
                    Ok(attached) => attached,
                    Err(err) => {
                        crate::tui::ui::session_state::surface_session_load_failure(
                            app,
                            format!("Failed to resume session {}: {err}", path.display()),
                        );
                        return Ok(false);
                    }
                };
                let fresh_config = match codewhale_plugins::providers::load_config(
                    app.config_path.clone(),
                    app.config_profile.as_deref(),
                ) {
                    Ok(config) => config,
                    Err(err) => {
                        crate::tui::ui::session_state::surface_session_load_failure(
                            app,
                            format!("Failed to load live config for session restore: {err}"),
                        );
                        return Ok(false);
                    }
                };
                let resumed_id = session.metadata.id.clone();
                let title = codewhale_engine::session_manager::sanitize_session_title(
                    &session.metadata.title,
                );
                codewhale_engine::runtime_threads::prepare_canonical_sessions_root().await;
                // Adoption happens inside the load call, as preflight: a
                // refusal or a failed open returns here with the live session
                // still installed, so a failure is reported and nothing else
                // runs.
                let outcome = match apply_loaded_session_config_snapshot(
                    app,
                    config,
                    session,
                    fresh_config,
                    true,
                )
                .await
                {
                    Ok(outcome) => {
                        lease.commit();
                        outcome
                    }
                    Err(err) => {
                        crate::tui::ui::session_state::surface_session_load_failure(
                            app,
                            format!("Failed to restore session: {err}"),
                        );
                        return Ok(false);
                    }
                };
                let respawn = outcome.respawn;
                sync_runtime_workspace_state(app, app.workspace.clone()).await;
                if respawn {
                    replace_tui_engine(app, config, engine_handle).await;
                    // A respawned engine starts with no messages, so the
                    // conversation's saved role can be installed before its
                    // history is restored below.
                    let _ = engine_handle
                        .send(Op::SetSessionRole {
                            role: app.session_role.clone(),
                        })
                        .await;
                } else {
                    let _ = engine_handle
                        .send(Op::SetModel {
                            model: app.model.clone(),
                            mode: app.mode,
                            route_limits: app.active_route_limits,
                        })
                        .await;
                }
                let _ = engine_handle
                    .send(Op::SyncSession {
                        expected: None,
                        control: app.session_sync_control(),
                        session_id: app.current_session_id.clone(),
                        messages: app.api_messages.as_ref().clone(),
                        system_prompt: app.system_prompt.clone(),
                        system_prompt_override: false,
                        model: app.model.clone(),
                        workspace: app.workspace.clone(),
                        mode: app.mode,
                        agent_preset: app.agent_preset(),
                    })
                    .await;
                let _ = engine_handle
                    .send(Op::SetCompaction {
                        config: app.compaction_config(),
                    })
                    .await;
                let _ = engine_handle.try_send(Op::ListSubAgents);
                app.push_status_toast_record(
                    StatusToast::new(
                        app.tr(MessageId::SessionsResumed)
                            .replace("{title}", &title),
                        StatusToastLevel::Success,
                        Some(4_000),
                    )
                    .for_event(format!("session-resumed:{resumed_id}")),
                );
                // A loaded session is the working screen. The launch card's
                // recent rows reach here through `/resume`-shaped dispatch;
                // leaving the launch stage visible over the restored
                // transcript is what made those rows read as dead (#4).
                app.launch.dismiss();
                app.launch.status = None;
            }
            AppAction::NewSession {
                sync,
                force,
                draft,
                role_id,
            } => {
                app.pending_fresh_role = role_id;
                if let Err(error) = begin_fresh_session(app, engine_handle, sync, force, draft) {
                    surface_session_load_failure(app, error);
                }
            }
            AppAction::SyncSession {
                session_id,
                messages,
                system_prompt,
                model,
                workspace,
                mode,
                agent_preset,
            } => {
                let mut session_id = session_id;
                let is_full_reset = messages.is_empty() && system_prompt.is_none();
                if is_full_reset && session_id.is_none() {
                    let new_session_id = uuid::Uuid::new_v4().to_string();
                    session_id = Some(new_session_id);
                }
                if let Some(session_id) = session_id.as_deref() {
                    let transition = match prepare_offline_queue_transition(app, session_id) {
                        Ok(transition) => transition,
                        Err(error) => {
                            app.push_status_toast(error, StatusToastLevel::Error, Some(6_000));
                            return Ok(false);
                        }
                    };
                    install_offline_queue_transition(app, transition);
                }
                let workspace_changed = match task_manager.as_ref() {
                    Some(manager) => manager.default_workspace().await != workspace,
                    None => true,
                };
                if workspace_changed {
                    apply_workspace_runtime_state(app, config, workspace.clone());
                    sync_runtime_workspace_state(app, workspace.clone()).await;
                }
                let identity =
                    match app
                        .admitted_provider_identity()
                        .cloned()
                        .and_then(|identity| {
                            config.verify_provider_identity(&identity)?;
                            Ok(identity)
                        }) {
                        Ok(identity) => identity,
                        Err(reason) => {
                            app.show_command_result(
                                format!("Failed to restore saved session provider: {reason}"),
                                StatusToastLevel::Error,
                            );
                            return Ok(false);
                        }
                    };
                let provider_changed =
                    config.active_provider_identity().as_ref().ok() != Some(&identity);
                if provider_changed {
                    restore_loaded_session_provider(app, config, identity.clone())
                        .map_err(anyhow::Error::msg)?;
                    config.set_provider_model_override(&identity, Some(model.clone()))?;
                    let prepared = config
                        .active_provider_identity()
                        .map_err(anyhow::Error::msg)?;
                    app.set_provider_identity_record(prepared);
                }
                // Re-resolve from the live config even when the provider did
                // not change. The command layer intentionally has no Config
                // handle, so its provisional limits cannot include current
                // provider overrides.
                resolve_loaded_session_route(app, config);
                app.update_model_compaction_budget();
                if provider_changed || workspace_changed {
                    replace_tui_engine(app, config, engine_handle).await;
                }
                // SyncSession carries the conversation but not resolved route
                // limits. Refresh the engine's model first so a loaded,
                // forked, or freshly reset session cannot retain the previous
                // route's context/output facts.
                let _ = engine_handle
                    .send(Op::SetModel {
                        model: model.clone(),
                        mode,
                        route_limits: app.active_route_limits,
                    })
                    .await;
                let _ = engine_handle
                    .send(Op::SyncSession {
                        expected: None,
                        control: app.session_sync_control(),
                        session_id,
                        messages,
                        system_prompt,
                        system_prompt_override: false,
                        model,
                        workspace,
                        mode,
                        agent_preset,
                    })
                    .await;
                let _ = engine_handle
                    .send(Op::SetCompaction {
                        config: app.compaction_config(),
                    })
                    .await;
                let _ = engine_handle.try_send(Op::ListSubAgents);
                if is_full_reset {
                    persist_full_reset_snapshot(app);
                }
            }
            AppAction::SetSessionRole { role_id } => match role_id {
                None => {
                    let text = format!("Session role: {}", app.session_role_summary());
                    app.add_message(HistoryCell::System {
                        content: text.clone(),
                    });
                    app.show_command_result(text, StatusToastLevel::Info);
                }
                Some(role_id) => {
                    if app.session_role_locked() {
                        app.show_command_result(
                                "The session role is fixed once the conversation has its first turn; use /new --role <id> to start a new conversation.".to_string(),
                                StatusToastLevel::Error,
                            );
                    } else {
                        match codewhale_engine::session_roles::resolve_async(
                            &role_id,
                            &app.workspace,
                        )
                        .await
                        {
                            Ok(role) => {
                                let _ = engine_handle
                                    .send(Op::SetSessionRole {
                                        role: Some(role.clone()),
                                    })
                                    .await;
                                let text = format!(
                                    "Session role: {} ({})",
                                    role.display_name.as_deref().unwrap_or(role.id.as_str()),
                                    role.id
                                );
                                app.install_session_role(Some(role));
                                app.add_message(HistoryCell::System {
                                    content: text.clone(),
                                });
                                app.show_command_result(text, StatusToastLevel::Success);
                            }
                            Err(refusal) => {
                                app.show_command_result(
                                    refusal.to_string(),
                                    StatusToastLevel::Error,
                                );
                            }
                        }
                    }
                }
            },
            AppAction::SetWorkspaceTrust { trusted, save } => {
                let result = crate::commands::set_workspace_trust(app, trusted, save).await;
                sync_mode_update(app, engine_handle).await;
                match result {
                    Ok(()) => {
                        app.push_status_toast(
                            format!(
                                "/trust: {} ({})",
                                tr(
                                    app.ui_locale,
                                    if trusted {
                                        MessageId::ConfigValueOn
                                    } else {
                                        MessageId::ConfigValueOff
                                    }
                                ),
                                tr(
                                    app.ui_locale,
                                    if save {
                                        MessageId::ConfigScopeSaved
                                    } else {
                                        MessageId::ConfigScopeSession
                                    }
                                ),
                            ),
                            StatusToastLevel::Info,
                            None,
                        );
                        // The toast fades and the footer does not show trust
                        // mode: leave a line that says what changed.
                        app.add_message(HistoryCell::System {
                            content: crate::commands::trust_change_note(trusted, save),
                        });
                    }
                    Err(error) => app.push_status_toast(
                        tr(app.ui_locale, MessageId::AutomationEditorSaveFailed)
                            .replace("{error}", &format!("/trust: {error:#}")),
                        StatusToastLevel::Error,
                        None,
                    ),
                }
            }
            AppAction::ModeChanged(_mode) => {
                sync_mode_update(app, engine_handle).await;
            }
            AppAction::ApprovalPolicyPersisted { policy } => {
                config.approval_policy = policy;
                sync_mode_update(app, engine_handle).await;
            }
            AppAction::PermissionRulesChanged => {
                match codewhale_config::load_permissions_snapshot(app.config_path.clone()) {
                    Ok(snapshot) => {
                        let ruleset = snapshot.permissions().ruleset();
                        // Config and every running EngineConfig share this
                        // policy store. Publish once: replaying an older Op
                        // after a later edit would roll the live policy back.
                        config.exec_policy_engine.set_ruleset(ruleset);
                    }
                    Err(error) => {
                        app.show_command_result(
                            tr(app.ui_locale, MessageId::PermissionsOperationFailed)
                                .replace("{error}", &format!("{error:#}")),
                            StatusToastLevel::Error,
                        );
                    }
                }
            }
            AppAction::ApproveAutoReviewRetry { target } => {
                apply_approve_auto_review_retry(app, engine_handle, &target);
            }
            AppAction::PluginRegistryChanged => {
                // Revoke a disabled or untrusted plugin's host code now, not at
                // the next turn's rebuild.
                codewhale_engine::extension_host::plugins_changed(std::sync::Arc::clone(
                    &app.plugin_registry,
                ));
                let command_errors = crate::commands::user_registry::install_plugin_registry(
                    &app.workspace,
                    app.plugin_registry.as_ref(),
                );
                app.hooks = app.hooks.rebind(
                    codewhale_engine::hooks::config::load_with_project_and_plugins(
                        config.hooks_config(),
                        &app.workspace,
                        Some(app.plugin_registry.as_ref()),
                    ),
                    app.workspace.clone(),
                );
                app.runtime_services.hook_executor = Some(std::sync::Arc::new(app.hooks.clone()));
                if !command_errors.is_empty() {
                    app.set_sticky_status(
                        format!(
                            "Plugin runtime activation failed: {}",
                            command_errors.join("; ")
                        ),
                        StatusToastLevel::Error,
                        None,
                    );
                }
                replace_tui_engine(app, config, engine_handle).await;
                if !app.api_messages.is_empty() {
                    let _ = engine_handle
                        .send(Op::SyncSession {
                            expected: None,
                            control: app.session_sync_control(),
                            session_id: app.current_session_id.clone(),
                            messages: app.api_messages.as_ref().clone(),
                            system_prompt: app.system_prompt.clone(),
                            system_prompt_override: false,
                            model: app.model.clone(),
                            workspace: app.workspace.clone(),
                            mode: app.mode,
                            agent_preset: app.agent_preset(),
                        })
                        .await;
                }
            }
            AppAction::ConversationUndo {
                sync,
                restored_files,
                retry_input,
                edit_replacement,
            } => {
                let persistence_error = match apply_conversation_undo(
                    app,
                    engine_handle,
                    ConversationRewind::Command(sync),
                )
                .await
                {
                    Ok(error) => error,
                    Err(error) => {
                        // A refused `/edit` rollback has already consumed the
                        // revision from the composer: hand it back, with edit mode
                        // re-armed, so the user can retry instead of retyping.
                        if edit_replacement && let Some(content) = retry_input {
                            let restored = build_queued_message(app, content);
                            restore_failed_immediate_submit(app, restored, &error);
                            app.edit_in_progress = true;
                        }
                        let message = if restored_files > 0 {
                            format!(
                                "Restored {restored_files} file changes. Conversation rollback failed: {error:#}"
                            )
                        } else {
                            format!("Conversation rollback failed; retry was not sent: {error:#}")
                        };
                        app.push_status_toast(message, StatusToastLevel::Error, None);
                        return Ok(false);
                    }
                };
                if let Some(error) = persistence_error {
                    let mut retry_note = "";
                    let mut recovery = "";
                    if let Some(message) = conversation_message {
                        app.add_message(HistoryCell::System { content: message });
                    }
                    if let Some(content) = retry_input {
                        retry_note = "; retry was not sent";
                        if edit_replacement {
                            let restored = build_queued_message(app, content);
                            restore_failed_immediate_submit(app, restored, &error);
                            app.edit_in_progress = false;
                            recovery = " The replacement is in the composer.";
                        } else {
                            app.add_message(HistoryCell::System {
                                content: format!("Retry prompt was not sent. Copy it from here to retry:\n{content}"),
                            });
                            recovery = " The retry prompt is in the conversation above; copy it before leaving this session.";
                        }
                    }
                    app.push_status_toast(
                        format!("Conversation was rewound, but its save or Work update needs attention{retry_note}: {error:#}.{recovery}"),
                        StatusToastLevel::Error,
                        None,
                    );
                    return Ok(false);
                }
                if let Some(message) = conversation_message {
                    app.add_message(HistoryCell::System { content: message });
                }
                if let Some(content) = retry_input {
                    let queued = build_queued_message(app, content);
                    // The rollback required an idle app, so this always resolves to an
                    // immediate send; the disposition is kept for parity with `SendMessage`.
                    dispatch_composer_message(
                        app,
                        config,
                        engine_handle,
                        queued,
                        DispatchRecovery::Immediate,
                        ComposerSubmitAction::Submit(app.decide_submit_disposition()),
                    )
                    .await?;
                }
            }
            AppAction::RunExtensionCommand {
                command,
                name,
                input,
            } => {
                use codewhale_engine::extension_host::command::CommandOutcome;
                // The origin labels the output: it is the plugin's text, not
                // Codewhale's.
                let origin = command.origin.clone();
                app.replace_progress_notice(
                    StatusToastKind::ExtensionCommand,
                    format!("Running /{name} ({origin})..."),
                );
                // Awaited here like `/balance`; the call is bounded by its
                // deadline and cancelled in the host when it expires.
                match codewhale_engine::extension_host::run_command_for_plugins(
                    &command,
                    &input,
                    app.current_session_id.as_deref(),
                    app.extension_plugin_view().as_ref(),
                )
                .await
                {
                    Ok(CommandOutcome::Show { text }) => {
                        app.retire_progress_notice(StatusToastKind::ExtensionCommand);
                        if text.trim().is_empty() {
                            app.show_command_result(
                                format!("/{name} completed"),
                                StatusToastLevel::Success,
                            );
                        } else {
                            app.add_message(HistoryCell::System {
                                content: format!("/{name} ({origin})\n{text}"),
                            });
                        }
                    }
                    Ok(CommandOutcome::Submit { prompt, note }) => {
                        app.retire_progress_notice(StatusToastKind::ExtensionCommand);
                        let mut content = format!("/{name} ({origin}) submitted a prompt");
                        if let Some(note) = note {
                            content.push_str(&format!("\n{note}"));
                        }
                        app.add_message(HistoryCell::System { content });
                        let Some(session_id) = app.current_session_id.clone() else {
                            app.add_message(HistoryCell::System {
                                content:
                                    "Plugin command prompt was not submitted: no active session"
                                        .into(),
                            });
                            return Ok(false);
                        };
                        let mut queued = QueuedMessage::new(prompt, None);
                        queued.extension_command = Some((command, session_id));
                        dispatch_composer_message(
                            app,
                            config,
                            engine_handle,
                            queued,
                            DispatchRecovery::Immediate,
                            ComposerSubmitAction::Submit(app.decide_submit_disposition()),
                        )
                        .await?;
                    }
                    Err(error) => {
                        app.retire_progress_notice(StatusToastKind::ExtensionCommand);
                        app.add_message(HistoryCell::System {
                            content: format!("Error: /{name} ({origin}): {error}"),
                        });
                    }
                }
            }
            AppAction::SendMessage(content) => {
                let queued = build_queued_message(app, content);
                dispatch_composer_message(
                    app,
                    config,
                    engine_handle,
                    queued,
                    DispatchRecovery::Immediate,
                    ComposerSubmitAction::Submit(app.decide_submit_disposition()),
                )
                .await?;
            }
            AppAction::WorkflowInstruction {
                display,
                instruction,
            } => {
                let queued = QueuedMessage::new(display, Some(instruction));
                dispatch_composer_message(
                    app,
                    config,
                    engine_handle,
                    queued,
                    DispatchRecovery::Immediate,
                    ComposerSubmitAction::Submit(app.decide_submit_disposition()),
                )
                .await?;
            }
            AppAction::SetGoalStatus { status, clear } => {
                accept_goal_control(
                    app,
                    engine_handle,
                    GoalControlIntent::SetStatus { status, clear },
                );
            }
            AppAction::SetGoalObjective {
                objective,
                token_budget,
            } => {
                accept_goal_control(
                    app,
                    engine_handle,
                    GoalControlIntent::SetObjective {
                        objective,
                        token_budget,
                    },
                );
            }
            AppAction::OpenTextPager { title, content } => {
                open_text_pager(app, title, content);
            }
            AppAction::OpenDiffPager { title, diff } => {
                open_diff_pager(app, title, &diff);
                app.needs_redraw = true;
            }
            AppAction::OpenCommandReview {
                title,
                content,
                command,
            } => {
                let width = app
                    .viewport
                    .last_transcript_area
                    .map_or(80, |area| area.width);
                app.view_stack
                    .push(crate::tui::pager::PagerView::command_review(
                        title,
                        &content,
                        width.saturating_sub(2),
                        command,
                        app.ui_locale,
                    ));
                app.needs_redraw = true;
            }
            AppAction::VoiceCapture => {
                use commands::voice::VoiceCaptureOutcome;
                let result = commands::voice::capture_and_transcribe(app, config).await;
                app.retire_progress_notice(StatusToastKind::VoiceCapture);
                match result {
                    Ok(VoiceCaptureOutcome::Insert(text)) => {
                        app.insert_str(&text);
                        app.show_command_result(
                            format!("{}: {text}", tr(app.ui_locale, MessageId::VoiceTranscribed)),
                            StatusToastLevel::Info,
                        );
                    }
                    Ok(VoiceCaptureOutcome::Send(content)) => {
                        app.show_command_result(
                            tr(app.ui_locale, MessageId::VoiceTranscribed).to_string(),
                            StatusToastLevel::Success,
                        );
                        let queued = build_queued_message(app, content);
                        dispatch_composer_message(
                            app,
                            config,
                            engine_handle,
                            queued,
                            DispatchRecovery::Immediate,
                            ComposerSubmitAction::Submit(app.decide_submit_disposition()),
                        )
                        .await?;
                    }
                    Err(err) => {
                        app.voice_enabled = false;
                        app.show_command_result(err, StatusToastLevel::Error);
                    }
                }
            }
            AppAction::AgentProfiles { arguments } => {
                let mut words = arguments.split_whitespace();
                if words.next() == Some("edit") {
                    let result = match (words.next(), words.next()) {
                        (Some(id), None) => {
                            crate::tui::saved_agent_picker::SavedAgentPicker::open(
                                id.to_owned(),
                                app.workspace.clone(),
                                config.clone(),
                                std::sync::Arc::clone(&app.plugin_registry),
                                app.ui_locale,
                            )
                            .await
                        }
                        _ => Err(anyhow::anyhow!("/agents edit <id>")),
                    };
                    match result {
                        Ok(picker) => app.view_stack.push(picker),
                        Err(error) => {
                            app.show_command_result(error.to_string(), StatusToastLevel::Error)
                        }
                    }
                    return Ok(false);
                }
                let result = match crate::agent_profiles::parse_slash(&arguments) {
                    Ok(args) => {
                        let workspace = app.workspace.clone();
                        let config = config.clone();
                        let plugins = std::sync::Arc::clone(&app.plugin_registry);
                        let locale = app.ui_locale;
                        codewhale_runtime::runtime_control::owner_work(move || {
                            crate::agent_profiles::run(&workspace, &config, &plugins, args, locale)
                        })
                        .await
                    }
                    Err(error) => Err(error),
                };
                match result {
                    Ok(mut text) => {
                        if arguments.trim().is_empty() || arguments.trim() == "list" {
                            text.push_str("\n\n");
                            text.push_str(&app.tr(MessageId::SavedAgentEditHint));
                        }
                        app.view_stack.push(crate::tui::pager::PagerView::from_text(
                            "Agent profiles",
                            &text,
                            80,
                        ));
                    }
                    Err(error) => {
                        app.show_command_result(error.to_string(), StatusToastLevel::Error)
                    }
                }
            }
            AppAction::ListSubAgents => {
                // #3802: non-blocking send — refresh op, safe to drop.
                let _ = engine_handle.try_send(Op::ListSubAgents);
            }
            AppAction::PreviewOutboundRequest {
                json,
                base_prompt_only,
                hypothetical_prompt,
            } => {
                start_request_preview(
                    app,
                    config,
                    engine_handle,
                    hypothetical_prompt,
                    json,
                    base_prompt_only,
                );
            }
            AppAction::CancelSubAgent { agent_id } => {
                app.show_command_result(
                    format!("Cancelling {agent_id}..."),
                    StatusToastLevel::Info,
                );
                if engine_handle
                    .try_send(Op::CancelSubAgent {
                        agent_id: agent_id.clone(),
                    })
                    .is_err()
                {
                    app.show_command_result(
                        format!("Could not cancel {agent_id}"),
                        StatusToastLevel::Error,
                    );
                }
            }
            AppAction::RouterSetup { request } => {
                crate::tui::views::router_setup::handle_router_request(app, config, request).await;
            }
            AppAction::FetchBalance => {
                let provider = app.api_provider;
                if !codewhale_runtime::config::provider_has_balance_api(provider) {
                    app.add_message(HistoryCell::System {
                        content: format!(
                            "Balance check is not supported for {} yet. Check the provider dashboard for account balance details.",
                            provider.provider().display_name()
                        ),
                    });
                } else {
                    let api_key = config.active_route_api_key().unwrap_or_default();
                    if api_key.trim().is_empty() {
                        app.add_message(HistoryCell::System {
                            content: format!(
                                "No API key configured for {}.",
                                provider.provider().display_name()
                            ),
                        });
                    } else {
                        let base_url = config.active_route_base_url();
                        match fetch_provider_balance(provider, &api_key, &base_url).await {
                            Ok(info) => {
                                if let Ok(mut guard) =
                                    balance_cell_for_route(app, provider, &api_key, &base_url)
                                        .lock()
                                {
                                    *guard = Some(info.clone());
                                }
                                app.last_balance_fetch = Some(Instant::now());
                                app.add_message(HistoryCell::System {
                                    content: info.report(provider.provider().display_name()),
                                });
                            }
                            Err(reason) => {
                                let fallback = app
                                    .balance_cell
                                    .lock()
                                    .ok()
                                    .and_then(|guard| guard.clone())
                                    .and_then(|info| {
                                        info.chip_label().map(|amount| {
                                            format!(
                                                "Could not refresh {} balance ({reason}); last known: {amount}",
                                                provider.provider().display_name()
                                            )
                                        })
                                    });
                                app.add_message(HistoryCell::System {
                                    content: fallback.unwrap_or_else(|| {
                                        format!(
                                            "Could not fetch {} account balance ({reason}). Check the provider dashboard.",
                                            provider.provider().display_name()
                                        )
                                    }),
                                });
                            }
                        }
                    }
                }
            }
            AppAction::FetchModels => {
                app.show_command_result("Fetching models...".to_string(), StatusToastLevel::Info);
                match fetch_available_models(config).await {
                    Ok(models) => {
                        app.add_message(HistoryCell::System {
                            content: format_helpers::available_models_message(
                                app.ui_locale,
                                app.provider_identity_for_persistence(),
                                &app.model,
                                &models,
                                &codewhale_engine::fleet::members::fleet_models(&app.workspace),
                            ),
                        });
                        app.show_command_result(
                            format!("Found {} model(s)", models.len()),
                            StatusToastLevel::Success,
                        );
                    }
                    Err(error) => {
                        app.add_message(HistoryCell::System {
                            content: format!(
                                "Failed to fetch models from {}: {error}",
                                config
                                    .active_provider_identity()
                                    .ok()
                                    .as_ref()
                                    .map(|identity| identity
                                        .compatibility()
                                        .map(|row| row.label)
                                        .unwrap_or(identity.key.as_str()))
                                    .unwrap_or("unavailable")
                            ),
                        });
                    }
                }
            }
            AppAction::RefreshModelsDevCatalog => {
                app.show_command_result(
                    "Refreshing Models.dev catalog...".to_string(),
                    StatusToastLevel::Info,
                );
                let refresh = codewhale_engine::models_dev_live::refresh(true).await;
                let level = if refresh.is_ok() {
                    StatusToastLevel::Success
                } else {
                    StatusToastLevel::Warning
                };
                let message = match refresh {
                    Ok(count) => {
                        let status = codewhale_engine::models_dev_live::status();
                        let source = if status.source_label.is_empty() {
                            "unknown"
                        } else {
                            status.source_label.as_str()
                        };
                        format!(
                            "Models.dev catalog refreshed: {count} offerings ({:?}, source {source})",
                            status.freshness
                        )
                    }
                    Err(err) => {
                        let status = codewhale_engine::models_dev_live::status();
                        format!(
                            "Models.dev refresh failed ({err}); keeping prior/bundled rows ({} offerings, {:?})",
                            status.offering_count, status.freshness
                        )
                    }
                };
                app.add_message(HistoryCell::System {
                    content: message.clone(),
                });
                app.show_command_result(message, level);
                // `/model refresh` also forces the cloud facts overlay when the
                // (off-by-default) channel is enabled.
                let cloud_settings = config.cloud_facts_config().settings();
                codewhale_cloud_facts::configure(&cloud_settings);
                if cloud_settings.enabled {
                    let now = codewhale_config::catalog::now_unix();
                    let cloud = match codewhale_cloud_facts::refresh(&cloud_settings, true).await {
                        Ok(outcome) => {
                            format!(
                                "Cloud facts refreshed: {outcome:?} ({})",
                                codewhale_cloud_facts::status().label(now)
                            )
                        }
                        Err(err) => format!(
                            "Cloud facts refresh failed ({err}); {}",
                            codewhale_cloud_facts::status().label(now)
                        ),
                    };
                    app.add_message(HistoryCell::System { content: cloud });
                }
                if sync_active_session_after_catalog_refresh(app, config) {
                    apply_model_and_compaction_update(
                        engine_handle,
                        app.compaction_config(),
                        app.mode,
                        app.active_route_limits,
                    )
                    .await;
                }
            }
            AppAction::CacheWarmup => {
                app.show_command_result(
                    "Warming prompt cache...".to_string(),
                    StatusToastLevel::Info,
                );
                match run_cache_warmup(app, config).await {
                    Ok(outcome) => {
                        app.session.last_base_url = Some(outcome.base_url.clone());
                        app.session.last_warmup_key = Some(CacheWarmupKey::from_inspection(
                            &outcome.provider_identity,
                            &outcome.model,
                            &outcome.base_url,
                            &outcome.inspection,
                        ));
                        let mut message = format_helpers::cache_warmup_result(
                            app.ui_locale,
                            &outcome.usage,
                            outcome.tool_projection_warning.as_ref(),
                        );
                        if let Some(key) = app.session.last_warmup_key.as_ref() {
                            message.push_str(&format!("\nWarmup key: {}", key.hash_short()));
                        }
                        // Append prefix-cache stability info.
                        if app.prefix_checks_total > 0 {
                            let changes = app.prefix_change_count;
                            let total = app.prefix_checks_total;
                            let stable = total.saturating_sub(changes);
                            let pct = app
                                .prefix_stability_pct
                                .map(|p| format!("{p}%"))
                                .unwrap_or_else(|| "--".to_string());
                            message.push_str(&format!(
                                "\n\nPrefix stability: {pct} ({stable}/{total} checks stable, {changes} change{})",
                                if changes == 1 { "" } else { "s" }
                            ));
                            if let Some(ref desc) = app.last_prefix_change_desc {
                                message.push_str(&format!("\nLast prefix change: {desc}"));
                            }
                        }
                        app.add_message(HistoryCell::System { content: message });
                        app.show_command_result(
                            "Cache warmup complete".to_string(),
                            StatusToastLevel::Success,
                        );
                    }
                    Err(error) => {
                        app.add_message(HistoryCell::System {
                            content: format!("Cache warmup failed: {error}"),
                        });
                        app.show_command_result(
                            "Cache warmup failed".to_string(),
                            StatusToastLevel::Error,
                        );
                    }
                }
            }
            AppAction::SwitchProvider { provider, model } => {
                let identity = match config.resolve_provider_selection_identity(provider.as_str()) {
                    Ok(identity) => identity,
                    Err(reason) => {
                        app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
                        return Ok(false);
                    }
                };
                if model.is_none()
                    && identity.provider == ProviderKind::Ollama
                    && identity.key.as_str() == "ollama"
                    && app.api_provider == ProviderKind::Ollama
                    && matches!(
                        codewhale_runtime::config::resolve_credential_source(config, &identity)
                            .source,
                        codewhale_runtime::credentials::CredentialSource::KeylessRoute { .. }
                    )
                    && app.start_local_ollama_probe(config, true)
                {
                    return Ok(false);
                }
                switch_provider(app, engine_handle, config, identity, model).await;
                let api_key = config.active_route_api_key().unwrap_or_default();
                let base_url = config.active_route_base_url();
                schedule_balance_fetch(app, &api_key, &base_url, false);
            }
            AppAction::SwitchModelRoute { identity, model } => {
                if let Err(reason) = config.verify_provider_identity(&identity) {
                    app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
                    return Ok(false);
                }
                let previous_model = if app.auto_model {
                    "auto".to_string()
                } else {
                    app.model.clone()
                };
                // Hotbar route actions do not carry an effort choice. Preserve
                // the raw global preference instead of feeding a fixed
                // route's normalized live tier back through the picker path.
                let previous_effort = app
                    .reasoning_effort_preference
                    .unwrap_or(app.reasoning_effort);
                apply_model_picker_choice(
                    app,
                    engine_handle,
                    config,
                    model,
                    Some(identity),
                    previous_effort,
                    previous_model,
                    previous_effort,
                    // A hotbar route switch is a session action, not a
                    // statement about what the next launch should open with.
                    false,
                )
                .await;
            }
            AppAction::UpdateCompaction(compaction) => {
                if app.is_loading || app.is_compacting {
                    let queued = try_apply_model_and_compaction_update(
                        engine_handle,
                        compaction,
                        app.mode,
                        app.active_route_limits,
                    );
                    app.show_command_result(
                        if queued {
                            "Config change queued; the active turn remains responsive.".to_string()
                        } else {
                            "Config change deferred; it will apply to the next turn.".to_string()
                        },
                        if queued {
                            StatusToastLevel::Success
                        } else {
                            StatusToastLevel::Warning
                        },
                    );
                } else {
                    apply_model_and_compaction_update(
                        engine_handle,
                        compaction,
                        app.mode,
                        app.active_route_limits,
                    )
                    .await;
                }
            }
            AppAction::UpdateStreamChunkTimeout(timeout_secs) => {
                // #6150: the input path never awaits a full op channel.
                if engine_handle
                    .try_send(Op::SetStreamChunkTimeout { timeout_secs })
                    .is_err()
                {
                    app.show_command_result(
                        "Engine busy — setting not applied; try again".to_string(),
                        StatusToastLevel::Warning,
                    );
                }
            }
            AppAction::UpdateSubagentRuntimeConfig {
                enabled,
                max_subagents,
                launch_concurrency,
                max_spawn_depth,
                api_timeout_secs,
                heartbeat_timeout_secs,
            } => {
                if engine_handle
                    .try_send(Op::SetSubagentRuntimeConfig {
                        enabled,
                        max_subagents,
                        launch_concurrency,
                        max_spawn_depth,
                        api_timeout_secs,
                        heartbeat_timeout_secs,
                    })
                    .is_err()
                {
                    app.show_command_result(
                        "Engine busy — setting not applied; try again".to_string(),
                        StatusToastLevel::Warning,
                    );
                }
            }
            AppAction::UpdateSearchProvider { provider } => {
                // Reserve before committing the config change so a full
                // channel cannot desync the engine from it.
                match engine_handle.tx_op.clone().try_reserve_owned() {
                    Ok(permit) => {
                        let effective_provider = config.set_search_provider(provider);
                        engine_handle.send_reserved_op(
                            permit,
                            Op::SetSearchProvider {
                                provider: effective_provider,
                            },
                        );
                    }
                    Err(_) => {
                        app.show_command_result(
                            "Engine busy — provider not applied; try again".to_string(),
                            StatusToastLevel::Warning,
                        );
                    }
                }
            }
            AppAction::UpdatePromptSuggestion { enabled } => {
                config.prompt_suggestion = Some(enabled);
            }
            AppAction::SetAutoReviewReviewerModel { reviewer_model } => {
                app.auto_review_reviewer_model = reviewer_model.clone();
                config
                    .auto_review
                    .get_or_insert_with(Default::default)
                    .reviewer_model = reviewer_model.clone();
                if engine_handle
                    .try_send(Op::SetAutoReviewReviewerModel { reviewer_model })
                    .is_err()
                {
                    app.show_command_result(
                        "Engine busy — setting not applied; try again".to_string(),
                        StatusToastLevel::Warning,
                    );
                }
            }
            AppAction::UpdateNotification { update } => {
                if let Err(error) = apply_notification_update(app, config, update) {
                    app.push_status_toast(error.to_string(), StatusToastLevel::Error, Some(6_000));
                }
            }
            AppAction::SetAdvisorEnabled { enabled } => {
                if engine_handle
                    .try_send(Op::SetAdvisorEnabled { enabled })
                    .is_err()
                {
                    app.show_command_result(
                        "Engine busy — setting not applied; try again".to_string(),
                        StatusToastLevel::Warning,
                    );
                }
            }
            AppAction::OpenConfigView => {
                if app.view_stack.top_kind() != Some(ModalKind::Config) {
                    app.view_stack.push(ConfigView::new_for_app(app));
                }
            }
            AppAction::OpenWorktreeManager => {
                if app.view_stack.top_kind() != Some(ModalKind::WorktreeManager) {
                    // Non-blocking: git_status caches; manager never shells on paint.
                    codewhale_engine::git_status::refresh_if_stale(&app.workspace);
                    app.view_stack
                        .push(crate::tui::worktree_manager::WorktreeManagerView::new(
                            app.workspace.clone(),
                        ));
                }
            }
            AppAction::OpenAgentBoard => {
                crate::tui::agent_board::open_from_app(app);
            }
            AppAction::OpenPlanArtifact { arg } => {
                crate::tui::plan_artifact::open_from_app(app, arg.as_deref());
            }
            AppAction::UndoLatestRequest { force } => {
                if !app
                    .history
                    .iter()
                    .any(|cell| matches!(cell, HistoryCell::User { .. }))
                {
                    app.show_command_result("Nothing to undo".to_string(), StatusToastLevel::Info);
                    app.push_status_toast_record(
                        StatusToast::new("Nothing to undo", StatusToastLevel::Info, Some(4_000))
                            .for_command_receipt(),
                    );
                } else {
                    match apply_range_undo(terminal, app, engine_handle, config, 0).await {
                        Ok(()) => app.clear_input(),
                        Err(error) => {
                            let force_note = if force {
                                " Force cannot replace missing request identity or restore receipts; use /restore for an explicit file restore."
                            } else {
                                ""
                            };
                            let message = format!("Undo failed: {error:#}{force_note}");
                            app.add_message(HistoryCell::System {
                                content: message.clone(),
                            });
                            app.push_status_toast(message, StatusToastLevel::Error, None);
                        }
                    }
                }
            }
            AppAction::OpenUndoSelector => {
                let total = app
                    .history
                    .iter()
                    .filter(|cell| matches!(cell, HistoryCell::User { .. }))
                    .count();
                if total == 0 {
                    app.show_command_result("Nothing to undo".to_string(), StatusToastLevel::Info);
                    app.push_status_toast_record(
                        StatusToast::new("Nothing to undo", StatusToastLevel::Info, Some(4_000))
                            .for_command_receipt(),
                    );
                } else if app.is_loading
                    || app.is_compacting
                    || app.dispatch_in_flight
                    || app.remote_control.runtime_chat_blocks_local_dispatch()
                {
                    app.push_status_toast(
                        "Wait for the active turn to finish before undoing files.",
                        StatusToastLevel::Error,
                        None,
                    );
                } else {
                    app.backtrack.phase = crate::tui::backtrack::BacktrackPhase::Selecting {
                        selected_idx: 0,
                        total,
                    };
                    open_undo_overlay(app);
                }
            }
            AppAction::OpenModelPicker => {
                if app.view_stack.top_kind() != Some(ModalKind::ModelPicker) {
                    app.clear_input();
                    app.paste_burst.clear_after_explicit_paste();
                    let progress = format!("{}…", app.tr(MessageId::PickerActionModels));
                    app.push_status_toast(progress, StatusToastLevel::Info, Some(900));
                    draw_app_frame_inner(terminal, app, config, FrameRepaint::Diff)?;
                    crate::tui::external_agent::start_external_agent_discovery(app);
                    app.view_stack
                        .push(crate::tui::model_picker::ModelPickerView::new(app, config));
                }
            }
            AppAction::OpenProviderPicker => {
                open_provider_picker(app, config, engine_handle).await;
            }
            AppAction::OpenProviderSetup { provider } => {
                if app.view_stack.top_kind() != Some(ModalKind::ProviderPicker) {
                    let runtime_status = query_provider_runtime_status(engine_handle).await;
                    app.view_stack.push(
                        crate::tui::provider_picker::ProviderPickerView::new_for_setup(
                            app.api_provider,
                            provider,
                            config,
                            runtime_status,
                        )
                        .with_locale(app.ui_locale)
                        .with_provider_health(&app.provider_health),
                    );
                    app.show_command_result(
                        "Provider setup catalog opened.".to_string(),
                        StatusToastLevel::Info,
                    );
                }
            }
            AppAction::OpenDs4Setup => {
                if app.view_stack.top_kind() != Some(ModalKind::ProviderPicker) {
                    let runtime_status = query_provider_runtime_status(engine_handle).await;
                    app.view_stack.push(
                        crate::tui::provider_picker::ProviderPickerView::new_for_ds4_setup(
                            app.api_provider,
                            config,
                            runtime_status,
                        )
                        .with_locale(app.ui_locale)
                        .with_provider_health(&app.provider_health),
                    );
                }
            }
            AppAction::EditProjectHooks => {
                edit_project_hooks_from_tui(terminal, app, config);
            }
            AppAction::OpenModelConnectionSetup
                if !crate::tui::account_login::ACCOUNT_SIGN_IN_ENABLED =>
            {
                begin_first_connection_setup(app);
                open_provider_picker(app, config, engine_handle).await;
            }
            AppAction::OpenModelConnectionSetup => {
                begin_first_connection_setup(app);
                app.view_stack
                    .push(crate::tui::account_login::ConnectionSetupView::new(
                        app.ui_locale,
                    ));
            }
            AppAction::StartAccountConnect => {
                begin_first_connection_setup(app);
                if app.view_stack.contains_kind(ModalKind::AccountLogin) {
                    app.view_stack.pop_through_kind(ModalKind::AccountLogin);
                }
                open_account_model_choice(app, config);
            }
            AppAction::StartAccountLogin | AppAction::StartAccountLogout => {
                if app.view_stack.top_kind() != Some(ModalKind::AccountLogin) {
                    if app.view_stack.contains_kind(ModalKind::AccountLogin) {
                        app.view_stack.pop_through_kind(ModalKind::AccountLogin);
                    }
                    app.view_stack
                        .push(crate::tui::account_login::AccountLoginView::new(
                            app.config_profile.clone(),
                            matches!(action, AppAction::StartAccountLogout),
                            app.ui_locale,
                        ));
                }
            }
            AppAction::StartXaiDeviceLogin => {
                let _switched =
                    run_xai_device_login_from_tui(terminal, app, engine_handle, config).await?;
            }
            AppAction::StartChatgptPkceLogin => {
                let _switched =
                    run_chatgpt_pkce_login_from_tui(terminal, app, engine_handle, config).await?;
            }
            AppAction::StartChatgptRevoke => {
                run_chatgpt_revoke_from_tui(app, config).await;
            }
            AppAction::StartPluginLogin { provider } => {
                run_plugin_oauth_from_tui(terminal, app, config, provider, false).await?;
            }
            AppAction::StartPluginLogout { provider } => {
                run_plugin_oauth_from_tui(terminal, app, config, provider, true).await?;
            }
            AppAction::StartOrcarouterPkceLogin => {
                let _switched =
                    run_orcarouter_pkce_login_from_tui(terminal, app, engine_handle, config)
                        .await?;
            }
            AppAction::StartOrcarouterRevoke => {
                run_orcarouter_revoke_from_tui(app, config).await;
            }
            AppAction::OpenModePicker => {
                if app.view_stack.top_kind() != Some(ModalKind::ModePicker) {
                    let view =
                        crate::tui::views::mode_picker::ModePickerView::for_app(app, config).await;
                    app.view_stack.push(view);
                }
            }
            AppAction::SetConversationMode { id } => {
                let content = match crate::tui::conversation_mode::set_in_place(
                    app,
                    config,
                    engine_handle,
                    &id,
                )
                .await
                {
                    Ok(message) | Err(message) => message,
                };
                app.add_message(HistoryCell::System { content });
            }
            AppAction::OpenStatusPicker => {
                if app.view_stack.top_kind() != Some(ModalKind::StatusPicker) {
                    app.view_stack
                        .push(crate::tui::views::status_picker::StatusPickerView::new(
                            &app.status_items,
                            app.api_provider,
                            app.ui_locale,
                        ));
                }
            }
            AppAction::ReviewIssueReport { id, change } => {
                if let Err(error) = super::feedback_host::start(app, config, id, change) {
                    tracing::warn!(target:"feedback_host",%error,"feedback request refused before admission");
                    app.add_message(HistoryCell::System {
                        content: app.tr(MessageId::FeedbackUnavailable).into_owned(),
                    });
                }
            }
            AppAction::OpenFeedbackPicker => {
                if app.view_stack.top_kind() != Some(ModalKind::FeedbackPicker) {
                    app.view_stack
                        .push(crate::tui::feedback_picker::FeedbackPickerView::new());
                }
            }
            AppAction::OpenThemePicker => {
                if app.view_stack.top_kind() != Some(ModalKind::ThemePicker) {
                    // Capture the active theme name straight from `app` so
                    // Esc can revert through the same ConfigUpdated channel.
                    // Avoids re-reading settings.toml from disk on every
                    // `/theme` invocation.
                    let original = app.theme_name.clone();
                    app.view_stack
                        .push_boxed(crate::tui::theme_picker::ThemePickerView::boxed(
                            original,
                            app.ui_locale,
                            app.background_color_override,
                        ));
                }
            }
            AppAction::OpenSkillsManager => {
                if app.view_stack.top_kind() != Some(ModalKind::SkillsManager) {
                    app.view_stack
                        .push(crate::tui::views::skills_manager::SkillsManagerView::new(
                            app,
                        ));
                }
            }
            AppAction::OpenWorkflowsManager => {
                crate::tui::views::workflows_manager::open(app);
            }
            AppAction::OpenExtensions { tab } => {
                if app.view_stack.top_kind() != Some(ModalKind::Extensions) {
                    app.view_stack
                        .push(crate::tui::views::extensions::ExtensionsView::new(app, tab));
                }
            }
            AppAction::CoordinateFleet(task) => {
                if app.external_agent.is_some() {
                    app.fleet_coordination_mode = false;
                    app.show_command_result(
                        app.tr(MessageId::FleetCoordinationExternalUnavailable)
                            .into_owned(),
                        StatusToastLevel::Error,
                    );
                    return Ok(false);
                }
                crate::commands::contract::persist_fleet_coordination_mode(app, true);
                app.show_command_result(
                    app.tr(MessageId::FleetCoordinationEnabled).into_owned(),
                    StatusToastLevel::Info,
                );
                if let Some(task) = task {
                    let queued = build_queued_message(app, task);
                    dispatch_composer_message(
                        app,
                        config,
                        engine_handle,
                        queued,
                        DispatchRecovery::Immediate,
                        ComposerSubmitAction::Submit(app.decide_submit_disposition()),
                    )
                    .await?;
                }
            }
            AppAction::EndFleetCoordination => {
                crate::commands::contract::persist_fleet_coordination_mode(app, false);
                app.show_command_result(
                    app.tr(MessageId::FleetCoordinationDisabled).into_owned(),
                    StatusToastLevel::Info,
                );
            }
            AppAction::FleetHistory(query) => {
                start_fleet_review(
                    app,
                    engine_handle,
                    crate::fleet_results::Request::History(query),
                );
            }
            AppAction::ReviewFleetMission(query) => {
                start_fleet_review(
                    app,
                    engine_handle,
                    crate::fleet_results::Request::Mission(query),
                );
            }
            AppAction::ReopenFleetPreview => {
                launch_fleet_preview(app, engine_handle, None);
            }
            AppAction::BuildFleetPreview(run_id) => {
                start_fleet_preview(app, engine_handle, run_id);
            }
            AppAction::OpenFleetMissions => {
                if app.view_stack.top_kind() != Some(ModalKind::FleetMissions) {
                    app.view_stack
                        .push(crate::tui::views::fleet_missions::FleetMissionsView::new(
                            app.workspace.clone(),
                            app.ui_locale,
                            app.fleet_board.clone(),
                            app.fleet_coordination_mode,
                        ));
                }
                app.maybe_show_feature_intro();
            }
            AppAction::OpenFleetList => {
                if app.view_stack.top_kind() != Some(ModalKind::FleetList) {
                    let view =
                        crate::tui::views::fleet_list::FleetListView::load(app, config).await;
                    app.view_stack.push(view);
                }
            }
            AppAction::OpenFleetRoster => {
                if app.view_stack.top_kind() != Some(ModalKind::FleetRoster) {
                    app.view_stack
                        .push(crate::tui::views::fleet_roster::FleetRosterView::new(
                            app, config,
                        ));
                }
            }
            AppAction::OpenFleetSetup => {
                open_fleet_setup_target(app, config, None).await;
            }
            AppAction::FleetAddModel {
                provider,
                model,
                roles,
            } => {
                use crate::commands::{fleet_catalog_rejection, fleet_provider_rejection};
                let locale = app.ui_locale;
                // The live `config` is the provider truth: the startup
                // snapshot went stale after any in-session provider change.
                let rejection = fleet_provider_rejection(app, config, &provider)
                    .or_else(|| fleet_catalog_rejection(locale, &provider, &model));
                let content = match rejection {
                    Some(rejection) => rejection,
                    None => match codewhale_engine::fleet::members::add_fleet_model(
                        &app.workspace,
                        &provider,
                        &model,
                        &roles,
                    ) {
                        Ok(change) => {
                            if !matches!(
                                change,
                                codewhale_engine::fleet::members::FleetModelChange::Unchanged { .. }
                            ) {
                                app.fleet_roster_stale = true;
                            }
                            codewhale_engine::fleet::members::change_receipt(
                                locale, &provider, &model, &change,
                            )
                        }
                        Err(error) => tr(locale, MessageId::FleetAddFailed)
                            .replace("{error}", &error.message(locale)),
                    },
                };
                app.add_message(HistoryCell::System { content });
            }
            AppAction::FleetRemoveModel { provider, model } => {
                let locale = app.ui_locale;
                let content = match codewhale_engine::fleet::members::remove_fleet_model(
                    &app.workspace,
                    &provider,
                    &model,
                ) {
                    Ok(change) => {
                        app.fleet_roster_stale = true;
                        codewhale_engine::fleet::members::change_receipt(
                            locale, &provider, &model, &change,
                        )
                    }
                    Err(error) => tr(locale, MessageId::FleetRemoveFailed)
                        .replace("{error}", &error.message(locale)),
                };
                app.add_message(HistoryCell::System { content });
            }
            AppAction::OpenHotbarSetup => {
                if app.view_stack.top_kind() != Some(ModalKind::HotbarSetup) {
                    app.view_stack
                        .push(crate::tui::hotbar::setup::HotbarSetupView::new(app, config));
                }
            }
            AppAction::OpenSetupWizard => {
                if app.view_stack.top_kind() != Some(ModalKind::SetupWizard) {
                    let _ = app.next_draft_gen();
                    let view = crate::tui::setup::SetupWizardView::load_for_app(app, config).await;
                    app.view_stack.push(view);
                }
            }
            AppAction::OpenSetupWizardAt { step } => {
                if app.view_stack.top_kind() != Some(ModalKind::SetupWizard) {
                    let _ = app.next_draft_gen();
                    let view =
                        crate::tui::setup::SetupWizardView::load_for_app_at(app, config, step)
                            .await;
                    app.view_stack.push(view);
                }
            }
            AppAction::OpenConstitutionManager { review } => {
                let profile = config.account_profile.clone();
                let account = tokio::task::spawn_blocking(move || {
                    codewhale_engine::profile_constitution::account_is_present(profile.as_deref())
                        .map_err(|error| error.to_string())
                })
                .await
                .unwrap_or_else(|error| Err(error.to_string()));
                crate::commands::open_constitution_manager(app, review, account);
            }
            AppAction::UseBundledConstitution => use_bundled_constitution(app, config),
            AppAction::PreviewEffectiveBasePrompt => preview_effective_base_prompt(app, config),
            AppAction::DisableHotbar => disable_hotbar(app, config),
            AppAction::RestoreHotbarDefaults => restore_hotbar_defaults(app, config),
            AppAction::OpenExternalUrl { url, label } => match open_external_url(&url) {
                Ok(()) => {
                    app.show_command_result(
                        format!("Opened {label} in your browser"),
                        StatusToastLevel::Success,
                    );
                }
                Err(err) => {
                    app.add_message(HistoryCell::System {
                        content: format!(
                            "Could not open {label} automatically: {err}\n\nThe URL is printed above."
                        ),
                    });
                }
            },
            AppAction::OpenContextInspector => {
                open_context_inspector(app);
            }
            AppAction::SetActiveModelContextWindow { tokens } => {
                apply_active_model_context_window_override(app, engine_handle, config, tokens)
                    .await;
            }
            AppAction::OpenLiveTranscript => {
                open_live_transcript_overlay(app);
            }
            AppAction::OpenTurnInspector => {
                open_turn_inspector_pager(app);
            }
            AppAction::CompactContext { focus } => {
                try_queue_manual_compaction(app, config, engine_handle, focus);
            }
            AppAction::PurgeContext => {
                if engine_handle.try_send(Op::PurgeContext).is_err() {
                    app.show_command_result(
                        "Engine busy — purge not sent; try again".to_string(),
                        StatusToastLevel::Warning,
                    );
                } else {
                    app.show_command_result(
                        "Agent purging context...".to_string(),
                        StatusToastLevel::Info,
                    );
                }
            }
            AppAction::TaskAdd { prompt } => {
                let owner_session_id = app
                    .current_session_id
                    .clone()
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                app.set_current_session_id(Some(owner_session_id.clone()));
                let request = NewTaskRequest {
                    destination_thread_id: None,
                    prompt: prompt.clone(),
                    name: None,
                    model: Some(app.model.clone()),
                    model_provider: Some(app.api_provider.as_str().to_string()),
                    model_provider_id: Some(app.provider_identity_for_persistence().to_string()),
                    workspace: Some(app.workspace.clone()),
                    mode: Some(task_mode_label(app.mode).to_string()),
                    allow_shell: Some(app.allow_shell),
                    trust_mode: Some(app.trust_mode),
                    auto_approve: Some(app_auto_approve_enabled(app)),
                    // Same as the task tool: the task's own thread runs under
                    // the posture this session is in, not under whatever a
                    // legacy bit happens to mean today.
                    permission_posture: Some(
                        codewhale_runtime::runtime_policy::approval_wire(app.approval_mode)
                            .to_string(),
                    ),
                    owner_session_id: Some(owner_session_id),
                    disallowed_tools: Vec::new(),
                };
                let Some(task_manager) = task_manager.as_ref() else {
                    app.add_message(HistoryCell::System {
                        content: codewhale_localization::tr(
                            app.ui_locale,
                            codewhale_localization::MessageId::TaskInventoryUnavailable,
                        )
                        .to_string(),
                    });
                    return Ok(false);
                };
                match task_manager.add_task(request).await {
                    Ok(task) => {
                        app.add_message(HistoryCell::System {
                            content: format!(
                                "Task queued: {} ({})",
                                task.id,
                                summarize_tool_output(&task.prompt)
                            ),
                        });
                        app.show_command_result(
                            format!("Queued {}", task.id),
                            StatusToastLevel::Success,
                        );
                    }
                    Err(err) => {
                        app.add_message(HistoryCell::System {
                            content: format!("Failed to queue task: {err}"),
                        });
                    }
                }
                refresh_active_task_panel(app).await;
            }
            AppAction::TaskList => {
                let tasks = match app.current_session_id.as_deref() {
                    Some(session_id) => match task_manager.as_ref() {
                        Some(manager) => {
                            manager
                                .list_tasks_for_owner(Some(30), None, session_id)
                                .await
                        }
                        None => Ok(Vec::new()),
                    },
                    None => Ok(Vec::new()),
                };
                refresh_active_task_panel(app).await;
                app.add_message(HistoryCell::System {
                    content: match tasks {
                        Ok(tasks) => format_task_list(&tasks),
                        Err(_) => codewhale_localization::tr(
                            app.ui_locale,
                            codewhale_localization::MessageId::TaskInventoryUnavailable,
                        )
                        .to_string(),
                    },
                });
            }
            AppAction::RemoteControl(action) => match action {
                codewhale_app_server::remote_control::RemoteControlAction::Start => {
                    start_remote_control_session(app, config).await;
                }
                codewhale_app_server::remote_control::RemoteControlAction::Stop => {
                    app.remote_control.stop_async().await;
                    let status = app.remote_control.status_line();
                    app.retire_progress_notice(StatusToastKind::RemoteMirror);
                    app.show_command_result(status, StatusToastLevel::Info);
                }
            },
            AppAction::TaskShow { id } => {
                let task = match app.current_session_id.as_deref() {
                    Some(session_id) => match task_manager.as_ref() {
                        Some(manager) => {
                            manager
                                .get_task_for_interactive_session(&id, session_id)
                                .await
                        }
                        None => Err(anyhow::anyhow!("Task not found: {id}")),
                    },
                    None => Err(anyhow::anyhow!("Task not found: {id}")),
                };
                match task {
                    Ok(task) => open_task_pager(app, &task),
                    Err(err) => {
                        app.add_message(HistoryCell::System {
                            content: format!("Task lookup failed: {err}"),
                        });
                    }
                }
            }
            AppAction::TaskCancel { id } => {
                let cancellation = match app.current_session_id.as_deref() {
                    Some(session_id) => match task_manager.as_ref() {
                        Some(manager) => {
                            manager
                                .cancel_task_for_interactive_session(&id, session_id)
                                .await
                        }
                        None => Err(anyhow::anyhow!("Task not found: {id}")),
                    },
                    None => Err(anyhow::anyhow!("Task not found: {id}")),
                };
                match cancellation {
                    Ok(cancellation) => {
                        app.add_message(HistoryCell::System {
                            content: format!(
                                "Task {} status: {:?}",
                                cancellation.task.id, cancellation.task.status
                            ),
                        });
                    }
                    Err(err) => {
                        app.add_message(HistoryCell::System {
                            content: format!("Task cancel failed: {err}"),
                        });
                    }
                }
                refresh_active_task_panel(app).await;
            }
            AppAction::Automation(action) => {
                crate::tui::automation_routing::handle_action(app, config, action).await;
            }
            AppAction::ShellJob(action) => {
                handle_shell_job_action(app, action);
                // Immediately sync the task panel after cancel/poll so the
                // Activity sidebar stays accurate without waiting for the
                // next 2.5 s periodic refresh (#2937).
                refresh_active_task_panel(app).await;
            }
            AppAction::Mcp(action) => {
                handle_mcp_ui_action(app, engine_handle, config, action).await;
            }
            AppAction::SwitchWorkspace { workspace } => {
                switch_workspace(app, engine_handle, config, workspace).await;
            }
            AppAction::SwitchProfile { profile } => {
                let previous_profile = app.config_profile.clone();
                match codewhale_plugins::providers::load_config(
                    app.config_path.clone(),
                    Some(&profile),
                )
                .and_then(|new_config| {
                    validated_profile_default_route(&new_config)
                        .map(|validated_route| (new_config, validated_route))
                }) {
                    Ok((new_config, validated_route)) => {
                        let new_model = validated_route.model.clone();
                        apply_validated_profile_config(
                            app,
                            config,
                            &profile,
                            new_config,
                            &validated_route,
                        );
                        codewhale_runtime::config::initialize_cloud_facts(config);
                        // Rebuild the engine with the new config so API key/model/base URL take effect.
                        replace_tui_engine(app, config, engine_handle).await;
                        if !app.api_messages.is_empty() {
                            let _ = engine_handle
                                .send(Op::SyncSession {
                                    expected: None,
                                    control: app.session_sync_control(),
                                    session_id: app.current_session_id.clone(),
                                    messages: app.api_messages.as_ref().clone(),
                                    system_prompt: app.system_prompt.clone(),
                                    system_prompt_override: false,
                                    model: app.model.clone(),
                                    workspace: app.workspace.clone(),
                                    mode: app.mode,
                                    agent_preset: app.agent_preset(),
                                })
                                .await;
                        }
                        let provider = app.provider_identity_for_persistence();
                        let content = app
                            .tr(MessageId::ProfileSwitched)
                            .replace("{model}", &new_model)
                            .replace("{provider}", provider)
                            .replace("{name}", &profile);
                        app.add_message(HistoryCell::System { content });
                        app.show_command_result(
                            app.tr(MessageId::ProfileStatus).replace("{name}", &profile),
                            StatusToastLevel::Success,
                        );
                    }
                    Err(err) => {
                        app.config_profile = previous_profile;
                        app.show_command_result(
                            app.tr(MessageId::ProfileSwitchFailed)
                                .replace("{name}", &profile)
                                .replace("{error}", &err.to_string()),
                            StatusToastLevel::Error,
                        );
                    }
                }
            }
            AppAction::ShareSession { html } => {
                // The page was rendered and redacted by `/share confirm`
                // through the `/export` projection; only upload happens here.
                let share = crate::commands::share::perform_share(html).await;
                let level = if share.is_ok() {
                    StatusToastLevel::Success
                } else {
                    StatusToastLevel::Error
                };
                let status = match share {
                    Ok(url) => {
                        format!("Session shared as a secret gist (unlisted, not private): {url}")
                    }
                    Err(err) => format!("Share failed: {err}"),
                };
                app.add_message(HistoryCell::System {
                    content: status.clone(),
                });
                app.show_command_result(status, level);
            }
        }
    }

    Ok(false)
}

pub(crate) async fn apply_active_model_context_window_override(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    tokens: Option<u32>,
) {
    let identity = match app.admitted_provider_identity().cloned() {
        Ok(identity) => identity,
        Err(reason) => {
            app.show_command_result(reason, StatusToastLevel::Error);
            return;
        }
    };
    if app.auto_model
        || app.model.trim().is_empty()
        || app.model.trim().eq_ignore_ascii_case("auto")
    {
        app.show_command_result(
            "Select a concrete model before setting a per-model context window override."
                .to_string(),
            StatusToastLevel::Warning,
        );
        return;
    }
    let model = app.model.clone();
    let _ = persist_and_apply_model_context_window(
        app,
        engine_handle,
        config,
        &identity,
        &model,
        tokens,
        true,
    )
    .await;
}

async fn persist_and_apply_model_context_window(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: &codewhale_runtime::config::ProviderIdentity,
    model: &str,
    tokens: Option<u32>,
    emit_receipt: bool,
) -> bool {
    let mut next_config = config.clone();
    let prepared = next_config
        .set_model_context_window_for(identity, model, tokens)
        .and_then(|next_identity| {
            let route = codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
                &next_config,
                &next_identity,
                Some(model),
            )?;
            Ok((next_identity, route))
        });
    let (next_identity, route) = match prepared {
        Ok(prepared) => prepared,
        Err(err) => {
            app.show_command_result(
                format!("Failed to apply context window for {model}: {err}"),
                StatusToastLevel::Error,
            );
            return false;
        }
    };
    if let Err(err) = codewhale_runtime::config_persistence::persist_provider_model_context_window(
        app.config_path.as_deref(),
        config.account_profile.as_deref(),
        identity,
        model,
        tokens,
    ) {
        app.show_command_result(
            format!("Failed to save context window for {model}: {err}"),
            StatusToastLevel::Error,
        );
        return false;
    }
    *config = next_config;
    app.set_provider_identity_record(next_identity.clone());
    app.set_active_context_window_override(config, &next_identity);
    app.set_active_route_resolution(
        route.candidate.endpoint().base_url.clone(),
        route.candidate.limits(),
        route.context_window,
    );
    app.update_model_compaction_budget();
    apply_model_and_compaction_update(
        engine_handle,
        app.compaction_config(),
        app.mode,
        app.active_route_limits,
    )
    .await;
    if emit_receipt {
        let effective =
            codewhale_util::utils::format_context_window(u64::from(app.effective_context_window()));
        let message = match tokens {
            Some(tokens) => format!(
                "Context window for {model} set to {effective} ({tokens} tokens; saved to model_context_windows)."
            ),
            None => format!("Context window override for {model} cleared; using {effective}."),
        };
        app.show_command_result(message, StatusToastLevel::Success);
    }
    true
}

fn sync_active_session_after_catalog_refresh(app: &mut App, config: &Config) -> bool {
    let identity = app
        .admitted_provider_identity()
        .ok()
        .cloned()
        .or_else(|| config.active_provider_identity().ok());
    let Some(identity) = identity else {
        return false;
    };
    let model_selector = if app.auto_model {
        Some("auto")
    } else if !app.model.trim().is_empty() {
        Some(app.model.as_str())
    } else {
        None
    };
    let Ok(resolved) = codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
        config,
        &identity,
        model_selector,
    ) else {
        return false;
    };
    app.set_active_context_window_override(config, &resolved.identity);
    app.set_active_route_resolution(
        resolved.candidate.endpoint().base_url.clone(),
        resolved.candidate.limits(),
        resolved.context_window,
    );
    app.update_model_compaction_budget();
    true
}

/// Commit a successfully loaded profile and its validated route as one snapshot.
fn apply_validated_profile_config(
    app: &mut App,
    config: &mut Config,
    profile: &str,
    next_config: Config,
    route: &codewhale_engine::route_runtime::ValidatedRuntimeRoute,
) {
    *config = next_config;
    app.config_profile = Some(profile.to_string());
    app.refresh_model_settings(config);
    app.refresh_notification_settings(config);
    app.set_provider_identity_record(route.identity.clone());
    app.billing_presentation = codewhale_engine::route_billing::for_route(config, &route.identity);
    app.set_model_selection(route.model.clone());
    app.set_active_context_window_override(config, &route.identity);
    app.set_active_route_resolution(
        route.candidate.endpoint().base_url.clone(),
        route.candidate.limits(),
        route.context_window,
    );
    app.update_model_compaction_budget();
    app.last_billed_input_tokens = None;
    app.session.last_prompt_tokens = None;
    app.session.last_completion_tokens = None;
    maybe_warn_context_pressure(app);
}

/// Open this workspace's `.codewhale/hooks.toml` in `$EDITOR`.
///
/// The Hooks screen could only ever be read: it listed what was configured
/// and offered no way to configure anything. Rather than grow a second
/// authority over hook definitions inside the TUI, this hands the file to the
/// editor the user already has, seeds it with a commented template the first
/// time, and reloads the hook set on return so the screen reflects the edit
/// immediately.
fn edit_project_hooks_from_tui(terminal: &mut AppTerminal, app: &mut App, config: &Config) {
    // A home workspace may keep `.codewhale` on another volume behind a junction
    // the user made; the walk starts at the real directory there, so the user's
    // own relocation is not refused, while a link below it still is. Every other
    // workspace keeps itself as the root with `.codewhale` in the walked path.
    let (state_root, path) = codewhale_util::files::workspace_state_path(
        &app.workspace,
        std::path::Path::new("hooks.toml"),
    );
    // The editor takes the spelling the user would type. A resolved root is a
    // verbatim path on Windows, which several terminal editors will not open,
    // and the file is the same one either way.
    let editor_path = app.workspace.join(".codewhale").join("hooks.toml");
    // A link in `.codewhale` or at hooks.toml is never created through, and the
    // editor is not pointed at one: the file must really live in the state
    // directory.
    if let Err(error) = codewhale_util::files::reject_linked_path(&state_root, &path) {
        app.push_status_toast(
            format!("Could not use {}: {error}", path.display()),
            StatusToastLevel::Warning,
            Some(8_000),
        );
        return;
    }
    if !path.exists()
        && let Err(error) = codewhale_util::fs_confined::write(
            &state_root,
            &path,
            codewhale_engine::hooks::PROJECT_HOOKS_TEMPLATE.as_bytes(),
        )
    {
        app.push_status_toast(
            format!("Could not create {}: {error}", path.display()),
            StatusToastLevel::Warning,
            Some(8_000),
        );
        return;
    }

    let outcome = crate::tui::external_editor::spawn_editor_for_path(
        terminal,
        app.use_mouse_capture,
        app.use_bracketed_paste,
        &editor_path,
        // Open the file, not a position in it: this edits hooks.toml whole.
        None,
    );
    app.needs_redraw = true;

    match outcome {
        Ok(crate::tui::external_editor::EditorOutcome::Edited(_)) => {
            app.hooks = app.hooks.rebind(
                codewhale_engine::hooks::config::load_with_project_and_plugins(
                    config.hooks_config(),
                    &app.workspace,
                    Some(app.plugin_registry.as_ref()),
                ),
                app.workspace.clone(),
            );
            app.runtime_services.hook_executor = Some(std::sync::Arc::new(app.hooks.clone()));
            let reloaded = app.hooks.config();
            let mut content = format!(
                "Reloaded hooks from {} — {} configured.",
                editor_path.display(),
                reloaded.hooks.len()
            );
            // Project hooks are executable repository configuration; an
            // untrusted workspace parses them and then ignores them, which is
            // a silent no-op unless it is said out loud.
            if !codewhale_engine::hooks::workspace_allows_project_hooks(&app.workspace) {
                content.push_str(
                    " Project hooks are not approved for these exact contents. Use /hooks review, \
                     then /hooks approve <digest> after reviewing the commands.",
                );
            }
            if !reloaded.problems.is_empty() {
                content.push_str(&format!(
                    " {} entr{} rejected — see the Hooks screen.",
                    reloaded.problems.len(),
                    if reloaded.problems.len() == 1 {
                        "y"
                    } else {
                        "ies"
                    }
                ));
            }
            app.add_message(HistoryCell::System { content });
        }
        Ok(crate::tui::external_editor::EditorOutcome::Unchanged) => {
            app.push_status_toast(
                "Hooks unchanged.".to_string(),
                StatusToastLevel::Info,
                Some(4_000),
            );
        }
        Ok(crate::tui::external_editor::EditorOutcome::Cancelled) | Err(_) => {
            app.push_status_toast(
                format!("Editor did not save {}", path.display()),
                StatusToastLevel::Warning,
                Some(6_000),
            );
        }
    }
}

pub(crate) fn apply_workspace_runtime_state(app: &mut App, config: &Config, workspace: PathBuf) {
    app.workspace = workspace.clone();
    app.retire_event_notices(COORDINATION_LOCK_NOTICE);
    app.coordination_detail = None;
    app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&workspace);
    app.refresh_agent_approved_plugins_notice();
    for error in crate::commands::user_registry::install_plugin_registry(
        &workspace,
        app.plugin_registry.as_ref(),
    ) {
        tracing::warn!(target: "plugins", "{error}");
    }
    // A plugin that failed to load used to be invisible until someone
    // happened to open /plugin. Surface a one-line hint instead of leaving
    // the discovery result buried in the trace log; warnings stay quiet.
    let plugin_load_errors = app
        .plugin_registry
        .diagnostics()
        .iter()
        .filter(|diagnostic| {
            diagnostic.level == codewhale_plugins::types::PluginDiagnosticLevel::Error
        })
        .count();
    if plugin_load_errors > 0 {
        app.show_command_result(
            if plugin_load_errors == 1 {
                "1 plugin failed to load — /plugin for details".to_string()
            } else {
                format!("{plugin_load_errors} plugins failed to load — /plugin for details")
            },
            StatusToastLevel::Warning,
        );
    }
    app.active_skill = None;
    app.active_skill_provenance = None;
    // Switching workspace reloads the hook set (project hooks are per-repo)
    // but stays inside the same TUI session, so the session id is preserved.
    app.hooks = app.hooks.rebind(
        codewhale_engine::hooks::config::load_with_project_and_plugins(
            config.hooks_config(),
            &workspace,
            Some(app.plugin_registry.as_ref()),
        ),
        workspace.clone(),
    );
    app.skills_dir = crate::tui::app::resolve_skills_dir(&workspace, &config.skills_dir(), config);
    app.skills_config = std::sync::Arc::new(config.skills_config());
    app.project_context_pack_enabled = config.project_context_pack_enabled();
    app.refresh_skill_cache();
    app.workspace_context = None;
    app.workspace_is_linked_worktree = false;
    if let Ok(mut cell) = app.workspace_context_cell.lock() {
        *cell = None;
    }
    app.workspace_context_refreshed_at = None;
    app.file_tree = None;

    let shell_manager = codewhale_engine::tools::shell::new_shared_shell_manager(workspace);
    app.runtime_services.shell_manager = Some(shell_manager);
    app.runtime_services.hook_executor = Some(std::sync::Arc::new(app.hooks.clone()));
}

pub(crate) fn apply_hotbar_setup_saved(
    app: &mut App,
    config: &mut Config,
    bindings: Vec<codewhale_config::HotbarBindingToml>,
) {
    match codewhale_runtime::config_persistence::persist_hotbar_bindings(
        app.config_path.as_deref(),
        &bindings,
    ) {
        Ok(path) => {
            config.hotbar = Some(bindings);
            app.show_owned_command_result(
                StatusToastKind::HotbarSettings,
                format!("Hotbar bindings saved to {}", path.display()),
                StatusToastLevel::Success,
            );
        }
        Err(err) => {
            app.show_owned_command_result(
                StatusToastKind::HotbarSettings,
                format!("Failed to save Hotbar bindings: {err}"),
                StatusToastLevel::Error,
            );
            app.add_message(HistoryCell::System {
                content: format!("Failed to save Hotbar bindings: {err}"),
            });
        }
    }
    app.needs_redraw = true;
}

/// Rejoin a delivered choice to the conversation as the person's own message.
///
/// A choice is something they said, so it belongs in the transcript rather
/// than only inside the tool card that asked for it. As a real message it also
/// becomes a jump target: the pinned prompt header carries it once it scrolls
/// above the viewport, and a click returns to it.
///
/// The text is resolved before the request is settled, because settling drops
/// the question headers the text is built from.
///
/// The call card that asked the question is still an active-cell entry while
/// the turn is parked on it, so the answer must not simply be appended to
/// history — it would paint above the very call that asked for it. Landing
/// that card first and then appending the answer makes the answer a real
/// history cell at once, so the pinned header can carry it and jump back to it
/// while the turn is still running.
///
/// That flush is only taken when the answered card is the only thing the
/// active cell holds. `flush_active_cell` finalizes the whole cell, not one
/// entry: it clears `exploring_entries` and the completion timestamps a
/// still-running sibling needs, and a card started after the flush would paint
/// below the answer even though the model issued both calls in one message.
/// A single entry that is not the answered call has the same problem — a
/// nested `request_user_input` under `execute_tools` leaves `execute_tools`
/// alone in the cell — so the test names the call rather than counting
/// entries. A cell that holds other work keeps the answer beside its card, and
/// the answer reaches history with the rest of the turn.
pub(crate) fn record_user_input_answer(app: &mut App, tool_id: &str, answer: Option<String>) {
    let Some(message) = answer
        .filter(|content| !content.trim().is_empty())
        .map(|content| HistoryCell::Answer { content })
    else {
        return;
    };
    let answered_alone = app.active_cell.as_ref().is_none_or(|active| {
        active.is_empty()
            || (active.entry_count() == 1 && active.entry_index_for_tool(tool_id).is_some())
    });
    if answered_alone {
        app.flush_active_cell();
        app.add_message(message);
    } else if let Some(active_cell) = app.active_cell.as_mut() {
        active_cell.push_untracked(message);
        app.bump_active_cell_revision();
    }
}

pub(crate) fn settle_user_input_request(app: &mut App, tool_id: &str) -> bool {
    app.retire_action_notices(Some(tool_id));
    let removed_view = app.view_stack.remove_user_input_by_id(tool_id);
    let matched = app
        .pending_user_input_prompt
        .as_ref()
        .is_some_and(|(id, _)| id == tool_id);
    if matched {
        app.pending_user_input_prompt = None;
    }
    app.needs_redraw |= removed_view || matched;
    matched
}

pub(crate) fn settle_pending_human_requests(app: &mut App) {
    if let Some((id, _)) = app.pending_user_input_prompt.as_ref() {
        let id = id.clone();
        settle_user_input_request(app, &id);
    }
    // A completed/cancelled parent turn cannot still await an approval.
    // Children own their separate lifecycle and may legitimately remain live.
    for id in app.view_stack.tool_decision_request_ids() {
        if !codewhale_engine::tools::subagent::SubAgentManager::is_child_approval_id(&id) {
            crate::tui::pending_requests::retire(app, &id);
            app.retire_action_notices(Some(&id));
        }
    }
}

/// The Engine's terminal tool event retires the exact request even when its
/// presentation is filtered after a local cancel. An outer Code Mode call's
/// completion cannot settle a different, inner request id.
pub(crate) fn observe_human_request_settlement(app: &mut App, event: &EngineEvent) {
    match event {
        EngineEvent::UserInputClosed { id, .. } => {
            settle_user_input_request(app, id);
        }
        EngineEvent::ToolCallComplete { id, .. } => {
            settle_user_input_request(app, id);
            crate::tui::pending_requests::retire(app, id);
        }
        EngineEvent::TurnComplete { .. }
            if !(app.suppress_stream_events_until_turn_complete && app.is_loading) =>
        {
            settle_pending_human_requests(app);
        }
        _ => {}
    }
}

pub(crate) fn note_human_decision_delivered(app: &mut App, tool_id: &str) {
    crate::tui::tool_routing::clear_exec_card_approval_hold(app, tool_id);
    if (app.is_loading || matches!(app.runtime_turn_status.as_deref(), Some("in_progress")))
        && !app.suppress_stream_events_until_turn_complete
        && !crate::tui::pending_requests::is_foreign_child_request(app, tool_id)
    {
        // The reply resumes Engine work before its next event reaches this
        // frame. Give that work its own inactivity window after a long wait.
        app.turn_last_activity_at = Some(Instant::now());
    }
}

pub(crate) fn apply_user_input_submission_result(app: &mut App, tool_id: &str, result: Result<()>) {
    match result {
        Ok(()) => {
            if settle_user_input_request(app, tool_id) {
                note_human_decision_delivered(app, tool_id);
            }
        }
        Err(error) => {
            tracing::warn!(tool_id, error = %error, "user input submit failed");
            if let Some((id, request)) = app
                .pending_user_input_prompt
                .as_ref()
                .filter(|(id, _)| id == tool_id)
                .cloned()
            {
                app.view_stack
                    .push(UserInputView::new(id, request, app.ui_locale));
            }
            app.push_status_toast_record(
                StatusToast::new(
                    app.tr(MessageId::NotificationInputSubmitFailed)
                        .replace("{error}", &error.to_string()),
                    StatusToastLevel::Error,
                    Some(App::STICKY_ERROR_TTL_MS),
                )
                .for_event(format!("input-submit:{tool_id}")),
            );
        }
    }
}

pub(crate) async fn apply_approval_decision(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    event: ApprovalDecisionEvent,
) -> bool {
    if let Some(handled) = crate::tui::external_agent::handle_external_approval_decision(
        app,
        &event.tool_id,
        &event.decision,
    ) {
        return handled;
    }
    let approved = matches!(
        event.decision,
        ReviewDecision::Approved | ReviewDecision::ApprovedForSession
    );
    let result = match event.decision {
        ReviewDecision::Abort
            if codewhale_engine::tools::subagent::SubAgentManager::is_child_approval_id(
                &event.tool_id,
            ) =>
        {
            return false;
        }
        ReviewDecision::Abort => {
            engine_handle.cancel();
            mark_active_turn_cancelled_locally(app);
            app.show_command_result(
                parent_stop_status(app, "Request cancelled"),
                StatusToastLevel::Warning,
            );
            return false;
        }
        ReviewDecision::Approved | ReviewDecision::ApprovedForSession => {
            engine_handle.approve_tool_call(event.tool_id.clone()).await
        }
        ReviewDecision::Denied if event.timed_out => {
            engine_handle
                .deny_tool_call_timed_out(event.tool_id.clone())
                .await
        }
        ReviewDecision::Denied => engine_handle.deny_tool_call(event.tool_id.clone()).await,
    };
    if let Err(error) = result {
        app.show_command_result(
            format!("Approval was not accepted: {error}"),
            StatusToastLevel::Error,
        );
        return false;
    }
    if event.decision == ReviewDecision::ApprovedForSession {
        // Only the lossy grouping key is stored: a session grant is scoped to
        // the command family (e.g. `shell:git status`), never to the whole
        // tool — approving one shell command must not approve every shell
        // command for the session (ops R2). The tool name is recorded as
        // audit evidence, not as a grant.
        codewhale_runtime::audit::log_sensitive_event(
            "tool.approval.session_grant",
            serde_json::json!({
                "tool_name": event.tool_name,
                "grouping_key": event.approval_grouping_key,
            }),
        );
        app.approval_session_approved
            .insert(event.approval_grouping_key.clone());
    }

    let rules_persisted = matches!(
        event.decision,
        ReviewDecision::Approved | ReviewDecision::ApprovedForSession
    ) && !event.persistent_rules.is_empty()
        && !event.timed_out
        && persist_rules_from_approval(app, config, &event.persistent_rules);

    if event.decision == ReviewDecision::Denied && !event.timed_out {
        app.approval_session_denied.insert(event.approval_key);
    }
    crate::tui::pending_requests::resolve(app, &event.tool_id);
    app.remote_control
        .resolve_pending_approval(&event.tool_id, approved);
    note_human_decision_delivered(app, &event.tool_id);
    app.retire_action_notices(Some(&event.tool_id));
    if !event.timed_out
        && let Some(subject) = event.subject
    {
        let (outcome, receipt_subject) = if event.decision == ReviewDecision::Approved
            && rules_persisted
            && event
                .persistent_rules
                .iter()
                .any(|rule| rule.action == codewhale_execpolicy::PermissionAction::Allow)
        {
            let pattern = crate::tui::approval::format_allow_rules_pattern(&event.persistent_rules)
                .unwrap_or(subject);
            (
                crate::tui::history::ApprovalReceiptOutcome::AlwaysAllowedInRepo,
                pattern,
            )
        } else {
            let outcome = match event.decision {
                ReviewDecision::Approved => {
                    crate::tui::history::ApprovalReceiptOutcome::AllowedOnce
                }
                ReviewDecision::ApprovedForSession => {
                    crate::tui::history::ApprovalReceiptOutcome::AllowedInConversation
                }
                ReviewDecision::Denied => crate::tui::history::ApprovalReceiptOutcome::Denied,
                ReviewDecision::Abort => unreachable!(),
            };
            (outcome, subject)
        };
        let receipt = HistoryCell::ApprovalReceipt(crate::tui::history::ApprovalReceiptCell::new(
            outcome,
            receipt_subject,
        ));
        if let Some(active_cell) = app.active_cell.as_mut() {
            active_cell.push_untracked(receipt);
            app.bump_active_cell_revision();
        } else {
            app.add_message(receipt);
        }
    }
    true
}

pub(crate) fn validate_setup_runtime_preset(
    app: &App,
    config: &Config,
    preset: crate::tui::setup::SetupRuntimePreset,
) -> Result<()> {
    if let Some(source) = config.runtime_preset_blocker(
        app.config_path.as_deref(),
        app.config_profile.as_deref(),
        &app.workspace,
    ) {
        anyhow::bail!(
            "Runtime presets cannot override {source}; change that controlling source first"
        );
    }
    if preset == crate::tui::setup::SetupRuntimePreset::HighTrustLocal {
        let approval = config.approval_policy_control(
            app.config_path.as_deref(),
            app.config_profile.as_deref(),
            &app.workspace,
        );
        if !approval.editable_root() {
            anyhow::bail!(
                "Full Access cannot override {}; change that controlling source first",
                approval.label()
            );
        }
    }
    Ok(())
}

pub(crate) fn persist_setup_runtime_preset(
    app_config_path: Option<PathBuf>,
    preset: crate::tui::setup::SetupRuntimePreset,
    state: codewhale_config::SetupState,
) -> Result<()> {
    let settings_path = Settings::path().context("failed to resolve settings path")?;
    let settings_snapshot = RuntimePresetFileSnapshot::capture(settings_path)?;
    // The preset's settings read, its config-document write, and its settings
    // write are one durable transaction with file-snapshot rollback. Hold the
    // settings transaction lock across all of it so a concurrent writer (a queued
    // mode/thinking drain, the Shift+Tab posture write) can neither be lost by
    // this save nor be reverted by the rollback.
    // Every durable write happens inside this closure, so the settings lock is
    // released before live state moves below.
    codewhale_runtime::settings::with_settings_transaction(|settings_transaction| {
        let mut settings = settings_transaction
            .load()
            .context("failed to load settings")?;
        settings.set("default_mode", preset.default_mode())?;
        settings.permission_posture = Some(preset.permission_posture().to_string());

        // Persist into the same file Config::load actually selected. A missing
        // explicit env target remains authoritative for both reads and writes;
        // an invalid target fails here instead of selecting a different file.
        let selected_config_path =
            codewhale_runtime::config::resolve_load_config_path(app_config_path.clone())?
                .or_else(|| app_config_path.clone());
        let config_path = codewhale_runtime::config_persistence::config_toml_path(
            selected_config_path.as_deref(),
        )
        .context("failed to resolve config path")?;
        let config_snapshot = RuntimePresetFileSnapshot::capture(config_path.clone())?;
        if let Err(error) = codewhale_runtime::config_persistence::mutate_config_document(
            &config_path,
            |document| {
                if let Some(policy) = preset.approval_policy() {
                    codewhale_runtime::config_persistence::set_document_value(
                        document,
                        &["approval_policy"],
                        policy,
                    )?;
                } else {
                    codewhale_runtime::config_persistence::unset_document_value(
                        document,
                        &["approval_policy"],
                    )?;
                }
                codewhale_runtime::config_persistence::set_document_value(
                    document,
                    &["allow_shell"],
                    preset.allow_shell(),
                )?;
                codewhale_runtime::config_persistence::set_document_value(
                    document,
                    &["sandbox_mode"],
                    preset.sandbox_mode(),
                )
            },
        )
        .context("failed to persist runtime posture")
        {
            return Err(runtime_preset_error_with_rollback(
                error,
                &[&settings_snapshot, &config_snapshot],
            ));
        }
        if let Err(error) = settings_transaction
            .save(&settings)
            .context("failed to save settings")
        {
            return Err(runtime_preset_error_with_rollback(
                error,
                &[&settings_snapshot, &config_snapshot],
            ));
        }
        if let Err(error) = state
            .save()
            .context("failed to persist setup runtime posture state")
        {
            return Err(runtime_preset_error_with_rollback(
                error,
                &[&settings_snapshot, &config_snapshot],
            ));
        }
        Ok(())
    })
}

pub(crate) fn commit_setup_runtime_preset_live_state(
    app: &mut App,
    config: &mut Config,
    preset: crate::tui::setup::SetupRuntimePreset,
) -> String {
    // Durable writes succeeded as one transaction. Only now may live state
    // move to the new posture.
    if let Some(policy) = preset.approval_policy() {
        config.approval_policy = Some(policy.to_string());
        app.mark_approval_policy_locked();
    } else {
        config.approval_policy = None;
        app.clear_saved_approval_policy_lock();
    }
    config.allow_shell = Some(preset.allow_shell());
    config.sandbox_mode = Some(preset.sandbox_mode().to_string());
    app.configured_sandbox_mode = config.sandbox_mode.clone();
    app.configured_sandbox_network = config.sandbox_network_access;

    let approval_mode = ApprovalMode::from_config_value(
        preset
            .approval_policy()
            .unwrap_or(preset.permission_posture()),
    )
    .unwrap_or(ApprovalMode::Suggest);
    let trust_mode = match preset {
        crate::tui::setup::SetupRuntimePreset::AskFirst => false,
        crate::tui::setup::SetupRuntimePreset::NormalAgent => app.agent_trust_baseline(),
        crate::tui::setup::SetupRuntimePreset::HighTrustLocal => true,
    };
    app.set_agent_runtime_baseline(preset.allow_shell(), trust_mode, approval_mode);
    let mode = AppMode::from_setting(preset.default_mode());
    app.set_mode(mode);
    app.needs_redraw = true;

    format!("Applied {}.", preset.result_summary())
}

#[cfg(test)]
pub(crate) fn apply_setup_runtime_preset(
    app: &mut App,
    config: &mut Config,
    preset: crate::tui::setup::SetupRuntimePreset,
    state: codewhale_config::SetupState,
) -> Result<String> {
    validate_setup_runtime_preset(app, config, preset)?;
    persist_setup_runtime_preset(app.config_path.clone(), preset, state)?;
    Ok(commit_setup_runtime_preset_live_state(app, config, preset))
}

pub(crate) fn apply_backtrack(app: &mut App, depth: usize) {
    let Some(history_idx) = find_user_cell_index_from_tail(app, depth) else {
        app.show_command_result(
            "Backtrack target no longer present".to_string(),
            StatusToastLevel::Warning,
        );
        return;
    };

    // Snapshot the user text before truncating so we can refill the
    // composer.
    let user_text = match app.history.get(history_idx) {
        Some(HistoryCell::User { content }) => content.clone(),
        _ => String::new(),
    };

    // Trim the visible transcript at the chosen user cell. Per-cell
    // revisions and tool-cell maps are kept consistent through
    // `App::truncate_history_to`.
    app.truncate_history_to(history_idx);

    // Hand the dropped text back to the user so they can edit + resend.
    app.input = user_text;
    app.cursor_position = app.input.chars().count();

    // Close the overlay, refresh sticky-tail flag, and surface a hint.
    if app.view_stack.top_kind() == Some(ModalKind::LiveTranscript) {
        app.view_stack.pop();
    }
    // Backtrack rewinds the conversation only. State the file fact first,
    // and name the command that rolls the files back.
    app.show_command_result(
        "Files not changed. Use /restore. Conversation rewound.".to_string(),
        StatusToastLevel::Info,
    );
    app.scroll_to_bottom();
    app.mark_history_updated();
    app.needs_redraw = true;
}

pub(crate) async fn apply_provider_picker_custom_provider(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    provider_id: String,
    base_url: String,
    model: Option<String>,
    api_key_env: Option<String>,
) -> bool {
    let written = match codewhale_runtime::config_persistence::persist_custom_provider(
        app.config_path.as_deref(),
        &provider_id,
        &base_url,
        model.as_deref(),
        api_key_env.as_deref(),
    ) {
        Ok(path) => path,
        Err(err) => {
            app.add_message(HistoryCell::System {
                content: format!("Failed to save custom provider {provider_id}: {err}"),
            });
            app.show_route_receipt(
                "Custom provider was not saved.".to_string(),
                StatusToastLevel::Warning,
            );
            return false;
        }
    };

    config.provider = Some(provider_id.clone());
    let entry = config
        .providers
        .get_or_insert_with(ProvidersConfig::default)
        .custom
        .entry(provider_id.clone())
        .or_default();
    entry.kind = Some("openai-compatible".to_string());
    entry.base_url = Some(base_url.trim().trim_end_matches('/').to_string());
    if provider_id == "ds4" && codewhale_runtime::config::base_url_uses_local_host(&base_url) {
        entry.context_window = Some(100_000);
    }
    entry.model = model.clone().and_then(|value| {
        let value = value.trim().to_string();
        (!value.is_empty()).then_some(value)
    });
    let keyless_local = provider_id == "ds4"
        && api_key_env
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
        && codewhale_runtime::config::base_url_uses_local_host(&base_url);
    entry.api_key_env = api_key_env.and_then(|value| {
        let value = value.trim().to_string();
        (!value.is_empty()).then_some(value)
    });
    entry.auth_mode = keyless_local.then(|| "none".to_string());

    app.show_route_receipt(
        format!(
            "Custom provider {provider_id} saved to {}",
            written.display()
        ),
        StatusToastLevel::Success,
    );
    let identity = match config.resolve_provider_pin_identity(&provider_id) {
        Ok(identity) if identity.provider == ProviderKind::Custom => identity,
        Ok(_) => {
            app.push_status_toast(
                "Saved custom route changed transport identity.",
                StatusToastLevel::Error,
                Some(8_000),
            );
            sync_config_provider_from_app(config, app);
            return false;
        }
        Err(reason) => {
            app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
            sync_config_provider_from_app(config, app);
            return false;
        }
    };
    let switched = switch_provider(app, engine_handle, config, identity, model).await;
    if !switched {
        sync_config_provider_from_app(config, app);
    }
    switched
}

async fn reopen_provider_picker_list(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &Config,
    selected_provider_id: Option<String>,
    catalog_view: bool,
) {
    let runtime_status = query_provider_runtime_status(engine_handle).await;
    app.provider_picker_memory = Some(crate::tui::app::ProviderPickerMemory {
        catalog_view,
        selected_provider_id,
    });
    app.view_stack.push(
        crate::tui::provider_picker::ProviderPickerView::new_with_runtime_status_and_memory(
            app.api_provider,
            config,
            runtime_status,
            app.provider_picker_memory.as_ref(),
        )
        .with_locale(app.ui_locale)
        .with_provider_health(&app.provider_health),
    );
    app.needs_redraw = true;
}

pub(crate) async fn apply_provider_picker_test_connection(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    catalog_view: bool,
) {
    apply_provider_picker_test_connection_with_verifier(
        app,
        engine_handle,
        config,
        identity,
        catalog_view,
        &LiveProviderKeyVerifier,
    )
    .await;
}

/// One plain sentence for a key the provider did not accept, with the next
/// step, in place of the provider's raw reply (#6566). Only a failure with no
/// plain reading keeps a sanitized, bounded excerpt of that reply.
fn plain_key_verification_error(app: &App, reason: &str, api_key: &str) -> String {
    use codewhale_error_taxonomy::ErrorCategory;
    match provider_verification_error_category(reason) {
        ErrorCategory::Authentication => app.tr(MessageId::ProviderKeyRejected).into_owned(),
        ErrorCategory::Authorization => app.tr(MessageId::ProviderKeyForbidden).into_owned(),
        ErrorCategory::Network | ErrorCategory::Timeout => {
            app.tr(MessageId::ProviderKeyUnreachable).into_owned()
        }
        _ => app
            .tr(MessageId::ProviderKeyCheckFailed)
            .replace("{reason}", &sanitize_probe_status(reason, api_key)),
    }
}

fn sanitize_probe_status(reason: &str, api_key: &str) -> String {
    let mut text = reason.to_string();
    if let Some(rest) = reason.strip_prefix("HTTP ")
        && let Some((code, body)) = rest.split_once(':')
        && let Ok(status) = code.trim().parse::<u16>()
    {
        text = codewhale_engine::llm_client::sanitize_http_error_body(None, status, body.trim());
    }
    let secret = api_key.trim();
    if !secret.is_empty() {
        text = text.replace(secret, "***");
    }
    codewhale_util::utils::truncate_with_ellipsis(text.trim(), 120, "…")
}

pub(crate) async fn apply_provider_picker_test_connection_with_verifier(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    catalog_view: bool,
    verifier: &dyn ProviderKeyVerifier,
) {
    if let Err(reason) = config.verify_provider_identity(&identity) {
        app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
        return;
    }
    let provider = identity.provider;
    let mut scoped_config = config.clone();
    if let Err(reason) = scoped_config.scope_to_provider_identity(&identity) {
        app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
        return;
    }
    let selected_id = Some(identity.key.to_string());
    let base_url = scoped_config.active_route_base_url();
    if !codewhale_engine::client::provider_api_key_verification_is_observed_for_route(
        provider, &base_url,
    ) {
        app.push_status_toast(
            app.tr(MessageId::ProviderTestConnectionNoEndpoint)
                .replace("{provider}", identity.key.as_str()),
            StatusToastLevel::Warning,
            Some(8_000),
        );
        reopen_provider_picker_list(app, engine_handle, config, selected_id, catalog_view).await;
        return;
    }
    let api_key = match scoped_config.active_route_api_key_read_only() {
        Ok(key) if !key.trim().is_empty() => key,
        _ => {
            app.push_status_toast(
                app.tr(MessageId::ProviderTestConnectionNeedKey)
                    .replace("{provider}", identity.key.as_str()),
                StatusToastLevel::Warning,
                Some(8_000),
            );
            reopen_provider_picker_list(app, engine_handle, config, selected_id, catalog_view)
                .await;
            return;
        }
    };
    let model = scoped_config.default_model();
    let outcome = verifier.verify(provider, &api_key, &base_url).await;
    if let Err(reason) = config.verify_provider_identity(&identity) {
        app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
        return;
    }
    match outcome {
        Ok(roster) => {
            if scoped_config
                .active_route_api_key_read_only()
                .is_ok_and(|current| current == api_key)
            {
                publish_verified_roster(&scoped_config, &identity, &base_url, roster);
            }
            app.provider_health.record_models_probe_success(
                &scoped_config,
                &identity,
                &model,
                codewhale_config::credentials::CredentialGeneration::derive(
                    &base_url,
                    &codewhale_secrets::normalize_api_key(&api_key),
                ),
            );
            app.push_status_toast(
                app.tr(MessageId::ProviderConnectionChecked).into_owned(),
                StatusToastLevel::Success,
                Some(8_000),
            );
        }
        Err(reason) => {
            let safe = sanitize_probe_status(&reason, &api_key);
            app.provider_health.record_models_probe_failure(
                &scoped_config,
                &identity,
                &model,
                codewhale_config::credentials::CredentialGeneration::derive(
                    &base_url,
                    &codewhale_secrets::normalize_api_key(&api_key),
                ),
                provider_verification_error_category(&reason),
                &safe,
            );
            app.push_status_toast(
                app.tr(MessageId::ProviderTestConnectionFailed)
                    .replace("{provider}", identity.key.as_str())
                    .replace("{error}", &safe),
                StatusToastLevel::Error,
                Some(8_000),
            );
        }
    }
    reopen_provider_picker_list(app, engine_handle, config, selected_id, catalog_view).await;
}

pub(crate) async fn apply_provider_picker_api_key(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    api_key: String,
    base_url: Option<String>,
) {
    apply_provider_picker_api_key_with_verifier(
        app,
        engine_handle,
        config,
        identity,
        api_key,
        base_url,
        &LiveProviderKeyVerifier,
    )
    .await;
}

pub(crate) async fn apply_provider_picker_api_key_with_verifier(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    api_key: String,
    base_url_override: Option<String>,
    verifier: &dyn ProviderKeyVerifier,
) {
    if let Err(reason) = config.verify_provider_identity(&identity) {
        app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
        return;
    }
    let provider = identity.provider;
    let mut scoped_config = config.clone();
    if let Err(reason) = scoped_config.scope_to_provider_identity(&identity) {
        app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
        return;
    }
    // #4526: a billing route chosen in the wizard is applied to the scoped
    // clone only, so the key is probed against the endpoint it will be saved
    // for without touching the on-disk config before the user confirms.
    if let Some(base_url) = base_url_override.clone()
        && let Err(reason) = scoped_config.set_provider_base_url_override(&identity, Some(base_url))
    {
        app.push_status_toast(reason.to_string(), StatusToastLevel::Error, Some(8_000));
        return;
    }
    // #3875: verify the key against the provider before opening the rest of
    // the guided flow. Nothing is persisted until the confirm stage.
    // Resolve the effective route, including compatibility routes whose
    // endpoint is selected by auth mode (notably a legacy Kimi CLI import).
    // This prevents a replacement Kimi Code API key from being probed against
    // the ordinary Moonshot endpoint.
    let base_url = scoped_config.active_route_base_url();
    let outcome = verifier.verify(provider, &api_key, &base_url).await;
    if let Err(reason) = config.verify_provider_identity(&identity) {
        app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
        return;
    }
    match outcome {
        Ok(roster) => {
            let verified = roster.as_ref().map(|list| {
                list.offerings
                    .iter()
                    .map(|row| row.wire_model_id.clone())
                    .collect()
            });
            let preferred = app
                .view_stack
                .top_model_picker()
                .and_then(|picker| picker.intended_model(&identity));
            // Before the model pick reads the route roster: list what this
            // key can call today, not catalog rows the provider has retired.
            if scoped_config
                .set_provider_api_key_override(&identity, Some(api_key.clone()))
                .is_ok()
                && scoped_config
                    .active_route_api_key_read_only()
                    .is_ok_and(|current| current == codewhale_secrets::normalize_api_key(&api_key))
            {
                publish_verified_roster(&scoped_config, &identity, &base_url, roster);
            }
            // Keep the readiness row aligned with the live check the wizard
            // just completed. This probe only proves the endpoint and
            // credentials are reachable: the model is chosen after the probe,
            // so record a distinct connection-checked state rather than
            // claiming the model is ready. Providers without a real `/models`
            // probe remain unchecked.
            let observed =
                codewhale_engine::client::provider_api_key_verification_is_observed_for_route(
                    provider, &base_url,
                );
            if observed {
                let verified_model = scoped_config.default_model();
                app.provider_health.record_models_probe_success(
                    &scoped_config,
                    &identity,
                    &verified_model,
                    codewhale_config::credentials::CredentialGeneration::derive(
                        &base_url,
                        &codewhale_secrets::normalize_api_key(&api_key),
                    ),
                );
            }
            // Key is valid — continue the guided flow at model pick without
            // writing the secret yet.
            let runtime_status = query_provider_runtime_status(engine_handle).await;
            if let Some(picker) =
                crate::tui::provider_picker::ProviderPickerView::new_for_model_pick_after_validation(
                    app.api_provider,
                    &identity,
                    &scoped_config,
                    runtime_status,
                    api_key,
                    base_url_override,
                )
                .map(|mut picker| {
                    picker.select_verified_model(preferred.as_deref(), verified.as_ref(), observed);
                    picker
                        .with_locale(app.ui_locale)
                        .with_provider_health(&app.provider_health)
                })
            {
                let has_choices = picker.has_model_choices();
                app.view_stack.push(picker);
                let (message, level) = if !has_choices {
                    (MessageId::ProviderNoCatalogModels, StatusToastLevel::Warning)
                } else if observed {
                    (MessageId::ProviderConnectionCheckedPickModel, StatusToastLevel::Success)
                } else {
                    (MessageId::ProviderCustomFormModel, StatusToastLevel::Info)
                };
                app.show_route_receipt(app.tr(message).into_owned(), level);
            } else {
                app.show_route_receipt(app.tr(MessageId::ProviderPickerNotReopened).into_owned(), StatusToastLevel::Warning);
            }
            app.needs_redraw = true;
        }
        Err(reason) => {
            // Verification failed - keep the picker open at the key-entry
            // stage with the provider's actual error so the user can fix
            // the key instead of dead-ending with a status toast. Name the
            // endpoint the probe actually used: a 401 from the wrong host
            // (a legacy root `base_url` leaking into this route, say) is
            // otherwise indistinguishable from a bad key. The provider's raw
            // reply (often truncated JSON) is not the message: say what went
            // wrong and what to do next in plain words (#6566).
            let plain = plain_key_verification_error(app, &reason, &api_key);
            let reason = match codewhale_engine::llm_client::base_url_authority(&base_url) {
                Some(authority) => format!("{plain} ({authority})"),
                None => plain.clone(),
            };
            let runtime_status = query_provider_runtime_status(engine_handle).await;
            if let Some(picker) =
                crate::tui::provider_picker::ProviderPickerView::new_for_key_entry_with_error(
                    app.api_provider,
                    &identity,
                    &scoped_config,
                    runtime_status,
                    reason,
                )
                .map(|picker| {
                    picker
                        .with_locale(app.ui_locale)
                        .with_provider_health(&app.provider_health)
                })
            {
                app.view_stack.push(picker);
                app.show_route_receipt(plain, StatusToastLevel::Error);
            } else {
                app.show_route_receipt(
                    format!("{plain} {}", app.tr(MessageId::ProviderPickerNotReopened)),
                    StatusToastLevel::Error,
                );
            }
            app.needs_redraw = true;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn apply_provider_picker_setup_confirmed(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    api_key: String,
    model: String,
    context_window: Option<u32>,
    base_url: Option<String>,
) -> bool {
    use codewhale_runtime::config::{
        save_api_key_for_identity, save_provider_base_url_for_identity,
        save_provider_context_window_for_identity, save_provider_model_for_identity,
    };

    if let Err(reason) = config.verify_provider_identity(&identity) {
        app.show_route_receipt(reason, StatusToastLevel::Error);
        return false;
    }
    if identity.persisted_id().is_none() {
        app.show_route_receipt(
            "Choose the exact custom provider table before changing its credentials or endpoint.",
            StatusToastLevel::Error,
        );
        return false;
    }
    let provider = identity.provider;

    let model = model.trim().to_string();
    if model.is_empty() {
        let message = format!(
            "Cannot finish {} setup: default model is empty.\nProvider unchanged.",
            provider.as_str()
        );
        app.add_message(HistoryCell::System {
            content: message.clone(),
        });
        app.show_route_receipt(message, StatusToastLevel::Error);
        return false;
    }

    // #4526: the wizard's billing-route choice is written before the key so the
    // credential is saved onto the route it was verified against. It lands only
    // in that provider's own `base_url`; failing here aborts before any secret
    // is persisted rather than leaving a key on the wrong endpoint.
    if let Some(base_url) = base_url.as_deref() {
        if let Err(err) = save_provider_base_url_for_identity(&identity, config, base_url) {
            let message = format!(
                "Failed to save {} endpoint `{base_url}`: {err}\nProvider unchanged.",
                provider.as_str()
            );
            app.add_message(HistoryCell::System {
                content: message.clone(),
            });
            app.show_route_receipt(message, StatusToastLevel::Error);
            return false;
        }
        if let Err(reason) =
            config.set_provider_base_url_override(&identity, Some(base_url.to_string()))
        {
            app.show_route_receipt(reason.to_string(), StatusToastLevel::Error);
            return false;
        }
    }

    // Persist key first via the existing comment-preserving path, then pin the
    // chosen default model on the same document when the provider uses a
    // `[providers.<name>]` table.
    let save_confirmation;
    match save_api_key_for_identity(&identity, config, &api_key) {
        Ok(saved) => {
            // #5195: name where the key actually landed (secret store backend
            // + credential-free config metadata) and the scope it is visible
            // from — credential writes are rescoped to the user-global config,
            // so the key is available in every folder.
            let destination = saved.describe();
            if let Err(err) = save_provider_model_for_identity(&identity, config, &model) {
                let note = format!(
                    "Saved {} API key to {destination} (available in all folders), but failed to pin model `{model}`: {err}",
                    provider.as_str(),
                );
                app.add_message(HistoryCell::System {
                    content: note.clone(),
                });
                save_confirmation = (note, StatusToastLevel::Warning);
            } else if let Some(context_window) = context_window {
                if let Err(err) =
                    save_provider_context_window_for_identity(&identity, config, context_window)
                {
                    let note = format!(
                        "Saved {} API key and model to {destination} (available in all folders), but failed to save context window: {err}",
                        provider.as_str(),
                    );
                    app.add_message(HistoryCell::System {
                        content: note.clone(),
                    });
                    save_confirmation = (note, StatusToastLevel::Warning);
                } else {
                    save_confirmation = (
                        format!(
                            "Saved {} API key, model, and context window to {destination} (available in all folders)",
                            provider.as_str(),
                        ),
                        StatusToastLevel::Success,
                    );
                }
            } else {
                save_confirmation = (
                    format!(
                        "Saved {} API key and model to {destination} (available in all folders)",
                        provider.as_str(),
                    ),
                    StatusToastLevel::Success,
                );
            }
            app.api_key_env_only = false;
        }
        Err(err) => {
            let message = format!(
                "Failed to save {} API key: {err}\nProvider unchanged.",
                provider.as_str()
            );
            app.add_message(HistoryCell::System {
                content: message.clone(),
            });
            app.show_route_receipt(message, StatusToastLevel::Error);
            return false;
        }
    }

    if let Err(reason) = config
        .scope_to_provider_identity(&identity)
        .and_then(|()| mirror_saved_model_in_config(config, &identity, model.clone()))
        .and_then(|()| {
            context_window.map_or(Ok(()), |window| {
                mirror_saved_context_window_in_config(config, &identity, window)
            })
        })
        .and_then(|()| mirror_saved_api_key_in_config(config, &identity, api_key))
    {
        app.show_route_receipt(reason, StatusToastLevel::Error);
        return false;
    }
    let switched = switch_provider(app, engine_handle, config, identity, Some(model)).await;
    // The switch overwrites the status line with the route summary (the full
    // summary also lands in the transcript), so the save confirmation is
    // applied last — it is the answer to the action the user just confirmed.
    if switched {
        app.finish_route_step(save_confirmation.0, save_confirmation.1);
    }
    switched
}

pub(crate) async fn apply_codewhale_owned_login(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    provider: ProviderKind,
    pending: codewhale_runtime::oauth::PendingOAuthLogin,
    status_prefix: &str,
    login_kind: &str,
) -> bool {
    let path = app.config_path.clone();
    let mut live = config.clone();
    let activation = tokio::task::spawn_blocking(move || {
        codewhale_runtime::oauth::activate_login(pending, path.as_deref(), Some(&mut live))
            .map(|activation| (activation, live))
    })
    .await
    .map_err(|error| anyhow::anyhow!("OAuth activation worker failed: {error}"))
    .and_then(|result| result);
    match activation {
        Ok((activation, live)) => {
            config.refresh_provider_routes_from(&live);
            // The account line goes to the transcript: the status line is
            // overwritten by the route summary once the switch lands.
            let locale = app.ui_locale;
            let content = match activation.env_override_warning(locale) {
                Some(warning) => format!("{}\n{warning}", activation.summary(locale)),
                None => activation.summary(locale),
            };
            app.add_message(HistoryCell::System { content });
            app.show_route_receipt(
                format!(
                    "{status_prefix}; activated {} via {}",
                    codewhale_config::quote_os_path(&activation.auth_path),
                    codewhale_config::quote_os_path(&activation.config_path)
                ),
                StatusToastLevel::Success,
            );
            app.api_key_env_only = false;
        }
        Err(err) => {
            let message = format!(
                "Failed to finalize {} {login_kind}: {err:#}\nProvider unchanged.",
                provider.as_str()
            );
            app.add_message(HistoryCell::System {
                content: message.clone(),
            });
            app.show_route_receipt(message, StatusToastLevel::Error);
            return false;
        }
    }

    if provider == ProviderKind::OpenaiCodex {
        let mut selected = config.clone();
        selected.provider = Some(provider.as_str().to_string());
        if codewhale_engine::codex_model_cache::update_from_chatgpt(&selected)
            .await
            .is_err()
        {
            app.show_route_receipt(
                format!(
                    "{}  codewhale models --update --provider openai-codex",
                    app.tr(MessageId::ProviderNoCatalogModels)
                ),
                StatusToastLevel::Warning,
            );
            return false;
        }
    }
    let identity = match config.builtin_provider_identity(provider) {
        Ok(identity) => identity,
        Err(reason) => {
            app.show_route_receipt(reason, StatusToastLevel::Error);
            return false;
        }
    };
    switch_provider(app, engine_handle, config, identity, None).await
}

pub(crate) async fn apply_codewhale_owned_xai_login(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    pending: codewhale_runtime::oauth::PendingOAuthLogin,
    status_prefix: &str,
) -> bool {
    apply_codewhale_owned_login(
        app,
        engine_handle,
        config,
        ProviderKind::Xai,
        pending,
        status_prefix,
        "device login",
    )
    .await
}

pub(crate) async fn apply_codewhale_owned_chatgpt_login(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    pending: codewhale_runtime::oauth::PendingOAuthLogin,
    status_prefix: &str,
) -> bool {
    apply_codewhale_owned_login(
        app,
        engine_handle,
        config,
        ProviderKind::OpenaiCodex,
        pending,
        status_prefix,
        "ChatGPT sign-in",
    )
    .await
}

/// `/auth chatgpt-revoke`. The remote revoke is one blocking HTTP round trip
/// per stored token under the OAuth lifecycle lock, so it runs on the blocking
/// pool instead of the event loop. It targets the session's own config file
/// and clears the live route afterwards so the header stops claiming OAuth.
pub(crate) async fn run_chatgpt_revoke_from_tui(app: &mut App, config: &mut Config) {
    let config_path = app.config_path.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        codewhale_runtime::oauth::revoke_owned_login(
            codewhale_runtime::oauth::OAuthProvider::Chatgpt,
            config_path.as_deref(),
            None,
        )
    })
    .await
    .map_err(|err| anyhow::anyhow!("ChatGPT revoke task was lost: {err}"))
    .and_then(|result| result);
    // Clear the live route even when remote revocation could not be confirmed;
    // local credential removal may already have succeeded in that outcome.
    let live_clear = config.clear_codewhale_owned_chatgpt_oauth();
    let level = if outcome.is_err() {
        StatusToastLevel::Error
    } else if live_clear.is_err() {
        StatusToastLevel::Warning
    } else {
        StatusToastLevel::Success
    };
    let message = match (outcome, live_clear) {
        (Ok(()), Ok(())) => {
            "Revoked Codewhale-owned ChatGPT tokens. Codex CLI consent is unchanged.".to_string()
        }
        (Ok(()), Err(err)) => format!(
            "ChatGPT tokens were revoked, but the live route could not be refreshed: {err:#}"
        ),
        (Err(err), Ok(())) => format!("ChatGPT revoke failed: {err:#}"),
        (Err(err), Err(live_err)) => format!(
            "ChatGPT revoke failed: {err:#}. The live route could not be refreshed: {live_err:#}"
        ),
    };
    app.add_message(HistoryCell::System {
        content: message.clone(),
    });
    app.show_command_result(message, level);
    app.needs_redraw = true;
}

/// `/auth orcarouter-revoke`. OrcaRouter mints a durable API key with no remote
/// revocation endpoint this client owns, so revoke is local-only: clear the
/// `orcarouter` secret-store slot, the route's saved key, and the in-memory
/// override. Re-authenticating is a fresh PKCE sign-in or a freshly pasted key.
pub(crate) async fn run_orcarouter_revoke_from_tui(app: &mut App, config: &mut Config) {
    let provider = ProviderKind::Orcarouter;
    let provider_name = provider.as_str().to_string();
    let outcome = tokio::task::spawn_blocking(move || {
        codewhale_runtime::config::clear_active_provider_api_key(&provider_name)
    })
    .await
    .map_err(|err| anyhow::anyhow!("OrcaRouter revoke task was lost: {err}"))
    .and_then(|result| result);
    let live_clear = match config.builtin_provider_identity(provider) {
        Ok(identity) => config
            .set_provider_api_key_override(&identity, None)
            .map_err(|error| anyhow::anyhow!(error.to_string())),
        Err(err) => Err(anyhow::anyhow!(err)),
    };
    let level = if outcome.is_err() {
        StatusToastLevel::Error
    } else if live_clear.is_err() {
        StatusToastLevel::Warning
    } else {
        StatusToastLevel::Success
    };
    let message = match (outcome, live_clear) {
        (Ok(()), Ok(())) => "Removed Codewhale's saved OrcaRouter credential.".to_string(),
        (Ok(()), Err(err)) => {
            format!("OrcaRouter credential removed; the live route could not be refreshed: {err:#}")
        }
        (Err(err), Ok(())) => format!("OrcaRouter revoke failed: {err:#}"),
        (Err(err), Err(live_err)) => format!(
            "OrcaRouter revoke failed: {err:#}. The live route could not be refreshed: {live_err:#}"
        ),
    };
    app.add_message(HistoryCell::System {
        content: message.clone(),
    });
    app.show_command_result(message, level);
    app.needs_redraw = true;
}

#[cfg(test)]
pub(crate) fn apply_loaded_session(
    app: &mut App,
    config: &mut Config,
    session: &SavedSession,
) -> Result<(), String> {
    apply_loaded_session_with_goal(app, config, session.clone(), None).map(|_| ())
}

/// Decide which Runtime store the loaded conversation needs, and whether this
/// host may take it over — without changing anything.
///
/// Split out from [`apply_loaded_session_with_goal`] so the decision can be
/// made *before* the conversation state moves. Adoption is the one step here
/// that can fail after it has already released the previous manager, so it has
/// to run as preflight: a refusal must leave the displayed session, its
/// workspace and its usable manager exactly as they were.
///
/// `Ok(Some(binding))` means this host must move onto `binding`.
/// `Ok(None)` covers the three cases that need no move: the conversation
/// names no store, it names the one this host already holds, or its store is
/// missing or stale and the document is repaired onto this host instead.
fn plan_store_adoption(
    app: &App,
    session: &SavedSession,
) -> Result<Option<codewhale_engine::runtime_threads::RuntimeStoreBinding>, String> {
    let Some(binding) = session.metadata.runtime_store.as_ref() else {
        return Ok(None);
    };
    let Some(tasks) = app.runtime_services.task_manager.as_ref() else {
        return Ok(None);
    };
    if tasks.session_store_binding().as_ref() == Some(binding) {
        return Ok(None);
    }
    // A missing store is repaired into this host's own store; that is the
    // opposite direction from adopting the target, and the two must not both
    // run.
    let target_is_missing = binding
        .is_missing_session_store()
        .map_err(|error| error.to_string())?;
    if target_is_missing {
        return Ok(None);
    }
    if let Some(codewhale_engine::runtime_threads::StoreAdoptionRefusal::HeldByLiveProcess) =
        binding
            .adoption_refusal()
            .map_err(|error| error.to_string())?
    {
        // A fresh `codewhale resume` would meet the same live holder, so name
        // the step that actually frees the store (#6418).
        return Err(format!(
            "This session's saved Runtime store is open in another running \
             Codewhale process. Close that session there, then open this one \
             again, or run `codewhale resume {}` after it exits.",
            session.metadata.id
        ));
    }
    // A store whose recorded scope no longer matches its own owner file is not
    // adoptable: the binding is stale, and adopting it would claim an authority
    // the store does not carry. `apply_loaded_session_with_goal` repairs the
    // document onto this host's store instead (#6144, #6207).
    if binding.validate_existing_store().is_err() {
        return Ok(None);
    }
    // A populated store is no longer a reason to refuse.
    //
    // The old rule refused any target whose `threads/` directory held a single
    // record, on the theory that a switch "cannot carry that store's queued
    // work across". It still cannot — but it does not have to. A switch never
    // discards a store: the host keeps the one it holds, and the target stays
    // on disk for whichever process opens it next. What a switch must not do is
    // release a store that still needs *this* process, which is a property of
    // the store being left, not of the one being entered.
    //
    // The refusals that remain are the ones that make the target unusable from
    // here: another process holds its lock, the path is not a confined store
    // directory, or an automation is pinned to its execution scope.
    if let Some(refusal) = binding
        .adoption_refusal()
        .map_err(|error| error.to_string())?
        .filter(|refusal| {
            matches!(
                refusal,
                codewhale_engine::runtime_threads::StoreAdoptionRefusal::Unconfined
                    | codewhale_engine::runtime_threads::StoreAdoptionRefusal::NotADirectory
                    | codewhale_engine::runtime_threads::StoreAdoptionRefusal::ScopePinnedAutomation
            )
        })
    {
        return Err(format!(
            "This session's saved Runtime store cannot be opened from here ({refusal}): \
             run `codewhale resume {}` from your shell.",
            session.metadata.id
        ));
    }
    if app.session_transition_blocked() {
        return Err(
            "runtime work is active; wait for the current turn, maintenance, and background tasks to finish, or cancel that specific work before switching sessions".to_string(),
        );
    }
    // Releasing the store this host holds is only safe when nothing in it still
    // waits on this process. Approvals and user-input prompts live in memory,
    // so a restart could not recover them either — dropping them here would
    // strand every waiter. The engine half of the check needs the Runtime's
    // `active` lock, so `adopt_runtime_store` performs it.
    if tasks.has_unsettled_requests() {
        return Err(
            "This session's Runtime store has tool approvals or user input still waiting. \
             Answer them, or stop that work, before switching sessions."
                .to_string(),
        );
    }
    Ok(Some(binding.clone()))
}

/// Install a loaded session as the live conversation. The session is taken
/// by value because it is consumed: its journal, history, artifacts and
/// metadata move into `app` instead of being cloned beside a copy the caller
/// would drop right after (memory note M3). On `Err` nothing was installed.
pub(crate) fn apply_loaded_session_with_goal(
    app: &mut App,
    config: &mut Config,
    mut session: SavedSession,
    goal: Option<&codewhale_engine::session_manager::SessionGoalState>,
) -> Result<Option<codewhale_engine::runtime_threads::RuntimeStoreBinding>, String> {
    // A switch never runs over live work, whether or not it also changes
    // stores. This belongs here rather than in `plan_store_adoption` because a
    // plain resume takes this path too, and it must refuse for the same reason.
    if app.session_transition_blocked() {
        return Err(
            "runtime work is active; wait for the current turn, maintenance, and background tasks to finish, or cancel that specific work before switching sessions".to_string(),
        );
    }
    // Whether this load must move the host onto another store is decided by
    // `plan_store_adoption` before anything is installed; by the time state
    // changes, the host already owns the store the conversation names.
    let mut recovered_binding = None;
    if let Some(binding) = session.metadata.runtime_store.as_ref()
        && let Some(tasks) = app.runtime_services.task_manager.as_ref()
        && tasks.session_store_binding().as_ref() != Some(binding)
    {
        // The two repairs that keep the document pointing at this host: a
        // missing store, and one whose recorded scope no longer matches its own
        // owner file. Both are the opposite direction from adopting the target,
        // and `plan_store_adoption` deliberately reports neither as adoptable.
        let target_is_missing = binding
            .is_missing_session_store()
            .map_err(|error| error.to_string())?;
        let binding_is_stale = !target_is_missing && binding.validate_existing_store().is_err();
        if target_is_missing || binding_is_stale {
            recovered_binding = tasks.session_store_binding();
        }
    }

    if let Some(goal) = goal {
        goal.validate()
            .map_err(|error| format!("saved session goal is invalid: {error}"))?;
    }
    let provider_identity = config
        .resolve_persisted_provider_identity(
            Some(&session.metadata.model_provider),
            session.metadata.model_provider_id.as_deref(),
        )
        .map_err(|reason| {
            format!(
                "{reason}. {}",
                codewhale_engine::session_export::export_recovery_hint(&session.metadata.id)
            )
        })?;
    let restored_route = resolve_runtime_route_for_identity(
        config,
        &provider_identity,
        Some(&session.metadata.model),
    )
    .map_err(|reason| {
        format!(
            "saved session provider '{}' could not be resolved from the live config: {reason}. Codewhale will not fall back",
            provider_identity.key
        )
    })?;
    // Restore/validate the contended state before mutating conversation or
    // workspace fields. A failed session switch must leave the current session
    // wholly intact.
    let queue_transition = prepare_offline_queue_transition(app, &session.metadata.id)?;
    if let Some(binding) = recovered_binding.as_ref() {
        // Only the conversation is recovered into this idle host. Its missing
        // runtime's tasks and approvals are never imported or re-admitted.
        // Repair its binding before changing live Work state. If Work restore
        // is contended, the current conversation stays intact and a retry can
        // use this durably repaired binding to the same host.
        let mut recovered = session.clone();
        recovered
            .capture_publication(codewhale_engine::session_manager::SessionWriteOwner::control())
            .map_err(|error| error.to_string())?;
        let abandoned = recovered.metadata.runtime_store.replace(binding.clone());
        let manager = SessionManager::default_location()
            .map_err(|error| format!("Session recovery could not be saved: {error}"))?;
        let publication = manager
            .publish_session(&recovered)
            .map_err(|error| format!("Session recovery could not be saved: {error}"))?;
        session.adopt_publication(&publication);
        // The conversation now lives in this host's store. The empty store it
        // left is set aside here, where it is abandoned, unless another
        // document still binds it (#6144 P1a) — otherwise it stayed on disk
        // with nothing pointing at it.
        if let Some(abandoned) = abandoned {
            codewhale_engine::session_reconcile::retire_unbound_store_in_background(
                manager,
                abandoned.data_dir,
                "conversation rebound to another host's store",
            );
        }
    }
    app.restore_work_state(
        &session.metadata.id,
        &session.metadata.workspace,
        session.work_state.as_ref(),
    )?;
    install_offline_queue_transition(app, queue_transition);
    // All fallible preflight is complete. Retire the old session's background
    // accounting atomically before mutating live state; any late old-scope
    // provider response is rejected by `cost_status::report`.
    let _settled_old_cost_scope = codewhale_engine::cost_status::close_current_scope();
    *config = *restored_route.config;
    app.refresh_notification_settings(config);
    app.restore_api_messages_from_owned(&mut session);
    app.clear_history();
    app.tool_cells.clear();
    app.tool_details_by_cell.clear();
    app.active_cell = None;
    app.active_tool_details.clear();
    app.active_tool_entry_completed_at.clear();
    app.active_cell_revision = app.active_cell_revision.wrapping_add(1);
    app.exploring_entries.clear();
    app.ignored_tool_calls.clear();
    app.pending_tool_uses.clear();
    app.last_exec_wait_command = None;
    let messages = app.api_messages.clone();
    let mut message_to_cell = std::collections::HashMap::new();
    // Failed-turn notices are replayed where they happened: after the
    // messages that existed when the turn ended (clamped to the transcript).
    let mut turn_outcomes = session.turn_outcomes.iter().peekable();
    let mut replay_outcomes_through = |app: &mut App, message_count: usize, last: bool| {
        while let Some(outcome) =
            turn_outcomes.next_if(|outcome| last || outcome.after_message_count <= message_count)
        {
            app.extend_history(std::iter::once(HistoryCell::Error {
                message: outcome.error.clone(),
                severity: codewhale_error_taxonomy::ErrorSeverity::Error,
                code: outcome.code.clone(),
            }));
        }
    };
    replay_outcomes_through(app, 0, messages.is_empty());
    let replay_workspace = if session.metadata.workspace.as_os_str().is_empty() {
        app.workspace.clone()
    } else {
        session.metadata.workspace.clone()
    };
    for (message_index, msg) in messages.iter().enumerate() {
        let mut cells = crate::tui::history::history_cells_from_message_in_workspace(
            msg,
            &messages,
            &replay_workspace,
            app.ui_locale,
        );
        if msg.role == "user"
            && session
                .context_references
                .iter()
                .any(|record| record.message_index == message_index)
        {
            for cell in &mut cells {
                if let HistoryCell::User { content } = cell {
                    *content = compact_user_context_display(content);
                }
            }
        }
        let base = app.history.len();
        if msg.role == "user"
            && let Some(offset) = cells
                .iter()
                .position(|cell| matches!(cell, HistoryCell::User { .. }))
        {
            message_to_cell.insert(message_index, base + offset);
        }
        app.extend_restored_history(msg, cells);
        replay_outcomes_through(app, message_index + 1, message_index + 1 == messages.len());
    }
    app.sync_context_references_from_session(&session.context_references, &message_to_cell);
    app.mark_history_updated();
    app.viewport.transcript_selection.clear();
    // Goal state is session-owned just like Work state. A legacy/no-goal
    // session clears the previous session's objective; a durable sidecar
    // rebuilds both the visible hunt and the EngineConfig seeded below.
    app.goal = crate::tui::app::HostGoalState::default();
    app.last_known_goal_state = None;
    app.pending_goal_controls.clear();
    if let Some(goal) = goal {
        let snapshot = goal.to_runtime_snapshot();
        let _ = apply_goal_snapshot_to_app(app, &snapshot);
    }
    restore_loaded_session_provider(app, config, provider_identity)?;
    app.refresh_model_settings(config);
    // Session records do not own a reasoning preference. `set_model_selection`
    // restores the raw explicit global preference for Auto (or releases an
    // implicit fixed-route default) instead of reusing normalized live state.
    app.set_model_selection(session.metadata.model.clone());
    if app.auto_model
        && let Some(saved) = session.last_auto_route.as_ref()
        && !saved.provider_identity.trim().is_empty()
        && !saved.model.trim().is_empty()
    {
        app.last_effective_provider = Some(saved.provider);
        app.last_effective_provider_identity = Some(saved.provider_identity.clone());
        app.last_effective_model = Some(saved.model.clone());
        app.last_auto_route_receipt = Some(saved.receipt.clone());
        app.last_effective_budget =
            saved
                .context_window
                .map(|window| crate::tui::app::AutoRouteBudget {
                    provider: saved.provider,
                    provider_identity: saved.provider_identity.clone(),
                    model: saved.model.clone(),
                    limits: None,
                    window,
                    restored: true,
                });
        app.last_effective_reasoning_effort = saved.effective_reasoning_effort.map(Into::into);
    }
    resolve_loaded_session_route(app, config);
    if !app.auto_model {
        let requested = app
            .reasoning_effort_preference
            .unwrap_or(app.reasoning_effort);
        app.reasoning_effort = requested.normalize_for_route_identity(
            app.api_provider,
            app.provider_identity_for_persistence(),
            &app.active_route_base_url,
            &app.model,
        );
    }
    app.provider_models.insert(
        app.provider_identity_for_persistence().to_string(),
        app.model_selection_for_persistence(),
    );
    app.update_model_compaction_budget();
    apply_workspace_runtime_state(app, config, session.metadata.workspace.clone());
    if let Some(mode) = session.metadata.mode.as_deref().and_then(AppMode::parse) {
        app.set_mode(mode);
    }
    let saved_mode_unavailable = match session.agent_preset.clone() {
        Some(stored) => {
            let table = crate::tui::conversation_mode::current_table_blocking(Some(config));
            let reason = crate::tui::conversation_mode::unavailable_reason(
                Some(&stored),
                &table,
                app.ui_locale,
            );
            app.install_conversation_mode(Some(stored), reason.clone());
            reason
        }
        None => {
            app.install_conversation_mode(None, None);
            None
        }
    };
    // Restore the conversation's identity alongside its mode; the engine
    // re-installs it below when the load respawns the engine.
    app.install_session_role(session.session_role.clone());
    app.session.total_tokens = u32::try_from(session.metadata.total_tokens).unwrap_or(u32::MAX);
    app.session.total_conversation_tokens = app.session.total_tokens;
    app.session.displayed_cost_high_water = 0.0;
    app.session.displayed_cost_high_water_cny = 0.0;
    app.last_billed_input_tokens = None;
    app.clear_context_pressure_sticky_status();
    app.restore_cost_snapshot(&session.metadata.cost);
    codewhale_engine::cost_status::restore_accounted_usage_sources_with_pins(
        &session.metadata.cost.accounted_usage_sources,
        &session.metadata.cost.usage_source_fingerprints,
        &session.metadata.cost.pinned_late_usage_fingerprints,
    );
    app.session.last_prompt_tokens = None;
    app.session.last_completion_tokens = None;
    app.session.last_prompt_cache_hit_tokens = None;
    app.session.last_prompt_cache_miss_tokens = None;
    app.session.last_reasoning_replay_tokens = None;
    // Accumulated token breakdown is per-runtime-session; reset on load.
    app.session.reset_token_breakdown();
    // The metrics strip shares that scope: it describes this runtime
    // session's calls, not the restored transcript's.
    app.session_metrics = crate::tui::session_metrics::SessionMetrics::default();
    app.session.turn_cache_history.clear();
    // Restore cumulative turn duration so the footer "worked" chip
    // persists across session restarts (#2038).
    app.cumulative_turn_duration =
        std::time::Duration::from_secs(session.metadata.cumulative_turn_secs);
    app.set_current_session_id(Some(session.metadata.id.clone()));
    app.session_write_receipt = session.write_receipt.clone();
    app.session_write_owner = session
        .write_receipt
        .as_ref()
        .map(|_| codewhale_engine::session_manager::SessionWriteOwner::control());
    app.session_title = Some(session.metadata.title.clone());
    app.current_session_metadata = Some(session.metadata);
    reset_approval_scope_for_new_conversation(app);
    if let Some(binding) = recovered_binding {
        if let Some(metadata) = app.current_session_metadata.as_mut() {
            metadata.runtime_store = Some(binding);
        }
        app.push_status_toast(
            app.tr(MessageId::RuntimeStoreRecovered).into_owned(),
            StatusToastLevel::Warning,
            None,
        );
    }
    app.session_artifacts = session.artifacts;
    app.session_turn_outcomes = session.turn_outcomes;
    app.delegated_writes = app
        .current_session_id
        .as_ref()
        .map(|owner| {
            session
                .delegated_writes
                .into_iter()
                .map(|(seq, paths)| ((owner.clone(), seq), paths.into_iter().collect()))
                .collect()
        })
        .unwrap_or_default();
    app.window_title = session.window_title;
    app.composer_color = session.composer_color;
    app.fleet_coordination_mode = session.fleet_coordination_mode && app.external_agent.is_none();
    app.fleet_board.clear();
    app.workspace_context = None;
    app.workspace_is_linked_worktree = false;
    app.workspace_context_refreshed_at = None;
    app.system_prompt = session.system_prompt.map(SystemPrompt::Text);
    app.retire_event_notices(super::event_loop::STARTUP_NOTICE_TOAST);
    if let Some(reason) = saved_mode_unavailable {
        let name = crate::tui::conversation_mode::name_for_stored(
            app.ui_locale,
            app.conversation_mode.as_deref(),
            None,
        );
        app.add_message(HistoryCell::System {
            content: crate::tui::conversation_mode::saved_unavailable_notice(
                app.ui_locale,
                &name,
                &reason,
            ),
        });
    }
    app.refresh_agent_approved_plugins_notice();
    app.scroll_to_bottom();
    // Any adoption already happened: `plan_store_adoption` decided it and the
    // async caller moved the host before this ran. What is left is the repair
    // direction — a `recovered_binding` rewrites the *document* to name this
    // host's store — and that is reported through the App, not returned.
    Ok(None)
}

#[derive(Debug)]
pub(crate) struct LoadedSessionOutcome {
    /// Whether the engine must be rebuilt (provider, workspace, or route
    /// changed, or a file `/load` supplied a fresh snapshot).
    pub(crate) respawn: bool,
}

/// Switch the live conversation to a saved session, adopting its Runtime
/// store when the conversation names one this host does not hold.
///
/// Async because adoption is a real state transition, not a bookkeeping
/// change: it settles the engines this host was running, releases its
/// process-owner lock and opens another. Doing it after the conversation
/// state had already moved — the original shape of this function — left the
/// displayed session and the Runtime owner free to disagree, and a failed
/// adoption had no way back because the previous manager was already shut
/// down. It now runs as preflight: a refusal or a failed open returns the
/// error with the live session untouched.
pub(crate) fn apply_loaded_session_config_snapshot<'a>(
    app: &'a mut App,
    config: &'a mut Config,
    session: SavedSession,
    next_config: Config,
    force_engine_respawn: bool,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<LoadedSessionOutcome, String>> + 'a>>
{
    Box::pin(apply_loaded_session_config_snapshot_inner(
        app,
        config,
        session,
        next_config,
        force_engine_respawn,
    ))
}

async fn apply_loaded_session_config_snapshot_inner(
    app: &mut App,
    config: &mut Config,
    session: SavedSession,
    mut next_config: Config,
    force_engine_respawn: bool,
) -> Result<LoadedSessionOutcome, String> {
    if force_engine_respawn {
        // File `/load` supplies a freshly loaded disk snapshot, but the live
        // Config also contains CLI and workspace/project overlays that are not
        // represented by that file. Refresh the provider registry atomically
        // over the effective Config instead of dropping permission controls.
        let mut effective_config = config.clone();
        effective_config.refresh_provider_routes_from(&next_config);
        next_config = effective_config;
    }
    let previous_provider = app.api_provider;
    let previous_provider_identity = app.provider_identity_for_persistence().to_string();
    let previous_workspace = app.workspace.clone();
    let goal = SessionManager::default_location()
        .and_then(|manager| manager.load_session_goal(&session.metadata.id))
        .map_err(|error| format!("saved session goal could not be loaded: {error}"))?;

    // Decide, without touching the live conversation, whether this load needs
    // another Runtime store and whether this host may release its own. Every
    // refusal below leaves the App, its workspace and its manager as they
    // were.
    if let Some(binding) = plan_store_adoption(app, &session)? {
        adopt_runtime_store(app, config, binding).await?;
    }
    // Only now, with the host already owning the store the conversation names,
    // does anything about the live session move.
    apply_loaded_session_with_goal(app, &mut next_config, session, goal.as_ref())?;
    // A file load reads a fresh disk snapshot. Even when the route's enum and
    // exact identity are unchanged, endpoint, key, headers, TLS, or retry
    // settings may have changed. Rebuild from that same validated snapshot so
    // compaction and other pre-turn engine work cannot retain the old client.
    let respawn = force_engine_respawn
        || loaded_session_requires_engine_respawn(
            app,
            previous_provider,
            &previous_provider_identity,
            &previous_workspace,
        );
    *config = next_config;
    app.refresh_model_settings(config);
    codewhale_runtime::config::initialize_cloud_facts(config);
    app.refresh_notification_settings(config);
    Ok(LoadedSessionOutcome { respawn })
}

/// Point this host's task manager at the Runtime store the loaded session
/// names, releasing the one it held.
///
/// A session switch used to refuse this outright: `TaskManager` was built at
/// launch and never replaced, so a target store with any history read as "work
/// this switch would abandon". It would not have abandoned anything — the
/// conversation it was leaving keeps its store, and the target keeps its own —
/// but the process could not *become* the target's owner either. Rebuilding the
/// manager is what makes the target usable rather than merely readable.
///
/// Ordering is load-bearing: `shutdown_and_wait` settles the turns this host
/// was running and drops its engines, then `drop` releases the process-owner
/// lock, and only then can `TaskManager::start` acquire the target's lock
/// (`open_for_session` takes it before the store opens and holds it for the
/// manager's lifetime). Callers must already have established that nothing in
/// the current store still needs this process — see the checks in
/// `apply_loaded_session_with_goal`.
/// Rebinding onto a store returns a boxed future on purpose.
///
/// It contains `TaskManager::start`, whose state machine is large enough on
/// its own to matter to a caller's stack frame (the launch path already
/// documents ~1.1 MiB for the task-manager futures). An `async fn` here would
/// inline that machine into every caller's frame — including the session-load
/// path, which libtest runs on a 2 MiB thread. Boxing pins the machine on the
/// heap and leaves the caller holding a pointer.
pub(crate) fn adopt_runtime_store<'a>(
    app: &'a mut App,
    config: &'a Config,
    binding: crate::runtime_threads::RuntimeStoreBinding,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + 'a>> {
    Box::pin(adopt_runtime_store_inner(app, config, binding))
}

async fn adopt_runtime_store_inner(
    app: &mut App,
    config: &Config,
    binding: crate::runtime_threads::RuntimeStoreBinding,
) -> Result<(), String> {
    let Some(previous) = app.runtime_services.task_manager.clone() else {
        return Err(
            "This session needs its own Runtime store, but this host has no task manager to rebind."
                .to_string(),
        );
    };
    let release = previous
        .prepare_store_release()
        .await
        .map_err(|error| error.to_string())?;
    let abandoned = previous.session_store_binding();

    // Open the target *before* releasing the store this host holds.
    //
    // The previous shape took the manager out of the App, shut it down and then
    // tried to open the target, so a failed open left the host with no manager
    // at all and no way back. Ordering it this way means a refusal or a failed
    // open costs nothing: the old manager is still running, still holds its
    // lock, and the caller reports the error with the live session intact.
    //
    // The two stores are distinct paths with distinct owner locks, so holding
    // both briefly is legal — that is what makes the trial possible.
    let session_id = crate::tui::ui::event_loop::ensure_runtime_session_id(app);
    let manager = crate::task_manager::TaskManager::start(
        crate::task_manager::TaskManagerConfig::from_runtime(
            config,
            app.workspace.clone(),
            Some(app.model.clone()),
            Some(app.max_subagents.clamp(1, 4)),
        ),
        config.clone(),
        std::sync::Arc::clone(&app.plugin_registry),
        &session_id,
        Some(&binding),
    )
    .await
    .map_err(|error| {
        format!(
            "This session's Runtime store could not be opened ({error}). \
             The current session is unchanged."
        )
    })?;

    // Committed: the target opened. Now settle and release the old store.
    if let Some(release) = release {
        release.close();
    }
    previous.shutdown_and_wait().await.map_err(|error| {
        format!("Could not settle the Runtime work this session was running: {error}")
    })?;
    app.runtime_services.task_manager = Some(manager);
    drop(previous);

    // The store just released holds nothing this host still needs (the caller
    // checked), so let the reconciler set it aside if no document binds it. It
    // never unlinks: `retire_unbound_store` moves to `.set-aside/` and writes a
    // manifest, and refuses a store any document still names.
    if let Some(abandoned) = abandoned
        && abandoned.data_dir != binding.data_dir
        && let Ok(manager) = crate::session_manager::SessionManager::default_location()
    {
        codewhale_engine::session_reconcile::retire_unbound_store_in_background(
            manager,
            abandoned.data_dir,
            "conversation switched to another session's store",
        );
    }
    Ok(())
}

#[cfg(test)]
mod profile_snapshot_tests {
    use super::*;

    fn profile_fixture(model: &str, base_url: &str) -> Config {
        let mut config: Config = toml::from_str(include_str!(
            "../../../../config/tests/fixtures/custom_models.toml"
        ))
        .expect("profile fixture");
        config.set_legacy_root(Some("profile-snapshot-local-fixture".to_string()), None);
        config.default_text_model = Some(model.to_string());
        config.providers.as_mut().unwrap().deepseek.base_url = Some(base_url.to_string());
        let declaration = &mut config.custom_models.as_mut().unwrap()[0];
        declaration.id = model.to_string();
        declaration.base_url = base_url.to_string();
        config
    }

    #[test]
    fn profile_switch_replaces_metadata_and_validated_route_snapshot() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let _env = crate::test_support::lock_test_env();
                let home = tempfile::tempdir().unwrap();
                let _home = crate::test_support::EnvVarGuard::set(
                    "CODEWHALE_HOME",
                    home.path().as_os_str(),
                );
                let mut config = profile_fixture("old-preview", "https://old.example.test/v1");
                let mut options = crate::tui::test_support::test_tui_options(home.path());
                options.model = config.default_model();
                let mut app = App::new(options, &config);
                assert_eq!(app.configured_models[0].id, "old-preview");

                let next = profile_fixture("new-preview", "https://new.example.test/v1");
                let route = validated_profile_default_route(&next).unwrap();
                assert_eq!(
                    route.context_window.source,
                    codewhale_engine::route_runtime::ContextWindowSource::UserDeclared,
                );
                let expected_models = next.custom_models.clone().unwrap();
                apply_validated_profile_config(&mut app, &mut config, "new", next, &route);
                assert_eq!(app.config_profile.as_deref(), Some("new"));
                assert_eq!(app.configured_models, expected_models);
                assert_eq!(app.configured_models, config.custom_models.clone().unwrap());
                assert_eq!(app.model, "new-preview");
                assert_eq!(
                    app.active_route_base_url,
                    route.candidate.endpoint().base_url
                );
                assert_eq!(app.active_route_limits, Some(route.candidate.limits()));
                assert_eq!(
                    app.active_context_window_source,
                    route.context_window.source
                );

                let mut empty = profile_fixture("no-metadata", "https://empty.example.test/v1");
                empty.custom_models = None;
                let empty_route = validated_profile_default_route(&empty).unwrap();
                apply_validated_profile_config(&mut app, &mut config, "empty", empty, &empty_route);
                assert!(app.configured_models.is_empty());
                assert!(config.custom_models.is_none());
                assert_eq!(app.config_profile.as_deref(), Some("empty"));
                assert_eq!(app.model, "no-metadata");
                assert_eq!(
                    app.active_route_base_url,
                    empty_route.candidate.endpoint().base_url
                );
                assert_eq!(
                    app.active_context_window_source,
                    empty_route.context_window.source
                );
                assert_ne!(
                    app.active_context_window_source,
                    codewhale_engine::route_runtime::ContextWindowSource::UserDeclared,
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
