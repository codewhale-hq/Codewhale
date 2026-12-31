use super::*;
use std::sync::atomic::AtomicUsize;

#[test]
fn message_deltas_coalesce_until_a_handoff_boundary() {
    let (mut controller, mut worker_rx, event_tx, _journal_root) = wired_controller();
    controller
        .activate_prompt("run_fixture", "turn_fixture")
        .unwrap();
    controller.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: "Hello ".to_string(),
    });
    controller.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: "world".to_string(),
    });
    assert!(
        worker_rx.try_recv().is_err(),
        "deferred deltas coalesce before any transport handoff"
    );
    let events = controller
        .pending_runtime_events
        .get("run_fixture")
        .unwrap();
    assert_eq!(events.len(), 1, "both deltas share one envelope");
    assert_eq!(
        events.values().next().unwrap().envelope["payload"]["delta"],
        "Hello world"
    );

    controller.observe_engine_event(&EngineEvent::ToolCallStarted {
        model_call: None,
        id: "tool_fixture".to_string(),
        name: "shell".to_string(),
        input: json!({}),
    });
    let WorkerCommand::Upload { envelopes, .. } = worker_rx.try_recv().unwrap() else {
        panic!("the coalesced delta must hand off before a later event");
    };
    assert_eq!(envelopes[0]["event"], "item.delta");
    assert_eq!(envelopes[0]["payload"]["delta"], "Hello world");
    let WorkerCommand::Upload { envelopes, .. } = worker_rx.try_recv().unwrap() else {
        panic!("the tool event follows the coalesced delta");
    };
    assert_eq!(envelopes[0]["event"], "item.started");
    let tool_seq = envelopes[0]["seq"].as_u64().unwrap();

    controller.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: "in-flight-1 ".to_string(),
    });
    assert!(controller.try_next_event().is_none());
    assert!(
        worker_rx.try_recv().is_err(),
        "deltas stay deferred and coalescing while an earlier upload is still in flight"
    );
    controller.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: "in-flight-2".to_string(),
    });
    assert!(controller.try_next_event().is_none());
    assert!(worker_rx.try_recv().is_err());

    event_tx
        .send(RemoteEvent::RuntimeCursor {
            run_id: "run_fixture".to_string(),
            cursor: tool_seq,
        })
        .unwrap();
    assert!(matches!(
        controller.try_next_event(),
        Some(RemoteEvent::RuntimeCursor { cursor, .. }) if cursor == tool_seq
    ));
    let WorkerCommand::Upload { envelopes, .. } = worker_rx.try_recv().unwrap() else {
        panic!("acknowledging the in-flight upload immediately hands off the coalesced delta");
    };
    assert_eq!(envelopes[0]["payload"]["delta"], "in-flight-1 in-flight-2");
    let coalesced_seq = envelopes[0]["seq"].as_u64().unwrap();

    event_tx
        .send(RemoteEvent::RuntimeCursor {
            run_id: "run_fixture".to_string(),
            cursor: coalesced_seq,
        })
        .unwrap();
    assert!(matches!(
        controller.try_next_event(),
        Some(RemoteEvent::RuntimeCursor { cursor, .. }) if cursor == coalesced_seq
    ));
    controller.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: "again".to_string(),
    });
    assert!(worker_rx.try_recv().is_err());
    assert!(controller.try_next_event().is_none());
    let WorkerCommand::Upload { envelopes, .. } = worker_rx.try_recv().unwrap() else {
        panic!("an idle UI poll hands the deferred delta to the transport");
    };
    assert_eq!(envelopes[0]["payload"]["delta"], "again");
}

#[derive(Clone)]
struct OrderedUploadResponder {
    seqs: Arc<parking_lot::Mutex<Vec<u64>>>,
    fail_seq_once: u64,
    failed_once: Arc<AtomicUsize>,
    retry_timestamps: Arc<parking_lot::Mutex<Vec<Instant>>>,
}

impl wiremock::Respond for OrderedUploadResponder {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let batch = body["envelopes"].as_array().unwrap();
        let seq = batch.last().unwrap()["seq"].as_u64().unwrap();
        if seq == self.fail_seq_once {
            self.retry_timestamps.lock().push(Instant::now());
            if self.failed_once.fetch_add(1, Ordering::SeqCst) == 0 {
                return ResponseTemplate::new(503).set_body_json(json!({ "error": "busy" }));
            }
        }
        self.seqs
            .lock()
            .extend(batch.iter().map(|event| event["seq"].as_u64().unwrap()));
        ResponseTemplate::new(200).set_body_json(json!({
            "accepted": [],
            "count": batch.len(),
            "cursor": seq
        }))
    }
}

