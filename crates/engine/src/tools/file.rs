//! File system engines for the lowercase `read`, `write`, and `edit` primitives
//! plus deferred workspace helpers such as `list_dir`. The older `read_file`,
//! `write_file`, and `edit_file` names remain registered but hidden for
//! protocol clients that call them by name.
//!
//! These tools provide safe file system operations within the workspace,
//! with path validation to prevent escaping the workspace boundary.

use super::diff_format::make_unified_diff;
use super::rust_format::{NORMALIZED_NOTE, normalize_edit};
use super::spec::{
    ApprovalRequirement, RichToolResult, ToolCapability, ToolContext, ToolError, ToolResult,
    ToolSpec, optional_bool, optional_str, optional_u64, required_str,
};
use super::syntax_check::guard_edit;
use async_trait::async_trait;
use codewhale_tools::param_alias::{PATH_ALIASES, ParamAlias, alias, apply_param_aliases};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

// === Content-hash edit guards (#3979) ===

/// Format a file snapshot's content hash as `sha256:<hex>`.
///
/// The prefixed shape (rather than a bare hex digest) is deliberate: it is
/// self-describing in the transcript, and it makes an accidentally-truncated or
/// hand-invented value fail the equality check instead of matching by luck.
///
/// A file's hash is taken over its raw bytes, always before any windowing,
/// truncation, or rendering, so the value `read` reports is the value `write`,
/// `edit`, and `patch` verify.
pub fn content_hash(bytes: &[u8]) -> String {
    format!("sha256:{}", codewhale_runtime::hashing::sha256_hex(bytes))
}

/// Hash a file's bytes without holding the whole file in memory.
///
/// The read path streams a bounded window out of large files on purpose, so it
/// never has the full contents to hash. Digesting through a separate streaming
/// pass keeps that memory bound while still producing a hash over the entire
/// file — the only value an edit guard can verify against.
fn hash_reader_streaming(reader: &mut impl std::io::Read) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(format!(
        "sha256:{}",
        codewhale_runtime::hashing::hex_bytes(hasher.finalize())
    ))
}

/// The one-line header that reports a snapshot hash to the model.
///
/// This goes in `ToolResult::content`, not in `ToolResult::metadata`, and that
/// placement is the whole point. `metadata` never reaches the model: the wire
/// `ContentBlock::ToolResult` (`crates/core/src/request.rs`) has no field for
/// it, and the turn loop builds the tool message from `output.content` alone
/// (`crates/engine/src/core/engine/turn_loop.rs`). Metadata is for the TUI,
/// telemetry, and the approval/mutation receipts. A hash the model cannot read
/// is a guard the model cannot use, so it is rendered into the content — either
/// as an attribute on the `<file …>` envelope, or as this header line for the
/// unwrapped small-file read.
fn content_hash_header(hash: &str) -> String {
    format!("content_hash=\"{hash}\"\n")
}

/// Reject a mutation whose `expected_hash` does not describe the current file.
///
/// Callers must run this against the exact snapshot the mutation would be
/// applied to, and before anything is written. `None` (parameter absent) keeps
/// the pre-#3979 behavior untouched — the guard is opt-in.
fn verify_expected_hash(
    expected: Option<&str>,
    current_bytes: &[u8],
    action: &str,
    path_str: &str,
) -> Result<(), ToolError> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let actual = content_hash(current_bytes);
    if expected == actual {
        return Ok(());
    }
    Err(ToolError::execution_failed(format!(
        "File `{action}` refused: {path_str} changed since it was read. \
         expected_hash was {expected} but the file is now {actual}, so nothing was written. \
         Recovery: re-read the file with `read` (path=\"{path_str}\") to get the current contents \
         and its content_hash, then retry with the new hash."
    )))
}

fn verify_expected_snapshot(
    expected: &str,
    current_bytes: Option<&[u8]>,
    action: &str,
    path_str: &str,
) -> Result<(), ToolError> {
    let Some(current_bytes) = current_bytes else {
        return Err(ToolError::execution_failed(format!(
            "File `{action}` refused: expected_hash was supplied but {path_str} does not exist, so there is no snapshot to verify and nothing was written. Recovery: drop `expected_hash` to create the file, or read the intended path first."
        )));
    };
    verify_expected_hash(Some(expected), current_bytes, action, path_str)
}

pub(super) const DRY_RUN_DESCRIPTION: &str =
    "Preview the change as a diff without writing; reports the current content_hash.";

pub(super) const READ_COLUMN_DESCRIPTION: &str =
    "Start character (1-based) within each line, for continuing a truncated long line.";

/// Shared schema text for the optional guard parameter.
///
/// The hidden compatibility schema still has a byte budget, so this is only the
/// instruction the legacy caller needs: what to pass and what happens on a
/// mismatch. The rationale stays in doc comments rather than schema bytes.
pub(super) const EXPECTED_HASH_DESCRIPTION: &str =
    "Use content_hash from read metadata or a dry_run preview to refuse a stale write.";

// === Cross-harness parameter aliases ===

/// Edit-specific spellings. Ordered most- to least-common.
const EDIT_ALIASES: &[ParamAlias] = &[
    alias("old_string", "search"),
    alias("new_string", "replace"),
    alias("old_str", "search"),
    alias("new_str", "replace"),
    alias("oldText", "search"),
    alias("newText", "replace"),
    alias("old_text", "search"),
    alias("new_text", "replace"),
    alias("replacement", "replace"),
];

/// Read-window spellings. `offset`/`limit` and `line_offset`/`n_lines` both
/// name the same two numbers as CodeWhale's `start_line`/`max_lines` in widely
/// trained-on tool surfaces. A wrong guess here used to be ignored outright,
/// silently returning the head of the file instead of the window the model
/// asked for — a wrong answer shaped like a right one.
const READ_ALIASES: &[ParamAlias] = &[
    alias("offset", "start_line"),
    alias("line_offset", "start_line"),
    alias("limit", "max_lines"),
    alias("n_lines", "max_lines"),
    alias("num_lines", "max_lines"),
];

/// `file_search` spellings. `grep_files` names its result cap `max_results`;
/// `file_search` spells the same number `limit`. Folding it here keeps the
/// result-count cap a model asks for the cap it gets whichever name it reaches
/// for.
pub(super) const SEARCH_NAME_ALIASES: &[ParamAlias] = &[alias("max_results", "limit")];

/// `grep_files` spellings, mirroring `SEARCH_NAME_ALIASES` in the other
/// direction: a model that carries `file_search`'s `query` and `limit` across
/// to a content search means `pattern` and `max_results`.
pub(super) const SEARCH_CONTENT_ALIASES: &[ParamAlias] =
    &[alias("query", "pattern"), alias("limit", "max_results")];

// === Per-action parameter contracts ===

/// The parameter contract for one file tool.
///
/// #5209 taught `edit` to refuse a parameter it does not implement instead of
/// dropping it and returning a success-shaped receipt. Only `edit` learned it.
/// Every other action kept silently discarding unknown keys, and for a reader
/// that is the same failure wearing a quieter costume: a misspelled
/// `start_line` on `read` is dropped, the head of the file comes back, and
/// nothing in the response says the requested window was never honored — a
/// wrong answer shaped like a right one.
///
/// One table, one error shape, every action.
pub(super) struct ActionParams {
    /// Tool name the refusal names (`read`, `grep_files`, …).
    action: &'static str,
    /// Every parameter the action implements, canonical spellings only.
    /// Aliases are folded onto these by [`apply_param_aliases`] before
    /// validation runs, so they must not be listed here.
    allowed: &'static [&'static str],
    /// Parameters the action cannot run without.
    required: &'static [&'static str],
    /// `true` when exactly one of `required` is needed rather than all of
    /// them — `patch` accepts `patch`, `replace`, or `changes`.
    required_is_choice: bool,
}

const fn params(
    action: &'static str,
    allowed: &'static [&'static str],
    required: &'static [&'static str],
) -> ActionParams {
    ActionParams {
        action,
        allowed,
        required,
        required_is_choice: false,
    }
}

pub(super) const READ_PARAMS: ActionParams = params(
    "read",
    &["path", "start_line", "max_lines", "pages"],
    &["path"],
);

pub(super) const WRITE_PARAMS: ActionParams = params(
    "write",
    &["path", "content", "expected_hash", "line_ending"],
    &["path", "content"],
);

pub(super) const EDIT_PARAMS: ActionParams = params(
    "edit",
    &["path", "search", "replace", "expected_hash"],
    &["path", "search", "replace"],
);

pub(super) const LIST_PARAMS: ActionParams = params("list_dir", &["path"], &[]);

pub(super) const SEARCH_NAME_PARAMS: ActionParams = params(
    "file_search",
    &[
        "query",
        "path",
        "limit",
        "extensions",
        "exclude",
        "replace_default_excludes",
    ],
    &["query"],
);

pub(super) const SEARCH_CONTENT_PARAMS: ActionParams = params(
    "grep_files",
    &[
        "pattern",
        "path",
        "include",
        "exclude",
        "replace_default_excludes",
        "mode",
        "context_lines",
        "case_insensitive",
        "max_results",
    ],
    &["pattern"],
);

pub(super) const PATCH_PARAMS: ActionParams = ActionParams {
    action: "apply_patch",
    allowed: &[
        "path",
        "patch",
        "replace",
        "changes",
        "fuzz",
        "create_if_missing",
        "expected_hash",
    ],
    required: &["patch", "replace", "changes"],
    required_is_choice: true,
};

/// Render `names` as a backticked, comma-separated English list.
fn quoted_list(names: &[&str], conjunction: &str) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.as_slice() {
        [] => "none".to_string(),
        [only] => only.clone(),
        [first, second] => format!("{first} {conjunction} {second}"),
        [head @ .., last] => format!("{}, {conjunction} {last}", head.join(", ")),
    }
}

impl ActionParams {
    /// Reject parameter names this action does not implement.
    ///
    /// Must run *after* [`apply_param_aliases`], exactly as the `edit` path
    /// does. The alias lane's reasoning stands: translating an unambiguous
    /// synonym is better than refusing it, so by the time this runs every
    /// spelling with a known meaning has already been folded onto its
    /// canonical name. What is left is a name with no known meaning, where
    /// continuing would mean guessing which argument was intended — so it
    /// hard-errors rather than dropping the argument and reporting success.
    pub(super) fn reject_unknown(&self, input: &Value) -> Result<(), ToolError> {
        let action = self.action;
        let required = if self.required_is_choice {
            format!("one of {}", quoted_list(self.required, "or"))
        } else {
            quoted_list(self.required, "and")
        };

        let Some(obj) = input.as_object() else {
            return Err(ToolError::invalid_input(format!(
                "{action} input must be an object. Allowed parameters are {}. Required: {required}. The call was not performed.",
                quoted_list(self.allowed, "and"),
            )));
        };

        let unexpected: Vec<&str> = obj
            .keys()
            .map(String::as_str)
            .filter(|key| !self.allowed.contains(key))
            .collect();
        if !unexpected.is_empty() {
            return Err(ToolError::invalid_input(format!(
                "unexpected {action} parameter(s): {}. Allowed parameters are {}. Required: {required}. The call was not performed.",
                unexpected.join(", "),
                quoted_list(self.allowed, "and"),
            )));
        }

        Ok(())
    }

    /// A required parameter that is not also allowed would make the refusal
    /// self-contradicting: it would name an argument the same check rejects.
    #[cfg(test)]
    pub(super) fn assert_required_is_allowed(&self) {
        for name in self.required {
            assert!(
                self.allowed.contains(name),
                "{} requires `{name}` but does not allow it",
                self.action
            );
        }
    }
}

// === ReadFileTool ===

fn canonical_path_for_credential_guard(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    if let Ok(resolved) = fs::canonicalize(&absolute) {
        return resolved;
    }
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = absolute.as_path();
    while let Some(parent) = cursor.parent() {
        if let Some(name) = cursor.file_name() {
            suffix.push(name.to_os_string());
        }
        if let Ok(mut resolved) = fs::canonicalize(parent) {
            for name in suffix.iter().rev() {
                resolved.push(name);
            }
            return resolved;
        }
        cursor = parent;
    }
    absolute
}

fn config_backup_path_for_credential_guard(config_path: &Path) -> PathBuf {
    let mut file_name = config_path
        .file_name()
        .map(std::ffi::OsString::from)
        .unwrap_or_else(|| std::ffi::OsString::from(codewhale_config::CONFIG_FILE_NAME));
    file_name.push(".bak");
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(file_name)
}

fn is_config_or_backup(candidate: &Path, config_path: &Path) -> bool {
    let config_path = canonical_path_for_credential_guard(config_path);
    let backup_path =
        canonical_path_for_credential_guard(&config_backup_path_for_credential_guard(&config_path));
    codewhale_sandbox::read_guard::paths_match(candidate, &config_path)
        || codewhale_sandbox::read_guard::paths_match(candidate, &backup_path)
}

/// Resolve a model-supplied path for an in-process read, applying every read
/// guard in the one safe order: the deny-list on the caller's raw spelling
/// (so a denial never names a symlink target), then `resolve_path`, then the
/// credential-store check and the deny-list again on the resolved path.
///
/// Every tool that reads a file's content in-process and hands it (or a
/// derivative) to the model goes through this.
fn resolve_guarded_read_path(
    context: &ToolContext,
    raw: &str,
    tool: &str,
) -> Result<PathBuf, ToolError> {
    guard_read_path(context, raw, tool, ToolContext::resolve_path)
}

pub fn resolve_guarded_display_path(
    context: &ToolContext,
    raw: &str,
    tool: &str,
) -> Result<PathBuf, ToolError> {
    guard_read_path(context, raw, tool, ToolContext::resolve_read_path)
}

fn guard_read_path(
    context: &ToolContext,
    raw: &str,
    tool: &str,
    resolve: fn(&ToolContext, &str) -> Result<PathBuf, ToolError>,
) -> Result<PathBuf, ToolError> {
    let raw_path = Path::new(raw);
    enforce_read_denylist(raw_path, tool)?;
    if !raw_path.is_absolute() && super::spec::resolve_home_path(raw)?.is_none() {
        let workspace_candidate = context.workspace.join(raw_path);
        if is_codewhale_credential_path(&workspace_candidate) {
            return Err(ToolError::permission_denied(format!(
                "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
            )));
        }
        enforce_read_denylist_with_display(&workspace_candidate, raw_path, tool)?;
    }
    let path = if context.strict_workspace_confinement {
        context.resolve_path(raw)?
    } else {
        resolve(context, raw)?
    };
    if is_codewhale_credential_path(&path) {
        return Err(ToolError::permission_denied(format!(
            "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
        )));
    }
    enforce_read_denylist_with_display(&path, raw_path, tool)?;
    Ok(path)
}

/// Workspace-escape fallback for the read-only image tools (`read`,
/// `read_media`): admit `raw` only when it is exactly an image the user
/// attached in this session's prompts. See
/// [`crate::image_attach::resolve_user_attached_image`] for the admission
/// rule; the credential and deny-list guards still apply here. `Ok(None)`
/// means "not admitted" and the caller keeps its original refusal.
///
/// Known limit: a path the user mentioned only in prose, never attached, is
/// not admitted; `/trust add` remains the way to open a directory.
pub async fn user_attached_image_read_path(
    context: &ToolContext,
    raw: &str,
    tool: &str,
) -> Result<Option<PathBuf>, ToolError> {
    let Some(snapshot) = context.session_objects.as_ref() else {
        return Ok(None);
    };
    let references = crate::image_attach::user_attached_image_references(&snapshot.messages);
    if references.is_empty() {
        return Ok(None);
    }
    let raw_owned = raw.to_string();
    let admitted = tokio::task::spawn_blocking(move || {
        crate::image_attach::resolve_user_attached_image(&references, &raw_owned)
    })
    .await
    .map_err(|error| ToolError::execution_failed(format!("Failed to resolve {raw}: {error}")))?;
    let Some(path) = admitted else {
        return Ok(None);
    };
    if is_codewhale_credential_path(&path) {
        return Err(ToolError::permission_denied(format!(
            "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
        )));
    }
    enforce_read_denylist(&path, tool)?;
    Ok(Some(path))
}

/// Refuse a read the sandbox read deny-list blocks (S1).
///
/// `read_file`, `read`, and `read_media` all run *in-process*: they call
/// `std::fs` inside the harness, so `sandbox-exec` and `bwrap` never see them
/// and the OS-level deny rules do not apply. This is the enforcement point for
/// those tools, and the refusal is always an explicit error — never an empty
/// result, which would read as "the file is empty" and invite the model to
/// probe siblings.
pub fn enforce_read_denylist(path: &Path, tool: &str) -> Result<(), ToolError> {
    enforce_read_denylist_with_display(path, path, tool)
}

fn enforce_read_denylist_with_display(
    check_path: &Path,
    display_path: &Path,
    tool: &str,
) -> Result<(), ToolError> {
    let home_path = check_path
        .to_str()
        .map(super::spec::resolve_home_path)
        .transpose()?
        .flatten();
    if home_path
        .as_deref()
        .is_some_and(is_codewhale_credential_path)
    {
        return Err(ToolError::permission_denied(format!(
            "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
        )));
    }
    match codewhale_sandbox::read_guard::active().check(home_path.as_deref().unwrap_or(check_path))
    {
        Ok(()) => Ok(()),
        Err(mut denial) => {
            denial.requested = display_path.to_path_buf();
            let message = denial.message(tool);
            tracing::warn!(
                target: "codewhale::sandbox::read_guard",
                requested = %denial.requested.display(),
                via_symlink = denial.via_symlink,
                tool = tool,
                "sandbox read deny-list refused a read"
            );
            Err(ToolError::permission_denied(message))
        }
    }
}

pub fn working_set_read_allowed(path: &Path) -> bool {
    enforce_read_denylist(path, "working_set").is_ok()
}

/// Return whether `read_file` must refuse a CodeWhale-owned credential file.
///
/// This is deliberately scoped to the active config, the two conventional
/// config locations (including one-time backups), and CodeWhale's file-backed
/// secret-store directories. Other dotfiles remain readable. Model-bound
/// redaction is still required because shell tools can read these files and
/// arbitrary commands can print credentials without reading a file at all.
pub fn is_codewhale_credential_path(path: &Path) -> bool {
    let candidate = canonical_path_for_credential_guard(path);

    if let Ok(active_config) = codewhale_config::resolve_config_path(None)
        && is_config_or_backup(&candidate, &active_config)
    {
        return true;
    }

    // `CODEWHALE_HOME` relocates the *runtime* home; it is not a licence to read
    // the user's real `~/.codewhale/config.toml`. `codewhale_home()` returns the
    // override when one is set, so relying on it alone left the ambient store
    // unguarded whenever that variable pointed elsewhere. Keep the ambient root
    // in the set alongside the override, mirroring the deliberately
    // unconditional `~/.codewhale/secrets` entry in `sandbox::read_guard`
    // (read_guard.rs:481-487). `legacy_deepseek_home()` is already ambient by
    // construction (paths/src/lib.rs:183-185), so it needs no counterpart.
    let mut roots: Vec<PathBuf> = Vec::with_capacity(3);
    roots.extend(codewhale_config::codewhale_home().ok());
    roots.extend(codewhale_config::legacy_deepseek_home().ok());
    roots.extend(
        codewhale_paths::user_home().map(|home| home.join(codewhale_config::CODEWHALE_APP_DIR)),
    );
    for root in roots {
        if is_config_or_backup(&candidate, &root.join(codewhale_config::CONFIG_FILE_NAME)) {
            return true;
        }

        let secrets_dir = canonical_path_for_credential_guard(&root.join("secrets"));
        if codewhale_sandbox::read_guard::path_is_within(&candidate, &secrets_dir) {
            return true;
        }
    }

    false
}

// === small-contract-compatible primitive implementation helpers ===

const READ_DEFAULT_MAX_BYTES: usize = 50 * 1024;
pub(super) const READ_MIN_REQUEST_BYTES: usize = 64;
/// Default and maximum number of lines returned by one `read` call.
const READ_LIMIT_LINES: usize = 2_000;
/// Maximum characters returned for a single line; overflow is truncated
/// with a marker suffix.
const READ_MAX_LINE_CHARS: usize = 2_000;
/// Outer bound on the operator's process-wide `[workshop] read_result_max_bytes`
/// override for text windows.
pub(super) const READ_RESULT_ABSOLUTE_MAX_BYTES: usize = 2 * 1024 * 1024;

/// Whole-source processing bound, independent of the model-visible read budget.
/// Verified file readers accept only regular, single-link files.
const CONTRACT_FILE_MAX_BYTES: usize = 16 * 1024 * 1024;

fn check_contract_file_size(size: usize) -> Result<(), ToolError> {
    if size > CONTRACT_FILE_MAX_BYTES {
        return Err(ToolError::execution_failed(
            "File content exceeds the supported 16 MiB processing cap. Split or export a smaller file, or use an appropriate separately authorized tool.",
        ));
    }
    Ok(())
}

fn check_contract_cancelled(token: Option<&CancellationToken>) -> Result<(), ToolError> {
    if token.is_some_and(CancellationToken::is_cancelled) {
        return Err(ToolError::cancelled("Operation aborted"));
    }
    Ok(())
}

/// Read at most cap+1 actual bytes, including files that grow after metadata.
/// Cancellation is polled between bounded reads; it cannot interrupt an OS
/// syscall already in progress. This worker never mutates the file.
pub(super) fn read_contract_source(
    reader: &mut impl std::io::Read,
    cancel: Option<&CancellationToken>,
) -> Result<Vec<u8>, ToolError> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 64 * 1024];
    loop {
        check_contract_cancelled(cancel)?;
        let remaining = CONTRACT_FILE_MAX_BYTES + 1 - bytes.len();
        let read_len = remaining.min(chunk.len());
        let count = match reader.read(&mut chunk[..read_len]) {
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(ToolError::execution_failed(format!(
                    "Failed to read file: {error}"
                )));
            }
        };
        check_contract_cancelled(cancel)?;
        if count == 0 {
            return Ok(bytes);
        }
        bytes.extend_from_slice(&chunk[..count]);
        check_contract_file_size(bytes.len())?;
    }
}

fn map_contract_open_error(
    error: std::io::Error,
    display_path: &Path,
    writable: bool,
) -> ToolError {
    let is_eloop = {
        #[cfg(unix)]
        {
            error.raw_os_error() == Some(libc::ELOOP)
        }
        #[cfg(not(unix))]
        {
            false
        }
    };
    if !is_eloop
        && fs::symlink_metadata(display_path).is_ok_and(|meta| {
            meta.is_dir() && !codewhale_util::path_identity::metadata_is_link_or_reparse(&meta)
        })
    {
        return if writable {
            ToolError::execution_failed(format!(
                "Could not edit {}: path is a directory, not a file",
                display_path.display()
            ))
        } else {
            ToolError::execution_failed(format!(
                "Failed to read {}: path is a directory; use file_search or list_dir to see its files",
                display_path.display()
            ))
        };
    }
    if writable && error.kind() == std::io::ErrorKind::PermissionDenied {
        return ToolError::execution_failed(format!(
            "Could not edit file {}: target must be readable and writable ({error})",
            display_path.display()
        ));
    }
    if is_confined_policy_error(&error) {
        return map_confined_io_error(error, display_path, if writable { "edit" } else { "read" });
    }
    if writable {
        ToolError::execution_failed(format!(
            "Could not edit file {}: target must be readable and writable ({error})",
            display_path.display()
        ))
    } else {
        ToolError::execution_failed(format!(
            "Failed to read {}: {error}",
            display_path.display()
        ))
    }
}

