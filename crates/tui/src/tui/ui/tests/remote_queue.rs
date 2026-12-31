use super::*;
use codewhale_app_server::remote_control::{RemoteEvent, projected_approval_id};
use codewhale_engine::core::events::TurnOutcomeStatus;

fn finish_first_turn(app: &mut App, root: &std::path::Path) {
    let relay = &mut app.remote_control;
    relay
        .prepare_remote_control_session_journal(root, "target_fixture", "session_fixture")
        .unwrap();
    relay
        .configure_runtime_chat(
            Config::default(),
            Arc::clone(&app.plugin_registry),
            root.join("runtime-chat"),
            "target_fixture".into(),
            "session_fixture".into(),
        )
        .unwrap();
    relay.force_mirror_connected_for_tests("run_fixture", "turn_first");
    relay.activate_prompt("run_fixture", "turn_first").unwrap();
    relay.observe_engine_event(&EngineEvent::TurnComplete {
        error_source: None,
        source_accounting: false,
        turn_id: Some("turn_first".into()),
        submission_id: None,
        compaction_id: None,
        usage: Default::default(),
        parent_route_usage: Default::default(),
        routed_usage_dropped_records: 0,
        status: TurnOutcomeStatus::Completed,
        error: None,
        tool_catalog: None,
        base_url: None,
    });
    assert!(!relay.has_active_run());
    assert!(relay.runtime_chat_blocks_local_dispatch());
}

async fn cursor(app: &mut App, handle: &codewhale_engine::core::engine::EngineHandle, value: u64) {
    app.remote_control
        .queue_remote_event_for_tests(RemoteEvent::RuntimeCursor {
            run_id: "run_fixture".into(),
            cursor: value,
        });
    drain_remote_control_events(app, &Config::default(), handle)
        .await
        .unwrap();
}

#[tokio::test]
async fn delayed_terminal_cursor_keeps_the_next_approval_on_both_surfaces() {
    let root = TempDir::new().unwrap();
    let mut app = ask_posture_app();
    let mut engine = mock_engine_handle();
    let config = Config::default();
    app.queue_message(QueuedMessage::new("next task".into(), None));
    finish_first_turn(&mut app, root.path());
    assert!(
        app.settle_queue_after_turn(TurnOutcomeStatus::Completed)
            .is_none()
    );

    cursor(&mut app, &engine.handle, 0).await;
    assert!(
        send_next_queued_message_now(&mut app, &config, &engine.handle)
            .await
            .unwrap()
    );
    assert!(
        send_queued_message_at_index_now(&mut app, &config, &engine.handle, 0)
            .await
            .unwrap()
    );
    assert!(take_relay_follow_up(&mut app).is_none());
    assert!(engine.rx_op.try_recv().is_err());
    assert_eq!(app.queued_message_count(), 1);

    cursor(&mut app, &engine.handle, 1).await;
    app.is_compacting = true;
    assert!(take_relay_follow_up(&mut app).is_none());
    app.is_compacting = false;
    let next = take_relay_follow_up(&mut app).expect("first terminal receipt");
    assert_eq!(next.display, "next task");
    dispatch_user_message_with_recovery(
        &mut app,
        &config,
        &engine.handle,
        next,
        DispatchRecovery::Queued {
            restore_index: None,
            was_held: false,
        },
    )
    .await
    .unwrap();
    assert!(matches!(engine.rx_op.try_recv(), Ok(Op::SendMessage(_))));
    cursor(&mut app, &engine.handle, 1).await;
    assert!(take_relay_follow_up(&mut app).is_none());
    assert!(engine.rx_op.try_recv().is_err());
    app.remote_control
        .observe_engine_event(&EngineEvent::TurnStarted {
            previous_source: None,
            turn_id: "turn_second".into(),
            created_at: chrono::Utc::now(),
            route: None,
            submission_id: None,
        });
    assert!(
        app.remote_control
            .active_turn_matches("run_fixture", "turn_second")
    );
    let id = "agent:agent_a:approval:boot:1";
    drain_approval_event(&mut app, &engine.handle, child_approval_event(id)).await;
    assert_eq!(app.view_stack.top_approval_id(), Some(id));
    let gate = projected_approval_id(id);
    assert_eq!(
        app.remote_control
            .pending_approval_tool_id(&gate)
            .as_deref(),
        Some(id)
    );
    assert!(app.remote_control.resolve_pending_approval(id, false));
    assert!(app.remote_control.take_pending_approval(&gate).is_none());
}

