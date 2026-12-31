use std::io::Read as _;
use std::path::{Component, Path as FsPath, PathBuf};

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use codewhale_dependencies::Git;
use codewhale_util::git_metadata::{
    GitHead, GitReadError, is_git_metadata_name, read_head, read_status,
};

use super::{ApiError, RuntimeApiState, map_thread_err};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ThreadScopeQuery {
    pub(super) thread_id: Option<String>,
}

pub(super) async fn scoped_workspace(
    state: &RuntimeApiState,
    thread_id: Option<&str>,
) -> Result<PathBuf, ApiError> {
    let Some(thread_id) = thread_id else {
        return Ok(state.workspace.clone());
    };
    thread_workspace(state, thread_id)
        .await
        .map(|(_, workspace)| workspace)
}

pub(super) async fn thread_workspace(
    state: &RuntimeApiState,
    thread_id: &str,
) -> Result<(codewhale_engine::runtime_threads::ThreadRecord, PathBuf), ApiError> {
    thread_workspace_directory(state, thread_id)
        .await
        .map(|(thread, workspace, _)| (thread, workspace))
}

async fn thread_workspace_directory(
    state: &RuntimeApiState,
    thread_id: &str,
) -> Result<
    (
        codewhale_engine::runtime_threads::ThreadRecord,
        PathBuf,
        std::fs::File,
    ),
    ApiError,
> {
    if thread_id.trim().is_empty() {
        return Err(ApiError::bad_request("thread_id must not be empty"));
    }
    let thread = state
        .runtime_threads
        .get_thread(thread_id)
        .await
        .map_err(map_thread_err)?;
    let recorded = thread.workspace.clone();
    if !recorded.is_absolute() {
        return Err(
            ApiError::conflict("thread workspace is not an absolute path")
                .with_code("thread_workspace_unavailable"),
        );
    }
    let (workspace, directory) = tokio::task::spawn_blocking(move || {
        codewhale_util::workspace_dir::open_workspace_directory(&recorded).map_err(|_| {
            ApiError::conflict("thread workspace is unavailable or changed")
                .with_code("thread_workspace_unavailable")
        })
    })
    .await
    .map_err(|_| ApiError::internal("thread workspace resolution failed"))??;
    Ok((thread, workspace, directory))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkspaceFileSearchQuery {
    #[serde(default)]
    query: String,
    limit: Option<usize>,
    thread_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceFileSearchResponse {
    paths: Vec<String>,
}

/// Read-only suggestions: never use the process cwd or a caller-selected root.
pub(super) async fn workspace_file_search(
    State(state): State<RuntimeApiState>,
    Query(query): Query<WorkspaceFileSearchQuery>,
) -> Result<Json<WorkspaceFileSearchResponse>, ApiError> {
    if query.query.len() > 256 {
        return Err(ApiError::bad_request(
            "query must be at most 256 UTF-8 bytes",
        ));
    }
    let limit = query.limit.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return Err(ApiError::bad_request("limit must be between 1 and 100"));
    }
    let workspace = scoped_workspace(&state, query.thread_id.as_deref()).await?;
    if query.query.trim().is_empty() {
        return Ok(Json(WorkspaceFileSearchResponse { paths: Vec::new() }));
    }
    let paths = tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
        let root = if query.thread_id.is_some() {
            workspace
        } else {
            workspace
                .canonicalize()
                .map_err(|_| ApiError::internal("workspace is unavailable"))?
        };
        Ok(collect_workspace_file_suggestions(
            &root,
            &query.query,
            limit,
        ))
    })
    .await
    .map_err(|_| ApiError::internal("workspace file search failed"))??;
    Ok(Json(WorkspaceFileSearchResponse { paths }))
}

fn collect_workspace_file_suggestions(root: &FsPath, query: &str, limit: usize) -> Vec<String> {
    use codewhale_runtime::working_set::{Workspace, rank_completion_candidates};

    let workspace = Workspace::with_cwd(root.to_owned(), None);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    // Reuse the composer's bounded discovery and ignore policy, without its
    // divergent-cwd pass or symlink-directory traversal. No persistent index.
    let candidates = workspace
        .completion_discovery_candidates(20_000, &|| std::time::Instant::now() >= deadline);
    rank_completion_candidates(&candidates, query, candidates.len())
        .into_iter()
        .filter(|candidate| {
            let path = FsPath::new(candidate);
            path.components()
                .all(|component| matches!(component, std::path::Component::Normal(_)))
                && root
                    .join(path)
                    .canonicalize()
                    .is_ok_and(|resolved| resolved.starts_with(root) && resolved.is_file())
        })
        .take(limit)
        .collect()
}

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceStatusResponse {
    pub(super) workspace: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) canonical_workspace: Option<PathBuf>,
    pub(super) git_repo: bool,
    pub(super) branch: Option<String>,
    pub(super) head: Option<String>,
    pub(super) dirty: bool,
    /// True when `git status` could not be read, so `dirty` and the
    /// staged/unstaged/untracked counts are unknown rather than zero.
    pub(super) status_unavailable: bool,
    pub(super) staged: usize,
    pub(super) unstaged: usize,
    pub(super) untracked: usize,
    pub(super) ahead: Option<u32>,
    pub(super) behind: Option<u32>,
    /// Whether the user has trusted this workspace in user-owned config.
    pub(super) workspace_trusted: bool,
}

