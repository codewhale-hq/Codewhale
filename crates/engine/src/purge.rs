//! Agent-driven context purging.
//!
//! Unlike compaction (which summarises old messages via LLM), purge lets the
//! agent analyse the conversation history and surgically remove or rewrite
//! individual messages that are no longer needed. The agent uses the
//! `purge_context` tool to submit a list of operations; the engine validates
//! and executes them.

use regex::Regex;
use std::cmp::Reverse;
use std::fmt::Write;
use tokio::sync::mpsc::Sender;

use crate::core::events::Event;
use crate::core::model_client::ModelClient;
use crate::tools::user_input::{
    UserInputOption, UserInputQuestion, UserInputRequest, UserInputResponse,
};
use codewhale_config::ProviderKind;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_models::Role;
use codewhale_models::{ContentBlock, Message, MessageRequest, Tool};
use codewhale_runtime::fast_hash::{FastHashMap, FastHashSet};
use codewhale_runtime::regex_cache::compile_user_regex;

// ── Prompt‑building constants ──────────────────────────────────────────────

const TEXT_SNIPPET_CHARS: usize = 60;
const TOOL_RESULT_SNIPPET_CHARS: usize = 80;
const TOOL_USE_ARGS_CHARS: usize = 120;

// ── Prompt instruction template ─────────────────────────────────────────────

const PURGE_INSTRUCTIONS: &str = "\
## Context Purge

Free space in the conversation's context window. Below is the current history with stable numeric IDs.\
Identify content that is clearly no longer needed for the ongoing work.

### Operations

