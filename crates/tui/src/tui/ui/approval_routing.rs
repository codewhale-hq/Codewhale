//! UI-side approval disposition and durable denial receipts.

use crate::tui::app::{App, StatusToast, StatusToastLevel};
use crate::tui::history::HistoryCell;
use codewhale_engine::core::engine::EngineHandle;
use codewhale_execpolicy::ApprovalMode;
use codewhale_localization::MessageId;
use codewhale_runtime::audit::log_sensitive_event;

pub(super) fn is_session_approved_for_tool(
    app: &App,
    _tool_name: &str,
    grouping_key: &str,
) -> bool {
    // Session grants match the grouping key only (command family / host /
    // patch paths). A bare tool name is never session-wide: approving one
    // shell command used to auto-approve the entire shell tool for the
    // session. The `contains(tool_name)` clause was the escalation (ops R2).
    app.approval_session_approved.contains(grouping_key)
}

pub(super) fn is_session_denied_for_key(app: &App, approval_key: &str) -> bool {
    app.approval_session_denied.contains(approval_key)
}

/// A Deny holds for the rest of the user turn it was given in: the model's
/// retry loop must not re-prompt for the same call, but the user's next
/// message is a new intent and may deserve a different answer.
pub(super) fn end_turn_scoped_denials(app: &mut App) {
    app.approval_session_denied.clear();
}

/// A different conversation (a session switch or resume) inherits neither
/// this conversation's denials nor its "approve for session" grants: both
/// describe work the user was looking at here. `/new` and `/clear` do the
/// same in `reset_conversation_state`.
pub(super) fn reset_approval_scope_for_new_conversation(app: &mut App) {
    app.approval_session_denied.clear();
    app.approval_session_approved.clear();
    app.auto_review_blocked_receipts.clear();
    app.guidance_leaves_conversation();
    crate::tui::pending_requests::clear_all(app);
}

pub(super) fn session_denied_notice(app: &App, tool_name: &str) -> String {
    app.tr(MessageId::ApprovalAutoDeniedSession)
        .replace("{tool}", tool_name)
}

pub(super) fn surface_session_denied_notice(app: &mut App, tool_name: &str) {
    let notice = session_denied_notice(app, tool_name);
    app.push_status_toast(notice.clone(), StatusToastLevel::Warning, Some(12_000));

    // Tool completion and turn completion can replace the one-line status
    // before the next frame is painted. Keep the recovery path in the
    // transcript as a settled receipt as well, where it survives that event
    // ordering and remains available to screen readers and scrollback.
    let latest_transcript_cell = app
        .active_cell
        .as_ref()
        .and_then(|cell| cell.entries().last())
        .or_else(|| app.history.last());
    let already_latest_receipt = matches!(
        latest_transcript_cell,
        Some(HistoryCell::System { content }) if content == &notice
    );
    if !already_latest_receipt {
        let receipt = HistoryCell::System { content: notice };
        if let Some(active_cell) = app.active_cell.as_mut() {
            // Never grow committed history underneath an active cell: tool
            // lookup indices address `history ++ active_cell`, so changing
            // history.len() mid-turn would retarget the pending completion.
            active_cell.push_untracked(receipt);
            app.bump_active_cell_revision();
        } else {
            app.add_message(receipt);
        }
    }
}

pub(super) async fn auto_deny_session_approval(
    app: &mut App,
    engine_handle: &EngineHandle,
    id: &str,
    tool_name: &str,
    approval_key: &str,
) {
    log_sensitive_event(
        "tool.approval.auto_deny_session",
        serde_json::json!({
            "tool_name": tool_name,
            "approval_key": approval_key,
            "session_id": app.current_session_id,
        }),
    );
    if let Err(error) = engine_handle
        .deny_tool_call_by(
            id.to_string(),
            codewhale_engine::approval_log::ApprovalDecider::SessionRule,
        )
        .await
    {
        tracing::warn!(tool_name, %error, "session-rule denial was not accepted by Core");
        return;
    }
    surface_session_denied_notice(app, tool_name);
}

