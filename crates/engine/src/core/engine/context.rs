//! Context budgeting and prompt-shaping helpers for the engine.
//!
//! These functions are shared by the streaming turn loop, capacity flow, and
//! engine session maintenance code. Keeping them here prevents the top-level
//! engine module from accumulating unrelated context-policy details.

#[cfg(test)]
pub(super) use crate::route_budget::effective_max_output_tokens;
#[cfg(test)]
pub(super) use crate::route_budget::effective_max_output_tokens_for_route;
use crate::tools::spec::ToolResult;
use codewhale_config::ProviderKind;
use codewhale_config::route::RouteLimits;
use codewhale_models::SystemPrompt;
use codewhale_runtime::context_budget::ContextBudget;
use serde_json::Value;

pub(super) struct ObservedContextUpdate {
    pub(super) current_text: String,
    pub(super) message: Option<String>,
    pub(super) notice: Option<String>,
    pub(super) assembly: Option<crate::project_context::InstructionAssembly>,
}

/// Allow a few emergency recovery attempts before failing the turn.
pub(super) const MAX_CONTEXT_RECOVERY_ATTEMPTS: u8 = 2;
/// Max chars to keep from metadata-provided output summaries.
const TOOL_RESULT_METADATA_SUMMARY_CHARS: usize = 320;

#[cfg(test)]
pub(super) use codewhale_models::turn_classify::COMPACTION_SUMMARY_MARKER;

/// What the model sees of one tool result (#6508).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResultContextView {
    pub text: String,
    /// The view leaves out bytes of the result and no session artifact holds
    /// them yet. The engine saves the full output before the result fans out,
    /// so the view it builds afterwards can name a ref instead.
    pub needs_full_output_artifact: bool,
}

impl ToolResultContextView {
    fn whole(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            needs_full_output_artifact: false,
        }
    }
}

/// A structured summary and whether it left anything of the raw result out.
struct ContextSummary {
    text: String,
    lossy: bool,
}

/// Where the full output of a tool call can be read back, from its metadata.
struct RecoveryRef<'a> {
    path: &'a str,
    /// The `art_<id>` ref `retrieve_tool_result` resolves. `None` for a
    /// legacy spill, which no tool call reaches.
    artifact_id: Option<&'a str>,
}

pub(crate) fn offers_retrieval(metadata: Option<&Value>) -> bool {
    recovery_ref(metadata).is_some_and(|recovery| recovery.artifact_id.is_some())
}

fn recovery_ref(metadata: Option<&Value>) -> Option<RecoveryRef<'_>> {
    let obj = metadata?.as_object()?;
    let text = |key: &str| {
        obj.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    if let Some(artifact_id) = text("artifact_id").filter(|id| id.starts_with("art_")) {
        let path = text("artifact_path").or_else(|| text("spillover_path"))?;
        return Some(RecoveryRef {
            path,
            artifact_id: Some(artifact_id),
        });
    }
    text("spillover_path").map(|path| RecoveryRef {
        path,
        artifact_id: None,
    })
}

pub(super) fn summarize_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let take = limit.saturating_sub(3);
    let mut out: String = text.chars().take(take).collect();
    out.push_str("...");
    out
}

/// [`summarize_text`] that records whether it cut anything.
fn keep_text(text: &str, limit: usize, lossy: &mut bool) -> String {
    let kept = summarize_text(text, limit);
    *lossy |= kept.len() != text.len();
    kept
}

/// [`summarize_text_head_tail`] that records whether it cut anything.
fn keep_head_tail(text: &str, limit: usize, lossy: &mut bool) -> String {
    let kept = summarize_text_head_tail(text, limit);
    *lossy |= kept.len() != text.len();
    kept
}

fn summarize_text_head_tail(text: &str, limit: usize) -> String {
    let total = text.chars().count();
    if total <= limit {
        return text.to_string();
    }
    if limit <= 20 {
        return summarize_text(text, limit);
    }

    let marker = "\n\n[... output truncated for context ...]\n\n";
    let marker_len = marker.chars().count();
    if limit <= marker_len + 20 {
        return summarize_text(text, limit);
    }

    let remaining = limit - marker_len;
    let head_len = remaining.saturating_mul(2) / 3;
    let tail_len = remaining.saturating_sub(head_len);
    let head: String = text.chars().take(head_len).collect();
    let tail_vec: Vec<char> = text.chars().rev().take(tail_len).collect();
    let tail: String = tail_vec.into_iter().rev().collect();
    format!("{head}{marker}{tail}")
}

fn tool_result_metadata_summary(metadata: Option<&serde_json::Value>) -> Option<String> {
    let obj = metadata?.as_object()?;
    for key in ["summary", "stdout_summary", "stderr_summary", "message"] {
        if let Some(text) = obj.get(key).and_then(serde_json::Value::as_str) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(summarize_text(trimmed, TOOL_RESULT_METADATA_SUMMARY_CHARS));
            }
        }
    }
    None
}

fn summarize_subagent_status(status: &serde_json::Value, lossy: &mut bool) -> String {
    if let Some(raw) = status.as_str() {
        return raw.to_string();
    }
    if let Some(obj) = status.as_object()
        && let Some((kind, value)) = obj.iter().next()
    {
        if let Some(reason) = value.as_str().filter(|s| !s.trim().is_empty()) {
            return format!("{kind}({})", keep_text(reason.trim(), 120, lossy));
        }
        return kind.to_string();
    }
    status.to_string()
}

fn compact_transcript_handle_text(value: &serde_json::Value) -> Option<String> {
    let raw = value.get("transcript_handle").or_else(|| {
        value
            .get("snapshot")
            .and_then(|s| s.get("transcript_handle"))
    })?;
    if let Some(text) = raw.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(text.to_string());
    }
    if raw.is_object() {
        let mut handle = raw.clone();
        if let Some(preview) = handle.get("repr_preview").and_then(Value::as_str) {
            handle["repr_preview"] = Value::String(summarize_text(preview, 120));
        }
        return serde_json::to_string(&handle).ok();
    }
    None
}

