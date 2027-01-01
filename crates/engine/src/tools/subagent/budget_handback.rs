use codewhale_protocol::request::ToolCallKey;

use super::*;

pub(super) fn wall_deadline(runtime: &SubAgentRuntime) -> Option<Instant> {
    runtime
        .worker_profile
        .wall_deadline_ms
        .and_then(|deadline| {
            Instant::now().checked_add(Duration::from_millis(
                deadline.saturating_sub(epoch_millis_now()),
            ))
        })
}

pub(super) fn repair_stopped_tool_calls(messages: &mut Vec<Message>, cause: &str) {
    // Keep the final call blocks, so keys remain borrowed from their original
    // identities while repair changes the message vector.
    let final_calls = messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map(|message| message.content.clone())
        .unwrap_or_default();
    let repair =
        codewhale_runtime::tool_history_repair::repair_tool_call_pairs_for_provider(messages);
    let final_message = messages
        .iter()
        .rposition(|message| message.role == Role::Assistant);
    for (message_index, block_index) in repair.repaired_result_positions {
        if !final_message.is_some_and(|index| message_index > index) {
            continue;
        }
        let block = &mut messages[message_index].content[block_index];
        let key = block.tool_call_key();
        let is_final_call = key.is_some_and(|key| !key.as_str().trim().is_empty())
            && final_calls.iter().any(|call| {
                matches!(call, ContentBlock::ToolUse { .. }) && call.tool_call_key() == key
            });
        if is_final_call && let ContentBlock::ToolResult { content, .. } = block {
            *content = format!("{BUDGET_REPAIR_PREFIX} Terminal status: budget_exhausted. {cause}");
        }
    }
}

const HANDBACK_DIGEST_DIR: &str = "subagent-results";

/// Private state-root path of a child's budget-death result artifact
/// (#6536). Derived from `agent_id`, never accepted from input.
fn digest_artifact_relative_path(agent_id: &str) -> PathBuf {
    let digest = codewhale_runtime::hashing::sha256_hex(agent_id.as_bytes());
    Path::new(".codewhale")
        .join("state")
        .join(HANDBACK_DIGEST_DIR)
        .join(format!("{digest}.md"))
}

/// Record the child's budget-death deliverable as a private file under the
/// manager state root (#6536). The host stores its retained result
/// here before terminal delivery. Blocking IO runs under `spawn_blocking`.
///
/// Known limitation: the file outlives the agent record; removing an agent
/// does not delete it.
pub(super) async fn write_digest_artifact(
    runtime: &SubAgentRuntime,
    agent_id: &str,
    body: String,
) -> Option<PathBuf> {
    let state_root = runtime.manager.read().await.state_root.clone();
    let agent = agent_id.to_string();
    let written = tokio::task::spawn_blocking(move || -> Result<PathBuf> {
        let relative = digest_artifact_relative_path(&agent);
        let path = checked_subagent_state_path(&state_root, &relative)?;
        create_private_subagent_transcript(&state_root, &path, body.as_bytes())?;
        Ok(path)
    })
    .await;
    match written {
        Ok(Ok(path)) => Some(path),
        Ok(Err(error)) => {
            tracing::warn!(target: "subagent", agent_id, %error, "budget digest artifact not written");
            None
        }
        Err(error) => {
            tracing::warn!(target: "subagent", agent_id, %error, "budget digest artifact task failed");
            None
        }
    }
}

const MAX_PARTIAL_CHARS: usize = 4_000;

fn append_worker_report(digest: &mut String, report: &str) {
    if !digest.is_empty() {
        digest.push_str("\n\n");
    }
    digest.push_str("Worker report (unverified):\n");
    let remaining = MAX_PARTIAL_CHARS.saturating_sub(digest.chars().count());
    let total = report.chars().count();
    if total <= remaining {
        digest.push_str(report);
        return;
    }
    let notice = |shown| {
        format!(
            "[Partial output truncated: {shown} of {total} characters shown. To inspect the retained transcript, request agent status with detail and read its transcript_handle.]\n"
        )
    };
    let shown = remaining.saturating_sub(notice(remaining).chars().count());
    digest.push_str(&notice(shown));
    digest.extend(report.chars().take(shown));
}

fn own_history_start(messages: &[impl AsRef<Message>], fork_context: bool) -> Option<usize> {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    if !fork_context {
        return Some(0);
    }
    messages
        .iter()
        .rposition(|message| {
            message.role == Role::System
                && message.content.iter().any(|block| {
                    matches!(block, ContentBlock::Text { text, .. }
                        if text.starts_with(SUBAGENT_CONTEXT_OPEN))
                })
        })
        .map(|index| index + 1)
}

pub(crate) fn latest_worker_text(
    messages: &[impl AsRef<Message>],
    fork_context: bool,
) -> Option<String> {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    let own_start = own_history_start(messages, fork_context)?;
    messages[own_start..]
        .iter()
        .rev()
        .filter(|message| message.role.is_assistant_like())
        .find_map(|message| {
            let text = message
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text, .. } if !text.trim().is_empty() => {
                        Some(text.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            (!text.is_empty()).then_some(text)
        })
}

pub(super) fn partial_text(
    messages: &[impl AsRef<Message>],
    agent_id: &str,
    fork_context: bool,
    report: Option<&str>,
    redact: impl Fn(&str) -> String,
) -> String {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    let own_start = own_history_start(messages, fork_context);
    let mut digest = tool_activity(messages, agent_id, own_start, &redact);
    let report = report
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| latest_worker_text(messages, fork_context));
    if let Some(report) = report {
        append_worker_report(&mut digest, &redact(&report));
    } else {
        if !digest.is_empty() {
            digest.push_str("\n\n");
        }
        if own_start.is_some() {
            digest.push_str("No assistant text was recorded.");
        } else {
            digest.push_str("No attributable worker report was retained.");
        }
        digest.push_str(" Inspect the retained transcript for details.");
    }
    digest
}