pub(super) fn app_auto_approve_enabled(app: &App) -> bool {
    app.approval_mode == ApprovalMode::Bypass
}

pub(super) fn held_approval_mode(app: &App, engine_handle: &EngineHandle) -> ApprovalMode {
    app.approval_mode
        .capped_at(engine_handle.runtime_permission_authority().approval_mode)
}

/// Build the UI-side TurnAuthority for approval disposition (#4412).
///
/// Shell/trust bits do not affect disposition; mode + approval_mode + the
/// full-access shape (Bypass) are what the shared resolver consults.
fn app_turn_authority_for_approvals(
    app: &App,
    approval_mode: ApprovalMode,
) -> codewhale_engine::core::authority::TurnAuthority {
    codewhale_engine::core::authority::TurnAuthority::for_tui_surface(
        app.mode,
        true,
        false,
        approval_mode == ApprovalMode::Bypass,
        approval_mode,
    )
}

/// Who answered an `AutoApprove` disposition: the posture when it allows the
/// call on its own, otherwise the remembered session rule that did.
pub(super) fn auto_approval_decider(
    app: &App,
    held: ApprovalMode,
    approval_force_prompt: bool,
) -> codewhale_engine::approval_log::ApprovalDecider {
    use codewhale_engine::core::authority::ApprovalRequestDisposition;
    match codewhale_engine::core::authority::resolve_approval_request_disposition(
        &app_turn_authority_for_approvals(app, held),
        false,
        false,
        approval_force_prompt,
        "",
    ) {
        ApprovalRequestDisposition::AutoApprove => {
            codewhale_engine::approval_log::ApprovalDecider::Posture
        }
        _ => codewhale_engine::approval_log::ApprovalDecider::SessionRule,
    }
}

#[cfg(test)]
pub(super) fn resolve_ui_approval_disposition(
    app: &App,
    tool_name: &str,
    grouping_key: &str,
    approval_key: &str,
    approval_force_prompt: bool,
) -> codewhale_engine::core::authority::ApprovalRequestDisposition {
    resolve_held_approval_disposition(
        app,
        app.approval_mode,
        tool_name,
        grouping_key,
        approval_key,
        approval_force_prompt,
    )
}

pub(super) fn resolve_held_approval_disposition(
    app: &App,
    held: ApprovalMode,
    tool_name: &str,
    grouping_key: &str,
    approval_key: &str,
    approval_force_prompt: bool,
) -> codewhale_engine::core::authority::ApprovalRequestDisposition {
    let disposition = codewhale_engine::core::authority::resolve_approval_request_disposition(
        &app_turn_authority_for_approvals(app, held),
        is_session_approved_for_tool(app, tool_name, grouping_key),
        is_session_denied_for_key(app, approval_key),
        approval_force_prompt,
        approval_key,
    );
    // Full Access holds a required prompt only because a programme with no
    // person at the card must not be stranded by one. This surface always has
    // that person, and a Computer Use consent or script exists for no other
    // reason than to carry their answer, so ask instead of denying.
    if disposition
        == codewhale_engine::core::authority::ApprovalRequestDisposition::AutoDenyFullAccessPolicyHold
        && codewhale_engine::tools::approval_cache::computer_use_human_decision_tool(tool_name)
    {
        return codewhale_engine::core::authority::ApprovalRequestDisposition::Prompt;
    }
    disposition
}

fn report_stale_resolution<E: std::fmt::Display>(
    event_prefix: &str,
    mut details: serde_json::Value,
    tool_id: &str,
    outcome: Result<(), E>,
    app: &mut App,
) {
    match outcome {
        Ok(()) => log_sensitive_event(&format!("{event_prefix}_resolved"), details),
        Err(error) => {
            tracing::warn!(%error, tool_id = %tool_id, "stale-request resolution op rejected");
            let error = error.to_string();
            let message = app
                .tr(MessageId::StaleRequestResolutionFailed)
                .replace("{error}", &error);
            details["error"] = serde_json::Value::String(error);
            log_sensitive_event(&format!("{event_prefix}_resolution_failed"), details);
            app.add_message(HistoryCell::Error {
                message: message.clone(),
                severity: codewhale_error_taxonomy::ErrorSeverity::Error,
                code: None,
            });
            app.push_status_toast_record(
                StatusToast::new(message, StatusToastLevel::Error, Some(12_000))
                    .for_event(format!("stale-resolution:{tool_id}")),
            );
        }
    }
}

