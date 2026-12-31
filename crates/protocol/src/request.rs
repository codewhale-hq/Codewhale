//! Provider-neutral outbound model-request boundary.
//!
//! The request DTOs in this module are consumed by the TUI transport today
//! and are intentionally free of terminal, HTTP, or provider-client state.
//! Keeping the logical request in `codewhale-protocol` lets a headless session
//! prepare the same serializable value before the existing TUI client applies
//! provider-specific wire shaping.

use serde::{Deserialize, Serialize};

use crate::role::Role;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct SafetyCheckConfig {
    pub level: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ConversationTitleConfig {
    pub enabled: bool,
}

/// Request payload handed to the model-client preparation seam.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MessageRequest {
    pub model: String,
    pub messages: Vec<Message>,
    pub max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<SystemPrompt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Tool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<serde_json::Value>,
    /// DeepSeek reasoning-effort tier: "off" | "low" | "medium" | "high" | "max".
    /// Translated by the client into DeepSeek's `reasoning_effort` + `thinking` fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety_check: Option<SafetyCheckConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<ConversationTitleConfig>,
}

/// Inputs that distinguish a primary agent-turn request.
///
/// Provider-neutral defaults (`stream = true`, no metadata, no provider-side
/// thinking object, and no sampling overrides) are applied once by
/// [`prepare_primary_turn_request`]. Both the production turn loop and its
/// read-only preview use this input so those defaults cannot drift.
#[derive(Debug, Clone)]
pub struct PrimaryTurnRequest {
    pub model: String,
    pub messages: Vec<Message>,
    pub max_tokens: u32,
    pub system: Option<SystemPrompt>,
    pub tools: Option<Vec<Tool>>,
    pub tool_choice: Option<serde_json::Value>,
    pub reasoning_effort: Option<String>,
}

/// Prepare the provider-neutral request for a primary agent turn.
///
/// This function performs no I/O and no provider-specific transformation.
/// The existing client transport remains responsible for secret redaction,
/// protocol binding, dialect shaping, and endpoint selection.
#[must_use]
pub fn prepare_primary_turn_request(input: PrimaryTurnRequest) -> MessageRequest {
    MessageRequest {
        model: input.model,
        messages: input.messages,
        max_tokens: input.max_tokens,
        system: input.system,
        tools: input.tools,
        tool_choice: input.tool_choice,
        metadata: None,
        thinking: None,
        reasoning_effort: input.reasoning_effort,
        stream: Some(true),
        temperature: None,
        top_p: None,
        safety_check: None,
        title: None,
    }
}

/// System prompt representation (plain text or structured blocks).
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum SystemPrompt {
    Text(String),
    Blocks(Vec<SystemBlock>),
}

/// A structured system prompt block.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct SystemBlock {
    #[serde(rename = "type")]
    pub block_type: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}

/// OpenAI-compatible image URL payload inside a multimodal message.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct ImageUrlContent {
    pub url: String,
}

/// A chat message with role and content blocks.
///
/// `role` is a closed [`Role`] rather than a free-form string. It serializes
/// to exactly the bytes the `String` field produced, so persisted sessions
/// need no schema bump, and an unfamiliar role from a newer build loads as
/// [`Role::Unrecognized`] instead of failing the session.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
}

/// Borrow owned or shared messages uniformly, so one reader serves both.
pub fn message_refs<M: AsRef<Message>>(messages: &[M]) -> Vec<&Message> {
    messages.iter().map(AsRef::as_ref).collect()
}

impl AsRef<Message> for Message {
    fn as_ref(&self) -> &Message {
        self
    }
}

impl Message {
    pub fn interrupted_assistant(text: &str) -> Self {
        Self {
            role: Role::InterruptedAssistant,
            content: vec![ContentBlock::Text {
                text: text.to_owned(),
                cache_control: None,
            }],
        }
    }
}

/// Internal role used for assistant text that was visible before a turn was interrupted.
pub const INTERRUPTED_ASSISTANT_ROLE: &str = "assistant_interrupted";
/// Prefix attached to interrupted assistant output when it is replayed as context.
pub const INTERRUPTED_ASSISTANT_CONTEXT_PREFIX: &str = "[The following assistant output was interrupted before completion and may be incomplete or wrong]\n";

