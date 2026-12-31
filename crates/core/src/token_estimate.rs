//! Request-size token estimates shared by compaction and provider clients.
//!
//! These estimates are pure arithmetic over request payloads. They stay
//! separate from [`crate::fragments::estimate_tokens`], which sizes a single
//! core fragment and uses a different rule.

use crate::request::{ContentBlock, Message, SystemPrompt, Tool};

pub fn estimate_tokens_for_message(message: &Message, include_thinking: bool) -> usize {
    message
        .content
        .iter()
        .map(|c| estimate_block_tokens(c, include_thinking))
        .sum()
}

fn estimate_block_tokens(c: &ContentBlock, include_thinking: bool) -> usize {
    match c {
        ContentBlock::Text { text, .. } => estimate_message_text_tokens(text),
        // Replay-capable routes retain reasoning even on text-only
        // assistant messages and across later user turns.
        ContentBlock::Thinking { thinking, .. } if include_thinking => {
            estimate_message_text_tokens(thinking)
        }
        ContentBlock::Thinking { .. } => 0,
        ContentBlock::ToolUse { input, .. } => estimate_json_tokens(input).unwrap_or(100),
        ContentBlock::ToolResult {
            content,
            content_blocks,
            ..
        } => estimate_tool_result_tokens(content, content_blocks.as_deref()),
        // An inline image is real input the model pays for; estimating it
        // at 0 undercounts the budget and risks overflow in image-heavy
        // sessions. Use a conservative flat per-image estimate (vision
        // tiles are typically ~1k tokens); erring high compacts slightly
        // early rather than overflowing.
        ContentBlock::ImageUrl { .. } => IMAGE_TOKEN_ESTIMATE,
        ContentBlock::ServerToolUse { input, .. } => {
            estimate_json_tokens(input).unwrap_or_default()
        }
        ContentBlock::ToolSearchToolResult { content, .. }
        | ContentBlock::CodeExecutionToolResult { content, .. }
        | ContentBlock::WebSearchToolResult { content, .. }
        | ContentBlock::WebFetchToolResult { content, .. } => {
            estimate_json_tokens(content).unwrap_or_default()
        }
        ContentBlock::WebSearchCall {
            sources,
            page,
            action,
            ..
        } => {
            sources.as_ref().and_then(estimate_json_tokens).unwrap_or(0)
                + page.as_ref().and_then(estimate_json_tokens).unwrap_or(0)
                + action.as_ref().and_then(estimate_json_tokens).unwrap_or(0)
        }
        ContentBlock::ServerToolCalls { steps } => {
            steps.iter().filter_map(estimate_json_tokens).sum()
        }
        ContentBlock::File { file_id } => estimate_message_text_tokens(file_id),
    }
}

pub fn estimate_tool_result_tokens(content: &str, blocks: Option<&[serde_json::Value]>) -> usize {
    let images = blocks
        .unwrap_or_default()
        .iter()
        .filter(|block| block.get("type").and_then(serde_json::Value::as_str) == Some("image"))
        .count();
    estimate_message_text_tokens(content) + images * IMAGE_TOKEN_ESTIMATE
}

fn token_units(bytes: &[u8], ascii_per_token: usize) -> usize {
    if bytes.is_ascii() {
        return bytes.len();
    }
    bytes
        .iter()
        .map(|&byte| match byte {
            0x00..=0x7f => 1,
            0x80..=0xbf => 0,
            _ => ascii_per_token,
        })
        .sum()
}

pub fn estimate_message_text_tokens(text: &str) -> usize {
    token_units(text.as_bytes(), 4).div_ceil(4)
}

#[derive(Default)]
struct JsonTokenCounter(usize);

impl std::io::Write for JsonTokenCounter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += token_units(bytes, 4);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn estimate_json_tokens<T: serde::Serialize + ?Sized>(value: &T) -> Option<usize> {
    let mut counter = JsonTokenCounter::default();
    serde_json::to_writer(&mut counter, value).ok()?;
    Some(counter.0.div_ceil(4))
}

/// Conservative flat token estimate for an inline image (`ContentBlock::ImageUrl`).
/// Vision models bill images by resized tile count; ~1k tokens is a safe
/// mid-range estimate that keeps the compaction trigger from under-reading an
/// image-heavy session.
pub const IMAGE_TOKEN_ESTIMATE: usize = 1000;

pub fn estimate_tokens(messages: &[impl AsRef<Message>]) -> usize {
    // Count every retained reasoning
    // block: DeepSeek/Kimi replay text-only assistant reasoning too. This
    // route-neutral estimate cannot assume a transport will omit it.
    messages
        .iter()
        .map(|message| estimate_tokens_for_message(message.as_ref(), true))
        .sum()
}

pub fn message_has_tool_use(message: &Message) -> bool {
    message
        .content
        .iter()
        .any(|block| matches!(block, ContentBlock::ToolUse { .. }))
}

/// Conservative text estimate using three ASCII characters per token and one
/// token per non-ASCII scalar. Provider-billed prompt size still informs the
/// compaction trigger when the provider's tokenizer differs.
pub fn estimate_text_tokens_conservative(text: &str) -> usize {
    token_units(text.as_bytes(), 3).div_ceil(3)
}

pub fn estimate_system_tokens_conservative(system: Option<&SystemPrompt>) -> usize {
    match system {
        Some(SystemPrompt::Text(text)) => estimate_text_tokens_conservative(text),
        Some(SystemPrompt::Blocks(blocks)) => blocks
            .iter()
            .map(|block| estimate_text_tokens_conservative(&block.text))
            .sum(),
        None => 0,
    }
}

