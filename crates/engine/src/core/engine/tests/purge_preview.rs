use super::*;

use crate::llm_client::mock::MockLlmClient;
use crate::purge::{PREVIEW_APPLY_LABEL, PREVIEW_CANCEL_LABEL};
use crate::tools::user_input::{UserInputAnswer, UserInputAnswerKind, UserInputResponse};
use codewhale_models::{ContentBlock, MessageResponse, Usage};

fn purge_response(operations: serde_json::Value) -> MessageResponse {
    MessageResponse {
        tool_projection_warning: None,
        id: "resp_purge".to_string(),
        r#type: "message".to_string(),
        role: "assistant".to_string(),
        content: vec![ContentBlock::ToolUse {
            execution_id: None,
            id: "call_purge".to_string(),
            name: "purge_context".to_string(),
            input: json!({"operations": operations}),
            caller: None,
            thought_signature: None,
        }],
        model: "mock-model".to_string(),
        stop_reason: None,
        stop_sequence: None,
        container: None,
        usage: Usage::default(),
        title: None,
        stop_details: None,
        refusal: None,
    }
}

fn text_message(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    }
}

fn choice(label: &str) -> UserInputResponse {
    UserInputResponse {
        answers: vec![UserInputAnswer {
            kind: Some(UserInputAnswerKind::Choice),
            id: crate::purge::PREVIEW_QUESTION_ID.to_string(),
            label: label.to_string(),
            value: label.to_string(),
        }],
    }
}

struct StalledPlanner;

#[async_trait::async_trait]
impl crate::core::model_client::ModelClient for StalledPlanner {
    fn provider_name(&self) -> &str {
        "deepseek"
    }

    fn model(&self) -> &str {
        "mock-model"
    }

    async fn create_message(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<MessageResponse> {
        std::future::pending().await
    }

    async fn create_message_stream(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
        unreachable!()
    }

    async fn health_check(&self) -> anyhow::Result<bool> {
        Ok(true)
    }
}

fn purge_engine_config(workspace: &Path) -> EngineConfig {
    EngineConfig {
        workspace: workspace.to_path_buf(),
        snapshots_enabled: false,
        subagents_enabled: false,
        user_input_responder: true,
        ..EngineConfig::default()
    }
}

fn session_artifacts_dir(home: &Path, session_id: &str) -> PathBuf {
    home.join("sessions").join(session_id).join("artifacts")
}

async fn recv_until<F>(handle: &EngineHandle, mut predicate: F) -> (Vec<Event>, Event)
where
    F: FnMut(&Event) -> bool,
{
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for engine event");
        let event = tokio::time::timeout(remaining, async {
            handle.rx_event.write().await.recv().await
        })
        .await
        .expect("timed out waiting for engine event")
        .expect("engine event channel closed");
        if predicate(&event) {
            return (seen, event);
        }
        seen.push(event);
    }
}

