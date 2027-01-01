//! Shared token-usage and SSE byte-line decoding extracted from `client.rs`.
//!
//! Protocol adapters retain event interpretation; this module owns the existing
//! accounting and fail-closed UTF-8 line helpers used across those adapters.

use anyhow::Result;
use serde_json::Value;

use codewhale_config::ProviderKind;
use codewhale_models::{ContentBlock, MessageRequest, ServerToolUsage, SystemPrompt, Usage};
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::Duration;

/// Maximum `cache_control` breakpoints accepted by a request on the marker routes.
pub(crate) const MAX_CACHE_BREAKPOINTS: usize = 4;

pub(super) fn cache_route_url(base_url: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    (url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

pub(super) fn mark_cache_boundary(block: &mut Value) -> bool {
    let Some(fields) = block.as_object_mut() else {
        return false;
    };
    fields
        .entry("cache_control")
        .or_insert_with(|| serde_json::json!({"type": "ephemeral"}));
    true
}

pub(super) fn cap_cache_breakpoints(body: &mut Value, allow_ttl: bool) {
    let mut longer_follows = false;
    let mut remaining = MAX_CACHE_BREAKPOINTS;
    let mut keep_latest = |blocks: &mut Value| {
        if let Some(blocks) = blocks.as_array_mut() {
            for block in blocks.iter_mut().rev().filter_map(Value::as_object_mut) {
                let Some(marker) = block.get_mut("cache_control") else {
                    continue;
                };
                if !allow_ttl && let Some(fields) = marker.as_object_mut() {
                    fields.remove("ttl");
                }
                let long = marker.get("ttl").and_then(Value::as_str) == Some("1h");
                if remaining == 0 || (longer_follows && !long) {
                    block.remove("cache_control");
                } else {
                    longer_follows |= long;
                    remaining -= 1;
                }
            }
        }
    };
    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        for message in messages.iter_mut().rev() {
            if let Some(content) = message.get_mut("content") {
                keep_latest(content);
            }
        }
    }
    for field in ["system", "tools"] {
        if let Some(blocks) = body.get_mut(field) {
            keep_latest(blocks);
        }
    }
}

pub fn saturating_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

pub fn parse_server_tool_usage(usage: Option<&Value>) -> Option<ServerToolUsage> {
    usage.and_then(|u| u.get("server_tool_use")).map(|server| {
        let counter = |key: &str| server.get(key).and_then(Value::as_u64).map(saturating_u32);
        ServerToolUsage {
            code_execution_requests: counter("code_execution_requests"),
            tool_search_requests: counter("tool_search_requests"),
            web_search_requests: counter("web_search_requests"),
            web_fetch_requests: counter("web_fetch_requests"),
            tool_search: counter("tool_search"),
            tool_fetch: counter("tool_fetch"),
            tool_image_search: counter("tool_image_search"),
        }
    })
}

pub fn parse_safety_tokens(usage: Option<&Value>) -> Option<u32> {
    usage
        .and_then(|u| {
            u.pointer("/output_tokens_details/safety_tokens")
                .or_else(|| u.pointer("/completion_tokens_details/safety_tokens"))
                .or_else(|| u.get("safety_tokens"))
        })
        .and_then(Value::as_u64)
        .map(saturating_u32)
}

pub fn parse_usage(usage: Option<&Value>) -> Usage {
    let input_tokens = usage
        .and_then(|u| u.get("input_tokens").or_else(|| u.get("prompt_tokens")))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut output_tokens = usage
        .and_then(|u| {
            u.get("output_tokens")
                .or_else(|| u.get("completion_tokens"))
        })
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_tokens = usage
        .and_then(|u| u.get("total_tokens"))
        .and_then(Value::as_u64);
    let reasoning_tokens_raw = usage
        .and_then(|u| u.get("completion_tokens_details"))
        .and_then(|details| details.get("reasoning_tokens"))
        .and_then(Value::as_u64);
    if output_tokens == 0
        && let Some(reasoning_tokens) = reasoning_tokens_raw
    {
        output_tokens = reasoning_tokens;
    } else if output_tokens == 0
        && let Some(total_tokens) = total_tokens
    {
        output_tokens = total_tokens.saturating_sub(input_tokens);
    }
    let cached_tokens = usage
        .and_then(|u| u.get("prompt_tokens_details"))
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64);
    let prompt_cache_hit_tokens = usage
        .and_then(|u| u.get("prompt_cache_hit_tokens"))
        .and_then(Value::as_u64)
        .or(cached_tokens)
        .map(saturating_u32);
    // Keep reported cache creation separate so pricing can apply its write
    // rate. Fall back per field: a details object without this field must not
    // hide the alternate dialect's value.
    let nested_cache_write_tokens = usage.and_then(|u| {
        u.pointer("/prompt_tokens_details/cache_write_tokens")
            .and_then(Value::as_u64)
            .or_else(|| {
                u.pointer("/input_tokens_details/cache_write_tokens")
                    .and_then(Value::as_u64)
            })
    });
    let prompt_cache_write_tokens = usage
        .and_then(|u| u.get("prompt_cache_write_tokens"))
        .and_then(Value::as_u64)
        .or(nested_cache_write_tokens)
        .map(saturating_u32);
    let prompt_cache_miss_tokens = usage
        .and_then(|u| u.get("prompt_cache_miss_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| {
            // No cache report means unknown, including when usage is absent.
            // A reported zero is still a report and permits derivation.
            (prompt_cache_hit_tokens.is_some() || prompt_cache_write_tokens.is_some()).then(|| {
                let accounted = u64::from(prompt_cache_hit_tokens.unwrap_or(0))
                    .saturating_add(u64::from(prompt_cache_write_tokens.unwrap_or(0)));
                input_tokens.saturating_sub(accounted)
            })
        })
        .map(saturating_u32);
    // Reasoning tokens are a *subset* of the completion count every provider
    // bills, so they are never added to output. A payload claiming more
    // reasoning than output contradicts that invariant, which makes the figure
    // invalid telemetry rather than extra billable output: drop it instead of
    // letting a bad number reach the cost surfaces (#4318).
    let reasoning_tokens = reasoning_tokens_raw
        .filter(|reasoning| *reasoning <= output_tokens)
        .map(saturating_u32);

    let server_tool_use = parse_server_tool_usage(usage);
    let safety_tokens = parse_safety_tokens(usage);

    Usage {
        input_tokens: saturating_u32(input_tokens),
        output_tokens: saturating_u32(output_tokens),
        prompt_cache_hit_tokens,
        prompt_cache_miss_tokens,
        prompt_cache_write_tokens,
        reasoning_tokens,
        reasoning_replay_tokens: None,
        server_tool_use,
        safety_tokens,

        input_audio_tokens: usage
            .and_then(|usage| {
                usage
                    .pointer("/prompt_tokens_details/audio_tokens")
                    .or_else(|| usage.pointer("/input_tokens_details/audio_tokens"))
            })
            .and_then(Value::as_u64)
            .map(saturating_u32),
        output_audio_tokens: usage
            .and_then(|usage| {
                usage
                    .pointer("/completion_tokens_details/audio_tokens")
                    .or_else(|| usage.pointer("/output_tokens_details/audio_tokens"))
            })
            .and_then(Value::as_u64)
            .map(saturating_u32),

        request_usages: Vec::new(),
    }
}

