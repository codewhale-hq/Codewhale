use super::*;
use codewhale_models::{ImageUrlContent, Message, SystemBlock, Tool};

fn request(messages: Vec<Message>) -> MessageRequest {
    MessageRequest {
        model: "gemini-4-argon".to_string(),
        messages,
        max_tokens: 4096,
        system: None,
        tools: None,
        tool_choice: None,
        metadata: None,
        thinking: None,
        reasoning_effort: None,
        stream: Some(true),
        temperature: None,
        top_p: None,
        safety_check: None,
        title: None,
    }
}

fn text(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    }
}

fn tool_use(id: &str, name: &str, input: Value, signature: Option<&str>) -> ContentBlock {
    ContentBlock::ToolUse {
        id: id.to_string(),
        name: name.to_string(),
        input,
        execution_id: None,
        caller: None,
        thought_signature: signature.map(str::to_string),
    }
}

fn tool_result(tool_use_id: &str, content: &str) -> ContentBlock {
    ContentBlock::ToolResult {
        execution: None,
        tool_use_id: tool_use_id.to_string(),
        content: content.to_string(),
        execution_id: None,
        is_error: None,
        content_blocks: None,
    }
}

fn tool_loop_request() -> MessageRequest {
    request(vec![
        text(Role::User, "list files"),
        Message {
            role: Role::Assistant,
            content: vec![
                tool_use(
                    "call_a",
                    "list_dir",
                    json!({ "path": "." }),
                    Some("sig-list-dir"),
                ),
                tool_use("call_b", "read_file", json!({ "path": "README.md" }), None),
            ],
        },
        Message {
            role: Role::User,
            content: vec![
                tool_result("call_b", "readme body"),
                tool_result("call_a", "a.rs\nb.rs"),
            ],
        },
    ])
}

fn decode_all(chunks: &[Value]) -> Vec<StreamEvent> {
    let mut decoder = GeminiStreamDecoder::new("gemini-4-argon");
    let mut events: Vec<StreamEvent> = chunks
        .iter()
        .flat_map(|chunk| decoder.decode(chunk))
        .collect();
    events.extend(decoder.finish());
    events
}

fn text_deltas(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ContentBlockDelta {
                delta: Delta::TextDelta { text },
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn stop_reason(events: &[StreamEvent]) -> Option<String> {
    events.iter().find_map(|event| match event {
        StreamEvent::MessageDelta { delta, .. } => delta.stop_reason.clone(),
        _ => None,
    })
}

#[test]
fn gemini_body_maps_system_and_text_turns() {
    let mut req = request(vec![
        text(Role::User, "hello"),
        text(Role::Assistant, "hi there"),
        text(Role::User, "again"),
    ]);
    req.system = Some(SystemPrompt::Blocks(vec![
        SystemBlock {
            block_type: "text".to_string(),
            text: "be brief".to_string(),
            cache_control: None,
        },
        SystemBlock {
            block_type: "text".to_string(),
            text: "be kind".to_string(),
            cache_control: None,
        },
    ]));
    req.temperature = Some(0.5);

    let body = build_generate_content_body(&req);

    assert_eq!(
        body["systemInstruction"],
        json!({ "parts": [{ "text": "be brief" }, { "text": "be kind" }] })
    );
    assert_eq!(
        body["contents"],
        json!([
            { "role": "user", "parts": [{ "text": "hello" }] },
            { "role": "model", "parts": [{ "text": "hi there" }] },
            { "role": "user", "parts": [{ "text": "again" }] },
        ])
    );
    assert_eq!(body["generationConfig"]["maxOutputTokens"], json!(4096));
    assert_eq!(body["generationConfig"]["temperature"], json!(0.5));
    assert!(body.get("tools").is_none());
    assert!(body.get("system").is_none());
    assert!(body.get("messages").is_none());
}

#[test]
fn gemini_body_text_system_prompt_and_no_temperature() {
    let mut req = request(vec![text(Role::User, "hello")]);
    req.system = Some(SystemPrompt::Text("sys".to_string()));
    let body = build_generate_content_body(&req);
    assert_eq!(
        body["systemInstruction"],
        json!({ "parts": [{ "text": "sys" }] })
    );
    assert!(body["generationConfig"].get("temperature").is_none());
}

#[test]
fn gemini_body_declares_tools_with_rejected_schema_keys_stripped() {
    let mut req = request(vec![text(Role::User, "go")]);
    req.tools = Some(vec![Tool {
        tool_type: None,
        name: "read_file".to_string(),
        description: "Read a file".to_string(),
        input_schema: json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "path": { "type": "string", "description": "file path" },
                "additionalProperties": { "type": "string" },
                "opts": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": { "limit": { "type": "integer" } }
                },
                "tags": {
                    "type": "array",
                    "items": { "type": "object", "additionalProperties": true }
                }
            },
            "required": ["path"]
        }),
        allowed_callers: None,
        defer_loading: None,
        input_examples: None,
        strict: None,
        cache_control: None,
    }]);
    req.tool_choice = Some(json!({ "type": "tool", "name": "read_file" }));

    let body = build_generate_content_body(&req);

    assert_eq!(
        body["tools"],
        json!([{
            "functionDeclarations": [{
                "name": "read_file",
                "description": "Read a file",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "file path" },
                        "additionalProperties": { "type": "string" },
                        "opts": {
                            "type": "object",
                            "properties": { "limit": { "type": "integer" } }
                        },
                        "tags": { "type": "array", "items": { "type": "object" } }
                    },
                    "required": ["path"]
                }
            }]
        }])
    );
    assert_eq!(
        body["toolConfig"],
        json!({
            "functionCallingConfig": { "mode": "ANY", "allowedFunctionNames": ["read_file"] }
        })
    );
}

