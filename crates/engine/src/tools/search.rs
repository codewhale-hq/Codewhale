//! Search tools: `grep_files` for code search
//!
//! These tools provide powerful code search capabilities within the workspace,
//! similar to ripgrep/grep functionality.

use super::credential_paths::CredentialPaths;
use super::file::{SEARCH_CONTENT_ALIASES, SEARCH_CONTENT_PARAMS};
use super::spec::{
    ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec, optional_bool, optional_str,
    optional_u64, required_str,
};
use async_trait::async_trait;
use codewhale_tools::param_alias::{PATH_ALIASES, apply_param_aliases};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Maximum number of results to return to avoid overwhelming output
const MAX_RESULTS: usize = 100;
const MAX_RESULTS_LIMIT: usize = 1_000;

/// Maximum file size to search (skip large binaries)
const MAX_FILE_SIZE: u64 = 10 * 1024 * 1024; // 10MB

/// Hard cap on a single grep_files run. The directory walk plus per-file regex
/// is synchronous blocking work; without this it can run for minutes on a large
/// tree. Mirrors the file_search tool so both blocking searches behave the same.
const GREP_FILES_TIMEOUT: Duration = Duration::from_secs(30);
const GREP_FILES_BUDGET: Duration = GREP_FILES_TIMEOUT.saturating_sub(Duration::from_secs(5));

const GREP_LINE_MAX_BYTES: usize = 800;

/// Result of a grep match
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepMatch {
    pub file: String,
    pub line_number: usize,
    pub line: String,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GrepMode {
    Matches,
    FilesOnly,
    Count,
}

#[derive(Debug, Clone, Serialize)]
struct GrepFileCount {
    file: String,
    count: usize,
}

fn default_exclude_patterns() -> Vec<String> {
    vec![
        "node_modules".to_string(),
        "node_modules/*".to_string(),
        ".git".to_string(),
        ".git/*".to_string(),
        "target".to_string(),
        "target/*".to_string(),
        "*.min.js".to_string(),
        "*.min.css".to_string(),
        "dist".to_string(),
        "dist/*".to_string(),
        "build".to_string(),
        "build/*".to_string(),
        "__pycache__".to_string(),
        "__pycache__/*".to_string(),
        ".venv".to_string(),
        ".venv/*".to_string(),
        "venv".to_string(),
        "venv/*".to_string(),
    ]
}

fn parse_grep_mode(input: &Value) -> Result<GrepMode, ToolError> {
    match optional_str(input, "mode")? {
        None | Some("matches") => Ok(GrepMode::Matches),
        Some("files_only") => Ok(GrepMode::FilesOnly),
        Some("count") => Ok(GrepMode::Count),
        Some(other) => Err(ToolError::invalid_input(format!(
            "Invalid grep_files mode \"{other}\"; expected one of: \"matches\", \"files_only\", \"count\""
        ))),
    }
}

/// Tool for searching files using regex patterns
pub struct GrepFilesTool;

#[async_trait]
impl ToolSpec for GrepFilesTool {
    fn name(&self) -> &'static str {
        "grep_files"
    }

    fn model_visible(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Search for a regex pattern in workspace files. The pure-Rust search skips common non-code directories by default (additional exclude globs append unless replace_default_excludes=true). Supports mode=\"matches\" (default, 0 context lines unless context_lines is set), \"files_only\", and \"count\"."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regular expression pattern to search for"
                },
                "path": {
                    "type": "string",
                    "description": "Directory or file to search (relative to workspace, default: .)"
                },
                "include": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Glob patterns for files to include (e.g., ['*.rs', '*.ts'])"
                },
                "exclude": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Extra exclusion globs appended to defaults (unless replace_default_excludes=true)."
                },
                "replace_default_excludes": {
                    "type": "boolean",
                    "description": "If true, exclude replaces the default non-code directory exclusions instead of appending (default: false)."
                },
                "mode": {
                    "type": "string",
                    "enum": ["matches", "files_only", "count"],
                    "description": "Output mode: \"matches\" (default, matching lines), \"files_only\" (unique matching file paths), or \"count\" (per-file match counts)."
                },
                "context_lines": {
                    "type": "integer",
                    "description": "Context lines before and after each match (default: 0)."
                },
                "case_insensitive": {
                    "type": "boolean",
                    "description": "Whether to perform case-insensitive matching (default: false)"
                },
                "max_results": {
                    "type": "integer",
                    "maximum": MAX_RESULTS_LIMIT,
                    "description": "Max matches (or files in files_only/count) to return (default: 100, max: 1000)."
                }
            },
            "required": ["pattern"]
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly, ToolCapability::Sandboxable]
    }

    fn supports_parallel(&self) -> bool {
        true
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        self.search_until(input, context, |elapsed| elapsed >= GREP_FILES_BUDGET)
            .await
    }
}

