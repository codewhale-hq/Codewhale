use super::*;

#[tokio::test]
async fn fleet_receipt_api_list_and_get_round_trip_agent_mail() -> Result<()> {
    use codewhale_engine::fleet::ledger::FleetLedger;
    use codewhale_engine::fleet::task_spec::FleetTaskVerificationInput;
    use codewhale_engine::fleet::task_spec::{
        FleetTaskSpecDocument, FleetTaskVerification, prepare_verification_receipt,
    };
    use codewhale_protocol::fleet::{FleetScore, FleetTaskResult};

    let root = std::env::temp_dir().join(format!("codewhale-receipt-api-{}", Uuid::new_v4()));
    let workspace = root.join("workspace");
    codewhale_engine::test_support::trust_workspace(&workspace);

    let sessions_dir = root.join("sessions");
    let Some((addr, _runtime_threads, handle)) =
        spawn_test_server_with_root_token_mobile_workspace(
            root.clone(),
            sessions_dir.clone(),
            None,
            false,
            workspace.clone(),
        )
        .await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();

    let coordinator: Value = client
        .post(format!("http://{addr}/v1/threads"))
        .json(&json!({"workspace": workspace}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let coordinator_id = coordinator["id"]
        .as_str()
        .context("missing coordinator thread")?;

    let task = codewhale_protocol::fleet::FleetTaskSpec {
        id: "task-receipt".to_string(),
        name: "Receipt Task".to_string(),
        description: None,
        objective: Some("Test receipt API".to_string()),
        instructions: "run tests".to_string(),
        worker: Some(codewhale_protocol::fleet::FleetTaskWorkerProfile {
            route_version: None,
            provider: None,
            agent_profile: None,
            expected_revision: None,
            role: Some("reviewer".to_string()),
            loadout: None,
            model_class: None,
            model: None,
            external_agent: None,
            external_agent_transport: None,
            tool_profile: Some("read-only".to_string()),
            tools: Vec::new(),
            capabilities: Vec::new(),
        }),
        workspace: None,
        input_files: Vec::new(),
        context: Vec::new(),
        budget: None,
        tags: Vec::new(),
        expected_artifacts: Vec::new(),
        scorer: None,
        retry_policy: None,
        alert_policy: None,
        timeout_seconds: None,
        metadata: std::collections::BTreeMap::new(),
    };
    let manager = codewhale_engine::fleet::manager::FleetManager::open(&workspace)?
        .with_session_model(codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL)
        .with_route_config(test_fleet_route_config());
    let report = manager.create_queued_run_with_descriptor(
        FleetTaskSpecDocument {
            name: Some("receipt-api-smoke".to_string()),
            labels: std::collections::BTreeMap::new(),
            security_policy: None,
            workers: Vec::new(),
            tasks: vec![task.clone()],
            usage_ceiling: None,
        },
        1,
        ManagedFleetRunDescriptor {
            coordinator_thread_id: Some(coordinator_id.into()),
            ..Default::default()
        },
    )?;
    let run_id = report.run_id.clone();
    manager.start_run(&run_id)?;

    // Directly record a synthetic receipt so we don't need a live worker.
    let ledger = FleetLedger::open(&workspace)?;
    let second = manager.create_run(
        FleetTaskSpecDocument {
            name: Some("second-mission".into()),
            labels: std::collections::BTreeMap::new(),
            security_policy: None,
            workers: Vec::new(),
            tasks: vec![task],
            usage_ceiling: None,
        },
        1,
    )?;
    let leased_worker = report.worker_ids[0].clone();
    let verification_input = FleetTaskVerificationInput {
        run_id: run_id.clone(),
        task_id: "task-receipt".to_string(),
        worker_id: leased_worker.clone(),
        attempt: 1,
        exit_code: Some(0),
        artifacts: Vec::new(),
        final_answer: None,
        saved_session_id: Some("membership-session".into()),
        resolved_route: None,
        effective_permissions: None,
    };
    let receipt = prepare_verification_receipt(
        &workspace,
        &verification_input,
        FleetTaskVerification {
            result: FleetTaskResult::Pass,
            failure_kind: None,
            score: FleetScore {
                value: 1.0,
                max: Some(1.0),
                notes: Some("exit_code=0".to_string()),
            },
            evidence: vec!["exit_code=0".to_string()],
        },
    )?;
    let evidence_path = workspace.join(&receipt.artifacts.last().unwrap().path);
    let original_evidence = fs::read(&evidence_path)?;
    ledger.mark_task_terminal_status(
        &run_id,
        "task-receipt",
        Some(&leased_worker),
        "2026-12-13T00:00:01Z",
        codewhale_engine::fleet::ledger::FleetTaskLedgerStatus::Completed,
    )?;
    ledger.record_receipt(receipt)?;

    let text_message = |role, text: &str| Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.into(),
            cache_control: None,
        }],
    };
    let mut session = saved_session_with_blocks(Vec::new());
    session.messages = vec![
        text_message(Role::User, "What is the worker ID?"),
        text_message(Role::Assistant, "worker-1"),
    ];
    session.metadata.id = "membership-session".into();
    session.metadata.workspace = workspace.canonicalize()?;
    let session_store =
        codewhale_engine::session_manager::SessionManager::new(sessions_dir.clone())?;
    let session_path = session_store.save_session(&session)?;
    for (id, availability, saved) in [
        (&run_id, "saved_session", Some("membership-session")),
        (&second.run_id, "unavailable", None),
    ] {
        let membership: serde_json::Value = client
            .get(format!("http://{addr}/v1/fleet/runs/{}/membership", id.0))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(membership["run_id"], id.0.as_str());
        if id == &run_id {
            assert_eq!(membership["coordinator"]["thread_id"], coordinator_id);
        } else {
            assert!(membership["coordinator"].is_null());
        }
        assert_eq!(membership["workers"][0]["task_id"], "task-receipt");
        assert_eq!(membership["workers"][0]["availability"], availability);
        assert_eq!(membership["workers"][0]["saved_session_id"].as_str(), saved);
    }

    let resumed: serde_json::Value = client
        .post(format!(
            "http://{addr}/v1/sessions/membership-session/resume-thread"
        ))
        .json(&json!({}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let thread_id = resumed["thread_id"]
        .as_str()
        .context("missing worker thread")?;
    let membership_url = format!("http://{addr}/v1/fleet/runs/{}/membership", run_id.0);
    let reverse_url = format!("http://{addr}/v1/threads/{thread_id}/fleet-runs");
    let before = fs::read(&session_path)?;
    let active: serde_json::Value = client
        .get(&membership_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(active["workers"][0]["thread_id"], thread_id);
    let reverse: serde_json::Value = client
        .get(&reverse_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reverse["run_ids"], json!([run_id.0.as_str()]));
    assert_eq!(fs::read(&session_path)?, before);

    let board_url = format!("http://{addr}/v1/fleet/runs/{}/board", run_id.0);
    let other_board_url = format!("http://{addr}/v1/fleet/runs/{}/board", second.run_id.0);
    let mail = json!({
        "message_id": "mail_mission_worker_1",
        "source_thread_id": coordinator_id,
        "destination_thread_id": thread_id,
        "sender": {"identity": coordinator_id, "display_label": "Coordinator"},
        "summary": "Review the worker receipt",
        "delivery_mode": "queue_only",
        "trigger_turn": false,
    });
    for expected_status in [StatusCode::CREATED, StatusCode::OK] {
        let reply = client.post(&board_url).json(&mail).send().await?;
        assert_eq!(reply.status(), expected_status, "{}", reply.text().await?);
    }
    let other_reply = client.post(&other_board_url).json(&mail).send().await?;
    assert_eq!(other_reply.status(), StatusCode::FORBIDDEN);
    let first: Value = client
        .get(format!("{board_url}?limit=1"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(first["has_more"], false);
    assert_eq!(first["events"][0]["envelope"]["status"], "queued");
    assert_eq!(
        first["events"][0]["envelope"]["destination"]["thread_id"],
        thread_id
    );
    let other: Value = client
        .get(&other_board_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(other["events"], json!([]));
    client
        .post(format!(
            "http://{addr}/v1/threads/{thread_id}/agent-mail/mail_mission_worker_1/cancel"
        ))
        .send()
        .await?
        .error_for_status()?;
    let after = first["next_after"]
        .as_u64()
        .context("missing mail cursor")?;
    let next: Value = client
        .get(format!("{board_url}?after={after}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(next["events"][0]["envelope"]["status"], "canceled");

    let response = client
        .post(&board_url)
        .json(&json!({
            "message_id": "mail_mission_coordinator_1",
            "source_thread_id": thread_id,
            "destination_thread_id": coordinator_id,
            "sender": {"identity": thread_id, "display_label": "Receipt Task"},
            "summary": "The worker receipt is ready",
            "delivery_mode": "queue_only",
            "trigger_turn": false,
        }))
        .send()
        .await?;
    assert_eq!(
        response.status(),
        StatusCode::CREATED,
        "{}",
        response.text().await?
    );
    let coordinator_inbox: Value = client
        .get(format!(
            "http://{addr}/v1/threads/{coordinator_id}/agent-mail"
        ))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        coordinator_inbox[0]["message_id"],
        "mail_mission_coordinator_1"
    );

    let mut review = mail.clone();
    review["message_id"] = json!("mail_review_request");
    review["reply_expires_at"] = json!(chrono::Utc::now() + chrono::Duration::minutes(10));
    client
        .post(&board_url)
        .json(&review)
        .send()
        .await?
        .error_for_status()?;
    let mut answer = json!({
        "message_id": "mail_review_answer",
        "source_thread_id": thread_id,
        "destination_thread_id": coordinator_id,
        "sender": {"identity": thread_id, "display_label": "Receipt Task"},
        "summary": "The receipt covers the failing case",
        "evidence": [{"kind": "artifact_receipt", "reference_id": "task-receipt"}],
        "delivery_mode": "queue_only",
        "trigger_turn": false,
        "in_reply_to": "mail_review_request",
    });
    let mut competing = answer.clone();
    competing["message_id"] = json!("mail_review_competing");
    let (first, second) = tokio::join!(
        client.post(&board_url).json(&answer).send(),
        client.post(&board_url).json(&competing).send(),
    );
    let mut statuses = [first?.status().as_u16(), second?.status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [201, 409]);
    let board: Value = client
        .get(&board_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let results: Vec<_> = board["events"]
        .as_array()
        .context("events")?
        .iter()
        .filter(|event| event["envelope"]["in_reply_to"] == "mail_review_request")
        .collect();
    assert_eq!(results.len(), 1);
    let result = &results[0]["envelope"];
    assert_eq!(result["sender"]["identity"], thread_id);
    assert_eq!(result["destination"]["thread_id"], coordinator_id);
    assert_eq!(result["evidence"], answer["evidence"]);
    assert_eq!(result["status"], "queued");
    assert!(result["delivery_turn_id"].is_null());

    review["message_id"] = json!("mail_review_closed");
    client
        .post(&board_url)
        .json(&review)
        .send()
        .await?
        .error_for_status()?;
    client
        .post(format!(
            "http://{addr}/v1/threads/{thread_id}/agent-mail/mail_review_closed/cancel"
        ))
        .send()
        .await?
        .error_for_status()?;
    answer["message_id"] = json!("mail_review_late");
    answer["in_reply_to"] = json!("mail_review_closed");
    assert_eq!(
        client.post(&board_url).json(&answer).send().await?.status(),
        StatusCode::CONFLICT
    );

    review["message_id"] = json!("mail_review_revoked");
    client
        .post(&board_url)
        .json(&review)
        .send()
        .await?
        .error_for_status()?;
    answer["in_reply_to"] = json!("mail_review_revoked");

    let mut grown = session_store.load_session_snapshot("membership-session")?;
    grown
        .messages
        .push(text_message(Role::User, "Another saved question"));
    grown
        .messages
        .push(text_message(Role::Assistant, "Another saved answer"));
    grown.journal = None;
    session_store.save_session(&grown)?;
    let after_growth = fs::read(&session_path)?;
    let stale: serde_json::Value = client
        .get(&membership_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(stale["workers"][0]["availability"], "saved_session");
    assert!(stale["workers"][0]["thread_id"].is_null());
    let reverse: serde_json::Value = client
        .get(&reverse_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reverse["run_ids"], json!([]));
    assert_eq!(
        client.post(&board_url).json(&answer).send().await?.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(fs::read(&session_path)?, after_growth);

    let mut unrelated_session = session.clone();
    unrelated_session.metadata.workspace = root.clone();
    session_store.save_session(&unrelated_session)?;
    let membership: serde_json::Value = client
        .get(format!(
            "http://{addr}/v1/fleet/runs/{}/membership",
            run_id.0
        ))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(membership["workers"][0]["availability"], "unavailable");
    assert!(membership["workers"][0]["saved_session_id"].is_null());

    // List receipts for the run.
    let list: serde_json::Value = client
        .get(format!("http://{addr}/v1/fleet/runs/{}/receipts", run_id.0))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(list["run_id"], run_id.0.as_str());
    assert_eq!(list["receipts"].as_array().map(|a| a.len()), Some(1));
    let receipt_entry = &list["receipts"][0];
    assert_eq!(receipt_entry["task_id"], "task-receipt");
    assert_eq!(receipt_entry["result"], "pass");
    assert_eq!(receipt_entry["retry_eligible"], false);
    assert_eq!(receipt_entry["evidence_available"], true);

    // Get specific receipt by task_id.
    let detail: serde_json::Value = client
        .get(format!(
            "http://{addr}/v1/fleet/runs/{}/receipts/task-receipt",
            run_id.0
        ))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(detail["run_id"], run_id.0.as_str());
    assert_eq!(detail["task_id"], "task-receipt");
    assert_eq!(detail["worker_id"], leased_worker.as_str());
    assert_eq!(detail["attempt"], 1);
    assert_eq!(detail["result"], "pass");
    assert!(detail["failure_kind"].is_null());
    assert_eq!(detail["evidence_available"], true);

    // Inspect evidence content.
    let evidence: serde_json::Value = client
        .get(format!(
            "http://{addr}/v1/fleet/runs/{}/receipts/task-receipt/evidence",
            run_id.0
        ))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(evidence["run_id"], run_id.0.as_str());
    assert_eq!(evidence["task_id"], "task-receipt");
    assert_eq!(evidence["truncated"], false);
    assert!(
        evidence["content"].is_object(),
        "evidence content should parse as JSON object"
    );
    assert_eq!(evidence["content"]["task_id"], "task-receipt");

    // Read the actual route after same-size tampering and symlink swaps. The
    // ledger still names the original digest: metadata alone is not evidence.
    let evidence_url = format!(
        "http://{addr}/v1/fleet/runs/{}/receipts/task-receipt/evidence",
        run_id.0
    );
    let mut rejected = Vec::new();
    let mut changed = original_evidence.clone();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&evidence_path, changed)?;
    rejected.push(client.get(&evidence_url).send().await?.status().as_u16());
    fs::write(&evidence_path, &original_evidence)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = root.join("outside-receipt.txt");
        let canary = "OUTSIDE_SYNTHETIC_RECEIPT_CANARY";
        fs::write(&outside, canary)?;
        fs::remove_file(&evidence_path)?;
        symlink(&outside, &evidence_path)?;
        let response = client.get(&evidence_url).send().await?;
        rejected.push(response.status().as_u16());
        let body = response.text().await?;
        assert!(!body.contains(canary));
        fs::remove_file(&evidence_path)?;
        fs::write(&evidence_path, &original_evidence)?;

        let parent = evidence_path.parent().unwrap();
        let retained = parent.with_extension("retained");
        let outside_dir = root.join("outside-directory");
        fs::create_dir_all(&outside_dir)?;
        fs::write(outside_dir.join(evidence_path.file_name().unwrap()), canary)?;
        fs::rename(parent, &retained)?;
        symlink(&outside_dir, parent)?;
        let response = client.get(&evidence_url).send().await?;
        rejected.push(response.status().as_u16());
        let body = response.text().await?;
        assert!(!body.contains(canary));
        fs::remove_file(parent)?;
        fs::rename(retained, parent)?;
        assert_eq!(fs::read_to_string(outside)?, canary);
    }
    assert!(
        rejected.iter().all(|status| *status == 400),
        "unverified evidence status codes: {rejected:?}"
    );
    let restored = client.get(&evidence_url).send().await?;
    assert_eq!(restored.status(), 200);

    // Missing task returns 404.
    let missing = client
        .get(format!(
            "http://{addr}/v1/fleet/runs/{}/receipts/no-such-task",
            run_id.0
        ))
        .send()
        .await?;
    assert_eq!(missing.status(), 404);

    handle.abort();
    Ok(())
}