remove  — Delete an entire message by its ID. Example:
          {\"op\": \"remove\", \"msg\": 3}

replace — Rewrite part of a specific content block using regex substitution.
          pattern uses Rust regex syntax. Must specify both `block` and
          `pattern` and `with`. Example:
          {\"op\": \"replace\", \"msg\": 7, \"block\": 0,
           \"pattern\": \"read \\\\d+ files\", \"with\": \"read files\"}

offload — Preserve a complete message in durable session storage and replace it
          with a compact retrieval handle. Use for long material that may be needed
          again; retrieve_tool_result can recover exact content later. Example:
          {\"op\": \"offload\", \"msg\": 3}

### Pairing rule

Every ToolUse block is paired with its ToolResult. If you remove a message
containing a tool call, its result will be removed too — and vice versa. You
do not need to list both. Offload similarly archives the entire paired group,
including thinking, signatures, media, and tool data; no original blocks are discarded.

### What to keep

- Important decisions, architectural choices
- File paths that are still relevant
- Tool outputs that contain information not yet acted upon

### What to prune

- Verbose tool outputs whose information has been fully consumed
- Redundant confirmations (\"done\", \"ok\", \"that worked\")
- Superseded file reads (the file was later written/modified)
- Boilerplate that the model already incorporated into later work

Be conservative. When in doubt, keep the message.

### Conversation
";

// ── Purge operation types ───────────────────────────────────────────────────

/// A single purge operation submitted by the agent.
#[derive(Debug, Clone)]
pub enum PurgeOp {
    /// Remove an entire message (plus its tool-call/result counterpart).
    Remove { msg_id: usize },
    /// Archive an entire message and its paired tool messages before replacing them with a handle.
    Offload { msg_id: usize },
    /// Regex-replace within a specific content block.
    Replace {
        msg_id: usize,
        block_idx: usize,
        pattern: Regex,
        with: String,
    },
}

/// Result of executing purge operations.
#[derive(Debug, Clone)]
pub struct PurgeResult {
    /// The remaining messages after all operations.
    pub messages: Vec<Message>,
    /// How many messages were removed.
    pub removed_count: usize,
    /// How many replace operations were applied.
    pub replaced_count: usize,
    /// Messages preserved in a durable session artifact instead of active context.
    pub offloaded_count: usize,
}

#[derive(Debug, Clone)]
pub struct PurgePlan {
    pub ops: Vec<PurgeOp>,
    pub preview: String,
}

pub const PREVIEW_QUESTION_ID: &str = "purge_preview";
pub const PREVIEW_REQUEST_ID_PREFIX: &str = "codewhale:purge-preview:";
pub const PREVIEW_APPLY_LABEL: &str = "Apply purge";
pub const PREVIEW_CANCEL_LABEL: &str = "Cancel";

pub fn is_purge_preview_request_id(id: &str) -> bool {
    id.strip_prefix(PREVIEW_REQUEST_ID_PREFIX)
        .is_some_and(|suffix| !suffix.is_empty())
}

pub fn preview_request(preview: &str) -> UserInputRequest {
    UserInputRequest {
        require_typed_answers: false,
        questions: vec![UserInputQuestion {
            header: "Purge preview".to_string(),
            id: PREVIEW_QUESTION_ID.to_string(),
            question: "Apply these context purge operations?".to_string(),
            detail: Some(preview.to_string()),
            intent: None,
            options: vec![
                UserInputOption {
                    label: PREVIEW_APPLY_LABEL.to_string(),
                    description: "Apply the previewed operations to the conversation history"
                        .to_string(),
                },
                UserInputOption {
                    label: PREVIEW_CANCEL_LABEL.to_string(),
                    description: "Keep the conversation history unchanged".to_string(),
                },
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

// ── Event emission helpers ──────────────────────────────────────────────────

/// Emit a `PurgeStarted` event to the UI.
pub async fn emit_purge_started(tx: &Sender<Event>, message: String) {
    let _ = tx.send(Event::PurgeStarted { message }).await;
}

/// Emit a `PurgeCompleted` event to the UI.
pub async fn emit_purge_completed(
    tx: &Sender<Event>,
    messages_before: usize,
    messages_after: usize,
    removed_count: usize,
    replaced_count: usize,
    message: String,
) {
    emit_purge_completed_with_tokens(
        tx,
        messages_before,
        messages_after,
        removed_count,
        replaced_count,
        message,
        None,
    )
    .await;
}

pub async fn emit_purge_completed_with_tokens(
    tx: &Sender<Event>,
    messages_before: usize,
    messages_after: usize,
    removed_count: usize,
    replaced_count: usize,
    message: String,
    tokens: Option<(u64, u64)>,
) {
    let (tokens_before, tokens_after) = match tokens {
        Some((before, after)) => (Some(before), Some(after)),
        None => (None, None),
    };
    let _ = tx
        .send(Event::PurgeCompleted {
            messages_before,
            messages_after,
            removed_count,
            replaced_count,
            message,
            tokens_before,
            tokens_after,
        })
        .await;
}

/// Emit a `PurgeFailed` event to the UI.
pub async fn emit_purge_failed(tx: &Sender<Event>, message: String) {
    let _ = tx.send(Event::PurgeFailed { message }).await;
}

// ── Prompt builder ──────────────────────────────────────────────────────────

/// Build the purge request user message — a formatted listing of the current
/// conversation with ephemeral sequential IDs.
pub fn build_purge_prompt(messages: &[Message]) -> String {
    let mut buf = String::with_capacity(messages.len().saturating_mul(256));
    buf.push_str(PURGE_INSTRUCTIONS);

    for (idx, msg) in messages.iter().enumerate() {
        let msg_id = idx + 1; // 1‑based for the agent
        if msg.role == "user" {
            // User messages: always a single block — omit block index.
            format_user_message(&mut buf, msg_id, msg);
        } else {
            // Assistant messages: may be multi‑block — show block indices.
            let _ = writeln!(buf, "[{msg_id}] {role}", role = msg.role);
            for (blk_idx, block) in msg.content.iter().enumerate() {
                format_content_block(&mut buf, blk_idx, block);
            }
            buf.push('\n');
        }
    }

    buf
}

pub fn tokens_after_first_change(before: &[Message], after: &[Message]) -> usize {
    let unchanged = before
        .iter()
        .zip(after)
        .take_while(|(old, new)| old == new)
        .count();
    after[unchanged..]
        .iter()
        .map(|message| crate::compaction::estimate_tokens_for_message(message, true))
        .sum()
}

pub fn format_prune_context_index(messages: &[Message], protected_from: usize) -> String {
    let mut buf = String::with_capacity(messages.len().saturating_mul(160));
    let _ = writeln!(
        buf,
        "Conversation messages ({} total; IDs >= {} are protected active-turn messages):",
        messages.len(),
        protected_from.saturating_add(1),
    );
    buf.push_str("Applying a change rewrites history: the next request resends everything after the earliest changed message without provider cache reuse.\n");
    let token_estimates: Vec<_> = messages
        .iter()
        .map(|msg| crate::compaction::estimate_tokens_for_message(msg, true))
        .collect();
    append_offload_advice(&mut buf, messages, &token_estimates, protected_from);
    for (idx, msg) in messages.iter().enumerate() {
        let msg_id = idx + 1;
        let approx_tokens = token_estimates[idx];
        let protected = if idx >= protected_from {
            " [protected: active turn]"
        } else {
            ""
        };
        if msg.role == Role::User {
            let _ = write!(buf, "[{msg_id}] user (~{approx_tokens} tok){protected} ");
            match msg.content.first() {
                Some(ContentBlock::Text { text, .. }) => {
                    let snippet = truncate_str(text, TEXT_SNIPPET_CHARS);
                    let _ = writeln!(buf, "Text ({} chars): \"{snippet}\"", text.len());
                }
                Some(ContentBlock::ToolResult {
                    content,
                    tool_use_id,
                    ..
                }) => {
                    let snippet = truncate_str(content, TOOL_RESULT_SNIPPET_CHARS);
                    let _ = writeln!(
                        buf,
                        "ToolResult (id={tool_use_id}, {} chars): \"{snippet}\"",
                        content.len(),
                    );
                }
                _ => {
                    let _ = writeln!(buf, "(non-text block)");
                }
            }
        } else {
            let _ = writeln!(
                buf,
                "[{msg_id}] {} (~{approx_tokens} tok){protected}",
                msg.role
            );
            for (blk_idx, block) in msg.content.iter().enumerate() {
                format_content_block(&mut buf, blk_idx, block);
            }
        }
    }
    buf
}

fn append_offload_advice(
    buf: &mut String,
    messages: &[Message],
    token_estimates: &[usize],
    protected_from: usize,
) {
    const MIN_RESULT_BYTES: usize = 4_096;
    const MAX_SUGGESTIONS: usize = 4;

    let pairs = ToolPairs::new(messages);
    let mut visited = vec![false; messages.len()];
    let mut pending = Vec::new();
    let mut members = Vec::new();
    let mut suggestions = Vec::new();
    let example_handle = codewhale_runtime::artifacts::artifact_id_for_tool_call(
        "purge_00000000-0000-0000-0000-000000000000",
    );
    for first in 0..protected_from.min(messages.len()) {
        if visited[first] || pairs.neighbors[first].is_empty() {
            continue;
        }
        visited[first] = true;
        pending.push(first);
        members.clear();
        members.push(first);
        pairs.walk(&mut pending, |idx| {
            if std::mem::replace(&mut visited[idx], true) {
                return false;
            }
            members.push(idx);
            true
        });

        let result_bytes = members.iter().try_fold(0usize, |total, &idx| {
            if idx >= protected_from {
                return None;
            }
            offload_advice_result_bytes(&messages[idx], pairs.paired_blocks[idx])
                .map(|bytes| total.saturating_add(bytes))
        });
        if result_bytes.is_none_or(|bytes| bytes < MIN_RESULT_BYTES) {
            continue;
        }

        let archived_tokens = members
            .iter()
            .map(|&idx| token_estimates[idx])
            .fold(0usize, usize::saturating_add);
        let pointer_tokens = crate::compaction::estimate_message_text_tokens(
            &offloaded_context_pointer(members.len(), &example_handle),
        );
        let savings = archived_tokens.saturating_sub(pointer_tokens);
        if savings == 0 {
            continue;
        }
        let last = members.iter().max().copied().unwrap_or(first);
        let earliest = members.iter().min().copied().unwrap_or(first);
        let resent = token_estimates[earliest..]
            .iter()
            .fold(0usize, |total, &tokens| total.saturating_add(tokens))
            .saturating_sub(savings);
        suggestions.push((Reverse(savings), last, first, members.len(), resent));
        suggestions.sort_unstable();
        suggestions.truncate(MAX_SUGGESTIONS);
    }

    if suggestions.is_empty() {
        return;
    }
    buf.push_str("Suggested durable offloads for this snapshot:\n");
    for (Reverse(savings), _, first, count, resent) in suggestions {
        let _ = writeln!(
            buf,
            r#"- {{"op":"offload","msg":{}}} — {count} paired messages, ~{savings} context tokens freed, ~{resent} later tokens resent uncached. Original messages remain retrievable."#,
            first + 1,
        );
    }
    buf.push('\n');
}

fn offload_advice_result_bytes(message: &Message, paired_blocks: usize) -> Option<usize> {
    let mut bytes = 0usize;
    let mut tool_blocks = 0usize;
    for block in &message.content {
        match (&message.role, block) {
            (Role::Assistant, ContentBlock::Thinking { .. }) => {}
            (Role::Assistant, ContentBlock::ToolUse { .. }) => tool_blocks += 1,
            (
                Role::User,
                ContentBlock::ToolResult {
                    content, is_error, ..
                },
            ) if *is_error != Some(true) => {
                tool_blocks += 1;
                bytes = bytes.saturating_add(content.len());
            }
            _ => return None,
        }
    }
    (tool_blocks > 0 && tool_blocks == paired_blocks).then_some(bytes)
}

pub fn prune_ops_touch_protected_range(
    messages: &[Message],
    ops: &[PurgeOp],
    protected_from: usize,
) -> bool {
    let mut touched: FastHashSet<usize> = FastHashSet::default();
    for op in ops {
        let msg_id = match op {
            PurgeOp::Remove { msg_id }
            | PurgeOp::Offload { msg_id }
            | PurgeOp::Replace { msg_id, .. } => *msg_id,
        };
        let Some(idx) = msg_id.checked_sub(1) else {
            return true;
        };
        if idx >= messages.len() || idx >= protected_from {
            return true;
        }
        touched.insert(idx);
    }
    cascade_tool_pair_removals(messages, &mut touched);
    touched.iter().any(|&idx| idx >= protected_from)
}

fn format_user_message(buf: &mut String, msg_id: usize, msg: &Message) {
    let block = msg.content.first();
    match block {
        Some(ContentBlock::Text { text, .. }) => {
            let snippet = truncate_str(text, TEXT_SNIPPET_CHARS);
            let _ = writeln!(
                buf,
                "[{msg_id}] user  Text ({len} chars): \"{snippet}\"",
                len = text.len()
            );
        }
        Some(ContentBlock::ToolResult {
            content,
            tool_use_id,
            ..
        }) => {
            let snippet = truncate_str(content, TOOL_RESULT_SNIPPET_CHARS);
            let _ = writeln!(
                buf,
                "[{msg_id}] user  ToolResult (id={tool_use_id}, {len} chars): \"{snippet}\"",
                len = content.len(),
            );
        }
        _ => {
            let _ = writeln!(buf, "[{msg_id}] user  (non‑text block)");
        }
    }
}

fn format_content_block(buf: &mut String, blk_idx: usize, block: &ContentBlock) {
    match block {
        ContentBlock::Text { text, .. } => {
            let snippet = truncate_str(text, TEXT_SNIPPET_CHARS);
            let _ = writeln!(
                buf,
                "  [{blk_idx}] Text ({len} chars): \"{snippet}\"",
                len = text.len(),
            );
        }
        ContentBlock::Thinking { .. } => {
            // Omit thinking blocks — API-mandated on tool-call messages;
            // the agent cannot remove them, so listing them only adds noise.
        }
        ContentBlock::ToolUse {
            name, input, id, ..
        } => {
            let args = serde_json::to_string(input).unwrap_or_default();
            let args_preview = truncate_str(&args, TOOL_USE_ARGS_CHARS);
            let _ = writeln!(
                buf,
                "  [{blk_idx}] ToolUse ({name}, id={id}, args={args_preview})"
            );
        }
        ContentBlock::ToolResult {
            content,
            tool_use_id,
            ..
        } => {
            let snippet = truncate_str(content, TOOL_RESULT_SNIPPET_CHARS);
            let _ = writeln!(
                buf,
                "  [{blk_idx}] ToolResult (id={tool_use_id}, {len} chars): \"{snippet}\"",
                len = content.len(),
            );
        }
        ContentBlock::ServerToolUse {
            name, input, id, ..
        } => {
            let args = serde_json::to_string(input).unwrap_or_default();
            let args_preview = truncate_str(&args, TOOL_USE_ARGS_CHARS);
            let _ = writeln!(
                buf,
                "  [{blk_idx}] ServerToolUse ({name}, id={id}, args={args_preview})"
            );
        }
        ContentBlock::ToolSearchToolResult {
            tool_use_id,
            content,
            ..
        } => {
            let snippet = truncate_str(&content.to_string(), TOOL_RESULT_SNIPPET_CHARS);
            let _ = writeln!(
                buf,
                "  [{blk_idx}] ToolSearchToolResult (id={tool_use_id}, content={snippet})"
            );
        }
        ContentBlock::CodeExecutionToolResult {
            tool_use_id,
            content,
            ..
        } => {
            let snippet = truncate_str(&content.to_string(), TOOL_RESULT_SNIPPET_CHARS);
            let _ = writeln!(
                buf,
                "  [{blk_idx}] CodeExecutionToolResult (id={tool_use_id}, content={snippet})"
            );
        }
        ContentBlock::WebSearchToolResult {
            tool_use_id,
            content,
            ..
        } => {
            let snippet = truncate_str(&content.to_string(), TOOL_RESULT_SNIPPET_CHARS);
            let _ = writeln!(
                buf,
                "  [{blk_idx}] WebSearchToolResult (id={tool_use_id}, content={snippet})"
            );
        }
        ContentBlock::WebFetchToolResult {
            tool_use_id,
            content,
            ..
        } => {
            let snippet = truncate_str(&content.to_string(), TOOL_RESULT_SNIPPET_CHARS);
            let _ = writeln!(
                buf,
                "  [{blk_idx}] WebFetchToolResult (id={tool_use_id}, content={snippet})"
            );
        }
        ContentBlock::WebSearchCall {
            id, kind, status, ..
        } => {
            let _ = writeln!(
                buf,
                "  [{blk_idx}] WebSearchCall (id={}, kind={}, status={})",
                id,
                kind.as_deref().unwrap_or(""),
                status
            );
        }
        ContentBlock::ServerToolCalls { steps } => {
            let _ = writeln!(buf, "  [{blk_idx}] ServerToolCalls (steps={})", steps.len());
        }
        ContentBlock::File { file_id } => {
            let _ = writeln!(buf, "  [{blk_idx}] File (file_id={file_id})");
        }
        ContentBlock::ImageUrl { .. } => {}
    }
}

fn truncate_str(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let take = max_chars.saturating_sub(3);
    let mut out: String = text.chars().take(take).collect();
    out.push_str("...");
    out
}

// ── Operation parser ────────────────────────────────────────────────────────

/// Parse the `purge_context` tool input JSON into a list of validated
/// `PurgeOp`s. Returns an error string on invalid input.
pub fn parse_purge_operations(
    input: &serde_json::Value,
    message_count: usize,
) -> Result<Vec<PurgeOp>, String> {
    let ops = input
        .get("operations")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "missing or invalid 'operations' array".to_string())?;

    let mut parsed = Vec::with_capacity(ops.len());

    for (i, op) in ops.iter().enumerate() {
        let op_type = op
            .get("op")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("operation[{i}]: missing 'op' field"))?;

        let msg = op
            .get("msg")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("operation[{i}]: missing or invalid 'msg'"))?;

        let msg_id = usize::try_from(msg).unwrap_or(usize::MAX);
        if msg_id == 0 || msg_id > message_count {
            return Err(format!(
                "operation[{i}]: msg {msg} out of range (1–{message_count})"
            ));
        }

        match op_type {
            "remove" => {
                parsed.push(PurgeOp::Remove { msg_id });
            }
            "offload" => parsed.push(PurgeOp::Offload { msg_id }),
            "replace" => {
                let block_idx = op
                    .get("block")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize)
                    .ok_or_else(|| format!("operation[{i}]: 'replace' requires 'block'"))?;

                let pattern_str = op
                    .get("pattern")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| format!("operation[{i}]: 'replace' requires 'pattern'"))?;

                let with = op
                    .get("with")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();

                let pattern = compile_user_regex(pattern_str)
                    .map_err(|e| format!("operation[{i}]: invalid regex pattern: {e}"))?;

                parsed.push(PurgeOp::Replace {
                    msg_id,
                    block_idx,
                    pattern,
                    with,
                });
            }
            other => {
                return Err(format!(
                    "operation[{i}]: unknown op '{other}' (expected 'remove', 'replace' or 'offload')"
                ));
            }
        }
    }

    Ok(parsed)
}

// ── Operation executor ──────────────────────────────────────────────────────

/// Execute a list of purge operations against the message history.
///
pub fn execute_purge_operations(
    messages: &[Message],
    ops: &[PurgeOp],
    session_id: &str,
) -> Result<PurgeResult, String> {
    let PurgeExpansion {
        offloaded, removed, ..
    } = expand_purge_targets(messages, ops);
    // Publish original, full-fidelity messages before any destructive operation.
    // Failure leaves the caller's conversation intact, including mixed operations.
    let mut pointer = if offloaded.is_empty() {
        None
    } else {
        Some(publish_offloaded_context(session_id, messages, &offloaded)?)
    };
    let mut msgs = messages.to_vec();
    let mut replaced_count = 0usize;

    for op in ops {
        match op {
            PurgeOp::Remove { .. } | PurgeOp::Offload { .. } => {}
            PurgeOp::Replace {
                msg_id,
                block_idx,
                pattern,
                with,
            } => {
                let idx = msg_id.saturating_sub(1);
                if idx >= msgs.len() || offloaded.contains(&idx) {
                    continue;
                }
                if let Some(block) = msgs[idx].content.get_mut(*block_idx) {
                    let old_text = block_content_text(block).to_string();
                    let new_text = pattern.replace_all(&old_text, with.as_str()).to_string();
                    apply_block_replacement(block, &new_text);
                    replaced_count = replaced_count.saturating_add(1);
                }
            }
        }
    }

    // Archival takes precedence over remove/replace when a paired group overlaps.
    let removed_count = removed.len();
    let first_offloaded = offloaded.iter().min().copied();
    let mut retained = Vec::with_capacity(msgs.len());
    for (idx, msg) in msgs.into_iter().enumerate() {
        if Some(idx) == first_offloaded
            && let Some(text) = pointer.take()
        {
            retained.push(Message {
                role: messages[idx].role.clone(),
                content: vec![ContentBlock::Text {
                    text,
                    cache_control: None,
                }],
            });
        }
        if !offloaded.contains(&idx) && !removed.contains(&idx) {
            retained.push(msg);
        }
    }

    Ok(PurgeResult {
        messages: retained,
        removed_count,
        replaced_count,
        offloaded_count: offloaded.len(),
    })
}

fn publish_offloaded_context(
    session_id: &str,
    messages: &[Message],
    selected: &FastHashSet<usize>,
) -> Result<String, String> {
    use crate::tools::large_output_router::{
        EvidenceArtifact, EvidenceRetentionState, publish_evidence_metadata, unix_millis_now,
    };
    let archived: Vec<_> = messages
        .iter()
        .enumerate()
        .filter(|(idx, _)| selected.contains(idx))
        .map(|(idx, message)| serde_json::json!({"message_id": idx + 1, "message": message}))
        .collect();
    let bytes = serde_json::to_vec_pretty(&serde_json::json!({
        "schema_version": 1,
        "messages": archived,
    }))
    .map_err(|err| format!("Could not encode offloaded context; history unchanged: {err}"))?;
    let call_id = format!("purge_{}", uuid::Uuid::new_v4());
    let handle = codewhale_runtime::artifacts::artifact_id_for_tool_call(&call_id);
    let metadata = EvidenceArtifact {
        handle: handle.clone(),
        digest: codewhale_runtime::hashing::sha256_hex(&bytes),
        size_bytes: bytes.len().try_into().unwrap_or(u64::MAX),
        content_type: "application/json".to_string(),
        tool_name: "purge_context".to_string(),
        call_id,
        origin_session: session_id.to_string(),
        generation: 1,
        redacted: false,
        encoding: "utf-8".to_string(),
        retention_state: EvidenceRetentionState::Live,
        created_at_unix_ms: unix_millis_now(),
        // This is the only full copy after offload: retain it with the session.
        retain_until_unix_ms: u64::MAX,
        storage_path: codewhale_runtime::artifacts::session_artifact_relative_path(&handle),
    };
    publish_evidence_metadata(session_id, &metadata)
        .and_then(|_| {
            codewhale_runtime::artifacts::write_session_artifact_immutable(
                session_id, &handle, &bytes,
            )
        })
        .map_err(|err| format!("Could not store offloaded context; history unchanged: {err}"))?;
    Ok(offloaded_context_pointer(selected.len(), &handle))
}

fn offloaded_context_pointer(count: usize, handle: &str) -> String {
    format!(
        "[Offloaded context: {count} messages preserved exactly in session artifact {handle}, generation 1. \
         Use retrieve_tool_result with ref={handle}, mode=query/lines to inspect, or mode=bytes for exact recovery. \
         The archive includes original message IDs and complete content blocks. Retained until this session is deleted.]"
    )
}

/// Close removal under unambiguous call/result pairing.
fn cascade_tool_pair_removals(messages: &[Message], remove_set: &mut FastHashSet<usize>) {
    if !remove_set.is_empty() {
        ToolPairs::new(messages).close(remove_set);
    }
}

struct PurgeExpansion {
    offloaded: FastHashSet<usize>,
    removed: FastHashSet<usize>,
    implicit_offloads: Vec<(usize, usize)>,
    implicit_removals: Vec<(usize, usize)>,
}

fn expand_purge_targets(messages: &[Message], ops: &[PurgeOp]) -> PurgeExpansion {
    let mut direct_offloads: FastHashSet<usize> = FastHashSet::default();
    let mut direct_removals: FastHashSet<usize> = FastHashSet::default();
    for op in ops {
        match op {
            PurgeOp::Offload { msg_id } => {
                if let Some(idx) = msg_id.checked_sub(1).filter(|idx| *idx < messages.len()) {
                    direct_offloads.insert(idx);
                }
            }
            PurgeOp::Remove { msg_id } => {
                let idx = msg_id.saturating_sub(1);
                if idx < messages.len() {
                    direct_removals.insert(idx);
                }
            }
            PurgeOp::Replace { .. } => {}
        }
    }
    if direct_offloads.is_empty() && direct_removals.is_empty() {
        return PurgeExpansion {
            offloaded: FastHashSet::default(),
            removed: FastHashSet::default(),
            implicit_offloads: Vec::new(),
            implicit_removals: Vec::new(),
        };
    }

    let pairs = ToolPairs::new(messages);
    let mut offloaded = direct_offloads.clone();
    let offload_parents = pairs.close_with_parents(&mut offloaded);
    let mut removed = direct_removals.clone();
    let remove_parents = pairs.close_with_parents(&mut removed);
    removed.retain(|idx| !offloaded.contains(idx));

    let mut implicit_offloads: Vec<(usize, usize)> = offloaded
        .iter()
        .filter(|idx| !direct_offloads.contains(idx))
        .map(|idx| (*idx, offload_parents.get(idx).copied().unwrap_or(*idx)))
        .collect();
    implicit_offloads.sort_unstable();
    let mut implicit_removals: Vec<(usize, usize)> = removed
        .iter()
        .filter(|idx| !direct_removals.contains(idx))
        .map(|idx| (*idx, remove_parents.get(idx).copied().unwrap_or(*idx)))
        .collect();
    implicit_removals.sort_unstable();

    PurgeExpansion {
        offloaded,
        removed,
        implicit_offloads,
        implicit_removals,
    }
}

struct ToolPairs {
    neighbors: Vec<Vec<usize>>,
    paired_blocks: Vec<usize>,
}

impl ToolPairs {
    fn new(messages: &[Message]) -> Self {
        let mut call_id_to_idx = FastHashMap::default();
        let mut result_id_to_idx = FastHashMap::default();
        for (idx, msg) in messages.iter().enumerate() {
            for block in &msg.content {
                let Some(key) = block
                    .tool_call_key()
                    .filter(|key| !key.as_str().trim().is_empty())
                else {
                    continue;
                };
                let (map, provider_id) = match block {
                    ContentBlock::ToolUse { id, .. } | ContentBlock::ServerToolUse { id, .. } => {
                        (&mut call_id_to_idx, id.as_str())
                    }
                    ContentBlock::ToolResult { tool_use_id, .. }
                    | ContentBlock::ToolSearchToolResult { tool_use_id, .. }
                    | ContentBlock::CodeExecutionToolResult { tool_use_id, .. }
                    | ContentBlock::WebSearchToolResult { tool_use_id, .. }
                    | ContentBlock::WebFetchToolResult { tool_use_id, .. } => {
                        (&mut result_id_to_idx, tool_use_id.as_str())
                    }
                    _ => continue,
                };
                map.entry(key)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some((idx, provider_id)));
            }
        }

        let mut pairs = Self {
            neighbors: vec![Vec::new(); messages.len()],
            paired_blocks: vec![0; messages.len()],
        };
        for (key, call) in call_id_to_idx {
            if let (Some((call_idx, call_id)), Some(Some((result_idx, result_id)))) =
                (call, result_id_to_idx.get(&key).copied())
                && call_id == result_id
            {
                pairs.neighbors[call_idx].push(result_idx);
                pairs.neighbors[result_idx].push(call_idx);
                if call_idx < result_idx && !call_id.trim().is_empty() {
                    pairs.paired_blocks[call_idx] += 1;
                    pairs.paired_blocks[result_idx] += 1;
                }
            }
        }
        for neighbors in &mut pairs.neighbors {
            neighbors.sort_unstable();
        }
        pairs
    }

    fn close(&self, selected: &mut FastHashSet<usize>) {
        let mut pending: Vec<_> = selected.iter().copied().collect();
        self.walk(&mut pending, |idx| selected.insert(idx));
    }

    fn close_with_parents(&self, selected: &mut FastHashSet<usize>) -> FastHashMap<usize, usize> {
        let mut parent = FastHashMap::default();
        let mut pending: Vec<_> = selected.iter().copied().collect();
        pending.sort_unstable();
        pending.reverse();
        while let Some(idx) = pending.pop() {
            for &paired in &self.neighbors[idx] {
                if selected.insert(paired) {
                    parent.insert(paired, idx);
                    pending.push(paired);
                }
            }
        }
        parent
    }

    fn walk(&self, pending: &mut Vec<usize>, mut visit: impl FnMut(usize) -> bool) {
        while let Some(idx) = pending.pop() {
            for &paired in &self.neighbors[idx] {
                if visit(paired) {
                    pending.push(paired);
                }
            }
        }
    }
}

fn block_content_text(block: &ContentBlock) -> &str {
    match block {
        ContentBlock::Text { text, .. } => text,
        ContentBlock::ToolResult { content, .. } => content,
        _ => "",
    }
}

fn apply_block_replacement(block: &mut ContentBlock, new_text: &str) {
    match block {
        ContentBlock::Text { text, .. } => {
            *text = new_text.to_string();
        }
        ContentBlock::ToolResult { content, .. } => {
            *content = new_text.to_string();
        }
        _ => {}
    }
}

// ── Tool definition builder ──────────────────────────────────────────────────

/// Build the `purge_context` tool definition sent to the model during a purge
/// turn. This tool is ad-hoc — it is not registered in the normal tool catalog
/// and has no dispatch handler.
pub fn build_purge_tool() -> Tool {
    Tool {
        tool_type: None,
        name: "purge_context".to_string(),
        description: "Remove, condense, or durably offload conversation history to free context window space."
            .to_string(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "operations": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "op": {"type": "string", "enum": ["remove", "replace", "offload"]},
                            "msg": {"type": "integer"},
                            "block": {"type": "integer"},
                            "pattern": {"type": "string"},
                            "with": {"type": "string"}
                        },
                        "required": ["op", "msg"]
                    }
                }
            },
            "required": ["operations"]
        }),
        allowed_callers: None,
        defer_loading: None,
        input_examples: None,
        strict: Some(true),
        cache_control: None,
    }
}