#[tokio::test]
async fn gemini_preparation_reports_unrepresentable_tools_and_refuses_forced_omissions() {
    let config = google_test_config("http://127.0.0.1:1/v1beta", "gemini-4-argon");
    let client = CodewhaleClient::new(&config).expect("google client");
    let mut req = request(vec![text(Role::User, "show available tools")]);
    req.tools = Some(
        serde_json::from_value(json!([
            {"name":"reader", "description":"read", "input_schema":{"type":"object"}},
            {"type":"web_search", "name":"web-search", "description":"search", "input_schema":{}}
        ]))
        .expect("tool fixtures"),
    );
    for stream in [false, true] {
        let prepared = client
            .prepare_outbound_request(req.clone(), stream)
            .expect("prepared");
        assert_eq!(prepared.tool_wire_measurement().tool_count, 1);
        assert_eq!(
            prepared.tool_wire_measurement().omitted_tool_names,
            [to_api_tool_name("web-search")]
        );
        assert_eq!(
            prepared.body["tools"][0]["functionDeclarations"][0]["name"],
            "reader"
        );
        let mut forced = req.clone();
        forced.tool_choice = Some(json!({"type":"tool","name":"web-search"}));
        assert!(
            client
                .prepare_outbound_request(forced, stream)
                .unwrap_err()
                .to_string()
                .contains("cannot force an omitted tool")
        );
    }
}

#[test]
fn gemini_body_replays_tool_call_thought_signature() {
    let body = build_generate_content_body(&tool_loop_request());
    let model_turn = &body["contents"][1];
    assert_eq!(model_turn["role"], "model");
    assert_eq!(
        model_turn["parts"],
        json!([
            {
                "functionCall": { "name": "list_dir", "args": { "path": "." } },
                "thoughtSignature": "sig-list-dir"
            },
            { "functionCall": { "name": "read_file", "args": { "path": "README.md" } } }
        ])
    );
}

#[test]
fn gemini_body_maps_tool_result_to_function_response_by_tool_use_name() {
    let body = build_generate_content_body(&tool_loop_request());
    let result_turn = &body["contents"][2];
    assert_eq!(result_turn["role"], "user");
    assert_eq!(
        result_turn["parts"],
        json!([
            {
                "functionResponse": {
                    "name": "read_file",
                    "response": { "content": "readme body" }
                }
            },
            {
                "functionResponse": {
                    "name": "list_dir",
                    "response": { "content": "a.rs\nb.rs" }
                }
            }
        ])
    );
}

#[test]
fn gemini_body_keeps_tool_result_image_as_inline_data_part() {
    let mut req = tool_loop_request();
    let ContentBlock::ToolResult { content_blocks, .. } = &mut req.messages[2].content[0] else {
        panic!("tool result");
    };
    let image = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
    *content_blocks = Some(vec![serde_json::json!({
        "type": "image",
        "mime_type": "image/png",
        "data": image,
    })]);
    let body = build_generate_content_body(&req);
    let parts = body["contents"][2]["parts"].as_array().expect("parts");
    assert_eq!(
        parts[0],
        json!({
            "functionResponse": {
                "name": "read_file",
                "response": { "content": "readme body" }
            }
        })
    );
    assert_eq!(
        parts[1],
        json!({ "inlineData": { "mimeType": "image/png", "data": image } })
    );
}

#[test]
fn gemini_body_maps_data_url_images_to_inline_data_and_merges_same_role_turns() {
    let body = build_generate_content_body(&request(vec![
        text(Role::User, "what is this"),
        Message {
            role: Role::User,
            content: vec![ContentBlock::ImageUrl {
                image_url: ImageUrlContent {
                    url: "data:image/png;base64,iVBORw0KGgo=".to_string(),
                },
            }],
        },
    ]));
    assert_eq!(
        body["contents"],
        json!([{
            "role": "user",
            "parts": [
                { "text": "what is this" },
                { "inlineData": { "mimeType": "image/png", "data": "iVBORw0KGgo=" } }
            ]
        }])
    );
}

#[test]
fn gemini_stream_joins_text_across_three_chunks() {
    let events = decode_all(&[
        json!({ "responseId": "r1", "candidates": [{ "content": { "role": "model", "parts": [{ "text": "Hel" }] } }] }),
        json!({ "candidates": [{ "content": { "role": "model", "parts": [{ "text": "lo, " }] } }] }),
        json!({ "candidates": [{ "content": { "role": "model", "parts": [{ "text": "world" }] }, "finishReason": "STOP" }] }),
    ]);

    assert!(
        matches!(events.first(), Some(StreamEvent::MessageStart { message }) if message.id == "r1")
    );
    assert_eq!(text_deltas(&events), "Hello, world");
    let starts = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                StreamEvent::ContentBlockStart {
                    index: 0,
                    content_block: ContentBlockStart::Text { .. }
                }
            )
        })
        .count();
    assert_eq!(starts, 1);
    let stops = events
        .iter()
        .filter(|event| matches!(event, StreamEvent::ContentBlockStop { index: 0 }))
        .count();
    assert_eq!(stops, 1);
    assert_eq!(stop_reason(&events).as_deref(), Some("stop"));
    assert!(matches!(events.last(), Some(StreamEvent::MessageStop)));
}