impl GrepFilesTool {
    async fn search_until<F>(
        &self,
        input: Value,
        context: &ToolContext,
        out_of_time: F,
    ) -> Result<ToolResult, ToolError>
    where
        F: Fn(Duration) -> bool + Send + 'static,
    {
        let mut input = input;
        apply_param_aliases(&mut input, PATH_ALIASES, "File search_content")?;
        apply_param_aliases(&mut input, SEARCH_CONTENT_ALIASES, "File search_content")?;
        SEARCH_CONTENT_PARAMS.reject_unknown(&input)?;

        let pattern_str = required_str(&input, "pattern")?;
        let path_str = optional_str(&input, "path")?.unwrap_or(".");
        let context_lines = usize::try_from(optional_u64(&input, "context_lines", 0)?)
            .unwrap_or(usize::MAX)
            .min(1000);
        let case_insensitive = optional_bool(&input, "case_insensitive", false)?;
        let replace_default_excludes = optional_bool(&input, "replace_default_excludes", false)?;
        let mode = parse_grep_mode(&input)?;
        let max_results = usize::try_from(optional_u64(&input, "max_results", MAX_RESULTS as u64)?)
            .unwrap_or(MAX_RESULTS)
            .min(MAX_RESULTS_LIMIT);

        // Parse include patterns
        let include_patterns: Vec<String> = input
            .get("include")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();

        let caller_excludes: Vec<String> = input
            .get("exclude")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let exclude_patterns = if replace_default_excludes {
            caller_excludes
        } else {
            let mut patterns = default_exclude_patterns();
            patterns.extend(caller_excludes);
            patterns
        };

        // Build regex
        let regex_pattern = if case_insensitive {
            format!("(?i){pattern_str}")
        } else {
            pattern_str.to_string()
        };

        // Model-supplied: compile through the bounded cache (length cap,
        // program/DFA size limits, invalid patterns remembered).
        let regex = codewhale_runtime::regex_cache::compile_user_regex(&regex_pattern)
            .map_err(|e| ToolError::invalid_input(format!("Invalid regex pattern: {e}")))?;

        let (search_path, workspace_canonical) =
            crate::tools::file::resolve_guarded_search_root(context, path_str, "grep_files", true)
                .await?;

        let workspace = context.workspace.clone();
        let cancel_token = context.cancel_token.clone();
        let follow_symlinks = context.follow_symlinks && !context.strict_workspace_confinement;
        let boundary = crate::tools::file::OpenedReadBoundary::from_context(
            context,
            "grep_files",
            path_str,
            workspace_canonical.clone(),
            None,
            true,
        )
        .await;

        let started = Instant::now();
        let result = run_blocking_grep(
            GREP_FILES_TIMEOUT,
            cancel_token,
            move |worker_cancel_token| {
                let cancel_token = Some(&worker_cancel_token);
                let stopped_after = Cell::new(None);
                let timed_out = || {
                    if stopped_after.get().is_none() {
                        let elapsed = started.elapsed();
                        stopped_after.set(out_of_time(elapsed).then_some(elapsed));
                    }
                    stopped_after.get().is_some()
                };
                let workspace_canonical = Some(workspace_canonical);

                let mut results: Vec<GrepMatch> = Vec::new();
                let mut matched_files: Vec<String> = Vec::new();
                let mut file_counts: Vec<GrepFileCount> = Vec::new();
                let mut files_searched = 0;
                let mut total_matches = 0;
                let mut truncated = false;
                let mut unreadable_files = 0usize;
                let mut oversized_files = 0usize;
                let mut non_text_files = 0usize;

                let skipped_dirs = visit_files(
                    &search_path,
                    &include_patterns,
                    &exclude_patterns,
                    cancel_token,
                    &timed_out,
                    follow_symlinks,
                    &mut |file_path| {
                        let budget_reached = match mode {
                            GrepMode::Matches => results.len() >= max_results,
                            GrepMode::FilesOnly => matched_files.len() >= max_results,
                            GrepMode::Count => file_counts.len() >= max_results,
                        };
                        if truncated || budget_reached {
                            truncated = true;
                            return Ok(WalkControl::Stop);
                        }
                        check_cancelled(cancel_token)?;

                        let mut file = match crate::tools::file::open_verified_search_file(
                            file_path,
                            &boundary,
                            follow_symlinks,
                        ) {
                            Ok(file) => file,
                            Err(_) => {
                                unreadable_files += 1;
                                return Ok(WalkControl::Continue);
                            }
                        };

                        if file
                            .metadata()
                            .is_ok_and(|metadata| metadata.len() > MAX_FILE_SIZE)
                        {
                            if starts_like_binary(&mut file) {
                                non_text_files += 1;
                            } else {
                                oversized_files += 1;
                            }
                            return Ok(WalkControl::Continue);
                        }

                        let relative_path = file_path
                            .strip_prefix(&workspace)
                            .ok()
                            .or_else(|| {
                                workspace_canonical
                                    .as_deref()
                                    .and_then(|canonical| file_path.strip_prefix(canonical).ok())
                            })
                            .unwrap_or(file_path)
                            .to_string_lossy()
                            .to_string();

                        match mode {
                            GrepMode::Matches => {
                                let budget = max_results.saturating_sub(results.len());
                                let (file_matches, overflowed) = match search_file_streaming(
                                    file,
                                    &relative_path,
                                    &regex,
                                    context_lines,
                                    budget,
                                    cancel_token,
                                    &timed_out,
                                )? {
                                    FileScan::Scanned {
                                        matches,
                                        overflowed,
                                    } => (matches, overflowed),
                                    FileScan::NotText => {
                                        non_text_files += 1;
                                        return Ok(WalkControl::Continue);
                                    }
                                    FileScan::Unreadable => {
                                        unreadable_files += 1;
                                        return Ok(WalkControl::Continue);
                                    }
                                };

                                files_searched += usize::from(stopped_after.get().is_none());
                                total_matches += file_matches.len();
                                results.extend(file_matches);
                                if overflowed {
                                    truncated = true;
                                    return Ok(WalkControl::Stop);
                                }
                            }
                            GrepMode::FilesOnly => {
                                let matched = match scan_file_match_count(
                                    file,
                                    &regex,
                                    true,
                                    cancel_token,
                                    &timed_out,
                                )? {
                                    FileCountScan::Scanned(count) => count > 0,
                                    FileCountScan::NotText => {
                                        non_text_files += 1;
                                        return Ok(WalkControl::Continue);
                                    }
                                    FileCountScan::Unreadable => {
                                        unreadable_files += 1;
                                        return Ok(WalkControl::Continue);
                                    }
                                };
                                files_searched += usize::from(stopped_after.get().is_none());
                                if matched {
                                    matched_files.push(relative_path);
                                }
                            }
                            GrepMode::Count => {
                                let count = match scan_file_match_count(
                                    file,
                                    &regex,
                                    false,
                                    cancel_token,
                                    &timed_out,
                                )? {
                                    FileCountScan::Scanned(count) => count,
                                    FileCountScan::NotText => {
                                        non_text_files += 1;
                                        return Ok(WalkControl::Continue);
                                    }
                                    FileCountScan::Unreadable => {
                                        unreadable_files += 1;
                                        return Ok(WalkControl::Continue);
                                    }
                                };
                                files_searched += usize::from(stopped_after.get().is_none());
                                if count > 0 {
                                    total_matches += count;
                                    file_counts.push(GrepFileCount {
                                        file: relative_path,
                                        count,
                                    });
                                }
                            }
                        }
                        Ok(WalkControl::Continue)
                    },
                )?;

                let mut output = match mode {
                    GrepMode::Matches => {
                        let matches_json: Vec<Value> = results
                            .iter()
                            .map(|item| grep_match_to_json(item, context_lines))
                            .collect();
                        json!({
                            "matches": matches_json,
                            "total_matches": total_matches,
                            "files_searched": files_searched,
                            "truncated": truncated,
                        })
                    }
                    GrepMode::FilesOnly => {
                        matched_files.sort_unstable();
                        let total_files = matched_files.len();
                        json!({
                            "files": matched_files,
                            "total_files": total_files,
                            "files_searched": files_searched,
                            "truncated": truncated,
                        })
                    }
                    GrepMode::Count => {
                        file_counts.sort_by(|a, b| {
                            b.count.cmp(&a.count).then_with(|| a.file.cmp(&b.file))
                        });
                        let total_files = file_counts.len();
                        json!({
                            "counts": file_counts,
                            "total_matches": total_matches,
                            "total_files": total_files,
                            "files_searched": files_searched,
                            "truncated": truncated,
                        })
                    }
                };
                if truncated {
                    output["max_results"] = json!(max_results);
                }
                // Anything the walk could not read (a directory, a directory
                // entry, or a file) is counted so the caller knows coverage was
                // incomplete rather than reading silence as "no matches there".
                let unreadable = skipped_dirs + unreadable_files;
                if unreadable > 0 {
                    output["unreadable_paths_skipped"] = json!(unreadable);
                }
                let named_non_text = non_text_files > 0 && search_path.is_file();
                if oversized_files + non_text_files + unreadable > 0 {
                    output["skipped"] = json!({
                        "over_10_mib": oversized_files,
                        "not_utf8": non_text_files,
                        "unreadable": unreadable,
                    });
                }
                if oversized_files + unreadable > 0 || named_non_text {
                    output["partial"] = json!(true);
                    output["coverage"] = json!(if oversized_files > 0 {
                        "Incomplete search. Files larger than 10 MiB were skipped. Use read with offset and limit to inspect a large text file, or search it with a separately approved shell command."
                    } else if named_non_text {
                        "Incomplete search. This file is not UTF-8 text, so it was not searched."
                    } else {
                        "Incomplete search. Some paths were unreadable."
                    });
                }
                Ok(match stopped_after.get() {
                    Some(elapsed) => mark_partial(output, elapsed),
                    None => output,
                })
            },
        )
        .await?;

        let metadata = (result["partial"] == true).then(|| {
            let mut metadata = json!({"partial":true});
            for key in ["stopped_after_secs", "skipped", "coverage"] {
                if let Some(value) = result.get(key) {
                    metadata[key] = value.clone();
                }
            }
            metadata
        });
        let result =
            ToolResult::json(&result).map_err(|e| ToolError::execution_failed(e.to_string()))?;
        Ok(match metadata {
            Some(metadata) => result.with_metadata(metadata),
            None => result,
        })
    }
}