pub(super) fn extract_sse_data_value(line: &str) -> Option<&str> {
    line.strip_prefix("data:")
        .map(|value| value.strip_prefix(' ').unwrap_or(value))
}

/// Hard ceiling for one pending SSE line, matching the MCP frame limit.
/// This does not bound the size of a multi-line event or the whole stream.
const MAX_SSE_LINE_BYTES: usize = 8 * 1024 * 1024;
/// Hard ceiling for one assembled SSE event (its `data:` fields joined), so a
/// peer that never sends the blank line ending an event cannot grow memory
/// without bound. Same size as the single-line ceiling.
const MAX_SSE_EVENT_BYTES: usize = MAX_SSE_LINE_BYTES;

/// Invalid or oversized SSE line (or unterminated flush).
///
/// HTTP/2 DATA and other transports may split a multi-byte character across
/// chunks. That is not this error: callers must buffer raw bytes until a
/// complete line (or stream end) before decoding. We never substitute
/// U+FFFD — fail closed so garbled CJK cannot enter the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SseLineError {
    InvalidUtf8 { valid_up_to: usize },
    TooLong,
    EventTooLong,
}

impl std::fmt::Display for SseLineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUtf8 { valid_up_to } => {
                write!(f, "invalid UTF-8 in SSE stream at byte {valid_up_to}")
            }
            Self::TooLong => write!(
                f,
                "SSE line exceeded {MAX_SSE_LINE_BYTES} bytes (8 MiB) — aborting stream"
            ),
            Self::EventTooLong => write!(
                f,
                "SSE event exceeded {MAX_SSE_EVENT_BYTES} bytes (8 MiB) — aborting stream"
            ),
        }
    }
}

impl std::error::Error for SseLineError {}

/// Decode one assembled SSE line (or stream-end tail) with `str::from_utf8`.
/// Does not substitute U+FFFD.
fn decode_sse_line_bytes(bytes: &[u8]) -> Result<&str, SseLineError> {
    std::str::from_utf8(bytes).map_err(|err| SseLineError::InvalidUtf8 {
        valid_up_to: err.valid_up_to(),
    })
}

/// Take the next COMPLETE line (up to the first `\n`) off a raw byte buffer,
/// draining it, and return it trimmed. Returns `Ok(None)` when no full line is
/// buffered yet. Decoding only complete lines (never an arbitrary network-read
/// boundary) means a multi-byte UTF-8 char — CJK, emoji, accented letter —
/// split across two reads is never corrupted to U+FFFD, since the `\n`
/// delimiter is ASCII and can never fall inside a multi-byte sequence.
///
/// Genuine invalid bytes fail closed (`Err(SseLineError)`); we do not
/// substitute U+FFFD.
pub(super) fn take_sse_line(buffer: &mut Vec<u8>) -> Result<Option<String>, SseLineError> {
    let line_end = buffer.iter().position(|&b| b == b'\n');
    if line_end.unwrap_or(buffer.len()) > MAX_SSE_LINE_BYTES {
        buffer.clear();
        return Err(SseLineError::TooLong);
    }
    let Some(line_end) = line_end else {
        return Ok(None);
    };
    // Strip a preceding `\r` so CRLF-delimited SSE frames do not leave CR.
    let mut end = line_end;
    if end > 0 && buffer[end - 1] == b'\r' {
        end -= 1;
    }
    let decoded = decode_sse_line_bytes(&buffer[..end]).map(|text| text.trim().to_string());
    buffer.drain(..=line_end);
    decoded.map(Some)
}

/// Decode the unterminated tail left in `buffer` at stream end.
///
/// Same fail-closed UTF-8 contract as [`take_sse_line`]. Empty / whitespace-only
/// tails yield `Ok(None)`.
pub(super) fn flush_sse_line(buffer: &mut Vec<u8>) -> Result<Option<String>, SseLineError> {
    if buffer.len() > MAX_SSE_LINE_BYTES {
        buffer.clear();
        return Err(SseLineError::TooLong);
    }
    if buffer.is_empty() {
        return Ok(None);
    }
    let mut end = buffer.len();
    if buffer[end - 1] == b'\r' {
        end -= 1;
    }
    let decoded = decode_sse_line_bytes(&buffer[..end]).map(|text| text.trim().to_string());
    buffer.clear();
    decoded.map(|line| (!line.is_empty()).then_some(line))
}

/// Append one `data:` field to the event being assembled. The SSE spec joins
/// the `data:` fields of one event with '\n' and dispatches the event at the
/// blank line that ends it; a provider may split one JSON payload across
/// several fields, so parsing each field alone would drop the event. Fails
/// closed (clearing the event) past [`MAX_SSE_EVENT_BYTES`].
pub(super) fn push_sse_event_data(event: &mut String, data: &str) -> Result<(), SseLineError> {
    let needed = event
        .len()
        .saturating_add(usize::from(!event.is_empty()))
        .saturating_add(data.len());
    if needed > MAX_SSE_EVENT_BYTES {
        event.clear();
        return Err(SseLineError::EventTooLong);
    }
    if !event.is_empty() {
        event.push('\n');
    }
    event.push_str(data);
    Ok(())
}

/// Next decoded SSE line. When `at_end` is false, wait for `\n`. When `at_end`
/// is true, also flush an unterminated tail (stream closed).
pub(super) fn next_sse_line(
    buffer: &mut Vec<u8>,
    at_end: bool,
) -> Result<Option<String>, SseLineError> {
    match take_sse_line(buffer)? {
        Some(line) => Ok(Some(line)),
        None if at_end => flush_sse_line(buffer),
        None => Ok(None),
    }
}

/// Incremental raw-byte SSE line assembler for tests and the Chat Completions
/// decoder. HTTP/2 DATA may split a multi-byte UTF-8 character across chunks;
/// we never decode until a complete line or [`SseLineDecoder::finish`].
#[cfg(test)]
pub(super) struct SseLineDecoder {
    buffer: Vec<u8>,
}

#[cfg(test)]
impl SseLineDecoder {
    pub(super) fn new() -> Self {
        Self { buffer: Vec::new() }
    }

    pub(super) fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, SseLineError> {
        self.buffer.extend_from_slice(chunk);
        let mut lines = Vec::new();
        while let Some(line) = take_sse_line(&mut self.buffer)? {
            lines.push(line);
        }
        Ok(lines)
    }

    pub(super) fn finish(mut self) -> Result<Option<String>, SseLineError> {
        flush_sse_line(&mut self.buffer)
    }
}

pub fn to_api_tool_name(name: &str) -> String {
    crate::mcp::names::provider_alias(name).unwrap_or_else(|| encode_delimited_tool_name(name))
}

pub(crate) fn encode_delimited_tool_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else if ch == '-' {
            out.push_str("--");
        } else {
            out.push_str("-x");
            out.push_str(&format!("{:06X}", ch as u32));
            out.push('-');
        }
    }
    out
}

