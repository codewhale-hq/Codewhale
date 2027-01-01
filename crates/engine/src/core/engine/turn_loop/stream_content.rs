use codewhale_models::{ContentBlockStart, Delta, StreamEvent};
use serde_json::Value;

/// Whether a provider stream event carries answer/tool/reasoning content.
/// Protocol-only frames must not suppress empty-stream recovery or mint TTFT.
pub(super) fn stream_event_has_actionable_content(event: &StreamEvent) -> bool {
    match event {
        StreamEvent::ContentBlockStart { content_block, .. } => match content_block {
            ContentBlockStart::Text { text } => !text.is_empty(),
            ContentBlockStart::Thinking { thinking } => !thinking.is_empty(),
            // A redacted thinking block is provider-owned encrypted content —
            // its arrival is actionable reasoning output even without text.
            ContentBlockStart::RedactedThinking { .. } => true,
            ContentBlockStart::ToolUse { .. }
            | ContentBlockStart::ServerToolUse { .. }
            | ContentBlockStart::WebSearchToolResult { .. }
            | ContentBlockStart::WebFetchToolResult { .. }
            | ContentBlockStart::WebSearchCall { .. }
            | ContentBlockStart::ServerToolCalls { .. } => true,
        },
        StreamEvent::ContentBlockDelta { delta, .. } => match delta {
            Delta::TextDelta { text } => !text.is_empty(),
            Delta::ThinkingDelta { thinking } => !thinking.is_empty(),
            Delta::InputJsonDelta { partial_json } => !partial_json.is_empty(),
            Delta::ToolCallIdDelta { .. } => false,
            Delta::SignatureDelta { signature } => !signature.is_empty(),
            Delta::ThoughtSignatureDelta { thought_signature } => !thought_signature.is_empty(),
            Delta::ReasoningStateDelta { .. }
            | Delta::CitationsDelta { .. }
            | Delta::WebSearchCallDelta { .. }
            | Delta::ServerToolCallsDelta { .. } => true,
            Delta::RefusalDelta { refusal } => !refusal.is_empty(),
        },
        StreamEvent::ToolProjectionWarning { .. }
        | StreamEvent::MessageStart { .. }
        | StreamEvent::ContentBlockStop { .. }
        | StreamEvent::MessageDelta { .. }
        | StreamEvent::MessageStop
        | StreamEvent::Ping
        | StreamEvent::Error { .. } => false,
    }
}

/// Bytes an event adds to the response the engine accumulates: text,
/// reasoning, tool calls (id, name and argument JSON, whether the arguments
/// arrive whole in the block start or as `InputJsonDelta`s) and replay
/// signatures. Opaque reasoning state is provider-owned and not counted.
pub(super) fn stream_event_content_bytes(event: &StreamEvent) -> usize {
    fn initial_input_bytes(input: &Value) -> usize {
        let empty = input.is_null() || input.as_object().is_some_and(serde_json::Map::is_empty);
        if empty { 0 } else { input.to_string().len() }
    }
    match event {
        StreamEvent::ContentBlockStart { content_block, .. } => match content_block {
            ContentBlockStart::Text { text } => text.len(),
            ContentBlockStart::Thinking { thinking } => thinking.len(),
            // The redacted payload is the block's whole captured body; it
            // counts like the reasoning bytes it stands in for.
            ContentBlockStart::RedactedThinking { data } => data.len(),
            ContentBlockStart::ToolUse {
                id, name, input, ..
            }
            | ContentBlockStart::ServerToolUse {
                id, name, input, ..
            } => id.len() + name.len() + initial_input_bytes(input),
            ContentBlockStart::WebSearchToolResult {
                tool_use_id,
                content,
                ..
            }
            | ContentBlockStart::WebFetchToolResult {
                tool_use_id,
                content,
                ..
            } => tool_use_id.len() + content.to_string().len(),
            ContentBlockStart::WebSearchCall {
                id,
                status,
                kind,
                action,
            } => {
                id.len()
                    + status.len()
                    + kind.as_ref().map_or(0, String::len)
                    + action.as_ref().map_or(0, |v| v.to_string().len())
            }
            ContentBlockStart::ServerToolCalls { steps } => {
                steps.iter().map(|s| s.to_string().len()).sum()
            }
        },
        StreamEvent::ContentBlockDelta { delta, .. } => match delta {
            Delta::TextDelta { text } => text.len(),
            Delta::ThinkingDelta { thinking } => thinking.len(),
            Delta::InputJsonDelta { partial_json } => partial_json.len(),
            Delta::ToolCallIdDelta { id } => id.len(),
            Delta::SignatureDelta { signature } => signature.len(),
            Delta::ThoughtSignatureDelta { thought_signature } => thought_signature.len(),
            Delta::RefusalDelta { refusal } => refusal.len(),
            Delta::WebSearchCallDelta {
                status,
                kind,
                action,
                sources,
                page,
                signature,
                error,
            } => {
                status.as_ref().map_or(0, String::len)
                    + kind.as_ref().map_or(0, String::len)
                    + action.as_ref().map_or(0, |v| v.to_string().len())
                    + sources.as_ref().map_or(0, |v| v.to_string().len())
                    + page.as_ref().map_or(0, |v| v.to_string().len())
                    + signature.as_ref().map_or(0, String::len)
                    + error.as_ref().map_or(0, |v| v.to_string().len())
            }
            Delta::ServerToolCallsDelta { steps } => {
                steps.iter().map(|s| s.to_string().len()).sum()
            }
            Delta::ReasoningStateDelta { .. } | Delta::CitationsDelta { .. } => 0,
        },
        _ => 0,
    }
}