/// Provider-owned reasoning continuity that is safe to replay only on the
/// exact originating API and model. The encrypted payload is deliberately
/// separate from readable [`ContentBlock::Thinking`] text.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct OpaqueReasoningState {
    pub provider: String,
    pub api: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub encrypted_content: String,
}

/// A single content block inside a message.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(tag = "type")]
pub enum ContentBlock {
    #[serde(rename = "text")]
    Text {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControl>,
    },
    #[serde(rename = "image_url")]
    ImageUrl { image_url: ImageUrlContent },
    #[serde(rename = "thinking")]
    Thinking {
        thinking: String,
        /// Anthropic signed-thinking signature (#3014). Only populated on the
        /// native Messages dialect and serde-skipped when absent so OpenAI
        /// dialects are unaffected. Anthropic rejects tool loops that drop or
        /// modify signed thinking blocks, so replay this verbatim.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        signature: Option<String>,
        /// Opaque Responses-style continuity. Never synthesize this from the
        /// readable `thinking` text or carry it across a route/model switch.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        state: Option<OpaqueReasoningState>,
        /// Anthropic `redacted_thinking` payload (`data`): the encrypted
        /// replacement for a whole thinking block that the provider withheld
        /// for safety reasons. It must be replayed byte-exact — the API
        /// decrypts it to restore the turn's reasoning — and is mutually
        /// exclusive with readable `thinking` text and with `signature`.
        /// Stored on the same variant (instead of a sibling one) so existing
        /// sessions and matches keep compiling; the serde field is absent
        /// for every non-redacted block.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        redacted_data: Option<String>,
    },
    #[serde(rename = "tool_use")]
    ToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
        /// Host-owned execution correlation, distinct from the provider's id.
        /// Persisted with history; provider adapters project only wire fields.
        /// Missing identifies legacy/provider-only history, never a new grant.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        execution_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        caller: Option<ToolCaller>,
        /// Google thought signature captured from the OpenAI-compat route's
        /// `extra_content.google.thought_signature` on the tool call. Google
        /// requires replaying it with the tool result for thinking models;
        /// skipped on the wire and in storage for every other provider.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        thought_signature: Option<String>,
    },
    #[serde(rename = "tool_result")]
    ToolResult {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        execution: Option<Box<crate::ToolExecutionRecord>>,
        tool_use_id: String,
        content: String,
        /// The exact host execution that produced this result, when recorded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        execution_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_error: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        content_blocks: Option<Vec<serde_json::Value>>,
    },
    #[serde(rename = "server_tool_use")]
    ServerToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller: Option<ToolCaller>,
    },
    #[serde(rename = "tool_search_tool_result")]
    ToolSearchToolResult {
        tool_use_id: String,
        content: serde_json::Value,
    },
    #[serde(rename = "code_execution_tool_result")]
    CodeExecutionToolResult {
        tool_use_id: String,
        content: serde_json::Value,
    },
    #[serde(rename = "web_search_tool_result")]
    WebSearchToolResult {
        tool_use_id: String,
        content: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
    },
    #[serde(rename = "web_fetch_tool_result")]
    WebFetchToolResult {
        tool_use_id: String,
        content: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    #[serde(rename = "web_search_call")]
    WebSearchCall {
        id: String,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sources: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<serde_json::Value>,
    },
    #[serde(rename = "server_tool_calls")]
    ServerToolCalls { steps: Vec<serde_json::Value> },
    #[serde(rename = "file")]
    File { file_id: String },
}

/// Identity for pairing host history without conflating a provider's reused
/// string with a local execution. Legacy identity cannot establish a grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolCallKey<'a> {
    Execution(&'a str),
    LegacyProvider(&'a str),
}

impl<'a> ToolCallKey<'a> {
    #[must_use]
    pub fn as_str(self) -> &'a str {
        match self {
            Self::Execution(id) | Self::LegacyProvider(id) => id,
        }
    }
}

