//! Session durability: snapshot/restore, recovery after a crash or stall,
//! and workspace/worktree switching.
//!
//! Moved verbatim out of `ui.rs`.

use super::*;
use codewhale_engine::core::ops::SessionSnapshot;
use codewhale_engine::session_manager::{ComposerDraft, SessionWriteOwner};

pub(crate) struct OfflineQueueTransition {
    lease: Arc<codewhale_engine::session_manager::OfflineQueueLease>,
    restored: Option<OfflineQueueState>,
}

/// A session load/resume failure must survive past the next footer update.
///
/// The status line is replaced almost immediately, which left a failed
/// resume looking like a silent new session — the screen even offered to
/// resume the id it had just created (#6138). Keep both: the transcript
/// error cell is the durable record, the status line the immediate one.
pub(crate) fn surface_session_load_failure(app: &mut App, message: String) {
    app.add_message(crate::tui::history::HistoryCell::Error {
        message: message.clone(),
        severity: codewhale_error_taxonomy::ErrorSeverity::Error,
        code: None,
    });
    app.show_command_result(message, StatusToastLevel::Error);
}

pub(crate) fn install_loaded_session_metadata(
    app: &mut App,
    metadata: codewhale_engine::session_manager::SessionMetadata,
) {
    let hidden = codewhale_engine::session_visibility::is_hidden_from_default_lists(&metadata);
    app.current_session_metadata = Some(metadata);
    if !hidden || app.session_write_receipt.is_none() {
        return;
    }
    let Some(id) = app.current_session_id.as_deref() else {
        return;
    };
    let Ok(manager) = SessionManager::default_location() else {
        return;
    };
    match codewhale_engine::promote_interactive_session(&manager, id) {
        Ok(Some(publication)) => {
            app.session_write_receipt = Some(publication.write_receipt());
            app.current_session_metadata = Some(publication.metadata);
        }
        Ok(None) => {}
        Err(error) => {
            tracing::warn!(%error, session_id = %id, "resumed session could not be marked visible");
        }
    }
}

/// Complete all fallible queue work before a session switch mutates the App.
/// A second editor must fail without touching either composer or queue file.
pub(crate) fn prepare_offline_queue_transition(
    app: &App,
    session_id: &str,
) -> Result<Option<OfflineQueueTransition>, String> {
    if app
        .offline_queue_lease
        .as_ref()
        .is_some_and(|lease| lease.session_id() == session_id)
    {
        return Ok(None);
    }
    let manager = SessionManager::default_location().map_err(|error| error.to_string())?;
    let lease = manager
        .acquire_offline_queue_lease(session_id)
        .map_err(|error| error.to_string())?;
    let restored = manager
        .load_offline_queue_state(session_id)
        .map_err(|error| {
            format!("Could not restore queued input for session {session_id}: {error}")
        })?;
    Ok(Some(OfflineQueueTransition { lease, restored }))
}

pub(crate) fn install_offline_queue_transition(
    app: &mut App,
    transition: Option<OfflineQueueTransition>,
) -> bool {
    install_queue_transition(app, transition, false)
}

pub(crate) fn install_queue_transition_parking_draft(
    app: &mut App,
    transition: Option<OfflineQueueTransition>,
) -> Option<(String, Option<codewhale_skills::SkillProvenance>)> {
    if !install_queue_transition(app, transition, true) {
        return None;
    }
    Some((app.active_skill.take()?, app.active_skill_provenance.take()))
}

fn install_queue_transition(
    app: &mut App,
    transition: Option<OfflineQueueTransition>,
    park_draft: bool,
) -> bool {
    let Some(transition) = transition else {
        return false;
    };
    restore_preparing_steers(app);
    let composer = park_draft.then(|| composer_draft_to_park(app)).flatten();
    let parked = composer.is_some();
    // The request retains the old Arc until the actor finishes its write.
    // Acquiring the next lease does not release the previous editor early.
    persist_offline_queue_with(app, composer);
    let left = app
        .offline_queue_lease
        .as_ref()
        .map(|lease| lease.session_id().to_string());
    crate::tui::open_sessions::note_switch(left.as_deref(), transition.lease.session_id());
    if park_draft {
        app.active_skill = None;
        app.active_skill_provenance = None;
    }
    if app.queued_draft.take().is_some() || parked {
        app.clear_input();
    }
    app.queued_draft_was_held = false;
    app.queued_messages.clear();
    app.held_restored_queue = 0;
    app.set_current_session_id(Some(transition.lease.session_id().to_string()));
    app.offline_queue_lease = Some(transition.lease);
    let had_composer = transition
        .restored
        .as_ref()
        .is_some_and(|state| state.composer.is_some());
    let restored = transition
        .restored
        .is_some_and(|state| restore_matching_offline_queue_state(app, state));
    if had_composer {
        persist_offline_queue_state(app);
    }
    restored
}

fn composer_draft_to_park(app: &mut App) -> Option<ComposerDraft> {
    let owner = app.offline_queue_lease.as_ref()?.session_id().to_string();
    if app.current_session_id.as_deref() != Some(owner.as_str())
        || (app.api_messages.is_empty() && !crate::tui::open_sessions::is_saved(&owner))
    {
        return None;
    }
    app.leave_history_recall();
    app.auto_expand_oversized_paste();
    if app.input.trim().is_empty() {
        return None;
    }
    let mut message = QueuedMessage::new(app.input.clone(), app.active_skill.clone());
    message.skill_provenance = app.active_skill_provenance.clone();
    Some(ComposerDraft {
        message: queued_ui_to_session(&message).ok()?,
        cursor: app.cursor_position,
        selection_anchor: app.selection_anchor,
    })
}

fn restore_composer_draft(app: &mut App, composer: ComposerDraft) {
    let message = composer.message;
    if app.queued_draft.is_some() {
        if app.input != message.display {
            return;
        }
    } else if !app.input.trim().is_empty() {
        app.remember_draft_for_recovery(message.display);
        return;
    } else {
        app.input = message.display;
        app.active_skill = message.skill_instruction;
        app.active_skill_provenance = message.skill_provenance;
        app.resync_command_line_claim();
    }
    let length = app.input.chars().count();
    let cursor = composer.cursor.min(length);
    app.cursor_position = cursor;
    app.selection_anchor = composer
        .selection_anchor
        .filter(|anchor| *anchor <= length && *anchor != cursor);
}

pub(crate) fn persist_offline_queue_on_exit(app: &mut App) {
    let composer = composer_draft_to_park(app);
    persist_offline_queue_with(app, composer);
    crate::tui::open_sessions::note_exit(app);
}

pub(crate) fn offline_queue_is_empty(app: &App) -> bool {
    app.preparing_steers.is_empty() && app.queued_messages.is_empty() && app.queued_draft.is_none()
}

/// The editable composer is the durable draft. Keep `queued_draft` itself as
/// the original message so Escape can still cancel the edit in this window.
pub(crate) fn offline_queue_projection(
    app: &App,
) -> (VecDeque<QueuedMessage>, Option<QueuedMessage>) {
    let draft = app.queued_draft.as_ref().map(|original| {
        let mut edited = original.clone();
        edited.display.clone_from(&app.input);
        edited
    });
    let (messages, _, unsent_draft) = recovered_steer_queue(app);
    (messages, draft.or(unsent_draft))
}

#[derive(Clone)]
pub(crate) struct SavedWorkProjection {
    pub(super) owner: Option<String>,
    pub(super) state: Option<codewhale_engine::session_manager::SessionWorkState>,
}

pub(crate) fn saved_work_projection(app: &App, session: &SavedSession) -> SavedWorkProjection {
    SavedWorkProjection {
        owner: app.current_session_id.clone(),
        state: session.work_state.clone(),
    }
}

pub(crate) async fn publish_saved_work_projection(
    app: &mut App,
    projection: &SavedWorkProjection,
) -> Result<WorkProjectionPublish, String> {
    let Some(work) = app.runtime_services.work.clone() else {
        app.retire_work_projection_pending();
        return Ok(WorkProjectionPublish::Unchanged);
    };
    let published = work
        .publish_pending_matching(
            projection.owner.as_deref(),
            projection
                .state
                .as_ref()
                .and_then(|state| state.graph.as_ref()),
        )
        .await?;
    if published {
        app.retire_work_projection_pending();
        return Ok(WorkProjectionPublish::Published);
    }
    if work.has_pending_publish() {
        return Ok(WorkProjectionPublish::PendingNewerUpdate);
    }
    app.retire_work_projection_pending();
    Ok(WorkProjectionPublish::Unchanged)
}

#[cfg(test)]
pub(crate) async fn publish_pending_work_projection(app: &mut App) -> Result<bool, String> {
    let Some(work) = app.runtime_services.work.clone() else {
        return Ok(false);
    };
    work.publish_pending().await
}

pub(crate) fn prepare_session_publication(
    app: &mut App,
    request: &mut PersistRequest,
) -> Result<(), String> {
    if app.dispatch_in_flight {
        return Err("session publication is waiting for native dispatch admission".to_string());
    }
    let session = match request {
        PersistRequest::SaveCheckpoint { session }
        | PersistRequest::AcknowledgedCheckpoint { session, .. }
        | PersistRequest::SessionSnapshot(session)
        | PersistRequest::CompletedCommit { session } => session,
        _ => return Ok(()),
    };
    let owner = app
        .session_write_owner
        .clone()
        .ok_or_else(|| "session publication lacks an admitted native owner".to_string())?;
    let receipt = session
        .capture_publication(owner)
        .map_err(|error| error.to_string())?;
    if app
        .current_session_id
        .as_deref()
        .is_none_or(|id| id == session.metadata.id)
    {
        app.session_write_receipt = Some(receipt);
    }
    Ok(())
}

pub(crate) fn try_persist_session(app: &mut App, mut request: PersistRequest) -> bool {
    if let Err(error) = prepare_session_publication(app, &mut request) {
        tracing::warn!(%error, "session publication could not capture its native source");
        let session_id = match &request {
            PersistRequest::SaveCheckpoint { session }
            | PersistRequest::AcknowledgedCheckpoint { session, .. }
            | PersistRequest::SessionSnapshot(session)
            | PersistRequest::CompletedCommit { session } => Some(session.metadata.id.as_str()),
            _ => None,
        };
        super::event_loop::surface_session_save_failure(app, session_id, &error);
        return false;
    }
    persistence_actor::try_persist(request)
}

pub(crate) fn prepare_fresh_session_write(
    id: &str,
) -> Result<codewhale_engine::session_manager::SessionWriteReceipt, String> {
    SessionManager::default_location()
        .and_then(|manager| manager.expect_absent_session(id))
        .map_err(|error| error.to_string())
}

pub(crate) fn expect_fresh_session(app: &mut App, id: &str) -> Result<(), String> {
    app.session_write_receipt = Some(prepare_fresh_session_write(id)?);
    app.session_write_owner = Some(codewhale_engine::session_manager::SessionWriteOwner::control());
    Ok(())
}

#[derive(Default)]
pub(super) struct WorkCheckpointRetry {
    session: Option<String>,
    owner: Option<codewhale_engine::session_manager::SessionWriteOwner>,
    revision: u64,
    failures: usize,
    retry_at: Option<Instant>,
}

impl WorkCheckpointRetry {
    #[cfg(test)]
    pub(super) fn attempts(&self) -> usize {
        self.failures
    }

    pub(super) async fn refresh(&mut self, app: &mut App, now: Instant) {
        const DELAYS: [u64; 3] = [5, 15, 60];
        let Some(revision) = app
            .runtime_services
            .work
            .as_ref()
            .and_then(|work| work.pending_revision())
        else {
            if self.failures > 0 {
                app.retire_work_projection_pending();
                *self = Self::default();
            }
            return;
        };
        if app.dispatch_in_flight {
            return;
        }
        if self.failures > 0
            && self.session == app.current_session_id
            && self.owner == app.session_write_owner
            && self.revision == revision
        {
            if self.retry_at.is_none_or(|deadline| now < deadline) {
                return;
            }
        } else {
            self.failures = 0;
            self.session.clone_from(&app.current_session_id);
            self.owner.clone_from(&app.session_write_owner);
            self.revision = revision;
        }
        let error = match persist_pending_work_checkpoint(app).await {
            Err(error) => error,
            Ok(WorkProjectionPublish::PendingNewerUpdate) => {
                if app
                    .runtime_services
                    .work
                    .as_ref()
                    .and_then(|work| work.pending_revision())
                    != Some(revision)
                {
                    return;
                }
                "Work state was unavailable for the checkpoint".to_string()
            }
            Ok(_) => {
                *self = Self::default();
                return;
            }
        };
        self.retry_at = DELAYS
            .get(self.failures)
            .map(|seconds| now + Duration::from_secs(*seconds));
        self.failures += 1;
        if self.retry_at.is_none() {
            tracing::warn!(%error, attempts = self.failures, "background Work checkpoint retries paused until work or session changes");
            app.surface_work_checkpoint_failure(&error);
        } else {
            tracing::debug!(%error, attempts = self.failures, "background Work checkpoint retry scheduled");
        }
    }
}

pub(crate) async fn persist_pending_work_checkpoint(
    app: &mut App,
) -> Result<WorkProjectionPublish, String> {
    if app.dispatch_in_flight {
        return Ok(WorkProjectionPublish::Unchanged);
    }
    let Some(work) = app.runtime_services.work.clone() else {
        app.retire_work_projection_pending();
        return Ok(WorkProjectionPublish::Unchanged);
    };
    if !work.has_pending_publish() {
        app.retire_work_projection_pending();
        return Ok(WorkProjectionPublish::Unchanged);
    }
    let manager = SessionManager::default_location()
        .map_err(|err| format!("could not open sessions directory: {err}"))?;
    let session = build_session_snapshot(app, &manager)?;
    let projection = saved_work_projection(app, &session);
    if app.current_session_id.is_none() {
        app.set_current_session_id(Some(session.metadata.id.clone()));
    }
    let mut request = PersistRequest::SaveCheckpoint { session };
    prepare_session_publication(app, &mut request)?;
    persistence_actor::persist_checked(request)?;
    publish_saved_work_projection(app, &projection).await
}

