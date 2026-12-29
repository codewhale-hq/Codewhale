//! Settings-command persistence and re-masking for external inline paths.
use crate::test_support::{EnvVarGuard, lock_test_env};
use codewhale_runtime::settings::Settings;

#[test]
fn inline_diff_external_paths_command_persists_and_remasks() {
    let _lock = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _userprofile = EnvVarGuard::set("USERPROFILE", temp.path());
    let _codewhale_home = EnvVarGuard::set("CODEWHALE_HOME", temp.path().join(".codewhale"));
    let _deepseek_home = EnvVarGuard::set("DEEPSEEK_HOME", temp.path().join(".deepseek"));
    let _deepseek_config = EnvVarGuard::set(
        "DEEPSEEK_CONFIG_PATH",
        temp.path().join(".deepseek/config.toml"),
    );
    let new_app = || {
        crate::tui::test_support::test_app_with_options(crate::tui::test_support::test_tui_options(
            temp.path(),
        ))
    };
    let mut app = new_app();
    assert!(!app.inline_diff_external_paths);
    assert!(
        !app.transcript_render_options().inline_diff_external_paths,
        "privacy default stays off"
    );

    let result =
        crate::commands::execute("/config inline_diff_external_paths true --save", &mut app);
    assert!(!result.is_error, "{:?}", result.message);
    assert!(app.inline_diff_external_paths);
    assert!(app.transcript_render_options().inline_diff_external_paths);
    assert!(
        Settings::load_persisted()
            .unwrap()
            .inline_diff_external_paths
    );
    assert!(
        new_app().inline_diff_external_paths,
        "restart loads the saved opt-in"
    );

    let result = crate::commands::execute("/config inline_diff_external_paths false", &mut app);
    assert!(!result.is_error, "{:?}", result.message);
    assert!(!app.inline_diff_external_paths);
    assert!(!app.transcript_render_options().inline_diff_external_paths);
    assert!(
        Settings::load_persisted()
            .unwrap()
            .inline_diff_external_paths,
        "session-only toggle does not rewrite the saved choice"
    );

    let result =
        crate::commands::execute("/config inline_diff_external_paths false --save", &mut app);
    assert!(!result.is_error, "{:?}", result.message);
    assert!(
        !Settings::load_persisted()
            .unwrap()
            .inline_diff_external_paths
    );
}
