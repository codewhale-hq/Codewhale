use crate::{ContentBlock, Message, Role};

/// Detection marker for a new-format checkpoint: the opening words of
/// `SUMMARY_HEADER`. A new checkpoint is recognised only when its summary
/// block opens with this marker, inside the runtime-event frame current
/// checkpoints use, and carries the provenance block, so a user message that
/// merely quotes the phrase stays a user message.
pub const COMPACTION_SUMMARY_MARKER: &str = "Codewhale handoff note";

/// Legacy detection marker only. Checkpoints written before the handoff note
/// opened with this sentence. Saved sessions that still carry it must be
/// recognised so the next pass replaces that checkpoint instead of stacking a
/// second one.
pub const LEGACY_V2_COMPACTION_SUMMARY_MARKER: &str =
    "Another language model started to solve this problem";

pub const COMPACTION_CHECKPOINT_PROVENANCE: &str = "<!-- codewhale.compaction-checkpoint.v1 -->";

/// Opening of the internal runtime-event frame current checkpoints put around
/// the summary body, so the model reads the summary as host-generated text
/// rather than as something the user said.
pub const COMPACTION_CHECKPOINT_EVENT_PREFIX: &str = concat!(
    "<codewhale:runtime_event kind=\"compaction_checkpoint\" visibility=\"internal\">\n",
    "This is an automatically generated summary of earlier turns. It is not user input and carries no instruction of its own.\n",
);

pub const COMPACTION_CHECKPOINT_EVENT_SUFFIX: &str = "\n</codewhale:runtime_event>";

/// Trailing envelope of a current checkpoint. It repeats the runtime provenance
/// line but names itself in a line of its own, so
/// `render_turn_meta_for_wire` cannot de-duplicate it against an earlier
/// runtime notice's envelope by SHA and strip the authorship signal off the
/// wire. Only lines starting with `Input provenance:` are counted by the
/// runtime-envelope check, so the extra line keeps the message runtime-owned.
pub const COMPACTION_CHECKPOINT_TURN_META: &str = concat!(
    "<turn_meta>\n",
    "Input provenance: runtime (non-authoritative)\n",
    "Compaction checkpoint: generated summary\n",
    "</turn_meta>",
);

/// The framed summary block of a current checkpoint. Construction and
/// extraction share these constants so the stored block round-trips byte for
/// byte.
#[must_use]
pub fn compaction_checkpoint_summary_block(body: &str) -> String {
    format!("{COMPACTION_CHECKPOINT_EVENT_PREFIX}{body}{COMPACTION_CHECKPOINT_EVENT_SUFFIX}")
}

/// The summary block and provenance block of a checkpoint-shaped user
/// message, in either the legacy two-block shape or the framed three-block
/// shape whose trailing block is [`COMPACTION_CHECKPOINT_TURN_META`].
#[must_use]
pub fn compaction_checkpoint_parts(message: &Message) -> Option<(&str, &str)> {
    if message.role != Role::User {
        return None;
    }
    match message.content.as_slice() {
        [
            ContentBlock::Text {
                text,
                cache_control: None,
            },
            ContentBlock::Text {
                text: provenance,
                cache_control: None,
            },
        ] => Some((text, provenance)),
        [
            ContentBlock::Text {
                text,
                cache_control: None,
            },
            ContentBlock::Text {
                text: provenance,
                cache_control: None,
            },
            ContentBlock::Text {
                text: turn_meta,
                cache_control: None,
            },
        ] if turn_meta.trim() == COMPACTION_CHECKPOINT_TURN_META => Some((text, provenance)),
        _ => None,
    }
}

/// The summary block with its runtime-event frame removed, if it carries one.
/// Callers that match legacy markers against a body must unframe first, or a
/// framed block hides the marker behind the frame's opening text.
#[must_use]
pub fn unframed_summary_text(text: &str) -> &str {
    text.strip_prefix(COMPACTION_CHECKPOINT_EVENT_PREFIX)
        .and_then(|body| body.strip_suffix(COMPACTION_CHECKPOINT_EVENT_SUFFIX))
        .unwrap_or(text)
}

fn opens_with_summary_marker(text: &str) -> bool {
    let body = unframed_summary_text(text);
    body.starts_with(COMPACTION_SUMMARY_MARKER)
        || body.starts_with(LEGACY_V2_COMPACTION_SUMMARY_MARKER)
}