pub(crate) fn persist_with_pending_work_boundary(
    app: &mut App,
    mut request: PersistRequest,
    projection: &SavedWorkProjection,
) -> Result<WorkProjectionPublish, String> {
    prepare_session_publication(app, &mut request)?;
    let has_pending = app
        .runtime_services
        .work
        .as_ref()
        .is_some_and(|work| work.has_pending_publish());
    if !has_pending {
        persistence_actor::persist_checked(request)?;
        app.retire_work_projection_pending();
        return Ok(WorkProjectionPublish::Unchanged);
    }
    if !persistence_actor::try_persist(request) {
        return Err("persistence actor is unavailable".to_string());
    }
    match app.publish_saved_work_state(projection.owner.as_deref(), projection.state.as_ref()) {
        Ok(outcome) => Ok(outcome),
        Err(err) => {
            tracing::warn!(%err, "session saved; Work views remain pending");
            Ok(WorkProjectionPublish::PendingNewerUpdate)
        }
    }
}

pub(crate) fn restore_matching_offline_queue_state(
    app: &mut App,
    state: OfflineQueueState,
) -> bool {
    if state.session_id.as_deref() != app.current_session_id.as_deref()
        || state.session_id.is_none()
    {
        return false;
    }
    app.queued_messages = state
        .messages
        .into_iter()
        .map(queued_session_to_ui)
        .collect();
    app.held_restored_queue = app.queued_messages.len();
    if let Some(draft) = state.draft.map(queued_session_to_ui) {
        app.input.clone_from(&draft.display);
        app.cursor_position = app.input.chars().count();
        app.active_skill.clone_from(&draft.skill_instruction);
        app.active_skill_provenance
            .clone_from(&draft.skill_provenance);
        app.queued_draft = Some(draft);
        app.queued_draft_was_held = true;
    } else {
        app.queued_draft = None;
        app.queued_draft_was_held = false;
    }
    if let Some(composer) = state.composer {
        restore_composer_draft(app, composer);
    }
    app.needs_redraw = true;
    true
}

/// Running rows that never veto recovery: a prior-session row has no live
/// actor in this process, and a current child silent beyond its heartbeat
/// bound (at least `TOOL_HANG_WATCHDOG_TIMEOUT`) may have lost its terminal event (#6184).
/// Elapsed time alone does not establish that a current child is stalled.
pub(crate) fn suspect_running_agents(app: &App, now: Instant) -> Vec<String> {
    app.subagent_cache
        .iter()
        .filter(|agent| matches!(agent.status, SubAgentStatus::Running))
        .filter(|agent| {
            agent.from_prior_session
                || app
                    .agent_progress_meta
                    .get(&agent.agent_id)
                    .and_then(|meta| meta.last_progress_at)
                    .or(agent.started_at)
                    .is_some_and(|at| {
                        now.saturating_duration_since(at)
                            > TOOL_HANG_WATCHDOG_TIMEOUT.max(Duration::from_millis(
                                agent.heartbeat_timeout_ms.unwrap_or(0),
                            ))
                    })
        })
        .map(|agent| agent.agent_id.clone())
        .collect()
}

/// Running sub-agents that still legitimately hold the turn open.
pub(crate) fn live_running_agent_count(app: &App, now: Instant) -> usize {
    let suspects = suspect_running_agents(app, now);
    let mut ids: std::collections::HashSet<&str> = app
        .agent_progress
        .keys()
        .filter(|id| {
            app.agent_progress_meta
                .get(id.as_str())
                .and_then(|meta| meta.last_progress_at)
                .is_some_and(|at| now.saturating_duration_since(at) <= TOOL_HANG_WATCHDOG_TIMEOUT)
        })
        .map(String::as_str)
        .collect();
    for agent in app
        .subagent_cache
        .iter()
        .filter(|agent| matches!(agent.status, SubAgentStatus::Running))
    {
        ids.insert(agent.agent_id.as_str());
    }
    ids.retain(|id| !suspects.iter().any(|suspect| suspect == id));
    ids.len()
}

/// Queued follow-ups the stalled turn is holding back, as a sentence suffix.
fn held_queue_note(app: &App) -> String {
    match app.queued_messages.len() {
        0 => String::new(),
        1 => " 1 queued message is held until the turn ends.".to_string(),
        n => format!(" {n} queued messages are held until the turn ends."),
    }
}

/// Log, record under `crashes/`, and name a stall the UI watchdog saw.
fn record_ui_stall(app: &App, phase: &str, since_progress: Duration, bound: Duration) {
    let suspects = suspect_running_agents(app, Instant::now());
    let detail = (!suspects.is_empty()).then(|| {
        format!(
            "sub-agent(s) from a prior session or with no progress for 10m, treated as suspect: {}",
            suspects.join(", ")
        )
    });
    codewhale_runtime::stall_report::report_stall(&codewhale_runtime::stall_report::StallReport {
        source: "ui",
        phase: phase.to_string(),
        detail,
        turn_id: app.runtime_turn_id.clone(),
        provider_request: app
            .active_turn
            .as_ref()
            .and_then(|turn| turn.route.as_ref())
            .map(|route| format!("{} / {}", route.provider_identity, route.model)),
        since_progress,
        bound: Some(bound),
    });
}

/// The UI watchdog, supervised by the engine heartbeat (#6184). Suspect
/// sub-agents no longer veto recovery, and an engine-reported stall is shown
/// with the phase it stalled in.
///
/// Recovering a turn that had started is all-or-nothing (#6800): the engine's
/// turn is cancelled with the UI's, through the cancellation the cancel key
/// issues. Clearing only the UI left the engine owning the turn, so the next
/// message was refused and no outcome was ever recorded. The engine's
/// terminal event for that turn then arrives as it does after a local cancel.
///
/// Known limitation: a turn wedged somewhere that does not observe
/// cancellation still holds the engine; this only removes the disagreement.
pub(crate) fn reconcile_turn_liveness_supervised(
    app: &mut App,
    now: Instant,
    heartbeat: &codewhale_engine::core::engine::turn_heartbeat::HeartbeatSnapshot,
    engine: &EngineHandle,
) -> bool {
    if app.external_agent.is_some() {
        return false;
    }
    let answered = app
        .runtime_turn_id
        .as_deref()
        .is_some_and(|turn_id| engine.turn_heartbeat().model_answered(turn_id));
    crate::tui::model_wait::note(app, heartbeat.phase, answered, now);
    if crate::tui::model_wait::repaint_due(app, now) {
        app.needs_redraw = true;
    }
    let turn_in_progress = matches!(app.runtime_turn_status.as_deref(), Some("in_progress"));
    if (app.is_loading || matches!(app.runtime_turn_status.as_deref(), Some("in_progress")))
        && let Some(stall) = heartbeat.stall.as_ref()
    {
        // Coalesced by text while visible, so one toast per stall episode.
        let text = format!("{}{}", stall.status_line(), held_queue_note(app));
        app.push_status_toast(text, StatusToastLevel::Error, None);
    }
    let has_live_agents = live_running_agent_count(app, now) > 0;
    let recovered = reconcile_turn_liveness_with(app, now, has_live_agents, Some(heartbeat));
    if recovered && turn_in_progress && app.runtime_turn_status.is_none() {
        engine.cancel_with_reason(codewhale_engine::core::engine::CancelReason::Stalled);
        app.suppress_stream_events_until_turn_complete = true;
    }
    recovered
}

/// Unsupervised form (no engine heartbeat), kept for focused tests.
#[cfg(test)]
pub(crate) fn reconcile_turn_liveness(
    app: &mut App,
    now: Instant,
    has_running_agents: bool,
) -> bool {
    reconcile_turn_liveness_with(app, now, has_running_agents, None)
}

pub(crate) fn reconcile_turn_liveness_with(
    app: &mut App,
    now: Instant,
    has_running_agents: bool,
    heartbeat: Option<&codewhale_engine::core::engine::turn_heartbeat::HeartbeatSnapshot>,
) -> bool {
    if app.external_agent.is_some() {
        return false;
    }
    let engine_owns_wait = heartbeat.is_some_and(|snapshot| snapshot.engine_owns_live_wait());
    // #6872: human decisions can wait indefinitely. Their configured timeout,
    // answer or withdrawal owns the wait, including buried or hidden cards.
    let awaiting_human_decision = app.pending_user_input_prompt.is_some()
        || app.view_stack.contains_kind(ModalKind::Approval)
        || app.view_stack.contains_kind(ModalKind::Elevation)
        || app
            .pending_child_requests
            .keys()
            .any(|id| !crate::tui::pending_requests::is_foreign_child_request(app, id));
    if app.is_loading
        && app.runtime_turn_status.is_none()
        && !has_running_agents
        && !app.is_compacting
        && !app.is_purging
        && app.dispatch_started_at.is_some_and(|started| {
            now.saturating_duration_since(started) > DISPATCH_WATCHDOG_TIMEOUT
        })
    {
        if let Some(started) = app.dispatch_started_at {
            record_ui_stall(
                app,
                "while dispatching the message to the engine",
                now.saturating_duration_since(started),
                DISPATCH_WATCHDOG_TIMEOUT,
            );
        }
        // #2739: the user's prompt was already appended to api_messages
        // before dispatch, but the turn never reached `in_progress`. Persist
        // it before clearing turn state so `--continue` keeps the prompt
        // instead of loading the previous save.
        persist_recovery_snapshot(app);
        settle_pending_human_requests(app);
        app.is_loading = false;
        app.dispatch_started_at = None;
        app.turn_started_at = None;
        app.turn_last_activity_at = None;
        app.pending_turn_route = None;
        app.pending_auto_route_receipt = None;
        app.active_turn = None;
        app.suppress_stream_events_until_turn_complete = false;
        app.push_status_toast(
            "Turn dispatch timed out; the engine may have stopped. Please try again.",
            StatusToastLevel::Error,
            None,
        );
        return true;
    }

    if app.is_loading
        && matches!(
            app.runtime_turn_status.as_deref(),
            Some("completed" | "interrupted" | "failed")
        )
        && !has_running_agents
        && !app.is_compacting
        && !app.is_purging
    {
        settle_pending_human_requests(app);
        app.is_loading = false;
        app.dispatch_started_at = None;
        app.turn_started_at = None;
        app.turn_last_activity_at = None;
        app.pending_turn_route = None;
        app.pending_auto_route_receipt = None;
        app.active_turn = None;
        app.suppress_stream_events_until_turn_complete = false;
        app.push_status_toast(
            "Recovered from an inconsistent busy state.",
            StatusToastLevel::Warning,
            None,
        );
        return true;
    }

    // Branch 3: turn started but never completed — engine may have
    // panicked, sub-agent may be stuck, or the completion event was lost.
    if app.is_loading
        && matches!(app.runtime_turn_status.as_deref(), Some("in_progress"))
        && !has_running_agents
        && !engine_owns_wait
        && !awaiting_human_decision
        && !app.is_compacting
        && !active_turn_has_running_tool(app)
        && let Some(last_activity) = app.turn_last_activity_at.or(app.turn_started_at)
        && now.saturating_duration_since(last_activity) > turn_stall_watchdog_timeout(app)
    {
        record_ui_stall(
            app,
            "waiting for the turn's completion signal",
            now.saturating_duration_since(last_activity),
            turn_stall_watchdog_timeout(app),
        );
        recover_stalled_runtime_turn(
            app,
            "Turn stalled — no completion signal received. Please try again.",
            StatusToastLevel::Error,
        );
        return true;
    }

    if app.is_loading
        && matches!(app.runtime_turn_status.as_deref(), Some("in_progress"))
        && !has_running_agents
        && !awaiting_human_decision
        && !app.is_compacting
        && !app.is_purging
        && active_turn_has_running_tool(app)
        && let Some(last_activity) = app.turn_last_activity_at.or(app.turn_started_at)
        && now.saturating_duration_since(last_activity) > TOOL_HANG_WATCHDOG_TIMEOUT
    {
        record_ui_stall(
            app,
            "while a tool ran with no progress",
            now.saturating_duration_since(last_activity),
            TOOL_HANG_WATCHDOG_TIMEOUT,
        );
        recover_stalled_runtime_turn(
            app,
            "Tool stalled with no progress for 10m — recovered; the command may still be running in the background. Run /jobs to see it and /jobs cancel <id> to stop it.",
            StatusToastLevel::Error,
        );
        return true;
    }

    false
}

/// #2739: persist the current in-memory session state before a recovery or
/// cancellation path clears turn bookkeeping. Without this snapshot, the
/// just-finalised partial turn lives only in `app.api_messages` and is never
/// written to disk, so `--continue` loads the *previous* save — effectively
/// losing the entire in-progress turn.
pub(crate) fn persist_recovery_snapshot(app: &mut App) {
    if app.dispatch_in_flight {
        return;
    }
    let built = SessionManager::default_location()
        .map_err(|err| err.to_string())
        .and_then(|manager| build_session_snapshot(app, &manager));
    let mut session = match built {
        Ok(session) => session,
        Err(err) => {
            tracing::error!(%err, "recovery snapshot could not be built; in-progress turn not persisted");
            surface_session_save_failure(app, &err);
            return;
        }
    };
    if let Some(turn) = app.active_turn.as_ref()
        && app.runtime_turn_id.as_deref() == Some(turn.turn_id.as_str())
        && !app.suppress_stream_events_until_turn_complete
        && app
            .api_messages
            .last()
            .is_some_and(|message| message.role == codewhale_models::Role::User)
        && let Some(HistoryCell::Assistant {
            content,
            streaming: true,
        }) = app
            .streaming_message_index
            .and_then(|index| app.history.get(index))
        && !content.is_empty()
        && let Some(journal) = session.journal.as_mut()
    {
        session.leaf_id = Some(journal.append_message(Message::interrupted_assistant(content)));
        session.metadata.message_count += 1;
    }
    let projection = saved_work_projection(app, &session);
    if app.current_session_id.is_none() {
        app.set_current_session_id(Some(session.metadata.id.clone()));
    }
    match persist_with_pending_work_boundary(
        app,
        PersistRequest::SaveCheckpoint { session },
        &projection,
    ) {
        Ok(WorkProjectionPublish::PendingNewerUpdate) => {
            tracing::debug!("recovery snapshot saved; a newer Work update remains pending");
            app.surface_work_projection_pending();
        }
        Ok(_) => {}
        Err(err) => {
            tracing::error!(%err, "recovery snapshot save failed; in-progress turn not durably persisted");
            surface_session_save_failure(app, &err);
        }
    }
}