fn summarize_subagent_snapshot(
    snapshot: &serde_json::Value,
    index: usize,
    result_limit: usize,
    lossy: &mut bool,
) -> String {
    let transcript_handle = compact_transcript_handle_text(snapshot);
    let target = snapshot.get("snapshot").unwrap_or(snapshot);

    let Some(obj) = target.as_object() else {
        return format!(
            "- item {index}: {}",
            keep_text(&target.to_string(), result_limit, lossy)
        );
    };

    let agent_id = obj
        .get("agent_id")
        .and_then(serde_json::Value::as_str)
        .or_else(|| snapshot.get("agent_id").and_then(serde_json::Value::as_str))
        .unwrap_or("unknown");
    let agent_type = obj
        .get("agent_type")
        .and_then(serde_json::Value::as_str)
        .or_else(|| obj.get("role").and_then(serde_json::Value::as_str))
        .or_else(|| snapshot.get("role").and_then(serde_json::Value::as_str))
        .or_else(|| {
            snapshot
                .pointer("/child_route/canonical_role")
                .and_then(serde_json::Value::as_str)
        })
        .unwrap_or("agent");
    let status = obj
        .get("status")
        .or_else(|| snapshot.get("status"))
        .map(|status| summarize_subagent_status(status, lossy))
        .unwrap_or_else(|| "unknown".to_string());
    let objective = obj
        .get("assignment")
        .and_then(|assignment| assignment.get("objective"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| keep_text(s, 220, lossy));
    let result = obj
        .get("result")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| keep_text(s, result_limit, lossy));
    let steps = obj
        .get("steps_taken")
        .or_else(|| obj.get("steps"))
        .and_then(serde_json::Value::as_u64);
    let duration_ms = obj.get("duration_ms").and_then(serde_json::Value::as_u64);
    let workspace = obj
        .get("workspace")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            snapshot
                .get("workspace")
                .and_then(serde_json::Value::as_str)
        })
        .or_else(|| {
            snapshot
                .pointer("/worker_record/spec/workspace")
                .and_then(serde_json::Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let git_branch = obj
        .get("git_branch")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            snapshot
                .get("git_branch")
                .and_then(serde_json::Value::as_str)
        })
        .or_else(|| {
            snapshot
                .pointer("/worker_record/spec/git_branch")
                .and_then(serde_json::Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut lines = vec![format!("- {agent_id} ({agent_type}) status={status}")];
    if let Some(objective) = objective {
        lines.push(format!("  objective: {objective}"));
    }
    match result {
        Some(result) => lines.push(format!("  result: {result}")),
        None => lines.push("  result: not available yet".to_string()),
    }
    if steps.is_some() || duration_ms.is_some() {
        let steps = steps
            .map(|n| n.to_string())
            .unwrap_or_else(|| "?".to_string());
        let duration_ms = duration_ms
            .map(|n| n.to_string())
            .unwrap_or_else(|| "?".to_string());
        lines.push(format!("  stats: steps={steps}, duration_ms={duration_ms}"));
    }
    if let Some(workspace) = workspace {
        lines.push(format!("  workspace: {workspace}"));
    }
    if let Some(git_branch) = git_branch {
        lines.push(format!("  git_branch: {git_branch}"));
    }
    if let Some(handle) = transcript_handle {
        lines.push(format!("  transcript_handle: {handle}"));
    }
    lines.join("\n")
}

/// Guidance heading every summarized sub-agent result. It names only tools
/// the model can call (#6747).
fn subagent_summary_guidance_for(has_transcript_handle: bool) -> String {
    if has_transcript_handle {
        "Child results are self-reports; verify side effects with `read` (or `bash`, e.g. `git status`, where available) before claiming success.\n\
         Call `handle_read` on `transcript_handle` for bounded transcript slices when the returned summary is not enough.\n"
            .to_string()
    } else {
        "Child results are self-reports; verify side effects with `read` (or `bash`, e.g. `git status`, where available) before claiming success.\n\
         Call `handle_read` for bounded transcript slices when the returned summary is not enough.\n"
            .to_string()
    }
}

#[cfg(test)]
pub fn subagent_summary_guidance() -> String {
    subagent_summary_guidance_for(true)
}

fn is_subagent_control_action(action: &str) -> bool {
    matches!(
        action,
        "start"
            | "peek"
            | "status"
            | "cancel"
            | "wait"
            | "roster"
            | "message"
            | "followup"
            | "interrupt"
            | "claim"
            | "release"
    )
}

fn status_is_in_flight(value: &serde_json::Value) -> bool {
    value
        .get("status")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|status| {
            matches!(
                status.trim().to_ascii_lowercase().as_str(),
                "running" | "starting" | "queued" | "model_wait" | "tool_wait"
            )
        })
}

/// A payload is a sub-agent snapshot when it carries the identity/status shape
/// this summarizer knows how to render (`agent_id`/`agent_type`, optionally
/// wrapped in a `snapshot` field).
fn looks_like_subagent_snapshot(value: &serde_json::Value) -> bool {
    if value
        .get("action")
        .and_then(serde_json::Value::as_str)
        .is_some_and(is_subagent_control_action)
    {
        return false;
    }
    let inner = value.get("snapshot").unwrap_or(value);
    let Some(obj) = inner.as_object() else {
        return false;
    };
    if !(obj.contains_key("agent_id") || obj.contains_key("agent_type")) {
        return false;
    }
    let has_result = obj
        .get("result")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|text| !text.trim().is_empty());
    has_result || !(status_is_in_flight(inner) || status_is_in_flight(value))
}

/// Sub-agent snapshots shown in full before the rest are only counted.
const SUBAGENT_SNAPSHOTS_SHOWN: usize = 8;
/// Floor for one sub-agent's result text on the smallest routes.
const SUBAGENT_RESULT_MIN_CHARS: usize = 1_600;

fn compact_subagent_tool_result_for_context(
    tool_name: &str,
    raw: &str,
    metadata: Option<&Value>,
    budget: usize,
) -> Option<ContextSummary> {
    if tool_name != "agent" {
        return None;
    }
    if metadata
        .and_then(|meta| meta.get("action"))
        .and_then(Value::as_str)
        .is_some_and(is_subagent_control_action)
    {
        return None;
    }

    let parsed: serde_json::Value = serde_json::from_str(raw).ok()?;
    if parsed
        .get("action")
        .and_then(Value::as_str)
        .is_some_and(is_subagent_control_action)
    {
        return None;
    }
    let snapshots: Vec<&serde_json::Value> = match &parsed {
        serde_json::Value::Array(items) => items.iter().collect(),
        serde_json::Value::Object(_) => vec![&parsed],
        _ => return None,
    };

    // Coordination envelopes (`wait`, `status`, `claim`, ...) carry typed
    // fields the parent needs verbatim: `settled`, `still_running`,
    // `timed_out`, `waited_ms`, `note`. Projecting them through the snapshot
    // renderer replaced every one with `unknown (agent) status=unknown` and
    // dropped the real payload. Summarize only snapshot-shaped results; let
    // anything else fall through to the generic bounded path.
    if snapshots.is_empty()
        || !snapshots
            .iter()
            .all(|value| looks_like_subagent_snapshot(value))
    {
        return None;
    }

    // Each shown result gets an equal share of half the route budget, so a
    // child's report is not cut at a fixed size on a large route.
    let shown = snapshots.len().min(SUBAGENT_SNAPSHOTS_SHOWN);
    let result_limit = (budget / 2 / shown.max(1)).max(SUBAGENT_RESULT_MIN_CHARS);
    let mut lossy = snapshots.len() > SUBAGENT_SNAPSHOTS_SHOWN;
    let has_transcript_handle = snapshots
        .iter()
        .take(SUBAGENT_SNAPSHOTS_SHOWN)
        .any(|snapshot| compact_transcript_handle_text(snapshot).is_some());
    let mut out = String::from("[sub-agent result summarized for parent context]\n");
    out.push_str(&subagent_summary_guidance_for(has_transcript_handle));
    for (idx, snapshot) in snapshots.iter().enumerate() {
        if idx >= SUBAGENT_SNAPSHOTS_SHOWN {
            out.push_str(&format!(
                "- ... {} more sub-agent result(s) omitted from context summary\n",
                snapshots.len().saturating_sub(idx)
            ));
            break;
        }
        out.push_str(&summarize_subagent_snapshot(
            snapshot,
            idx + 1,
            result_limit,
            &mut lossy,
        ));
        out.push('\n');
    }
    Some(ContextSummary {
        text: out.trim_end().to_string(),
        lossy,
    })
}

fn mcp_server_is_admitted(
    rendered_name: &str,
    admitted_servers: &std::collections::HashSet<String>,
) -> bool {
    admitted_servers.contains(rendered_name)
        || admitted_servers.iter().any(|candidate| {
            crate::runtime_handoff::sanitize_mcp_server_name(candidate) == rendered_name
        })
}

fn parse_mcp_server_row(row: &str) -> Option<(&str, codewhale_mcp::ModelServerStatus)> {
    use codewhale_mcp::ModelServerStatus;
    row.match_indices(": ").find_map(|(index, separator)| {
        let rest = &row[index + separator.len()..];
        let end = rest
            .find(|ch: char| !(ch.is_ascii_lowercase() || ch == '_'))
            .unwrap_or(rest.len());
        let (label, details) = rest.split_at(end);
        let status = match label {
            "authorization_required" => ModelServerStatus::AuthorizationRequired,
            "failed" => ModelServerStatus::Failed,
            "connecting" => ModelServerStatus::Connecting,
            "unknown" => ModelServerStatus::Unknown,
            "connected" => ModelServerStatus::Connected,
            "configured" => ModelServerStatus::Configured,
            _ => return None,
        };
        (details.is_empty()
            || details.starts_with(" (")
            || details.starts_with(" — ")
            || details.starts_with(". Key ops"))
        .then_some((&row[..index], status))
    })
}

pub(crate) fn filter_mcp_server_instructions_message(
    message: &codewhale_models::Message,
    admitted_servers: &std::collections::HashSet<String>,
) -> Option<codewhale_models::Message> {
    if let Some(body) = crate::runtime_handoff::mcp_server_instructions_display(message) {
        if admitted_servers.is_empty() {
            return None;
        }
        const OPEN_PREFIX: &str = "<mcp_server_instructions server=\"";
        const OPEN_SUFFIX: &str = "\">\n";
        const CLOSE_TAG: &str = "\n</mcp_server_instructions>";
        let mut kept = Vec::new();
        let mut total = 0usize;
        let mut cursor = body;
        while let Some(start) = cursor.find(OPEN_PREFIX) {
            let after_prefix = &cursor[start + OPEN_PREFIX.len()..];
            let Some(name_end) = after_prefix.find(OPEN_SUFFIX) else {
                break;
            };
            let server = &after_prefix[..name_end];
            let after_open = &after_prefix[name_end + OPEN_SUFFIX.len()..];
            let Some(body_end) = after_open.find(CLOSE_TAG) else {
                break;
            };
            let text = &after_open[..body_end];
            total += 1;
            if mcp_server_is_admitted(server, admitted_servers) {
                kept.push((server.to_string(), text.to_string()));
            }
            cursor = &after_open[body_end + CLOSE_TAG.len()..];
        }
        if kept.is_empty() {
            return None;
        }
        if kept.len() == total {
            return Some(message.clone());
        }
        return Some(crate::runtime_handoff::mcp_server_instructions_runtime_message(&kept));
    }

    if let Some(body) = crate::runtime_handoff::mcp_configured_servers_display(message) {
        if admitted_servers.is_empty() {
            return None;
        }
        let mut kept = Vec::new();
        let mut total = 0usize;
        for line in body.lines() {
            let Some(rest) = line.strip_prefix("- ") else {
                continue;
            };
            total += 1;
            let Some((server, status)) = parse_mcp_server_row(rest) else {
                continue;
            };
            if mcp_server_is_admitted(server, admitted_servers) {
                kept.push((server.to_string(), status));
            }
        }
        if kept.is_empty() {
            return None;
        }
        if kept.len() == total {
            return Some(message.clone());
        }
        return Some(crate::runtime_handoff::mcp_configured_servers_runtime_message(&kept));
    }

    Some(message.clone())
}

pub(crate) fn filter_messages_mcp_server_instructions(
    messages: &mut Vec<codewhale_models::Message>,
    admitted_servers: &std::collections::HashSet<String>,
) {
    let original = std::mem::take(messages);
    *messages = original
        .into_iter()
        .filter_map(|message| filter_mcp_server_instructions_message(&message, admitted_servers))
        .collect();
}

fn json_text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn json_number_text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(|value| {
            value
                .as_i64()
                .map(|n| n.to_string())
                .or_else(|| value.as_u64().map(|n| n.to_string()))
        })
        .or_else(|| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
}

/// Characters a structured summary keeps for its own header lines and the
/// recovery footer, before the rest of the budget goes to output streams.
const STRUCTURED_SUMMARY_FRAME_CHARS: usize = 1_000;
/// Floor for one stream or gate detail on the smallest routes.
const STRUCTURED_DETAIL_MIN_CHARS: usize = 600;

fn compact_run_tests_result_for_context(
    raw: &str,
    metadata: Option<&Value>,
    budget: usize,
) -> Option<ContextSummary> {
    let parsed: Value = serde_json::from_str(raw).ok()?;
    let success = parsed.get("success")?.as_bool()?;
    let exit_code = json_number_text(&parsed, "exit_code").unwrap_or_else(|| "?".to_string());
    let command = json_text(&parsed, "command").unwrap_or("(unknown command)");
    let stdout = json_text(&parsed, "stdout");
    let stderr = json_text(&parsed, "stderr");
    let mut lossy = false;

    let mut lines = vec![
        "[run_tests result summarized for context]".to_string(),
        format!(
            "status: {}, exit_code: {exit_code}",
            if success { "passed" } else { "failed" }
        ),
        format!("command: {}", keep_text(command, 300, &mut lossy)),
    ];
    // The cargo failure summary names the failing tests. It leads, so the
    // names stay inline however long the streams are.
    if let Some(summary) = metadata.and_then(|metadata| json_text(metadata, "summary")) {
        lines.push(format!("failure summary: {summary}"));
    }
    let header_chars: usize = lines.iter().map(|line| line.chars().count() + 1).sum();
    let streams = usize::from(stderr.is_some()) + usize::from(stdout.is_some());
    let stream_limit = (budget.saturating_sub(header_chars + STRUCTURED_SUMMARY_FRAME_CHARS)
        / streams.max(1))
    .max(STRUCTURED_DETAIL_MIN_CHARS);
    if let Some(stderr) = stderr {
        lines.push(format!(
            "stderr: {}",
            keep_head_tail(stderr, stream_limit, &mut lossy)
        ));
    }
    if let Some(stdout) = stdout {
        lines.push(format!(
            "stdout: {}",
            keep_head_tail(stdout, stream_limit, &mut lossy)
        ));
    }
    Some(ContextSummary {
        text: lines.join("\n"),
        lossy,
    })
}

fn run_verifier_status_rank(status: Option<&str>) -> u8 {
    match status.unwrap_or_default() {
        "failed" | "timeout" => 0,
        "skipped" => 1,
        "passed" => 2,
        _ => 3,
    }
}

/// Gates listed one per line before the rest are only counted.
const VERIFIER_GATES_SHOWN: usize = 12;

fn compact_run_verifiers_result_for_context(raw: &str, budget: usize) -> Option<ContextSummary> {
    let parsed: Value = serde_json::from_str(raw).ok()?;
    let jobs = parsed
        .get("jobs")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let gates: &[Value] = match parsed
        .get("gates")
        .or_else(|| parsed.get("completed_gates"))
    {
        Some(gates) => gates.as_array()?.as_slice(),
        None if !jobs.is_empty() => &[],
        None => return None,
    };
    let summary = json_text(&parsed, "summary")
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let passed = json_number_text(&parsed, "passed").unwrap_or_else(|| "?".to_string());
            let failed = json_number_text(&parsed, "failed").unwrap_or_else(|| "?".to_string());
            let skipped = json_number_text(&parsed, "skipped").unwrap_or_else(|| "?".to_string());
            format!("{passed} passed, {failed} failed, {skipped} skipped")
        });

    let mut ordered: Vec<&Value> = gates.iter().collect();
    ordered.sort_by(|a, b| {
        run_verifier_status_rank(json_text(a, "status"))
            .cmp(&run_verifier_status_rank(json_text(b, "status")))
            .then_with(|| json_text(a, "name").cmp(&json_text(b, "name")))
    });

    let mut lossy = ordered.len() > VERIFIER_GATES_SHOWN;
    let mut lines = vec![
        "[run_verifiers result summarized for context]".to_string(),
        format!("summary: {summary}"),
    ];
    let profile = json_text(&parsed, "profile");
    let level = json_text(&parsed, "level");
    if profile.is_some() || level.is_some() {
        lines.push(format!(
            "selection: profile={}, level={}",
            profile.unwrap_or("?"),
            level.unwrap_or("?")
        ));
    }

    let shown = ordered.iter().take(VERIFIER_GATES_SHOWN);
    let detailed = shown
        .clone()
        .filter(|gate| json_text(gate, "status") != Some("passed"))
        .count();
    let detail_limit = (budget.saturating_sub(STRUCTURED_SUMMARY_FRAME_CHARS * 2)
        / detailed.max(1))
    .max(STRUCTURED_DETAIL_MIN_CHARS);

    for gate in shown {
        let name = json_text(gate, "name").unwrap_or("gate");
        let ecosystem = json_text(gate, "ecosystem").unwrap_or("unknown");
        let status = json_text(gate, "status").unwrap_or("unknown");
        let exit = json_number_text(gate, "exit_code")
            .map(|code| format!(" exit={code}"))
            .unwrap_or_default();
        lines.push(format!("- {name} ({ecosystem}): {status}{exit}"));
        // A stream longer than the verifier keeps in memory is saved whole.
        for stream in ["stdout", "stderr"] {
            if let Some(reference) = json_text(gate, &format!("{stream}_log_ref")) {
                lines.push(format!(
                    "  full {stream}: retrieve_tool_result ref=\"{reference}\""
                ));
            }
        }

        let stdout = json_text(gate, "stdout");
        let stderr = json_text(gate, "stderr");
        if status == "passed" {
            // A passing gate's output stays out of context; the saved full
            // output keeps it readable.
            lossy |= stdout.is_some() || stderr.is_some();
            continue;
        }
        if let Some(command) = json_text(gate, "command") {
            lines.push(format!(
                "  command: {}",
                keep_text(command, 240, &mut lossy)
            ));
        }
        // One detail per gate: the skip reason, else stderr, else stdout.
        let (detail, other_streams) = match json_text(gate, "skipped_reason") {
            Some(reason) => (Some(reason), stderr.is_some() || stdout.is_some()),
            None => match stderr {
                Some(stderr) => (Some(stderr), stdout.is_some()),
                None => (stdout, false),
            },
        };
        lossy |= other_streams;
        if let Some(detail) = detail {
            lines.push(format!(
                "  detail: {}",
                keep_head_tail(detail, detail_limit, &mut lossy)
            ));
        }
    }
    if ordered.len() > VERIFIER_GATES_SHOWN {
        lines.push(format!(
            "- ... {} more gate(s) omitted from context summary",
            ordered.len() - VERIFIER_GATES_SHOWN
        ));
    }
    for job in jobs {
        lines.push(format!(
            "- {} ({}): {} task_id={}",
            json_text(job, "name").unwrap_or("gate"),
            json_text(job, "ecosystem").unwrap_or("unknown"),
            json_text(job, "status").unwrap_or("unknown"),
            json_text(job, "task_id").unwrap_or("?")
        ));
    }

    Some(ContextSummary {
        text: lines.join("\n"),
        lossy,
    })
}

