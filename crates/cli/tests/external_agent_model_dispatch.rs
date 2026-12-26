#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

fn exec(root: &Path, args: &[&str]) -> Output {
    exec_with_env(root, &[], args)
}

fn exec_with_env(root: &Path, env: &[(&str, &str)], args: &[&str]) -> Output {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../engine/tests/fixtures/acp-options-agent.mjs");
    let agents = serde_json::json!([{
        "id": "local-agent", "name": "Local agent", "binary": "node", "args": [fixture]
    }]);
    Command::new(env!("CARGO_BIN_EXE_codewhale"))
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root)
        .env("CODEWHALE_HOME", root.join("codewhale-home"))
        .env("CODEWHALE_SECRET_BACKEND", "file")
        .env("CODEWHALE_NO_UPDATE_CHECK", "1")
        .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
        .env("CODEWHALE_TELEMETRY", "0")
        .env("CODEWHALE_CUSTOM_ACP_AGENTS", agents.to_string())
        .envs(env.iter().copied())
        .current_dir(root.join("workspace"))
        .output()
        .expect("run codewhale")
}

#[test]
fn an_agent_launch_model_reaches_the_agent_and_not_the_provider() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipping: node is not installed");
        return;
    }
    for args in [
        &["exec", "--agent", "local-agent", "--model", "model-b", "hi"][..],
        &["--model", "model-b", "exec", "--agent=local-agent", "hi"],
        &["--agent", "local-agent", "exec", "--model", "model-b", "hi"],
    ] {
        let root = TempDir::new().expect("root");
        std::fs::create_dir(root.path().join("workspace")).expect("workspace");
        let output = exec(root.path(), args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("model=model-b"),
            "{args:?}: {output:?}"
        );
    }
}

#[test]
fn a_provider_model_from_the_environment_is_not_sent_to_the_agent() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipping: node is not installed");
        return;
    }
    for name in ["CODEWHALE_MODEL", "DEEPSEEK_MODEL"] {
        let root = TempDir::new().expect("root");
        std::fs::create_dir(root.path().join("workspace")).expect("workspace");
        let output = exec_with_env(
            root.path(),
            &[(name, "deepseek-v4-flash")],
            &["exec", "--agent", "local-agent", "hi"],
        );
        assert!(output.status.success(), "{name}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("model=model-a"),
            "{name}: {output:?}"
        );
    }
}

#[test]
fn a_provider_launch_still_checks_the_model() {
    let root = TempDir::new().expect("root");
    std::fs::create_dir(root.path().join("workspace")).expect("workspace");
    let output = exec(root.path(), &["exec", "--model", "model-b", "hi"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("model-b"),
        "{output:?}"
    );
}
