use super::*;

#[test]
fn yolo_startup_keeps_file_tools_in_the_project() {
    let _env_lock = lock_test_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let config_path = tmp.path().join("config.toml");
    let _config_env = EnvVarGuard::set("DEEPSEEK_CONFIG_PATH", &config_path);
    let mut options = test_options(true);
    options.config_path = Some(config_path);
    let app = App::new(options, &Config::default());
    assert!(app.yolo);
    assert!(!app.trust_mode);
}

#[test]
fn yolo_start_with_default_config_restores_interactive_agent_shell_baseline() {
    // Isolate from the developer's live settings.toml — a saved
    // `permission_posture` (e.g. full-access) must not leak into the
    // durable baseline these assertions depend on.
    let _env_lock = lock_test_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let config_path = tmp.path().join("config.toml");
    let _config_env = EnvVarGuard::set("DEEPSEEK_CONFIG_PATH", &config_path);
    let mut options = test_options(true);
    options.config_path = Some(config_path);
    let mut app = App::new(options, &Config::default());
    // --yolo starts in Agent mode with the full-access compat shim (M6).
    assert_eq!(app.mode, AppMode::Agent);
    assert!(app.yolo);
    assert!(app.allow_shell);
    assert!(!app.trust_mode);
    assert_eq!(app.approval_mode, ApprovalMode::Bypass);

    app.set_mode(AppMode::Agent);
    assert!(
        app.allow_shell,
        "default interactive Agent baseline should expose approval-gated shell after YOLO downshift"
    );
    assert!(!app.trust_mode);
    assert_eq!(app.approval_mode, ApprovalMode::AcceptEdits);
}

#[test]
fn leaving_yolo_after_startup_restores_baseline_policies() {
    // Isolate from the developer's live settings.toml — a saved
    // `permission_posture` (e.g. full-access) must not leak into the
    // durable baseline these assertions depend on.
    let _env_lock = lock_test_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let config_path = tmp.path().join("config.toml");
    let _config_env = EnvVarGuard::set("DEEPSEEK_CONFIG_PATH", &config_path);
    let config = {
        let __cw_config_init_19_0 = Some(false);
        let mut __cw_config_init_19_value: Config = Default::default();
        __cw_config_init_19_value.allow_shell = __cw_config_init_19_0;
        __cw_config_init_19_value
    };

    let mut options = test_options(true);
    options.config_path = Some(config_path);
    let mut app = App::new(options, &config);
    // --yolo starts in Agent mode with the full-access compat shim (M6).
    assert_eq!(app.mode, AppMode::Agent);
    assert!(app.yolo);
    assert!(app.allow_shell);
    assert!(!app.trust_mode);
    assert_eq!(app.approval_mode, ApprovalMode::Bypass);

    app.set_mode(AppMode::Agent);
    assert!(!app.allow_shell);
    assert!(!app.trust_mode);
    assert_eq!(app.approval_mode, ApprovalMode::AcceptEdits);
}
