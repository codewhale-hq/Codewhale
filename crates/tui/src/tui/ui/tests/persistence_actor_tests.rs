//! Session-save health notices driven by the real persistence actor.
use super::*;

#[tokio::test]
async fn successful_completed_commit_retires_skipped_snapshot_notice() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let sessions_dir = tmp.path().join("sessions");
    let manager = SessionManager::new(sessions_dir).expect("manager");
    let mut session = codewhale_engine::session_manager::create_saved_session_with_mode(
        &[],
        "deepseek-v4-pro",
        tmp.path(),
        0,
        None,
        Some("agent"),
    );
    session.write_receipt = Some(
        manager
            .expect_absent_session(&session.metadata.id)
            .expect("native fresh source"),
    );
    session
        .capture_publication(codewhale_engine::session_manager::SessionWriteOwner::control())
        .expect("native producer");
    let session_id = session.metadata.id.clone();
    let (handle, task) = persistence_actor::spawn_persistence_actor(manager);
    let mut app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options(std::path::PathBuf::from(".")),
    );
    app.status_toasts.clear();
    let mut seen = 0;

    let reason = "Engine session snapshot timed out after 2000 ms";
    handle.record_skipped_session_save(&session_id, reason);
    crate::tui::ui::surface_session_save_health(
        &mut app,
        Some(handle.session_save_health()),
        &mut seen,
    );
    assert_eq!(app.status_toasts.len(), 1, "the skipped save is surfaced");
    assert!(
        app.status_toasts[0].text.contains(reason),
        "{:?}",
        app.status_toasts
    );

    handle.try_send(PersistRequest::CompletedCommit { session });
    let (reply, receiver) = tokio::sync::oneshot::channel();
    handle.try_send(PersistRequest::FlushAndReport { reply });
    receiver.await.expect("flush");
    assert_eq!(handle.session_save_health().failing, None);
    crate::tui::ui::surface_session_save_health(
        &mut app,
        Some(handle.session_save_health()),
        &mut seen,
    );
    assert!(
        app.status_toasts.is_empty(),
        "the successful save retires the notice"
    );

    handle.try_send(PersistRequest::Shutdown);
    task.await.expect("persistence actor join");
}