fn tool_activity(
    messages: &[impl AsRef<Message>],
    agent_id: &str,
    own_start: Option<usize>,
    redact: &impl Fn(&str) -> String,
) -> String {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    const MAX_TOOL_ENTRIES: usize = 12;
    const MAX_ACTIVITY_MESSAGES: usize = 256;
    let recent_start = messages.len().saturating_sub(MAX_ACTIVITY_MESSAGES);
    let activity_start = own_start.unwrap_or(0).max(recent_start);
    let recent = &messages[activity_start..];
    let owner_prefix = format!("agent:{agent_id}:approval:");
    let mut calls = HashMap::new();
    for message in recent
        .iter()
        .filter(|message| message.role.is_assistant_like())
    {
        for block in &message.content {
            if matches!(block, ContentBlock::ToolUse { .. })
                && let Some(key) = block.tool_call_key()
            {
                *calls.entry(key).or_insert(0usize) += 1;
            }
        }
    }

    let mut digest = String::new();
    let mut segment_end = recent.len();
    let mut count = 0;
    for (i, message) in recent.iter().enumerate().rev() {
        if !message.role.is_assistant_like() {
            continue;
        }
        let results = &recent[i + 1..segment_end];
        segment_end = i;
        for block in message.content.iter().rev() {
            let ContentBlock::ToolUse {
                id, name, input, ..
            } = block
            else {
                continue;
            };
            let key = block.tool_call_key().expect("tool call key");
            let attributable = match key {
                ToolCallKey::Execution(id) => id
                    .strip_prefix(&owner_prefix)
                    .is_some_and(|suffix| Uuid::parse_str(suffix).is_ok()),
                ToolCallKey::LegacyProvider(id) => own_start.is_some() && !id.trim().is_empty(),
            };
            if !attributable {
                continue;
            }
            count += 1;
            if count > MAX_TOOL_ENTRIES {
                continue;
            }
            if digest.is_empty() {
                digest.push_str("Recorded tool activity (newest first):");
            }
            let (label, target) = tool_label_and_target(name, input);
            let status = retained_result_status(results, key, id, calls[&key]);
            digest.push_str("\n- ");
            digest.push_str(label);
            if let Some(target) = target {
                digest.push(' ');
                digest.push_str(&lifecycle::text_preview(&redact(target), 120));
            }
            digest.push_str(" — ");
            digest.push_str(status);
        }
    }
    if count > MAX_TOOL_ENTRIES {
        digest.push_str(&format!("\n- ...and {} more", count - MAX_TOOL_ENTRIES));
    }
    if !digest.is_empty() && recent_start > own_start.unwrap_or(0) {
        digest.push_str("\nEarlier history is outside this preview.");
    }
    digest
}

fn retained_result_status(
    results: &[impl AsRef<Message>],
    key: ToolCallKey<'_>,
    provider_id: &str,
    call_count: usize,
) -> &'static str {
    let results = codewhale_models::message_refs(results);
    let results = results.as_slice();
    let mut matching = results
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.content)
        .filter(|block| {
            matches!(block, ContentBlock::ToolResult { .. }) && block.tool_call_key() == Some(key)
        });
    let result = matching.next();
    if call_count != 1 || matching.next().is_some() {
        return "ambiguous transcript record";
    }
    match result {
        Some(ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
            ..
        }) if tool_use_id == provider_id && !is_synthetic_result(content) => {
            if *is_error == Some(true) {
                "error result retained"
            } else {
                "result retained"
            }
        }
        _ => "no result evidence",
    }
}

const BUDGET_REPAIR_PREFIX: &str =
    "Tool call not executed: task execution stopped at its budget boundary.";

fn is_synthetic_result(content: &str) -> bool {
    use codewhale_runtime::tool_history_repair::CRASH_REPAIR_CONTENT;

    content == CRASH_REPAIR_CONTENT
        || [
            BUDGET_REPAIR_PREFIX,
            "Tool not executed:",
            "Skipped: user steered turn before this tool ran.",
            "Interrupted: the user steered the turn after this tool had started,",
            "Tool execution was interrupted before a result was received.",
        ]
        .iter()
        .any(|prefix| content.starts_with(prefix))
}

fn tool_label_and_target<'a>(
    name: &str,
    input: &'a serde_json::Value,
) -> (&'static str, Option<&'a str>) {
    let label = match codewhale_execpolicy::canonical_action::canonical_action_alias(name, input) {
        "read_file" | "Read" => "Read",
        "list_files" | "Glob" => "List files",
        "grep_files" | "Grep" => "Search files",
        "exec_shell" | "Bash" => return ("Shell", None),
        "write_file" | "Write" => return ("Write", None),
        "edit_file" | "Edit" => return ("Edit", None),
        _ => return ("Tool call", None),
    };
    let target = input
        .get("path")
        .and_then(serde_json::Value::as_str)
        .map(|path| path.strip_prefix("./").unwrap_or(path))
        .filter(|path| {
            path.len() <= 4_096
                && path
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-/".contains(&byte))
                && path
                    .split('/')
                    .all(|part| !part.is_empty() && !part.starts_with('.'))
        });
    (label, target)
}
