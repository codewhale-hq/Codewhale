use super::*;
use crate::client::{CodewhaleClient, WireDialect};
use crate::llm_client::mock::{MockLlmClient, canned};
use codewhale_models::MessageRequest;
use codewhale_runtime::config::{ProviderConfig, ProvidersConfig};

const ROUTES: [(&str, &str, &str, WireDialect); 4] = [
    (
        "anthropic",
        "https://api.anthropic.com",
        "claude-sonnet-4-6",
        WireDialect::AnthropicMessages,
    ),
    (
        "responses-relay",
        "https://api.openai.com/v1",
        "gpt-5.5",
        WireDialect::OpenAiResponses,
    ),
    (
        "deepseek",
        "https://api.deepseek.com",
        "deepseek-v4-flash",
        WireDialect::OpenAiResponses,
    ),
    (
        "deepseek",
        "https://api.deepseek.com",
        "deepseek-v4-pro",
        WireDialect::ChatCompletions,
    ),
];

fn wire_body(
    (provider, base_url, model, dialect): (&str, &str, &str, WireDialect),
    request: &MessageRequest,
) -> Value {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let entry = ProviderConfig {
        api_key: Some("sk-test-turn-wire-shape".to_string()),
        base_url: Some(base_url.to_string()),
        model: Some(model.to_string()),
        ..ProviderConfig::default()
    };
    let mut providers = ProvidersConfig::default();
    match provider {
        "anthropic" => providers.anthropic = entry,
        "deepseek" => providers.deepseek = entry,
        custom => {
            providers.custom.insert(
                custom.to_string(),
                ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    wire: Some("responses".to_string()),
                    ..entry
                },
            );
        }
    }
    let mut config = Config::default();
    config.provider = Some(provider.to_string());
    config.providers = Some(providers);
    let prepared = CodewhaleClient::new(&config)
        .expect("route client")
        .prepare_outbound_request(
            MessageRequest {
                model: model.to_string(),
                max_tokens: 4096,
                ..request.clone()
            },
            true,
        )
        .expect("wire body");
    assert_eq!(prepared.dialect, dialect, "{provider}/{model}");
    prepared.body
}

fn history_blocks(body: &Value) -> Vec<(String, Value)> {
    let items = body
        .get("messages")
        .or_else(|| body.get("input"))
        .and_then(Value::as_array)
        .expect("wire history");
    items
        .iter()
        .flat_map(|item| {
            let role = item["role"].as_str().or(item["type"].as_str()).unwrap();
            match item["content"].as_array() {
                Some(blocks) if item.get("role").is_some() => blocks
                    .iter()
                    .map(|block| {
                        let mut block = block.clone();
                        block.as_object_mut().unwrap().remove("cache_control");
                        (role.to_string(), block)
                    })
                    .collect(),
                _ => vec![(role.to_string(), item.clone())],
            }
        })
        .collect()
}

fn is_tool_result((role, block): &(String, Value)) -> bool {
    role == "tool" || block["type"] == "tool_result" || block["type"] == "function_call_output"
}

async fn run_turn(handle: &EngineHandle, prompt: &str) {
    handle
        .send(external_user_message_op(
            prompt,
            AppMode::Agent,
            &Config::default(),
        ))
        .await
        .unwrap();
    let mut rx = handle.rx_event.write().await;
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let Event::TurnComplete { status, error, .. } = event {
            assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
            break;
        }
    }
}

async fn captured_tool_turns() -> (Vec<MessageRequest>, Vec<Message>) {
    let workspace = tempdir().unwrap();
    let read = |n: usize| {
        let path = format!("note-{n}.md");
        fs::write(workspace.path().join(&path), format!("note {n}")).unwrap();
        canned::tool_call_turn(
            &format!("read-{n}"),
            "read",
            &json!({"path": path}).to_string(),
        )
    };
    let mock = std::sync::Arc::new(MockLlmClient::new(vec![
        read(0),
        read(1),
        read(2),
        canned::simple_text_turn("First summary."),
        read(3),
        canned::simple_text_turn("Second summary."),
    ]));
    let (engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &Config::default(),
        mock.clone(),
    );
    let task = tokio::spawn(engine.run());
    run_turn(&handle, "Summarize the first three notes.").await;
    run_turn(&handle, "Now the last one.").await;
    let history = handle.get_session_snapshot().await.unwrap().messages;
    handle.send(Op::Shutdown).await.unwrap();
    task.await.unwrap();
    (mock.captured_requests(), history)
}

#[tokio::test]
async fn tool_steps_end_on_the_tool_result_and_extend_the_previous_request() {
    codewhale_runtime::retry_status::clear_rate_limit();
    let (requests, history) = captured_tool_turns().await;
    assert_eq!(requests.len(), 6);
    for (index, request) in requests.iter().enumerate() {
        assert_eq!(
            request.messages.as_slice(),
            &history[..request.messages.len()],
            "request {index} carries text the session log does not hold"
        );
    }
    for route in ROUTES {
        let bodies = requests
            .iter()
            .map(|request| wire_body(route, request))
            .collect::<Vec<_>>();
        for index in [1, 2, 3, 5] {
            let blocks = history_blocks(&bodies[index]);
            assert!(
                is_tool_result(blocks.last().unwrap()),
                "{route:?} request {index} ends on {:?}",
                blocks.last()
            );
        }
        for (index, pair) in bodies.windows(2).enumerate() {
            let (before, after) = (history_blocks(&pair[0]), history_blocks(&pair[1]));
            assert!(
                after.len() > before.len() && after.starts_with(&before),
                "{route:?} request {} does not extend request {index}",
                index + 1
            );
        }
    }
}