#[test]
fn gemini_stream_routes_thought_parts_to_a_thinking_block() {
    let events = decode_all(&[
        json!({ "candidates": [{ "content": { "parts": [{ "text": "pondering", "thought": true }] } }] }),
        json!({ "candidates": [{ "content": { "parts": [{ "text": "answer" }] }, "finishReason": "STOP" }] }),
    ]);
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ContentBlockStart {
            index: 0,
            content_block: ContentBlockStart::Thinking { .. }
        }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ContentBlockDelta { index: 0, delta: Delta::ThinkingDelta { thinking } }
            if thinking == "pondering"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ContentBlockStart {
            index: 1,
            content_block: ContentBlockStart::Text { .. }
        }
    )));
    assert_eq!(text_deltas(&events), "answer");
}

#[test]
fn gemini_stream_function_call_becomes_tool_use_with_args_and_stable_id() {
    let chunk = json!({
        "responseId": "resp-9",
        "candidates": [{
            "content": { "role": "model", "parts": [
                { "text": "Checking." },
                { "functionCall": { "name": "list_dir", "args": { "path": "src" } } },
                { "functionCall": { "name": "read_file", "args": { "path": "a.rs" } } }
            ] },
            "finishReason": "STOP"
        }]
    });
    let events = decode_all(std::slice::from_ref(&chunk));
    let tool_starts: Vec<(u32, String, String)> = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ContentBlockStart {
                index,
                content_block: ContentBlockStart::ToolUse { id, name, .. },
            } => Some((*index, id.clone(), name.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        tool_starts,
        vec![
            (1, "gemini_resp-9_1".to_string(), "list_dir".to_string()),
            (2, "gemini_resp-9_2".to_string(), "read_file".to_string()),
        ]
    );
    let args: Vec<Value> = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ContentBlockDelta {
                delta: Delta::InputJsonDelta { partial_json },
                ..
            } => serde_json::from_str(partial_json).ok(),
            _ => None,
        })
        .collect();
    assert_eq!(
        args,
        vec![json!({ "path": "src" }), json!({ "path": "a.rs" })]
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, StreamEvent::ContentBlockStop { index: 0 }))
    );
    assert_eq!(stop_reason(&events).as_deref(), Some("tool_calls"));

    let again = decode_all(&[chunk]);
    let again_ids: Vec<String> = again
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ContentBlockStart {
                content_block: ContentBlockStart::ToolUse { id, .. },
                ..
            } => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(again_ids, vec!["gemini_resp-9_1", "gemini_resp-9_2"]);
}

#[test]
fn gemini_stream_preserves_function_call_thought_signature() {
    let events = decode_all(&[json!({
        "candidates": [{
            "content": { "parts": [{
                "functionCall": { "name": "list_dir", "args": {} },
                "thoughtSignature": "c2lnbmF0dXJl"
            }] },
            "finishReason": "STOP"
        }]
    })]);
    let signature = events.iter().find_map(|event| match event {
        StreamEvent::ContentBlockStart {
            content_block:
                ContentBlockStart::ToolUse {
                    thought_signature, ..
                },
            ..
        } => Some(thought_signature.clone()),
        _ => None,
    });
    assert_eq!(signature, Some(Some("c2lnbmF0dXJl".to_string())));
}

#[test]
fn gemini_stream_maps_usage_metadata() {
    let events = decode_all(&[json!({
        "candidates": [{ "content": { "parts": [{ "text": "ok" }] }, "finishReason": "STOP" }],
        "usageMetadata": {
            "promptTokenCount": 1200,
            "candidatesTokenCount": 40,
            "thoughtsTokenCount": 60,
            "cachedContentTokenCount": 1000,
            "totalTokenCount": 1300
        }
    })]);
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::MessageDelta { usage, .. } => usage.clone(),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, 1200);
    assert_eq!(usage.output_tokens, 100);
    assert_eq!(usage.reasoning_tokens, Some(60));
    assert_eq!(usage.prompt_cache_hit_tokens, Some(1000));
    assert_eq!(usage.prompt_cache_miss_tokens, Some(200));
}

#[test]
fn gemini_stream_usage_without_finish_reason_is_a_usage_only_delta() {
    let events = decode_all(&[json!({
        "candidates": [{ "content": { "parts": [{ "text": "ok" }] } }],
        "usageMetadata": { "promptTokenCount": 5, "candidatesTokenCount": 1 }
    })]);
    let delta = events.iter().find_map(|event| match event {
        StreamEvent::MessageDelta { delta, usage } => {
            Some((delta.stop_reason.clone(), usage.clone()))
        }
        _ => None,
    });
    let (stop, usage) = delta.expect("usage delta");
    assert_eq!(stop, None);
    let usage = usage.expect("usage");
    assert_eq!(usage.input_tokens, 5);
    assert_eq!(usage.output_tokens, 1);
    assert_eq!(usage.prompt_cache_hit_tokens, None);
    assert_eq!(usage.reasoning_tokens, None);
}