#[tokio::test]
async fn purge_preview_then_confirm_applies_the_same_operations_once() {
    let _env = lock_test_env();
    let home = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _cost = crate::cost_status::test_scope();
    let workspace = tempdir().unwrap();
    let mock = Arc::new(MockLlmClient::new(Vec::new()));
    mock.push_message_response(purge_response(json!([
        {"op": "remove", "msg": 2}
    ])));
    let (mut engine, handle) = Engine::new_with_model_client(
        purge_engine_config(workspace.path()),
        &Config::default(),
        mock.clone(),
    );
    let before = vec![
        text_message(Role::User, "hello"),
        text_message(Role::Assistant, "remove me"),
        text_message(Role::User, "bye"),
    ];
    engine.session.messages = before.clone().into();
    let session_id = engine.session.id.clone();
    let artifacts = session_artifacts_dir(home.path(), &session_id);
    engine.cancel_token.cancel();
    *engine.cancel_reason.lock().unwrap() = Some(CancelReason::User);
    let task = tokio::spawn(async move {
        engine.handle_purge().await;
        engine
    });

    let (seen, preview) = recv_until(&handle, |event| {
        matches!(event, Event::UserInputRequired { .. })
    })
    .await;
    assert!(
        !seen.iter().any(|event| matches!(
            event,
            Event::SessionUpdated { .. } | Event::PurgeCompleted { .. }
        )),
        "preview must not mutate the conversation: {seen:?}"
    );
    let Event::UserInputRequired { id, request } = preview else {
        unreachable!("predicate selected UserInputRequired");
    };
    assert!(crate::purge::is_purge_preview_request_id(&id));
    let question = &request.questions[0];
    let detail = question.detail.as_deref().unwrap_or_default();
    assert!(detail.contains("- remove message 2"), "{detail}");
    assert_eq!(question.options[0].label, PREVIEW_APPLY_LABEL);
    assert_eq!(question.options[1].label, PREVIEW_CANCEL_LABEL);
    assert_eq!(mock.call_count(), 1);
    assert!(
        !artifacts.exists(),
        "preview must not publish an offload pointer"
    );

    handle
        .submit_user_input(id, choice(PREVIEW_APPLY_LABEL))
        .await
        .unwrap();
    let engine = task.await.unwrap();

    assert_eq!(mock.call_count(), 1);
    assert_eq!(engine.session.messages.len(), 2);
    assert_eq!(*engine.session.messages[0], before[0]);
    assert_eq!(*engine.session.messages[1], before[2]);
    assert!(!engine.cancel_token.is_cancelled());
    assert!(!handle.is_cancelled());
    assert!(
        engine
            .turn_controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
            .is_none()
    );
}

#[tokio::test]
async fn purge_cancel_leaves_history_offload_storage_and_prefix_state_untouched() {
    for via_choice in [false, true] {
        let _env = lock_test_env();
        let home = tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _cost = crate::cost_status::test_scope();
        let workspace = tempdir().unwrap();
        let mock = Arc::new(MockLlmClient::new(Vec::new()));
        mock.push_message_response(purge_response(json!([
            {"op": "offload", "msg": 2}
        ])));
        let (mut engine, handle) = Engine::new_with_model_client(
            purge_engine_config(workspace.path()),
            &Config::default(),
            mock.clone(),
        );
        let before = vec![
            text_message(Role::User, "keep this"),
            text_message(Role::Assistant, "archive this later"),
        ];
        engine.session.messages = before.clone().into();
        let session_id = engine.session.id.clone();
        let artifacts = session_artifacts_dir(home.path(), &session_id);
        engine.session.prefix_stability =
            Some(codewhale_core::prefix_cache::PrefixStabilityManager::new_unpinned());
        let history_before = engine
            .session
            .prefix_stability
            .as_ref()
            .unwrap()
            .history()
            .count();
        let task = tokio::spawn(async move {
            engine.handle_purge().await;
            engine
        });

        let (_, preview) = recv_until(&handle, |event| {
            matches!(event, Event::UserInputRequired { .. })
        })
        .await;
        let Event::UserInputRequired { id, request } = preview else {
            unreachable!("predicate selected UserInputRequired");
        };
        let detail = request.questions[0].detail.as_deref().unwrap_or_default();
        assert!(detail.contains("- offload message 2"), "{detail}");
        assert_eq!(mock.call_count(), 1);
        assert!(
            !artifacts.exists(),
            "preview must not publish an offload pointer"
        );

        if via_choice {
            handle
                .submit_user_input(id, choice(PREVIEW_CANCEL_LABEL))
                .await
                .unwrap();
        } else {
            handle.cancel_user_input(id).await.unwrap();
        }
        let engine = task.await.unwrap();

        let (seen, terminal) =
            recv_until(&handle, |event| matches!(event, Event::TurnComplete { .. })).await;
        assert!(
            seen.iter().any(|event| matches!(
                event,
                Event::PurgeCancelled { message } if message == "Purge cancelled; conversation unchanged."
            )),
            "cancel must keep its purge receipt: {seen:?}"
        );
        assert!(matches!(
            terminal,
            Event::TurnComplete {
                status: TurnOutcomeStatus::Completed,
                error: None,
                ..
            }
        ));
        assert_eq!(
            serde_json::to_vec(&engine.session.messages.to_messages()).unwrap(),
            serde_json::to_vec(&before).unwrap()
        );
        assert_eq!(
            engine
                .session
                .prefix_stability
                .as_ref()
                .unwrap()
                .history()
                .count(),
            history_before
        );
        assert!(
            !artifacts.exists(),
            "cancel must not publish an offload pointer"
        );
        assert_eq!(mock.call_count(), 1);
        assert!(
            engine
                .turn_controls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .active
                .is_none()
        );
    }
}

