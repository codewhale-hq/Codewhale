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
