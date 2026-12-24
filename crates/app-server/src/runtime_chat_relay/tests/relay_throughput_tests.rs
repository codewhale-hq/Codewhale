use super::*;

#[tokio::test]
async fn pending_projections_coalesces_delta_bursts_and_respects_budget_without_advancing_cursor() {
    let root = tempfile::tempdir().unwrap();
    let host = open_host(root.path());
    host.bind_account("account_fixture", "target_fixture")
        .unwrap();
    let thread = host
        .manager
        .create_thread(CreateThreadRequest::default())
        .await
        .unwrap();
    let mut relay_binding = binding();
    relay_binding.native_thread_id = thread.id.clone();
    host.insert_binding(relay_binding.clone()).await.unwrap();
    host.authorize_run("run_fixture").unwrap();

    let runtime_dir = host.state_path.parent().unwrap().join("runtime");
    let store = codewhale_engine::runtime_threads::RuntimeThreadStore::open(runtime_dir).unwrap();
    for index in 0..80 {
        store
            .append_event(
                &thread.id,
                Some("turn_native"),
                None,
                "item.delta",
                json!({ "kind": "agent_message", "delta": format!("tok{index} ") }),
            )
            .await
            .unwrap();
    }
    store
        .append_event(
            &thread.id,
            Some("turn_native"),
            None,
            "turn.completed",
            json!({ "turn": { "status": "completed", "usage": {} } }),
        )
        .await
        .unwrap();

    let full_budget = RelayJournalBudget {
        max_events: 10,
        max_bytes: 1024 * 1024,
        reserved_integrity_events: 10,
        reserved_integrity_bytes: 0,
        used_events: 0,
        used_bytes: 0,
        next_seq: 1,
    };
    let blocked = host
        .pending_projections_with_budget(full_budget)
        .await
        .unwrap();
    assert!(blocked.is_empty());
    assert_eq!(host.claimed_usage(), (0, 0));
    assert!(host.blocked_capacity_waits.lock().contains_key(&thread.id));
    let blocked_again = host
        .pending_projections_with_budget(full_budget)
        .await
        .unwrap();
    assert!(blocked_again.is_empty());

    let projections = host.pending_projections().await.unwrap();
    assert_eq!(projections.len(), 2);
    assert_eq!(projections[0].event, "item.delta");
    let expected_text: String = (0..80).map(|index| format!("tok{index} ")).collect();
    assert_eq!(projections[0].payload["delta"], expected_text);
    assert_eq!(projections[1].event, "turn.completed");
    assert!(host.pending_projections().await.unwrap().is_empty());

    for projection in &projections {
        host.mark_projected(
            &projection.native_thread_id,
            projection.native_seq,
            &projection.virtual_turn_id,
            projection.event,
        )
        .unwrap();
    }
    assert_eq!(host.claimed_usage(), (0, 0));
}

#[tokio::test]
async fn idle_pending_projections_does_not_reread_consumed_event_prefix() {
    let root = tempfile::tempdir().unwrap();
    let host = open_host(root.path());
    host.bind_account("account_fixture", "target_fixture")
        .unwrap();
    let thread = host
        .manager
        .create_thread(CreateThreadRequest::default())
        .await
        .unwrap();
    let mut relay_binding = binding();
    relay_binding.native_thread_id = thread.id.clone();
    host.insert_binding(relay_binding.clone()).await.unwrap();
    host.authorize_run("run_fixture").unwrap();

    let runtime_dir = host.state_path.parent().unwrap().join("runtime");
    let store =
        codewhale_engine::runtime_threads::RuntimeThreadStore::open(runtime_dir.clone()).unwrap();
    store
        .append_event(
            &thread.id,
            Some("turn_native"),
            None,
            "item.delta",
            json!({ "kind": "agent_message", "delta": "first-chunk" }),
        )
        .await
        .unwrap();

    let first = host.pending_projections().await.unwrap();
    assert_eq!(first.len(), 1);
    host.mark_projected(
        &first[0].native_thread_id,
        first[0].native_seq,
        &first[0].virtual_turn_id,
        first[0].event,
    )
    .unwrap();

    let events_file = runtime_dir
        .join("events")
        .join(format!("{}.jsonl", thread.id));
    let original_len = std::fs::metadata(&events_file).unwrap().len() as usize;
    assert!(original_len > 0);
    std::fs::write(&events_file, vec![b'X'; original_len]).unwrap();

    assert!(host.pending_projections().await.unwrap().is_empty());

    let record = RuntimeEventRecord {
        schema_version: 2,
        seq: first[0].native_seq + 1,
        timestamp: Utc::now(),
        thread_id: thread.id.clone(),
        turn_id: Some("turn_native".to_string()),
        item_id: None,
        event: "item.delta".to_string(),
        payload: json!({ "kind": "agent_message", "delta": "tail-chunk" }),
    };
    let mut appended = std::fs::OpenOptions::new()
        .append(true)
        .open(&events_file)
        .unwrap();
    use std::io::Write;
    writeln!(appended, "{}", serde_json::to_string(&record).unwrap()).unwrap();

    let tail = host.pending_projections().await.unwrap();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].payload["delta"], "tail-chunk");
}