fn surface_session_save_failure(app: &mut App, error: &str) {
    let id = app
        .current_session_id
        .as_deref()
        .map(codewhale_engine::session_manager::truncate_id)
        .unwrap_or("—");
    let message = app
        .tr(MessageId::SessionSaveFailed)
        .replace("{id}", id)
        .replace("{error}", error);
    app.add_message(HistoryCell::Error {
        message: message.clone(),
        severity: codewhale_error_taxonomy::ErrorSeverity::Error,
        code: None,
    });
    let session_id = app.current_session_id.clone();
    super::event_loop::surface_session_save_failure(app, session_id.as_deref(), error);
    app.set_sticky_status(message, StatusToastLevel::Error, None);
}

pub(crate) fn persist_full_reset_snapshot(app: &mut App) {
    let session = SessionManager::default_location()
        .map_err(|err| err.to_string())
        .and_then(|manager| build_session_snapshot(app, &manager));
    let session = match session {
        Ok(session) => session,
        Err(err) => {
            tracing::error!(%err, "reset snapshot could not be built");
            surface_session_save_failure(app, &err);
            return;
        }
    };
    if SessionManager::default_location().is_ok_and(|manager| {
        super::session_shutdown::is_empty_reset_snapshot(app, &manager, &session)
    }) {
        app.set_current_session_id(Some(session.metadata.id));
        app.retire_work_projection_pending();
        return;
    }
    let projection = saved_work_projection(app, &session);
    app.set_current_session_id(Some(session.metadata.id.clone()));
    match persist_with_pending_work_boundary(
        app,
        PersistRequest::CompletedCommit { session },
        &projection,
    ) {
        Ok(WorkProjectionPublish::PendingNewerUpdate) => {
            tracing::debug!("reset snapshot saved; a newer Work update remains pending");
            app.surface_work_projection_pending();
        }
        Ok(_) => {}
        Err(err) => {
            tracing::error!(%err, "reset snapshot save failed");
            surface_session_save_failure(app, &err);
        }
    }
}

pub(crate) fn maybe_throttled_recovery_snapshot(
    app: &mut App,
    now: Instant,
    last_snapshot_at: &mut Option<Instant>,
) {
    if app.dispatch_in_flight
        || (!app.is_loading && !matches!(app.runtime_turn_status.as_deref(), Some("in_progress")))
    {
        return;
    }
    if last_snapshot_at
        .is_some_and(|last| now.saturating_duration_since(last) < RECOVERY_SNAPSHOT_INTERVAL)
    {
        return;
    }
    persist_recovery_snapshot(app);
    *last_snapshot_at = Some(now);
}

pub(crate) fn recover_stalled_runtime_turn(app: &mut App, message: &str, level: StatusToastLevel) {
    settle_pending_human_requests(app);
    // Capture the turn identity before the reset below clears it; the
    // outbox event must name the turn that stalled.
    let stalled_turn_id = app.runtime_turn_id.clone();
    let stalled_session_id = app.hooks.session_id().to_string();
    // Finalize in-flight thinking / assistant / tool cells so the
    // transcript doesn't show permanent spinners after recovery.
    streaming_thinking::finalize_current(app);
    app.finalize_streaming_assistant_as_interrupted();
    app.finalize_active_cell_as_interrupted();
    app.streaming_state.reset();
    app.streaming_message_index = None;
    app.streaming_thinking_active_entry = None;

    // #2739: persist the partial turn's api_messages before clearing
    // turn state. Without this snapshot the stalled/cancelled turn's
    // messages are held only in memory and --continue sees the
    // *previous* save, losing the entire in-progress turn.
    persist_recovery_snapshot(app);

    app.is_loading = false;
    // #6800: fail an unadmitted dispatch back now instead of after its bound.
    app.cancel_in_flight_dispatch();
    app.turn_started_at = None;
    app.turn_last_activity_at = None;
    app.runtime_turn_status = None;
    app.runtime_turn_id = None;
    app.dispatch_started_at = None;
    app.pending_turn_route = None;
    app.pending_auto_route_receipt = None;
    app.active_turn = None;
    app.suppress_stream_events_until_turn_complete = false;
    // Per-turn scroll lock — clear so the next turn auto-scrolls.
    app.user_scrolled_during_stream = false;
    // #6184: queued follow-ups drain only on a TurnComplete this recovered
    // turn will never send. Hand the latest one back to the composer so one
    // Enter resends it (the rest drain after that turn), and say so.
    let held = app.queued_messages.len();
    let message = if held > 0 && app.pop_last_queued_into_draft() {
        let rest = held - 1;
        let tail = if rest == 0 {
            String::new()
        } else {
            format!(" {rest} more queued message(s) send after it.")
        };
        format!(
            "{message} Your queued message is back in the composer — press Enter to resend it.{tail}"
        )
    } else {
        format!("{message}{}", held_queue_note(app))
    };
    let message = message.as_str();
    app.push_status_toast(message, level, None);
    // Lifecycle outbox (`[lifecycle_outbox]`): the first scriptable stall
    // signal. Until now a wedged turn was only visible as this toast; with
    // the outbox enabled a supervisor can react to the same moment.
    // No-op when the feature is disabled.
    app.lifecycle_outbox.emit(codewhale_hooks::LifecycleEvent {
        event: "turn_stalled".to_string(),
        kind: "turn.stalled".to_string(),
        thread_id: stalled_session_id,
        turn_id: stalled_turn_id,
        item_id: None,
        payload: serde_json::json!({
            "message": codewhale_hooks::bounded_text(
                message,
                codewhale_hooks::OUTBOX_DETAIL_MAX_CHARS,
            ),
            "workspace": app.workspace.display().to_string(),
        }),
    });
}

pub(crate) fn recover_engine_event_disconnect(app: &mut App) -> bool {
    restore_preparing_steers(app);
    let had_live_work = app.is_loading
        || app.is_compacting
        || app.manual_compaction_queued
        || app.is_purging
        || matches!(app.runtime_turn_status.as_deref(), Some("in_progress"))
        || app.pending_turn_route.is_some()
        || app.pending_user_input_prompt.is_some()
        || app.active_turn.is_some()
        || app.suppress_stream_events_until_turn_complete
        || app.streaming_message_index.is_some()
        || app.streaming_thinking_active_entry.is_some()
        || app
            .active_cell
            .as_ref()
            .is_some_and(|cell| !cell.is_empty());

    if !had_live_work {
        return false;
    }

    settle_pending_human_requests(app);

    streaming_thinking::finalize_current(app);
    app.finalize_streaming_assistant_as_interrupted();
    app.finalize_active_cell_as_interrupted();
    app.streaming_state.reset();
    app.streaming_message_index = None;
    app.streaming_thinking_active_entry = None;

    // #2739: persist partial turn before clearing state.
    persist_recovery_snapshot(app);

    app.is_loading = false;
    app.is_compacting = false;
    app.active_compaction = None;
    app.manual_compaction_id = None;
    app.retire_event_notices(super::compaction_flow::COMPACTION_PROGRESS);
    app.manual_compaction_queued = false;
    app.deferred_manual_compaction = None;
    app.is_purging = false;
    app.turn_started_at = None;
    app.turn_last_activity_at = None;
    app.runtime_turn_status = None;
    app.runtime_turn_id = None;
    app.dispatch_started_at = None;
    app.pending_turn_route = None;
    app.pending_auto_route_receipt = None;
    app.active_turn = None;
    app.suppress_stream_events_until_turn_complete = false;
    app.user_scrolled_during_stream = false;

    app.add_message(HistoryCell::Error {
        message: "Engine stopped before completing the turn. Check ~/.codewhale/crashes and retry."
            .to_string(),
        severity: codewhale_error_taxonomy::ErrorSeverity::Error,
        code: None,
    });
    app.push_status_toast(
        "Engine stopped before completing the turn.",
        StatusToastLevel::Error,
        None,
    );
    true
}

pub(crate) fn capture_turn_started_metadata(app: &mut App, event: &EngineEvent) -> bool {
    match event {
        EngineEvent::TurnStarted {
            previous_source,
            turn_id,
            created_at,
            route,
            submission_id,
        } => {
            let source = codewhale_engine::core::ops::SessionSnapshotSource::turn(
                turn_id.clone(),
                submission_id.clone(),
            );
            let admitted = match app.session_write_owner.as_ref() {
                Some(codewhale_engine::session_manager::SessionWriteOwner::Submission(id)) => {
                    submission_id.as_ref() == Some(id)
                }
                Some(owner) => {
                    owner.matches_source(&source)
                        || previous_source
                            .as_ref()
                            .is_some_and(|previous| owner.matches_source(previous))
                }
                None => true,
            };
            if !admitted {
                return false;
            }
            app.session_write_owner =
                Some(codewhale_engine::session_manager::SessionWriteOwner::Engine(source));
            app.ocean_completion_started_at = None;
            let auto_route_receipt = if route.as_ref().is_some_and(|route| route.auto_model) {
                app.pending_auto_route_receipt.take()
            } else if route.is_some() {
                app.pending_auto_route_receipt = None;
                None
            } else {
                None
            };
            // Bind the prompt-suggestion authority to the receipt the engine minted
            // from the client it installed for this turn. Deliberately not read
            // from `config`: web config events are drained ahead of engine events,
            // so config here may already describe a different key or endpoint than
            // the one this turn is actually running on.
            let suggestion_authority = route
                .as_ref()
                .and_then(crate::tui::prompt_suggestion::capture_route_authority);
            app.active_turn = Some(ActiveTurnMetadata {
                turn_id: turn_id.clone(),
                created_at: *created_at,
                route: route.clone(),
                auto_route_receipt,
                suggestion_authority,
            });
            app.pending_turn_route = None;
        }
        // The dispatch boundary is the billing truth: refresh the active turn's
        // route with the envelope that was actually put on the wire. Receipts
        // already taken at `TurnStarted` are preserved — this event narrows the
        // route, it never re-opens an authority decision.
        EngineEvent::RouteDispatched { turn_id, route } => {
            let newer_submission = matches!(
                app.session_write_owner.as_ref(),
                Some(codewhale_engine::session_manager::SessionWriteOwner::Submission(_))
            );
            if let Some(active) = app
                .active_turn
                .as_mut()
                .filter(|active| active.turn_id == *turn_id)
            {
                if !newer_submission && route.auto_model && active.auto_route_receipt.is_none() {
                    active.auto_route_receipt = app.pending_auto_route_receipt.take();
                } else if !newer_submission && !route.auto_model {
                    app.pending_auto_route_receipt = None;
                    active.auto_route_receipt = None;
                }
                if active.suggestion_authority.is_none() {
                    active.suggestion_authority =
                        crate::tui::prompt_suggestion::capture_route_authority(route);
                }
                active.route = Some(route.clone());
            }
        }
        EngineEvent::CompactionStarted {
            id,
            previous_source,
            auto: false,
            ..
        } => {
            let source = codewhale_engine::core::ops::SessionSnapshotSource::compaction(id.clone());
            let admitted = app.session_write_owner.as_ref().is_none_or(|owner| {
                owner.matches_source(&source)
                    || previous_source
                        .as_ref()
                        .is_some_and(|previous| owner.matches_source(previous))
            });
            if !admitted {
                return false;
            }
            app.session_write_owner =
                Some(codewhale_engine::session_manager::SessionWriteOwner::Engine(source));
        }
        _ => {}
    }
    true
}

pub(crate) fn record_turn_activity(app: &mut App, event: &EngineEvent, now: Instant) {
    if matches!(event, EngineEvent::TurnStarted { .. }) {
        app.turn_last_activity_at = Some(now);
        return;
    }

    if app.is_loading || matches!(app.runtime_turn_status.as_deref(), Some("in_progress")) {
        app.turn_last_activity_at = Some(now);
    }
}

pub(crate) fn persist_offline_queue_state(app: &App) {
    persist_offline_queue_with(app, None);
}

fn persist_offline_queue_with(app: &App, composer: Option<ComposerDraft>) {
    let Some(lease) = app
        .offline_queue_lease
        .as_ref()
        .filter(|lease| app.current_session_id.as_deref() == Some(lease.session_id()))
    else {
        let lease_owner = app
            .offline_queue_lease
            .as_ref()
            .map(|lease| lease.session_id());
        if lease_owner.is_some() || !offline_queue_is_empty(app) {
            tracing::warn!(
                target: "persistence",
                what = "offline-queue",
                session_id = app.current_session_id.as_deref().unwrap_or("none"),
                lease_owner = lease_owner.unwrap_or("none"),
                queued = app.queued_messages.len(),
                draft = app.queued_draft.is_some(),
                "offline queue not persisted: this window holds no queue lease for the current session",
            );
        }
        return;
    };
    if offline_queue_is_empty(app) && composer.is_none() {
        persistence_actor::persist(PersistRequest::ClearOfflineQueue {
            lease: Arc::clone(lease),
        });
        return;
    }
    let (messages, draft) = offline_queue_projection(app);
    let converted = messages
        .iter()
        .map(queued_ui_to_session)
        .collect::<Result<Vec<_>>>();
    let draft = draft.as_ref().map(queued_ui_to_session).transpose();
    let (messages, draft) = match converted
        .and_then(|messages| draft.map(|draft| (messages, draft)))
    {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(target: "persistence", %error, "offline queue serialization refused");
            return;
        }
    };
    let state = OfflineQueueState {
        messages,
        draft,
        composer,
        ..OfflineQueueState::default()
    };
    persistence_actor::persist(PersistRequest::OfflineQueue {
        state,
        lease: Arc::clone(lease),
    });
}

