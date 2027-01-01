use super::session_state::prepare_session_publication;
use super::*;
use codewhale_engine::housekeeping::Housekeeping;
use codewhale_engine::session_manager::{SavedSession, is_empty_auto_created_session};

const EXIT_HOUSEKEEPING: Duration = Duration::from_millis(250);

pub(super) fn turn_unsettled_for_shutdown(app: &App) -> bool {
    app.is_loading || app.dispatch_in_flight || app.suppress_stream_events_until_turn_complete
}

pub(super) fn is_unsaved_empty_session(
    app: &App,
    manager: &SessionManager,
    session: &SavedSession,
) -> bool {
    app.input.trim().is_empty() && is_empty_reset_snapshot(app, manager, session)
}

pub(super) fn is_empty_reset_snapshot(
    app: &App,
    manager: &SessionManager,
    session: &SavedSession,
) -> bool {
    let metadata = &session.metadata;
    is_empty_auto_created_session(metadata)
        && metadata.parent_session_id.is_none()
        && session
            .journal
            .as_ref()
            .is_none_or(|journal| journal.entries.is_empty())
        && session
            .work_state
            .as_ref()
            .is_none_or(|work| work.is_empty())
        && session.context_references.is_empty()
        && session.artifacts.is_empty()
        && session.window_title.is_none()
        && session.composer_color.is_none()
        && session.session_role.is_none()
        && !session.fleet_coordination_mode
        && app.goal.objective.is_none()
        && app.queued_messages.is_empty()
        && app.queued_draft.is_none()
        && !app
            .runtime_services
            .work
            .as_ref()
            .is_some_and(|work| work.has_pending_publish())
        && !manager.session_has_checkpoint(&metadata.id)
        && !manager
            .sessions_dir()
            .join(format!("{}.json", metadata.id))
            .exists()
}

pub(super) fn persist_settled_session_on_shutdown(
    app: &mut App,
    handle: &persistence_actor::PersistActorHandle,
) -> Result<bool, String> {
    if turn_unsettled_for_shutdown(app)
        || app.current_session_id.is_none()
        || (app.pending_launch.is_some() || app.cloud_thread.is_some())
    {
        return Ok(false);
    }
    let manager = SessionManager::default_location().map_err(|error| error.to_string())?;
    let session = build_session_snapshot(app, &manager)?;
    if is_unsaved_empty_session(app, &manager, &session) {
        return Ok(false);
    }
    let mut request = PersistRequest::SessionSnapshot(session);
    prepare_session_publication(app, &mut request)?;
    if !handle.try_send(request) {
        return Err("persistence actor is unavailable during shutdown".into());
    }
    Ok(true)
}

pub(super) async fn retire_own_store(
    app: &App,
    store: codewhale_engine::runtime_threads::RuntimeStoreBinding,
) {
    let Ok(manager) = SessionManager::default_location() else {
        return;
    };
    let bound = app.current_session_metadata.as_ref().is_some_and(|saved| {
        saved.runtime_store.as_ref() == Some(&store) && manager.session_document_exists(&saved.id)
    });
    if bound {
        return;
    }
    let housekeeping = Housekeeping::default();
    let manager = manager.with_housekeeping(housekeeping.clone());
    let mut retire = tokio::task::spawn_blocking(move || {
        codewhale_engine::session_reconcile::retire_unbound_store(
            &manager,
            &store.data_dir,
            "host exited without binding its store",
        );
    });
    if tokio::time::timeout(EXIT_HOUSEKEEPING, &mut retire)
        .await
        .is_err()
    {
        housekeeping.stop();
        let _ = retire.await;
    }
}

#[cfg(test)]
#[path = "tests/empty_sessions.rs"]
mod tests;
