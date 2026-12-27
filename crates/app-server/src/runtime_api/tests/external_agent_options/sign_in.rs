use super::super::*;
use reqwest::StatusCode as HttpStatus;

fn install_fixture(root: &Path, plan: Value) -> Result<PathBuf> {
    let script = root.join("acp-sign-in-agent.mjs");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../engine/tests/fixtures/acp-sign-in-agent.mjs"),
        &script,
    )?;
    fs::write(root.join("sign-in-plan.json"), plan.to_string())?;
    Ok(script)
}

fn authenticate_pids(root: &Path) -> Vec<u64> {
    fs::read_to_string(root.join("sign-in-received.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| entry["method"] == "authenticate")
        .filter_map(|entry| entry["pid"].as_u64())
        .collect()
}

fn pid_alive(pid: u64) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[tokio::test]
async fn the_sign_in_route_lists_methods_and_runs_only_a_chosen_one() -> Result<()> {
    let _env = lock_test_env();
    let agent = tempfile::tempdir()?;
    let _fixture = EnvVarGuard::set(
        "CODEWHALE_ACP_FIXTURE_AGENT",
        install_fixture(agent.path(), json!({}))?,
    );
    let Some((addr, _manager, handle)) = spawn_test_server().await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let url = format!("http://{addr}/v1/agents/external/fixture/sign-in");

    let offer: Value = client
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(offer["agent_id"], "fixture");
    assert_eq!(
        offer["methods"],
        json!([{
            "id": "browser",
            "name": "Fixture browser sign-in",
            "description": "Opens a page",
            "type": "agent",
        }])
    );
    assert!(authenticate_pids(agent.path()).is_empty());

    let refused = client
        .post(&url)
        .json(&json!({ "method_id": "setup" }))
        .send()
        .await?;
    assert_eq!(refused.status(), HttpStatus::CONFLICT);
    let body: Value = refused.json().await?;
    assert_eq!(body["error"]["code"], "sign_in_method_not_offered");
    let empty = client
        .post(&url)
        .json(&json!({ "method_id": "" }))
        .send()
        .await?;
    assert_eq!(empty.status(), HttpStatus::BAD_REQUEST);

    let done: Value = client
        .post(&url)
        .json(&json!({ "method_id": "browser" }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        done,
        json!({ "agent_id": "fixture", "status": "signed_in" })
    );
    assert_eq!(authenticate_pids(agent.path()).len(), 1);
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn dropping_the_sign_in_request_cancels_it() -> Result<()> {
    let _env = lock_test_env();
    let agent = tempfile::tempdir()?;
    let _fixture = EnvVarGuard::set(
        "CODEWHALE_ACP_FIXTURE_AGENT",
        install_fixture(agent.path(), json!({ "outcome": "hang" }))?,
    );
    let Some((addr, _manager, handle)) = spawn_test_server().await? else {
        return Ok(());
    };
    let url = format!("http://{addr}/v1/agents/external/fixture/sign-in");
    let request = tokio::spawn(async move {
        codewhale_release::tls::reqwest_client()
            .post(url)
            .json(&json!({ "method_id": "browser" }))
            .send()
            .await
    });
    let mut pid = None;
    for _ in 0..400 {
        pid = authenticate_pids(agent.path()).first().copied();
        if pid.is_some() {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }
    let pid = pid.context("the sign-in never started")?;
    request.abort();
    for _ in 0..400 {
        if !pid_alive(pid) {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }
    assert!(!pid_alive(pid), "the agent outlived the dropped request");
    handle.abort();
    Ok(())
}
