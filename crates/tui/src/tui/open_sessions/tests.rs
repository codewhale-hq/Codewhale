use super::*;

fn store(home: &Path) -> OpenSessions {
    OpenSessions::at(
        Some(home.join("open_sessions.json")),
        AgentViewMarks::default(),
    )
}

#[test]
fn open_order_close_and_reopen_survive_a_reload() {
    let home = tempfile::tempdir().expect("home");
    let mut sessions = store(home.path());
    for id in ["a", "b", "c"] {
        sessions.open(id);
    }
    assert!(sessions.swap("c", "b"));
    sessions.close("a");
    sessions.close("c");

    let mut reloaded = store(home.path());
    assert_eq!(reloaded.stored.open, ["b"]);
    assert_eq!(reloaded.reopen_last(|_| true).as_deref(), Some("c"));
    assert_eq!(reloaded.reopen_last(|_| true).as_deref(), Some("a"));
    assert_eq!(reloaded.stored.open, ["a", "c", "b"]);
    assert_eq!(reloaded.reopen_last(|_| true), None);
}

#[test]
fn reopen_skips_sessions_that_no_longer_exist() {
    let mut sessions = OpenSessions::default();
    sessions.open("kept");
    sessions.open("deleted");
    sessions.close("kept");
    sessions.close("deleted");

    assert_eq!(
        sessions.reopen_last(|id| id == "kept").as_deref(),
        Some("kept")
    );
}

#[test]
fn a_closed_current_session_stays_closed_when_the_list_opens_again() {
    let home = tempfile::tempdir().expect("home");
    let mut sessions = store(home.path());
    sessions.set_current(Some("running"));
    assert!(sessions.is_open("running"));
    sessions.close("running");

    let mut reloaded = store(home.path());
    reloaded.set_current(Some("running"));
    assert!(!reloaded.is_open("running"));
    reloaded.switched(Some("running"), Some("next"));
    assert!(!reloaded.is_open("running"));
    assert!(reloaded.is_open("next"));
}

#[test]
fn two_windows_keep_each_others_open_sessions() {
    let home = tempfile::tempdir().expect("home");
    let mut first = store(home.path());
    let mut second = store(home.path());
    first.open("first");
    second.open("second");
    first.close("unrelated");

    assert!(first.is_open("first") && first.is_open("second"));
}

#[test]
fn unread_needs_a_change_after_the_session_was_last_seen() {
    let mut marks = AgentViewMarks::default();
    marks.mark_id_seen(&board_id("a"), 100);
    let mut sessions = OpenSessions::at(None, marks);

    assert!(!sessions.is_unread("a", 100));
    assert!(sessions.is_unread("a", 101));
    assert!(!sessions.is_unread("never-seen", 500));
    sessions.set_current(Some("a"));
    assert!(!sessions.is_unread("a", 101));
}

#[test]
fn an_invalid_store_reads_as_empty() {
    let home = tempfile::tempdir().expect("home");
    std::fs::write(home.path().join("open_sessions.json"), "not json").expect("write");
    assert_eq!(store(home.path()).stored, StoredSessions::default());
}

#[test]
fn a_compacted_session_still_counts_as_saved() {
    let _lock = crate::test_support::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path().as_os_str());
    let manager = SessionManager::default_location().unwrap();
    let mut session = codewhale_engine::session_manager::create_saved_session_with_id_and_mode(
        "compacted".to_string(),
        &[],
        "model-a",
        home.path(),
        0,
        None,
        None,
    );
    session.metadata.archived = true;
    manager.save_session(&session).unwrap();
    let report = manager
        .compact_sessions(
            &codewhale_engine::session_manager::CompactOptions {
                apply: true,
                min_idle: std::time::Duration::ZERO,
                budget: std::time::Duration::from_secs(120),
            },
            || false,
        )
        .unwrap();
    assert_eq!(report.changed, 1, "{report:?}");
    assert!(!manager.sessions_dir().join("compacted.json").exists());

    assert!(is_saved("compacted"));
    assert!(!is_saved("missing"));
}