#[tokio::test]
async fn shrunk_event_log_resets_read_offset_and_projects_new_events() {
    let root = tempfile::tempdir().unwrap();
    let host = open_host(root.path());
    host.bind_account("account_fixture", "target_fixture")
        .unwrap();
    let thread = host
        .manager
        .create_thread(CreateThreadRequest::default())
        .await
        .unwrap();
    let mut relay_binding = binding();
    relay_binding.native_thread_id = thread.id.clone();
    host.insert_binding(relay_binding.clone()).await.unwrap();
    host.authorize_run("run_fixture").unwrap();

    let runtime_dir = host.state_path.parent().unwrap().join("runtime");
    let store =
        codewhale_engine::runtime_threads::RuntimeThreadStore::open(runtime_dir.clone()).unwrap();
    for index in 0..5 {
        store
            .append_event(
                &thread.id,
                Some("turn_native"),
                None,
                "item.delta",
                json!({ "kind": "agent_message", "delta": format!("padding-{index}-{}", "a".repeat(200)) }),
            )
            .await
            .unwrap();
    }
    let first = host.pending_projections().await.unwrap();
    assert_eq!(first.len(), 1);
    host.mark_projected(
        &first[0].native_thread_id,
        first[0].native_seq,
        &first[0].virtual_turn_id,
        first[0].event,
    )
    .unwrap();

    let events_file = runtime_dir
        .join("events")
        .join(format!("{}.jsonl", thread.id));
    let fresh = RuntimeEventRecord {
        schema_version: 2,
        seq: first[0].native_seq + 1,
        timestamp: Utc::now(),
        thread_id: thread.id.clone(),
        turn_id: Some("turn_native".to_string()),
        item_id: None,
        event: "turn.completed".to_string(),
        payload: json!({ "turn": { "status": "completed", "usage": {} } }),
    };
    let line = format!("{}\n", serde_json::to_string(&fresh).unwrap());
    assert!(line.len() < std::fs::metadata(&events_file).unwrap().len() as usize);
    std::fs::write(&events_file, line).unwrap();

    let projected = host.pending_projections().await.unwrap();
    assert_eq!(projected.len(), 1);
    assert_eq!(projected[0].event, "turn.completed");
    assert_eq!(projected[0].native_seq, fresh.seq);
}

#[tokio::test]
async fn crash_recovery_flushes_and_projects_recovered_turn_completed() {
    let root = tempfile::tempdir().unwrap();
    let thread_id = {
        let host = open_host(root.path());
        host.bind_account("account_fixture", "target_fixture")
            .unwrap();
        let thread = host
            .manager
            .create_thread(CreateThreadRequest::default())
            .await
            .unwrap();
        let mut relay_binding = binding();
        relay_binding.native_thread_id = thread.id.clone();
        host.insert_binding(relay_binding).await.unwrap();
        let runtime_dir = host.state_path.parent().unwrap().join("runtime");
        let store =
            codewhale_engine::runtime_threads::RuntimeThreadStore::open(runtime_dir).unwrap();
        let turn: codewhale_engine::runtime_threads::TurnRecord = serde_json::from_value(json!({
            "id": "turn_native",
            "thread_id": thread.id,
            "status": "in_progress",
            "input_summary": "crash recovery fixture",
            "created_at": Utc::now(),
            "started_at": Utc::now(),
            "item_ids": [],
            "steer_count": 0
        }))
        .unwrap();
        store.save_turn(&turn).unwrap();
        thread.id
    };

    let reopened = open_host(root.path());
    reopened
        .bind_account("account_fixture", "target_fixture")
        .unwrap();
    reopened.authorize_run("run_fixture").unwrap();
    let projected = reopened.pending_projections().await.unwrap();
    assert!(
        projected
            .iter()
            .any(|item| item.native_thread_id == thread_id && item.event == "turn.completed"),
        "crash recovery receipt must flush and project turn.completed: {projected:?}"
    );
}