async fn load_contract_source(
    plan: ReadOpenPlan,
    writable: bool,
    context: &ToolContext,
) -> Result<Option<Vec<u8>>, ToolError> {
    check_file_operation_cancelled(context)?;
    let cancel = context.cancel_token.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        check_contract_cancelled(cancel.as_ref())?;
        let mut file = match &plan.target {
            ReadOpenTarget::Workspace {
                workspace_canonical,
                relative,
                display_path,
            } => {
                if relative.as_os_str().is_empty() {
                    return Err(if writable {
                        ToolError::execution_failed(format!(
                            "Could not edit {}: path is a directory, not a file",
                            display_path.display()
                        ))
                    } else {
                        ToolError::execution_failed(format!(
                            "Failed to read {}: path is a directory; use file_search or list_dir to see its files",
                            display_path.display()
                        ))
                    });
                }
                let ws = match codewhale_util::files::WorkspaceFile::open_shared(
                    workspace_canonical,
                    relative,
                    false,
                ) {
                    Ok(ws) => ws,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    Err(error) => {
                        return Err(map_confined_io_error(
                            error,
                            display_path,
                            if writable { "edit" } else { "read" },
                        ));
                    }
                };
                let open_result = if writable {
                    ws.open_update(false, false)
                } else {
                    ws.open_file_shared()
                };
                match open_result {
                    Ok(file) => file,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    Err(error) => {
                        return Err(map_contract_open_error(error, display_path, writable));
                    }
                }
            }
            ReadOpenTarget::Outside { path } => {
                match open_outside_regular_file_with_write(path, true, writable) {
                    Ok(file) => file,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    Err(error) => return Err(map_contract_open_error(error, path, writable)),
                }
            }
        };
        verify_opened_read_file(&file, &plan.boundary)?;
        let metadata = file
            .metadata()
            .map_err(|error| map_contract_open_error(error, &plan.file_path, writable))?;
        if metadata.len() > CONTRACT_FILE_MAX_BYTES as u64 {
            check_contract_file_size(CONTRACT_FILE_MAX_BYTES + 1)?;
        }
        read_contract_source(&mut file, cancel.as_ref()).map(Some)
    });
    let result = if let Some(cancel) = context.cancel_token.as_ref() {
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(ToolError::cancelled("Operation aborted")),
            result = &mut worker => result,
        }
    } else {
        worker.await
    };
    result.map_err(|error| ToolError::execution_failed(format!("File read task: {error}")))?
}

/// Resolve the byte cap for one `read` call: the operator's process-wide
/// `[workshop] read_result_max_bytes` override, clamped into
/// `[READ_DEFAULT_MAX_BYTES, READ_RESULT_ABSOLUTE_MAX_BYTES]` (2 MiB), or
/// [`READ_DEFAULT_MAX_BYTES`] when unset.
fn effective_read_max_bytes() -> usize {
    codewhale_runtime::active_workshop::active_read_result_max_bytes()
        .map_or(READ_DEFAULT_MAX_BYTES, |configured| {
            configured.clamp(READ_DEFAULT_MAX_BYTES, READ_RESULT_ABSOLUTE_MAX_BYTES)
        })
}

type FileMutationMutex = AsyncMutex<()>;

/// File primitives can also be invoked outside the native engine's global
/// execution lock (for example by an embedded host). Keep writes to one path
/// ordered in those hosts without exposing any locking ceremony in the tool
/// schema or result.
fn file_mutation_lock(path: &Path) -> Result<Arc<FileMutationMutex>, ToolError> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<FileMutationMutex>>>> = OnceLock::new();
    let locks = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut locks = locks.lock().map_err(|_| {
        ToolError::execution_failed(
            "file mutation queue is unavailable because its lock was poisoned",
        )
    })?;
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(path).and_then(Weak::upgrade) {
        return Ok(lock);
    }
    let lock = Arc::new(AsyncMutex::new(()));
    locks.insert(path.to_path_buf(), Arc::downgrade(&lock));
    Ok(lock)
}

async fn acquire_file_mutation(
    path: &Path,
    context: &ToolContext,
) -> Result<OwnedMutexGuard<()>, ToolError> {
    let lock = file_mutation_lock(path)?;
    if let Some(cancel) = context.cancel_token.as_ref() {
        tokio::select! {
            guard = lock.lock_owned() => Ok(guard),
            () = cancel.cancelled() => Err(ToolError::cancelled("Operation aborted")),
        }
    } else {
        Ok(lock.lock_owned().await)
    }
}

/// Atomic workspace write on the blocking pool: temp create plus fsync plus
/// rename (and a retry loop on Windows) must not park a Tokio worker
/// (blocking-call convention, #6149). Error shape matches the historical
/// inline call.
pub(super) async fn run_blocking_write_atomic(
    path: &Path,
    contents: Vec<u8>,
) -> Result<(), ToolError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        codewhale_util::utils::write_atomic_workspace(&path, &contents).map_err(|e| {
            ToolError::execution_failed(format!("Failed to write {}: {e}", path.display()))
        })
    })
    .await
    .map_err(|e| ToolError::execution_failed(format!("File write task: {e}")))??;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfinedFileId {
    #[cfg(unix)]
    Unix { dev: u64, ino: u64 },
    #[cfg(windows)]
    Windows { volume: u32, index: u64 },
    #[cfg(all(not(unix), not(windows)))]
    Unsupported,
}

fn confined_file_id(file: &fs::File) -> std::io::Result<ConfinedFileId> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let meta = file.metadata()?;
        Ok(ConfinedFileId::Unix {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(windows)]
    {
        let identity = codewhale_util::path_identity::windows_file_identity(file)?;
        Ok(ConfinedFileId::Windows {
            volume: identity.volume,
            index: identity.index,
        })
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = file;
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

fn is_confined_policy_error(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::ELOOP) {
        return true;
    }
    #[cfg(windows)]
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    matches!(
        error.kind(),
        std::io::ErrorKind::InvalidInput
            | std::io::ErrorKind::InvalidData
            | std::io::ErrorKind::AlreadyExists
    )
}

fn map_confined_io_error(error: std::io::Error, path: &Path, action: &str) -> ToolError {
    if is_confined_policy_error(&error) {
        return ToolError::permission_denied(format!(
            "{action} refused symlink or confined path constraint for {}: {error}",
            path.display()
        ));
    }
    ToolError::execution_failed(format!("Failed to {action} {}: {error}", path.display()))
}

enum ConfinedPrior {
    Missing,
    Existing { bytes: Vec<u8>, id: ConfinedFileId },
}

fn write_uses_confined_io(context: &ToolContext) -> bool {
    context.strict_workspace_confinement
        || (!context.trust_mode
            && !context.follow_symlinks
            && context.trusted_external_paths.is_empty())
}

async fn resolve_confined_target_async(
    context: &ToolContext,
    raw: &str,
    allow_root_dot: bool,
) -> Result<(PathBuf, PathBuf), ToolError> {
    let workspace_canonical =
        tokio::fs::canonicalize(&context.workspace)
            .await
            .map_err(|error| {
                ToolError::execution_failed(format!(
                    "Failed to canonicalize workspace {}: {error}",
                    context.workspace.display()
                ))
            })?;
    let relative =
        super::spec::resolve_confined_target(context, &workspace_canonical, raw, allow_root_dot)?;
    Ok((workspace_canonical, relative))
}

fn resolve_confined_target_sync(
    context: &ToolContext,
    raw: &str,
    allow_root_dot: bool,
) -> Result<(PathBuf, PathBuf), ToolError> {
    let workspace_canonical = fs::canonicalize(&context.workspace).map_err(|error| {
        ToolError::execution_failed(format!(
            "Failed to canonicalize workspace {}: {error}",
            context.workspace.display()
        ))
    })?;
    let relative =
        super::spec::resolve_confined_target(context, &workspace_canonical, raw, allow_root_dot)?;
    Ok((workspace_canonical, relative))
}

async fn load_confined_prior_file(
    workspace_canonical: &Path,
    relative: &Path,
    display_path: &Path,
    tool: &'static str,
    raw_spelling: &str,
    max_bytes: Option<usize>,
    context: &ToolContext,
) -> Result<ConfinedPrior, ToolError> {
    check_file_operation_cancelled(context)?;
    let workspace = workspace_canonical.to_path_buf();
    let relative = relative.to_path_buf();
    let display = display_path.to_path_buf();
    let boundary = OpenedReadBoundary::from_context(
        context,
        tool,
        raw_spelling,
        workspace_canonical.to_path_buf(),
        None,
        false,
    )
    .await;
    let cancel = context.cancel_token.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        use std::io::Read as _;
        check_contract_cancelled(cancel.as_ref())?;
        let ws =
            match codewhale_util::files::WorkspaceFile::open_shared(&workspace, &relative, false) {
                Ok(ws) => ws,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(ConfinedPrior::Missing);
                }
                Err(error) => return Err(map_confined_io_error(error, &display, "inspect")),
            };
        let mut file = match ws.open_file() {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ConfinedPrior::Missing);
            }
            Err(error) => return Err(map_confined_io_error(error, &display, "read")),
        };
        verify_opened_read_file(&file, &boundary)?;
        let id = confined_file_id(&file)
            .map_err(|error| map_confined_io_error(error, &display, "inspect"))?;
        let bytes = if let Some(cap) = max_bytes {
            let meta = file
                .metadata()
                .map_err(|error| map_confined_io_error(error, &display, "read"))?;
            if meta.len() > cap as u64 {
                check_contract_file_size(CONTRACT_FILE_MAX_BYTES + 1)?;
            }
            read_contract_source(&mut file, cancel.as_ref())?
        } else {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|error| map_confined_io_error(error, &display, "read"))?;
            bytes
        };
        Ok(ConfinedPrior::Existing { bytes, id })
    });
    let result = if let Some(cancel) = context.cancel_token.as_ref() {
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(ToolError::cancelled("Operation aborted")),
            result = &mut worker => result,
        }
    } else {
        worker.await
    };
    result.map_err(|error| ToolError::execution_failed(format!("File read task: {error}")))?
}

async fn commit_confined_write(
    workspace_canonical: &Path,
    relative: &Path,
    display_path: &Path,
    expected_id: Option<ConfinedFileId>,
    contents: Vec<u8>,
) -> Result<(), ToolError> {
    let workspace = workspace_canonical.to_path_buf();
    let relative = relative.to_path_buf();
    let display = display_path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let create = expected_id.is_none();
        let ws = codewhale_util::files::WorkspaceFile::open_shared(&workspace, &relative, create)
            .map_err(|error| map_confined_io_error(error, &display, "write"))?;
        match expected_id {
            None => ws
                .publish(&contents)
                .map_err(|error| map_confined_io_error(error, &display, "write")),
            Some(prior_id) => {
                let probe = ws
                    .identity_probe()
                    .map_err(|error| map_confined_io_error(error, &display, "write"))?;
                let current_id = confined_file_id(&probe)
                    .map_err(|error| map_confined_io_error(error, &display, "write"))?;
                if current_id != prior_id {
                    return Err(ToolError::permission_denied(format!(
                        "write target changed before replacement: {}",
                        display.display()
                    )));
                }
                drop(probe);
                ws.replace(&contents)
                    .map_err(|error| map_confined_io_error(error, &display, "write"))
            }
        }
    })
    .await
    .map_err(|error| ToolError::execution_failed(format!("File write task: {error}")))?
}

fn check_file_operation_cancelled(context: &ToolContext) -> Result<(), ToolError> {
    check_contract_cancelled(context.cancel_token.as_ref())
}

/// One `mutation.files[]` receipt entry. `size` and `sha256` describe the
/// exact bytes this call wrote, recorded where they were written so a turn's
/// artifact reference never has to re-read (and race) the disk. `sha256` is
/// plain lowercase hex: the same value `GET /v1/workspace/files/read` reports
/// as `revision`.
pub fn mutation_file_entry(path: &str, outcome: &str, written: Option<&[u8]>) -> Value {
    let mut entry = json!({ "path": path, "outcome": outcome });
    if let Some(bytes) = written {
        entry["size"] = json!(bytes.len());
        entry["sha256"] = json!(codewhale_runtime::hashing::sha256_hex(bytes));
    }
    entry
}

const CONTRACT_DIFF_MAX_LINES: usize = 120;
const CONTRACT_DIFF_MAX_BYTES: usize = 6 * 1024;
const CONTRACT_CREATE_PREVIEW_MAX_LINES: usize = 24;
const CONTRACT_CREATE_PREVIEW_MAX_BYTES: usize = 1536;

fn truncate_utf8_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn format_contract_mutation_content(
    summary: &str,
    outcome: &str,
    after: &str,
    diff: &str,
) -> String {
    let trimmed = diff.trim_end_matches('\n');
    if trimmed.is_empty() {
        return summary.to_string();
    }
    let (max_lines, max_bytes) = if outcome == "created" {
        (
            CONTRACT_CREATE_PREVIEW_MAX_LINES,
            CONTRACT_CREATE_PREVIEW_MAX_BYTES,
        )
    } else {
        (CONTRACT_DIFF_MAX_LINES, CONTRACT_DIFF_MAX_BYTES)
    };
    let mut total_lines = 0usize;
    let mut added = 0usize;
    let mut removed = 0usize;
    for line in trimmed.lines() {
        total_lines += 1;
        if line.starts_with('+') && !line.starts_with("+++ ") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("--- ") {
            removed += 1;
        }
    }
    if total_lines <= max_lines && trimmed.len() <= max_bytes {
        return format!("{summary}\n{trimmed}");
    }
    let mut preview = String::new();
    let mut kept_lines = 0usize;
    for line in trimmed.lines() {
        if kept_lines >= max_lines {
            break;
        }
        let sep = usize::from(!preview.is_empty());
        if preview.len() + sep + line.len() > max_bytes {
            if preview.is_empty() {
                preview.push_str(truncate_utf8_prefix(line, max_bytes));
                preview.push_str("...");
                kept_lines = 1;
            }
            break;
        }
        if !preview.is_empty() {
            preview.push('\n');
        }
        preview.push_str(line);
        kept_lines += 1;
    }
    let note = if outcome == "created" {
        format!(
            "... (diff truncated: created file has {} lines, {} bytes; showing {kept_lines} of {total_lines} diff lines)",
            after.lines().count(),
            after.len()
        )
    } else {
        format!(
            "... (diff truncated: showing {kept_lines} of {total_lines} lines; +{added}/-{removed} changed lines total)"
        )
    };
    if preview.is_empty() {
        format!("{summary}\n{note}")
    } else {
        format!("{summary}\n{preview}\n{note}")
    }
}

fn contract_mutation_result(
    requested_path: &str,
    before: &str,
    after: &str,
    written: &[u8],
    outcome: &str,
    summary: String,
) -> ToolResult {
    let diff = make_unified_diff(requested_path, before, after);
    let content = format_contract_mutation_content(&summary, outcome, after, &diff);
    ToolResult::success(content).with_metadata(json!({
        "event": "file.mutation",
        "mutation": {
            "diff": diff,
            "files": [mutation_file_entry(requested_path, outcome, Some(written))],
            "renames": []
        }
    }))
}

fn contract_dry_run_result(
    requested_path: &str,
    prior: Option<&[u8]>,
    before: &str,
    after: &str,
    written: &[u8],
    action: &str,
) -> ToolResult {
    let diff = make_unified_diff(requested_path, before, after);
    let outcome = if prior.is_some() {
        "updated"
    } else {
        "created"
    };
    let hash = prior.map(content_hash);
    let mut summary = format!(
        "Dry run: `{action}` would {} {requested_path} ({} bytes); nothing was written.",
        if prior.is_some() { "update" } else { "create" },
        written.len()
    );
    if let Some(hash) = hash.as_deref() {
        summary.push_str(&format!(
            " Current content_hash=\"{hash}\"; pass it as expected_hash to apply exactly this change."
        ));
    }
    let content = format_contract_mutation_content(&summary, outcome, after, &diff);
    ToolResult::success(content).with_metadata(json!({
        "dry_run": true,
        "outcome": outcome,
        "diff": diff,
        "content_hash": hash,
        "size": written.len(),
        "sha256": codewhale_runtime::hashing::sha256_hex(written)
    }))
}

pub(super) fn reject_primitive_unknown(
    input: &Value,
    tool: &str,
    allowed: &[&str],
) -> Result<(), ToolError> {
    let object = input
        .as_object()
        .ok_or_else(|| ToolError::invalid_input(format!("{tool} input must be an object")))?;
    let unexpected = object
        .keys()
        .filter(|key| !allowed.contains(&key.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    if unexpected.is_empty() {
        return Ok(());
    }
    Err(ToolError::invalid_input(format!(
        "unexpected {tool} parameter(s): {}",
        unexpected.join(", ")
    )))
}

fn contract_nonnegative_int(input: &Value, key: &str) -> Result<Option<usize>, ToolError> {
    let Some(value) = input.get(key) else {
        return Ok(None);
    };
    let number = codewhale_tools::json_nonnegative_integer(value)
        .ok_or_else(|| ToolError::invalid_input(format!("{key} must be a non-negative integer")))?;
    usize::try_from(number)
        .map(Some)
        .map_err(|_| ToolError::invalid_input(format!("{key} exceeds platform range")))
}

fn primitive_image_mime(bytes: &[u8]) -> Option<&'static str> {
    crate::image_attach::sniff_media_type(bytes).or_else(|| {
        (bytes.starts_with(b"BM") && bytes.get(6..10) == Some(&[0; 4][..])).then_some("image/bmp")
    })
}

/// A leading UTF-16 byte-order mark: `read` decodes UTF-8 only, so such a
/// file would come back as mojibake even when the text that follows happens
/// to avoid NULs (the UTF-32 BOMs carry NULs themselves and are caught by
/// the NUL scan).
fn contract_read_payload_starts_with_utf16_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF])
}

/// A payload the contract reader must refuse rather than decode lossily.
/// Any NUL anywhere marks a binary container (zip-based Office documents,
/// OLE2, executables, images without a sniffable magic) or UTF-16 text,
/// whose ASCII range carries a NUL per code unit. The scan covers the
/// complete payload, mirroring the web extractor's `reject_binary_nul` —
/// neither a BOM nor a late byte may bypass the guard — because this path
/// already holds the whole file in memory and the lossy decode touches
/// every byte anyway, so a bounded window would only weaken the check. The
/// guard remains a heuristic for everything else: a binary with no NUL and
/// no UTF-16 BOM passes (most zips and executables carry a NUL early; a
/// PDF's magic is ASCII and only its inner objects are binary, and it takes
/// the extractor branch before this check runs). Known limit: BOM-less
/// UTF-16 text (CJK code units encode NUL-free) slips past and decodes as
/// CJK mojibake. Single stray high bytes are left to the lossy decode —
/// Latin-1 text with `ÿ` is still text.
fn contract_read_payload_is_binary(bytes: &[u8]) -> bool {
    bytes.contains(&0)
}

#[derive(Debug)]
struct ContractReadWindow {
    content: String,
    shown_lines: usize,
    truncated_by_bytes: bool,
    line_truncated: bool,
    continue_at: Option<(usize, usize)>,
}

fn skip_line_chars(line: &str, skip: usize) -> &str {
    if skip == 0 {
        return line;
    }
    line.char_indices()
        .nth(skip)
        .map_or("", |(byte_index, _)| &line[byte_index..])
}

fn contract_read_window(
    content: &str,
    first_line: usize,
    selected_lines: usize,
    last_line_has_lf: bool,
    max_bytes: usize,
    skip_chars: usize,
) -> ContractReadWindow {
    let mut window = ContractReadWindow {
        content: String::new(),
        shown_lines: 0,
        truncated_by_bytes: false,
        line_truncated: false,
        continue_at: None,
    };
    if selected_lines == 0 {
        return window;
    }
    for (idx, raw_line) in content.split('\n').take(selected_lines).enumerate() {
        let has_lf = idx + 1 < selected_lines || last_line_has_lf;
        let line = if has_lf {
            raw_line.strip_suffix('\r').unwrap_or(raw_line)
        } else {
            raw_line
        };
        let line = skip_line_chars(line, skip_chars);
        let mut text = truncate_read_line(line);
        let mut suffix = if text.len() < line.len() {
            Cow::Owned(format!(
                "... [line truncated at {READ_MAX_LINE_CHARS} chars]"
            ))
        } else {
            Cow::Borrowed("")
        };
        let line_no = first_line + idx;
        let prefix = format!("{line_no}: ");
        let separator_bytes = usize::from(window.shown_lines > 0);
        let bytes = separator_bytes + prefix.len() + text.len() + suffix.len();
        if window.content.len().saturating_add(bytes) > max_bytes {
            if window.shown_lines > 0 {
                window.truncated_by_bytes = true;
                break;
            }
            suffix = Cow::Borrowed("... [line truncated by byte budget]");
            text = truncate_utf8_prefix(text, max_bytes - prefix.len() - suffix.len());
        }
        if window.shown_lines > 0 {
            window.content.push('\n');
        }
        window.content.push_str(&prefix);
        window.content.push_str(text);
        window.content.push_str(&suffix);
        window.shown_lines += 1;
        if !suffix.is_empty() && window.continue_at.is_none() {
            window.continue_at = Some((line_no, skip_chars + text.chars().count() + 1));
        }
        window.line_truncated |= !suffix.is_empty();
    }
    window
}

fn truncate_read_line(line: &str) -> &str {
    if line.len() <= READ_MAX_LINE_CHARS {
        return line;
    }
    line.char_indices()
        .nth(READ_MAX_LINE_CHARS)
        .map_or(line, |(byte_index, _)| &line[..byte_index])
}

#[cfg(target_vendor = "apple")]
fn opened_file_canonical_path(file: &fs::File) -> std::io::Result<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::fd::AsRawFd as _;
    use std::os::unix::ffi::OsStrExt as _;

    let mut buffer = [0_u8; libc::PATH_MAX as usize];
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    let path = CStr::from_bytes_until_nul(&buffer).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "opened file path was not NUL-terminated",
        )
    })?;
    Ok(PathBuf::from(OsStr::from_bytes(path.to_bytes())))
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn opened_file_canonical_path(file: &fs::File) -> std::io::Result<PathBuf> {
    use std::os::fd::AsRawFd as _;

    fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(windows)]
fn opened_file_canonical_path(file: &fs::File) -> std::io::Result<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };

    let handle = file.as_raw_handle();
    let flags = FILE_NAME_NORMALIZED | VOLUME_NAME_DOS;
    let needed = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, flags) };
    if needed == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut buffer = vec![0_u16; needed as usize + 1];
    let written = unsafe {
        GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, flags)
    };
    if written == 0 || written as usize >= buffer.len() {
        return Err(std::io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(
        &buffer[..written as usize],
    )))
}

#[cfg(all(not(unix), not(windows)))]
fn opened_file_canonical_path(_file: &fs::File) -> std::io::Result<PathBuf> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}

fn opened_path_candidates(fd_path: PathBuf) -> Vec<PathBuf> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        const DELETED_SUFFIX: &[u8] = b" (deleted)";
        let bytes = fd_path.as_os_str().as_bytes();
        if let Some(stripped) = bytes.strip_suffix(DELETED_SUFFIX)
            && !stripped.is_empty()
            && !fd_path.exists()
        {
            return vec![PathBuf::from(OsStr::from_bytes(stripped)), fd_path];
        }
    }
    vec![fd_path]
}

#[derive(Clone)]
pub(super) struct OpenedReadBoundary {
    tool: &'static str,
    raw_spelling: PathBuf,
    trust_mode: bool,
    strict_workspace_confinement: bool,
    workspace_canonical: PathBuf,
    allowed_roots: Vec<PathBuf>,
    exact_allowed_file: Option<PathBuf>,
}

impl OpenedReadBoundary {
    pub(super) async fn from_context(
        context: &ToolContext,
        tool: &'static str,
        raw_spelling: &str,
        workspace_canonical: PathBuf,
        exact_allowed_file: Option<PathBuf>,
        allow_read_only_roots: bool,
    ) -> Self {
        let mut allowed_roots = Vec::new();
        if !context.strict_workspace_confinement {
            let extra_roots = if allow_read_only_roots {
                context.read_only_roots.as_slice()
            } else {
                &[]
            };
            let roots = context
                .trusted_external_paths
                .iter()
                .chain(extra_roots.iter());
            for root in roots {
                let canonical = tokio::fs::canonicalize(root)
                    .await
                    .unwrap_or_else(|_| root.clone());
                allowed_roots.push(canonical);
            }
        }
        let exact_allowed_file = match exact_allowed_file {
            Some(path) => Some(tokio::fs::canonicalize(&path).await.unwrap_or(path)),
            None => None,
        };
        Self {
            tool,
            raw_spelling: PathBuf::from(raw_spelling),
            trust_mode: context.trust_mode,
            strict_workspace_confinement: context.strict_workspace_confinement,
            workspace_canonical,
            allowed_roots,
            exact_allowed_file,
        }
    }