#[derive(Debug, Default)]
pub(super) struct WorkspaceGitMetadata {
    pub(super) branch: Option<String>,
    pub(super) head: Option<String>,
    pub(super) dirty: bool,
}

/// Status is several blocking `git` spawns, so it runs off the async workers
/// (#6149) like every other git read on this surface. It keeps normal
/// untracked settings rather than the full review diff flags, but it never
/// runs a repository-configured helper: fsmonitor, hooks and clean/process
/// filters are off, as on every read-only review path (see `run_status`).
pub(super) async fn workspace_status(
    State(state): State<RuntimeApiState>,
) -> Result<Json<WorkspaceStatusResponse>, ApiError> {
    let workspace = state.workspace.clone();
    #[cfg(test)]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        collect_workspace_status(&workspace)
    })
    .await
    .map(Json)
    .map_err(|_| ApiError::internal("workspace status failed"))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkspaceTrustRequest {
    trusted: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceTrustResponse {
    workspace: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    canonical_workspace: Option<PathBuf>,
    /// The verdict as it stands *after* the write, read back through the same
    /// gate ([`codewhale_runtime::config::is_workspace_trusted`]) the engine consults.
    /// Echoing the request would report an intention; this reports the fact a
    /// client would see on its next read, so a write that landed somewhere the
    /// read path does not look is a `false` here rather than a lie.
    workspace_trusted: bool,
    /// The user-global config document the decision was written to, so a
    /// client can name the file without ever reading or editing it.
    config_path: PathBuf,
    message: String,
}

/// Record — or revoke — this workspace's trust in the user-global config.
///
/// This route is the only writer a GUI has. A client never edits `config.toml`
/// itself: that decision lives with the engine, which owns the same file the
/// read path ([`codewhale_runtime::config::is_workspace_trusted`]) consults. The write goes
/// through [`codewhale_runtime::config::set_workspace_trust`] — the very function behind the
/// TUI's `/trust on --save` — so both front ends and the gate agree on one
/// document, and neither can drift into a second source of truth.
///
/// The workspace is the server's own (`state.workspace`), never a
/// caller-supplied path: a client may trust the project it is attached to and
/// nothing else.
pub(super) async fn update_workspace_trust(
    State(state): State<RuntimeApiState>,
    Json(request): Json<WorkspaceTrustRequest>,
) -> Result<Json<WorkspaceTrustResponse>, ApiError> {
    let workspace = state.workspace.clone();
    let trusted = request.trusted;
    let target = workspace.clone();
    #[cfg(test)]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    let (config_path, recorded, canonical_workspace) = tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        let config_path = codewhale_runtime::config::set_workspace_trust(&target, trusted)?;
        // Read back through the engine's own gate rather than trusting the
        // write: the two are only ever allowed to agree.
        Ok::<_, anyhow::Error>((
            config_path,
            codewhale_runtime::config::is_workspace_trusted(&target),
            target.canonicalize().ok(),
        ))
    })
    .await
    .map_err(|_| ApiError::internal("workspace trust update failed"))?
    .map_err(|error| ApiError::internal(format!("Failed to update workspace trust: {error}")))?;
    Ok(Json(WorkspaceTrustResponse {
        workspace,
        canonical_workspace,
        workspace_trusted: recorded,
        config_path,
        message: if recorded {
            "Workspace trust saved in user config. Project skills and commands use it on subsequent turns; project hooks also require separate approval. Restart the engine to rebuild project MCP connections. Thread Full Access and existing project instructions are unchanged."
        } else {
            // Worded as the state, not as the action: this arm is reached both by
            // a revoke and by a grant the gate did not accept, and "revoked"
            // would be the wrong sentence for the second.
            "Workspace trust is not recorded in user config. Project skills, commands, hooks and MCP loading use this decision; existing project instructions and MCP connections are not removed. Thread Full Access is unchanged."
        }
        .to_string(),
    }))
}

pub(super) fn collect_workspace_status(workspace: &FsPath) -> WorkspaceStatusResponse {
    let mut status = WorkspaceStatusResponse {
        workspace: workspace.to_path_buf(),
        canonical_workspace: canonical_workspace(workspace).ok(),
        git_repo: false,
        branch: None,
        head: None,
        dirty: false,
        status_unavailable: false,
        staged: 0,
        unstaged: 0,
        untracked: 0,
        ahead: None,
        behind: None,
        // Computed before the early returns below: whether the workspace is a
        // git repository has nothing to do with whether the user trusted it,
        // and a non-repo project still has skills and hooks to skip.
        workspace_trusted: codewhale_runtime::config::is_workspace_trusted(workspace),
    };

    match read_status(workspace, std::time::Duration::from_secs(60)) {
        Ok(native) => {
            status.git_repo = true;
            (status.branch, status.head) = branch_and_head(&native.head);
            status.dirty = !native.entries.is_empty();
            for entry in native.entries {
                if entry.code == *b"??" {
                    status.untracked += 1;
                    continue;
                }
                if entry.code[0] != b' ' {
                    status.staged += 1
                }
                if entry.code[1] != b' ' {
                    status.unstaged += 1
                }
            }
            if let Some((_, ahead, behind)) = native.tracking {
                status.ahead = Some(ahead as u32);
                status.behind = Some(behind as u32);
            }
            return status;
        }
        Err(GitReadError::Unsupported(_)) => {}
        Err(GitReadError::NotRepository) => return status,
        Err(_) => {
            status.status_unavailable = true;
            return status;
        }
    }
    let Some(head) = read_workspace_head(workspace) else {
        return status;
    };

    status.git_repo = true;
    let (branch, short_head) = branch_and_head(&head);
    status.branch = branch;
    status.head = short_head;

    let porcelain = run_status(workspace);
    status.status_unavailable = porcelain.is_none();
    status.dirty = porcelain
        .as_deref()
        .is_some_and(|porcelain| !porcelain.trim().is_empty());
    if let Some(porcelain) = porcelain {
        for line in porcelain.lines() {
            if line.starts_with("??") {
                status.untracked += 1;
                continue;
            }
            let chars: Vec<char> = line.chars().collect();
            if chars.len() >= 2 {
                if chars[0] != ' ' {
                    status.staged += 1;
                }
                if chars[1] != ' ' {
                    status.unstaged += 1;
                }
            }
        }
    }

    if let Some(counts) = run_git(
        Git::review_base(workspace),
        &["rev-list", "--left-right", "--count", "@{upstream}...HEAD"],
    ) {
        let mut parts = counts.split_whitespace();
        if let (Some(behind), Some(ahead)) = (parts.next(), parts.next()) {
            status.behind = behind.parse::<u32>().ok();
            status.ahead = ahead.parse::<u32>().ok();
        }
    }

    status
}