fn mark_partial(mut output: Value, stopped_after: Duration) -> Value {
    let seconds = stopped_after.as_secs().max(1);
    let note = format!(
        "timed out, partial: stopped after {seconds}s before the search finished. These are the matches found so far, so an empty or short list does not mean there are no others, and every count is a lower bound. Narrow `path`, `include` or the pattern for complete results."
    );
    output["truncated"] = json!(true);
    let mut marked = json!({
        "partial": true,
        "stopped_after_secs": seconds,
        "note": note,
    });
    if let (Some(marked), Some(output)) = (marked.as_object_mut(), output.as_object_mut()) {
        marked.append(output);
    }
    marked
}

/// Run the synchronous grep walk on a blocking worker, cancellable via the
/// token and bounded by `timeout`. Mirrors `run_blocking_file_search`.
async fn run_blocking_grep<F>(
    timeout: Duration,
    cancel_token: Option<CancellationToken>,
    search: F,
) -> Result<Value, ToolError>
where
    F: FnOnce(CancellationToken) -> Result<Value, ToolError> + Send + 'static,
{
    if cancel_token
        .as_ref()
        .is_some_and(CancellationToken::is_cancelled)
    {
        return Err(grep_cancelled());
    }

    let worker_cancel_token = cancel_token
        .as_ref()
        .map(CancellationToken::child_token)
        .unwrap_or_default();
    let _worker_cancel_guard = worker_cancel_token.clone().drop_guard();
    let task = tokio::task::spawn_blocking(move || search(worker_cancel_token));
    let result = match cancel_token {
        Some(token) => {
            tokio::select! {
                biased;
                () = token.cancelled() => return Err(grep_cancelled()),
                result = tokio::time::timeout(timeout, task) => result,
            }
        }
        None => tokio::time::timeout(timeout, task).await,
    };

    let joined = result.map_err(|_| grep_timeout(timeout))?;
    joined.map_err(|err| {
        ToolError::execution_failed(format!("grep_files worker failed before completion: {err}"))
    })?
}