    fn from_context_sync(
        context: &ToolContext,
        tool: &'static str,
        raw_spelling: &str,
        workspace_canonical: PathBuf,
        exact_allowed_file: Option<PathBuf>,
        allow_read_only_roots: bool,
    ) -> Self {
        let mut allowed_roots = Vec::new();
        if !context.strict_workspace_confinement {
            let extra_roots = if allow_read_only_roots {
                context.read_only_roots.as_slice()
            } else {
                &[]
            };
            let roots = context
                .trusted_external_paths
                .iter()
                .chain(extra_roots.iter());
            for root in roots {
                let canonical = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
                allowed_roots.push(canonical);
            }
        }
        let exact_allowed_file =
            exact_allowed_file.map(|path| fs::canonicalize(&path).unwrap_or(path));
        Self {
            tool,
            raw_spelling: PathBuf::from(raw_spelling),
            trust_mode: context.trust_mode,
            strict_workspace_confinement: context.strict_workspace_confinement,
            workspace_canonical,
            allowed_roots,
            exact_allowed_file,
        }
    }
}

fn verify_opened_read_file(
    file: &fs::File,
    boundary: &OpenedReadBoundary,
) -> Result<PathBuf, ToolError> {
    let fd_path = opened_file_canonical_path(file).map_err(|error| {
        ToolError::permission_denied(format!(
            "{} could not verify opened file path for {}: {error}",
            boundary.tool,
            boundary.raw_spelling.display()
        ))
    })?;
    for candidate in opened_path_candidates(fd_path.clone()) {
        if is_codewhale_credential_path(&candidate) {
            return Err(ToolError::permission_denied(format!(
                "{} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection",
                boundary.tool
            )));
        }
        enforce_read_denylist_with_display(&candidate, &boundary.raw_spelling, boundary.tool)?;
        let within_workspace = !boundary.workspace_canonical.as_os_str().is_empty()
            && codewhale_sandbox::read_guard::path_is_within(
                &candidate,
                &boundary.workspace_canonical,
            );
        let within_allowed_root = !boundary.strict_workspace_confinement
            && boundary
                .allowed_roots
                .iter()
                .any(|root| codewhale_sandbox::read_guard::path_is_within(&candidate, root));
        let matches_exact_allowed = boundary
            .exact_allowed_file
            .as_deref()
            .is_some_and(|allowed| codewhale_sandbox::read_guard::paths_match(&candidate, allowed));
        let trust_allowed = !boundary.strict_workspace_confinement && boundary.trust_mode;
        if !(within_workspace || within_allowed_root || matches_exact_allowed || trust_allowed) {
            return Err(ToolError::permission_denied(format!(
                "{} refused opened file outside allowed roots for {}",
                boundary.tool,
                boundary.raw_spelling.display()
            )));
        }
    }
    Ok(fd_path)
}

#[derive(Clone)]
enum ReadOpenTarget {
    Workspace {
        workspace_canonical: PathBuf,
        relative: PathBuf,
        display_path: PathBuf,
    },
    Outside {
        path: PathBuf,
    },
}

#[derive(Clone)]
pub(super) struct ReadOpenPlan {
    target: ReadOpenTarget,
    pub(super) file_path: PathBuf,
    boundary: OpenedReadBoundary,
}

fn build_read_open_target(workspace_canonical: &Path, file_path: &Path) -> ReadOpenTarget {
    if !workspace_canonical.as_os_str().is_empty()
        && let Ok(relative) = file_path.strip_prefix(workspace_canonical)
        && (relative.as_os_str().is_empty() || codewhale_util::files::path_is_confined(relative))
    {
        ReadOpenTarget::Workspace {
            workspace_canonical: workspace_canonical.to_path_buf(),
            relative: relative.to_path_buf(),
            display_path: file_path.to_path_buf(),
        }
    } else {
        ReadOpenTarget::Outside {
            path: file_path.to_path_buf(),
        }
    }
}

pub(super) async fn resolve_read_open_plan(
    context: &ToolContext,
    raw: &str,
    tool: &'static str,
    allow_user_attached_image: bool,
    allow_read_only_roots: bool,
) -> Result<ReadOpenPlan, ToolError> {
    if context.strict_workspace_confinement {
        enforce_read_denylist(Path::new(raw), tool)?;
        let (workspace_canonical, relative) =
            resolve_confined_target_async(context, raw, false).await?;
        let file_path = workspace_canonical.join(&relative);
        if is_codewhale_credential_path(&file_path) {
            return Err(ToolError::permission_denied(format!(
                "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
            )));
        }
        enforce_read_denylist_with_display(&file_path, Path::new(raw), tool)?;
        let boundary = OpenedReadBoundary::from_context(
            context,
            tool,
            raw,
            workspace_canonical.clone(),
            None,
            allow_read_only_roots,
        )
        .await;
        return Ok(ReadOpenPlan {
            target: ReadOpenTarget::Workspace {
                workspace_canonical,
                relative,
                display_path: file_path.clone(),
            },
            file_path,
            boundary,
        });
    }

    let mut exact_allowed_file = None;
    let resolved = if allow_read_only_roots {
        resolve_guarded_display_path(context, raw, tool)
    } else {
        resolve_guarded_read_path(context, raw, tool)
    };
    let file_path = match resolved {
        Ok(path) => path,
        Err(error @ ToolError::PathEscape { .. }) if allow_user_attached_image => {
            let admitted = user_attached_image_read_path(context, raw, tool)
                .await?
                .ok_or(error)?;
            exact_allowed_file = Some(admitted.clone());
            admitted
        }
        Err(error) => return Err(error),
    };
    if exact_allowed_file.is_none() && context.follow_symlinks {
        exact_allowed_file = Some(file_path.clone());
    }
    let workspace_canonical = tokio::fs::canonicalize(&context.workspace)
        .await
        .unwrap_or_else(|_| context.workspace.clone());
    let target = build_read_open_target(&workspace_canonical, &file_path);
    let boundary = OpenedReadBoundary::from_context(
        context,
        tool,
        raw,
        workspace_canonical,
        exact_allowed_file,
        allow_read_only_roots,
    )
    .await;
    Ok(ReadOpenPlan {
        target,
        file_path,
        boundary,
    })
}

pub(super) fn resolve_read_open_plan_sync(
    context: &ToolContext,
    raw: &str,
    tool: &'static str,
    allow_read_only_roots: bool,
) -> Result<ReadOpenPlan, ToolError> {
    if context.strict_workspace_confinement {
        enforce_read_denylist(Path::new(raw), tool)?;
        let (workspace_canonical, relative) = resolve_confined_target_sync(context, raw, false)?;
        let file_path = workspace_canonical.join(&relative);
        if is_codewhale_credential_path(&file_path) {
            return Err(ToolError::permission_denied(format!(
                "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
            )));
        }
        enforce_read_denylist_with_display(&file_path, Path::new(raw), tool)?;
        let boundary = OpenedReadBoundary::from_context_sync(
            context,
            tool,
            raw,
            workspace_canonical.clone(),
            None,
            allow_read_only_roots,
        );
        return Ok(ReadOpenPlan {
            target: ReadOpenTarget::Workspace {
                workspace_canonical,
                relative,
                display_path: file_path.clone(),
            },
            file_path,
            boundary,
        });
    }

    let file_path = if allow_read_only_roots {
        resolve_guarded_display_path(context, raw, tool)?
    } else {
        resolve_guarded_read_path(context, raw, tool)?
    };
    let exact_allowed_file = context.follow_symlinks.then(|| file_path.clone());
    let workspace_canonical =
        fs::canonicalize(&context.workspace).unwrap_or_else(|_| context.workspace.clone());
    let target = build_read_open_target(&workspace_canonical, &file_path);
    let boundary = OpenedReadBoundary::from_context_sync(
        context,
        tool,
        raw,
        workspace_canonical,
        exact_allowed_file,
        allow_read_only_roots,
    );
    Ok(ReadOpenPlan {
        target,
        file_path,
        boundary,
    })
}

async fn resolve_write_preread_plan(
    context: &ToolContext,
    raw: &str,
    tool: &'static str,
) -> Result<ReadOpenPlan, ToolError> {
    if context.strict_workspace_confinement {
        let (workspace_canonical, relative) =
            resolve_confined_target_async(context, raw, false).await?;
        let file_path = workspace_canonical.join(&relative);
        if is_codewhale_credential_path(&file_path) {
            return Err(ToolError::permission_denied(format!(
                "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
            )));
        }
        let boundary = OpenedReadBoundary::from_context(
            context,
            tool,
            raw,
            workspace_canonical.clone(),
            None,
            false,
        )
        .await;
        return Ok(ReadOpenPlan {
            target: ReadOpenTarget::Workspace {
                workspace_canonical,
                relative,
                display_path: file_path.clone(),
            },
            file_path,
            boundary,
        });
    }

    let raw_path = Path::new(raw);
    if !raw_path.is_absolute() && super::spec::resolve_home_path(raw)?.is_none() {
        let workspace_candidate = context.workspace.join(raw_path);
        if is_codewhale_credential_path(&workspace_candidate) {
            return Err(ToolError::permission_denied(format!(
                "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
            )));
        }
    }
    let file_path = context.resolve_path(raw)?;
    if is_codewhale_credential_path(&file_path) {
        return Err(ToolError::permission_denied(format!(
            "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
        )));
    }
    let exact_allowed_file = context.follow_symlinks.then(|| file_path.clone());
    let workspace_canonical = tokio::fs::canonicalize(&context.workspace)
        .await
        .unwrap_or_else(|_| context.workspace.clone());
    let target = build_read_open_target(&workspace_canonical, &file_path);
    let boundary = OpenedReadBoundary::from_context(
        context,
        tool,
        raw,
        workspace_canonical,
        exact_allowed_file,
        false,
    )
    .await;
    Ok(ReadOpenPlan {
        target,
        file_path,
        boundary,
    })
}

pub(super) fn resolve_write_preread_plan_sync(
    context: &ToolContext,
    raw: &str,
    tool: &'static str,
) -> Result<ReadOpenPlan, ToolError> {
    if context.strict_workspace_confinement {
        let (workspace_canonical, relative) = resolve_confined_target_sync(context, raw, false)?;
        let file_path = workspace_canonical.join(&relative);
        if is_codewhale_credential_path(&file_path) {
            return Err(ToolError::permission_denied(format!(
                "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
            )));
        }
        let boundary = OpenedReadBoundary::from_context_sync(
            context,
            tool,
            raw,
            workspace_canonical.clone(),
            None,
            false,
        );
        return Ok(ReadOpenPlan {
            target: ReadOpenTarget::Workspace {
                workspace_canonical,
                relative,
                display_path: file_path.clone(),
            },
            file_path,
            boundary,
        });
    }

    let raw_path = Path::new(raw);
    if !raw_path.is_absolute() && super::spec::resolve_home_path(raw)?.is_none() {
        let workspace_candidate = context.workspace.join(raw_path);
        if is_codewhale_credential_path(&workspace_candidate) {
            return Err(ToolError::permission_denied(format!(
                "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
            )));
        }
    }
    let file_path = context.resolve_path(raw)?;
    if is_codewhale_credential_path(&file_path) {
        return Err(ToolError::permission_denied(format!(
            "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
        )));
    }
    let exact_allowed_file = context.follow_symlinks.then(|| file_path.clone());
    let workspace_canonical =
        fs::canonicalize(&context.workspace).unwrap_or_else(|_| context.workspace.clone());
    let target = build_read_open_target(&workspace_canonical, &file_path);
    let boundary = OpenedReadBoundary::from_context_sync(
        context,
        tool,
        raw,
        workspace_canonical,
        exact_allowed_file,
        false,
    );
    Ok(ReadOpenPlan {
        target,
        file_path,
        boundary,
    })
}

pub(super) async fn resolve_guarded_search_root(
    context: &ToolContext,
    raw: &str,
    tool: &'static str,
    allow_read_only_roots: bool,
) -> Result<(PathBuf, PathBuf), ToolError> {
    if context.strict_workspace_confinement {
        enforce_read_denylist(Path::new(raw), tool)?;
        let (workspace_canonical, relative) =
            resolve_confined_target_async(context, raw, true).await?;
        let search_path = workspace_canonical.join(&relative);
        if is_codewhale_credential_path(&search_path) {
            return Err(ToolError::permission_denied(format!(
                "{tool} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection"
            )));
        }
        enforce_read_denylist_with_display(&search_path, Path::new(raw), tool)?;
        return Ok((search_path, workspace_canonical));
    }
    let search_path = if allow_read_only_roots {
        resolve_guarded_display_path(context, raw, tool)?
    } else {
        resolve_guarded_read_path(context, raw, tool)?
    };
    let workspace_canonical = tokio::fs::canonicalize(&context.workspace)
        .await
        .unwrap_or_else(|_| context.workspace.clone());
    Ok((search_path, workspace_canonical))
}

pub(super) async fn resolve_read_open_plan_for_media(
    context: &ToolContext,
    raw: &str,
) -> Result<ReadOpenPlan, ToolError> {
    let resolve_stored = || {
        context
            .runtime
            .media_originals_dir
            .as_deref()
            .and_then(|dir| {
                codewhale_runtime::media_originals::resolve_stored_original(
                    raw,
                    &context.workspace,
                    dir,
                )
            })
    };

    if context.strict_workspace_confinement {
        enforce_read_denylist(Path::new(raw), "read_media")?;
        match resolve_confined_target_async(context, raw, false).await {
            Ok((workspace_canonical, relative)) => {
                let file_path = workspace_canonical.join(&relative);
                if is_codewhale_credential_path(&file_path) {
                    return Err(ToolError::permission_denied(
                        "read_media cannot read Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection",
                    ));
                }
                enforce_read_denylist_with_display(&file_path, Path::new(raw), "read_media")?;
                let boundary = OpenedReadBoundary::from_context(
                    context,
                    "read_media",
                    raw,
                    workspace_canonical.clone(),
                    None,
                    false,
                )
                .await;
                return Ok(ReadOpenPlan {
                    target: ReadOpenTarget::Workspace {
                        workspace_canonical,
                        relative,
                        display_path: file_path.clone(),
                    },
                    file_path,
                    boundary,
                });
            }
            Err(primary_err) => {
                let Some(stored) = resolve_stored() else {
                    return Err(primary_err);
                };
                if is_codewhale_credential_path(&stored) {
                    return Err(ToolError::permission_denied(
                        "read_media cannot read Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection",
                    ));
                }
                enforce_read_denylist_with_display(&stored, Path::new(raw), "read_media")?;
                let workspace_canonical = tokio::fs::canonicalize(&context.workspace)
                    .await
                    .unwrap_or_else(|_| context.workspace.clone());
                let boundary = OpenedReadBoundary::from_context(
                    context,
                    "read_media",
                    raw,
                    workspace_canonical,
                    Some(stored.clone()),
                    false,
                )
                .await;
                return Ok(ReadOpenPlan {
                    target: ReadOpenTarget::Outside {
                        path: stored.clone(),
                    },
                    file_path: stored,
                    boundary,
                });
            }
        }
    }

    enforce_read_denylist(Path::new(raw), "read_media")?;
    let mut exact_allowed_file = None;
    let file_path = match context.resolve_path(raw) {
        Ok(path) => path,
        Err(primary_err) => match resolve_stored() {
            Some(stored) => {
                exact_allowed_file = Some(stored.clone());
                stored
            }
            None if matches!(primary_err, ToolError::PathEscape { .. }) => {
                let admitted = user_attached_image_read_path(context, raw, "read_media")
                    .await?
                    .ok_or(primary_err)?;
                exact_allowed_file = Some(admitted.clone());
                admitted
            }
            None => return Err(primary_err),
        },
    };
    if is_codewhale_credential_path(&file_path) {
        return Err(ToolError::permission_denied(
            "read_media cannot read Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection",
        ));
    }
    enforce_read_denylist_with_display(&file_path, Path::new(raw), "read_media")?;
    if exact_allowed_file.is_none() && context.follow_symlinks {
        exact_allowed_file = Some(file_path.clone());
    }
    let workspace_canonical = tokio::fs::canonicalize(&context.workspace)
        .await
        .unwrap_or_else(|_| context.workspace.clone());
    let target = build_read_open_target(&workspace_canonical, &file_path);
    let boundary = OpenedReadBoundary::from_context(
        context,
        "read_media",
        raw,
        workspace_canonical,
        exact_allowed_file,
        false,
    )
    .await;
    Ok(ReadOpenPlan {
        target,
        file_path,
        boundary,
    })
}

fn open_outside_regular_file(path: &Path, require_single_link: bool) -> std::io::Result<fs::File> {
    open_outside_regular_file_with_write(path, require_single_link, false)
}

fn open_outside_regular_file_with_write(
    path: &Path,
    require_single_link: bool,
    writable: bool,
) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(writable);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "target must be a regular file",
        ));
    }
    if require_single_link {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            if metadata.nlink() != 1 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "target must be a regular, non-hard-linked file",
                ));
            }
        }
        #[cfg(windows)]
        {
            if codewhale_util::path_identity::windows_file_identity(&file)?.links != 1 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "target must be a regular, non-hard-linked file",
                ));
            }
        }
    }
    Ok(file)
}

fn map_read_open_error(
    error: std::io::Error,
    display_path: &Path,
    confined: bool,
    directory_hint: bool,
) -> ToolError {
    if error.kind() == std::io::ErrorKind::NotFound {
        return ToolError::execution_failed(format!(
            "Failed to read {}: {error}",
            display_path.display()
        ));
    }
    let is_eloop = {
        #[cfg(unix)]
        {
            error.raw_os_error() == Some(libc::ELOOP)
        }
        #[cfg(not(unix))]
        {
            false
        }
    };
    if !is_eloop && fs::symlink_metadata(display_path).is_ok_and(|meta| meta.is_dir()) {
        return if directory_hint {
            ToolError::execution_failed(format!(
                "Failed to read {}: path is a directory; use file_search or list_dir to see its files",
                display_path.display()
            ))
        } else {
            ToolError::execution_failed(format!(
                "Failed to read {}: path is a directory",
                display_path.display()
            ))
        };
    }
    if confined || is_confined_policy_error(&error) {
        return map_confined_io_error(error, display_path, "read");
    }
    ToolError::execution_failed(format!(
        "Failed to read {}: {error}",
        display_path.display()
    ))
}

pub(super) fn open_verified_read_handle(
    plan: &ReadOpenPlan,
    require_single_link: bool,
    not_found_as_none: bool,
    directory_hint: bool,
) -> Result<Option<(fs::File, PathBuf)>, ToolError> {
    let file = match &plan.target {
        ReadOpenTarget::Workspace {
            workspace_canonical,
            relative,
            display_path,
        } => {
            if relative.as_os_str().is_empty() {
                return Err(if directory_hint {
                    ToolError::execution_failed(format!(
                        "Failed to read {}: path is a directory; use file_search or list_dir to see its files",
                        display_path.display()
                    ))
                } else {
                    ToolError::execution_failed(format!(
                        "Failed to read {}: path is a directory",
                        display_path.display()
                    ))
                });
            }
            let ws = match codewhale_util::files::WorkspaceFile::open_shared(
                workspace_canonical,
                relative,
                false,
            ) {
                Ok(ws) => ws,
                Err(error) if not_found_as_none && error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(None);
                }
                Err(error) => {
                    return Err(map_read_open_error(
                        error,
                        display_path,
                        plan.boundary.strict_workspace_confinement,
                        directory_hint,
                    ));
                }
            };
            match ws.open_file_shared() {
                Ok(file) => file,
                Err(error) if not_found_as_none && error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(None);
                }
                Err(error) => {
                    return Err(map_read_open_error(
                        error,
                        display_path,
                        plan.boundary.strict_workspace_confinement,
                        directory_hint,
                    ));
                }
            }
        }
        ReadOpenTarget::Outside { path } => {
            match open_outside_regular_file(path, require_single_link) {
                Ok(file) => file,
                Err(error) if not_found_as_none && error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(None);
                }
                Err(error) => {
                    return Err(map_read_open_error(error, path, false, directory_hint));
                }
            }
        }
    };
    let fd_path = verify_opened_read_file(&file, &plan.boundary)?;
    Ok(Some((file, fd_path)))
}

pub(super) async fn open_and_read_verified_bytes(
    plan: ReadOpenPlan,
    max_bytes: Option<u64>,
    not_found_as_none: bool,
    error_prefix: &'static str,
) -> Result<Option<(Vec<u8>, PathBuf)>, ToolError> {
    let join_path = plan.file_path.clone();
    tokio::task::spawn_blocking(move || -> Result<Option<(Vec<u8>, PathBuf)>, ToolError> {
        use std::io::Read as _;
        let Some((mut file, fd_path)) =
            open_verified_read_handle(&plan, true, not_found_as_none, false)?
        else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        let read_result = match max_bytes {
            Some(limit) => file.take(limit).read_to_end(&mut bytes),
            None => file.read_to_end(&mut bytes),
        };
        read_result.map_err(|e| {
            ToolError::execution_failed(format!("{error_prefix} {}: {e}", plan.file_path.display()))
        })?;
        Ok(Some((bytes, fd_path)))
    })
    .await
    .map_err(|e| {
        ToolError::execution_failed(format!(
            "{error_prefix} {}: worker failed: {e}",
            join_path.display()
        ))
    })?
}

pub(super) fn open_verified_search_file(
    path: &Path,
    boundary: &OpenedReadBoundary,
    follow_symlinks: bool,
) -> Result<fs::File, ToolError> {
    if !follow_symlinks {
        if !boundary.workspace_canonical.as_os_str().is_empty()
            && let Ok(relative) = path.strip_prefix(&boundary.workspace_canonical)
        {
            if relative.as_os_str().is_empty() || !codewhale_util::files::path_is_confined(relative)
            {
                return Err(ToolError::permission_denied(format!(
                    "{} refused confined path constraint for {}",
                    boundary.tool,
                    path.display()
                )));
            }
            let ws = codewhale_util::files::WorkspaceFile::open_shared(
                &boundary.workspace_canonical,
                relative,
                false,
            )
            .map_err(|error| {
                map_read_open_error(error, path, boundary.strict_workspace_confinement, false)
            })?;
            let file = ws.open_file_shared().map_err(|error| {
                map_read_open_error(error, path, boundary.strict_workspace_confinement, false)
            })?;
            verify_opened_read_file(&file, boundary)?;
            return Ok(file);
        }
        if boundary.strict_workspace_confinement {
            return Err(ToolError::permission_denied(format!(
                "{} refused file outside workspace for {}",
                boundary.tool,
                path.display()
            )));
        }
        let file = open_outside_regular_file(path, true)
            .map_err(|error| map_read_open_error(error, path, false, false))?;
        verify_opened_read_file(&file, boundary)?;
        return Ok(file);
    }

    if boundary.strict_workspace_confinement {
        return Err(ToolError::permission_denied(format!(
            "{} refused symlink traversal under strict workspace confinement for {}",
            boundary.tool,
            path.display()
        )));
    }

    let target =
        fs::canonicalize(path).map_err(|error| map_read_open_error(error, path, false, false))?;
    if is_codewhale_credential_path(&target) {
        return Err(ToolError::permission_denied(format!(
            "{} cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection",
            boundary.tool
        )));
    }
    enforce_read_denylist_with_display(&target, path, boundary.tool)?;
    let file = open_outside_regular_file(&target, true)
        .map_err(|error| map_read_open_error(error, path, false, false))?;
    let mut file_boundary = boundary.clone();
    file_boundary.raw_spelling = path.to_path_buf();
    file_boundary.exact_allowed_file = Some(target);
    verify_opened_read_file(&file, &file_boundary)?;
    Ok(file)
}

