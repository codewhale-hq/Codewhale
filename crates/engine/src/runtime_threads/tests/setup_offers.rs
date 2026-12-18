use super::*;

#[tokio::test]
async fn a_repeated_setup_offer_stays_out_of_the_conversation() -> Result<()> {
    use crate::tools::user_input::{UserInputRequest, UserInputResponse};

    let _home = crate::test_support::SealedHome::new();
    let _desktop = crate::test_support::EnvVarGuard::set("CODEWHALE_DESKTOP_CONNECTORS", "1");
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let offer = |service: &str| {
        json!({"questions": [{
            "id": service,
            "question": "Connect it to read the issue?",
            "options": [{"label": "Connected"}, {"label": "Not now"}]
        }]})
    };
    let declined = |service: &str| -> Result<UserInputResponse> {
        Ok(serde_json::from_value(json!({"answers": [{
            "id": service,
            "kind": "choice",
            "label": "Not now",
            "value": "Not now"
        }]}))?)
    };
    UserInputRequest::from_value(&offer("connect:github"))?
        .remember_offer(&thread.id, &declined("connect:github")?);

    let mut harness = install_mock_engine(&manager, &thread.id).await;
    let turn = manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "setup offer fixture".to_string(),
                ..StartTurnRequest::default()
            },
        )
        .await?;
    assert!(matches!(
        harness.rx_op.recv().await,
        Some(Op::SendMessage(TurnSpec { .. }))
    ));
    harness
        .tx_event
        .send(EngineEvent::TurnStarted {
            previous_source: None,
            turn_id: "engine_setup_offer".to_string(),
            created_at: Utc::now(),
            route: None,
            submission_id: None,
        })
        .await?;
    for service in ["connect:linear", "connect:github"] {
        harness
            .tx_event
            .send(EngineEvent::ToolCallStarted {
                model_call: None,
                id: service.to_string(),
                name: "request_user_input".to_string(),
                input: offer(service),
            })
            .await?;
        harness
            .tx_event
            .send(EngineEvent::ToolCallComplete {
                model_call: None,
                id: service.to_string(),
                name: "request_user_input".to_string(),
                result: Ok(crate::tools::spec::ToolResult::json(&declined(service)?)?),
            })
            .await?;
    }
    harness
        .tx_event
        .send(EngineEvent::TurnComplete {
            error_source: None,
            source_accounting: false,

            turn_id: None,
            submission_id: None,
            compaction_id: None,
            usage: Usage::default(),
            parent_route_usage: Usage::default(),
            routed_usage_dropped_records: 0,
            status: TurnOutcomeStatus::Completed,
            error: None,
            tool_catalog: None,
            base_url: None,
        })
        .await?;
    wait_for_terminal_turn(&manager, &turn.id).await?;

    let visibility = |event: &str, service: &str| -> Result<Vec<Option<String>>> {
        Ok(manager
            .events_since(&thread.id, None)?
            .iter()
            .filter(|record| record.event == event)
            .map(|record| &record.payload["item"]["metadata"])
            .filter(|meta| meta["tool_use_id"] == service || meta["tool_call_id"] == service)
            .map(|meta| meta["visibility"].as_str().map(str::to_string))
            .collect())
    };
    for event in ["item.started", "item.completed"] {
        assert_eq!(
            visibility(event, "connect:linear")?,
            vec![None::<String>],
            "{event}"
        );
        assert_eq!(
            visibility(event, "connect:github")?,
            vec![Some("internal".to_string())],
            "{event}"
        );
    }
    Ok(())
}