#[tokio::test]
async fn relay_receipt_does_not_send_edited_held_or_restored_messages() {
    let root = TempDir::new().unwrap();
    let mut app = create_test_app();
    let mock = mock_engine_handle();
    finish_first_turn(&mut app, root.path());
    submit_or_steer_message(
        &mut app,
        &Config::default(),
        &mock.handle,
        QueuedMessage::new("edit me".into(), None),
        DispatchRecovery::Immediate,
    )
    .await
    .unwrap();
    let saved = queued_ui_to_session(&app.queued_messages[0]).unwrap();
    let restored = queued_session_to_ui(saved);
    assert!(!restored.waiting_for_relay);
    assert!(app.pop_first_queued_into_draft());
    assert!(app.cancel_queued_draft_edit());
    app.queue_message(restored);
    cursor(&mut app, &mock.handle, 1).await;
    assert!(take_relay_follow_up(&mut app).is_none());
    assert_eq!(app.queued_message_count(), 2);

    app.queued_messages[0].waiting_for_relay = true;
    assert!(
        app.settle_queue_after_turn(TurnOutcomeStatus::Failed)
            .is_none()
    );
    assert!(take_relay_follow_up(&mut app).is_none());
    assert_eq!(app.held_restored_queue, 2);
}

#[tokio::test]
async fn blocked_worker_mention_stays_a_draft_instead_of_running_on_main() {
    let root = TempDir::new().unwrap();
    let mut app = ask_posture_app();
    let mut engine = mock_engine_handle();
    app.fleet_coordination_mode = true;
    finish_first_turn(&mut app, root.path());
    let prompt = "@worker check the test";
    dispatch_composer_message(
        &mut app,
        &Config::default(),
        &engine.handle,
        QueuedMessage::new(prompt.into(), None),
        DispatchRecovery::Immediate,
        ComposerSubmitAction::Submit(SubmitDisposition::Immediate),
    )
    .await
    .unwrap();
    cursor(&mut app, &engine.handle, 1).await;
    assert_eq!(app.input, prompt);
    assert!(!app.cancel_queued_draft_edit());
    assert!(
        app.settle_queue_after_turn(TurnOutcomeStatus::Completed)
            .is_none()
    );
    assert_eq!(app.input, prompt);
    assert!(app.queued_messages.is_empty());
    assert!(take_relay_follow_up(&mut app).is_none());
    assert!(engine.rx_op.try_recv().is_err());
}

#[tokio::test]
async fn failed_dispatch_releases_its_unstarted_lease_before_the_next_prompt() {
    let root = TempDir::new().unwrap();
    let mut app = ask_posture_app();
    let engine = mock_engine_handle();
    finish_first_turn(&mut app, root.path());
    cursor(&mut app, &engine.handle, 1).await;
    app.dispatch_in_flight = true;
    drain_remote_control_events(&mut app, &Config::default(), &engine.handle)
        .await
        .unwrap();
    assert!(app.remote_control.has_active_run());
    assert!(app.remote_control.runtime_chat_blocks_local_dispatch());
    app.dispatch_in_flight = false;
    drain_remote_control_events(&mut app, &Config::default(), &engine.handle)
        .await
        .unwrap();
    assert!(!app.remote_control.has_active_run());
    assert!(!app.remote_control.runtime_chat_blocks_local_dispatch());
    assert!(
        app.remote_control
            .attach_current_local_turn(Some("turn_next"))
    );
    assert!(
        app.remote_control
            .active_turn_matches("run_fixture", "turn_next")
    );
}
