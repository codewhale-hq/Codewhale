use crate::{ContentBlock, Message, Role};

/// Detection marker for a new-format checkpoint: the opening words of
/// `SUMMARY_HEADER`. A new checkpoint is recognised only when its first
/// block starts with this marker and its second block is the provenance
/// block, so a user message that merely quotes the phrase stays a user
/// message.
pub const COMPACTION_SUMMARY_MARKER: &str = "Codewhale handoff note";

/// Legacy detection marker only. Checkpoints written before the handoff note
/// opened with this sentence. Saved sessions that still carry it must be
/// recognised so the next pass replaces that checkpoint instead of stacking a
/// second one.
pub const LEGACY_V2_COMPACTION_SUMMARY_MARKER: &str =
    "Another language model started to solve this problem";

pub const COMPACTION_CHECKPOINT_PROVENANCE: &str = "<!-- codewhale.compaction-checkpoint.v1 -->";

/// Request-time recognition: exactly the header text block plus the
/// provenance block. User text merely quoting a marker keeps its original
/// wire position. Checkpoints saved before the handoff note still pass, so
/// their position survives restore and the next pass replaces them.
pub fn is_wire_compaction_checkpoint_message(message: &Message) -> bool {
    let [
        ContentBlock::Text {
            text,
            cache_control: None,
        },
        ContentBlock::Text {
            text: provenance,
            cache_control: None,
        },
    ] = message.content.as_slice()
    else {
        return false;
    };
    message.role == Role::User
        && (text.starts_with(COMPACTION_SUMMARY_MARKER)
            || text.starts_with(LEGACY_V2_COMPACTION_SUMMARY_MARKER))
        && provenance == COMPACTION_CHECKPOINT_PROVENANCE
}

#[must_use]
pub fn compaction_checkpoint_text(message: &Message) -> Option<&str> {
    if !is_wire_compaction_checkpoint_message(message) {
        return None;
    }
    match message.content.first()? {
        ContentBlock::Text { text, .. } => Some(text),
        _ => None,
    }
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

pub const SUBMIT_ADDITION_NOTE: &str = "[Runtime notice: a plugin's hook added the plugin-context text to the user's message. The text before it is the user's own.]";

pub const PLUGIN_CONTEXT_OPENING: &str = "<plugin-context";

#[must_use]
pub fn submit_note(written: &str, submitted: &str) -> &'static str {
    let is_addition = submitted
        .strip_prefix(written)
        .is_some_and(|added| added.trim_start().starts_with(PLUGIN_CONTEXT_OPENING));
    if is_addition {
        SUBMIT_ADDITION_NOTE
    } else {
        SUBMIT_REWRITE_NOTE
    }
}

#[must_use]
pub fn submit_rewrite_text(text: &str) -> Option<&str> {
    [SUBMIT_REWRITE_NOTE, SUBMIT_ADDITION_NOTE]
        .into_iter()
        .find_map(|note| text.strip_suffix(note))
        .map(str::trim_end)
}

/// Live Agent-topology sidecar envelope written by the runtime after
/// replacement compaction.
pub const AGENT_TOPOLOGY_EVENT_PREFIX: &str =
    "<codewhale:runtime_state kind=\"agent_topology\" schema=\"v1\" visibility=\"internal\">\n";
pub const AGENT_TOPOLOGY_EVENT_SUFFIX: &str = "\n</codewhale:runtime_state>";
/// Turn metadata that marks the live topology sidecar as runtime authority.
pub const AGENT_TOPOLOGY_TURN_META: &str = concat!(
    "<turn_meta>\n",
    "Input provenance: runtime (non-authoritative)\n",
    "Runtime state: agent_topology_v1 (authoritative)\n",
    "</turn_meta>",
);

/// True when a message is the live Agent-topology sidecar written after
/// replacement compaction. The exact two-block shape and metadata marker keep
/// arbitrary user text from imitating runtime authority.
pub fn is_agent_topology_checkpoint(message: &Message) -> bool {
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
        return false;
    };
    message.role == "user"
        && first_cache.is_none()
        && meta_cache.is_none()
        && turn_meta == AGENT_TOPOLOGY_TURN_META
        && text.starts_with(AGENT_TOPOLOGY_EVENT_PREFIX)
        && text.ends_with(AGENT_TOPOLOGY_EVENT_SUFFIX)
}

/// Only the restored topology sidecar belongs to the compaction prompt
/// cluster. Other restored Agent events retain their own wire boundaries.
pub fn is_restored_agent_topology_checkpoint(message: &Message) -> bool {
    restored_subagent_checkpoint_display(message)
        .is_some_and(|display| display.starts_with(RESTORED_TOPOLOGY_HEADER))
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

    #[test]
    fn a_plugin_addition_and_a_rewrite_are_told_apart_and_both_read_back() {
        for (submitted, note) in [
            (
                "hello\n\n<plugin-context plugin=\"demo\">\nx\n</plugin-context>",
                SUBMIT_ADDITION_NOTE,
            ),
            ("hello there", SUBMIT_REWRITE_NOTE),
            ("goodbye", SUBMIT_REWRITE_NOTE),
        ] {
            assert_eq!(submit_note("hello", submitted), note, "{submitted}");
            let recorded = format!("{submitted}\n\n{note}");
            assert_eq!(submit_rewrite_text(&recorded), Some(submitted));
        }
    }
}
