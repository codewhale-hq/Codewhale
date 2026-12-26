use super::*;
use reqwest::StatusCode as HttpStatus;

fn options_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../engine/tests/fixtures/acp-options-agent.mjs")
        .canonicalize()
        .expect("the options fixture agent")
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> reqwest::Url {
    let mut url = reqwest::Url::parse(base).expect("a url");
    for (key, value) in pairs {
        url.query_pairs_mut().append_pair(key, value);
    }
    url
}

fn received(workspace: &Path) -> Vec<Value> {
    fs::read_to_string(workspace.join("options-received.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

async fn wait_for_usage_total(
    manager: &SharedRuntimeThreadManager,
    thread_id: &str,
) -> Result<RuntimeEventRecord> {
    for _ in 0..600 {
        let events = manager.events_since_async(thread_id, None).await?;
        if let Some(event) = events.into_iter().find(|event| {
            event.event == "turn.agent_usage" && event.payload["kind"] == "turn_total"
        }) {
            return Ok(event);
        }
        sleep(Duration::from_millis(50)).await;
    }
    bail!("the agent's usage was never recorded")
}

async fn wait_for_idle_turn(
    manager: &SharedRuntimeThreadManager,
    thread_id: &str,
    completed_turns: usize,
) -> Result<()> {
    for _ in 0..600 {
        let events = manager.events_since_async(thread_id, None).await?;
        let done = events
            .iter()
            .filter(|event| event.event == "turn.completed")
            .count();
        let active = manager
            .running_threads()
            .await?
            .into_iter()
            .any(|row| row.thread_id == thread_id && !row.active_turns.is_empty());
        if done >= completed_turns && !active {
            return Ok(());
        }
        sleep(Duration::from_millis(25)).await;
    }
    bail!("the external turn did not settle to idle")
}

#[tokio::test]
async fn the_options_route_offers_the_agents_choices_and_a_chosen_one_reaches_it() -> Result<()> {
    let _env = lock_test_env();
    let _fixture = EnvVarGuard::set("CODEWHALE_ACP_FIXTURE_AGENT", options_fixture());
    let Some((addr, manager, handle)) = spawn_test_server().await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let workspace = tempfile::tempdir()?;
    let cwd = workspace.path().canonicalize()?;
    let url = format!("http://{addr}/v1/agents/external/fixture/options");

    let offered: Value = client
        .get(with_query(&url, &[("cwd", cwd.to_str().unwrap())]))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(offered["agent"]["id"], "fixture");
    let controls = offered["controls"].as_array().unwrap();
    let model = controls.iter().find(|c| c["id"] == "model").unwrap();
    let values: Vec<&str> = model["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["value"].as_str().unwrap())
        .collect();
    assert!(values.len() >= 2, "{values:?}");
    let thought = controls
        .iter()
        .find(|c| c["kind"] == "config" && c["category"] == "thought_level")
        .unwrap();
    let thought_values: Vec<&str> = thought["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["value"].as_str().unwrap())
        .collect();
    assert_eq!(thought["id"], "config:effort");
    assert_eq!(thought["current"], "low");
    assert_eq!(thought_values, ["low", "high"]);
    assert!(controls.iter().any(|c| c["id"] == "mode"));
    assert!(
        controls.iter().any(|c| c["id"] == "config:verbose"
            && c["unavailable"]["code"] == "control_type_unsupported")
    );
    assert!(
        offered["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["action"] == "thought_level_choice" && a["supported"] == true)
    );
    assert!(
        offered["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["action"] == "steering" && a["supported"] == false)
    );
    let leaked = fs::read_to_string(cwd.join("options-env.json"))?;
    assert!(!leaked.contains("CODEWHALE_ACP_FIXTURE_AGENT"));

    for (query, status, code) in [
        (vec![], HttpStatus::BAD_REQUEST, None),
        (vec![("cwd", "relative/dir")], HttpStatus::BAD_REQUEST, None),
        (
            vec![("cwd", "/definitely/not/here")],
            HttpStatus::NOT_FOUND,
            None,
        ),
    ] {
        let response = client.get(with_query(&url, &query)).send().await?;
        assert_eq!(response.status(), status, "{query:?}");
        let body: Value = response.json().await?;
        assert_eq!(body["error"]["code"].as_str(), code, "{body}");
    }
    let unknown = client
        .get(with_query(
            &format!("http://{addr}/v1/agents/external/nope/options"),
            &[("cwd", cwd.to_str().unwrap())],
        ))
        .send()
        .await?;
    assert_eq!(unknown.status(), HttpStatus::NOT_FOUND);
    let body: Value = unknown.json().await?;
    assert_eq!(body["error"]["code"], "unknown_agent");
    let bad_id = client
        .get(with_query(
            &format!("http://{addr}/v1/agents/external/..%2Fsh/options"),
            &[("cwd", cwd.to_str().unwrap())],
        ))
        .send()
        .await?;
    assert!(bad_id.status().is_client_error());

    let chosen = values[1];
    let created: Value = client
        .post(format!("http://{addr}/v1/threads"))
        .json(&json!({
            "workspace": cwd,
            "permission_posture": "ask",
            "executor": {"kind": "acp", "agent_id": "fixture", "thought_level": "high", "config": {"model": chosen}}
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let thread_id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["executor"]["thought_level"], "high");

    let native_thread: Value = client
        .post(format!("http://{addr}/v1/threads"))
        .json(&json!({"workspace": cwd}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let native_id = native_thread["id"].as_str().unwrap();
    let native_thought_refused = client
        .patch(format!("http://{addr}/v1/threads/{native_id}"))
        .json(&json!({"thought_level": "high"}))
        .send()
        .await?;
    assert_eq!(
        native_thought_refused.status(),
        HttpStatus::FAILED_DEPENDENCY
    );
    let native_thought_body: Value = native_thought_refused.json().await?;
    assert_eq!(native_thought_body["error"]["code"], "unsupported_control");

    let refused = client
        .post(format!("http://{addr}/v1/threads/{thread_id}/turns"))
        .json(&json!({"prompt": "x", "model": "other"}))
        .send()
        .await?;
    assert_eq!(refused.status(), HttpStatus::FAILED_DEPENDENCY);
    let body: Value = refused.json().await?;
    assert_eq!(body["error"]["code"], "unsupported_control");

    client
        .post(format!("http://{addr}/v1/threads/{thread_id}/turns"))
        .json(&json!({"prompt": "hello"}))
        .send()
        .await?
        .error_for_status()?;
    let total = wait_for_usage_total(&manager, &thread_id).await?;
    wait_for_idle_turn(&manager, &thread_id, 1).await?;
    assert_eq!(total.payload["source"], "agent reported");
    assert_eq!(total.payload["cost"], "unknown");
    assert_eq!(total.payload["tokens"]["total_tokens"], 150);
    let log = received(&cwd);
    let prompt = log
        .iter()
        .find(|e| e["method"] == "session/prompt")
        .unwrap();
    assert_eq!(prompt["state"]["model"], chosen);
    assert_eq!(prompt["state"]["effort"], "high");

    let summaries: Vec<Value> = client
        .get(format!("http://{addr}/v1/threads/summary"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let summary = summaries
        .iter()
        .find(|row| row["id"] == thread_id)
        .expect("thread summary");
    assert_eq!(summary["executor"]["model"], chosen);
    assert_eq!(summary["executor"]["thought_level"], "high");
    assert_eq!(summary["model"], chosen);

    let rejected_provider = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"model_provider": "openai"}))
        .send()
        .await?;
    assert_eq!(rejected_provider.status(), HttpStatus::FAILED_DEPENDENCY);
    let rejected_provider_body: Value = rejected_provider.json().await?;
    assert_eq!(
        rejected_provider_body["error"]["code"],
        "unsupported_control"
    );

    let rejected_workspace = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"model": values[2], "expected_workspace": "/nonexistent/other"}))
        .send()
        .await?;
    assert_eq!(rejected_workspace.status(), HttpStatus::FORBIDDEN);

    let rejected_switch = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"model": "model-z"}))
        .send()
        .await?;
    assert_eq!(rejected_switch.status(), HttpStatus::FAILED_DEPENDENCY);
    let rejected_body: Value = rejected_switch.json().await?;
    assert_eq!(rejected_body["error"]["code"], "choice_not_offered");

    let rejected_thought = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"thought_level": "ultra"}))
        .send()
        .await?;
    assert_eq!(rejected_thought.status(), HttpStatus::FAILED_DEPENDENCY);
    let rejected_thought_body: Value = rejected_thought.json().await?;
    assert_eq!(rejected_thought_body["error"]["code"], "choice_not_offered");

    let switched_to = values[2];
    let switched: Value = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"model": switched_to}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(switched["executor"]["model"], switched_to);
    assert_eq!(switched["executor"]["thought_level"], "high");
    assert_eq!(switched["model"], switched_to);

    let switched_thought: Value = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"thought_level": "low"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(switched_thought["executor"]["model"], switched_to);
    assert_eq!(switched_thought["executor"]["thought_level"], "low");

    let updated_summaries: Vec<Value> = client
        .get(format!("http://{addr}/v1/threads/summary"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let updated_summary = updated_summaries
        .iter()
        .find(|row| row["id"] == thread_id)
        .expect("updated thread summary");
    assert_eq!(updated_summary["executor"]["model"], switched_to);
    assert_eq!(updated_summary["executor"]["thought_level"], "low");
    assert_eq!(updated_summary["model"], switched_to);
    let events = manager.events_since_async(&thread_id, None).await?;
    assert!(events.iter().any(|event| {
        event.event == "thread.updated"
            && event.payload["changes"]["executor"]["model"] == switched_to
            && event.payload["changes"]["model"] == switched_to
    }));
    assert!(events.iter().any(|event| {
        event.event == "thread.updated"
            && event.payload["changes"]["executor"]["thought_level"] == "low"
    }));

    client
        .post(format!("http://{addr}/v1/threads/{thread_id}/turns"))
        .json(&json!({"prompt": "second"}))
        .send()
        .await?
        .error_for_status()?;
    wait_for_idle_turn(&manager, &thread_id, 2).await?;
    let second_log = received(&cwd);
    let second_prompt = second_log
        .iter()
        .rfind(|e| e["method"] == "session/prompt")
        .unwrap();
    assert_eq!(second_prompt["state"]["model"], switched_to);
    assert_eq!(second_prompt["state"]["effort"], "low");

    let long_valid_len = "x".repeat(100);
    let long_unoffered = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"thought_level": long_valid_len}))
        .send()
        .await?;
    assert_eq!(long_unoffered.status(), HttpStatus::FAILED_DEPENDENCY);
    let long_unoffered_body: Value = long_unoffered.json().await?;
    assert_eq!(long_unoffered_body["error"]["code"], "choice_not_offered");

    let too_long_thought = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"thought_level": "x".repeat(129)}))
        .send()
        .await?;
    assert_eq!(too_long_thought.status(), HttpStatus::BAD_REQUEST);

    let combined_failed = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"model": values[0], "thought_level": "invalid"}))
        .send()
        .await?;
    assert_eq!(combined_failed.status(), HttpStatus::FAILED_DEPENDENCY);
    let combined_failed_body: Value = combined_failed.json().await?;
    assert_eq!(combined_failed_body["error"]["code"], "choice_not_offered");

    let after_rollback_summaries: Vec<Value> = client
        .get(format!("http://{addr}/v1/threads/summary"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let after_rollback_row = after_rollback_summaries
        .iter()
        .find(|row| row["id"] == thread_id)
        .expect("thread summary after rollback");
    assert_eq!(after_rollback_row["executor"]["model"], switched_to);
    assert_eq!(after_rollback_row["executor"]["thought_level"], "low");

    client
        .post(format!("http://{addr}/v1/threads/{thread_id}/turns"))
        .json(&json!({"prompt": "after rollback"}))
        .send()
        .await?
        .error_for_status()?;
    wait_for_idle_turn(&manager, &thread_id, 3).await?;
    let rollback_log = received(&cwd);
    let rollback_prompt = rollback_log
        .iter()
        .rfind(|e| e["method"] == "session/prompt")
        .unwrap();
    assert_eq!(rollback_prompt["state"]["model"], switched_to);
    assert_eq!(rollback_prompt["state"]["effort"], "low");

    assert!(manager.stop_external_agent(&thread_id).await?);
    let plan_file = cwd.join("options-fixture.json");
    fs::write(
        &plan_file,
        json!({"efforts_by_model": {(values[0]): null}}).to_string(),
    )?;
    let stopped_switch: Value = client
        .patch(format!("http://{addr}/v1/threads/{thread_id}"))
        .json(&json!({"model": values[0]}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(stopped_switch["executor"]["model"], values[0]);
    assert!(stopped_switch["executor"]["thought_level"].is_null());

    client
        .post(format!("http://{addr}/v1/threads/{thread_id}/turns"))
        .json(&json!({"prompt": "after stopped model switch"}))
        .send()
        .await?
        .error_for_status()?;
    wait_for_idle_turn(&manager, &thread_id, 4).await?;
    let stopped_switch_log = received(&cwd);
    let stopped_switch_prompt = stopped_switch_log
        .iter()
        .rfind(|e| e["method"] == "session/prompt")
        .unwrap();
    assert_eq!(stopped_switch_prompt["state"]["model"], values[0]);
    assert!(manager.stop_external_agent(&thread_id).await?);
    fs::remove_file(&plan_file)?;

    let default_thread: Value = client
        .post(format!("http://{addr}/v1/threads"))
        .json(&json!({
            "workspace": cwd,
            "executor": {"kind": "acp", "agent_id": "fixture"}
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let default_id = default_thread["id"].as_str().unwrap().to_string();
    client
        .post(format!("http://{addr}/v1/threads/{default_id}/turns"))
        .json(&json!({"prompt": "default model turn"}))
        .send()
        .await?
        .error_for_status()?;
    wait_for_idle_turn(&manager, &default_id, 1).await?;
    let default_summary: Vec<Value> = client
        .get(format!("http://{addr}/v1/threads/summary"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let default_row = default_summary
        .iter()
        .find(|row| row["id"] == default_id)
        .expect("default thread summary");
    assert_eq!(default_row["executor"]["model"], values[0]);
    assert_eq!(default_row["executor"]["thought_level"], "low");
    assert_eq!(default_row["model"], values[0]);

    let stale = client
        .post(format!("http://{addr}/v1/threads"))
        .json(&json!({
            "workspace": cwd,
            "executor": {"kind": "acp", "agent_id": "fixture", "config": {"model": "model-z"}}
        }))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    let stale_id = stale["id"].as_str().unwrap();
    let response = client
        .post(format!("http://{addr}/v1/threads/{stale_id}/turns"))
        .json(&json!({"prompt": "x"}))
        .send()
        .await?;
    assert_eq!(response.status(), HttpStatus::FAILED_DEPENDENCY);
    let body: Value = response.json().await?;
    assert_eq!(body["error"]["code"], "choice_not_offered");

    let model_scoped: Value = client
        .get(with_query(
            &url,
            &[("cwd", cwd.to_str().unwrap()), ("model", chosen)],
        ))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        model_scoped["controls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "model")
            .unwrap()["current"],
        values[0]
    );
    assert!(
        model_scoped["controls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "mode")
    );
    let invalid_model_query = client
        .get(with_query(
            &url,
            &[("cwd", cwd.to_str().unwrap()), ("model", "bad\nmodel")],
        ))
        .send()
        .await?;
    assert_eq!(invalid_model_query.status(), HttpStatus::BAD_REQUEST);

    handle.abort();
    Ok(())
}

mod sign_in;
