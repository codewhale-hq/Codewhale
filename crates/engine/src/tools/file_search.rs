//! File search tool with fuzzy matching and scoring.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use globset::{GlobBuilder, GlobMatcher, GlobSetBuilder};
use ignore::{WalkBuilder, WalkState};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::credential_paths::CredentialPaths;
use super::file::paging::{Page, name_key, shown_name};
use super::file::{SEARCH_NAME_ALIASES, SEARCH_NAME_PARAMS};
use super::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec,
    optional_bool, optional_str, optional_u64, required_str,
};
use codewhale_tools::param_alias::{PATH_ALIASES, apply_param_aliases};

const FILE_SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
const FILE_SEARCH_BUDGET: Duration = Duration::from_secs(20);
const SHALLOW_PASS_DEPTH: usize = 4;

#[derive(Debug, Default)]
struct FileSearchOutcome {
    matches: Vec<FileSearchMatch>,
    total_matches: usize,
    stopped_after: Option<Duration>,
    next_cursor: Option<String>,
}

#[derive(Debug, Clone)]
struct FileSearchMatch {
    path: String,
    score: f64,
}

pub struct FileSearchTool;

#[async_trait]
impl ToolSpec for FileSearchTool {
    fn name(&self) -> &'static str {
        "file_search"
    }

    fn model_visible(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Find files. All terms must match. Literal ranks above fuzzy. Returns files, total_matches and truncated. Honors ignore files. Skips build and dependency folders by default. Name hidden directories in path or query to include them."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Name, path, space-separated terms or glob like **/*.rs."
                },
                "path": {
                    "type": "string",
                    "description": "Workspace-relative base."
                },
                "cursor":{"type":"string","description":"Use next_cursor with unchanged inputs."},
                "limit": {
                    "type": "integer",
                    "description": "Results per page (default 20, max 200)."
                },
                "extensions": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Include these suffixes, e.g. rs or md."
                },
                "exclude": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Extra globs to skip, e.g. fixtures/**."
                },
                "replace_default_excludes": {
                    "type": "boolean",
                    "description": "Replace default exclusions with exclude (default false)."
                }
            },
            "required": ["query"]
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly, ToolCapability::Sandboxable]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        ApprovalRequirement::Auto
    }

    fn supports_parallel(&self) -> bool {
        true
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let mut input = input;
        apply_param_aliases(&mut input, PATH_ALIASES, "File search_name")?;
        apply_param_aliases(&mut input, SEARCH_NAME_ALIASES, "File search_name")?;
        SEARCH_NAME_PARAMS.reject_unknown(&input)?;

        let query = required_str(&input, "query")?.trim();
        if query.is_empty() {
            return Err(ToolError::invalid_input("query cannot be empty"));
        }

        let limit = optional_u64(&input, "limit", 20)?.clamp(1, 200) as usize;
        // S1: enumerating names inside a denied tree is a read of that tree —
        // Seatbelt's `deny file-read*` blocks readdir of denied dirs, so a
        // denied search root is refused rather than walked. The raw spelling is
        // checked before `resolve_path` (F2) so the refusal names the caller's
        // path, never a symlink target it might resolve to.
        let base_path = match optional_str(&input, "path")? {
            Some(path) if !path.trim().is_empty() => {
                super::file::resolve_guarded_search_root(context, path, "file_search", false)
                    .await?
                    .0
            }
            _ => {
                let path = context.workspace.clone();
                super::file::enforce_read_denylist(&path, "file_search")?;
                if super::file::is_codewhale_credential_path(&path) {
                    return Err(ToolError::permission_denied(
                        "file_search cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection",
                    ));
                }
                path
            }
        };

        let extensions = parse_extensions(&input);
        optional_bool(&input, "replace_default_excludes", false)?;
        let exclude_patterns = parse_exclude_patterns(&input);
        let follow_symlinks = context.follow_symlinks && !context.strict_workspace_confinement;
        let page = Page::new(&input, &base_path)?;
        let outcome = search_files_async(
            query.to_string(),
            base_path,
            context.workspace.clone(),
            extensions,
            exclude_patterns,
            limit,
            page,
            context.cancel_token.clone(),
            FILE_SEARCH_TIMEOUT,
            FILE_SEARCH_BUDGET,
            follow_symlinks,
        )
        .await?;
        file_search_result(outcome).map_err(|e| ToolError::execution_failed(e.to_string()))
    }
}

fn file_search_result(outcome: FileSearchOutcome) -> Result<ToolResult, serde_json::Error> {
    let mut undecodable = 0usize;
    let files: Vec<String> = outcome
        .matches
        .into_iter()
        .map(|m| {
            let (path, lossy) = shown_name(m.path);
            undecodable += usize::from(lossy);
            path
        })
        .collect();
    let add_name_note = |body: &mut Value| {
        if undecodable > 0 {
            body["names_not_utf8"] = json!(undecodable);
        }
    };

    let Some(stopped_after) = outcome.stopped_after else {
        let mut body = json!({
            "files": files,
            "total_matches": outcome.total_matches,
            "truncated":outcome.next_cursor.is_some(),
        });
        if let Some(cursor) = outcome.next_cursor {
            body["next_cursor"] = json!(cursor);
        }
        add_name_note(&mut body);
        return ToolResult::json(&body);
    };
    let seconds = stopped_after.as_secs().max(1);
    let note = format!(
        "partial: stopped after {seconds}s before the whole tree was searched; these are the best matches found so far. Narrow `path` or the query for complete results."
    );
    let mut body = json!({
        "files": files,
        "total_matches": outcome.total_matches,
        "truncated": true,
        "partial": true,
        "note": note,
    });
    add_name_note(&mut body);
    Ok(ToolResult::json(&body)?
        .with_metadata(json!({ "partial": true, "stopped_after_secs": seconds })))
}

#[allow(clippy::too_many_arguments)]
async fn search_files_async(
    query: String,
    base_path: PathBuf,
    workspace: PathBuf,
    extensions: Vec<String>,
    exclude_patterns: Vec<String>,
    limit: usize,
    page: Page,
    cancel_token: Option<CancellationToken>,
    timeout: Duration,
    budget: Duration,
    follow_symlinks: bool,
) -> Result<FileSearchOutcome, ToolError> {
    let workspace_canonical = tokio::fs::canonicalize(&workspace).await.ok();
    run_blocking_file_search(timeout, cancel_token, move |worker_cancel_token| {
        search_files(
            &query,
            &base_path,
            &workspace,
            workspace_canonical,
            extensions,
            exclude_patterns,
            limit,
            page,
            Some(&worker_cancel_token),
            budget,
            follow_symlinks,
        )
    })
    .await
}

async fn run_blocking_file_search<F>(
    timeout: Duration,
    cancel_token: Option<CancellationToken>,
    search: F,
) -> Result<FileSearchOutcome, ToolError>
where
    F: FnOnce(CancellationToken) -> Result<FileSearchOutcome, ToolError> + Send + 'static,
{
    if cancel_token
        .as_ref()
        .is_some_and(CancellationToken::is_cancelled)
    {
        return Err(file_search_cancelled());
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
                () = token.cancelled() => return Err(file_search_cancelled()),
                result = tokio::time::timeout(timeout, task) => result,
            }
        }
        None => tokio::time::timeout(timeout, task).await,
    };

    let joined = result.map_err(|_| file_search_timeout(timeout))?;
    joined.map_err(|err| {
        ToolError::execution_failed(format!(
            "file_search worker failed before completion: {err}"
        ))
    })?
}

fn file_search_cancelled() -> ToolError {
    ToolError::cancelled("file_search cancelled before completion")
}

fn file_search_timeout(timeout: Duration) -> ToolError {
    ToolError::Timeout {
        seconds: timeout.as_secs().max(1),
    }
}

fn parse_extensions(input: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(values) = input.get("extensions").and_then(|v| v.as_array()) {
        for value in values {
            if let Some(ext) = value.as_str() {
                let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
                if !ext.is_empty() {
                    out.push(ext);
                }
            }
        }
    }
    if out.is_empty()
        && let Some(value) = input.get("extension").and_then(|v| v.as_str())
    {
        let ext = value.trim().trim_start_matches('.').to_ascii_lowercase();
        if !ext.is_empty() {
            out.push(ext);
        }
    }
    out
}

fn parse_exclude_patterns(input: &Value) -> Vec<String> {
    let caller: Vec<String> = input
        .get("exclude")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if input
        .get("replace_default_excludes")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return caller;
    }
    let mut patterns = default_exclude_patterns();
    patterns.extend(caller);
    patterns
}

fn default_exclude_patterns() -> Vec<String> {
    [
        "**/target/**",
        "**/node_modules/**",
        "**/.git/**",
        "**/DerivedData/**",
        "**/dist/**",
        "**/build/**",
        "**/.venv/**",
        "**/__pycache__/**",
        "**/.next/**",
        "**/.turbo/**",
        "**/.gradle/**",
        "*.lock",
        "*.plist",
    ]
    .into_iter()
    .map(ToOwned::to_owned)
    .collect()
}

#[allow(clippy::too_many_arguments)]
fn search_files(
    query: &str,
    base_path: &Path,
    workspace: &Path,
    workspace_canonical: Option<PathBuf>,
    extensions: Vec<String>,
    exclude_patterns: Vec<String>,
    limit: usize,
    page: Page,
    cancel_token: Option<&CancellationToken>,
    budget: Duration,
    follow_symlinks: bool,
) -> Result<FileSearchOutcome, ToolError> {
    let started = Instant::now();
    let deadline = started + budget;
    check_cancelled(cancel_token)?;

    if !base_path.exists() {
        return Err(ToolError::invalid_input(format!(
            "Base path does not exist: {}",
            base_path.display()
        )));
    }

    let query_norm = query.to_lowercase().replace('\\', "/");
    let query_norm = query_norm.strip_prefix("./").unwrap_or(&query_norm);
    if query_norm.is_empty() {
        return Err(ToolError::invalid_input("query cannot be empty"));
    }
    let query_glob = if query_norm.contains(['*', '?', '[', '{']) {
        let pattern = if query_norm.contains('/') {
            query_norm.to_string()
        } else {
            format!("**/{query_norm}")
        };
        match GlobBuilder::new(&pattern)
            .literal_separator(true)
            .case_insensitive(true)
            .build()
        {
            Ok(glob) => Some(glob.compile_matcher()),
            Err(err) if query_norm.contains(['*', '?']) => {
                return Err(ToolError::invalid_input(format!(
                    "Invalid query glob: {err}"
                )));
            }
            Err(_) => None,
        }
    } else {
        None
    };
    let query_terms: Vec<_> = query_norm.split_whitespace().collect();
    let mut exclusions = GlobSetBuilder::new();
    for pattern in exclude_patterns {
        let pattern = pattern.replace('\\', "/");
        let pattern = if pattern.contains('/') {
            pattern
        } else {
            format!("**/{pattern}")
        };
        for glob in std::iter::once(pattern.as_str()).chain(pattern.strip_suffix("/**")) {
            exclusions.add(
                GlobBuilder::new(glob)
                    .literal_separator(true)
                    .build()
                    .map_err(|err| {
                        ToolError::invalid_input(format!("Invalid exclude glob: {err}"))
                    })?,
            );
        }
    }
    let exclusions = exclusions
        .build()
        .map_err(|err| ToolError::invalid_input(format!("Invalid exclude globs: {err}")))?;
    let include_hidden_dirs = query_norm.starts_with('.') || query_norm.contains("/.");
    let walk_root = base_path.to_path_buf();
    let walk_cancel_token = cancel_token.cloned();
    let deadline_hit = Arc::new(AtomicBool::new(false));
    let walk_deadline_hit = Arc::clone(&deadline_hit);

    let credential_paths = Arc::new(CredentialPaths::resolve());
    let walk_credential_paths = Arc::clone(&credential_paths);

    let mut builder = WalkBuilder::new(base_path);
    builder
        .hidden(false)
        .follow_links(follow_symlinks)
        .require_git(false)
        .filter_entry(move |entry| {
            if Instant::now() >= deadline {
                walk_deadline_hit.store(true, AtomicOrdering::Relaxed);
                return false;
            }
            let rel_path = entry
                .path()
                .strip_prefix(&walk_root)
                .unwrap_or(entry.path());
            if entry.depth() > 0
                && !include_hidden_dirs
                && entry.file_type().is_some_and(|kind| kind.is_dir())
                && entry.file_name().to_string_lossy().starts_with('.')
            {
                return false;
            }
            if entry.depth() > 0
                && !walk_cancel_token
                    .as_ref()
                    .is_some_and(CancellationToken::is_cancelled)
                && exclusions.is_match(rel_path)
            {
                return false;
            }
            if entry.file_type().is_some_and(|kind| kind.is_file()) {
                return true;
            }
            read_allowed(&walk_credential_paths, entry.path())
        });
    let match_path = |path: &Path| -> Option<FileSearchMatch> {
        let rel_path = path
            .strip_prefix(base_path)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        if !extensions.is_empty() && !extension_matches(path, &extensions) {
            return None;
        }
        let name = file_name(path);
        let score = score_match(
            query_norm,
            &query_terms,
            query_glob.as_ref(),
            &rel_path,
            &name,
        )?;
        let shown_path = path
            .strip_prefix(workspace)
            .ok()
            .or_else(|| {
                workspace_canonical
                    .as_deref()
                    .and_then(|canonical| path.strip_prefix(canonical).ok())
            })
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        #[cfg(windows)]
        let shown_path = shown_path.replace('\\', "/");
        let undecodable = path
            .to_str()
            .is_none()
            .then_some(path.as_os_str().as_encoded_bytes())
            .filter(|_| shown_path.contains('\u{fffd}'));
        Some(FileSearchMatch {
            path: name_key(shown_path, undecodable),
            score,
        })
    };
    let run_pass = |builder: &WalkBuilder, max_depth: Option<usize>| {
        let ranked = Mutex::new((Vec::with_capacity(limit), page.clone()));
        let total_matches = AtomicUsize::new(0);
        let deeper = AtomicBool::new(false);
        builder.build_parallel().run(|| {
            let match_path = &match_path;
            let credential_paths = &credential_paths;
            let ranked = &ranked;
            let total_matches = &total_matches;
            let deadline_hit = &deadline_hit;
            let deeper = &deeper;
            Box::new(move |entry| {
                if cancel_token.is_some_and(CancellationToken::is_cancelled) {
                    return WalkState::Quit;
                }
                if Instant::now() >= deadline {
                    deadline_hit.store(true, AtomicOrdering::Relaxed);
                    return WalkState::Quit;
                }
                let Ok(entry) = entry else {
                    return WalkState::Continue;
                };
                let Some(file_type) = entry.file_type() else {
                    return WalkState::Continue;
                };
                if file_type.is_dir() && max_depth.is_some_and(|depth| entry.depth() >= depth) {
                    deeper.store(true, AtomicOrdering::Relaxed);
                }
                if !file_type.is_file() {
                    return WalkState::Continue;
                }
                if let Some(found) = match_path(entry.path())
                    && read_allowed(credential_paths, entry.path())
                {
                    total_matches.fetch_add(1, AtomicOrdering::Relaxed);
                    let mut results = ranked.lock().unwrap_or_else(PoisonError::into_inner);
                    if results.1.accept(!found.score.to_bits(), &found.path, false) {
                        insert_ranked(&mut results.0, found, limit);
                    }
                }
                WalkState::Continue
            })
        });
        (
            ranked.into_inner().unwrap_or_else(PoisonError::into_inner),
            total_matches.into_inner(),
            deadline_hit.load(AtomicOrdering::Relaxed),
            deeper.into_inner(),
        )
    };
    let outcome = |matches: Vec<FileSearchMatch>,
                   total_matches,
                   stopped: bool,
                   page: Page|
     -> Result<FileSearchOutcome, ToolError> {
        if stopped && page.resumed() {
            return Err(ToolError::execution_failed(
                "Search timed out before the cursor could be verified. Retry this page or start a narrower search.",
            ));
        }
        let next_cursor = if stopped {
            None
        } else {
            page.finish(
                matches.len(),
                matches
                    .last()
                    .map(|m| (!m.score.to_bits(), m.path.as_str())),
            )?
        };
        Ok(FileSearchOutcome {
            matches,
            total_matches,
            stopped_after: stopped.then(|| started.elapsed()),
            next_cursor,
        })
    };

    builder.max_depth(Some(SHALLOW_PASS_DEPTH));
    let ((shallow, shallow_page), shallow_total, stopped, deeper) =
        run_pass(&builder, Some(SHALLOW_PASS_DEPTH));
    check_cancelled(cancel_token)?;
    if stopped || !deeper {
        return outcome(shallow, shallow_total, stopped, shallow_page);
    }

    builder.max_depth(None);
    let ((mut full, full_page), full_total, stopped, _) = run_pass(&builder, None);
    check_cancelled(cancel_token)?;
    let total_matches = if stopped {
        for found in shallow {
            if !full.iter().any(|existing| existing.path == found.path) {
                insert_ranked(&mut full, found, limit);
            }
        }
        full_total.max(shallow_total).max(full.len())
    } else {
        full_total
    };
    outcome(full, total_matches, stopped, full_page)
}

