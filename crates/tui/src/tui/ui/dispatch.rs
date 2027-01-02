//! Getting a composed user message into a turn: dispatch, steering, and the
//! offline/queued message paths.
//!
//! Moved verbatim out of `ui.rs`.

use super::*;
use codewhale_engine::core::ops::TurnSpec;
use codewhale_models::Role;

pub(crate) fn dispatch_hotbar_slot(
    app: &mut App,
    config: &Config,
    slot: u8,
) -> Result<Option<HotbarDispatch>> {
    let known_action_ids = app
        .hotbar_actions
        .iter()
        .map(|action| action.id())
        .collect::<Vec<_>>();
    let bindings = config.resolve_hotbar_bindings(&known_action_ids).bindings;
    let Some(action_id) = bindings
        .iter()
        .find(|binding| binding.slot == slot)
        .map(|binding| binding.action.clone())
    else {
        return Ok(None);
    };

    let Some(action) = app.hotbar_actions.get(&action_id) else {
        app.show_command_result(
            format!("Hotbar slot {slot} action is not available: {action_id}"),
            StatusToastLevel::Warning,
        );
        app.needs_redraw = true;
        return Ok(Some(HotbarDispatch::Handled));
    };

    if let Some(reason) = action.disabled_reason(app) {
        app.show_command_result(
            format!("Hotbar slot {slot} action is not available: {reason}"),
            StatusToastLevel::Warning,
        );
        app.needs_redraw = true;
        return Ok(Some(HotbarDispatch::Handled));
    }

    action.dispatch(app, config).map(Some)
}

pub(crate) fn queued_ui_to_session(msg: &QueuedMessage) -> Result<QueuedSessionMessage> {
    anyhow::ensure!(
        msg.extension_command.is_none(),
        "Plugin command prompts cannot be persisted as user input"
    );
    Ok(QueuedSessionMessage {
        display: msg.display.clone(),
        skill_instruction: msg.skill_instruction.clone(),
        fleet_coordination: msg.fleet_coordination,
        fleet_mission: msg.fleet_mission,
        skill_provenance: msg.skill_provenance.clone(),
    })
}

pub(crate) fn queued_session_to_ui(msg: QueuedSessionMessage) -> QueuedMessage {
    QueuedMessage {
        display: msg.display,
        skill_instruction: msg.skill_instruction,
        fleet_coordination: msg.fleet_coordination,
        fleet_mission: msg.fleet_mission,
        skill_provenance: msg.skill_provenance,
        extension_command: None,
        approved_plan: None,
        owner_input: false,
        // Persistence does not carry this flag; restore may re-echo or rely on
        // pending preview. Live Queue path sets true after painting.
        history_echoed: false,
        waiting_for_relay: false,
        submit_rewrite: None,
    }
}

/// Echo a freshly submitted turn into the transcript before it waits on the
/// queue / offline bucket. Ops contract: every submit paints `HistoryCell::User`
/// before the model runs (queued included).
pub(crate) fn echo_queued_user_turn(app: &mut App, message: &mut QueuedMessage) {
    if message.history_echoed {
        return;
    }
    app.flush_active_cell();
    app.add_message(HistoryCell::User {
        content: message.authored_text().to_string(),
    });
    message.history_echoed = true;
    app.needs_redraw = true;
    app.scroll_to_bottom();
}

/// Paint command input as an attributed receipt and composer input as a user
/// turn, reusing its queue-time echo. Return the displayed cell's index.
pub(crate) fn paint_user_turn_cell(
    app: &mut App,
    message: &QueuedMessage,
    content: String,
) -> usize {
    if let Some((command, _)) = message.extension_command.as_ref() {
        app.add_message(HistoryCell::System {
            content: format!("{} command input:\n{content}", command.origin),
        });
        return app.history.len().saturating_sub(1);
    }
    let idx = if message.history_echoed
        && let Some(idx) = echoed_user_turn_cell(app, message.authored_text())
    {
        app.history[idx] = HistoryCell::User { content };
        app.bump_history_cell(idx);
        idx
    } else {
        app.flush_active_cell();
        app.add_message(HistoryCell::User { content });
        app.history.len().saturating_sub(1)
    };
    if let Some(rewrite) = &message.submit_rewrite {
        let note =
            codewhale_models::turn_classify::submit_note(&rewrite.original, &message.display);
        app.add_message(HistoryCell::System {
            content: format!(
                "{} The model received this instead of your message:\n{}",
                submit_change_notice(note),
                message.display
            ),
        });
    }
    idx
}

pub(crate) const SUBMIT_REWRITE_NOTICE: &str = "A message_submit hook replaced your message.";

pub(crate) fn submit_change_notice(content: &str) -> &'static str {
    if content.ends_with(codewhale_models::turn_classify::SUBMIT_ADDITION_NOTE) {
        "A plugin's hook added text to your message."
    } else {
        SUBMIT_REWRITE_NOTICE
    }
}

pub(crate) fn frame_submit_rewrite(message: &QueuedMessage, content: String) -> String {
    let Some(rewrite) = &message.submit_rewrite else {
        return content;
    };
    format!(
        "{content}\n\n{}",
        codewhale_models::turn_classify::submit_note(&rewrite.original, &message.display)
    )
}

/// The newest transcript cell that queue-time echo painted for `display`.
pub(crate) fn echoed_user_turn_cell(app: &App, display: &str) -> Option<usize> {
    app.history
        .iter()
        .enumerate()
        .rev()
        .find_map(|(idx, cell)| match cell {
            HistoryCell::User { content } if content == display => Some(idx),
            _ => None,
        })
}

fn reject_if_queue_full(app: &mut App, message: QueuedMessage) -> Option<QueuedMessage> {
    if app.follow_up_queue_full() {
        app.queue_message(message);
        return None;
    }
    Some(message)
}

pub(crate) fn enqueue_offline_message(app: &mut App, message: QueuedMessage) {
    app.queue_message(message);
    persist_offline_queue_state(app);
}

pub(crate) fn push_assistant_message(
    app: &mut App,
    text: String,
    thinking: Option<String>,
    tool_uses: PendingToolUses,
) {
    let mut blocks = Vec::new();
    if let Some(thinking) = thinking {
        blocks.push(ContentBlock::Thinking {
            thinking,
            signature: None,
            state: None,
            redacted_data: None,
        });
    }
    if !text.is_empty() {
        blocks.push(ContentBlock::Text {
            text,
            cache_control: None,
        });
    }
    blocks.extend(tool_uses);

    let has_sendable_content = blocks.iter().any(|block| {
        matches!(
            block,
            ContentBlock::Text { .. } | ContentBlock::ToolUse { .. }
        )
    });
    if has_sendable_content {
        app.push_api_message(Message {
            role: Role::Assistant,
            content: blocks,
        });
    }
}