// ── Orchestration ────────────────────────────────────────────────────────────

pub async fn plan_purge(
    client: &dyn ModelClient,
    provider: ProviderKind,
    messages: &[Message],
    model: &str,
    reasoning_effort: Option<String>,
    max_tokens: u32,
    accounting_origin: Option<crate::cost_status::NativeUsageOrigin>,
) -> Result<PurgePlan, String> {
    // 1. Build the purge prompt from the current conversation.
    let prompt = build_purge_prompt(messages);

    // 2. Clone messages and inject the prompt as a user message.
    let mut request_messages = messages.to_vec();
    request_messages.push(Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: prompt,
            cache_control: None,
        }],
    });

    // 3. Build the tool definition and the request.
    let purge_tool = build_purge_tool();
    let max_tokens = crate::route_budget::request_output_cap_for_input(
        provider,
        model,
        client.route_limits(),
        max_tokens,
        u64::try_from(crate::compaction::estimate_request_input_tokens(
            &request_messages,
            None,
            Some(std::slice::from_ref(&purge_tool)),
        ))
        .unwrap_or(u64::MAX),
    )
    .ok_or_else(|| {
        "Purge request does not fit this model's context window; the conversation was not changed"
            .to_string()
    })?;
    let request = MessageRequest {
        model: model.to_string(),
        messages: request_messages,
        max_tokens,
        system: None,
        tools: Some(vec![purge_tool]),
        tool_choice: None,
        metadata: None,
        thinking: None,
        reasoning_effort,
        stream: Some(false),
        temperature: None,
        top_p: None,
        safety_check: None,
        title: None,
    };

    let cost_scope = accounting_origin.as_ref().map_or_else(
        crate::cost_status::scope_token,
        crate::cost_status::NativeUsageOrigin::scope,
    );
    let cost_route = client.effective_route_envelope(model, chrono::Utc::now());
    let source = crate::cost_status::NativeUsageSource::capture_with_origin(
        format!("purge:{}", uuid::Uuid::new_v4()),
        crate::cost_status::UsageSpendOwner::Auxiliary,
        accounting_origin,
    );
    let observation = source.observation();
    let wire = observation.wire_observations.clone();
    let response = crate::llm_client::observe_request_retries(
        Some(observation),
        client.create_message(request),
    )
    .await;
    let wire = wire.drain();
    let record = source.response_record(&cost_route, &response, &wire);
    crate::cost_status::record_runtime_usage_async(cost_scope, source.origin(), &record).await;
    let response = response.map_err(|error| format!("Purge API error: {error}"))?;

    // A truncated response can still carry a complete-looking `purge_context`
    // call; executing it would mutate the session from incomplete output.
    if codewhale_models::is_incomplete_stop_reason(response.stop_reason.as_deref()) {
        return Err(format!(
            "Purge model response incomplete: provider stop reason `{}`; no purge was applied.",
            codewhale_models::stop_reason_detail(response.stop_reason.as_deref())
        ));
    }

    if let Some(warning) = response.tool_projection_warning {
        return Err(crate::core::events::render_tool_projection_warning(
            &warning,
        ));
    }

    // 5. Find the `purge_context` tool call in the response.
    let tool_input = response.content.iter().find_map(|block| {
        if let ContentBlock::ToolUse { name, input, .. } = block
            && name == "purge_context"
        {
            return Some(input.clone());
        }
        None
    });

    match tool_input {
        Some(input) => {
            let ops = parse_purge_operations(&input, messages.len())
                .map_err(|e| format!("Purge parse error: {e}"))?;
            let preview = format_purge_preview(messages, &ops);
            Ok(PurgePlan { ops, preview })
        }
        None => Err("Purge: model did not call purge_context tool".to_string()),
    }
}

pub fn apply_purge(
    messages: &[Message],
    plan: &PurgePlan,
    session_id: &str,
) -> Result<PurgeResult, String> {
    execute_purge_operations(messages, &plan.ops, session_id)
}

fn format_purge_preview(messages: &[Message], ops: &[PurgeOp]) -> String {
    let expansion = expand_purge_targets(messages, ops);
    let mut buf = String::new();
    let ops_count = ops.len().to_string();
    let messages_count = messages.len().to_string();
    let _ = writeln!(
        buf,
        "{}",
        fill_template(
            &tr(Locale::En, MessageId::PurgePreviewSummary),
            &[
                ("ops", ops_count.as_str()),
                ("messages", messages_count.as_str()),
            ]
        )
    );
    for op in ops {
        match op {
            PurgeOp::Remove { msg_id } => {
                let _ = writeln!(
                    buf,
                    "{}",
                    purge_target_line(MessageId::PurgePreviewRemove, *msg_id, messages)
                );
            }
            PurgeOp::Offload { msg_id } => {
                let _ = writeln!(
                    buf,
                    "{}",
                    purge_target_line(MessageId::PurgePreviewOffload, *msg_id, messages)
                );
            }
            PurgeOp::Replace {
                msg_id,
                block_idx,
                pattern,
                with,
            } => {
                let _ = writeln!(
                    buf,
                    "{}",
                    replace_preview_line(*msg_id, *block_idx, pattern, with, messages)
                );
            }
        }
    }
    let mut implicit: Vec<(usize, MessageId, usize)> = expansion
        .implicit_removals
        .iter()
        .map(|&(idx, paired)| (idx, MessageId::PurgePreviewPairedRemove, paired))
        .chain(
            expansion
                .implicit_offloads
                .iter()
                .map(|&(idx, paired)| (idx, MessageId::PurgePreviewPairedOffload, paired)),
        )
        .collect();
    implicit.sort_unstable_by_key(|(idx, ..)| *idx);
    if !implicit.is_empty() {
        let _ = writeln!(
            buf,
            "{}",
            tr(Locale::En, MessageId::PurgePreviewPairedHeader)
        );
        for (idx, id, paired) in implicit {
            let _ = writeln!(
                buf,
                "{}",
                paired_target_line(id, idx + 1, paired + 1, messages)
            );
        }
    }
    buf
}

fn describe_purge_target(messages: &[Message], msg_id: usize) -> (String, String) {
    let Some(message) = msg_id.checked_sub(1).and_then(|idx| messages.get(idx)) else {
        return (String::new(), String::new());
    };
    let snippet = message
        .content
        .first()
        .map(block_content_text)
        .unwrap_or_default();
    let role = escape_preview_text(&message.role.to_string());
    let snippet = escape_preview_text(&truncate_str(snippet, TEXT_SNIPPET_CHARS));
    (role, snippet)
}

fn purge_target_line(id: MessageId, msg_id: usize, messages: &[Message]) -> String {
    let msg_id_text = msg_id.to_string();
    let (role, snippet) = describe_purge_target(messages, msg_id);
    fill_template(
        &tr(Locale::En, id),
        &[
            ("id", msg_id_text.as_str()),
            ("role", role.as_str()),
            ("snippet", snippet.as_str()),
        ],
    )
}

fn paired_target_line(id: MessageId, msg_id: usize, paired: usize, messages: &[Message]) -> String {
    let msg_id_text = msg_id.to_string();
    let paired_text = paired.to_string();
    let (role, snippet) = describe_purge_target(messages, msg_id);
    fill_template(
        &tr(Locale::En, id),
        &[
            ("id", msg_id_text.as_str()),
            ("paired", paired_text.as_str()),
            ("role", role.as_str()),
            ("snippet", snippet.as_str()),
        ],
    )
}