fn grep_cancelled() -> ToolError {
    ToolError::cancelled("grep_files cancelled before completion")
}

fn grep_timeout(timeout: Duration) -> ToolError {
    ToolError::Timeout {
        seconds: timeout.as_secs().max(1),
    }
}

fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn clip_grep_line(line: &str, focus: Option<(usize, usize)>) -> String {
    if line.len() <= GREP_LINE_MAX_BYTES {
        return line.to_string();
    }
    let (match_start, match_end) = focus.unwrap_or((0, 0));
    let match_len = match_end.saturating_sub(match_start);
    let lead = GREP_LINE_MAX_BYTES.saturating_sub(match_len) / 2;
    let start = if match_len >= GREP_LINE_MAX_BYTES {
        match_start
    } else {
        match_start
            .saturating_sub(lead)
            .min(line.len() - GREP_LINE_MAX_BYTES)
    };
    let start = floor_char_boundary(line, start);
    let end = floor_char_boundary(line, start + GREP_LINE_MAX_BYTES);
    let mut clipped = String::with_capacity(GREP_LINE_MAX_BYTES + 64);
    if start > 0 {
        clipped.push_str(&format!("[…{start} bytes] "));
    }
    clipped.push_str(&line[start..end]);
    if end < line.len() {
        clipped.push_str(&format!(" […{} bytes]", line.len() - end));
    }
    clipped
}