pub(crate) fn replace_matching_assistant_text(
    app: &mut App,
    original_text: &str,
    translated_text: String,
) -> bool {
    for index in (0..app.api_messages.len()).rev() {
        let message = &app.api_messages[index];
        if message.role != "assistant"
            && message.role != codewhale_models::INTERRUPTED_ASSISTANT_ROLE
        {
            continue;
        }
        if let Some(i) = message.content.iter().position(
            |block| matches!(block, ContentBlock::Text { text, .. } if text == original_text),
        ) && let Some(message) = app.api_messages_mut().get_mut(index)
            && let ContentBlock::Text { text, .. } = &mut message.content[i]
        {
            *text = translated_text;
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineFleetTrigger {
    NotPresent,
    Activated,
    BlockedExternal,
}

fn is_inline_fleet_before_boundary(ch: Option<char>) -> bool {
    match ch {
        None => true,
        Some(c) => {
            c.is_whitespace()
                || matches!(
                    c,
                    '(' | '[' | '{' | '"' | '\'' | ',' | ';' | ':' | '—' | '–'
                )
        }
    }
}

fn is_inline_fleet_after_boundary(ch: Option<char>) -> bool {
    match ch {
        None => true,
        Some(c) => {
            c.is_whitespace()
                || matches!(
                    c,
                    '.' | ',' | '!' | '?' | ':' | ';' | ')' | ']' | '}' | '"' | '\''
                )
        }
    }
}

fn is_followed_by_off_word(rest: &str) -> bool {
    let trimmed = rest.trim_start_matches([' ', '\t']);
    if trimmed.len() == rest.len() {
        return false;
    }
    let Some(tail) = trimmed
        .get(..3)
        .filter(|prefix| prefix.eq_ignore_ascii_case("off"))
        .map(|_| &trimmed[3..])
    else {
        return false;
    };
    is_inline_fleet_after_boundary(tail.chars().next())
}

pub(crate) fn contains_inline_fleet_trigger(input: &str) -> bool {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut in_fenced_code = false;
    let mut line_start = true;
    while i < len {
        if line_start {
            let mut j = i;
            while j < len && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if bytes.get(j..j + 3) == Some(b"```") {
                in_fenced_code = !in_fenced_code;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
                if i < len {
                    i += 1;
                }
                line_start = true;
                continue;
            }
        }
        if in_fenced_code {
            line_start = bytes[i] == b'\n';
            i += 1;
            continue;
        }
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < len && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            i += ticks;
            line_start = false;
            while i < len {
                line_start = bytes[i] == b'\n';
                if bytes[i] == b'`' {
                    let mut close_ticks = 0;
                    while i + close_ticks < len && bytes[i + close_ticks] == b'`' {
                        close_ticks += 1;
                    }
                    i += close_ticks;
                    if close_ticks == ticks {
                        break;
                    }
                    continue;
                }
                i += 1;
            }
            continue;
        }
        if input[i..].starts_with("/fleet") {
            let before = input[..i].chars().next_back();
            let after_idx = i + "/fleet".len();
            let after = input[after_idx..].chars().next();
            if is_inline_fleet_before_boundary(before)
                && is_inline_fleet_after_boundary(after)
                && !is_followed_by_off_word(&input[after_idx..])
            {
                return true;
            }
        }
        let ch = input[i..].chars().next().unwrap_or('\0');
        line_start = ch == '\n';
        i += ch.len_utf8().max(1);
    }
    false
}

pub(crate) fn activate_fleet(app: &mut App, new_task: bool) {
    if new_task || !app.fleet_coordination_mode {
        let live_session = app.current_session_id.is_some();
        let starts_fleet = !app.fleet_coordination_mode || app.fleet_board.pending_starts_fleet();
        let current = app.fleet_board.mission();
        let waiting = queued_missions(app).filter(|id| *id > current).max();
        match waiting.filter(|_| !new_task) {
            Some(waiting) => app.fleet_board.await_mission(waiting, live_session),
            None => app.fleet_board.request_mission(live_session, waiting),
        }
        app.fleet_board.mark_pending_starts_fleet(starts_fleet);
    }
    if !app.fleet_coordination_mode {
        crate::commands::contract::persist_fleet_coordination_mode(app, true);
    }
    refresh_fleet_board_view(app);
    app.show_command_result(
        app.tr(MessageId::FleetCoordinationEnabled).into_owned(),
        StatusToastLevel::Info,
    );
}

fn queued_missions(app: &App) -> impl Iterator<Item = u64> + '_ {
    app.queued_messages
        .iter()
        .chain(app.queued_draft.as_ref())
        .chain(app.preparing_steers.iter().map(|steer| &steer.message))
        .chain(app.inflight_steers.iter().map(|steer| &steer.message))
        .filter(|message| message.fleet_coordination)
        .filter_map(|message| message.fleet_mission)
        .chain(
            app.sending_mission
                .filter(|_| app.dispatch_in_flight || app.is_loading),
        )
}

fn renew_passed_mission(app: &mut App, message: &mut QueuedMessage) {
    if message.fleet_coordination
        && message
            .fleet_mission
            .is_some_and(|mission| app.fleet_board.needs_fresh_mission(mission))
    {
        let live_session = app.current_session_id.is_some();
        let waiting = queued_missions(app).max();
        app.fleet_board.request_mission(live_session, waiting);
        message.fleet_mission = app.fleet_board.pending_mission();
        refresh_fleet_board_view(app);
    }
}

fn unclaimed_mission(app: &App) -> Option<u64> {
    app.fleet_board
        .pending_mission()
        .filter(|pending| !queued_missions(app).any(|mission| mission == *pending))
}

pub(crate) fn release_dropped_mission(app: &mut App, dropped: Option<u64>) {
    if dropped.is_none() || dropped != unclaimed_mission(app) {
        return;
    }
    let still_queued = queued_missions(app).max();
    app.fleet_board.drop_pending_mission(still_queued);
    refresh_fleet_board_view(app);
}

pub(crate) fn refresh_fleet_board_view(app: &mut App) {
    if let Some(view) = app.view_stack.top_fleet_missions_mut() {
        view.sync_live_board(
            app.fleet_board.clone(),
            app.fleet_coordination_mode,
            app.current_session_id.as_deref(),
        );
    }
}

pub(crate) fn apply_inline_fleet_trigger(app: &mut App, input: &str) -> InlineFleetTrigger {
    let external = app.external_agent.is_some();
    apply_inline_fleet_trigger_with_external(app, input, external)
}

fn block_external_fleet(app: &mut App) {
    app.fleet_coordination_mode = false;
    app.show_command_result(
        app.tr(MessageId::FleetCoordinationExternalUnavailable)
            .into_owned(),
        StatusToastLevel::Error,
    );
}

pub(crate) fn apply_inline_fleet_trigger_with_external(
    app: &mut App,
    input: &str,
    external_agent_active: bool,
) -> InlineFleetTrigger {
    if !contains_inline_fleet_trigger(input) {
        return InlineFleetTrigger::NotPresent;
    }
    if external_agent_active {
        block_external_fleet(app);
        return InlineFleetTrigger::BlockedExternal;
    }
    if !app.fleet_coordination_mode {
        activate_fleet(app, false);
    }
    InlineFleetTrigger::Activated
}

fn prepare_queued_fleet(
    app: &mut App,
    mut message: QueuedMessage,
    recovery: DispatchRecovery,
) -> Option<QueuedMessage> {
    if app.external_agent.is_some()
        && (message.fleet_coordination || message.fleet_mission.is_some())
    {
        match recovery {
            DispatchRecovery::Queued {
                restore_index,
                was_held,
            } => restore_queued_message(
                app,
                Some(restore_index.unwrap_or(0)),
                was_held || restore_index.is_none(),
                message,
            ),
            DispatchRecovery::Draft => {
                restore_queued_or_draft_message(app, recovery, message);
                app.queued_draft_was_held = true;
            }
            DispatchRecovery::Immediate | DispatchRecovery::Initial => {
                restore_queued_message(app, Some(0), true, message);
            }
        }
        persist_offline_queue_state(app);
        block_external_fleet(app);
        return None;
    }
    if let DispatchRecovery::Queued {
        restore_index,
        was_held,
    } = recovery
        && message.owner_input
        && message.extension_command.is_none()
        && !message.fleet_coordination
    {
        match apply_inline_fleet_trigger(app, &message.display) {
            InlineFleetTrigger::NotPresent => {}
            InlineFleetTrigger::Activated => {
                message.fleet_coordination = true;
                message.fleet_mission = message.fleet_mission.or(unclaimed_mission(app));
            }
            InlineFleetTrigger::BlockedExternal => {
                restore_queued_message(
                    app,
                    Some(restore_index.unwrap_or(0)),
                    was_held || restore_index.is_none(),
                    message,
                );
                return None;
            }
        }
    }
    Some(message)
}

pub(crate) fn parse_fleet_worker_mention(
    input: &str,
    known_workers: &[(String, String)],
) -> Option<(String, String, String)> {
    let trimmed = input.trim_start();
    let rest = trimmed.strip_prefix('@')?;
    let split_idx = rest.find(char::is_whitespace)?;
    let handle = rest[..split_idx].trim();
    if handle.is_empty() || handle.contains('/') || handle.contains('\\') || handle.contains('.') {
        return None;
    }
    let body = rest[split_idx..].trim();
    if body.is_empty() {
        return None;
    }
    let handle_key = codewhale_engine::tools::subagent::board::normalize_member_key(handle);
    let (agent_id, display_name) = known_workers.iter().find(|(id, name)| {
        codewhale_engine::tools::subagent::board::normalize_member_key(name) == handle_key
            || codewhale_engine::tools::subagent::board::normalize_member_key(id) == handle_key
    })?;
    Some((agent_id.clone(), display_name.clone(), body.to_string()))
}

pub(crate) fn build_queued_message(app: &mut App, input: String) -> QueuedMessage {
    let skill_instruction = app.active_skill.take();
    let skill_provenance = app.active_skill_provenance.take();
    let mut message =
        QueuedMessage::new(input, skill_instruction).with_skill_provenance(skill_provenance);
    message.fleet_coordination = app.fleet_coordination_mode;
    message.fleet_mission = unclaimed_mission(app);
    message
}

pub(crate) fn allowed_tools_for_message(
    configured: Option<Vec<String>>,
    message: &QueuedMessage,
) -> Option<Vec<String>> {
    if message.is_workflow_draft() {
        // `/workflow <objective>` is review-first. The model may draft and ask
        // for confirmation, but the host makes execution impossible in the
        // same turn even if the provider ignores that instruction.
        Some(Vec::new())
    } else {
        configured
    }
}

pub(crate) async fn submit_initial_input_if_ready(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
) -> Result<()> {
    if app.pending_fresh_session.is_some() || app.pending_launch.is_some() {
        return Ok(());
    }
    if !app.auto_submit_initial_input || app.input.trim().is_empty() {
        app.retire_deferred_prompt_notice();
        if app.input.trim().is_empty()
            && app.onboarding == OnboardingState::None
            && !app.redaction_gate
        {
            app.auto_submit_initial_input = false;
        }
        return Ok(());
    }

    if app.onboarding != OnboardingState::None || app.redaction_gate {
        if app
            .active_status_toast(crate::tui::underwater::ShellPhase::Typing)
            .is_none()
        {
            app.defer_initial_prompt_notice(INITIAL_PROMPT_DEFERRED_STATUS);
        }
        return Ok(());
    }

    app.auto_submit_initial_input = false;
    app.retire_deferred_prompt_notice();
    if !app.consolidate_startup_prompt_if_oversized() {
        return Ok(());
    }
    if let Some(input) = app.submit_input() {
        if apply_inline_fleet_trigger(app, &input) == InlineFleetTrigger::BlockedExternal {
            return Ok(());
        }
        let queued = build_queued_message(app, input);
        dispatch_user_message_with_recovery(
            app,
            config,
            engine_handle,
            queued,
            DispatchRecovery::Initial,
        )
        .await?;
    }
    Ok(())
}

pub(crate) fn message_from_submitted_input(
    app: &mut App,
    input: String,
) -> (QueuedMessage, DispatchRecovery) {
    if let Some(mut draft) = app.queued_draft.take() {
        app.queued_draft_was_held = false;
        draft.display = input;
        if app.external_agent.is_some()
            && (draft.fleet_coordination || draft.fleet_mission.is_some())
        {
            return (draft, DispatchRecovery::Draft);
        }
        draft.fleet_coordination = app.fleet_coordination_mode;
        draft.fleet_mission = draft
            .fleet_mission
            .or(unclaimed_mission(app))
            .filter(|_| draft.fleet_coordination);
        (draft, DispatchRecovery::Draft)
    } else {
        (
            build_queued_message(app, input),
            DispatchRecovery::Immediate,
        )
    }
}

pub(crate) fn take_next_queued_message(app: &mut App) -> Option<(QueuedMessage, DispatchRecovery)> {
    if app.input.is_empty() {
        let was_held = app.held_restored_queue > 0;
        return app.take_queued_message_for_dispatch(0).map(|message| {
            (
                message,
                DispatchRecovery::Queued {
                    restore_index: Some(0),
                    was_held,
                },
            )
        });
    }
    None
}

pub(crate) fn take_relay_follow_up(app: &mut App) -> Option<QueuedMessage> {
    if !app.queued_messages.front()?.waiting_for_relay
        || (app.remote_control.status() != codewhale_app_server::remote_control::Status::Connected
            && !app.remote_control.has_left_conversation())
        || app.remote_control.has_active_run()
        || app.is_loading
        || app.dispatch_in_flight
        || app.suppress_stream_events_until_turn_complete
        || app.runtime_turn_status.as_deref() == Some("in_progress")
        || app.is_compacting
        || app.manual_compaction_queued
        || app.is_purging
        || app.offline_mode
        || app.paused
        || app.redaction_gate
        || app.pending_fresh_session.is_some()
        || app.pending_launch.is_some()
        || app.cloud_thread.is_some()
        || app.external_agent.is_some()
        || app.agent_focus.is_some()
        || !app.view_stack.is_empty()
    {
        return None;
    }
    app.pop_queued_message()
}

fn show_relay_wait(app: &mut App) {
    let queued = app
        .tr(MessageId::AgentRailQueuedCount)
        .replace("{count}", &app.queued_message_count().to_string());
    let status = format!(
        "Runtime Chat · {} · {queued}",
        app.tr(MessageId::PhaseFinishing)
    );
    app.push_status_toast(status, StatusToastLevel::Info, Some(4_000));
}

pub(crate) async fn send_next_queued_message_now(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
) -> Result<bool> {
    if app.pending_launch.is_some() {
        return Ok(false);
    }
    let Some((message, recovery)) = take_next_queued_message(app) else {
        return Ok(false);
    };
    send_taken_queued_message_now(app, config, engine_handle, message, recovery).await?;
    Ok(true)
}

pub(crate) async fn send_queued_message_at_index_now(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    index: usize,
) -> Result<bool> {
    if app.pending_launch.is_some() {
        return Ok(false);
    }
    let was_held = index < app.held_restored_queue;
    let Some(message) = app.take_queued_message_for_dispatch(index) else {
        app.show_command_result(
            "Queued message not found".to_string(),
            StatusToastLevel::Warning,
        );
        return Ok(true);
    };
    send_taken_queued_message_now(
        app,
        config,
        engine_handle,
        message,
        DispatchRecovery::Queued {
            restore_index: Some(index),
            was_held,
        },
    )
    .await?;
    Ok(true)
}

pub(crate) async fn send_taken_queued_message_now(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    message: QueuedMessage,
    recovery: DispatchRecovery,
) -> Result<()> {
    if app.offline_mode {
        restore_queued_or_draft_message(app, recovery, message);
        app.show_command_result(
            app.tr(MessageId::ToastOfflineQueuedCount)
                .replace("{count}", &app.queued_message_count().to_string()),
            StatusToastLevel::Warning,
        );
        return Ok(());
    }

    if app.remote_control.runtime_chat_blocks_local_dispatch() {
        let mut message = message;
        message.waiting_for_relay = matches!(
            recovery,
            DispatchRecovery::Queued {
                restore_index: Some(0),
                was_held: false
            }
        );
        restore_queued_or_draft_message(app, recovery, message);
        show_relay_wait(app);
        return Ok(());
    }
    if app.dispatch_in_flight {
        // A spawned dispatch is still resolving route/sending its op (#4605):
        // there is no turn to steer into yet. Re-queue; the completion/turn
        // lifecycle will drive the next drain.
        restore_queued_or_draft_message(app, recovery, message);
        app.show_command_result(queued_follow_up_toast(app), StatusToastLevel::Info);
        return Ok(());
    }
    if app.is_loading {
        attempt_steer_with_queue_fallback(app, config, engine_handle, message, recovery);
    } else {
        let _ = dispatch_user_message_with_recovery(app, config, engine_handle, message, recovery)
            .await;
    }
    Ok(())
}

pub(crate) fn validate_extension_command_context(app: &App, message: &QueuedMessage) -> Result<()> {
    let Some((command, session_id)) = message.extension_command.as_ref() else {
        return Ok(());
    };
    anyhow::ensure!(
        app.current_session_id.as_deref() == Some(session_id.as_str())
            && app.workspace == command.workspace,
        "Plugin command belongs to a different session or workspace"
    );
    anyhow::ensure!(
        !app.offline_mode
            && app.agent_focus.is_none()
            && !app.paused
            && app.paused_goal_objective.is_none()
            && !app.remote_control.runtime_chat_blocks_local_dispatch(),
        "Plugin command prompts require the active root session online and unpaused"
    );
    codewhale_engine::extension_host::command::validate_selected_registration(command, session_id)
        .map_err(anyhow::Error::msg)
}

#[cfg(test)]
pub(crate) fn queued_message_content_for_app(
    app: &App,
    message: &QueuedMessage,
    cwd: Option<PathBuf>,
    git_cache: &mut crate::tui::git_mention::GitMentionCache,
) -> Result<String> {
    if message.extension_command.is_some() {
        validate_extension_command_context(app, message)?;
        return Ok(message.display.clone());
    }
    MentionContext::capture(app, message, cwd).content(message, git_cache)
}

#[derive(Clone, Debug)]
pub(super) struct MentionContext {
    workspace: PathBuf,
    cwd: Option<PathBuf>,
    completion_index: Option<std::sync::Arc<[String]>>,
    plugins: Option<std::sync::Arc<codewhale_plugins::PluginRegistry>>,
}

impl MentionContext {
    pub(super) fn capture(app: &App, message: &QueuedMessage, cwd: Option<PathBuf>) -> Self {
        Self {
            workspace: app.workspace.clone(),
            cwd,
            completion_index: app.composer.mention_discovery.fuzzy_candidates(
                &app.workspace,
                &app.composer.mention_cwd,
                app.mention_walk_depth,
                app.workspace_follow_symlinks,
            ),
            plugins: message
                .skill_provenance
                .as_ref()
                .map(|_| app.extension_plugin_view()),
        }
    }

    fn resolve(&self, message: &QueuedMessage) -> Result<(String, Vec<ContextReference>)> {
        let mut git_cache = crate::tui::git_mention::GitMentionCache::default();
        let references = crate::tui::file_mention::context_references_from_input_cached(
            &message.display,
            &self.workspace,
            self.cwd.clone(),
            &mut git_cache,
            self.completion_index.as_deref(),
        );
        Ok((self.content(message, &mut git_cache)?, references))
    }

    pub(super) fn content(
        &self,
        message: &QueuedMessage,
        git_cache: &mut crate::tui::git_mention::GitMentionCache,
    ) -> Result<String> {
        if let Some(provenance) = message.skill_provenance.as_ref() {
            provenance
                .verify_for(&self.workspace, self.plugins.as_deref())
                .map_err(anyhow::Error::msg)?;
        }
        // Stabilize macOS screencapture temp references before anything else sees
        // the text: macOS deletes those Temporary Items dirs minutes after capture.
        let stabilization_dir =
            crate::tui::file_mention::screenshot_stabilization_dir(&self.workspace);
        let display = crate::tui::file_mention::stabilize_screenshot_references(
            &message.display,
            &stabilization_dir,
        );
        let user_request = crate::tui::file_mention::user_request_with_file_mentions_cached(
            &display,
            &self.workspace,
            self.cwd.clone(),
            git_cache,
            self.completion_index.as_deref(),
        );
        let content = if let Some(skill_instruction) = message.skill_instruction.as_ref() {
            format!("{skill_instruction}\n\n---\n\nUser request: {user_request}")
        } else {
            user_request
        };
        Ok(content)
    }
}

pub(crate) fn dispatch_completion_permit(
    app: &App,
) -> std::result::Result<
    tokio::sync::mpsc::OwnedPermit<crate::tui::app::DispatchApplyFn>,
    &'static str,
> {
    let sender = app
        .dispatch_completion_tx
        .clone()
        .ok_or("dispatch completion mailbox is unavailable")?;
    sender.try_reserve_owned().map_err(|error| match error {
        tokio::sync::mpsc::error::TrySendError::Full(_) => "dispatch completion mailbox is full",
        tokio::sync::mpsc::error::TrySendError::Closed(_) => {
            "dispatch completion mailbox is closed"
        }
    })
}

#[cfg(test)]
pub(crate) async fn dispatch_user_message(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    message: QueuedMessage,
) -> Result<()> {
    dispatch_user_message_with_recovery(
        app,
        config,
        engine_handle,
        message,
        DispatchRecovery::Immediate,
    )
    .await
}

pub(crate) async fn dispatch_user_message_with_recovery(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    message: QueuedMessage,
    recovery: DispatchRecovery,
) -> Result<()> {
    if app.pending_fresh_session.is_some() || app.pending_launch.is_some() {
        restore_queued_or_draft_message(app, recovery, message);
        app.show_command_result(
            "A new session is awaiting Engine confirmation; sending is paused.".to_string(),
            StatusToastLevel::Warning,
        );
        return Ok(());
    }
    if let Some(refusal) = crate::tui::thread_session::dispatch_refusal(app) {
        recover_unstarted_external_message(app, message, recovery, &refusal);
        return Ok(());
    }
    if message.extension_command.is_some() {
        let admitted = validate_extension_command_context(app, &message).and_then(|()| {
            anyhow::ensure!(
                !app.is_loading
                    && !app.dispatch_in_flight
                    && !app.suppress_stream_events_until_turn_complete,
                "Plugin command prompts require an idle session"
            );
            Ok(())
        });
        if let Err(error) = admitted {
            app.restore_unsent_message(message);
            app.show_command_result(error.to_string(), StatusToastLevel::Error);
            return Err(error);
        }
    }
    if app.redaction_gate {
        recover_unstarted_external_message(app, message, recovery, INITIAL_PROMPT_DEFERRED_STATUS);
        return Ok(());
    }
    let stop_words = config.stop_words();
    if message.extension_command.is_none() && is_stop_word(&message.display, &stop_words).is_some()
    {
        if !crate::tui::external_agent::interrupt_external_turn(app) {
            engine_handle.cancel();
        }
        app.stopped_turn = true;
        app.show_command_result(
            "Turn stopped. Tool calls blocked for this turn.".to_string(),
            StatusToastLevel::Warning,
        );
        return Ok(());
    }
    let Some(mut message) = prepare_queued_fleet(app, message, recovery) else {
        return Ok(());
    };
    app.stopped_turn = false;
    if app.external_agent.is_some() {
        if let Err(error) = crate::tui::external_agent::dispatch_external_turn(app, message.clone())
        {
            recover_unstarted_external_message(app, message, recovery, &error.to_string());
            return Err(error);
        }
        return Ok(());
    }
    renew_passed_mission(app, &mut message);
    app.sending_mission = message.fleet_mission;

    // #1364: run mutable `message_submit` hooks before dispatch. Hooks see the
    // user's display text and may replace or block it before file mentions,
    // skill wrapping, history, and model input are resolved.
    // Fast-path skip when no hooks configured.
    if app
        .hooks
        .has_hooks_for_event(codewhale_config::hooks::HookEvent::MessageSubmit)
    {
        let context = app.base_hook_context().with_message(&message.display);
        let strict_gates = app.hooks.matched_strict_gate_labels(
            codewhale_config::hooks::HookEvent::MessageSubmit,
            &context,
        );
        let hooks = app.hooks.clone();
        let original_text = message.display.clone();

        if app.dispatch_completion_tx.is_some() {
            // The foreground transform is a gate, but its child wait belongs
            // on the blocking pool, never on the terminal event loop. Result
            // delivery reserves bounded mailbox capacity before any work or
            // state mutation, so the recovery closure cannot be dropped.
            let completion_permit = match dispatch_completion_permit(app) {
                Ok(permit) => permit,
                Err(error) => {
                    recover_unstarted_external_message(app, message, recovery, error);
                    return Err(anyhow::Error::msg(error));
                }
            };
            app.dispatch_in_flight = true;
            tokio::spawn(async move {
                let outcome = match tokio::task::spawn_blocking(move || {
                    hooks.execute_message_submit_transform_for_dispatch(&context, &original_text)
                })
                .await
                {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        tracing::error!(target: "hooks", %error, "message_submit executor task was lost");
                        lost_message_submit_outcome(&strict_gates)
                    }
                };
                let apply: crate::tui::app::DispatchApplyFn = Box::new(
                    move |app: &mut App,
                          engine_handle: &EngineHandle,
                          config: &Config|
                          -> anyhow::Result<()> {
                        if let Err(denial) =
                            apply_message_submit_outcome(app, &mut message, outcome)
                        {
                            app.dispatch_in_flight = false;
                            restore_message_submit_denial(app, message, recovery, denial);
                            return Ok(());
                        }
                        let _ = start_user_dispatch(app, config, engine_handle, message, recovery);
                        Ok(())
                    },
                );
                completion_permit.send(apply);
            });
            return Ok(());
        }

        // Unit tests intentionally omit the event-loop completion channel.
        // Keep those synchronous from the test's perspective while still
        // running the blocking child wait off the async runtime worker.
        let outcome = match tokio::task::spawn_blocking(move || {
            hooks.execute_message_submit_transform_for_dispatch(&context, &original_text)
        })
        .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                tracing::error!(target: "hooks", %error, "message_submit executor task was lost");
                lost_message_submit_outcome(&strict_gates)
            }
        };
        if let Err(denial) = apply_message_submit_outcome(app, &mut message, outcome) {
            restore_message_submit_denial(app, message, recovery, denial);
            return Ok(());
        }
    }

    if app.dispatch_completion_tx.is_some() {
        return start_user_dispatch(app, config, engine_handle, message, recovery);
    }

    let prepare = match prepare_user_dispatch(app, config, message.clone()) {
        Ok(prepare) => prepare,
        Err(error) => {
            recover_unstarted_external_message(app, message, recovery, &error.to_string());
            return Err(error);
        }
    };
    run_prepared_dispatch(app, config, engine_handle, prepare, recovery).await
}