async fn load_verified_contract_read_bytes(
    plan: ReadOpenPlan,
    context: &ToolContext,
) -> Result<Option<(Vec<u8>, PathBuf, String)>, ToolError> {
    check_file_operation_cancelled(context)?;
    let cancel = context.cancel_token.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        check_contract_cancelled(cancel.as_ref())?;
        let Some((mut file, fd_path)) = open_verified_read_handle(&plan, true, true, true)? else {
            return Ok(None);
        };
        let metadata = file.metadata().map_err(|error| {
            ToolError::execution_failed(format!(
                "Failed to read {}: {error}",
                plan.file_path.display()
            ))
        })?;
        if metadata.len() > CONTRACT_FILE_MAX_BYTES as u64 {
            check_contract_file_size(CONTRACT_FILE_MAX_BYTES + 1)?;
        }
        let bytes = read_contract_source(&mut file, cancel.as_ref())?;
        let hash = content_hash(&bytes);
        Ok(Some((bytes, fd_path, hash)))
    });
    let result = if let Some(cancel) = context.cancel_token.as_ref() {
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(ToolError::cancelled("Operation aborted")),
            result = &mut worker => result,
        }
    } else {
        worker.await
    };
    result.map_err(|error| ToolError::execution_failed(format!("File read task: {error}")))?
}

/// Tool for reading UTF-8 files from the workspace.
pub struct ReadFileTool;

impl ReadFileTool {
    /// Execute the lowercase `read` primitive. The whole-file `content_hash`
    /// rides in result metadata, outside the small-contract-shaped text.
    pub(super) async fn execute_contract_read(
        input: Value,
        context: &ToolContext,
    ) -> Result<RichToolResult, ToolError> {
        Self::execute_contract_read_with_pdf(
            input,
            context,
            super::pdf::PdfTextCommand::system(Some(context)),
        )
        .await
    }

    async fn execute_contract_read_with_pdf(
        input: Value,
        context: &ToolContext,
        pdf_command: super::pdf::PdfTextCommand<'_>,
    ) -> Result<RichToolResult, ToolError> {
        reject_primitive_unknown(
            &input,
            "read",
            &["path", "offset", "limit", "pages", "max_bytes", "column"],
        )?;
        let path_str = required_str(&input, "path")?;
        let offset = contract_nonnegative_int(&input, "offset")?;
        let limit = contract_nonnegative_int(&input, "limit")?;
        let skip_chars = contract_nonnegative_int(&input, "column")?
            .unwrap_or(1)
            .saturating_sub(1);
        let pages = optional_str(&input, "pages")?;
        if limit.is_some_and(|limit| limit > READ_LIMIT_LINES) {
            return Err(ToolError::execution_failed(format!(
                "limit must be less than or equal to {READ_LIMIT_LINES}"
            )));
        }
        let operator_max_bytes = effective_read_max_bytes();
        let requested_bytes = optional_u64(&input, "max_bytes", operator_max_bytes as u64)?;
        if !(READ_MIN_REQUEST_BYTES as u64..=READ_RESULT_ABSOLUTE_MAX_BYTES as u64)
            .contains(&requested_bytes)
        {
            return Err(ToolError::invalid_input(format!(
                "max_bytes must be between {READ_MIN_REQUEST_BYTES} and {READ_RESULT_ABSOLUTE_MAX_BYTES}"
            )));
        }
        let max_bytes = (requested_bytes as usize).min(operator_max_bytes);
        let plan = resolve_read_open_plan(context, path_str, "read", true, true).await?;
        let planned_path = plan.file_path.clone();
        check_file_operation_cancelled(context)?;
        let (bytes, file_path, hash) = load_verified_contract_read_bytes(plan, context)
            .await?
            .ok_or_else(|| {
                ToolError::execution_failed(format!(
                    "Failed to read {}: file not found",
                    planned_path.display()
                ))
            })?;
        // #6283: every read response carries the file's byte size, line
        // count, and truncation flag so the caller can page deliberately
        // instead of discovering a huge file one window at a time.
        let size_bytes = bytes.len();
        check_file_operation_cancelled(context)?;
        if let Some(mime_type) = primitive_image_mime(&bytes) {
            if context.route_capabilities.image_input
                == codewhale_config::route::CapabilityState::Unsupported
            {
                return Err(ToolError::execution_failed(
                    "read: the active model route does not support image input. Switch to a route marked vision-capable with /model, or configure the route's image_input capability, then try again.",
                ));
            }
            // Decoding and any downscale are CPU-bound; keep them off the
            // runtime worker (#6149).
            let prepared = tokio::task::spawn_blocking(move || {
                crate::image_attach::prepare_tool_image_bytes(&bytes, mime_type)
            })
            .await
            .map_err(|error| {
                ToolError::execution_failed(format!("Failed to prepare image: {error}"))
            })?;
            context.note_file_read(&file_path);
            return Ok(RichToolResult::with_content_blocks(
                ToolResult::success(prepared.note).with_metadata(json!({
                    "evidence_routing": "inline",
                    "content_hash": hash
                })),
                prepared.block.into_iter().collect(),
            ));
        }

        // The lossy decode below is tolerance for text with a stray invalid
        // byte, not a license to shovel binary payloads into the model: a
        // .pptx/.docx/.zip or an executable decoded this way fills the whole
        // read budget with replacement characters and tells the model
        // nothing. Refuse those up front and point at the surfaces that can
        // actually consume the payload. The guidance stays platform-neutral:
        // the `bash` tool is the one constant; the named archive commands
        // are examples covering both platform families, not requirements.
        let is_pdf = has_pdf_extension(&file_path) || bytes.starts_with(b"%PDF");
        if !is_pdf && contract_read_payload_starts_with_utf16_bom(&bytes) {
            return Err(ToolError::execution_failed(format!(
                "{} starts with a UTF-16 byte-order mark; read returns UTF-8 text only, so the bytes would come back as mojibake. The payload is likely encoded text rather than binary: convert or export it as UTF-8 — with a shell, `bash` with `iconv -f utf-16 -t utf-8`; otherwise re-save it as UTF-8 from the application that produced it — and read the converted copy.",
                file_path.display()
            )));
        }
        if !is_pdf && contract_read_payload_is_binary(&bytes) {
            return Err(ToolError::execution_failed(format!(
                "{} is a binary file ({}); read returns UTF-8 text only. Use `read_media` for images. Inspect it with the `bash` tool instead: identify it, and for zip-based documents (.pptx/.docx/.xlsx/.zip) list or extract members with an archive tool (`unzip -l`/`unzip -p` on Unix, `Expand-Archive` on Windows); without a shell, ask the user to provide the extracted text instead of re-reading.",
                file_path.display(),
                crate::image_attach::human_bytes(bytes.len())
            )));
        }
        let text: Cow<'_, str> = if is_pdf {
            Cow::Owned(
                extract_pdf_bytes_result(&bytes, pages, pdf_command)
                    .await?
                    .content,
            )
        } else {
            String::from_utf8_lossy(&bytes)
        };
        let (effective, ended_with_newline) = match text.strip_suffix('\n') {
            Some(without_lf) => (without_lf.strip_suffix('\r').unwrap_or(without_lf), true),
            None => (text.as_ref(), false),
        };
        let line_count = if text.is_empty() {
            0
        } else {
            effective.bytes().filter(|byte| *byte == b'\n').count() + 1
        };
        let requested_offset = offset.unwrap_or(1);
        if line_count == 0 {
            if requested_offset > 1 {
                return Err(ToolError::execution_failed(format!(
                    "Offset {requested_offset} is beyond end of file (0 lines total)"
                )));
            }
            let output = format!("[lines 0-0 of 0 | {size_bytes} bytes | truncated=false]");
            context.note_file_read(&file_path);
            return Ok(RichToolResult::plain(
                ToolResult::success(output).with_metadata(json!({
                    "evidence_routing": "inline",
                    "read_budget_bytes": max_bytes,
                    "size": size_bytes,
                    "truncated": false,
                    "line_count": 0,
                    "content_hash": hash
                })),
            ));
        }
        let start = requested_offset.saturating_sub(1);
        if start >= line_count {
            return Err(ToolError::execution_failed(format!(
                "Offset {requested_offset} is beyond end of file ({line_count} lines total)"
            )));
        }
        let start_byte = if start == 0 {
            0
        } else {
            effective
                .match_indices('\n')
                .nth(start - 1)
                .expect("line count validated offset")
                .0
                + 1
        };
        let selected_lines = limit.unwrap_or(READ_LIMIT_LINES).min(line_count - start);
        let end_byte = if selected_lines == 0 {
            start_byte
        } else {
            effective[start_byte..]
                .match_indices('\n')
                .nth(selected_lines - 1)
                .map_or(effective.len(), |(index, _)| start_byte + index)
        };
        let selected_content = &effective[start_byte..end_byte];
        let first_display = start + 1;
        let last_line_has_lf = start + selected_lines < line_count || ended_with_newline;
        let window = contract_read_window(
            selected_content,
            first_display,
            selected_lines,
            last_line_has_lf,
            max_bytes,
            skip_chars,
        );
        // Truncated means the file holds more than this response shows: the
        // byte cap stopped the window, a line was char-truncated, or the
        // selected range stopped before EOF. A whole file that fits is
        // never truncated.
        let truncated = window.truncated_by_bytes
            || window.line_truncated
            || start + selected_lines < line_count;
        let header = if window.shown_lines == 0 {
            format!("[lines 0-0 of {line_count} | {size_bytes} bytes | truncated={truncated}]")
        } else {
            let last_display = first_display + window.shown_lines - 1;
            format!(
                "[lines {first_display}-{last_display} of {line_count} | {size_bytes} bytes | truncated={truncated}]"
            )
        };
        let mut output = if window.shown_lines == 0 {
            header
        } else {
            format!("{header}\n{}", window.content)
        };

        let column_hint = window.continue_at.map_or(String::new(), |(line, column)| {
            format!(" Line {line} continues at offset={line} limit=1 column={column}.")
        });
        if window.truncated_by_bytes {
            let last_display = first_display + window.shown_lines.saturating_sub(1);
            output.push_str(&format!(
                "\n\n[Showing lines {first_display}-{last_display} of {line_count}; output cap reached.{column_hint} Continue with offset={}.]",
                last_display + 1
            ));
        } else if start + selected_lines < line_count && selected_lines > 0 {
            let last_display = start + selected_lines;
            output.push_str(&format!(
                "\n\n[Showing lines {first_display}-{last_display} of {line_count}.{column_hint} Continue with offset={}.]",
                last_display + 1
            ));
        } else if let Some((line, column)) = window.continue_at {
            output.push_str(&format!(
                "\n\n[Line {line} is truncated. Continue with offset={line} limit=1 column={column}.]"
            ));
        }

        // This internal observation keeps hidden legacy edit replay working;
        // the snapshot hash stays in metadata, not the lowercase text.
        context.note_file_read(&file_path);
        let mut metadata = json!({
                "evidence_routing": "inline",
                // The exact byte size this result was self-bounded to: the
                // read budget bounds the window body, and the header and the
                // continuation footer ride on top of it. Declaring the
                // produced size rather than the nominal budget is what keeps
                // the context compactor's `raw bytes <= budget` comparison
                // true for a budget-full read, so an already-bounded read is
                // never truncated a second time on its way into the
                // conversation. Known cost: the comparison is a no-op for
                // contract reads — the budget window bounds the body by
                // construction, so the declared size always covers the
                // produced payload. The guard's remaining teeth are the
                // producers that declare nothing or overrun: every other
                // tool, and the legacy `read_file` window renderer.
                "read_budget_bytes": output.len(),
                // #6283: paging contract. `size` is the whole file in bytes,
                // `line_count` its total lines, `truncated` whether the file
                // holds more than this response shows.
                "size": size_bytes,
                "truncated": truncated,
                "line_count": line_count,
                "content_hash": hash
        });
        if window.shown_lines != 0
            && let Some(skill) = super::skill::implicit_skill_read(&file_path, context).await
        {
            metadata["skill_name"] = json!(skill);
            metadata["skill_invocation"] = json!("implicit_read");
        }
        Ok(RichToolResult::plain(
            ToolResult::success(output).with_metadata(metadata),
        ))
    }
}

#[async_trait]
impl ToolSpec for ReadFileTool {
    fn name(&self) -> &'static str {
        "read_file"
    }

    fn model_visible(&self) -> bool {
        false
    }

    fn description(&self) -> &'static str {
        "Read a UTF-8 file from the workspace. Compared with `cat`, `head`, `tail`, or `sed -n '..p'` in `bash`, it is faster, sandbox-aware, and needs no approval prompt. Plain text is returned as-is and records the file snapshot required before `edit` will make a narrow in-place edit. Text reads report the whole file's `content_hash=\"sha256:…\"`; pass that value back as `expected_hash` on a later `write`, `edit`, or `patch` to have the write refused if the file changed in between. Codewhale config files and file-backed credential stores cannot be read with this tool; use `codewhale config list` or `codewhale auth status` for safe inspection. PDFs are text-extracted when the optional `pdftotext` executable (Poppler) is installed. Image screenshots are OCR-extracted when local OCR is available. Cannot read other non-PDF binaries.\n\nFor large files, use `start_line` and `max_lines` to read in chunks. By default, returns up to 500 lines or 16KB, whichever comes first. If `truncated=\"true\"` and `next_start_line` is present, continue reading from there; a byte-limited window instead shows head + tail with a `[CONTENT TRUNCATED]` marker and its note says how to narrow the range. For PDFs, use `pages` instead — `start_line`/`max_lines` only apply to text files."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "File path: workspace-relative, absolute or ~/. Alias: file_path"
                },
                "start_line": {
                    "type": "integer",
                    "description": "Starting line (1-based, default 1). Aliases: `offset`, `line_offset`"
                },
                "max_lines": {
                    "type": "integer",
                    "description": "Lines: default/max 500, also capped at 16KB. Aliases: limit, n_lines"
                },
                "pages": {
                    "type": "string",
                    "description": "PDF page range, e.g. 1-5 or 10; ignored for other files."
                }
            },
            "required": ["path"]
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly, ToolCapability::Sandboxable]
    }

    fn supports_parallel(&self) -> bool {
        true
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        Self::execute_legacy_read_with_pdf(
            input,
            context,
            super::pdf::PdfTextCommand::system(Some(context)),
        )
        .await
    }
}

impl ReadFileTool {
    async fn execute_legacy_read_with_pdf(
        mut input: Value,
        context: &ToolContext,
        pdf_command: super::pdf::PdfTextCommand<'_>,
    ) -> Result<ToolResult, ToolError> {
        apply_param_aliases(&mut input, PATH_ALIASES, "File read")?;
        apply_param_aliases(&mut input, READ_ALIASES, "File read")?;
        READ_PARAMS.reject_unknown(&input)?;

        let path_str = required_str(&input, "path")?;
        let plan = resolve_read_open_plan(context, path_str, "read_file", false, true).await?;
        let pages = optional_str(&input, "pages")?;
        let explicit_range = input
            .get("start_line")
            .or_else(|| input.get("max_lines"))
            .is_some();

        check_file_operation_cancelled(context)?;
        let cancel = context.cancel_token.clone();
        let input_clone = input.clone();
        let mut worker = tokio::task::spawn_blocking(move || {
            use std::io::{Read as _, Seek as _};

            check_contract_cancelled(cancel.as_ref())?;
            let (mut file, fd_path) = open_verified_read_handle(&plan, true, false, false)?
                .expect("not_found_as_none is false");
            let read_err = |error| {
                ToolError::execution_failed(format!(
                    "Failed to read {}: {error}",
                    plan.file_path.display()
                ))
            };
            if is_pdf_handle(&mut file, &fd_path).map_err(read_err)? {
                let metadata = file.metadata().map_err(read_err)?;
                if metadata.len() > CONTRACT_FILE_MAX_BYTES as u64 {
                    check_contract_file_size(CONTRACT_FILE_MAX_BYTES + 1)?;
                }
                let bytes = read_contract_source(&mut file, cancel.as_ref())?;
                return Ok::<_, ToolError>((fd_path, LegacyReadOutput::Pdf(bytes)));
            }
            if is_image_for_ocr(&fd_path) {
                let metadata = file.metadata().map_err(read_err)?;
                if metadata.len() > CONTRACT_FILE_MAX_BYTES as u64 {
                    check_contract_file_size(CONTRACT_FILE_MAX_BYTES + 1)?;
                }
                let bytes = read_contract_source(&mut file, cancel.as_ref())?;
                return Ok((fd_path, LegacyReadOutput::Image(bytes)));
            }
            let file_bytes = file.metadata().map(|meta| meta.len()).unwrap_or(u64::MAX);
            if !explicit_range && file_bytes <= SMALL_FILE_BYTES as u64 {
                let mut contents = String::new();
                file.read_to_string(&mut contents).map_err(read_err)?;
                return Ok((fd_path, LegacyReadOutput::Small(contents)));
            }
            let (start_line, max_lines) = parse_read_range(&input_clone)?;
            let (window, total_lines) =
                read_window_streaming(&file, start_line, max_lines).map_err(read_err)?;
            let hash = if file.seek(std::io::SeekFrom::Start(0)).is_ok() {
                hash_reader_streaming(&mut file).ok()
            } else {
                None
            };
            Ok((
                fd_path,
                LegacyReadOutput::Window {
                    window,
                    total_lines,
                    start_line,
                    max_lines,
                    hash,
                },
            ))
        });
        let joined = if let Some(cancel) = context.cancel_token.as_ref() {
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(ToolError::cancelled("Operation aborted")),
                result = &mut worker => result,
            }
        } else {
            worker.await
        };
        let (file_path, output) =
            joined.map_err(|e| ToolError::execution_failed(format!("File read task: {e}")))??;

        match output {
            LegacyReadOutput::Pdf(bytes) => {
                extract_pdf_bytes_result(&bytes, pages, pdf_command).await
            }
            LegacyReadOutput::Image(bytes) => {
                read_image_bytes_via_ocr(bytes, &file_path, path_str, context).await
            }
            LegacyReadOutput::Small(contents) => {
                context.note_file_read(&file_path);
                let total_lines = contents.lines().count();
                if total_lines <= SMALL_FILE_LINES {
                    let hash = content_hash(contents.as_bytes());
                    let body = format!("{}{contents}", content_hash_header(&hash));
                    return Ok(ToolResult::success(body).with_metadata(json!({
                        "evidence_routing": "inline",
                        "content_hash": hash
                    })));
                }
                let hash = content_hash(contents.as_bytes());
                let window: Vec<String> = contents
                    .lines()
                    .take(DEFAULT_READ_LINES)
                    .map(str::to_string)
                    .collect();
                Ok(render_line_window(
                    path_str,
                    &window,
                    total_lines,
                    1,
                    DEFAULT_READ_LINES,
                    Some(hash.as_str()),
                ))
            }
            LegacyReadOutput::Window {
                window,
                total_lines,
                start_line,
                max_lines,
                hash,
            } => {
                context.note_file_read(&file_path);
                if start_line > total_lines {
                    let hash_attr = hash
                        .as_deref()
                        .map(|hash| format!(" content_hash=\"{hash}\""))
                        .unwrap_or_default();
                    let output = format!(
                        "<file path=\"{path_str}\" total_lines=\"{total_lines}\" shown_lines=\"none\" truncated=\"false\"{hash_attr}>\n\n[NO CONTENT] start_line {start_line} is beyond total_lines {total_lines}.\n</file>"
                    );
                    return Ok(ToolResult::success(output).with_metadata(json!({
                        "evidence_routing": "inline",
                        "content_hash": hash
                    })));
                }
                Ok(render_line_window(
                    path_str,
                    &window,
                    total_lines,
                    start_line,
                    max_lines,
                    hash.as_deref(),
                ))
            }
        }
    }
}

fn parse_read_range(input: &Value) -> Result<(usize, usize), ToolError> {
    let start_line = match optional_u64(input, "start_line", 1)? {
        0 => {
            return Err(ToolError::invalid_input(
                "start_line must be 1-based and greater than 0".to_string(),
            ));
        }
        v => usize::try_from(v).map_err(|_| {
            ToolError::invalid_input("start_line exceeds platform addressable range".to_string())
        })?,
    };
    let max_lines = match optional_u64(input, "max_lines", DEFAULT_READ_LINES as u64)? {
        0 => {
            return Err(ToolError::invalid_input(
                "max_lines must be greater than 0".to_string(),
            ));
        }
        v => {
            let converted = usize::try_from(v).map_err(|_| {
                ToolError::invalid_input("max_lines exceeds platform addressable range".to_string())
            })?;
            std::cmp::min(converted, HARD_MAX_READ_LINES)
        }
    };
    Ok((start_line, max_lines))
}

enum LegacyReadOutput {
    Pdf(Vec<u8>),
    Image(Vec<u8>),
    Small(String),
    Window {
        window: Vec<String>,
        total_lines: usize,
        start_line: usize,
        max_lines: usize,
        hash: Option<String>,
    },
}

fn is_pdf_handle(file: &mut fs::File, path: &Path) -> std::io::Result<bool> {
    use std::io::{Read as _, Seek as _};
    if has_pdf_extension(path) {
        return Ok(true);
    }
    let mut buf = [0u8; 4];
    let matched = file.read_exact(&mut buf).is_ok() && &buf == b"%PDF";
    file.seek(std::io::SeekFrom::Start(0))?;
    Ok(matched)
}

// Bounded output for large files. The small-file fast path keeps the
// historical "return contents unchanged" behavior so existing flows
// (small configs, single source files, etc.) don't suddenly start
// seeing wrapped output. Once a file is large or the caller asks
// for an explicit range, we switch to a numbered, line-tagged
// window with continuation hints so the model can page through
// without re-loading the entire file on every turn. Harvested
// from PR #1451 by @Oliver-ZPLiu, closes part of #1450.
// One bound, not two competing ones. The real cost of a read is BYTES of
// context, and `MAX_VISIBLE_BYTES` already enforces that. A separate 200-line
// default fired long before the byte budget on any prose file — a 229-line,
// 12 KB document truncated at line 200 with a third of the budget unspent,
// costing a second round trip to fetch 29 lines. The line cap now only guards
// pathologically short lines, where 500 lines is still a small read.
const DEFAULT_READ_LINES: usize = HARD_MAX_READ_LINES;
const HARD_MAX_READ_LINES: usize = 500;
const MAX_VISIBLE_BYTES: usize = 16 * 1024;
const SMALL_FILE_LINES: usize = HARD_MAX_READ_LINES;
const SMALL_FILE_BYTES: usize = 16 * 1024;

/// Stream a line window out of `file`: skip `start_line - 1` lines, collect
/// up to `max_lines`, then keep counting (and validating UTF-8) to EOF.
/// Returns the collected window plus the total line count. Only the window
/// is ever held in memory.
fn read_window_streaming(
    file: &fs::File,
    start_line: usize,
    max_lines: usize,
) -> std::io::Result<(Vec<String>, usize)> {
    use std::io::BufRead;

    let mut reader = std::io::BufReader::new(file);
    let mut raw: Vec<u8> = Vec::new();
    let mut window: Vec<String> = Vec::new();
    let mut total_lines = 0usize;
    let start_idx = start_line - 1;

    loop {
        raw.clear();
        let n = reader.read_until(b'\n', &mut raw)?;
        if n == 0 {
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
        // Validate every line so invalid UTF-8 anywhere in the file fails
        // exactly like the previous whole-file read_to_string did.
        let line = std::str::from_utf8(&raw[..end]).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "stream did not contain valid UTF-8",
            )
        })?;
        if total_lines >= start_idx && window.len() < max_lines {
            window.push(line.to_string());
        }
        total_lines += 1;
    }

    Ok((window, total_lines))
}

