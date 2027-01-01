use super::*;
#[cfg(unix)]
use codewhale_util::files::TEST_SYNC_COUNT;

#[cfg(unix)]
#[test]
fn stream_batches_sync_only_the_replaced_files_their_parents_and_the_log() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    let mut item = sample_item("turn_a", "item_a", TurnItemLifecycleStatus::InProgress);
    item.kind = TurnItemKind::AgentMessage;
    TEST_SYNC_COUNT.set(0);
    let mut counts = Vec::new();
    for text in ["a", "ab"] {
        item.detail = Some(text.into());
        store.save_item(&item)?;
        let item_syncs = TEST_SYNC_COUNT.replace(0);
        store.append_event_transaction(
            "thr_a".into(),
            Some(item.turn_id.clone()),
            Some(item.id.clone()),
            "item.delta".into(),
            json!({"delta": &text[text.len() - 1..]}),
            EVENT_TRANSACTION_LOCK_TIMEOUT,
        )?;
        counts.push((item_syncs, TEST_SYNC_COUNT.replace(0)));
    }
    assert_eq!(counts, [(2, 3), (2, 3)]);
    std::fs::rename(&store.items_dir, dir.path().join("old_items"))?;
    store.save_item(&item)?;
    assert_eq!(TEST_SYNC_COUNT.replace(0), 3);
    item.status = TurnItemLifecycleStatus::Completed;
    store.save_item(&item)?;
    assert_eq!(TEST_SYNC_COUNT.replace(0), 2);
    Ok(())
}

#[cfg(unix)]
#[test]
fn writable_open_syncs_the_store_and_its_parent_even_on_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("runtime");
    TEST_SYNC_COUNT.set(0);
    RuntimeThreadStore::open(root.clone())?;
    let first = TEST_SYNC_COUNT.replace(0);
    RuntimeThreadStore::open(root.clone())?;
    let reopened = TEST_SYNC_COUNT.replace(0);
    RuntimeThreadStore::open_read_only(root)?;
    assert_eq!((first, reopened, TEST_SYNC_COUNT.replace(0)), (8, 2, 0));
    Ok(())
}

#[tokio::test]
async fn native_stream_starts_publish_attached_items_only_on_active_turns() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = test_manager(dir.path().to_owned())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut harness = install_mock_engine(&manager, &thread.id).await;
    let turn = manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "stream".into(),
                ..StartTurnRequest::default()
            },
        )
        .await?;
    assert!(matches!(
        harness.rx_op.recv().await,
        Some(Op::SendMessage(_))
    ));
    let mut events = manager.subscribe_events();
    harness
        .tx_event
        .send(EngineEvent::TurnStarted {
            previous_source: None,
            turn_id: "stream".into(),
            created_at: Utc::now(),
            route: None,
            submission_id: None,
        })
        .await?;
    tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, async {
        while events.recv().await?.event != "turn.lifecycle" {}
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let mut ids = manager.store.load_turn(&turn.id)?.item_ids;
    for (start, kind) in [
        (
            EngineEvent::MessageStarted { index: 0 },
            TurnItemKind::AgentMessage,
        ),
        (
            EngineEvent::ThinkingStarted { index: 1 },
            TurnItemKind::AgentReasoning,
        ),
    ] {
        let guard = manager.event_emit.lock().await;
        harness.tx_event.send(start).await?;
        let id = tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, async {
            loop {
                let current = manager.store.load_turn(&turn.id)?;
                if let Some(id) = current.item_ids.get(ids.len()) {
                    break Ok::<_, anyhow::Error>(id.clone());
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await??;
        assert_eq!(manager.store.load_item(&id)?.kind, kind);
        drop(guard);
        let started =
            tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, events.recv()).await??;
        assert_eq!(started.event, "item.started");
        assert_eq!(started.item_id.as_ref(), Some(&id));
        ids.push(id);
    }
    harness
        .tx_event
        .send(EngineEvent::MessageComplete { index: 0 })
        .await?;
    harness
        .tx_event
        .send(EngineEvent::ThinkingComplete { index: 1 })
        .await?;
    for _ in 0..2 {
        let completed =
            tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, events.recv()).await??;
        assert_eq!(completed.event, "item.completed");
    }
    let mut settled = manager.store.load_turn(&turn.id)?;
    settled.status = RuntimeTurnStatus::Completed;
    manager.store.save_turn(&settled)?;
    let before = manager.store.list_items_for_turn(&turn.id)?;
    for event in [
        EngineEvent::MessageStarted { index: 2 },
        EngineEvent::MessageDelta {
            index: 2,
            content: "late".into(),
        },
        EngineEvent::ThinkingStarted { index: 3 },
        EngineEvent::ThinkingDelta {
            index: 3,
            content: "late".into(),
        },
        EngineEvent::TurnComplete {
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
        },
    ] {
        harness.tx_event.send(event).await?;
    }
    tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, async {
        loop {
            let event = events.recv().await?;
            assert!(!matches!(
                event.event.as_str(),
                "item.started" | "item.delta"
            ));
            if event.event == "turn.completed" {
                break Ok::<_, anyhow::Error>(());
            }
        }
    })
    .await??;
    assert_eq!(manager.store.load_turn(&turn.id)?.item_ids, ids);
    assert_eq!(
        manager.store.list_items_for_turn(&turn.id)?.len(),
        before.len()
    );
    Ok(())
}
