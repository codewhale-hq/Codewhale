use super::*;

#[tokio::test]
async fn quiet_hours_keep_the_approval_card_and_waiting_notice() {
    let _guard = crate::test_support::lock_test_env();
    let mut app = ask_posture_app();
    app.is_loading = true;
    let mut config: Config = Config::default();
    config.notifications = Some(codewhale_config::notifications::NotificationsConfig {
        quiet_hours: codewhale_config::notifications::QuietHours::parse("00:00-23:59").unwrap(),
        ..Default::default()
    });
    let mut mock = mock_engine_handle();
    handle_approval_required_event(
        &mut app,
        &mock.handle,
        &config,
        ApprovalRequiredEvent {
            id: "quiet-approval".into(),
            tool_name: "exec_shell".into(),
            description: "run the tests".into(),
            input: serde_json::json!({"command": "cargo test"}),
            approval_key: "key-quiet".into(),
            approval_grouping_key: "shell:exec_shell:cargo test".into(),
            intent_summary: None,
            approval_force_prompt: false,
        },
    )
    .await;
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::Approval));
    let headline = notifications::approval_needed_payload(app.ui_locale, "exec_shell")
        .headline()
        .to_string();
    assert!(app.status_toasts.iter().any(|toast| toast.text == headline));
    assert!(
        tokio::time::timeout(Duration::from_millis(20), mock.recv_approval_event())
            .await
            .is_err(),
        "quiet hours must not answer the approval"
    );
    app.refresh_notification_settings(&Config::default());
}

#[tokio::test]
async fn idle_parent_receives_child_approval_card() {
    let mut app = ask_posture_app();
    app.is_loading = false;
    let mock = mock_engine_handle();
    drain_approval_event(
        &mut app,
        &mock.handle,
        child_approval_event("agent:agent_a:approval:boot:1"),
    )
    .await;
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::Approval));
    assert_eq!(top_child_owner(&mut app).as_deref(), Some("agent_a"));
    assert_eq!(app.pending_child_requests.len(), 1);
}

#[tokio::test]
async fn child_approval_survives_local_cancel_suppression() {
    let mut app = ask_posture_app();
    app.is_loading = false;
    app.suppress_stream_events_until_turn_complete = true;
    let mock = mock_engine_handle();
    drain_approval_event(
        &mut app,
        &mock.handle,
        child_approval_event("agent:agent_a:approval:boot:2"),
    )
    .await;
    assert_eq!(top_child_owner(&mut app).as_deref(), Some("agent_a"));
    assert_eq!(app.pending_child_requests.len(), 1);
}

#[tokio::test]
async fn stale_parent_approval_is_resolved_unavailable_not_dropped() {
    let mut app = ask_posture_app();
    app.is_loading = false;
    let before = (app.history.len(), app.status_toasts.len());
    let mut mock = mock_engine_handle();
    drain_approval_event(&mut app, &mock.handle, stream_drop_approval_event()).await;
    // Answered explicitly, and never recorded as the person's denial.
    assert_eq!(
        mock.recv_approval_event().await,
        Some(
            codewhale_engine::core::engine::MockApprovalEvent::Unavailable {
                id: "stream-drop-tool".to_string()
            }
        )
    );
    assert!(
        app.view_stack.is_empty(),
        "no card for a stale parent request"
    );
    assert!(app.pending_child_requests.is_empty());

    // A stale parent question is cancelled the same way.
    let question = EngineEvent::UserInputRequired {
        id: "stale-question".to_string(),
        request: codewhale_engine::tools::user_input::UserInputRequest {
            require_typed_answers: false,
            questions: Vec::new(),
        },
    };
    let handle = mock.handle.clone();
    let (resolved, canceled) = tokio::join!(
        resolve_stale_parent_request(&mut app, &handle, &question),
        mock.recv_user_input_cancellation(),
    );
    assert!(resolved);
    assert_eq!((app.history.len(), app.status_toasts.len()), before);
    assert_eq!(canceled.as_deref(), Some("stale-question"));
}

