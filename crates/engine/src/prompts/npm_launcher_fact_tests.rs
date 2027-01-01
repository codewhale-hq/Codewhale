use super::*;
use codewhale_release::InstallMethod;

#[test]
fn plain_environment_block_is_unchanged() {
    assert_eq!(
        format_environment_block("en", "windows", "powershell", None),
        "## Environment\n\n- lang: en\n- platform: windows\n- shell: powershell"
    );
}

#[test]
fn windows_npm_install_names_the_node_launcher() {
    let block = format_environment_block(
        "en",
        "windows",
        "powershell",
        launcher_fact(true, InstallMethod::Npm),
    );
    assert!(
        block.ends_with(&format!("\n- launcher: {NPM_LAUNCHER_FACT}")),
        "{block}"
    );
    assert!(block.contains("stop servers by PID or port"), "{block}");
}

#[test]
fn launcher_fact_is_windows_npm_only() {
    assert_eq!(launcher_fact(false, InstallMethod::Npm), None);
    for method in [
        InstallMethod::Binary,
        InstallMethod::Cargo,
        InstallMethod::Homebrew,
        InstallMethod::Omarchy,
    ] {
        assert_eq!(launcher_fact(true, method), None);
    }
}