pub(crate) fn lost_message_submit_outcome(
    strict_gates: &[String],
) -> codewhale_engine::hooks::MessageSubmitOutcome {
    if strict_gates.is_empty() {
        codewhale_engine::hooks::MessageSubmitOutcome::Unchanged {
            warning: Some(
                "message_submit hook executor did not run; submission continued because no strict gate matched"
                    .to_string(),
            ),
        }
    } else {
        codewhale_engine::hooks::MessageSubmitOutcome::Blocked {
            reason: "message_submit hook executor did not run; a strict gate blocked submission"
                .to_string(),
        }
    }
}

pub(crate) fn prepare_user_dispatch(
    app: &mut App,
    config: &Config,
    message: QueuedMessage,
) -> Result<UserDispatchPrepare> {
    anyhow::ensure!(!app.redaction_gate, "{INITIAL_PROMPT_DEFERRED_STATUS}");
    model_list::refresh_startup_recommendation(app, config);
    anyhow::ensure!(
        app.auto_model
            || !app.model.trim().is_empty()
            || app.external_agent.is_some()
            || app.cloud_thread.is_some(),
        "{} /model",
        app.tr(MessageId::ModelPickerTitle),
    );
    let _ = app.maybe_nudge_plugin_for_prompt(&message.display);

    // Plan paused-command changes without touching App or the engine pause
    // gate. Route selection can await and client preflight can fail; neither
    // may resume or discard a paused command unless a turn is ready to send.
    let extension_command = message.extension_command.is_some();
    if extension_command {
        validate_extension_command_context(app, &message)?;
        anyhow::ensure!(
            !app.is_loading && !app.suppress_stream_events_until_turn_complete,
            "Plugin command prompts require an idle session"
        );
    }
    let paused_dispatch = if extension_command {
        PausedCommandDispatch::None
    } else {
        plan_paused_command_message(app, message.authored_text())
    };

    let mention_context = (!extension_command)
        .then(|| MentionContext::capture(app, &message, std::env::current_dir().ok()));
    let (app_route_identity, route_config) =
        app_scoped_runtime_config(app, config).map_err(anyhow::Error::msg)?;

    // Providers with `literal_auto` give `auto` a provider-specific meaning:
    // any spelling stays a fixed model selection instead of routing.
    let auto_model_enabled =
        auto_router::effective_auto_model_selection(app, &route_config, &app_route_identity);
    let should_auto_resolve = auto_model_enabled;
    let auto_router_context = auto_router::recent_auto_router_context(&app.api_messages);

    // Capture the App state before any optimistic mutation so a failure can
    // roll back cleanly.
    let snapshot = UserDispatchSnapshot {
        session_write_owner: app.session_write_owner.clone(),
        is_loading: app.is_loading,
        suppress_stream_events_until_turn_complete: app.suppress_stream_events_until_turn_complete,
        runtime_turn_status: app.runtime_turn_status.clone(),
        receipt_text: app.receipt_text.clone(),
        receipt_started_at: app.receipt_started_at,
        tool_evidence: app.tool_evidence.clone(),
        history_len: app.history.len(),
        history_revisions_len: app.history_revisions.len(),
        last_send_at: app.last_send_at,
        active_turn_user_index: app.active_turn_user_index,
    };

    // --- Sync prepare: show the user message and spinner immediately so the
    // event loop can repaint before network I/O (#4605). The async phase runs
    // the auto-model route, compaction, and engine send off the render thread.
    app.is_loading = true;
    app.runtime_turn_status = None;
    app.clear_receipt();
    app.tool_evidence.clear();
    app.needs_redraw = true;

    // Already painted at Queue time — reuse that cell for reference
    // recording instead of duplicating the bubble.
    let history_cell = paint_user_turn_cell(app, &message, message.authored_text().to_string());
    app.active_turn_user_index = (!extension_command).then_some(history_cell);
    app.scroll_to_bottom();
    // Anchor the tail-flash to the moment the user message appears, not to
    // the async dispatch completion (which can lag by a route plan). The
    // failure path restores the pre-send timestamp from the snapshot.
    app.last_send_at = Some(Instant::now());
    let goal_objective = if extension_command {
        app.goal.objective.clone()
    } else {
        paused_dispatch.goal_objective(app)
    };
    let allowed_tools = allowed_tools_for_message(app.active_allowed_tools.clone(), &message);

    let accounting_origin = app.session_write_receipt.as_ref().and_then(|source| {
        match source.usage_origin(codewhale_engine::cost_status::scope_token()) {
            Ok(origin) => Some(origin),
            Err(error) => {
                tracing::warn!(%error, "auto routing session accounting origin unavailable; continuing with unknown cost");
                None
            }
        }
    });
    let input_authorship = if extension_command {
        codewhale_engine::core::ops::TurnInputAuthorship::NotPerson
    } else if let Some(plan) = message.approved_plan.as_ref() {
        codewhale_engine::core::ops::TurnInputAuthorship::ApprovedPlan(plan.clone())
    } else if message.owner_input {
        codewhale_engine::core::ops::TurnInputAuthorship::Person(message.display.clone())
    } else {
        codewhale_engine::core::ops::TurnInputAuthorship::NotPerson
    };
    Ok(UserDispatchPrepare {
        submission_id: uuid::Uuid::new_v4().to_string(),
        content: frame_submit_rewrite(&message, message.display.clone()),
        message,
        mention_context,
        references: Vec::new(),
        paused_dispatch,
        app_route_identity,
        route_config,
        goal_objective,
        goal_status: app.goal.status,
        goal_token_budget: app.goal.token_budget,
        mode: app.mode,
        api_provider: app.api_provider,
        app_model: app.model.clone(),
        auto_model: auto_model_enabled,
        reasoning_effort: app.reasoning_effort,
        allow_shell: app.allow_shell,
        trust_mode: app.trust_mode,
        auto_approve: app_auto_approve_enabled(app),
        approval_mode: app.approval_mode,
        translation_enabled: app.translation_enabled,
        allowed_tools,
        hook_executor: app.runtime_services.hook_executor.clone(),
        verbosity: app.verbosity.clone(),
        provenance: if extension_command {
            UserInputProvenance::Runtime
        } else {
            UserInputProvenance::ExternalUser
        },
        input_authorship,
        auto_router_context,
        should_auto_resolve,
        auto_compact_user_configured: app.auto_compact_user_configured,
        auto_compact: app.auto_compact,
        auto_compact_threshold_percent: app.auto_compact_threshold_percent,
        snapshot,
        cost_scope: codewhale_engine::cost_status::scope_token(),
        accounting_origin,
        history_cell,
    })
}