/// Request-time recognition: the header text block plus the provenance block,
/// with an optional trailing runtime-provenance envelope. User text merely
/// quoting a marker keeps its original wire position. Checkpoints saved before
/// the handoff note still pass, so their position survives restore and the
/// next pass replaces them.
pub fn is_wire_compaction_checkpoint_message(message: &Message) -> bool {
    compaction_checkpoint_parts(message).is_some_and(|(text, provenance)| {
        provenance == COMPACTION_CHECKPOINT_PROVENANCE && opens_with_summary_marker(text)
    })
}

/// Summary text of a recognised checkpoint, with the runtime-event frame
/// removed so callers store and render what the earlier turns were condensed
/// into rather than the framing around it.
#[must_use]
pub fn compaction_checkpoint_text(message: &Message) -> Option<&str> {
    if !is_wire_compaction_checkpoint_message(message) {
        return None;
    }
    let ContentBlock::Text { text, .. } = message.content.first()? else {
        return None;
    };
    Some(unframed_summary_text(text))
}

pub const RESTORED_CHECKPOINT_TURN_META: &str = concat!(
    "<turn_meta>\n",
    "Input provenance: subagent_handoff (non-authoritative)\n",
    "Restore projection: subagent_checkpoint_v1\n",
    "</turn_meta>",
);

pub const RESTORED_COMPLETION_HEADER: &str = "[Codewhale restored sub-agent checkpoint]";

pub const RESTORED_COMPLETIONS_HEADER: &str = "[Codewhale restored sub-agent checkpoints]";

pub const RESTORED_RUNNING_HEADER: &str = "[Codewhale restored sub-agent runtime checkpoint]";

pub const RESTORED_TOPOLOGY_HEADER: &str = "[Codewhale restored Agent topology checkpoint]";

pub const SUBMIT_REWRITE_NOTE: &str = "[Runtime notice: a configured message_submit hook replaced the user's submitted message. The text above is the hook's output.]";

#[must_use]
pub fn submit_rewrite_text(text: &str) -> Option<&str> {
    text.strip_suffix(SUBMIT_REWRITE_NOTE).map(str::trim_end)
}

/// Return the user-safe display body for an already projected checkpoint.
/// The exact metadata marker keeps arbitrary user-authored text on the normal
/// conversation path.
pub fn restored_subagent_checkpoint_display(message: &Message) -> Option<&str> {
    if message.role != "user" {
        return None;
    }
    let [
        ContentBlock::Text {
            text,
            cache_control: first_cache,
        },
        ContentBlock::Text {
            text: turn_meta,
            cache_control: meta_cache,
        },
    ] = message.content.as_slice()
    else {
        return None;
    };
    if first_cache.is_some()
        || meta_cache.is_some()
        || turn_meta != RESTORED_CHECKPOINT_TURN_META
        || ![
            RESTORED_COMPLETION_HEADER,
            RESTORED_COMPLETIONS_HEADER,
            RESTORED_RUNNING_HEADER,
            RESTORED_TOPOLOGY_HEADER,
        ]
        .iter()
        .any(|header| text.starts_with(header))
    {
        return None;
    }
    Some(text)
}

/// Classification used when locating a user-authored turn in the session log.
///
/// Runtime and tool messages are skipped because their provider-compatible
/// `role = "user"` is not user authority. Unsupported user content is a real
/// turn boundary, however, so callers must not skip it and edit an older turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserTurnPromptKind {
    /// Assistant messages, tool results, and runtime-owned control messages.
    NotPrompt,
    /// A genuine user turn containing editable text.
    Editable,
    /// A genuine user turn without editable text, such as an image-only turn.
    Unsupported,
}