#[tokio::test]
async fn purge_preview_wait_remains_cancellable_by_engine_handle() {
    let _env = lock_test_env();
    let home = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _cost = crate::cost_status::test_scope();
    let workspace = tempdir().unwrap();
    let mock = Arc::new(MockLlmClient::new(Vec::new()));
    mock.push_message_response(purge_response(json!([
        {"op": "offload", "msg": 2}
    ])));
    let (mut engine, handle) = Engine::new_with_model_client(
        purge_engine_config(workspace.path()),
        &Config::default(),
        mock.clone(),
    );
    let before = vec![
        text_message(Role::User, "keep this"),
        text_message(Role::Assistant, "archive this later"),
    ];
    engine.session.messages = before.clone().into();
    let session_id = engine.session.id.clone();
    let artifacts = session_artifacts_dir(home.path(), &session_id);
    let task = tokio::spawn(async move {
        engine.handle_purge().await;
        engine
    });

    recv_until(&handle, |event| {
        matches!(event, Event::UserInputRequired { .. })
    })
    .await;
    handle.cancel_with_reason(CancelReason::User);
    let engine = task.await.unwrap();

    let (seen, terminal) =
        recv_until(&handle, |event| matches!(event, Event::TurnComplete { .. })).await;
    assert!(
        seen.iter().any(|event| matches!(
            event,
            Event::PurgeCancelled { message } if message == "Purge cancelled; conversation unchanged."
        )),
        "engine cancel during preview must keep its purge receipt: {seen:?}"
    );
    assert!(matches!(
        terminal,
        Event::TurnComplete {
            status: TurnOutcomeStatus::Interrupted,
            error: None,
            ..
        }
    ));
    assert_eq!(engine.session.messages.to_messages(), before);
    assert!(!artifacts.exists());
    assert_eq!(mock.call_count(), 1);
    assert!(
        engine
            .turn_controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
            .is_none()
    );
}

#[tokio::test]
async fn cancelling_while_the_model_plans_ends_the_purge() {
    let _env = lock_test_env();
    let home = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _cost = crate::cost_status::test_scope();
    let workspace = tempdir().unwrap();
    let (mut engine, handle) = Engine::new_with_model_client(
        purge_engine_config(workspace.path()),
        &Config::default(),
        Arc::new(StalledPlanner),
    );
    let before = vec![text_message(Role::User, "keep this")];
    engine.session.messages = before.clone().into();
    let task = tokio::spawn(async move {
        engine.handle_purge().await;
        engine
    });

    recv_until(&handle, |event| matches!(event, Event::PurgeStarted { .. })).await;
    handle.cancel_with_reason(CancelReason::User);
    let engine = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("cancel must interrupt planning")
        .unwrap();

    let (seen, terminal) =
        recv_until(&handle, |event| matches!(event, Event::TurnComplete { .. })).await;
    assert!(
        matches!(seen.as_slice(), [Event::PurgeCancelled { .. }]),
        "{seen:?}"
    );
    assert!(matches!(
        terminal,
        Event::TurnComplete {
            status: TurnOutcomeStatus::Interrupted,
            error: None,
            ..
        }
    ));
    assert_eq!(engine.session.messages.to_messages(), before);
}

