use super::*;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn failed_turn(status: u16, message: &str) -> String {
    let workspace = tempdir().expect("workspace");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(status).set_body_json(json!({ "error": { "message": message } })),
        )
        .mount(&server)
        .await;
    let config =
        Config::default().with_legacy_root(Some("test-key".to_string()), Some(server.uri()));
    let (engine, handle) = Engine::new(
        EngineConfig {
            workspace: workspace.path().to_path_buf(),
            snapshots_enabled: false,
            subagents_enabled: false,
            locale_tag: "fr".to_string(),
            ..EngineConfig::default()
        },
        &config,
    );
    let task = tokio::spawn(engine.run());
    handle
        .send(external_user_message_op("hello", AppMode::Agent, &config))
        .await
        .expect("send turn");
    let mut shown = None;
    let failure = {
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .expect("timed out waiting for the turn")
                .expect("engine event stream closed");
            match event {
                Event::Error { envelope, .. } => shown = Some(envelope.message),
                Event::TurnComplete { status, error, .. } => {
                    assert_eq!(status, TurnOutcomeStatus::Failed);
                    break error.expect("failed turn reports why");
                }
                _ => {}
            }
        }
    };
    assert_eq!(shown.as_deref(), Some(failure.as_str()));
    handle.send(Op::Shutdown).await.expect("shutdown engine");
    task.await.expect("engine task");
    failure
}

#[tokio::test]
async fn a_turn_the_provider_refuses_for_tools_says_what_to_do_next() {
    let _lock = lock_test_env();
    let provider_text = "this model does not support tools";
    let shown = failed_turn(400, provider_text).await;
    let lead = codewhale_localization::tr(
        codewhale_localization::Locale::Fr,
        codewhale_localization::MessageId::ModelCannotUseTools,
    );
    let (before, after) = lead.split_once("{model}").expect("named model");
    let (first, detail) = shown.split_once('\n').expect("lead and detail");
    let model = first
        .strip_prefix(before)
        .and_then(|rest| rest.strip_suffix(after))
        .expect("localized lead");
    assert!(!model.is_empty() && !model.contains('{'), "{first}");
    assert!(detail.contains(provider_text), "{detail}");
}

#[tokio::test]
async fn a_turn_refused_for_another_reason_keeps_the_provider_text_alone() {
    let _lock = lock_test_env();
    let provider_text = "Invalid schema for function 'read_file': 'oneOf' is not permitted";
    let shown = failed_turn(400, provider_text).await;
    assert!(shown.contains(provider_text), "{shown}");
    assert!(!shown.contains("/model"), "{shown}");
}
