use std::collections::HashMap;

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};

use codewhale_models::{
    ContentBlock, ContentBlockStart, Delta, MessageDelta, MessageRequest, MessageResponse, Role,
    StreamEvent, SystemPrompt, Usage,
};
use codewhale_runtime::logging;

use super::CodewhaleClient;
use super::wire::{
    extract_sse_data_value, from_api_tool_name, next_sse_line, push_sse_event_data,
    to_api_tool_name,
};
use crate::llm_client::{LlmError, StreamEventBox};

const GEMINI_REJECTED_SCHEMA_KEYS: &[&str] = &["$schema", "additionalProperties"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NativeThinking {
    Level(&'static str),
    Disabled,
}

pub fn build_generate_content_body(request: &MessageRequest) -> Value {
    let thinking = native_thinking_for(&request.model, request.reasoning_effort.as_deref())
        .ok()
        .flatten();
    build_generate_content_body_with_thinking(request, thinking).0
}

pub(super) fn generate_content_wire_body(request: &MessageRequest) -> Result<(Value, Vec<String>)> {
    let thinking = native_thinking_for(&request.model, request.reasoning_effort.as_deref())
        .map_err(anyhow::Error::msg)?;
    Ok(build_generate_content_body_with_thinking(request, thinking))
}

fn build_generate_content_body_with_thinking(
    request: &MessageRequest,
    thinking: Option<NativeThinking>,
) -> (Value, Vec<String>) {
    let mut body = Map::new();

    if let Some(system) = system_instruction(request.system.as_ref()) {
        body.insert("systemInstruction".into(), system);
    }

    body.insert("contents".into(), Value::Array(contents(request)));

    let (declarations, omitted) = function_declarations(request);
    if !declarations.is_empty() {
        body.insert(
            "tools".into(),
            json!([{ "functionDeclarations": declarations }]),
        );
        if let Some(config) = request.tool_choice.as_ref().and_then(tool_config) {
            body.insert("toolConfig".into(), config);
        }
    }

    let mut generation = Map::new();
    if request.max_tokens > 0 {
        generation.insert("maxOutputTokens".into(), json!(request.max_tokens));
    }
    if let Some(thinking) = thinking {
        let config = match thinking {
            NativeThinking::Level(level) => json!({ "thinkingLevel": level }),
            NativeThinking::Disabled => json!({ "thinkingBudget": 0 }),
        };
        generation.insert("thinkingConfig".into(), config);
    }
    if let Some(temperature) = request.temperature {
        generation.insert("temperature".into(), json!(temperature));
    }
    if let Some(top_p) = request.top_p {
        generation.insert("topP".into(), json!(top_p));
    }
    if !generation.is_empty() {
        body.insert("generationConfig".into(), Value::Object(generation));
    }

    (Value::Object(body), omitted)
}

fn resolve_native_model(model: &str) -> String {
    codewhale_config::route::resolve_model(codewhale_config::ProviderKind::Google, model, None)
        .ok()
        .filter(|resolved| !resolved.is_auto)
        .map_or_else(
            || {
                let trimmed = model.trim().trim_start_matches("models/");
                trimmed
                    .strip_prefix("google/")
                    .unwrap_or(trimmed)
                    .to_string()
            },
            |resolved| resolved.wire_id,
        )
}

fn thinking_level_token(
    effort: crate::reasoning_preference::ReasoningEffort,
) -> Option<&'static str> {
    use crate::reasoning_preference::ReasoningEffort as Effort;
    match effort {
        Effort::Minimal => Some("minimal"),
        Effort::Low => Some("low"),
        Effort::Medium => Some("medium"),
        Effort::High => Some("high"),
        Effort::XHigh => Some("xhigh"),
        _ => None,
    }
}

fn supported_thinking_levels(
    wire_model: &str,
) -> Option<Vec<crate::reasoning_preference::ReasoningEffort>> {
    use crate::reasoning_preference::ReasoningEffort as Effort;
    let offering = crate::provider_lake::bundled_catalog_offering_for_model(
        codewhale_config::ProviderKind::Google,
        wire_model,
    )?;
    let values = offering
        .reasoning_options
        .iter()
        .find(|option| {
            option
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.eq_ignore_ascii_case("effort"))
        })?
        .get("values")?
        .as_array()?;
    let levels: Vec<Effort> = values
        .iter()
        .filter_map(Value::as_str)
        .filter_map(Effort::from_catalog_token)
        .filter(|effort| thinking_level_token(*effort).is_some())
        .collect();
    (!levels.is_empty()).then_some(levels)
}