// Sandbox read deny-list (S1). A walk rooted above a denied tree must not
// enumerate its names: directories are refused before descent and files before
// they are counted. The explicit root refusal remains in `execute`.
fn read_allowed(credential_paths: &CredentialPaths, path: &Path) -> bool {
    if let Err(denial) = codewhale_sandbox::read_guard::active().check(path) {
        tracing::debug!(
            target: "codewhale::sandbox::read_guard",
            requested = %denial.requested.display(),
            "sandbox read deny-list skipped an entry during file_search"
        );
        return false;
    }
    !credential_paths.contains(path)
}

fn insert_ranked(results: &mut Vec<FileSearchMatch>, found: FileSearchMatch, limit: usize) {
    if results.len() == limit
        && results
            .last()
            .is_some_and(|worst| compare_match(&found, worst) != Ordering::Less)
    {
        return;
    }
    let index = results
        .binary_search_by(|existing| compare_match(existing, &found))
        .unwrap_or_else(|index| index);
    if index < limit {
        results.insert(index, found);
        results.truncate(limit);
    }
}

fn check_cancelled(cancel_token: Option<&CancellationToken>) -> Result<(), ToolError> {
    if cancel_token.is_some_and(CancellationToken::is_cancelled) {
        return Err(file_search_cancelled());
    }
    Ok(())
}