#[test]
fn gemini_stream_maps_each_finish_reason() {
    for (reason, expected) in [
        ("STOP", "stop"),
        ("MAX_TOKENS", "length"),
        ("SAFETY", "content_filter"),
        ("RECITATION", "content_filter"),
        ("BLOCKLIST", "content_filter"),
        ("PROHIBITED_CONTENT", "content_filter"),
        ("SPII", "content_filter"),
        ("IMAGE_SAFETY", "content_filter"),
        ("LANGUAGE", "incomplete:language"),
        (
            "MALFORMED_FUNCTION_CALL",
            "incomplete:malformed_function_call",
        ),
        ("OTHER", "incomplete:other"),
        (
            "FINISH_REASON_UNSPECIFIED",
            "incomplete:finish_reason_unspecified",
        ),
    ] {
        let events = decode_all(&[json!({
            "candidates": [{ "content": { "parts": [{ "text": "x" }] }, "finishReason": reason }]
        })]);
        let stop = stop_reason(&events);
        assert_eq!(stop.as_deref(), Some(expected), "{reason}");
        if expected == "length" {
            assert!(codewhale_models::is_output_limit_stop_reason(
                stop.as_deref()
            ));
        }
        if expected != "stop" {
            assert!(
                codewhale_models::is_incomplete_stop_reason(stop.as_deref()),
                "{reason}"
            );
        }
        let refusal = events.iter().find_map(|event| match event {
            StreamEvent::MessageDelta { delta, .. } => delta.refusal.clone(),
            _ => None,
        });
        assert_eq!(refusal.is_some(), expected == "content_filter", "{reason}");
    }
}

#[test]
fn gemini_stream_prompt_block_reason_is_a_refusal_stop() {
    let events = decode_all(&[json!({
        "promptFeedback": { "blockReason": "SAFETY" },
        "usageMetadata": { "promptTokenCount": 9 }
    })]);
    assert_eq!(stop_reason(&events).as_deref(), Some("content_filter"));
}

#[test]
fn gemini_stream_finish_closes_open_block_and_stops_once() {
    let mut decoder = GeminiStreamDecoder::new("gemini-4-argon");
    let first = decoder.decode(&json!({
        "candidates": [{ "content": { "parts": [{ "text": "partial" }] } }]
    }));
    assert!(!decoder.saw_finish_reason());
    assert!(
        !first
            .iter()
            .any(|event| matches!(event, StreamEvent::ContentBlockStop { .. }))
    );
    let finished = decoder.finish();
    assert!(matches!(
        finished.as_slice(),
        [
            StreamEvent::ContentBlockStop { index: 0 },
            StreamEvent::MessageStop
        ]
    ));
    assert!(decoder.finish().is_empty());
}

#[test]
fn gemini_error_maps_google_status_onto_llm_errors() {
    let body = |code: u16, status: &str, message: &str| {
        json!({ "error": { "code": code, "status": status, "message": message } }).to_string()
    };

    assert!(matches!(
        map_gemini_error(
            400,
            &json!({ "error": {
                "code": 400,
                "status": "INVALID_ARGUMENT",
                "message": "API key not valid. Please pass a valid API key.",
                "details": [{ "reason": "API_KEY_INVALID" }]
            } })
            .to_string()
        ),
        LlmError::AuthenticationError(_)
    ));
    assert!(matches!(
        map_gemini_error(
            401,
            &body(401, "UNAUTHENTICATED", "Request had invalid credentials.")
        ),
        LlmError::AuthenticationError(_)
    ));
    assert!(matches!(
        map_gemini_error(
            403,
            &body(
                403,
                "PERMISSION_DENIED",
                "Generative Language API has not been used in project"
            )
        ),
        LlmError::AuthorizationError(_)
    ));
    assert!(matches!(
        map_gemini_error(
            429,
            &body(
                429,
                "RESOURCE_EXHAUSTED",
                "Resource has been exhausted (e.g. check quota)."
            )
        ),
        LlmError::RateLimited { .. }
    ));
    assert!(matches!(
        map_gemini_error(
            400,
            &body(
                400,
                "INVALID_ARGUMENT",
                "The input token count (1200000) exceeds the maximum number of tokens allowed (1048576)."
            )
        ),
        LlmError::ContextLengthError(_)
    ));
    assert!(matches!(
        map_gemini_error(
            400,
            &body(400, "INVALID_ARGUMENT", "Invalid JSON payload received.")
        ),
        LlmError::InvalidRequest { status: 400, .. }
    ));
    assert!(matches!(
        map_gemini_error(
            404,
            &body(
                404,
                "NOT_FOUND",
                "models/gemini-nope is not found for API version v1beta"
            )
        ),
        LlmError::ModelError(_)
    ));
    assert!(matches!(
        map_gemini_error(
            500,
            &body(500, "INTERNAL", "An internal error has occurred.")
        ),
        LlmError::ServerError { status: 500, .. }
    ));
    assert!(matches!(
        map_gemini_error(503, &body(503, "UNAVAILABLE", "The model is overloaded.")),
        LlmError::ServerError { status: 503, .. }
    ));
    assert!(matches!(
        map_gemini_error(
            429,
            &body(
                429,
                "RESOURCE_EXHAUSTED",
                "You exceeded your current quota, please check your plan and billing details."
            )
        ),
        LlmError::QuotaExhausted(_)
    ));
}

#[test]
fn gemini_error_rate_limit_keeps_google_retry_delay() {
    let body = json!({ "error": {
        "code": 429,
        "status": "RESOURCE_EXHAUSTED",
        "message": "Resource has been exhausted.",
        "details": [{
            "@type": "type.googleapis.com/google.rpc.RetryInfo",
            "retryDelay": "17s"
        }]
    } })
    .to_string();
    match map_gemini_error(429, &body) {
        LlmError::RateLimited { retry_after, .. } => {
            assert_eq!(retry_after, Some(std::time::Duration::from_secs(17)));
        }
        other => panic!("expected rate limit, got {other:?}"),
    }
}

fn sse_body(chunks: &[Value]) -> String {
    chunks
        .iter()
        .map(|chunk| format!("data: {chunk}\n\n"))
        .collect::<Vec<_>>()
        .join("")
}

