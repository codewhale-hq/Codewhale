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

fn serialized(blocks: &[(String, Value)]) -> Vec<String> {
    blocks
        .iter()
        .map(|(role, block)| format!("{role} {block}"))
        .collect()
}

fn history_cache_breakpoint(body: &Value) -> Option<(usize, String)> {
    let mut index = 0;
    let mut found = None;
    for message in body["messages"].as_array()? {
        for block in message["content"].as_array()? {
            if block.get("cache_control").is_some() {
                let mut block = block.clone();
                block.as_object_mut()?.remove("cache_control");
                found = Some((index, block.to_string()));
            }
            index += 1;
        }
    }
    found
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
            let before = serialized(&history_blocks(&pair[0]));
            let after = serialized(&history_blocks(&pair[1]));
            assert!(
                after.len() > before.len() && after.starts_with(&before),
                "{route:?} request {} does not extend request {index} byte for byte",
                index + 1
            );
            for header in ["system", "instructions", "tools"] {
                assert_eq!(
                    pair[0].get(header).map(Value::to_string),
                    pair[1].get(header).map(Value::to_string),
                    "{route:?} request {} moved {header}",
                    index + 1
                );
            }
            if route.3 == WireDialect::AnthropicMessages {
                let (position, block) = history_cache_breakpoint(&pair[0])
                    .expect("the history breakpoint sits on a message block");
                assert_eq!(
                    history_blocks(&pair[1])[position].1.to_string(),
                    block,
                    "request {} dropped the block request {index} cached up to",
                    index + 1
                );
            }
        }
    }
}

struct NoticeTurns {
    mode: AppMode,
    half_full: bool,
    early_trigger: bool,
    disable_prune: bool,
    isolated: bool,
    toolless: bool,
    first_call: &'static str,
    fork_after_first_turn: bool,
    prompts: &'static [&'static str],
    history: Vec<Message>,
}

impl Default for NoticeTurns {
    fn default() -> Self {
        Self {
            mode: AppMode::Agent,
            half_full: false,
            early_trigger: false,
            disable_prune: false,
            isolated: false,
            toolless: false,
            first_call: "read",
            fork_after_first_turn: false,
            prompts: &["Read both notes."],
            history: Vec::new(),
        }
    }
}

struct NoticeRun {
    requests: Vec<MessageRequest>,
    history: Vec<Message>,
    catalog: Vec<String>,
    session_id: String,
}

fn notice_config(options: &NoticeTurns) -> Config {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut config = Config::default();
    config.provider = Some("deepseek".to_string());
    let mut providers = ProvidersConfig::default();
    providers.deepseek.api_key = Some("sk-test-harness-notices".to_string());
    providers.deepseek.context_window = Some(128_000);
    config.providers = Some(providers);
    config.runtime_chat_isolated = options.isolated;
    if options.disable_prune {
        config.tools = Some(
            serde_json::from_value(json!({"overrides": {"prune_context": {"type": "disabled"}}}))
                .unwrap(),
        );
    }
    config
}

fn active_scope() -> String {
    CodewhaleClient::new(&notice_config(&NoticeTurns::default()))
        .expect("route client")
        .rate_limit_scope()
}

