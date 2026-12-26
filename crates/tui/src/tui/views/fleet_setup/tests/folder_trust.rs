use super::*;

const TRUST_COMMAND: &str = "/trust on --save";

#[test]
fn untrusted_folder_reason_names_the_trust_command_and_fits_a_small_terminal() {
    let temp = tempfile::tempdir().expect("temp workspace");
    let status = destination_status(
        FleetProfileScope::Project,
        temp.path(),
        &Ok(temp.path().join("home-agents")),
        "reviewer.toml",
        Some(MessageId::FleetDestReasonFolderNotTrusted),
        codewhale_localization::Locale::En,
    );
    let reason = status.unavailable_reason.expect("untrusted reason");
    assert!(reason.contains(TRUST_COMMAND), "{reason}");

    for &locale in codewhale_localization::Locale::shipped() {
        let mut view = FleetSetupView::from_snapshot(FleetSetupSnapshot {
            project_profiles_blocked: Some(MessageId::FleetDestReasonFolderNotTrusted),
            locale,
            ..workspace_snapshot(temp.path())
        });
        view.handle_key(key(KeyCode::Enter));
        view.handle_key(key(KeyCode::Enter));
        view.handle_key(key(KeyCode::Up));
        assert_eq!(view.step, Step::Destination);
        let text = rendered_text(&view, 80, 24);
        let reason = codewhale_localization::tr(locale, MessageId::FleetDestReasonFolderNotTrusted);
        assert!(contains_wrapped(&text, &reason), "{locale:?}: {text}");
    }
}

#[test]
fn project_save_is_refused_when_trust_is_removed_while_setup_is_open() {
    let _env = crate::test_support::lock_test_env();
    let workspace = tempfile::tempdir().unwrap();
    crate::test_support::trust_workspace(workspace.path());
    let config = Config::default();
    let mut app = App::new(
        crate::tui::test_support::test_tui_options(workspace.path()),
        &config,
    );
    app.ui_locale = codewhale_localization::Locale::En;
    let mut view = FleetSetupView::new_for_route_assignment(&app, &config, "manager").unwrap();
    let id = view.editor_id;
    assert!(view.accept_route(id, "deepseek".into(), "auto".into(), None));
    view.choose_destination(FleetProfileScope::Project);
    view.refresh_destinations();
    assert!(view.selected_destination_available());
    let target = view
        .destination_for(FleetProfileScope::Project)
        .unwrap()
        .target
        .clone();

    codewhale_runtime::config::set_workspace_trust(workspace.path(), false).unwrap();
    let refusal = view
        .commit_route_assignment(id, &app, &config)
        .expect_err("an untrusted folder must not receive a profile nothing loads");
    assert!(refusal.contains(TRUST_COMMAND), "{refusal}");
    assert!(!target.exists());

    codewhale_runtime::config::set_workspace_trust(workspace.path(), true).unwrap();
    view.commit_route_assignment(id, &app, &config).unwrap();
    assert!(target.exists());
}

#[test]
fn folder_role_edit_names_missing_trust_when_trust_is_removed() {
    let _env = crate::test_support::lock_test_env();
    let workspace = tempfile::tempdir().unwrap();
    crate::test_support::trust_workspace(workspace.path());
    let directory = workspace
        .path()
        .join(codewhale_engine::fleet::profile::WORKSPACE_AGENT_PROFILE_DIR);
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("folder-reviewer.toml");
    let original = "id = \"folder-reviewer\"\n";
    std::fs::write(&path, original).unwrap();
    let config = Config::default();
    let mut app = App::new(
        crate::tui::test_support::test_tui_options(workspace.path()),
        &config,
    );
    app.ui_locale = codewhale_localization::Locale::En;
    let mut view =
        FleetSetupView::new_for_route_assignment(&app, &config, "folder-reviewer").unwrap();
    let id = view.editor_id;
    assert!(view.accept_route(id, "deepseek".into(), "auto".into(), None));
    assert_eq!(view.step, Step::Review);

    codewhale_runtime::config::set_workspace_trust(workspace.path(), false).unwrap();
    let refusal = view
        .commit_route_assignment(id, &app, &config)
        .expect_err("an untrusted folder must not be edited");
    assert!(refusal.contains(TRUST_COMMAND), "{refusal}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[tokio::test]
async fn new_project_profile_is_refused_when_trust_is_removed_before_saving() {
    let _env = crate::test_support::lock_test_env();
    let workspace = tempfile::tempdir().unwrap();
    crate::test_support::trust_workspace(workspace.path());
    let mut config = Config::default();
    let mut app = App::new(
        crate::tui::test_support::test_tui_options(workspace.path()),
        &config,
    );
    app.ui_locale = codewhale_localization::Locale::En;
    let mut engine = codewhale_engine::core::engine::mock_engine_handle();
    let mut terminal = ratatui::Terminal::with_options(
        crate::tui::color_compat::ColorCompatBackend::new(
            std::io::stdout(),
            codewhale_palette::ColorDepth::TrueColor,
            codewhale_palette::PaletteMode::Dark,
        ),
        ratatui::TerminalOptions {
            viewport: ratatui::Viewport::Fixed(Rect::new(0, 0, 80, 24)),
        },
    )
    .unwrap();
    let mut view = FleetSetupView::from_snapshot(workspace_snapshot(workspace.path()));
    to_review(&mut view);
    view.choose_destination(FleetProfileScope::Project);
    view.refresh_destinations();
    let target = view
        .destination_for(FleetProfileScope::Project)
        .unwrap()
        .target
        .clone();
    app.view_stack.push(view);

    for trusted in [false, true] {
        codewhale_runtime::config::set_workspace_trust(workspace.path(), trusted).unwrap();
        let events = app.view_stack.handle_key(key(KeyCode::Char('g')));
        assert!(matches!(
            events.as_slice(),
            [ViewEvent::FleetProfileDraftCommitRequested {
                scope: FleetProfileScope::Project,
                ..
            }]
        ));
        Box::pin(crate::tui::ui::handle_view_events(
            &mut terminal,
            &mut app,
            &mut config,
            &mut engine.handle,
            events,
        ))
        .await
        .unwrap();
        assert_eq!(target.exists(), trusted);
        if !trusted {
            let notice = app.sticky_status.as_ref().expect("refusal notice");
            assert!(notice.text.contains(TRUST_COMMAND), "{}", notice.text);
            assert_eq!(
                app.view_stack.top_kind(),
                Some(crate::tui::views::ModalKind::FleetSetup)
            );
        }
    }
}