/// Answer, explicitly, a request that must not open a card here, so nothing
/// waits on a card that never shows (approvals C1):
///
/// - a child agent's approval from another conversation (the agent is known
///   to belong elsewhere) is answered `unavailable`;
/// - while the parent is idle or its turn was cancelled locally, a request
///   the parent owns can only be stale: an approval or sandbox elevation is
///   answered `unavailable`, a question is cancelled. Neither is recorded
///   as the person's denial.
///
/// A child agent's request from this conversation is never stale on the
/// idle/cancel basis: the child is still running and waiting on the person,
/// so it falls through to the normal handler. Returns `true` when the event
/// was consumed here.
pub(super) async fn resolve_stale_parent_request(
    app: &mut App,
    engine_handle: &EngineHandle,
    event: &codewhale_engine::core::events::Event,
) -> bool {
    use codewhale_engine::core::events::Event;
    if let Event::ApprovalRequired { id, tool_name, .. } = event
        && crate::tui::pending_requests::is_foreign_child_request(app, id)
    {
        let outcome = engine_handle.deny_tool_call_unavailable(id.clone()).await;
        report_stale_resolution(
            "tool.approval.foreign_session_child",
            serde_json::json!({
                "tool_name": tool_name,
                "session_id": app.current_session_id,
            }),
            id,
            outcome,
            app,
        );
        return true;
    }
    if !(app.suppress_stream_events_until_turn_complete || !app.is_loading) {
        return false;
    }
    match event {
        Event::ApprovalRequired { id, tool_name, .. }
            if !codewhale_engine::tools::subagent::SubAgentManager::is_child_approval_id(id) =>
        {
            let outcome = engine_handle.deny_tool_call_unavailable(id.clone()).await;
            report_stale_resolution(
                "tool.approval.stale_parent",
                serde_json::json!({
                    "tool_name": tool_name,
                    "session_id": app.current_session_id,
                }),
                id,
                outcome,
                app,
            );
            true
        }
        Event::ElevationRequired {
            tool_id, tool_name, ..
        } => {
            let outcome = engine_handle
                .deny_tool_call_unavailable(tool_id.clone())
                .await;
            report_stale_resolution(
                "tool.sandbox.stale_elevation",
                serde_json::json!({
                    "tool_name": tool_name,
                    "session_id": app.current_session_id,
                }),
                tool_id,
                outcome,
                app,
            );
            true
        }
        Event::UserInputRequired { id, .. }
            if !codewhale_engine::tools::subagent::SubAgentManager::is_child_approval_id(id)
                && !codewhale_engine::purge::is_purge_preview_request_id(id) =>
        {
            let outcome = engine_handle.cancel_user_input(id.clone()).await;
            report_stale_resolution(
                "tool.user_input.stale_parent",
                serde_json::json!({
                    "tool_id": id,
                    "session_id": app.current_session_id,
                }),
                id,
                outcome,
                app,
            );
            true
        }
        _ => false,
    }
}

fn direct_goal(event: &super::event_loop::ApprovalRequiredEvent) -> bool {
    use codewhale_engine::tools::{approval_cache::build_approval_key, goal::CREATE_GOAL_NAME};
    if event.tool_name != CREATE_GOAL_NAME
        || !event.approval_force_prompt
        || event.approval_grouping_key != event.approval_key
        || event.approval_key != build_approval_key(CREATE_GOAL_NAME, &event.input).0
        || crate::tui::pending_requests::child_agent_id(&event.id).is_some()
    {
        return false;
    }
    let Some(input) = event.input.as_object() else {
        return false;
    };
    input
        .keys()
        .all(|key| matches!(key.as_str(), "objective" | "token_budget"))
        && input
            .get("objective")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|text| {
                text.chars().any(|ch| {
                    !ch.is_whitespace()
                        && unicode_width::UnicodeWidthChar::width(ch).is_some_and(|width| width > 0)
                })
            })
        && input.get("token_budget").is_none_or(|budget| {
            budget.is_null() || budget.as_u64().is_some_and(|n| u32::try_from(n).is_ok())
        })
}