/// Marker placed between the retained head and tail when a read window is
/// truncated by the byte budget. Mirrors qwen-code's truncation style so the
/// model sees both ends of the range.
const BYTE_TRUNCATION_SEPARATOR: &str = "\n\n---\n... [CONTENT TRUNCATED] ...\n---\n\n";

/// Split `content` into a head of at most `head_budget` bytes and a tail that
/// fills the remainder of `total_budget` (separator accounted for). Never
/// overlaps and never splits mid-codepoint. Style matches qwen-code:
/// `head_budget = total_budget / 5`.
fn head_tail_for_budget(content: &str, total_budget: usize) -> (String, String) {
    let head_budget = (total_budget / 5).max(1);
    let head_end = (0..=head_budget.min(content.len()))
        .rev()
        .find(|&i| content.is_char_boundary(i))
        .unwrap_or(0);
    let sep_len = BYTE_TRUNCATION_SEPARATOR.len();
    let tail_budget = total_budget
        .saturating_sub(head_end)
        .saturating_sub(sep_len)
        .max(1);
    let tail_floor = content.len().saturating_sub(tail_budget).max(head_end);
    let tail_start = (tail_floor..=content.len())
        .find(|&i| content.is_char_boundary(i))
        .unwrap_or(content.len());
    (
        content[..head_end].to_string(),
        content[tail_start..].to_string(),
    )
}

/// Render a collected line window into the `<file …>` wrapper used for
/// ranged/large reads. `window` must hold the lines for
/// `start_line..start_line + max_lines` (clamped to EOF).
fn render_line_window(
    path_str: &str,
    window: &[String],
    total_lines: usize,
    start_line: usize,
    max_lines: usize,
    content_hash: Option<&str>,
) -> ToolResult {
    let zero_based_start = start_line - 1;
    let zero_based_end = std::cmp::min(zero_based_start + max_lines, total_lines);
    let shown_first = start_line;
    let shown_last = zero_based_end; // 1-based inclusive line number of the last shown line

    let mut numbered = String::new();
    for (offset, line) in window.iter().enumerate() {
        let line_no = start_line + offset;
        numbered.push_str(&format!("{line_no:>6}│ {line}\n"));
    }

    // UTF-8-safe byte truncation of the rendered range. Qwen-style: keep a
    // short head (budget/5) plus the matching tail so the model sees both
    // ends of a long range. The full file already lives at `path_str` — the
    // recovery note names that absolute/workspace path for a re-read.
    let visible_bytes = codewhale_runtime::active_workshop::active_read_result_max_bytes()
        .map(|n| n.clamp(MAX_VISIBLE_BYTES, READ_RESULT_ABSOLUTE_MAX_BYTES))
        .unwrap_or(MAX_VISIBLE_BYTES);
    let truncated_by_bytes = numbered.len() > visible_bytes;
    let shown_content = if truncated_by_bytes {
        let (head, tail) = head_tail_for_budget(&numbered, visible_bytes);
        format!("{head}{BYTE_TRUNCATION_SEPARATOR}{tail}")
    } else {
        numbered
    };

    let truncated_by_lines = zero_based_end < total_lines;
    let truncated = truncated_by_lines || truncated_by_bytes;
    let next_start = zero_based_end + 1;

    let mut attrs = format!(
        "path=\"{path_str}\" total_lines=\"{total_lines}\" shown_lines=\"{shown_first}-{shown_last}\" truncated=\"{truncated}\""
    );
    if truncated_by_lines {
        attrs.push_str(&format!(" next_start_line=\"{next_start}\""));
    }
    // Hashes the whole file, not the shown window — a partial read still
    // yields a guard the model can pass to `edit`/`patch`.
    if let Some(hash) = content_hash {
        attrs.push_str(&format!(" content_hash=\"{hash}\""));
    }

    let mut output = format!("<file {attrs}>\n{shown_content}");
    if truncated_by_lines {
        output.push_str(&format!(
            "\n[TRUNCATED] Showing lines {shown_first}-{shown_last} of {total_lines}. To continue, call read with path=\"{path_str}\" offset={next_start} limit={max_lines}\n"
        ));
    }
    if truncated_by_bytes {
        if shown_first == shown_last {
            // One line alone exceeds the byte budget: no start_line/max_lines
            // combination can ever reveal the elided middle, so the note must
            // not pretend otherwise — name the escape hatch that works.
            output.push_str(&format!(
                "\n[TRUNCATED] Line {shown_first} alone exceeds the {visible_bytes}-byte output budget; showing its head + tail. No line window can reveal the middle of one line — use a searched shell slice when needed.\n"
            ));
        } else {
            let narrower = (shown_last - shown_first).div_ceil(2).max(1);
            output.push_str(&format!(
                "\n[TRUNCATED] The selected range exceeded the {visible_bytes}-byte output budget; showing head + tail of lines {shown_first}-{shown_last}. Re-read narrower windows to see the middle, e.g. offset={shown_first} limit={narrower}, then advance offset.\n"
            ));
        }
    }
    output.push_str("</file>");

    // The file tool self-bounds at its own byte budget and carries its own continuation
    // contract (`next_start_line`), so the large-output spillover envelope
    // must never re-wrap a read result with a second, weaker truncation.
    ToolResult::success(output).with_metadata(json!({
        "evidence_routing": "inline",
        "content_hash": content_hash
    }))
}

async fn read_image_bytes_via_ocr(
    bytes: Vec<u8>,
    source_path: &Path,
    requested_path: &str,
    context: &ToolContext,
) -> Result<ToolResult, ToolError> {
    let source_name = source_path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string);
    let text = crate::tools::image_ocr::ocr_image_bytes(bytes, source_name, context).await?;
    Ok(ToolResult::success(format!(
        "<image_ocr path=\"{requested_path}\">\n{text}\n</image_ocr>"
    )))
}

fn has_pdf_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

fn is_image_for_ocr(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp"
            )
        })
}

fn parse_pages_arg(spec: &str) -> Option<(u32, u32)> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((a, b)) = trimmed.split_once('-') {
        let start: u32 = a.trim().parse().ok()?;
        let end: u32 = b.trim().parse().ok()?;
        if start == 0 || end < start {
            return None;
        }
        Some((start, end))
    } else {
        let n: u32 = trimmed.parse().ok()?;
        if n == 0 {
            return None;
        }
        Some((n, n))
    }
}

/// Clean PDF-extracted text for TUI display: collapse consecutive blank
/// lines (more than 1 becomes 1), replace NUL bytes with U+FFFD, replace
/// non-breaking spaces with regular spaces, and trim trailing whitespace
/// on each line. Produces output that won't clutter the transcript with
/// vertical gaps or invisible control characters.
fn clean_pdf_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut blank_run = 0usize;
    let mut any_content = false;
    for line in raw.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            blank_run = blank_run.saturating_add(1);
            if blank_run <= 1 {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            any_content = true;
            // Push cleaned characters directly — avoids a per-line
            // temporary String allocation.
            for c in trimmed.chars() {
                match c {
                    '\0' => out.push('\u{FFFD}'),
                    '\u{A0}' => out.push(' '),
                    other => out.push(other),
                }
            }
            out.push('\n');
        }
    }
    // Trim leading blank lines only — don't use str::trim() which
    // would also strip intentional indentation (e.g. centred titles).
    if any_content {
        let start = out.find(|c: char| c != '\n').unwrap_or(0);
        // Walk back from end to find the last non-newline character.
        let end = out.rfind(|c: char| c != '\n').map_or(out.len(), |i| {
            i + out[i..].chars().next().map_or(1, |c| c.len_utf8())
        });
        out[start..end].to_string()
    } else {
        String::new()
    }
}

async fn extract_pdf_bytes_result(
    bytes: &[u8],
    pages: Option<&str>,
    command: super::pdf::PdfTextCommand<'_>,
) -> Result<ToolResult, ToolError> {
    let page_range = match pages {
        Some(spec) => match parse_pages_arg(spec) {
            Some((start, end)) => Some((start, end)),
            None => {
                return Err(ToolError::invalid_input(format!(
                    "invalid `pages` value `{spec}` (expected `N` or `N-M`, e.g. `1-5`)"
                )));
            }
        },
        None => None,
    };

    read_pdf_bytes_with_command(bytes, page_range, command).await
}

async fn read_pdf_bytes_with_command(
    bytes: &[u8],
    page_range: Option<(u32, u32)>,
    command: super::pdf::PdfTextCommand<'_>,
) -> Result<ToolResult, ToolError> {
    let text = super::pdf::extract_bytes(bytes, page_range, command)
        .await
        .map_err(super::pdf::into_tool_error)?;
    Ok(ToolResult::success(clean_pdf_text(&text)))
}

// === WriteFileTool ===

/// Tool for writing UTF-8 files to the workspace.
pub struct WriteFileTool;

impl WriteFileTool {
    /// Execute the small-contract-shaped lowercase writer, with optional
    /// `expected_hash` and `dry_run`.
    pub(super) async fn execute_contract_write(
        input: Value,
        context: &ToolContext,
    ) -> Result<ToolResult, ToolError> {
        reject_primitive_unknown(
            &input,
            "write",
            &["path", "content", "line_ending", "expected_hash", "dry_run"],
        )?;
        let line_ending = requested_line_ending(&input)?;
        let path_str = required_str(&input, "path")?;
        let file_content = required_str(&input, "content")?;
        let expected_hash = optional_str(&input, "expected_hash")?;
        let dry_run = optional_bool(&input, "dry_run", false)?;
        check_contract_file_size(file_content.len())?;
        let confined_target = if write_uses_confined_io(context) {
            Some(resolve_confined_target_async(context, path_str, false).await?)
        } else {
            None
        };
        let (file_path, non_strict_plan) = match confined_target.as_ref() {
            Some((workspace_canonical, relative)) => {
                let path = workspace_canonical.join(relative);
                if is_codewhale_credential_path(&path) {
                    return Err(ToolError::permission_denied(
                        "write cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection",
                    ));
                }
                if expected_hash.is_some() {
                    enforce_read_denylist(Path::new(path_str), "write")?;
                    enforce_read_denylist_with_display(&path, Path::new(path_str), "write")?;
                }
                (path, None)
            }
            None => {
                let plan = if expected_hash.is_some() {
                    resolve_read_open_plan(context, path_str, "write", false, false).await?
                } else {
                    resolve_write_preread_plan(context, path_str, "write").await?
                };
                let path = plan.file_path.clone();
                (path, Some(plan))
            }
        };
        let recheck_plan = expected_hash.and_then(|_| non_strict_plan.clone());
        let mutation_guard = acquire_file_mutation(&file_path, context).await?;
        check_file_operation_cancelled(context)?;

        let (prior_id, prior) = match confined_target.as_ref() {
            Some((workspace_canonical, relative)) => match load_confined_prior_file(
                workspace_canonical,
                relative,
                &file_path,
                "write",
                path_str,
                Some(CONTRACT_FILE_MAX_BYTES),
                context,
            )
            .await?
            {
                ConfinedPrior::Missing => (None, None),
                ConfinedPrior::Existing { bytes, id } => (Some(id), Some(bytes)),
            },
            None => (
                None,
                load_contract_source(
                    non_strict_plan.expect("non-strict write plan"),
                    false,
                    context,
                )
                .await?,
            ),
        };
        let existed_before = prior.is_some();
        if let Some(expected) = expected_hash {
            verify_expected_snapshot(expected, prior.as_deref(), "write", path_str)?;
        } else if existed_before {
            context.require_fresh_read_before_write(&file_path, path_str)?;
        }
        let prior_bytes = prior.unwrap_or_default();
        let prior_contents = String::from_utf8_lossy(&prior_bytes);

        check_file_operation_cancelled(context)?;
        let mut written = write_line_endings(file_content, &prior_contents, line_ending, true)?;
        let kept_ending =
            (line_ending.is_none() && prior_contents.contains('\n') && written != file_content)
                .then(|| contract_line_ending(&prior_contents));
        guard_edit(
            &file_path,
            path_str,
            existed_before.then(|| prior_contents.as_ref()),
            &written,
        )?;
        if existed_before
            && let Some(normalized) = normalize_edit(&file_path, &prior_contents, &written).await
        {
            written = normalized;
        }
        if line_ending.is_some() {
            written = write_line_endings(&written, "", line_ending, true)?;
        }
        check_contract_file_size(written.len())?;
        check_file_operation_cancelled(context)?;
        if dry_run {
            drop(mutation_guard);
            return Ok(contract_dry_run_result(
                path_str,
                existed_before.then_some(prior_bytes.as_slice()),
                prior_contents.as_ref(),
                &written,
                written.as_bytes(),
                "write",
            ));
        }
        if let Some(expected) = expected_hash {
            let current = match confined_target.as_ref() {
                Some((workspace_canonical, relative)) => match load_confined_prior_file(
                    workspace_canonical,
                    relative,
                    &file_path,
                    "write",
                    path_str,
                    Some(CONTRACT_FILE_MAX_BYTES),
                    context,
                )
                .await?
                {
                    ConfinedPrior::Missing => None,
                    ConfinedPrior::Existing { bytes, .. } => Some(bytes),
                },
                None => {
                    load_contract_source(
                        recheck_plan.expect("expected_hash recheck plan"),
                        false,
                        context,
                    )
                    .await?
                }
            };
            verify_expected_snapshot(expected, current.as_deref(), "write", path_str)?;
            check_file_operation_cancelled(context)?;
        }
        if let Some((workspace_canonical, relative)) = confined_target.as_ref() {
            commit_confined_write(
                workspace_canonical,
                relative,
                &file_path,
                prior_id,
                written.clone().into_bytes(),
            )
            .await?;
        } else {
            if let Some(parent) = file_path.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|error| {
                    ToolError::execution_failed(format!(
                        "Failed to create directory {}: {error}",
                        parent.display()
                    ))
                })?;
            }
            check_file_operation_cancelled(context)?;
            run_blocking_write_atomic(&file_path, written.clone().into_bytes()).await?;
        }
        context.note_file_read(&file_path);
        drop(mutation_guard);

        let outcome = if existed_before { "updated" } else { "created" };
        let written_bytes = written.len();
        Ok(contract_mutation_result(
            path_str,
            prior_contents.as_ref(),
            &written,
            written.as_bytes(),
            outcome,
            match (line_ending, kept_ending) {
                (Some(ending), _) => format!(
                    "Successfully wrote {written_bytes} bytes to {path_str}; used {} line endings",
                    if ending == "\r\n" { "CRLF" } else { "LF" }
                ),
                (None, Some(ending)) => format!(
                    "Successfully wrote {written_bytes} bytes to {path_str}; kept the existing file's {} line endings",
                    if ending == "\r\n" { "CRLF" } else { "LF" }
                ),
                (None, None) => format!("Successfully wrote {written_bytes} bytes to {path_str}"),
            },
        ))
    }
}

#[async_trait]
impl ToolSpec for WriteFileTool {
    fn name(&self) -> &'static str {
        "write_file"
    }

    fn model_visible(&self) -> bool {
        false
    }

    fn description(&self) -> &'static str {
        "Write content to a UTF-8 file in the workspace. Unlike heredocs (`cat <<EOF > file`) or `echo > file` in `bash`, its diffs render inline and its approval shows the change. Creates or overwrites; parent directories are auto-created. Pass `expected_hash` (the `content_hash` from a prior `read`) to have the overwrite refused if the file changed since that read."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file. Alias: `file_path`"
                },
                "content": {
                    "type": "string",
                    "description": "Content to write"
                },
                "expected_hash": {
                    "type": "string",
                    "description": EXPECTED_HASH_DESCRIPTION
                },
                "line_ending": {
                    "type": "string",
                    "enum": ["preserve", "lf", "crlf"],
                    "description": "Default: preserve existing endings. Explicit lf/crlf converts CRLF and lone CR."
                }
            },
            "required": ["path", "content"]
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![
            ToolCapability::WritesFiles,
            ToolCapability::Sandboxable,
            ToolCapability::RequiresApproval,
        ]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        ApprovalRequirement::Suggest
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let mut input = input;
        apply_param_aliases(&mut input, PATH_ALIASES, "File write")?;
        WRITE_PARAMS.reject_unknown(&input)?;

        let path_str = required_str(&input, "path")?;
        let file_content = required_str(&input, "content")?;
        let expected_hash = optional_str(&input, "expected_hash")?;
        let line_ending = requested_line_ending(&input)?;

        let confined_target = if write_uses_confined_io(context) {
            Some(resolve_confined_target_async(context, path_str, false).await?)
        } else {
            None
        };
        let (file_path, non_strict_plan) = match confined_target.as_ref() {
            Some((workspace_canonical, relative)) => {
                let path = workspace_canonical.join(relative);
                if is_codewhale_credential_path(&path) {
                    return Err(ToolError::permission_denied(
                        "write_file cannot expose Codewhale configuration or credential-store files; use `codewhale config list` or `codewhale auth status` for safe inspection",
                    ));
                }
                if expected_hash.is_some() {
                    enforce_read_denylist(Path::new(path_str), "write_file")?;
                    enforce_read_denylist_with_display(&path, Path::new(path_str), "write_file")?;
                }
                (path, None)
            }
            None => {
                let plan = if expected_hash.is_some() {
                    resolve_read_open_plan(context, path_str, "write_file", false, false).await?
                } else {
                    resolve_write_preread_plan(context, path_str, "write_file").await?
                };
                let path = plan.file_path.clone();
                (path, Some(plan))
            }
        };
        let mutation_guard = acquire_file_mutation(&file_path, context).await?;

        let (existed_before, prior_id, prior_contents) = match confined_target.as_ref() {
            Some((workspace_canonical, relative)) => {
                match load_confined_prior_file(
                    workspace_canonical,
                    relative,
                    &file_path,
                    "write_file",
                    path_str,
                    None,
                    context,
                )
                .await?
                {
                    ConfinedPrior::Missing => (false, None, String::new()),
                    ConfinedPrior::Existing { bytes, id } => {
                        let contents = String::from_utf8(bytes).map_err(|error| {
                            ToolError::execution_failed(format!(
                                "Failed to read {}: {error}",
                                file_path.display()
                            ))
                        })?;
                        (true, Some(id), contents)
                    }
                }
            }
            None => match open_and_read_verified_bytes(
                non_strict_plan.expect("non-strict write_file plan"),
                None,
                true,
                "Failed to read",
            )
            .await?
            {
                Some((bytes, _fd_path)) => {
                    let contents = String::from_utf8(bytes).map_err(|error| {
                        ToolError::execution_failed(format!(
                            "Failed to read {}: {error}",
                            file_path.display()
                        ))
                    })?;
                    (true, None, contents)
                }
                None => (false, None, String::new()),
            },
        };

        // Content-hash guard (#3979), checked against the same snapshot the
        // diff is rendered from and before any directory or file is touched.
        if let Some(expected) = expected_hash {
            if !existed_before {
                // A hash describes a file that was read. Guarding a create is
                // a contradiction, and silently creating the file anyway would
                // defeat the guard the caller asked for — fail closed.
                return Err(ToolError::execution_failed(format!(
                    "File `write` refused: expected_hash was supplied but {path_str} does not exist, so there is no snapshot to verify and nothing was written. Recovery: drop `expected_hash` to create the file, or read the intended path first."
                )));
            }
            verify_expected_hash(Some(expected), prior_contents.as_bytes(), "write", path_str)?;
        } else if existed_before {
            context.require_fresh_read_before_write(&file_path, path_str)?;
        }

        let mut written = write_line_endings(file_content, &prior_contents, line_ending, false)?;

        guard_edit(
            &file_path,
            path_str,
            existed_before.then(|| prior_contents.as_ref()),
            &written,
        )?;
        if existed_before
            && let Some(normalized) = normalize_edit(&file_path, &prior_contents, &written).await
        {
            written = normalized;
        }

        if line_ending.is_some() {
            written = write_line_endings(&written, "", line_ending, true)?;
        }
        if let Some((workspace_canonical, relative)) = confined_target.as_ref() {
            commit_confined_write(
                workspace_canonical,
                relative,
                &file_path,
                prior_id,
                written.clone().into_bytes(),
            )
            .await?;
        } else {
            if let Some(parent) = file_path.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|error| {
                    ToolError::execution_failed(format!(
                        "Failed to create directory {}: {error}",
                        parent.display()
                    ))
                })?;
            }
            run_blocking_write_atomic(&file_path, written.clone().into_bytes()).await?;
        }
        context.note_file_read(&file_path);
        drop(mutation_guard);

        let display = file_path.display().to_string();
        let diff = make_unified_diff(&display, &prior_contents, &written);
        let summary = if existed_before {
            format!("Wrote {} bytes to {}", written.len(), display)
        } else {
            format!("Created {} ({} bytes)", display, written.len())
        };
        let summary = match line_ending {
            Some(ending) => format!(
                "{summary}; used {} line endings",
                if ending == "\r\n" { "CRLF" } else { "LF" }
            ),
            None => summary,
        };
        let body = if diff.is_empty() {
            format!("{summary}\n(no changes)")
        } else {
            format!("{diff}\n{summary}")
        };

        let outcome = if existed_before { "updated" } else { "created" };
        // Keep the execution-owned receipt workspace-relative even though the
        // legacy model-facing output above retains its resolved-path wording.
        let receipt_diff = make_unified_diff(path_str, &prior_contents, &written);
        Ok(ToolResult::success(body).with_metadata(json!({
            "event": "file.mutation",
            "mutation": {
                "diff": receipt_diff,
                "files": [mutation_file_entry(path_str, outcome, Some(written.as_bytes()))],
                "renames": []
            }
        })))
    }
}

// === EditFileTool ===

/// Tool for search/replace editing of files.
pub struct EditFileTool;

#[derive(Clone, Debug)]
struct ContractEdit {
    index: usize,
    old_text: String,
    new_text: String,
}

#[derive(Clone, Debug)]
struct ResolvedContractEdit {
    index: usize,
    start: usize,
    end: usize,
    replacement: String,
}

fn requested_line_ending(input: &Value) -> Result<Option<&'static str>, ToolError> {
    match input.get("line_ending") {
        None => Ok(None),
        Some(Value::String(value)) if value == "preserve" => Ok(None),
        Some(Value::String(value)) if value == "lf" => Ok(Some("\n")),
        Some(Value::String(value)) if value == "crlf" => Ok(Some("\r\n")),
        _ => Err(ToolError::invalid_input(
            "line_ending must be preserve, lf, or crlf",
        )),
    }
}

fn write_line_endings(
    content: &str,
    prior: &str,
    requested: Option<&str>,
    bounded: bool,
) -> Result<String, ToolError> {
    if bounded || requested.is_some() {
        check_contract_file_size(content.len())?;
    }
    if !bounded && requested.is_none() {
        return Ok(preserve_prior_line_endings(content, prior));
    }
    if requested.is_none() && prior.is_empty() {
        return Ok(content.to_string());
    }
    let normalized = normalize_contract_line_endings(content);
    let ending = requested.unwrap_or_else(|| contract_line_ending(prior));
    if bounded || requested.is_some() {
        let extra = if ending == "\r\n" {
            normalized.bytes().filter(|byte| *byte == b'\n').count()
        } else {
            0
        };
        check_contract_file_size(normalized.len().saturating_add(extra))?;
    }
    Ok(restore_contract_line_endings(&normalized, ending))
}

fn normalize_contract_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn contract_line_ending(text: &str) -> &'static str {
    match text.find('\n') {
        Some(index) if index > 0 && text.as_bytes()[index - 1] == b'\r' => "\r\n",
        _ => "\n",
    }
}

fn restore_contract_line_endings(text: &str, ending: &str) -> String {
    if ending == "\r\n" {
        text.replace('\n', "\r\n")
    } else {
        text.to_string()
    }
}

/// First code point of the placeholder range that carries one non-UTF-8 byte
/// through a text edit (Supplementary Private Use Area-A, U+F0000..=U+F00FF).
const RAW_BYTE_PLACEHOLDER_BASE: u32 = 0xF_0000;

fn is_raw_byte_placeholder(ch: char) -> bool {
    (RAW_BYTE_PLACEHOLDER_BASE..=RAW_BYTE_PLACEHOLDER_BASE + 0xFF).contains(&u32::from(ch))
}