impl UserDispatchPrepare {
    pub(super) async fn resolve_mentions(&mut self) -> Result<()> {
        if let Some(context) = self.mention_context.take() {
            let message = self.message.clone();
            let (mut content, references) =
                tokio::task::spawn_blocking(move || context.resolve(&message)).await??;
            if let Some(note) = self.paused_dispatch.note() {
                content.push_str(note);
            }
            self.content = frame_submit_rewrite(&self.message, content);
            self.references = references;
        }
        Ok(())
    }
}

pub(crate) fn start_user_dispatch(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    message: QueuedMessage,
    recovery: DispatchRecovery,
) -> Result<()> {
    let completion_permit = match dispatch_completion_permit(app) {
        Ok(permit) => permit,
        Err(error) => {
            recover_unstarted_external_message(app, message, recovery, error);
            return Err(anyhow::Error::msg(error));
        }
    };
    let recovery_message = message.clone();
    let prepare = match prepare_user_dispatch(app, config, message) {
        Ok(prepare) => prepare,
        Err(error) => {
            recover_unstarted_external_message(app, recovery_message, recovery, &error.to_string());
            return Err(error);
        }
    };
    app.dispatch_in_flight = true;
    // #6800: a local cancel (Esc, stall recovery) trips this token so the
    // dispatch fails back to the composer at once instead of holding
    // `dispatch_in_flight` — and queueing every new send — for the full
    // `DISPATCH_TASK_BOUND` while it waits on engine admission.
    let cancel = tokio_util::sync::CancellationToken::new();
    app.dispatch_cancel = Some(cancel.clone());
    // Supervised: `spawned_dispatch_execute` owns the whole dispatch future,
    // so its completion callback always arrives — on success, on a panic, on
    // a local cancel, or when the dispatch exceeds its bound (#6184).
    tokio::spawn(spawned_dispatch_execute(
        prepare,
        recovery,
        engine_handle.clone(),
        completion_permit,
        cancel,
    ));
    Ok(())
}

/// Longest a dispatch may spend routing and waiting for engine admission
/// before it is failed back to the composer (#6184). An engine whose op
/// mailbox never frees (a wedged turn) used to hold the dispatch — and the
/// user's message — forever.
pub(crate) const DISPATCH_TASK_BOUND: std::time::Duration = std::time::Duration::from_secs(60);

pub(crate) async fn spawned_dispatch_execute(
    prepare: UserDispatchPrepare,
    recovery: DispatchRecovery,
    engine_handle: EngineHandle,
    completion_permit: tokio::sync::mpsc::OwnedPermit<crate::tui::app::DispatchApplyFn>,
    cancel: tokio_util::sync::CancellationToken,
) {
    let apply = supervised_dispatch(
        prepare,
        recovery,
        DISPATCH_TASK_BOUND,
        cancel,
        |prepare, recovery| spawned_dispatch_inner(prepare, recovery, engine_handle),
    )
    .await;
    completion_permit.send(apply);
}

/// Run one dispatch future under supervision. A dropped JoinHandle used to
/// turn a panic or a hang into a dispatch that never reported back: the
/// completion permit was dropped, `dispatch_in_flight` stayed set and the
/// message sat in limbo. Every outcome now yields a callback; a panic or an
/// overrun also leaves a log line and a `crashes/` record. A tripped `cancel`
/// token abandons the dispatch and fails it back through the same error
/// closure, so the unsent message returns to the composer exactly as on any
/// other dispatch failure (#6800).
pub(crate) async fn supervised_dispatch<F, Fut>(
    prepare: UserDispatchPrepare,
    recovery: DispatchRecovery,
    bound: std::time::Duration,
    cancel: tokio_util::sync::CancellationToken,
    run: F,
) -> crate::tui::app::DispatchApplyFn
where
    F: FnOnce(UserDispatchPrepare, DispatchRecovery) -> Fut,
    Fut: std::future::Future<Output = crate::tui::app::DispatchApplyFn>,
{
    use futures_util::FutureExt as _;
    let fallback = prepare.clone();
    let started = std::time::Instant::now();
    let supervised = std::panic::AssertUnwindSafe(run(prepare, recovery)).catch_unwind();
    let outcome = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            return build_dispatch_error_closure(
                fallback,
                recovery,
                "Message dispatch was cancelled before it reached the engine".to_string(),
            );
        }
        outcome = tokio::time::timeout(bound, supervised) => outcome,
    };
    match outcome {
        Ok(Ok(apply)) => apply,
        Ok(Err(panic)) => {
            let detail = codewhale_util::utils::panic_message(&*panic);
            codewhale_util::utils::record_caught_panic("user-dispatch", &detail);
            build_dispatch_error_closure(
                fallback,
                recovery,
                format!("Message dispatch hit an internal error: {detail}"),
            )
        }
        Err(_elapsed) => {
            codewhale_runtime::stall_report::report_stall(
                &codewhale_runtime::stall_report::StallReport {
                    source: "ui",
                    phase: "while dispatching the message (route planning / engine admission)"
                        .to_string(),
                    detail: Some(format!(
                        "{} / {}",
                        fallback
                            .app_route_identity
                            .compatibility()
                            .map_or(fallback.app_route_identity.key.as_str(), |row| row.label),
                        fallback.app_model
                    )),
                    turn_id: None,
                    provider_request: None,
                    since_progress: started.elapsed(),
                    bound: Some(bound),
                },
            );
            build_dispatch_error_closure(
                fallback,
                recovery,
                format!(
                    "Message dispatch stalled for {}s before the engine accepted it; your message was restored. Press Esc to cancel the running turn, then retry.",
                    bound.as_secs()
                ),
            )
        }
    }
}

/// Keep classifier receipts owned until the UI admits the operation to Engine.
/// Dropping a reserved dispatch (including a closed completion mailbox) must
/// settle its already-incurred usage in the original session scope.
pub(super) struct UnacceptedDispatchUsage {
    pub(super) scope: codewhale_engine::cost_status::CostScopeToken,
    pub(super) batch: Option<codewhale_engine::cost_status::RuntimeUsageBatch>,
}

impl Drop for UnacceptedDispatchUsage {
    fn drop(&mut self) {
        if let Some(batch) = self.batch.as_ref() {
            codewhale_engine::cost_status::record_runtime_usage_batch(self.scope, None, batch);
        }
    }
}

pub(crate) async fn spawned_dispatch_inner(
    mut prepare: UserDispatchPrepare,
    recovery: DispatchRecovery,
    engine_handle: EngineHandle,
) -> crate::tui::app::DispatchApplyFn {
    let held = interactive_posture(
        prepare.route_config.policy_only(),
        prepare.mode,
        prepare.approval_mode,
        prepare.allow_shell,
    )
    .await;
    match held {
        Ok(held) => {
            prepare.trust_mode = held.trust_mode(prepare.trust_mode);
            prepare.mode = held.mode;
            prepare.approval_mode = held.approval;
            prepare.auto_approve = held.approval == ApprovalMode::Bypass;
            prepare.allow_shell = held.shell;
            prepare.route_config.sandbox_mode = held.sandbox;
        }
        Err(error) => return build_dispatch_error_closure(prepare, recovery, error.to_string()),
    }
    if let Err(error) = prepare.resolve_mentions().await {
        return build_dispatch_error_closure(prepare, recovery, error.to_string());
    }
    if let Some((command, session_id)) = prepare.message.extension_command.as_ref()
        && let Err(error) =
            codewhale_engine::extension_host::command::validate_reference(command, session_id).await
    {
        return build_dispatch_error_closure(prepare, recovery, error);
    }
    if !prepare.auto_model {
        codewhale_engine::provider_lake::refresh_unverified_local_context(
            &prepare.route_config,
            &prepare.app_route_identity,
            &prepare.app_model,
        )
        .await;
    }
    // Bound in its own statement: the planner borrows `prepare`, and the error
    // arm moves it into the failure closure.
    let plan_result = plan_turn_route(TurnRoutePlanRequest {
        accounting_origin: prepare.accounting_origin.clone(),
        route_config: &prepare.route_config,
        app_route_identity: &prepare.app_route_identity,
        api_provider: prepare.api_provider,
        app_model: &prepare.app_model,
        auto_model: prepare.auto_model,
        reasoning_effort: prepare.reasoning_effort,
        mode: prepare.mode,
        content: &prepare.content,
        auto_router_context: &prepare.auto_router_context,
        should_auto_resolve: prepare.should_auto_resolve,
        allow_auto_router_response_cache: true,
        preflight_required: engine_handle.client_preflight_required(),
        auto_compact_user_configured: prepare.auto_compact_user_configured,
        auto_compact: prepare.auto_compact,
        auto_compact_threshold_percent: prepare.auto_compact_threshold_percent,
    })
    .await;
    let planned = match plan_result {
        Ok(planned) => planned,
        Err(err) => return build_dispatch_error_closure(prepare, recovery, err),
    };

    let PlannedTurnRoute {
        route: turn_route,
        compaction: turn_compaction,
        effective_provider,
        effective_model,
        effective_provider_identity,
        effective_provider_label,
        selected_reasoning_effort,
        effective_reasoning_effort,
        auto_controls_reasoning,
        auto_selection,
        initial_routed_usage,
        routing_source: _,
    } = planned;
    let effective_reasoning_tier = selected_reasoning_effort
        .unwrap_or(prepare.reasoning_effort)
        .normalize_for_route(
            effective_provider,
            &turn_route.candidate.endpoint().base_url,
            &turn_route.model,
        );
    let effective_reasoning_receipt = reasoning_effort_receipt_for_route(
        effective_reasoning_tier,
        effective_provider,
        &turn_route.candidate.endpoint().base_url,
        &turn_route.model,
    );

    let mut usage = UnacceptedDispatchUsage {
        scope: prepare.cost_scope,
        batch: Some(initial_routed_usage.clone()),
    };
    let route_limits = turn_route.candidate.limits();
    let context_window = turn_route.context_window;
    let op = Op::SendMessage(TurnSpec {
        profile_constitution: None,
        max_output_tokens: None,
        content: prepare.content.clone(),
        images: Vec::new(),
        mode: prepare.mode,
        route: Box::new(turn_route),
        compaction: Box::new(turn_compaction.clone()),
        initial_routed_usage: Box::new(initial_routed_usage),
        goal_objective: prepare.goal_objective.clone(),
        goal_token_budget: prepare.goal_token_budget,
        goal_status: prepare.goal_status,
        reasoning_effort: effective_reasoning_effort,
        reasoning_effort_auto: auto_controls_reasoning,
        auto_model: prepare.auto_model,
        allow_shell: prepare.allow_shell,
        trust_mode: prepare.trust_mode,
        auto_approve: prepare.auto_approve,
        approval_mode: prepare.approval_mode,
        translation_enabled: prepare.translation_enabled,
        allowed_tools: prepare.allowed_tools.clone(),
        dynamic_tools: Vec::new(),
        hook_executor: prepare.hook_executor.clone(),
        verbosity: prepare.verbosity.clone(),
        provenance: prepare.provenance,
        input_authorship: prepare.input_authorship.clone(),
        submission_id: Some(prepare.submission_id.clone()),
    });
    // Reserve capacity off the render thread, but do not let Engine start
    // until the completion callback has installed the UI's acceptance state.
    // Separate completion/event mailboxes otherwise allow TurnStarted (or
    // TurnComplete) to arrive before a callback that resets those newer facts.
    let permit = match engine_handle.tx_op.clone().reserve_owned().await {
        Ok(permit) => permit,
        Err(err) => return build_dispatch_error_closure(prepare, recovery, err.to_string()),
    };
    let outcome = UserDispatchOutcome {
        turn_compaction,
        effective_provider,
        effective_model,
        effective_provider_identity,
        effective_provider_label,
        effective_reasoning_effort: effective_reasoning_receipt,
        auto_selection,
        route_limits,
        context_window,
    };
    Box::new(move |app, current_engine, config| {
        // Admission stays serialized by this flag until its callback retires,
        // even if the user replaced the Engine/session while routing waited.
        app.dispatch_in_flight = false;
        // This request has no admitted Op and cannot emit TurnComplete. Retire
        // its local cancellation even after replacement, but leave a previous
        // admitted turn's suppression for that turn's terminal event to retire.
        if !prepare.snapshot.suppress_stream_events_until_turn_complete {
            app.suppress_stream_events_until_turn_complete = false;
        }
        if !engine_handle.tx_op.same_channel(&current_engine.tx_op)
            || prepare.cost_scope != codewhale_engine::cost_status::scope_token()
        {
            anyhow::bail!("Message dispatch belongs to a previous engine or session");
        }
        if !app.is_loading || engine_handle.tx_op.is_closed() {
            let error = if engine_handle.tx_op.is_closed() {
                "Engine stopped before accepting the message"
            } else {
                "Message dispatch was cancelled before it reached the engine"
            };
            return build_dispatch_error_closure(prepare, recovery, error.to_string())(
                app,
                &engine_handle,
                config,
            );
        }
        if let Err(error) = validate_extension_command_context(app, &prepare.message) {
            return build_dispatch_error_closure(prepare, recovery, error.to_string())(
                app,
                &engine_handle,
                config,
            );
        }
        let fleet = prepare.message.fleet_turn();
        build_dispatch_success_closure(prepare, outcome, recovery)(app, &engine_handle, config)?;
        // Existing Engine admission binds cancellation controls and the Op in
        // one FIFO. No await separates the UI checkpoint from this handoff.
        engine_handle.send_reserved_chat_op(permit, op, fleet);
        drop(usage.batch.take());
        Ok(())
    })
}