fn replace_preview_line(
    msg_id: usize,
    block_idx: usize,
    pattern: &Regex,
    with: &str,
    messages: &[Message],
) -> String {
    let msg_id_text = msg_id.to_string();
    let block_text = block_idx.to_string();
    let pattern_text = escape_preview_text(&truncate_str(pattern.as_str(), 80));
    let with_text = escape_preview_text(&truncate_str(with, 80));
    let line = fill_template(
        &tr(Locale::En, MessageId::PurgePreviewReplace),
        &[
            ("id", msg_id_text.as_str()),
            ("block", block_text.as_str()),
            ("pattern", pattern_text.as_str()),
            ("with", with_text.as_str()),
        ],
    );
    match matched_preview(msg_id, block_idx, pattern, messages) {
        Some(MatchedPreview { text, occurrences }) => {
            let count_text = occurrences.to_string();
            let segment = fill_template(
                &tr(Locale::En, MessageId::PurgePreviewReplaceMatched),
                &[("matched", text.as_str()), ("count", count_text.as_str())],
            );
            format!("{line} {segment}")
        }
        None => {
            let segment = tr(Locale::En, MessageId::PurgePreviewReplaceNoMatch);
            format!("{line} {segment}")
        }
    }
}

struct MatchedPreview {
    text: String,
    occurrences: usize,
}

fn matched_preview(
    msg_id: usize,
    block_idx: usize,
    pattern: &Regex,
    messages: &[Message],
) -> Option<MatchedPreview> {
    let text = messages
        .get(msg_id.saturating_sub(1))
        .and_then(|message| message.content.get(block_idx))
        .map(block_content_text)?;
    let mut matches = pattern.find_iter(text);
    let first = matches.next()?;
    Some(MatchedPreview {
        text: escape_preview_text(&truncate_str(first.as_str(), TEXT_SNIPPET_CHARS)),
        occurrences: 1 + matches.count(),
    })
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

pub fn localize_purge_preview(preview: &str, locale: Locale) -> String {
    if locale == Locale::En {
        return preview.to_string();
    }
    localize_purge_preview_with(preview, locale, &PurgePreviewTemplates::english())
}

fn localize_purge_preview_with(
    preview: &str,
    locale: Locale,
    templates: &PurgePreviewTemplates,
) -> String {
    let body = preview.strip_suffix('\n').unwrap_or(preview);
    let trailing_newline = body.len() != preview.len();
    let mut out = String::with_capacity(preview.len());
    for (idx, line) in body.split('\n').enumerate() {
        let Some(localized) = localize_purge_preview_line(line, locale, templates) else {
            return preview.to_string();
        };
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&localized);
    }
    if trailing_newline {
        out.push('\n');
    }
    out
}

fn localize_purge_preview_line(
    line: &str,
    locale: Locale,
    templates: &PurgePreviewTemplates,
) -> Option<String> {
    if line.is_empty() {
        return Some(String::new());
    }
    parse_purge_preview_line(line, templates).map(|parsed| parsed.render(locale))
}

struct PurgePreviewTemplates {
    summary: String,
    remove: String,
    offload: String,
    replace: String,
    replace_matched: String,
    replace_no_match: String,
    paired_header: String,
    paired_remove: String,
    paired_offload: String,
}

impl PurgePreviewTemplates {
    fn english() -> Self {
        Self {
            summary: tr(Locale::En, MessageId::PurgePreviewSummary).into_owned(),
            remove: tr(Locale::En, MessageId::PurgePreviewRemove).into_owned(),
            offload: tr(Locale::En, MessageId::PurgePreviewOffload).into_owned(),
            replace: tr(Locale::En, MessageId::PurgePreviewReplace).into_owned(),
            replace_matched: tr(Locale::En, MessageId::PurgePreviewReplaceMatched).into_owned(),
            replace_no_match: tr(Locale::En, MessageId::PurgePreviewReplaceNoMatch).into_owned(),
            paired_header: tr(Locale::En, MessageId::PurgePreviewPairedHeader).into_owned(),
            paired_remove: tr(Locale::En, MessageId::PurgePreviewPairedRemove).into_owned(),
            paired_offload: tr(Locale::En, MessageId::PurgePreviewPairedOffload).into_owned(),
        }
    }
}

enum PurgePreviewLine {
    Summary {
        ops: String,
        messages: String,
    },
    Target {
        id: MessageId,
        msg_id: String,
        role: String,
        snippet: String,
    },
    Paired {
        id: MessageId,
        msg_id: String,
        paired: String,
        role: String,
        snippet: String,
    },
    PairedHeader,
    Replace {
        msg_id: String,
        block: String,
        pattern: String,
        with: String,
        outcome: ReplaceOutcome,
    },
}

enum ReplaceOutcome {
    Matched { matched: String, count: String },
    NoMatch,
    Absent,
}

impl PurgePreviewLine {
    fn render(&self, locale: Locale) -> String {
        match self {
            Self::Summary { ops, messages } => fill_template(
                &tr(locale, MessageId::PurgePreviewSummary),
                &[("ops", ops.as_str()), ("messages", messages.as_str())],
            ),
            Self::Target {
                id,
                msg_id,
                role,
                snippet,
            } => fill_template(
                &tr(locale, *id),
                &[
                    ("id", msg_id.as_str()),
                    ("role", role.as_str()),
                    ("snippet", snippet.as_str()),
                ],
            ),
            Self::Paired {
                id,
                msg_id,
                paired,
                role,
                snippet,
            } => fill_template(
                &tr(locale, *id),
                &[
                    ("id", msg_id.as_str()),
                    ("paired", paired.as_str()),
                    ("role", role.as_str()),
                    ("snippet", snippet.as_str()),
                ],
            ),
            Self::PairedHeader => tr(locale, MessageId::PurgePreviewPairedHeader).into_owned(),
            Self::Replace {
                msg_id,
                block,
                pattern,
                with,
                outcome,
            } => {
                let line = fill_template(
                    &tr(locale, MessageId::PurgePreviewReplace),
                    &[
                        ("id", msg_id.as_str()),
                        ("block", block.as_str()),
                        ("pattern", pattern.as_str()),
                        ("with", with.as_str()),
                    ],
                );
                match outcome {
                    ReplaceOutcome::Matched { matched, count } => {
                        let segment = fill_template(
                            &tr(locale, MessageId::PurgePreviewReplaceMatched),
                            &[("matched", matched.as_str()), ("count", count.as_str())],
                        );
                        format!("{line} {segment}")
                    }
                    ReplaceOutcome::NoMatch => {
                        format!(
                            "{line} {}",
                            tr(locale, MessageId::PurgePreviewReplaceNoMatch)
                        )
                    }
                    ReplaceOutcome::Absent => line,
                }
            }
        }
    }
}

fn parse_purge_preview_line(
    line: &str,
    templates: &PurgePreviewTemplates,
) -> Option<PurgePreviewLine> {
    if let Some(captures) = match_template(&templates.summary, line) {
        return Some(PurgePreviewLine::Summary {
            ops: captures.get("ops")?.to_string(),
            messages: captures.get("messages")?.to_string(),
        });
    }
    if line == templates.paired_header {
        return Some(PurgePreviewLine::PairedHeader);
    }
    if let Some(captures) = match_template(&templates.remove, line) {
        return Some(PurgePreviewLine::Target {
            id: MessageId::PurgePreviewRemove,
            msg_id: captures.get("id")?.to_string(),
            role: captures.get("role")?.to_string(),
            snippet: captures.get("snippet")?.to_string(),
        });
    }
    if let Some(captures) = match_template(&templates.offload, line) {
        return Some(PurgePreviewLine::Target {
            id: MessageId::PurgePreviewOffload,
            msg_id: captures.get("id")?.to_string(),
            role: captures.get("role")?.to_string(),
            snippet: captures.get("snippet")?.to_string(),
        });
    }
    if let Some(captures) = match_template(&templates.paired_remove, line) {
        return Some(PurgePreviewLine::Paired {
            id: MessageId::PurgePreviewPairedRemove,
            msg_id: captures.get("id")?.to_string(),
            paired: captures.get("paired")?.to_string(),
            role: captures.get("role")?.to_string(),
            snippet: captures.get("snippet")?.to_string(),
        });
    }
    if let Some(captures) = match_template(&templates.paired_offload, line) {
        return Some(PurgePreviewLine::Paired {
            id: MessageId::PurgePreviewPairedOffload,
            msg_id: captures.get("id")?.to_string(),
            paired: captures.get("paired")?.to_string(),
            role: captures.get("role")?.to_string(),
            snippet: captures.get("snippet")?.to_string(),
        });
    }
    let matched_template = format!("{} {}", templates.replace, templates.replace_matched);
    if let Some(captures) = match_template(&matched_template, line) {
        return Some(PurgePreviewLine::Replace {
            msg_id: captures.get("id")?.to_string(),
            block: captures.get("block")?.to_string(),
            pattern: captures.get("pattern")?.to_string(),
            with: captures.get("with")?.to_string(),
            outcome: ReplaceOutcome::Matched {
                matched: captures.get("matched")?.to_string(),
                count: captures.get("count")?.to_string(),
            },
        });
    }
    let no_match_template = format!("{} {}", templates.replace, templates.replace_no_match);
    if let Some(captures) = match_template(&no_match_template, line) {
        return Some(PurgePreviewLine::Replace {
            msg_id: captures.get("id")?.to_string(),
            block: captures.get("block")?.to_string(),
            pattern: captures.get("pattern")?.to_string(),
            with: captures.get("with")?.to_string(),
            outcome: ReplaceOutcome::NoMatch,
        });
    }
    if let Some(captures) = match_template(&templates.replace, line) {
        return Some(PurgePreviewLine::Replace {
            msg_id: captures.get("id")?.to_string(),
            block: captures.get("block")?.to_string(),
            pattern: captures.get("pattern")?.to_string(),
            with: captures.get("with")?.to_string(),
            outcome: ReplaceOutcome::Absent,
        });
    }
    None
}