pub(crate) fn restore_queued_message(
    app: &mut App,
    index: Option<usize>,
    was_held: bool,
    message: QueuedMessage,
) {
    let message = message.into_authored();
    if message.extension_command.is_some() {
        app.restore_unsent_message(message);
        return;
    }
    if let Some(index) = index.or_else(|| was_held.then_some(app.held_restored_queue))
        && index <= app.queued_messages.len()
    {
        if was_held || index < app.held_restored_queue {
            app.held_restored_queue += 1;
        }
        app.queued_messages.insert(index, message);
    } else {
        app.queue_message(message);
    }
}

pub(crate) fn restore_queued_or_draft_message(
    app: &mut App,
    recovery: DispatchRecovery,
    message: QueuedMessage,
) {
    let message = message.into_authored();
    if message.extension_command.is_some() {
        app.restore_unsent_message(message);
        return;
    }
    match recovery {
        DispatchRecovery::Draft
            if app.queued_draft.is_some()
                && message.fleet_coordination
                && message.fleet_mission.is_some() =>
        {
            app.restore_unsent_message(message);
        }
        DispatchRecovery::Draft => {
            app.stash_typed_draft_before_restore();
            app.input.clone_from(&message.display);
            app.cursor_position = app.input.chars().count();
            app.active_skill = message.skill_instruction.clone();
            app.active_skill_provenance = message.skill_provenance.clone();
            app.queued_draft = Some(message);
            app.queued_draft_was_held = false;
            app.needs_redraw = true;
        }
        DispatchRecovery::Queued {
            restore_index,
            was_held,
        } => {
            restore_queued_message(app, restore_index, was_held, message);
        }
        DispatchRecovery::Immediate | DispatchRecovery::Initial => app.queue_message(message),
    }
}

pub(crate) fn recover_unstarted_external_message(
    app: &mut App,
    message: QueuedMessage,
    recovery: DispatchRecovery,
    error: &str,
) {
    app.dispatch_in_flight = false;
    app.sending_mission = None;
    match recovery {
        DispatchRecovery::Immediate | DispatchRecovery::Initial => {
            restore_failed_immediate_submit(app, message, &anyhow::Error::msg(error.to_string()));
        }
        DispatchRecovery::Draft => {
            restore_queued_or_draft_message(app, recovery, message);
            app.show_command_result(
                format!("{error}; queued draft restored"),
                StatusToastLevel::Error,
            );
        }
        DispatchRecovery::Queued {
            restore_index,
            was_held,
        } => {
            restore_queued_message(app, restore_index, was_held, message);
            app.show_command_result(
                format!(
                    "{error}; {} queued follow-up(s) restored",
                    app.queued_message_count()
                ),
                StatusToastLevel::Error,
            );
        }
    }
    app.needs_redraw = true;
}

pub(crate) fn restore_message_submit_denial(
    app: &mut App,
    message: QueuedMessage,
    recovery: DispatchRecovery,
    denial: String,
) {
    app.dispatch_in_flight = false;
    app.sending_mission = None;
    match recovery {
        DispatchRecovery::Immediate | DispatchRecovery::Initial => {
            app.restore_unsent_message(message);
        }
        DispatchRecovery::Draft => {
            restore_queued_or_draft_message(app, recovery, message);
        }
        DispatchRecovery::Queued {
            restore_index,
            was_held,
        } => {
            restore_queued_message(app, restore_index, was_held, message);
        }
    }
    app.push_status_toast(denial, StatusToastLevel::Warning, Some(6_000));
    app.needs_redraw = true;
}

/// Resume one recent-work row from the startup card by session id. Mirrors
/// `/resume <id>`: the card dissolves and the saved session loads through
/// the normal `LoadSession` path; a session that vanished behind the card
/// leaves the card up with a status saying why instead of stranding the
/// user on an empty stage.
pub(crate) fn resume_launch_session(app: &mut App, session_id: &str) -> commands::CommandResult {
    let failed = |app: &mut App, err: &str| {
        app.launch.status = Some(
            app.tr(MessageId::LaunchResumeFailed)
                .replace("{error}", err),
        );
        commands::CommandResult::ok()
    };
    let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
        Ok(manager) => manager,
        Err(err) => return failed(app, &err.to_string()),
    };
    let saved = match manager.load_session_snapshot(session_id) {
        Ok(saved) => saved,
        Err(err) => return failed(app, &err.to_string()),
    };
    let path = manager
        .sessions_dir()
        .join(format!("{}.json", saved.metadata.id));
    if !codewhale_engine::session_manager::document_exists(&path) {
        return failed(app, "saved session file is gone");
    }
    app.launch.dissolve_card(app.ambient_clock_ms);
    commands::CommandResult::action(AppAction::LoadSession(path))
}

pub(crate) struct PendingLaunch {
    previous: Option<(String, SessionWriteOwner)>,
    requested: Option<(String, SessionWriteOwner)>,
}

pub(crate) fn session_confirmation_pending(app: &App) -> bool {
    app.pending_fresh_session.is_some()
        || app
            .pending_launch
            .as_ref()
            .is_some_and(|launch| launch.requested.is_some())
}

pub(crate) fn finish_or_hold_launch_reset(app: &mut App) {
    if let Some(launch) = app.pending_launch.as_mut() {
        if launch.requested.is_none() {
            launch.requested = app
                .current_session_id
                .clone()
                .zip(app.session_write_owner.clone());
        }
    } else {
        persist_full_reset_snapshot(app);
    }
}

pub(crate) async fn await_engine_session_sync(
    engine_handle: &EngineHandle,
    session_id: Option<&str>,
    owner: Option<&SessionWriteOwner>,
    previous: Option<&(String, SessionWriteOwner)>,
) -> Result<Option<SessionSnapshot>> {
    let snapshot = tokio::time::timeout(
        super::event_loop::LAUNCH_SESSION_SYNC_WAIT,
        engine_handle.get_session_snapshot(),
    )
    .await
    .map_err(|_| {
        anyhow::anyhow!("The Engine session has not been confirmed; the draft is preserved.")
    })??;
    if previous.is_some_and(|(id, prior)| {
        id == &snapshot.session_id
            && snapshot
                .source
                .as_ref()
                .is_some_and(|source| prior.matches_source(source))
    }) {
        return Ok(Some(snapshot));
    }
    anyhow::ensure!(
        session_id == Some(snapshot.session_id.as_str())
            && owner
                .zip(snapshot.source.as_ref())
                .is_some_and(|(owner, source)| owner.matches_source(source)),
        "The Engine session acknowledgement does not match this UI; the draft is preserved."
    );
    Ok(None)
}

async fn confirm_pending_launch(
    app: &mut App,
    engine: &EngineHandle,
    mut retry: bool,
) -> Result<()> {
    loop {
        let launch = app.pending_launch.as_ref().ok_or_else(|| {
            anyhow::anyhow!("The Engine session has not been confirmed; the draft is preserved.")
        })?;
        let Some((id, owner)) = launch.requested.as_ref().filter(|(id, owner)| {
            app.current_session_id.as_ref() == Some(id)
                && app.session_write_owner.as_ref() == Some(owner)
        }) else {
            anyhow::bail!("The Engine session has not been confirmed; the draft is preserved.");
        };
        let Some(previous) =
            await_engine_session_sync(engine, Some(id), Some(owner), launch.previous.as_ref())
                .await?
        else {
            app.pending_launch = None;
            return Ok(());
        };
        if !retry {
            anyhow::bail!(kept_session_notice(id, &previous.session_id));
        }
        let control = codewhale_engine::core::ops::SessionControlId::new();
        engine.try_send(Op::SyncSession {
            fresh_route: None,
            expected: Some(Box::new(previous)),
            control: control.clone(),
            session_id: app.current_session_id.clone(),
            messages: Vec::new(),
            system_prompt: None,
            system_prompt_override: false,
            model: app.model.clone(),
            workspace: app.workspace.clone(),
            mode: app.mode,
            agent_preset: app.agent_preset(),
            session_role: app.session_role.clone(),
        })?;
        app.session_write_owner = Some(SessionWriteOwner::Control(control));
        if let Some(launch) = app.pending_launch.as_mut() {
            launch.requested = app
                .current_session_id
                .clone()
                .zip(app.session_write_owner.clone());
        }
        retry = false;
    }
}

pub(crate) async fn confirm_launch(
    terminal: &mut AppTerminal,
    app: &mut App,
    engine: &mut EngineHandle,
    config: &mut Config,
) -> Result<bool> {
    let retry = session_confirmation_pending(app);
    if app.pending_launch.is_none() {
        let previous = app
            .current_session_id
            .clone()
            .zip(app.session_write_owner.clone());
        let result = begin_launch_session(app, None);
        if result.is_error {
            apply_command_result(terminal, app, engine, config, result).await?;
            return Ok(false);
        }
        app.pending_launch = Some(PendingLaunch {
            previous,
            requested: None,
        });
        apply_command_result(terminal, app, engine, config, result).await?;
    } else if !retry {
        let Some(id) = app.current_session_id.clone() else {
            return Ok(false);
        };
        let result = launch_sync_request(app, id);
        apply_command_result(terminal, app, engine, config, result).await?;
    }
    if !session_confirmation_pending(app) {
        return Ok(false);
    }
    if let Err(error) = confirm_pending_launch(app, engine, retry).await {
        surface_session_load_failure(app, error.to_string());
        return Ok(false);
    }
    persist_full_reset_snapshot(app);
    Ok(true)
}

fn kept_session_notice(request: &str, previous: &str) -> String {
    format!(
        "Could not start new session {}: the Engine kept session {}. The current draft and transcript were preserved.",
        codewhale_engine::session_manager::truncate_id(request),
        codewhale_engine::session_manager::truncate_id(previous)
    )
}

pub(crate) fn begin_launch_session(
    app: &mut App,
    workspace: Option<PathBuf>,
) -> commands::CommandResult {
    let session_id = uuid::Uuid::new_v4().to_string();
    let transition = match prepare_offline_queue_transition(app, &session_id) {
        Ok(transition) => transition,
        Err(error) => return commands::CommandResult::error(error),
    };
    let receipt = match prepare_fresh_session_write(&session_id) {
        Ok(receipt) => receipt,
        Err(error) => return commands::CommandResult::error(error),
    };
    install_offline_queue_transition(app, transition);
    if let Some(workspace) = workspace {
        app.workspace = workspace;
    }
    app.set_current_session_id(Some(session_id.clone()));
    app.session_write_receipt = Some(receipt);
    app.session_write_owner = Some(SessionWriteOwner::control());
    app.current_session_metadata = None;
    app.window_title = None;
    app.composer_color = None;
    app.fleet_coordination_mode = false;
    app.fleet_board.clear();
    app.session_title = Some(app.tr(MessageId::SessionsNewSessionTitle).into_owned());
    let motion = app.motion_policy().allows_decorative();
    app.launch
        .leave_for_new_session(app.ambient_clock_ms, motion);
    app.launch.status = None;
    app.retire_deferred_prompt_notice();
    launch_sync_request(app, session_id)
}

fn launch_sync_request(app: &App, session_id: String) -> commands::CommandResult {
    commands::CommandResult::action(AppAction::SyncSession {
        session_id: Some(session_id),
        messages: Vec::new(),
        system_prompt: None,
        model: app.model.clone(),
        workspace: app.workspace.clone(),
        mode: app.mode,
        agent_preset: app.agent_preset(),
    })
}

/// Point the manager the App currently owns at `workspace`.
///
/// Reads through the slot rather than a captured handle: a session switch can
/// replace the manager, and a stale handle would update a store this host no
/// longer holds.
pub(crate) async fn sync_runtime_workspace_state(app: &App, workspace: PathBuf) {
    if let Some(current) = app.runtime_services.task_manager.as_ref() {
        current.set_default_workspace(workspace).await;
    }
}

pub(super) fn restore_with_connection_notice(
    app: &mut App,
    message: Option<QueuedMessage>,
    mut notice: crate::tui::history::NoticeCell,
) {
    if let Some(message) = message {
        let before = app.held_restored_queue;
        app.restore_unsent_message(message);
        if app.held_restored_queue > before {
            notice.body = app.tr(MessageId::ToastCouldNotSendIntoTurn).into_owned();
        }
    }
    app.add_message(HistoryCell::Notice(notice));
}

/// A message submitted with no usable key (#6566). The caller has already
/// rolled back the optimistic echo. Restore the input or hold the Fleet task
/// in the queue, show one transcript notice and open the provider picker.
///
/// A new user never chose a provider, so the line does not name the built-in
/// default's key or print its help page. A returning user whose saved route
/// lost its key also gets the one command that saves it.
pub(crate) fn keep_unsent_message_for_connect(app: &mut App, message: QueuedMessage, error: &str) {
    if message.extension_command.is_some() {
        app.restore_unsent_message(message);
        app.show_command_result(error.to_string(), StatusToastLevel::Error);
        return;
    }
    tracing::warn!(
        error = %error,
        "user message not sent: no usable credential"
    );
    let new_user = !app.route_was_chosen();
    let save_command = error
        .lines()
        .map(str::trim)
        .find(|line| !new_user && line.starts_with("codewhale auth set"));
    let notice = crate::tui::notices::no_model_connected(app.ui_locale, save_command);
    restore_with_connection_notice(app, Some(message), notice);
    app.onboarding_needs_api_key = true;
    // From the composer, the saved route is the one missing its key: this is
    // missing-key recovery, as after `/logout`, so Esc returns to the
    // composer. A first-run launch with an initial prompt is still in
    // onboarding and keeps its remaining steps (Esc walks back as before).
    if app.onboarding == OnboardingState::None {
        app.onboarding_missing_key_recovery = true;
        app.onboarding_provider = app.api_provider;
    }
    app.onboarding = OnboardingState::Provider;
    app.setup_opened_from_home = true;
    // The footer keeps the provider's full message for a returning user; a
    // new user's footer says only that no model is connected.
    let reason = if new_user {
        app.tr(MessageId::LaunchNoModelConnected).into_owned()
    } else {
        error.to_string()
    };
    let status = app
        .tr(MessageId::DispatchNotSentStatus)
        .replace("{reason}", &reason);
    app.set_sticky_status(
        status,
        StatusToastLevel::Error,
        Some(App::STICKY_ERROR_TTL_MS),
    );
    app.needs_redraw = true;
}