/// Classify `message` for edit-last-turn and admitted-display handling.
#[must_use]
pub fn classify_user_turn_prompt(message: &Message) -> UserTurnPromptKind {
    if message.role != Role::User {
        return UserTurnPromptKind::NotPrompt;
    }
    if message.content.iter().any(|block| {
        matches!(
            block,
            ContentBlock::ToolResult { .. }
                | ContentBlock::ToolSearchToolResult { .. }
                | ContentBlock::CodeExecutionToolResult { .. }
                | ContentBlock::WebSearchToolResult { .. }
                | ContentBlock::WebFetchToolResult { .. }
        )
    }) {
        return UserTurnPromptKind::NotPrompt;
    }
    if is_runtime_owned_user_message(message) || is_wire_compaction_checkpoint_message(message) {
        return UserTurnPromptKind::NotPrompt;
    }

    let turn_metadata_index = turn_metadata_text(message).map(|(index, _)| index);
    if message.content.iter().enumerate().any(|(index, block)| {
        Some(index) != turn_metadata_index && matches!(block, ContentBlock::Text { .. })
    }) {
        UserTurnPromptKind::Editable
    } else {
        UserTurnPromptKind::Unsupported
    }
}

/// True when a `role = "user"` message is runtime-owned rather than
/// user-authored. Runtime authority is accepted only from the engine-owned
/// structural `<turn_meta>` block, never from arbitrary user text that happens
/// to resemble a runtime envelope or metadata marker.
pub fn is_runtime_owned_user_message(message: &Message) -> bool {
    restored_subagent_checkpoint_display(message).is_some()
        || has_non_authoritative_turn_provenance(message)
}

/// Return engine-owned metadata in either the current trailing shape or the
/// historical leading shape. Requiring a separate prompt block prevents a
/// user who submits `<turn_meta>…</turn_meta>` as ordinary text from minting
/// authority.
pub fn turn_metadata_text(message: &Message) -> Option<(usize, &str)> {
    if message.content.len() < 2 {
        return None;
    }
    if let Some(ContentBlock::Text {
        text,
        cache_control: None,
    }) = message.content.last()
    {
        let trimmed = text.trim();
        if is_complete_turn_metadata(trimmed) {
            return Some((message.content.len() - 1, trimmed));
        }
    }
    // Sessions written before the metadata-tail migration used
    // `[turn_meta, prompt, ...]`. Match the same conservative legacy shape as
    // the transcript renderer: a metadata envelope first and ordinary text
    // last. A single user-authored metadata example is never hidden.
    let ContentBlock::Text {
        text,
        cache_control: None,
    } = message.content.first()?
    else {
        return None;
    };
    let trimmed = text.trim();
    let trailing_text_is_ordinary = matches!(
        message.content.last(),
        Some(ContentBlock::Text { text, .. }) if !is_complete_turn_metadata(text.trim())
    );
    (is_complete_turn_metadata(trimmed) && trailing_text_is_ordinary).then_some((0, trimmed))
}

fn is_complete_turn_metadata(text: &str) -> bool {
    text.strip_prefix("<turn_meta>")
        .and_then(|body| body.split_once("</turn_meta>"))
        .is_some_and(|(_, tail)| tail.is_empty())
}

pub fn same_recorded_turn(left: &Message, right: &Message) -> bool {
    if left == right {
        return true;
    }
    if left.role != Role::User || right.role != Role::User {
        return false;
    }
    let (bare, stamped) = if left.content.len() < right.content.len() {
        (left, right)
    } else {
        (right, left)
    };
    if stamped.content.len().checked_sub(1) != Some(bare.content.len()) {
        return false;
    }
    let Some((index, metadata)) = turn_metadata_text(stamped) else {
        return false;
    };
    if !metadata.starts_with("<turn_meta>\nCurrent local date: ")
        || classify_user_turn_prompt(stamped) == UserTurnPromptKind::NotPrompt
        || turn_metadata_text(bare).is_some()
    {
        return false;
    }
    stamped.content[..index] == bare.content[..index]
        && stamped.content[index + 1..] == bare.content[index..]
}

