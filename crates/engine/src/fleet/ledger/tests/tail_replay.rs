use super::*;

#[test]
fn a_full_page_of_worker_tail_events_resumes_at_the_terminal_event() {
    let tmp = TempDir::new().unwrap();
    let ledger = FleetLedger::open(tmp.path()).unwrap();
    let run = sample_run("replay");
    ledger.create_run(&run).unwrap();
    ledger.enqueue(sample_entry("replay", "task-a")).unwrap();
    ledger
        .lease_task(&run.id, "task-a", "worker-1", "2026-06-12T17:01:00Z", None)
        .unwrap();
    let start = ledger.replay_events(&run.id, None, 1).unwrap().next_cursor;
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
            vec![FleetWorkerEventPayload::Running; 50],
            None,
            receipt,
        )
        .unwrap()
        .unwrap();

    let page = ledger.replay_events(&run.id, start.as_deref(), 50).unwrap();
    assert_eq!(page.events.len(), 50);
    assert!(page.has_more);
    let valid = regex::Regex::new(r"^fev1_[A-Za-z0-9_]{1,91}$").unwrap();
    for (index, event) in page.events.iter().enumerate() {
        assert_eq!(event.worker_seq, Some(index as u64 + 1));
        assert!(valid.is_match(&event.cursor), "{}", event.cursor);
    }
    let cursor = page.next_cursor.unwrap();
    assert_eq!(cursor, page.events[49].cursor);
    drop(ledger);
    let reopened = FleetLedger::open(tmp.path()).unwrap();
    let remaining = reopened.replay_events(&run.id, Some(&cursor), 50).unwrap();
    assert!(!remaining.has_more);
    assert_eq!(remaining.events.len(), 2);
    assert_eq!(remaining.events[0].event, "fleet.worker.completed");
    assert_eq!(remaining.events[1].event, "fleet.task.receipt_recorded");
    let legacy = cursor.replace("_tail_", "_tail-");
    assert_ne!(legacy, cursor);
    assert_eq!(
        reopened
            .replay_events(&run.id, Some(&legacy), 50)
            .unwrap()
            .events,
        remaining.events
    );
}