impl ContentBlock {
    /// Pairing identity in persisted host history. An explicit execution id
    /// never falls back to provider correlation, even if malformed or mismatched.
    /// Wire adapters must continue using the original id/tool_use_id instead.
    #[must_use]
    pub fn tool_call_key(&self) -> Option<ToolCallKey<'_>> {
        match self {
            Self::ToolUse {
                id, execution_id, ..
            }
            | Self::ToolResult {
                tool_use_id: id,
                execution_id,
                ..
            } => Some(
                execution_id
                    .as_deref()
                    .map_or(ToolCallKey::LegacyProvider(id), ToolCallKey::Execution),
            ),
            Self::ServerToolUse { id, .. }
            | Self::WebSearchCall { id, .. }
            | Self::ToolSearchToolResult {
                tool_use_id: id, ..
            }
            | Self::CodeExecutionToolResult {
                tool_use_id: id, ..
            }
            | Self::WebSearchToolResult {
                tool_use_id: id, ..
            }
            | Self::WebFetchToolResult {
                tool_use_id: id, ..
            } => Some(ToolCallKey::LegacyProvider(id)),
            _ => None,
        }
    }

    /// Build readable reasoning with no provider-owned continuity state.
    #[must_use]
    pub fn thinking(thinking: impl Into<String>) -> Self {
        Self::Thinking {
            thinking: thinking.into(),
            signature: None,
            state: None,
            redacted_data: None,
        }
    }
}

/// Cache control metadata for tool definitions and blocks.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct CacheControl {
    #[serde(rename = "type")]
    pub cache_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<CacheTtl>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum CacheTtl {
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    OneHour,
}

impl CacheControl {
    #[must_use]
    pub fn ephemeral() -> Self {
        Self {
            cache_type: "ephemeral".into(),
            ttl: None,
        }
    }
}

/// Metadata describing who invoked a tool call.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct ToolCaller {
    #[serde(rename = "type")]
    pub caller_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_id: Option<String>,
}