/// Decode `bytes` for a text edit without losing any of them: valid UTF-8 is
/// kept as text and each invalid byte becomes a placeholder code point that
/// [`encode_lossless_text`] turns back into the same byte. A file that is not
/// UTF-8 and already uses the placeholder range (or edits that do) cannot be
/// round-tripped, so the edit is refused rather than risk a silent rewrite.
///
/// The flag is `true` only when placeholders were introduced. A valid UTF-8
/// file keeps its characters as they are, including any in the placeholder
/// range (Nerd Font icons live there), and is written back as plain UTF-8.
fn decode_bytes_losslessly(
    bytes: &[u8],
    edits: &[ContractEdit],
    path: &str,
) -> Result<(String, bool), ToolError> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok((text.to_string(), false));
    }
    let refuse = || {
        ToolError::execution_failed(format!(
            "Could not edit file {path}: it is not valid UTF-8 and uses characters Codewhale needs to keep its raw bytes intact. The file was not changed; use `apply_patch` or a shell tool for this file."
        ))
    };
    if edits.iter().any(|edit| {
        edit.old_text.chars().any(is_raw_byte_placeholder)
            || edit.new_text.chars().any(is_raw_byte_placeholder)
    }) {
        return Err(refuse());
    }
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        if chunk.valid().chars().any(is_raw_byte_placeholder) {
            return Err(refuse());
        }
        out.push_str(chunk.valid());
        for &byte in chunk.invalid() {
            out.push(
                char::from_u32(RAW_BYTE_PLACEHOLDER_BASE + u32::from(byte))
                    .expect("placeholder range holds valid code points"),
            );
        }
    }
    Ok((out, true))
}

/// Inverse of [`decode_bytes_losslessly`] for a file it decoded with
/// placeholders. Never call it on text from a valid UTF-8 file.
fn encode_lossless_text(text: &str) -> Vec<u8> {
    if !text.chars().any(is_raw_byte_placeholder) {
        return text.as_bytes().to_vec();
    }
    let mut out = Vec::with_capacity(text.len());
    let mut buf = [0_u8; 4];
    for ch in text.chars() {
        if is_raw_byte_placeholder(ch) {
            out.push((u32::from(ch) - RAW_BYTE_PLACEHOLDER_BASE) as u8);
        } else {
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        }
    }
    out
}

// Raw-byte placeholders use four UTF-8 bytes in memory but encode as one.
fn contract_encoded_size(text: &str, has_raw_bytes: bool) -> usize {
    if has_raw_bytes {
        text.chars()
            .map(|ch| {
                if is_raw_byte_placeholder(ch) {
                    1
                } else {
                    ch.len_utf8()
                }
            })
            .sum()
    } else {
        text.len()
    }
}

fn append_contract_text(
    result: &mut String,
    encoded_size: &mut usize,
    text: &str,
    has_raw_bytes: bool,
) -> Result<(), ToolError> {
    let next = encoded_size.saturating_add(contract_encoded_size(text, has_raw_bytes));
    check_contract_file_size(next)?;
    result.push_str(text);
    *encoded_size = next;
    Ok(())
}

/// The line terminator of each line in `text`, in order (`\r\n`, `\n` or a
/// lone `\r`). The k-th entry ends the k-th line of the LF-normalized text.
fn line_terminators(text: &str) -> Vec<&'static str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                out.push("\r\n");
                index += 2;
            }
            b'\r' => {
                out.push("\r");
                index += 1;
            }
            b'\n' => {
                out.push("\n");
                index += 1;
            }
            _ => index += 1,
        }
    }
    out
}

/// Give every line an edit left alone its original terminator back, and the
/// file's dominant `fallback` terminator to lines the edit wrote (B6). The
/// edit ran on LF-normalized text; restoring one style for the whole file
/// rewrote mixed-ending files on lines nobody touched.
fn restore_line_endings_per_line(
    original: &str,
    normalized_original: &str,
    updated: &str,
    fallback: &str,
    has_raw_bytes: bool,
) -> Result<String, ToolError> {
    let terminators = line_terminators(original);
    if terminators.iter().all(|ending| *ending == fallback) {
        let extra = if fallback == "\r\n" {
            updated.bytes().filter(|byte| *byte == b'\n').count()
        } else {
            0
        };
        check_contract_file_size(
            contract_encoded_size(updated, has_raw_bytes).saturating_add(extra),
        )?;
        return Ok(restore_contract_line_endings(updated, fallback));
    }
    let diff = similar::TextDiff::configure()
        .timeout(std::time::Duration::from_secs(1))
        .diff_lines(normalized_original, updated);
    let mut out = String::new();
    let mut encoded_size = 0;
    for change in diff.iter_all_changes() {
        let ending = match change.tag() {
            similar::ChangeTag::Delete => continue,
            similar::ChangeTag::Equal => change
                .old_index()
                .and_then(|index| terminators.get(index).copied())
                .unwrap_or(fallback),
            similar::ChangeTag::Insert => fallback,
        };
        let line = change.value();
        match line.strip_suffix('\n') {
            Some(body) => {
                append_contract_text(&mut out, &mut encoded_size, body, has_raw_bytes)?;
                append_contract_text(&mut out, &mut encoded_size, ending, has_raw_bytes)?;
            }
            None => append_contract_text(&mut out, &mut encoded_size, line, has_raw_bytes)?,
        }
    }
    Ok(out)
}

/// Rewrite `content` to match the line-ending style of an existing file's
/// `prior` content, so a full-file overwrite (`write_file` / contract `write`)
/// does not silently flip a CRLF (Windows) file to LF — the same policy
/// `edit_file` applies. A brand-new file (no prior content) is returned
/// verbatim: there is no style to preserve.
fn preserve_prior_line_endings(content: &str, prior: &str) -> String {
    if prior.is_empty() {
        return content.to_string();
    }
    restore_contract_line_endings(
        &normalize_contract_line_endings(content),
        contract_line_ending(prior),
    )
}

/// Fallback matching view used only after a literal match fails. It follows
/// The small-contract normalization categories while leaving the public schema as
/// exact-text replacement rather than teaching a second edit mode.
fn normalize_contract_fuzzy(text: &str) -> String {
    let compatible = text.nfkc().collect::<String>();
    let mut trimmed = String::with_capacity(compatible.len());
    for (index, line) in compatible.split('\n').enumerate() {
        if index > 0 {
            trimmed.push('\n');
        }
        trimmed.push_str(line.trim_end());
    }
    trimmed.chars().map(contract_fuzzy_char).collect()
}

fn contract_fuzzy_char(ch: char) -> char {
    match ch {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}'
        | '\u{2212}' => '-',
        '\u{00A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
        other => other,
    }
}

fn contract_fuzzy_offsets(original: &str, normalized: &str) -> Option<Vec<(usize, usize)>> {
    fn trim_line(rebuilt: &mut String, line_start: usize, offsets: &mut [(usize, usize)]) {
        let kept = line_start + rebuilt[line_start..].trim_end().len();
        rebuilt.truncate(kept);
        for offset in offsets.iter_mut().rev() {
            if offset.0 <= kept {
                break;
            }
            offset.0 = kept;
        }
    }
    let mut rebuilt = String::with_capacity(normalized.len());
    let mut offsets = vec![(0, 0)];
    let mut line_start = 0;
    for (index, ch) in original.char_indices() {
        if ch == '\n' {
            trim_line(&mut rebuilt, line_start, &mut offsets);
            rebuilt.push('\n');
            line_start = rebuilt.len();
        } else {
            rebuilt.extend(std::iter::once(ch).nfkc().map(contract_fuzzy_char));
        }
        offsets.push((rebuilt.len(), index + ch.len_utf8()));
    }
    trim_line(&mut rebuilt, line_start, &mut offsets);
    (rebuilt == normalized).then_some(offsets)
}

fn remap_single_fuzzy_edit(
    original: &str,
    normalized: &str,
    fuzzy_start: usize,
    fuzzy_end: usize,
    norm_offset: usize,
    orig_offset: usize,
) -> Option<(usize, usize, usize)> {
    let offsets = contract_fuzzy_offsets(original, normalized)?;
    let (rel_start, rel_end) = (fuzzy_start - norm_offset, fuzzy_end - norm_offset);
    let first_start = offsets.partition_point(|entry| entry.0 < rel_start);
    let first_end = offsets.partition_point(|entry| entry.0 < rel_end);
    let last_end = offsets.partition_point(|entry| entry.0 <= rel_end);
    let start = offsets
        .get(first_start)
        .filter(|entry| entry.0 == rel_start)?
        .1;
    let tight_end = offsets.get(first_end).filter(|entry| entry.0 == rel_end)?.1;
    let greedy_end = offsets[..last_end]
        .last()
        .filter(|entry| entry.0 == rel_end)?
        .1;
    Some((
        orig_offset + start,
        orig_offset + tight_end,
        orig_offset + greedy_end,
    ))
}

fn text_matches(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    haystack
        .match_indices(needle)
        .map(|(start, matched)| (start, start + matched.len()))
        .collect()
}

fn contract_edit_not_found(
    base: &str,
    old_text: &str,
    path: &str,
    index: usize,
    total: usize,
    has_raw_bytes: bool,
) -> ToolError {
    let header = if total == 1 {
        format!(
            "Could not find the text in {path}. The old text must match the file exactly; only NFKC Unicode folding, punctuation and Unicode-space mapping, line endings, and per-line trailing whitespace are normalized automatically."
        )
    } else {
        format!(
            "Could not find edits[{index}] in {path}. The oldText must match the file exactly; only NFKC Unicode folding, punctuation and Unicode-space mapping, line endings, and per-line trailing whitespace are normalized automatically."
        )
    };
    let display_base: Cow<'_, str> = if has_raw_bytes {
        Cow::Owned(
            base.chars()
                .map(|ch| {
                    if is_raw_byte_placeholder(ch) {
                        '\u{FFFD}'
                    } else {
                        ch
                    }
                })
                .collect(),
        )
    } else {
        Cow::Borrowed(base)
    };
    let hint = nearest_match_hint(display_base.as_ref(), old_text, false, false);
    if hint.is_empty() {
        ToolError::execution_failed(header)
    } else {
        ToolError::execution_failed(format!("{header}\n{}", hint.trim_end()))
    }
}

fn contract_edit_duplicate(path: &str, index: usize, total: usize, matches: usize) -> ToolError {
    if total == 1 {
        ToolError::execution_failed(format!(
            "Found {matches} occurrences of the text in {path}. The text must be unique. Please provide more context to make it unique."
        ))
    } else {
        ToolError::execution_failed(format!(
            "Found {matches} occurrences of edits[{index}] in {path}. Each oldText must be unique. Please provide more context to make it unique."
        ))
    }
}

fn prepare_contract_edit_input(mut input: Value) -> Result<Value, ToolError> {
    for key in ["oldText", "newText"] {
        if let Some(text) = input.get(key).and_then(Value::as_str) {
            check_contract_file_size(text.len())?;
        }
    }
    if let Some(encoded) = input.get("edits").and_then(Value::as_str) {
        check_contract_file_size(encoded.len())?;
    }
    let object = input
        .as_object_mut()
        .ok_or_else(|| ToolError::invalid_input("edit input must be an object"))?;
    if let Some(Value::String(encoded)) = object.get("edits")
        && let Ok(decoded) = serde_json::from_str::<Value>(encoded)
        && decoded.is_array()
    {
        object.insert("edits".to_string(), decoded);
    }

    let legacy_old = object
        .get("oldText")
        .and_then(Value::as_str)
        .map(str::to_string);
    let legacy_new = object
        .get("newText")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let (Some(old_text), Some(new_text)) = (legacy_old, legacy_new) {
        let legacy = json!({"oldText": old_text, "newText": new_text});
        let mut edits = match object.remove("edits") {
            Some(Value::Array(edits)) => edits,
            _ => Vec::new(),
        };
        edits.push(legacy);
        object.insert("edits".to_string(), Value::Array(edits));
        object.remove("oldText");
        object.remove("newText");
    }
    Ok(input)
}

fn parse_contract_edits(input: &Value) -> Result<Vec<ContractEdit>, ToolError> {
    let raw = input
        .get("edits")
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::invalid_input("edits must be an array"))?;
    if raw.is_empty() {
        return Err(ToolError::invalid_input(
            "edit requires at least one replacement in edits",
        ));
    }
    let mut replacement_bytes = 0usize;
    raw.iter()
        .enumerate()
        .map(|(index, edit)| {
            reject_primitive_unknown(edit, &format!("edits[{index}]"), &["oldText", "newText"])?;
            let old_text = required_str(edit, "oldText")?;
            let new_text = required_str(edit, "newText")?;
            check_contract_file_size(old_text.len())?;
            check_contract_file_size(new_text.len())?;
            // All non-overlapping replacements survive into the output. Count
            // normalized bytes before copying another large replacement.
            replacement_bytes = replacement_bytes
                .saturating_add(new_text.len() - new_text.match_indices("\r\n").count());
            check_contract_file_size(replacement_bytes)?;
            if old_text.is_empty() {
                return Err(ToolError::invalid_input(format!(
                    "edits[{index}].oldText must not be empty"
                )));
            }
            Ok(ContractEdit {
                index,
                old_text: normalize_contract_line_endings(old_text),
                new_text: normalize_contract_line_endings(new_text),
            })
        })
        .collect()
}

fn apply_resolved_edits(
    base: &str,
    edits: &[ResolvedContractEdit],
    offset: usize,
    has_raw_bytes: bool,
) -> Result<String, ToolError> {
    let mut encoded_size = contract_encoded_size(base, has_raw_bytes);
    check_contract_file_size(encoded_size)?;
    let mut updated = base.to_string();
    for edit in edits.iter().rev() {
        let range = edit.start.saturating_sub(offset)..edit.end.saturating_sub(offset);
        let removed = &updated[range.clone()];
        let projected_string_size = updated
            .len()
            .saturating_sub(removed.len())
            .saturating_add(edit.replacement.len());
        encoded_size = encoded_size
            .saturating_sub(contract_encoded_size(removed, has_raw_bytes))
            .saturating_add(contract_encoded_size(&edit.replacement, has_raw_bytes));
        // Reject each intermediate replacement before String::replace_range
        // allocates; raw-byte placeholders are at most four bytes in memory.
        check_contract_file_size(encoded_size)?;
        if projected_string_size > CONTRACT_FILE_MAX_BYTES * if has_raw_bytes { 4 } else { 1 } {
            check_contract_file_size(CONTRACT_FILE_MAX_BYTES + 1)?;
        }
        updated.replace_range(range, &edit.replacement);
    }
    Ok(updated)
}

fn lines_with_endings(text: &str) -> Vec<&str> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split_inclusive('\n').collect()
    }
}

fn line_spans(text: &str) -> Vec<(usize, usize)> {
    let mut offset = 0usize;
    lines_with_endings(text)
        .into_iter()
        .map(|line| {
            let span = (offset, offset + line.len());
            offset = span.1;
            span
        })
        .collect()
}

fn touched_line_range(
    spans: &[(usize, usize)],
    match_start: usize,
    match_end: usize,
) -> Result<(usize, usize), ToolError> {
    let start = spans
        .iter()
        .position(|(line_start, line_end)| match_start >= *line_start && match_start < *line_end)
        .ok_or_else(|| ToolError::execution_failed("edit match fell outside the file"))?;
    let mut end = start;
    while end < spans.len() && spans[end].1 < match_end {
        end += 1;
    }
    if end >= spans.len() {
        return Err(ToolError::execution_failed(
            "edit match fell outside the file",
        ));
    }
    Ok((start, end + 1))
}

struct MappedContractEdit {
    index: usize,
    start: usize,
    end: usize,
    tight_end: usize,
    replacement: String,
}

enum ResolvedEditKind {
    Exact {
        start: usize,
        end: usize,
    },
    Fuzzy {
        fuzzy_start: usize,
        fuzzy_end: usize,
    },
}

struct PendingContractEdit {
    index: usize,
    replacement: String,
    kind: ResolvedEditKind,
}

fn normalized_offset_in_original(original: &str, byte_offset: usize) -> usize {
    let prefix = &original[..byte_offset];
    let rest_of_line = original[byte_offset..]
        .split('\n')
        .next()
        .unwrap_or_default();
    if rest_of_line.trim_end().is_empty() {
        normalize_contract_fuzzy(prefix).len()
    } else {
        let mut with_sentinel = String::with_capacity(prefix.len() + 1);
        with_sentinel.push_str(prefix);
        with_sentinel.push('a');
        normalize_contract_fuzzy(&with_sentinel)
            .len()
            .saturating_sub(1)
    }
}

fn finalize_mapped_edits(
    mut edits: Vec<MappedContractEdit>,
    path: &str,
) -> Result<Vec<ResolvedContractEdit>, ToolError> {
    edits.sort_by_key(|edit| (edit.start, edit.tight_end, edit.end));
    for index in 1..edits.len() {
        let next_start = edits[index].start;
        let next_index = edits[index].index;
        let previous = &mut edits[index - 1];
        if previous.tight_end > next_start {
            return Err(ToolError::execution_failed(format!(
                "edits[{}] and edits[{}] overlap in {path}; merge them or target separate regions",
                previous.index, next_index
            )));
        }
        if previous.end > next_start {
            previous.end = next_start;
        }
    }
    Ok(edits
        .into_iter()
        .map(|edit| ResolvedContractEdit {
            index: edit.index,
            start: edit.start,
            end: edit.end,
            replacement: edit.replacement,
        })
        .collect())
}

fn apply_mixed_contract_edits(
    base: &str,
    fuzzy_base: &str,
    pending: Vec<PendingContractEdit>,
    path: &str,
    has_raw_bytes: bool,
) -> Result<String, ToolError> {
    let original_lines = lines_with_endings(base);
    let original_spans = line_spans(base);
    let fuzzy_spans = line_spans(fuzzy_base);
    if original_lines.len() != fuzzy_spans.len() {
        return Err(ToolError::execution_failed(
            "fuzzy edit could not preserve the file's untouched lines",
        ));
    }

    struct PlacedEdit {
        start_line: usize,
        end_line: usize,
        sort_pos: usize,
        pending: PendingContractEdit,
        mapped: Option<MappedContractEdit>,
    }

    let mut placed = Vec::with_capacity(pending.len());
    let mut all_mapped = true;
    for item in pending {
        match item.kind {
            ResolvedEditKind::Exact { start, end } => {
                let (start_line, end_line) = touched_line_range(&original_spans, start, end)?;
                let mapped = MappedContractEdit {
                    index: item.index,
                    start,
                    end,
                    tight_end: end,
                    replacement: item.replacement.clone(),
                };
                placed.push(PlacedEdit {
                    start_line,
                    end_line,
                    sort_pos: start,
                    pending: item,
                    mapped: Some(mapped),
                });
            }
            ResolvedEditKind::Fuzzy {
                fuzzy_start,
                fuzzy_end,
            } => {
                let (start_line, end_line) =
                    touched_line_range(&fuzzy_spans, fuzzy_start, fuzzy_end)?;
                let orig_start = original_spans[start_line].0;
                let orig_end = original_spans[end_line - 1].1;
                let norm_start = fuzzy_spans[start_line].0;
                let norm_end = fuzzy_spans[end_line - 1].1;
                let mapped = remap_single_fuzzy_edit(
                    &base[orig_start..orig_end],
                    &fuzzy_base[norm_start..norm_end],
                    fuzzy_start,
                    fuzzy_end,
                    norm_start,
                    orig_start,
                )
                .map(|(start, tight_end, end)| MappedContractEdit {
                    index: item.index,
                    start,
                    end,
                    tight_end,
                    replacement: item.replacement.clone(),
                });
                if mapped.is_none() {
                    all_mapped = false;
                }
                let sort_pos = mapped.as_ref().map_or(fuzzy_start, |m| m.start);
                placed.push(PlacedEdit {
                    start_line,
                    end_line,
                    sort_pos,
                    pending: item,
                    mapped,
                });
            }
        }
    }

    if all_mapped {
        let mapped = placed
            .into_iter()
            .filter_map(|item| item.mapped)
            .collect::<Vec<_>>();
        let resolved = finalize_mapped_edits(mapped, path)?;
        return apply_resolved_edits(base, &resolved, 0, has_raw_bytes);
    }

    placed.sort_by_key(|item| (item.start_line, item.end_line, item.sort_pos));

    struct Group {
        start_line: usize,
        end_line: usize,
        items: Vec<PlacedEdit>,
    }

    let mut groups: Vec<Group> = Vec::new();
    for item in placed {
        if let Some(group) = groups.last_mut()
            && item.start_line < group.end_line
        {
            group.end_line = group.end_line.max(item.end_line);
            group.items.push(item);
        } else {
            groups.push(Group {
                start_line: item.start_line,
                end_line: item.end_line,
                items: vec![item],
            });
        }
    }

    let mut result = String::new();
    let mut encoded_size = 0;
    let mut original_line = 0usize;
    for group in groups {
        for line in &original_lines[original_line..group.start_line] {
            append_contract_text(&mut result, &mut encoded_size, line, has_raw_bytes)?;
        }
        let group_orig_start = original_spans[group.start_line].0;
        let group_orig_end = original_spans[group.end_line - 1].1;
        let group_original = &base[group_orig_start..group_orig_end];
        let replacement = if group.items.iter().all(|item| item.mapped.is_some()) {
            let mapped = group
                .items
                .into_iter()
                .filter_map(|item| item.mapped)
                .collect::<Vec<_>>();
            let resolved = finalize_mapped_edits(mapped, path)?;
            apply_resolved_edits(group_original, &resolved, group_orig_start, has_raw_bytes)?
        } else {
            let group_norm_start = fuzzy_spans[group.start_line].0;
            let group_norm_end = fuzzy_spans[group.end_line - 1].1;
            let group_normalized = &fuzzy_base[group_norm_start..group_norm_end];
            let mut resolved = group
                .items
                .into_iter()
                .map(|item| match item.pending.kind {
                    ResolvedEditKind::Fuzzy {
                        fuzzy_start,
                        fuzzy_end,
                    } => Ok(ResolvedContractEdit {
                        index: item.pending.index,
                        start: fuzzy_start - group_norm_start,
                        end: fuzzy_end - group_norm_start,
                        replacement: item.pending.replacement,
                    }),
                    ResolvedEditKind::Exact { start, end } => {
                        let norm_start =
                            normalized_offset_in_original(group_original, start - group_orig_start);
                        let norm_end =
                            normalized_offset_in_original(group_original, end - group_orig_start);
                        if norm_start > norm_end
                            || norm_end > group_normalized.len()
                            || !group_normalized.is_char_boundary(norm_start)
                            || !group_normalized.is_char_boundary(norm_end)
                        {
                            return Err(ToolError::execution_failed(
                                "fuzzy edit could not preserve the file's untouched lines",
                            ));
                        }
                        Ok(ResolvedContractEdit {
                            index: item.pending.index,
                            start: norm_start,
                            end: norm_end,
                            replacement: item.pending.replacement,
                        })
                    }
                })
                .collect::<Result<Vec<_>, ToolError>>()?;
            resolved.sort_by_key(|edit| (edit.start, edit.end));
            for pair in resolved.windows(2) {
                if pair[0].end > pair[1].start {
                    return Err(ToolError::execution_failed(format!(
                        "edits[{}] and edits[{}] overlap in {path}; merge them or target separate regions",
                        pair[0].index, pair[1].index
                    )));
                }
            }
            apply_resolved_edits(group_normalized, &resolved, 0, has_raw_bytes)?
        };
        append_contract_text(&mut result, &mut encoded_size, &replacement, has_raw_bytes)?;
        original_line = group.end_line;
    }
    for line in &original_lines[original_line..] {
        append_contract_text(&mut result, &mut encoded_size, line, has_raw_bytes)?;
    }
    Ok(result)
}

