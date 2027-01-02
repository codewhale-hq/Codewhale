use super::*;

fn delta(text: &str) -> EngineEvent {
    EngineEvent::MessageDelta {
        index: 0,
        content: text.to_string(),
    }
}

fn started(turn: &str) -> EngineEvent {
    EngineEvent::TurnStarted {
        previous_source: None,
        turn_id: turn.to_string(),
        created_at: chrono::Utc::now(),
        route: None,
        submission_id: None,
    }
}

fn accepted_controller() -> (
    RemoteControlController,
    mpsc::UnboundedReceiver<WorkerCommand>,
    mpsc::UnboundedSender<RemoteEvent>,
    tempfile::TempDir,
) {
    let wired = wired_controller();
    let mut controller = wired.0;
    controller.accept_conversation_for_tests("accepted");
    controller.status = Status::Connected;
    controller.attached_run_id = Some("run_fixture".to_string());
    controller
        .activate_prompt("run_fixture", "turn_accepted")
        .unwrap();
    controller.observe_engine_event(&delta("accepted words"));
    (controller, wired.1, wired.2, wired.3)
}

fn terminal_statuses(controller: &RemoteControlController) -> Vec<String> {
    controller
        .pending_envelopes_for_tests()
        .iter()
        .filter(|event| event["event"] == "turn.completed")
        .map(|event| {
            assert_eq!(event["turn_id"], "turn_accepted");
            event["payload"]["turn"]["status"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn a_new_conversation_uploads_nothing_and_the_accepted_turn_keeps_its_ending() {
    let (mut controller, mut worker_rx, event_tx, _root) = accepted_controller();
    controller.follow_conversation(Some("accepted"));
    assert!(!controller.has_left_conversation());

    controller.follow_conversation(Some("other"));
    assert!(controller.has_left_conversation());
    assert!(controller.take_left_notice());
    assert!(!controller.take_left_notice());
    controller.settle_left_conversation(true).await;
    assert!(controller.has_active_run());

    let mut ending = turn_complete_event();
    if let EngineEvent::TurnComplete { turn_id, .. } = &mut ending {
        *turn_id = Some("turn_accepted".to_string());
    }
    controller.observe_engine_event(&ending);
    assert!(!controller.has_active_run());
    assert_eq!(terminal_statuses(&controller), ["completed"]);

    let before = controller.pending_envelopes_for_tests().len();
    controller.observe_engine_event(&started("turn_other"));
    controller.observe_engine_event(&delta("private words"));
    controller.observe_engine_event(&EngineEvent::ToolCallStarted {
        model_call: None,
        id: "tool_other".to_string(),
        name: "private_tool".to_string(),
        input: json!({}),
    });
    assert!(!controller.attach_current_local_turn(Some("turn_other")));
    assert!(!controller.can_share_approval_with_web());
    let private = [text_message("user", "private words")];
    controller.upload_snapshot("run_fixture", &private);
    controller
        .upload_snapshot_async("run_fixture", &private)
        .await;
    controller.upload_resync_snapshot("run_fixture", &private);
    let pending = controller.pending_envelopes_for_tests();
    assert_eq!(pending.len(), before);
    let pending = serde_json::to_string(&pending).unwrap();
    assert!(pending.contains("accepted words") && !pending.contains("private"));

    controller.settle_left_conversation(true).await;
    assert_eq!(controller.status(), Status::Connected);
    event_tx
        .send(RemoteEvent::RuntimeCursor {
            run_id: "run_fixture".to_string(),
            cursor: 99,
        })
        .unwrap();
    assert!(controller.try_next_event().is_some());
    controller.settle_left_conversation(true).await;
    assert_eq!(controller.status(), Status::Stopping);
    let mut stopped = false;
    while let Ok(command) = worker_rx.try_recv() {
        stopped |= matches!(command, WorkerCommand::Stop);
    }
    assert!(stopped);

    controller.follow_conversation(Some("accepted"));
    assert!(controller.has_left_conversation());
}

#[tokio::test]
async fn an_abandoned_turn_is_closed_without_words_from_the_next_conversation() {
    for next in [
        Some(started("turn_other")),
        Some(EngineEvent::Error {
            envelope: codewhale_error_taxonomy::ErrorEnvelope::fatal("private failure"),
            recoverable: false,
        }),
        None,
    ] {
        let (mut controller, _worker_rx, _event_tx, _root) = accepted_controller();
        controller.follow_conversation(Some("other"));
        let expected = if matches!(next, Some(EngineEvent::Error { .. })) {
            "failed"
        } else {
            "interrupted"
        };
        match next {
            Some(event) => controller.observe_engine_event(&event),
            None => controller.settle_left_conversation(false).await,
        }
        assert!(!controller.has_active_run());
        assert_eq!(terminal_statuses(&controller), [expected]);
        let pending = serde_json::to_string(&controller.pending_envelopes_for_tests()).unwrap();
        assert!(!pending.contains("private"), "{pending}");
    }
}
