//! Doctor and informational commands, run through the built binary.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

struct Home {
    _root: TempDir,
    dir: PathBuf,
}

impl Home {
    fn new() -> Self {
        let root = TempDir::new().expect("isolated home");
        let dir = root.path().join("home");
        fs::create_dir_all(dir.join("work")).expect("work directory");
        Self { _root: root, dir }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_codewhale"))
            .args(args)
            .env_clear()
            .env("HOME", &self.dir)
            .env("PATH", self.dir.join("bin"))
            .env("CODEWHALE_SECRET_BACKEND", "file")
            .current_dir(self.dir.join("work"))
            .output()
            .expect("run codewhale")
    }

    fn doctor(&self, flags: &[&str]) -> serde_json::Value {
        let output = self.run(&[flags, &["doctor", "--json"]].concat());
        assert!(
            output.status.success(),
            "{flags:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("doctor JSON")
    }

    fn write(&self, path: &str, contents: &str) {
        let path = self.dir.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        fs::write(path, contents).expect("write fixture");
    }

    fn files(&self) -> Vec<PathBuf> {
        fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).expect("read directory") {
                let path = entry.expect("entry").path();
                files.push(path.clone());
                if path.is_dir() {
                    walk(&path, files);
                }
            }
        }
        let mut files = Vec::new();
        walk(&self.dir, &mut files);
        files.sort();
        files
    }
}

fn setting<'a>(report: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    report["effective_runtime"]["settings"]
        .as_array()
        .expect("settings")
        .iter()
        .find(|row| row["setting"] == name)
        .unwrap_or_else(|| panic!("no {name} row"))
}

#[test]
fn doctor_separates_saved_settings_from_this_launch() {
    let home = Home::new();
    home.write(
        ".codewhale/config.toml",
        "sandbox_mode = \"workspace-write\"\n[subagents]\nmax_concurrent = 12\n",
    );
    home.write(
        ".codewhale/settings.toml",
        "permission_posture = \"full-access\"\n",
    );

    let saved = home.doctor(&[]);
    assert_eq!(setting(&saved, "max_subagents")["effective"], "12");
    assert_eq!(setting(&saved, "max_subagents")["source"], "saved");
    assert_eq!(
        setting(&saved, "permission_mode")["effective"],
        "full-access"
    );
    assert_eq!(
        saved["effective_runtime"]["launch_flags"],
        serde_json::json!([])
    );

    for limit in ["1", "2", "128"] {
        let report = home.doctor(&["--max-subagents", limit]);
        let row = setting(&report, "max_subagents");
        assert_eq!(row["effective"], limit);
        assert_eq!(row["saved"], "12");
        assert_eq!(row["source"], "flag");
        assert_eq!(
            report["setup"]["operate_fleet"]["worker_runtime"]["max_subagents"].to_string(),
            limit
        );
    }

    let report = home.doctor(&[
        "--permission-mode",
        "plan",
        "--sandbox-mode",
        "read-only",
        "--approval-policy",
        "never",
        "--no-project-config",
    ]);
    for (name, was, now) in [
        ("permission_mode", serde_json::json!("full-access"), "plan"),
        (
            "sandbox_mode",
            serde_json::json!("workspace-write"),
            "read-only",
        ),
        ("approval_policy", serde_json::Value::Null, "never"),
    ] {
        let row = setting(&report, name);
        assert_eq!(row["saved"], was, "{name}");
        assert_eq!(row["effective"], now, "{name}");
        assert_eq!(row["source"], "flag", "{name}");
    }
    assert_eq!(
        report["setup"]["runtime_posture"]["permission_posture"]["value"],
        "full-access"
    );

    let text = home.run(&["--max-subagents", "2", "doctor"]);
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    assert!(
        text.contains("max_subagents = 2 (from --max-subagents; saved: 12)"),
        "{text}"
    );
}

