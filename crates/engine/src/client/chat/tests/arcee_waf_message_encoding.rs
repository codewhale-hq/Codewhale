use super::build_chat_messages_for_request_and_provider;
use codewhale_config::ProviderKind;
use codewhale_models::{MessageRequest, SystemPrompt};
use serde_json::Value;

fn request_with_system(system: &str) -> MessageRequest {
    MessageRequest {
        model: "trinity-large-thinking".to_string(),
        messages: Vec::new(),
        max_tokens: 16,
        system: Some(SystemPrompt::Text(system.to_string())),
        tools: None,
        tool_choice: None,
        metadata: None,
        thinking: None,
        reasoning_effort: None,
        stream: None,
        temperature: None,
        top_p: None,
        safety_check: None,
        title: None,
    }
}

fn decoded_content(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    content
        .as_array()
        .expect("content parts")
        .iter()
        .map(|part| part.get("text").and_then(Value::as_str).expect("text part"))
        .collect()
}

#[test]
fn arcee_splits_waf_trigger_without_changing_decoded_system_prompt() {
    let system = "Run calculations with `python -c 'print(1)'` when a tool is available.";
    let request = request_with_system(system);

    let messages = build_chat_messages_for_request_and_provider(&request, ProviderKind::Arcee);
    let content = &messages[0]["content"];

    assert!(
        content.is_array(),
        "Arcee system content with a WAF trigger should be encoded as text parts"
    );
    assert_eq!(decoded_content(content), system);
    let serialized = serde_json::to_string(&messages).expect("serialize messages");
    assert!(
        !serialized.contains("python -c"),
        "wire JSON should not contain the Cloudflare trigger contiguously: {serialized}"
    );
}

#[test]
fn non_arcee_providers_keep_system_prompt_as_string() {
    let system = "Run calculations with `python -c 'print(1)'` when a tool is available.";
    let request = request_with_system(system);

    let messages = build_chat_messages_for_request_and_provider(&request, ProviderKind::Openai);

    assert_eq!(messages[0]["content"].as_str(), Some(system));
}

#[test]
fn arcee_keeps_non_triggering_system_prompt_as_string() {
    let system = "Use read-only tools to inspect files before reporting results.";
    let request = request_with_system(system);

    let messages = build_chat_messages_for_request_and_provider(&request, ProviderKind::Arcee);

    assert_eq!(messages[0]["content"].as_str(), Some(system));
}