#[tokio::test]
async fn relay_worker_drains_accepted_uploads_immediately_and_backs_off_on_retryable() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let secrets_root = tempfile::tempdir().expect("isolated remote-control secrets");
    let _codewhale_home =
        codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_HOME", secrets_root.path());
    let server = MockServer::start().await;
    let plane = format!("{}/", server.uri().trim_end_matches('/'));
    let _control_plane =
        codewhale_engine::test_support::EnvVarGuard::set("CWC_RUNNER_CONTROL_PLANE_BASE", &plane);
    let base = runner_control_plane_base().expect("loopback control plane");
    save_persisted_enrollment(&fixture_enrollment(&base).persisted)
        .expect("persist matching enrollment");

    let access_token = codewhale_engine::test_support::future_test_jwt(&"a".repeat(40));
    Mock::given(method("POST"))
        .and(path("/api/runner/enrollments/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "enrollment": {
                "id": "enrollment_fixture",
                "userId": "account_fixture",
                "deviceId": "device_fixture",
                "runtimeVersion": "0.9.6",
                "runtimeCommit": "a".repeat(40),
                "capabilities": CAPABILITIES,
            },
            "credential": { "accessToken": access_token },
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/local-runners/connect"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture_connection_response()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/local-runners/runner_fixture/heartbeat"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/local-runners/runner_fixture/runs"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "runs": [{"id": "run_fixture"}] })),
        )
        .mount(&server)
        .await;
    let started = Arc::new(tokio::sync::Notify::new());
    let signal = Arc::clone(&started);
    Mock::given(method("GET"))
        .and(path(
            "/api/local-runners/runner_fixture/runs/run_fixture/commands",
        ))
        .respond_with(move |_: &wiremock::Request| {
            signal.notify_one();
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(10))
                .set_body_json(json!({"commands": []}))
        })
        .mount(&server)
        .await;

    let uploaded_seqs = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let retry_timestamps = Arc::new(parking_lot::Mutex::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path(
            "/api/local-runners/runner_fixture/runs/run_fixture/events",
        ))
        .respond_with(OrderedUploadResponder {
            seqs: Arc::clone(&uploaded_seqs),
            fail_seq_once: 5,
            failed_once: Arc::new(AtomicUsize::new(0)),
            retry_timestamps: Arc::clone(&retry_timestamps),
        })
        .mount(&server)
        .await;

    let start = fixture_start();
    let (worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, mut event_rx) = mpsc::unbounded_channel();
    let binding = Binding::capture(None, &start.target_ref).unwrap();
    let worker = tokio::spawn(async move {
        let mut phase = RelayPhase::Enrolling;
        relay_worker(
            start,
            None,
            Arc::new(RelayJournalUsage::new()),
            worker_rx,
            event_tx,
            &mut phase,
            binding,
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match event_rx.recv().await {
                Some(RemoteEvent::Connected { .. }) => break,
                Some(RemoteEvent::Notice(_)) => {}
                other => panic!("unexpected event before connect: {other:?}"),
            }
        }
    })
    .await
    .expect("relay worker should attach");

    let burst_start = Instant::now();
    for seq in 1..=4u64 {
        worker_tx
            .send(WorkerCommand::Upload {
                run_id: "run_fixture".to_string(),
                acknowledgements: Vec::new(),
                envelopes: vec![runtime_envelope(
                    seq,
                    "item.delta",
                    Some("turn_fixture"),
                    "2026-08-08T12:00:00Z".to_string(),
                    json!({ "kind": "agent_message", "delta": format!("chunk-{seq}") }),
                )],
            })
            .unwrap();
    }

    let mut acked = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while acked.last() != Some(&4) {
            if let Some(RemoteEvent::RuntimeCursor { cursor, .. }) = event_rx.recv().await {
                acked.push(cursor);
            }
        }
    })
    .await
    .expect("all 4 accepted envelopes should drain");
    let burst_elapsed = burst_start.elapsed();
    assert!(acked.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(*uploaded_seqs.lock(), vec![1, 2, 3, 4]);
    assert!(
        burst_elapsed < RUNTIME_UPLOAD_RETRY_INTERVAL.saturating_mul(2),
        "4 sequential accepted uploads should not sleep per envelope (took {burst_elapsed:?})"
    );

    worker_tx
        .send(WorkerCommand::Upload {
            run_id: "run_fixture".to_string(),
            acknowledgements: Vec::new(),
            envelopes: vec![runtime_envelope(
                5,
                "turn.completed",
                Some("turn_fixture"),
                "2026-08-08T12:00:01Z".to_string(),
                json!({ "turn": { "status": "completed", "usage": {} } }),
            )],
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(RemoteEvent::RuntimeCursor { cursor: 5, .. }) = event_rx.recv().await {
                break;
            }
        }
    })
    .await
    .expect("retryable upload should recover after backoff");
    let retry_times = retry_timestamps.lock().clone();
    assert_eq!(retry_times.len(), 2);
    let backoff = retry_times[1].saturating_duration_since(retry_times[0]);
    assert!(
        backoff >= RUNTIME_UPLOAD_RETRY_INTERVAL.saturating_sub(Duration::from_millis(30)),
        "retryable response must still honor retry backoff (waited {backoff:?})"
    );

    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("command read started");
    worker_tx
        .send(WorkerCommand::Upload {
            run_id: "run_fixture".into(),
            acknowledgements: Vec::new(),
            envelopes: vec![runtime_envelope(
                6,
                "approval.requested",
                Some("turn_second"),
                "2026-08-08T12:00:02Z".to_string(),
                json!({"id":"gate"}),
            )],
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(event) = event_rx.recv().await {
            if matches!(event, RemoteEvent::RuntimeCursor { cursor: 6, .. }) {
                return;
            }
        }
        panic!("relay terminated during control read");
    })
    .await
    .expect("approval must upload while commands are pending");
    assert_eq!(*uploaded_seqs.lock(), vec![1, 2, 3, 4, 5, 6]);
    worker_tx.send(WorkerCommand::Stop).unwrap();
    tokio::time::timeout(Duration::from_secs(3), worker)
        .await
        .expect("stop cancels outstanding read")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_partial_cursor_retries_the_same_batch_and_keeps_other_runs_separate() {
    let server = MockServer::start().await;
    let count = AtomicUsize::new(0);
    Mock::given(method("POST"))
        .and(path(
            "/api/local-runners/runner_fixture/runs/run_fixture/events",
        ))
        .respond_with(move |_: &wiremock::Request| {
            let cursor = 1 + count.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({ "cursor": cursor }))
        })
        .expect(2)
        .mount(&server)
        .await;
    let enrollment = fixture_enrollment(&format!("{}/", server.uri()));
    let client = computer::runner_client().unwrap();
    let mut outbox = RuntimeTransportOutbox::default();
    for seq in [1, 2, 4] {
        outbox
            .enqueue("run_fixture", json!({ "seq": seq }))
            .unwrap();
    }
    assert_eq!(
        outbox
            .try_flush_one(&client, &enrollment, "runner_fixture")
            .await
            .unwrap(),
        RuntimeFlushOutcome::Retryable(None)
    );
    outbox.enqueue("run_fixture", json!({"seq": 3})).unwrap();
    outbox.enqueue("another_run", json!({"seq": 1})).unwrap();
    assert_eq!(
        outbox
            .try_flush_one(&client, &enrollment, "runner_fixture")
            .await
            .unwrap(),
        RuntimeFlushOutcome::Accepted {
            run_id: "run_fixture".into(),
            cursor: 2
        }
    );
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].body, requests[1].body);
    let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["envelopes"], json!([{"seq":1}, {"seq":2}]));
    assert_eq!(outbox.events.len(), 3);
    assert!(outbox.events.contains_key(&("another_run".into(), 1)));
}