/// Tool definition exposed to the model.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct Tool {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub tool_type: Option<String>,
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_callers: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer_loading: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_examples: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn redacted_thinking_round_trips_through_persistence_serde() {
        // Capture shape: the redacted payload rides the thinking variant and
        // must survive the persisted-session round trip byte-exact.
        let block = ContentBlock::Thinking {
            thinking: String::new(),
            signature: None,
            state: None,
            redacted_data: Some("ENC_REDACTED_PAYLOAD".to_string()),
        };
        let value = serde_json::to_value(&block).expect("thinking block serializes");
        assert_eq!(
            value,
            json!({
                "type": "thinking",
                "thinking": "",
                "redacted_data": "ENC_REDACTED_PAYLOAD",
            }),
            "the redacted payload must be on the persisted wire"
        );
        let round: ContentBlock =
            serde_json::from_value(value).expect("redacted block deserializes");
        assert_eq!(round, block, "round trip must be lossless");
    }

    #[test]
    fn sessions_without_the_redacted_field_deserialize_unchanged() {
        // A session persisted by an older build carries no `redacted_data`
        // key; it must load unchanged with the field defaulting to `None`
        // and must not gain the key on the way back out.
        let value = json!({
            "type": "thinking",
            "thinking": "readable reasoning",
            "signature": "sig-abc",
        });
        let block: ContentBlock =
            serde_json::from_value(value).expect("legacy thinking block deserializes");
        match &block {
            ContentBlock::Thinking {
                thinking,
                signature,
                state,
                redacted_data,
            } => {
                assert_eq!(thinking, "readable reasoning");
                assert_eq!(signature.as_deref(), Some("sig-abc"));
                assert!(state.is_none());
                assert!(redacted_data.is_none());
            }
            other => panic!("expected thinking block, got {other:?}"),
        }
        let serialized = serde_json::to_value(&block).expect("re-serializes");
        assert!(
            serialized.get("redacted_data").is_none(),
            "a non-redacted block must not gain the serde field: {serialized}"
        );
    }

    fn primary_turn() -> PrimaryTurnRequest {
        PrimaryTurnRequest {
            model: "deepseek-v4-flash".to_string(),
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentBlock::Text {
                    text: "inspect the request".to_string(),
                    cache_control: None,
                }],
            }],
            max_tokens: 4096,
            system: Some(SystemPrompt::Text("system".to_string())),
            tools: Some(vec![Tool {
                tool_type: None,
                name: "read_file".to_string(),
                description: "Read a file".to_string(),
                input_schema: json!({"zeta": 1, "alpha": 2, "type": "object"}),
                allowed_callers: None,
                defer_loading: None,
                input_examples: None,
                strict: None,
                cache_control: None,
            }]),
            tool_choice: Some(json!({"type": "auto"})),
            reasoning_effort: Some("high".to_string()),
        }
    }

    #[test]
    fn primary_turn_preparation_has_stable_serialized_bytes() {
        let first = prepare_primary_turn_request(primary_turn());
        let second = prepare_primary_turn_request(primary_turn());
        let first_bytes = serde_json::to_vec(&first).expect("serialize first request");
        let second_bytes = serde_json::to_vec(&second).expect("serialize second request");

        assert_eq!(first_bytes, second_bytes);
        assert_eq!(
            first_bytes,
            br#"{"model":"deepseek-v4-flash","messages":[{"role":"user","content":[{"type":"text","text":"inspect the request"}]}],"max_tokens":4096,"system":"system","tools":[{"name":"read_file","description":"Read a file","input_schema":{"zeta":1,"alpha":2,"type":"object"}}],"tool_choice":{"type":"auto"},"reasoning_effort":"high","stream":true}"#
        );
    }

    #[test]
    fn persisted_messages_keep_their_pre_typed_role_bytes() {
        // `Message::role` became a closed `Role` enum. Saved transcripts are
        // plain JSON with a free-form role string, so the typed field has to
        // produce byte-identical output and accept every string it used to —
        // otherwise every session on disk would need a schema bump, and
        // `session_manager` refuses a session whose schema_version exceeds
        // CURRENT with no migration ladder to climb back down.
        let persisted = br#"[{"role":"user","content":[{"type":"text","text":"a"}]},{"role":"assistant","content":[{"type":"text","text":"b"}]},{"role":"system","content":[{"type":"text","text":"c"}]},{"role":"assistant_interrupted","content":[{"type":"text","text":"d"}]},{"role":"developer","content":[{"type":"text","text":"e"}]}]"#;
        let decoded: Vec<Message> = serde_json::from_slice(persisted).expect("load transcript");
        assert_eq!(
            decoded.iter().map(|m| m.role.clone()).collect::<Vec<_>>(),
            vec![
                Role::User,
                Role::Assistant,
                Role::System,
                Role::InterruptedAssistant,
                Role::Developer,
            ]
        );
        assert_eq!(
            serde_json::to_vec(&decoded).expect("re-save transcript"),
            persisted.to_vec(),
            "re-saving a loaded transcript must not change a single byte",
        );
    }

    #[test]
    fn tool_execution_identity_round_trips_without_changing_legacy_bytes() {
        let legacy = br#"[{"role":"assistant","content":[{"type":"tool_use","id":"wire","name":"read","input":{},"caller":{"type":"code_execution","tool_id":"parent-wire"},"thought_signature":"signature"}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"wire","content":"result"}]}]"#;
        let mut messages: Vec<Message> = serde_json::from_slice(legacy).unwrap();
        assert_eq!(serde_json::to_vec(&messages).unwrap(), legacy);
        for block in messages.iter_mut().flat_map(|message| &mut message.content) {
            match block {
                ContentBlock::ToolUse { execution_id, .. }
                | ContentBlock::ToolResult { execution_id, .. } => {
                    assert!(execution_id.is_none());
                    *execution_id = Some("local-execution".to_string());
                }
                _ => unreachable!(),
            }
        }
        let ContentBlock::ToolResult { execution, .. } = &mut messages[1].content[0] else {
            unreachable!()
        };
        assert!(execution.is_none());
        *execution = Some(Box::new(crate::ToolExecutionRecord {
            hook_input: Some(serde_json::json!({"path":"after.txt"})),
            resolved_name: None,
            native_user_input: false,
            request: None,
            answers: None,
        }));
        let persisted = serde_json::to_vec(&messages).unwrap();
        let restored: Vec<Message> = serde_json::from_slice(&persisted).unwrap();
        assert_eq!(restored, messages);
        assert_eq!(
            restored[0].content[0].tool_call_key(),
            restored[1].content[0].tool_call_key()
        );
        let ContentBlock::ToolUse {
            id,
            caller,
            thought_signature,
            ..
        } = &restored[0].content[0]
        else {
            unreachable!()
        };
        assert_eq!(id, "wire");
        assert_eq!(
            caller.as_ref().unwrap().tool_id.as_deref(),
            Some("parent-wire")
        );
        assert_eq!(thought_signature.as_deref(), Some("signature"));
    }

    #[test]
    fn tool_history_keys_never_fall_back_or_cross_identity_domains() {
        let call = |execution_id: Option<&str>| ContentBlock::ToolUse {
            id: "same-string".to_string(),
            name: "read".to_string(),
            input: json!({}),
            execution_id: execution_id.map(str::to_string),
            caller: None,
            thought_signature: None,
        };
        let legacy = call(None);
        let local = call(Some("same-string"));
        let different = call(Some("other-execution"));
        let malformed = call(Some(""));
        assert_eq!(
            legacy.tool_call_key(),
            Some(ToolCallKey::LegacyProvider("same-string"))
        );
        assert_eq!(
            local.tool_call_key(),
            Some(ToolCallKey::Execution("same-string"))
        );
        assert_ne!(legacy.tool_call_key(), local.tool_call_key());
        assert_ne!(local.tool_call_key(), different.tool_call_key());
        assert_eq!(malformed.tool_call_key(), Some(ToolCallKey::Execution("")));
        assert_eq!(
            std::collections::HashSet::from([
                legacy.tool_call_key().unwrap(),
                local.tool_call_key().unwrap(),
            ])
            .len(),
            2
        );
    }

    #[test]
    fn primary_turn_preparation_owns_shared_defaults() {
        let request = prepare_primary_turn_request(primary_turn());
        assert_eq!(request.stream, Some(true));
        assert!(request.metadata.is_none());
        assert!(request.thinking.is_none());
        assert!(request.temperature.is_none());
        assert!(request.top_p.is_none());
        assert!(request.safety_check.is_none());
        assert!(request.title.is_none());
    }

    #[test]
    fn deepseek_chatbot_blocks_and_request_options_round_trip() {
        let blocks = vec![
            ContentBlock::ServerToolUse {
                id: "srv_1".to_string(),
                name: "deepseek_web_search".to_string(),
                input: json!({ "query": "rust 2024" }),
                kind: Some("search".to_string()),
                caller: Some(ToolCaller {
                    caller_type: "direct".to_string(),
                    tool_id: None,
                }),
            },
            ContentBlock::WebSearchToolResult {
                tool_use_id: "srv_1".to_string(),
                content: json!([{ "type": "web_search_result_location", "url": "https://example.com" }]),
                kind: Some("search".to_string()),
            },
            ContentBlock::WebFetchToolResult {
                tool_use_id: "srv_2".to_string(),
                content: json!({ "type": "web_fetch_result", "url": "https://example.com" }),
                kind: Some("read_link".to_string()),
                signature: Some("sig_abc".to_string()),
            },
            ContentBlock::WebSearchCall {
                id: "ws_1".to_string(),
                status: "completed".to_string(),
                kind: Some("deep_search".to_string()),
                action: Some(json!({ "type": "search", "query": "rust" })),
                sources: Some(json!([{ "url": "https://example.com" }])),
                page: Some(json!({ "url": "https://example.com" })),
                signature: Some("sig_ws".to_string()),
                error: None,
            },
            ContentBlock::ServerToolCalls {
                steps: vec![json!({ "type": "search", "query": "rust" })],
            },
            ContentBlock::File {
                file_id: "file_123".to_string(),
            },
        ];
        assert_eq!(
            blocks[0].tool_call_key(),
            Some(ToolCallKey::LegacyProvider("srv_1"))
        );
        assert_eq!(
            blocks[1].tool_call_key(),
            Some(ToolCallKey::LegacyProvider("srv_1"))
        );
        assert_eq!(
            blocks[2].tool_call_key(),
            Some(ToolCallKey::LegacyProvider("srv_2"))
        );
        assert_eq!(
            blocks[3].tool_call_key(),
            Some(ToolCallKey::LegacyProvider("ws_1"))
        );

        let mut req = prepare_primary_turn_request(primary_turn());
        req.safety_check = Some(SafetyCheckConfig {
            level: "high".to_string(),
        });
        req.title = Some(ConversationTitleConfig { enabled: true });
        req.messages = vec![
            Message {
                role: Role::LatestReminder,
                content: vec![ContentBlock::Text {
                    text: "Respond briefly".to_string(),
                    cache_control: None,
                }],
            },
            Message {
                role: Role::User,
                content: blocks,
            },
        ];
        let encoded = serde_json::to_value(&req).expect("serialize");
        assert_eq!(encoded["safety_check"]["level"], "high");
        assert_eq!(encoded["title"]["enabled"], true);
        let decoded: MessageRequest = serde_json::from_value(encoded).expect("deserialize");
        assert_eq!(decoded.safety_check, req.safety_check);
        assert_eq!(decoded.title, req.title);
        assert_eq!(decoded.messages, req.messages);
    }
}
