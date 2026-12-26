use super::*;
use crate::tui::ui::provider_routes::{sync_mode_update, sync_worker_posture};

fn set_policy(app: &mut App, dir: &TempDir, requirements: &str) {
    let managed = dir.path().join("managed.toml");
    let path = dir.path().join("requirements.toml");
    std::fs::write(&managed, "").expect("managed config");
    std::fs::write(&path, requirements).expect("requirements");
    let mut source = Config::default();
    source.managed_config_path = Some(managed.display().to_string());
    source.requirements_path = Some(path.display().to_string());
    *app.policy_source = source;
}

fn trusted_app(approval: ApprovalMode) -> App {
    let mut app = create_test_app();
    app.mode = AppMode::Agent;
    app.approval_mode = approval;
    app.trust_mode = true;
    app
}

async fn sent_posture(
    engine: &mut codewhale_engine::core::engine::MockEngineHandle,
) -> (ApprovalMode, bool, bool) {
    match engine.rx_op.recv().await.expect("engine op") {
        Op::ChangeMode {
            approval_mode,
            auto_approve,
            trust_mode,
            ..
        } => (approval_mode, auto_approve, trust_mode),
        other => panic!("expected ChangeMode, got {other:?}"),
    }
}

#[tokio::test]
async fn a_held_turn_asks_even_when_the_picker_says_full_access() {
    let mut app = ask_posture_app();
    app.approval_mode = ApprovalMode::Bypass;
    app.is_loading = true;
    let mut mock = mock_engine_handle();
    mock.handle
        .set_auto_review_authority_for_test(ApprovalMode::Suggest);
    drain_approval_event(&mut app, &mock.handle, stream_drop_approval_event()).await;
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::Approval));
    assert!(
        tokio::time::timeout(Duration::from_millis(10), mock.recv_approval_decision())
            .await
            .is_err(),
        "the picker must not answer for a held turn"
    );
}

#[tokio::test]
async fn trust_follows_the_permission_only_when_policy_lowers_it() {
    let _home = SettingsHomeGuard::new();
    let dir = TempDir::new().expect("policy tempdir");
    for (requirements, approval, sent) in [
        (
            "",
            ApprovalMode::Suggest,
            (ApprovalMode::Suggest, false, true),
        ),
        ("", ApprovalMode::Bypass, (ApprovalMode::Bypass, true, true)),
        (
            "allowed_approval_policies = ['on-request']\n",
            ApprovalMode::Bypass,
            (ApprovalMode::Suggest, false, false),
        ),
    ] {
        let mut app = trusted_app(approval);
        set_policy(&mut app, &dir, requirements);
        let mut engine = mock_engine_handle();
        sync_mode_update(&mut app, &engine.handle).await;
        assert_eq!(sent_posture(&mut engine).await, sent, "{requirements:?}");
    }
}

#[tokio::test]
async fn a_lowered_permission_runs_shell_commands_without_trust() {
    let _home = SettingsHomeGuard::new();
    let dir = TempDir::new().expect("policy tempdir");
    let mut app = trusted_app(ApprovalMode::Bypass);
    set_policy(
        &mut app,
        &dir,
        "allowed_approval_policies = ['on-request']\n",
    );
    let mut engine = mock_engine_handle();
    assert!(
        handle_bang_shell_input(&mut app, &engine.handle, "! pwd")
            .await
            .expect("bang shell handler")
    );
    match engine.rx_op.recv().await.expect("engine op") {
        Op::RunShellCommand {
            trust_mode,
            approval_mode,
            ..
        } => {
            assert_eq!(approval_mode, ApprovalMode::Suggest);
            assert!(!trust_mode);
        }
        other => panic!("expected RunShellCommand, got {other:?}"),
    }
}

#[tokio::test]
async fn a_worker_follow_up_cannot_raise_the_running_turn() {
    let _home = SettingsHomeGuard::new();
    let dir = TempDir::new().expect("policy tempdir");
    let mut app = trusted_app(ApprovalMode::Bypass);
    set_policy(&mut app, &dir, "");
    app.is_loading = true;
    let mut engine = mock_engine_handle();
    engine
        .handle
        .set_auto_review_authority_for_test(ApprovalMode::Suggest);
    sync_worker_posture(&mut app, &engine.handle).await;
    assert_eq!(
        sent_posture(&mut engine).await,
        (ApprovalMode::Suggest, false, false)
    );
    assert_eq!(
        engine.handle.runtime_permission_authority().approval_mode,
        ApprovalMode::Suggest
    );
}

#[test]
fn an_auto_review_pause_keeps_a_saved_full_access_permission() {
    let _home = SettingsHomeGuard::new();
    let mut app = create_test_app();
    app.mode = AppMode::Agent;
    app.set_agent_runtime_baseline(false, true, ApprovalMode::Bypass);
    app.sync_auto_review_paused_posture(ApprovalMode::Suggest);
    assert_eq!(app.agent_approval_baseline(), ApprovalMode::Bypass);
    assert_eq!(app.approval_mode, ApprovalMode::Bypass);
    assert!(app.trust_mode);
}