fn default_thinking_levels(
    wire_model: &str,
) -> Option<Vec<crate::reasoning_preference::ReasoningEffort>> {
    use crate::reasoning_preference::ReasoningEffort as Effort;
    let lower = wire_model
        .trim_start_matches("models/")
        .to_ascii_lowercase();
    (lower.starts_with("gemini-3") || lower.starts_with("gemini-4"))
        .then(|| vec![Effort::Low, Effort::Medium, Effort::High])
}

fn select_thinking_level(
    effort: crate::reasoning_preference::ReasoningEffort,
    available: &[crate::reasoning_preference::ReasoningEffort],
) -> Option<&'static str> {
    use crate::reasoning_preference::ReasoningEffort as Effort;
    let chosen = if available.contains(&effort) {
        effort
    } else {
        let aliased = match effort {
            Effort::Minimal if available.contains(&Effort::Low) => Effort::Low,
            Effort::Max | Effort::Ultra if available.contains(&Effort::XHigh) => Effort::XHigh,
            other => other,
        };
        if available.contains(&aliased) {
            aliased
        } else if available.contains(&Effort::High) {
            Effort::High
        } else {
            effort.nearest_in(available).unwrap_or(Effort::High)
        }
    };
    thinking_level_token(chosen)
}

pub(super) fn native_thinking_for(
    model: &str,
    effort: Option<&str>,
) -> Result<Option<NativeThinking>, String> {
    use crate::reasoning_preference::ReasoningEffort as Effort;
    let Some(raw) = effort.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let normalized = raw.to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "auto" | "automatic" | "adaptive" | "default"
    ) {
        return Ok(None);
    }
    let wire_model = resolve_native_model(model);
    if matches!(normalized.as_str(), "off" | "disabled" | "none" | "false") {
        if codewhale_models::model_can_disable_thinking(&wire_model) {
            return Ok(Some(NativeThinking::Disabled));
        }
        return Err(format!(
            "Gemini model `{model}` cannot disable thinking on the GenerateContent route; choose a supported thinking level or Auto"
        ));
    }
    let Some(effort) = Effort::from_catalog_token(&normalized) else {
        return Err(format!(
            "Gemini model `{model}` does not support reasoning effort `{raw}` on the GenerateContent route"
        ));
    };
    if matches!(effort, Effort::Auto) {
        return Ok(None);
    }
    if matches!(effort, Effort::Off) {
        if codewhale_models::model_can_disable_thinking(&wire_model) {
            return Ok(Some(NativeThinking::Disabled));
        }
        return Err(format!(
            "Gemini model `{model}` cannot disable thinking on the GenerateContent route; choose a supported thinking level or Auto"
        ));
    }
    let levels =
        supported_thinking_levels(&wire_model).or_else(|| default_thinking_levels(&wire_model));
    let Some(levels) = levels else {
        return Err(format!(
            "Gemini model `{model}` does not publish thinking levels on the GenerateContent route; use Auto or a supported Gemini 3/4 model"
        ));
    };
    select_thinking_level(effort, &levels)
        .map(|level| Some(NativeThinking::Level(level)))
        .ok_or_else(|| {
            format!(
                "Gemini model `{model}` publishes no supported native thinking level for `{raw}`"
            )
        })
}