pub(crate) fn decode_delimited_tool_name(name: &str) -> String {
    let mut out = String::new();
    let mut iter = name.chars().peekable();
    while let Some(ch) = iter.next() {
        if ch != '-' {
            out.push(ch);
            continue;
        }
        if let Some('-') = iter.peek().copied() {
            iter.next();
            out.push('-');
            continue;
        }
        if iter.peek().copied() == Some('x') {
            iter.next();
            let mut hex = String::new();
            for _ in 0..6 {
                if let Some(h) = iter.next() {
                    hex.push(h);
                } else {
                    break;
                }
            }
            // Only decode if we got exactly 6 hex digits (matching encoder output).
            // Fewer digits means a truncated/malformed sequence — pass through as-is.
            if hex.len() == 6
                && let Ok(code) = u32::from_str_radix(&hex, 16)
                && let Some(decoded) = std::char::from_u32(code)
            {
                if let Some('-') = iter.peek().copied() {
                    iter.next();
                }
                out.push(decoded);
                continue;
            }
            out.push('-');
            out.push('x');
            out.push_str(&hex);
            continue;
        }
        out.push('-');
    }
    out
}

pub fn from_api_tool_name(name: &str) -> String {
    if let Some(target) = crate::mcp::names::resolve_provider_alias(name) {
        return target;
    }
    let exact = decode_delimited_tool_name(name);
    if encode_delimited_tool_name(&exact) == name {
        return exact;
    }
    decode_bare_hex_escapes(&exact)
}

pub const TOOL_NAME_LIMIT_64: usize = 64;
pub const TOOL_NAME_LIMIT_128: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolNameWire {
    AnthropicMessages,
    OpenAiCompatible,
}

pub fn documented_tool_name_limit(provider: ProviderKind, wire: ToolNameWire) -> Option<usize> {
    match (provider, wire) {
        (ProviderKind::Deepseek | ProviderKind::DeepseekAnthropic, _) => Some(TOOL_NAME_LIMIT_128),
        (ProviderKind::Anthropic, ToolNameWire::AnthropicMessages) => Some(TOOL_NAME_LIMIT_128),
        (ProviderKind::Openai | ProviderKind::OpenaiCodex, ToolNameWire::OpenAiCompatible) => {
            Some(TOOL_NAME_LIMIT_64)
        }
        _ => None,
    }
}

pub fn tool_name_limit(provider: ProviderKind, wire: ToolNameWire) -> usize {
    if let Some(limit) = documented_tool_name_limit(provider, wire) {
        return limit;
    }
    match (provider, wire) {
        (_, ToolNameWire::AnthropicMessages) => TOOL_NAME_LIMIT_128,
        (
            ProviderKind::Ollama
            | ProviderKind::OllamaCloud
            | ProviderKind::Vllm
            | ProviderKind::Sglang
            | ProviderKind::Custom,
            _,
        ) => TOOL_NAME_LIMIT_128,
        (_, ToolNameWire::OpenAiCompatible) => TOOL_NAME_LIMIT_64,
    }
}

pub fn check_history_tool_names(request: &MessageRequest, documented: Option<usize>) -> Result<()> {
    let Some(limit) = documented else {
        return Ok(());
    };
    for message in &request.messages {
        for block in &message.content {
            if let ContentBlock::ToolUse { name, .. } = block
                && tool_name_exceeds_limit(name, limit)
            {
                anyhow::bail!(over_limit_history_tool_name_message(name, limit));
            }
        }
    }
    Ok(())
}

pub fn tool_name_exceeds_limit(name: &str, limit: usize) -> bool {
    to_api_tool_name(name).len() > limit
}

pub fn over_limit_tool_name_message(name: &str, limit: usize) -> String {
    format!(
        "tool name `{name}` encodes to {} characters but this provider accepts at most {limit}; rename the tool (shorter name, fewer dots, hyphens or other special characters) or remove it",
        to_api_tool_name(name).len()
    )
}

pub fn over_limit_history_tool_name_message(name: &str, limit: usize) -> String {
    format!(
        "tool `{name}` was called earlier in this session and its encoded name is {} characters, but this provider accepts at most {limit}; switch to a route with a larger limit or start a new session",
        to_api_tool_name(name).len()
    )
}

pub const SSE_BACKPRESSURE_HIGH_WATERMARK: usize = 1024 * 1024; // 1 MB

pub const SSE_BACKPRESSURE_SLEEP_MS: u64 = 10;

pub const SSE_MAX_LINES_PER_CHUNK: usize = 256;

fn buffer_pool() -> &'static StdMutex<Vec<Vec<u8>>> {
    static POOL: OnceLock<StdMutex<Vec<Vec<u8>>>> = OnceLock::new();
    POOL.get_or_init(|| StdMutex::new(Vec::new()))
}

pub fn acquire_stream_buffer() -> Vec<u8> {
    if let Ok(mut pool) = buffer_pool().lock() {
        pool.pop().unwrap_or_else(|| Vec::with_capacity(8192))
    } else {
        Vec::with_capacity(8192)
    }
}

pub fn release_stream_buffer(mut buf: Vec<u8>) {
    buf.clear();
    if buf.capacity() > 256 * 1024 {
        buf.shrink_to(256 * 1024);
    }
    if let Ok(mut pool) = buffer_pool().lock()
        && pool.len() < 8
    {
        pool.push(buf);
    }
}

/// Maximum bytes to read from an error response body (64 KB).
pub const ERROR_BODY_MAX_BYTES: usize = 64 * 1024;
pub const ERROR_BODY_READ_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(test)]
tokio::task_local! {
    static TEST_ERROR_BODY_READ_TIMEOUT: Duration;
}

#[cfg(test)]
pub(super) async fn with_error_body_read_timeout<F: std::future::Future>(
    timeout: Duration,
    future: F,
) -> F::Output {
    TEST_ERROR_BODY_READ_TIMEOUT.scope(timeout, future).await
}

fn effective_timeout(limit: Duration) -> Duration {
    #[cfg(test)]
    let limit = TEST_ERROR_BODY_READ_TIMEOUT
        .try_with(|&value| value)
        .unwrap_or(limit);
    limit
}

pub(super) async fn read_retry_error_body(
    response: reqwest::Response,
    attempt_total: Option<Duration>,
) -> (String, bool) {
    let timeout = attempt_total.is_none().then_some(ERROR_BODY_READ_TIMEOUT);
    bounded_error_text_with_timeout(response, ERROR_BODY_MAX_BYTES, timeout).await
}

async fn bounded_error_text_with_timeout(
    response: reqwest::Response,
    max_bytes: usize,
    timeout: Option<Duration>,
) -> (String, bool) {
    use futures_util::StreamExt;
    if max_bytes == 0 {
        return (String::new(), false);
    }
    let deadline = timeout.map(|limit| tokio::time::Instant::now() + effective_timeout(limit));
    let mut stream = response.bytes_stream();
    let mut buf = Vec::with_capacity(max_bytes.min(8192));
    loop {
        let next = if let Some(deadline) = deadline {
            match tokio::time::timeout_at(deadline, stream.next()).await {
                Ok(next) => next,
                Err(_) => return (String::new(), false),
            }
        } else {
            stream.next().await
        };
        match next {
            Some(Ok(chunk)) => {
                if chunk.len() >= max_bytes - buf.len() {
                    return (String::new(), false);
                }
                buf.extend_from_slice(&chunk);
            }
            None => return (String::from_utf8_lossy(&buf).into_owned(), true),
            Some(Err(_)) => return (String::new(), false),
        }
    }
}