#[test]
fn journal_usage_tracks_full_budget_without_disconnect_and_opens_after_drain() {
    let (mut controller, _worker_rx, event_tx, _journal_root) = wired_controller();
    controller.status = Status::Connected;
    let ordinary_cap = MAX_JOURNAL_EVENTS - JOURNAL_RESERVED_INTEGRITY_EVENTS;
    for index in 0..ordinary_cap {
        assert!(controller.queue_runtime_envelope(
            "run_fixture",
            runtime_envelope(
                (index + 1) as u64,
                "item.delta",
                Some("turn_fixture"),
                "2026-08-08T12:00:00Z".to_string(),
                json!({ "kind": "agent_message", "delta": "x" }),
            ),
        ));
    }
    let (used_events, used_bytes, next_seq) = controller.journal_usage.snapshot();
    assert_eq!(used_events, ordinary_cap);
    assert!(used_bytes > 0);
    let mut budget = RelayJournalBudget {
        max_events: MAX_JOURNAL_EVENTS,
        max_bytes: MAX_JOURNAL_ENCODED_BYTES,
        reserved_integrity_events: JOURNAL_RESERVED_INTEGRITY_EVENTS,
        reserved_integrity_bytes: JOURNAL_RESERVED_INTEGRITY_BYTES,
        used_events,
        used_bytes,
        next_seq,
    };
    assert!(!budget.try_reserve(256, false));
    assert!(budget.try_reserve(256, true));
    assert_eq!(controller.status, Status::Connected);

    event_tx
        .send(RemoteEvent::RuntimeCursor {
            run_id: "run_fixture".to_string(),
            cursor: ordinary_cap as u64,
        })
        .unwrap();
    assert!(matches!(
        controller.try_next_event(),
        Some(RemoteEvent::RuntimeCursor { cursor, .. }) if cursor == ordinary_cap as u64
    ));
    let (drained_events, drained_bytes, _) = controller.journal_usage.snapshot();
    assert_eq!(drained_events, 0);
    assert_eq!(drained_bytes, 0);
    assert_eq!(controller.status, Status::Connected);
}

#[test]
fn delta_pressure_sheds_to_resync_and_preserves_integrity_capacity() {
    let (mut controller, _worker_rx, _event_tx, _journal_root) = wired_controller();
    let delta_budget = MAX_JOURNAL_EVENTS - JOURNAL_RESERVED_INTEGRITY_EVENTS;
    for index in 0..delta_budget {
        assert!(
            controller.queue_runtime_envelope(
                "run_fixture",
                runtime_envelope(
                    (index + 1) as u64,
                    "item.delta",
                    Some("turn_fixture"),
                    "2026-08-08T12:00:00Z".to_string(),
                    json!({ "kind": "agent_message", "delta": index.to_string() }),
                ),
            ),
            "delta {index} fits the unreserved budget"
        );
    }
    assert_eq!(controller.pending_event_count, delta_budget);

    let shed_seq = (delta_budget + 1) as u64;
    assert!(
        !controller.queue_runtime_envelope(
            "run_fixture",
            runtime_envelope(
                shed_seq,
                "item.delta",
                Some("turn_fixture"),
                "2026-08-08T12:00:00Z".to_string(),
                json!({ "kind": "agent_message", "delta": "over budget" }),
            ),
        ),
        "a delta beyond the unreserved budget is shed"
    );
    assert_eq!(controller.pending_event_count, delta_budget);
    assert!(controller.resync_required.contains("run_fixture"));
    assert_ne!(
        controller.status,
        Status::Failed,
        "delta pressure is ordinary and must not fail the relay"
    );

    controller
        .activate_prompt("run_fixture", "turn_fixture")
        .unwrap();
    controller.observe_engine_event(&turn_complete_event());
    assert!(
        controller.has_unacknowledged_integrity_events(),
        "the terminal envelope must use the reserved capacity"
    );
    assert_eq!(
        controller.take_pending_resync().as_deref(),
        Some("run_fixture"),
        "the shed run resynchronizes at its terminal boundary"
    );
    controller.upload_resync_snapshot("run_fixture", &[] as &[codewhale_models::Message]);
    assert!(
        controller
            .pending_runtime_events
            .get("run_fixture")
            .is_some_and(|events| events
                .values()
                .any(|entry| runtime_envelope_event(&entry.envelope) == Some("session.snapshot"))),
        "the bounded snapshot restores account truth"
    );
}