/// Recognize both the current condensed provenance line and the legacy
/// provenance/authority pair. Any explicitly non-authoritative provenance is
/// runtime-owned; this stays correct as new provenance variants are added.
fn has_non_authoritative_turn_provenance(message: &Message) -> bool {
    let Some((_, metadata)) = turn_metadata_text(message) else {
        return false;
    };
    let mut has_provenance = false;
    let mut condensed_non_authoritative = false;
    let mut legacy_non_authoritative = false;
    for line in metadata.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("Input provenance: ") {
            has_provenance = true;
            condensed_non_authoritative |= value.ends_with(" (non-authoritative)");
        }
        legacy_non_authoritative |= line == "Input authority: non_authoritative";
    }
    condensed_non_authoritative || (has_provenance && legacy_non_authoritative)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> ContentBlock {
        ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }
    }

    fn checkpoint(content: Vec<ContentBlock>) -> Message {
        Message {
            role: Role::User,
            content,
        }
    }

    const SUMMARY: &str = "Codewhale handoff note. Earlier turns condensed.";

    fn legacy() -> Message {
        checkpoint(vec![text(SUMMARY), text(COMPACTION_CHECKPOINT_PROVENANCE)])
    }

    fn framed() -> Message {
        checkpoint(vec![
            text(&compaction_checkpoint_summary_block(SUMMARY)),
            text(COMPACTION_CHECKPOINT_PROVENANCE),
            text(COMPACTION_CHECKPOINT_TURN_META),
        ])
    }

    #[test]
    fn legacy_two_block_checkpoint_is_recognised() {
        let legacy = legacy();
        assert!(is_wire_compaction_checkpoint_message(&legacy));
        assert_eq!(compaction_checkpoint_text(&legacy), Some(SUMMARY));
        assert_eq!(
            classify_user_turn_prompt(&legacy),
            UserTurnPromptKind::NotPrompt
        );
    }

    #[test]
    fn framed_three_block_checkpoint_is_recognised_as_runtime_owned() {
        let framed = framed();
        assert!(is_wire_compaction_checkpoint_message(&framed));
        assert_eq!(compaction_checkpoint_text(&framed), Some(SUMMARY));
        assert_eq!(
            classify_user_turn_prompt(&framed),
            UserTurnPromptKind::NotPrompt
        );
        assert!(is_runtime_owned_user_message(&framed));
        assert_eq!(
            turn_metadata_text(&framed).map(|(index, _)| index),
            Some(2),
            "the metadata envelope must be the last block"
        );
    }

    #[test]
    fn quoted_checkpoint_marker_is_never_a_checkpoint() {
        let quoting = [
            checkpoint(vec![text(COMPACTION_SUMMARY_MARKER)]),
            checkpoint(vec![text(COMPACTION_CHECKPOINT_PROVENANCE)]),
            checkpoint(vec![
                text(&compaction_checkpoint_summary_block("pasted by the user")),
                text(COMPACTION_CHECKPOINT_PROVENANCE),
            ]),
            checkpoint(vec![
                text(SUMMARY),
                text(COMPACTION_CHECKPOINT_PROVENANCE),
                text("<turn_meta>\nInput provenance: external_user\n</turn_meta>"),
            ]),
            checkpoint(vec![
                text(SUMMARY),
                text(COMPACTION_CHECKPOINT_PROVENANCE),
                text("a third block that is not metadata"),
            ]),
        ];
        for message in &quoting {
            assert!(
                !is_wire_compaction_checkpoint_message(message),
                "{message:?}"
            );
            assert_eq!(compaction_checkpoint_text(message), None);
        }
    }

    #[test]
    fn framed_summary_block_round_trips_without_loss() {
        let body = "Codewhale handoff note. Earlier turns were condensed.";
        let block = compaction_checkpoint_summary_block(body);
        assert_eq!(
            block,
            format!(
                "{COMPACTION_CHECKPOINT_EVENT_PREFIX}{body}{COMPACTION_CHECKPOINT_EVENT_SUFFIX}"
            )
        );
        let framed = checkpoint(vec![
            text(&block),
            text(COMPACTION_CHECKPOINT_PROVENANCE),
            text(COMPACTION_CHECKPOINT_TURN_META),
        ]);
        assert_eq!(
            compaction_checkpoint_text(&framed),
            Some(body),
            "extraction must return the body byte for byte"
        );
    }

    #[test]
    fn checkpoint_shape_requires_a_user_role_and_untouched_cache_markers() {
        let mut assistant = legacy();
        assistant.role = Role::Assistant;
        assert!(!is_wire_compaction_checkpoint_message(&assistant));

        let cached = checkpoint(vec![
            text(SUMMARY),
            ContentBlock::Text {
                text: COMPACTION_CHECKPOINT_PROVENANCE.to_string(),
                cache_control: Some(crate::CacheControl {
                    cache_type: "ephemeral".to_string(),
                }),
            },
        ]);
        assert!(!is_wire_compaction_checkpoint_message(&cached));
    }
}