/// Conservative estimate for full request input tokens (messages + system + framing).
#[must_use]
pub fn estimate_input_tokens_conservative(
    messages: &[impl AsRef<Message>],
    system: Option<&SystemPrompt>,
) -> usize {
    estimate_input_tokens_conservative_with_text(messages, system, "")
}

pub fn estimate_input_tokens_conservative_with_text(
    messages: &[impl AsRef<Message>],
    system: Option<&SystemPrompt>,
    current_text: &str,
) -> usize {
    let has_draft = !current_text.trim().is_empty();
    let draft_tokens = if has_draft {
        estimate_message_text_tokens(current_text)
    } else {
        0
    };
    let message_tokens = estimate_tokens(messages)
        .saturating_add(draft_tokens)
        .saturating_mul(3)
        .div_ceil(2);
    let system_tokens = estimate_system_tokens_conservative(system);
    let framing_overhead = messages
        .len()
        .saturating_add(usize::from(has_draft))
        .saturating_mul(12)
        .saturating_add(48);
    message_tokens
        .saturating_add(system_tokens)
        .saturating_add(framing_overhead)
}

/// Best-effort estimate of real request input tokens, without the 1.5×
/// safety inflation used by overflow math.
///
/// Compaction *pressure* compares against a threshold whose percentage means
/// "fraction of the context window" on the user-facing meter. Feeding the
/// inflated overflow estimate into that comparison made an 80% setting fire
/// at roughly half the real usage. Overflow protection keeps its inflated
/// estimator; the pressure trigger uses this one, preferring provider-billed
/// prompt tokens when the caller has them.
#[must_use]
pub fn estimate_input_tokens_for_pressure(
    messages: &[impl AsRef<Message>],
    system: Option<&SystemPrompt>,
) -> usize {
    let message_tokens = estimate_tokens(messages);
    let system_tokens = estimate_system_tokens_conservative(system);
    let framing_overhead = messages.len().saturating_mul(12).saturating_add(48);
    message_tokens
        .saturating_add(system_tokens)
        .saturating_add(framing_overhead)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RequestTokenEstimate {
    pub system: usize,
    pub tool_schemas: usize,
    pub history: usize,
    pub tool_results: usize,
    pub reasoning: usize,
    pub framing: usize,
}

impl RequestTokenEstimate {
    pub fn total(self) -> usize {
        self.system
            .saturating_add(self.tool_schemas)
            .saturating_add(self.history)
            .saturating_add(self.tool_results)
            .saturating_add(self.reasoning)
            .saturating_add(self.framing)
    }
}

#[must_use]
pub fn estimate_request_components(
    messages: &[impl AsRef<Message>],
    system: Option<&SystemPrompt>,
    tools: Option<&[Tool]>,
) -> RequestTokenEstimate {
    let mut estimate = RequestTokenEstimate {
        system: estimate_system_tokens_conservative(system),
        tool_schemas: with_tool_tokens(0, tools),
        history: 0,
        tool_results: 0,
        reasoning: 0,
        framing: messages.len().saturating_mul(12).saturating_add(48),
    };
    for message in messages {
        for block in &message.as_ref().content {
            let bucket = match block {
                ContentBlock::Thinking { .. } => &mut estimate.reasoning,
                ContentBlock::ToolResult { .. }
                | ContentBlock::ToolSearchToolResult { .. }
                | ContentBlock::CodeExecutionToolResult { .. }
                | ContentBlock::WebSearchToolResult { .. }
                | ContentBlock::WebFetchToolResult { .. } => &mut estimate.tool_results,
                _ => &mut estimate.history,
            };
            *bucket = bucket.saturating_add(estimate_block_tokens(block, true));
        }
    }
    estimate
}

#[must_use]
pub fn estimate_request_input_tokens(
    messages: &[impl AsRef<Message>],
    system: Option<&SystemPrompt>,
    tools: Option<&[Tool]>,
) -> usize {
    with_tool_tokens(estimate_input_tokens_for_pressure(messages, system), tools)
}

pub fn with_tool_tokens(base: usize, tools: Option<&[Tool]>) -> usize {
    base.saturating_add(tools.and_then(estimate_json_tokens).unwrap_or(0))
}

pub fn calibrate_token_estimate(estimate: usize, ratio: (usize, usize)) -> usize {
    let (reported, estimated) = ratio;
    if reported <= estimated || estimated == 0 {
        return estimate;
    }
    usize::try_from((estimate as u128 * reported as u128).div_ceil(estimated as u128))
        .unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_components_partition_request_without_changing_route_budget() {
        let messages: Vec<Message> = serde_json::from_value(serde_json::json!([
            {"role":"assistant", "content":[
                {"type":"text","text":"abcd"},
                {"type":"thinking","thinking":"abcdef"},
                {"type":"tool_use","id":"call","name":"read","input":{}}
            ]},
            {"role":"user","content":[
                {"type":"tool_result","tool_use_id":"call","content":"read results"}
            ]}
        ]))
        .expect("request messages");
        let system = SystemPrompt::Text("abcde".into());
        let estimate = estimate_request_components(&messages, Some(&system), Some(&[]));
        assert_eq!(estimate.system, 2);
        assert_eq!(estimate.history, 2);
        assert_eq!(estimate.tool_results, 3);
        assert_eq!(estimate.reasoning, 2);
        assert_eq!(estimate.tool_schemas, 1);
        assert_eq!(estimate.framing, 72);
        assert_eq!(
            estimate.total(),
            estimate_request_input_tokens(&messages, Some(&system), Some(&[]))
        );
        assert_eq!(
            estimate_request_components(&messages, None, None).tool_schemas,
            0
        );
    }
}
