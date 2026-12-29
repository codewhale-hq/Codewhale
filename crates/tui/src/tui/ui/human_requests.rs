use super::*;

use codewhale_engine::tools::user_input::{UserInputRequest, UserInputResponse};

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

pub(crate) fn observe_cancelled_purge(cancelled: &mut bool, event: &EngineEvent) -> bool {
    match event {
        EngineEvent::PurgeCancelled { .. } => {
            *cancelled = true;
            false
        }
        EngineEvent::PurgeStarted { .. } => {
            *cancelled = false;
            false
        }
        EngineEvent::TurnComplete {
            turn_id,
            submission_id,
            compaction_id,
            ..
        } => {
            std::mem::take(cancelled)
                && turn_id.is_none()
                && submission_id.is_none()
                && compaction_id.is_none()
        }
        _ => false,
    }
}

pub(crate) fn apply_purge_cancelled(app: &mut App, message: String) {
    app.is_purging = false;
    app.show_event_notice(message, StatusToastLevel::Info);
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

pub(crate) fn present_user_input_request(app: &mut App, id: String, request: UserInputRequest) {
    app.pending_user_input_prompt = Some((id.clone(), request.clone()));
    app.view_stack
        .push(UserInputView::new(id, request, app.ui_locale));
}

pub(crate) async fn apply_user_input_submitted(
    app: &mut App,
    engine_handle: &EngineHandle,
    tool_id: String,
    response: UserInputResponse,
) {
    if crate::tui::thread_session::answer(app, &tool_id, Some(&response)) {
        return;
    }
    let answer = crate::tui::user_input::delivered_answer_text(
        app.pending_user_input_prompt
            .as_ref()
            .filter(|(id, _)| id == &tool_id)
            .map(|(_, request)| request),
        &response,
        app.ui_locale,
    );
    let result = engine_handle
        .submit_user_input(tool_id.clone(), response)
        .await;
    let delivered = result.is_ok();
    apply_user_input_submission_result(app, &tool_id, result);
    if delivered {
        record_user_input_answer(app, &tool_id, answer);
    }
}

pub(crate) async fn apply_user_input_cancelled(
    app: &mut App,
    engine_handle: &EngineHandle,
    tool_id: String,
) {
    if crate::tui::thread_session::answer(app, &tool_id, None) {
        return;
    }
    // A cancel is an answer too: when it cannot reach the engine
    // the question is still pending there, so reopen it the way a
    // failed submit does instead of recording a cancel (U02-04).
    let result = engine_handle.cancel_user_input(tool_id.clone()).await;
    let delivered = result.is_ok();
    apply_user_input_submission_result(app, &tool_id, result);
    if delivered {
        app.add_message(HistoryCell::System {
            content: "User input cancelled".to_string(),
        });
    }
}