#[tokio::test]
async fn crash_before_cursor_recovery_skips_coalesced_batch_across_page_boundary() {
    let root = tempfile::tempdir().unwrap();
    let host = open_host(root.path());
    host.bind_account("account_fixture", "target_fixture")
        .unwrap();
    let thread = host
        .manager
        .create_thread(CreateThreadRequest::default())
        .await
        .unwrap();
    let mut relay_binding = binding();
    relay_binding.native_thread_id = thread.id.clone();
    host.insert_binding(relay_binding).await.unwrap();
    host.authorize_run("run_fixture").unwrap();

    let runtime_dir = host.state_path.parent().unwrap().join("runtime");
    let store = codewhale_engine::runtime_threads::RuntimeThreadStore::open(runtime_dir).unwrap();
    let mut last_delta_seq = 0u64;
    for index in 0..(RELAY_OFFSET_SCAN_LIMIT + 18) {
        let record = store
            .append_event(
                &thread.id,
                Some("turn_native"),
                None,
                "item.delta",
                json!({ "kind": "agent_message", "delta": format!("d{index};") }),
            )
            .await
            .unwrap();
        last_delta_seq = record.seq;
    }
    let terminal = store
        .append_event(
            &thread.id,
            Some("turn_native"),
            None,
            "turn.completed",
            json!({ "turn": { "status": "completed", "usage": {} } }),
        )
        .await
        .unwrap();

    host.record_journaled_source_ids([source_event_id(&thread.id, last_delta_seq)]);

    let projected = host.pending_projections().await.unwrap();
    assert_eq!(projected.len(), 1);
    assert_eq!(projected[0].event, "turn.completed");
    assert_eq!(projected[0].native_seq, terminal.seq);
    assert!(host.journaled_source_ids.lock().is_empty());
}

