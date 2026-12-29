use super::*;

fn worker_event(run_id: &FleetRunId, worker_id: &str, task_id: &str, seq: u64) -> FleetWorkerEvent {
    FleetWorkerEvent {
        seq,
        run_id: run_id.clone(),
        worker_id: worker_id.to_string(),
        task_id: task_id.to_string(),
        timestamp: format!("2026-06-12T17:00:{:02}Z", seq % 60),
        payload: FleetWorkerEventPayload::Running,
        extra: BTreeMap::new(),
    }
}

#[test]
fn incremental_append_reads_only_new_bytes_and_matches_full_replay() {
    let tmp = TempDir::new().unwrap();
    let ledger = FleetLedger::open(tmp.path()).unwrap();
    let alpha = sample_run("alpha");
    let beta = sample_run("beta");
    ledger.create_run(&alpha).unwrap();
    ledger.create_run(&beta).unwrap();
    ledger.enqueue(sample_entry("alpha", "task-a")).unwrap();
    ledger
        .lease_task(
            &alpha.id,
            "task-a",
            "worker-1",
            "2026-06-12T17:00:00Z",
            None,
        )
        .unwrap();
    for seq in 1..=120 {
        ledger
            .append_event(worker_event(&alpha.id, "worker-1", "task-a", seq))
            .unwrap();
    }
    for seq in 1..=40 {
        ledger
            .append_event(worker_event(&beta.id, "worker-2", "task-b", seq))
            .unwrap();
    }

    let len_before = std::fs::metadata(ledger.path()).unwrap().len();
    let mut tail = FleetEventReplayTail::default();
    let initial = ledger
        .replay_events_incremental(&mut tail, &alpha.id, None, 200)
        .unwrap();
    assert_eq!(tail.stats().full_rebuilds, 1);
    assert_eq!(tail.stats().last_bytes_read, len_before);
    assert_eq!(tail.byte_offset(), len_before);
    let after = initial.next_cursor.clone().unwrap();

    ledger
        .append_event(worker_event(&alpha.id, "worker-1", "task-a", 121))
        .unwrap();
    ledger
        .heartbeat("worker-1", "2026-06-12T17:05:00Z", Some(12.5), Some(256))
        .unwrap();
    let len_after = std::fs::metadata(ledger.path()).unwrap().len();
    let appended_bytes = len_after - len_before;

    let incremental = ledger
        .replay_events_incremental(&mut tail, &alpha.id, Some(&after), 200)
        .unwrap();
    assert_eq!(tail.stats().full_rebuilds, 1);
    assert_eq!(tail.stats().last_tail_bytes_read, appended_bytes);
    assert!(
        tail.stats().last_bytes_read < len_before / 5,
        "expected incremental read ({}) to stay far below full ledger size ({})",
        tail.stats().last_bytes_read,
        len_before
    );
    assert_eq!(incremental.events.len(), 2);
    assert_eq!(incremental.events[0].event, "fleet.worker.running");
    assert_eq!(incremental.events[1].event, "fleet.worker.heartbeat");

    let stateless = ledger.replay_events(&alpha.id, Some(&after), 200).unwrap();
    assert_eq!(incremental, stateless);

    let next_after = incremental.next_cursor.unwrap();
    let idle = ledger
        .replay_events_incremental(&mut tail, &alpha.id, Some(&next_after), 200)
        .unwrap();
    assert!(idle.events.is_empty());
    assert!(!idle.has_more);
    assert_eq!(tail.stats().last_tail_bytes_read, 0);
    assert_eq!(tail.stats().full_rebuilds, 1);
}

