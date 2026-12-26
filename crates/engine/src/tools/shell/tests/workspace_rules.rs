use super::*;

struct Fixture {
    _temp: tempfile::TempDir,
    project: PathBuf,
    side: PathBuf,
}

fn fixture() -> Fixture {
    let temp = crate::test_support::sandbox_visible_tempdir();
    let base = temp.path().canonicalize().expect("canonical");
    let project = base.join("project");
    let side = base.join("side");
    for (root, rule) in [(&project, "outer"), (&side, "own")] {
        std::fs::create_dir_all(root.join(".codewhale")).expect("settings folder");
        std::fs::create_dir_all(root.join("part/.git")).expect("inner repository");
        std::fs::write(
            root.join(".codewhale/sandbox.toml"),
            format!("deny = [\"{rule}/*\"]\n"),
        )
        .expect("settings");
        std::fs::create_dir(root.join(rule)).expect("folder");
        std::fs::write(root.join(rule).join("value"), format!("closed-{rule}\n")).expect("value");
        std::fs::write(root.join("readme"), "shown\n").expect("readme");
    }
    Fixture {
        _temp: temp,
        project,
        side,
    }
}

async fn output_in(workspace: &Path, session: &Path, command: &str) -> Option<String> {
    let shell = new_shared_shell_manager(session.to_path_buf());
    shell
        .lock()
        .expect("shell manager")
        .configured_sandbox_type()?;
    let context = ToolContext::new(workspace)
        .with_shell_manager(shell)
        .with_elevated_sandbox_policy(ExecutionSandboxPolicy::default());
    let result = LowercaseBashTool
        .execute(json!({"command": command, "cwd": "part"}), &context)
        .await;
    Some(match result {
        Ok(result) => result.content,
        Err(error) => error.to_string(),
    })
}

#[tokio::test]
async fn a_command_in_an_inner_repository_keeps_the_workspace_rules() {
    let fixture = fixture();
    let command = "cat ../readme; cat ../outer/value; true";
    if let Some(output) = output_in(&fixture.project, &fixture.project, command).await {
        assert!(output.contains("shown"), "{output}");
        assert!(!output.contains("closed-outer"), "{output}");
    }
}

#[tokio::test]
async fn an_agent_in_its_own_worktree_keeps_its_rules_and_the_session_rules() {
    let fixture = fixture();
    let command = "cat ../readme; cat ../own/value ../../project/outer/value; true";
    if let Some(output) = output_in(&fixture.side, &fixture.project, command).await {
        assert!(output.contains("shown"), "{output}");
        assert!(!output.contains("closed-"), "{output}");
    }
}

#[test]
fn a_runner_keeps_the_rules_of_its_project_and_of_the_session() {
    let fixture = fixture();
    let manager = ShellManager::new(fixture.project.clone());
    if manager.configured_sandbox_type().is_none() {
        return;
    }
    let prepared = manager.prepare_runner(
        "/bin/cat",
        ["../readme", "../own/value", "../../project/outer/value"]
            .map(str::to_string)
            .to_vec(),
        &fixture.side.join("part"),
        &fixture.side,
        Duration::from_secs(15),
        None,
    );
    let output = Command::new(prepared.program())
        .args(prepared.args())
        .current_dir(&prepared.cwd)
        .output()
        .expect("run");
    let shown = String::from_utf8_lossy(&output.stdout);
    assert!(shown.contains("shown"), "{output:?}");
    assert!(!shown.contains("closed-"), "{output:?}");
}
