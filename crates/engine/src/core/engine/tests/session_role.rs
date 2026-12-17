use super::*;
use crate::llm_client::mock::{MockLlmClient, canned};
use crate::runtime_handoff::session_role_display;
use crate::session_roles::{SessionRole, from_inline};

fn role(id: &str, text: &str) -> SessionRole {
    from_inline(id, text).expect("role")
}

fn recorded(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter_map(session_role_display)
        .map(str::to_owned)
        .collect()
}

async fn wait_for_completed_turn(handle: &EngineHandle) {
    let mut rx = handle.rx_event.write().await;
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
            .await
            .expect("timed out waiting for the turn")
            .expect("engine event stream closed");
        if let Event::TurnComplete { status, error, .. } = event {
            assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
            return;
        }
    }
}

#[tokio::test]
async fn a_role_is_recorded_once_and_leaves_the_system_prompt_alone() {
    let _lock = lock_test_env();
    let tmp = tempdir().expect("tempdir");
    let engine = |session_role| {
        let config = EngineConfig {
            workspace: tmp.path().to_path_buf(),
            session_id: Some("session-role".to_string()),
            session_role,
            ..Default::default()
        };
        Engine::new(config, &Config::default()).0
    };
    let plain = engine(None);
    let mut engine = engine(Some(role("reviewer", "Read diffs only.")));
    assert_eq!(engine.session.system_prompt, plain.session.system_prompt);

    engine.record_current_project_instructions().await;
    engine.record_current_project_instructions().await;
    let first = recorded(&engine.session.messages);
    assert_eq!(first.len(), 1);
    assert!(first[0].contains("Read diffs only."), "{}", first[0]);
    assert_eq!(engine.session.system_prompt, plain.session.system_prompt);

    engine.session.messages = Vec::new().into();
    engine.record_current_project_instructions().await;
    assert_eq!(
        recorded(&engine.session.messages),
        first,
        "a role dropped by compaction is recorded again"
    );
}

#[tokio::test]
async fn each_conversation_sends_only_its_own_role() {
    let _lock = lock_test_env();
    let tmp = tempdir().expect("tempdir");
    let config = Config::default();
    let turns = (0..4).map(|_| canned::simple_text_turn("done")).collect();
    let mock = Arc::new(MockLlmClient::new(turns));
    let (engine, handle) = Engine::new_with_model_client(
        EngineConfig {
            workspace: tmp.path().to_path_buf(),
            snapshots_enabled: false,
            subagents_enabled: false,
            session_role: Some(role("reviewer", "FIRST_ROLE")),
            ..Default::default()
        },
        &config,
        mock.clone(),
    );
    let model = engine.session.model.clone();
    let task = tokio::spawn(engine.run());
    let sync = |id: &str, session_role| Op::SyncSession {
        expected: None,
        control: crate::core::ops::SessionControlId::new(),
        session_id: Some(id.to_string()),
        messages: vec![Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "older".to_string(),
                cache_control: None,
            }],
        }],
        system_prompt: None,
        system_prompt_override: false,
        model: model.clone(),
        workspace: tmp.path().to_path_buf(),
        mode: AppMode::Agent,
        agent_preset: None,
        session_role,
    };
    let turn = || external_user_message_op("Continue.", AppMode::Agent, &config);

    handle.send(turn()).await.expect("first turn");
    wait_for_completed_turn(&handle).await;
    handle
        .send(Op::SetSessionRole {
            role: Some(role("builder", "LATE_ROLE")),
        })
        .await
        .expect("late change");
    handle.send(turn()).await.expect("second turn");
    wait_for_completed_turn(&handle).await;
    handle
        .send(sync("second", Some(role("planner", "SECOND_ROLE"))))
        .await
        .expect("second conversation");
    handle.send(turn()).await.expect("third turn");
    wait_for_completed_turn(&handle).await;
    handle
        .send(sync("third", None))
        .await
        .expect("third conversation");
    handle.send(turn()).await.expect("fourth turn");
    wait_for_completed_turn(&handle).await;

    let requests = mock.captured_requests();
    assert_eq!(requests.len(), 4);
    for (request, expected) in requests.iter().zip([
        Some("FIRST_ROLE"),
        Some("FIRST_ROLE"),
        Some("SECOND_ROLE"),
        None,
    ]) {
        let roles = recorded(&request.messages);
        assert_eq!(roles.len(), usize::from(expected.is_some()), "{roles:?}");
        if let Some(expected) = expected {
            assert!(roles[0].contains(expected), "{}", roles[0]);
        }
        let system = request.system.clone().map(system_prompt_text);
        assert!(!system.unwrap_or_default().contains("_ROLE"));
    }
    handle.send(Op::Shutdown).await.expect("shutdown");
    task.await.expect("engine task");
}