#[tokio::test]
async fn esc_on_child_card_keeps_badge_and_does_not_cancel_turn() {
    let mut app = ask_posture_app();
    app.is_loading = true;
    let mock = mock_engine_handle();
    drain_approval_event(
        &mut app,
        &mock.handle,
        child_approval_event("agent:agent_a:approval:boot:3"),
    )
    .await;
    assert!(
        build_pending_input_preview(&app)
            .pending_approvals
            .is_empty(),
        "no footer row while the card itself is on top"
    );
    let events = app
        .view_stack
        .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(events.is_empty(), "Esc on a child card emits no decision");
    assert!(app.view_stack.is_empty(), "Esc hides the card");
    assert!(!mock.cancel_token.is_cancelled());
    assert!(app.is_loading, "the parent turn keeps running");
    assert_eq!(app.pending_child_requests.len(), 1);
    let rows = build_pending_input_preview(&app).pending_approvals;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].contains("Approval needed in"), "{rows:?}");
    assert!(rows[0].contains("/subagents"), "{rows:?}");

    open_agent_transcript(&mut app, &Config::default(), "agent_a");
    assert_eq!(top_child_owner(&mut app).as_deref(), Some("agent_a"));
    assert!(
        build_pending_input_preview(&app)
            .pending_approvals
            .is_empty(),
        "the footer row goes away once the card is back on top"
    );
    assert!(
        !crate::tui::pending_requests::repush_for_agent(
            &mut app,
            "agent_a",
            codewhale_runtime::config::ApprovalDefaultSelection::Deny,
            None,
        ),
        "a card already in the stack is not duplicated"
    );
}

#[tokio::test]
async fn child_card_abort_decision_never_cancels_parent_turn() {
    let mut app = ask_posture_app();
    app.is_loading = true;
    let mut mock = mock_engine_handle();
    let mut config = Config::default();
    apply_approval_decision(
        &mut app,
        &mut mock.handle,
        &mut config,
        ApprovalDecisionEvent {
            tool_id: "agent:agent_a:approval:boot:9".to_string(),
            tool_name: "exec_shell".to_string(),
            decision: crate::tui::approval::ReviewDecision::Abort,
            timed_out: false,
            approval_key: "k".to_string(),
            approval_grouping_key: "g".to_string(),
            persistent_rules: Vec::new(),
            subject: None,
        },
    )
    .await;
    assert!(!mock.cancel_token.is_cancelled());
    assert!(app.is_loading);
}

#[tokio::test]
async fn child_card_offers_go_to_agent_and_no_stop_turn() {
    let mut app = ask_posture_app();
    let mock = mock_engine_handle();
    drain_approval_event(
        &mut app,
        &mock.handle,
        child_approval_event("agent:agent_a:approval:boot:4"),
    )
    .await;
    let events = app
        .view_stack
        .handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    assert!(matches!(
        events.as_slice(),
        [ViewEvent::OpenAgentTranscript { agent_id }] if agent_id == "agent_a"
    ));
    assert_eq!(
        app.view_stack.top_kind(),
        Some(ModalKind::Approval),
        "Go to agent keeps the card open"
    );
    let mut view = app.view_stack.pop().expect("child card");
    let card = view
        .as_any_mut()
        .downcast_mut::<ApprovalView>()
        .expect("approval view");
    // Walk every option: none of them is "Stop this turn".
    for steps in 0..4 {
        let mut probe = card.clone();
        for _ in 0..steps {
            probe.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        let ViewAction::EmitAndClose(ViewEvent::ApprovalDecision { decision, .. }) =
            probe.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        else {
            panic!("Enter commits the selected option");
        };
        assert_ne!(decision, crate::tui::approval::ReviewDecision::Abort);
    }
}
