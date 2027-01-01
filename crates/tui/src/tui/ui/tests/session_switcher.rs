use super::*;

fn saved(manager: &SessionManager, id: &str) -> SavedSession {
    let mut session = saved_session_with_messages(vec![authoritative_user_message(id)]);
    session.metadata.id = id.to_string();
    manager.save_session(&session).expect("save session");
    session
}

#[test]
fn f7_opens_one_session_picker() {
    let _environment = crate::test_support::lock_test_env();
    let home = tempfile::tempdir().expect("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let mut app = create_test_app();
    let key = KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE);

    let open = crate::tui::agent_view::shell_shortcut(&app, &key).expect("F7 opens the switcher");
    open(&mut app);
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::SessionPicker));
    assert!(crate::tui::agent_view::shell_shortcut(&app, &key).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_session_keeps_its_own_draft_cursor_and_selection() {
    const PROBE: &str = "CODEWHALE_SESSION_DRAFT_PROBE";
    if std::env::var_os(PROBE).is_none() {
        let output = Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "tui::ui::tests::session_switcher::each_session_keeps_its_own_draft_cursor_and_selection",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(PROBE, "1")
            .output()
            .expect("draft subprocess");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }

    let _environment = crate::test_support::lock_test_env();
    let home = tempfile::tempdir().expect("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let manager = SessionManager::default_location().expect("session store");
    let alpha = saved(&manager, "draft-alpha");
    let beta = saved(&manager, "draft-beta");
    let (handle, task) = persistence_actor::spawn_persistence_actor(
        SessionManager::default_location().expect("actor store"),
    );
    persistence_actor::init_actor(handle.clone());

    let mut app = create_test_app();
    let mut config = Config::default();
    apply_loaded_session(&mut app, &mut config, &alpha).expect("open alpha");
    app.input = "unsent alpha".into();
    app.cursor_position = 6;
    app.selection_anchor = Some(0);
    app.active_skill = Some("review".into());

    apply_loaded_session(&mut app, &mut config, &beta).expect("open beta");
    assert!(app.input.is_empty(), "alpha's text stays with alpha");
    assert!(app.active_skill.is_none());
    app.input = "unsent beta".into();
    app.cursor_position = 2;
    flush_offline_queue_test_actor(&handle).await;
    let parked = manager
        .load_offline_queue_state("draft-alpha")
        .expect("read alpha")
        .and_then(|state| state.composer)
        .expect("alpha is parked on disk");
    assert_eq!(parked.message.display, "unsent alpha");
    assert_eq!(parked.message.skill_instruction.as_deref(), Some("review"));

    apply_loaded_session(&mut app, &mut config, &alpha).expect("return to alpha");
    assert_eq!(app.input, "unsent alpha");
    assert_eq!(app.cursor_position, 6);
    assert_eq!(app.selection_anchor, Some(0));
    assert_eq!(app.active_skill.as_deref(), Some("review"));
    assert!(
        app.queued_draft.is_none(),
        "typed text is not a queued edit"
    );
    flush_offline_queue_test_actor(&handle).await;
    assert!(
        manager
            .load_offline_queue_state("draft-alpha")
            .expect("read alpha")
            .is_none_or(|state| state.composer.is_none()),
        "a restored draft is not left behind to return after it is sent"
    );

    app.clear_input();
    app.is_loading = true;
    app.input = "typed during a turn".into();
    assert!(apply_loaded_session(&mut app, &mut config, &beta).is_err());
    assert_eq!(app.current_session_id.as_deref(), Some("draft-alpha"));
    assert_eq!(app.input, "typed during a turn");
    app.is_loading = false;
    app.clear_input();

    app.active_skill = Some("alpha only".into());
    apply_loaded_session(&mut app, &mut config, &beta).expect("return to beta");
    assert!(app.active_skill.is_none());
    assert_eq!(app.input, "unsent beta");
    assert_eq!(app.cursor_position, 2);

    let mut open = crate::tui::open_sessions::OpenSessions::load();
    open.set_current(Some("draft-beta"));
    assert!(open.is_open("draft-alpha") && open.is_open("draft-beta"));
    assert_eq!(open.previous(), Some("draft-alpha"));

    handle.try_send(PersistRequest::Shutdown);
    let _ = task.await;
}

#[test]
fn text_typed_before_a_first_session_follows_into_the_opened_one() {
    let _environment = crate::test_support::lock_test_env();
    let home = tempfile::tempdir().expect("home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let manager = SessionManager::default_location().expect("session store");
    let session = saved(&manager, "opened-from-home");
    let mut app = create_test_app();
    app.input = "typed on home".into();

    apply_loaded_session(&mut app, &mut Config::default(), &session).expect("open session");
    assert_eq!(app.input, "typed on home");
}
