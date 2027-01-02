use super::*;
#[cfg(unix)]
use codewhale_util::files::TEST_SYNC_COUNT;

fn delta(store: &RuntimeThreadStore, id: &str) -> Result<u64> {
    Ok(store
        .append_event_transaction(
            id.into(),
            None,
            None,
            "item.delta".into(),
            json!({"delta":"a"}),
            EVENT_TRANSACTION_LOCK_TIMEOUT,
        )?
        .seq)
}

#[cfg(unix)]
thread_local! {
    static STOP: std::cell::RefCell<Option<(String, PathBuf)>> = const { std::cell::RefCell::new(None) };
}

#[cfg(unix)]
pub(in crate::runtime_threads) fn pause_writer(point: &str) {
    STOP.with_borrow(|stop| {
        if let Some((wanted, signal)) = stop
            && wanted == point
        {
            let pending = signal.with_extension("pending");
            fs::write(&pending, TEST_SYNC_COUNT.get().to_string()).unwrap();
            fs::rename(pending, signal).unwrap();
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

#[cfg(unix)]
pub(super) fn child(store: &RuntimeThreadStore, id: &str, signal: &Path, role: &str) -> Result<()> {
    let first = delta(store, id)?;
    if role == "delete-race" {
        fs::write(signal, first.to_string())?;
        wait_for_runtime_event_test_file(&signal.with_extension("go"), "delete");
        TEST_SYNC_COUNT.set(0);
        let target = fs::read_to_string(signal.with_extension("target"))?;
        let next = delta(store, &target)?;
        fs::write(
            signal.with_extension("done"),
            format!("{next} {}", TEST_SYNC_COUNT.get()),
        )?;
        return Ok(());
    }
    STOP.set(Some((role.to_owned(), signal.to_owned())));
    TEST_SYNC_COUNT.set(0);
    delta(store, id)?;
    bail!("writer should have been killed")
}

#[cfg(unix)]
#[tokio::test]
async fn killed_writer_cannot_reuse_a_snapshot_or_replayed_cursor() -> Result<()> {
    for role in ["reserved", "flushed"] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let store = RuntimeThreadStore::open(root.to_owned())?;
        let id = "thr_stop";
        let signal = root.join("pause");
        let writer = spawn_runtime_event_child(role, root, id, &signal);
        wait_for_runtime_event_test_file(&signal, "unconfirmed write");
        assert!(!writer.kill_and_reap()?.success());
        let before = File::open(&store.state_path)?;
        let identity = runtime_store_file_identity(&before)?;
        let log = store.events_path(id)?;
        let bytes = fs::read(&log)?;
        let first = bytes.iter().position(|&b| b == b'\n').unwrap() + 1;
        let cursor = if role == "reserved" {
            assert_eq!(bytes.len(), first);
            store.current_seq().await?
        } else {
            let reader = RuntimeThreadStore::open(root.to_owned())?;
            reader.events_since(id, Some(1))?[0].seq
        };
        assert_eq!(cursor, 2);
        assert_ne!(
            identity,
            runtime_store_file_identity(&File::open(&store.state_path)?)?
        );
        assert_eq!(fs::read_to_string(signal)?, "0");
        let confirmed = fs::read(&store.state_path)?;
        fs::write(log, &bytes[..first])?;
        fs::write(&store.state_path, confirmed)?;
        let restarted = RuntimeThreadStore::open(root.to_owned())?;
        assert!(delta(&restarted, id)? > cursor);
    }
    Ok(())
}

#[tokio::test]
async fn reopen_recovers_sequence_from_complete_log_tails() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().to_owned();
    let store = RuntimeThreadStore::open(root.clone())?;
    let state = &store.state_path;
    let stale = fs::read(state)?;
    delta(&store, "thr_b")?;
    let last = store
        .append_event(
            "thr_a",
            None,
            None,
            "large",
            json!({"text":"x".repeat(100_000)}),
        )
        .await?;
    let path = store.events_path("thr_a")?;
    let original = fs::read(&path)?;
    for damage in [
        Some(stale),
        Some(vec![]),
        Some(vec![0; 32]),
        Some(vec![255]),
        Some(b"{".to_vec()),
        None,
    ] {
        fs::write(
            &path,
            [original.as_slice(), b"\n \r\n{\"seq\":999"].concat(),
        )?;
        if let Some(bytes) = damage {
            fs::write(state, bytes)?;
        } else {
            fs::remove_file(state)?;
        }
        let reopened = RuntimeThreadStore::open(root.clone())?;
        assert_eq!(load_runtime_store_state(state)?.next_seq, last.seq + 1);
        assert_eq!(delta(&reopened, "thr_a")?, last.seq + 1);
    }
    fs::create_dir(store.events_path("thr_directory")?)?;
    assert!(RuntimeThreadStore::open(root.clone()).is_ok());
    fs::write(state, b"{")?;
    assert!(RuntimeThreadStore::open(root).is_err());
    assert_eq!(fs::read(state)?, b"{");
    Ok(())
}

#[test]
fn unusable_state_is_not_silently_replaced() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().into())?;
    let state = &store.state_path;
    fs::write(state, b"{")?;
    assert!(RuntimeThreadStore::open(dir.path().into()).is_err());
    fs::write(state, serde_json::to_vec(&RuntimeStoreState::default())?)?;
    delta(&store, "thr_valid")?;
    for raw in [
        r#"{"schema_version":999,"next_seq":10}"#,
        r#"{"next_seq":"1"}"#,
        "{}",
        "null",
        "[2, 1]",
    ] {
        fs::write(state, raw)?;
        assert!(
            RuntimeThreadStore::open(dir.path().into()).is_err(),
            "{raw}"
        );
        assert_eq!(fs::read_to_string(state)?, raw);
    }
    fs::write(state, b"{")?;
    fs::write(store.events_path("thr_broken")?, b"bad\n")?;
    assert!(RuntimeThreadStore::open(dir.path().into()).is_err());
    assert_eq!(fs::read(state)?, b"{");
    Ok(())
}