/// The engine reported this turn's message as never sent: a key rejected
/// before any model output (#6566). Take the message back, and its bubble
/// out of the live transcript when nothing but the permission line has landed
/// after it, so sending it again shows it once. The permission line stays.
/// `None` when no dispatched message is on record.
pub(crate) fn take_back_unsent_submission(app: &mut App) -> Option<QueuedMessage> {
    let submission = app.unanswered_submission.take()?;
    let cell = submission.history_cell;
    let permission_line = app
        .history
        .last()
        .filter(|last| app.guidance.is_permission_line(last))
        .cloned();
    let painted = 1
        + usize::from(submission.message.submit_rewrite.is_some())
        + usize::from(permission_line.is_some());
    let bubble_is_last = cell + painted == app.history.len()
        && matches!(
            &app.history[cell],
            HistoryCell::User { content } if content == submission.message.authored_text()
        );
    if bubble_is_last {
        app.truncate_history_to(cell);
        if let Some(line) = permission_line {
            app.add_message(line);
        }
    }
    Some(submission.message)
}

pub(crate) fn restore_failed_immediate_submit(
    app: &mut App,
    message: QueuedMessage,
    error: &anyhow::Error,
) {
    if message.extension_command.is_some() {
        app.restore_unsent_message(message);
        app.show_command_result(error.to_string(), StatusToastLevel::Error);
        return;
    }
    tracing::warn!(
        error = %error,
        "immediate user message dispatch failed"
    );
    let held = if message.fleet_coordination && message.fleet_mission.is_some() {
        let before = app.held_restored_queue;
        app.restore_unsent_message(message);
        app.held_restored_queue > before
    } else {
        app.stash_typed_draft_before_restore();
        app.input = message.authored_text().to_owned();
        app.cursor_position = app.input.chars().count();
        app.active_skill = message.skill_instruction;
        app.active_skill_provenance = message.skill_provenance;
        false
    };
    let status = if held {
        tr(app.ui_locale, MessageId::DispatchFailedQueued)
            .replace("{count}", &app.queued_message_count().to_string())
    } else {
        tr(app.ui_locale, MessageId::ComposerDispatchFailedRestored).into_owned()
    }
    .replace("{error}", &error.to_string());
    app.set_sticky_status(
        status,
        StatusToastLevel::Error,
        Some(App::STICKY_ERROR_TTL_MS),
    );
    app.needs_redraw = true;
}

/// Show the default recommended Hotbar slots. Since #3807 an absent `hotbar`
/// key means "hidden", so `/hotbar on` persists the explicit default bindings
/// rather than deleting the key. This is an explicit reset, so any custom
/// bindings are replaced with the recommended set.
pub(crate) fn restore_hotbar_defaults(app: &mut App, config: &mut Config) {
    let defaults = codewhale_config::default_hotbar_bindings_toml();
    match codewhale_runtime::config_persistence::persist_hotbar_bindings(
        app.config_path.as_deref(),
        &defaults,
    ) {
        Ok(path) => {
            config.hotbar = Some(defaults);
            app.show_owned_command_result(
                StatusToastKind::HotbarSettings,
                format!(
                    "Hotbar enabled with the default slots ({}). Customize with `/hotbar`.",
                    path.display()
                ),
                StatusToastLevel::Success,
            );
        }
        Err(err) => {
            app.show_owned_command_result(
                StatusToastKind::HotbarSettings,
                format!("Failed to enable the Hotbar: {err}"),
                StatusToastLevel::Error,
            );
            app.add_message(HistoryCell::System {
                content: format!("Failed to enable the Hotbar: {err}"),
            });
        }
    }
    app.needs_redraw = true;
}

pub(crate) fn persist_rules_from_approval(
    app: &mut App,
    config: &mut Config,
    rules: &[codewhale_config::ToolAskRule],
) -> bool {
    let action = rules.first().map(|rule| rule.action);
    match codewhale_config::ConfigStore::load(app.config_path.clone()).and_then(|mut store| {
        let added = match action {
            Some(codewhale_execpolicy::PermissionAction::Ask) => store.append_ask_rules(rules)?,
            Some(codewhale_execpolicy::PermissionAction::Allow) => {
                store.append_allow_rules(rules)?
            }
            Some(codewhale_execpolicy::PermissionAction::Deny) => {
                anyhow::bail!("the approval UI cannot persist deny rules")
            }
            None => 0,
        };
        let permissions_path = store.permissions_path();
        config
            .exec_policy_engine
            .set_ruleset(store.permissions().ruleset());
        Ok((added, permissions_path))
    }) {
        Ok((added, path)) if added > 0 => {
            let action = match action {
                Some(codewhale_execpolicy::PermissionAction::Allow) => "allow",
                _ => "ask",
            };
            app.show_owned_command_result(
                StatusToastKind::PermissionRule,
                format!(
                    "Saved {added} {action} permission rule(s) to {}",
                    path.display()
                ),
                StatusToastLevel::Success,
            );
            true
        }
        Ok((_added, path)) => {
            let action = match action {
                Some(codewhale_execpolicy::PermissionAction::Allow) => "Allow",
                _ => "Ask",
            };
            app.show_owned_command_result(
                StatusToastKind::PermissionRule,
                format!(
                    "{action} permission rule already saved in {}",
                    path.display()
                ),
                StatusToastLevel::Info,
            );
            true
        }
        Err(err) => {
            app.show_owned_command_result(
                StatusToastKind::PermissionRule,
                format!("Failed to save permission rule: {err:#}"),
                StatusToastLevel::Error,
            );
            false
        }
    }
}

pub(crate) fn mirror_saved_model_in_config(
    config: &mut Config,
    identity: &ProviderIdentity,
    model: String,
) -> Result<(), String> {
    config.verify_provider_identity(identity)?;
    if identity.provider == ProviderKind::Deepseek {
        config.default_text_model = Some(model.clone());
    }
    let entry = config
        .provider_config_for_mut(identity)
        .map_err(|error| error.to_string())?;
    entry.model_policy = Some(codewhale_config::ModelPolicy::Pinned);
    entry.model_family = None;
    entry.model = Some(model);
    Ok(())
}

pub(crate) fn mirror_saved_context_window_in_config(
    config: &mut Config,
    identity: &ProviderIdentity,
    context_window: u32,
) -> Result<(), String> {
    config.verify_provider_identity(identity)?;
    if identity.provider == ProviderKind::Moonshot {
        config
            .provider_config_for_mut(identity)
            .map_err(|error| error.to_string())?
            .context_window = Some(context_window);
    }
    Ok(())
}

pub(crate) fn mirror_saved_api_key_in_config(
    config: &mut Config,
    identity: &ProviderIdentity,
    api_key: String,
) -> Result<(), String> {
    config.verify_provider_identity(identity)?;
    let provider = identity.provider;
    // These shared auth leaves are intrinsic released credential contracts;
    // presentation names cannot select them.
    if provider == ProviderKind::Deepseek {
        let auth_owner = config.builtin_provider_identity(ProviderKind::Deepseek)?;
        config
            .set_provider_api_key_override(&auth_owner, Some(api_key))
            .map_err(|error| error.to_string())?;
        config.auth_mode = Some("api_key".to_string());
        return Ok(());
    }
    let pin_kimi_code_base_url = provider == ProviderKind::Moonshot
        && config.provider_config_for(identity).is_some_and(|entry| {
            codewhale_runtime::config::provider_config_uses_kimi_imported_token(entry)
                && entry
                    .base_url
                    .as_deref()
                    .is_none_or(|base_url| base_url.trim().is_empty())
        });
    let auth_owner = if provider == ProviderKind::SiliconflowCN {
        config.builtin_provider_identity(ProviderKind::Siliconflow)?
    } else {
        identity.clone()
    };
    let entry = config
        .provider_config_for_mut(&auth_owner)
        .map_err(|error| error.to_string())?;
    if pin_kimi_code_base_url {
        entry.base_url =
            Some(codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL.to_string());
    }
    entry.auth_mode = Some("api_key".to_string());
    entry.api_key = Some(api_key);
    entry.external_credentials = None;
    if matches!(provider, ProviderKind::Xai | ProviderKind::Anthropic) {
        entry.oauth_credential_generation = None;
    }
    Ok(())
}

pub(crate) fn loaded_session_requires_engine_respawn(
    app: &App,
    previous_provider: ProviderKind,
    previous_provider_identity: &str,
    previous_workspace: &Path,
) -> bool {
    app.api_provider != previous_provider
        || app.provider_identity_for_persistence() != previous_provider_identity
        || app.workspace != previous_workspace
}

pub(crate) fn restore_loaded_session_provider(
    app: &mut App,
    config: &mut Config,
    identity: ProviderIdentity,
) -> Result<(), String> {
    let provider = identity.provider;
    config.scope_to_provider_identity(&identity)?;
    app.set_provider_identity_record(identity.clone());
    app.billing_presentation = codewhale_engine::route_billing::for_route(config, &identity);
    app.max_subagents = config
        .max_subagents_for_provider(&identity)
        .clamp(1, codewhale_runtime::config::MAX_SUBAGENTS);
    app.provider_chain = (identity.key.as_str() == provider.as_str()
        && provider != ProviderKind::Antigravity)
        .then(|| codewhale_config::ProviderChain::new(provider, &config.fallback_providers))
        .filter(|chain| chain.providers().len() > 1);
    app.last_fallback_reason = None;
    app.model_ids_passthrough = config.model_ids_pass_through();
    if !app.auto_model {
        let requested = app
            .reasoning_effort_preference
            .unwrap_or(app.reasoning_effort);
        app.reasoning_effort = requested.normalize_for_route_identity(
            provider,
            identity.key.as_str(),
            &config.active_route_base_url(),
            &app.model,
        );
    }
    app.set_active_context_window_override(config, &identity);
    app.active_route_limits = app.context_window_override_limits();
    app.active_route_base_url = config.active_route_base_url();
    app.active_context_window = app.configured_context_window_for(&app.model);
    app.active_context_window_source = app
        .configured_context_window_for(&app.model)
        .map(|resolution| resolution.source)
        .unwrap_or(codewhale_engine::route_runtime::ContextWindowSource::Fallback);
    Ok(())
}

pub(crate) fn resolve_loaded_session_route(app: &mut App, config: &Config) {
    let identity = match app
        .admitted_provider_identity()
        .cloned()
        .and_then(|identity| {
            config.verify_provider_identity(&identity)?;
            Ok(identity)
        }) {
        Ok(identity) => identity,
        Err(reason) => {
            app.push_status_toast(reason, StatusToastLevel::Error, Some(8_000));
            return;
        }
    };
    app.set_active_context_window_override(config, &identity);
    if app.auto_model {
        app.active_route_limits = app.context_window_override_limits();
        app.active_route_base_url = config.active_route_base_url();
        app.active_context_window = app.configured_context_window_for(&app.model);
        app.active_context_window_source = app
            .configured_context_window_for(&app.model)
            .map(|resolution| resolution.source)
            .unwrap_or(codewhale_engine::route_runtime::ContextWindowSource::Fallback);
        return;
    }

    match codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
        config,
        &identity,
        Some(&app.model),
    ) {
        Ok(resolution) => {
            app.set_active_route_resolution(
                resolution.candidate.endpoint().base_url.clone(),
                resolution.candidate.limits(),
                resolution.context_window,
            );
        }
        Err(_) => {
            app.active_route_limits = app.context_window_override_limits();
            app.active_route_base_url = config.active_route_base_url();
            app.active_context_window = app.configured_context_window_for(&app.model);
            app.active_context_window_source = app
                .configured_context_window_for(&app.model)
                .map(|resolution| resolution.source)
                .unwrap_or(codewhale_engine::route_runtime::ContextWindowSource::Fallback);
        }
    }
}

pub(crate) fn derive_session_title(messages: &[impl AsRef<Message>]) -> Option<String> {
    codewhale_engine::session_title::derived_session_title(messages)
}

#[cfg(test)]
#[path = "tests/session_names.rs"]
mod session_names;

#[cfg(test)]
mod derived_title_tests {
    use super::*;
    use codewhale_models::Role;

    fn user(text: &str) -> Message {
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: text.to_string(),
                cache_control: None,
            }],
        }
    }

    #[test]
    fn derived_titles_drop_terminal_controls_and_bidi_format_chars() {
        // The first user message can carry pasted escape sequences; the
        // derived session name must never persist them.
        let msgs = [user("Fix \u{1b}]0;PWNED\u{7}the\u{202e} build 会議")];
        assert_eq!(
            derive_session_title(&msgs).as_deref(),
            Some("Fix ]0;PWNEDthe build 会議")
        );
        assert_eq!(derive_session_title(&[user("\u{1b}\u{7}\u{200b}")]), None);
    }

    #[test]
    fn live_title_uses_the_same_user_prompt_after_runtime_handoffs() {
        let handoff = codewhale_engine::runtime_handoff::operate_contract_runtime_message();
        assert_eq!(derive_session_title(std::slice::from_ref(&handoff)), None);
        let messages = [handoff, user("/goal Fix the diagnostic display")];
        assert_eq!(
            derive_session_title(&messages).as_deref(),
            Some("Fix the diagnostic display")
        );
        assert_eq!(
            codewhale_engine::session_manager::conversation_title_prompt(&messages),
            Some("/goal Fix the diagnostic display")
        );
    }
}

#[cfg(test)]
mod stall_outbox_tests {
    use super::*;
    use crate::tui::app::TuiOptions;