fn grep_match_to_json(item: &GrepMatch, context_lines: usize) -> Value {
    if context_lines == 0 {
        json!({
            "file": item.file,
            "line_number": item.line_number,
            "line": item.line,
        })
    } else if context_lines == 1 {
        json!({
            "file": item.file,
            "line_number": item.line_number,
            "line": item.line,
            "context_before": item.context_before.first().cloned().unwrap_or_default(),
            "context_after": item.context_after.first().cloned().unwrap_or_default(),
        })
    } else {
        json!(item)
    }
}

fn starts_like_binary(file: &mut fs::File) -> bool {
    let mut head = Vec::new();
    file.take(8192)
        .read_to_end(&mut head)
        .is_ok_and(|_| head.contains(&0))
}

enum FileCountScan {
    Scanned(usize),
    NotText,
    Unreadable,
}

fn scan_file_match_count(
    file: fs::File,
    regex: &Regex,
    stop_after_first: bool,
    cancel_token: Option<&CancellationToken>,
    timed_out: &dyn Fn() -> bool,
) -> Result<FileCountScan, ToolError> {
    let mut reader = std::io::BufReader::new(file);
    let mut raw: Vec<u8> = Vec::new();
    let mut count = 0usize;

    loop {
        raw.clear();
        let n = match reader.read_until(b'\n', &mut raw) {
            Ok(n) => n,
            Err(_) => return Ok(FileCountScan::Unreadable),
        };
        if n == 0 {
            break;
        }
        check_cancelled(cancel_token)?;
        if timed_out() {
            break;
        }

        let mut end = raw.len();
        if raw[..end].ends_with(b"\n") {
            end -= 1;
            if raw[..end].ends_with(b"\r") {
                end -= 1;
            }
        }
        let Ok(line) = std::str::from_utf8(&raw[..end]) else {
            return Ok(FileCountScan::NotText);
        };

        if (!stop_after_first || count == 0) && regex.is_match(line) {
            count += 1;
        }
    }

    Ok(FileCountScan::Scanned(count))
}

/// Search a single file line-by-line with a small ring buffer for
/// before-context, so file contents are never fully materialized.
///
/// Returns [`FileScan::NotText`] when the file contains invalid UTF-8
/// anywhere (the whole file must be valid before contributing any match) and
/// [`FileScan::Unreadable`] when it cannot be opened or read. At most `budget` matches are
/// recorded; the scan still runs to EOF so late invalid bytes disqualify the
/// file and pending after-context is completed. Only `timed_out` ends it
/// earlier, keeping the matches found so far. `overflowed` is true when
/// the file held at least one match beyond `budget`.
fn search_file_streaming(
    file: fs::File,
    relative_path: &str,
    regex: &Regex,
    context_lines: usize,
    budget: usize,
    cancel_token: Option<&CancellationToken>,
    timed_out: &dyn Fn() -> bool,
) -> Result<FileScan, ToolError> {
    let mut reader = std::io::BufReader::new(file);
    let mut raw: Vec<u8> = Vec::new();
    let mut before: VecDeque<String> = VecDeque::new();
    let mut matches: Vec<GrepMatch> = Vec::new();
    // Matches still waiting for after-context lines: (index into `matches`,
    // lines still needed). Entries complete in FIFO order.
    let mut pending: VecDeque<(usize, usize)> = VecDeque::new();
    let mut line_idx = 0usize;
    let mut overflowed = false;

    loop {
        raw.clear();
        let n = match reader.read_until(b'\n', &mut raw) {
            Ok(n) => n,
            Err(_) => return Ok(FileScan::Unreadable),
        };
        if n == 0 {
            break;
        }
        check_cancelled(cancel_token)?;
        if timed_out() {
            break;
        }

        // Mirror `str::lines`: strip the trailing '\n', and a '\r' only when
        // it directly precedes that '\n'.
        let mut end = raw.len();
        if raw[..end].ends_with(b"\n") {
            end -= 1;
            if raw[..end].ends_with(b"\r") {
                end -= 1;
            }
        }
        let Ok(line) = std::str::from_utf8(&raw[..end]) else {
            return Ok(FileScan::NotText);
        };

        for (idx, remaining) in &mut pending {
            matches[*idx].context_after.push(clip_grep_line(line, None));
            *remaining -= 1;
        }
        while pending
            .front()
            .is_some_and(|(_, remaining)| *remaining == 0)
        {
            pending.pop_front();
        }

        if matches.len() >= budget {
            overflowed = overflowed || regex.is_match(line);
        } else if let Some(found) = regex.find(line) {
            matches.push(GrepMatch {
                file: relative_path.to_string(),
                line_number: line_idx + 1,
                line: clip_grep_line(line, Some((found.start(), found.end()))),
                context_before: before.iter().cloned().collect(),
                context_after: Vec::new(),
            });
            if context_lines > 0 {
                pending.push_back((matches.len() - 1, context_lines));
            }
        }

        if context_lines > 0 {
            if before.len() == context_lines {
                before.pop_front();
            }
            before.push_back(clip_grep_line(line, None));
        }
        line_idx += 1;
    }

    Ok(FileScan::Scanned {
        matches,
        overflowed,
    })
}