#[cfg(unix)]
#[test]
fn state_permission_errors_survive_recovery() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().into())?;
    delta(&store, "thr_valid")?;
    let before = fs::read(&store.state_path)?;
    fs::set_permissions(&store.state_path, fs::Permissions::from_mode(0o000))?;
    let Err(error) = fs::read(&store.state_path) else {
        fs::set_permissions(&store.state_path, fs::Permissions::from_mode(0o600))?;
        return Ok(());
    };
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert!(RuntimeThreadStore::open(dir.path().into()).is_err());
    fs::set_permissions(&store.state_path, fs::Permissions::from_mode(0o600))?;
    assert_eq!(fs::read(&store.state_path)?, before);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn only_consecutive_durable_appends_skip_state_sync() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().into())?;
    let other = RuntimeThreadStore::open(dir.path().into())?;
    let id = "thr_gap";
    delta(&store, id)?;
    let append = |s: &RuntimeThreadStore| -> Result<usize> {
        TEST_SYNC_COUNT.set(0);
        delta(s, id)?;
        Ok(TEST_SYNC_COUNT.replace(0))
    };
    assert_eq!(append(&store.clone())?, 1);
    let before = File::open(&store.state_path)?;
    assert_eq!(store.current_seq().await?, 2);
    assert_eq!(
        runtime_store_file_identity(&before)?,
        runtime_store_file_identity(&File::open(&store.state_path)?)?
    );
    assert_eq!(append(&other)?, 3);
    assert_eq!(append(&store)?, 3);
    let _guard = EventAppendFaultGuard::arm(id, EventAppendTestFault::AfterSync);
    assert!(delta(&store, id).is_err());
    assert_eq!(append(&store)?, 3);
    assert_eq!(append(&store)?, 1);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn first_log_directory_sync_failure_prevents_publication_and_retries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = test_manager(dir.path().into())?;
    let mut rx = manager.subscribe_events();
    let id = "thr_new_log";
    let _guard = EventAppendFaultGuard::arm_repeated(id, EventAppendTestFault::DirectorySync, 2);
    for _ in 0..2 {
        assert!(
            manager
                .emit_event(id, None, None, "test", json!({}))
                .await
                .is_err()
        );
        assert!(manager.store.events_since(id, None)?.is_empty());
        assert!(rx.is_empty());
    }
    manager
        .emit_event(id, None, None, "test", json!({}))
        .await?;
    assert_eq!(rx.try_recv()?.thread_id, id);
    Ok(())
}

#[cfg(unix)]
async fn delete_when_admitted(manager: &RuntimeThreadManager, id: &str) -> Result<()> {
    for _ in 0..100 {
        match manager.delete_thread(id).await {
            Err(error) if error.is::<job_operations::JobOperationsBusy>() => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            result => return result.map(drop),
        }
    }
    bail!("could not acquire process-wide job operation lock")
}