async fn notice_turns(options: NoticeTurns) -> NoticeRun {
    let workspace = tempdir().unwrap();
    fs::write(workspace.path().join("note.md"), "note").unwrap();
    let config = notice_config(&options);
    let mock = std::sync::Arc::new(MockLlmClient::new(Vec::new()));
    for (n, _) in options.prompts.iter().enumerate() {
        if !options.isolated && !options.toolless {
            let input = match options.first_call {
                "prune_context" => json!({"action": "inspect"}),
                _ => json!({"path": "note.md"}),
            };
            mock.push_turn(canned::tool_call_turn(
                &format!("first-{n}"),
                options.first_call,
                &input.to_string(),
            ));
            mock.push_turn(canned::tool_call_turn(
                &format!("second-{n}"),
                "read",
                r#"{"path":"note.md"}"#,
            ));
        }
        mock.push_turn(canned::simple_text_turn("Done."));
    }
    let (mut engine, handle) = Engine::new_with_model_client(
        deterministic_engine_config(workspace.path()),
        &config,
        mock.clone(),
    );
    let mut history = options.history;
    if options.half_full {
        let text = |role, text: String| Message {
            role,
            content: vec![ContentBlock::Text {
                text,
                cache_control: None,
            }],
        };
        history.push(text(Role::User, "stale tool output line\n".repeat(12_500)));
        history.push(text(Role::Assistant, "Noted.".to_string()));
        let estimate = crate::compaction::estimate_input_tokens_for_pressure(&history, None);
        assert!(
            (64_000..102_000).contains(&estimate),
            "seeded history must sit between half the window and compaction: {estimate}"
        );
    }
    engine.session.replace_messages(history);
    let task = tokio::spawn(engine.run());
    let mut catalog = Vec::new();
    for (turn, prompt) in options.prompts.iter().enumerate() {
        if options.fork_after_first_turn && turn == 1 {
            let parent = handle.get_session_snapshot().await.unwrap();
            assert_ne!(parent.session_id, "forked-session");
            handle
                .send(Op::SyncSession {
                    fresh_route: None,
                    expected: None,
                    control: crate::core::ops::SessionControlId::new(),
                    session_id: Some("forked-session".to_string()),
                    messages: parent.messages,
                    system_prompt: None,
                    system_prompt_override: false,
                    model: codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL.to_string(),
                    workspace: workspace.path().to_path_buf(),
                    mode: options.mode,
                    agent_preset: None,
                    session_role: None,
                })
                .await
                .unwrap();
        }
        let mut op = external_user_message_op(prompt, options.mode, &config);
        if options.early_trigger
            && let Op::SendMessage(spec) = &mut op
        {
            spec.compaction.token_threshold = 84_000;
        }
        if options.toolless
            && let Op::SendMessage(TurnSpec { allowed_tools, .. }) = &mut op
        {
            *allowed_tools = Some(Vec::new());
        }
        handle.send(op).await.unwrap();
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .unwrap()
                .unwrap();
            if let Event::TurnComplete {
                status,
                error,
                tool_catalog,
                ..
            } = event
            {
                assert_eq!(status, TurnOutcomeStatus::Completed, "{error:?}");
                catalog.extend(tool_catalog.into_iter().flatten().map(|tool| tool.name));
                break;
            }
        }
    }
    let snapshot = handle.get_session_snapshot().await.unwrap();
    handle.send(Op::Shutdown).await.unwrap();
    task.await.unwrap();
    NoticeRun {
        requests: mock.captured_requests(),
        history: snapshot.messages,
        catalog,
        session_id: snapshot.session_id,
    }
}

fn rate_limit_notices(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|message| {
            crate::runtime_handoff::rate_limit_notice_expiry(message, "deepseek").is_some()
        })
        .map(message_text_of)
        .collect()
}

fn after_rate_limit_notices_expire(mut history: Vec<Message>) -> Vec<Message> {
    for message in &mut history {
        if crate::runtime_handoff::rate_limit_notice_expiry(message, "deepseek").is_some() {
            *message = crate::runtime_handoff::harness_notice_runtime_message(
                &crate::runtime_handoff::rate_limit_notice(
                    "deepseek",
                    1,
                    Duration::from_secs(60),
                    chrono::Utc::now() - Duration::from_secs(120),
                ),
            );
        }
    }
    history
}

fn harness_notices(messages: &[Message]) -> usize {
    messages
        .iter()
        .filter(|message| crate::runtime_handoff::harness_notice_text(message).is_some())
        .count()
}

fn context_notices(messages: &[Message]) -> usize {
    messages
        .iter()
        .filter(|message| crate::runtime_handoff::is_high_context_notice(message))
        .count()
}

#[tokio::test]
async fn passing_half_the_window_keeps_the_pinned_tools_without_pressure() {
    codewhale_runtime::retry_status::clear_rate_limit();
    let run = notice_turns(NoticeTurns {
        half_full: true,
        prompts: &["Read both notes.", "Read them again."],
        ..Default::default()
    })
    .await;
    assert_eq!(run.requests.len(), 6);
    assert!(run.catalog.iter().any(|name| name == "prune_context"));
    assert_eq!(context_notices(&run.history), 0);
    for request in &run.requests {
        assert_eq!(
            serde_json::to_string(&request.tools).unwrap(),
            serde_json::to_string(&run.requests[0].tools).unwrap(),
            "crossing half the window must not move the pinned tool list"
        );
        assert!(
            request
                .tools
                .iter()
                .flatten()
                .all(|tool| tool.name != "prune_context")
        );
        assert_eq!(context_notices(&request.messages), 0);
        let wire = serde_json::to_string(&request.messages).unwrap();
        assert!(!wire.contains("Estimated conversation input:"));
        assert!(!wire.contains("finish the current task"));
    }
}

#[tokio::test]
async fn plan_mode_gets_no_notice_for_a_prune_it_cannot_apply() {
    codewhale_runtime::retry_status::clear_rate_limit();
    let run = notice_turns(NoticeTurns {
        half_full: true,
        mode: AppMode::Plan,
        ..Default::default()
    })
    .await;
    assert_eq!(context_notices(&run.history), 0);
}