pub(super) fn collect_workspace_git_metadata(workspace: &FsPath) -> WorkspaceGitMetadata {
    match read_status(workspace, std::time::Duration::from_secs(60)) {
        Ok(native) => {
            let (branch, head) = branch_and_head(&native.head);
            return WorkspaceGitMetadata {
                branch,
                head,
                dirty: !native.entries.is_empty(),
            };
        }
        Err(GitReadError::Unsupported(_)) => {}
        Err(_) => return WorkspaceGitMetadata::default(),
    }
    match read_workspace_head(workspace) {
        Some(head) => workspace_git_metadata(workspace, &head),
        None => WorkspaceGitMetadata::default(),
    }
}

fn branch_and_head(head: &GitHead) -> (Option<String>, Option<String>) {
    let short_id = head.short_id().map(str::to_string);
    let branch = head
        .branch
        .clone()
        .or_else(|| short_id.as_ref().map(|id| format!("detached@{id}")));
    (branch, short_id)
}

fn workspace_git_metadata(workspace: &FsPath, head: &GitHead) -> WorkspaceGitMetadata {
    let (branch, head) = branch_and_head(head);
    let porcelain = run_status(workspace);
    WorkspaceGitMetadata {
        branch,
        head,
        dirty: porcelain
            .as_deref()
            .is_some_and(|porcelain| !porcelain.trim().is_empty()),
    }
}

fn read_workspace_head(workspace: &FsPath) -> Option<GitHead> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    match read_head(workspace, &cancel) {
        Ok(head) => Some(head),
        Err(GitReadError::NotRepository) => None,
        Err(error) => {
            tracing::warn!(%error, "workspace git head read failed");
            None
        }
    }
}

/// `git status` through [`Git::status_command`]: besides fsmonitor and hooks
/// it neutralizes every clean/process filter driver the repository itself
/// configures (never the user's global or system ones, such as Git LFS),
/// and submodules are compared without a child status inside them. `None`
/// means git could not be read, never a clean tree.
fn run_status(workspace: &FsPath) -> Option<String> {
    run_git(Git::status_command(workspace), &["--porcelain=v1"])
}