/// Outcome of scanning one file.
enum FileScan {
    Scanned {
        matches: Vec<GrepMatch>,
        overflowed: bool,
    },
    /// Binary or not valid UTF-8: skipped on purpose.
    NotText,
    /// Could not be opened or read: skipped, and counted as incomplete coverage.
    Unreadable,
}

/// Flow control for the streaming file walk.
enum WalkControl {
    Continue,
    Stop,
}

/// Walk files matching the include/exclude patterns, invoking `visit` for
/// each one in traversal order. The walk stops early when `visit` returns
/// [`WalkControl::Stop`] or `timed_out` returns true. Returns how many
/// subdirectories (or entries) could not be read and were skipped; only an
/// unreadable `root` fails the walk.
fn visit_files(
    root: &Path,
    include_patterns: &[String],
    exclude_patterns: &[String],
    cancel_token: Option<&CancellationToken>,
    timed_out: &dyn Fn() -> bool,
    follow_symlinks: bool,
    visit: &mut dyn FnMut(&Path) -> Result<WalkControl, ToolError>,
) -> Result<usize, ToolError> {
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    let mut skipped = 0usize;
    check_cancelled(cancel_token)?;

    if root.is_file() {
        visit(root)?;
        return Ok(0);
    }

    if follow_symlinks && let Ok(canonical_root) = root.canonicalize() {
        visited_dirs.insert(canonical_root);
    }

    let credential_paths = CredentialPaths::resolve();
    visit_files_recursive(
        root,
        root,
        &credential_paths,
        include_patterns,
        exclude_patterns,
        cancel_token,
        timed_out,
        &mut visited_dirs,
        follow_symlinks,
        &mut skipped,
        visit,
    )?;
    Ok(skipped)
}

#[allow(clippy::too_many_arguments)]
fn visit_files_recursive(
    root: &Path,
    current: &Path,
    credential_paths: &CredentialPaths,
    include_patterns: &[String],
    exclude_patterns: &[String],
    cancel_token: Option<&CancellationToken>,
    timed_out: &dyn Fn() -> bool,
    visited_dirs: &mut HashSet<PathBuf>,
    follow_symlinks: bool,
    skipped: &mut usize,
    visit: &mut dyn FnMut(&Path) -> Result<WalkControl, ToolError>,
) -> Result<WalkControl, ToolError> {
    check_cancelled(cancel_token)?;

    // An unreadable subdirectory (permissions, or removed mid-walk) is
    // skipped and counted rather than discarding every match found so far.
    // The search root itself still fails loudly.
    let entries = match fs::read_dir(current) {
        Ok(entries) => entries,
        Err(e) if current != root => {
            tracing::debug!(dir = %current.display(), error = %e, "grep_files skipped an unreadable directory");
            *skipped += 1;
            return Ok(WalkControl::Continue);
        }
        Err(e) => {
            return Err(ToolError::execution_failed(format!(
                "Failed to read directory {}: {}",
                current.display(),
                e
            )));
        }
    };

    for entry in entries {
        check_cancelled(cancel_token)?;
        if timed_out() {
            return Ok(WalkControl::Stop);
        }

        let Ok(entry) = entry else {
            *skipped += 1;
            continue;
        };
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            *skipped += 1;
            continue;
        };
        if file_type.is_symlink() && !follow_symlinks {
            continue;
        }

        // Get relative path for pattern matching. Globs use `/`, so a native
        // `\` separator is normalized as file_search does; otherwise
        // `src/**` could never match `src\a.rs` on Windows.
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let relative_str = relative.to_string_lossy();
        let relative_str = if std::path::MAIN_SEPARATOR == '/' {
            relative_str
        } else {
            std::borrow::Cow::Owned(relative_str.replace(std::path::MAIN_SEPARATOR, "/"))
        };

        // Check exclusions
        if should_exclude(&relative_str, exclude_patterns) {
            continue;
        }

        // When following symlinks, resolve the target type for directories
        // and files so symlinked dirs are traversed and symlinked files are
        // included.
        let effective_type = if file_type.is_symlink() && follow_symlinks {
            match fs::metadata(&path) {
                Ok(meta) => meta.file_type(),
                Err(_) => continue,
            }
        } else {
            file_type
        };

        if effective_type.is_dir() {
            if codewhale_sandbox::read_guard::active()
                .check(&path)
                .is_err()
                || credential_paths.contains(&path)
            {
                continue;
            }
            if follow_symlinks {
                let canonical_dir = match path.canonicalize() {
                    Ok(canonical) => canonical,
                    Err(_) => continue,
                };
                if codewhale_sandbox::read_guard::active()
                    .check(&canonical_dir)
                    .is_err()
                    || credential_paths.contains(&canonical_dir)
                {
                    continue;
                }
                if !visited_dirs.insert(canonical_dir) {
                    continue;
                }
            }
            if let WalkControl::Stop = visit_files_recursive(
                root,
                &path,
                credential_paths,
                include_patterns,
                exclude_patterns,
                cancel_token,
                timed_out,
                visited_dirs,
                follow_symlinks,
                skipped,
                visit,
            )? {
                return Ok(WalkControl::Stop);
            }
        } else if effective_type.is_file() {
            // Check inclusions (if any specified)
            if !include_patterns.is_empty() && !should_include(&relative_str, include_patterns) {
                continue;
            }
            if let Err(denial) = codewhale_sandbox::read_guard::active().check(&path) {
                tracing::debug!(
                    target: "codewhale::sandbox::read_guard",
                    requested = %denial.requested.display(),
                    "sandbox read deny-list skipped a file during search"
                );
                continue;
            }
            if credential_paths.contains(&path) {
                continue;
            }
            if let WalkControl::Stop = visit(&path)? {
                return Ok(WalkControl::Stop);
            }
        }
    }

    Ok(WalkControl::Continue)
}