fn apply_contract_edits(
    base: &str,
    edits: &[ContractEdit],
    path: &str,
    has_raw_bytes: bool,
) -> Result<String, ToolError> {
    let mut fuzzy_base: Option<String> = None;
    let mut pending = Vec::with_capacity(edits.len());
    let mut any_fuzzy = false;

    for edit in edits {
        let exact = text_matches(base, &edit.old_text);
        if exact.len() == 1 {
            let (start, end) = exact[0];
            pending.push(PendingContractEdit {
                index: edit.index,
                replacement: edit.new_text.clone(),
                kind: ResolvedEditKind::Exact { start, end },
            });
            continue;
        }
        if exact.len() > 1 {
            return Err(contract_edit_duplicate(
                path,
                edit.index,
                edits.len(),
                exact.len(),
            ));
        }

        let fuzzy = fuzzy_base.get_or_insert_with(|| normalize_contract_fuzzy(base));
        let fuzzy_old = normalize_contract_fuzzy(&edit.old_text);
        let fuzzy_matches = text_matches(fuzzy, &fuzzy_old);
        let Some(&(fuzzy_start, fuzzy_end)) = fuzzy_matches.first() else {
            return Err(contract_edit_not_found(
                base,
                &edit.old_text,
                path,
                edit.index,
                edits.len(),
                has_raw_bytes,
            ));
        };
        if fuzzy_matches.len() > 1 {
            return Err(contract_edit_duplicate(
                path,
                edit.index,
                edits.len(),
                fuzzy_matches.len(),
            ));
        }
        any_fuzzy = true;
        pending.push(PendingContractEdit {
            index: edit.index,
            replacement: edit.new_text.clone(),
            kind: ResolvedEditKind::Fuzzy {
                fuzzy_start,
                fuzzy_end,
            },
        });
    }

    let updated = if any_fuzzy {
        apply_mixed_contract_edits(
            base,
            fuzzy_base.as_deref().unwrap_or_default(),
            pending,
            path,
            has_raw_bytes,
        )?
    } else {
        let mut resolved = pending
            .into_iter()
            .map(|item| match item.kind {
                ResolvedEditKind::Exact { start, end } => ResolvedContractEdit {
                    index: item.index,
                    start,
                    end,
                    replacement: item.replacement,
                },
                ResolvedEditKind::Fuzzy { .. } => unreachable!(),
            })
            .collect::<Vec<_>>();
        resolved.sort_by_key(|edit| (edit.start, edit.end));
        for pair in resolved.windows(2) {
            if pair[0].end > pair[1].start {
                return Err(ToolError::execution_failed(format!(
                    "edits[{}] and edits[{}] overlap in {path}; merge them or target separate regions",
                    pair[0].index, pair[1].index
                )));
            }
        }
        apply_resolved_edits(base, &resolved, 0, has_raw_bytes)?
    };
    if updated == base {
        return Err(ToolError::execution_failed(format!(
            "No changes made to {path}; the replacement produced identical content."
        )));
    }
    Ok(updated)
}

impl EditFileTool {
    pub(super) async fn execute_contract_edits(
        input: Value,
        context: &ToolContext,
    ) -> Result<ToolResult, ToolError> {
        let input = prepare_contract_edit_input(input)?;
        reject_primitive_unknown(
            &input,
            "edit",
            &["path", "edits", "expected_hash", "dry_run"],
        )?;
        let path_str = required_str(&input, "path")?;
        let expected_hash = optional_str(&input, "expected_hash")?;
        let dry_run = optional_bool(&input, "dry_run", false)?;
        let edits = parse_contract_edits(&input)?;
        let read_plan = resolve_read_open_plan(context, path_str, "edit", false, false).await?;
        let recheck_plan = expected_hash.map(|_| read_plan.clone());
        let file_path = read_plan.file_path.clone();
        let mutation_guard = acquire_file_mutation(&file_path, context).await?;
        check_file_operation_cancelled(context)?;

        let raw_bytes = load_contract_source(read_plan, true, context)
            .await?
            .ok_or_else(|| {
                ToolError::execution_failed(format!(
                    "Could not edit file {path_str}: file not found"
                ))
            })?;
        verify_expected_hash(expected_hash, &raw_bytes, "edit", path_str)?;
        check_file_operation_cancelled(context)?;
        // Bytes that are not UTF-8 ride through the edit as placeholders and
        // are written back unchanged (B6), instead of becoming U+FFFD.
        let (raw, has_raw_bytes) = decode_bytes_losslessly(&raw_bytes, &edits, path_str)?;
        let (bom, without_bom) = raw
            .strip_prefix('\u{FEFF}')
            .map_or(("", raw.as_str()), |text| ("\u{FEFF}", text));
        let ending = contract_line_ending(without_bom);
        let normalized = normalize_contract_line_endings(without_bom);
        let updated = apply_contract_edits(&normalized, &edits, path_str, has_raw_bytes)?;
        check_file_operation_cancelled(context)?;
        let restored = restore_line_endings_per_line(
            without_bom,
            &normalized,
            &updated,
            ending,
            has_raw_bytes,
        )?;
        check_contract_file_size(
            bom.len()
                .saturating_add(contract_encoded_size(&restored, has_raw_bytes)),
        )?;
        let mut final_content = format!("{bom}{restored}");
        guard_edit(&file_path, path_str, Some(&raw), &final_content)?;
        if let Some(normalized) = normalize_edit(&file_path, &raw, &final_content).await {
            final_content = normalized;
        }

        check_contract_file_size(contract_encoded_size(&final_content, has_raw_bytes))?;
        check_file_operation_cancelled(context)?;
        let bytes = if has_raw_bytes {
            encode_lossless_text(&final_content)
        } else {
            final_content.clone().into_bytes()
        };
        check_contract_file_size(bytes.len())?;
        check_file_operation_cancelled(context)?;
        if dry_run {
            drop(mutation_guard);
            return Ok(contract_dry_run_result(
                path_str,
                Some(raw_bytes.as_slice()),
                &raw,
                &final_content,
                &bytes,
                "edit",
            ));
        }
        if let (Some(expected), Some(plan)) = (expected_hash, recheck_plan) {
            let current = load_contract_source(plan, false, context).await?;
            verify_expected_snapshot(expected, current.as_deref(), "edit", path_str)?;
            check_file_operation_cancelled(context)?;
        }
        // The mutation worker owns completion after atomic replacement starts.
        run_blocking_write_atomic(&file_path, bytes.clone()).await?;
        context.note_file_read(&file_path);
        drop(mutation_guard);

        Ok(contract_mutation_result(
            path_str,
            &raw,
            &final_content,
            &bytes,
            "updated",
            format!(
                "Successfully replaced {} block(s) in {path_str}.",
                edits.len()
            ),
        ))
    }
}

#[async_trait]
impl ToolSpec for EditFileTool {
    fn name(&self) -> &'static str {
        "edit_file"
    }

    fn model_visible(&self) -> bool {
        false
    }

    fn description(&self) -> &'static str {
        "Open the file with `read` in this session before exact search/replace. By default `search` must match once. Misses trigger leading-whitespace-tolerant fuzzy matching and punctuation/line-ending normalization fallbacks. Set `expected_hash` to the prior `content_hash` to reject stale edits. Returns a compact unified diff. `apply_patch` handles structural or multi-file edits. Use `write` for whole files."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file. Alias: `file_path`"
                },
                "search": {
                    "type": "string",
                    "description": "Exact text to search for, including whitespace, indentation, and newlines. Aliases: `old_string`, `old_str`, `oldText`"
                },
                "replace": {
                    "type": "string",
                    "description": "Text to replace with. Aliases: `new_string`, `new_str`, `newText`"
                },
                "expected_hash": {
                    "type": "string",
                    "description": EXPECTED_HASH_DESCRIPTION
                }
            },
            "required": ["path", "search", "replace"]
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![
            ToolCapability::WritesFiles,
            ToolCapability::Sandboxable,
            ToolCapability::RequiresApproval,
        ]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        ApprovalRequirement::Suggest
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        // Translate known cross-harness spellings (`old_string`/`new_string`,
        // `old_str`/`new_str`, …) onto `search`/`replace` first, then reject
        // whatever is left that we do not implement. #5209 required that a
        // mis-named edit never produce a success-shaped receipt for a file
        // that did not change; performing the edit the model unambiguously
        // asked for satisfies that more directly than refusing it did.
        let mut input = input;
        apply_param_aliases(&mut input, PATH_ALIASES, "File edit")?;
        apply_param_aliases(&mut input, EDIT_ALIASES, "File edit")?;
        EDIT_PARAMS.reject_unknown(&input)?;

        let path_str = required_str(&input, "path")?;
        let search = required_str(&input, "search")?;
        let replace = required_str(&input, "replace")?;
        let expected_hash = optional_str(&input, "expected_hash")?;

        if search == replace {
            // #5003 — long-text edits repeatedly failed here because the model
            // generated a `replace` identical to `search`. A bare "no change"
            // message gave no hint of the root cause, so the model retried the
            // same broken call. Spell out the failure and the recovery path.
            let char_count = search.chars().count();
            let line_count = search.lines().count();
            return Err(ToolError::invalid_input(format!(
                "search and replace are identical ({char_count} chars, {line_count} lines), so no change is possible. This usually means `replace` was copied verbatim from `search` instead of carrying the intended edits. Recovery: re-read the file with `read`, then retry with a `replace` that is genuinely different from `search`; for large multi-line rewrites prefer apply_patch with a unified diff."
            )));
        }
        if search.is_empty() {
            return Err(ToolError::invalid_input("search must not be empty"));
        }
        if let Some(reason) = edit_payload_looks_corrupted(search, replace) {
            return Err(ToolError::invalid_input(format!(
                "edit_file refused corrupted payload: {reason}. Recovery: re-read the file and retry with a complete replace (or use apply_patch for brace-heavy multi-line edits)."
            )));
        }

        let read_plan =
            resolve_read_open_plan(context, path_str, "edit_file", false, false).await?;
        let file_path = read_plan.file_path.clone();
        context.require_fresh_file_read(&file_path, path_str)?;

        let (content_bytes, _fd_path) =
            open_and_read_verified_bytes(read_plan.clone(), None, false, "Failed to read")
                .await?
                .ok_or_else(|| {
                    ToolError::execution_failed(format!(
                        "Failed to read {}: file not found",
                        file_path.display()
                    ))
                })?;
        let contents = String::from_utf8(content_bytes).map_err(|e| {
            ToolError::execution_failed(format!("Failed to read {}: {}", file_path.display(), e))
        })?;

        // Content-hash guard (#3979). Verified against `contents` — the exact
        // snapshot every match below is computed from and that the write is
        // derived from — and before any search/replace work, so a stale hash
        // can never reach the filesystem regardless of what the search would
        // have matched.
        verify_expected_hash(expected_hash, contents.as_bytes(), "edit", path_str)?;

        // Models provide LF newlines even when the file on disk uses CRLF.
        // Match in a newline-normalized view, while retaining the sparse
        // positions where CR bytes were removed so only the original span is
        // replaced and the rest of the file stays byte-for-byte untouched.
        let (normalized_contents, crlf_positions) = normalize_crlf_with_positions(&contents);
        let normalized_search = normalize_crlf(search);
        let mut exact_ranges = normalized_contents
            .match_indices(normalized_search.as_ref())
            .map(|(start, matched)| (start, start + matched.len()));
        let first_exact_match = exact_ranges
            .next()
            .map(|range| map_normalized_range(range, crlf_positions.as_deref()));
        let exact_count = usize::from(first_exact_match.is_some()) + exact_ranges.count();

        let ((match_start, match_end), fuzz_kind) = if exact_count == 0 {
            // First fallback: tolerate indentation differences.
            let indent_matches = map_normalized_ranges(
                leading_whitespace_fuzzy_matches(
                    normalized_contents.as_ref(),
                    normalized_search.as_ref(),
                ),
                crlf_positions.as_deref(),
            );
            match indent_matches.as_slice() {
                [(start, end)] => ((*start, *end), Some("indentation")),
                [] => {
                    // Second fallback: tolerate typographic-punctuation
                    // drift (smart quotes, em-dashes, NBSP). Picks up the
                    // copy-paste failure mode where a browser/chat client
                    // silently substituted Unicode punctuation in for the
                    // ASCII the file actually contains.
                    let punct_matches = map_normalized_ranges(
                        punctuation_normalized_matches(
                            normalized_contents.as_ref(),
                            normalized_search.as_ref(),
                        ),
                        crlf_positions.as_deref(),
                    );
                    match punct_matches.as_slice() {
                        [] => {
                            // #5003 — the model could not tell why its search
                            // missed; show the first lines of the search text
                            // so it can compare against the file's contents.
                            return Err(ToolError::execution_failed(format!(
                                "Search string not found in {}. The search text starts with:\n{}\n{}Recovery: retry with the search copied from the lines above, or call `read` with path=\"{path_str}\" to inspect the current contents.",
                                file_path.display(),
                                preview_search_for_error(search),
                                nearest_match_hint(
                                    normalized_contents.as_ref(),
                                    normalized_search.as_ref(),
                                    crlf_positions.is_some(),
                                    search.contains('\r'),
                                ),
                            )));
                        }
                        [(start, end)] => ((*start, *end), Some("punctuation")),
                        _ => {
                            return Err(ToolError::execution_failed(format!(
                                "File `edit` search is non-unique after punctuation normalization: matched {} locations in {}. Recovery: call `read` with path=\"{path_str}\" and retry with surrounding lines that make the search unique.",
                                punct_matches.len(),
                                file_path.display()
                            )));
                        }
                    }
                }
                _ => {
                    return Err(ToolError::execution_failed(format!(
                        "File `edit` search is non-unique after indentation normalization: matched {} locations in {}. Recovery: call `read` with path=\"{path_str}\" and retry with surrounding lines that make the search unique.",
                        indent_matches.len(),
                        file_path.display()
                    )));
                }
            }
        } else if exact_count > 1 {
            return Err(ToolError::execution_failed(format!(
                "File `edit` search is non-unique: matched {} locations in {}. \
                 Recovery: call `read` with path=\"{path_str}\" and retry with surrounding lines that make the search unique.",
                exact_count,
                file_path.display()
            )));
        } else {
            let Some((start, end)) = first_exact_match else {
                return Err(ToolError::execution_failed(
                    "edit_file internal range accounting failed — refusing write",
                ));
            };
            let fuzz_kind = (&contents[start..end] != search).then_some("line endings");
            ((start, end), fuzz_kind)
        };

        let effective_replace =
            normalize_replacement_line_endings(replace, crlf_positions.is_some());
        let mut updated = contents.clone();
        updated.replace_range(match_start..match_end, &effective_replace);
        if updated == contents {
            return Err(ToolError::invalid_input(
                "search and replace resolve to identical file contents after line-ending normalization, no change intended",
            ));
        }

        if let Some(reason) = invalid_preprocessor_edit(&file_path, &contents, &updated) {
            return Err(ToolError::invalid_input(format!(
                "edit_file refused corrupted payload: {reason}. Recovery: re-read the file and retry with a complete replace (or use apply_patch for brace-heavy multi-line edits)."
            )));
        }

        // Fidelity: the intended replace text must appear in the updated buffer
        // (empty replace is a valid deletion). Catches host/tool bridges that
        // claim success after mangling the payload.
        if !effective_replace.is_empty() && !updated.contains(&effective_replace) {
            return Err(ToolError::execution_failed(
                "edit_file internal fidelity check failed: replace text missing from updated buffer — refusing write",
            ));
        }

        guard_edit(&file_path, path_str, Some(&contents), &updated)?;

        // #6205 — normalize after the syntax gate so the next turn's anchors
        // match the bytes on disk rather than the text the model emitted.
        let normalized_formatting = match normalize_edit(&file_path, &contents, &updated).await {
            Some(normalized) => {
                updated = normalized;
                true
            }
            None => false,
        };

        run_blocking_write_atomic(&file_path, updated.clone().into_bytes()).await?;

        // #5209 — never emit a success receipt unless the on-disk write
        // actually applied. A fabricated "Replaced 1 occurrence" + diff is
        // worse than a hard error: models trust it and re-edit the same
        // span 3–5× before noticing nothing changed.
        let (on_disk_bytes, _fd_path) =
            open_and_read_verified_bytes(read_plan, None, false, "Failed to verify write to")
                .await?
                .ok_or_else(|| {
                    ToolError::execution_failed(format!(
                        "Failed to verify write to {}: file not found",
                        file_path.display()
                    ))
                })?;
        let on_disk = String::from_utf8(on_disk_bytes).map_err(|e| {
            ToolError::execution_failed(format!(
                "Failed to verify write to {}: {}",
                file_path.display(),
                e
            ))
        })?;
        if on_disk != updated {
            return Err(ToolError::execution_failed(format!(
                "edit_file write verification failed for {}: on-disk contents do not match the applied edit — refusing success receipt",
                file_path.display()
            )));
        }

        context.note_file_read(&file_path);

        let display = file_path.display().to_string();
        let diff = make_unified_diff(&display, &contents, &updated);
        let fuzz_note = match fuzz_kind {
            Some("indentation") => " (fuzzy indentation match)",
            Some("punctuation") => {
                " (fuzzy punctuation match — typographic quotes/dashes normalized)"
            }
            Some("line endings") => " (CRLF/LF-normalized match)",
            Some(other) => other,
            None => "",
        };
        let format_note = if normalized_formatting {
            NORMALIZED_NOTE
        } else {
            ""
        };
        let summary = format!("Replaced 1 occurrence in {display}{fuzz_note}{format_note}");
        let body = if diff.is_empty() {
            format!("{summary}\n(no textual changes)")
        } else {
            format!("{diff}\n{summary}")
        };

        // The structured receipt uses the requested workspace path instead of
        // the resolved host path retained by the legacy model-facing body.
        let receipt_diff = make_unified_diff(path_str, &contents, &updated);
        Ok(ToolResult::success(body).with_metadata(json!({
            "event": "file.mutation",
            "mutation": {
                "diff": receipt_diff,
                "files": [mutation_file_entry(path_str, "updated", Some(updated.as_bytes()))],
                "renames": []
            }
        })))
    }
}

/// Detect catastrophic argument corruption of brace-structured edits.
///
/// Models (and some host XML/JSON bridges) occasionally deliver a `replace`
/// payload where a multi-line `{ ... }` block collapsed to empty `[]` or `{}`
/// while `search` still contains the full structured original. Writing that
/// would brick Rust match arms / JSON objects. Fail closed with recovery text
/// instead of applying the mangled payload (dogfood 2026-07-24).
///
/// Unbalanced-to-unbalanced edits with the **same** brace/bracket delta are
/// legitimate (e.g. adding `});` inside a nested fragment). Only a *change*
/// in balance is treated as truncation/mangling. Empty-bracket collapse and
/// extreme-shrinkage guards remain.
fn edit_payload_looks_corrupted(search: &str, replace: &str) -> Option<&'static str> {
    let search_curly_open = search.matches('{').count();
    let search_curly_close = search.matches('}').count();
    let replace_curly_open = replace.matches('{').count();
    let replace_curly_close = replace.matches('}').count();
    let search_square_open = search.matches('[').count();
    let search_square_close = search.matches(']').count();
    let replace_square_open = replace.matches('[').count();
    let replace_square_close = replace.matches(']').count();

    let search_curly_delta = search_curly_open as i32 - search_curly_close as i32;
    let replace_curly_delta = replace_curly_open as i32 - replace_curly_close as i32;
    let search_square_delta = search_square_open as i32 - search_square_close as i32;
    let replace_square_delta = replace_square_open as i32 - replace_square_close as i32;

    // Same delta on both sides (including both unbalanced the same way) is
    // normal for fragment edits. Divergent deltas usually mean truncation.
    if search_curly_delta != replace_curly_delta {
        return Some(
            "search/replace change `{`/`}` brace balance — the tool-call arguments were likely truncated or mangled before apply",
        );
    }
    if search_square_delta != replace_square_delta {
        return Some(
            "search/replace change `[`/`]` bracket balance — the tool-call arguments were likely truncated or mangled before apply",
        );
    }

    // Dogfood 2026-07-24: multi-line Rust `{ ... }` search collapsed into an
    // empty `[ ... ]` placeholder (host/XML arg bridge ate the brace body).
    // Count non-whitespace, non-bracket payload chars; a near-empty bracket
    // husk with a tiny tail like `=> {},` is the signature of that failure.
    if search_curly_open >= 1 && replace_square_open >= 1 {
        let significant = replace
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '[' && *c != ']')
            .count();
        if significant <= 12 {
            return Some(
                "replace collapsed a brace-structured search block into an empty/placeholder bracket span — refusing to brick the file; re-send the full replace text (prefer apply_patch for multi-line match arms)",
            );
        }
    }

    // Extreme shrinkage with lost braces (e.g. 200-char match arm -> tiny stub).
    // Balanced-to-balanced nesting changes that shrink hard still look like
    // mangling; keep this guard even when deltas match.
    if search.len() >= 80
        && replace.len() * 8 < search.len()
        && search_curly_open >= 1
        && replace_curly_open < search_curly_open
    {
        return Some(
            "replace is drastically shorter than search and lost brace structure — likely argument mangling; refuse apply",
        );
    }

    None
}

const PREPROCESSOR_CONDITIONAL_ERROR: &str = "replace would change the C/C++ preprocessor conditional balance (#if/#ifdef/#ifndef vs #endif) — the search or replace text is missing a matching directive; copy the complete block including both its opening and closing directives";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct PreprocessorConditionalDebt {
    orphaned_closes: usize,
    unclosed_opens: usize,
}

impl PreprocessorConditionalDebt {
    fn total(self) -> usize {
        self.orphaned_closes + self.unclosed_opens
    }
}

/// Reject an edit only when it introduces new conditional-structure damage in
/// a file whose extension identifies it as C-family source. The whole file is
/// checked before and after the edit: complete block insertion/removal is safe,
/// while an orphaned opener or closer increases the structural debt. Existing
/// debt may be preserved or reduced so this guard never prevents a repair.
fn invalid_preprocessor_edit(path: &Path, before: &str, after: &str) -> Option<&'static str> {
    if !is_c_family_source(path) {
        return None;
    }

    let before_debt = preprocessor_conditional_debt(before);
    let after_debt = preprocessor_conditional_debt(after);
    let safe = after_debt == before_debt
        || after_debt.total() == 0
        || after_debt.total() < before_debt.total();

    (!safe).then_some(PREPROCESSOR_CONDITIONAL_ERROR)
}