#[tokio::test]
async fn oversized_single_delta_does_not_strand_turn_completed() {
    let root = tempfile::tempdir().unwrap();
    let host = open_host(root.path());
    host.bind_account("account_fixture", "target_fixture")
        .unwrap();
    let thread = host
        .manager
        .create_thread(CreateThreadRequest::default())
        .await
        .unwrap();
    let mut relay_binding = binding();
    relay_binding.native_thread_id = thread.id.clone();
    host.insert_binding(relay_binding).await.unwrap();
    host.authorize_run("run_fixture").unwrap();

    let runtime_dir = host.state_path.parent().unwrap().join("runtime");
    let store =
        codewhale_engine::runtime_threads::RuntimeThreadStore::open(runtime_dir.clone()).unwrap();
    let virtual_turn_id = binding().turns.keys().next().unwrap().clone();
    let next_seq = store
        .events_since(&thread.id, None)
        .unwrap()
        .last()
        .map_or(1, |event| event.seq + 1);
    let fixed_rfc3339_ts = "2026-08-08T12:00:00.123456789+00:00".to_string();
    let mut exact_probe = RuntimeChatProjection {
        run_id: "run_fixture".to_string(),
        native_thread_id: thread.id.clone(),
        native_seq: next_seq,
        claim_generation: 0,
        virtual_thread_id: binding().virtual_thread_id,
        virtual_turn_id: virtual_turn_id.clone(),
        source_event_id: source_event_id(&thread.id, next_seq),
        timestamp: fixed_rfc3339_ts.clone(),
        event: "item.delta",
        payload: json!({ "kind": "agent_message", "delta": "" }),
    };
    let empty_wire = encoded_projection_wire_bytes(&exact_probe, 1);
    let exact_fit_delta = "y".repeat(RELAY_MAX_PROJECTION_ENVELOPE_BYTES - empty_wire);
    exact_probe.payload = json!({ "kind": "agent_message", "delta": exact_fit_delta.clone() });
    assert_eq!(
        encoded_projection_wire_bytes(&exact_probe, 1),
        RELAY_MAX_PROJECTION_ENVELOPE_BYTES
    );
    let mut over_by_one_probe = exact_probe.clone();
    over_by_one_probe.payload =
        json!({ "kind": "agent_message", "delta": format!("{exact_fit_delta}z") });
    assert_eq!(
        encoded_projection_wire_bytes(&over_by_one_probe, 1),
        RELAY_MAX_PROJECTION_ENVELOPE_BYTES + 1
    );
    clamp_delta_projection(
        &mut over_by_one_probe,
        1,
        RELAY_MAX_PROJECTION_ENVELOPE_BYTES,
    );
    assert!(
        encoded_projection_wire_bytes(&over_by_one_probe, 1) <= RELAY_MAX_PROJECTION_ENVELOPE_BYTES
    );
    assert!(
        over_by_one_probe.payload["delta"]
            .as_str()
            .unwrap()
            .ends_with("\n[truncated]")
    );
    let exact_record = store
        .append_event(
            &thread.id,
            Some("turn_native"),
            None,
            "item.delta",
            json!({ "kind": "agent_message", "delta": exact_fit_delta.clone() }),
        )
        .await
        .unwrap();
    assert_eq!(exact_record.seq, next_seq);
    let events_jsonl = runtime_dir
        .join("events")
        .join(format!("{}.jsonl", thread.id));
    let mut rewritten_lines = Vec::new();
    let mut rewrote_target = false;
    for line in std::fs::read_to_string(&events_jsonl).unwrap().lines() {
        let mut parsed: serde_json::Value = serde_json::from_str(line).unwrap();
        if parsed.get("seq").and_then(serde_json::Value::as_u64) == Some(exact_record.seq) {
            parsed["timestamp"] = json!(fixed_rfc3339_ts);
            rewrote_target = true;
        }
        rewritten_lines.push(serde_json::to_string(&parsed).unwrap());
    }
    assert!(rewrote_target);
    std::fs::write(&events_jsonl, format!("{}\n", rewritten_lines.join("\n"))).unwrap();
    store
        .append_event(
            &thread.id,
            Some("turn_native"),
            None,
            "item.delta",
            json!({ "kind": "agent_message", "delta": "x".repeat(3 * 1024 * 1024 + 4096) }),
        )
        .await
        .unwrap();
    store
        .append_event(
            &thread.id,
            Some("turn_native"),
            None,
            "turn.completed",
            json!({ "turn": { "status": "completed", "usage": {} } }),
        )
        .await
        .unwrap();

    let standard_budget = RelayJournalBudget {
        max_events: 256,
        max_bytes: 4 * 1024 * 1024,
        reserved_integrity_events: 64,
        reserved_integrity_bytes: 1024 * 1024,
        used_events: 0,
        used_bytes: 0,
        next_seq: 1,
    };
    let projected = host
        .pending_projections_with_budget(standard_budget)
        .await
        .unwrap();
    assert_eq!(projected.len(), 3);
    let actual_wire_first = encoded_projection_wire_bytes(&projected[0], 1);
    assert_eq!(actual_wire_first, RELAY_MAX_PROJECTION_ENVELOPE_BYTES);
    assert_eq!(projected[0].payload["delta"], exact_fit_delta);
    assert_eq!(projected[1].event, "item.delta");
    assert!(encoded_projection_wire_bytes(&projected[1], 2) <= RELAY_MAX_PROJECTION_ENVELOPE_BYTES);
    assert!(
        projected[1].payload["delta"]
            .as_str()
            .unwrap()
            .ends_with("\n[truncated]")
    );
    assert_eq!(projected[2].event, "turn.completed");

    host.release_all_projection_claims();
    let tiny_ordinary_budget = RelayJournalBudget {
        max_events: 256,
        max_bytes: 1024 * 1024 + 200,
        reserved_integrity_events: 64,
        reserved_integrity_bytes: 1024 * 1024,
        used_events: 0,
        used_bytes: 0,
        next_seq: 1,
    };
    let skipped_delta = host
        .pending_projections_with_budget(tiny_ordinary_budget)
        .await
        .unwrap();
    assert_eq!(skipped_delta.len(), 1);
    assert_eq!(skipped_delta[0].event, "turn.completed");
}
