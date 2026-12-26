use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use codewhale_execpolicy::ApprovalMode;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::DirectCliKind;
use super::acp::AgentTokenUsage;

const MAX_LINE_BYTES: usize = 512 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
const WATCHER_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone)]
pub struct CliTurnRequest {
    pub kind: DirectCliKind,
    pub program: PathBuf,
    pub base_args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub workspace: PathBuf,
    pub add_dirs: Vec<PathBuf>,
    pub prompt: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub session_id: Option<String>,
    pub permission: ApprovalMode,
    pub plan: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CliTurnEvent {
    SessionId(String),
    TextDelta(String),
    ToolStart {
        id: String,
        name: String,
        input: Option<Value>,
    },
    ToolEnd {
        id: String,
        output: Option<String>,
        failed: bool,
    },
    Usage(AgentTokenUsage),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliTurnOutcome {
    pub session_id: Option<String>,
    pub usage: Option<AgentTokenUsage>,
    pub stop_reason: String,
}

fn non_empty(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn chosen_model(value: &Option<String>) -> Option<&str> {
    non_empty(value).filter(|model| !model.eq_ignore_ascii_case("auto"))
}

pub fn build_cli_args(req: &CliTurnRequest) -> Vec<String> {
    match req.kind {
        DirectCliKind::Antigravity => {
            let mut args = vec![
                "-p".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
            ];
            if let Some(model) = chosen_model(&req.model) {
                args.push("--model".to_string());
                args.push(model.to_string());
            }
            if let Some(effort) = non_empty(&req.effort) {
                args.push("--effort".to_string());
                args.push(effort.to_string());
            }
            for dir in &req.add_dirs {
                args.push("--add-dir".to_string());
                args.push(dir.display().to_string());
            }
            if req.plan {
                args.push("--mode".to_string());
                args.push("plan".to_string());
            } else {
                match req.permission {
                    ApprovalMode::Bypass => args.push("--dangerously-skip-permissions".to_string()),
                    ApprovalMode::AcceptEdits => {
                        args.push("--mode".to_string());
                        args.push("accept-edits".to_string());
                    }
                    ApprovalMode::Auto | ApprovalMode::Suggest => {
                        args.push("--mode".to_string());
                        args.push("auto".to_string());
                    }
                    ApprovalMode::Never => {
                        args.push("--mode".to_string());
                        args.push("plan".to_string());
                    }
                }
            }
            if let Some(session_id) = non_empty(&req.session_id) {
                args.push("-r".to_string());
                args.push(session_id.to_string());
            }
            args.push(req.prompt.clone());
            args
        }
        DirectCliKind::Claude => {
            let mut args = vec![
                "-p".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
            ];
            if let Some(model) = chosen_model(&req.model) {
                args.push("--model".to_string());
                args.push(model.to_string());
            }
            if let Some(effort) = non_empty(&req.effort) {
                args.push("--effort".to_string());
                args.push(effort.to_string());
            }
            for dir in &req.add_dirs {
                args.push("--add-dir".to_string());
                args.push(dir.display().to_string());
            }
            if req.plan {
                args.push("--permission-mode".to_string());
                args.push("plan".to_string());
            } else {
                match req.permission {
                    ApprovalMode::Bypass => args.push("--dangerously-skip-permissions".to_string()),
                    ApprovalMode::AcceptEdits => {
                        args.push("--permission-mode".to_string());
                        args.push("acceptEdits".to_string());
                    }
                    ApprovalMode::Never => {
                        args.push("--permission-mode".to_string());
                        args.push("plan".to_string());
                    }
                    ApprovalMode::Auto | ApprovalMode::Suggest => {}
                }
            }
            if let Some(session_id) = non_empty(&req.session_id) {
                args.push("--resume".to_string());
                args.push(session_id.to_string());
            }
            args.push("--".to_string());
            args.push(req.prompt.clone());
            args
        }
        DirectCliKind::Codex => {
            let mut args = vec!["exec".to_string()];
            if let Some(session_id) = non_empty(&req.session_id) {
                args.push("resume".to_string());
                args.push(session_id.to_string());
            }
            args.push("--json".to_string());
            if let Some(model) = chosen_model(&req.model) {
                args.push("-m".to_string());
                args.push(model.to_string());
            }
            if let Some(effort) = non_empty(&req.effort) {
                let safe: String = effort
                    .chars()
                    .filter(|ch| !ch.is_control() && *ch != '"' && *ch != '\\')
                    .collect();
                if !safe.is_empty() {
                    args.push("-c".to_string());
                    args.push(format!("model_reasoning_effort=\"{safe}\""));
                }
            }
            if non_empty(&req.session_id).is_none() {
                for dir in &req.add_dirs {
                    args.push("--add-dir".to_string());
                    args.push(dir.display().to_string());
                }
            } else if !req.add_dirs.is_empty() {
                let dirs = req.add_dirs.iter().map(|dir| dir.display().to_string());
                args.push("-c".to_string());
                args.push(format!(
                    "sandbox_workspace_write.writable_roots={}",
                    Value::from_iter(dirs)
                ));
            }
            if req.plan || req.permission == ApprovalMode::Never {
                if non_empty(&req.session_id).is_some() {
                    args.push("-c".to_string());
                    args.push("sandbox_mode=\"read-only\"".to_string());
                } else {
                    args.push("--sandbox".to_string());
                    args.push("read-only".to_string());
                }
            } else {
                match req.permission {
                    ApprovalMode::Bypass => {
                        args.push("--dangerously-bypass-approvals-and-sandbox".to_string());
                    }
                    ApprovalMode::AcceptEdits | ApprovalMode::Auto => {
                        args.push("-c".to_string());
                        args.push("sandbox_mode=\"workspace-write\"".to_string());
                    }
                    ApprovalMode::Suggest | ApprovalMode::Never => {}
                }
            }
            args.push("--".to_string());
            args.push(req.prompt.clone());
            args
        }
        DirectCliKind::Grok => {
            let mut args = vec!["-p".to_string(), req.prompt.clone()];
            args.push("--cwd".to_string());
            args.push(req.workspace.display().to_string());
            if !req.plan && req.permission == ApprovalMode::Bypass {
                args.push("--always-approve".to_string());
            }
            if let Some(model) = chosen_model(&req.model) {
                args.push("--model".to_string());
                args.push(model.to_string());
            }
            args
        }
        DirectCliKind::Generic => {
            let mut args = req.base_args.clone();
            args.push(req.prompt.clone());
            args
        }
    }
}

pub struct CliStreamParser {
    kind: DirectCliKind,
    saw_text: bool,
    last_session_id: Option<String>,
    synthetic_tool_seq: u64,
}

impl CliStreamParser {
    pub fn new(kind: DirectCliKind) -> Self {
        Self {
            kind,
            saw_text: false,
            last_session_id: None,
            synthetic_tool_seq: 0,
        }
    }

    fn next_tool_id(&mut self) -> String {
        self.synthetic_tool_seq += 1;
        format!("cli-tool-{}", self.synthetic_tool_seq)
    }

    pub fn parse_line(&mut self, line: &str) -> Vec<CliTurnEvent> {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.trim().is_empty() {
            return Vec::new();
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            self.saw_text = true;
            return vec![CliTurnEvent::TextDelta(format!("{trimmed}\n"))];
        };
        let Some(obj) = value.as_object() else {
            self.saw_text = true;
            return vec![CliTurnEvent::TextDelta(format!("{trimmed}\n"))];
        };

        let mut events = Vec::new();
        if let Some(session_id) = extract_session_id(obj)
            && self.last_session_id.as_deref() != Some(session_id.as_str())
        {
            self.last_session_id = Some(session_id.clone());
            events.push(CliTurnEvent::SessionId(session_id));
        }

        let event_type = obj.get("type").and_then(Value::as_str).unwrap_or_default();
        match event_type {
            "assistant" => {
                if let Some(blocks) = value
                    .pointer("/message/content")
                    .or_else(|| obj.get("content"))
                    .and_then(Value::as_array)
                {
                    for block in blocks {
                        self.parse_content_block(block, &mut events);
                    }
                } else if let Some(text) = value
                    .pointer("/message/text")
                    .or_else(|| obj.get("text"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    self.saw_text = true;
                    events.push(CliTurnEvent::TextDelta(text.to_string()));
                }
                if let Some(usage) = value
                    .pointer("/message/usage")
                    .or_else(|| obj.get("usage"))
                    .and_then(parse_usage)
                {
                    events.push(CliTurnEvent::Usage(usage));
                }
            }
            "user" => {
                if let Some(blocks) = value
                    .pointer("/message/content")
                    .or_else(|| obj.get("content"))
                    .and_then(Value::as_array)
                {
                    for block in blocks {
                        self.parse_content_block(block, &mut events);
                    }
                }
            }
            "content_block_delta" | "message_delta" | "delta" | "content" | "text" => {
                let delta = value
                    .pointer("/delta/text")
                    .or_else(|| obj.get("delta"))
                    .or_else(|| obj.get("text"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty());
                if let Some(text) = delta {
                    self.saw_text = true;
                    events.push(CliTurnEvent::TextDelta(text.to_string()));
                }
                if let Some(usage) = obj.get("usage").and_then(parse_usage) {
                    events.push(CliTurnEvent::Usage(usage));
                }
            }
            "content_block_start" => {
                if let Some(block) = obj.get("content_block") {
                    self.parse_content_block(block, &mut events);
                }
            }
            "tool_use" | "tool_call" | "tool_start" => {
                let id = obj
                    .get("id")
                    .or_else(|| obj.get("tool_use_id"))
                    .or_else(|| obj.get("call_id"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| self.next_tool_id());
                let name = obj
                    .get("name")
                    .or_else(|| obj.get("tool"))
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let input = obj.get("input").or_else(|| obj.get("arguments")).cloned();
                events.push(CliTurnEvent::ToolStart { id, name, input });
            }
            "tool_result" | "tool_end" => {
                let id = obj
                    .get("tool_use_id")
                    .or_else(|| obj.get("id"))
                    .or_else(|| obj.get("call_id"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| self.next_tool_id());
                let output = extract_tool_output(obj.get("content").or_else(|| obj.get("output")));
                let failed = obj
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || obj.get("status").and_then(Value::as_str) == Some("failed");
                events.push(CliTurnEvent::ToolEnd { id, output, failed });
            }
            "item.started" => {
                if let Some(item) = obj.get("item").and_then(Value::as_object) {
                    self.parse_codex_item(item, false, &mut events);
                }
            }
            "item.completed" => {
                if let Some(item) = obj.get("item").and_then(Value::as_object) {
                    self.parse_codex_item(item, true, &mut events);
                }
            }
            "result" | "turn.completed" => {
                if let Some(usage) = obj.get("usage").and_then(parse_usage) {
                    events.push(CliTurnEvent::Usage(usage));
                }
                let is_error = obj
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || obj.get("subtype").and_then(Value::as_str) == Some("error");
                if is_error {
                    let message = obj
                        .get("error")
                        .and_then(extract_error_message)
                        .or_else(|| {
                            obj.get("result")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .unwrap_or_else(|| "The CLI agent reported an error.".to_string());
                    events.push(CliTurnEvent::Error(message));
                } else if !self.saw_text
                    && let Some(text) = obj
                        .get("result")
                        .and_then(Value::as_str)
                        .filter(|text| !text.is_empty())
                {
                    self.saw_text = true;
                    events.push(CliTurnEvent::TextDelta(text.to_string()));
                }
            }
            "error" | "turn.failed" => {
                let message = obj
                    .get("error")
                    .and_then(extract_error_message)
                    .or_else(|| {
                        obj.get("message")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| "The CLI agent failed.".to_string());
                events.push(CliTurnEvent::Error(message));
            }
            "system" | "init" | "thread.started" | "turn.started" | "session.created" => {}
            _ => {
                if let Some(usage) = obj.get("usage").and_then(parse_usage) {
                    events.push(CliTurnEvent::Usage(usage));
                }
                if events.is_empty()
                    && matches!(self.kind, DirectCliKind::Grok | DirectCliKind::Generic)
                    && let Some(text) = obj
                        .get("text")
                        .or_else(|| obj.get("content"))
                        .and_then(Value::as_str)
                        .filter(|text| !text.is_empty())
                {
                    self.saw_text = true;
                    events.push(CliTurnEvent::TextDelta(text.to_string()));
                }
            }
        }
        events
    }

    fn parse_content_block(&mut self, block: &Value, events: &mut Vec<CliTurnEvent>) {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    self.saw_text = true;
                    events.push(CliTurnEvent::TextDelta(text.to_string()));
                }
            }
            Some("tool_use") => {
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| self.next_tool_id());
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let input = block.get("input").cloned();
                events.push(CliTurnEvent::ToolStart { id, name, input });
            }
            Some("tool_result") => {
                let id = block
                    .get("tool_use_id")
                    .or_else(|| block.get("id"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| self.next_tool_id());
                let output = extract_tool_output(block.get("content"));
                let failed = block
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                events.push(CliTurnEvent::ToolEnd { id, output, failed });
            }
            _ => {}
        }
    }

    fn parse_codex_item(
        &mut self,
        item: &serde_json::Map<String, Value>,
        completed: bool,
        events: &mut Vec<CliTurnEvent>,
    ) {
        let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
        match item_type {
            "agent_message" | "message" => {
                if completed
                    && let Some(text) = item
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|text| !text.is_empty())
                {
                    self.saw_text = true;
                    events.push(CliTurnEvent::TextDelta(text.to_string()));
                }
            }
            "command_execution" | "mcp_tool_call" | "function_call" | "file_change" => {
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| self.next_tool_id());
                if !completed {
                    let name = item
                        .get("tool")
                        .or_else(|| item.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or(item_type)
                        .to_string();
                    let input = item
                        .get("command")
                        .or_else(|| item.get("arguments"))
                        .or_else(|| item.get("input"))
                        .cloned();
                    events.push(CliTurnEvent::ToolStart { id, name, input });
                } else {
                    let output = extract_tool_output(
                        item.get("aggregated_output")
                            .or_else(|| item.get("output"))
                            .or_else(|| item.get("result")),
                    );
                    let failed = item.get("status").and_then(Value::as_str) == Some("failed")
                        || item
                            .get("exit_code")
                            .and_then(Value::as_i64)
                            .is_some_and(|code| code != 0);
                    events.push(CliTurnEvent::ToolEnd { id, output, failed });
                }
            }
            _ => {}
        }
    }
}

pub fn parse_cli_line(kind: DirectCliKind, line: &str) -> Vec<CliTurnEvent> {
    let mut parser = CliStreamParser::new(kind);
    parser.parse_line(line)
}

fn extract_session_id(obj: &serde_json::Map<String, Value>) -> Option<String> {
    for key in ["session_id", "sessionId", "thread_id", "conversation_id"] {
        if let Some(value) = obj
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Some(value.to_string());
        }
    }
    None
}

fn extract_tool_output(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let mut out = String::new();
            for item in items {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(text);
                } else if let Some(text) = item.as_str() {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(text);
                }
            }
            (!out.is_empty()).then_some(out)
        }
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn extract_error_message(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
        Value::Object(map) => map
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string),
        _ => None,
    }
}

fn parse_usage(value: &Value) -> Option<AgentTokenUsage> {
    let obj = value.as_object()?;
    let field = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| obj.get(*key).and_then(Value::as_u64))
    };
    let input_tokens = field(&["input_tokens", "inputTokens"]);
    let output_tokens = field(&["output_tokens", "outputTokens"]);
    let total_tokens = field(&["total_tokens", "totalTokens"]).or_else(|| {
        input_tokens
            .zip(output_tokens)
            .map(|(input, output)| input.saturating_add(output))
    });
    let thought_tokens = field(&["thought_tokens", "thoughtTokens", "reasoning_tokens"]);
    let cached_read_tokens = field(&[
        "cached_read_tokens",
        "cachedReadTokens",
        "cache_read_input_tokens",
        "cached_input_tokens",
    ]);
    let cached_write_tokens = field(&[
        "cached_write_tokens",
        "cachedWriteTokens",
        "cache_creation_input_tokens",
    ]);
    let usage = AgentTokenUsage {
        input_tokens,
        output_tokens,
        total_tokens,
        thought_tokens,
        cached_read_tokens,
        cached_write_tokens,
    };
    (!usage.is_empty()).then_some(usage)
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<Option<String>> {
    let mut buffer = Vec::new();
    let mut truncated = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            break;
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let consume = newline.map_or(available.len(), |index| index + 1);
        if !truncated {
            let remaining = max_bytes.saturating_sub(buffer.len());
            if consume <= remaining {
                buffer.extend_from_slice(&available[..consume]);
            } else {
                buffer.extend_from_slice(&available[..remaining]);
                truncated = true;
            }
        }
        reader.consume(consume);
        if newline.is_some() {
            break;
        }
    }
    if buffer.is_empty() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&buffer).into_owned()))
}