fn compact_task_gate_run_result_for_context(raw: &str) -> Option<ContextSummary> {
    let parsed: Value = serde_json::from_str(raw).ok()?;
    let gate = parsed.get("gate")?;
    let gate_name = json_text(gate, "gate").unwrap_or("gate");
    let status = json_text(gate, "status").unwrap_or("unknown");
    let command = json_text(gate, "command").unwrap_or("(unknown command)");
    let summary = json_text(gate, "summary")
        .or_else(|| json_text(&parsed, "stderr_summary"))
        .or_else(|| json_text(&parsed, "stdout_summary"));
    let exit = json_number_text(gate, "exit_code")
        .map(|code| format!(", exit_code: {code}"))
        .unwrap_or_default();
    let mut lossy = false;

    let mut lines = vec![
        "[task_gate_run result summarized for context]".to_string(),
        format!("gate: {gate_name}, status: {status}{exit}"),
        format!("command: {}", keep_text(command, 300, &mut lossy)),
    ];
    if let Some(summary) = summary {
        lines.push(format!("summary: {}", keep_text(summary, 800, &mut lossy)));
    }
    if let Some(log_path) = json_text(gate, "log_path") {
        lines.push(format!("log_path: {log_path}"));
    }
    Some(ContextSummary {
        text: lines.join("\n"),
        lossy,
    })
}

