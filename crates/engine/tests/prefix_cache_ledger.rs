use codewhale_engine::client::{CodewhaleClient, WireDialect};
use codewhale_models::{
    ContentBlock, Message, MessageRequest, Role, SystemBlock, SystemPrompt, Tool,
};
use codewhale_runtime::config::{Config, ProviderConfig, ProvidersConfig};
use serde_json::{Value, json};

struct Route {
    name: &'static str,
    provider: &'static str,
    model: &'static str,
    base_url: &'static str,
    dialect: WireDialect,
}

const ROUTES: &[Route] = &[
    Route {
        name: "anthropic",
        provider: "anthropic",
        model: "claude-sonnet-4-5",
        base_url: "https://api.anthropic.com",
        dialect: WireDialect::AnthropicMessages,
    },
    Route {
        name: "openai-responses",
        provider: "responses-ledger",
        model: "gpt-5.5",
        base_url: "https://api.openai.com/v1",
        dialect: WireDialect::OpenAiResponses,
    },
    Route {
        name: "deepseek",
        provider: "deepseek",
        model: "deepseek-v4-pro",
        base_url: "https://api.deepseek.com",
        dialect: WireDialect::ChatCompletions,
    },
];

fn config(route: &Route) -> Config {
    let entry = ProviderConfig {
        api_key: Some(format!("sk-test-{}-prefix-ledger", route.name)),
        base_url: Some(route.base_url.to_string()),
        model: Some(route.model.to_string()),
        ..ProviderConfig::default()
    };
    let mut providers = ProvidersConfig::default();
    match route.provider {
        "anthropic" => providers.anthropic = entry,
        "responses-ledger" => {
            providers.custom.insert(
                route.provider.to_string(),
                ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    wire: Some("responses".to_string()),
                    ..entry
                },
            );
        }
        "deepseek" => providers.deepseek = entry,
        other => panic!("unhandled ledger provider {other}"),
    }
    let mut config = Config::default();
    config.provider = Some(route.provider.to_string());
    config.providers = Some(providers);
    config
}

fn tool(name: &str, properties: Value, required: &[&str]) -> Tool {
    serde_json::from_value(json!({
        "name": name,
        "description": format!("{name} tool used by the prefix ledger"),
        "input_schema": {
            "type": "object",
            "properties": properties,
            "required": required,
        },
    }))
    .unwrap()
}

fn tools() -> Vec<Tool> {
    vec![
        tool(
            "read_file",
            json!({
                "path": {"type": "string", "description": "file to read"},
                "offset": {"type": "integer", "minimum": 0},
                "limit": {"type": "integer", "minimum": 1},
                "encoding": {"type": "string", "enum": ["utf-8", "latin1", "binary"]},
            }),
            &["path"],
        ),
        tool(
            "exec_shell",
            json!({
                "command": {"type": "string"},
                "workdir": {"type": "string"},
                "timeout_ms": {"type": "integer"},
                "env": {
                    "type": "object",
                    "properties": {
                        "zeta": {"type": "string"},
                        "alpha": {"type": "string"},
                        "mid": {"type": "string"},
                    },
                },
                "background": {"type": "boolean"},
            }),
            &["command"],
        ),
        tool(
            "edit_file",
            json!({
                "path": {"type": "string"},
                "old_string": {"type": "string"},
                "new_string": {"type": "string"},
                "replace_all": {"type": "boolean"},
                "edits": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "start": {"type": "integer"},
                            "end": {"type": "integer"},
                            "text": {"type": "string"},
                        },
                        "required": ["start", "end", "text"],
                    },
                },
            }),
            &["path"],
        ),
        tool(
            "grep_files",
            json!({
                "pattern": {"type": "string"},
                "glob": {"type": "string"},
                "case_sensitive": {"type": "boolean"},
                "max_results": {"type": "integer"},
            }),
            &["pattern"],
        ),
    ]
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

fn tool_call(id: &str, name: &str, input: Value) -> Message {
    Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: id.to_string(),
            name: name.to_string(),
            input,
            execution_id: None,
            caller: None,
            thought_signature: None,
        }],
    }
}

fn tool_result(id: &str, content: &str) -> Message {
    Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            execution: None,
            tool_use_id: id.to_string(),
            content: content.to_string(),
            execution_id: None,
            is_error: None,
            content_blocks: None,
        }],
    }
}

fn first_turn() -> Vec<Message> {
    vec![
        text(
            Role::User,
            "Find where retries are classified and summarize it.",
        ),
        tool_call(
            "call_grep_1",
            "grep_files",
            json!({"pattern": "is_retryable", "glob": "*.rs", "max_results": 20, "case_sensitive": true}),
        ),
        tool_result(
            "call_grep_1",
            "crates/engine/src/llm_client/mod.rs:636: pub fn is_retryable_for",
        ),
        tool_call(
            "call_read_1",
            "read_file",
            json!({"path": "crates/engine/src/llm_client/mod.rs", "offset": 620, "limit": 40}),
        ),
        tool_result(
            "call_read_1",
            "pub fn is_retryable_for(&self, operation: RetryOperation) -> bool {",
        ),
    ]
}