#[cfg(unix)]
#[tokio::test]
async fn concurrent_writer_and_delete_share_one_sequence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let manager = test_manager(root.into())?;
    let a = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let b = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let store = &manager.store;
    let high = store.current_seq().await?;
    let signal = root.join("ready");
    let child = spawn_runtime_event_child("writer", root, &a.id, &signal);
    wait_for_runtime_event_test_file(&signal, "concurrent writer");
    fs::write(root.join("process-writers.start"), b"go")?;
    delete_when_admitted(&manager, &b.id).await?;
    child.wait_success("parallel append");
    let events = store.events_since(&a.id, Some(high))?;
    assert_eq!(events.len(), 8);
    assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
    assert_eq!(store.current_seq().await?, high + 9);
    let log = store.events_path(&a.id)?;
    let bytes = fs::read(&log)?;
    let exhausted = RuntimeStoreState {
        next_seq: u64::MAX,
        ..Default::default()
    };
    write_json_atomic(&store.state_path, &exhausted)?;
    let error = delete_when_admitted(&manager, &a.id).await.unwrap_err();
    assert!(error.to_string().contains("sequence exhausted"));
    assert_eq!(fs::read(log)?, bytes);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn delete_invalidates_the_last_writer_even_across_processes() -> Result<()> {
    for foreign in [false, true] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let manager = test_manager(root.into())?;
        let a = manager
            .create_thread(CreateThreadRequest::default())
            .await?;
        let b = manager
            .create_thread(CreateThreadRequest::default())
            .await?;
        let store = &manager.store;
        let signal = root.join("race");
        let writer = if foreign {
            let child = spawn_runtime_event_child("delete-race", root, &b.id, &signal);
            wait_for_runtime_event_test_file(&signal, "first writer");
            Some(child)
        } else {
            delta(store, &b.id)?;
            None
        };
        let high = store.events_since(&b.id, None)?.last().unwrap().seq;
        assert_eq!(manager.get_thread_detail(&a.id).await?.latest_seq, high);
        TEST_SYNC_COUNT.set(0);
        delete_when_admitted(&manager, &b.id).await?;
        assert_eq!(TEST_SYNC_COUNT.replace(0), 2);
        assert!(!store.events_path(&b.id)?.exists());
        assert_eq!(
            load_runtime_store_state(&store.state_path)?.next_seq,
            high + 2
        );
        let prior = fs::read(store.events_path(&a.id)?)?;
        if let Some(writer) = writer {
            fs::write(signal.with_extension("target"), &a.id)?;
            fs::write(signal.with_extension("go"), b"go")?;
            writer.wait_success("writer after delete");
            assert_eq!(
                fs::read_to_string(signal.with_extension("done"))?,
                format!("{} 3", high + 2)
            );
        } else {
            TEST_SYNC_COUNT.set(0);
            assert_eq!(delta(store, &a.id)?, high + 2);
            assert_eq!(TEST_SYNC_COUNT.replace(0), 3);
        }
        let confirmed = fs::read(&store.state_path)?;
        fs::write(store.events_path(&a.id)?, prior)?;
        fs::write(&store.state_path, confirmed)?;
        assert!(delta(&RuntimeThreadStore::open(root.into())?, &a.id)? > high);
    }
    Ok(())
}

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
    assert_eq!(counts, [(2, 4), (2, 1)]);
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
    assert_eq!((first, reopened, TEST_SYNC_COUNT.replace(0)), (7, 4, 0));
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

#[tokio::test]
async fn streamed_delta_survives_reload_with_a_backed_cursor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    let mut item = sample_item(
        "trn_reload_syncs",
        "itm_reload_syncs",
        TurnItemLifecycleStatus::InProgress,
    );
    item.kind = TurnItemKind::AgentMessage;
    item.detail = Some("durable delta text".into());
    item.summary = "durable delta text".into();
    store.save_item(&item)?;
    let event = store.append_event_transaction(
        "thr_reload_syncs".into(),
        Some(item.turn_id.clone()),
        Some(item.id.clone()),
        "item.delta".into(),
        json!({"delta": "durable delta text"}),
        EVENT_TRANSACTION_LOCK_TIMEOUT,
    )?;
    let (item_id, seq) = (item.id.clone(), event.seq);
    drop(store);

    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    let mut item = store.load_item(&item_id)?;
    assert_eq!(item.detail.as_deref(), Some("durable delta text"));
    let events = store.events_since("thr_reload_syncs", None)?;
    let delta = events
        .iter()
        .find(|event| event.event == "item.delta" && event.seq == seq)
        .context("reloaded store lost the delta event")?;
    assert_eq!(delta.payload["delta"], "durable delta text");
    assert_eq!(
        store.current_seq().await?,
        seq,
        "the published cursor must name the latest durably logged delta"
    );
    item.status = TurnItemLifecycleStatus::Completed;
    store.save_item(&item)?;
    let next = store.append_event_transaction(
        "thr_reload_syncs".into(),
        Some(item.turn_id.clone()),
        Some(item.id.clone()),
        "item.completed".into(),
        json!({"item": &item}),
        EVENT_TRANSACTION_LOCK_TIMEOUT,
    )?;
    assert!(
        next.seq > seq,
        "sequence went backwards: {seq} then {}",
        next.seq
    );
    Ok(())
}