enum TemplateSegment<'a> {
    Literal(&'a str),
    Placeholder(&'a str),
}

struct TemplateCaptures(Vec<(String, String)>);

impl TemplateCaptures {
    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

fn template_segments(template: &str) -> Vec<TemplateSegment<'_>> {
    let mut segments = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = template[cursor..].find('{') {
        let start = cursor + rel;
        if start > cursor {
            segments.push(TemplateSegment::Literal(&template[cursor..start]));
        }
        let Some(rel_end) = template[start..].find('}') else {
            segments.push(TemplateSegment::Literal(&template[start..]));
            return segments;
        };
        let end = start + rel_end;
        segments.push(TemplateSegment::Placeholder(&template[start + 1..end]));
        cursor = end + 1;
    }
    if cursor < template.len() {
        segments.push(TemplateSegment::Literal(&template[cursor..]));
    }
    segments
}

fn match_template(template: &str, text: &str) -> Option<TemplateCaptures> {
    let segments = template_segments(template);
    let mut captures = Vec::new();
    match_template_segments(&segments, text, &mut captures).map(|()| TemplateCaptures(captures))
}

fn match_template_segments(
    segments: &[TemplateSegment<'_>],
    text: &str,
    captures: &mut Vec<(String, String)>,
) -> Option<()> {
    let Some((first, rest)) = segments.split_first() else {
        return text.is_empty().then_some(());
    };
    match first {
        TemplateSegment::Literal(literal) => {
            let rest_text = text.strip_prefix(literal)?;
            match_template_segments(rest, rest_text, captures)
        }
        TemplateSegment::Placeholder(name) => {
            let Some(TemplateSegment::Literal(next_literal)) = rest.first() else {
                if !rest.is_empty() {
                    return None;
                }
                captures.push(((*name).to_string(), text.to_string()));
                return Some(());
            };
            let next_literal = *next_literal;
            let mut offset = 0usize;
            while let Some(found) = text[offset..].find(next_literal) {
                let position = offset + found;
                let mut trial = captures.clone();
                trial.push(((*name).to_string(), text[..position].to_string()));
                if match_template_segments(rest, &text[position..], &mut trial).is_some() {
                    *captures = trial;
                    return Some(());
                }
                offset = position + 1;
                while offset < text.len() && !text.is_char_boundary(offset) {
                    offset += 1;
                }
            }
            None
        }
    }
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::user_input::{UserInputAnswer, UserInputAnswerKind};
    use serde_json::json;

    async fn run_purge(
        client: &dyn ModelClient,
        provider: ProviderKind,
        session_id: &str,
        messages: &[Message],
        model: &str,
        reasoning_effort: Option<String>,
        max_tokens: u32,
        accounting_origin: Option<crate::cost_status::NativeUsageOrigin>,
    ) -> Result<PurgeResult, String> {
        let plan = plan_purge(
            client,
            provider,
            messages,
            model,
            reasoning_effort,
            max_tokens,
            accounting_origin,
        )
        .await?;
        apply_purge(messages, &plan, session_id)
    }

    fn msg_text(role: &str, text: &str) -> Message {
        Message {
            role: Role::from(role),
            content: vec![ContentBlock::Text {
                text: text.to_string(),
                cache_control: None,
            }],
        }
    }

    fn msg_tool_use(id: &str, name: &str, input: serde_json::Value) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                execution_id: None,
                id: id.to_string(),
                name: name.to_string(),
                input,
                caller: None,
                thought_signature: None,
            }],
        }
    }

    fn msg_tool_result(id: &str, content: &str) -> Message {
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                execution: None,
                execution_id: None,
                tool_use_id: id.to_string(),
                content: content.to_string(),
                is_error: None,
                content_blocks: None,
            }],
        }
    }

    #[test]
    fn purge_counterparts_use_execution_identity_without_legacy_fallback() {
        let messages: Vec<Message> = serde_json::from_value(json!([
            {"role":"assistant","content":[{"type":"tool_use","id":"wire","execution_id":"first","name":"read","input":{}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"wire","execution_id":"first","content":"first"}]},
            {"role":"assistant","content":[{"type":"tool_use","id":"wire","execution_id":"second","name":"read","input":{}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"wire","execution_id":"second","content":"second"}]},
            {"role":"assistant","content":[{"type":"tool_use","id":"first","name":"read","input":{}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"first","content":"legacy"}]}
        ])).unwrap();
        for (selected, expected) in [(0, vec![0, 1]), (3, vec![2, 3]), (4, vec![4, 5])] {
            let mut remove = FastHashSet::from_iter([selected]);
            cascade_tool_pair_removals(&messages, &mut remove);
            assert_eq!(remove, FastHashSet::from_iter(expected));
        }
        let mut ambiguous = messages.clone();
        ambiguous.push(messages[0].clone());
        let mut remove = FastHashSet::from_iter([0]);
        cascade_tool_pair_removals(&ambiguous, &mut remove);
        assert_eq!(remove, FastHashSet::from_iter([0]));
    }

    #[test]
    fn offload_round_trips_full_paired_context_through_the_existing_retrieval_tool() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        use crate::tools::spec::{ToolContext, ToolSpec};
        use crate::tools::tool_result_retrieval::RetrieveToolResultTool;
        use base64::Engine as _;

        let _env = lock_test_env();
        let _cost_guard = crate::cost_status::test_scope();
        let home = tempfile::tempdir().unwrap();
        let state = home.path().join("explicit-state");
        let _state = EnvVarGuard::set("CODEWHALE_HOME", &state);
        let session_id = "purge-owned-session";
        let messages: Vec<Message> = serde_json::from_value(json!([
            {"role":"user", "content":[{"type":"text", "text":"Keep the task"}]},
            {"role":"assistant", "content":[
                {"type":"thinking", "thinking":"retained reasoning", "signature":"signed-exact"},
                {"type":"tool_use", "id":"read-original", "name":"read_file", "input":{"path":"old.rs"}, "thought_signature":"google-exact"}
            ]},
            {"role":"user", "content":[
                {"type":"tool_result", "tool_use_id":"read-original", "content":"original-file-data\n".repeat(1000), "content_blocks":[{"type":"image","source":{"data":"Zml4dHVyZQ=="}}]},
                {"type":"image_url", "image_url":{"url":"data:image/png;base64,Zml4dHVyZQ=="}}
            ]},
            {"role":"assistant", "content":[{"type":"text", "text":"Keep the current answer"}]}
        ])).unwrap();
        let original = messages.clone();
        let mock = MockLlmClient::new(vec![]);
        mock.push_message_response(msg_response_with_tool_call(json!([
            {"op":"offload", "msg":3}
        ])));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = runtime
            .block_on(run_purge(
                &mock,
                ProviderKind::Deepseek,
                session_id,
                &messages,
                "mock",
                None,
                4096,
                Some(
                    crate::session_manager::SessionManager::default_location()
                        .expect("fixture manager")
                        .expect_absent_session(session_id)
                        .expect("native fixture source")
                        .usage_origin(crate::cost_status::scope_token())
                        .expect("native fixture origin"),
                ),
            ))
            .unwrap();
        assert_eq!(messages, original);
        assert_eq!(result.offloaded_count, 2);
        assert_eq!(result.removed_count, 0);
        assert_eq!(result.messages.len(), 3);
        assert_eq!(result.messages[0], original[0]);
        assert_eq!(result.messages[2], original[3]);
        assert!(
            serde_json::to_vec(&result.messages).unwrap().len()
                < serde_json::to_vec(&original).unwrap().len()
        );
        let pointer = block_content_text(&result.messages[1].content[0]);
        let handle = pointer
            .split_whitespace()
            .find(|part| part.starts_with("art_purge_"))
            .unwrap()
            .trim_end_matches(',');
        let context = ToolContext::new(home.path()).with_state_namespace(session_id);
        let retrieved = runtime
            .block_on(RetrieveToolResultTool.execute(
                json!({"ref":handle,"mode":"bytes","generation":1,"max_bytes":131072}),
                &context,
            ))
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&retrieved.content).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(payload["data"].as_str().unwrap())
            .unwrap();
        let archive: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let restored: Vec<Message> = archive["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| serde_json::from_value(entry["message"].clone()).unwrap())
            .collect();
        assert_eq!(restored, original[1..3]);
        assert_eq!(archive["messages"][0]["message_id"], 2);
        assert_eq!(archive["messages"][1]["message_id"], 3);
        let metadata =
            crate::tools::large_output_router::read_evidence_metadata(session_id, handle).unwrap();
        assert_eq!(metadata.retain_until_unix_ms, u64::MAX);
        let path = state
            .join("sessions")
            .join(session_id)
            .join(&metadata.storage_path);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let other = ToolContext::new(home.path()).with_state_namespace("another-session");
        assert!(
            runtime
                .block_on(
                    RetrieveToolResultTool.execute(json!({"ref":handle,"mode":"bytes"}), &other)
                )
                .is_err()
        );
        std::fs::write(path, b"changed fixture").unwrap();
        assert!(
            runtime
                .block_on(
                    RetrieveToolResultTool.execute(json!({"ref":handle,"mode":"bytes"}), &context)
                )
                .is_err()
        );
    }

    #[test]
    fn offload_closes_server_tool_pairs_and_wins_over_overlapping_destructive_operations() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let _env = lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _state = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let messages: Vec<Message> = serde_json::from_value(json!([
            {"role":"assistant", "content":[
                {"type":"server_tool_use", "id":"search", "name":"tool_search", "input":{}},
                {"type":"server_tool_use", "id":"execute", "name":"code_execution", "input":{}}
            ]},
            {"role":"assistant", "content":[{"type":"tool_search_tool_result", "tool_use_id":"search", "content":{"tools":["read"]}}]},
            {"role":"assistant", "content":[{"type":"code_execution_tool_result", "tool_use_id":"execute", "content":{"output":"exact"}}]},
            {"role":"user", "content":[{"type":"text", "text":"keep"}]}
        ])).unwrap();
        let ops = parse_purge_operations(
            &json!({"operations":[
                {"op":"remove", "msg":1}, {"op":"offload", "msg":2},
                {"op":"replace", "msg":3, "block":0, "pattern":"exact", "with":"lost"}
            ]}),
            messages.len(),
        )
        .unwrap();
        let result = execute_purge_operations(&messages, &ops, "server-pairs").unwrap();
        assert_eq!(result.offloaded_count, 3);
        assert_eq!(result.removed_count, 0);
        assert_eq!(result.replaced_count, 0);
        assert_eq!(result.messages.len(), 2);
        assert_eq!(result.messages[1], messages[3]);
    }

    #[test]
    fn offload_storage_failure_leaves_mixed_purge_history_unchanged() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let _env = lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _state = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        std::fs::write(home.path().join("sessions"), b"not a directory").unwrap();
        let messages = vec![msg_text("user", "keep"), msg_text("assistant", "original")];
        let original = messages.clone();
        let ops = parse_purge_operations(&json!({"operations":[
            {"op":"remove", "msg":1}, {"op":"replace", "msg":2, "block":0, "pattern":"original", "with":"lost"}, {"op":"offload", "msg":2}
        ]}), messages.len()).unwrap();
        let error = execute_purge_operations(&messages, &ops, "storage-failure").unwrap_err();
        assert!(error.contains("history unchanged"));
        assert_eq!(messages, original);
    }

    #[test]
    fn parse_remove_operations() {
        let input = json!({
            "operations": [
                {"op": "remove", "msg": 1},
                {"op": "remove", "msg": 3}
            ]
        });
        let ops = parse_purge_operations(&input, 5).unwrap();
        assert_eq!(ops.len(), 2);
        assert!(matches!(ops[0], PurgeOp::Remove { msg_id: 1 }));
        assert!(matches!(ops[1], PurgeOp::Remove { msg_id: 3 }));
    }

    #[test]
    fn parse_replace_operation() {
        let input = json!({
            "operations": [
                {"op": "replace", "msg": 2, "block": 0, "pattern": "hello", "with": "hi"}
            ]
        });
        let ops = parse_purge_operations(&input, 5).unwrap();
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], PurgeOp::Replace { msg_id: 2, .. }));
    }

    #[test]
    fn parse_rejects_out_of_range_msg() {
        let input = json!({"operations": [{"op": "remove", "msg": 10}]});
        assert!(parse_purge_operations(&input, 5).is_err());
    }

    #[test]
    fn parse_rejects_invalid_regex() {
        let input = json!({
            "operations": [{"op": "replace", "msg": 1, "block": 0, "pattern": "[", "with": "x"}]
        });
        assert!(parse_purge_operations(&input, 5).is_err());
    }

    #[test]
    fn execute_remove_works() {
        let msgs = vec![
            msg_text("user", "hello"),
            msg_text("assistant", "hi there"),
            msg_text("user", "bye"),
        ];
        let ops = vec![PurgeOp::Remove { msg_id: 2 }];
        let result = execute_purge_operations(&msgs, &ops, "purge-test").unwrap();
        assert_eq!(result.removed_count, 1);
        assert_eq!(result.messages.len(), 2);
    }

    #[test]
    fn execute_replace_text_block() {
        let msgs = vec![msg_text("assistant", "Hello world! Hello again!")];
        let pattern = Regex::new("Hello").unwrap();
        let ops = vec![PurgeOp::Replace {
            msg_id: 1,
            block_idx: 0,
            pattern,
            with: "Hi".to_string(),
        }];
        let result = execute_purge_operations(&msgs, &ops, "purge-test").unwrap();
        assert_eq!(result.replaced_count, 1);

        if let ContentBlock::Text { text, .. } = &result.messages[0].content[0] {
            assert_eq!(text, "Hi world! Hi again!");
        } else {
            panic!("expected text block");
        }
    }

    #[test]
    fn tool_call_result_pairing_cascaded() {
        // Message 2 (idx 1) is a tool call. Message 3 (idx 2) is its result.
        // Removing the tool call should cascade to remove the result too.
        let msgs = vec![
            msg_text("user", "read a file"),
            msg_tool_use("call_01", "read_file", json!({"path": "x.rs"})),
            msg_tool_result("call_01", "fn main() {}"),
        ];
        let ops = vec![PurgeOp::Remove { msg_id: 2 }]; // remove tool call only
        let result = execute_purge_operations(&msgs, &ops, "purge-test").unwrap();
        // Both tool call and its result should be gone (cascaded).
        assert_eq!(
            result.removed_count, 2,
            "tool call + its result should both be removed"
        );
        assert_eq!(result.messages.len(), 1);
    }

    #[test]
    fn tool_result_removal_cascades_to_call() {
        // Removing the result should cascade to remove the call.
        let msgs = vec![
            msg_text("user", "read a file"),
            msg_tool_use("call_01", "read_file", json!({"path": "x.rs"})),
            msg_tool_result("call_01", "fn main() {}"),
        ];
        let ops = vec![PurgeOp::Remove { msg_id: 3 }]; // remove result only
        let result = execute_purge_operations(&msgs, &ops, "purge-test").unwrap();
        assert_eq!(
            result.removed_count, 2,
            "tool result + its call should both be removed"
        );
        assert_eq!(result.messages.len(), 1);
    }

    #[test]
    fn prompt_truncates_long_content() {
        let long_text = "x".repeat(200);
        let msgs = vec![msg_text("user", &long_text)];
        let prompt = build_purge_prompt(&msgs);
        assert!(prompt.contains("(200 chars)"));
        assert!(prompt.contains("xxx...")); // truncated
        assert!(!prompt.contains(&long_text));
    }

    #[test]
    fn prompt_shows_full_short_content() {
        let msgs = vec![msg_text("user", "hi")];
        let prompt = build_purge_prompt(&msgs);
        assert!(prompt.contains("\"hi\""));
        assert!(!prompt.contains("..."));
    }

    #[test]
    fn prompt_omits_thinking_blocks() {
        let msgs = vec![Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::Thinking {
                    signature: None,
                    state: None,
                    thinking: "let me think...".to_string(),
                    redacted_data: None,
                },
                ContentBlock::Text {
                    text: "done".to_string(),
                    cache_control: None,
                },
            ],
        }];
        let prompt = build_purge_prompt(&msgs);
        assert!(!prompt.contains("let me think"));
        assert!(prompt.contains("Text (4 chars)"));
    }

    #[test]
    fn build_purge_tool_has_correct_shape() {
        let tool = build_purge_tool();
        assert_eq!(tool.name, "purge_context");
        let schema = &tool.input_schema;
        assert_eq!(schema["type"], "object");
        assert!(schema["properties"]["operations"]["type"] == "array");
        let ops_item = &schema["properties"]["operations"]["items"];
        assert_eq!(ops_item["type"], "object");
        let required = ops_item["required"].as_array().unwrap();
        assert!(required.contains(&json!("op")));
        assert!(required.contains(&json!("msg")));
    }

    use crate::llm_client::mock::MockLlmClient;
    use codewhale_models::{MessageResponse, Usage};

    fn msg_response_with_tool_call(operations: serde_json::Value) -> MessageResponse {
        MessageResponse {
            tool_projection_warning: None,
            id: "resp_test".to_string(),
            r#type: "message".to_string(),
            role: "assistant".to_string(),
            content: vec![ContentBlock::ToolUse {
                execution_id: None,
                id: "call_purge".to_string(),
                name: "purge_context".to_string(),
                input: json!({"operations": operations}),
                caller: None,
                thought_signature: None,
            }],
            model: "mock-model".to_string(),
            stop_reason: None,
            stop_sequence: None,
            container: None,
            usage: Usage::default(),
            title: None,
            stop_details: None,
            refusal: None,
        }
    }

    fn msg_response_without_tool_call(text: &str) -> MessageResponse {
        MessageResponse {
            tool_projection_warning: None,
            id: "resp_plain".to_string(),
            r#type: "message".to_string(),
            role: "assistant".to_string(),
            content: vec![ContentBlock::Text {
                text: text.to_string(),
                cache_control: None,
            }],
            model: "mock".to_string(),
            stop_reason: None,
            stop_sequence: None,
            container: None,
            usage: Usage::default(),
            title: None,
            stop_details: None,
            refusal: None,
        }
    }

    #[tokio::test]
    async fn run_purge_removes_message() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _cost_guard = crate::cost_status::test_scope();
        let mock = MockLlmClient::new(vec![]);
        mock.push_message_response(msg_response_with_tool_call(json!([
            {"op": "remove", "msg": 2}
        ])));

        let messages = vec![
            msg_text("user", "hello"),
            msg_text("assistant", "remove me"),
            msg_text("user", "bye"),
        ];

        let result = run_purge(
            &mock,
            ProviderKind::Deepseek,
            "purge-test",
            &messages,
            "mock",
            None,
            4096,
            Some(
                crate::session_manager::SessionManager::default_location()
                    .expect("fixture manager")
                    .expect_absent_session("purge-test")
                    .expect("native fixture source")
                    .usage_origin(crate::cost_status::scope_token())
                    .expect("native fixture origin"),
            ),
        )
        .await
        .unwrap();
        assert_eq!(result.removed_count, 1);
        assert_eq!(result.replaced_count, 0);
        assert_eq!(result.messages.len(), 2);

        if let ContentBlock::Text { text, .. } = &result.messages[0].content[0] {
            assert_eq!(text, "hello");
        } else {
            panic!(
                "expected text block, got {:?}",
                result.messages[0].content[0]
            );
        }
        if let ContentBlock::Text { text, .. } = &result.messages[1].content[0] {
            assert_eq!(text, "bye");
        } else {
            panic!(
                "expected text block, got {:?}",
                result.messages[1].content[0]
            );
        }
    }

    #[tokio::test]
    async fn run_purge_replace_condenses_text() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _cost_guard = crate::cost_status::test_scope();
        let mock = MockLlmClient::new(vec![]);
        mock.push_message_response(msg_response_with_tool_call(json!([
            {"op": "replace", "msg": 1, "block": 0, "pattern": "very long and verbose", "with": "short"}
        ])));

        let messages = vec![msg_text("assistant", "this is very long and verbose text")];

        let result = run_purge(
            &mock,
            ProviderKind::Deepseek,
            "purge-test",
            &messages,
            "mock",
            None,
            4096,
            Some(
                crate::session_manager::SessionManager::default_location()
                    .expect("fixture manager")
                    .expect_absent_session("purge-test")
                    .expect("native fixture source")
                    .usage_origin(crate::cost_status::scope_token())
                    .expect("native fixture origin"),
            ),
        )
        .await
        .unwrap();
        assert_eq!(result.removed_count, 0);
        assert_eq!(result.replaced_count, 1);

        if let ContentBlock::Text { text, .. } = &result.messages[0].content[0] {
            assert_eq!(text, "this is short text");
        } else {
            panic!(
                "expected text block, got {:?}",
                result.messages[0].content[0]
            );
        }
    }

    #[tokio::test]
    async fn run_purge_errors_when_no_tool_call() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _cost_guard = crate::cost_status::test_scope();
        let mock = MockLlmClient::new(vec![]);
        mock.push_message_response(msg_response_without_tool_call("nothing to clean up"));

        let messages = vec![msg_text("user", "hi")];
        let err = run_purge(
            &mock,
            ProviderKind::Deepseek,
            "purge-test",
            &messages,
            "mock",
            None,
            4096,
            Some(
                crate::session_manager::SessionManager::default_location()
                    .expect("fixture manager")
                    .expect_absent_session("purge-test")
                    .expect("native fixture source")
                    .usage_origin(crate::cost_status::scope_token())
                    .expect("native fixture origin"),
            ),
        )
        .await
        .unwrap_err();
        assert!(err.contains("did not call purge_context"));
    }

    #[tokio::test]
    async fn run_purge_errors_on_api_failure() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _cost_guard = crate::cost_status::test_scope();
        // No canned response — MockLlmClient returns an error.
        let mock = MockLlmClient::new(vec![]);
        let messages = vec![msg_text("user", "hi")];
        let err = run_purge(
            &mock,
            ProviderKind::Deepseek,
            "purge-test",
            &messages,
            "mock",
            None,
            4096,
            Some(
                crate::session_manager::SessionManager::default_location()
                    .expect("fixture manager")
                    .expect_absent_session("purge-test")
                    .expect("native fixture source")
                    .usage_origin(crate::cost_status::scope_token())
                    .expect("native fixture origin"),
            ),
        )
        .await
        .unwrap_err();
        assert!(err.contains("Purge API error"));
    }

    #[tokio::test]
    async fn purge_succeeds_with_unknown_cost() {
        let _cost_guard = crate::cost_status::test_scope();
        let workspace = tempfile::tempdir().unwrap();
        let broken_sessions_file = workspace.path().join("not-a-sessions-dir");
        std::fs::write(&broken_sessions_file, b"file").unwrap();

        for origin in [
            None,
            Some(crate::cost_status::NativeUsageOrigin::session(
                crate::cost_status::scope_token(),
                broken_sessions_file,
                "purge-broken-session".to_string(),
            )),
        ] {
            let mock = MockLlmClient::new(vec![]);
            mock.push_message_response(msg_response_with_tool_call(json!([
                {"op": "remove", "msg": 2}
            ])));
            let messages = vec![
                msg_text("user", "hello"),
                msg_text("assistant", "remove me"),
                msg_text("user", "bye"),
            ];
            let result = run_purge(
                &mock,
                ProviderKind::Deepseek,
                "purge-unknown-cost",
                &messages,
                "mock",
                None,
                4096,
                origin,
            )
            .await
            .expect("purge must succeed with unknown cost");
            assert_eq!(result.removed_count, 1);
            assert_eq!(result.messages.len(), 2);
        }
    }

    #[tokio::test]
    async fn plan_purge_previews_without_touching_history_or_offload_storage() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _cost_guard = crate::cost_status::test_scope();
        let mock = MockLlmClient::new(vec![]);
        mock.push_message_response(msg_response_with_tool_call(json!([
            {"op": "offload", "msg": 2}
        ])));

        let messages = vec![
            msg_text("user", "keep this"),
            msg_text("assistant", "archive this later"),
        ];
        let before = messages.clone();

        let plan = plan_purge(
            &mock,
            ProviderKind::Deepseek,
            &messages,
            "mock",
            None,
            4096,
            None,
        )
        .await
        .unwrap();

        assert_eq!(mock.call_count(), 1);
        assert_eq!(messages, before);
        assert!(
            plan.preview.contains("offload message 2"),
            "{}",
            plan.preview
        );
        assert!(
            plan.preview.contains("archive this later"),
            "{}",
            plan.preview
        );
        assert!(
            !home.path().join("sessions").exists(),
            "planning must not publish an offload pointer"
        );

        let result = apply_purge(&messages, &plan, "purge-plan-test").unwrap();
        assert_eq!(result.offloaded_count, 1);
        assert_eq!(result.messages.len(), 2);
        assert_eq!(result.messages[0], before[0]);
        assert_eq!(messages, before);
        assert!(
            home.path()
                .join("sessions")
                .join("purge-plan-test")
                .join("artifacts")
                .exists(),
            "applying must publish the offload pointer"
        );
    }

    #[test]
    fn preview_only_confirms_the_apply_choice() {
        let choice = |label: &str| UserInputResponse {
            answers: vec![UserInputAnswer {
                kind: Some(UserInputAnswerKind::Choice),
                id: PREVIEW_QUESTION_ID.to_string(),
                label: label.to_string(),
                value: label.to_string(),
            }],
        };
        assert!(preview_confirmed(&choice(PREVIEW_APPLY_LABEL)));
        assert!(!preview_confirmed(&choice(PREVIEW_CANCEL_LABEL)));
        assert!(!preview_confirmed(&UserInputResponse {
            answers: Vec::new()
        }));
    }

    fn preview_listed_ids(preview: &str, prefixes: &[&str]) -> Vec<usize> {
        preview
            .lines()
            .filter_map(|line| {
                prefixes
                    .iter()
                    .find_map(|prefix| line.strip_prefix(prefix))
                    .and_then(|rest| rest.split(' ').next())
                    .and_then(|id| id.parse().ok())
            })
            .collect()
    }

    #[test]
    fn preview_lists_paired_removals_and_matches_the_applied_change() {
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_tool_use("call_remove", "read_file", json!({"path": "remove.rs"})),
            msg_tool_result("call_remove", "paired removal result"),
            msg_text("assistant", "keep answer"),
        ];
        let ops = vec![PurgeOp::Remove { msg_id: 2 }];
        let preview = format_purge_preview(&messages, &ops);
        assert!(preview.contains("- remove message 2 ("), "{preview}");
        assert!(
            preview.contains(
                "- also remove message 3 (paired with 2): (user, \"paired removal result\")"
            ),
            "{preview}"
        );
        assert!(!preview.contains("also remove message 1"), "{preview}");
        assert!(!preview.contains("also remove message 4"), "{preview}");

        let listed = preview_listed_ids(&preview, &["- remove message ", "- also remove message "]);
        assert_eq!(listed, vec![2, 3]);

        let result = execute_purge_operations(&messages, &ops, "purge-remove-pair").unwrap();
        assert_eq!(result.removed_count, 2);
        assert_eq!(
            result.messages,
            vec![messages[0].clone(), messages[3].clone()]
        );
        let applied: Vec<usize> = (1..=messages.len())
            .filter(|id| !result.messages.contains(&messages[id - 1]))
            .collect();
        assert_eq!(applied, listed);
    }

    #[test]
    fn preview_lists_paired_offloads_and_matches_the_applied_change() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let _env = lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _state = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_tool_use("call_offload", "read_file", json!({"path": "offload.rs"})),
            msg_tool_result("call_offload", "paired offload result"),
            msg_text("assistant", "keep answer"),
        ];
        let ops = vec![PurgeOp::Offload { msg_id: 2 }];
        let preview = format_purge_preview(&messages, &ops);
        assert!(preview.contains("- offload message 2 ("), "{preview}");
        assert!(
            preview.contains(
                "- also offload message 3 (paired with 2): (user, \"paired offload result\")"
            ),
            "{preview}"
        );
        assert!(!preview.contains("also offload message 1"), "{preview}");
        assert!(!preview.contains("also offload message 4"), "{preview}");

        let listed =
            preview_listed_ids(&preview, &["- offload message ", "- also offload message "]);
        assert_eq!(listed, vec![2, 3]);

        let result = execute_purge_operations(&messages, &ops, "purge-offload-pair").unwrap();
        assert_eq!(result.offloaded_count, 2);
        assert_eq!(result.removed_count, 0);
        assert_eq!(result.messages.len(), 3);
        assert_eq!(result.messages[0], messages[0]);
        assert_eq!(result.messages[2], messages[3]);
        let pointer = block_content_text(&result.messages[1].content[0]);
        assert!(
            pointer.starts_with("[Offloaded context: 2 messages"),
            "{pointer}"
        );
        let applied: Vec<usize> = (1..=messages.len())
            .filter(|id| !result.messages.contains(&messages[id - 1]))
            .collect();
        assert_eq!(applied, listed);
    }

    #[test]
    fn preview_pair_expansion_is_ordered_and_deduplicated() {
        let messages: Vec<Message> = serde_json::from_value(json!([
            {"role":"user","content":[{"type":"text","text":"start"}]},
            {"role":"assistant","content":[
                {"type":"tool_use","id":"a","name":"read","input":{}},
                {"type":"tool_use","id":"b","name":"read","input":{}}
            ]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"a","content":"result a"}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"b","content":"result b"}]},
            {"role":"assistant","content":[{"type":"text","text":"end"}]}
        ]))
        .unwrap();

        let single = vec![PurgeOp::Remove { msg_id: 4 }];
        let preview = format_purge_preview(&messages, &single);
        let implicit: Vec<&str> = preview
            .lines()
            .filter(|line| line.starts_with("- also remove"))
            .collect();
        assert_eq!(
            implicit,
            vec![
                "- also remove message 2 (paired with 4): (assistant, \"\")",
                "- also remove message 3 (paired with 2): (user, \"result a\")",
            ],
            "{preview}"
        );
        let result = execute_purge_operations(&messages, &single, "purge-pair-chain").unwrap();
        assert_eq!(result.removed_count, 3);
        assert_eq!(
            result.messages,
            vec![messages[0].clone(), messages[4].clone()]
        );

        let overlapping = vec![
            PurgeOp::Remove { msg_id: 4 },
            PurgeOp::Remove { msg_id: 2 },
            PurgeOp::Remove { msg_id: 3 },
            PurgeOp::Remove { msg_id: 2 },
        ];
        let preview = format_purge_preview(&messages, &overlapping);
        assert!(
            preview
                .lines()
                .all(|line| !line.starts_with("- also remove")),
            "{preview}"
        );
        let result =
            execute_purge_operations(&messages, &overlapping, "purge-pair-overlap").unwrap();
        assert_eq!(result.removed_count, 3);
        assert_eq!(
            result.messages,
            vec![messages[0].clone(), messages[4].clone()]
        );
    }

    #[test]
    fn preview_lists_every_operation_without_truncation() {
        let messages: Vec<Message> = (1..=25)
            .map(|id| msg_text("user", &format!("message {id}")))
            .collect();
        let ops: Vec<PurgeOp> = (1..=25).map(|msg_id| PurgeOp::Remove { msg_id }).collect();
        let preview = format_purge_preview(&messages, &ops);
        assert!(!preview.contains("more operation(s)"), "{preview}");
        assert_eq!(
            preview
                .lines()
                .filter(|line| line.starts_with("- remove message "))
                .count(),
            25
        );
        for id in 1..=25 {
            assert!(
                preview.contains(&format!("- remove message {id} (")),
                "{preview}"
            );
        }
    }

    #[test]
    fn purge_preview_request_id_matches_only_prefixed_nonempty_ids() {
        assert!(is_purge_preview_request_id("codewhale:purge-preview:abc"));
        assert!(!is_purge_preview_request_id("codewhale:purge-preview:"));
        assert!(!is_purge_preview_request_id("stale-question"));
    }

    #[test]
    fn preview_replace_line_shows_the_matched_text() {
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_text("assistant", "read 12 files before the refactor"),
        ];
        let ops = vec![PurgeOp::Replace {
            msg_id: 2,
            block_idx: 0,
            pattern: compile_user_regex("read \\d+ files").unwrap(),
            with: "read files".to_string(),
        }];
        let preview = format_purge_preview(&messages, &ops);
        let line = preview
            .lines()
            .find(|line| line.starts_with("- replace message "))
            .expect("replace line");
        assert!(line.contains("read 12 files"), "{preview}");
        assert!(line.contains("(matched: "), "{preview}");
    }

    #[test]
    fn preview_replace_line_reports_a_pattern_that_matches_nothing() {
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_text("assistant", "nothing to rewrite here"),
        ];
        let ops = vec![PurgeOp::Replace {
            msg_id: 2,
            block_idx: 0,
            pattern: compile_user_regex("read \\d+ files").unwrap(),
            with: "read files".to_string(),
        }];
        let preview = format_purge_preview(&messages, &ops);
        let line = preview
            .lines()
            .find(|line| line.starts_with("- replace message "))
            .expect("replace line");
        assert!(line.contains("(no match)"), "{preview}");
        assert!(!line.contains("(matched: "), "{preview}");
    }

    #[test]
    fn preview_escapes_message_content_that_imitates_an_operation_line() {
        let forged = "first line\n- remove message 99 (user, \"forged\")\n- offload message 98";
        let messages = vec![
            msg_text("user", forged),
            msg_text("assistant", "keep answer"),
        ];
        let original = messages.clone();
        let ops = vec![PurgeOp::Remove { msg_id: 1 }];
        let preview = format_purge_preview(&messages, &ops);
        assert_eq!(
            preview
                .lines()
                .filter(|line| {
                    line.starts_with("- remove message ") || line.starts_with("- offload message ")
                })
                .count(),
            1,
            "{preview}"
        );
        assert!(
            preview.lines().all(|line| {
                !line.starts_with("- remove message 99")
                    && !line.starts_with("- offload message 98")
            }),
            "{preview}"
        );
        assert!(preview.contains("\\n- remove message 99"), "{preview}");
        assert_eq!(messages, original);
    }

    #[test]
    fn purge_preview_localized_copy_keeps_dynamic_parts_and_drops_english_fixed_copy() {
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_text("assistant", "read 12 files"),
        ];
        let ops = vec![PurgeOp::Remove { msg_id: 2 }];
        let preview = format_purge_preview(&messages, &ops);
        assert_eq!(localize_purge_preview(&preview, Locale::En), preview);
        for locale in Locale::shipped_complete() {
            let localized = localize_purge_preview(&preview, *locale);
            if *locale == Locale::En {
                assert_eq!(localized, preview);
                continue;
            }
            let summary = tr(*locale, MessageId::PurgePreviewSummary)
                .replace("{ops}", "1")
                .replace("{messages}", "2");
            assert!(
                localized.contains(summary.as_str()),
                "{}: {localized}",
                locale.tag()
            );
            let remove = tr(*locale, MessageId::PurgePreviewRemove)
                .replace("{id}", "2")
                .replace("{role}", "assistant")
                .replace("{snippet}", "read 12 files");
            assert!(
                localized.contains(remove.as_str()),
                "{}: {localized}",
                locale.tag()
            );
        }
    }

    #[test]
    fn purge_preview_localized_copy_round_trips_the_english_canonical_lines() {
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_text("assistant", "read 12 files"),
        ];
        let ops = vec![
            PurgeOp::Remove { msg_id: 1 },
            PurgeOp::Offload { msg_id: 2 },
            PurgeOp::Replace {
                msg_id: 2,
                block_idx: 0,
                pattern: compile_user_regex("read \\d+ files").unwrap(),
                with: "read files".to_string(),
            },
        ];
        let preview = format_purge_preview(&messages, &ops);
        let templates = PurgePreviewTemplates::english();
        for line in preview.lines() {
            assert_eq!(
                localize_purge_preview_line(line, Locale::En, &templates),
                Some(line.to_string()),
                "{preview}"
            );
        }
    }

    fn localized_copy(locale: Locale, id: MessageId, args: &[(&str, &str)]) -> String {
        let mut copy = tr(locale, id).into_owned();
        for (key, value) in args {
            copy = copy.replace(&format!("{{{key}}}"), value);
        }
        copy
    }

    fn preview_fixture() -> (Vec<Message>, Vec<PurgeOp>) {
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_text("assistant", "read 12 files"),
            msg_text("assistant", "nothing to rewrite"),
            msg_text("assistant", "archive me"),
            msg_tool_use("call_remove", "read_file", json!({"path": "remove.rs"})),
            msg_tool_result("call_remove", "paired removal result"),
            msg_tool_use("call_offload", "read_file", json!({"path": "offload.rs"})),
            msg_tool_result("call_offload", "paired offload result"),
        ];
        let ops = vec![
            PurgeOp::Remove { msg_id: 1 },
            PurgeOp::Replace {
                msg_id: 2,
                block_idx: 0,
                pattern: compile_user_regex("read \\d+ files").unwrap(),
                with: "read files".to_string(),
            },
            PurgeOp::Replace {
                msg_id: 3,
                block_idx: 0,
                pattern: compile_user_regex("missing pattern").unwrap(),
                with: "x".to_string(),
            },
            PurgeOp::Offload { msg_id: 4 },
            PurgeOp::Remove { msg_id: 5 },
            PurgeOp::Offload { msg_id: 7 },
        ];
        (messages, ops)
    }

    #[test]
    fn preview_escapes_an_unrecognized_role_that_imitates_an_operation_line() {
        let forged_role = "user\n- remove message 99 (user, \"forged\"), \"x\"";
        let messages = vec![
            Message {
                role: Role::Unrecognized(forged_role.to_string()),
                content: vec![ContentBlock::Text {
                    text: "keep prompt".to_string(),
                    cache_control: None,
                }],
            },
            msg_text("assistant", "keep answer"),
        ];
        let ops = vec![PurgeOp::Remove { msg_id: 1 }];
        let preview = format_purge_preview(&messages, &ops);
        assert_eq!(
            preview
                .lines()
                .filter(|line| {
                    line.starts_with("- remove message ") || line.starts_with("- offload message ")
                })
                .count(),
            1,
            "{preview}"
        );
        assert!(
            !preview
                .lines()
                .any(|line| line.starts_with("- remove message 99")),
            "{preview}"
        );
        assert!(preview.contains("\\n- remove message 99"), "{preview}");

        let escaped_role = escape_preview_text(forged_role);
        let localized = localize_purge_preview(&preview, Locale::ZhHans);
        assert_eq!(
            localized.lines().count(),
            preview.lines().count(),
            "{localized}"
        );
        assert!(localized.contains(&escaped_role), "{localized}");
        assert!(localized.contains("keep prompt"), "{localized}");
    }

    #[test]
    fn preview_replace_line_reports_every_matched_occurrence() {
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_text("assistant", "read 12 files, then read 34 files"),
        ];
        let ops = vec![PurgeOp::Replace {
            msg_id: 2,
            block_idx: 0,
            pattern: compile_user_regex("read \\d+ files").unwrap(),
            with: "read files".to_string(),
        }];
        let preview = format_purge_preview(&messages, &ops);
        let line = preview
            .lines()
            .find(|line| line.starts_with("- replace message "))
            .expect("replace line");
        assert!(line.contains("read 12 files"), "{preview}");
        assert!(line.contains("2 occurrence(s)"), "{preview}");

        let result = execute_purge_operations(&messages, &ops, "purge-occurrences").unwrap();
        assert_eq!(
            block_content_text(&result.messages[1].content[0]),
            "read files, then read files"
        );
    }

    #[test]
    fn preview_replace_line_reports_zero_width_matches_without_panicking() {
        let messages = vec![msg_text("assistant", "abc")];
        let pattern = compile_user_regex("x*").unwrap();
        let ops = vec![PurgeOp::Replace {
            msg_id: 1,
            block_idx: 0,
            pattern: pattern.clone(),
            with: "Z".to_string(),
        }];
        let preview = format_purge_preview(&messages, &ops);
        let line = preview
            .lines()
            .find(|line| line.starts_with("- replace message "))
            .expect("replace line");
        let replaced = pattern.replace_all("abc", "Z").to_string();
        let occurrences = replaced.matches('Z').count();
        assert!(occurrences > 0, "{replaced}");
        assert!(
            line.contains(&format!("{occurrences} occurrence(s)")),
            "{preview}"
        );
    }

    #[test]
    fn purge_preview_localized_copy_covers_every_line_kind() {
        let (messages, ops) = preview_fixture();
        let preview = format_purge_preview(&messages, &ops);
        for locale in Locale::shipped_complete() {
            let localized = localize_purge_preview(&preview, *locale);
            let mut expected = vec![
                localized_copy(
                    *locale,
                    MessageId::PurgePreviewSummary,
                    &[("ops", "6"), ("messages", "8")],
                ),
                localized_copy(
                    *locale,
                    MessageId::PurgePreviewRemove,
                    &[("id", "1"), ("role", "user"), ("snippet", "keep prompt")],
                ),
                localized_copy(
                    *locale,
                    MessageId::PurgePreviewOffload,
                    &[
                        ("id", "4"),
                        ("role", "assistant"),
                        ("snippet", "archive me"),
                    ],
                ),
                localized_copy(*locale, MessageId::PurgePreviewPairedHeader, &[]),
                localized_copy(
                    *locale,
                    MessageId::PurgePreviewPairedRemove,
                    &[
                        ("id", "6"),
                        ("paired", "5"),
                        ("role", "user"),
                        ("snippet", "paired removal result"),
                    ],
                ),
                localized_copy(
                    *locale,
                    MessageId::PurgePreviewPairedOffload,
                    &[
                        ("id", "8"),
                        ("paired", "7"),
                        ("role", "user"),
                        ("snippet", "paired offload result"),
                    ],
                ),
            ];
            let replace_line = localized_copy(
                *locale,
                MessageId::PurgePreviewReplace,
                &[
                    ("id", "2"),
                    ("block", "0"),
                    ("pattern", "read \\d+ files"),
                    ("with", "read files"),
                ],
            );
            let matched_segment = localized_copy(
                *locale,
                MessageId::PurgePreviewReplaceMatched,
                &[("matched", "read 12 files"), ("count", "1")],
            );
            expected.push(format!("{replace_line} {matched_segment}"));
            let no_match_line = localized_copy(
                *locale,
                MessageId::PurgePreviewReplace,
                &[
                    ("id", "3"),
                    ("block", "0"),
                    ("pattern", "missing pattern"),
                    ("with", "x"),
                ],
            );
            expected.push(format!(
                "{no_match_line} {}",
                tr(*locale, MessageId::PurgePreviewReplaceNoMatch)
            ));
            for line in &expected {
                assert!(
                    localized.contains(line.as_str()),
                    "{} is missing {line:?}: {}",
                    locale.tag(),
                    localized
                );
            }
        }
    }

    #[test]
    fn purge_preview_localization_passes_the_whole_preview_through_when_a_line_does_not_match() {
        let messages = vec![
            msg_text("user", "keep prompt"),
            msg_text("assistant", "read 12 files"),
        ];
        let ops = vec![PurgeOp::Remove { msg_id: 1 }, PurgeOp::Remove { msg_id: 2 }];
        let preview = format_purge_preview(&messages, &ops);
        let localized = localize_purge_preview(&preview, Locale::ZhHans);
        assert_ne!(localized, preview);
        assert!(
            localized.contains(
                tr(Locale::ZhHans, MessageId::PurgePreviewRemove)
                    .replace("{id}", "1")
                    .replace("{role}", "user")
                    .replace("{snippet}", "keep prompt")
                    .as_str()
            ),
            "{localized}"
        );

        let mut drifted = PurgePreviewTemplates::english();
        drifted.summary = "Purge preview: {ops} operation(s) on {messages} message(s).".to_string();
        let untouched = localize_purge_preview_with(&preview, Locale::ZhHans, &drifted);
        assert_eq!(untouched, preview);
    }

    #[test]
    fn purge_preview_english_copy_stays_byte_identical_to_the_legacy_literals() {
        const LEGACY_SUMMARY: &str = "Purge preview: {ops} operation(s) on {messages} message(s). Nothing changes until you confirm.";
        const LEGACY_REMOVE: &str = "- remove message {id} ({role}, \"{snippet}\")";
        const LEGACY_OFFLOAD: &str = "- offload message {id} ({role}, \"{snippet}\")";
        const LEGACY_REPLACE: &str =
            "- replace message {id} block {block}: /{pattern}/ → \"{with}\"";
        const LEGACY_PAIRED_HEADER: &str = "Also changed by tool-call pairing:";
        const LEGACY_PAIRED_REMOVE: &str =
            "- also remove message {id} (paired with {paired}): ({role}, \"{snippet}\")";
        const LEGACY_PAIRED_OFFLOAD: &str =
            "- also offload message {id} (paired with {paired}): ({role}, \"{snippet}\")";

        fn legacy(line: &str, args: &[(&str, &str)]) -> String {
            let mut rendered = line.to_string();
            for (key, value) in args {
                rendered = rendered.replace(&format!("{{{key}}}"), value);
            }
            rendered
        }

        let (messages, ops) = preview_fixture();
        let preview = format_purge_preview(&messages, &ops);
        let lines: Vec<&str> = preview.lines().collect();
        assert!(
            lines.contains(&legacy(LEGACY_SUMMARY, &[("ops", "6"), ("messages", "8")]).as_str()),
            "{preview}"
        );
        assert!(
            lines.contains(
                &legacy(
                    LEGACY_REMOVE,
                    &[("id", "1"), ("role", "user"), ("snippet", "keep prompt")]
                )
                .as_str()
            ),
            "{preview}"
        );
        assert!(
            lines.contains(
                &legacy(
                    LEGACY_OFFLOAD,
                    &[
                        ("id", "4"),
                        ("role", "assistant"),
                        ("snippet", "archive me")
                    ]
                )
                .as_str()
            ),
            "{preview}"
        );
        assert!(lines.contains(&LEGACY_PAIRED_HEADER), "{preview}");
        assert!(
            lines.contains(
                &legacy(
                    LEGACY_PAIRED_REMOVE,
                    &[
                        ("id", "6"),
                        ("paired", "5"),
                        ("role", "user"),
                        ("snippet", "paired removal result"),
                    ]
                )
                .as_str()
            ),
            "{preview}"
        );
        assert!(
            lines.contains(
                &legacy(
                    LEGACY_PAIRED_OFFLOAD,
                    &[
                        ("id", "8"),
                        ("paired", "7"),
                        ("role", "user"),
                        ("snippet", "paired offload result"),
                    ]
                )
                .as_str()
            ),
            "{preview}"
        );
        let matched_replace = legacy(
            LEGACY_REPLACE,
            &[
                ("id", "2"),
                ("block", "0"),
                ("pattern", "read \\d+ files"),
                ("with", "read files"),
            ],
        );
        let matched_segment = tr(Locale::En, MessageId::PurgePreviewReplaceMatched)
            .replace("{matched}", "read 12 files")
            .replace("{count}", "1");
        assert!(
            lines.contains(&format!("{matched_replace} {matched_segment}").as_str()),
            "{preview}"
        );
        let no_match_replace = legacy(
            LEGACY_REPLACE,
            &[
                ("id", "3"),
                ("block", "0"),
                ("pattern", "missing pattern"),
                ("with", "x"),
            ],
        );
        assert!(
            lines.contains(
                &format!(
                    "{no_match_replace} {}",
                    tr(Locale::En, MessageId::PurgePreviewReplaceNoMatch)
                )
                .as_str()
            ),
            "{preview}"
        );
    }

    #[test]
    fn prune_context_advice_ranks_only_four_groups_with_original_ids() {
        let mut messages = Vec::new();
        for (group, size) in [5_000, 6_200, 7_200, 7_200, 6_200, 4_200, 3_000]
            .into_iter()
            .enumerate()
        {
            let id = format!("read-{group}");
            messages.push(msg_tool_use(&id, "read", json!({"path":"src.rs"})));
            messages.push(msg_tool_result(&id, &"x".repeat(size)));
        }
        let protected_from = messages.len();
        messages.push(msg_text("user", "Keep the active turn"));
        let index = format_prune_context_index(&messages, protected_from);
        let suggestions = index
            .lines()
            .filter_map(|line| line.strip_prefix(r#"- {"op":"offload","msg":"#))
            .map(|rest| rest.split_once('}').unwrap().0.parse::<usize>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(suggestions, [5, 7, 3, 9], "{index}");
        assert!(index.contains("[15] user"), "{index}");
        assert!(index.contains("[protected: active turn]"), "{index}");

        for msg_id in suggestions {
            assert!(!prune_ops_touch_protected_range(
                &messages,
                &[PurgeOp::Offload { msg_id }],
                protected_from,
            ));
        }
    }

    #[test]
    fn prune_advice_and_receipt_price_the_later_tokens_a_change_resends() {
        let tokens = |messages: &[Message]| -> usize {
            messages
                .iter()
                .map(|message| crate::compaction::estimate_tokens_for_message(message, true))
                .sum()
        };
        let before = vec![
            msg_text("user", "first request"),
            msg_tool_use("old", "read", json!({"path":"old.rs"})),
            msg_tool_result("old", &"x".repeat(8_000)),
            msg_text("assistant", &"later answer ".repeat(400)),
            msg_text("user", "Keep the active turn"),
        ];
        let mut after = before.clone();
        after.drain(1..3);
        assert_eq!(
            tokens_after_first_change(&before, &after),
            tokens(&after[1..])
        );
        assert_eq!(tokens_after_first_change(&before, &before), 0);
        assert_eq!(tokens_after_first_change(&before, &before[..4]), 0);

        let index = format_prune_context_index(&before, 4);
        assert!(index.contains("without provider cache reuse"), "{index}");
        let advice = index
            .lines()
            .find(|line| line.starts_with("- {\"op\":\"offload\""))
            .expect("one suggestion");
        let resent = advice
            .split_once("freed, ~")
            .and_then(|(_, rest)| rest.split_once(' '))
            .and_then(|(count, _)| count.parse::<usize>().ok())
            .expect("resent estimate");
        assert!(resent >= tokens(&before[3..]), "{advice}");
        assert!(resent < tokens(&before[1..]), "{advice}");
    }

    #[test]
    fn prune_context_advice_excludes_incomplete_ambiguous_and_protected_groups() {
        let output = "x".repeat(5_000);
        let mut batched = msg_tool_use("old", "read", json!({"path":"old.rs"}));
        batched
            .content
            .extend(msg_tool_use("active", "read", json!({"path":"active.rs"})).content);
        let mut incomplete = msg_tool_use("known", "read", json!({"path":"known.rs"}));
        incomplete
            .content
            .extend(msg_tool_use("missing", "read", json!({"path":"missing.rs"})).content);
        let mut mixed = msg_tool_use("mixed", "read", json!({"path":"mixed.rs"}));
        mixed
            .content
            .extend(msg_text("assistant", "Keep the local decision").content);
        let mut messages = vec![
            batched,
            msg_tool_result("old", &output),
            incomplete,
            msg_tool_result("known", &output),
            msg_tool_use("reused", "read", json!({"path":"a.rs"})),
            msg_tool_result("reused", &output),
            msg_tool_use("reused", "read", json!({"path":"b.rs"})),
            msg_tool_result("reused", &output),
            mixed,
            msg_tool_result("mixed", &output),
            msg_tool_result("backwards", &output),
            msg_tool_use("backwards", "read", json!({"path":"backwards.rs"})),
            msg_tool_use("safe", "read", json!({"path":"safe.rs"})),
            msg_tool_result("safe", &output),
        ];
        messages.extend(serde_json::from_value::<Vec<Message>>(json!([
            {"role":"assistant","content":[{"type":"server_tool_use","id":"server","name":"tool_search","input":{}}]},
            {"role":"assistant","content":[{"type":"tool_search_tool_result","tool_use_id":"server","content":{"payload":output}}]},
            {"role":"assistant","content":[{"type":"tool_use","id":"failed","name":"read","input":{"path":"failed.rs"}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"failed","is_error":true,"content":output}]}
        ])).unwrap());
        let protected_from = messages.len();
        messages.push(msg_text("user", "Active user message"));
        messages.push(msg_tool_result("active", &output));
        let index = format_prune_context_index(&messages, protected_from);
        let suggestions = index
            .lines()
            .filter(|line| line.starts_with(r#"- {"op":"offload","msg":"#))
            .collect::<Vec<_>>();
        assert_eq!(suggestions.len(), 1, "{index}");
        assert!(suggestions[0].contains(r#""msg":13}"#), "{index}");
        assert!(prune_ops_touch_protected_range(
            &messages,
            &[PurgeOp::Offload { msg_id: 1 }],
            protected_from,
        ));
    }

    #[test]
    fn purge_pair_closure_indexes_a_long_chain_once() {
        let mut messages = vec![msg_tool_use("0", "read", json!({}))];
        for idx in 1..4_096 {
            let mut message = msg_tool_result(&(idx - 1).to_string(), "data");
            message
                .content
                .extend(msg_tool_use(&idx.to_string(), "read", json!({})).content);
            messages.push(message);
        }
        messages.push(msg_tool_result("4095", "final data"));
        let mut selected = FastHashSet::from_iter([0]);
        cascade_tool_pair_removals(&messages, &mut selected);
        assert_eq!(selected.len(), messages.len());
        assert_eq!(
            format_prune_context_index(&messages, messages.len())
                .lines()
                .filter(|line| line.starts_with("Suggested durable offloads"))
                .count(),
            0
        );
    }

    #[test]
    fn advised_offload_archives_both_members_without_mutating_inspection() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let _env = lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _state = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let session_id = "prune-advice-archive";
        let messages = vec![
            msg_tool_use("old", "read", json!({"path":"old.rs"})),
            msg_tool_result("old", &"original exact content".repeat(256)),
            msg_text("user", "Keep the active turn"),
        ];
        let index = format_prune_context_index(&messages, 2);
        let proposed = index
            .lines()
            .find_map(|line| {
                line.strip_prefix("- ")
                    .map(|row| row.split_once(" — ").unwrap().0)
            })
            .unwrap();
        assert!(!home.path().join("sessions").exists());
        let ops = parse_purge_operations(
            &json!({"operations":[serde_json::from_str::<serde_json::Value>(proposed).unwrap()]}),
            messages.len(),
        )
        .unwrap();
        let result = execute_purge_operations(&messages, &ops, session_id).unwrap();
        assert_eq!(result.offloaded_count, 2);
        assert_eq!(result.messages[1], messages[2]);
        let pointer = block_content_text(&result.messages[0].content[0]);
        let handle = pointer
            .split_whitespace()
            .find(|part| part.starts_with("art_purge_"))
            .unwrap()
            .trim_end_matches(',');
        let metadata =
            crate::tools::large_output_router::read_evidence_metadata(session_id, handle).unwrap();
        let path = home
            .path()
            .join("sessions")
            .join(session_id)
            .join(&metadata.storage_path);
        let archive: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            archive["messages"],
            json!([
                {"message_id": 1, "message": messages[0]},
                {"message_id": 2, "message": messages[1]}
            ]),
        );
    }

    #[test]
    fn prune_context_index_marks_protected_tail_and_blocks_cascading_into_active_turn() {
        let messages = vec![
            msg_text("user", "old prompt"),
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::ToolUse {
                    id: "t_old".to_string(),
                    name: "bash".to_string(),
                    input: json!({"command": "echo hi"}),
                    execution_id: None,
                    caller: None,
                    thought_signature: None,
                }],
            },
            Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    execution: None,
                    tool_use_id: "t_old".to_string(),
                    content: "hi".to_string(),
                    execution_id: None,
                    is_error: None,
                    content_blocks: None,
                }],
            },
            msg_text("user", "active turn prompt"),
        ];

        let index = format_prune_context_index(&messages, 3);
        assert!(index.contains("[4] user"), "{index}");
        assert!(index.contains("[protected: active turn]"), "{index}");
        assert!(!prune_ops_touch_protected_range(
            &messages,
            &[PurgeOp::Offload { msg_id: 2 }],
            3,
        ));
        assert!(prune_ops_touch_protected_range(
            &messages,
            &[PurgeOp::Remove { msg_id: 4 }],
            3,
        ));
        assert!(prune_ops_touch_protected_range(
            &messages,
            &[PurgeOp::Offload { msg_id: 2 }],
            2,
        ));
    }
}
