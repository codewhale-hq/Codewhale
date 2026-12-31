use std::fmt::Write;

use codewhale_localization::{Locale, MessageId, tr};
use codewhale_models::{ContentBlock, Message};
use codewhale_runtime::fast_hash::FastHashSet;
use regex::Regex;
use serde::Serialize;

use super::{
    PurgeExpansion, PurgeOp, TEXT_SNIPPET_CHARS, block_content_text, block_text_mut,
    expand_purge_targets, truncate_str,
};
use crate::tools::user_input::{
    UserInputIntent, UserInputOption, UserInputQuestion, UserInputRequest, UserInputResponse,
};

const REPLACE_SNIPPET_CHARS: usize = 80;

pub const PREVIEW_QUESTION_ID: &str = "purge_preview";
pub const PREVIEW_REQUEST_ID_PREFIX: &str = "codewhale:purge-preview:";
pub const PREVIEW_APPLY_LABEL: &str = "Apply purge";
pub const PREVIEW_CANCEL_LABEL: &str = "Cancel";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PurgePreview {
    pub message_count: usize,
    pub changes: Vec<PurgeChange>,
    pub paired: Vec<PairedPurgeChange>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PurgeChange {
    Remove(PurgeTarget),
    Offload(PurgeTarget),
    Replace {
        message: usize,
        block: usize,
        pattern: String,
        with: String,
        matched: Option<PurgeMatch>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PairedPurgeChange {
    pub target: PurgeTarget,
    pub paired_with: usize,
    pub offloaded: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PurgeTarget {
    pub message: usize,
    pub role: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PurgeMatch {
    pub text: String,
    pub occurrences: usize,
}

pub(super) struct ResolvedPurge {
    pub(super) expansion: PurgeExpansion,
    pub(super) changes: Vec<PurgeChange>,
    pub(super) edited: Vec<Message>,
}

pub(super) fn resolve_purge(messages: &[impl AsRef<Message>], ops: &[PurgeOp]) -> ResolvedPurge {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    let expansion = expand_purge_targets(messages, ops);
    let mut edited = messages.iter().copied().cloned().collect::<Vec<_>>();
    let mut listed = FastHashSet::default();
    let mut changes = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            PurgeOp::Remove { msg_id } => {
                let idx = msg_id.saturating_sub(1);
                if expansion.removed.contains(&idx) && listed.insert(idx) {
                    changes.push(PurgeChange::Remove(PurgeTarget::new(messages, *msg_id)));
                }
            }
            PurgeOp::Offload { msg_id } => {
                let idx = msg_id.saturating_sub(1);
                if expansion.offloaded.contains(&idx) && listed.insert(idx) {
                    changes.push(PurgeChange::Offload(PurgeTarget::new(messages, *msg_id)));
                }
            }
            PurgeOp::Replace {
                msg_id,
                block_idx,
                pattern,
                with,
            } => {
                let idx = msg_id.saturating_sub(1);
                if expansion.removed.contains(&idx) || expansion.offloaded.contains(&idx) {
                    continue;
                }
                let matched = edited
                    .get_mut(idx)
                    .and_then(|message| message.content.get_mut(*block_idx))
                    .and_then(block_text_mut)
                    .and_then(|text| PurgeMatch::replace_all(text, pattern, with));
                changes.push(PurgeChange::Replace {
                    message: *msg_id,
                    block: *block_idx,
                    pattern: escape_preview_text(&truncate_str(
                        pattern.as_str(),
                        REPLACE_SNIPPET_CHARS,
                    )),
                    with: escape_preview_text(&truncate_str(with, REPLACE_SNIPPET_CHARS)),
                    matched,
                });
            }
        }
    }
    ResolvedPurge {
        expansion,
        changes,
        edited,
    }
}

impl PurgePreview {
    pub fn new(messages: &[impl AsRef<Message>], ops: &[PurgeOp]) -> Self {
        let messages = codewhale_models::message_refs(messages);
        let messages = messages.as_slice();
        let ResolvedPurge {
            expansion, changes, ..
        } = resolve_purge(messages, ops);
        let paired_change = |&(idx, paired): &(usize, usize), offloaded| PairedPurgeChange {
            target: PurgeTarget::new(messages, idx + 1),
            paired_with: paired + 1,
            offloaded,
        };
        let mut paired: Vec<PairedPurgeChange> = expansion
            .implicit_removals
            .iter()
            .map(|pair| paired_change(pair, false))
            .chain(
                expansion
                    .implicit_offloads
                    .iter()
                    .map(|pair| paired_change(pair, true)),
            )
            .collect();
        paired.sort_by_key(|change| change.target.message);

        Self {
            message_count: messages.len(),
            changes,
            paired,
        }
    }

    pub fn render(&self, locale: Locale) -> String {
        let mut lines = vec![fill_template(
            &tr(locale, MessageId::PurgePreviewSummary),
            &[
                ("ops", &self.changes.len().to_string()),
                ("messages", &self.message_count.to_string()),
            ],
        )];
        lines.extend(self.changes.iter().map(|change| change.render(locale)));
        if !self.paired.is_empty() {
            lines.push(tr(locale, MessageId::PurgePreviewPairedHeader).into_owned());
            lines.extend(self.paired.iter().map(|change| change.render(locale)));
        }
        lines.join("\n")
    }
}

impl PurgeChange {
    fn render(&self, locale: Locale) -> String {
        match self {
            Self::Remove(target) => target.render(locale, MessageId::PurgePreviewRemove, None),
            Self::Offload(target) => target.render(locale, MessageId::PurgePreviewOffload, None),
            Self::Replace {
                message,
                block,
                pattern,
                with,
                matched,
            } => {
                let line = fill_template(
                    &tr(locale, MessageId::PurgePreviewReplace),
                    &[
                        ("id", &message.to_string()),
                        ("block", &block.to_string()),
                        ("pattern", pattern),
                        ("with", with),
                    ],
                );
                let outcome = match matched {
                    Some(matched) => fill_template(
                        &tr(locale, MessageId::PurgePreviewReplaceMatched),
                        &[
                            ("matched", &matched.text),
                            ("count", &matched.occurrences.to_string()),
                        ],
                    ),
                    None => tr(locale, MessageId::PurgePreviewReplaceNoMatch).into_owned(),
                };
                format!("{line} {outcome}")
            }
        }
    }
}

impl PairedPurgeChange {
    fn render(&self, locale: Locale) -> String {
        let id = if self.offloaded {
            MessageId::PurgePreviewPairedOffload
        } else {
            MessageId::PurgePreviewPairedRemove
        };
        self.target.render(locale, id, Some(self.paired_with))
    }
}

impl PurgeTarget {
    fn new(messages: &[impl AsRef<Message>], msg_id: usize) -> Self {
        let messages = codewhale_models::message_refs(messages);
        let messages = messages.as_slice();
        let message = msg_id.checked_sub(1).and_then(|idx| messages.get(idx));
        Self {
            message: msg_id,
            role: message
                .map(|message| escape_preview_text(&message.role.to_string()))
                .unwrap_or_default(),
            snippet: message
                .map(|message| {
                    escape_preview_text(&truncate_str(message_excerpt(message), TEXT_SNIPPET_CHARS))
                })
                .unwrap_or_default(),
        }
    }

    fn render(&self, locale: Locale, id: MessageId, paired_with: Option<usize>) -> String {
        fill_template(
            &tr(locale, id),
            &[
                ("id", &self.message.to_string()),
                ("role", &self.role),
                ("snippet", &self.snippet),
                (
                    "paired",
                    &paired_with
                        .map(|paired| paired.to_string())
                        .unwrap_or_default(),
                ),
            ],
        )
    }
}

impl PurgeMatch {
    fn replace_all(text: &mut String, pattern: &Regex, with: &str) -> Option<Self> {
        let mut matches = pattern.find_iter(text);
        let first = matches.next()?;
        let matched = Self {
            text: escape_preview_text(&truncate_str(first.as_str(), TEXT_SNIPPET_CHARS)),
            occurrences: 1 + matches.count(),
        };
        let replaced = pattern.replace_all(text, with).into_owned();
        *text = replaced;
        Some(matched)
    }
}

fn message_excerpt(message: &Message) -> &str {
    message
        .content
        .iter()
        .map(block_content_text)
        .find(|text| !text.trim().is_empty())
        .or_else(|| {
            message.content.iter().find_map(|block| match block {
                ContentBlock::ToolUse { name, .. } | ContentBlock::ServerToolUse { name, .. } => {
                    Some(name.as_str())
                }
                _ => None,
            })
        })
        .unwrap_or_default()
}

pub fn is_purge_preview_request_id(id: &str) -> bool {
    id.strip_prefix(PREVIEW_REQUEST_ID_PREFIX)
        .is_some_and(|suffix| !suffix.is_empty())
}

pub fn preview_request(preview: PurgePreview) -> UserInputRequest {
    localized_preview_request(&preview, Locale::En)
}

pub fn localized_preview_request(preview: &PurgePreview, locale: Locale) -> UserInputRequest {
    let option = |label, description| UserInputOption {
        label: tr(locale, label).into_owned(),
        description: tr(locale, description).into_owned(),
    };
    UserInputRequest {
        require_typed_answers: false,
        questions: vec![UserInputQuestion {
            header: tr(locale, MessageId::PurgePreviewHeader).into_owned(),
            id: PREVIEW_QUESTION_ID.to_string(),
            question: tr(locale, MessageId::PurgePreviewQuestion).into_owned(),
            detail: Some(preview.render(locale)),
            intent: Some(UserInputIntent::PurgePreview {
                preview: preview.clone(),
            }),
            options: vec![
                option(
                    MessageId::PurgePreviewApplyLabel,
                    MessageId::PurgePreviewApplyDescription,
                ),
                option(
                    MessageId::PurgePreviewCancelLabel,
                    MessageId::PurgePreviewCancelDescription,
                ),
            ],
            allow_free_text: false,
            multi_select: false,
        }],
    }
}

pub fn preview_confirmed(response: &UserInputResponse) -> bool {
    response
        .answers
        .iter()
        .any(|answer| answer.id == PREVIEW_QUESTION_ID && answer.label == PREVIEW_APPLY_LABEL)
}

fn escape_preview_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn fill_template(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut cursor = 0usize;
    while let Some(rel) = template[cursor..].find('{') {
        let start = cursor + rel;
        out.push_str(&template[cursor..start]);
        let Some(rel_end) = template[start..].find('}') else {
            out.push_str(&template[start..]);
            return out;
        };
        let end = start + rel_end;
        let name = &template[start + 1..end];
        match args.iter().find(|(key, _)| *key == name) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(&template[start..=end]),
        }
        cursor = end + 1;
    }
    out.push_str(&template[cursor..]);
    out
}