fn second_turn() -> Vec<Message> {
    let mut messages = first_turn();
    messages.push(text(
        Role::Assistant,
        "Inference retries only rate limits and pre-dispatch connect failures.",
    ));
    messages.push(text(Role::User, "Now check the stream-open path too."));
    messages.push(tool_call(
        "call_shell_1",
        "exec_shell",
        json!({"command": "rg -n stream_retry_budget", "env": {"zeta": "1", "alpha": "2", "mid": "3"}, "timeout_ms": 5000}),
    ));
    messages.push(tool_result(
        "call_shell_1",
        "model_step.rs:470: stream_retry_budget",
    ));
    messages
}

fn request(route: &Route, messages: Vec<Message>) -> MessageRequest {
    MessageRequest {
        model: route.model.to_string(),
        messages,
        max_tokens: 4096,
        system: Some(SystemPrompt::Blocks(vec![
            SystemBlock {
                block_type: "text".to_string(),
                text: "You are Codewhale. Follow the workspace rules.".to_string(),
                cache_control: None,
            },
            SystemBlock {
                block_type: "text".to_string(),
                text: "Workspace: /repo. Tools run in a sandbox.".to_string(),
                cache_control: None,
            },
        ])),
        tools: Some(tools()),
        tool_choice: Some(json!("auto")),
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

fn prepare(route: &Route, messages: Vec<Message>) -> Value {
    let client = CodewhaleClient::new(&config(route))
        .unwrap_or_else(|error| panic!("{}: client: {error:#}", route.name));
    let prepared = client
        .prepare_outbound_request(request(route, messages), true)
        .unwrap_or_else(|error| panic!("{}: prepare: {error:#}", route.name));
    assert_eq!(prepared.dialect, route.dialect, "{}: dialect", route.name);
    prepared.body
}

fn without_cache_markers(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| key.as_str() != "cache_control")
                .map(|(key, value)| (key.clone(), without_cache_markers(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(without_cache_markers).collect()),
        other => other.clone(),
    }
}

fn segment(body: &Value, key: &str) -> String {
    serde_json::to_string(&without_cache_markers(
        body.get(key).unwrap_or(&Value::Null),
    ))
    .unwrap()
}

fn history_key(dialect: WireDialect) -> &'static str {
    match dialect {
        WireDialect::OpenAiResponses => "input",
        WireDialect::AnthropicMessages | WireDialect::ChatCompletions => "messages",
        WireDialect::GenerateContent => "contents",
    }
}

fn system_key(dialect: WireDialect) -> Option<&'static str> {
    match dialect {
        WireDialect::AnthropicMessages => Some("system"),
        WireDialect::OpenAiResponses => Some("instructions"),
        WireDialect::ChatCompletions => None,
        WireDialect::GenerateContent => Some("systemInstruction"),
    }
}

#[test]
fn identical_requests_serialize_byte_identically_across_fresh_clients() {
    for route in ROUTES {
        let baseline = serde_json::to_string(&prepare(route, second_turn())).unwrap();
        for attempt in 0..8 {
            let again = serde_json::to_string(&prepare(route, second_turn())).unwrap();
            assert_eq!(
                baseline, again,
                "{}: attempt {attempt} serialized differently",
                route.name
            );
        }
    }
}

#[test]
fn appending_a_turn_keeps_system_tools_and_prior_history_byte_identical() {
    for route in ROUTES {
        let before = prepare(route, first_turn());
        let after = prepare(route, second_turn());
        assert_eq!(
            segment(&before, "tools"),
            segment(&after, "tools"),
            "{}: tools segment moved",
            route.name
        );
        assert!(
            before
                .get("tools")
                .and_then(Value::as_array)
                .is_some_and(|tools| tools.len() == 4),
            "{}: tools missing from body",
            route.name
        );
        if let Some(key) = system_key(route.dialect) {
            assert!(before.get(key).is_some(), "{}: {key} missing", route.name);
            assert_eq!(
                segment(&before, key),
                segment(&after, key),
                "{}: {key} segment moved",
                route.name
            );
        }
        let key = history_key(route.dialect);
        let prior = before[key].as_array().expect("prior history array");
        let next = after[key].as_array().expect("next history array");
        assert!(
            next.len() > prior.len(),
            "{}: history did not grow",
            route.name
        );
        for (index, item) in prior.iter().enumerate() {
            assert_eq!(
                serde_json::to_string(&without_cache_markers(item)).unwrap(),
                serde_json::to_string(&without_cache_markers(&next[index])).unwrap(),
                "{}: {key}[{index}] changed after appending a turn",
                route.name
            );
        }
    }
}