#[tokio::test]
async fn an_unanswered_purge_preview_expires_without_changing_anything() {
    let _env = lock_test_env();
    let home = tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _cost = crate::cost_status::test_scope();
    let workspace = tempdir().unwrap();
    let mock = Arc::new(MockLlmClient::new(Vec::new()));
    mock.push_message_response(purge_response(json!([{"op": "remove", "msg": 1}])));
    let (mut engine, handle) = Engine::new_with_model_client(
        EngineConfig {
            user_input_timeout: Some(Duration::from_secs(1)),
            ..purge_engine_config(workspace.path())
        },
        &Config::default(),
        mock,
    );
    let before = vec![text_message(Role::User, "keep this")];
    engine.session.messages = before.clone().into();
    engine.handle_purge().await;

    let (seen, terminal) =
        recv_until(&handle, |event| matches!(event, Event::TurnComplete { .. })).await;
    assert!(
        seen.iter().any(|event| matches!(
            event,
            Event::PurgeCancelled { message } if message.contains("expired after 1s")
        )),
        "{seen:?}"
    );
    assert!(matches!(
        terminal,
        Event::TurnComplete {
            status: TurnOutcomeStatus::Completed,
            error: None,
            ..
        }
    ));
    assert_eq!(engine.session.messages.to_messages(), before);
}

#[tokio::test]
async fn a_purge_plan_for_an_older_conversation_is_not_applied() {
    let workspace = tempdir().unwrap();
    let (mut engine, handle) = Engine::new_with_model_client(
        purge_engine_config(workspace.path()),
        &Config::default(),
        Arc::new(MockLlmClient::new(Vec::new())),
    );
    let previewed = vec![text_message(Role::User, "old")];
    let ops = vec![crate::purge::PurgeOp::Remove { msg_id: 1 }];
    let plan = crate::purge::PurgePlan {
        preview: crate::purge::PurgePreview::new(&previewed, &ops),
        ops,
    };
    let current = vec![text_message(Role::User, "new")];
    engine.session.messages = current.clone().into();
    engine.apply_purge_plan(&previewed, &plan).await;

    let (seen, _) = recv_until(&handle, |event| matches!(event, Event::TurnComplete { .. })).await;
    assert!(
        matches!(seen.as_slice(), [Event::PurgeFailed { message }] if message.contains("expired")),
        "{seen:?}"
    );
    assert_eq!(engine.session.messages.to_messages(), current);
}

#[tokio::test]
async fn a_host_that_cannot_ask_purges_only_with_full_access() {
    for (responder, profile, approval, applied) in [
        (
            false,
            EngineHostProfile::Normal,
            ApprovalMode::Suggest,
            false,
        ),
        (false, EngineHostProfile::Normal, ApprovalMode::Auto, false),
        (
            true,
            EngineHostProfile::Headless,
            ApprovalMode::Suggest,
            false,
        ),
        (true, EngineHostProfile::Acp, ApprovalMode::Suggest, false),
        (false, EngineHostProfile::Normal, ApprovalMode::Bypass, true),
    ] {
        let _env = lock_test_env();
        let home = tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _cost = crate::cost_status::test_scope();
        let workspace = tempdir().unwrap();
        let mock = Arc::new(MockLlmClient::new(Vec::new()));
        mock.push_message_response(purge_response(json!([{"op": "remove", "msg": 2}])));
        let (mut engine, handle) = Engine::new_with_model_client(
            EngineConfig {
                user_input_responder: responder,
                ..purge_engine_config(workspace.path())
            },
            &Config::default(),
            mock.clone(),
        );
        engine.host_profile = profile;
        engine.session.approval_mode = approval;
        engine.session.messages = vec![
            text_message(Role::User, "keep this"),
            text_message(Role::Assistant, "remove me"),
        ]
        .into();
        engine.handle_purge().await;

        let (seen, _) =
            recv_until(&handle, |event| matches!(event, Event::TurnComplete { .. })).await;
        assert!(
            !seen
                .iter()
                .any(|event| matches!(event, Event::UserInputRequired { .. })),
            "{seen:?}"
        );
        assert_eq!(mock.call_count(), usize::from(applied));
        assert_eq!(engine.session.messages.len(), if applied { 1 } else { 2 });
        assert_eq!(
            seen.iter().any(|event| matches!(
                event,
                Event::PurgeFailed { message }
                    if message.contains("cannot show the preview") && message.contains("Full Access")
            )),
            !applied,
            "{seen:?}"
        );
    }
}