pub(crate) fn build_dispatch_success_closure(
    prepare: UserDispatchPrepare,
    outcome: UserDispatchOutcome,
    recovery: DispatchRecovery,
) -> crate::tui::app::DispatchApplyFn {
    Box::new(
        move |app: &mut App, engine_handle: &EngineHandle, config: &Config| -> anyhow::Result<()> {
            app.dispatch_in_flight = false;
            prepare.paused_dispatch.apply(app, engine_handle);
            app.session_write_owner = Some(
                codewhale_engine::session_manager::SessionWriteOwner::Submission(
                    prepare.submission_id.clone(),
                ),
            );

            let dispatch_started_at = Instant::now();
            app.is_loading = true;
            app.dispatch_started_at = Some(dispatch_started_at);
            app.runtime_turn_status = None;
            // last_send_at was already anchored in the sync prepare phase so
            // the tail-flash starts together with the visible user cell.
            app.last_submitted_prompt = prepare
                .message
                .extension_command
                .is_none()
                .then(|| prepare.message.display.clone());
            app.unanswered_submission = Some(crate::tui::app::UnansweredSubmission {
                message: prepare.message.clone(),
                history_cell: prepare.history_cell,
            });
            app.clear_receipt();
            app.tool_evidence.clear();

            if prepare.auto_model {
                app.last_effective_model = Some(outcome.effective_model.clone());
                app.last_effective_provider = Some(outcome.effective_provider);
                app.last_effective_provider_identity =
                    Some(outcome.effective_provider_identity.clone());
                app.last_effective_budget = Some(crate::tui::app::AutoRouteBudget {
                    provider: outcome.effective_provider,
                    provider_identity: outcome.effective_provider_identity.clone(),
                    model: outcome.effective_model.clone(),
                    limits: codewhale_engine::route_budget::known_route_limits(
                        outcome.route_limits,
                    ),
                    window: outcome.context_window,
                    restored: false,
                });
            } else {
                app.set_active_route_limits(outcome.route_limits);
                app.active_context_window = Some(outcome.context_window);
                app.active_context_window_source = outcome.context_window.source;
            }
            app.update_model_compaction_budget();

            app.system_prompt = Some(build_app_system_prompt_with_goal(
                app,
                config,
                app.goal.objective.as_deref(),
            ));
            let message_index = app.api_messages.len();
            app.record_submit_rewrite(prepare.history_cell, &prepare.content);
            if prepare.message.extension_command.is_none() {
                app.push_api_message(Message {
                    role: Role::User,
                    content: vec![ContentBlock::Text {
                        text: prepare.content,
                        cache_control: None,
                    }],
                });
            }
            app.record_context_references(prepare.history_cell, message_index, prepare.references);
            app.scroll_to_bottom();

            app.last_effective_reasoning_effort = Some(outcome.effective_reasoning_effort);
            if prepare.auto_model {
                if let Some(selection) = outcome.auto_selection.as_ref() {
                    app.last_auto_route_receipt = selection.receipt.clone();
                    let status = app
                        .tr(MessageId::AutoRouteSelectedToast)
                        .replace("{provider}", &outcome.effective_provider_label)
                        .replace("{model}", &outcome.effective_model)
                        .replace("{source}", selection.source.label());
                    app.push_status_toast(status, StatusToastLevel::Info, Some(6_000));
                }
            } else {
                app.last_effective_model = None;
                app.last_effective_provider = None;
                app.last_effective_provider_identity = None;
                app.last_auto_route_receipt = None;
            }
            app.pending_auto_route_receipt = outcome
                .auto_selection
                .as_ref()
                .and_then(|selection| selection.receipt.clone());
            app.pending_turn_route = Some((
                outcome.effective_provider,
                outcome.effective_model,
                prepare.auto_model,
            ));

            app.session.last_prompt_tokens = None;
            app.session.last_completion_tokens = None;
            app.session.last_prompt_cache_hit_tokens = None;
            app.session.last_prompt_cache_miss_tokens = None;
            app.session.last_reasoning_replay_tokens = None;
            maybe_warn_context_pressure_for_config(app, &outcome.turn_compaction);
            if let Some(message) = codewhale_plugins::plugin_reload_nudge(
                app.plugin_registry.as_ref(),
                &mut app.plugin_reload_nudge_stamp,
            ) {
                app.push_status_toast(message, StatusToastLevel::Warning, Some(8_000));
            }

            if matches!(
                recovery,
                DispatchRecovery::Queued { .. } | DispatchRecovery::Draft
            ) {
                app.show_command_result(
                    app.tr(MessageId::ToastSentIntoTurn).into_owned(),
                    StatusToastLevel::Success,
                );
            }
            if let Ok(manager) = SessionManager::default_location()
                && let Ok(session) = build_session_snapshot(app, &manager)
            {
                let projection = saved_work_projection(app, &session);
                if app.current_session_id.is_none() {
                    app.current_session_id = Some(session.metadata.id.clone());
                }
                match persist_with_pending_work_boundary(
                    app,
                    PersistRequest::SaveCheckpoint { session },
                    &projection,
                ) {
                    Ok(WorkProjectionPublish::PendingNewerUpdate) => {
                        app.surface_work_projection_pending();
                    }
                    Ok(_) => {}
                    Err(err) => {
                        app.show_command_result(
                            format!(
                                "To-do list update pending while saving turn checkpoint ({err})"
                            ),
                            StatusToastLevel::Warning,
                        );
                    }
                }
            }

            Ok(())
        },
    )
}

/// Missing-credential / auth preflight failures. The message never reached a
/// model, so it returns to the composer with a transcript line saying why
/// (`keep_unsent_message_for_connect`) rather than as an echo that has to be
/// typed again — which lost the text and then showed it twice (#6566).
pub(crate) fn is_missing_credential_dispatch_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("api key not found")
        || lower.contains("access token")
        || (lower.contains("credential")
            && (lower.contains("not found")
                || lower.contains("missing")
                || lower.contains("unavailable")
                || lower.contains("unsupported")))
}

pub(crate) fn build_dispatch_error_closure(
    prepare: UserDispatchPrepare,
    recovery: DispatchRecovery,
    error: String,
) -> crate::tui::app::DispatchApplyFn {
    Box::new(
        move |app: &mut App,
              _engine_handle: &EngineHandle,
              _config: &Config|
              -> anyhow::Result<()> {
            app.dispatch_in_flight = false;
            app.sending_mission = None;
            // No operation was admitted, including route/reservation failures:
            // retire only cancellation introduced by this dispatch. A previous
            // admitted turn may still need to suppress its queued events.
            if !prepare.snapshot.suppress_stream_events_until_turn_complete {
                app.suppress_stream_events_until_turn_complete = false;
            }
            if prepare.cost_scope != codewhale_engine::cost_status::scope_token() {
                anyhow::bail!("Message dispatch belongs to a previous session");
            }
            app.remote_control.fail_active_dispatch(&error);
            // Roll back the optimistic sync prepare mutations.
            app.session_write_owner = prepare.snapshot.session_write_owner.clone();
            app.is_loading = prepare.snapshot.is_loading;
            app.runtime_turn_status = prepare.snapshot.runtime_turn_status.clone();
            app.receipt_text = prepare.snapshot.receipt_text.clone();
            app.receipt_started_at = prepare.snapshot.receipt_started_at;
            app.tool_evidence = prepare.snapshot.tool_evidence.clone();
            let missing_credential = is_missing_credential_dispatch_error(&error);
            // Nothing was sent, so the optimistic echo goes too. A message
            // that is not in the transcript can be sent again without
            // appearing twice (#6566).
            app.history.truncate(prepare.snapshot.history_len);
            app.prune_transcript_index_state(prepare.snapshot.history_len);
            app.history_revisions
                .truncate(prepare.snapshot.history_revisions_len);
            // Never rewind the version: a cache keyed by (version, len) that
            // saw the rolled-back echo would match a different cell that
            // later lands at the same version and length.
            app.history_version = app.history_version.wrapping_add(1);
            app.last_send_at = prepare.snapshot.last_send_at;
            app.active_turn_user_index = prepare.snapshot.active_turn_user_index;
            app.needs_redraw = true;

            match recovery {
                DispatchRecovery::Immediate => {
                    if missing_credential {
                        keep_unsent_message_for_connect(app, prepare.message, &error);
                    } else {
                        restore_failed_immediate_submit(
                            app,
                            prepare.message,
                            &anyhow::Error::msg(error.clone()),
                        );
                    }
                }
                DispatchRecovery::Queued {
                    restore_index,
                    was_held,
                } => {
                    restore_queued_message(app, restore_index, was_held, prepare.message);
                    app.show_command_result(
                        app.tr(MessageId::DispatchFailedQueued)
                            .replace("{error}", &error)
                            .replace("{count}", &app.queued_message_count().to_string()),
                        StatusToastLevel::Error,
                    );
                }
                DispatchRecovery::Draft => {
                    restore_queued_or_draft_message(app, DispatchRecovery::Draft, prepare.message);
                    app.show_command_result(
                        format!("Message dispatch failed ({error}); queued draft restored"),
                        StatusToastLevel::Error,
                    );
                }
                DispatchRecovery::Initial => {
                    if missing_credential {
                        keep_unsent_message_for_connect(app, prepare.message, &error);
                    } else {
                        let initial_error = app
                            .tr(MessageId::DispatchFailedInitial)
                            .replace("{error}", &error);
                        restore_failed_immediate_submit(
                            app,
                            prepare.message,
                            &anyhow::Error::msg(initial_error),
                        );
                    }
                }
            }

            Err(anyhow::Error::msg(error))
        },
    )
}

pub(crate) fn parse_queue_send_command(input: &str) -> Option<Result<usize, String>> {
    let rest = strip_queue_command_prefix(input.trim())?;
    let mut parts = rest.split_whitespace();
    let action = parts.next()?;
    if !action.eq_ignore_ascii_case("send") && !action.eq_ignore_ascii_case("now") {
        return None;
    }
    let Some(raw_index) = parts.next() else {
        return Some(Err("Usage: /queue send <n>".to_string()));
    };
    if parts.next().is_some() {
        return Some(Err("Usage: /queue send <n>".to_string()));
    }
    let Ok(index) = raw_index.parse::<usize>() else {
        return Some(Err("Use a positive number".to_string()));
    };
    if index == 0 {
        return Some(Err("Use 1 or more".to_string()));
    }
    Some(Ok(index - 1))
}

pub(crate) fn strip_queue_command_prefix(input: &str) -> Option<&str> {
    for prefix in ["/queue", "/queued"] {
        if let Some(rest) = input.strip_prefix(prefix)
            && (rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
        {
            return Some(rest);
        }
    }
    None
}

type SteerPermit = codewhale_engine::core::engine::handle::SteerPermit;
type SteerPreparation = (
    codewhale_engine::hooks::MessageSubmitOutcome,
    Option<(String, Vec<ContextReference>, SteerPermit)>,
);

pub(crate) struct PreparingSteer {
    pub(super) message: QueuedMessage,
    recovery: DispatchRecovery,
    queue_index: usize,
    deadline: tokio::time::Instant,
    work: Option<futures_util::future::BoxFuture<'static, Result<SteerPreparation>>>,
}

impl PreparingSteer {
    pub(crate) fn forget_queue_position(&mut self, index: usize) -> usize {
        if index < self.queue_index {
            self.queue_index -= 1;
            index
        } else if matches!(self.recovery, DispatchRecovery::Queued { .. }) {
            index + 1
        } else {
            index
        }
    }

    pub(crate) fn shift_for_queue_insert(&mut self, index: usize) -> usize {
        if index <= self.queue_index {
            self.queue_index += 1;
            index
        } else if !matches!(self.recovery, DispatchRecovery::Draft) {
            index + 1
        } else {
            index
        }
    }
}

pub(super) fn recovered_steer_queue(
    app: &App,
) -> (VecDeque<QueuedMessage>, usize, Option<QueuedMessage>) {
    let mut queue = app.queued_messages.clone();
    let mut held = app.held_restored_queue;
    let draft_index = if app.input.is_empty() && app.queued_draft.is_none() {
        app.preparing_steers
            .iter()
            .position(|p| matches!(p.recovery, DispatchRecovery::Draft))
    } else {
        None
    };
    let mut draft = None;
    for (offset, pending) in app.preparing_steers.iter().enumerate().rev() {
        if Some(offset) == draft_index {
            draft = Some(pending.message.clone());
            continue;
        }
        let was_held = matches!(
            pending.recovery,
            DispatchRecovery::Queued { was_held: true, .. }
        );
        let index = pending.queue_index.min(queue.len());
        queue.insert(index, pending.message.clone());
        if was_held || index < held {
            held += 1;
        }
    }
    (queue, held, draft)
}

pub(crate) fn restore_preparing_steers(app: &mut App) {
    if app.preparing_steers.is_empty() {
        return;
    }
    app.steer_cancel.cancel();
    app.steer_cancel = Default::default();
    let (queue, held, draft) = recovered_steer_queue(app);
    app.preparing_steers.clear();
    app.queued_messages = queue;
    app.held_restored_queue = held;
    if let Some(draft) = draft {
        restore_queued_or_draft_message(app, DispatchRecovery::Draft, draft);
    }
}

fn start_next_steer(app: &mut App, engine_handle: &EngineHandle) -> bool {
    let Some((deadline, work)) = app
        .preparing_steers
        .front_mut()
        .and_then(|p| Some((p.deadline, p.work.take()?)))
    else {
        return true;
    };
    let completion = match dispatch_completion_permit(app) {
        Ok(permit) => permit,
        Err(err) => {
            restore_preparing_steers(app);
            app.show_command_result(format!("Could not steer: {err}"), StatusToastLevel::Error);
            return false;
        }
    };
    let cancel = app.steer_cancel.clone();
    let origin = engine_handle.clone();
    let session = app.current_session_id.clone();
    let workspace = app.workspace.clone();
    let turn = app.turn_counter;
    tokio::spawn(async move {
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            result = tokio::time::timeout_at(deadline, work) => result.map_err(anyhow::Error::from).and_then(|r| r),
        };
        completion.send(Box::new(move |app, engine, _| {
            if cancel.is_cancelled() {
                return Ok(());
            }
            if !origin.tx_op.same_channel(&engine.tx_op) || workspace != app.workspace || session != app.current_session_id {
                restore_preparing_steers(app);
                app.held_restored_queue = app.queued_messages.len();
                if app.queued_draft.is_some() {
                    app.queued_draft_was_held = true;
                }
                app.show_command_result("Steering was interrupted by a workspace or session change. Recovered input is held for review.", StatusToastLevel::Warning);
                return Ok(());
            }
            let result = if app.is_loading
                && !app.stopped_turn
                && !app.suppress_stream_events_until_turn_complete
                && turn == app.turn_counter
            {
                result
            } else {
                Err(anyhow::anyhow!(
                    "the original turn ended or was interrupted"
                ))
            };
            let result = if tokio::time::Instant::now() >= deadline {
                Err(anyhow::anyhow!("steering timed out before engine admission"))
            } else { result };
            let result = result.and_then(|(outcome, payload)| {
                let Some(pending) = app.preparing_steers.front() else {
                    anyhow::bail!("steering preparation was retired");
                };
                let mut message = pending.message.clone();
                if let Err(denial) = apply_message_submit_outcome(app, &mut message, outcome) {
                    return Ok(Some(denial));
                }
                let (content, references, permit) =
                    payload.ok_or_else(|| anyhow::anyhow!("missing steering input"))?;
                commit_prepared_steer(app, engine, message, content, references, permit);
                Ok(None)
            });
            let failure = match result {
                Ok(None) => {
                    app.preparing_steers.pop_front();
                    app.push_status_toast(
                        app.tr(MessageId::ToastSentIntoTurn).into_owned(),
                        StatusToastLevel::Info,
                        Some(1_500),
                    );
                    start_next_steer(app, engine);
                    None
                }
                Err(err) => Some(format!("{} ({err})", app.tr(MessageId::ToastCouldNotSendIntoTurn))),
                Ok(Some(reason)) => Some(format!("{}: {reason}", app.tr(MessageId::ToastHookBlockedFollowUp))),
            };
            if let Some(failure) = failure {
                restore_preparing_steers(app);
                app.push_status_toast(failure, StatusToastLevel::Warning, Some(4_000));
            }
            persist_offline_queue_state(app);
            Ok(())
        }));
    });
    true
}

