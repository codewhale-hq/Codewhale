use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::qa_harness::harness::{Harness, SealedWorkspace, make_sealed_workspace};
use super::qa_harness::keys;

fn launch_local_agent(extra_args: &[&str]) -> Option<(SealedWorkspace, Harness)> {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipping: node is not installed");
        return None;
    }
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../engine/tests/fixtures/acp-options-agent.mjs");
    let agents = serde_json::json!([{
        "id": "local-agent", "name": "Local agent", "binary": "node", "args": [fixture]
    }]);
    let workspace = make_sealed_workspace().expect("sealed workspace");
    std::fs::write(workspace.home().join(".codewhale/.onboarded"), "").unwrap();
    std::fs::write(
        workspace.home().join(".codewhale/config.toml"),
        "[notifications]\nmethod = \"off\"\ncompletion_sound = \"off\"\n",
    )
    .unwrap();
    workspace.trust_workspace().unwrap();
    let mut args = vec![
        "--workspace",
        workspace.workspace().to_str().unwrap(),
        "--no-project-config",
        "--skip-onboarding",
        "--fresh",
        "--agent",
        "local-agent",
    ];
    args.extend_from_slice(extra_args);
    let mut tui = Harness::builder(Harness::codewhale_binary())
        .cwd(workspace.workspace())
        .clear_env()
        .seal_home(workspace.home())
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("CODEWHALE_CUSTOM_ACP_AGENTS", agents.to_string())
        .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
        .env("CODEWHALE_NO_UPDATE_CHECK", "1")
        .env("NO_ANIMATIONS", "1")
        .args(args)
        .size(32, 100)
        .spawn()
        .expect("start TUI");
    wait_for(&mut tui, "Started session with Local agent");
    tui.wait_for_idle(Duration::from_millis(500), Duration::from_secs(20))
        .unwrap();
    Some((workspace, tui))
}

fn wait_for(tui: &mut Harness, needle: &str) {
    tui.wait_for_text(needle, Duration::from_secs(20))
        .unwrap_or_else(|error| panic!("{error}\n{}", tui.diagnostics()));
}

fn submit(tui: &mut Harness, line: &str, expected: &str) {
    tui.type_line(line).unwrap();
    wait_for(tui, expected);
    tui.wait_for_idle(Duration::from_millis(500), Duration::from_secs(20))
        .unwrap();
}

fn prompt(workspace: &SealedWorkspace, tui: &mut Harness, line: &str, count: usize) {
    tui.type_line(line).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while prompted_models(workspace).len() < count {
        assert!(Instant::now() < deadline, "{}", tui.diagnostics());
        tui.wait_for_idle(Duration::from_millis(200), Duration::from_secs(20))
            .unwrap();
    }
    tui.wait_for_idle(Duration::from_millis(500), Duration::from_secs(20))
        .unwrap();
}

fn open_model_list(tui: &mut Harness) {
    tui.type_line("/model").unwrap();
    wait_for(tui, "model-c");
    wait_for(tui, "Codewhale · Switch provider or model");
    tui.wait_for_idle(Duration::from_millis(500), Duration::from_secs(20))
        .unwrap();
}

fn prompted_models(workspace: &SealedWorkspace) -> Vec<String> {
    std::fs::read_to_string(workspace.workspace().join("options-received.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|entry| entry["method"] == "session/prompt")
        .map(|entry| {
            entry["state"]["model"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

#[test]
fn an_interactive_agent_launch_uses_the_model_named_on_the_command_line() {
    let Some((_workspace, mut tui)) = launch_local_agent(&["--model", "model-b"]) else {
        return;
    };
    submit(&mut tui, "ping-alpha", "model=model-b");
    wait_for(&mut tui, "Local agent · model-b");
    tui.shutdown();
}

#[test]
fn slash_model_lists_and_switches_the_agents_own_models() {
    let Some((workspace, mut tui)) = launch_local_agent(&[]) else {
        return;
    };
    open_model_list(&mut tui);
    tui.send(keys::key::down()).unwrap();
    tui.send(keys::key::enter()).unwrap();
    wait_for(&mut tui, "Model is now Local agent · model-b");
    prompt(&workspace, &mut tui, "ping-alpha", 1);
    open_model_list(&mut tui);
    tui.send(keys::key::enter()).unwrap();
    prompt(&workspace, &mut tui, "ping-delta", 2);
    open_model_list(&mut tui);
    tui.send(keys::key::text("4")).unwrap();
    wait_for(&mut tui, "Choose a model");
    tui.wait_for_idle(Duration::from_millis(1500), Duration::from_secs(20))
        .unwrap();
    tui.send(keys::key::enter()).unwrap();
    prompt(&workspace, &mut tui, "ping-echo", 3);
    assert_eq!(prompted_models(&workspace), ["model-b"; 3]);
    submit(&mut tui, "/model nope", "does not offer");
    submit(
        &mut tui,
        "/model model-c",
        "Model is now Local agent · model-c",
    );
    submit(&mut tui, "ping-bravo", "model=model-c");
    submit(&mut tui, "/model model-b", "(was Local agent · model-c)");
    prompt(&workspace, &mut tui, "ping-charlie", 5);
    assert_eq!(prompted_models(&workspace)[3..], ["model-c", "model-b"]);
    tui.shutdown();
}

#[test]
fn a_switch_the_agent_does_not_apply_is_refused() {
    let Some((workspace, mut tui)) = launch_local_agent(&[]) else {
        return;
    };
    std::fs::write(
        workspace.workspace().join("options-fixture.json"),
        r#"{"keep_current_model":true}"#,
    )
    .unwrap();
    submit(&mut tui, "ping-alpha", "model=model-a");
    wait_for(&mut tui, "Local agent · model-a");
    submit(&mut tui, "/model model-b", "did not confirm model");
    tui.type_line("ping-bravo").unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while prompted_models(&workspace).len() < 2 {
        assert!(Instant::now() < deadline, "{}", tui.diagnostics());
        tui.wait_for_idle(Duration::from_millis(200), Duration::from_secs(20))
            .unwrap();
    }
    assert_eq!(prompted_models(&workspace), ["model-a", "model-a"]);
    tui.shutdown();
}