#[test]
fn coalescing_deferred_delta_respects_integrity_byte_reserve() {
    let (mut controller, _worker_rx, _event_tx, _journal_root) = wired_controller();
    controller
        .activate_prompt("run_fixture", "turn_fixture")
        .unwrap();
    let ordinary_byte_limit = MAX_JOURNAL_ENCODED_BYTES - JOURNAL_RESERVED_INTEGRITY_BYTES;
    let chunk = "a".repeat(60 * 1024);
    let mut seq = 1u64;
    while controller.pending_encoded_bytes + 70 * 1024 < ordinary_byte_limit {
        assert!(controller.queue_runtime_envelope(
            "run_fixture",
            runtime_envelope(
                seq,
                "item.delta",
                Some("turn_fixture"),
                "2026-08-08T12:00:00Z".to_string(),
                json!({ "kind": "agent_message", "delta": chunk }),
            ),
        ));
        seq += 1;
    }
    let remaining = ordinary_byte_limit.saturating_sub(controller.pending_encoded_bytes);
    if remaining > 1500 {
        let filler_len = remaining.saturating_sub(1500);
        assert!(controller.queue_runtime_envelope(
            "run_fixture",
            runtime_envelope(
                seq,
                "item.delta",
                Some("turn_fixture"),
                "2026-08-08T12:00:00Z".to_string(),
                json!({ "kind": "agent_message", "delta": "f".repeat(filler_len) }),
            ),
        ));
    }
    let tight_remaining = ordinary_byte_limit.saturating_sub(controller.pending_encoded_bytes);
    assert!(tight_remaining > 500 && tight_remaining <= 1600);
    let first_len = tight_remaining.saturating_sub(400);
    controller.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: "b".repeat(first_len),
    });
    assert!(controller.deferred_delta.contains_key("run_fixture"));
    assert!(controller.pending_encoded_bytes <= ordinary_byte_limit);

    let overflow_chunk = "c".repeat(2048);
    controller.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: overflow_chunk,
    });
    assert!(
        controller.pending_encoded_bytes <= ordinary_byte_limit,
        "coalescing must never consume bytes reserved for integrity events ({} > {ordinary_byte_limit})",
        controller.pending_encoded_bytes
    );
    assert!(controller.resync_required.contains("run_fixture"));
    assert_ne!(controller.status, Status::Failed);
}

#[test]
fn stale_budget_ordinary_backpressure_retries_runtime_chat_without_disconnect() {
    let (mut controller, _worker_rx, event_tx, _journal_root) = wired_controller();
    controller.status = Status::Connected;
    controller.attached_run_id = Some("run_fixture".to_string());
    let runtime_root = tempfile::tempdir().unwrap();
    let host = RuntimeChatRelayHost::open(
        codewhale_runtime::config::Config::default(),
        Arc::new(codewhale_plugins::PluginRegistry::empty(
            runtime_root.path(),
        )),
        runtime_root.path().to_path_buf(),
        "target_fixture".to_string(),
        "session_fixture".to_string(),
    )
    .unwrap();
    host.bind_account("account_fixture", "target_fixture")
        .unwrap();
    host.authorize_run("run_fixture").unwrap();
    controller.runtime_chat = Some(host.clone());

    let ordinary_cap = MAX_JOURNAL_EVENTS - JOURNAL_RESERVED_INTEGRITY_EVENTS;
    for index in 0..ordinary_cap {
        assert!(controller.queue_runtime_envelope(
            "run_fixture",
            runtime_envelope(
                (index + 1) as u64,
                "item.delta",
                Some("turn_classic"),
                "2026-08-08T12:00:00Z".to_string(),
                json!({ "kind": "agent_message", "delta": "fill" }),
            ),
        ));
    }

    host.install_projection_claim_for_tests("thread_native", 10);
    host.install_projection_claim_for_tests("thread_native", 11);
    let delta_proj = RuntimeChatProjection {
        run_id: "run_fixture".to_string(),
        native_thread_id: "thread_native".to_string(),
        native_seq: 10,
        source_event_id: "native_event_delta_10".to_string(),
        virtual_thread_id: "vthread_1".to_string(),
        virtual_turn_id: "vturn_1".to_string(),
        event: "item.delta",
        timestamp: "2026-08-08T12:00:00Z".to_string(),
        payload: json!({ "kind": "agent_message", "delta": "hello" }),
        claim_generation: 7,
    };
    let terminal_proj = RuntimeChatProjection {
        run_id: "run_fixture".to_string(),
        native_thread_id: "thread_native".to_string(),
        native_seq: 11,
        source_event_id: "native_event_done_11".to_string(),
        virtual_thread_id: "vthread_1".to_string(),
        virtual_turn_id: "vturn_1".to_string(),
        event: "turn.completed",
        timestamp: "2026-08-08T12:00:01Z".to_string(),
        payload: json!({ "turn": { "status": "completed", "usage": {} } }),
        claim_generation: 7,
    };

    event_tx
        .send(RemoteEvent::RuntimeChatProjection(delta_proj))
        .unwrap();
    event_tx
        .send(RemoteEvent::RuntimeChatProjection(terminal_proj))
        .unwrap();
    assert!(matches!(
        controller.try_next_event(),
        Some(RemoteEvent::RuntimeChatProjection(_))
    ));
    assert_eq!(controller.status, Status::Connected);
    assert!(!host.projection_is_claimed_for_tests("thread_native", 10));
    assert!(host.is_stale_projection("thread_native", 7));
    assert!(!controller.resync_required.contains("run_fixture"));
    assert!(matches!(
        controller.try_next_event(),
        Some(RemoteEvent::RuntimeChatProjection(_))
    ));
    assert_eq!(controller.status, Status::Connected);
    assert!(
        !controller.has_unacknowledged_integrity_events(),
        "trailing turn.completed from the evicted generation must not jump ahead of the backpressured delta"
    );

    let mut restored = HashMap::new();
    let mut run_events = BTreeMap::new();
    run_events.insert(
        99,
        runtime_chat_envelope(
            99,
            "item.delta",
            Some("vthread_1"),
            Some("vturn_1"),
            Some("native_event_restored_snake_case"),
            "2026-08-08T12:00:02Z".to_string(),
            json!({ "kind": "agent_message", "delta": "recovered" }),
        ),
    );
    restored.insert("run_fixture".to_string(), run_events);
    controller.reset_pending_from(restored);
    assert!(host.has_journaled_source_id_for_tests("native_event_restored_snake_case"));
}