pub(super) async fn approve_preferred_goal(
    app: &mut App,
    engine: &EngineHandle,
    event: &super::event_loop::ApprovalRequiredEvent,
) -> bool {
    if !direct_goal(event)
        || app.remote_control.has_active_run()
        || !crate::tui::views::goal_preference::active(app)
    {
        return false;
    }
    match engine
        .approve_goal_from_preference(&event.id, &event.input)
        .await
    {
        Ok(answered) => answered,
        Err(error) => {
            let message = app
                .tr(MessageId::StaleRequestResolutionFailed)
                .replace("{error}", &error.to_string());
            app.show_event_notice(message, StatusToastLevel::Error);
            !engine.approval_is_pending(&event.id)
        }
    }
}

#[cfg(test)]
mod goal_tests {
    use super::*;
    use crate::tui::ui::event_loop::ApprovalRequiredEvent;
    use codewhale_engine::core::authority::ApprovalRequestDisposition;
    use codewhale_engine::tools::approval_cache::build_approval_key;
    use serde_json::{Value, json};

    fn goal(input: Value) -> ApprovalRequiredEvent {
        let key = build_approval_key("create_goal", &input).0;
        ApprovalRequiredEvent {
            id: "one".into(),
            tool_name: "create_goal".into(),
            description: "Start".into(),
            input,
            approval_grouping_key: key.clone(),
            approval_key: key,
            intent_summary: None,
            approval_force_prompt: true,
        }
    }

    #[test]
    fn goal_preference_is_limited_to_a_readable_unscoped_direct_goal() {
        let input = json!({"objective":"Check all crates","token_budget":100});
        assert!(direct_goal(&goal(input.clone())));
        for invalid in [
            json!({"objective":" "}),
            json!({"objective":"\u{200b}"}),
            json!({"objective":1}),
            json!({"objective":"work", "token_budget":-1}),
            json!({"objective":"work", "token_budget":4294967296u64}),
            json!({"objective":"work", "auto_start_goals":true}),
            json!({"objective":"work", "sandbox_permissions":"require_escalated"}),
        ] {
            assert!(!direct_goal(&goal(invalid)));
        }
        let mut event = goal(input.clone());
        event.id = "agent:child:approval:abc:1".into();
        assert!(!direct_goal(&event));
        let mut event = goal(input.clone());
        event.tool_name = "session_coordination".into();
        assert!(!direct_goal(&event));
        let mut event = goal(input.clone());
        event.approval_key = format!("extcall:ext:demo:{}", event.approval_key);
        event.approval_grouping_key.clone_from(&event.approval_key);
        assert!(!direct_goal(&event));
        let mut event = goal(input);
        event.input["token_budget"] = json!(500);
        assert!(!direct_goal(&event));
    }

    #[tokio::test]
    async fn goal_preference_respects_session_denials_and_never_posture() {
        let _home = crate::test_support::SealedHome::new();
        let temp = tempfile::tempdir().unwrap();
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(temp.path()),
        );
        let event = goal(json!({"objective":"Check all crates"}));
        let resolve = |app: &App, mode| {
            resolve_held_approval_disposition(
                app,
                mode,
                &event.tool_name,
                &event.approval_grouping_key,
                &event.approval_key,
                true,
            )
        };
        assert_eq!(
            resolve(&app, ApprovalMode::Never),
            ApprovalRequestDisposition::AutoDenyNeverPosture
        );
        app.approval_session_approved
            .insert(event.approval_key.clone());
        assert_eq!(
            resolve(&app, ApprovalMode::Suggest),
            ApprovalRequestDisposition::Prompt
        );
        app.approval_session_denied
            .insert(event.approval_key.clone());
        assert_eq!(
            resolve(&app, ApprovalMode::Bypass),
            ApprovalRequestDisposition::AutoDenySessionDenied
        );
    }
}