#[tokio::test]
async fn failed_stream_append_leaves_the_saved_text_and_a_monotonic_cursor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    let mut item = sample_item(
        "trn_crash_syncs",
        "itm_crash_syncs",
        TurnItemLifecycleStatus::InProgress,
    );
    item.kind = TurnItemKind::AgentMessage;
    item.detail = Some("text that reached disk".into());
    item.summary = "text that reached disk".into();
    store.save_item(&item)?;
    let committed = store.append_event_transaction(
        "thr_crash_syncs".into(),
        Some(item.turn_id.clone()),
        Some(item.id.clone()),
        "item.delta".into(),
        json!({"delta": "first"}),
        EVENT_TRANSACTION_LOCK_TIMEOUT,
    )?;
    {
        let _fault = EventAppendFaultGuard::arm("thr_crash_syncs", EventAppendTestFault::AfterSync);
        item.detail = Some("text after the failed append".into());
        item.summary = "text after the failed append".into();
        store.save_item(&item)?;
        assert!(
            store
                .append_event_transaction(
                    "thr_crash_syncs".into(),
                    Some(item.turn_id.clone()),
                    Some(item.id.clone()),
                    "item.delta".into(),
                    json!({"delta": "rolled back"}),
                    EVENT_TRANSACTION_LOCK_TIMEOUT,
                )
                .is_err(),
            "the injected fault must fail the append"
        );
    }
    drop(store);

    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    assert_eq!(
        store.load_item(&item.id)?.detail.as_deref(),
        Some("text after the failed append"),
        "saved text is never rolled back by a failed log append"
    );
    let events = store.events_since("thr_crash_syncs", None)?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event == "item.delta")
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        vec![committed.seq],
        "a rolled-back delta leaves no event behind"
    );
    let cursor = store.current_seq().await?;
    assert!(cursor >= committed.seq);
    let resumed = store.append_event_transaction(
        "thr_crash_syncs".into(),
        Some(item.turn_id.clone()),
        Some(item.id.clone()),
        "item.delta".into(),
        json!({"delta": "after restart"}),
        EVENT_TRANSACTION_LOCK_TIMEOUT,
    )?;
    assert!(
        resumed.seq > cursor,
        "the restarted log must continue above the published cursor"
    );
    let events = store.events_since("thr_crash_syncs", None)?;
    assert!(
        events.windows(2).all(|pair| pair[0].seq < pair[1].seq),
        "log sequence stays monotonic after restart"
    );
    Ok(())
}

#[test]
#[ignore]
#[allow(clippy::print_stdout)]
fn bench_streamed_delta_batches_with_one_and_four_threads() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    let batches = 100u64;
    for threads in [1usize, 4] {
        let started = Instant::now();
        std::thread::scope(|scope| -> Result<()> {
            let mut handles = Vec::new();
            for worker in 0..threads {
                let store = store.clone();
                handles.push(scope.spawn(move || -> Result<()> {
                    let turn_id = format!("trn_bench_{threads}_{worker}");
                    let item_id = format!("itm_bench_{threads}_{worker}");
                    let thread_id = format!("thr_bench_{threads}_{worker}");
                    let mut item =
                        sample_item(&turn_id, &item_id, TurnItemLifecycleStatus::InProgress);
                    item.kind = TurnItemKind::AgentMessage;
                    store.save_item(&item)?;
                    for index in 0..batches {
                        let text = format!("chunk {index}");
                        item.detail = Some(text.clone());
                        item.summary = text.clone();
                        store.save_item(&item)?;
                        store.append_event_transaction(
                            thread_id.clone(),
                            Some(turn_id.clone()),
                            Some(item_id.clone()),
                            "item.delta".into(),
                            json!({ "delta": text }),
                            EVENT_TRANSACTION_LOCK_TIMEOUT,
                        )?;
                    }
                    Ok(())
                }));
            }
            for handle in handles {
                match handle.join() {
                    Ok(result) => result?,
                    Err(_) => bail!("bench worker panicked"),
                }
            }
            Ok(())
        })?;
        let elapsed = started.elapsed();
        let total = batches * threads as u64;
        println!(
            "[bench] threads={threads} batches={total} elapsed={elapsed:?} per_batch={:?}",
            elapsed / total as u32
        );
    }
    Ok(())
}