    fn slow_turn(now: Instant, waited: Duration) -> App {
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options("."),
        );
        let started = now.checked_sub(waited).expect("the clock has run");
        app.is_loading = true;
        app.runtime_turn_id = Some("turn-1".to_string());
        app.runtime_turn_status = Some("in_progress".to_string());
        app.turn_started_at = Some(started);
        app.turn_last_activity_at = Some(started);
        app
    }

    #[tokio::test]
    async fn a_first_tool_call_ends_the_wait_before_any_text() {
        use codewhale_engine::core::engine::turn_heartbeat::TurnPhase;
        let now = Instant::now();
        let mut app = slow_turn(now, Duration::from_secs(20));
        let engine = codewhale_engine::core::engine::mock_engine_handle();
        let heartbeat = engine.handle.turn_heartbeat();
        heartbeat.begin_turn("turn-1");
        heartbeat.enter(
            TurnPhase::AwaitingModel,
            None,
            Some(Duration::from_secs(330)),
        );
        reconcile_turn_liveness_supervised(&mut app, now, &heartbeat.snapshot(), &engine.handle);
        assert!(crate::tui::model_wait::elapsed(&app).is_some());
        heartbeat.stream_progress(Duration::from_secs(330));
        reconcile_turn_liveness_supervised(&mut app, now, &heartbeat.snapshot(), &engine.handle);
        assert!(crate::tui::model_wait::elapsed(&app).is_some());
        heartbeat.note_output();
        reconcile_turn_liveness_supervised(&mut app, now, &heartbeat.snapshot(), &engine.handle);
        assert_eq!(crate::tui::model_wait::elapsed(&app), None);
        assert!(app.is_loading);
    }

    #[tokio::test]
    async fn turn_clocks_repaint_once_a_second_in_still_mode_and_when_scrolled_up() {
        use codewhale_engine::core::engine::turn_heartbeat::{HeartbeatSnapshot, TurnPhase};
        let start = Instant::now();
        let heartbeat = |phase| HeartbeatSnapshot {
            phase,
            since_progress: Duration::ZERO,
            bound: Some(Duration::from_secs(330)),
            stall: None,
        };
        for scrolled in [false, true] {
            let mut app = slow_turn(start, Duration::ZERO);
            app.low_motion = false;
            app.fancy_animations = scrolled;
            if scrolled {
                app.viewport.transcript_scroll =
                    codewhale_tui_kit::scrolling::TranscriptScroll::at_line(0);
            }
            assert!(!should_tick_status_animation(
                &app, false, false, false, false
            ));
            let engine = codewhale_engine::core::engine::mock_engine_handle();
            let repaints = |app: &mut App, millis: u64, phase| {
                app.needs_redraw = false;
                reconcile_turn_liveness_supervised(
                    app,
                    start + Duration::from_millis(millis),
                    &heartbeat(phase),
                    &engine.handle,
                );
                app.needs_redraw
            };
            let waiting = TurnPhase::AwaitingModel;
            let due: Vec<u64> = (0..=11_000)
                .step_by(250)
                .filter(|millis| repaints(&mut app, *millis, waiting))
                .collect();
            assert_eq!(
                due,
                (0..=11).map(|second| second * 1_000).collect::<Vec<_>>(),
                "scrolled: {scrolled}"
            );
            assert!(repaints(&mut app, 11_100, TurnPhase::Tools));
            assert!(!repaints(&mut app, 11_900, TurnPhase::Tools));
            assert!(repaints(&mut app, 12_000, TurnPhase::Tools));
            assert!(!repaints(&mut app, 12_900, TurnPhase::Streaming));
            assert!(repaints(&mut app, 13_000, TurnPhase::Streaming));
        }
    }

    #[tokio::test]
    async fn watching_for_a_slow_reply_leaves_stuck_turn_recovery_alone() {
        use codewhale_engine::core::engine::turn_heartbeat::{HeartbeatSnapshot, TurnPhase};
        let dir = tempfile::tempdir().expect("tempdir");
        codewhale_runtime::stall_report::set_test_stall_record_dir(Some(dir.path().to_path_buf()));
        let now = Instant::now();
        for (phase, bound, recovers) in [
            (
                TurnPhase::AwaitingModel,
                Some(Duration::from_secs(330)),
                false,
            ),
            (TurnPhase::Idle, None, true),
        ] {
            for already_waiting in [false, true] {
                let mut app = slow_turn(now, TURN_STALL_WATCHDOG_TIMEOUT + Duration::from_secs(1));
                let started = app.turn_started_at.expect("a running turn");
                let engine = codewhale_engine::core::engine::mock_engine_handle();
                if already_waiting {
                    crate::tui::model_wait::note(
                        &mut app,
                        TurnPhase::AwaitingModel,
                        false,
                        started,
                    );
                }
                let heartbeat = HeartbeatSnapshot {
                    phase,
                    since_progress: Duration::from_secs(1),
                    bound,
                    stall: None,
                };
                assert_eq!(
                    reconcile_turn_liveness_supervised(&mut app, now, &heartbeat, &engine.handle),
                    recovers,
                    "{phase:?} {already_waiting}"
                );
                assert_eq!(app.is_loading, !recovers);
                assert_eq!(engine.handle.is_cancelled(), recovers);
            }
        }
        codewhale_runtime::stall_report::set_test_stall_record_dir(None);
    }

    /// `recover_stalled_runtime_turn` must emit a `turn_stalled` lifecycle
    /// outbox event naming the wedged turn — the first scriptable stall
    /// signal. The outbox is opt-in, so the test enables it through config.
    #[tokio::test]
    async fn stalled_turn_emits_turn_stalled_outbox_event() {
        let _lock = crate::test_support::lock_test_env();
        let dir = tempfile::tempdir().expect("tempdir");
        let outbox_path = dir.path().join("outbox.jsonl");

        let config = {
            let __cw_config_init_0_0 = Some(codewhale_config::LifecycleOutboxToml {
                path: Some(outbox_path.clone()),
                webhook_url: None,
                webhook_token: None,
            });
            let mut __cw_config_init_0_value: Config = Default::default();
            __cw_config_init_0_value.lifecycle_outbox = __cw_config_init_0_0;
            __cw_config_init_0_value
        };
        let options = TuiOptions {
            start_in_agent_mode: true,
            ..crate::tui::test_support::test_tui_options(dir.path())
        };
        let mut app = App::new(options, &config);
        assert!(app.lifecycle_outbox.is_enabled());
        let expected_workspace = app.workspace.display().to_string();

        app.runtime_turn_id = Some("turn-1".to_string());
        app.runtime_turn_status = Some("in_progress".to_string());
        app.is_loading = true;
        recover_stalled_runtime_turn(
            &mut app,
            "Turn stalled — no completion signal received",
            StatusToastLevel::Error,
        );

        // The outbox writer task drains asynchronously; wait for the line.
        let mut lines = Vec::new();
        for _ in 0..200 {
            if let Ok(text) = tokio::fs::read_to_string(&outbox_path).await {
                lines = text
                    .lines()
                    .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("json"))
                    .collect();
                if !lines.is_empty() {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        assert_eq!(lines.len(), 1, "expected one turn_stalled outbox line");
        let line = &lines[0];
        assert_eq!(line["event"], "turn_stalled");
        assert_eq!(line["kind"], "turn.stalled");
        assert_eq!(line["turn_id"], "turn-1");
        assert_eq!(line["schema_version"], 1);
        assert_eq!(line["seq"], 1);
        // Every payload carries the workspace for consumer-side routing.
        assert_eq!(
            line["payload"]["workspace"],
            serde_json::json!(expected_workspace)
        );
        // The stall message is engine-authored and safe, but still bounded
        // and never raw tool/environment content.
        let message = line["payload"]["message"].as_str().expect("message");
        assert!(message.contains("stalled"));
        assert!(
            message.chars().count() <= codewhale_hooks::OUTBOX_DETAIL_MAX_CHARS,
            "stall message must be bounded"
        );
    }

    /// A disabled outbox (config without a path) must make stall recovery
    /// behave exactly as before: the toast still lands, no file is written.
    #[tokio::test]
    async fn stalled_turn_without_outbox_config_writes_nothing() {
        let _lock = crate::test_support::lock_test_env();
        let dir = tempfile::tempdir().expect("tempdir");
        let options = TuiOptions {
            start_in_agent_mode: true,
            ..crate::tui::test_support::test_tui_options(dir.path())
        };
        let mut app = App::new(options, &Config::default());
        assert!(!app.lifecycle_outbox.is_enabled());

        app.runtime_turn_id = Some("turn-1".to_string());
        app.runtime_turn_status = Some("in_progress".to_string());
        app.is_loading = true;
        recover_stalled_runtime_turn(
            &mut app,
            "Turn stalled — no completion signal received",
            StatusToastLevel::Error,
        );

        // Recovery still clears the wedged turn state and posts the toast.
        assert!(app.runtime_turn_id.is_none());
        assert!(!app.is_loading);
        assert!(!app.status_toasts.is_empty());
        assert!(
            !dir.path().join("outbox.jsonl").exists(),
            "no outbox file must be created when the feature is off"
        );
    }
}

#[cfg(test)]
mod launch_resume_tests {
    use super::*;

    #[tokio::test]
    async fn unconfirmed_launch_does_not_publish_a_session_on_exit() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(dir.path()),
        );
        app.set_current_session_id(Some("requested".into()));
        app.pending_launch = Some(PendingLaunch {
            previous: None,
            requested: None,
        });
        let manager = SessionManager::new(dir.path().join("sessions")).unwrap();
        let (handle, actor) = persistence_actor::spawn_persistence_actor(manager);
        assert!(
            !super::super::session_shutdown::persist_settled_session_on_shutdown(&mut app, &handle)
                .unwrap()
        );
        assert!(handle.try_send(PersistRequest::Shutdown));
        actor.await.unwrap();
    }

    async fn next_launch_op(rx: &mut tokio::sync::mpsc::Receiver<Op>) -> Op {
        tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap()
    }

    async fn return_snapshot(rx: &mut tokio::sync::mpsc::Receiver<Op>, snapshot: SessionSnapshot) {
        let Op::GetSessionSnapshot { tx } = next_launch_op(rx).await else {
            panic!("expected a session read before any send");
        };
        tx.lock().unwrap().take().unwrap().send(snapshot).unwrap();
    }

    #[tokio::test]
    async fn rejected_launch_holds_draft_and_queue_until_an_exact_retry_acknowledgement() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(dir.path()),
        );
        let mut mock = codewhale_engine::core::engine::mock_engine_handle();
        let previous = SessionWriteOwner::control();
        let retained = SessionSnapshot {
            session_id: "startup".into(),
            source: previous.snapshot_source(),
            messages: Vec::new(),
            total_tokens: 0,
            model: app.model.clone(),
            model_provider: "deepseek".into(),
            model_provider_id: None,
            workspace: app.workspace.clone(),
            system_prompt: None,
            instruction_assembly: None,
            mode: app.mode.as_setting().to_string(),
            agent_preset: None,
        };
        app.set_current_session_id(Some("requested".into()));
        let original = app.session_sync_control();
        app.pending_launch = Some(PendingLaunch {
            previous: Some((retained.session_id.clone(), previous)),
            requested: None,
        });
        finish_or_hold_launch_reset(&mut app);
        app.input = "still my draft".into();
        app.cursor_position = 4;
        app.pending_paste_reference = Some("paste".into());
        app.queued_messages
            .push_back(QueuedMessage::new("later".into(), None));
        let queue = app.queued_messages.clone();

        let (rejected, ()) = tokio::join!(
            confirm_pending_launch(&mut app, &mock.handle, false),
            return_snapshot(&mut mock.rx_op, retained.clone()),
        );
        assert!(
            rejected
                .unwrap_err()
                .to_string()
                .contains("Engine kept session")
        );
        assert!(app.pending_launch.is_some());
        assert!(
            !send_queued_message_at_index_now(&mut app, &Config::default(), &mock.handle, 0)
                .await
                .unwrap()
        );
        assert!(mock.rx_op.try_recv().is_err());

        assert!(
            !send_next_queued_message_now(&mut app, &Config::default(), &mock.handle)
                .await
                .unwrap()
        );
        app.auto_submit_initial_input = true;
        submit_initial_input_if_ready(&mut app, &Config::default(), &mock.handle)
            .await
            .unwrap();
        assert!(app.auto_submit_initial_input);
        app.auto_submit_initial_input = false;
        app.remote_control
            .force_mirror_connected_for_tests("run_fixture", "turn_idle");
        let prompt = codewhale_app_server::remote_control::RemoteCommand::Prompt {
            turn_id: "turn_remote".to_string(),
            prompt: "do not queue this".to_string(),
        };
        app.remote_control.queue_remote_event_for_tests(
            codewhale_app_server::remote_control::RemoteEvent::Command {
                run_id: "run_fixture".to_string(),
                seq: 1,
                command: prompt.clone(),
            },
        );
        assert!(
            drain_remote_control_events(&mut app, &Config::default(), &mock.handle)
                .await
                .unwrap()
        );
        assert_eq!(
            app.remote_control.status(),
            codewhale_app_server::remote_control::Status::Connected
        );
        assert!(
            !app.remote_control
                .active_turn_matches("run_fixture", "turn_remote")
        );
        assert_eq!(app.input, "still my draft");
        assert_eq!(app.queued_messages, queue);
        assert!(app.queued_draft.is_none());
        assert!(mock.rx_op.try_recv().is_err());

        let foreign = SessionSnapshot {
            source: SessionWriteOwner::control().snapshot_source(),
            ..retained.clone()
        };
        let (stale, ()) = tokio::join!(
            confirm_pending_launch(&mut app, &mock.handle, true),
            return_snapshot(&mut mock.rx_op, foreign),
        );
        assert!(stale.unwrap_err().to_string().contains("does not match"));
        assert!(mock.rx_op.try_recv().is_err());
        for accept in [false, true] {
            let (result, ()) = tokio::join!(
                confirm_pending_launch(&mut app, &mock.handle, true),
                async {
                    return_snapshot(&mut mock.rx_op, retained.clone()).await;
                    let Op::SyncSession {
                        expected,
                        session_id,
                        control,
                        ..
                    } = next_launch_op(&mut mock.rx_op).await
                    else {
                        panic!("retry must compare and switch before accepting input");
                    };
                    assert_eq!(expected.as_deref(), Some(&retained));
                    assert_eq!(session_id.as_deref(), Some("requested"));
                    assert_ne!(control, original);
                    let mut reply = retained.clone();
                    if accept {
                        reply.session_id = session_id.unwrap();
                        reply.source = SessionWriteOwner::Control(control).snapshot_source();
                    }
                    return_snapshot(&mut mock.rx_op, reply).await;
                },
            );
            assert_eq!(result.is_ok(), accept);
            assert_eq!(app.pending_launch.is_none(), accept);
            assert_eq!(app.input, "still my draft");
            assert_eq!(app.cursor_position, 4);
            assert_eq!(app.pending_paste_reference.as_deref(), Some("paste"));
            assert_eq!(app.queued_messages, queue);
            assert!(mock.rx_op.try_recv().is_err());
        }
        assert!(
            !app.remote_control
                .claim_command("run_fixture", 1, &prompt)
                .unwrap()
        );
        assert!(app.queued_draft.is_none());
    }

    /// A recent-work row that vanished behind the card must leave the card
    /// up with a status — never strand the user on an empty stage.
    #[test]
    fn resume_missing_session_leaves_the_card_up_with_a_status() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(dir.path()),
            &Config::default(),
        );
        app.launch.visible = true;
        let result = resume_launch_session(&mut app, "no-such-session-000000");
        assert!(result.action.is_none(), "nothing to load");
        assert!(app.launch.visible, "the card stays up");
        let status = app.launch.status.as_deref().expect("a status");
        assert!(
            status.contains("Resume failed"),
            "the status says why: {status}"
        );
    }

    /// U1 / #6566: a keyless first message goes back into the composer, leaves
    /// one durable transcript line, opens the provider picker, and a later
    /// routine acknowledgement ("Auto-compaction enabled") does not wipe the
    /// error from the footer.
    #[test]
    fn keyless_submit_leaves_a_durable_recovery_that_config_acks_cannot_erase() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(dir.path()),
            &Config::default(),
        );
        app.startup_route_configured = false;
        app.route_was_in_use = false;
        app.api_key_env_only = false;
        let cells_before = app.history.len();
        keep_unsent_message_for_connect(
            &mut app,
            crate::tui::app::QueuedMessage::new("hello".to_string(), None),
            "DeepSeek API key not found",
        );
        assert_eq!(app.input, "hello", "the unsent message is not lost");
        assert_eq!(app.history.len(), cells_before + 1);
        let Some(HistoryCell::Notice(notice)) = app.history.last() else {
            panic!("keyless submit must leave a transcript notice");
        };
        let content = notice.source_text();
        assert!(content.starts_with("No model is connected"), "{content}");
        // A new user never chose DeepSeek; the line must not blame its key.
        assert!(!content.contains("DeepSeek"), "{content}");
        assert_eq!(app.onboarding, OnboardingState::Provider);
        assert!(app.onboarding_needs_api_key);

        app.show_command_result(
            "Make room automatically: on".to_string(),
            StatusToastLevel::Info,
        );
        let shown = app
            .active_status_toast(crate::tui::underwater::ShellPhase::Idle)
            .expect("footer notice");
        assert_eq!(shown.level, StatusToastLevel::Error);
        assert!(shown.text.contains("Message not sent"), "{}", shown.text);
        assert!(!shown.text.contains("DeepSeek"), "{}", shown.text);
    }

    /// A returning user's line names the command that saves the missing key,
    /// and Esc from the picker it opens returns to the composer with the
    /// message still there, not to the welcome screen.
    #[test]
    fn keyless_submit_names_the_key_and_esc_returns_to_the_composer() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(dir.path()),
            &Config::default(),
        );
        app.onboarding = OnboardingState::None;
        app.onboarding_missing_key_recovery = false;
        app.onboarding_had_provider_step = false;
        app.startup_route_configured = true;
        keep_unsent_message_for_connect(
            &mut app,
            crate::tui::app::QueuedMessage::new("hello".to_string(), None),
            "DeepSeek API key not found.\n\n 1. Get a key:  https://platform.deepseek.com/api_keys\n 2. Save it (works in every folder, no OS prompts):\n        codewhale auth set --provider deepseek\n\n Alternatives:\n   • export DEEPSEEK_API_KEY=<your-key>. Failed to configure provider route deepseek / deepseek-flash.",
        );
        let Some(HistoryCell::Notice(notice)) = app.history.last() else {
            panic!("keyless submit must leave a transcript notice");
        };
        let content = notice.source_text();
        assert!(
            content.contains("codewhale auth set --provider deepseek"),
            "{content}"
        );
        assert!(content.contains("/connect"), "{content}");
        // The footer keeps the full help page; the transcript keeps two facts.
        assert!(!content.contains("Alternatives"), "{content}");
        assert!(!content.contains("Failed to configure"), "{content}");
        assert!(app.onboarding_missing_key_recovery);
        assert!(app.onboarding_recovers_configured_route());

        back_from_provider_onboarding(&mut app);
        assert_eq!(app.onboarding, OnboardingState::None);
        assert!(app.onboarding_needs_api_key);
        assert_eq!(app.input, "hello");
    }

    fn unconnected_home() -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(dir.path()),
            &Config::default(),
        );
        app.onboarding = OnboardingState::None;
        app.onboarding_needs_api_key = true;
        app.onboarding_missing_key_recovery = false;
        app.onboarding_had_provider_step = false;
        app.startup_route_configured = false;
        app.route_was_in_use = false;
        app.api_key_env_only = false;
        app.launch.visible = true;
        app.launch.return_to_session = false;
        (dir, app)
    }

    #[test]
    fn a_first_message_waits_for_a_connection_and_esc_returns_home_with_it() {
        let (_dir, mut app) = unconnected_home();
        let cells = app.history.len();
        app.input = "explain this folder".to_string();
        app.launch.dissolve_card(app.ambient_clock_ms);

        assert!(hold_message_for_connection(&mut app, &Config::default()));
        assert_eq!(app.onboarding, OnboardingState::Provider);
        assert!(!app.onboarding_recovers_configured_route());
        assert_eq!(app.input, "explain this folder");
        assert_eq!(app.history.len(), cells);
        assert!(app.launch.visible);
        assert!(app.current_session_id.is_none());
        assert!(
            app.setup_notice()
                .is_some_and(|notice| notice.text.contains("Your message is saved")),
            "{:?}",
            app.setup_notice()
        );

        back_from_provider_onboarding(&mut app);
        assert_eq!(app.onboarding, OnboardingState::None);
        assert_eq!(app.input, "explain this folder");
        assert!(app.launch.visible);
        assert_eq!(app.launch.dissolve_started_ms, None);
    }

    #[test]
    fn local_input_offline_use_and_a_chosen_route_are_never_held() {
        let config = Config::default();
        for input in ["", "/settings", "!pwd"] {
            let (_dir, mut app) = unconnected_home();
            app.input = input.to_string();
            assert!(!hold_message_for_connection(&mut app, &config), "{input}");
        }
        let changes: [fn(&mut App); 7] = [
            |app| app.offline_mode = true,
            |app| app.startup_route_configured = true,
            |app| app.route_was_in_use = true,
            |app| app.api_key_env_only = true,
            |app| app.onboarding_needs_api_key = false,
            |app| app.launch.return_to_session = true,
            |app| app.launch.visible = false,
        ];
        for change in changes {
            let (_dir, mut app) = unconnected_home();
            app.input = "explain this folder".to_string();
            change(&mut app);
            assert!(!hold_message_for_connection(&mut app, &config));
            assert_eq!(app.onboarding, OnboardingState::None);
        }
    }

    #[test]
    fn closing_setup_keeps_a_conversation_that_has_started() {
        let (_dir, mut app) = unconnected_home();
        app.launch.visible = false;
        app.setup_opened_from_home = true;
        app.add_message(HistoryCell::User {
            content: "first turn".into(),
        });
        return_home_after_setup(&mut app);
        assert!(!app.launch.visible);
    }

    #[test]
    fn new_session_owns_input_and_hits_before_departing_home_ink_settles() {
        let area = ratatui::layout::Rect::new(0, 0, 106, 39);
        for reduced in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut app = App::new(
                crate::tui::test_support::test_tui_options(dir.path()),
                &Config::default(),
            );
            app.fancy_animations = true;
            app.low_motion = reduced;
            app.onboarding = crate::tui::app::OnboardingState::None;
            app.launch.visible = true;
            app.launch.saved_sessions = 1;
            app.ui_locale = codewhale_localization::Locale::En;
            app.ambient_clock_ms = 500;
            crate::tui::underwater::refresh_launch_row_hitboxes(&mut app, area);
            assert!(!app.launch.row_hitboxes.is_empty());
            let result = begin_launch_session(&mut app, None);
            assert!(matches!(result.action, Some(AppAction::SyncSession { .. })));
            assert!(app.current_session_id.is_some());
            assert!(!app.launch.visible);
            assert!(app.launch.row_hitboxes.is_empty());
            assert!(!app.launch.card_paintable(500, !reduced));
            app.insert_str("new draft");
            assert_eq!(app.input, "new draft");
            let lines = |app: &App| crate::tui::underwater::empty_state_lines(app, area);
            let visible = |lines: &[ratatui::text::Line<'_>]| {
                lines
                    .iter()
                    .any(|line| line.to_string().contains("New session"))
            };
            let initial = lines(&app);
            assert_eq!(visible(&initial), !reduced);
            assert_eq!(
                crate::tui::underwater::launch_motion_active(&app, false, true),
                !reduced
            );
            app.ambient_clock_ms += 120;
            let midpoint = lines(&app);
            assert_eq!(visible(&midpoint), !reduced);
            if !reduced {
                assert_ne!(initial, midpoint);
            }
            app.add_message(crate::tui::history::HistoryCell::User {
                content: "first turn".into(),
            });
            assert!(!crate::tui::widgets::should_render_empty_state(&app));
            assert!(!crate::tui::underwater::launch_motion_active(
                &app, false, true
            ));
            app.ambient_clock_ms += 120;
            assert!(!visible(&lines(&app)));
            assert!(
                !app.launch
                    .session_handoff_active(app.ambient_clock_ms, !reduced)
            );
        }
    }
}