fn extension_matches(path: &Path, extensions: &[String]) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    extensions.iter().any(|wanted| wanted == &ext)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

fn score_match(
    query: &str,
    terms: &[&str],
    glob: Option<&GlobMatcher>,
    rel_path: &str,
    name: &str,
) -> Option<f64> {
    let path_norm = rel_path.to_lowercase();
    let name_norm = name.to_lowercase();
    if path_norm == query {
        return Some(1.0);
    }
    if name_norm == query {
        return Some(0.99);
    }
    if let Some(glob) = glob {
        if name_norm.contains(query) || path_norm.contains(query) {
            return score_fragment(query, &path_norm, &name_norm);
        }
        return glob
            .is_match(&path_norm)
            .then(|| 0.9 + 0.08 / name.chars().count().max(1) as f64);
    }

    if terms.len() > 1 {
        let mut total = 0.0;
        let mut minimum = 1.0_f64;
        for term in terms {
            let score = score_fragment(term, &path_norm, &name_norm)?;
            minimum = minimum.min(score);
            total += score;
        }
        return Some(minimum * 0.995 + 0.005 * total / terms.len() as f64);
    }
    score_fragment(query, &path_norm, &name_norm)
}

fn score_fragment(query: &str, path_norm: &str, name_norm: &str) -> Option<f64> {
    if path_norm == query {
        return Some(1.0);
    }
    if name_norm == query {
        return Some(0.99);
    }

    if name_norm.starts_with(query) {
        return Some(0.9 + length_bonus(query, name_norm));
    }
    if path_norm.starts_with(query) {
        return Some(0.8 + length_bonus(query, path_norm));
    }

    if name_norm.contains(query) {
        return Some(0.7 + length_bonus(query, name_norm));
    }
    if path_norm.contains(query) {
        return Some(0.6 + length_bonus(query, path_norm));
    }

    if let Some(score) = fuzzy_score(query, name_norm) {
        return Some(0.4 + 0.15 * score);
    }
    if let Some(score) = fuzzy_score(query, path_norm) {
        return Some(0.2 + 0.15 * score);
    }

    None
}