#[test]
fn torn_last_line_is_not_consumed_until_complete_or_quarantined() {
    let tmp = TempDir::new().unwrap();
    let ledger = FleetLedger::open(tmp.path()).unwrap();
    let run = sample_run("torn");
    ledger.create_run(&run).unwrap();
    ledger.enqueue(sample_entry("torn", "task-a")).unwrap();
    ledger
        .lease_task(&run.id, "task-a", "worker-1", "2026-06-12T17:00:00Z", None)
        .unwrap();

    let mut tail = FleetEventReplayTail::default();
    let initial = ledger
        .replay_events_incremental(&mut tail, &run.id, None, 100)
        .unwrap();
    let after_initial = initial.next_cursor.unwrap();
    let offset_before_torn = tail.byte_offset();
    let line_before_torn = tail.line_no();

    let full_line = serde_json::to_string(&FleetLedgerRecord::EventAppended {
        event: worker_event(&run.id, "worker-1", "task-a", 1),
    })
    .unwrap();
    let split_at = full_line.len() / 2;
    {
        let mut f = OpenOptions::new().append(true).open(ledger.path()).unwrap();
        f.write_all(&full_line.as_bytes()[..split_at]).unwrap();
        f.flush().unwrap();
    }

    let while_torn = ledger
        .replay_events_incremental(&mut tail, &run.id, Some(&after_initial), 100)
        .unwrap();
    assert!(while_torn.events.is_empty());
    assert_eq!(tail.byte_offset(), offset_before_torn);
    assert_eq!(tail.line_no(), line_before_torn);
    assert_eq!(tail.stats().full_rebuilds, 1);

    {
        let mut f = OpenOptions::new().append(true).open(ledger.path()).unwrap();
        f.write_all(&full_line.as_bytes()[split_at..]).unwrap();
        f.write_all(b"\n").unwrap();
        f.flush().unwrap();
    }

    let after_complete = ledger
        .replay_events_incremental(&mut tail, &run.id, Some(&after_initial), 100)
        .unwrap();
    assert_eq!(after_complete.events.len(), 1);
    assert_eq!(tail.line_no(), line_before_torn + 1);
    assert_eq!(tail.stats().full_rebuilds, 1);
    assert_eq!(
        after_complete,
        ledger
            .replay_events(&run.id, Some(&after_initial), 100)
            .unwrap()
    );

    let after_seq1 = after_complete.next_cursor.unwrap();
    let offset_before_corrupt = tail.byte_offset();
    let line_before_corrupt = tail.line_no();
    {
        let mut f = OpenOptions::new().append(true).open(ledger.path()).unwrap();
        f.write_all(br#"{"record":"event_appended","event":{"seq":99"#)
            .unwrap();
        f.flush().unwrap();
    }
    let still_torn = ledger
        .replay_events_incremental(&mut tail, &run.id, Some(&after_seq1), 100)
        .unwrap();
    assert!(still_torn.events.is_empty());
    assert_eq!(tail.byte_offset(), offset_before_corrupt);
    assert_eq!(tail.line_no(), line_before_corrupt);

    ledger
        .append_event(worker_event(&run.id, "worker-1", "task-a", 2))
        .unwrap();
    let after_quarantine = ledger
        .replay_events_incremental(&mut tail, &run.id, Some(&after_seq1), 100)
        .unwrap();
    assert_eq!(after_quarantine.events.len(), 1);
    assert_eq!(after_quarantine.events[0].worker_seq, Some(2));
    assert_eq!(tail.line_no(), line_before_corrupt + 2);
    assert_eq!(tail.stats().full_rebuilds, 1);
    assert_eq!(
        after_quarantine,
        ledger
            .replay_events(&run.id, Some(&after_seq1), 100)
            .unwrap()
    );
}

#[test]
fn replaced_or_shrunk_file_returns_cursor_unavailable_even_when_longer() {
    let tmp = TempDir::new().unwrap();
    let ledger = FleetLedger::open(tmp.path()).unwrap();
    let run = sample_run("replace");
    ledger.create_run(&run).unwrap();
    ledger.enqueue(sample_entry("replace", "task-a")).unwrap();
    ledger
        .lease_task(&run.id, "task-a", "worker-1", "2026-06-12T17:00:00Z", None)
        .unwrap();

    let mut tail = FleetEventReplayTail::default();
    let initial = ledger
        .replay_events_incremental(&mut tail, &run.id, None, 100)
        .unwrap();
    let old_cursor = initial.next_cursor.unwrap();
    let old_offset = tail.byte_offset();

    ledger.compact().unwrap();
    for seq in 1..=10 {
        ledger
            .append_event(worker_event(&run.id, "worker-1", "task-a", seq))
            .unwrap();
    }
    let compacted_len = std::fs::metadata(ledger.path()).unwrap().len();
    assert!(
        compacted_len > old_offset,
        "compacted file ({compacted_len}) must exceed old offset ({old_offset})"
    );
    assert!(matches!(
        ledger.replay_events_incremental(&mut tail, &run.id, Some(&old_cursor), 100),
        Err(FleetEventReplayError::CursorUnavailable { .. })
    ));
    assert_eq!(tail.stats().full_rebuilds, 2);

    let reloaded = ledger
        .replay_events_incremental(&mut tail, &run.id, None, 100)
        .unwrap();
    assert!(reloaded.history_truncated);
    let post_compact_cursor = reloaded.next_cursor.unwrap();
    let post_compact_offset = tail.byte_offset();

    let mut replacement = String::new();
    let mut alt_run = sample_run("replace");
    alt_run.created_at = "2026-06-12T18:00:00Z".to_string();
    replacement.push_str(
        &serde_json::to_string(&FleetLedgerRecord::RunCreated {
            run: Box::new(alt_run),
        })
        .unwrap(),
    );
    replacement.push('\n');
    for seq in 1..=40 {
        replacement.push_str(
            &serde_json::to_string(&FleetLedgerRecord::EventAppended {
                event: worker_event(&run.id, "worker-1", "task-a", seq),
            })
            .unwrap(),
        );
        replacement.push('\n');
    }
    assert!(replacement.len() as u64 > post_compact_offset);
    {
        let mut f = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(ledger.path())
            .unwrap();
        f.write_all(replacement.as_bytes()).unwrap();
        f.flush().unwrap();
    }
    assert!(matches!(
        ledger.replay_events_incremental(&mut tail, &run.id, Some(&post_compact_cursor), 100),
        Err(FleetEventReplayError::CursorUnavailable { .. })
    ));
    assert_eq!(tail.stats().full_rebuilds, 3);

    let after_overwrite = ledger
        .replay_events_incremental(&mut tail, &run.id, None, 100)
        .unwrap();
    let overwrite_cursor = after_overwrite.next_cursor.unwrap();
    let first_line_only = replacement.lines().next().unwrap();
    {
        let mut f = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(ledger.path())
            .unwrap();
        f.write_all(first_line_only.as_bytes()).unwrap();
        f.write_all(b"\n").unwrap();
        f.flush().unwrap();
    }
    assert!(matches!(
        ledger.replay_events_incremental(&mut tail, &run.id, Some(&overwrite_cursor), 100),
        Err(FleetEventReplayError::CursorUnavailable { .. })
    ));
    assert_eq!(tail.stats().full_rebuilds, 4);
}

#[test]
fn incremental_paging_with_has_more_and_legacy_tail_cursors() {
    let tmp = TempDir::new().unwrap();
    let ledger = FleetLedger::open(tmp.path()).unwrap();
    let run = sample_run("paged");
    ledger.create_run(&run).unwrap();
    ledger.enqueue(sample_entry("paged", "task-a")).unwrap();
    ledger
        .lease_task(&run.id, "task-a", "worker-1", "2026-06-12T17:00:00Z", None)
        .unwrap();

    let mut tail = FleetEventReplayTail::default();
    let initial = ledger
        .replay_events_incremental(&mut tail, &run.id, None, 10)
        .unwrap();
    let start_cursor = initial.next_cursor.unwrap();

    let finished = "2026-06-12T17:02:00Z";
    let receipt = serde_json::from_value(json!({
        "run_id": run.id, "task_id": "task-a", "worker_id": "worker-1",
        "attempt": 1, "completed_at": finished, "result": "pass"
    }))
    .unwrap();
    ledger
        .finalize_task_attempt_with_tail_if_leased(
            &run.id,
            "worker-1",
            "task-a",
            1,
            finished,
            FleetWorkerEventPayload::Completed {
                exit_code: Some(0),
                summary: None,
            },
            vec![FleetWorkerEventPayload::Running; 5],
            None,
            receipt,
        )
        .unwrap()
        .unwrap();
    for seq in 10..=12 {
        ledger
            .append_event(worker_event(&run.id, "worker-1", "task-a", seq))
            .unwrap();
    }

    let mut collected = Vec::new();
    let page1 = ledger
        .replay_events_incremental(&mut tail, &run.id, Some(&start_cursor), 3)
        .unwrap();
    assert_eq!(page1.events.len(), 3);
    assert!(page1.has_more);
    assert_eq!(tail.stats().full_rebuilds, 1);
    collected.extend(page1.events);

    let legacy_cursor = page1.next_cursor.unwrap().replace("_tail_", "_tail-");
    let page2 = ledger
        .replay_events_incremental(&mut tail, &run.id, Some(&legacy_cursor), 3)
        .unwrap();
    assert_eq!(page2.events.len(), 3);
    assert!(page2.has_more);
    assert_eq!(tail.stats().last_tail_bytes_read, 0);
    assert_eq!(tail.stats().full_rebuilds, 1);
    collected.extend(page2.events);

    let cursor2 = page2.next_cursor.unwrap();
    let page3 = ledger
        .replay_events_incremental(&mut tail, &run.id, Some(&cursor2), 3)
        .unwrap();
    assert_eq!(page3.events.len(), 3);
    assert!(page3.has_more);
    assert_eq!(tail.stats().last_tail_bytes_read, 0);
    assert_eq!(tail.stats().full_rebuilds, 1);
    collected.extend(page3.events);

    let cursor3 = page3.next_cursor.unwrap();
    let page4 = ledger
        .replay_events_incremental(&mut tail, &run.id, Some(&cursor3), 3)
        .unwrap();
    assert_eq!(page4.events.len(), 1);
    assert!(!page4.has_more);
    assert_eq!(tail.stats().last_tail_bytes_read, 0);
    assert_eq!(tail.stats().full_rebuilds, 1);
    collected.extend(page4.events);

    let expected = ledger
        .replay_events(&run.id, Some(&start_cursor), 100)
        .unwrap();
    assert_eq!(collected, expected.events);
}

#[test]
fn appended_replay_epoch_forces_full_read_and_invalidates_cursor() {
    let tmp = TempDir::new().unwrap();
    let ledger = FleetLedger::open(tmp.path()).unwrap();
    let run = sample_run("epoch-mid");
    ledger.create_run(&run).unwrap();

    let mut tail = FleetEventReplayTail::default();
    let initial = ledger
        .replay_events_incremental(&mut tail, &run.id, None, 10)
        .unwrap();
    let cursor = initial.next_cursor.unwrap();

    let epoch_line = serde_json::to_string(&FleetLedgerRecord::ReplayEpoch {
        epoch: "rotated-mid-tail".to_string(),
    })
    .unwrap();
    {
        let mut f = OpenOptions::new().append(true).open(ledger.path()).unwrap();
        f.write_all(epoch_line.as_bytes()).unwrap();
        f.write_all(b"\n").unwrap();
        f.flush().unwrap();
    }

    assert!(matches!(
        ledger.replay_events_incremental(&mut tail, &run.id, Some(&cursor), 10),
        Err(FleetEventReplayError::CursorUnavailable { .. })
    ));
    assert_eq!(tail.stats().full_rebuilds, 2);
}