fn check_cancelled(cancel_token: Option<&CancellationToken>) -> Result<(), ToolError> {
    if cancel_token.is_some_and(CancellationToken::is_cancelled) {
        return Err(ToolError::cancelled("search cancelled before completion"));
    }
    Ok(())
}

/// Check if a path matches any of the exclude patterns
fn should_exclude(path: &str, patterns: &[String]) -> bool {
    for pattern in patterns {
        if matches_glob(path, pattern) {
            return true;
        }
    }
    false
}

/// Check if a path matches any of the include patterns
fn should_include(path: &str, patterns: &[String]) -> bool {
    for pattern in patterns {
        if matches_glob(path, pattern) {
            return true;
        }
    }
    false
}

const MAX_BRACE_COMBINATIONS: usize = 64;

/// Simple glob pattern matching
/// Supports: * (any chars), ** (any path), ? (single char), {a,b} (either)
pub fn matches_glob(path: &str, pattern: &str) -> bool {
    match expand_braces(pattern) {
        Some(alternatives) => alternatives
            .iter()
            .any(|alt| matches_expanded_glob(path, alt)),
        None => matches_expanded_glob(path, pattern),
    }
}

fn matches_expanded_glob(path: &str, pattern: &str) -> bool {
    if let Some(mut rest) = pattern
        .strip_prefix("**/")
        .or_else(|| pattern.strip_prefix("/**/"))
    {
        while let Some(shorter) = rest
            .strip_prefix("**/")
            .or_else(|| rest.strip_prefix("/**/"))
        {
            rest = shorter;
        }
        if let Some(matched) = matches_middle_double_star(path, rest, true) {
            return matched;
        }
        if rest.contains('/') {
            return std::iter::once(path)
                .chain(path.match_indices('/').map(|(i, _)| &path[i + 1..]))
                .any(|tail| matches_expanded_glob(tail, rest));
        }
        if rest.len() + 3 < pattern.len() {
            return matches_expanded_glob(path, &format!("**/{rest}"));
        }
    }

    if let Some(matched) = matches_middle_double_star(path, pattern, false) {
        return matched;
    }

    // Handle ** for any path
    if pattern.contains("**") {
        let parts: Vec<&str> = pattern.split("**").collect();
        if parts.len() == 2 {
            let prefix = parts[0].trim_end_matches('/');
            let suffix = parts[1].trim_start_matches('/');

            // A prefix ending in `/` names a directory: `build/**` covers
            // `build` and `build/...`, never `build.rs` or `builders/`. A
            // prefix without one (`src/test_**`) is a plain string prefix.
            let under_prefix = if parts[0].ends_with('/') {
                path == prefix || below_head(path, prefix, false).is_some()
            } else if prefix.contains(['*', '?']) {
                matches_simple_glob(path, &format!("{prefix}*"))
            } else {
                path.starts_with(prefix)
            };
            if !prefix.is_empty() && !under_prefix {
                return false;
            }
            if !suffix.is_empty() {
                if suffix.contains(['*', '?']) {
                    let filename = path.rsplit('/').next().unwrap_or(path);
                    return matches_simple_glob(filename, suffix);
                }
                return (!parts[1].starts_with('/') && path.ends_with(suffix))
                    || (parts[1].starts_with('/') && path.ends_with(parts[1]))
                    || path
                        .split('/')
                        .any(|part| matches_simple_glob(part, suffix));
            }
            return true;
        }
    }

    // Handle patterns like "*.rs" - match against filename only
    if pattern.starts_with('*') && !pattern.contains('/') {
        let filename = path.rsplit('/').next().unwrap_or(path);
        return matches_simple_glob(filename, pattern);
    }

    // Handle patterns with path components
    if pattern.contains('/') {
        return matches_simple_glob(path, pattern);
    }

    // Match against filename
    let filename = path.rsplit('/').next().unwrap_or(path);
    matches_simple_glob(filename, pattern)
}