fn is_c_family_source(path: &Path) -> bool {
    const EXTENSIONS: &[&str] = &[
        "c", "cc", "cp", "cpp", "cxx", "h", "h++", "hh", "hpp", "hxx", "inl", "ipp", "ixx", "m",
        "mm", "tpp", "cu", "cuh", "cppm",
    ];

    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

/// Measure unmatched preprocessor conditionals across an entire source file.
/// Tracking nesting (instead of comparing span-level tuple counts) also catches
/// an `#endif` moved before its opener. Whitespace between `#` and the directive
/// name is accepted, as it is by C preprocessors.
fn preprocessor_conditional_debt(text: &str) -> PreprocessorConditionalDebt {
    let mut depth = 0usize;
    let mut orphaned_closes = 0usize;

    for line in text.lines() {
        match preprocessor_directive(line) {
            Some("if" | "ifdef" | "ifndef") => depth += 1,
            Some("endif") if depth == 0 => orphaned_closes += 1,
            Some("endif") => depth -= 1,
            _ => {}
        }
    }

    PreprocessorConditionalDebt {
        orphaned_closes,
        unclosed_opens: depth,
    }
}

fn preprocessor_directive(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start();
    let name_end = rest
        .find(|character: char| !character.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    (name_end > 0).then_some(&rest[..name_end])
}

/// Build a short, line-truncated preview of a (possibly very long) search
/// payload for error messages, so the model can compare what it searched for
/// against the file's actual contents without the error message ballooning.
/// The file region most like a search that did not match (#6542), with
/// 1-based line numbers and a note on whitespace / line-ending differences,
/// so the next edit can copy the real text instead of re-reading the file.
fn nearest_match_hint(
    contents: &str,
    search: &str,
    file_has_crlf: bool,
    search_has_cr: bool,
) -> String {
    const MAX_SCANNED_LINES: usize = 50_000;
    const MAX_EXCERPT_LINES: usize = 12;
    const MAX_EXCERPT_LINE_LEN: usize = 200;
    const MIN_SCORE: f32 = 0.5;

    let line_ratio = |a: &str, b: &str| -> f32 {
        let (a, b) = (a.trim(), b.trim());
        if a == b {
            1.0
        } else {
            similar::TextDiff::from_chars(a, b).ratio()
        }
    };
    let file_lines: Vec<&str> = contents.lines().take(MAX_SCANNED_LINES).collect();
    let search_lines: Vec<&str> = search.lines().collect();
    let Some(anchor) = search_lines.iter().position(|line| !line.trim().is_empty()) else {
        return String::new();
    };
    let window = search_lines.len().min(file_lines.len()).max(1);

    let mut anchor_indices = vec![anchor];
    if let Some(longest) = search_lines
        .iter()
        .enumerate()
        .filter(|(idx, line)| *idx != anchor && !line.trim().is_empty())
        .max_by_key(|(_, line)| line.trim().len())
        .map(|(idx, _)| idx)
    {
        anchor_indices.push(longest);
    }

    let mut candidate_starts = std::collections::BTreeSet::new();
    for anchor_idx in anchor_indices {
        let mut anchors: Vec<(f32, usize)> = file_lines
            .iter()
            .enumerate()
            .filter(|(index, line)| *index >= anchor_idx && !line.trim().is_empty())
            .map(|(index, line)| {
                (
                    line_ratio(search_lines[anchor_idx], line),
                    index - anchor_idx,
                )
            })
            .collect();
        anchors.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, start) in anchors.into_iter().take(8) {
            candidate_starts.insert(start);
        }
    }
    let best = candidate_starts
        .into_iter()
        .map(|start| {
            let end = (start + window).min(file_lines.len());
            let score = search_lines
                .iter()
                .zip(&file_lines[start..end])
                .map(|(want, have)| line_ratio(want, have))
                .sum::<f32>()
                / window as f32;
            (score, start, end)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));

    let mut notes = Vec::new();
    if search_has_cr && !file_has_crlf {
        notes.push(
            "the search contains carriage returns (CRLF) but the file uses LF line endings"
                .to_string(),
        );
    }
    let Some((score, start, end)) = best.filter(|(score, ..)| *score >= MIN_SCORE) else {
        let mut hint = String::from("No similar region found in the file.\n");
        for note in notes {
            hint.push_str(&format!("Note: {note}.\n"));
        }
        return hint;
    };
    let region = &file_lines[start..end];
    if let Some(offset) = search_lines
        .iter()
        .zip(region.iter())
        .position(|(want, have)| want != have)
    {
        notes.push(format!(
            "first differing line is line {}",
            start + offset + 1
        ));
    }
    let strip_trailing = |lines: &[&str]| -> Vec<String> {
        lines
            .iter()
            .map(|line| line.trim_end().to_string())
            .collect()
    };
    let collapse = |lines: &[&str]| -> String {
        lines
            .iter()
            .flat_map(|line| line.split_whitespace())
            .collect::<Vec<_>>()
            .join(" ")
    };
    if strip_trailing(region) == strip_trailing(&search_lines) {
        notes.push("the closest region differs only in trailing whitespace".to_string());
    } else if collapse(region) == collapse(&search_lines) {
        let tabs = |lines: &[&str]| lines.iter().any(|line| line.starts_with('\t'));
        if tabs(region) != tabs(&search_lines) {
            notes
                .push("the closest region differs only in whitespace (tabs vs spaces)".to_string());
        } else {
            notes.push("the closest region differs only in whitespace".to_string());
        }
    }
    if file_has_crlf {
        notes.push("the file uses CRLF line endings; LF in the search is fine".to_string());
    }

    let width = end.to_string().len();
    let mut hint = format!(
        "Closest match (lines {}-{}, {:.0}% similar):\n",
        start + 1,
        end,
        score * 100.0
    );
    for (offset, line) in region.iter().take(MAX_EXCERPT_LINES).enumerate() {
        let mut shown: String = line.chars().take(MAX_EXCERPT_LINE_LEN).collect();
        if line.chars().count() > MAX_EXCERPT_LINE_LEN {
            shown.push_str("...");
        }
        hint.push_str(&format!("{:>width$}\t{shown}\n", start + offset + 1));
    }
    if region.len() > MAX_EXCERPT_LINES {
        hint.push_str(&format!(
            "... ({} more lines)\n",
            region.len() - MAX_EXCERPT_LINES
        ));
    }
    for note in notes {
        hint.push_str(&format!("Note: {note}.\n"));
    }
    hint
}

fn preview_search_for_error(search: &str) -> String {
    const MAX_PREVIEW_LINES: usize = 3;
    const MAX_PREVIEW_LINE_LEN: usize = 80;
    search
        .lines()
        .take(MAX_PREVIEW_LINES)
        .map(|line| {
            if line.chars().count() > MAX_PREVIEW_LINE_LEN {
                let mut truncated: String = line.chars().take(MAX_PREVIEW_LINE_LEN).collect();
                truncated.push_str("...");
                truncated
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Normalize Windows CRLF pairs to LF while retaining the normalized byte
/// positions where a `\r` was removed. Lone carriage returns are preserved.
/// Inputs without CRLF are borrowed and use identity offsets.
///
/// A normalized boundary maps back to the original by adding the number of
/// removed CR bytes strictly before it. At the normalized newline itself that
/// excludes the current CR, so the start maps to `\r`; after the newline (or
/// at EOF) it includes that CR and spans the full pair.
fn normalize_crlf(input: &str) -> Cow<'_, str> {
    if input.contains("\r\n") {
        Cow::Owned(input.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(input)
    }
}

fn normalize_crlf_with_positions(input: &str) -> (Cow<'_, str>, Option<Vec<usize>>) {
    if !input.contains("\r\n") {
        return (Cow::Borrowed(input), None);
    }

    let mut normalized = String::with_capacity(input.len());
    let mut crlf_positions = Vec::new();
    let mut chars = input.char_indices().peekable();

    while let Some((_, ch)) = chars.next() {
        if ch == '\r' && matches!(chars.peek(), Some((_, '\n'))) {
            let _ = chars.next();
            crlf_positions.push(normalized.len());
            normalized.push('\n');
            continue;
        }

        normalized.push(ch);
    }

    (Cow::Owned(normalized), Some(crlf_positions))
}

fn map_normalized_range(
    (start, end): (usize, usize),
    crlf_positions: Option<&[usize]>,
) -> (usize, usize) {
    let Some(crlf_positions) = crlf_positions else {
        return (start, end);
    };
    let map_boundary =
        |offset| offset + crlf_positions.partition_point(|position| *position < offset);
    (map_boundary(start), map_boundary(end))
}

fn map_normalized_ranges(
    ranges: impl IntoIterator<Item = (usize, usize)>,
    crlf_positions: Option<&[usize]>,
) -> Vec<(usize, usize)> {
    ranges
        .into_iter()
        .map(|range| map_normalized_range(range, crlf_positions))
        .collect()
}

/// Convert model-provided replacement newlines to the base file's convention.
/// Fold CRLF first so an already-CRLF payload never becomes `\r\r\n`.
fn normalize_replacement_line_endings(replace: &str, use_crlf: bool) -> String {
    let lf = replace.replace("\r\n", "\n");
    if use_crlf {
        lf.replace('\n', "\r\n")
    } else {
        lf
    }
}

fn strip_line_leading_whitespace_with_map(input: &str) -> (String, Vec<usize>) {
    let mut normalized = String::with_capacity(input.len());
    let mut byte_map = Vec::with_capacity(input.len());
    let mut at_line_start = true;
    for (idx, ch) in input.char_indices() {
        if at_line_start && matches!(ch, ' ' | '\t') {
            continue;
        }
        normalized.push(ch);
        for _ in 0..ch.len_utf8() {
            byte_map.push(idx);
        }
        at_line_start = ch == '\n';
    }
    (normalized, byte_map)
}

fn line_start_before(input: &str, idx: usize) -> usize {
    input[..idx]
        .rfind('\n')
        .map_or(0, |newline| newline.saturating_add(1))
}

fn next_char_boundary(input: &str, idx: usize) -> usize {
    if idx >= input.len() {
        return input.len();
    }

    let mut next = idx.saturating_add(1);
    while next < input.len() && !input.is_char_boundary(next) {
        next = next.saturating_add(1);
    }
    next
}

fn leading_whitespace_fuzzy_matches(contents: &str, search: &str) -> Vec<(usize, usize)> {
    let (normalized_contents, byte_map) = strip_line_leading_whitespace_with_map(contents);
    let (normalized_search, _) = strip_line_leading_whitespace_with_map(search);
    if normalized_search.is_empty() {
        return Vec::new();
    }

    let mut matches = Vec::new();
    let mut cursor = 0;
    while let Some(rel_idx) = normalized_contents[cursor..].find(&normalized_search) {
        let norm_start = cursor + rel_idx;
        let norm_end = norm_start + normalized_search.len();
        let Some(&mapped_start) = byte_map.get(norm_start) else {
            break;
        };
        // Use the actual match start position, expanding to line start only
        // when the match begins at a line boundary in the normalized text.
        // This prevents destroying preceding text on the same line when
        // the match starts mid-line after whitespace stripping.
        let original_start =
            if norm_start == 0 || normalized_contents.as_bytes()[norm_start - 1] == b'\n' {
                // Match starts at a line boundary — use line start for full-line replacement.
                line_start_before(contents, mapped_start)
            } else {
                // Match starts mid-line — use the exact mapped position.
                mapped_start
            };
        let original_end = byte_map.get(norm_end).copied().unwrap_or(contents.len());
        matches.push((original_start, original_end));
        cursor = next_char_boundary(&normalized_contents, norm_start);
    }
    matches
}

/// Normalize typographic punctuation to its ASCII counterpart:
///
/// * `"` `"` / U+201C U+201D → `"`
/// * `'` `'` / U+2018 U+2019 → `'`
/// * `–` `—` / U+2013 U+2014 → `-`
/// * U+00A0 (non-breaking space) → ASCII space
///
/// Returns the normalized string plus a byte-map sized to
/// `normalized.len()` whose i-th entry is the original byte offset of
/// the character that produced normalized byte i. Used to recover the
/// original-byte range after finding a match in normalized space.
fn punctuation_normalized_with_map(input: &str) -> (String, Vec<usize>) {
    let mut normalized = String::with_capacity(input.len());
    let mut byte_map = Vec::with_capacity(input.len());
    for (idx, ch) in input.char_indices() {
        let replacement: Option<char> = match ch {
            '\u{201C}' | '\u{201D}' => Some('"'),
            '\u{2018}' | '\u{2019}' => Some('\''),
            '\u{2013}' | '\u{2014}' => Some('-'),
            '\u{00A0}' => Some(' '),
            _ => None,
        };
        let written = replacement.unwrap_or(ch);
        normalized.push(written);
        for _ in 0..written.len_utf8() {
            byte_map.push(idx);
        }
    }
    (normalized, byte_map)
}

/// Try to find `search` inside `contents` after normalizing typographic
/// punctuation in both. Catches the copy-paste failure mode where a
/// browser, word processor, or chat client silently converted ASCII
/// quotes/dashes to their Unicode "pretty" forms.
fn punctuation_normalized_matches(contents: &str, search: &str) -> Vec<(usize, usize)> {
    let (norm_contents, byte_map) = punctuation_normalized_with_map(contents);
    let (norm_search, _) = punctuation_normalized_with_map(search);
    if norm_search.is_empty() {
        return Vec::new();
    }
    // If normalization didn't change anything, the exact-match pass
    // already considered this case — skip to avoid double-reporting.
    if norm_contents == contents && norm_search == search {
        return Vec::new();
    }

    let mut matches = Vec::new();
    let mut cursor = 0;
    while let Some(rel_idx) = norm_contents[cursor..].find(&norm_search) {
        let norm_start = cursor + rel_idx;
        let norm_end = norm_start + norm_search.len();
        let Some(&original_start) = byte_map.get(norm_start) else {
            break;
        };
        let original_end = byte_map.get(norm_end).copied().unwrap_or(contents.len());
        matches.push((original_start, original_end));
        cursor = next_char_boundary(&norm_contents, norm_start);
    }
    matches
}

// === ListDirTool ===

/// Tool for listing directory contents.
pub struct ListDirTool;

const LIST_DIR_TIMEOUT: Duration = Duration::from_secs(30);

/// Cap on entries returned by a single `list_dir` call so a huge directory
/// (node_modules, build output, photo dumps) can't balloon the tool result.
/// Mirrors the bounded-output idiom of `read_file`'s `HARD_MAX_READ_LINES`.
/// Directories at or under the cap keep the historical plain-array response;
/// larger ones return an object with truncation metadata.
const LIST_DIR_MAX_ENTRIES: usize = 500;

#[async_trait]
impl ToolSpec for ListDirTool {
    fn name(&self) -> &'static str {
        "list_dir"
    }

    fn model_visible(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "List a workspace directory. Over 500 entries, returns an object with `entries`, `listed_entries`, `total_entries` and `truncated`."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to inspect (relative to workspace, absolute, or ~/ home-relative; default: .)"
                }
            },
            "required": []
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly, ToolCapability::Sandboxable]
    }

    fn supports_parallel(&self) -> bool {
        true
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let mut input = input;
        apply_param_aliases(&mut input, PATH_ALIASES, "File list")?;
        LIST_PARAMS.reject_unknown(&input)?;

        let path_str = optional_str(&input, "path")?.unwrap_or(".");
        let plan = resolve_dir_open_plan(context, path_str).await?;
        let cancel_token = context.cancel_token.clone();
        let worker_cancel_token = cancel_token.clone();
        let entries = run_blocking_list_dir(LIST_DIR_TIMEOUT, cancel_token, move || {
            list_dir_from_plan(&plan, worker_cancel_token.as_ref())
        })
        .await?;

        ToolResult::json(&entries).map_err(|e| ToolError::execution_failed(e.to_string()))
    }
}

enum DirOpenTarget {
    Workspace {
        workspace_canonical: PathBuf,
        relative: PathBuf,
        display_path: PathBuf,
    },
    Outside {
        path: PathBuf,
    },
}

struct DirOpenPlan {
    target: DirOpenTarget,
    display_path: PathBuf,
    boundary: OpenedReadBoundary,
}

async fn resolve_dir_open_plan(
    context: &ToolContext,
    path_str: &str,
) -> Result<DirOpenPlan, ToolError> {
    enforce_read_denylist(Path::new(path_str), "list_dir")?;
    if context.strict_workspace_confinement {
        let (workspace_canonical, relative) =
            resolve_confined_target_async(context, path_str, true).await?;
        let dir_path = if relative.as_os_str().is_empty() {
            workspace_canonical.clone()
        } else {
            workspace_canonical.join(&relative)
        };
        enforce_read_denylist_with_display(&dir_path, Path::new(path_str), "list_dir")?;
        let boundary = OpenedReadBoundary::from_context(
            context,
            "list_dir",
            path_str,
            workspace_canonical.clone(),
            None,
            true,
        )
        .await;
        return Ok(DirOpenPlan {
            target: DirOpenTarget::Workspace {
                workspace_canonical,
                relative,
                display_path: dir_path.clone(),
            },
            display_path: dir_path,
            boundary,
        });
    }

    let dir_path = context.resolve_read_path(path_str)?;
    enforce_read_denylist_with_display(&dir_path, Path::new(path_str), "list_dir")?;
    let workspace_canonical = tokio::fs::canonicalize(&context.workspace)
        .await
        .unwrap_or_else(|_| context.workspace.clone());
    let target = if !context.follow_symlinks
        && !workspace_canonical.as_os_str().is_empty()
        && let Ok(relative) = dir_path.strip_prefix(&workspace_canonical)
        && (relative.as_os_str().is_empty() || codewhale_util::files::path_is_confined(relative))
    {
        DirOpenTarget::Workspace {
            workspace_canonical: workspace_canonical.clone(),
            relative: relative.to_path_buf(),
            display_path: dir_path.clone(),
        }
    } else {
        DirOpenTarget::Outside {
            path: dir_path.clone(),
        }
    };
    let exact_allowed_dir = context.follow_symlinks.then(|| dir_path.clone());
    let boundary = OpenedReadBoundary::from_context(
        context,
        "list_dir",
        path_str,
        workspace_canonical,
        exact_allowed_dir,
        true,
    )
    .await;
    Ok(DirOpenPlan {
        target,
        display_path: dir_path,
        boundary,
    })
}

fn open_outside_dir(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.share_mode(1).custom_flags(0x0220_0000);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) => {
            #[cfg(unix)]
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOTDIR) | Some(libc::ELOOP)
            ) && fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
            {
                return Err(std::io::Error::from_raw_os_error(libc::ELOOP));
            }
            return Err(error);
        }
    };
    let metadata = file.metadata()?;
    if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "target must not be a symlink or reparse point",
        ));
    }
    if !metadata.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            "target must be a directory",
        ));
    }
    Ok(file)
}

fn map_list_dir_open_error(error: std::io::Error, display_path: &Path) -> ToolError {
    if matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    ) {
        return ToolError::execution_failed(format!(
            "Failed to read directory {}: {error}",
            display_path.display()
        ));
    }
    if is_confined_policy_error(&error) {
        return ToolError::permission_denied(format!(
            "list refused symlink or confined path constraint for {}: {error}",
            display_path.display()
        ));
    }
    ToolError::execution_failed(format!(
        "Failed to read directory {}: {error}",
        display_path.display()
    ))
}

#[cfg(unix)]
fn list_outside_dir_entries(
    dir_file: &fs::File,
    verified_path: &Path,
    plan: &DirOpenPlan,
    cancel_token: Option<&CancellationToken>,
) -> Result<codewhale_util::files::ConfinedDirListing, ToolError> {
    let _ = verified_path;
    codewhale_util::files::read_dir_from_fd(dir_file, LIST_DIR_MAX_ENTRIES, || {
        cancel_token.is_some_and(CancellationToken::is_cancelled)
    })
    .map_err(|error| {
        if error.kind() == std::io::ErrorKind::Interrupted
            && cancel_token.is_some_and(CancellationToken::is_cancelled)
        {
            return list_dir_cancelled();
        }
        map_list_dir_open_error(error, &plan.display_path)
    })
}

#[cfg(windows)]
fn list_outside_dir_entries(
    dir_file: &fs::File,
    verified_path: &Path,
    plan: &DirOpenPlan,
    cancel_token: Option<&CancellationToken>,
) -> Result<codewhale_util::files::ConfinedDirListing, ToolError> {
    let fence = codewhale_util::files::WindowsDirectory::open(verified_path)
        .map_err(|error| map_list_dir_open_error(error, &plan.display_path))?;
    let fence_handle = fence
        .acl_handle()
        .map_err(|error| map_list_dir_open_error(error, &plan.display_path))?;
    if !codewhale_util::files::same_handle(dir_file, fence_handle)
        .map_err(|error| map_list_dir_open_error(error, &plan.display_path))?
    {
        return Err(ToolError::permission_denied(format!(
            "list_dir refused swapped directory for {}",
            plan.boundary.raw_spelling.display()
        )));
    }
    let mut entries = Vec::new();
    let mut total_entries = 0usize;
    for entry in fs::read_dir(verified_path).map_err(|e| {
        ToolError::execution_failed(format!(
            "Failed to read directory {}: {}",
            plan.display_path.display(),
            e
        ))
    })? {
        check_list_dir_cancelled(cancel_token)?;
        let entry = entry.map_err(|e| ToolError::execution_failed(e.to_string()))?;
        total_entries += 1;
        if entries.len() >= LIST_DIR_MAX_ENTRIES {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|e| ToolError::execution_failed(e.to_string()))?;
        let is_reparse = file_type.is_symlink()
            || fs::symlink_metadata(entry.path()).ok().is_some_and(|meta| {
                codewhale_util::path_identity::metadata_is_link_or_reparse(&meta)
            });
        entries.push(codewhale_util::files::ConfinedDirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir: file_type.is_dir() && !is_reparse,
        });
    }
    let _keep_fence = fence;
    Ok(codewhale_util::files::ConfinedDirListing {
        entries,
        total_entries,
    })
}

#[cfg(all(not(unix), not(windows)))]
fn list_outside_dir_entries(
    _dir_file: &fs::File,
    _verified_path: &Path,
    plan: &DirOpenPlan,
    _cancel_token: Option<&CancellationToken>,
) -> Result<codewhale_util::files::ConfinedDirListing, ToolError> {
    Err(ToolError::execution_failed(format!(
        "Failed to read directory {}: unsupported platform",
        plan.display_path.display()
    )))
}

fn list_dir_from_plan(
    plan: &DirOpenPlan,
    cancel_token: Option<&CancellationToken>,
) -> Result<Value, ToolError> {
    check_list_dir_cancelled(cancel_token)?;
    let listing = match &plan.target {
        DirOpenTarget::Workspace {
            workspace_canonical,
            relative,
            display_path,
        } => {
            let rel = (!relative.as_os_str().is_empty()).then_some(relative.as_path());
            codewhale_util::files::read_confined_dir(workspace_canonical, rel, LIST_DIR_MAX_ENTRIES)
                .map_err(|error| map_list_dir_open_error(error, display_path))?
        }
        DirOpenTarget::Outside { path } => {
            let dir_file = open_outside_dir(path)
                .map_err(|error| map_list_dir_open_error(error, &plan.display_path))?;
            let verified_path = verify_opened_read_file(&dir_file, &plan.boundary)?;
            list_outside_dir_entries(&dir_file, &verified_path, plan, cancel_token)?
        }
    };
    check_list_dir_cancelled(cancel_token)?;
    let entries = listing
        .entries
        .into_iter()
        .map(|entry| {
            json!({
                "name": entry.name,
                "is_dir": entry.is_dir,
            })
        })
        .collect::<Vec<_>>();
    if listing.total_entries > entries.len() {
        Ok(json!({
            "entries": entries,
            "listed_entries": LIST_DIR_MAX_ENTRIES,
            "total_entries": listing.total_entries,
            "truncated": true,
        }))
    } else {
        Ok(Value::Array(entries))
    }
}

async fn run_blocking_list_dir<F>(
    timeout: Duration,
    cancel_token: Option<CancellationToken>,
    list_dir: F,
) -> Result<Value, ToolError>
where
    F: FnOnce() -> Result<Value, ToolError> + Send + 'static,
{
    if cancel_token
        .as_ref()
        .is_some_and(CancellationToken::is_cancelled)
    {
        return Err(list_dir_cancelled());
    }

    let task = tokio::task::spawn_blocking(list_dir);
    let result = match cancel_token {
        Some(token) => {
            tokio::select! {
                biased;
                () = token.cancelled() => return Err(list_dir_cancelled()),
                result = tokio::time::timeout(timeout, task) => result,
            }
        }
        None => tokio::time::timeout(timeout, task).await,
    };

    let joined = result.map_err(|_| list_dir_timeout(timeout))?;
    joined.map_err(|err| {
        ToolError::execution_failed(format!("list_dir worker failed before completion: {err}"))
    })?
}

fn check_list_dir_cancelled(cancel_token: Option<&CancellationToken>) -> Result<(), ToolError> {
    if cancel_token.is_some_and(CancellationToken::is_cancelled) {
        return Err(list_dir_cancelled());
    }
    Ok(())
}

fn list_dir_cancelled() -> ToolError {
    ToolError::cancelled("list_dir cancelled before completion")
}

fn list_dir_timeout(timeout: Duration) -> ToolError {
    ToolError::Timeout {
        seconds: timeout.as_secs().max(1),
    }
}

// === Unit Tests ===

#[cfg(test)]
#[path = "file/tests.rs"]
mod pdf_tests;

#[cfg(test)]
#[path = "file/tests/tools.rs"]
mod tests;