fn system_instruction(system: Option<&SystemPrompt>) -> Option<Value> {
    let parts: Vec<Value> = match system? {
        SystemPrompt::Text(text) => vec![text.clone()],
        SystemPrompt::Blocks(blocks) => blocks.iter().map(|block| block.text.clone()).collect(),
    }
    .into_iter()
    .filter(|text| !text.is_empty())
    .map(|text| json!({ "text": text }))
    .collect();
    (!parts.is_empty()).then(|| json!({ "parts": parts }))
}

fn gemini_role(role: &Role) -> &'static str {
    match role {
        Role::Assistant | Role::InterruptedAssistant => "model",
        Role::User
        | Role::System
        | Role::Developer
        | Role::LatestReminder
        | Role::Unrecognized(_) => "user",
    }
}

fn contents(request: &MessageRequest) -> Vec<Value> {
    let tool_names: HashMap<&str, &str> = request
        .messages
        .iter()
        .flat_map(|message| message.content.iter())
        .filter_map(|block| match block {
            ContentBlock::ToolUse { id, name, .. } => Some((id.as_str(), name.as_str())),
            _ => None,
        })
        .collect();

    let mut turns: Vec<(&'static str, Vec<Value>)> = Vec::new();
    for message in &request.messages {
        let role = gemini_role(&message.role);
        let mut parts: Vec<Value> = message
            .content
            .iter()
            .flat_map(|block| block_parts(block, &tool_names))
            .collect();
        if message.role == Role::InterruptedAssistant
            && let Some(text) = parts.iter_mut().find_map(|part| part.get_mut("text"))
        {
            let existing = text.as_str().unwrap_or_default();
            *text = json!(format!(
                "{}{existing}",
                codewhale_models::INTERRUPTED_ASSISTANT_CONTEXT_PREFIX
            ));
        }
        if parts.is_empty() {
            continue;
        }
        match turns.last_mut() {
            Some((last_role, last_parts)) if *last_role == role => last_parts.append(&mut parts),
            _ => turns.push((role, parts)),
        }
    }

    turns
        .into_iter()
        .map(|(role, parts)| json!({ "role": role, "parts": parts }))
        .collect()
}

fn block_parts(block: &ContentBlock, tool_names: &HashMap<&str, &str>) -> Vec<Value> {
    match block {
        ContentBlock::Text { text, .. } if !text.is_empty() => vec![json!({ "text": text })],
        ContentBlock::ImageUrl { image_url } => vec![image_part(&image_url.url)],
        ContentBlock::ToolUse {
            name,
            input,
            thought_signature,
            ..
        } => {
            let mut part = json!({
                "functionCall": { "name": to_api_tool_name(name), "args": function_args(input) }
            });
            if let Some(signature) = thought_signature.as_deref().filter(|s| !s.is_empty()) {
                part["thoughtSignature"] = json!(signature);
            }
            vec![part]
        }
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
            content_blocks,
            ..
        } => {
            let name = tool_names
                .get(tool_use_id.as_str())
                .copied()
                .unwrap_or(tool_use_id.as_str());
            let (image, omitted) =
                crate::image_attach::provider_tool_result_image_refs(content_blocks.as_deref());
            let content =
                codewhale_models::image_window::tool_result_text_with_omission(content, omitted);
            let mut response = json!({ "content": content });
            if *is_error == Some(true) {
                response["is_error"] = json!(true);
            }
            let mut parts = vec![json!({
                "functionResponse": { "name": to_api_tool_name(name), "response": response }
            })];
            if let Some((mime_type, data)) = image {
                parts.push(json!({ "inlineData": { "mimeType": mime_type, "data": data } }));
            }
            parts
        }
        _ => Vec::new(),
    }
}

fn function_args(input: &Value) -> Value {
    if input.is_object() {
        input.clone()
    } else {
        json!({})
    }
}

fn image_part(url: &str) -> Value {
    if let Some((mime_type, data)) = codewhale_models::image_window::parse_data_url(url) {
        return json!({ "inlineData": { "mimeType": mime_type, "data": data } });
    }
    json!({ "text": format!("[unsupported image reference: {url}]") })
}

