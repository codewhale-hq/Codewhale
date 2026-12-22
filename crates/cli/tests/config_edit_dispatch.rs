#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn codewhale_binary() -> PathBuf {
    std::env::var_os("CARGO_BIN_EXE_codewhale")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_codewhale")))
}

fn config_edit(root: &Path, visual: Option<&str>, editor: &str) -> Output {
    let mut command = Command::new(codewhale_binary());
    command
        .current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root)
        .env("CODEWHALE_HOME", root.join("state"))
        .env("CODEWHALE_SECRET_BACKEND", "file")
        .env("CODEWHALE_TELEMETRY", "off")
        .env("EDITOR", editor)
        .arg("--config")
        .arg(root.join("config.toml"))
        .args(["config", "edit"]);
    if let Some(visual) = visual {
        command.env("VISUAL", visual);
    }
    command.output().expect("run config edit")
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("fixture root");
    let root = temp.path().canonicalize().expect("canonical root");
    fs::create_dir_all(root.join("state")).expect("state");
    fs::write(root.join("config.toml"), "telemetry = false\n").expect("config");
    (temp, root)
}

fn recording_editor(root: &Path, name: &str) -> PathBuf {
    let script = root.join(name);
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
            root.join("arguments").display()
        ),
    )
    .expect("editor script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable editor");
    script
}

fn assert_edited(root: &Path, output: &Output, leading: &[&str]) {
    assert!(
        output.status.success(),
        "config edit failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let recorded = fs::read_to_string(root.join("arguments")).expect("recorded arguments");
    let config = root.join("config.toml").display().to_string();
    let mut expected = leading.to_vec();
    expected.push(&config);
    assert_eq!(recorded.lines().collect::<Vec<_>>(), expected);
}

#[test]
fn config_edit_passes_editor_arguments_before_the_config_path() {
    let (_temp, root) = fixture();
    let editor = recording_editor(&root, "editor");
    let command = format!("'{}' --wait", editor.display());
    let output = config_edit(&root, None, &command);
    assert_edited(&root, &output, &["--wait"]);
}

#[test]
fn config_edit_ignores_a_blank_visual() {
    let (_temp, root) = fixture();
    let editor = recording_editor(&root, "editor");
    let output = config_edit(&root, Some("  "), &editor.display().to_string());
    assert_edited(&root, &output, &[]);
}

#[test]
fn config_edit_runs_an_unquoted_editor_path_containing_spaces() {
    let (_temp, root) = fixture();
    let editor = recording_editor(&root, "my editor");
    let output = config_edit(&root, None, &editor.display().to_string());
    assert_edited(&root, &output, &[]);
}

#[test]
fn config_edit_names_the_setting_when_there_is_no_editor_to_run() {
    let (_temp, root) = fixture();
    for editor in ["''", "'unclosed"] {
        let output = config_edit(&root, None, editor);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{editor}");
        assert!(
            stderr.contains("does not name an editor to run"),
            "{stderr}"
        );
    }
}