/// Read an error response body with a size limit to prevent unbounded allocation.
pub async fn bounded_error_text(response: reqwest::Response, max_bytes: usize) -> String {
    use futures_util::StreamExt;
    if max_bytes == 0 {
        return String::new();
    }
    let mut stream = response.bytes_stream();
    let mut buf = Vec::with_capacity(max_bytes.min(8192));
    while let Some(Ok(chunk)) = stream.next().await {
        let remaining = max_bytes - buf.len();
        buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if buf.len() >= max_bytes {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

pub(super) async fn read_bounded_response_bytes(
    response: reqwest::Response,
    max_bytes: usize,
) -> anyhow::Result<Vec<u8>> {
    use futures_util::StreamExt;
    if response
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        anyhow::bail!("response body exceeds {max_bytes} byte limit");
    }
    let mut stream = response.bytes_stream();
    let mut buf = Vec::with_capacity(max_bytes.min(8192));
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            anyhow::bail!("response body exceeds {max_bytes} byte limit");
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

pub fn system_to_instructions(system: Option<SystemPrompt>) -> Option<String> {
    match system {
        Some(SystemPrompt::Text(text)) => Some(text),
        Some(SystemPrompt::Blocks(blocks)) => {
            let joined = blocks
                .into_iter()
                .map(|b| b.text)
                .collect::<Vec<_>>()
                .join("\n\n---\n\n");
            if joined.trim().is_empty() {
                None
            } else {
                Some(joined)
            }
        }
        None => None,
    }
}

/// Decode bare `x[0-9A-Fa-f]{6}` sequences (optionally followed by `-`)
/// that survive the standard delimiter-based pass.  This handles cases
/// where the model strips or replaces the leading `-` of `-x00002E-`.
fn decode_bare_hex_escapes(input: &str) -> String {
    use regex::Regex;
    use std::sync::OnceLock;

    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"x([0-9A-Fa-f]{6})-?").unwrap());

    let result = re.replace_all(input, |caps: &regex::Captures| {
        let hex = &caps[1];
        if let Ok(code) = u32::from_str_radix(hex, 16)
            && let Some(decoded) = std::char::from_u32(code)
        {
            // Only decode characters that to_api_tool_name would have encoded
            if !decoded.is_ascii_alphanumeric() && decoded != '_' && decoded != '-' {
                return decoded.to_string();
            }
        }
        // Not a character we'd encode — leave as-is
        caps[0].to_string()
    });
    result.into_owned()
}

#[cfg(test)]
pub(super) mod error_body_test_support {
    use super::Duration;
    use axum::body::Bytes;
    use futures_util::{Stream, StreamExt, stream};
    use std::convert::Infallible;

    pub(in crate::client) struct TestServer(tokio::task::JoinHandle<()>);

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    pub(in crate::client) async fn serve(app: axum::Router) -> (String, TestServer) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, TestServer(server))
    }

    pub(in crate::client) fn stalled_chunks(
        initial: Option<Bytes>,
    ) -> impl Stream<Item = Result<Bytes, Infallible>> {
        stream::iter(initial.map(Ok)).chain(stream::pending())
    }

    pub(in crate::client) fn trickling_chunks(
        prefix: &'static str,
    ) -> impl Stream<Item = Result<Bytes, Infallible>> {
        let rest = stream::unfold((), |()| async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            Some((Ok(Bytes::from_static(b".")), ()))
        });
        stream::iter([Ok(Bytes::from(prefix))]).chain(rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use error_body_test_support::{stalled_chunks, trickling_chunks};
    use futures_util::{StreamExt, stream};
    use serde_json::json;
    use std::convert::Infallible;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const ERROR_BODY_TEST_WATCHDOG: Duration = Duration::from_secs(10);

    fn error_response(body: reqwest::Body) -> reqwest::Response {
        reqwest::Response::from(
            http::Response::builder()
                .status(http::StatusCode::SERVICE_UNAVAILABLE)
                .body(body)
                .unwrap(),
        )
    }

    fn unexpected_body_poll() -> impl futures_util::Stream<Item = Result<Bytes, Infallible>> {
        stream::poll_fn(|_| panic!("error body polled after reaching the byte cap"))
    }

    #[tokio::test(start_paused = true)]
    async fn error_body_deadline_bounds_a_headers_only_response() {
        let response = error_response(reqwest::Body::wrap_stream(stalled_chunks(None)));
        let limit = Duration::from_millis(250);
        let started = tokio::time::Instant::now();
        let result = tokio::time::timeout(
            ERROR_BODY_TEST_WATCHDOG,
            bounded_error_text_with_timeout(response, ERROR_BODY_MAX_BYTES, Some(limit)),
        )
        .await
        .expect("error body read deadline expires before the watchdog");
        assert_eq!(result, (String::new(), false));
        assert!(started.elapsed() >= limit);
    }

    #[tokio::test(start_paused = true)]
    async fn error_body_deadline_is_absolute_and_discards_trickled_bytes() {
        let chunks = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&chunks);
        let body = reqwest::Body::wrap_stream(
            trickling_chunks(r#"{"message":"secret-pre"#).inspect(move |_| {
                count.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let limit = Duration::from_millis(250);
        let started = tokio::time::Instant::now();
        let result = tokio::time::timeout(
            ERROR_BODY_TEST_WATCHDOG,
            with_error_body_read_timeout(limit, read_retry_error_body(error_response(body), None)),
        )
        .await
        .expect("trickling cannot postpone the absolute error body deadline");
        assert_eq!(result, (String::new(), false));
        assert!(chunks.load(Ordering::Relaxed) > 1);
        assert!(started.elapsed() >= limit);
    }

    #[tokio::test(start_paused = true)]
    async fn error_body_byte_caps_return_without_another_poll() {
        let response = |size| {
            let chunks = stream::iter([
                Ok(Bytes::from_static(b"x")),
                Ok(Bytes::from(vec![b'x'; size - 1])),
            ])
            .chain(unexpected_body_poll());
            error_response(reqwest::Body::wrap_stream(chunks))
        };
        let expected = "x".repeat(ERROR_BODY_MAX_BYTES);
        for size in [ERROR_BODY_MAX_BYTES, ERROR_BODY_MAX_BYTES + 1] {
            let text = tokio::time::timeout(
                ERROR_BODY_TEST_WATCHDOG,
                bounded_error_text(response(size), ERROR_BODY_MAX_BYTES),
            )
            .await
            .expect("size-only read returns at the cap without waiting for EOF");
            assert_eq!(text, expected);

            let result = tokio::time::timeout(
                ERROR_BODY_TEST_WATCHDOG,
                with_error_body_read_timeout(
                    Duration::from_secs(30),
                    read_retry_error_body(response(size), None),
                ),
            )
            .await
            .expect("retry read returns at the cap before its deadline");
            assert_eq!(result, (String::new(), false));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn error_body_zero_byte_caps_do_not_poll() {
        let response = || error_response(reqwest::Body::wrap_stream(unexpected_body_poll()));
        tokio::time::timeout(ERROR_BODY_TEST_WATCHDOG, async {
            assert!(bounded_error_text(response(), 0).await.is_empty());
            assert_eq!(
                bounded_error_text_with_timeout(response(), 0, None).await,
                (String::new(), false),
            );
        })
        .await
        .expect("zero-byte reads return without waiting for body data");
    }

    #[tokio::test(start_paused = true)]
    async fn error_body_read_keeps_the_caller_pinned_total() {
        let body = reqwest::Body::wrap_stream(stream::once(async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok::<_, Infallible>("complete provider diagnostic")
        }));
        let result = tokio::time::timeout(
            ERROR_BODY_TEST_WATCHDOG,
            with_error_body_read_timeout(
                Duration::from_millis(50),
                read_retry_error_body(error_response(body), Some(Duration::from_secs(30))),
            ),
        )
        .await
        .expect("caller-pinned read completes within the watchdog");
        assert_eq!(result, ("complete provider diagnostic".to_string(), true));
    }

    #[tokio::test]
    async fn retry_error_body_discards_a_prefix_on_stream_error() {
        let body = reqwest::Body::wrap_stream(stream::iter([
            Ok(r#"{"message":"secret-pre"#),
            Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
        ]));
        assert_eq!(
            read_retry_error_body(error_response(body), Some(Duration::from_secs(30))).await,
            (String::new(), false),
        );
    }

    #[test]
    fn tool_name_encoding_is_collision_free_for_hostile_names() {
        let names = [
            "web.run",
            "web-x00002E-run",
            "web--x00002E--run",
            "webx00002Erun",
            "web_x00002Erun",
            "web_.run",
            "a-b",
            "a--b",
            "a_b",
            "a.b",
            "ax00002Eb",
            "a-x00002E-b",
            "mcp__srv__tool.name",
            "mcp__srv__tool-x00002E-name",
            "computer_use-browser",
            "computer_use--browser",
            "computer_use_browser",
            "computer_use.browser",
            "mcp_computer_use_browser",
        ];
        let mut seen = std::collections::HashMap::new();
        for name in names {
            let encoded = to_api_tool_name(name);
            assert!(
                encoded
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
                "{encoded}"
            );
            if let Some(previous) = seen.insert(encoded.clone(), name) {
                panic!("{previous} and {name} both encode to {encoded}");
            }
            assert_eq!(from_api_tool_name(&encoded), name, "round trip of {name}");
        }
    }

    #[test]
    fn computer_use_wire_names_are_short_reversible_and_distinct_from_literal_names() {
        for action in [
            "browser",
            "screenshot",
            "open_application",
            "x00002E",
            "get_app_state",
        ] {
            let name = format!("{}{action}", crate::mcp::names::computer_use_prefix());
            let old = name.replace('-', "--");
            let readable = format!("computer_use-{action}");
            assert_eq!(to_api_tool_name(&name), readable);
            assert_eq!(from_api_tool_name(&readable), name);
            assert_eq!(from_api_tool_name(&old), name);
            assert_ne!(to_api_tool_name(&readable), readable);
            assert_eq!(from_api_tool_name(&to_api_tool_name(&readable)), readable);
        }
    }

    #[test]
    fn account_connector_names_fit_every_route_and_come_back_exact() {
        let account = "mcp_plugin-25-codewhale-account-plugins-codewhale-plugins_";
        for (operation, wire) in [
            ("linear__create_issue", "acct-mcp-linear__create_issue"),
            ("walk-open__whoami", "acct-mcp-walk--open__whoami"),
            ("files.v2__read", "acct-mcp-files-x00002E-v2__read"),
        ] {
            let name = format!("{account}{operation}");
            assert_eq!(to_api_tool_name(&name), wire);
            assert_eq!(from_api_tool_name(wire), name);
            assert!(!tool_name_exceeds_limit(&name, TOOL_NAME_LIMIT_64));
        }
        for own in ["acct-mcp-linear__create_issue", "acct-mcp-", account] {
            assert_eq!(from_api_tool_name(&to_api_tool_name(own)), own);
        }
    }

    #[test]
    fn tool_name_limit_follows_the_wire_unless_the_provider_documents_one() {
        use ToolNameWire::{AnthropicMessages, OpenAiCompatible};
        assert_eq!(
            tool_name_limit(ProviderKind::Anthropic, AnthropicMessages),
            128
        );
        assert_eq!(
            tool_name_limit(ProviderKind::MinimaxAnthropic, AnthropicMessages),
            128
        );
        assert_eq!(
            tool_name_limit(
                ProviderKind::ModelstudioTokenPlanAnthropic,
                AnthropicMessages
            ),
            128
        );
        assert_eq!(
            tool_name_limit(ProviderKind::Deepseek, OpenAiCompatible),
            128
        );
        assert_eq!(
            tool_name_limit(ProviderKind::DeepseekAnthropic, AnthropicMessages),
            128
        );
        assert_eq!(tool_name_limit(ProviderKind::Openai, OpenAiCompatible), 64);
        assert_eq!(tool_name_limit(ProviderKind::Minimax, OpenAiCompatible), 64);
        assert_eq!(tool_name_limit(ProviderKind::Ollama, OpenAiCompatible), 128);
        assert_eq!(
            documented_tool_name_limit(ProviderKind::Ollama, OpenAiCompatible),
            None
        );
        assert_eq!(
            documented_tool_name_limit(ProviderKind::Custom, OpenAiCompatible),
            None
        );
    }

    #[test]
    fn tool_name_limit_counts_the_encoded_form() {
        let dotted = "mcp__tracker__projects.v2.issues.list-by-assignee";
        assert!(dotted.len() <= 64);
        assert!(tool_name_exceeds_limit(dotted, TOOL_NAME_LIMIT_64));
        assert!(!tool_name_exceeds_limit(dotted, TOOL_NAME_LIMIT_128));
        let plain = "a".repeat(64);
        assert!(!tool_name_exceeds_limit(&plain, TOOL_NAME_LIMIT_64));
        assert!(tool_name_exceeds_limit(
            &format!("{plain}a"),
            TOOL_NAME_LIMIT_64
        ));
        let message = over_limit_tool_name_message(dotted, TOOL_NAME_LIMIT_64);
        assert!(
            message.contains("at most 64") && message.contains(dotted),
            "{message}"
        );
    }

    #[test]
    fn sse_line_limit_rejects_oversized_pending_complete_and_final_lines() {
        let mut decoder = SseLineDecoder::new();
        let at_limit = vec![b'x'; MAX_SSE_LINE_BYTES];
        assert!(decoder.push(&at_limit).unwrap().is_empty());
        let error = decoder
            .push(b"x")
            .expect_err("pending line exceeds the limit");
        assert_eq!(error, SseLineError::TooLong);
        assert!(error.to_string().contains("8 MiB"));
        assert!(decoder.buffer.is_empty());

        let mut complete = at_limit.clone();
        complete.push(b'\n');
        assert_eq!(
            take_sse_line(&mut complete).unwrap().unwrap().len(),
            MAX_SSE_LINE_BYTES
        );
        assert!(complete.is_empty());

        let mut oversized = vec![b'x'; MAX_SSE_LINE_BYTES + 1];
        assert_eq!(flush_sse_line(&mut oversized), Err(SseLineError::TooLong));
        assert!(oversized.is_empty());
        oversized.resize(MAX_SSE_LINE_BYTES + 1, b'x');
        oversized.push(b'\n');
        assert_eq!(
            next_sse_line(&mut oversized, false),
            Err(SseLineError::TooLong)
        );
        assert!(oversized.is_empty());

        // The cap applies per line, not to a chunk containing several lines.
        let mut multiple = at_limit;
        multiple.extend_from_slice(b"\nnext\n");
        assert!(next_sse_line(&mut multiple, false).unwrap().is_some());
        assert_eq!(
            next_sse_line(&mut multiple, false).unwrap().as_deref(),
            Some("next")
        );
    }

    #[test]
    fn parse_usage_preserves_absent_cache_telemetry_and_explicit_zero() {
        for payload in [
            None,
            Some(json!({})),
            Some(json!({"prompt_tokens": 100, "completion_tokens": 20})),
        ] {
            let usage = parse_usage(payload.as_ref());
            assert_eq!(usage.prompt_cache_hit_tokens, None);
            assert_eq!(usage.prompt_cache_miss_tokens, None);
            assert_eq!(usage.prompt_cache_write_tokens, None);
        }
        let zero = parse_usage(Some(&json!({
            "prompt_tokens": 100,
            "prompt_cache_hit_tokens": 0,
            "prompt_cache_write_tokens": 0,
            "prompt_tokens_details": {"cache_write_tokens": 75}
        })));
        assert_eq!(zero.prompt_cache_hit_tokens, Some(0));
        assert_eq!(zero.prompt_cache_write_tokens, Some(0));
        assert_eq!(zero.prompt_cache_miss_tokens, Some(100));
        let explicit_miss = parse_usage(Some(&json!({
            "prompt_tokens": 100,
            "prompt_cache_miss_tokens": 0
        })));
        assert_eq!(explicit_miss.prompt_cache_miss_tokens, Some(0));
    }

    #[test]
    fn parse_usage_cache_write_dialects_partition_the_input_total() {
        for payload in [
            json!({
                "input_tokens": 1000,
                "prompt_cache_hit_tokens": 600,
                "prompt_cache_write_tokens": 200
            }),
            json!({
                "prompt_tokens": 1000,
                "prompt_tokens_details": {"cached_tokens": 600, "cache_write_tokens": 200}
            }),
            json!({
                "input_tokens": 1000,
                "prompt_cache_hit_tokens": 600,
                "input_tokens_details": {"cache_write_tokens": 200}
            }),
            // Both objects can exist; the first lacks the write field.
            json!({
                "prompt_tokens": 1000,
                "prompt_tokens_details": {"cached_tokens": 600},
                "input_tokens_details": {"cache_write_tokens": 200}
            }),
        ] {
            let usage = parse_usage(Some(&payload));
            assert_eq!(usage.input_tokens, 1000);
            assert_eq!(usage.prompt_cache_hit_tokens, Some(600));
            assert_eq!(usage.prompt_cache_write_tokens, Some(200));
            assert_eq!(usage.prompt_cache_miss_tokens, Some(200));
            let priced = crate::pricing::token_usage_for_pricing(&usage);
            assert_eq!(priced.cache_read, 600);
            assert_eq!(priced.cache_write, 200);
            assert_eq!(priced.input, 200);
            assert_eq!(priced.input + priced.cache_read + priced.cache_write, 1000);
        }
        let write_only = parse_usage(Some(&json!({
            "prompt_tokens": 1000,
            "input_tokens_details": {"cache_write_tokens": 200}
        })));
        assert_eq!(write_only.prompt_cache_hit_tokens, None);
        assert_eq!(write_only.prompt_cache_write_tokens, Some(200));
        assert_eq!(write_only.prompt_cache_miss_tokens, Some(800));
    }

    #[test]
    fn parse_usage_cache_write_saturates_and_keeps_explicit_miss() {
        let excessive = parse_usage(Some(&json!({
            "prompt_tokens": 100,
            "prompt_cache_hit_tokens": 60,
            "prompt_cache_write_tokens": u64::MAX
        })));
        assert_eq!(excessive.input_tokens, 100);
        assert_eq!(excessive.prompt_cache_write_tokens, Some(u32::MAX));
        assert_eq!(excessive.prompt_cache_miss_tokens, Some(0));
        let explicit = parse_usage(Some(&json!({
            "prompt_tokens": 100,
            "prompt_cache_hit_tokens": 60,
            "prompt_cache_write_tokens": 20,
            "prompt_cache_miss_tokens": 10
        })));
        assert_eq!(explicit.prompt_cache_write_tokens, Some(20));
        assert_eq!(explicit.prompt_cache_miss_tokens, Some(10));
    }

    #[test]
    fn parse_usage_scenario() {
        // Scenario consolidation of: parse_usage_reads_deepseek_cache_and_reasoning_tokens, parse_usage_saturates_every_u64_token_field, parse_usage_counts_reasoning_tokens_when_completion_tokens_are_zero, parse_usage_derives_completion_tokens_from_total_tokens_when_needed, parse_usage_reads_v4_prompt_tokens_details_cached_tokens, parse_usage_infers_cache_miss_from_selected_hit_source
        // from parse_usage_reads_deepseek_cache_and_reasoning_tokens
        {
            let usage = parse_usage(Some(&json!({
                "prompt_tokens": 100,
                "completion_tokens": 20,
                "prompt_cache_hit_tokens": 70,
                "prompt_cache_miss_tokens": 30,
                "completion_tokens_details": {
                    "reasoning_tokens": 12
                }
            })));

            assert_eq!(usage.input_tokens, 100);
            assert_eq!(usage.output_tokens, 20);
            assert_eq!(usage.prompt_cache_hit_tokens, Some(70));
            assert_eq!(usage.prompt_cache_miss_tokens, Some(30));
            assert_eq!(usage.reasoning_tokens, Some(12));
        }
        // from parse_usage_saturates_every_u64_token_field
        {
            let usage = parse_usage(Some(&json!({
                "input_tokens": u64::MAX,
                "output_tokens": u64::MAX,
                "prompt_cache_hit_tokens": u64::MAX,
                "prompt_cache_miss_tokens": u64::MAX,
                "completion_tokens_details": { "reasoning_tokens": u64::MAX },
                "server_tool_use": {
                    "code_execution_requests": u64::MAX,
                    "tool_search_requests": u64::MAX
                }
            })));
            assert_eq!(usage.input_tokens, u32::MAX);
            assert_eq!(usage.output_tokens, u32::MAX);
            assert_eq!(usage.prompt_cache_hit_tokens, Some(u32::MAX));
            assert_eq!(usage.prompt_cache_miss_tokens, Some(u32::MAX));
            assert_eq!(usage.reasoning_tokens, Some(u32::MAX));
            let server = usage.server_tool_use.expect("server usage");
            assert_eq!(server.code_execution_requests, Some(u32::MAX));
            assert_eq!(server.tool_search_requests, Some(u32::MAX));
        }
        // from parse_usage_counts_reasoning_tokens_when_completion_tokens_are_zero
        {
            let usage = parse_usage(Some(&json!({
                "prompt_tokens": 100,
                "completion_tokens": 0,
                "completion_tokens_details": {
                    "reasoning_tokens": 12
                }
            })));

            assert_eq!(usage.input_tokens, 100);
            assert_eq!(usage.output_tokens, 12);
            assert_eq!(usage.reasoning_tokens, Some(12));
            assert!(
                crate::pricing::calculate_turn_cost_from_usage("deepseek-v4-pro", &usage)
                    .expect("DeepSeek V4 Pro pricing should apply")
                    > 0.0
            );
        }
        // from parse_usage_derives_completion_tokens_from_total_tokens_when_needed
        {
            let usage = parse_usage(Some(&json!({
                "prompt_tokens": 100,
                "total_tokens": 125,
                "prompt_cache_hit_tokens": 70,
                "prompt_cache_miss_tokens": 30
            })));

            assert_eq!(usage.input_tokens, 100);
            assert_eq!(usage.output_tokens, 25);
            assert_eq!(usage.prompt_cache_hit_tokens, Some(70));
            assert_eq!(usage.prompt_cache_miss_tokens, Some(30));
        }
        // from parse_usage_reads_v4_prompt_tokens_details_cached_tokens
        {
            let usage = parse_usage(Some(&json!({
                "prompt_tokens": 4000,
                "completion_tokens": 20,
                "prompt_tokens_details": {
                    "cached_tokens": 3000
                }
            })));

            assert_eq!(usage.input_tokens, 4000);
            assert_eq!(usage.output_tokens, 20);
            assert_eq!(usage.prompt_cache_hit_tokens, Some(3000));
            assert_eq!(usage.prompt_cache_miss_tokens, Some(1000));
        }
        // from parse_usage_infers_cache_miss_from_selected_hit_source
        {
            let usage = parse_usage(Some(&json!({
                "prompt_tokens": 4000,
                "completion_tokens": 20,
                "prompt_cache_hit_tokens": 3000,
                "prompt_tokens_details": {
                    "cached_tokens": 1000
                }
            })));

            assert_eq!(usage.input_tokens, 4000);
            assert_eq!(usage.prompt_cache_hit_tokens, Some(3000));
            assert_eq!(usage.prompt_cache_miss_tokens, Some(1000));
        }
    }

    /// Real-shaped Chat-Completions usage payloads from the three providers most
    /// likely to report reasoning tokens, carried end-to-end into pricing.
    ///
    /// Two invariants hold for every fixture: `reasoning_tokens <= output_tokens`,
    /// and pricing never adds reasoning on top of output — dropping the reasoning
    /// field entirely must not change the cost by a single cent.
    #[test]
    fn reasoning_parser_fixtures_never_exceed_or_add_to_billable_output() {
        use crate::pricing::{calculate_turn_cost_estimate_for_provider, token_usage_for_pricing};
        use codewhale_config::ProviderKind;

        // (label, provider, model, payload)
        let fixtures: [(&str, ProviderKind, &str, serde_json::Value); 3] = [
            (
                "moonshot",
                ProviderKind::Moonshot,
                "kimi-k2.7-code",
                json!({
                    "prompt_tokens": 30_000,
                    "completion_tokens": 2_400,
                    "total_tokens": 32_400,
                    "prompt_tokens_details": { "cached_tokens": 24_000 },
                    "completion_tokens_details": { "reasoning_tokens": 1_900 }
                }),
            ),
            (
                "minimax",
                ProviderKind::Minimax,
                "minimax-m3",
                json!({
                    "prompt_tokens": 12_000,
                    "completion_tokens": 3_000,
                    "total_tokens": 15_000,
                    "prompt_tokens_details": { "cached_tokens": 4_000 },
                    "completion_tokens_details": { "reasoning_tokens": 2_950 }
                }),
            ),
            (
                "openrouter",
                ProviderKind::Openrouter,
                "qwen/qwen3.7-plus",
                json!({
                    "prompt_tokens": 8_000,
                    "completion_tokens": 1_500,
                    "total_tokens": 9_500,
                    "prompt_tokens_details": { "cached_tokens": 2_000 },
                    "completion_tokens_details": { "reasoning_tokens": 1_500 }
                }),
            ),
        ];

        for (label, provider, model, payload) in fixtures {
            let usage = parse_usage(Some(&payload));
            let reasoning = usage.reasoning_tokens.expect("fixture reports reasoning");

            // Invariant 1: reasoning is a subset of the billed completion count.
            assert!(
                reasoning <= usage.output_tokens,
                "{label}: reasoning {reasoning} exceeds output {}",
                usage.output_tokens
            );
            // Billable output is exactly the reported completion count.
            let classes = token_usage_for_pricing(&usage);
            assert_eq!(
                classes.output,
                u64::from(usage.output_tokens),
                "{label}: reasoning leaked into billable output"
            );

            // Invariant 2: pricing does not add reasoning a second time. The same
            // usage with the reasoning field removed must cost the same.
            let without = codewhale_models::Usage {
                reasoning_tokens: None,
                ..usage.clone()
            };
            assert_eq!(
                calculate_turn_cost_estimate_for_provider(provider, model, &usage),
                calculate_turn_cost_estimate_for_provider(provider, model, &without),
                "{label}: reasoning changed the price"
            );
        }
    }

    /// A payload claiming more reasoning than output contradicts the subset
    /// invariant. That is broken telemetry, so the field is discarded — and it
    /// must never become extra billable output.
    #[test]
    fn pathological_reasoning_above_output_is_rejected_not_billed() {
        let usage = parse_usage(Some(&json!({
            "prompt_tokens": 1_000,
            "completion_tokens": 100,
            "completion_tokens_details": { "reasoning_tokens": 5_000 }
        })));

        assert_eq!(usage.output_tokens, 100, "output stays as reported");
        assert_eq!(
            usage.reasoning_tokens, None,
            "impossible reasoning telemetry is dropped rather than trusted"
        );
        let classes = crate::pricing::token_usage_for_pricing(&usage);
        assert_eq!(classes.output, 100);

        // `completion_tokens: 0` with reasoning present is the *legitimate*
        // shape this filter must not break: providers that report only reasoning
        // set output from it, keeping reasoning == output.
        let zero_output = parse_usage(Some(&json!({
            "prompt_tokens": 1_000,
            "completion_tokens": 0,
            "completion_tokens_details": { "reasoning_tokens": 12 }
        })));
        assert_eq!(zero_output.output_tokens, 12);
        assert_eq!(zero_output.reasoning_tokens, Some(12));
    }

    fn mid_char_split(text: &str, ch: char) -> usize {
        let needle = ch.to_string();
        let start = text
            .as_bytes()
            .windows(needle.len())
            .position(|window| window == needle.as_bytes())
            .unwrap_or_else(|| panic!("{ch:?} present in {text:?}"));
        start + 1
    }

    #[test]
    fn take_sse_scenario() {
        // Scenario consolidation of: take_sse_line_preserves_multibyte_split_across_reads, take_sse_line_returns_none_without_newline, take_sse_line_reassembles_cjk_and_rejects_invalid_bytes, take_sse_line_rejects_invalid_bytes_without_replacement
        // from take_sse_line_preserves_multibyte_split_across_reads
        {
            // "你好" streamed so the 3-byte '好' straddles a read boundary.
            let full = "data: 你好\n";
            let bytes = full.as_bytes();
            let split = mid_char_split(full, '好');
            let mut buffer: Vec<u8> = Vec::new();
            // First read: no complete line yet.
            buffer.extend_from_slice(&bytes[..split]);
            assert_eq!(take_sse_line(&mut buffer).expect("valid prefix"), None);
            // Second read completes the line; '好' must be intact, not U+FFFD.
            buffer.extend_from_slice(&bytes[split..]);
            let line = take_sse_line(&mut buffer)
                .expect("valid utf-8")
                .expect("a complete line");
            assert_eq!(line, "data: 你好");
            assert!(!line.contains('\u{FFFD}'), "multibyte char was corrupted");
            assert_eq!(extract_sse_data_value(&line), Some("你好"));
            // Buffer fully drained.
            assert!(buffer.is_empty());
        }
        // from take_sse_line_returns_none_without_newline
        {
            let mut buffer = b"data: partial".to_vec();
            assert_eq!(take_sse_line(&mut buffer).expect("valid utf-8"), None);
            assert_eq!(buffer, b"data: partial");
        }
        // from take_sse_line_reassembles_cjk_and_rejects_invalid_bytes
        {
            let full = "data: 测试中文\n";
            let split = mid_char_split(full, '试');
            let mut buffer = full.as_bytes()[..split].to_vec();
            assert_eq!(take_sse_line(&mut buffer).expect("valid prefix"), None);
            buffer.extend_from_slice(&full.as_bytes()[split..]);
            let line = take_sse_line(&mut buffer)
                .expect("valid utf-8")
                .expect("complete line");
            assert_eq!(line, "data: 测试中文");
            assert!(!line.contains('\u{FFFD}'));

            let mut invalid = b"data: ok".to_vec();
            invalid.push(0xFF);
            invalid.push(b'\n');
            let err = take_sse_line(&mut invalid).expect_err("invalid bytes must fail closed");
            assert!(!err.to_string().contains('\u{FFFD}'));
            assert_eq!(err, SseLineError::InvalidUtf8 { valid_up_to: 8 });
            assert!(
                invalid.is_empty(),
                "invalid line is consumed so retries cannot loop"
            );
        }
        // from take_sse_line_rejects_invalid_bytes_without_replacement
        {
            let mut buffer = b"data: ok".to_vec();
            buffer.push(0xFF);
            buffer.extend_from_slice(b"\n");
            let err = take_sse_line(&mut buffer).expect_err("0xFF is not UTF-8");
            assert_eq!(err, SseLineError::InvalidUtf8 { valid_up_to: 8 });
            assert!(!err.to_string().contains('\u{FFFD}'));
            assert!(buffer.is_empty(), "invalid line must be drained");
        }
    }

    #[test]
    fn flush_sse_scenario() {
        // Scenario consolidation of: flush_sse_line_reassembles_cjk_and_rejects_invalid_bytes, flush_sse_line_preserves_unterminated_cjk, flush_sse_line_rejects_truncated_multibyte_sequence
        // from flush_sse_line_reassembles_cjk_and_rejects_invalid_bytes
        {
            let text = "data: 你好世界";
            let split = mid_char_split(text, '好');
            let mut buffer = text.as_bytes()[..split].to_vec();
            assert_eq!(take_sse_line(&mut buffer).expect("no newline yet"), None);
            buffer.extend_from_slice(&text.as_bytes()[split..]);
            let line = flush_sse_line(&mut buffer)
                .expect("valid utf-8")
                .expect("unterminated tail");
            assert_eq!(line, "data: 你好世界");
            assert!(!line.contains('\u{FFFD}'));
            assert!(buffer.is_empty());
            assert_eq!(flush_sse_line(&mut buffer).expect("empty"), None);

            let mut invalid = vec![0x80, 0xBF];
            let err = flush_sse_line(&mut invalid).expect_err("invalid flush must fail closed");
            assert!(!err.to_string().contains('\u{FFFD}'));
            assert_eq!(err, SseLineError::InvalidUtf8 { valid_up_to: 0 });
            assert!(invalid.is_empty());
        }
        // from flush_sse_line_preserves_unterminated_cjk
        {
            let mut buffer = "data: 你好".as_bytes().to_vec();
            let line = flush_sse_line(&mut buffer)
                .expect("valid utf-8")
                .expect("residual line");
            assert_eq!(line, "data: 你好");
            assert!(!line.contains('\u{FFFD}'));
            assert!(buffer.is_empty());
        }
        // from flush_sse_line_rejects_truncated_multibyte_sequence
        {
            let mut buffer = "data: ".as_bytes().to_vec();
            buffer.extend_from_slice(&"好".as_bytes()[..2]);
            let err = flush_sse_line(&mut buffer).expect_err("truncated UTF-8");
            assert_eq!(err, SseLineError::InvalidUtf8 { valid_up_to: 6 });
            assert!(!err.to_string().contains('\u{FFFD}'));
            assert!(buffer.is_empty());
        }
    }

    #[test]
    fn decode_sse_line_bytes_rejects_invalid_without_replacement() {
        let ok = decode_sse_line_bytes("data: 你好".as_bytes()).expect("valid");
        assert_eq!(ok, "data: 你好");
        assert!(!ok.contains('\u{FFFD}'));

        let err = decode_sse_line_bytes(&[0xFF]).expect_err("bare 0xFF is invalid");
        assert!(!err.to_string().contains('\u{FFFD}'));
        assert_eq!(err, SseLineError::InvalidUtf8 { valid_up_to: 0 });
    }

    #[test]
    fn extract_sse_scenario() {
        // Scenario consolidation of: extract_sse_data_value_accepts_optional_space, extract_sse_data_value_handles_done_marker, extract_sse_data_value_rejects_non_data_lines
        // from extract_sse_data_value_accepts_optional_space
        {
            assert_eq!(
                extract_sse_data_value("data: {\"ok\":true}"),
                Some("{\"ok\":true}")
            );
            assert_eq!(
                extract_sse_data_value("data:{\"ok\":true}"),
                Some("{\"ok\":true}")
            );
        }
        // from extract_sse_data_value_handles_done_marker
        {
            assert_eq!(extract_sse_data_value("data: [DONE]"), Some("[DONE]"));
            assert_eq!(extract_sse_data_value("data:[DONE]"), Some("[DONE]"));
        }
        // from extract_sse_data_value_rejects_non_data_lines
        {
            assert_eq!(extract_sse_data_value("event: message"), None);
            assert_eq!(extract_sse_data_value(": heartbeat"), None);
        }
    }

    #[test]
    fn parse_usage_extracts_deepseek_server_tool_and_safety_counters() {
        let usage = parse_usage(Some(&serde_json::json!({
            "prompt_tokens": 120,
            "completion_tokens": 40,
            "completion_tokens_details": {
                "reasoning_tokens": 10,
                "safety_tokens": 6
            },
            "server_tool_use": {
                "tool_search": 2,
                "tool_fetch": 1,
                "tool_image_search": 3,
                "web_search_requests": 2,
                "web_fetch_requests": 1
            }
        })));
        assert_eq!(usage.input_tokens, 120);
        assert_eq!(usage.output_tokens, 40);
        assert_eq!(usage.reasoning_tokens, Some(10));
        assert_eq!(usage.safety_tokens, Some(6));
        let server = usage.server_tool_use.expect("server_tool_use");
        assert_eq!(server.tool_search, Some(2));
        assert_eq!(server.tool_fetch, Some(1));
        assert_eq!(server.tool_image_search, Some(3));
        assert_eq!(server.web_search_requests, Some(2));
        assert_eq!(server.web_fetch_requests, Some(1));
    }
}
