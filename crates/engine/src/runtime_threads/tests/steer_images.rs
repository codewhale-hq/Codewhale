use super::*;
use codewhale_config::ProviderKind;

fn config() -> Config {
    let mut config =
        Config::default().with_legacy_root(Some("synthetic-image-fixture-key".into()), None);
    config.provider = Some("deepseek".into());
    config.default_text_model = Some("deepseek-v4-flash-vision-exp".into());
    config.runtime_chat_isolated = true;
    config
        .set_provider_model_override(
            &config.test_identity_for_kind(ProviderKind::Deepseek),
            Some("deepseek-v4-flash-vision-exp".into()),
        )
        .unwrap();
    config.set_feature("mcp", false).unwrap();
    config.set_feature("subagents", false).unwrap();
    config
}

#[tokio::test]
async fn steer_turn_with_images_persists_and_delivers_them() -> Result<()> {
    let _env = crate::test_support::lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let manager = RuntimeThreadManager::open(
        config(),
        dir.path().to_path_buf(),
        test_manager_config(dir.path().join("runtime")),
    )?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;

    let harness = install_mock_engine(&manager, &thread.id).await;
    let mut rx_op = harness.rx_op;
    let mut rx_steer = harness.rx_steer;
    let tx_event = harness.tx_event;
    let (steer_seen_tx, steer_seen_rx) = oneshot::channel::<(String, Vec<ContentBlock>)>();
    tokio::spawn(async move {
        if matches!(rx_op.recv().await, Some(Op::SendMessage(TurnSpec { .. }))) {
            let _ = tx_event
                .send(EngineEvent::TurnStarted {
                    previous_source: None,
                    turn_id: "engine_turn_steer_images".to_string(),
                    created_at: chrono::Utc::now(),
                    route: None,
                    submission_id: None,
                })
                .await;
            if let Some(steer) = rx_steer.recv().await {
                let pending = steer.into_pending();
                let images = pending.images.clone();
                let _ = steer_seen_tx.send((pending.commit(), images));
            }
            let _ = tx_event
                .send(EngineEvent::MessageStarted { index: 0 })
                .await;
            let _ = tx_event
                .send(EngineEvent::MessageDelta {
                    index: 0,
                    content: "steered image response".to_string(),
                })
                .await;
            let _ = tx_event
                .send(EngineEvent::MessageComplete { index: 0 })
                .await;
            let _ = tx_event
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
                .await;
        }
    });

    let turn = manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "initial turn".to_string(),
                ..Default::default()
            },
        )
        .await?;

    let steer_text = "look at this image\n[Attached image: /private/secret.png]".to_string();
    let steered_turn = manager
        .steer_turn(
            &thread.id,
            &turn.id,
            SteerTurnRequest {
                prompt: steer_text.clone(),
                images: vec![crate::image_attach::test_support::runtime_image_fixture(17)],
                account_connectors: None,
            },
        )
        .await?;
    assert!(matches!(steered_turn.steer_count, 0 | 1));
    let (observed_steer, observed_images) = steer_seen_rx
        .await
        .context("driver did not receive steer")?;
    assert_eq!(observed_steer, steer_text);
    assert_eq!(observed_images.len(), 1);
    assert!(matches!(&observed_images[0], ContentBlock::ImageUrl { .. }));

    tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, async {
        loop {
            let events = manager.events_since(&thread.id, None)?;
            let delivered = events.iter().any(|event| {
                event.turn_id.as_deref() == Some(turn.id.as_str()) && event.event == "turn.steered"
            });
            let completed = events.iter().any(|event| {
                event.turn_id.as_deref() == Some(turn.id.as_str())
                    && event.event == "item.completed"
                    && event.payload["item"]["detail"] == steer_text
            });
            if delivered && completed {
                return Ok::<_, anyhow::Error>(());
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .context("steer delivery did not settle")??;

    let settled_turn = manager.store.load_turn(&turn.id)?;
    assert_eq!(settled_turn.steer_count, 1);
    assert!(settled_turn.schema_version >= IMAGE_RUNTIME_SCHEMA_VERSION);
    let steer_item = manager
        .store
        .list_items_for_turn(&turn.id)?
        .into_iter()
        .find(|item| item.detail.as_deref() == Some(steer_text.as_str()))
        .context("steered item must remain durable")?;
    assert_eq!(steer_item.schema_version, IMAGE_RUNTIME_SCHEMA_VERSION);
    let content = steer_item
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("runtime_image_content"))
        .and_then(Value::as_array)
        .context("steered item must persist isolated image content")?;
    assert!(content.iter().any(|block| block.get("image_url").is_some()));
    let text = content
        .iter()
        .find_map(|block| block.get("text").and_then(Value::as_str))
        .context("steered item must persist its prompt text")?;
    assert!(!text.contains("/private/secret.png"));
    assert!(text.contains("Attachment omitted"));

    let final_turn = wait_for_terminal_turn(&manager, &turn.id).await?;
    assert_eq!(final_turn.status, RuntimeTurnStatus::Completed);
    assert_eq!(final_turn.steer_count, 1);
    Ok(())
}