fn compact_structured_tool_result_for_context(
    tool_name: &str,
    raw: &str,
    metadata: Option<&Value>,
    budget: usize,
) -> Option<ContextSummary> {
    match tool_name {
        "run_tests" => compact_run_tests_result_for_context(raw, metadata, budget),
        "run_verifiers" => compact_run_verifiers_result_for_context(raw, budget),
        // `tasks` is the unified durable-task tool (piagent phase B); its
        // gate_run action emits the same gate payload as the legacy
        // `task_gate_run` alias. The compactor returns None unless the
        // content actually parses as a gate result, so non-gate `tasks`
        // results fall through to the generic path unchanged.
        "task_gate_run" | "tasks" => compact_task_gate_run_result_for_context(raw),
        _ => compact_todo_write_result_for_context(raw, metadata),
    }
}

fn compact_todo_write_result_for_context(
    raw: &str,
    metadata: Option<&Value>,
) -> Option<ContextSummary> {
    let metadata = metadata?;
    if metadata.get("canonical_tool").and_then(Value::as_str) != Some("todo_write") {
        return None;
    }
    let header = raw
        .lines()
        .next()
        .filter(|line| line.starts_with("Todo list updated ("))?;
    let active = metadata
        .pointer("/task_updates/checklist/items")?
        .as_array()?
        .iter()
        .find(|item| item.get("status").and_then(Value::as_str) == Some("in_progress"));
    let text = match active {
        Some(item) => format!(
            "{header}\nIn progress: #{} {}",
            item.get("id").and_then(Value::as_u64).unwrap_or_default(),
            item.get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim(),
        ),
        None => format!("{header}\nNo item in progress"),
    };
    Some(ContextSummary { text, lossy: false })
}

#[cfg(test)]
pub fn compact_tool_result_for_context(
    model: &str,
    tool_name: &str,
    output: &ToolResult,
) -> String {
    compact_tool_result_for_route(ProviderKind::Deepseek, model, None, tool_name, output)
}

#[cfg(any(test, feature = "test-support"))]
pub fn compact_tool_result_for_route(
    provider: ProviderKind,
    model: &str,
    route_limits: Option<RouteLimits>,
    tool_name: &str,
    output: &ToolResult,
) -> String {
    tool_result_context_view_with_window(provider, model, route_limits, None, tool_name, output)
        .text
}