#[test]
fn doctor_reports_unchecked_fleet_credentials_as_unverified() {
    let home = Home::new();
    let fleet = home.doctor(&[])["setup"]["operate_fleet"].clone();
    assert_eq!(fleet["ready"], false);
    assert_eq!(fleet["status"], "unverified");
    home.write(".codewhale/config.toml", "[subagents]\nenabled = false\n");
    assert_eq!(
        home.doctor(&[])["setup"]["operate_fleet"]["status"],
        "needs_action"
    );
}

#[test]
fn doctor_names_the_running_file_and_never_runs_other_builds() {
    use std::os::unix::fs::PermissionsExt as _;

    let home = Home::new();
    home.write("bin/codewhale", "#!/bin/sh\ntouch \"$HOME/executed\"\n");
    let other = home.dir.join("bin/codewhale");
    fs::set_permissions(&other, fs::Permissions::from_mode(0o755)).expect("executable fixture");
    let report = home.doctor(&[]);
    assert_eq!(
        Path::new(report["executable"]["path"].as_str().expect("path"))
            .canonicalize()
            .unwrap(),
        Path::new(env!("CARGO_BIN_EXE_codewhale"))
            .canonicalize()
            .unwrap()
    );
    assert_eq!(
        report["executable"]["other_builds"],
        serde_json::json!([{"path": other, "build": null, "first_on_path": true}])
    );
    let output = home.run(&["doctor"]);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("launcher or executable of unknown version"),
        "{text}"
    );
    assert!(!text.contains("different build"), "{text}");
    assert!(!home.dir.join("executed").exists());
}

#[test]
fn max_subagents_is_range_checked_on_every_entry_point() {
    let home = Home::new();
    for command in [
        &["doctor", "--json"][..],
        &["exec", "hi"],
        &["serve", "--http"],
        &["fleet", "status"],
        &["features", "list"],
        &[],
    ] {
        for limit in ["0", "129"] {
            let output = home.run(&[&["--max-subagents", limit], command].concat());
            let error = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{command:?}: {error}");
            assert!(
                error.contains("expected a whole number from 1 to 128"),
                "{error}"
            );
        }
    }
}