enum FreshSessionPhase {
    Inspecting(tokio::sync::oneshot::Receiver<codewhale_engine::core::ops::SessionSnapshot>),
    Syncing(tokio::sync::oneshot::Receiver<codewhale_engine::core::ops::SessionSnapshot>),
    Acknowledged,
    Uncertain,
}

pub(crate) struct PendingFreshSession {
    id: String,
    control: codewhale_engine::core::ops::SessionControlId,
    previous_id: Option<String>,
    ui_id: Option<String>,
    previous_source: Option<codewhale_engine::core::ops::SessionSnapshotSource>,
    provider_identity: codewhale_runtime::config::ProviderIdentity,
    model: String,
    pub(super) target_model: String,
    pub(super) target_route: Option<Box<codewhale_engine::route_runtime::ValidatedRuntimeRoute>>,
    workspace: PathBuf,
    mode: AppMode,
    agent_preset: Option<String>,
    session_role: Option<codewhale_engine::session_roles::SessionRole>,
    queue_transition: Option<OfflineQueueTransition>,
    write_receipt: codewhale_engine::session_manager::SessionWriteReceipt,
    input: String,
    input_cursor: usize,
    paste_reference: Option<String>,
    oversized_paste: Option<String>,
    skill: Option<String>,
    skill_provenance: Option<codewhale_skills::SkillProvenance>,
    queued: VecDeque<QueuedMessage>,
    queued_draft: Option<QueuedMessage>,
    pub(crate) draft: Option<String>,
    phase: FreshSessionPhase,
    started: Instant,
    deadline_reported: bool,
}

pub(crate) fn begin_fresh_session(
    app: &mut App,
    engine: &EngineHandle,
    sync: codewhale_command_contract::facets::SessionSyncPayload,
    force: bool,
    draft: Option<String>,
    session_role: Option<codewhale_engine::session_roles::SessionRole>,
) -> Result<(), String> {
    let keeps_draft = draft.as_deref() == Some(app.input.as_str());
    if crate::tui::thread_session::start_another(app, keeps_draft) {
        return Ok(());
    }
    if app.session_transition_blocked() || app.remote_control.runtime_chat_blocks_local_dispatch() {
        return Err("Cannot start a new session while the current session is busy.".to_string());
    }
    if !force
        && ((!keeps_draft && !app.input.trim().is_empty())
            || !app.queued_messages.is_empty()
            || app.queued_draft.is_some())
    {
        return Err(
            "Cannot start a new session with pending input. Use /new --force to discard it."
                .to_string(),
        );
    }
    let agent_preset = sync.agent_preset.clone();
    let id = sync
        .session_id
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "The new session request has no session ID.".to_string())?;
    if !sync.messages.is_empty()
        || sync.system_prompt.is_some()
        || sync.model != app.model
        || sync.workspace != app.workspace
        || crate::commands::from_command_mode(sync.mode) != app.mode
    {
        return Err("The new session request no longer matches the active route.".to_string());
    }
    let provider_identity = app.admitted_provider_identity()?.clone();
    let queue_transition = prepare_offline_queue_transition(app, &id)?;
    let write_receipt = prepare_fresh_session_write(&id)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    engine
        .try_send(Op::GetSessionSnapshot {
            tx: Arc::new(std::sync::Mutex::new(Some(tx))),
        })
        .map_err(|error| format!("Could not inspect the Engine session: {error}"))?;
    app.pending_fresh_session = Some(PendingFreshSession {
        id,
        control: codewhale_engine::core::ops::SessionControlId::new(),
        previous_id: app.current_session_id.clone(),
        ui_id: app.current_session_id.clone(),
        previous_source: None,
        provider_identity,
        model: app.model.clone(),
        target_model: app.model.clone(),
        target_route: None,
        workspace: app.workspace.clone(),
        mode: app.mode,
        agent_preset,
        session_role,
        queue_transition,
        write_receipt,
        input: app.input.clone(),
        input_cursor: app.cursor_position,
        paste_reference: app.pending_paste_reference.clone(),
        oversized_paste: app.oversized_paste_full_text.clone(),
        skill: app.active_skill.clone(),
        skill_provenance: app.active_skill_provenance.clone(),
        queued: app.queued_messages.clone(),
        queued_draft: app.queued_draft.clone(),
        draft,
        phase: FreshSessionPhase::Inspecting(rx),
        started: Instant::now(),
        deadline_reported: false,
    });
    app.show_command_result(
        "Starting a new session; waiting for Engine confirmation.".to_string(),
        StatusToastLevel::Info,
    );
    app.needs_redraw = true;
    Ok(())
}