pub(crate) fn attempt_steer_with_queue_fallback(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    message: QueuedMessage,
    recovery: DispatchRecovery,
) -> bool {
    if message.extension_command.is_some()
        || is_stop_word(&message.display, &config.stop_words()).is_some()
    {
        if message.extension_command.is_none() {
            if !crate::tui::external_agent::interrupt_external_turn(app) {
                engine_handle.cancel();
            }
            app.stopped_turn = true;
            restore_preparing_steers(app);
            app.show_command_result(
                "Turn stopped. Tool calls blocked for this turn.",
                StatusToastLevel::Warning,
            );
        }
        restore_queued_or_draft_message(app, recovery, message);
        return false;
    }
    let Some(message) = reject_if_queue_full(app, message) else {
        return false;
    };
    let Some(message) = prepare_queued_fleet(app, message, recovery) else {
        return false;
    };
    if message.fleet_coordination
        && message.fleet_mission.is_some()
        && (app
            .sending_mission
            .is_some_and(|mission| app.fleet_board.mission() != mission)
            || app
                .preparing_steers
                .iter()
                .any(|steer| steer.message.fleet_mission.is_some()))
    {
        if let DispatchRecovery::Queued {
            restore_index,
            was_held,
        } = recovery
        {
            restore_queued_message(app, restore_index, was_held, message);
        } else {
            app.queue_message(message);
        }
        persist_offline_queue_state(app);
        let receipt = if app.held_restored_queue > 0 {
            app.tr(MessageId::AgentRailQueuedCount)
                .replace("{count}", &app.queued_message_count().to_string())
        } else {
            queued_follow_up_toast(app)
        };
        app.show_command_result(receipt, StatusToastLevel::Info);
        return false;
    }
    let mentions = MentionContext::capture(app, &message, std::env::current_dir().ok());
    let hook = app
        .hooks
        .has_hooks_for_event(codewhale_config::hooks::HookEvent::MessageSubmit)
        .then(|| {
            (
                app.hooks.clone(),
                app.base_hook_context().with_message(&message.display),
            )
        });
    let reserve = engine_handle.reserve_current_steer();
    let mut input = message.clone();
    let work = Box::pin(async move {
        use codewhale_engine::hooks::MessageSubmitOutcome;
        let (outcome, resolved) = tokio::task::spawn_blocking(move || {
            let outcome = match hook {
                Some((hooks, context)) => {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        hooks
                            .execute_message_submit_transform_for_dispatch(&context, &input.display)
                    }))
                    .unwrap_or_else(|_| {
                        let gates = hooks.matched_strict_gate_labels(
                            codewhale_config::hooks::HookEvent::MessageSubmit,
                            &context,
                        );
                        lost_message_submit_outcome(&gates)
                    })
                }
                None => MessageSubmitOutcome::unchanged(),
            };
            match &outcome {
                MessageSubmitOutcome::Blocked { .. } => return Ok((outcome, None)),
                MessageSubmitOutcome::Replaced { text, .. } => input.display.clone_from(text),
                MessageSubmitOutcome::Unchanged { .. } => {}
            }
            let resolved = mentions.resolve(&input)?;
            Ok::<_, anyhow::Error>((outcome, Some(resolved)))
        })
        .await??;
        let payload = match resolved {
            Some((content, references)) => Some((content, references, reserve.await?)),
            None => None,
        };
        Ok((outcome, payload))
    });
    app.preparing_steers.push_back(PreparingSteer {
        message,
        recovery,
        queue_index: match recovery {
            DispatchRecovery::Queued { restore_index, .. } => restore_index.unwrap_or(0),
            _ => app.queued_messages.len(),
        },
        deadline: tokio::time::Instant::now() + DISPATCH_TASK_BOUND,
        work: Some(work),
    });
    if !matches!(
        recovery,
        DispatchRecovery::Queued {
            restore_index: None,
            ..
        }
    ) {
        persist_offline_queue_state(app);
    }
    start_next_steer(app, engine_handle)
}

fn commit_prepared_steer(
    app: &mut App,
    engine_handle: &EngineHandle,
    mut message: QueuedMessage,
    mut content: String,
    references: Vec<ContextReference>,
    permit: SteerPermit,
) {
    renew_passed_mission(app, &mut message);
    let paused_dispatch = plan_paused_command_message(app, message.authored_text());
    if let Some(note) = paused_dispatch.note() {
        content.push_str(note);
    }
    let content = frame_submit_rewrite(&message, content);
    // Send exactly what the engine will store. `turn_loop` commits a steer as
    // `pending.commit().trim()`, so a composer newline or an appended note
    // left the held copy differing from the record by whitespace alone --
    // `accepted_steer_index` then never matched, the steer was never
    // promoted, and the "sending into this turn" card kept showing a message
    // the transcript had already delivered. Trimming here keeps that match an
    // exact comparison, which is the stronger invariant.
    let content = content.trim().to_string();
    let message_index = app.api_messages.len();

    paused_dispatch.apply(app, engine_handle);

    let person_text = if message.extension_command.is_none()
        && message.approved_plan.is_none()
        && message.owner_input
    {
        Some(message.display.clone())
    } else {
        None
    };

    permit.send_chat_input(content.clone(), person_text, Some(message.fleet_turn()));
    if message.fleet_mission.is_some() {
        app.sending_mission = message.fleet_mission;
    }
    app.last_submitted_prompt = Some(message.display.clone());

    // #6190: the steer channel accepting the text is not the turn accepting
    // it. The engine commits a steer at the next step boundary and discards
    // one whose turn has already moved on, so painting a settled cell and
    // pushing `api_messages` here produced two defects at once: the cell sat
    // above the assistant content the record places before it, and a dropped
    // steer left a transcript entry the model never saw. Hold it as in-flight
    // instead — it renders in the "sending into turn" preview until the
    // engine's own `SessionUpdated` shows it, which is also where it learns
    // its real message index.
    app.inflight_steers
        .push_back(crate::tui::app::InflightSteer {
            message,
            content,
            sent_after_index: message_index,
            references,
        });
    app.needs_redraw = true;

    app.show_command_result(
        "Steering current turn...".to_string(),
        StatusToastLevel::Info,
    );
}

/// Promote every in-flight steer the engine's record now contains.
///
/// Called from `apply_engine_session_projection` after the projection lands,
/// so the transcript cell is appended in the position the record gives it:
/// below the assistant work that preceded the steer, as the newest entry.
/// Matching is on the exact text handed to `EngineHandle::steer`, which the
/// engine stores as the accepted user message's first text block, searched
/// from the index the steer was sent after so an identical earlier message
/// cannot claim it.
pub(crate) fn settle_accepted_steers(app: &mut App) {
    if app.inflight_steers.is_empty() {
        return;
    }
    let mut unsettled = VecDeque::new();
    for steer in std::mem::take(&mut app.inflight_steers) {
        let Some(index) = accepted_steer_index(app, &steer) else {
            unsettled.push_back(steer);
            continue;
        };
        app.claimed_steer_indices.insert(index);
        app.flush_active_cell();
        let display = format!("+ {}", steer.message.authored_text());
        let history_cell = paint_user_turn_cell(app, &steer.message, display);
        app.record_submit_rewrite(history_cell, &steer.content);
        app.record_context_references(history_cell, index, steer.references);
        app.needs_redraw = true;
    }
    app.inflight_steers = unsettled;
}

fn accepted_steer_index(app: &App, steer: &crate::tui::app::InflightSteer) -> Option<usize> {
    let start = steer.sent_after_index.min(app.api_messages.len());
    app.api_messages
        .iter()
        .enumerate()
        .skip(start)
        .find(|(index, message)| {
            !app.claimed_steer_indices.contains(index)
                && message.role == Role::User
                && matches!(
                    message.content.first(),
                    Some(ContentBlock::Text { text, .. }) if text == &steer.content
                )
        })
        .map(|(index, _)| index)
}

pub(crate) fn settle_unaccepted_steers_at_turn_end(app: &mut App) {
    if !app.dispatch_in_flight {
        app.sending_mission = None;
    }
    let preparing = !app.preparing_steers.is_empty();
    restore_preparing_steers(app);
    settle_accepted_steers(app);
    if app.inflight_steers.is_empty() {
        app.claimed_steer_indices.clear();
        return;
    }
    let deferred = std::mem::take(&mut app.inflight_steers);
    if preparing {
        for steer in deferred.into_iter().rev() {
            restore_queued_message(app, Some(0), false, steer.message);
        }
    } else {
        app.queued_messages.extend(
            deferred
                .into_iter()
                .map(|steer| steer.message.into_authored()),
        );
    }
    app.claimed_steer_indices.clear();
    app.needs_redraw = true;
}

fn queued_follow_up_toast(app: &App) -> String {
    if app.offline_mode {
        return app.tr(MessageId::ToastQueuedOffline).into_owned();
    }
    let count = app.queued_message_count();
    if count <= 1 {
        app.tr(MessageId::ToastQueuedFollowUp).into_owned()
    } else {
        app.tr(MessageId::ToastQueuedFollowUpCount)
            .replace("{count}", &count.to_string())
    }
}

