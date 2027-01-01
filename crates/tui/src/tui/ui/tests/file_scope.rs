use super::*;
use crate::tui::ui::file_scope::{apply_workspace_trust, request_workspace_trust};
use codewhale_engine::file_scope::{FileScope, FileScopeLimit};

fn scope(app: &App) -> (FileScope, FileScope, Option<FileScopeLimit>) {
    let state = commands::trust_note::file_scope_state(app);
    (state.selected(), state.effective(), state.limited_by())
}

const PROJECT: (FileScope, FileScope, Option<FileScopeLimit>) =
    (FileScope::Project, FileScope::Project, None);
const MACHINE: (FileScope, FileScope, Option<FileScopeLimit>) =
    (FileScope::Machine, FileScope::Machine, None);

fn work_app() -> App {
    let mut app = create_test_app();
    app.ui_locale = codewhale_localization::Locale::En;
    app.set_mode(AppMode::Agent);
    app.set_agent_runtime_baseline(true, false, ApprovalMode::Suggest);
    app
}

#[tokio::test]
async fn trust_on_opens_a_question_and_changes_nothing_until_it_is_confirmed() {
    let _home = SettingsHomeGuard::new();
    let mut app = work_app();
    let mut engine = mock_engine_handle();

    request_workspace_trust(&mut app, &engine.handle, true, false).await;
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::FileScopeConfirm));
    assert_eq!(scope(&app), PROJECT);
    assert!(engine.rx_op.try_recv().is_err());

    app.view_stack.pop();
    apply_workspace_trust(&mut app, &engine.handle, true, false).await;
    assert_eq!(scope(&app), MACHINE);
    assert!(matches!(
        engine.rx_op.recv().await,
        Some(Op::ChangeMode {
            trust_mode: true,
            ..
        })
    ));

    request_workspace_trust(&mut app, &engine.handle, false, false).await;
    assert_ne!(app.view_stack.top_kind(), Some(ModalKind::FileScopeConfirm));
    assert_eq!(scope(&app), PROJECT);
}

#[tokio::test]
async fn file_scope_stays_with_its_confirmed_session_only() {
    let _home = SettingsHomeGuard::new();
    let mut app = work_app();
    let engine = mock_engine_handle();
    app.set_file_scope(FileScope::Machine);
    app.set_current_session_id(Some("first".into()));
    assert_eq!(scope(&app), MACHINE);
    app.set_current_session_id(Some("first".into()));
    assert_eq!(scope(&app), MACHINE);
    app.set_mode(AppMode::Plan);
    app.set_current_session_id(Some("second".into()));
    app.set_mode(AppMode::Agent);
    assert_eq!(scope(&app), PROJECT);
    request_workspace_trust(&mut app, &engine.handle, true, true).await;
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::FileScopeConfirm));
    app.set_current_session_id(Some("first".into()));
    assert_ne!(app.view_stack.top_kind(), Some(ModalKind::FileScopeConfirm));
    assert_eq!(scope(&app), PROJECT);
}

#[test]
fn ask_restores_project_scope_and_full_access_never_expands_it() {
    let _home = SettingsHomeGuard::new();
    for chosen in [FileScope::Project, FileScope::Machine] {
        let mut app = work_app();
        app.set_file_scope(chosen);
        for permission in [ApprovalMode::Bypass, ApprovalMode::Auto] {
            app.set_agent_approval_posture(permission);
            assert_eq!(app.trust_mode, chosen.trust_mode(), "{permission:?}");
        }
        app.set_agent_approval_posture(ApprovalMode::Suggest);
        assert_eq!(scope(&app), PROJECT);
        app.set_agent_approval_posture(ApprovalMode::Bypass);
        assert_eq!(scope(&app), PROJECT);
    }
}

#[test]
fn plan_holds_the_choice_and_work_restores_it() {
    let _home = SettingsHomeGuard::new();
    for permission in [ApprovalMode::Suggest, ApprovalMode::Bypass] {
        let mut app = work_app();
        app.set_agent_approval_posture(permission);
        app.set_file_scope(FileScope::Machine);
        app.set_mode(AppMode::Plan);
        assert!(!app.trust_mode);
        assert_eq!(
            scope(&app),
            (
                FileScope::Machine,
                FileScope::Project,
                Some(FileScopeLimit::Plan)
            )
        );
        let note = commands::trust_note::trust_note(&app, false);
        assert!(note.contains("Plan keeps file tools"), "{note}");

        app.set_file_scope(FileScope::Machine);
        assert!(!app.trust_mode, "choosing in Plan must not open Plan");
        app.set_mode(AppMode::Agent);
        assert_eq!(scope(&app), MACHINE, "{permission:?}");
    }
}

#[test]
fn a_policy_that_lowers_the_permission_is_named() {
    let _home = SettingsHomeGuard::new();
    let dir = TempDir::new().expect("policy tempdir");
    let requirements = dir.path().join("requirements.toml");
    std::fs::write(
        &requirements,
        "allowed_approval_policies = ['on-request']\n",
    )
    .expect("requirements");
    let mut app = work_app();
    app.set_agent_approval_posture(ApprovalMode::Bypass);
    app.set_file_scope(FileScope::Machine);
    app.policy_source.requirements_path = Some(requirements.display().to_string());
    assert_eq!(
        scope(&app),
        (
            FileScope::Machine,
            FileScope::Project,
            Some(FileScopeLimit::ManagedPolicy)
        )
    );
    let note = commands::trust_note::trust_note(&app, false);
    assert!(note.contains("organization's policy"), "{note}");
}
