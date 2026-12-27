use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};

const SECRET: &str = "fixture-login-secret";

struct SignInFixture {
    root: tempfile::TempDir,
    manager: RuntimeThreadManager,
    _agent: EnvVarGuard,
}

impl SignInFixture {
    fn new(plan: Value) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let agent_home = root.path().join("agent");
        std::fs::create_dir_all(&agent_home)?;
        std::fs::create_dir_all(root.path().join("work"))?;
        let script = agent_home.join("acp-sign-in-agent.mjs");
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp-sign-in-agent.mjs"),
            &script,
        )?;
        std::fs::write(agent_home.join("sign-in-plan.json"), plan.to_string())?;
        let agent = EnvVarGuard::set(FIXTURE_AGENT_ENV, script);
        let manager = test_manager(root.path().join("runtime"))?;
        Ok(Self {
            root,
            manager,
            _agent: agent,
        })
    }

    fn received(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.path().join("agent/sign-in-received.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn count(&self, method: &str) -> usize {
        self.received()
            .iter()
            .filter(|entry| entry["method"] == method)
            .count()
    }

    async fn wait_for(&self, method: &str) -> Result<()> {
        for _ in 0..400 {
            if self.count(method) > 0 {
                return Ok(());
            }
            sleep(Duration::from_millis(25)).await;
        }
        bail!("the fixture never received {method}")
    }

    fn assert_no_agent_process_or_secret_left(&self) {
        for entry in self.received() {
            let pid = entry["pid"].as_u64().expect("a pid");
            assert!(!pid_alive(pid), "agent process {pid} was left running");
        }
        let mut dirs = vec![self.root.path().join("runtime")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    assert!(
                        !String::from_utf8_lossy(&bytes).contains(SECRET),
                        "{} holds the agent's login",
                        path.display()
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn a_chosen_sign_in_runs_in_the_agent_and_the_next_turn_starts() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = lock_test_env();
    let fixture = SignInFixture::new(json!({}))?;
    let manager = &fixture.manager;
    let thread = manager
        .create_thread(fixture_thread_request(
            &fixture.root.path().join("work"),
            "ask",
        ))
        .await?;

    let refused = manager
        .start_turn(&thread.id, prompt("hello"))
        .await
        .unwrap_err();
    assert_eq!(refusal_code(&refused), Some("needs_sign_in"));
    assert_eq!(fixture.count("authenticate"), 0);
    assert_eq!(fixture.received()[0]["terminal"], false);

    let offer = manager
        .external_agent_sign_in_offer(FIXTURE_AGENT_ID, None, false)
        .await?;
    let ids: Vec<&str> = offer.methods.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["browser"]);
    assert_eq!(
        fixture.count("authenticate"),
        0,
        "listing the methods never starts one"
    );

    for refused in ["key", "setup", "nope"] {
        let error = manager
            .sign_in_external_agent(FIXTURE_AGENT_ID, None, refused, CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(refusal_code(&error), Some("sign_in_method_not_offered"));
    }
    assert_eq!(fixture.count("authenticate"), 0);

    manager
        .sign_in_external_agent(FIXTURE_AGENT_ID, None, "browser", CancellationToken::new())
        .await?;
    let sent: Vec<Value> = fixture
        .received()
        .into_iter()
        .filter(|entry| entry["method"] == "authenticate")
        .collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["params"], json!({ "methodId": "browser" }));
    assert_eq!(
        crate::fleet::agents::sign_in_status(FIXTURE_AGENT_ID),
        "signed_in"
    );
    fixture.assert_no_agent_process_or_secret_left();

    let turn = manager.start_turn(&thread.id, prompt("hello")).await?;
    let turn = wait_for_turn(manager, &turn.id).await?;
    assert_eq!(turn.status, RuntimeTurnStatus::Completed);
    assert_eq!(fixture.count("authenticate"), 1);
    manager.stop_external_agent(&thread.id).await?;
    Ok(())
}

#[tokio::test]
async fn cancelling_a_sign_in_stops_the_agent_and_says_so() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = lock_test_env();
    let fixture = SignInFixture::new(json!({ "outcome": "hang" }))?;
    let cancel = CancellationToken::new();
    let signing_in = tokio::spawn({
        let manager = fixture.manager.clone();
        let cancel = cancel.clone();
        async move {
            manager
                .sign_in_external_agent(FIXTURE_AGENT_ID, None, "browser", cancel)
                .await
        }
    });
    fixture.wait_for("authenticate").await?;

    let second = fixture
        .manager
        .sign_in_external_agent(FIXTURE_AGENT_ID, None, "browser", CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(refusal_code(&second), Some("sign_in_running"));

    cancel.cancel();
    let error = signing_in.await?.unwrap_err();
    assert_eq!(refusal_code(&error), Some("sign_in_cancelled"));
    assert!(error.to_string().contains("was cancelled"), "{error}");
    fixture.assert_no_agent_process_or_secret_left();
    Ok(())
}

#[tokio::test]
async fn abandoning_or_shutting_down_a_sign_in_ends_its_process() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = lock_test_env();
    let fixture = SignInFixture::new(json!({ "outcome": "hang" }))?;
    let start = || {
        let manager = fixture.manager.clone();
        tokio::spawn(async move {
            manager
                .sign_in_external_agent(FIXTURE_AGENT_ID, None, "browser", CancellationToken::new())
                .await
        })
    };
    let abandoned = start();
    fixture.wait_for("authenticate").await?;
    abandoned.abort();
    let pid = fixture.received()[0]["pid"].as_u64().expect("a pid");
    for _ in 0..400 {
        if !pid_alive(pid) {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }
    fixture.assert_no_agent_process_or_secret_left();

    let mut running = start();
    for _ in 0..400 {
        if fixture.count("authenticate") > 1 {
            break;
        }
        if running.is_finished() {
            running = start();
        }
        sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(fixture.count("authenticate"), 2);
    fixture.manager.shutdown_and_wait().await?;
    let error = running.await?.unwrap_err();
    assert_eq!(refusal_code(&error), Some("sign_in_cancelled"));
    fixture.assert_no_agent_process_or_secret_left();
    Ok(())
}

#[tokio::test]
async fn a_sign_in_that_fails_or_times_out_reports_which() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = lock_test_env();
    {
        let fixture = SignInFixture::new(json!({ "outcome": "fail" }))?;
        let error = fixture
            .manager
            .sign_in_external_agent(FIXTURE_AGENT_ID, None, "browser", CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(refusal_code(&error), Some("sign_in_failed"));
        assert!(
            error.to_string().contains("the browser page was closed"),
            "{error}"
        );
        assert!(!error.to_string().contains(SECRET), "{error}");
        fixture.assert_no_agent_process_or_secret_left();
    }
    let fixture = SignInFixture::new(json!({ "outcome": "hang" }))?;
    let error = fixture
        .manager
        .sign_in_external_agent_within(
            FIXTURE_AGENT_ID,
            None,
            "browser",
            CancellationToken::new(),
            Duration::from_millis(300),
        )
        .await
        .unwrap_err();
    assert_eq!(refusal_code(&error), Some("sign_in_timed_out"));
    fixture.assert_no_agent_process_or_secret_left();
    Ok(())
}

#[tokio::test]
async fn an_agent_without_a_method_offers_none_and_cannot_be_signed_in() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = lock_test_env();
    let fixture = SignInFixture::new(json!({ "no_methods": true }))?;
    let offer = fixture
        .manager
        .external_agent_sign_in_offer(FIXTURE_AGENT_ID, None, true)
        .await?;
    assert!(offer.methods.is_empty());
    let error = fixture
        .manager
        .sign_in_external_agent(FIXTURE_AGENT_ID, None, "browser", CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(refusal_code(&error), Some("sign_in_method_not_offered"));
    assert_eq!(fixture.count("authenticate"), 0);
    fixture.assert_no_agent_process_or_secret_left();
    Ok(())
}

#[tokio::test]
async fn a_terminal_sign_in_reruns_the_agents_own_program_with_its_arguments() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = lock_test_env();
    let fixture = SignInFixture::new(json!({}))?;
    let offer = fixture
        .manager
        .external_agent_sign_in_offer(FIXTURE_AGENT_ID, None, true)
        .await?;
    let ids: Vec<&str> = offer.methods.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["browser", "setup"]);
    assert!(offer.terminal_command("browser").is_none());
    let shown = offer.terminal_command_text("setup").expect("a command");
    assert!(shown.starts_with("FIXTURE_MODE=guided "), "{shown}");
    assert!(shown.ends_with("acp-sign-in-agent.mjs --setup"), "{shown}");

    let _secret = EnvVarGuard::set("CODEWHALE_TEST_SECRET", "must-not-travel");
    let mut command = offer.terminal_command("setup").expect("a command");
    assert!(
        command
            .get_envs()
            .all(|(name, _)| name != "CODEWHALE_TEST_SECRET")
    );
    assert!(command.status()?.success());
    let entry = fixture.received().pop().expect("the terminal run");
    assert_eq!(entry["method"], "terminal");
    assert_eq!(entry["args"], json!(["--setup"]));
    assert_eq!(entry["mode"], "guided");
    assert_eq!(fixture.count("authenticate"), 0);
    Ok(())
}

#[tokio::test]
async fn a_finished_sign_in_leaves_the_browser_it_opened_running() -> Result<()> {
    if !node_available().await {
        return Ok(());
    }
    let _env = lock_test_env();
    let fixture = SignInFixture::new(json!({ "browser": true }))?;
    fixture
        .manager
        .sign_in_external_agent(FIXTURE_AGENT_ID, None, "browser", CancellationToken::new())
        .await?;
    let browser = fixture
        .received()
        .iter()
        .find_map(|entry| entry["browser"].as_u64())
        .expect("the opened browser");
    let survived = pid_alive(browser);
    let _ = std::process::Command::new("kill")
        .arg(browser.to_string())
        .status();
    assert!(survived, "finishing the sign-in closed the browser");
    fixture.assert_no_agent_process_or_secret_left();
    Ok(())
}