#[tokio::test]
async fn disabling_prune_context_removes_the_tool_and_every_mention_of_it() {
    codewhale_runtime::retry_status::clear_rate_limit();
    let run = notice_turns(NoticeTurns {
        half_full: true,
        disable_prune: true,
        ..Default::default()
    })
    .await;
    assert_eq!(run.requests.len(), 3);
    assert!(run.catalog.iter().all(|name| name != "prune_context"));
    assert_eq!(context_notices(&run.history), 0);
    for request in &run.requests {
        let system = serde_json::to_string(&request.system).unwrap();
        assert!(!system.contains("prune_context"), "{system}");
        assert!(
            !serde_json::to_string(&request.messages)
                .unwrap()
                .contains("prune_context")
        );
    }

    let called = notice_turns(NoticeTurns {
        disable_prune: true,
        first_call: "prune_context",
        ..Default::default()
    })
    .await;
    let refusal = serde_json::to_string(&called.history).unwrap();
    assert!(
        refusal.contains("turned off in [tools.overrides]"),
        "{refusal}"
    );
    assert!(!refusal.contains("disallowed-tools list"), "{refusal}");
}

#[tokio::test]
async fn rate_limit_notice_is_for_the_active_provider_and_sent_once_per_burst() {
    const TURNS: &[&str] = &["First.", "Second.", "Third."];
    codewhale_runtime::retry_status::clear_rate_limit();
    codewhale_runtime::retry_status::note_rate_limit(
        "openrouter@openrouter.ai",
        Duration::from_secs(3_600),
    );
    let other = notice_turns(NoticeTurns {
        prompts: TURNS,
        ..Default::default()
    })
    .await;
    assert_eq!(
        harness_notices(&other.history),
        0,
        "another provider's pause says nothing about this one"
    );

    codewhale_runtime::retry_status::note_rate_limit(&active_scope(), Duration::from_secs(3_600));
    let own = notice_turns(NoticeTurns {
        prompts: TURNS,
        ..Default::default()
    })
    .await;
    codewhale_runtime::retry_status::clear_rate_limit();
    let notices = rate_limit_notices(&own.history);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("1 recent 429."), "{notices:?}");
    assert!(notices[0].contains("(about 60 minutes)"), "{notices:?}");
    assert!(notices[0].contains("has expired; ignore it"), "{notices:?}");
}

#[tokio::test]
async fn a_burst_that_outlives_its_notice_is_announced_once_more() {
    const TURNS: &[&str] = &["First.", "Second.", "Third."];
    codewhale_runtime::retry_status::clear_rate_limit();
    codewhale_runtime::retry_status::note_rate_limit(&active_scope(), Duration::from_secs(4));
    let first = notice_turns(NoticeTurns::default()).await;
    let announced = rate_limit_notices(&first.history);
    assert_eq!(announced.len(), 1, "{announced:?}");
    assert!(announced[0].contains("seconds)"), "{announced:?}");

    codewhale_runtime::retry_status::note_rate_limit(&active_scope(), Duration::from_secs(3_600));
    let valid = notice_turns(NoticeTurns {
        history: first.history.clone(),
        prompts: TURNS,
        ..Default::default()
    })
    .await;
    assert_eq!(
        rate_limit_notices(&valid.history),
        announced,
        "a notice that is still valid is not repeated"
    );

    let outlived = notice_turns(NoticeTurns {
        history: after_rate_limit_notices_expire(first.history),
        prompts: TURNS,
        ..Default::default()
    })
    .await;
    codewhale_runtime::retry_status::clear_rate_limit();
    let notices = rate_limit_notices(&outlived.history);
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(notices[1].contains("(about 60 minutes)"), "{notices:?}");
}

#[tokio::test]
async fn a_new_burst_after_a_natural_expiry_gets_its_own_notice() {
    codewhale_runtime::retry_status::clear_rate_limit();
    codewhale_runtime::retry_status::note_rate_limit(&active_scope(), Duration::from_secs(4));
    let first = notice_turns(NoticeTurns::default()).await;
    assert_eq!(rate_limit_notices(&first.history).len(), 1);

    codewhale_runtime::retry_status::age_rate_limits(Duration::from_secs(61));
    let quiet = notice_turns(NoticeTurns {
        history: after_rate_limit_notices_expire(first.history),
        ..Default::default()
    })
    .await;
    assert_eq!(
        rate_limit_notices(&quiet.history).len(),
        1,
        "no limit, no notice"
    );

    codewhale_runtime::retry_status::note_rate_limit(&active_scope(), Duration::from_secs(4));
    let second = notice_turns(NoticeTurns {
        history: quiet.history,
        ..Default::default()
    })
    .await;
    codewhale_runtime::retry_status::clear_rate_limit();
    assert_eq!(rate_limit_notices(&second.history).len(), 2);
}

