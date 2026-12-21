use super::*;
use codewhale_engine::core::ops::Op;
use codewhale_engine::session_roles::SessionRole;

fn reviewer() -> SessionRole {
    codewhale_engine::session_roles::from_inline("reviewer", "# Code Reviewer\nRead diffs only.")
        .expect("role")
}

fn role_workspace() -> TempDir {
    let workspace = TempDir::new().unwrap();
    let roles = workspace.path().join(".codewhale/roles");
    std::fs::create_dir_all(&roles).unwrap();
    std::fs::write(
        roles.join("reviewer.md"),
        "# Code Reviewer\nRead diffs only.",
    )
    .unwrap();
    workspace
}

#[tokio::test]
async fn a_launch_role_is_resolved_first_and_never_combined_with_a_resume() {
    let workspace = role_workspace();
    let launch = |role, resuming, other_agent| {
        crate::tui::session_role::launch_session_role(
            "codewhale",
            role,
            resuming,
            other_agent,
            workspace.path(),
        )
    };

    assert_eq!(launch(None, true, true).await, Ok(None));
    let role = launch(Some("reviewer"), false, false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(role.name(), "Code Reviewer");
    for (id, resuming, other_agent) in [
        ("reviewer", true, false),
        ("reviewer", false, true),
        ("missing", false, false),
        ("", false, false),
        ("../x", false, false),
    ] {
        let refusal = launch(Some(id), resuming, other_agent).await;
        assert!(refusal.is_err(), "{id} {resuming} {other_agent}");
    }
}

#[tokio::test]
async fn the_role_is_shown_saved_and_handed_to_every_engine() {
    let _home = crate::test_support::SealedHome::new();
    let mut app = create_test_app();
    app.install_session_role(Some(reviewer()));
    first_message(&mut app);

    let manager = SessionManager::default_location().unwrap();
    let saved = build_session_snapshot(&mut app, &manager).expect("snapshot");
    assert_eq!(saved.session_role, Some(reviewer()));
    assert_eq!(
        build_engine_config(&app, &Config::default()).session_role,
        Some(reviewer())
    );
    assert!(matches!(
        app.session_sync_op(),
        Op::SyncSession { session_role: Some(role), .. } if role == reviewer()
    ));

    let mut other = create_test_app();
    other.install_session_role(Some(reviewer()));
    let plain = saved_session_with_messages(vec![text_message("user", "older")]);
    apply_loaded_session(&mut other, &mut Config::default(), &plain).expect("load");
    assert_eq!(
        other.session_role, None,
        "a loaded conversation keeps its own role"
    );
    let mut with_role = saved_session_with_messages(vec![text_message("user", "older")]);
    with_role.session_role = Some(reviewer());
    apply_loaded_session(&mut other, &mut Config::default(), &with_role).expect("load");
    assert_eq!(other.session_role, Some(reviewer()));
}

#[tokio::test]
async fn role_command_sets_before_the_first_message_and_refuses_after() {
    let workspace = role_workspace();
    let mut app = create_test_app();
    app.workspace = workspace.path().to_path_buf();
    let mut engine = mock_engine_handle();
    let request = |id: &str| Some(id.to_string());

    crate::tui::session_role::show_or_set(&mut app, &engine.handle, request("missing")).await;
    assert_eq!(app.session_role, None);
    assert!(engine.rx_op.try_recv().is_err(), "a refusal sends nothing");

    crate::tui::session_role::show_or_set(&mut app, &engine.handle, request("reviewer")).await;
    assert!(matches!(
        engine.rx_op.try_recv(),
        Ok(Op::SetSessionRole { role: Some(role) }) if role.id == "reviewer"
    ));
    assert!(app.history.iter().any(|cell| matches!(
        cell,
        HistoryCell::System { content } if content.contains("Code Reviewer (reviewer)")
    )));

    first_message(&mut app);
    crate::tui::session_role::show_or_set(&mut app, &engine.handle, request("reviewer")).await;
    assert!(
        engine.rx_op.try_recv().is_err(),
        "a locked role sends nothing"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_imported_conversation_does_not_take_the_open_conversations_role() {
    let _home = crate::test_support::SealedHome::new();
    let mut app = create_test_app();
    app.install_session_role(Some(reviewer()));
    first_message(&mut app);
    let journal = codewhale_runtime::session_tree::SessionJournal::from_messages(
        vec![text_message("user", "from another agent")],
        0,
    );
    let container = codewhale_runtime::session_tree::SessionImportContainer::new(
        "other-agent".to_string(),
        &journal,
        None,
    );

    let receipt =
        crate::commands::contract::import_session_container(&mut app, container).expect("import");
    assert_eq!(app.current_session_id, receipt.sync.session_id);
    assert_eq!(app.session_role, None);
    let manager = SessionManager::default_location().unwrap();
    let saved = build_session_snapshot(&mut app, &manager).expect("snapshot");
    assert_eq!(saved.session_role, None);
}

fn first_message(app: &mut App) {
    app.push_api_message(text_message("user", "first message"));
}