#[tokio::test]
async fn same_session_reconnect_after_cursor_persist_failure_does_not_duplicate_coalesced_deltas() {
    let (mut controller, _worker_rx, event_tx, _journal_root) = wired_controller();
    controller.status = Status::Connected;
    controller.attached_run_id = Some("run_fixture".to_string());
    let runtime_root = tempfile::tempdir().unwrap();
    let host = RuntimeChatRelayHost::open(
        codewhale_runtime::config::Config::default(),
        Arc::new(codewhale_plugins::PluginRegistry::empty(
            runtime_root.path(),
        )),
        runtime_root.path().to_path_buf(),
        "target_fixture".to_string(),
        "session_fixture".to_string(),
    )
    .unwrap();
    host.bind_account("account_fixture", "target_fixture")
        .unwrap();
    host.authorize_run("run_fixture").unwrap();
    let thread_id = host.create_native_thread_for_tests().await;
    let virtual_thread_id = format!("local_thread_{}", "e".repeat(24));
    let virtual_turn_id = format!("local_turn_{}", "f".repeat(24));
    host.install_unsettled_turn_for_tests(
        "run_fixture",
        &thread_id,
        &virtual_thread_id,
        &virtual_turn_id,
    )
    .await
    .unwrap();
    host.append_native_delta_for_tests(&thread_id, "A").await;
    host.append_native_delta_for_tests(&thread_id, "B").await;
    controller.runtime_chat = Some(host.clone());

    let first_batch = host.pending_projections().await.unwrap();
    assert_eq!(first_batch.len(), 1);
    assert_eq!(first_batch[0].payload["delta"], "AB");

    host.inject_state_persist_failures_for_tests(2);
    event_tx
        .send(RemoteEvent::RuntimeChatProjection(first_batch[0].clone()))
        .unwrap();
    assert!(matches!(
        controller.try_next_event(),
        Some(RemoteEvent::Failed(_))
    ));
    assert_eq!(controller.status, Status::Failed);

    controller.reconcile_runtime_cursor("run_fixture", 1);
    assert!(
        controller
            .pending_runtime_events
            .contains_key("run_fixture"),
        "journal entry must stay durable while native cursor persist still fails"
    );

    controller.reconcile_runtime_cursor("run_fixture", 1);
    assert!(
        !controller
            .pending_runtime_events
            .contains_key("run_fixture"),
        "journal entry retires once native cursor repair succeeds"
    );

    host.append_native_delta_for_tests(&thread_id, "C").await;
    let after_reconnect = host.pending_projections().await.unwrap();
    assert_eq!(after_reconnect.len(), 1);
    assert_eq!(after_reconnect[0].payload["delta"], "C");
}

#[test]
fn integrity_overflow_fails_closed_without_restoring_input() {
    let (mut controller, _worker_rx, _event_tx, _journal_root) = wired_controller();
    controller.status = Status::Connected;
    for index in 0..MAX_JOURNAL_EVENTS {
        assert!(controller.queue_runtime_envelope(
            "run_fixture",
            runtime_envelope(
                (index + 1) as u64,
                "item.failed",
                Some("turn_fixture"),
                "2026-08-08T12:00:00Z".to_string(),
                json!({ "item": { "id": index.to_string(), "kind": "error" } }),
            ),
        ));
    }

    assert!(!controller.queue_runtime_envelope(
        "run_fixture",
        runtime_envelope(
            (MAX_JOURNAL_EVENTS + 1) as u64,
            "turn.completed",
            Some("turn_fixture"),
            "2026-08-08T12:00:00Z".to_string(),
            json!({ "turn": { "status": "failed", "usage": {} } }),
        ),
    ));
    assert_eq!(
        controller.status,
        Status::Failed,
        "losing integrity state can never be silent"
    );
    assert!(
        !controller.can_share_approval_with_web(),
        "a failed-closed relay keeps the shared-decision channel closed"
    );
}

#[test]
fn start_recovers_journaled_envelopes_and_resends_on_connect() {
    let dir = tempfile::tempdir().expect("journal tempdir");
    {
        let journal =
            RuntimeEventJournal::open(dir.path(), "target:fixture@01", "session:fixture@01")
                .expect("journal setup");
        let envelope = runtime_envelope(
            3,
            "turn.completed",
            Some("turn_fixture"),
            "2026-08-08T12:00:00Z".to_string(),
            json!({ "turn": { "status": "completed", "usage": {} } }),
        );
        let encoded_len = serde_json::to_vec(&envelope).unwrap().len();
        let pending = HashMap::from([(
            "run_fixture".to_string(),
            BTreeMap::from([(
                3,
                PendingRuntimeEnvelope {
                    envelope,
                    encoded_len,
                    integrity: true,
                    handed_off: true,
                    persisted: true,
                },
            )]),
        )]);
        journal
            .persist(&pending)
            .expect("previous process persisted");
    }

    let mut controller = RemoteControlController::default();
    let journal = RuntimeEventJournal::open(dir.path(), "target:fixture@01", "session:fixture@01")
        .expect("journal setup");
    controller.reset_pending_from(journal.load().expect("clean recovery"));
    controller.journal = Some(journal);
    assert!(
        controller.has_unacknowledged_integrity_events(),
        "recovered terminal state must gate /rc stop until acknowledged"
    );
    assert!(controller.stop_refusal().is_some());

    let (worker_tx, mut worker_rx) = mpsc::unbounded_channel();
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    controller.worker_tx = Some(worker_tx);
    controller.event_rx = Some(event_rx);
    event_tx
        .send(RemoteEvent::Connected {
            account_ref: "account_fixture".to_string(),
            runner_id: "runner_fixture".to_string(),
            target_ref: "target_fixture".to_string(),
            attachment: RemoteAttachment {
                run_id: "run_other".to_string(),
                workspace_id: "workspace_fixture".to_string(),
                runtime_cursor: 0,
                snapshot_present: false,
                runtime_chat_relay_protocol: RUNTIME_CHAT_RELAY_PROTOCOL.to_string(),
                runtime_chat_relay_challenge: "a".repeat(32),
            },
            links: RemoteLinks::default(),
        })
        .unwrap();
    controller.try_next_event().unwrap();
    let WorkerCommand::Upload { envelopes, .. } = worker_rx.try_recv().unwrap() else {
        panic!("recovered envelopes must resend on connect");
    };
    assert_eq!(envelopes[0]["seq"], 3);
    assert_eq!(envelopes[0]["event"], "turn.completed");
}

