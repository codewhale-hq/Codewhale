use codewhale_models::{ContentBlock, Message, Role, SystemPrompt};

#[derive(Debug, Default, Clone, serde::Serialize, PartialEq, Eq)]
pub struct ExecStreamInputAnalysis {
    pub(crate) estimated_request_tokens: usize,
    pub(crate) estimated_message_content_tokens: usize,
    pub(crate) estimated_system_tokens: usize,
    pub(crate) estimated_framing_tokens: usize,
    pub(crate) user_message_count: usize,
    pub(crate) assistant_message_count: usize,
    pub(crate) tool_message_count: usize,
    pub(crate) tool_use_count: usize,
    pub(crate) tool_result_count: usize,
    pub(crate) text_chars: usize,
    pub(crate) text_estimated_tokens: usize,
    pub(crate) thinking_chars: usize,
    pub(crate) thinking_estimated_tokens: usize,
    pub(crate) tool_use_input_chars: usize,
    pub(crate) tool_use_input_estimated_tokens: usize,
    pub(crate) tool_result_chars: usize,
    pub(crate) tool_result_estimated_tokens: usize,
}

pub(crate) fn exec_stream_input_analysis(
    messages: &[impl AsRef<Message>],
    system: Option<&SystemPrompt>,
) -> ExecStreamInputAnalysis {
    let mut analysis = ExecStreamInputAnalysis {
        estimated_request_tokens: codewhale_engine::compaction::estimate_input_tokens_conservative(
            messages, system,
        ),
        estimated_message_content_tokens: codewhale_engine::compaction::estimate_tokens(messages),
        estimated_system_tokens: exec_stream_estimate_system_tokens(system),
        estimated_framing_tokens: messages.len().saturating_mul(12).saturating_add(48),
        ..ExecStreamInputAnalysis::default()
    };

    for message in messages.iter().map(AsRef::as_ref) {
        match message.role.as_str() {
            "user" => analysis.user_message_count += 1,
            "assistant" => analysis.assistant_message_count += 1,
            "tool" => analysis.tool_message_count += 1,
            _ => {}
        }

        for block in &message.content {
            match block {
                ContentBlock::Text { text, .. } => {
                    exec_stream_add_text_estimate(
                        text,
                        &mut analysis.text_chars,
                        &mut analysis.text_estimated_tokens,
                    );
                }
                ContentBlock::Thinking { thinking, .. } => {
                    exec_stream_add_text_estimate(
                        thinking,
                        &mut analysis.thinking_chars,
                        &mut analysis.thinking_estimated_tokens,
                    );
                }
                ContentBlock::ToolUse { input, .. } | ContentBlock::ServerToolUse { input, .. } => {
                    analysis.tool_use_count += 1;
                    exec_stream_add_json_estimate(
                        input,
                        &mut analysis.tool_use_input_chars,
                        &mut analysis.tool_use_input_estimated_tokens,
                    );
                }
                ContentBlock::ToolResult {
                    content,
                    content_blocks,
                    ..
                } => {
                    analysis.tool_result_count += 1;
                    exec_stream_add_text_estimate(
                        content,
                        &mut analysis.tool_result_chars,
                        &mut analysis.tool_result_estimated_tokens,
                    );
                    if let Some(blocks) = content_blocks {
                        exec_stream_add_json_estimate(
                            blocks,
                            &mut analysis.tool_result_chars,
                            &mut analysis.tool_result_estimated_tokens,
                        );
                    }
                }
                ContentBlock::ToolSearchToolResult { content, .. }
                | ContentBlock::CodeExecutionToolResult { content, .. }
                | ContentBlock::WebSearchToolResult { content, .. }
                | ContentBlock::WebFetchToolResult { content, .. } => {
                    analysis.tool_result_count += 1;
                    exec_stream_add_json_estimate(
                        content,
                        &mut analysis.tool_result_chars,
                        &mut analysis.tool_result_estimated_tokens,
                    );
                }
                ContentBlock::WebSearchCall { .. } | ContentBlock::ServerToolCalls { .. } => {
                    analysis.tool_use_count += 1;
                }
                ContentBlock::File { .. } | ContentBlock::ImageUrl { .. } => {}
            }
        }
    }

    analysis
}

fn exec_stream_add_text_estimate(text: &str, chars: &mut usize, tokens: &mut usize) {
    *chars = chars.saturating_add(text.chars().count());
    *tokens = tokens
        .saturating_add(codewhale_engine::compaction::estimate_text_tokens_conservative(text));
}

fn exec_stream_add_json_estimate<T: serde::Serialize>(
    value: &T,
    chars: &mut usize,
    tokens: &mut usize,
) {
    let text = serde_json::to_string(value).unwrap_or_default();
    exec_stream_add_text_estimate(&text, chars, tokens);
}

fn exec_stream_estimate_system_tokens(system: Option<&SystemPrompt>) -> usize {
    match system {
        Some(SystemPrompt::Text(text)) => {
            codewhale_engine::compaction::estimate_text_tokens_conservative(text)
        }
        Some(SystemPrompt::Blocks(blocks)) => blocks
            .iter()
            .map(|block| {
                codewhale_engine::compaction::estimate_text_tokens_conservative(&block.text)
            })
            .sum(),
        None => 0,
    }
}

/// The final visible assistant reply for the terminal receipt: the text
/// blocks of the last assistant-like message after the current user prompt,
/// preceded by any interrupted fragments it continued.
/// Tool results also use the user role, so they must not start a new turn.
/// A resumed session can be synchronized before its new prompt is accepted;
/// without current output its old answer must never become a new deliverable.
pub(crate) fn exec_stream_final_answer_text(
    messages: &[impl AsRef<Message>],
    current_turn_has_output: bool,
) -> Option<String> {
    if !current_turn_has_output {
        return None;
    }
    let turn_start = messages.iter().map(AsRef::as_ref).rposition(|message| {
        message.role == Role::User
            && !codewhale_models::turn_classify::is_runtime_owned_user_message(message)
            && !message
                .content
                .iter()
                .any(|block| matches!(block, ContentBlock::ToolResult { .. }))
    })?;
    let reply = &messages[turn_start + 1..];
    let last = reply
        .iter()
        .rposition(|message| message.as_ref().role.is_assistant_like())?;
    let mut parts = vec![message_text(reply[last].as_ref())];
    for message in reply[..last].iter().rev().map(AsRef::as_ref) {
        if message.role == Role::InterruptedAssistant {
            parts.push(message_text(message));
        } else if !codewhale_models::turn_classify::is_runtime_owned_user_message(message) {
            break;
        }
    }
    parts.reverse();
    let text = parts.concat().trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn message_text(message: &Message) -> String {
    message
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}