fn run_git(command: anyhow::Result<std::process::Command>, args: &[&str]) -> Option<String> {
    let output = command.ok()?.args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

// ---------------------------------------------------------------------------
// Workspace files (#6163): a bounded directory listing, bounded reads that
// carry a content revision, and revision-checked writes. The server's
// configured workspace is the only root and every path is workspace-relative
// with `/` separators. Symlinks are never followed, `.git` is never served,
// and there is no second file store: bytes go straight to the workspace
// through the same confined opener Fleet artifacts use.
// ---------------------------------------------------------------------------

const FILE_LIST_LIMIT_DEFAULT: usize = 200;
const FILE_LIST_LIMIT_MAX: usize = 2_000;
pub(super) const FILE_READ_LIMIT_DEFAULT: usize = 256 * 1024;
pub(super) const FILE_READ_LIMIT_MAX: usize = 4 * 1024 * 1024;
/// Files above this size are not served at all: the revision is a digest of
/// the whole file, and a Files browser should not page through larger blobs.
pub(super) const FILE_SERVE_MAX_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const FILE_WRITE_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Request-body ceiling for the write route: the content cap plus headroom for
/// base64 expansion and the JSON envelope, so an oversized `content` reaches
/// the handler and gets a 413 with a message instead of a dropped connection.
pub(super) const FILE_WRITE_BODY_LIMIT_BYTES: usize = FILE_WRITE_MAX_BYTES * 4 / 3 + 64 * 1024;
const FILE_PATH_MAX_BYTES: usize = 4_096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkspaceFilesListQuery {
    #[serde(default)]
    path: String,
    limit: Option<usize>,
    thread_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceFileEntry {
    name: String,
    path: String,
    /// `file`, `directory`, `symlink` (listed by name, never followed) or `other`.
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    modified: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceFilesListResponse {
    path: String,
    entries: Vec<WorkspaceFileEntry>,
    truncated: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkspaceFileReadQuery {
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
    thread_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceFileReadResponse {
    path: String,
    size: u64,
    /// SHA-256 of the whole file, not of the returned window.
    revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    modified: Option<String>,
    offset: usize,
    bytes: usize,
    truncated: bool,
    encoding: &'static str,
    content: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkspaceFileWriteRequest {
    path: String,
    content: String,
    /// `utf-8` (default) or `base64`.
    #[serde(default)]
    encoding: Option<String>,
    /// Required to overwrite an existing file; must be absent for a new one.
    #[serde(default)]
    expected_revision: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceFileWriteResponse {
    path: String,
    size: u64,
    revision: String,
    created: bool,
    written_at: String,
}

/// Bytes of one confined file plus the facts a client needs to reason about
/// them: total size, the whole-file revision and the modification time.
pub(super) struct ConfinedFileBytes {
    pub(super) size: u64,
    pub(super) revision: String,
    pub(super) modified: Option<String>,
    pub(super) bytes: Vec<u8>,
}

pub(super) fn parse_read_window(
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<(usize, usize), ApiError> {
    let limit = limit.unwrap_or(FILE_READ_LIMIT_DEFAULT);
    if !(1..=FILE_READ_LIMIT_MAX).contains(&limit) {
        return Err(ApiError::bad_request(format!(
            "limit must be between 1 and {FILE_READ_LIMIT_MAX} bytes"
        )));
    }
    Ok((offset.unwrap_or(0), limit))
}

/// Byte window `[offset, offset + limit)` clamped to the content.
pub(super) fn read_window(bytes: &[u8], offset: usize, limit: usize) -> (&[u8], bool) {
    let start = offset.min(bytes.len());
    let end = start.saturating_add(limit).min(bytes.len());
    (&bytes[start..end], end < bytes.len())
}

/// Text windows come back as UTF-8; anything with a NUL byte, invalid UTF-8,
/// or a window that splits a multi-byte character comes back as base64.
pub(super) fn encode_window(window: &[u8]) -> (&'static str, String) {
    if !window.contains(&0)
        && let Ok(text) = std::str::from_utf8(window)
    {
        return ("utf-8", text.to_string());
    }
    (
        "base64",
        base64::engine::general_purpose::STANDARD.encode(window),
    )
}

pub(super) fn content_revision(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn rfc3339(time: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339()
}

pub(super) fn map_fs_error(error: std::io::Error, what: &str) -> ApiError {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound => ApiError::not_found(format!("{what} not found")),
        ErrorKind::PermissionDenied => ApiError::forbidden(format!("{what} is not readable")),
        ErrorKind::InvalidInput | ErrorKind::InvalidData => ApiError::forbidden(format!(
            "{what} must be a regular, non-linked path inside the workspace"
        )),
        ErrorKind::Unsupported => {
            ApiError::not_implemented("confined file access is unavailable on this platform")
        }
        _ => ApiError::internal(format!("{what} access failed: {error}")),
    }
}

/// A workspace-relative request path. Empty and `.` mean the root, which only
/// listing accepts. Absolute paths, `..`, backslashes and `.git` are refused.
pub(super) fn relative_request_path(raw: &str, allow_root: bool) -> Result<PathBuf, ApiError> {
    let trimmed = raw.trim();
    if trimmed.len() > FILE_PATH_MAX_BYTES {
        return Err(ApiError::bad_request(format!(
            "path must be at most {FILE_PATH_MAX_BYTES} UTF-8 bytes"
        )));
    }
    if trimmed.contains('\\') {
        return Err(ApiError::bad_request("path must use / separators"));
    }
    if trimmed.starts_with('/') || FsPath::new(trimmed).is_absolute() {
        return Err(ApiError::bad_request("path must be workspace-relative"));
    }
    let trimmed = trimmed.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return if allow_root {
            Ok(PathBuf::new())
        } else {
            Err(ApiError::bad_request("path is required"))
        };
    }
    let path = PathBuf::from(trimmed);
    if !codewhale_util::files::path_is_confined(&path) {
        return Err(ApiError::bad_request(
            "path must be workspace-relative without . or .. components",
        ));
    }
    if path
        .components()
        .any(|component| matches!(component, Component::Normal(name) if is_git_metadata_name(name)))
    {
        return Err(ApiError::forbidden("the .git directory is not served"));
    }
    Ok(path)
}

pub(super) fn canonical_workspace(workspace: &FsPath) -> Result<PathBuf, ApiError> {
    workspace
        .canonicalize()
        .map_err(|_| ApiError::internal("workspace is unavailable"))
}

fn relative_display(path: &FsPath) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Walk `relative` from the root one component at a time, refusing any link
/// or reparse point on the way, and confirm the result is a directory that
/// still resolves inside the root.
fn confined_directory(root: &FsPath, relative: &FsPath) -> Result<PathBuf, ApiError> {
    let mut directory = root.to_path_buf();
    for component in relative.components() {
        directory.push(component);
        let metadata = std::fs::symlink_metadata(&directory)
            .map_err(|error| map_fs_error(error, "directory"))?;
        if metadata.file_type().is_symlink()
            || codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
        {
            return Err(ApiError::forbidden("symlinks are not followed"));
        }
        if !metadata.is_dir() {
            return Err(ApiError::bad_request("path is not a directory"));
        }
    }
    let resolved = directory
        .canonicalize()
        .map_err(|error| map_fs_error(error, "directory"))?;
    if !resolved.starts_with(root) {
        return Err(ApiError::forbidden("path resolves outside the workspace"));
    }
    Ok(directory)
}

pub(super) async fn workspace_files_list(
    State(state): State<RuntimeApiState>,
    Query(query): Query<WorkspaceFilesListQuery>,
) -> Result<Json<WorkspaceFilesListResponse>, ApiError> {
    let relative = relative_request_path(&query.path, true)?;
    let limit = query.limit.unwrap_or(FILE_LIST_LIMIT_DEFAULT);
    if !(1..=FILE_LIST_LIMIT_MAX).contains(&limit) {
        return Err(ApiError::bad_request(format!(
            "limit must be between 1 and {FILE_LIST_LIMIT_MAX}"
        )));
    }
    let workspace = scoped_workspace(&state, query.thread_id.as_deref()).await?;
    tokio::task::spawn_blocking(move || list_workspace_directory(&workspace, &relative, limit))
        .await
        .map_err(|_| ApiError::internal("workspace listing failed"))?
        .map(Json)
}

fn list_workspace_directory(
    workspace: &FsPath,
    relative: &FsPath,
    limit: usize,
) -> Result<WorkspaceFilesListResponse, ApiError> {
    let root = canonical_workspace(workspace)?;
    let directory = confined_directory(&root, relative)?;
    let mut entries = Vec::new();
    let read_dir =
        std::fs::read_dir(&directory).map_err(|error| map_fs_error(error, "directory"))?;
    for entry in read_dir {
        let entry = entry.map_err(|error| map_fs_error(error, "directory"))?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if is_git_metadata_name(std::ffi::OsStr::new(&name)) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let metadata = entry.metadata().ok();
        let is_link = file_type.is_symlink()
            || metadata
                .as_ref()
                .is_some_and(codewhale_util::path_identity::metadata_is_link_or_reparse);
        let kind = if is_link {
            "symlink"
        } else if file_type.is_dir() {
            "directory"
        } else if file_type.is_file() {
            "file"
        } else {
            "other"
        };
        let file_metadata = (kind == "file").then_some(metadata).flatten();
        entries.push(WorkspaceFileEntry {
            path: relative_display(&relative.join(&name)),
            name,
            kind,
            size: file_metadata.as_ref().map(std::fs::Metadata::len),
            modified: file_metadata
                .as_ref()
                .and_then(|metadata| metadata.modified().ok())
                .map(rfc3339),
        });
    }
    entries.sort_by(|left, right| {
        (left.kind != "directory")
            .cmp(&(right.kind != "directory"))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.name.cmp(&right.name))
    });
    let truncated = entries.len() > limit;
    entries.truncate(limit);
    Ok(WorkspaceFilesListResponse {
        path: relative_display(relative),
        entries,
        truncated,
    })
}

pub(super) fn open_confined_file(
    root: &FsPath,
    relative: &FsPath,
    create: bool,
) -> Result<codewhale_util::files::WorkspaceFile, ApiError> {
    codewhale_util::files::WorkspaceFile::open(root, relative, create)
        .map_err(|error| map_fs_error(error, "file"))
}

/// [`open_confined_file`] for the application's own state root, which a user
/// may have relocated behind a link (on Windows, a junction to another
/// volume). The root is resolved once and every component below it is still
/// refused when linked, so a reader follows its writer and a caller-supplied
/// workspace root keeps the stricter [`open_confined_file`].
pub(super) fn open_confined_file_resolved(
    root: &FsPath,
    relative: &FsPath,
    create: bool,
) -> Result<codewhale_util::files::WorkspaceFile, ApiError> {
    codewhale_util::files::WorkspaceFile::open_resolved_root(root, relative, create)
        .map_err(|error| map_fs_error(error, "file"))
}

/// Read one confined file completely (bounded by `FILE_SERVE_MAX_BYTES`) so
/// the revision always describes the whole file.
pub(super) fn read_confined_bytes(
    file: &codewhale_util::files::WorkspaceFile,
) -> Result<ConfinedFileBytes, ApiError> {
    let mut handle = file
        .open_file()
        .map_err(|error| map_fs_error(error, "file"))?;
    let metadata = handle
        .metadata()
        .map_err(|error| map_fs_error(error, "file"))?;
    if metadata.len() > FILE_SERVE_MAX_BYTES {
        return Err(ApiError::payload_too_large(format!(
            "file is larger than the {FILE_SERVE_MAX_BYTES}-byte serving limit"
        )));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    handle
        .by_ref()
        .take(FILE_SERVE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| map_fs_error(error, "file"))?;
    if bytes.len() as u64 > FILE_SERVE_MAX_BYTES {
        return Err(ApiError::payload_too_large(format!(
            "file grew past the {FILE_SERVE_MAX_BYTES}-byte serving limit while it was read"
        )));
    }
    Ok(ConfinedFileBytes {
        size: bytes.len() as u64,
        revision: content_revision(&bytes),
        modified: metadata.modified().ok().map(rfc3339),
        bytes,
    })
}

/// Refuse links and non-files before the confined opener runs, so a client
/// sees a precise status instead of a generic confinement error.
pub(super) fn precheck_file_target(
    root: &FsPath,
    relative: &FsPath,
) -> Result<Option<std::fs::Metadata>, ApiError> {
    if let Some(parent) = relative
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        // Every directory on the way must be a real directory; a link would
        // otherwise surface as a confinement error from the opener.
        confined_directory(root, parent).or_else(|error| {
            if error.status == StatusCode::NOT_FOUND {
                Ok(PathBuf::new())
            } else {
                Err(error)
            }
        })?;
    }
    match std::fs::symlink_metadata(root.join(relative)) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink()
                || codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
            {
                return Err(ApiError::forbidden("symlinks are not followed"));
            }
            if metadata.is_dir() {
                return Err(ApiError::bad_request("path is a directory"));
            }
            Ok(Some(metadata))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(map_fs_error(error, "file")),
    }
}

pub(super) async fn workspace_file_read(
    State(state): State<RuntimeApiState>,
    Query(query): Query<WorkspaceFileReadQuery>,
) -> Result<Json<WorkspaceFileReadResponse>, ApiError> {
    let relative = relative_request_path(&query.path, false)?;
    let (offset, limit) = parse_read_window(query.offset, query.limit)?;
    let workspace = scoped_workspace(&state, query.thread_id.as_deref()).await?;
    tokio::task::spawn_blocking(move || {
        let root = canonical_workspace(&workspace)?;
        if precheck_file_target(&root, &relative)?.is_none() {
            return Err(ApiError::not_found("file not found"));
        }
        let file = open_confined_file(&root, &relative, false)?;
        let read = read_confined_bytes(&file)?;
        let (window, truncated) = read_window(&read.bytes, offset, limit);
        let (encoding, content) = encode_window(window);
        Ok(WorkspaceFileReadResponse {
            path: relative_display(&relative),
            size: read.size,
            revision: read.revision,
            modified: read.modified,
            offset: offset.min(read.bytes.len()),
            bytes: window.len(),
            truncated,
            encoding,
            content,
        })
    })
    .await
    .map_err(|_| ApiError::internal("workspace file read failed"))?
    .map(Json)
}

pub(super) async fn workspace_file_write(
    State(state): State<RuntimeApiState>,
    Query(scope): Query<ThreadScopeQuery>,
    Json(request): Json<WorkspaceFileWriteRequest>,
) -> Result<(StatusCode, Json<WorkspaceFileWriteResponse>), ApiError> {
    let relative = relative_request_path(&request.path, false)?;
    let bytes = match request.encoding.as_deref().unwrap_or("utf-8") {
        "utf-8" => request.content.into_bytes(),
        "base64" => base64::engine::general_purpose::STANDARD
            .decode(request.content.as_bytes())
            .map_err(|_| ApiError::bad_request("content is not valid base64"))?,
        _ => return Err(ApiError::bad_request("encoding must be utf-8 or base64")),
    };
    if bytes.len() > FILE_WRITE_MAX_BYTES {
        return Err(ApiError::payload_too_large(format!(
            "content must be at most {FILE_WRITE_MAX_BYTES} bytes"
        )));
    }
    let expected_revision = request
        .expected_revision
        .map(|revision| revision.trim().to_ascii_lowercase())
        .filter(|revision| !revision.is_empty());
    let (workspace, directory) = if let Some(thread_id) = scope.thread_id.as_deref() {
        let (_, workspace, directory) = thread_workspace_directory(&state, thread_id).await?;
        (workspace, std::sync::Arc::new(directory))
    } else {
        let scope = &state.workspace_scope;
        (scope.canonical.clone(), scope.directory.clone())
    };
    tokio::task::spawn_blocking(move || {
        write_workspace_file(
            &workspace,
            &directory,
            &relative,
            &bytes,
            expected_revision.as_deref(),
        )
    })
    .await
    .map_err(|_| ApiError::internal("workspace file write failed"))?
}

fn write_workspace_file(
    workspace: &FsPath,
    directory: &std::fs::File,
    relative: &FsPath,
    bytes: &[u8],
    expected_revision: Option<&str>,
) -> Result<(StatusCode, Json<WorkspaceFileWriteResponse>), ApiError> {
    static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _write_guard = WRITES
        .lock()
        .map_err(|_| ApiError::internal("workspace file write lock is unavailable"))?;
    let root = canonical_workspace(workspace)?;
    let created = precheck_file_target(&root, relative)?.is_none();
    match (created, expected_revision) {
        (true, Some(_)) => {
            return Err(ApiError::conflict(
                "expected_revision was given but the file does not exist",
            ));
        }
        (false, None) => {
            return Err(ApiError::conflict(
                "expected_revision is required to overwrite an existing file; read it first",
            ));
        }
        _ => {}
    }
    // Parents are created only for a new file, and only through the confined
    // opener, which refuses links at every component. This is the user's own
    // file, not a private store: keep its mode on edit, follow the umask on
    // creation.
    let file =
        codewhale_util::files::WorkspaceFile::open_shared_in(&root, directory, relative, created)
            .map_err(|error| map_fs_error(error, "file"))?;
    if let Some(expected) = expected_revision {
        let current = read_confined_bytes(&file)?;
        if current.revision != expected {
            return Err(ApiError::conflict(format!(
                "file changed since it was read; current revision is {}",
                current.revision
            )));
        }
    }
    publish_workspace_file(&file, bytes, created)?;
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(WorkspaceFileWriteResponse {
            path: relative_display(relative),
            size: bytes.len() as u64,
            revision: content_revision(bytes),
            created,
            written_at: chrono::Utc::now().to_rfc3339(),
        }),
    ))
}

pub(super) fn publish_workspace_file(
    file: &codewhale_util::files::WorkspaceFile,
    bytes: &[u8],
    created: bool,
) -> Result<(), ApiError> {
    // Absence was observed before opening the confined parent. Another
    // creator can publish meanwhile; never replace that creator's file.
    let publication = if created {
        file.publish(bytes)
    } else {
        file.replace(bytes)
    };
    publication.map_err(|error| {
        if created && error.kind() == std::io::ErrorKind::AlreadyExists {
            ApiError::conflict("file was created by another writer; read it before overwriting")
        } else {
            map_fs_error(error, "file")
        }
    })
}

// ── Effective instruction sources (#6168) ────────────────────────────────

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceInstructionSource {
    /// `project` | `rule` | `global` | `fragment` | `configured` |
    /// `constitution` | `ignored`.
    kind: &'static str,
    /// `loaded` | `shadowed` | `skipped` | `missing`.
    status: &'static str,
    scope_dir: PathBuf,
    path: PathBuf,
    /// Workspace-relative spelling when the path sits under the workspace.
    relative_path: Option<String>,
    exists: bool,
    bytes: Option<u64>,
    warning: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct WorkspaceInstructionsResponse {
    workspace: PathBuf,
    sources: Vec<WorkspaceInstructionSource>,
    /// Foreign instruction formats the operator opted into.
    foreign_imports: Vec<String>,
    /// True when no file-based instructions exist anywhere and the
    /// prompt carries the ephemeral generated context instead.
    generated_fallback: bool,
    /// Resolved per-scope ceilings in estimated tokens (#6526): the global
    /// scope, the project scope (instructions + rules), the static-prefix
    /// guard, and the usable window they are percentages of.
    global_budget_tokens: usize,
    project_budget_tokens: usize,
    static_guard_tokens: Option<usize>,
    usable_window_tokens: Option<usize>,
    /// Warnings from the real load pass — includes assembly-level notices
    /// (unimported foreign formats, ignored WHALE.md, constitution parse)
    /// alongside what per-source `warning` fields already carry.
    warnings: Vec<String>,
}

fn instruction_source_kind_name(
    kind: codewhale_engine::project_context::InstructionSourceKind,
) -> &'static str {
    use codewhale_engine::project_context::InstructionSourceKind as Kind;
    match kind {
        Kind::Project => "project",
        Kind::Rule => "rule",
        Kind::Global => "global",
        Kind::Fragment => "fragment",
        Kind::Configured => "configured",
        Kind::Constitution => "constitution",
        Kind::Ignored => "ignored",
    }
}

fn instruction_source_status_name(
    status: codewhale_engine::project_context::InstructionSourceStatus,
) -> &'static str {
    use codewhale_engine::project_context::InstructionSourceStatus as Status;
    match status {
        Status::Loaded => "loaded",
        Status::Shadowed => "shadowed",
        Status::Skipped => "skipped",
        Status::Missing => "missing",
    }
}

/// Read-only listing of the effective instruction sources for this
/// workspace (#6168): repository-root → workspace chain candidates, rules
/// files, the global fallback layer, opted-in foreign fragments, configured
/// `instructions = [...]` files, and the constitution — each with the status
/// the prompt loaders give it. Edits go through the workspace file routes.
pub(super) async fn workspace_instructions(
    State(state): State<RuntimeApiState>,
) -> Result<Json<WorkspaceInstructionsResponse>, ApiError> {
    let workspace = state.workspace.clone();
    let config = state.config.read().clone();
    let configured = config.instructions_paths();
    let settings = codewhale_engine::project_context::InstructionSettings::from_config(&config);
    let foreign_imports = settings
        .imports
        .keys()
        .into_iter()
        .map(str::to_string)
        .collect();
    let budgets = codewhale_engine::project_context::InstructionBudgets::resolve(
        Some(&settings.budget),
        None,
        None,
    )
    .map_err(ApiError::internal)?;

    let (sources, generated_fallback, warnings, workspace_root) =
        tokio::task::spawn_blocking(move || {
            let sources =
                codewhale_engine::project_context::project_instruction_sources_with_settings(
                    &workspace,
                    &settings,
                    &configured,
                );
            // The real load pass supplies assembly-level warnings and tells us
            // whether the ephemeral generated context is what the prompt
            // carries. Cached — this is the same call the engine makes.
            let ctx = codewhale_engine::project_context::load_project_context_with_settings(
                &workspace, &settings,
            );
            let generated_fallback = ctx.instructions.is_some() && ctx.source_path.is_none();
            // `project_instruction_sources` canonicalizes the workspace (the
            // `/var` → `/private/var` class of alias), so relative paths must
            // be computed against the canonical spelling or every strip fails.
            // It rides this closure rather than the async body because
            // `canonicalize` is a blocking syscall, and one on a Tokio worker
            // is one too many (#6149).
            let workspace_root =
                std::fs::canonicalize(&workspace).unwrap_or_else(|_| workspace.clone());
            (sources, generated_fallback, ctx.warnings, workspace_root)
        })
        .await
        .map_err(|_| ApiError::internal("instruction source listing failed"))?;
    Ok(Json(WorkspaceInstructionsResponse {
        workspace: workspace_root.clone(),
        sources: sources
            .into_iter()
            .map(|source| WorkspaceInstructionSource {
                kind: instruction_source_kind_name(source.kind),
                status: instruction_source_status_name(source.status),
                // Forward slashes on every platform. `display()` emits the
                // native separator, which would make a wire field describing a
                // repo-relative path differ between a Windows and a Unix host
                // and force every client to branch on the server's OS. The
                // absolute `path` below stays native, because that one is only
                // meaningful on the machine that produced it.
                relative_path: source
                    .path
                    .strip_prefix(&workspace_root)
                    .ok()
                    .map(|relative| {
                        relative
                            .components()
                            .map(|part| part.as_os_str().to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("/")
                    }),
                scope_dir: source.scope_dir,
                path: source.path,
                exists: source.exists,
                bytes: source.bytes,
                warning: source.warning,
            })
            .collect(),
        foreign_imports,
        generated_fallback,
        global_budget_tokens: budgets.global_tokens,
        project_budget_tokens: budgets.project_tokens,
        static_guard_tokens: budgets.static_guard_tokens,
        usable_window_tokens: budgets.usable_window_tokens,
        warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_dependencies::ExternalTool as _;

    #[cfg(unix)]
    #[test]
    fn workspace_status_does_not_run_the_repository_fsmonitor() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo)?;
        let git = |args: &[&str]| Git::status(args, &repo).is_ok_and(|status| status.success());
        if !git(&["init", "-q"]) {
            return Ok(());
        }
        std::fs::write(repo.join("file.txt"), "hello\n")?;
        assert!(git(&["add", "file.txt"]));
        assert!(git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "init",
        ]));
        std::fs::write(repo.join("file.txt"), "hello\nworld\n")?;
        let marker = tmp.path().join("ran");
        let hook = tmp.path().join("fsmonitor.sh");
        std::fs::write(
            &hook,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )?;
        codewhale_config::private_directory::tighten_mode(&hook, 0o755)?;
        assert!(git(&["config", "core.fsmonitor", &hook.to_string_lossy()]));

        let status = collect_workspace_status(&repo);
        assert!(status.git_repo);
        assert_eq!(status.unstaged, 1);
        assert!(!marker.exists(), "the repository's fsmonitor hook ran");
        Ok(())
    }

    #[test]
    fn git_metadata_directory_is_refused_in_any_letter_case() {
        for raw in [
            ".git",
            ".git/config",
            ".GIT/config",
            ".Git/hooks/pre-commit",
            "sub/.gIt/HEAD",
        ] {
            let error = relative_request_path(raw, false).expect_err(raw);
            assert_eq!(error.status, StatusCode::FORBIDDEN, "{raw}");
        }
        for raw in [".github/workflows/ci.yml", "a.git/b", ".gitignore", "git"] {
            assert!(relative_request_path(raw, false).is_ok(), "{raw}");
        }
    }

    #[test]
    fn listing_hides_git_metadata_directory_in_any_letter_case() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        std::fs::create_dir_all(tmp.path().join(".Git"))?;
        std::fs::write(tmp.path().join("kept.txt"), "kept")?;
        let listing = list_workspace_directory(tmp.path(), FsPath::new(""), 100)
            .map_err(|error| anyhow::anyhow!(error.message))?;
        let names: Vec<&str> = listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["kept.txt"]);
        Ok(())
    }

    #[test]
    fn a_repository_without_commits_reports_its_branch() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path();
        assert!(Git::status(&["init", "--quiet"], repo)?.success());
        assert!(Git::status(&["symbolic-ref", "HEAD", "refs/heads/first"], repo)?.success());

        let status = collect_workspace_status(repo);
        assert!(status.git_repo);
        assert_eq!(status.branch.as_deref(), Some("first"));
        assert_eq!(status.head, None);
        Ok(())
    }

    #[test]
    fn workspace_file_search_reuses_discovery_ignores() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        std::fs::create_dir_all(root.join(".git"))?;
        std::fs::create_dir_all(root.join(".agents"))?;
        std::fs::create_dir_all(root.join("target"))?;
        std::fs::write(root.join(".gitignore"), ".agents/\ntarget/\nlocal.rs\n")?;
        std::fs::write(root.join(".ignore"), "blocked.rs\n")?;
        std::fs::write(root.join(".deepseekignore"), "private.rs\n")?;
        for name in [
            "local.rs",
            "blocked.rs",
            "private.rs",
            ".agents/guide.rs",
            "target/build.rs",
        ] {
            std::fs::write(root.join(name), "not returned")?;
        }
        let paths = collect_workspace_file_suggestions(&root.canonicalize()?, ".rs", 100);
        assert_eq!(paths, [".agents/guide.rs", "local.rs"]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn workspace_file_search_contains_symlinks_and_excludes_other_workspaces() -> anyhow::Result<()>
    {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("workspace");
        let other = tmp.path().join("workspace-other");
        std::fs::create_dir_all(&root)?;
        std::fs::create_dir_all(&other)?;
        std::fs::write(root.join("inside.rs"), "inside")?;
        std::fs::write(other.join("outside.rs"), "outside")?;
        symlink(root.join("inside.rs"), root.join("alias.rs"))?;
        symlink(other.join("outside.rs"), root.join("escape.rs"))?;
        symlink(&other, root.join("external-directory"))?;
        symlink(&other, root.join(".agents"))?;
        symlink(other.join("missing.rs"), root.join("broken.rs"))?;
        symlink(&root, root.join("loop"))?;
        let paths = collect_workspace_file_suggestions(&root.canonicalize()?, ".rs", 100);
        assert_eq!(paths, ["alias.rs", "inside.rs"]);
        Ok(())
    }
}