pub fn compact_tool_result_for_route_with_window(
    provider: ProviderKind,
    model: &str,
    route_limits: Option<RouteLimits>,
    effective_window: Option<u32>,
    tool_name: &str,
    output: &ToolResult,
) -> String {
    tool_result_context_view_with_window(
        provider,
        model,
        route_limits,
        effective_window,
        tool_name,
        output,
    )
    .text
}

/// The model's view of one tool result (#6508).
///
/// There is one size authority: [`crate::route_budget::route_inline_char_budget`].
/// A result within it reaches the model whole, whatever the tool. A larger
/// one is cut to a head and tail around a footer that names where the full
/// output lives and the `art_<id>` ref `retrieve_tool_result` reads it back
/// with. The view never writes anything: when it would leave bytes out and no
/// artifact holds them, it says so through `needs_full_output_artifact`, and
/// the engine saves the full output and builds the view again.
///
/// Structured summaries (`run_tests`, `run_verifiers`, gate results,
/// sub-agent snapshots) keep their shape, scale their detail with the same
/// budget, and follow the same rule whenever they leave something out.
#[cfg(test)]
pub fn tool_result_context_view(
    provider: ProviderKind,
    model: &str,
    route_limits: Option<RouteLimits>,
    tool_name: &str,
    output: &ToolResult,
) -> ToolResultContextView {
    tool_result_context_view_with_window(provider, model, route_limits, None, tool_name, output)
}