pub(crate) fn poll_fresh_session(app: &mut App, engine: &EngineHandle) -> bool {
    let Some(mut pending) = app.pending_fresh_session.take() else {
        return false;
    };
    let result = match &mut pending.phase {
        FreshSessionPhase::Inspecting(receiver) | FreshSessionPhase::Syncing(receiver) => {
            receiver.try_recv()
        }
        FreshSessionPhase::Acknowledged => {
            return commit_fresh_session(app, pending);
        }
        FreshSessionPhase::Uncertain => {
            app.pending_fresh_session = Some(pending);
            return false;
        }
    };
    match result {
        Ok(snapshot) if matches!(pending.phase, FreshSessionPhase::Inspecting(_)) => {
            if app.current_session_id != pending.ui_id
                || app.model != pending.model
                || app.workspace != pending.workspace
                || app.mode != pending.mode
                || pending
                    .previous_id
                    .as_deref()
                    .is_some_and(|id| id != snapshot.session_id)
                || app.admitted_provider_identity().ok() != Some(&pending.provider_identity)
                || snapshot.model_provider != pending.provider_identity.persisted_kind()
                || snapshot.model_provider_id.as_deref() != pending.provider_identity.persisted_id()
                || snapshot.model != pending.model
                || snapshot.mode != pending.mode.as_setting()
                || snapshot.workspace != pending.workspace
                || (app.session_write_owner.is_some()
                    && !app.owns_session_projection(snapshot.source.as_ref()))
            {
                surface_session_load_failure(
                    app,
                    format!(
                        "New session was not requested: the Engine is running session {} and the current UI is not its acknowledged projection.",
                        snapshot.session_id
                    ),
                );
                return false;
            }
            pending.previous_id = Some(snapshot.session_id.clone());
            pending.previous_source = snapshot.source.clone();
            let first = engine.tx_op.clone().try_reserve_owned();
            let second = engine.tx_op.clone().try_reserve_owned();
            let (Ok(first), Ok(second)) = (first, second) else {
                surface_session_load_failure(app, "New session was not requested: the Engine mailbox is unavailable; retry when it is ready.".to_string());
                return false;
            };
            let (tx, rx) = tokio::sync::oneshot::channel();
            engine.send_reserved_op(
                first,
                Op::SyncSession {
                    fresh_route: pending.target_route.as_deref().map(|route| {
                        let compaction = app.compaction_config_for_route(
                            route.identity.provider,
                            &route.model,
                            codewhale_engine::route_budget::known_route_limits(
                                route.candidate.limits(),
                            ),
                            Some(route.context_window),
                        );
                        Box::new((route.clone(), compaction))
                    }),
                    expected: Some(Box::new(snapshot)),
                    control: pending.control.clone(),
                    session_id: Some(pending.id.clone()),
                    messages: Vec::new(),
                    system_prompt: None,
                    system_prompt_override: false,
                    model: pending.target_model.clone(),
                    workspace: pending.workspace.clone(),
                    mode: pending.mode,
                    agent_preset: pending.agent_preset.clone(),
                    session_role: pending.session_role.clone(),
                },
            );
            engine.send_reserved_op(
                second,
                Op::GetSessionSnapshot {
                    tx: Arc::new(std::sync::Mutex::new(Some(tx))),
                },
            );
            pending.phase = FreshSessionPhase::Syncing(rx);
        }
        Ok(snapshot) => {
            if fresh_session_ack_matches(
                &pending,
                &snapshot.session_id,
                snapshot.source.as_ref(),
                &snapshot.workspace,
                &snapshot.model,
            ) {
                pending.phase = FreshSessionPhase::Acknowledged;
                return commit_fresh_session(app, pending);
            }
            if pending.previous_id.as_deref() == Some(snapshot.session_id.as_str())
                && pending.previous_source == snapshot.source
            {
                surface_session_load_failure(
                    app,
                    kept_session_notice(&pending.id, &snapshot.session_id),
                );
                return false;
            }
            pending.phase = FreshSessionPhase::Uncertain;
            pending.draft = None;
            surface_session_load_failure(app, "New session acknowledgement did not match the requested Engine transition; input is preserved and sending remains blocked.".to_string());
        }
        Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
            if matches!(pending.phase, FreshSessionPhase::Inspecting(_)) {
                surface_session_load_failure(app, "The Engine dropped session inspection; no new session was requested and the current input is preserved.".to_string());
                return false;
            }
            pending.phase = FreshSessionPhase::Uncertain;
            pending.draft = None;
            surface_session_load_failure(app, "The Engine dropped the new-session acknowledgement; input is preserved and the transition remains unresolved.".to_string());
        }
        Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {}
    }
    if !pending.deadline_reported
        && pending.started.elapsed() >= super::event_loop::LAUNCH_SESSION_SYNC_WAIT
    {
        if matches!(pending.phase, FreshSessionPhase::Inspecting(_)) {
            surface_session_load_failure(app, "Session inspection timed out; no new session was requested and the current input is preserved.".to_string());
            return false;
        }
        pending.deadline_reported = true;
        app.show_command_result("The new session is still awaiting Engine confirmation. The current draft and transcript are preserved; sending is paused.".to_string(), StatusToastLevel::Warning);
        app.needs_redraw = true;
    }
    app.pending_fresh_session = Some(pending);
    false
}

fn fresh_session_ack_matches(
    pending: &PendingFreshSession,
    id: &str,
    source: Option<&codewhale_engine::core::ops::SessionSnapshotSource>,
    workspace: &Path,
    model: &str,
) -> bool {
    matches!(
        pending.phase,
        FreshSessionPhase::Syncing(_) | FreshSessionPhase::Acknowledged
    ) && id == pending.id
        && source
            == Some(
                &codewhale_engine::core::ops::SessionSnapshotSource::control(
                    pending.control.clone(),
                ),
            )
        && workspace == pending.workspace.as_path()
        && model == pending.target_model.as_str()
}

pub(crate) fn acknowledge_fresh_session(
    app: &mut App,
    id: &str,
    source: Option<&codewhale_engine::core::ops::SessionSnapshotSource>,
    workspace: &Path,
    model: &str,
) -> bool {
    if app.pending_fresh_session.as_ref().is_some_and(|pending| {
        matches!(pending.phase, FreshSessionPhase::Acknowledged)
            && !fresh_session_ack_matches(pending, id, source, workspace, model)
    }) {
        if let Some(pending) = app.pending_fresh_session.as_mut() {
            pending.phase = FreshSessionPhase::Uncertain;
            pending.draft = None;
        }
        surface_session_load_failure(app, "Another Engine session update superseded the confirmed transition; input is preserved and sending remains blocked.".to_string());
        return false;
    }
    if app
        .pending_fresh_session
        .as_ref()
        .is_some_and(|pending| fresh_session_ack_matches(pending, id, source, workspace, model))
    {
        let mut pending = app
            .pending_fresh_session
            .take()
            .expect("matched pending transition");
        pending.phase = FreshSessionPhase::Acknowledged;
        return commit_fresh_session(app, pending);
    }
    false
}

fn commit_fresh_session(app: &mut App, mut pending: PendingFreshSession) -> bool {
    if app.current_session_id != pending.ui_id
        || app.model != pending.model
        || app.workspace != pending.workspace
        || app.mode != pending.mode
        || app.admitted_provider_identity().ok() != Some(&pending.provider_identity)
    {
        pending.phase = FreshSessionPhase::Uncertain;
        pending.draft = None;
        surface_session_load_failure(app, "The UI changed while the Engine confirmed a new session; input is preserved and the transition remains unresolved.".to_string());
        app.pending_fresh_session = Some(pending);
        return false;
    }
    let preserve_input = pending.draft.as_deref() == Some(app.input.as_str())
        || app.input != pending.input
        || app.cursor_position != pending.input_cursor
        || app.pending_paste_reference != pending.paste_reference
        || app.oversized_paste_full_text != pending.oversized_paste
        || app.active_skill != pending.skill
        || app.active_skill_provenance != pending.skill_provenance
        || app.paste_burst.is_active();
    let preserve_queue =
        app.queued_messages != pending.queued || app.queued_draft != pending.queued_draft;
    let composer = std::mem::take(&mut app.composer);
    let queued = app.queued_messages.clone();
    let queued_draft = app.queued_draft.take();
    let queued_draft_was_held = std::mem::take(&mut app.queued_draft_was_held);
    if !crate::commands::groups::core::reset_conversation_state(app) {
        app.composer = composer;
        app.queued_draft = queued_draft;
        app.queued_draft_was_held = queued_draft_was_held;
        app.show_command_result("The Engine confirmed the new session; waiting for Work state before updating the UI. Input is preserved.".to_string(), StatusToastLevel::Info);
        app.pending_fresh_session = Some(pending);
        return false;
    }
    install_offline_queue_transition(app, pending.queue_transition.take());
    app.composer = composer;
    if !preserve_input {
        app.clear_input();
    }
    if preserve_queue {
        app.queued_messages = queued;
        for message in &mut app.queued_messages {
            message.history_echoed = false;
        }
        app.held_restored_queue = app.queued_messages.len();
        app.queued_draft_was_held = queued_draft.is_some();
        app.queued_draft = queued_draft;
    }
    app.session_artifacts.clear();
    app.session_context_references.clear();
    app.tool_evidence.clear();
    app.set_current_session_id(Some(pending.id.clone()));
    if let Some(route) = pending.target_route {
        app.set_model_selection(pending.target_model);
        app.set_active_route_resolution(
            route.candidate.endpoint().base_url.clone(),
            route.candidate.limits(),
            route.context_window,
        );
        app.update_model_compaction_budget();
    }
    app.install_conversation_mode(pending.agent_preset.clone(), None);
    app.install_session_role(pending.session_role.clone());
    if let Some(draft) = pending.draft.take().filter(|_| !preserve_input) {
        app.input = draft;
        app.cursor_position = app.input.chars().count();
        app.line_began_with_slash = false;
    }
    app.session_write_receipt = Some(pending.write_receipt);
    app.session_write_owner =
        Some(codewhale_engine::session_manager::SessionWriteOwner::Control(pending.control));
    app.current_session_metadata = None;
    app.session_title = Some(codewhale_engine::session_manager::DEFAULT_SESSION_TITLE.to_string());
    app.window_title = None;
    app.composer_color = None;
    app.fleet_coordination_mode = false;
    app.fleet_board.clear();
    app.scroll_to_bottom();
    let message = format!(
        "Started new session {} (New Session). Previous sessions remain available via /resume.",
        codewhale_engine::session_manager::truncate_id(&pending.id)
    );
    app.add_message(HistoryCell::System {
        content: message.clone(),
    });
    app.show_command_result(message, StatusToastLevel::Success);
    app.refresh_agent_approved_plugins_notice();
    app.needs_redraw = true;
    true
}

#[cfg(test)]
mod loaded_session_visibility_tests {
    use super::*;
    use codewhale_engine::session_manager::{
        SessionWriteOwner, create_saved_session_with_id_and_mode,
    };
    use codewhale_models::{ContentBlock, Message, Role};

    #[test]
    fn resuming_an_exec_session_promotes_it_and_keeps_the_write_receipt_current() {
        let _lock = crate::test_support::lock_test_env();
        let dir = tempfile::tempdir().expect("tempdir");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let manager = SessionManager::default_location().expect("manager");
        let messages = vec![Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "scripted prompt".to_string(),
                cache_control: None,
            }],
        }];
        let mut saved = create_saved_session_with_id_and_mode(
            "exec-hidden-ui".to_string(),
            &messages,
            "deepseek-chat",
            &workspace,
            8,
            None,
            Some("exec"),
        );
        saved.metadata.id = "exec-hidden-ui".to_string();
        manager.save_session(&saved).expect("save exec session");

        let (recovery, lease) = manager
            .attach_session_by_prefix("exec-hidden-ui")
            .expect("attach hidden session");
        let session = recovery.session;
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(&workspace),
            &Config::default(),
        );
        app.set_current_session_id(Some(session.metadata.id.clone()));
        app.session_write_receipt = session.write_receipt.clone();
        app.session_write_owner = session
            .write_receipt
            .as_ref()
            .map(|_| SessionWriteOwner::control());
        install_loaded_session_metadata(&mut app, session.metadata.clone());

        assert_eq!(
            app.current_session_metadata
                .as_ref()
                .and_then(|metadata| metadata.mode.as_deref()),
            Some("agent")
        );
        let promoted = manager.load_session("exec-hidden-ui").expect("reload");
        assert_eq!(promoted.metadata.mode.as_deref(), Some("agent"));

        let mut snapshot = build_session_snapshot(&mut app, &manager).expect("snapshot");
        snapshot
            .capture_publication(SessionWriteOwner::control())
            .expect("refreshed receipt accepted");
        manager
            .publish_session_preserving_lifecycle(&snapshot)
            .expect("autosave after interactive resume");
        drop(lease);

        let visible: Vec<String> = codewhale_engine::visible_sessions(&manager)
            .expect("visible")
            .into_iter()
            .map(|session| session.id)
            .collect();
        assert!(
            visible.contains(&"exec-hidden-ui".to_string()),
            "{visible:?}"
        );
        codewhale_engine::session_manager::set_live_session(None);
    }
}