fn matches_middle_double_star(path: &str, pattern: &str, at_any_depth: bool) -> Option<bool> {
    let (head, tail) = pattern
        .split_once("/**/")
        .or_else(|| pattern.strip_suffix("/**").map(|head| (head, "")))?;
    let wild_head = head.contains(['*', '?']);
    if !wild_head && tail.is_empty() {
        return None;
    }
    if head.is_empty() {
        let mut rest = tail;
        while let Some(shorter) = rest
            .strip_prefix("**/")
            .or_else(|| rest.strip_prefix("/**/"))
        {
            rest = shorter;
        }
        return Some(matches_expanded_glob(path, &format!("**/{rest}")));
    }
    Some(
        below_head(path, head, at_any_depth)
            .is_some_and(|below| matches_expanded_glob(below, &format!("**/{tail}"))),
    )
}

fn below_head<'a>(path: &'a str, head: &str, at_any_depth: bool) -> Option<&'a str> {
    if !head.contains(['*', '?']) {
        let below = path
            .strip_prefix(head)
            .and_then(|rest| rest.strip_prefix('/'));
        if below.is_some() || !at_any_depth {
            return below;
        }
        return path
            .split_once(&format!("/{head}/"))
            .map(|(_, below)| below);
    }
    let head: Vec<char> = head.chars().collect();
    let mut reached = vec![false; head.len() + 1];
    let mut starts_here = true;
    for (i, c) in path.char_indices() {
        reached[0] |= starts_here;
        for at in 0..head.len() {
            reached[at + 1] |= reached[at] && head[at] == '*';
        }
        if c == '/' && reached[head.len()] {
            return Some(&path[i + 1..]);
        }
        if !at_any_depth && !reached.contains(&true) {
            return None;
        }
        for at in (0..=head.len()).rev() {
            let stays = reached[at] && head.get(at) == Some(&'*');
            let advances = at > 0 && reached[at - 1] && (head[at - 1] == '?' || head[at - 1] == c);
            reached[at] = stays || advances;
        }
        starts_here = at_any_depth && c == '/';
    }
    None
}

fn expand_braces(pattern: &str) -> Option<Vec<String>> {
    if pattern.matches('{').count() > MAX_BRACE_COMBINATIONS {
        return None;
    }
    let mut leaves = Vec::new();
    if !expand_braces_into(pattern, 0, &mut leaves) || leaves.len() < 2 {
        return None;
    }
    Some(leaves)
}

fn expand_braces_into(pattern: &str, from: usize, leaves: &mut Vec<String>) -> bool {
    let Some((open, bounds, close)) = next_brace_group(pattern, from) else {
        leaves.push(pattern.to_string());
        return leaves.len() <= MAX_BRACE_COMBINATIONS;
    };
    bounds.windows(2).all(|pair| {
        let alternative = &pattern[pair[0] + 1..pair[1]];
        let expanded = format!("{}{alternative}{}", &pattern[..open], &pattern[close + 1..]);
        expand_braces_into(&expanded, open, leaves)
    })
}

fn next_brace_group(pattern: &str, from: usize) -> Option<(usize, Vec<usize>, usize)> {
    let mut search = from;
    while let Some(offset) = pattern[search..].find('{') {
        let open = search + offset;
        let mut depth = 0;
        let mut bounds = vec![open];
        let mut close = None;
        for (i, c) in pattern[open..].char_indices() {
            match c {
                '{' => depth += 1,
                ',' if depth == 1 => bounds.push(open + i),
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(open + i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close?;
        if bounds.len() > 1 {
            bounds.push(close);
            return Some((open, bounds, close));
        }
        search = open + 1;
    }
    None
}

/// Simple glob matching for single path component
fn matches_simple_glob(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    let (mut t, mut p) = (0, 0);
    let mut star = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == '?' || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => {
                let Some((star_p, star_t)) = star else {
                    return false;
                };
                p = star_p + 1;
                t = star_t + 1;
                star = Some((star_p, t));
            }
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

// === Unit Tests ===

#[cfg(test)]
mod tests;