#[cfg(unix)]
#[test]
fn journal_directory_and_file_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let base = tempfile::tempdir().expect("journal tempdir");
    let dir = base.path().join("journal");
    let journal = RuntimeEventJournal::open(&dir, "target:fixture@01", "session:fixture@01")
        .expect("journal setup");
    let mut pending: HashMap<String, BTreeMap<u64, PendingRuntimeEnvelope>> = HashMap::new();
    let envelope = runtime_envelope(
        1,
        "turn.completed",
        None,
        "2026-08-08T12:00:00Z".to_string(),
        json!({ "turn": { "status": "completed", "usage": {} } }),
    );
    let encoded_len = serde_json::to_vec(&envelope).unwrap().len();
    pending.insert(
        "run_fixture".to_string(),
        BTreeMap::from([(
            1,
            PendingRuntimeEnvelope {
                envelope,
                encoded_len,
                integrity: true,
                handed_off: true,
                persisted: true,
            },
        )]),
    );
    journal.persist(&pending).expect("atomic persist");
    let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700, "journal directory must be private");
    let file_mode = std::fs::metadata(&journal.path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(file_mode, 0o600, "journal file must be owner-only");
}

#[test]
fn runtime_image_legacy_work_never_downgrades_to_text() {
    let image = codewhale_engine::image_attach::test_support::runtime_image_fixture(1);
    let command = json!({"type":"prompt.request","runId":"run_fixture","turnId":"turn_fixture","prompt":"look","images":[image]});
    assert!(
        parse_remote_command(&command, "run_fixture")
            .unwrap_err()
            .contains("legacy remote Work")
    );
    let mut text = command;
    text.as_object_mut().unwrap().remove("images");
    assert!(matches!(
        parse_remote_command(&text, "run_fixture").unwrap(),
        RemoteCommand::Prompt { .. }
    ));
}

#[test]
fn corrupt_journal_fails_closed_and_start_quarantines_it() {
    let dir = tempfile::tempdir().expect("journal tempdir");
    let probe = RuntimeEventJournal::open(dir.path(), "target_fixture", "session:fixture@01")
        .expect("journal setup");
    std::fs::write(&probe.path, b"{ not json").expect("plant corrupt journal");
    let corrupt_path = probe.path.clone();
    drop(probe);

    let mut controller = RemoteControlController::default();
    let error = controller
        .start(RemoteStart {
            journal_dir: Some(dir.path().to_path_buf()),
            ..fixture_start()
        })
        .expect_err("a corrupt journal must fail closed");
    assert_eq!(error, JOURNAL_UNTRUSTED_ERROR);
    assert_eq!(controller.status, Status::Failed);
    assert!(controller.status_line().contains(&error));
    assert!(controller.worker.is_none(), "no relay may start");
    assert!(
        !corrupt_path.exists(),
        "the untrusted journal must not stay in place"
    );
    assert!(
        corrupt_path.with_extension("corrupt").exists(),
        "the untrusted journal is quarantined, not silently discarded"
    );

    // A mismatched session tag is equally untrusted.
    let other = RuntimeEventJournal::open(dir.path(), "target:fixture@01", "session:fixture@02")
        .expect("journal setup");
    std::fs::write(
        &other.path,
        serde_json::to_vec(&json!({
            "schemaVersion": JOURNAL_SCHEMA_VERSION,
            "scope": "00000000000000000000000000000000",
            "runs": {},
        }))
        .unwrap(),
    )
    .expect("plant mismatched journal");
    assert_eq!(other.load().unwrap_err(), JOURNAL_UNTRUSTED_ERROR);
}

#[test]
fn classic_lease_active_index_failure_rolls_back_persisted_journal() {
    let (mut controller, _worker_rx, _event_tx, journal_root) = wired_controller();
    controller.status = Status::Connected;
    controller
        .activate_prompt("run_fixture", "turn_fixture")
        .unwrap();
    let active_index_path = controller
        .journal
        .as_ref()
        .unwrap()
        .active_index_path
        .clone();
    inject_journal_persist_failures(&active_index_path, 1);

    let err = controller.finish_classic_lease().unwrap_err();
    assert_eq!(err, JOURNAL_SETUP_ERROR);
    assert_eq!(controller.status, Status::Failed);
    assert!(controller.has_durable_classic_lease());
    drop(controller);

    let reopened = RuntimeEventJournal::open(
        journal_root.path(),
        "target_wired_fixture",
        "session_wired_fixture",
    )
    .unwrap();
    assert_eq!(
        reopened
            .classic_lease()
            .as_ref()
            .map(|lease| lease.run_id.as_str()),
        Some("run_fixture"),
        "on-disk journal must be rolled back to previous lease when active_index write fails"
    );
    assert_eq!(
        reopened
            .read_active_index()
            .unwrap()
            .as_ref()
            .map(|lease| lease.run_id.as_str()),
        Some("run_fixture")
    );
}

