use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};
use crate::tui::test_support::{test_app_with_options, test_tui_options};

fn offline_config() -> Config {
    let mut config = Config::default().with_legacy_root(
        Some("mock-credential".into()),
        Some("http://127.0.0.1:1/v1".into()),
    );
    config.set_feature("mcp", false).unwrap();
    config.set_feature("subagents", false).unwrap();
    config
}

#[tokio::test]
async fn project_limits_only_tighten_and_bad_settings_are_reported() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(
        project_limits(folder.path().into()).await.unwrap(),
        ProjectLimits::default()
    );
    let settings = folder.path().join(".codewhale");
    std::fs::create_dir(&settings).unwrap();
    let file = settings.join("config.toml");
    std::fs::write(
        &file,
        "approval_policy = \"never\"\nsandbox_mode = \"read-only\"\nallow_shell = false\nmodel = \"x\"\n",
    )
    .unwrap();
    let limits = project_limits(folder.path().into()).await.unwrap();
    assert!(limits.other_settings && limits.shell_off);

    let mut app = test_app_with_options(test_tui_options(folder.path()));
    let mut config = Config::default();
    app.set_agent_runtime_baseline(true, true, ApprovalMode::Auto);
    apply_project_limits(&mut app, &mut config, &ProjectLimits::default());
    assert_eq!(app.agent_baseline(), (true, true, ApprovalMode::Auto));
    apply_project_limits(&mut app, &mut config, &limits);
    let (shell, _, approval) = app.agent_baseline();
    assert!(!shell);
    assert_eq!(approval, ApprovalMode::Never);
    assert_eq!(app.configured_sandbox_mode.as_deref(), Some("read-only"));

    std::fs::write(&file, "approval_policy = \"auto\"\nallow_shell = true\n").unwrap();
    let looser = project_limits(folder.path().into()).await.unwrap();
    apply_project_limits(&mut app, &mut config, &looser);
    let (shell, _, approval) = app.agent_baseline();
    assert!(!shell);
    assert_eq!(approval, ApprovalMode::Never);

    apply_project_limits(&mut app, &mut config, &ProjectLimits::default());
    assert_eq!(app.agent_baseline(), (false, true, ApprovalMode::Never));
    assert_eq!(config.sandbox_mode.as_deref(), Some("read-only"));
    assert_eq!(config.allow_shell, Some(false));

    std::fs::write(&file, "approval_policy = [").unwrap();
    assert!(project_limits(folder.path().into()).await.is_err());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_switch_waits_for_running_work_and_keeps_the_draft() {
    let _env = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let from = tempfile::tempdir().unwrap();
    let to = tempfile::tempdir().unwrap();
    let mut config = offline_config();
    let mut app = test_app_with_options(test_tui_options(from.path()));
    let mut handle = codewhale_engine::core::engine::mock_engine_handle().handle;
    app.workspace = from.path().to_path_buf();
    app.input = "unsent draft".into();
    app.set_file_scope(codewhale_engine::file_scope::FileScope::Machine);

    app.is_loading = true;
    switch_workspace(&mut app, &mut handle, &mut config, to.path().into()).await;
    assert_eq!(app.workspace, from.path());
    assert!(matches!(
        app.history.last(),
        Some(HistoryCell::System { content }) if content.contains("while work is running")
    ));

    assert!(app.trust_mode);
    app.is_loading = false;
    let session = app.current_session_id.clone();
    switch_workspace(&mut app, &mut handle, &mut config, to.path().into()).await;
    assert_eq!(app.workspace, to.path());
    assert_eq!(app.launch.workspace, to.path());
    assert_eq!(app.input, "unsent draft");
    assert_eq!(app.current_session_id, session);
    assert!(!app.trust_mode);
    assert!(matches!(
        app.history.last(),
        Some(HistoryCell::System { content }) if content.contains("not trusted")
    ));
    assert!(!app.agent_trust_baseline());
    codewhale_runtime::config::set_workspace_trust(from.path(), true).unwrap();
    app.set_file_scope(codewhale_engine::file_scope::FileScope::Machine);
    switch_workspace(&mut app, &mut handle, &mut config, from.path().into()).await;
    assert_eq!(app.workspace, from.path());
    assert!(codewhale_runtime::config::is_workspace_trusted(
        &app.workspace
    ));
    assert!(!app.trust_mode);
    assert!(!app.agent_trust_baseline());
    let _ = handle.send(Op::Shutdown).await;
}