pub fn run_cli_turn_blocking(
    req: &CliTurnRequest,
    timeout: Duration,
    cancel: &CancellationToken,
    mut on_event: impl FnMut(CliTurnEvent),
) -> Result<CliTurnOutcome, String> {
    let args = build_cli_args(req);
    let mut command = Command::new(&req.program);
    command
        .args(&args)
        .current_dir(&req.workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.env_clear().envs(
        codewhale_runtime::child_env::sanitized_runtime_env_from(std::env::vars_os())
            .into_iter()
            .filter(|(name, _)| {
                !name
                    .to_string_lossy()
                    .to_ascii_uppercase()
                    .starts_with("CODEWHALE_")
            }),
    );
    command.envs(&req.env);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    let mut child = command
        .spawn()
        .map_err(|error| format!("{} could not start: {error}", req.program.display()))?;
    let tree = match codewhale_runtime::process_tree::ProcessTree::attach(&child) {
        Ok(tree) => Arc::new(tree),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("attaching process tree failed: {error}"));
        }
    };
    let done = Arc::new(AtomicBool::new(false));
    let timed_out = Arc::new(AtomicBool::new(false));
    let watch_tree = Arc::clone(&tree);
    let watch_done = Arc::clone(&done);
    let watch_timed_out = Arc::clone(&timed_out);
    let watch_cancel = cancel.clone();
    let deadline = Instant::now() + timeout;
    let watcher = std::thread::spawn(move || {
        while !watch_done.load(Ordering::Acquire) {
            if watch_cancel.is_cancelled() {
                let _ = watch_tree.kill();
                break;
            }
            if Instant::now() >= deadline {
                watch_timed_out.store(true, Ordering::Release);
                let _ = watch_tree.kill();
                break;
            }
            std::thread::sleep(WATCHER_POLL_INTERVAL);
        }
    });

    let stderr_handle = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(read) = stderr.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                let remaining = MAX_STDERR_BYTES.saturating_sub(buf.len());
                if remaining > 0 {
                    buf.extend_from_slice(&chunk[..read.min(remaining)]);
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    });

    let mut parser = CliStreamParser::new(req.kind);
    let mut session_id = req.session_id.clone();
    let mut usage: Option<AgentTokenUsage> = None;
    let mut last_error: Option<String> = None;

    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        while let Ok(Some(line)) = read_bounded_line(&mut reader, MAX_LINE_BYTES) {
            for event in parser.parse_line(&line) {
                match &event {
                    CliTurnEvent::SessionId(id) => session_id = Some(id.clone()),
                    CliTurnEvent::Usage(reported) => usage = Some(reported.clone()),
                    CliTurnEvent::Error(message) => last_error = Some(message.clone()),
                    CliTurnEvent::TextDelta(_)
                    | CliTurnEvent::ToolStart { .. }
                    | CliTurnEvent::ToolEnd { .. } => {}
                }
                on_event(event);
            }
        }
    }

    let status = child.wait();
    done.store(true, Ordering::Release);
    let _ = watcher.join();
    tree.disarm();
    let stderr_text = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();

    if cancel.is_cancelled() {
        return Ok(CliTurnOutcome {
            session_id,
            usage,
            stop_reason: "cancelled".to_string(),
        });
    }
    if timed_out.load(Ordering::Acquire) {
        return Err("The CLI agent timed out.".to_string());
    }
    let status = status.map_err(|error| format!("waiting for CLI agent failed: {error}"))?;
    if !status.success() {
        if let Some(message) = last_error {
            return Err(message);
        }
        let stderr_trimmed = stderr_text.trim();
        if !stderr_trimmed.is_empty() {
            return Err(stderr_trimmed.to_string());
        }
        return Err(format!(
            "CLI agent exited with status {}",
            status
                .code()
                .map_or_else(|| "signal".to_string(), |code| code.to_string())
        ));
    }
    if let Some(message) = last_error {
        return Err(message);
    }
    Ok(CliTurnOutcome {
        session_id,
        usage,
        stop_reason: "end_turn".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_req(kind: DirectCliKind) -> CliTurnRequest {
        CliTurnRequest {
            kind,
            program: PathBuf::from("agent"),
            base_args: vec!["run".to_string()],
            env: BTreeMap::new(),
            workspace: PathBuf::from("/tmp/work"),
            add_dirs: vec![PathBuf::from("/tmp/extra")],
            prompt: "hello".to_string(),
            model: Some("sonnet".to_string()),
            effort: Some("high".to_string()),
            session_id: Some("sess-42".to_string()),
            permission: ApprovalMode::AcceptEdits,
            plan: false,
        }
    }

    #[test]
    fn auto_passes_no_model_to_any_cli() {
        for kind in [
            DirectCliKind::Antigravity,
            DirectCliKind::Claude,
            DirectCliKind::Codex,
            DirectCliKind::Grok,
        ] {
            let mut req = base_req(kind);
            req.model = Some("auto".to_string());
            let args = build_cli_args(&req);
            assert!(
                !args
                    .iter()
                    .any(|arg| arg == "--model" || arg == "-m" || arg == "auto"),
                "{args:?}"
            );
        }
    }

    #[test]
    fn build_cli_args_matches_each_direct_cli_kind() {
        let agy = build_cli_args(&base_req(DirectCliKind::Antigravity));
        assert_eq!(
            agy,
            vec![
                "-p",
                "--output-format",
                "stream-json",
                "--model",
                "sonnet",
                "--effort",
                "high",
                "--add-dir",
                "/tmp/extra",
                "--mode",
                "accept-edits",
                "-r",
                "sess-42",
                "hello",
            ]
        );

        let mut agy_bypass = base_req(DirectCliKind::Antigravity);
        agy_bypass.permission = ApprovalMode::Bypass;
        agy_bypass.session_id = None;
        assert!(
            build_cli_args(&agy_bypass).contains(&"--dangerously-skip-permissions".to_string())
        );

        let claude = build_cli_args(&base_req(DirectCliKind::Claude));
        assert_eq!(
            claude,
            vec![
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--model",
                "sonnet",
                "--effort",
                "high",
                "--add-dir",
                "/tmp/extra",
                "--permission-mode",
                "acceptEdits",
                "--resume",
                "sess-42",
                "--",
                "hello",
            ]
        );

        let codex = build_cli_args(&base_req(DirectCliKind::Codex));
        assert_eq!(
            codex,
            vec![
                "exec",
                "resume",
                "sess-42",
                "--json",
                "-m",
                "sonnet",
                "-c",
                "model_reasoning_effort=\"high\"",
                "-c",
                "sandbox_workspace_write.writable_roots=[\"/tmp/extra\"]",
                "-c",
                "sandbox_mode=\"workspace-write\"",
                "--",
                "hello",
            ]
        );

        let mut codex_plan = base_req(DirectCliKind::Codex);
        codex_plan.session_id = None;
        codex_plan.plan = true;
        let codex_plan_args = build_cli_args(&codex_plan);
        assert_eq!(&codex_plan_args[..2], &["exec", "--json"]);
        assert!(
            codex_plan_args
                .windows(2)
                .any(|w| w == ["--sandbox", "read-only"])
        );

        let mut codex_resumed_plan = base_req(DirectCliKind::Codex);
        codex_resumed_plan.plan = true;
        codex_resumed_plan.prompt = "--full-auto".to_string();
        let args = build_cli_args(&codex_resumed_plan);
        assert_eq!(&args[..3], &["exec", "resume", "sess-42"]);
        assert!(!args.iter().any(|arg| arg == "--sandbox"));
        assert_eq!(
            &args[args.len() - 4..],
            &["-c", "sandbox_mode=\"read-only\"", "--", "--full-auto"]
        );

        let mut grok = base_req(DirectCliKind::Grok);
        grok.permission = ApprovalMode::Bypass;
        assert_eq!(
            build_cli_args(&grok),
            vec![
                "-p",
                "hello",
                "--cwd",
                "/tmp/work",
                "--always-approve",
                "--model",
                "sonnet",
            ]
        );

        let generic = build_cli_args(&base_req(DirectCliKind::Generic));
        assert_eq!(generic, vec!["run", "hello"]);
    }

    #[test]
    fn parser_handles_claude_codex_ndjson_and_plain_text_fallback() {
        let mut claude = CliStreamParser::new(DirectCliKind::Claude);
        assert_eq!(
            claude.parse_line(r#"{"type":"system","session_id":"s1"}"#),
            vec![CliTurnEvent::SessionId("s1".to_string())]
        );
        assert_eq!(
            claude.parse_line(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hi"},{"type":"tool_use","id":"t1","name":"Bash","input":{"cmd":"ls"}}]}}"#
            ),
            vec![
                CliTurnEvent::TextDelta("Hi".to_string()),
                CliTurnEvent::ToolStart {
                    id: "t1".to_string(),
                    name: "Bash".to_string(),
                    input: Some(serde_json::json!({"cmd": "ls"})),
                },
            ]
        );
        assert_eq!(
            claude.parse_line(
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]}}"#
            ),
            vec![CliTurnEvent::ToolEnd {
                id: "t1".to_string(),
                output: Some("ok".to_string()),
                failed: false,
            }]
        );
        assert_eq!(
            claude.parse_line(
                r#"{"type":"result","result":"Hi","usage":{"input_tokens":10,"output_tokens":5}}"#
            ),
            vec![CliTurnEvent::Usage(AgentTokenUsage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                total_tokens: Some(15),
                thought_tokens: None,
                cached_read_tokens: None,
                cached_write_tokens: None,
            })]
        );

        let mut codex = CliStreamParser::new(DirectCliKind::Codex);
        assert_eq!(
            codex.parse_line(r#"{"type":"thread.started","thread_id":"th-9"}"#),
            vec![CliTurnEvent::SessionId("th-9".to_string())]
        );
        assert_eq!(
            codex.parse_line(
                r#"{"type":"item.started","item":{"id":"cmd1","type":"command_execution","command":"echo hi"}}"#
            ),
            vec![CliTurnEvent::ToolStart {
                id: "cmd1".to_string(),
                name: "command_execution".to_string(),
                input: Some(serde_json::json!("echo hi")),
            }]
        );
        assert_eq!(
            codex.parse_line(
                r#"{"type":"item.completed","item":{"id":"cmd1","type":"command_execution","aggregated_output":"hi\n","exit_code":0}}"#
            ),
            vec![CliTurnEvent::ToolEnd {
                id: "cmd1".to_string(),
                output: Some("hi\n".to_string()),
                failed: false,
            }]
        );
        assert_eq!(
            codex.parse_line(
                r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"Done"}}"#
            ),
            vec![CliTurnEvent::TextDelta("Done".to_string())]
        );

        assert_eq!(
            parse_cli_line(DirectCliKind::Generic, "plain output line"),
            vec![CliTurnEvent::TextDelta("plain output line\n".to_string())]
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_cli_turn_streams_events_strips_codewhale_env_and_kills_tree_on_cancel() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let script_path = root.path().join("mock-cli");
        std::fs::write(
            &script_path,
            r#"#!/bin/sh
if [ -n "$CODEWHALE_SECRET_TEST" ]; then
  echo "leaked env" >&2
  exit 9
fi
echo '{"type":"system","session_id":"cli-sess-1"}'
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"hello world"}]}}'
echo '{"type":"result","usage":{"input_tokens":7,"output_tokens":3}}'
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();

        let _env = crate::test_support::lock_test_env();
        let _secret = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_TEST", "secret");
        let req = CliTurnRequest {
            kind: DirectCliKind::Claude,
            program: script_path,
            base_args: Vec::new(),
            env: BTreeMap::new(),
            workspace: root.path().to_path_buf(),
            add_dirs: Vec::new(),
            prompt: "ping".to_string(),
            model: None,
            effort: None,
            session_id: None,
            permission: ApprovalMode::Auto,
            plan: false,
        };
        let cancel = CancellationToken::new();
        let mut events = Vec::new();
        let outcome =
            run_cli_turn_blocking(&req, Duration::from_secs(10), &cancel, |e| events.push(e))
                .unwrap();
        assert_eq!(outcome.session_id.as_deref(), Some("cli-sess-1"));
        assert_eq!(outcome.stop_reason, "end_turn");
        assert!(events.contains(&CliTurnEvent::TextDelta("hello world".to_string())));

        let pid_file = root.path().join("child.pid");
        let slow_path = root.path().join("slow-cli");
        std::fs::write(
            &slow_path,
            format!(
                "#!/bin/sh\nsleep 300 & echo $! > '{}'\nsleep 300\n",
                pid_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&slow_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut slow_req = req;
        slow_req.program = slow_path;
        let cancel2 = CancellationToken::new();
        let trigger = cancel2.clone();
        let wait_pid = pid_file.clone();
        std::thread::spawn(move || {
            let _ =
                codewhale_runtime::process_tree::read_pid_file(&wait_pid, Duration::from_secs(5));
            trigger.cancel();
        });
        let outcome2 =
            run_cli_turn_blocking(&slow_req, Duration::from_secs(10), &cancel2, |_| {}).unwrap();
        assert_eq!(outcome2.stop_reason, "cancelled");
        let grandchild =
            codewhale_runtime::process_tree::read_pid_file(&pid_file, Duration::from_secs(5));
        assert!(codewhale_runtime::process_tree::wait_for_pid_exit(
            grandchild,
            Duration::from_secs(5)
        ));
    }
}