pub(crate) async fn dispatch_composer_message(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    message: QueuedMessage,
    recovery: DispatchRecovery,
    action: ComposerSubmitAction,
) -> Result<()> {
    if app.pending_fresh_session.is_some() || app.pending_launch.is_some() {
        restore_queued_or_draft_message(app, recovery, message);
        app.show_command_result(
            "A new session is awaiting Engine confirmation; sending is paused.".to_string(),
            StatusToastLevel::Warning,
        );
        return Ok(());
    }
    if message.extension_command.is_some() || app.cloud_thread.is_some() {
        return dispatch_user_message_with_recovery(app, config, engine_handle, message, recovery)
            .await;
    }
    // The ordinary web mirror does not block local prompts. Isolated Runtime
    // Chat is different: it owns a provider-backed native turn that is not
    // reflected by the interactive engine's `is_loading` bit. Preserve the
    // local message in the queue until that exact turn and its terminal relay
    // receipt have settled, so one attached run never has two inference loops.
    if app.remote_control.runtime_chat_blocks_local_dispatch() {
        if app.agent_focus.is_some()
            || ((app.fleet_coordination_mode || !app.fleet_board.is_empty())
                && message.display.trim_start().starts_with('@'))
        {
            app.restore_unsent_message(message);
            app.push_status_toast(
                app.tr(MessageId::PhaseFinishing).into_owned(),
                StatusToastLevel::Info,
                Some(4_000),
            );
            return Ok(());
        }
        let mut message = message;
        message.waiting_for_relay = !app.offline_mode;
        echo_queued_user_turn(app, &mut message);
        enqueue_offline_message(app, message);
        show_relay_wait(app);
        return Ok(());
    }

    // Agent focus: the composer addresses one child's fork, not the main
    // session. The follow-up is real runtime work (Op::FollowUpSubAgent); the
    // main transcript keeps a receipt line and the focused view echoes the
    // message until the child's own transcript carries it.
    if let Some(focus) = app.agent_focus.as_ref() {
        let agent_id = focus.agent_id.clone();
        let label = focus.label.clone();
        let text = message.display.clone();
        crate::tui::agent_focus::echo_user_follow_up(app, &text);
        let receipt = app
            .tr(codewhale_localization::MessageId::AgentFocusFollowUpQueued)
            .replace("{agent}", &label);
        app.push_history_cell(crate::tui::history::HistoryCell::System { content: receipt });
        // #6150: the input path never awaits a full op channel. The follow-up
        // is retryable; a rejected send surfaces immediately.
        super::provider_routes::sync_worker_posture(app, engine_handle).await;
        if let Err(err) =
            engine_handle.try_send(codewhale_engine::core::ops::Op::FollowUpSubAgent {
                agent_id: agent_id.clone(),
                text,
            })
        {
            let reason = if err
                .downcast_ref::<tokio::sync::mpsc::error::TrySendError<codewhale_engine::core::ops::Op>>()
                .is_some_and(|e| matches!(e, tokio::sync::mpsc::error::TrySendError::Full(_)))
            {
                "engine busy"
            } else {
                "engine unavailable"
            };
            let failed = app
                .tr(codewhale_localization::MessageId::AgentFocusFollowUpFailed)
                .replace("{agent}", &label)
                .replace("{reason}", reason);
            app.push_status_toast(failed, StatusToastLevel::Warning, Some(5_000));
        }
        return Ok(());
    }

    if app.fleet_coordination_mode || !app.fleet_board.is_empty() {
        let mut known_workers: Vec<(String, String)> = Vec::new();
        for member in app.fleet_board.members.values() {
            if let Some(id) = member.agent_id.as_ref() {
                known_workers.push((id.clone(), member.name.clone()));
            }
        }
        for row in app.current_agent_roster() {
            let display = app
                .agent_label_map
                .get(&row.worker_id)
                .cloned()
                .unwrap_or_else(|| row.display_name.clone());
            known_workers.push((row.worker_id.clone(), display));
        }
        if let Some((agent_id, label, body)) =
            parse_fleet_worker_mention(&message.display, &known_workers)
        {
            app.push_history_cell(crate::tui::history::HistoryCell::System {
                content: format!("Sent to @{label}: {body}"),
            });
            super::provider_routes::sync_worker_posture(app, engine_handle).await;
            if let Err(err) =
                engine_handle.try_send(codewhale_engine::core::ops::Op::FollowUpSubAgent {
                    agent_id,
                    text: body,
                })
            {
                let reason = if err
                    .downcast_ref::<tokio::sync::mpsc::error::TrySendError<codewhale_engine::core::ops::Op>>()
                    .is_some_and(|e| matches!(e, tokio::sync::mpsc::error::TrySendError::Full(_)))
                {
                    "engine busy"
                } else {
                    "engine unavailable"
                };
                let failed = app
                    .tr(codewhale_localization::MessageId::AgentFocusFollowUpFailed)
                    .replace("{agent}", &label)
                    .replace("{reason}", reason);
                app.push_status_toast(failed, StatusToastLevel::Warning, Some(5_000));
            }
            app.needs_redraw = true;
            return Ok(());
        }
    }
    let disposition = match action {
        _ if is_stop_word(&message.display, &config.stop_words()).is_some() => {
            SubmitDisposition::Immediate
        }
        ComposerSubmitAction::Submit(disposition) => disposition,
        ComposerSubmitAction::SendQueuedNow | ComposerSubmitAction::Noop => {
            // The caller extracted a non-empty input, so these can only arise
            // if state changed between key resolution and dispatch. Queueing
            // is lossless and preserves ordering in that narrow race.
            SubmitDisposition::Queue
        }
    };
    match disposition {
        SubmitDisposition::Immediate => {
            let _ =
                dispatch_user_message_with_recovery(app, config, engine_handle, message, recovery)
                    .await;
            Ok(())
        }
        SubmitDisposition::Queue => {
            let Some(mut message) = reject_if_queue_full(app, message) else {
                return Ok(());
            };
            echo_queued_user_turn(app, &mut message);
            enqueue_offline_message(app, message);
            let toast = queued_follow_up_toast(app);
            app.push_status_toast(toast, StatusToastLevel::Info, Some(3_000));
            Ok(())
        }
        SubmitDisposition::Steer => {
            attempt_steer_with_queue_fallback(app, config, engine_handle, message, recovery);
            Ok(())
        }
    }
}

#[cfg(test)]
pub(crate) async fn submit_or_steer_message(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    message: QueuedMessage,
    recovery: DispatchRecovery,
) -> Result<()> {
    let action = ComposerSubmitAction::Submit(app.decide_submit_disposition());
    dispatch_composer_message(app, config, engine_handle, message, recovery, action).await
}

#[cfg(test)]
mod fleet_mission_tests {
    use super::*;
    use codewhale_engine::core::engine::handle::FleetTurn;

    fn app() -> App {
        crate::tui::test_support::test_app_with_options(crate::tui::test_support::test_tui_options(
            PathBuf::from("."),
        ))
    }

    #[test]
    fn only_a_new_fleet_task_or_turning_fleet_on_starts_a_mission() {
        let mut app = app();
        assert_eq!(
            build_queued_message(&mut app, "plain".into()).fleet_turn(),
            FleetTurn::from(false)
        );
        activate_fleet(&mut app, false);
        let first = app.fleet_board.pending_mission().unwrap();
        activate_fleet(&mut app, false);
        assert_eq!(app.fleet_board.pending_mission(), Some(first));
        let message = build_queued_message(&mut app, "go".into());
        assert_eq!(message.fleet_mission, Some(first));
        assert!(message.fleet_turn().enabled);

        app.fleet_board.start_mission(1, first, 0);
        assert_eq!(
            build_queued_message(&mut app, "follow up".into()).fleet_turn(),
            FleetTurn::from(true)
        );
        assert_eq!(
            apply_inline_fleet_trigger_with_external(&mut app, "hey /fleet keep going", false),
            InlineFleetTrigger::Activated
        );
        assert_eq!(app.fleet_board.pending_mission(), None);

        activate_fleet(&mut app, true);
        let second = build_queued_message(&mut app, "next task".into());
        activate_fleet(&mut app, true);
        let third = build_queued_message(&mut app, "task after".into());
        assert!(second.fleet_mission > Some(first) && third.fleet_mission > second.fleet_mission);
    }

    #[test]
    fn only_the_queued_task_carries_its_mission_while_another_one_runs() {
        let mut app = app();
        app.set_current_session_id(Some("live".into()));
        activate_fleet(&mut app, false);
        let running = app.fleet_board.pending_mission().unwrap();
        app.fleet_board.start_mission(1, running, 0);

        activate_fleet(&mut app, true);
        let task = build_queued_message(&mut app, "task B".into());
        let queued = task.fleet_mission;
        assert!(queued > Some(running));
        app.queue_message(task);
        let correction = build_queued_message(&mut app, "correct A".into());
        assert_eq!(correction.fleet_turn(), FleetTurn::from(true));

        let task = app.pop_queued_message().unwrap();
        assert_eq!(task.fleet_mission, queued);
    }

    #[test]
    fn dropping_a_queued_task_brings_back_the_running_mission() {
        let mut app = app();
        app.set_current_session_id(Some("live".into()));
        activate_fleet(&mut app, false);
        let running = app.fleet_board.pending_mission().unwrap();
        app.fleet_board.start_mission(1, running, 0);
        let plan = codewhale_engine::tools::subagent::FleetPlan::default();
        app.fleet_board.apply_plan_at(2, plan);

        let mut queued = Vec::new();
        for text in ["task B", "task C"] {
            activate_fleet(&mut app, true);
            let task = build_queued_message(&mut app, text.into());
            queued.push(task.fleet_mission);
            app.queue_message(task);
        }
        assert!(app.fleet_board.is_empty());

        let dropped = app.remove_queued_message(1).unwrap();
        release_dropped_mission(&mut app, dropped.fleet_mission);
        assert_eq!(app.fleet_board.pending_mission(), queued[0]);
        assert!(app.fleet_board.is_empty());

        let dropped = app.remove_queued_message(0).unwrap();
        release_dropped_mission(&mut app, dropped.fleet_mission);
        assert_eq!(app.fleet_board.pending_mission(), None);
        assert!(app.fleet_board.plan.is_some());
    }