pub fn tool_result_context_view_with_window(
    provider: ProviderKind,
    model: &str,
    route_limits: Option<RouteLimits>,
    effective_window: Option<u32>,
    tool_name: &str,
    output: &ToolResult,
) -> ToolResultContextView {
    let raw = output.content.trim();
    if raw.is_empty() {
        return ToolResultContextView::whole(String::new());
    }
    let metadata = output.metadata.as_ref();

    // A result already bounded by the adaptive evidence envelope is an
    // honest, context-sized preview whose footer names the artifact path and
    // a recovery instruction. Re-compacting it would strip that recovery
    // contract and double-truncate the output, so pass it through unchanged.
    if metadata
        .and_then(|metadata| metadata.get("evidence_available"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return ToolResultContextView::whole(raw);
    }

    // The `read` primitive already bounds itself to an explicit per-call byte
    // budget and, when that budget truncates the file, ends with a footer
    // naming the exact offset to continue from. Compacting it a second time
    // would drop content the caller deliberately budgeted for *and* delete the
    // continuation contract. A result that stayed inside its declared budget
    // therefore passes through; one that exceeded it takes the path below.
    if metadata
        .and_then(|metadata| metadata.get("read_budget_bytes"))
        .and_then(Value::as_u64)
        .is_some_and(|budget| raw.len() as u64 <= budget)
    {
        return ToolResultContextView::whole(raw);
    }

    let budget =
        crate::route_budget::route_inline_char_budget(Some(effective_window.unwrap_or_else(
            || crate::route_budget::route_context_window_tokens(provider, model, route_limits),
        )));
    let recovery = recovery_ref(metadata);
    let recovery_path = recovery.as_ref().map(|recovery| recovery.path);
    let retrieval_ref = recovery.as_ref().and_then(|recovery| recovery.artifact_id);

    let summary = compact_subagent_tool_result_for_context(tool_name, raw, metadata, budget)
        .or_else(|| compact_structured_tool_result_for_context(tool_name, raw, metadata, budget));
    if let Some(summary) = summary {
        return summary_view(summary, budget, recovery.as_ref());
    }

    // Spillover already saved the full output and left a preview. Re-fit that
    // preview to the budget and keep its ref; never save the preview itself.
    if let Some(metadata) =
        metadata.filter(|metadata| metadata.get("retained_head_bytes").is_some())
        && let Some(text) = crate::tools::truncate::refit_spilled_preview(
            &output.content,
            metadata,
            budget,
            recovery_path,
            retrieval_ref,
        )
    {
        return ToolResultContextView::whole(text.trim().to_string());
    }

    if raw.chars().count() <= budget {
        return ToolResultContextView::whole(raw);
    }

    let lead = tool_result_metadata_summary(metadata)
        .map(|summary| format!("Summary: {summary}\n"))
        .unwrap_or_default();
    let body = crate::tools::truncate::fit_to_inline_budget(
        raw,
        budget.saturating_sub(lead.chars().count()),
        recovery_path,
        retrieval_ref,
    );
    ToolResultContextView {
        text: format!("{lead}{body}"),
        needs_full_output_artifact: recovery.is_none(),
    }
}

/// Finish a structured summary: when it left anything out, end it with the
/// same recovery instruction every other cut carries.
fn summary_view(
    summary: ContextSummary,
    budget: usize,
    recovery: Option<&RecoveryRef<'_>>,
) -> ToolResultContextView {
    if !summary.lossy {
        return ToolResultContextView::whole(summary.text);
    }
    let recovery_path = recovery.map(|recovery| recovery.path);
    let retrieval_ref = recovery.and_then(|recovery| recovery.artifact_id);
    let footer = match recovery_path {
        Some(path) => format!(
            "[full output at {path}; {}]",
            crate::tools::truncate::spillover_recovery_instruction(retrieval_ref)
        ),
        None => format!(
            "[the full output could not be saved; {}]",
            crate::tools::truncate::spillover_recovery_instruction(None)
        ),
    };
    let text = crate::tools::truncate::fit_to_inline_budget(
        &summary.text,
        budget.saturating_sub(footer.chars().count() + 1),
        recovery_path,
        retrieval_ref,
    );
    ToolResultContextView {
        text: format!("{text}\n{footer}"),
        needs_full_output_artifact: recovery.is_none(),
    }
}

pub(super) fn extract_compaction_summary_prompt(
    prompt: Option<SystemPrompt>,
) -> Option<SystemPrompt> {
    crate::compaction::extract_compaction_summary(prompt.as_ref())
}

/// Internal input-side token budget for a provider/model route:
/// `window - reserved_output - headroom`. Used by the preflight check,
/// emergency recovery, and capacity trimming to decide when to compact.
/// Unknown model ids fall back to the provider's conservative default instead
/// of disabling preflight; custom long-context deployments can still advertise
/// their window with a `-256k`/`-1024k` model suffix.
///
/// The reserved-output term is the route-effective request cap: exactly what
/// the API can receive after explicit overrides, compatibility/route ceilings,
/// and the route window are intersected. On a route that shares one window
/// between input and output it is a quarter of the window instead (at most
/// 64K, never more than the request cap), and each request's wire cap is sized
/// from what its input leaves. A second hidden
/// reasoning reserve would make preflight disagree with the wire request and
/// can cause premature compaction on otherwise valid large-window inputs.
#[cfg(test)]
pub(super) fn context_input_budget_for_provider(
    provider: ProviderKind,
    model: &str,
) -> Option<usize> {
    context_input_budget_for_route(provider, model, None, 0)
}

/// Public so external callers (e.g. a host/bridge deriving its own compaction
/// trigger line) can reuse the *exact* same internal input-budget math — window
/// minus the route-effective output reservation
/// (`route_output_reservation`) minus headroom —
/// instead of re-deriving those constants and silently drifting from the engine.
/// Pass `input_tokens = 0` to get the full emergency input budget for the route.
pub fn context_input_budget_for_route(
    provider: ProviderKind,
    model: &str,
    route_limits: Option<RouteLimits>,
    input_tokens: usize,
) -> Option<usize> {
    route_context_budget_for_route(provider, model, route_limits, input_tokens)
        .and_then(|budget| usize::try_from(budget.available_input_tokens).ok())
}

/// Public for the same reason as [`context_input_budget_for_route`]: hosts
/// issuing their own one-shot requests on the engine's route need the route
/// ceiling the main turn starts from — the route-effective request cap after
/// explicit overrides, the documented ceiling intersected with the automatic
/// per-request output cap, compatibility/route ceilings, and the route window
/// are intersected (a concrete route cap replaces only the generic
/// uncatalogued guess), the result clamping to the route window minus the
/// input floor and headroom reserve, floored at 1 — instead of hard-coding a
/// constant and silently drifting from the engine. The wire model is
/// normalized exactly as a dispatched request resolves it
/// (`codewhale_config::route::resolve_model` on the dispatched `base_url`);
/// the composition is the shared copy in `route_budget`, and
/// `route_budget::output_ceiling_source` names where each ceiling came from.
///
/// This is the route ceiling before input accounting. After building its
/// request at this ceiling, the turn loop measures the prepared input
/// (`compaction::estimate_request_input_tokens`, turn-calibrated, floored at
/// the live preflight estimate) and lowers the wire cap with
/// `route_budget::request_output_cap_for_input_with_window`: on a route whose
/// output limit shares the context window the dispatched `max_tokens` is
/// `min(ceiling, window - measured_input - CONTEXT_HEADROOM_TOKENS)` and can
/// sit far below this answer. When the measured input leaves no room (or lands
/// under the 128-token minimum) the turn declines to dispatch and enters
/// context-overflow recovery instead, failing the turn with a context-overflow
/// error if the input cannot be shrunk. A host reusing this number for its own
/// request on such a shared window must apply the same input accounting to its
/// own measured input — this accessor alone can overshoot the window exactly
/// there.
///
/// Pass the same effective [`RouteLimits`] the engine session resolved for the
/// route (host-declared facts included); `None` falls back to catalogue
/// defaults and diverges wherever the route carries declared facts. One
/// residual: route metadata declaring the context field with an unknown value
/// pushes no override, so the turn loop answers a 128,000 fallback window
/// where this accessor still follows the capability matrix. Pass the
/// same `base_url` the request will actually dispatch on. Ambient
/// `CODEWHALE_MAX_OUTPUT_TOKENS` / `DEEPSEEK_MAX_OUTPUT_TOKENS` overrides move
/// this value exactly as they move the main turn's. One divergence: at
/// DeepSeek max/ultra reasoning effort the turn loop's automatic cap rises to
/// 131,072 while this accessor answers the route-level 65,536 automatic cap.
/// The input-accounting step is deliberately absent here — it needs the
/// measured request input, which only the sender knows. Per-dialect field
/// shape (the Codex Responses route omits the field;
/// Xiaomi MiMo, the OpenAI reasoning families, the MiniMax M3 route, and the
/// exact direct Moonshot K3 route rename it `max_completion_tokens`) remains
/// transport knowledge.
#[must_use]
pub fn route_effective_max_output_tokens(
    provider: ProviderKind,
    base_url: &str,
    requested_model: &str,
    route_limits: Option<RouteLimits>,
) -> u32 {
    crate::route_budget::route_effective_max_output_tokens(
        provider,
        base_url,
        requested_model,
        route_limits,
    )
}

#[cfg(test)]
pub(super) fn route_context_budget_for_provider(
    provider: ProviderKind,
    model: &str,
    input_tokens: usize,
) -> Option<ContextBudget> {
    route_context_budget_for_route(provider, model, None, input_tokens)
}

pub(super) fn route_context_budget_for_route(
    provider: ProviderKind,
    model: &str,
    route_limits: Option<RouteLimits>,
    input_tokens: usize,
) -> Option<ContextBudget> {
    crate::route_budget::route_context_budget(provider, model, route_limits, input_tokens)
}

pub(super) fn is_context_length_error_message(message: &str) -> bool {
    // Only genuine context-length rejections may drive the bounded
    // context-recovery retry. The broader `InvalidInput` bucket also holds
    // wrong-model rejections ("Model not exist."), malformed requests, and
    // truncated-output terminations, where re-sending a compacted history
    // cannot help and would hide the real error.
    let lower = message.to_lowercase();
    crate::llm_client::is_context_length_message(&lower)
        || (lower.contains("requested") && lower.contains("tokens") && lower.contains("maximum"))
}

/// The turn is over: the input still exceeds the route's input budget after
/// the bounded recovery. Say what ran and name the levers that exist where
/// the message is read — an interactive session has `/compact` and `/clear`;
/// a headless host (`exec`, app-server, CI) has neither (#6374).
pub(super) fn context_overflow_exhausted_message(
    interactive: bool,
    emergency_compactions: u32,
    estimated_input: usize,
    input_budget: usize,
) -> String {
    let passes = match emergency_compactions {
        1 => "1 emergency compaction pass".to_string(),
        n => format!("{n} emergency compaction passes"),
    };
    let levers = if interactive {
        "Run /compact to summarize further or /clear to start over; a larger context route or a lower output cap also raises the input budget."
    } else {
        "Shorten the input or choose a larger context route; a lower output cap (CODEWHALE_MAX_OUTPUT_TOKENS) or a lower [compaction] retained_user_message_tokens raises the usable input budget."
    };
    format!(
        "Context is still above this route's input budget after {passes} \
         (~{estimated_input} tokens estimated, ~{input_budget} budget). {levers}"
    )
}

/// The single error line for a request that cannot fit the route and has
/// too little earlier conversation to summarize (experience mark 2). It names the real
/// cause and one next step instead of blaming a compaction that never had
/// anything to work with.
pub(super) fn context_does_not_fit_message(
    interactive: bool,
    local_ollama: bool,
    model: &str,
    estimated_input: usize,
    input_budget: usize,
    prefix_tokens: usize,
) -> String {
    let pick = |what: &str| {
        if interactive {
            format!("Pick {what}: /model.")
        } else {
            format!("Choose {what}.")
        }
    };
    if local_ollama && crate::client::ollama_catalog::looks_like_non_chat_tag(model) {
        return format!("{model} can't chat. {}", pick("a chat model"));
    }
    let larger = if local_ollama {
        "a larger model, or raise num_ctx"
    } else {
        "a larger model"
    };
    if prefix_tokens >= input_budget {
        format!(
            "{model}'s context window (~{input_budget} tokens usable) is smaller than \
             Codewhale's working instructions (~{prefix_tokens} tokens). {}",
            pick(larger)
        )
    } else {
        format!(
            "This message (~{estimated_input} tokens with Codewhale's instructions) does not \
             fit {model}'s window (~{input_budget} tokens usable), and there is not enough \
             earlier conversation to summarize. Shorten it, or {}",
            pick(larger).to_lowercase()
        )
    }
}

pub(super) fn is_image_input_rejection_message(message: &str) -> bool {
    let lower = message.to_lowercase();
    if crate::llm_client::image_count_rejection(&lower)
        .is_some_and(|rejection| rejection.limit != Some(0))
    {
        return false;
    }
    let image_signal = lower.contains("image_url")
        || lower.contains("content.type")
        || lower.contains("content type")
        || lower.contains("does not support image")
        || lower.contains("image input")
        || lower.contains("unsupported modality")
        || lower
            .split(|character: char| !character.is_alphanumeric())
            .any(|term| term == "vision");
    let rejection_signal = lower.contains("400")
        || lower.contains("invalid")
        || lower.contains("unsupported")
        || lower.contains("not support");
    image_signal && rejection_signal
}

#[cfg(test)]
mod tests {
    use super::{
        filter_messages_mcp_server_instructions, is_image_input_rejection_message,
        tool_result_context_view,
    };
    use crate::runtime_handoff::McpServerSummary;
    use crate::tools::spec::ToolResult;
    use codewhale_config::ProviderKind;
    use codewhale_models::{ContentBlock, Message, Role};
    use serde_json::json;
    use std::collections::HashSet;

    /// The host-facing wrapper must return the same route ceiling the turn
    /// loop starts from: it normalizes the requested id as the dispatch
    /// resolves it, then intersects the same layers. The turn-loop twin passes
    /// the dispatch-resolved wire model and the route window to the same
    /// `route_budget` family — same inputs, same number — and with no declared
    /// route facts the wrapper follows the catalogue exactly like the internal
    /// math. The shared-window legs pin the ceiling-before-input-accounting
    /// contract: the turn loop sizes the wire cap from the measured input
    /// (below the ceiling, or declining to dispatch when no room is left),
    /// while a non-shared route dispatches the ceiling unchanged.
    #[test]
    fn route_effective_max_output_tokens_is_the_ceiling_before_input_accounting() {
        let _lock = crate::test_support::lock_test_env();
        let _codewhale = crate::test_support::EnvVarGuard::remove("CODEWHALE_MAX_OUTPUT_TOKENS");
        let _deepseek = crate::test_support::EnvVarGuard::remove("DEEPSEEK_MAX_OUTPUT_TOKENS");
        let provider = ProviderKind::Deepseek;
        let base_url = "https://api.deepseek.com/v1";
        let limits = super::RouteLimits {
            context_tokens: Some(262_144),
            output_tokens: Some(16_384),
            ..super::RouteLimits::default()
        };
        let via_wrapper = super::route_effective_max_output_tokens(
            provider,
            base_url,
            "deepseek-v4-pro",
            Some(limits),
        );
        assert_eq!(via_wrapper, 16_384);
        let wire_model =
            codewhale_config::route::resolve_model(provider, "deepseek-v4-pro", Some(base_url))
                .unwrap()
                .wire_id;
        assert_eq!(
            via_wrapper,
            crate::route_budget::effective_max_output_tokens_for_turn_with_window(
                provider,
                &wire_model,
                Some(limits),
                Some(262_144),
                None,
                None,
            )
        );
        assert_eq!(
            super::route_effective_max_output_tokens(provider, base_url, "deepseek-v4-pro", None),
            crate::route_budget::effective_max_output_tokens_for_route(provider, &wire_model, None)
        );
        // Ceiling before input accounting: on a route whose output limit
        // shares the context window (24,576 > 32,768/2), the accessor answers
        // the untouched route ceiling and the turn loop sizes the wire cap
        // from the measured input.
        let shared = super::RouteLimits {
            context_tokens: Some(32_768),
            output_tokens: Some(24_576),
            ..super::RouteLimits::default()
        };
        let shared_ceiling = super::route_effective_max_output_tokens(
            provider,
            base_url,
            "deepseek-v4-pro",
            Some(shared),
        );
        assert_eq!(shared_ceiling, 24_576);
        assert_eq!(
            shared_ceiling,
            crate::route_budget::effective_max_output_tokens_for_turn_with_window(
                provider,
                &wire_model,
                Some(shared),
                Some(32_768),
                None,
                None,
            )
        );
        assert_eq!(
            crate::route_budget::request_output_cap_for_input_with_window(
                provider,
                &wire_model,
                Some(shared),
                Some(32_768),
                24_576,
                20_000,
            ),
            Some(11_744),
            "32,768 window - 20,000 measured input - 1,024 headroom: strictly below the ceiling"
        );
        assert_eq!(
            crate::route_budget::request_output_cap_for_input_with_window(
                provider,
                &wire_model,
                Some(shared),
                Some(32_768),
                24_576,
                32_768,
            ),
            None,
            "no room left for output: the turn declines to dispatch"
        );
        // Contrast: an output limit at or under half the window (16,384 <=
        // 32,768/2) is not a shared-window route, so the wire cap is the
        // untouched ceiling regardless of the measured input.
        let not_shared = super::RouteLimits {
            context_tokens: Some(32_768),
            output_tokens: Some(16_384),
            ..super::RouteLimits::default()
        };
        let not_shared_ceiling = super::route_effective_max_output_tokens(
            provider,
            base_url,
            "deepseek-v4-pro",
            Some(not_shared),
        );
        assert_eq!(not_shared_ceiling, 16_384);
        assert_eq!(
            crate::route_budget::request_output_cap_for_input_with_window(
                provider,
                &wire_model,
                Some(not_shared),
                Some(32_768),
                16_384,
                20_000,
            ),
            Some(16_384)
        );
    }

    #[test]
    fn image_rejection_classifier_matches_provider_400s() {
        assert!(is_image_input_rejection_message(
            r#"request (400): {"error":{"code":"1214","message":"messages.content.type 参数非法, 取值范围 ['text']"}}"#
        ));
        assert!(is_image_input_rejection_message(
            "Invalid content type. image_url is only supported by certain models."
        ));
        assert!(!is_image_input_rejection_message("Model not exist."));
        assert!(!is_image_input_rejection_message("invalid revision id"));
        assert!(!is_image_input_rejection_message(
            "This model's maximum context length is 131072 tokens."
        ));
    }

    #[test]
    fn compact_subagent_control_actions_pass_through_without_self_report_wrapper() {
        let handle = json!({
            "kind": "var_handle",
            "session_id": "agent:agent_abc12345",
            "name": "transcript",
            "type_name": "json",
            "length": 128,
            "repr_preview": "{}",
            "sha256": "deadbeef"
        });
        let cases = [
            (
                "start",
                json!({
                    "action": "start",
                    "agent_id": "agent_abc12345",
                    "role": "explore",
                    "name": "Blue",
                    "status": "running",
                    "transcript_handle": handle,
                }),
            ),
            (
                "peek",
                json!({
                    "action": "peek",
                    "agent_id": "agent_abc12345",
                    "role": "explore",
                    "status": "tool_wait",
                    "steps": 3,
                    "duration_ms": 1200,
                    "activity": "reading src/lib.rs",
                    "usage": {"input_tokens": 100, "output_tokens": 20, "total_tokens": 120},
                    "transcript_handle": handle,
                    "recent_events": [{"seq": 1, "status": "tool_wait", "tool_name": "read"}],
                }),
            ),
            (
                "status",
                json!({
                    "action": "status",
                    "agent_id": "agent_abc12345",
                    "role": "explore",
                    "status": "completed",
                    "steps": 5,
                    "duration_ms": 4200,
                    "activity": "finished",
                    "usage": {"input_tokens": 200, "output_tokens": 40, "total_tokens": 240},
                    "summary": "Found the bug.",
                    "transcript_handle": handle,
                    "detail_bounded": true,
                }),
            ),
            (
                "cancel",
                json!({
                    "action": "cancel",
                    "agent_id": "agent_abc12345",
                    "role": "explore",
                    "status": "cancelled",
                    "steps": 4,
                    "duration_ms": 3000,
                    "usage": {"input_tokens": 150, "output_tokens": 30, "total_tokens": 180},
                    "transcript_handle": handle,
                    "cancelled_by_parent": true,
                }),
            ),
        ];

        for (action, payload) in cases {
            let raw = payload.to_string();
            let result = ToolResult::success(raw.clone()).with_metadata(json!({"action": action}));
            let view = tool_result_context_view(
                ProviderKind::Deepseek,
                "deepseek-v3.2-128k",
                None,
                "agent",
                &result,
            );
            assert!(!view.needs_full_output_artifact, "{action}");
            assert_eq!(view.text, raw, "{action}");
            assert!(
                !view
                    .text
                    .contains("[sub-agent result summarized for parent context]"),
                "{action}"
            );
            assert!(
                !view.text.contains("Child results are self-reports"),
                "{action}"
            );
            assert!(view.text.contains("transcript_handle"), "{action}");
            assert!(view.text.contains("\"explore\""), "{action}");
        }
    }

    #[test]
    fn compact_subagent_completed_snapshot_only_mentions_transcript_handle_when_rendered() {
        let without_handle = ToolResult::success(
            json!({
                "agent_id": "agent_done1",
                "agent_type": "explore",
                "status": "Completed",
                "result": "Found three call sites.",
                "steps_taken": 4,
                "duration_ms": 1500
            })
            .to_string(),
        );
        let view_without = tool_result_context_view(
            ProviderKind::Deepseek,
            "deepseek-v3.2-128k",
            None,
            "agent",
            &without_handle,
        );
        assert!(
            view_without
                .text
                .contains("[sub-agent result summarized for parent context]")
        );
        assert!(!view_without.text.contains("transcript_handle"));

        let with_handle = ToolResult::success(
            json!({
                "agent_id": "agent_done2",
                "role": "explore",
                "status": "Completed",
                "transcript_handle": {
                    "kind": "var_handle",
                    "session_id": "agent:agent_done2",
                    "name": "full_transcript",
                    "type_name": "json",
                    "length": 42,
                    "repr_preview": "ok",
                    "sha256": "abc123"
                },
                "snapshot": {
                    "agent_id": "agent_done2",
                    "agent_type": "explore",
                    "status": "Completed",
                    "result": "Found three call sites.",
                    "steps_taken": 4,
                    "duration_ms": 1500
                }
            })
            .to_string(),
        );
        let view_with = tool_result_context_view(
            ProviderKind::Deepseek,
            "deepseek-v3.2-128k",
            None,
            "agent",
            &with_handle,
        );
        assert!(view_with.text.contains("agent_done2 (explore)"));
        assert!(view_with.text.contains("transcript_handle:"));
        assert!(view_with.text.contains("agent:agent_done2"));
    }

    #[test]
    fn compact_subagent_snapshot_preserves_worktree_workspace_and_git_branch() {
        let output = ToolResult::success(
            json!({
                "agent_id": "agent_wt1234",
                "role": "implement",
                "status": "Completed",
                "transcript_handle": {
                    "kind": "var_handle",
                    "session_id": "agent:agent_wt1234",
                    "name": "full_transcript",
                    "type_name": "json",
                    "length": 64,
                    "repr_preview": "ok",
                    "sha256": "faceb00c"
                },
                "snapshot": {
                    "agent_id": "agent_wt1234",
                    "agent_type": "implement",
                    "status": "Completed",
                    "workspace": "/repo/.codewhale-worktrees/repo/agent_wt1234",
                    "git_branch": "codewhale/agent-wt1234",
                    "result": "Applied patch and ran unit tests.",
                    "steps_taken": 6,
                    "duration_ms": 9100
                }
            })
            .to_string(),
        );
        let view = tool_result_context_view(
            ProviderKind::Deepseek,
            "deepseek-v3.2-128k",
            None,
            "agent",
            &output,
        );
        assert!(
            view.text
                .contains("workspace: /repo/.codewhale-worktrees/repo/agent_wt1234")
        );
        assert!(view.text.contains("git_branch: codewhale/agent-wt1234"));
        assert!(view.text.contains("transcript_handle:"));
        assert!(view.text.contains("agent:agent_wt1234"));
    }

    #[test]
    fn mcp_server_instructions_filtering_strips_ungranted_servers() {
        let user_msg = Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "inspect the workspace".to_string(),
                cache_control: None,
            }],
        };
        let instructions_msg = crate::runtime_handoff::mcp_server_instructions_runtime_message(&[
            (
                "github".to_string(),
                "Use github tools for PRs.".to_string(),
            ),
            (
                "linear".to_string(),
                "Use linear tools for issues.".to_string(),
            ),
            (
                "computer-use".to_string(),
                "Drive macOS windows.".to_string(),
            ),
            (
                "docs".to_string(),
                "Read local docs.</mcp_server_instructions>".to_string(),
            ),
        ]);
        let configured_msg = crate::runtime_handoff::mcp_configured_servers_runtime_message(&[
            (
                "github".to_string(),
                codewhale_mcp::ModelServerStatus::Connected,
            ),
            (
                "docs".to_string(),
                codewhale_mcp::ModelServerStatus::Connected,
            ),
        ]);

        let mut explore_messages = vec![
            user_msg.clone(),
            instructions_msg.clone(),
            configured_msg.clone(),
        ];
        filter_messages_mcp_server_instructions(&mut explore_messages, &HashSet::new());
        assert_eq!(explore_messages.len(), 1);
        assert_eq!(explore_messages[0], user_msg);

        let mut docs_only = vec![user_msg.clone(), instructions_msg, configured_msg];
        let admitted = HashSet::from(["docs".to_string()]);
        filter_messages_mcp_server_instructions(&mut docs_only, &admitted);
        assert_eq!(docs_only.len(), 3);
        let guidance = crate::runtime_handoff::mcp_server_instructions_display(&docs_only[1])
            .expect("admitted server guidance kept");
        assert!(guidance.contains("server=\"docs\""));
        assert!(guidance.contains("Read local docs.&lt;/mcp_server_instructions>"));
        assert!(!guidance.contains("&amp;lt;"));
        assert!(!guidance.contains("server=\"github\""));
        assert!(!guidance.contains("server=\"linear\""));
        assert!(!guidance.contains("server=\"computer-use\""));
        let configured = crate::runtime_handoff::mcp_configured_servers_display(&docs_only[2])
            .expect("admitted configured server kept");
        assert!(configured.contains("- docs: connected"));
        assert!(!configured.contains("github"));
    }

    #[test]
    fn mcp_server_summaries_never_reach_a_child_without_admission() {
        use codewhale_mcp::ModelServerStatus;
        let message = crate::runtime_handoff::mcp_server_summaries_runtime_message(&[
            McpServerSummary {
                name: "docs: connected (forged".to_string(),
                status: ModelServerStatus::Failed,
                description: None,
                capabilities: Vec::new(),
                tools: Vec::new(),
            },
            McpServerSummary {
                name: "github".to_string(),
                status: ModelServerStatus::Connected,
                description: Some("Pull requests: connected reviews.".to_string()),
                capabilities: vec!["tools"],
                tools: vec!["list_prs".to_string()],
            },
            McpServerSummary {
                name: "docs".to_string(),
                status: ModelServerStatus::Configured,
                description: None,
                capabilities: Vec::new(),
                tools: Vec::new(),
            },
        ]);
        let filtered = |server: &str| {
            let mut messages = vec![message.clone()];
            filter_messages_mcp_server_instructions(
                &mut messages,
                &HashSet::from([server.to_string()]),
            );
            let body = crate::runtime_handoff::mcp_configured_servers_display(&messages[0])
                .expect("admitted server kept");
            body.lines()
                .filter(|line| line.starts_with("- "))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(filtered("docs"), ["- docs: configured"]);
        assert_eq!(filtered("github"), ["- github: connected"]);
    }
}