#[test]
fn informational_commands_leave_a_legacy_home_alone() {
    let home = Home::new();
    home.write(".deepseek/settings.toml", "default_mode = \"plan\"\n");
    home.write(".deepseek/config.toml", "provider = \"deepseek\"\n");
    let before = home.files();
    for args in [
        &["--help"][..],
        &["--version"],
        &["completion", "bash"],
        &["completions", "zsh"],
        &["docs-manifest"],
        &["providers", "export", "--json"],
        &["config", "schema"],
        &["config", "path"],
        &["config", "doctor"],
        &["doctor"],
        &["setup", "--status"],
        &["help", "agents", "list"],
        &["help", "sessions", "list"],
        &["help", "mcp", "list"],
        &["agents", "list", "--help"],
        &["mcp", "list", "--help"],
        &["exec", "--model", "x", "--help"],
        &["review", "init", "--help"],
        &["thread", "resume", "--help"],
    ] {
        let output = home.run(args);
        assert!(output.status.success(), "{args:?}");
        assert!(!output.stdout.is_empty(), "{args:?}");
        assert!(
            output.stderr.is_empty(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(home.files(), before, "{args:?} changed the home directory");
    }

    for args in [
        &["agents", "bogus"][..],
        &["help", "agents", "bogus"],
        &["mcp"],
        &["sessions", "list", "--bogus"],
    ] {
        assert_eq!(home.run(args).status.code(), Some(2), "{args:?}");
        assert_eq!(home.files(), before, "{args:?} changed the home directory");
    }

    let output = home.run(&["sessions", "list"]);
    assert!(output.status.success());
    assert!(
        home.dir.join(".codewhale/settings.toml").exists(),
        "a command that needs state still migrates"
    );
}

#[test]
fn doctor_reports_workspace_overrides_without_migrating_legacy_files() {
    let home = Home::new();
    home.write(
        ".codewhale/config.toml",
        "sandbox_mode = \"workspace-write\"\nmax_subagents = 12\n",
    );
    home.write(
        "work/.deepseek/config.toml",
        "sandbox_mode = \"read-only\"\nmax_subagents = 4\n",
    );
    let before = home.files();
    let report = home.doctor(&[]);
    for (name, saved, effective) in [
        ("sandbox_mode", "workspace-write", "read-only"),
        ("max_subagents", "12", "4"),
    ] {
        let row = setting(&report, name);
        assert_eq!(row["saved"], saved);
        assert_eq!(row["effective"], effective);
        assert_eq!(row["source"], "project");
    }
    assert_eq!(
        report["setup"]["operate_fleet"]["worker_runtime"]["max_subagents"],
        4
    );
    for args in [&["doctor"][..], &["doctor", "--full"]] {
        let output = home.run(args);
        assert!(output.status.success(), "{args:?}");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            text.contains("sandbox_mode = read-only (from project config"),
            "{text}"
        );
        assert!(
            text.contains("max_subagents = 4 (from project config"),
            "{text}"
        );
        assert!(!text.contains("nothing overrides"), "{text}");
    }
    let user_only = home.doctor(&["--no-project-config"]);
    assert_eq!(setting(&user_only, "max_subagents")["effective"], "12");
    assert_eq!(home.files(), before);
    assert!(!home.dir.join("work/.codewhale").exists());
    home.write("work/.codewhale/config.toml", "max_subagents = 3\n");
    let primary = home.doctor(&[]);
    assert_eq!(setting(&primary, "max_subagents")["effective"], "3");
    let flagged = home.doctor(&["--max-subagents", "2"]);
    assert_eq!(setting(&flagged, "max_subagents")["effective"], "2");
    assert_eq!(
        flagged["setup"]["operate_fleet"]["worker_runtime"]["max_subagents"],
        2
    );
}

#[test]
fn doctor_identifies_defaults_and_clamped_saved_limits() {
    let home = Home::new();
    let report = home.doctor(&[]);
    for name in ["provider", "model", "base_url", "max_subagents"] {
        let row = setting(&report, name);
        assert_eq!(row["source"], "default", "{row}");
        assert!(row["saved"].is_null(), "{row}");
    }
    home.write(
        ".codewhale/config.toml",
        "[subagents]\nmax_concurrent = 129\n",
    );
    let report = home.doctor(&[]);
    let row = setting(&report, "max_subagents");
    assert_eq!(row["saved"], "129", "{row}");
    assert_eq!(row["effective"], "128");
    assert_eq!(row["source"], "saved");
    assert!(row["via"].as_str().unwrap().contains("clamped from 129"));
}

#[test]
fn a_cloud_resume_with_extra_text_uses_the_launch_refusal() {
    let home = Home::new();
    let id = "00000000-0000-4000-8000-00000000c10d";
    let output = home.run(&["resume", id, "Fix it"]);
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("Fix it"), "{error}");
    assert!(!error.contains("Usage:"), "{error}");
    assert_eq!(error.lines().count(), 1, "{error}");
}

#[test]
fn doctor_materializes_no_plugins_and_only_applies_requested_repairs() {
    let home = Home::new();
    let before = home.files();
    home.doctor(&[]);
    assert_eq!(home.files(), before);
    home.write(".codewhale/config.toml", "max_subagents = 2\n");
    let before = home.files();
    for args in [
        &["doctor"][..],
        &["doctor", "--full"],
        &["doctor", "--repair-sessions", "--dry-run"],
        &["setup", "--status"],
    ] {
        let output = home.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(home.files(), before, "{args:?}");
    }
    let output = home.run(&["doctor", "--fix", "--yes"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in ["skills", "tools", "plugins"] {
        assert!(home.dir.join(".codewhale").join(name).is_dir(), "{name}");
    }
    assert!(!home.dir.join(".codewhale/builtin-plugins").exists());
    let output = home.run(&["doctor", "--repair-sessions"]);
    assert!(output.status.success());
    assert!(home.dir.join(".codewhale/sessions").is_dir());
    let repaired = home.files();
    let output = home.run(&["doctor", "--repair-sessions", "--dry-run"]);
    assert!(output.status.success());
    assert_eq!(home.files(), repaired);
}
