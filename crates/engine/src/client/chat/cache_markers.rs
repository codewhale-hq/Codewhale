use serde_json::{Value, json};

#[cfg(test)]
use crate::client::wire::MAX_CACHE_BREAKPOINTS;
use crate::client::wire::{cache_route_url, cap_cache_breakpoints, mark_cache_boundary};

fn is_exact_openrouter_host(base_url: &str) -> bool {
    cache_route_url(base_url).is_some_and(|url| {
        url.host_str()
            .is_some_and(|host| host.trim_end_matches('.') == "openrouter.ai")
    })
}

pub(super) fn openrouter_anthropic_cache_route(base_url: &str, model: &str) -> bool {
    is_exact_openrouter_host(base_url)
        && model.trim().to_ascii_lowercase().starts_with("anthropic/")
}

pub(super) fn with_lifetime(
    mut value: Value,
    cache: Option<&codewhale_models::CacheControl>,
    enabled: bool,
) -> Value {
    if enabled && let Some(control) = cache.filter(|control| control.ttl.is_some()) {
        value["cache_control"] = json!(control);
    }
    value
}

pub(super) fn system_message(
    system: Option<&codewhale_models::SystemPrompt>,
    enabled: bool,
) -> Option<Value> {
    let instructions = super::system_to_instructions(system.cloned())?;
    if instructions.trim().is_empty() {
        return None;
    }
    let content = if enabled
        && let Some(codewhale_models::SystemPrompt::Blocks(blocks)) = system
        && blocks
            .iter()
            .any(|b| b.cache_control.as_ref().is_some_and(|c| c.ttl.is_some()))
    {
        Value::Array(
            blocks
                .iter()
                .enumerate()
                .map(|(index, block)| {
                    let separator = if index == 0 { "" } else { "\n\n---\n\n" };
                    with_lifetime(
                        json!({"type":"text","text":format!("{separator}{}",block.text)}),
                        block.cache_control.as_ref(),
                        true,
                    )
                })
                .collect(),
        )
    } else {
        Value::String(instructions)
    };
    Some(json!({"role":"system", "content":content}))
}

pub(super) fn user_content(
    message: &codewhale_models::Message,
    text_parts: &[String],
    images: Vec<Value>,
    files: Vec<Value>,
    enabled: bool,
) -> Option<Value> {
    let content = text_parts.join("\n");
    let has_text = !content.trim().is_empty();
    let lifetimes = enabled && message.content.iter().any(|block| {
        matches!(block, codewhale_models::ContentBlock::Text{cache_control:Some(control), ..} if control.ttl.is_some())
    });
    if images.is_empty() && files.is_empty() && !lifetimes {
        return has_text.then_some(Value::String(content));
    }
    let mut parts = Vec::new();
    if has_text && lifetimes {
        let markers = message.content.iter().filter_map(|block| match block {
            codewhale_models::ContentBlock::Text { cache_control, .. } => {
                Some(cache_control.as_ref())
            }
            _ => None,
        });
        for (index, (text, marker)) in text_parts.iter().zip(markers).enumerate() {
            let separator = if index == 0 { "" } else { "\n" };
            parts.push(with_lifetime(
                json!({"type":"text","text":format!("{separator}{text}")}),
                marker,
                true,
            ));
        }
    } else if has_text {
        parts.push(json!({"type":"text","text":content}));
    }
    parts.extend(images);
    parts.extend(files);
    (!parts.is_empty()).then_some(Value::Array(parts))
}

fn mark_message_last_block(message: &mut Value) -> bool {
    let Some(object) = message.as_object_mut() else {
        return false;
    };
    match object.get_mut("content") {
        Some(Value::String(text)) => {
            if text.is_empty() {
                return false;
            }
            let text = std::mem::take(text);
            object.insert(
                "content".into(),
                json!([{
                    "type": "text",
                    "text": text,
                    "cache_control": { "type": "ephemeral" },
                }]),
            );
            true
        }
        Some(Value::Array(blocks)) => blocks.last_mut().is_some_and(mark_cache_boundary),
        _ => false,
    }
}