#[test]
fn saved_session_is_permanently_bound_to_its_first_remote_target() {
    let dir = tempfile::tempdir().expect("journal tempdir");
    let first = RuntimeEventJournal::open(dir.path(), "target_a", "session_shared")
        .expect("first target journal");
    assert_eq!(
        RuntimeEventJournal::open(dir.path(), "target_b", "session_shared")
            .err()
            .expect("a second target must fail closed"),
        CLASSIC_LEASE_SCOPE_ERROR
    );

    let pending_for = |run_id: &str, marker: &str| {
        let envelope = runtime_envelope(
            1,
            "turn.completed",
            None,
            "2026-08-08T12:00:00Z".to_string(),
            json!({ "turn": { "status": "completed" }, "marker": marker }),
        );
        let encoded_len = serde_json::to_vec(&envelope).unwrap().len();
        HashMap::from([(
            run_id.to_string(),
            BTreeMap::from([(
                1,
                PendingRuntimeEnvelope {
                    envelope,
                    encoded_len,
                    integrity: true,
                    handed_off: true,
                    persisted: true,
                },
            )]),
        )])
    };
    first.persist(&pending_for("run_a", "a")).unwrap();
    assert_eq!(
        first.load().unwrap().keys().collect::<Vec<_>>(),
        vec!["run_a"]
    );
    drop(first);
    assert_eq!(
        RuntimeEventJournal::open(dir.path(), "target_b", "session_shared")
            .err()
            .expect("the permanent target binding must fail closed"),
        CLASSIC_LEASE_SCOPE_ERROR,
        "the target binding survives terminal settlement and process restart"
    );
    RuntimeEventJournal::open(dir.path(), "target_a", "session_shared")
        .expect("the original target can reopen its saved session");
}

#[test]
fn separate_predispatch_crashes_on_one_run_get_distinct_recovery_turn_ids() {
    let root = tempfile::tempdir().unwrap();
    let first_recovery_turn;
    {
        let mut first = RemoteControlController::default();
        first.journal = Some(
            RuntimeEventJournal::open(root.path(), "target_generation", "session_generation")
                .unwrap(),
        );
        first
            .begin_classic_lease(ClassicRunLease {
                run_id: "run_generation".to_string(),
                turn_id: None,
                lease_id: String::new(),
                seq_floor: 0,
            })
            .unwrap();
    }
    {
        let mut recovered = RemoteControlController::default();
        let journal =
            RuntimeEventJournal::open(root.path(), "target_generation", "session_generation")
                .unwrap();
        recovered.reset_pending_from(journal.load().unwrap());
        recovered.journal = Some(journal);
        recovered.recover_classic_lease_before_worker().unwrap();
        first_recovery_turn =
            recovered.pending_runtime_events["run_generation"][&1].envelope["turn_id"]
                .as_str()
                .unwrap()
                .to_string();
        recovered.reconcile_runtime_cursor("run_generation", 1);
        recovered
            .begin_classic_lease(ClassicRunLease {
                run_id: "run_generation".to_string(),
                turn_id: None,
                lease_id: String::new(),
                seq_floor: recovered.runtime_seq_floor("run_generation"),
            })
            .unwrap();
    }
    let mut recovered_again = RemoteControlController::default();
    let journal =
        RuntimeEventJournal::open(root.path(), "target_generation", "session_generation").unwrap();
    recovered_again.reset_pending_from(journal.load().unwrap());
    recovered_again.journal = Some(journal);
    recovered_again
        .recover_classic_lease_before_worker()
        .unwrap();
    let second_recovery_turn = recovered_again.pending_runtime_events["run_generation"][&2]
        .envelope["turn_id"]
        .as_str()
        .unwrap();
    assert_ne!(first_recovery_turn, second_recovery_turn);
}

#[test]
fn classic_lease_active_index_rollback_failure_is_surfaced_in_status_detail() {
    let (mut controller, _worker_rx, _event_tx, _journal_root) = wired_controller();
    controller.status = Status::Connected;
    controller
        .activate_prompt("run_fixture", "turn_fixture")
        .unwrap();
    let active_index_path = controller
        .journal
        .as_ref()
        .unwrap()
        .active_index_path
        .clone();
    inject_journal_persist_failures(&active_index_path, 2);

    let err = controller.finish_classic_lease().unwrap_err();
    assert_eq!(controller.status, Status::Failed);
    assert_eq!(controller.status_detail, err);
    assert!(
        controller.status_detail.contains("rollback"),
        "status_detail must surface rollback failure: {}",
        controller.status_detail
    );
    assert!(controller.has_durable_classic_lease());
}

/// #6698: a process spawned between fork and exec while a journal is open
/// holds a duplicate of the lock descriptor. Dropping the journal must
/// still release the session lock, or the next same-process reopen fails
/// with the unfinished-account-turn error.
#[cfg(unix)]
#[test]
fn classic_session_lock_releases_while_a_duplicated_descriptor_survives() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("active_classic_fixture.lock");
    let lock = ClassicSessionOwnerLock::acquire(&path).unwrap();
    let inherited = lock._file.try_clone().unwrap();
    drop(lock);
    let reopened = ClassicSessionOwnerLock::acquire(&path)
        .expect("dropping the owner releases the lock despite a surviving duplicate");
    drop(reopened);
    drop(inherited);
}

#[test]
fn classic_lease_persist_failure_does_not_advance_active_index_and_surfaces_rollback_failure() {
    let (mut controller, _worker_rx, _event_tx, journal_root) = wired_controller();
    controller.status = Status::Connected;
    let journal_path = controller.journal.as_ref().unwrap().path.clone();
    let active_index_path = controller
        .journal
        .as_ref()
        .unwrap()
        .active_index_path
        .clone();
    inject_journal_persist_failures(&journal_path, 1);
    inject_journal_persist_failures(&active_index_path, 1);

    let err = controller
        .begin_classic_lease(ClassicRunLease {
            run_id: "run_fixture".to_string(),
            turn_id: Some("turn_fixture".to_string()),
            lease_id: String::new(),
            seq_floor: 0,
        })
        .unwrap_err();
    assert_eq!(err, JOURNAL_SETUP_ERROR);
    assert_eq!(controller.status, Status::Failed);
    assert!(!controller.has_durable_classic_lease());
    assert!(
        !take_journal_persist_failure(&journal_path),
        "journal persist must fail before active_index is touched"
    );
    assert!(
        take_journal_persist_failure(&active_index_path),
        "active_index write must not be attempted after persist fails"
    );
    assert!(
        controller
            .journal
            .as_ref()
            .unwrap()
            .read_active_index()
            .unwrap()
            .is_none()
    );
    drop(controller);

    let reopened = RuntimeEventJournal::open(
        journal_root.path(),
        "target_wired_fixture",
        "session_wired_fixture",
    )
    .unwrap();
    assert!(reopened.classic_lease().is_none());
}