    #[test]
    fn dropping_the_task_that_turned_fleet_on_still_starts_a_clean_mission() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let first = app.fleet_board.pending_mission();
        let task = build_queued_message(&mut app, "task".into());
        release_dropped_mission(&mut app, task.fleet_mission);
        assert_eq!(app.fleet_board.pending_mission(), first);
        assert_eq!(
            build_queued_message(&mut app, "another".into()).fleet_mission,
            first
        );
    }

    #[test]
    fn a_task_being_sent_still_holds_its_mission() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let task = build_queued_message(&mut app, "task B".into());
        let mission = task.fleet_mission;
        app.sending_mission = mission;
        app.dispatch_in_flight = true;
        assert_eq!(
            build_queued_message(&mut app, "also docs".into()).fleet_mission,
            None
        );
        app.dispatch_in_flight = false;
        assert_eq!(
            build_queued_message(&mut app, "task B".into()).fleet_mission,
            mission
        );

        app.dispatch_in_flight = true;
        activate_fleet(&mut app, true);
        let later = build_queued_message(&mut app, "task C".into());
        assert!(later.fleet_mission > mission);
        release_dropped_mission(&mut app, later.fleet_mission);
        assert_eq!(app.fleet_board.pending_mission(), mission);
    }

    #[test]
    fn a_task_passed_by_a_newer_one_starts_its_own_mission() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let mut earlier = build_queued_message(&mut app, "task B".into());
        app.queue_message(earlier.clone());
        activate_fleet(&mut app, true);
        let mut newer = build_queued_message(&mut app, "task C".into());
        let started = newer.fleet_mission.unwrap();
        app.fleet_board.start_mission(1, started, 0);

        renew_passed_mission(&mut app, &mut newer);
        assert_eq!(newer.fleet_mission, Some(started));
        renew_passed_mission(&mut app, &mut earlier);
        assert!(earlier.fleet_mission > Some(started));
        assert_eq!(app.fleet_board.pending_mission(), earlier.fleet_mission);
    }

    #[test]
    fn the_queue_command_releases_the_missions_it_drops() {
        for command in ["/queue drop 1", "/queue clear"] {
            let mut app = app();
            app.set_current_session_id(Some("live".into()));
            activate_fleet(&mut app, false);
            let running = app.fleet_board.pending_mission().unwrap();
            app.fleet_board.start_mission(1, running, 0);
            activate_fleet(&mut app, true);
            let task = build_queued_message(&mut app, "task B".into());
            app.queue_message(task);

            crate::commands::execute(command, &mut app);
            assert_eq!(app.queued_message_count(), 0, "{command}");
            assert_eq!(app.fleet_board.pending_mission(), None, "{command}");
            assert_eq!(app.fleet_board.mission(), running, "{command}");
        }
    }

    #[cfg(not(windows))]
    #[tokio::test]
    async fn a_task_keeps_its_mission_when_sending_it_fails() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("deny.sh");
        std::fs::write(&script, "printf '%s' '{\"reason\":\"no\"}'\nexit 2\n").unwrap();
        let mut app = app();
        app.hooks = codewhale_engine::hooks::HookExecutor::new(
            codewhale_config::hooks::HooksConfig {
                enabled: true,
                hooks: vec![codewhale_config::hooks::Hook::new(
                    codewhale_config::hooks::HookEvent::MessageSubmit,
                    &format!("sh {}", script.display()),
                )],
                ..Default::default()
            },
            dir.path().to_path_buf(),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        app.dispatch_completion_tx = Some(tx);
        let engine = codewhale_engine::core::engine::mock_engine_handle();
        let config = Config::default();
        activate_fleet(&mut app, true);
        let task = build_queued_message(&mut app, "task B".into());
        let mission = task.fleet_mission;
        assert!(mission.is_some());

        dispatch_user_message_with_recovery(
            &mut app,
            &config,
            &engine.handle,
            task,
            DispatchRecovery::Immediate,
        )
        .await
        .unwrap();
        let follow_up = build_queued_message(&mut app, "also docs".into());
        assert_eq!(follow_up.fleet_mission, None);
        activate_fleet(&mut app, true);
        let newer = build_queued_message(&mut app, "task C".into());
        let newer_mission = newer.fleet_mission;
        assert!(newer_mission > mission);
        app.queue_message(newer);

        let settle = tokio::time::timeout(std::time::Duration::from_secs(15), rx.recv())
            .await
            .expect("hook timed out")
            .expect("mailbox closed");
        settle(&mut app, &engine.handle, &config).unwrap();
        assert_eq!(app.held_restored_queue, 1);
        assert!(app.pop_queued_message().is_none());
        assert_eq!(app.queued_messages[0].display, "task B");
        assert_eq!(app.queued_messages[0].fleet_mission, mission);
        assert_eq!(app.queued_messages[1].fleet_mission, newer_mission);
        assert_eq!(app.fleet_board.pending_mission(), newer_mission);
        assert_eq!(
            build_queued_message(&mut app, "follow up".into()).fleet_mission,
            None
        );
    }

    #[test]
    fn unsent_text_keeps_its_mission_after_a_newer_task_is_dropped_or_starts() {
        for start_newer in [false, true] {
            let mut app = app();
            app.set_current_session_id(Some("live".into()));
            activate_fleet(&mut app, false);
            let running = app.fleet_board.pending_mission().unwrap();
            app.fleet_board.start_mission(1, running, 0);
            activate_fleet(&mut app, true);
            let task = build_queued_message(&mut app, "task B".into());
            let mission = task.fleet_mission;
            app.sending_mission = mission;
            app.dispatch_in_flight = true;
            activate_fleet(&mut app, true);
            let newer = build_queued_message(&mut app, "task C".into()).fleet_mission;
            app.dispatch_in_flight = false;
            app.restore_unsent_message(task);

            if start_newer {
                app.fleet_board.start_mission(2, newer.unwrap(), 0);
            } else {
                release_dropped_mission(&mut app, newer);
                assert_eq!(app.fleet_board.pending_mission(), mission);
            }
            assert_eq!(
                build_queued_message(&mut app, "a different message".into()).fleet_mission,
                None
            );
            let (mut retried, _) = take_next_queued_message(&mut app).unwrap();
            assert_eq!(retried.display, "task B");
            assert_eq!(retried.fleet_mission, mission);
            renew_passed_mission(&mut app, &mut retried);
            if start_newer {
                assert!(retried.fleet_mission > newer);
            } else {
                assert_eq!(retried.fleet_mission, mission);
            }
        }
    }

    #[tokio::test]
    async fn a_second_mission_waits_while_the_first_steer_is_preparing_or_unacknowledged() {
        let mut app = app();
        app.is_loading = true;
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        app.dispatch_completion_tx = Some(tx);
        let engine = codewhale_engine::core::engine::mock_engine_handle();
        let config = Config::default();
        let mut tasks = Vec::new();
        for text in ["task B", "task C"] {
            activate_fleet(&mut app, true);
            tasks.push(build_queued_message(&mut app, text.into()));
        }
        let newer = tasks.pop().unwrap();
        let started = newer.fleet_mission.unwrap();
        assert!(attempt_steer_with_queue_fallback(
            &mut app,
            &config,
            &engine.handle,
            newer,
            DispatchRecovery::Immediate,
        ));
        let older = tasks.pop().unwrap();
        assert!(!attempt_steer_with_queue_fallback(
            &mut app,
            &config,
            &engine.handle,
            older.clone(),
            DispatchRecovery::Immediate,
        ));
        assert_eq!(app.preparing_steers.len(), 1);
        assert_eq!(app.queued_messages.front(), Some(&older));
        let settle = tokio::time::timeout(std::time::Duration::from_secs(15), rx.recv())
            .await
            .expect("steer timed out")
            .expect("mailbox closed");
        settle(&mut app, &engine.handle, &config).unwrap();
        assert_eq!(app.inflight_steers.len(), 1);
        assert_eq!(app.sending_mission, Some(started));
        app.held_restored_queue = 1;
        send_next_queued_message_now(&mut app, &config, &engine.handle)
            .await
            .unwrap();
        assert_eq!(app.held_restored_queue, 1);
        assert_eq!(app.queued_messages.front(), Some(&older));
        assert!(app.preparing_steers.is_empty());
        app.fleet_board.start_mission(1, started, 0);
        let (mut deferred, _) = take_next_queued_message(&mut app).unwrap();
        renew_passed_mission(&mut app, &mut deferred);
        assert!(deferred.fleet_mission > Some(started));
    }

    #[tokio::test]
    async fn empty_enter_steers_each_queued_fleet_task_once_the_previous_mission_starts() {
        let mut app = app();
        let mut engine = codewhale_engine::core::engine::mock_engine_handle();
        let config = Config::default();
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        app.dispatch_completion_tx = Some(tx);
        activate_fleet(&mut app, true);
        let first = build_queued_message(&mut app, "first".into());
        app.sending_mission = first.fleet_mission;
        app.is_loading = true;
        for text in ["second", "third"] {
            activate_fleet(&mut app, true);
            let task = build_queued_message(&mut app, text.into());
            app.queue_message(task);
        }

        for (seq, text) in [(1, "second"), (2, "third")] {
            let running = app.sending_mission.unwrap();
            let waiting = app.queued_messages[0].fleet_mission.unwrap();
            assert!(waiting > running);
            send_next_queued_message_now(&mut app, &config, &engine.handle)
                .await
                .unwrap();
            assert!(app.preparing_steers.is_empty());
            assert_eq!(app.queued_messages[0].fleet_mission, Some(waiting));
            assert!(engine.rx_steer.try_recv().is_err());

            app.fleet_board.start_mission(seq, running, 0);
            send_next_queued_message_now(&mut app, &config, &engine.handle)
                .await
                .unwrap();
            assert_eq!(app.preparing_steers.len(), 1);
            let settle = tokio::time::timeout(std::time::Duration::from_secs(15), rx.recv())
                .await
                .expect("steer timed out")
                .expect("mailbox closed");
            settle(&mut app, &engine.handle, &config).unwrap();
            assert_eq!(engine.rx_steer.try_recv().unwrap().to_string(), text);
            assert_eq!(app.sending_mission, Some(waiting));
        }
        assert!(app.queued_messages.is_empty());
        assert!(engine.rx_steer.try_recv().is_err());
    }

    #[test]
    fn failed_mission_stays_held_when_sending_an_unrelated_message() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let task = build_queued_message(&mut app, "first".into());
        let mission = task.fleet_mission;
        app.input = "unrelated".into();
        restore_failed_immediate_submit(&mut app, task, &anyhow::anyhow!("offline"));
        assert_eq!(app.input, "unrelated");
        assert_eq!(app.held_restored_queue, 1);
        assert_eq!(
            build_queued_message(&mut app, "unrelated".into()).fleet_mission,
            None
        );
        assert_eq!(app.queued_messages[0].fleet_mission, mission);
        assert_eq!(app.queued_messages[0].display, "first");
        let dropped = app.remove_queued_message(0).unwrap();
        release_dropped_mission(&mut app, dropped.fleet_mission);
        activate_fleet(&mut app, true);
        app.fleet_board.withdraw_mission();
        assert!(app.queued_messages.is_empty());
        assert_eq!(
            build_queued_message(&mut app, "other".into()).fleet_mission,
            None
        );
    }

    #[test]
    fn a_running_mission_keeps_a_newer_task_queued_without_lending_its_id() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let first = build_queued_message(&mut app, "first".into());
        app.sending_mission = first.fleet_mission;
        app.is_loading = true;
        activate_fleet(&mut app, true);
        let second = build_queued_message(&mut app, "second".into());
        let waiting = second.fleet_mission;
        app.queue_message(second);
        app.fleet_board
            .start_mission(1, first.fleet_mission.unwrap(), 0);
        assert_eq!(app.fleet_board.pending_mission(), waiting);
        assert_eq!(app.sending_mission, first.fleet_mission);
        assert_eq!(app.queued_messages[0].fleet_mission, waiting);
        assert_eq!(
            build_queued_message(&mut app, "more".into()).fleet_mission,
            None
        );
        settle_unaccepted_steers_at_turn_end(&mut app);
        assert_eq!(app.sending_mission, None);
        assert_eq!(app.fleet_board.pending_mission(), waiting);
    }

    #[test]
    fn a_new_task_advances_past_a_future_dated_restored_queue() {
        let mut app = app();
        let mut waiting = QueuedMessage::new("later".into(), None);
        waiting.fleet_coordination = true;
        waiting.fleet_mission = Some(u64::MAX - 50);
        app.queue_message(waiting);
        activate_fleet(&mut app, true);
        let fresh = build_queued_message(&mut app, "fresh".into());
        assert!(fresh.fleet_mission > app.queued_messages[0].fleet_mission);
    }

    #[test]
    fn a_failed_mission_keeps_an_active_queue_edit_even_at_capacity() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let failed = build_queued_message(&mut app, "retry".into());
        let failed_id = failed.fleet_mission;
        activate_fleet(&mut app, true);
        let edited = build_queued_message(&mut app, "original".into());
        assert_ne!(failed_id, edited.fleet_mission);
        app.queue_message(edited.clone());
        assert!(app.pop_last_queued_into_draft());
        app.input = "editing".into();
        for index in 0..crate::tui::app::MAX_QUEUED_MESSAGES {
            app.queue_message(QueuedMessage::new(index.to_string(), None));
        }
        assert!(app.follow_up_queue_full());
        app.restore_unsent_message(failed);
        assert_eq!(app.input, "editing");
        assert_eq!(app.queued_draft.as_ref(), Some(&edited));
        assert_eq!(app.held_restored_queue, 1);
        assert_eq!(app.queued_messages[0].fleet_mission, failed_id);
        let (messages, draft) = offline_queue_projection(&app);
        assert_eq!(messages[0].fleet_mission, failed_id);
        let draft = draft.unwrap();
        assert_eq!(draft.display, "editing");
        assert_eq!(draft.fleet_mission, edited.fleet_mission);
        assert!(app.pop_queued_message().is_none());
    }

    #[test]
    fn missing_and_rejected_keys_report_the_held_mission_in_the_queue() {
        for rejected in [false, true] {
            let mut app = app();
            activate_fleet(&mut app, true);
            let message = build_queued_message(&mut app, "keep this".into());
            let mission = message.fleet_mission;
            if rejected {
                app.is_loading = true;
                app.add_message(HistoryCell::User {
                    content: message.display.clone(),
                });
                app.unanswered_submission = Some(crate::tui::app::UnansweredSubmission {
                    message,
                    history_cell: app.history.len() - 1,
                });
                let mut error = codewhale_error_taxonomy::ErrorEnvelope::fatal_auth("rejected");
                error.code = codewhale_error_taxonomy::CREDENTIAL_REJECTED_UNSENT_CODE.to_string();
                apply_engine_error_to_app(&mut app, error);
            } else {
                keep_unsent_message_for_connect(&mut app, message, "no key");
            }
            assert_eq!(app.held_restored_queue, 1);
            assert_eq!(app.queued_messages[0].fleet_mission, mission);
            assert!(app.history.iter().any(|cell| matches!(
                cell,
                HistoryCell::Notice(notice) if notice.body == app.tr(MessageId::ToastCouldNotSendIntoTurn)
            )));
        }
    }

    #[test]
    fn switching_away_and_back_renews_a_queued_task_older_than_the_running_board() {
        let mut app = app();
        app.set_current_session_id(Some("original".into()));
        activate_fleet(&mut app, true);
        let older = build_queued_message(&mut app, "first".into());
        let saved = queued_ui_to_session(&older).unwrap();
        activate_fleet(&mut app, true);
        let newer = app.fleet_board.pending_mission().unwrap();
        app.fleet_board.start_mission(1, newer, 0);
        app.set_current_session_id(Some("other".into()));
        app.set_current_session_id(Some("original".into()));
        let mut restored = queued_session_to_ui(saved);
        renew_passed_mission(&mut app, &mut restored);
        assert!(restored.fleet_mission > Some(newer));
        assert_eq!(app.fleet_board.pending_mission(), restored.fleet_mission);
    }

    #[test]
    fn a_task_edited_with_fleet_off_gives_up_its_mission() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let mut task = build_queued_message(&mut app, "task B".into());
        let mission = Some(5);
        task.fleet_mission = mission;
        app.queued_draft = Some(task);
        app.fleet_board.withdraw_mission();
        app.fleet_coordination_mode = false;
        let (edited, _) = message_from_submitted_input(&mut app, "task B, edited".into());
        assert_eq!(edited.fleet_mission, None);
        app.queue_message(edited);

        activate_fleet(&mut app, false);
        let first = build_queued_message(&mut app, "task C".into());
        assert!(first.fleet_mission.is_some() && first.fleet_mission != mission);
    }

    #[test]
    fn turning_fleet_back_on_waits_for_the_task_already_queued() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let task = build_queued_message(&mut app, "task B".into());
        let mission = task.fleet_mission;
        app.queue_message(task);
        app.fleet_board.withdraw_mission();
        app.fleet_coordination_mode = false;

        activate_fleet(&mut app, false);
        assert_eq!(app.fleet_board.pending_mission(), mission);
        assert_eq!(
            build_queued_message(&mut app, "follow up".into()).fleet_mission,
            None
        );
    }

    #[test]
    fn a_queued_fleet_task_keeps_its_mission_when_the_conversation_is_reopened() {
        let mut app = app();
        activate_fleet(&mut app, true);
        let message = build_queued_message(&mut app, "go".into());
        let saved = serde_json::to_string(&queued_ui_to_session(&message).unwrap()).unwrap();
        app.set_current_session_id(Some("another conversation".into()));
        assert_eq!(app.fleet_board.pending_mission(), None);
        let restored = queued_session_to_ui(serde_json::from_str(&saved).unwrap());
        assert!(restored.fleet_mission.is_some());
        assert_eq!(restored.fleet_turn(), message.fleet_turn());

        let follow_up = QueuedMessage {
            fleet_mission: None,
            ..message
        };
        let saved = serde_json::to_string(&queued_ui_to_session(&follow_up).unwrap()).unwrap();
        assert!(!saved.contains("fleet_mission"));
        let restored = queued_session_to_ui(serde_json::from_str(&saved).unwrap());
        assert_eq!(restored.fleet_turn(), FleetTurn::from(true));
    }
}