fn length_bonus(query: &str, target: &str) -> f64 {
    let q_len = query.chars().count().max(1) as f64;
    let t_len = target.chars().count().max(1) as f64;
    (q_len / t_len).min(1.0) * 0.08
}

fn fuzzy_score(query: &str, target: &str) -> Option<f64> {
    let mut query_chars = query.chars();
    let mut current = query_chars.next()?;
    let mut first = None;
    let mut last = 0;
    let mut matched = 0;

    for (idx, ch) in target.chars().enumerate() {
        if ch == current {
            first.get_or_insert(idx);
            last = idx;
            matched += 1;
            if let Some(next) = query_chars.next() {
                current = next;
            } else {
                break;
            }
        }
    }

    if matched != query.chars().count() {
        return None;
    }

    let first = first? as f64;
    let last = last as f64;
    let span = (last - first + 1.0).max(1.0);
    let query_len = query.chars().count().max(1) as f64;
    let target_len = target.chars().count().max(1) as f64;

    let density = (query_len / span).min(1.0);
    let coverage = (query_len / target_len).min(1.0);
    Some((density * 0.7 + coverage * 0.3).min(1.0))
}

fn compare_match(a: &FileSearchMatch, b: &FileSearchMatch) -> Ordering {
    b.score
        .partial_cmp(&a.score)
        .unwrap_or(Ordering::Equal)
        .then_with(|| a.path.cmp(&b.path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_file_search_basic() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("src")).expect("mkdir");
        std::fs::write(root.join("src").join("main.rs"), "fn main() {}\n").expect("write");
        std::fs::write(root.join("README.md"), "docs\n").expect("write");

        let ctx = ToolContext::new(root.to_path_buf());
        let tool = FileSearchTool;
        let result = tool
            .execute(json!({"query": "main", "limit": 5}), &ctx)
            .await
            .expect("execute");

        assert!(result.success);
        assert!(result.content.contains("main.rs"));
    }

    #[tokio::test]
    async fn test_file_search_respects_gitignore() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::write(root.join(".gitignore"), "ignored.txt\n").expect("write");
        std::fs::write(root.join("ignored.txt"), "nope\n").expect("write");
        std::fs::write(root.join("keep.txt"), "ok\n").expect("write");

        let ctx = ToolContext::new(root.to_path_buf());
        let tool = FileSearchTool;
        let result = tool
            .execute(json!({"query": "txt"}), &ctx)
            .await
            .expect("execute");

        assert!(result.success);
        assert!(!result.content.contains("ignored.txt"));
        assert!(result.content.contains("keep.txt"));
    }

    #[tokio::test]
    async fn test_file_search_extension_filter() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::write(root.join("main.rs"), "fn main() {}\n").expect("write");
        std::fs::write(root.join("notes.md"), "docs\n").expect("write");

        let ctx = ToolContext::new(root.to_path_buf());
        let tool = FileSearchTool;
        let result = tool
            .execute(json!({"query": "m", "extensions": ["rs"]}), &ctx)
            .await
            .expect("execute");

        assert!(result.success);
        assert!(result.content.contains("main.rs"));
        assert!(!result.content.contains("notes.md"));
    }

    #[tokio::test]
    async fn test_file_search_exclude_filter() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("fixtures")).expect("mkdir");
        std::fs::write(root.join("fixtures").join("needle.txt"), "no\n").expect("write");
        std::fs::write(root.join("needle.txt"), "yes\n").expect("write");

        let ctx = ToolContext::new(root.to_path_buf());
        let tool = FileSearchTool;
        let result = tool
            .execute(json!({"query": "needle", "exclude": ["fixtures/**"]}), &ctx)
            .await
            .expect("execute");

        assert!(result.success);
        let body: Value = serde_json::from_str(&result.content).expect("search json");
        let files: Vec<&str> = body["files"]
            .as_array()
            .expect("files")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(files.contains(&"needle.txt"));
        assert_eq!(body["total_matches"], json!(1));
        assert_eq!(body["truncated"], json!(false));
        assert!(!result.content.contains("fixtures/needle.txt"));
    }

    #[tokio::test]
    async fn test_file_search_exclude_appends_to_defaults_and_skips_hidden_dirs() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        for dir in ["target", "fixtures", ".scratch", ".github"] {
            std::fs::create_dir_all(root.join(dir)).expect("mkdir");
            std::fs::write(root.join(dir).join("needle.txt"), "no\n").expect("write");
        }
        std::fs::write(root.join("needle.txt"), "yes\n").expect("write");
        let ctx = ToolContext::new(root.to_path_buf());
        let files = |content: &str| -> Vec<String> {
            let body: Value = serde_json::from_str(content).expect("search json");
            body["files"]
                .as_array()
                .expect("files")
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        };

        let appended = FileSearchTool
            .execute(json!({"query": "needle", "exclude": ["fixtures/**"]}), &ctx)
            .await
            .expect("execute");
        assert_eq!(files(&appended.content), vec!["needle.txt"]);

        let replaced = FileSearchTool
            .execute(
                json!({"query": "needle", "exclude": ["fixtures/**"], "replace_default_excludes": true}),
                &ctx,
            )
            .await
            .expect("execute");
        let replaced = files(&replaced.content);
        assert!(
            replaced.contains(&"target/needle.txt".to_string()),
            "{replaced:?}"
        );
        assert!(
            !replaced.iter().any(|path| path.starts_with('.')),
            "{replaced:?}"
        );

        let targeted = FileSearchTool
            .execute(json!({"query": ".github/needle"}), &ctx)
            .await
            .expect("execute");
        assert!(
            files(&targeted.content).contains(&".github/needle.txt".to_string()),
            "{}",
            targeted.content
        );
    }

    #[tokio::test]
    async fn test_file_search_default_excludes_build_artifacts() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("target")).expect("mkdir");
        std::fs::write(root.join("target").join("needle.txt"), "no\n").expect("write");
        std::fs::create_dir_all(root.join("member").join("target")).expect("mkdir nested");
        std::fs::write(
            root.join("member").join("target").join("nested_needle.txt"),
            "no\n",
        )
        .expect("write nested");
        std::fs::write(root.join("needle.txt"), "yes\n").expect("write");

        let ctx = ToolContext::new(root.to_path_buf());
        let tool = FileSearchTool;
        let result = tool
            .execute(json!({"query": "needle"}), &ctx)
            .await
            .expect("execute");

        assert!(result.success);
        let body: Value = serde_json::from_str(&result.content).expect("search json");
        let files: Vec<&str> = body["files"]
            .as_array()
            .expect("files")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(files.contains(&"needle.txt"));
        assert_eq!(body["total_matches"], json!(1));
        assert_eq!(body["truncated"], json!(false));
        assert!(!result.content.contains("target/needle.txt"));
        assert!(!result.content.contains("nested_needle.txt"));
    }

    #[tokio::test]
    async fn test_file_search_default_excludes_stop_at_the_directory() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("build")).expect("mkdir");
        std::fs::create_dir_all(root.join("builders")).expect("mkdir");
        std::fs::write(root.join("build").join("build_out.rs"), "no\n").expect("write");
        std::fs::write(root.join("build.rs"), "yes\n").expect("write");
        std::fs::write(root.join("builders").join("build_x.rs"), "yes\n").expect("write");

        let ctx = ToolContext::new(root.to_path_buf());
        let result = FileSearchTool
            .execute(json!({"query": "build", "limit": 20}), &ctx)
            .await
            .expect("execute");

        let body: Value = serde_json::from_str(&result.content).expect("search json");
        let paths: Vec<&str> = body["files"]
            .as_array()
            .expect("files")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        // `build/**` hides the build directory, not same-prefix siblings.
        assert!(paths.contains(&"build.rs"), "{paths:?}");
        assert!(paths.contains(&"builders/build_x.rs"), "{paths:?}");
        assert!(!paths.contains(&"build/build_out.rs"), "{paths:?}");
        assert_eq!(body["total_matches"], json!(2));
        assert_eq!(body["truncated"], json!(false));
    }

    #[tokio::test]
    async fn test_file_search_respects_cancel_token() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::write(root.join("needle.txt"), "yes\n").expect("write");
        let cancel_token = CancellationToken::new();
        cancel_token.cancel();
        let ctx = ToolContext::new(root.to_path_buf()).with_cancel_token(cancel_token);

        let tool = FileSearchTool;
        let err = tool
            .execute(json!({"query": "needle"}), &ctx)
            .await
            .expect_err("cancelled file_search should return an error");

        assert!(
            format!("{err:?}").contains("cancelled"),
            "unexpected error: {err:?}"
        );
    }

    #[tokio::test]
    async fn test_file_search_blocking_wrapper_reports_timeout() {
        let (finished, worker_finished) = tokio::sync::oneshot::channel();
        let err = run_blocking_file_search(Duration::from_millis(1), None, move |cancel_token| {
            while !cancel_token.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = finished.send(cancel_token.is_cancelled());
            Err(file_search_cancelled())
        })
        .await
        .expect_err("slow file_search worker should time out");

        assert!(
            matches!(err, ToolError::Timeout { seconds: 1 }),
            "unexpected error: {err:?}"
        );
        assert!(
            tokio::time::timeout(Duration::from_secs(1), worker_finished)
                .await
                .expect("timed-out worker must stop")
                .expect("worker completion"),
            "timeout must cancel the worker without a parent cancellation token"
        );
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn test_file_search_does_not_follow_symlinked_files() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path().join("workspace");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&root).expect("mkdir workspace");
        std::fs::create_dir_all(&outside).expect("mkdir outside");
        let outside_file = outside.join("secret.txt");
        std::fs::write(&outside_file, "outside\n").expect("write outside");
        std::os::unix::fs::symlink(&outside_file, root.join("secret.txt")).expect("symlink");

        let ctx = ToolContext::new(root);
        let tool = FileSearchTool;
        let result = tool
            .execute(json!({"query": "secret"}), &ctx)
            .await
            .expect("execute");

        assert!(result.success);
        assert!(!result.content.contains("secret.txt"));
    }

    /// F1: searching a denied directory is enumeration of it — `file_search`
    /// with its root inside a denied tree must refuse, matching the OS layer
    /// (Seatbelt `deny file-read*` blocks readdir of denied dirs).
    #[tokio::test]
    async fn test_file_search_refuses_a_denied_root() {
        let holder = tempdir().expect("tempdir");
        let project = holder.path().join("project");
        // Deterministic anchor: the `.env` filename rule denies any path whose
        // file name is `.env`, directory or not.
        std::fs::create_dir_all(project.join(".env")).expect("mkdir");
        std::fs::write(project.join(".env").join("token"), "x\n").expect("write");

        let ctx = ToolContext::new(project.clone());
        let tool = FileSearchTool;
        let error = tool
            .execute(
                json!({"query": "token", "path": project.join(".env")}),
                &ctx,
            )
            .await
            .expect_err("a denied search root must be refused, not walked");

        assert!(
            matches!(error, ToolError::PermissionDenied { .. }),
            "expected a permission refusal, got: {error:?}"
        );
    }

    /// F1: a walk rooted *above* a denied path must not enumerate names inside
    /// it — `path = "~"` must not surface `~/.ssh/id_rsa`, and a project root
    /// must not surface its `.env` (denied by name under the default list).
    #[tokio::test]
    async fn test_file_search_skips_denied_entries_during_the_walk() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::write(root.join("needle.txt"), "yes\n").expect("write");
        std::fs::write(root.join(".env"), "SECRET=1\n").expect("write env");
        std::fs::write(root.join(".env.local"), "SECRET=2\n").expect("write env local");
        std::fs::create_dir_all(root.join("denied").join(".env")).expect("mkdir denied");
        std::fs::write(
            root.join("denied").join(".env").join("needle-secret.txt"),
            "SECRET=3\n",
        )
        .expect("write denied child");

        let ctx = ToolContext::new(root.to_path_buf());
        let tool = FileSearchTool;
        let result = tool
            .execute(json!({"query": "env"}), &ctx)
            .await
            .expect("execute");

        assert!(result.success);
        assert!(
            !result.content.contains(".env"),
            "denied entries must not be enumerated by a name search: {}",
            result.content
        );

        // The innocent sibling is still found — the deny-list filters, it does
        // not blank the search.
        let result = tool
            .execute(json!({"query": "needle"}), &ctx)
            .await
            .expect("execute");
        assert!(result.success);
        assert!(result.content.contains("needle.txt"));
        assert!(!result.content.contains("needle-secret.txt"));
    }

    #[tokio::test]
    async fn test_file_search_large_non_git_tree_skips_heavy_dirs_and_returns_partial_on_budget() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        for dir in 0..40 {
            let shard = root.join("artifacts").join(format!("run-{dir}"));
            std::fs::create_dir_all(&shard).expect("mkdir shard");
            for file in 0..50 {
                std::fs::write(shard.join(format!("log-{file}.txt")), "x\n").expect("write");
            }
            let heavy = root.join("worktrees").join(format!("wt-{dir}"));
            for skipped in ["target/debug", "node_modules/pkg", ".git/objects"] {
                std::fs::create_dir_all(heavy.join(skipped)).expect("mkdir heavy");
                std::fs::write(heavy.join(skipped).join("READINESS.md"), "no\n").expect("write");
            }
            std::fs::write(heavy.join(".gitignore"), "scratch/\n").expect("write ignore");
            std::fs::create_dir_all(heavy.join("scratch")).expect("mkdir scratch");
            std::fs::write(heavy.join("scratch").join("READINESS.md"), "no\n").expect("write");
        }
        let wanted = root.join("ops").join("releases").join("launch");
        std::fs::create_dir_all(&wanted).expect("mkdir wanted");
        std::fs::write(wanted.join("READINESS.md"), "yes\n").expect("write wanted");
        let deep = root.join("deep").join("a").join("b").join("c").join("d");
        std::fs::create_dir_all(&deep).expect("mkdir deep");
        std::fs::write(deep.join("READINESS.md"), "yes\n").expect("write deep");

        let search = |budget| {
            search_files_async(
                "READINESS.md".to_string(),
                root.to_path_buf(),
                root.to_path_buf(),
                Vec::new(),
                parse_exclude_patterns(&json!({})),
                20,
                Page::default(),
                None,
                FILE_SEARCH_TIMEOUT,
                budget,
                false,
            )
        };

        let complete = search(FILE_SEARCH_BUDGET).await.expect("complete search");
        assert!(complete.stopped_after.is_none());
        let mut paths: Vec<&str> = complete.matches.iter().map(|m| m.path.as_str()).collect();
        paths.sort_unstable();
        assert_eq!(
            paths,
            [
                "deep/a/b/c/d/READINESS.md",
                "ops/releases/launch/READINESS.md"
            ]
        );

        let partial = search(Duration::ZERO)
            .await
            .expect("budget stop is not a failure");
        assert!(partial.stopped_after.is_some());
        let result = file_search_result(partial).expect("partial result");
        assert!(result.success);
        let body: Value = serde_json::from_str(&result.content).expect("partial json");
        assert_eq!(body["partial"], json!(true));
        assert_eq!(body["truncated"], json!(true));
        assert!(body["files"].is_array());
        assert!(body["total_matches"].is_u64());
        assert!(
            body["note"]
                .as_str()
                .is_some_and(|note| note.contains("Narrow `path`"))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn file_search_pages_distinguish_literal_backslashes() {
        let tmp = tempdir().unwrap();
        let ctx = ToolContext::new(tmp.path());
        std::fs::create_dir(tmp.path().join("a")).unwrap();
        for name in ["a/b.rs", r"a\b.rs"] {
            std::fs::write(tmp.path().join(name), "").unwrap();
        }
        let run = |input| async {
            let result = FileSearchTool.execute(input, &ctx).await.unwrap();
            serde_json::from_str::<Value>(&result.content).unwrap()
        };
        let first = run(json!({"query":"a/b.rs","limit":1})).await;
        let last = run(json!({"query":"a/b.rs","limit":1,"cursor":first["next_cursor"]})).await;
        assert_eq!(first["files"], json!(["a/b.rs"]));
        assert_eq!(last["files"], json!([r"a\b.rs"]));
        assert_eq!(last["truncated"], false);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn file_search_pages_keep_undecodable_names() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempdir().unwrap();
        let ctx = ToolContext::new(tmp.path());
        for name in [b"bad-\xfe.rs", b"bad-\xff.rs"] {
            std::fs::write(tmp.path().join(std::ffi::OsStr::from_bytes(name)), "").unwrap();
        }
        let mut cursor = Value::Null;
        for last in [false, true] {
            let result = FileSearchTool
                .execute(json!({"query":"bad-","limit":1,"cursor":cursor}), &ctx)
                .await
                .unwrap();
            let body: Value = serde_json::from_str(&result.content).unwrap();
            assert_eq!(body["files"], json!(["bad-\u{fffd}.rs"]));
            assert_eq!(body["total_matches"], 2);
            assert_eq!(body["names_not_utf8"], 1);
            assert_eq!(body["truncated"], !last);
            cursor = body["next_cursor"].clone();
        }
    }

    #[tokio::test]
    async fn file_search_pages_tied_matches_and_refuses_changed_scope_or_tree() {
        let tmp = tempdir().unwrap();
        let ctx = ToolContext::new(tmp.path());
        let names: Vec<_> = (0..201).map(|i| format!("item{i:03}.rs")).collect();
        for name in &names[..200] {
            std::fs::write(tmp.path().join(name), "").unwrap();
        }
        let query = json!({"query":"item","limit":200});
        let run = |input| async {
            let result = FileSearchTool.execute(input, &ctx).await.unwrap();
            serde_json::from_str::<Value>(&result.content).unwrap()
        };
        let exact = run(query.clone()).await;
        assert_eq!(exact["truncated"], false);
        assert_eq!(exact["files"], json!(&names[..200]));
        std::fs::write(tmp.path().join(&names[200]), "").unwrap();
        let first = run(query).await;
        assert_eq!(first["files"], exact["files"]);
        let next = json!({"cursor":first["next_cursor"],"limit":200,"query":"item"});
        let last = run(next.clone()).await;
        assert_eq!(last["files"], json!(&names[200..]));
        assert_eq!(last["total_matches"], 201);
        assert_eq!(last["truncated"], false);
        let mut changed = next.clone();
        changed["query"] = json!("item*");
        assert!(FileSearchTool.execute(changed, &ctx).await.is_err());
        std::fs::remove_file(tmp.path().join(&names[0])).unwrap();
        assert!(FileSearchTool.execute(next, &ctx).await.is_err());
    }

    #[tokio::test]
    async fn test_file_search_reports_total_matches_and_truncation_at_limit() {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        let deep = root.join("a").join("b").join("c").join("d").join("e");
        std::fs::create_dir_all(&deep).expect("mkdir deep");
        for idx in 1..=4 {
            std::fs::write(root.join(format!("item_{idx}.rs")), "fn x() {}\n").expect("write");
        }
        std::fs::write(deep.join("item_5.rs"), "fn x() {}\n").expect("write deep");

        let ctx = ToolContext::new(root.to_path_buf());
        let capped = FileSearchTool
            .execute(json!({"query": "item", "limit": 2}), &ctx)
            .await
            .expect("capped execute");
        let capped_body: Value = serde_json::from_str(&capped.content).expect("capped json");
        assert_eq!(capped_body["files"].as_array().expect("files").len(), 2);
        assert_eq!(capped_body["total_matches"], json!(5));
        assert_eq!(capped_body["truncated"], json!(true));

        let exact = FileSearchTool
            .execute(json!({"query": "item", "limit": 5}), &ctx)
            .await
            .expect("exact execute");
        let exact_body: Value = serde_json::from_str(&exact.content).expect("exact json");
        assert_eq!(exact_body["files"].as_array().expect("files").len(), 5);
        assert_eq!(exact_body["total_matches"], json!(5));
        assert_eq!(exact_body["truncated"], json!(false));
    }

    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn test_file_search_skips_and_refuses_codewhale_credential_paths() {
        use crate::test_support::{EnvVarGuard, lock_test_env};

        let _lock = lock_test_env();
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path().canonicalize().expect("canon root");
        let cw_home = root.join("cw-home");
        std::fs::create_dir_all(cw_home.join("secrets")).expect("mkdir secrets");
        let _cw_home_guard = EnvVarGuard::set("CODEWHALE_HOME", &cw_home);
        let _cfg_guard = EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
        let _legacy_cfg_guard = EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");

        std::fs::write(cw_home.join("config.toml"), "api_key = \"secret\"\n").expect("write cfg");
        std::fs::write(cw_home.join("secrets").join("vault.json"), "{}\n").expect("write vault");
        std::fs::write(root.join("config_example.toml"), "ok = true\n").expect("write public");

        let ctx = ToolContext::new(&root);
        let result = FileSearchTool
            .execute(json!({"query": "config"}), &ctx)
            .await
            .expect("search succeeds");
        assert!(!result.content.contains("cw-home"), "{}", result.content);
        assert!(
            result.content.contains("config_example.toml"),
            "{}",
            result.content
        );

        let vault_result = FileSearchTool
            .execute(json!({"query": "vault"}), &ctx)
            .await
            .expect("vault search succeeds");
        assert!(
            !vault_result.content.contains("vault.json"),
            "{}",
            vault_result.content
        );
        let vault: serde_json::Value =
            serde_json::from_str(&vault_result.content).expect("vault search json");
        assert_eq!(vault["total_matches"], 0, "{}", vault_result.content);

        let root_err = FileSearchTool
            .execute(
                json!({"query": "vault", "path": cw_home.join("secrets").to_string_lossy()}),
                &ctx,
            )
            .await
            .expect_err("direct search rooted at credential dir must be refused");
        assert!(
            matches!(root_err, ToolError::PermissionDenied { .. }),
            "{root_err:?}"
        );
    }
}