#[test]
fn classic_terminal_cursor_repairs_failed_canonical_clear_before_compaction() {
    let (mut controller, _worker_rx, _event_tx, journal_root) = wired_controller();
    controller.status = Status::Connected;
    controller
        .activate_prompt("run_fixture", "turn_fixture")
        .unwrap();
    let state_path = controller
        .journal
        .as_ref()
        .unwrap()
        .active_index_path
        .clone();
    inject_journal_persist_failures(&state_path, 1);

    controller.observe_engine_event(&turn_complete_event());
    assert!(controller.has_durable_classic_lease());
    assert!(controller.has_active_run());
    let terminal_seq = *controller.pending_runtime_events["run_fixture"]
        .last_key_value()
        .unwrap()
        .0;
    controller.reconcile_runtime_cursor("run_fixture", terminal_seq);
    assert!(!controller.has_durable_classic_lease());
    assert!(!controller.has_active_run());
    assert!(controller.pending_runtime_events.is_empty());
    drop(controller);

    let journal = RuntimeEventJournal::open(
        journal_root.path(),
        "target_wired_fixture",
        "session_wired_fixture",
    )
    .unwrap();
    assert!(journal.classic_lease().is_none());
    assert!(journal.load().unwrap().is_empty());
}

#[test]
fn deferred_delta_hands_off_older_unsent_item_failed_in_order() {
    let (mut controller, mut worker_rx, _event_tx, _journal_root) = wired_controller();
    controller.status = Status::Connected;
    controller
        .activate_prompt("run_fixture", "turn_fixture")
        .unwrap();
    let journal_path = controller.journal.as_ref().unwrap().path.clone();
    inject_journal_persist_failures(&journal_path, 2);

    assert!(!controller.upload_envelope(
        "run_fixture",
        "item.failed",
        Some("turn_fixture"),
        json!({ "tool": { "id": "tool_fixture", "status": "failed" } }),
    ));
    assert!(worker_rx.try_recv().is_err());

    controller.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: "after failure".to_string(),
    });
    assert!(worker_rx.try_recv().is_err());

    let _ = controller.try_next_event();
    let WorkerCommand::Upload {
        envelopes: first, ..
    } = worker_rx.try_recv().unwrap()
    else {
        panic!("older item.failed must be sent before deferred delta");
    };
    let WorkerCommand::Upload {
        envelopes: second, ..
    } = worker_rx.try_recv().unwrap()
    else {
        panic!("deferred delta must follow older item.failed");
    };
    assert_eq!(first[0]["event"], "item.failed");
    assert_eq!(second[0]["event"], "item.delta");
    assert!(runtime_envelope_seq(&first[0]).unwrap() < runtime_envelope_seq(&second[0]).unwrap());
}

#[test]
fn a_late_deferred_ending_leaves_the_next_turn_attached() {
    let (mut controller, _sent, _events, _journal) = wired_controller();
    let next = ActiveRelayRun {
        run_id: "run_fixture".to_string(),
        turn_id: "turn_next".to_string(),
    };
    controller.active_run = Some(next.clone());
    controller.deferred_classic_terminal = Some(DeferredClassicTerminal {
        run_id: "run_fixture".to_string(),
        turn_id: "turn_ended".to_string(),
        pending_envelopes: Vec::new(),
    });
    controller.retry_deferred_classic_terminal();
    assert!(controller.deferred_classic_terminal.is_none());
    assert_eq!(
        controller.active_run.take().map(|active| active.turn_id),
        Some(next.turn_id)
    );
}

#[tokio::test]
async fn a_rate_limited_upload_keeps_the_event_and_waits_as_long_as_the_server_asks() {
    let server = MockServer::start().await;
    for (sent, waited) in [
        ("7", Some(Duration::from_secs(7))),
        ("86400", Some(RUNTIME_UPLOAD_MAX_REQUESTED_WAIT)),
        ("soon", None),
    ] {
        server.reset().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", sent))
            .mount(&server)
            .await;
        let enrollment = fixture_enrollment(&format!("{}/", server.uri()));
        let client = codewhale_release::tls::reqwest_client_builder()
            .build()
            .expect("fixture client");
        let mut outbox = RuntimeTransportOutbox::default();
        outbox
            .enqueue(
                "run_fixture",
                runtime_envelope(
                    1,
                    "item.delta",
                    None,
                    "2026-08-08T12:00:00Z".to_string(),
                    json!({ "delta": "kept" }),
                ),
            )
            .unwrap();
        assert_eq!(
            outbox
                .try_flush_one(&client, &enrollment, "runner_fixture")
                .await
                .unwrap(),
            RuntimeFlushOutcome::Retryable(waited)
        );
        assert_eq!(outbox.events.len(), 1);
    }
}

#[test]
fn a_rate_limited_poll_never_ends_a_terminal_relay() {
    let limited = "The remote-control server rejected a request (429 Too Many Requests).";
    let broken = "The remote-control server rejected a request (503 Service Unavailable).";
    assert!(commands::worth_repolling(limited, false));
    assert!(!commands::worth_repolling(broken, false));
    assert!(commands::worth_repolling(broken, true));
}