fn function_declarations(request: &MessageRequest) -> (Vec<Value>, Vec<String>) {
    let mut omitted = Vec::new();
    let declarations = request
        .tools
        .iter()
        .flatten()
        .filter_map(|tool| {
            if !is_gemini_function_tool(tool) {
                omitted.push(to_api_tool_name(&tool.name));
                return None;
            }
            let mut parameters = tool.input_schema.clone();
            strip_rejected_schema_keys(&mut parameters);
            let mut declaration = json!({
                "name": to_api_tool_name(&tool.name),
                "description": tool.description,
            });
            if parameters
                .as_object()
                .is_some_and(|object| !object.is_empty())
            {
                declaration["parameters"] = parameters;
            }
            Some(declaration)
        })
        .collect();
    (declarations, omitted)
}

fn is_gemini_function_tool(tool: &codewhale_models::Tool) -> bool {
    match tool.tool_type.as_deref() {
        None | Some("function") => true,
        Some(kind) => match tool.name.as_str() {
            "tool_search" => kind.starts_with("tool_search_"),
            "execute_tools" => kind.starts_with("execute_tools_"),
            "code_execution" => kind.starts_with("code_execution_"),
            _ => false,
        },
    }
}

fn strip_rejected_schema_keys(schema: &mut Value) {
    match schema {
        Value::Object(object) => {
            for key in GEMINI_REJECTED_SCHEMA_KEYS {
                object.remove(*key);
            }
            for (key, child) in object.iter_mut() {
                if key == "properties"
                    && let Some(properties) = child.as_object_mut()
                {
                    properties.values_mut().for_each(strip_rejected_schema_keys);
                } else {
                    strip_rejected_schema_keys(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(strip_rejected_schema_keys),
        _ => {}
    }
}

fn tool_config(tool_choice: &Value) -> Option<Value> {
    if let Some(name) = codewhale_models::tool_projection::forced_tool_name(tool_choice) {
        return Some(json!({
            "functionCallingConfig": {
                "mode": "ANY",
                "allowedFunctionNames": [to_api_tool_name(name)],
            }
        }));
    }
    let choice = tool_choice
        .as_str()
        .or_else(|| tool_choice.get("type").and_then(Value::as_str))?;
    let mode = match choice {
        "auto" => "AUTO",
        "none" => "NONE",
        "any" | "required" => "ANY",
        _ => return None,
    };
    Some(json!({ "functionCallingConfig": { "mode": mode } }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenBlock {
    Text(u32),
    Thinking(u32),
}

#[derive(Debug)]
pub struct GeminiStreamDecoder {
    model: String,
    started: bool,
    next_index: u32,
    open: Option<OpenBlock>,
    response_id: Option<String>,
    stream_nonce: String,
    tool_calls: u32,
    finished: bool,
    stopped: bool,
}

impl GeminiStreamDecoder {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            started: false,
            next_index: 0,
            open: None,
            response_id: None,
            stream_nonce: uuid::Uuid::new_v4().simple().to_string(),
            tool_calls: 0,
            finished: false,
            stopped: false,
        }
    }

    pub fn decode(&mut self, chunk: &Value) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if self.stopped {
            return events;
        }
        if !self.started {
            self.started = true;
            self.response_id = chunk
                .get("responseId")
                .and_then(Value::as_str)
                .map(str::to_string);
            let model = chunk
                .get("modelVersion")
                .and_then(Value::as_str)
                .unwrap_or(&self.model)
                .to_string();
            events.push(StreamEvent::MessageStart {
                message: MessageResponse {
                    tool_projection_warning: None,
                    id: self.response_id.clone().unwrap_or_default(),
                    r#type: "message".to_string(),
                    role: "assistant".to_string(),
                    content: Vec::new(),
                    model,
                    stop_reason: None,
                    stop_sequence: None,
                    container: None,
                    usage: Usage::default(),
                    title: None,
                    stop_details: None,
                    refusal: None,
                },
            });
        }

        let candidate = chunk
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|candidates| candidates.first());

        if let Some(parts) = candidate
            .and_then(|candidate| candidate.pointer("/content/parts"))
            .and_then(Value::as_array)
        {
            for part in parts {
                self.decode_part(part, &mut events);
            }
        }

        let usage = chunk.get("usageMetadata").map(gemini_usage);
        let finish = candidate
            .and_then(|candidate| candidate.get("finishReason"))
            .and_then(Value::as_str)
            .filter(|reason| !reason.is_empty());
        let blocked = chunk
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
            .filter(|reason| !reason.is_empty());

        if let Some(reason) = finish.or(blocked) {
            self.close_open(&mut events);
            let stop_reason = map_finish_reason(reason, self.tool_calls > 0);
            let refusal = codewhale_models::is_refusal_stop_reason(Some(&stop_reason)).then(|| {
                candidate
                    .and_then(|candidate| candidate.get("finishMessage"))
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("Gemini stopped: {reason}"), str::to_string)
            });
            self.finished = true;
            events.push(StreamEvent::MessageDelta {
                delta: MessageDelta {
                    stop_reason: Some(stop_reason),
                    stop_sequence: None,
                    title: None,
                    stop_details: None,
                    refusal,
                },
                usage,
            });
        } else if let Some(usage) = usage {
            events.push(StreamEvent::MessageDelta {
                delta: MessageDelta::default(),
                usage: Some(usage),
            });
        }

        events
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if self.stopped {
            return events;
        }
        self.stopped = true;
        self.close_open(&mut events);
        events.push(StreamEvent::MessageStop);
        events
    }

    pub fn saw_finish_reason(&self) -> bool {
        self.finished
    }

    fn decode_part(&mut self, part: &Value, events: &mut Vec<StreamEvent>) {
        if let Some(call) = part.get("functionCall") {
            self.close_open(events);
            let index = self.next_index;
            self.next_index += 1;
            self.tool_calls += 1;
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map_or_else(|| self.generated_call_id(), str::to_string);
            let name = from_api_tool_name(call.get("name").and_then(Value::as_str).unwrap_or(""));
            let args = call
                .get("args")
                .filter(|args| args.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            let thought_signature = part
                .get("thoughtSignature")
                .and_then(Value::as_str)
                .filter(|signature| !signature.is_empty())
                .map(str::to_string);
            events.push(StreamEvent::ContentBlockStart {
                index,
                content_block: ContentBlockStart::ToolUse {
                    id,
                    name,
                    input: json!({}),
                    caller: None,
                    thought_signature,
                },
            });
            events.push(StreamEvent::ContentBlockDelta {
                index,
                delta: Delta::InputJsonDelta {
                    partial_json: args.to_string(),
                },
            });
            events.push(StreamEvent::ContentBlockStop { index });
            return;
        }

        let Some(text) = part.get("text").and_then(Value::as_str) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let thought = part.get("thought").and_then(Value::as_bool) == Some(true);
        let index = match (self.open, thought) {
            (Some(OpenBlock::Thinking(index)), true) | (Some(OpenBlock::Text(index)), false) => {
                index
            }
            _ => {
                self.close_open(events);
                let index = self.next_index;
                self.next_index += 1;
                let (open, content_block) = if thought {
                    (
                        OpenBlock::Thinking(index),
                        ContentBlockStart::Thinking {
                            thinking: String::new(),
                        },
                    )
                } else {
                    (
                        OpenBlock::Text(index),
                        ContentBlockStart::Text {
                            text: String::new(),
                        },
                    )
                };
                self.open = Some(open);
                events.push(StreamEvent::ContentBlockStart {
                    index,
                    content_block,
                });
                index
            }
        };
        let delta = if thought {
            Delta::ThinkingDelta {
                thinking: text.to_string(),
            }
        } else {
            Delta::TextDelta {
                text: text.to_string(),
            }
        };
        events.push(StreamEvent::ContentBlockDelta { index, delta });
    }

    fn generated_call_id(&self) -> String {
        match self.response_id.as_deref() {
            Some(response_id) => format!("gemini_{response_id}_{}", self.tool_calls),
            None => format!("gemini_{}_{}", self.stream_nonce, self.tool_calls),
        }
    }

    fn close_open(&mut self, events: &mut Vec<StreamEvent>) {
        if let Some(OpenBlock::Text(index) | OpenBlock::Thinking(index)) = self.open.take() {
            events.push(StreamEvent::ContentBlockStop { index });
        }
    }
}

fn gemini_usage(metadata: &Value) -> Usage {
    let count = |key: &str| {
        metadata
            .get(key)
            .and_then(Value::as_u64)
            .map(|value| u32::try_from(value).unwrap_or(u32::MAX))
    };
    let prompt = count("promptTokenCount").unwrap_or(0);
    let candidates = count("candidatesTokenCount").unwrap_or(0);
    let thoughts = count("thoughtsTokenCount");
    let cached = count("cachedContentTokenCount");
    Usage {
        input_tokens: prompt,
        output_tokens: candidates.saturating_add(thoughts.unwrap_or(0)),
        prompt_cache_hit_tokens: cached,
        prompt_cache_miss_tokens: cached.map(|cached| prompt.saturating_sub(cached)),
        reasoning_tokens: thoughts,
        ..Usage::default()
    }
}

fn map_finish_reason(reason: &str, saw_tool_call: bool) -> String {
    match reason {
        "STOP" if saw_tool_call => "tool_calls".to_string(),
        "STOP" => "stop".to_string(),
        "MAX_TOKENS" => "length".to_string(),
        "SAFETY"
        | "RECITATION"
        | "BLOCKLIST"
        | "PROHIBITED_CONTENT"
        | "SPII"
        | "IMAGE_SAFETY"
        | "IMAGE_PROHIBITED_CONTENT"
        | "IMAGE_RECITATION" => "content_filter".to_string(),
        other => format!("incomplete:{}", other.to_ascii_lowercase()),
    }
}

pub fn map_gemini_error(status: u16, body: &str) -> LlmError {
    let error = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| value.get("error").cloned());
    let google_status = error
        .as_ref()
        .and_then(|error| error.get("status"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let message = error
        .as_ref()
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .unwrap_or(body);
    let invalid_key = body.contains("API_KEY_INVALID")
        || message.to_ascii_lowercase().contains("api key not valid");
    if invalid_key || google_status == "UNAUTHENTICATED" {
        return LlmError::authentication_error(message);
    }
    if google_status == "RESOURCE_EXHAUSTED" && status != 429 {
        return LlmError::from_http_response(429, body);
    }
    LlmError::from_http_response(status, body)
}

pub fn gemini_generate_content_url(base_url: &str, model: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let base = base.strip_suffix("/models").unwrap_or(base);
    let model = model.trim();
    let model = model.strip_prefix("models/").unwrap_or(model);
    format!("{base}/models/{model}:streamGenerateContent?alt=sse")
}

impl CodewhaleClient {
    pub(super) async fn open_gemini_stream_response(
        &self,
        url: &str,
        body: &Value,
    ) -> Result<reqwest::Response> {
        let request_body = serde_json::to_vec(body)
            .context("Failed to serialize Gemini Generate Content request")?;
        self.send_stream_open_with_retry(|policy| {
            super::stream_entry::client_for_policy(
                &self.http_client,
                self.http1_fallback_client(),
                policy,
            )
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header("Accept", "text/event-stream")
            .body(request_body.clone())
        })
        .await
        .context("Gemini Generate Content API request failed")
    }

    pub(super) async fn handle_gemini_stream(
        &self,
        prepared: &super::PreparedOutboundRequest,
    ) -> Result<StreamEventBox> {
        let response = self
            .open_gemini_stream_response(&prepared.endpoint.url, &prepared.body)
            .await?;

        let stream_idle_timeout = self.stream_idle_timeout;
        let first_byte = super::stream_entry::first_byte_timeout(stream_idle_timeout);
        let provider_label = self.api_provider.provider().display_name();
        let wire_model = prepared.wire_model.clone();
        let byte_stream = response.bytes_stream();

        let stream = async_stream::stream! {
            use futures_util::StreamExt;

            let mut decoder = GeminiStreamDecoder::new(wire_model);
            let mut buffer: Vec<u8> = Vec::new();
            let mut event_data = String::new();
            let stream_start = std::time::Instant::now();
            let mut last_chunk_at = std::time::Instant::now();
            let mut bytes_received: usize = 0;
            let mut ended = false;
            tokio::pin!(byte_stream);

            loop {
                if !ended {
                    let wait = super::stream_entry::next_chunk_timeout(
                        stream_idle_timeout,
                        first_byte,
                        bytes_received,
                    );
                    match tokio::time::timeout(wait, byte_stream.next()).await {
                        Ok(Some(Ok(chunk))) => {
                            bytes_received += chunk.len();
                            last_chunk_at = std::time::Instant::now();
                            buffer.extend_from_slice(&chunk);
                        }
                        Ok(Some(Err(e))) => {
                            yield Err(anyhow::anyhow!("Stream read error: {e}"));
                            return;
                        }
                        Ok(None) => ended = true,
                        Err(_) => {
                            yield Err(anyhow::anyhow!(super::stream_entry::body_timeout_message(
                                wait,
                                bytes_received,
                                stream_start.elapsed(),
                                last_chunk_at.elapsed(),
                                provider_label,
                            )));
                            return;
                        }
                    }
                }

                loop {
                    let data = match next_sse_line(&mut buffer, ended) {
                        Ok(Some(line)) if line.is_empty() => std::mem::take(&mut event_data),
                        Ok(Some(line)) => {
                            if let Some(value) = extract_sse_data_value(&line)
                                && let Err(err) = push_sse_event_data(&mut event_data, value)
                            {
                                yield Err(anyhow::anyhow!("{err}"));
                                return;
                            }
                            continue;
                        }
                        Ok(None) if ended && !event_data.is_empty() => {
                            std::mem::take(&mut event_data)
                        }
                        Ok(None) => break,
                        Err(err) => {
                            yield Err(anyhow::anyhow!("{err}"));
                            return;
                        }
                    };
                    let trimmed = data.trim();
                    if trimmed.is_empty() || trimmed == "[DONE]" {
                        continue;
                    }

                    match serde_json::from_str::<Value>(trimmed) {
                        Ok(chunk) => {
                            if chunk.get("error").is_some() {
                                let status = chunk
                                    .pointer("/error/code")
                                    .and_then(Value::as_u64)
                                    .and_then(|code| u16::try_from(code).ok())
                                    .unwrap_or(500);
                                yield Err(anyhow::Error::new(map_gemini_error(status, trimmed)));
                                return;
                            }
                            for event in decoder.decode(&chunk) {
                                yield Ok(event);
                            }
                        }
                        Err(_) if decoder.next_index != 0 => {
                            yield Err(LlmError::ParseError(
                                "Invalid JSON in a Gemini Generate Content stream event".into(),
                            ).into());
                            return;
                        }
                        Err(e) => {
                            logging::warn(format!("Failed to parse Gemini SSE chunk: {e}"));
                        }
                    }
                }

                if ended {
                    break;
                }
            }

            if !decoder.saw_finish_reason() {
                yield Err(anyhow::anyhow!(
                    "Gemini Generate Content stream closed before finishReason"
                ));
                return;
            }
            for event in decoder.finish() {
                yield Ok(event);
            }
        };

        Ok(Box::pin(stream))
    }

    pub(super) async fn handle_gemini_message(
        &self,
        prepared: &super::PreparedOutboundRequest,
    ) -> Result<MessageResponse> {
        let budget = super::non_streaming_request_envelope();
        crate::llm_client::rate_limit::active_timeout_total(
            budget,
            self.fold_gemini_message(prepared),
        )
        .await
        .map_err(|_| {
            let error = LlmError::Timeout(budget);
            if !self.isolated_request_state {
                codewhale_runtime::retry_status::failed(error.to_string());
            }
            error
        })?
    }

    async fn fold_gemini_message(
        &self,
        prepared: &super::PreparedOutboundRequest,
    ) -> Result<MessageResponse> {
        use futures_util::StreamExt;

        let mut stream = self.handle_gemini_stream(prepared).await?;
        let mut response = MessageResponse {
            tool_projection_warning: None,
            id: String::new(),
            r#type: "message".to_string(),
            role: "assistant".to_string(),
            content: Vec::new(),
            model: prepared.wire_model.clone(),
            stop_reason: None,
            stop_sequence: None,
            container: None,
            usage: Usage::default(),
            title: None,
            stop_details: None,
            refusal: None,
        };
        let mut tool_args: Vec<String> = Vec::new();

        while let Some(event) = stream.next().await {
            match event? {
                StreamEvent::MessageStart { message } => {
                    response.id = message.id;
                    response.model = message.model;
                    response.usage = message.usage;
                }
                StreamEvent::ContentBlockStart { content_block, .. } => {
                    let block = match content_block {
                        ContentBlockStart::Text { text } => ContentBlock::Text {
                            text,
                            cache_control: None,
                        },
                        ContentBlockStart::Thinking { thinking } => ContentBlock::Thinking {
                            thinking,
                            signature: None,
                            state: None,
                            redacted_data: None,
                        },
                        ContentBlockStart::RedactedThinking { .. }
                        | ContentBlockStart::ServerToolUse { .. }
                        | ContentBlockStart::WebSearchToolResult { .. }
                        | ContentBlockStart::WebFetchToolResult { .. }
                        | ContentBlockStart::WebSearchCall { .. }
                        | ContentBlockStart::ServerToolCalls { .. } => continue,
                        ContentBlockStart::ToolUse {
                            id,
                            name,
                            input,
                            caller,
                            thought_signature,
                        } => ContentBlock::ToolUse {
                            id,
                            name,
                            input,
                            caller,
                            thought_signature,
                            execution_id: None,
                        },
                    };
                    response.content.push(block);
                    tool_args.push(String::new());
                }
                StreamEvent::ContentBlockDelta { delta, .. } => match delta {
                    Delta::TextDelta { text } => {
                        if let Some(ContentBlock::Text { text: existing, .. }) =
                            response.content.last_mut()
                        {
                            existing.push_str(&text);
                        }
                    }
                    Delta::ThinkingDelta { thinking } => {
                        if let Some(ContentBlock::Thinking {
                            thinking: existing, ..
                        }) = response.content.last_mut()
                        {
                            existing.push_str(&thinking);
                        }
                    }
                    Delta::InputJsonDelta { partial_json } => {
                        if let Some(buf) = tool_args.last_mut() {
                            buf.push_str(&partial_json);
                        }
                    }
                    _ => {}
                },
                StreamEvent::ContentBlockStop { .. } => {
                    if let (Some(ContentBlock::ToolUse { input, .. }), Some(raw_json)) =
                        (response.content.last_mut(), tool_args.last())
                        && !raw_json.is_empty()
                        && let Ok(parsed) = serde_json::from_str::<Value>(raw_json)
                    {
                        *input = parsed;
                    }
                }
                StreamEvent::MessageDelta { delta, usage } => {
                    if delta.stop_reason.is_some() {
                        response.stop_reason = delta.stop_reason;
                    }
                    if delta.refusal.is_some() {
                        response.refusal = delta.refusal;
                    }
                    if let Some(usage) = usage {
                        response.usage = usage;
                    }
                }
                StreamEvent::MessageStop
                | StreamEvent::Ping
                | StreamEvent::Error { .. }
                | StreamEvent::ToolProjectionWarning { .. } => {}
            }
        }

        Ok(response)
    }
}

#[cfg(test)]
#[path = "gemini_tests.rs"]
mod tests;
