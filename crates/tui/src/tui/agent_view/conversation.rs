use codewhale_models::{ContentBlock, Message, Role};

pub(crate) const MAX_PROJECTED_MESSAGES: usize = 240;
const MAX_TOOL_PREVIEW_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineKind {
    User,
    Assistant,
    Tool,
    ToolError,
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConversationLine {
    pub(crate) kind: LineKind,
    pub(crate) text: String,
}

impl ConversationLine {
    fn new(kind: LineKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ConversationPane {
    pub(crate) lines: Vec<ConversationLine>,
    pub(crate) omitted: usize,
}

impl ConversationPane {
    pub(crate) fn note(text: impl Into<String>) -> Self {
        Self {
            lines: vec![ConversationLine::new(LineKind::Note, text)],
            omitted: 0,
        }
    }

    pub(crate) fn from_text(text: &str) -> Self {
        Self {
            lines: text
                .lines()
                .map(|line| ConversationLine::new(LineKind::Note, line))
                .collect(),
            omitted: 0,
        }
    }
}

pub(crate) fn project_messages(messages: &[impl AsRef<Message>], omitted: usize) -> ConversationPane {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    let start = messages.len().saturating_sub(MAX_PROJECTED_MESSAGES);
    let mut pane = ConversationPane {
        lines: Vec::new(),
        omitted: omitted.saturating_add(start),
    };
    for message in &messages[start..] {
        project_message(message, &mut pane.lines);
    }
    pane
}

fn project_message(message: &Message, out: &mut Vec<ConversationLine>) {
    match message.role {
        Role::System | Role::Developer | Role::LatestReminder | Role::Unrecognized(_) => {}
        Role::User => {
            for block in &message.content {
                match block {
                    ContentBlock::Text { text, .. } => {
                        if is_harness_text(text) {
                            continue;
                        }
                        push_paragraph(out, LineKind::User, text);
                    }
                    ContentBlock::ToolResult {
                        content, is_error, ..
                    } => {
                        let kind = if is_error.unwrap_or(false) {
                            LineKind::ToolError
                        } else {
                            LineKind::Tool
                        };
                        let preview = content
                            .lines()
                            .map(str::trim)
                            .find(|line| !line.is_empty())
                            .unwrap_or_default();
                        if !preview.is_empty() {
                            out.push(ConversationLine::new(
                                kind,
                                truncate_chars(preview, MAX_TOOL_PREVIEW_CHARS),
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        Role::Assistant | Role::InterruptedAssistant => {
            for block in &message.content {
                match block {
                    ContentBlock::Text { text, .. } => {
                        push_paragraph(out, LineKind::Assistant, text);
                    }
                    ContentBlock::ToolUse { name, .. }
                    | ContentBlock::ServerToolUse { name, .. } => {
                        out.push(ConversationLine::new(LineKind::Tool, name.clone()));
                    }
                    _ => {}
                }
            }
        }
    }
}

fn is_harness_text(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("<system-reminder")
        || trimmed.starts_with("<environment")
        || trimmed.starts_with("<context")
}

fn push_paragraph(out: &mut Vec<ConversationLine>, kind: LineKind, text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    out.extend(
        trimmed
            .lines()
            .map(|line| ConversationLine::new(kind, line.trim_end())),
    );
    out.push(ConversationLine::new(LineKind::Note, ""));
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}