pub(super) fn apply_openrouter_cache_markers(body: &mut Value, base_url: &str, model: &str) {
    if !openrouter_anthropic_cache_route(base_url, model) {
        return;
    }
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    if let Some(system) = messages
        .iter_mut()
        .find(|message| message.get("role").and_then(Value::as_str) == Some("system"))
    {
        mark_message_last_block(system);
    }
    let mut boundaries = 0;
    for message in messages.iter_mut().rev() {
        if boundaries == 2 {
            break;
        }
        let role = message.get("role").and_then(Value::as_str);
        if matches!(role, Some("user" | "tool")) && mark_message_last_block(message) {
            boundaries += 1;
        }
    }
    cap_cache_breakpoints(body, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_config::ProviderKind;
    use codewhale_models::{ContentBlock, Message, MessageRequest, Role, SystemPrompt, Tool};

    fn request(messages: Vec<Message>) -> MessageRequest {
        MessageRequest {
            model: "anthropic/claude-sonnet-4-6".to_string(),
            messages,
            max_tokens: 256,
            system: Some(SystemPrompt::Text("system prompt".to_string())),
            tools: Some(vec![Tool {
                tool_type: None,
                name: "read".to_string(),
                description: "Read a file".to_string(),
                input_schema: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
                allowed_callers: None,
                defer_loading: None,
                input_examples: None,
                strict: None,
                cache_control: None,
            }]),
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

    fn tool_pair() -> Vec<Message> {
        vec![
            text(Role::User, "first"),
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::ToolUse {
                    execution_id: None,
                    id: "call_1".to_string(),
                    name: "read".to_string(),
                    input: json!({"path": "README.md"}),
                    caller: None,
                    thought_signature: None,
                }],
            },
            Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    execution: None,
                    execution_id: None,
                    tool_use_id: "call_1".to_string(),
                    content: "file content".to_string(),
                    is_error: Some(false),
                    content_blocks: None,
                }],
            },
            text(Role::User, "last"),
        ]
    }

    fn wire_body(
        provider: ProviderKind,
        base_url: &str,
        model: &str,
        messages: Vec<Message>,
    ) -> Value {
        let mut request = request(messages);
        request.model = model.to_string();
        super::super::build_chat_wire_body(&request, provider, base_url, true, None)
            .expect("chat wire body")
            .body
    }

    fn marked_messages(body: &Value) -> Vec<usize> {
        body["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .enumerate()
            .filter_map(|(index, message)| {
                message["content"]
                    .as_array()
                    .is_some_and(|blocks| {
                        blocks
                            .iter()
                            .any(|block| block.get("cache_control").is_some())
                    })
                    .then_some(index)
            })
            .collect()
    }

    #[test]
    fn openrouter_markers_keep_caller_metadata_and_share_capacity_with_tools() {
        let marker = json!({"type":"ephemeral","ttl":"1h"});
        let mut body = json!({
            "tools":[{"name":"eager","cache_control":marker},{"name":"deferred","cache_control":marker}],
            "messages":[
                {"role":"system","content":[{"type":"text","text":"shared","cache_control":marker}]},
                {"role":"user","content":"first"},
                {"role":"assistant","content":"answer"},
                {"role":"user","content":"next"}
            ]
        });
        for endpoint in [
            "https://user@openrouter.ai/v1",
            "http://openrouter.ai/v1",
            "https://openrouter.ai:8443/v1",
        ] {
            let mut custom = body.clone();
            apply_openrouter_cache_markers(&mut custom, endpoint, "anthropic/claude-sonnet-4-6");
            assert_eq!(custom, body, "{endpoint}");
        }
        apply_openrouter_cache_markers(
            &mut body,
            "HTTPS://OPENROUTER.AI:443/api/v1",
            "anthropic/claude-sonnet-4-6",
        );
        assert!(body["tools"][0].get("cache_control").is_none());
        assert_eq!(body["tools"][1]["cache_control"], marker);
        assert_eq!(body["messages"][0]["content"][0]["cache_control"], marker);
        for i in [1, 3] {
            assert_eq!(
                body["messages"][i]["content"][0]["cache_control"]["type"],
                "ephemeral"
            );
        }
    }

    #[test]
    fn openrouter_anthropic_marks_system_and_last_two_user_or_tool_boundaries() {
        let body = wire_body(
            ProviderKind::Openrouter,
            "https://openrouter.ai/api/v1",
            "anthropic/claude-sonnet-4-6",
            tool_pair(),
        );
        let messages = body["messages"].as_array().expect("messages");
        assert_eq!(
            messages
                .iter()
                .map(|message| message["role"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["system", "user", "assistant", "tool", "user"]
        );
        assert_eq!(marked_messages(&body), [0, 3, 4]);
        assert!(
            body.pointer("/messages/0/content/0/cache_control")
                .is_some()
        );
        assert!(
            body.pointer("/messages/3/content/0/cache_control")
                .is_some()
        );
        assert_eq!(
            body.pointer("/messages/4/content/0/text")
                .and_then(Value::as_str),
            Some("last")
        );
        assert!(
            body.pointer("/messages/1/content/0/cache_control")
                .is_none()
        );
        assert!(body.pointer("/tools/0/cache_control").is_none());

        let mut serialized = String::new();
        for message in messages {
            if let Some(blocks) = message["content"].as_array() {
                for block in blocks {
                    if block.get("cache_control").is_some() {
                        assert_eq!(block["type"], "text");
                        assert_eq!(block["cache_control"]["type"], "ephemeral");
                        serialized.push_str(block["text"].as_str().unwrap_or(""));
                    }
                }
            }
        }
        assert!(serialized.contains("system prompt"));
        assert!(serialized.contains("file content"));
        assert!(serialized.contains("last"));

        let custom_provider = wire_body(
            ProviderKind::Custom,
            "https://openrouter.ai/api/v1",
            "anthropic/claude-sonnet-4-6",
            tool_pair(),
        );
        assert_eq!(marked_messages(&custom_provider), [0, 3, 4]);
    }

    #[test]
    fn openrouter_non_anthropic_and_custom_hosts_stay_unchanged() {
        for (provider, base_url, model) in [
            (
                ProviderKind::Openrouter,
                "https://openrouter.ai/api/v1",
                "deepseek/deepseek-v4.1-flash",
            ),
            (
                ProviderKind::Openrouter,
                "https://proxy.example.com/v1",
                "anthropic/claude-sonnet-4-6",
            ),
            (
                ProviderKind::Openrouter,
                "https://openrouter.ai.example.com/v1",
                "anthropic/claude-sonnet-4-6",
            ),
            (
                ProviderKind::Deepseek,
                "https://api.deepseek.com",
                "anthropic/claude-sonnet-4-6",
            ),
        ] {
            let body = wire_body(provider, base_url, model, tool_pair());
            assert!(
                !serde_json::to_string(&body)
                    .expect("serialize")
                    .contains("cache_control"),
                "{provider:?} {base_url} {model}: {body}"
            );
            assert!(
                body.pointer("/messages/0/content").and_then(Value::as_str)
                    == Some("system prompt"),
                "{provider:?} {base_url} {model}: {body}"
            );
        }
    }

    #[test]
    fn openrouter_markers_stay_within_the_shared_four_marker_limit() {
        let mut body = json!({
            "messages": [
                { "role": "system", "content": [{ "type": "text", "text": "sys", "cache_control": { "type": "ephemeral" } }] },
                { "role": "user", "content": [{ "type": "text", "text": "u1", "cache_control": { "type": "ephemeral" } }] },
                { "role": "assistant", "content": "a1" },
                { "role": "user", "content": [{ "type": "text", "text": "u2", "cache_control": { "type": "ephemeral" } }] },
                { "role": "assistant", "content": "a2" },
                { "role": "user", "content": [{ "type": "text", "text": "u3", "cache_control": { "type": "ephemeral" } }] },
                { "role": "assistant", "content": "a3" },
                { "role": "user", "content": [{ "type": "text", "text": "u4", "cache_control": { "type": "ephemeral" } }] },
            ],
        });
        apply_openrouter_cache_markers(
            &mut body,
            "https://openrouter.ai/api/v1",
            "anthropic/claude-sonnet-4-6",
        );
        let count = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|message| message["content"].as_array())
            .flat_map(|blocks| blocks.iter())
            .filter(|block| block.get("cache_control").is_some())
            .count();
        assert_eq!(count, MAX_CACHE_BREAKPOINTS, "{body}");
        assert!(
            body.pointer("/messages/7/content/0/cache_control")
                .is_some()
        );
        assert!(
            body.pointer("/messages/0/content/0/cache_control")
                .is_none()
        );
    }
}
