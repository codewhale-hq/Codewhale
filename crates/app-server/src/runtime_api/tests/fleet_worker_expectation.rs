use super::*;

#[test]
fn a_changed_fleet_assignment_is_a_coded_conflict() {
    for action in ["interrupt", "stop"] {
        let err = codewhale_engine::fleet::manager::FleetControlError::AssignmentChanged {
            worker_id: "worker".into(),
        };
        let response = fleet_interrupt_error(action, "worker", err.into());
        assert_eq!(response.status, StatusCode::CONFLICT);
        assert_eq!(response.code.as_deref(), Some("worker_assignment_changed"));
    }
}

#[tokio::test]
async fn fleet_worker_actions_act_only_on_the_assignment_the_caller_reviewed() -> Result<()> {
    let root = std::env::temp_dir().join(format!("codewhale-fleet-expected-{}", Uuid::new_v4()));
    let workspace = root.join("workspace");
    codewhale_engine::test_support::trust_workspace(&workspace);
    let sub_agent_manager = runtime_api_sub_agent_manager(&workspace, 2)?;
    let manager = FleetManager::open(&workspace)?
        .with_sub_agent_manager(sub_agent_manager.clone())
        .with_session_model(DEFAULT_TEXT_MODEL)
        .with_route_config(test_fleet_route_config());
    let report = manager.create_run(
        serde_json::from_value(json!({
            "name": "expected assignment",
            "tasks": [{
                "id": "task-a",
                "name": "Task A",
                "instructions": "Stay running for inspection.",
                "worker": {
                    "role": "reviewer",
                    "tool_profile": "read-only",
                    "tools": ["rg"],
                    "capabilities": ["fleet"],
                },
            }],
        }))?,
        1,
    )?;
    let fake_codewhale = write_fake_fleet_binary(&root, &root.join("restarted-worker-ran"))?;
    let worker_id = report.worker_ids[0].clone();
    let run_id = report.run_id.0.clone();
    let Some((addr, _runtime_threads, handle)) =
        spawn_test_server_with_root_token_mobile_workspace_and_subagents(
            root.clone(),
            root.join("sessions"),
            None,
            false,
            workspace,
            Some(sub_agent_manager.clone()),
            Some(fake_codewhale.display().to_string()),
        )
        .await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let action = |verb: &str| format!("http://{addr}/v1/fleet/workers/{worker_id}/{verb}");
    let leased = |manager: &FleetManager| -> Result<u32> {
        let state = manager.rebuild_state()?;
        let task = state
            .tasks
            .values()
            .find(|task| task.entry.run_id == report.run_id && task.entry.task_id == "task-a")
            .context("missing Fleet task")?;
        assert_eq!(task.status, FleetTaskLedgerStatus::Leased);
        assert_eq!(task.leased_to.as_deref(), Some(worker_id.as_str()));
        Ok(task.entry.attempts)
    };
    let attempt = leased(&manager)?;

    for verb in ["interrupt", "stop", "restart"] {
        for expected in [
            json!({ "expected_run_id": "another-run" }),
            json!({ "expected_task_id": "another-task" }),
            json!({ "expected_attempt": attempt + 1 }),
            json!({
                "expected_run_id": run_id,
                "expected_task_id": "task-a",
                "expected_attempt": attempt + 1,
            }),
        ] {
            let response = client.post(action(verb)).json(&expected).send().await?;
            assert_eq!(
                response.status(),
                reqwest::StatusCode::CONFLICT,
                "{verb} {expected}"
            );
            let body: serde_json::Value = response.json().await?;
            assert_eq!(
                body["error"]["code"], "worker_assignment_changed",
                "{verb} {expected}"
            );
            assert_eq!(leased(&manager)?, attempt, "{verb} {expected}");
        }
    }

    let unknown_field = client
        .post(action("stop"))
        .json(&json!({ "task_id": "task-a" }))
        .send()
        .await?;
    assert!(unknown_field.status().is_client_error());
    assert_eq!(leased(&manager)?, attempt);

    let stopped: serde_json::Value = client
        .post(action("stop"))
        .json(&json!({
            "expected_run_id": run_id,
            "expected_task_id": "task-a",
            "expected_attempt": attempt,
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(stopped["action"], "stop");
    assert_eq!(stopped["worker"]["last_error"], "cancelled by operator");
    let state = manager.rebuild_state()?;
    let task = state
        .tasks
        .values()
        .find(|task| task.entry.run_id == report.run_id && task.entry.task_id == "task-a")
        .context("missing Fleet task")?;
    assert_eq!(task.status, FleetTaskLedgerStatus::Cancelled);

    handle.abort();
    Ok(())
}
