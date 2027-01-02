use super::*;
use codewhale_app_server::remote_control::{RemoteCommand, RemoteEvent, Status};

fn words(app: &App) -> String {
    serde_json::to_string(&app.remote_control.pending_envelopes_for_tests()).unwrap()
}

fn connect(app: &mut App, root: &std::path::Path) {
    app.set_current_session_id(Some("accepted".into()));
    let relay = &mut app.remote_control;
    relay
        .prepare_remote_control_session_journal(root, "target_fixture", "accepted")
        .unwrap();
    relay.accept_conversation_for_tests("accepted");
    relay.force_mirror_connected_for_tests("run_fixture", "turn_accepted");
    relay
        .activate_prompt("run_fixture", "turn_accepted")
        .unwrap();
    relay.observe_engine_event(&EngineEvent::MessageDelta {
        index: 0,
        content: "accepted words".into(),
    });
}

#[tokio::test]
async fn opening_another_conversation_turns_remote_control_off_and_says_so() {
    for path in ["clear", "new", "resume"] {
        let home = TempDir::new().unwrap();
        let _home = crate::test_support::SealedHome::at(home.path());
        let root = TempDir::new().unwrap();
        let mut app = ask_posture_app();
        let mut engine = mock_engine_handle();
        connect(&mut app, root.path());
        app.runtime_turn_status = None;
        match path {
            "clear" => {
                let result = crate::commands::execute("/clear", &mut app);
                assert!(!result.is_error, "{:?}", result.message);
            }
            "new" => {
                crate::tui::ui::session_state::begin_launch_session(&mut app, None);
            }
            _ => app.set_current_session_id(Some("resumed".into())),
        }
        assert_ne!(app.current_session_id.as_deref(), Some("accepted"));
        assert!(app.remote_control.has_left_conversation(), "{path}");

        app.remote_control
            .queue_remote_event_for_tests(RemoteEvent::Command {
                run_id: "run_fixture".into(),
                seq: 1,
                command: RemoteCommand::Prompt {
                    turn_id: "turn_remote".into(),
                    prompt: "from the other device".into(),
                },
            });
        app.runtime_turn_id = Some("turn_private".into());
        app.runtime_turn_status = Some("in_progress".into());
        app.remote_control
            .observe_engine_event(&EngineEvent::TurnStarted {
                previous_source: None,
                turn_id: "turn_private".into(),
                created_at: chrono::Utc::now(),
                route: None,
                submission_id: None,
            });
        app.remote_control
            .observe_engine_event(&EngineEvent::MessageDelta {
                index: 0,
                content: "private words".into(),
            });
        drain_remote_control_events(&mut app, &Config::default(), &engine.handle)
            .await
            .unwrap();
        drain_approval_event(&mut app, &engine.handle, child_approval_event("private-id")).await;
        assert!(!app.remote_control.has_active_run(), "{path}");
        assert!(
            !app.remote_control
                .active_turn_matches("run_fixture", "turn_private")
        );
        while let Ok(op) = engine.rx_op.try_recv() {
            assert!(!matches!(op, Op::SendMessage(_)), "{path}");
        }
        let sent = words(&app);
        assert!(
            sent.contains("accepted words") && sent.contains("interrupted"),
            "{sent}"
        );
        assert!(
            !sent.contains("private") && !sent.contains("exec_shell"),
            "{sent}"
        );
        let notice = app
            .tr(MessageId::RemoteControlLeftConversation)
            .replace("{command}", "/rc");
        assert_eq!(
            app.history
                .iter()
                .filter(
                    |cell| matches!(cell, HistoryCell::System { content } if *content == notice)
                )
                .count(),
            1,
            "{path}"
        );

        app.view_stack.pop();
        start_remote_control_session(&mut app, &Config::default()).await;
        assert!(app.view_stack.top_kind() != Some(ModalKind::LaunchResumeConfirm));

        app.remote_control
            .queue_remote_event_for_tests(RemoteEvent::RuntimeCursor {
                run_id: "run_fixture".into(),
                cursor: 99,
            });
        drain_remote_control_events(&mut app, &Config::default(), &engine.handle)
            .await
            .unwrap();
        assert_ne!(app.remote_control.status(), Status::Connected, "{path}");
    }
}

#[tokio::test]
async fn saving_the_accepted_conversation_keeps_remote_control_on() {
    let root = TempDir::new().unwrap();
    let mut app = ask_posture_app();
    let engine = mock_engine_handle();
    connect(&mut app, root.path());
    app.set_current_session_id(Some("accepted".into()));
    app.is_loading = true;
    drain_remote_control_events(&mut app, &Config::default(), &engine.handle)
        .await
        .unwrap();
    assert_eq!(app.remote_control.status(), Status::Connected);
    assert!(app.remote_control.has_active_run());
}