#[tokio::test]
async fn chats_without_tools_and_isolated_chats_get_no_harness_notice() {
    codewhale_runtime::retry_status::clear_rate_limit();
    codewhale_runtime::retry_status::note_rate_limit(&active_scope(), Duration::from_secs(3_600));
    for (isolated, toolless) in [(true, false), (false, true)] {
        let run = notice_turns(NoticeTurns {
            half_full: true,
            isolated,
            toolless,
            ..Default::default()
        })
        .await;
        assert_eq!(run.requests.len(), 1);
        assert_eq!(
            harness_notices(&run.history),
            0,
            "isolated={isolated} toolless={toolless}"
        );
    }
    codewhale_runtime::retry_status::clear_rate_limit();
}

#[tokio::test]
async fn resumed_and_forked_sessions_replay_notices_without_repeating_them() {
    codewhale_runtime::retry_status::clear_rate_limit();
    codewhale_runtime::retry_status::note_rate_limit(&active_scope(), Duration::from_secs(3_600));
    let first = notice_turns(NoticeTurns {
        half_full: true,
        early_trigger: true,
        ..Default::default()
    })
    .await;
    assert_eq!(context_notices(&first.history), 1);
    assert_eq!(rate_limit_notices(&first.history).len(), 1);

    let saved = serde_json::to_string(&first.history).unwrap();
    let restored = crate::runtime_handoff::project_owned_messages_for_restore(
        serde_json::from_str(&saved).unwrap(),
    );
    assert_eq!(restored, first.history, "restore must not rewrite a notice");

    let resumed = notice_turns(NoticeTurns {
        history: restored.clone(),
        early_trigger: true,
        ..Default::default()
    })
    .await;
    assert_ne!(resumed.session_id, first.session_id);
    assert_eq!(&resumed.history[..restored.len()], restored.as_slice());
    assert!(
        resumed
            .requests
            .iter()
            .all(|request| request.messages.starts_with(&restored)),
        "the resumed session must replay the saved notices unchanged"
    );
    assert_eq!(context_notices(&resumed.history), 1);
    assert_eq!(rate_limit_notices(&resumed.history).len(), 1);

    let forked = notice_turns(NoticeTurns {
        half_full: true,
        early_trigger: true,
        fork_after_first_turn: true,
        prompts: &["Read both notes.", "Continue in the fork."],
        ..Default::default()
    })
    .await;
    codewhale_runtime::retry_status::clear_rate_limit();
    assert_eq!(forked.session_id, "forked-session");
    assert_eq!(forked.requests.len(), 6);
    assert_eq!(context_notices(&forked.history), 1);
    assert_eq!(rate_limit_notices(&forked.history).len(), 1);
    for request in &forked.requests[3..] {
        assert_eq!(harness_notices(&request.messages), 2);
    }
}

#[tokio::test]
async fn a_restored_numeric_notice_is_replaced_only_when_actionable() {
    let old = crate::runtime_handoff::harness_notice_runtime_message(
        "Context is 51% full (67647 / 131072 tokens). Automatic compaction may summarize earlier messages. Preserve key decisions and unfinished work.",
    );
    for early_trigger in [false, true] {
        let run = notice_turns(NoticeTurns {
            history: vec![old.clone()],
            half_full: true,
            early_trigger,
            fork_after_first_turn: true,
            prompts: &["Read both notes.", "Continue in the fork."],
            ..Default::default()
        })
        .await;
        assert_eq!(run.requests.len(), 6);
        assert!(run.history.contains(&old));
        for request in run.requests {
            assert!(!request.messages.contains(&old));
            assert_eq!(
                context_notices(&request.messages),
                usize::from(early_trigger)
            );
        }
    }
}

#[test]
fn older_receipts_that_carry_a_harness_meter_still_load() {
    let payload = json!({
        "primary": true,
        "outcome": "completed",
        "harness_meter": "[harness] step 2 | ctx 12.1k/1.0M (1%)",
    });
    let event: codewhale_protocol::event_msg::EventMsg = serde_json::from_value(json!({
        "event": "provider_request_receipt",
        "thread_id": "thread",
        "session_id": "session",
        "receipt": payload,
    }))
    .expect("an older receipt event loads");
    assert_eq!(serde_json::to_value(event).unwrap()["receipt"], payload);

    let stored: crate::runtime_threads::RuntimeEventRecord = serde_json::from_value(json!({
        "schema_version": 1,
        "seq": 7,
        "timestamp": "2026-12-15T00:00:00Z",
        "thread_id": "thread",
        "event": "turn.provider_request",
        "payload": payload,
    }))
    .expect("an older stored Runtime event loads");
    assert_eq!(stored.payload, payload);
}