fn google_test_config(base_url: &str, model: &str) -> codewhale_runtime::config::Config {
    let mut config = codewhale_runtime::config::Config::default();
    config.provider = Some("google".to_string());
    config.default_text_model = Some(model.to_string());
    config.providers = Some(codewhale_runtime::config::ProvidersConfig {
        google: codewhale_runtime::config::ProviderConfig {
            api_key: Some("AIzaTestKey123".to_string()),
            base_url: Some(base_url.to_string()),
            model: Some(model.to_string()),
            ..codewhale_runtime::config::ProviderConfig::default()
        },
        ..codewhale_runtime::config::ProvidersConfig::default()
    });
    config
}

#[tokio::test]
async fn wiremock_direct_google_streams_text_thinking_and_uses_x_goog_api_key() {
    use crate::llm_client::LlmClient;
    use futures_util::StreamExt;
    use wiremock::matchers::{header, header_exists, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let sse = sse_body(&[
        json!({
            "responseId": "resp_g1",
            "modelVersion": "gemini-3.1-pro-preview",
            "candidates": [{
                "content": {
                    "role": "model",
                    "parts": [
                        { "text": "thinking step", "thought": true },
                        { "text": "hello " }
                    ]
                }
            }]
        }),
        json!({
            "responseId": "resp_g1",
            "modelVersion": "gemini-3.1-pro-preview",
            "candidates": [{
                "content": { "role": "model", "parts": [{ "text": "world" }] },
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "promptTokenCount": 42,
                "candidatesTokenCount": 10,
                "thoughtsTokenCount": 5,
                "cachedContentTokenCount": 12
            }
        }),
    ]);

    Mock::given(method("POST"))
        .and(path(
            "/v1beta/models/gemini-3.1-pro-preview:streamGenerateContent",
        ))
        .and(query_param("alt", "sse"))
        .and(header("x-goog-api-key", "AIzaTestKey123"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(header_exists("authorization"))
        .respond_with(ResponseTemplate::new(401))
        .expect(0)
        .mount(&server)
        .await;

    let config = google_test_config(
        &format!("{}/v1beta", server.uri()),
        "gemini-3.1-pro-preview",
    );
    let client = CodewhaleClient::new(&config).expect("google client");
    assert_eq!(
        client.wire_format,
        codewhale_config::provider::WireFormat::GenerateContent
    );

    let mut req = request(vec![text(Role::User, "say hi")]);
    req.model = "gemini-3.1-pro-preview".to_string();
    req.system = Some(SystemPrompt::Text("be concise".to_string()));
    let mut stream = client.create_message_stream(req).await.expect("stream");
    let mut events = Vec::new();
    while let Some(item) = stream.next().await {
        events.push(item.expect("event"));
    }

    assert!(events.iter().any(|e| matches!(
        e,
        StreamEvent::ContentBlockDelta { delta: Delta::ThinkingDelta { thinking }, .. }
            if thinking == "thinking step"
    )));
    let collected_text: String = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ContentBlockDelta {
                delta: Delta::TextDelta { text },
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(collected_text, "hello world");
    assert!(events.iter().any(|e| matches!(
        e,
        StreamEvent::MessageDelta { delta, usage: Some(u) }
            if delta.stop_reason.as_deref() == Some("stop")
                && u.input_tokens == 42
                && u.output_tokens == 15
                && u.reasoning_tokens == Some(5)
                && u.prompt_cache_hit_tokens == Some(12)
    )));
    assert!(matches!(events.last(), Some(StreamEvent::MessageStop)));

    let received = server.received_requests().await.expect("requests");
    assert_eq!(received.len(), 1);
    let sent_body: Value = serde_json::from_slice(&received[0].body).expect("json body");
    assert_eq!(
        sent_body["systemInstruction"]["parts"][0]["text"],
        "be concise"
    );
    assert_eq!(sent_body["contents"][0]["role"], "user");
    assert_eq!(sent_body["contents"][0]["parts"][0]["text"], "say hi");
}

#[tokio::test]
async fn wiremock_tool_round_trip_replays_thought_signature_and_function_name() {
    use crate::llm_client::LlmClient;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let turn1_sse = sse_body(&[json!({
        "responseId": "resp_tool_1",
        "modelVersion": "gemini-3.1-pro-preview",
        "candidates": [{
            "content": {
                "role": "model",
                "parts": [{
                    "functionCall": { "name": "read_file", "args": { "path": "Cargo.toml" } },
                    "thoughtSignature": "sig_opaque_roundtrip"
                }]
            },
            "finishReason": "STOP"
        }]
    })]);
    let turn2_sse = sse_body(&[json!({
        "responseId": "resp_tool_2",
        "modelVersion": "gemini-3.1-pro-preview",
        "candidates": [{
            "content": {
                "role": "model",
                "parts": [{ "text": "version is 0.10.5" }]
            },
            "finishReason": "STOP"
        }]
    })]);

    Mock::given(method("POST"))
        .and(path(
            "/v1beta/models/gemini-3.1-pro-preview:streamGenerateContent",
        ))
        .and(query_param("alt", "sse"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(turn1_sse),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path(
            "/v1beta/models/gemini-3.1-pro-preview:streamGenerateContent",
        ))
        .and(query_param("alt", "sse"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(turn2_sse),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let config = google_test_config(
        &format!("{}/v1beta", server.uri()),
        "gemini-3.1-pro-preview",
    );
    let client = CodewhaleClient::new(&config).expect("google client");

    let mut req1 = request(vec![text(Role::User, "read Cargo.toml")]);
    req1.model = "gemini-3.1-pro-preview".to_string();
    req1.tools = Some(vec![Tool {
        name: "read_file".to_string(),
        description: "Read a file".to_string(),
        input_schema: json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "additionalProperties": false,
            "properties": { "path": { "type": "string" } },
            "required": ["path"]
        }),
        strict: None,
        cache_control: None,
        tool_type: None,
        allowed_callers: None,
        defer_loading: None,
        input_examples: None,
    }]);

    let resp1 = client.create_message(req1).await.expect("turn 1");
    assert_eq!(resp1.stop_reason.as_deref(), Some("tool_calls"));
    let (call_id, call_name, call_sig) = match resp1.content.first() {
        Some(ContentBlock::ToolUse {
            id,
            name,
            input,
            thought_signature,
            ..
        }) => {
            assert_eq!(input, &json!({ "path": "Cargo.toml" }));
            (id.clone(), name.clone(), thought_signature.clone())
        }
        other => panic!("expected tool_use, got {other:?}"),
    };
    assert_eq!(call_name, "read_file");
    assert_eq!(call_sig.as_deref(), Some("sig_opaque_roundtrip"));

    let mut req2 = request(vec![
        text(Role::User, "read Cargo.toml"),
        Message {
            role: Role::Assistant,
            content: resp1.content,
        },
        Message {
            role: Role::User,
            content: vec![tool_result(&call_id, "version = \"0.10.5\"")],
        },
    ]);
    req2.model = "gemini-3.1-pro-preview".to_string();
    let resp2 = client.create_message(req2).await.expect("turn 2");
    assert_eq!(resp2.stop_reason.as_deref(), Some("stop"));
    assert!(matches!(
        resp2.content.first(),
        Some(ContentBlock::Text { text, .. }) if text == "version is 0.10.5"
    ));

    let received = server.received_requests().await.expect("requests");
    assert_eq!(received.len(), 2);
    let body2: Value = serde_json::from_slice(&received[1].body).expect("turn 2 json");
    assert_eq!(
        body2["contents"][1]["parts"][0]["thoughtSignature"],
        "sig_opaque_roundtrip"
    );
    assert_eq!(
        body2["contents"][2]["parts"][0]["functionResponse"]["name"],
        "read_file"
    );
}

#[tokio::test]
async fn wiremock_maps_api_key_invalid_safety_refusal_and_truncated_stream() {
    use crate::llm_client::LlmClient;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(
            "/v1beta/models/gemini-3.1-pro-preview:streamGenerateContent",
        ))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": {
                "code": 400,
                "status": "INVALID_ARGUMENT",
                "message": "API key not valid. Please pass a valid API key.",
                "details": [{ "reason": "API_KEY_INVALID" }]
            }
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let config = google_test_config(
        &format!("{}/v1beta", server.uri()),
        "gemini-3.1-pro-preview",
    );
    let client = CodewhaleClient::new(&config).expect("google client");
    let mut req = request(vec![text(Role::User, "hello")]);
    req.model = "gemini-3.1-pro-preview".to_string();

    let err = client
        .create_message(req.clone())
        .await
        .expect_err("invalid api key must fail");
    let llm_err = err
        .downcast_ref::<LlmError>()
        .expect("downcastable LlmError");
    assert!(matches!(llm_err, LlmError::AuthenticationError(_)));

    let safety_sse = sse_body(&[json!({
        "responseId": "resp_safety",
        "candidates": [{
            "finishReason": "SAFETY",
            "finishMessage": "Blocked by safety filter"
        }]
    })]);
    Mock::given(method("POST"))
        .and(path(
            "/v1beta/models/gemini-3.1-pro-preview:streamGenerateContent",
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(safety_sse),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let safety_resp = client.create_message(req.clone()).await.expect("safety");
    assert_eq!(safety_resp.stop_reason.as_deref(), Some("content_filter"));
    assert_eq!(
        safety_resp.refusal.as_deref(),
        Some("Blocked by safety filter")
    );

    let truncated_sse = sse_body(&[json!({
        "responseId": "resp_trunc",
        "candidates": [{
            "content": { "role": "model", "parts": [{ "text": "partial" }] }
        }]
    })]);
    Mock::given(method("POST"))
        .and(path(
            "/v1beta/models/gemini-3.1-pro-preview:streamGenerateContent",
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(truncated_sse),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let trunc_err = client
        .create_message(req)
        .await
        .expect_err("truncated stream must fail closed");
    assert!(
        trunc_err.to_string().contains("closed before finishReason"),
        "unexpected error: {trunc_err:#}"
    );
}

#[tokio::test]
async fn wiremock_opencode_go_catalog_generate_content_resolves_and_dispatches_with_bearer() {
    use crate::llm_client::LlmClient;
    use codewhale_config::ProviderKind;
    use codewhale_config::route::{LogicalModelRef, RequestProtocol, RouteRequest, RouteResolver};
    use wiremock::matchers::{header, header_exists, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let base = format!("{}/inference/go/v1", server.uri());
    let catalog_json = json!({
        "data": [{
            "id": "gemini-4-argon",
            "type": "chat",
            "name": "Gemini 4 Argon",
            "api": {
                "generate-content": { "base_url": base }
            },
            "capabilities": { "reasoning": true, "tools": true },
            "limit": { "context": 1048576, "output": 65536 }
        }]
    })
    .to_string();

    let offerings = super::super::opencode_catalog::parse(
        &catalog_json,
        "opencode-go",
        &base,
        "fp_go",
        100,
        &[],
    )
    .expect("catalog parses")
    .expect("typed offerings");
    assert_eq!(offerings.len(), 1);
    assert_eq!(offerings[0].endpoint_key, "generate-content");
    assert_eq!(offerings[0].provider_api.as_deref(), Some(base.as_str()));

    let mut models = std::collections::BTreeMap::new();
    models.insert(
        "gemini-4-argon".to_string(),
        ("generate-content".to_string(), base.clone()),
    );
    let resolver = RouteResolver::from_offerings(
        offerings
            .iter()
            .map(super::super::CatalogOffering::to_offering)
            .collect(),
    )
    .with_go_catalog_routes("opencode-go", "test".to_string(), &base, models);
    let candidate = resolver
        .resolve_with_endpoint_catalog_authority(&RouteRequest {
            explicit_provider: Some(ProviderKind::OpencodeGo),
            model_selector: Some(LogicalModelRef::from("gemini-4-argon")),
            base_url_override: Some(base.clone()),
            ..RouteRequest::default()
        })
        .expect("go generate-content route resolves");
    assert_eq!(candidate.protocol(), RequestProtocol::GenerateContent);

    let sse = sse_body(&[json!({
        "responseId": "resp_go_1",
        "modelVersion": "gemini-4-argon",
        "candidates": [{
            "content": { "role": "model", "parts": [{ "text": "go native ok" }] },
            "finishReason": "STOP"
        }]
    })]);

    Mock::given(method("POST"))
        .and(path(
            "/inference/go/v1/models/gemini-4-argon:streamGenerateContent",
        ))
        .and(query_param("alt", "sse"))
        .and(header("authorization", "Bearer go_test_token"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(header_exists("x-goog-api-key"))
        .respond_with(ResponseTemplate::new(400))
        .expect(0)
        .mount(&server)
        .await;

    let mut config = codewhale_runtime::config::Config::default();
    config.provider = Some("opencode-go".to_string());
    config.default_text_model = Some("gemini-4-argon".to_string());
    config.providers = Some(codewhale_runtime::config::ProvidersConfig {
        opencode_go: codewhale_runtime::config::ProviderConfig {
            api_key: Some("go_test_token".to_string()),
            base_url: Some(base.clone()),
            model: Some("gemini-4-argon".to_string()),
            ..codewhale_runtime::config::ProviderConfig::default()
        },
        ..codewhale_runtime::config::ProvidersConfig::default()
    });
    let admitted = CodewhaleClient::admit_client_route(&config, base.clone()).expect("admit");
    let captured = CodewhaleClient::capture_route_preflight_inputs(
        &config,
        &admitted.identity,
        &admitted.base_url,
    )
    .expect("preflight");
    let mut client = CodewhaleClient::from_admitted(
        &config,
        admitted,
        captured,
        "gemini-4-argon".to_string(),
        codewhale_config::provider::WireFormat::GenerateContent,
        None,
        None,
        false,
    )
    .expect("opencode go client");
    client.go_route = None;
    let resp = client
        .create_message(request(vec![text(Role::User, "ping")]))
        .await
        .expect("opencode go generate-content dispatch");
    assert!(matches!(
        resp.content.first(),
        Some(ContentBlock::Text { text, .. }) if text == "go native ok"
    ));
}

#[test]
fn gemini_body_maps_explicit_effort_to_native_thinking_levels() {
    for (effort, expected) in [
        ("minimal", "low"),
        ("low", "low"),
        ("medium", "medium"),
        ("high", "high"),
        ("xhigh", "high"),
        ("max", "high"),
        ("ultra", "high"),
    ] {
        let mut req = request(vec![text(Role::User, "think")]);
        req.model = "gemini-3.1-pro-preview".to_string();
        req.reasoning_effort = Some(effort.to_string());
        let body = build_generate_content_body(&req);
        assert_eq!(
            body.pointer("/generationConfig/thinkingConfig/thinkingLevel")
                .and_then(Value::as_str),
            Some(expected),
            "{effort} must map to the exact native thinkingLevel"
        );
        assert!(
            body.pointer("/generationConfig/thinkingConfig/thinkingBudget")
                .is_none(),
            "{effort}"
        );
        assert_eq!(body["generationConfig"]["maxOutputTokens"], json!(4096));
    }

    for (model, effort, expected) in [
        ("gemini-4-hydrogen", "xhigh", "xhigh"),
        ("gemini-4-carbon", "xhigh", "high"),
        ("gemini-3.5-flash", "minimal", "minimal"),
    ] {
        let mut req = request(vec![text(Role::User, "think")]);
        req.model = model.to_string();
        req.reasoning_effort = Some(effort.to_string());
        let body = build_generate_content_body(&req);
        assert_eq!(
            body.pointer("/generationConfig/thinkingConfig/thinkingLevel")
                .and_then(Value::as_str),
            Some(expected),
            "{model}: {effort}"
        );
    }
}

#[test]
fn gemini_body_auto_and_missing_effort_preserve_provider_defaults() {
    for effort in [
        None,
        Some("auto"),
        Some("automatic"),
        Some("default"),
        Some("  "),
    ] {
        let mut req = request(vec![text(Role::User, "think")]);
        req.model = "gemini-3.1-pro-preview".to_string();
        req.reasoning_effort = effort.map(str::to_string);
        let body = build_generate_content_body(&req);
        assert!(
            body.pointer("/generationConfig/thinkingConfig").is_none(),
            "{effort:?} must leave thinkingConfig to the provider default"
        );
    }
}

#[test]
fn gemini_body_disables_thinking_only_where_the_model_allows_it() {
    let mut flash = request(vec![text(Role::User, "answer")]);
    flash.model = "gemini-2.5-flash".to_string();
    flash.reasoning_effort = Some("off".to_string());
    let body = build_generate_content_body(&flash);
    assert_eq!(
        body.pointer("/generationConfig/thinkingConfig/thinkingBudget"),
        Some(&json!(0))
    );
    assert!(
        body.pointer("/generationConfig/thinkingConfig/thinkingLevel")
            .is_none()
    );

    let mut pro = request(vec![text(Role::User, "answer")]);
    pro.model = "gemini-3.1-pro-preview".to_string();
    pro.reasoning_effort = Some("off".to_string());
    let error = generate_content_wire_body(&pro)
        .expect_err("a model that cannot disable thinking must reject off");
    assert!(
        error.to_string().contains("cannot disable thinking"),
        "{error}"
    );

    let mut unknown = request(vec![text(Role::User, "answer")]);
    unknown.model = "gemini-3.1-pro-preview".to_string();
    unknown.reasoning_effort = Some("sometimes".to_string());
    let error = generate_content_wire_body(&unknown).expect_err("unknown effort must be rejected");
    assert!(
        error
            .to_string()
            .contains("does not support reasoning effort"),
        "{error}"
    );
}

#[test]
fn gemini_body_projects_local_internal_tools_as_functions() {
    let mut req = request(vec![text(Role::User, "discover deferred tools")]);
    req.tools = Some(
        serde_json::from_value(json!([
            {
                "type": "tool_search_20251119",
                "name": "tool_search",
                "description": "Search deferred tools",
                "input_schema": {
                    "type": "object",
                    "properties": { "query": { "type": "string" } },
                    "required": ["query"]
                }
            },
            {
                "type": "execute_tools_20260918",
                "name": "execute_tools",
                "description": "Run a Python program over tools",
                "input_schema": {
                    "type": "object",
                    "properties": { "code": { "type": "string" } },
                    "required": ["code"]
                }
            },
            {
                "type": "code_execution_20250825",
                "name": "code_execution",
                "description": "Execute Python code",
                "input_schema": {
                    "type": "object",
                    "properties": { "code": { "type": "string" } },
                    "required": ["code"]
                }
            },
            {
                "type": "web_search_20250305",
                "name": "web_search_preview",
                "description": "Provider-side web search",
                "input_schema": { "type": "object", "properties": {} }
            }
        ]))
        .expect("tool fixtures"),
    );

    let (body, omitted) = generate_content_wire_body(&req).expect("valid native request");
    let declarations = body["tools"][0]["functionDeclarations"]
        .as_array()
        .expect("functionDeclarations");
    let names: Vec<&str> = declarations
        .iter()
        .filter_map(|declaration| declaration.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(names, ["tool_search", "execute_tools", "code_execution"]);
    assert_eq!(omitted, [to_api_tool_name("web_search_preview")]);
    for declaration in declarations {
        let parameters = &declaration["parameters"];
        assert_eq!(parameters["type"], "object");
        assert!(parameters.get("additionalProperties").is_none());
        assert!(parameters.get("$schema").is_none());
    }
}

#[test]
fn gemini_prepared_request_records_native_thinking_control() {
    let config = google_test_config("http://127.0.0.1:1/v1beta", "gemini-3.1-pro-preview");
    let client = CodewhaleClient::new(&config).expect("google client");
    for (effort, expected_level) in [("low", "low"), ("medium", "medium"), ("high", "high")] {
        let mut req = request(vec![text(Role::User, "think")]);
        req.model = "gemini-3.1-pro-preview".to_string();
        req.reasoning_effort = Some(effort.to_string());
        let prepared = client
            .prepare_outbound_request(req, false)
            .expect("prepared native request");
        assert_eq!(
            prepared
                .body
                .pointer("/generationConfig/thinkingConfig/thinkingLevel"),
            Some(&json!(expected_level)),
            "{effort}"
        );
        assert_eq!(prepared.reasoning.requested_effort.as_deref(), Some(effort));
        assert_eq!(
            prepared.reasoning.wire_effort(),
            Some(("thinkingConfig.thinkingLevel", expected_level))
        );
        assert!(prepared.reasoning.controls_reasoning());
    }

    let mut max = request(vec![text(Role::User, "think")]);
    max.model = "gemini-3.1-pro-preview".to_string();
    max.reasoning_effort = Some("max".to_string());
    let prepared = client
        .prepare_outbound_request(max, false)
        .expect("max maps to the published high level");
    assert_eq!(
        prepared
            .body
            .pointer("/generationConfig/thinkingConfig/thinkingLevel"),
        Some(&json!("high"))
    );
    assert_eq!(prepared.reasoning.requested_effort.as_deref(), Some("max"));
    assert_eq!(
        prepared.reasoning.wire_effort(),
        Some(("thinkingConfig.thinkingLevel", "high"))
    );

    let mut auto = request(vec![text(Role::User, "think")]);
    auto.model = "gemini-3.1-pro-preview".to_string();
    auto.reasoning_effort = Some("auto".to_string());
    let prepared = client
        .prepare_outbound_request(auto, false)
        .expect("auto request");
    assert!(
        prepared
            .body
            .pointer("/generationConfig/thinkingConfig")
            .is_none()
    );
    assert_eq!(prepared.reasoning.wire_effort(), None);
    assert!(!prepared.reasoning.controls_reasoning());

    let mut off = request(vec![text(Role::User, "think")]);
    off.model = "gemini-3.1-pro-preview".to_string();
    off.reasoning_effort = Some("off".to_string());
    let error = client
        .prepare_outbound_request(off, false)
        .expect_err("off cannot disable thinking on gemini-3.1-pro-preview");
    assert!(
        error.to_string().contains("cannot disable thinking"),
        "{error}"
    );
}
