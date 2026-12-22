//! Workspace validation and first-class git worktree isolation for sub-agents.

use std::fs;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::tools::spec::ToolError;
use codewhale_dependencies::{ExternalTool, Git};

use codewhale_agent_contract::role::FleetRole;

use crate::core::events::Event;
use crate::hooks::worktree_setup::{WorktreeSetupSession, run_approved_worktree_setup};

const SUBAGENT_WORKTREE_ROOT_DIR: &str = ".codewhale-worktrees";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SubAgentWorktreeRequest {
    pub(super) branch: Option<String>,
    pub(super) path: Option<PathBuf>,
    pub(super) base_ref: Option<String>,
}

/// What a child workspace takes from the session that spawns it.
pub(super) struct ChildWorkspaceHost {
    workspace: PathBuf,
    setup: WorktreeSetupSession,
    event_tx: Option<tokio::sync::mpsc::Sender<Event>>,
}

impl ChildWorkspaceHost {
    pub(super) fn new(runtime: &super::SubAgentRuntime) -> Self {
        Self {
            workspace: runtime.context.workspace.clone(),
            setup: WorktreeSetupSession {
                shell: runtime.context.shell_manager.clone(),
                policy: runtime
                    .context
                    .elevated_sandbox_policy
                    .clone()
                    .unwrap_or_default(),
            },
            event_tx: runtime.event_tx.clone(),
        }
    }

    #[cfg(test)]
    fn restricted(workspace: &Path) -> Self {
        Self {
            workspace: workspace.to_path_buf(),
            setup: WorktreeSetupSession::restricted(workspace),
            event_tx: None,
        }
    }

    fn notify(&self, notice: String) {
        tracing::info!("{notice}");
        if let Some(event_tx) = &self.event_tx {
            let _ = event_tx.try_send(Event::status(notice));
        }
    }
}

pub(super) fn prepare_child_workspace(
    host: &ChildWorkspaceHost,
    requested_cwd: Option<&Path>,
    worktree: Option<&SubAgentWorktreeRequest>,
    session_name: Option<&str>,
    agent_type: &FleetRole,
) -> Result<Option<PathBuf>, ToolError> {
    let parent_workspace = host.workspace.as_path();
    let discovery_anchor = if let Some(requested_cwd) = requested_cwd {
        validate_existing_child_cwd(parent_workspace, requested_cwd)?
    } else {
        canonicalize_or_self(parent_workspace)
    };

    if let Some(worktree) = worktree {
        let (path, notice) = create_isolated_worktree_with_setup(
            &discovery_anchor,
            worktree,
            session_name,
            agent_type,
            &host.setup,
        )?;
        if let Some(notice) = notice {
            host.notify(notice);
        }
        return Ok(Some(path));
    }

    if requested_cwd.is_some() {
        return Ok(Some(discovery_anchor));
    }

    Ok(None)
}

fn canonicalize_or_self(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn validate_existing_child_cwd(
    parent_workspace: &Path,
    requested_cwd: &Path,
) -> Result<PathBuf, ToolError> {
    let resolved = if requested_cwd.is_absolute() {
        requested_cwd.to_path_buf()
    } else {
        parent_workspace.join(requested_cwd)
    };
    let workspace_canonical = canonicalize_or_self(parent_workspace);
    let canonical = resolved.canonicalize().map_err(|e| {
        ToolError::invalid_input(format!(
            "Invalid cwd '{}': {e}. Allowed cwd: an existing directory under {} (relative paths resolve against it), or omit cwd to use it. The path may not exist yet — use worktree=true to let Codewhale create an isolated checkout.",
            requested_cwd.display(),
            workspace_canonical.display()
        ))
    })?;
    if !canonical.starts_with(&workspace_canonical)
        && !is_sibling_worktree_path(parent_workspace, &canonical)
    {
        return Err(ToolError::invalid_input(format!(
            "cwd must be inside the parent workspace: {} is not under {}. Allowed cwd: {} or a directory beneath it (relative paths resolve against it); omit cwd to run the child there.",
            canonical.display(),
            workspace_canonical.display(),
            workspace_canonical.display()
        )));
    }
    Ok(canonical)
}

fn is_sibling_worktree_path(parent_workspace: &Path, canonical: &Path) -> bool {
    if !canonical.is_dir() {
        return false;
    }
    let Some(repo_root) = try_git_toplevel(parent_workspace) else {
        return false;
    };
    let default_root = default_worktree_root(&repo_root);
    let Some(rebased) = relative_to_root(canonical, &default_root)
        .filter(|rest| !rest.as_os_str().is_empty())
        .map(|rest| normalize_path_lexically(&default_root.join(rest)))
    else {
        return false;
    };
    if relative_to_root(&rebased, &default_root).is_none() {
        return false;
    }
    match (git_common_dir(parent_workspace), git_common_dir(canonical)) {
        (Some(parent_common), Some(child_common)) => parent_common == child_common,
        _ => false,
    }
}

#[cfg(test)]
pub(super) fn create_isolated_worktree(
    parent_workspace: &Path,
    request: &SubAgentWorktreeRequest,
    session_name: Option<&str>,
    agent_type: &FleetRole,
) -> Result<PathBuf, ToolError> {
    let setup = WorktreeSetupSession::restricted(parent_workspace);
    create_isolated_worktree_with_setup(parent_workspace, request, session_name, agent_type, &setup)
        .map(|(path, _)| path)
}

fn create_isolated_worktree_with_setup(
    parent_workspace: &Path,
    request: &SubAgentWorktreeRequest,
    session_name: Option<&str>,
    agent_type: &FleetRole,
    setup: &WorktreeSetupSession,
) -> Result<(PathBuf, Option<String>), ToolError> {
    let repo_root = &git_repo_root(parent_workspace)?;
    let branch = request
        .branch
        .clone()
        .unwrap_or_else(|| default_worktree_branch(session_name, agent_type));
    validate_git_branch_name(repo_root, &branch)?;

    let base_ref = request
        .base_ref
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("HEAD")
        .to_string();
    if base_ref.starts_with('-') {
        return Err(ToolError::invalid_input(format!(
            "Invalid worktree_base '{base_ref}': a ref cannot start with '-'"
        )));
    }
    let worktree_path = resolve_worktree_path(repo_root, &branch, request.path.as_ref())?;
    ensure_worktree_path_unlinked(repo_root, &worktree_path)?;
    crate::install_lane_git();
    let provisioned = codewhale_lane::provision_worktree(&codewhale_lane::WorktreeProvision {
        repo_root: repo_root.to_path_buf(),
        branch,
        path: worktree_path.clone(),
        base_ref: Some(base_ref),
    })
    .map_err(|err| {
        ToolError::execution_failed(format!("Failed to create sub-agent worktree: {err:#}"))
    })?;
    if let Err(err) = ensure_worktree_path_unlinked(repo_root, &worktree_path) {
        remove_unstarted_worktree(&worktree_path);
        return Err(err);
    }
    let notice =
        run_approved_worktree_setup(repo_root, &provisioned.path, setup).map_err(|err| {
            remove_unstarted_worktree(&worktree_path);
            ToolError::execution_failed(format!("Failed to run sub-agent worktree setup: {err:#}"))
        })?;
    let path = worktree_path.canonicalize().map_err(|err| {
        ToolError::execution_failed(format!(
            "Created worktree path '{}' could not be resolved: {err}",
            worktree_path.display()
        ))
    })?;
    Ok((path, notice))
}

fn ensure_worktree_path_unlinked(repo_root: &Path, worktree_path: &Path) -> Result<(), ToolError> {
    let base = repo_root.parent().unwrap_or(repo_root);
    if worktree_path.strip_prefix(base).is_err() {
        return Err(ToolError::invalid_input(format!(
            "worktree_path '{}' must stay under {}",
            worktree_path.display(),
            base.display()
        )));
    }
    codewhale_lane::reject_linked_below(base, worktree_path)
        .map_err(|err| ToolError::invalid_input(format!("Invalid worktree_path: {err:#}")))
}

/// Remove a finished worker's isolated worktree (and its merged branch) when
/// the worker changed nothing in it. `changed` is the delivery-evidence
/// inventory: `None` means git could not answer, and nothing is removed.
/// Removal goes through the lane implementation, which only ever deletes a
/// path git itself lists as a linked worktree (#5824).
pub(super) fn remove_unchanged_worktree(
    worktree: &Path,
    changed: Option<&std::collections::BTreeSet<String>>,
) -> bool {
    if !changed.is_some_and(std::collections::BTreeSet::is_empty) || !worktree.exists() {
        return false;
    }
    // The delivery inventory sees tracked and untracked paths but not ignored
    // ones, and removal is forced. A fresh worktree holds no ignored files, so
    // any (a report, a build output) was written by the worker: keep it.
    let pristine = Git::status_command(worktree)
        .ok()
        .and_then(|mut command| {
            command
                .args(["--porcelain", "--ignored", "--untracked-files=all", "-z"])
                .output()
                .ok()
        })
        .is_some_and(|output| output.status.success() && output.stdout.is_empty());
    if !pristine || holds_submodule_checkout(worktree) {
        return false;
    }
    crate::install_lane_git();
    if let Err(err) = codewhale_lane::remove_worktree_if_expired(worktree, Some(0), None) {
        tracing::debug!(
            "kept unchanged sub-agent worktree {}: {err:#}",
            worktree.display()
        );
    }
    !worktree.exists()
}

fn holds_submodule_checkout(worktree: &Path) -> bool {
    let Some(output) = Git::workspace_command(worktree)
        .ok()
        .and_then(|mut command| command.args(["ls-files", "--stage", "-z"]).output().ok())
        .filter(|output| output.status.success())
    else {
        return true;
    };
    output
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|entry| entry.strip_prefix(b"160000 "))
        .any(|entry| {
            let Some(tab) = entry.iter().position(|byte| *byte == b'\t') else {
                return true;
            };
            let Ok(path) = std::str::from_utf8(&entry[tab + 1..]) else {
                return true;
            };
            match fs::read_dir(worktree.join(path)) {
                Ok(mut entries) => entries.next().is_some(),
                Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            }
        })
}

/// Remove the isolated worktree (and its new branch) of a spawn refused
/// before its child started. No agent ever ran in it, so everything it holds
/// came from the checkout itself, including what post-checkout hooks,
/// line-ending filters or LFS wrote there. Requiring a pristine
/// `git status`, as [`remove_unchanged_worktree`] does for a finished
/// worker, kept exactly those checkouts behind. The removal still goes
/// through the lane implementation, which deletes only a path git lists as a
/// linked worktree, and the branch only when merged.
pub(super) fn remove_unstarted_worktree(worktree: &Path) {
    crate::install_lane_git();
    let outcome = codewhale_lane::remove_worktree_if_expired(worktree, Some(0), None);
    if outcome.is_err() || worktree.exists() {
        tracing::warn!(
            "could not remove the worktree of a refused sub-agent spawn {}: {}",
            worktree.display(),
            outcome.err().map_or_else(
                || "git did not list it as a linked worktree".to_string(),
                |err| format!("{err:#}")
            )
        );
    }
}

pub(super) fn git_repo_root(workspace: &Path) -> Result<PathBuf, ToolError> {
    const MAX_PARENT_LEVELS: usize = 4;
    let start = canonicalize_or_self(workspace);
    let mut paths_tried = Vec::new();
    let mut current = Some(start.as_path());
    let mut levels = 0usize;

    while let Some(dir) = current {
        paths_tried.push(dir.display().to_string());

        if let Some(root) = try_git_toplevel(dir) {
            return Ok(root);
        }

        // Only the anchor itself may adopt a single nested checkout (a test
        // harness or a session workspace that wraps one repository). Ancestors
        // are probed for containment only; unlike base they no longer adopt a
        // lone repository found among their children, because scanning them
        // adopts or enumerates repositories the user never pointed at — a
        // session workspace a few levels below the home directory walked up
        // to `$HOME` and reported the user's other projects as "multiple
        // repositories".
        if levels == 0
            && let Ok(entries) = fs::read_dir(dir)
        {
            let mut nested_roots = Vec::new();
            for entry in entries.flatten() {
                if !entry
                    .file_type()
                    .is_ok_and(|ft| ft.is_dir() && !ft.is_symlink())
                {
                    continue;
                }
                let child = entry.path();
                if !path_looks_like_git_checkout(&child)
                    || child
                        .join(".git")
                        .symlink_metadata()
                        .is_ok_and(|meta| meta.file_type().is_symlink())
                {
                    continue;
                }
                if child
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with('.'))
                {
                    continue;
                }
                if let Some(root) = try_git_toplevel(&child)
                    && let Ok(canonical_root) = root.canonicalize()
                    && relative_to_root(&canonical_root, dir).is_some()
                {
                    nested_roots.push(root);
                }
            }
            match nested_roots.len() {
                0 => {}
                1 => return Ok(nested_roots.into_iter().next().expect("single nested root")),
                _ => {
                    let repos = nested_roots
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Err(ToolError::invalid_input(format!(
                        "Multiple git repositories found under {}. Specify cwd to disambiguate: {repos}",
                        dir.display()
                    )));
                }
            }
        }

        levels += 1;
        if levels > MAX_PARENT_LEVELS {
            break;
        }
        current = dir.parent();
    }

    Err(ToolError::invalid_input(format!(
        "worktree=true requires a git repository. Tried: {}",
        paths_tried.join(", ")
    )))
}

fn path_looks_like_git_checkout(path: &Path) -> bool {
    let git_path = path.join(".git");
    git_path.is_dir() || git_path.is_file()
}

fn git_rev_parse_path(args: &[&str], path: &Path) -> Option<PathBuf> {
    let output = Git::output(args, path).ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        None
    } else {
        Some(PathBuf::from(raw))
    }
}

fn try_git_toplevel(path: &Path) -> Option<PathBuf> {
    git_rev_parse_path(&["rev-parse", "--show-toplevel"], path)
}

fn git_common_dir(path: &Path) -> Option<PathBuf> {
    git_rev_parse_path(
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        path,
    )
    .and_then(|dir| dir.canonicalize().ok())
}

fn validate_git_branch_name(repo_root: &Path, branch: &str) -> Result<(), ToolError> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err(ToolError::invalid_input(
            "worktree_branch cannot be blank".to_string(),
        ));
    }
    run_git_checked(
        repo_root,
        &[
            "check-ref-format".to_string(),
            "--branch".to_string(),
            branch.to_string(),
        ],
        "validate sub-agent worktree branch",
    )
    .map(|_| ())
    .map_err(|err| ToolError::invalid_input(format!("Invalid worktree_branch '{branch}': {err}")))
}

/// Longest seed slug a default branch carries. The default checkout path is
/// the branch slug, which [`sanitize_worktree_slug`] caps at 48 characters;
/// `codex/agent-` (12) + seed + `-` + an 8-character unique suffix must fit,
/// or a long agent name truncated the suffix away and every retry of that
/// name (or any name sharing its first 27 characters) reused one path.
const DEFAULT_BRANCH_SEED_MAX: usize = 27;

fn default_worktree_branch(session_name: Option<&str>, agent_type: &FleetRole) -> String {
    let seed = session_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| agent_type.as_str());
    // The slug is ASCII, so truncating by bytes cannot split a character.
    let mut seed = sanitize_worktree_slug(seed);
    seed.truncate(DEFAULT_BRANCH_SEED_MAX);
    let seed = seed.trim_end_matches(['-', '.', '_']);
    format!(
        "codex/agent-{}-{}",
        if seed.is_empty() { "task" } else { seed },
        &Uuid::new_v4().to_string()[..8]
    )
}

fn resolve_worktree_path(
    repo_root: &Path,
    branch: &str,
    requested_path: Option<&PathBuf>,
) -> Result<PathBuf, ToolError> {
    let default_root = default_worktree_root(repo_root);
    let path = match requested_path {
        // Absolute and relative requests get the same containment: a
        // sub-agent checkout lives under the per-repo worktree root and
        // nowhere else.
        //
        // The request is rebased onto `default_root` as git reported it, so a
        // Windows caller spelling the same directory differently (`\\?\`
        // verbatim prefix from `canonicalize`, `/` separators, drive-letter
        // case) is compared, and checked out, in one form.
        Some(path) => {
            let requested = normalize_path_lexically(&default_root.join(path));
            match relative_to_root(&requested, &default_root)
                .map(|rest| normalize_path_lexically(&default_root.join(rest)))
                .filter(|resolved| resolved.starts_with(&default_root))
            {
                Some(resolved) => resolved,
                None => {
                    return Err(ToolError::invalid_input(format!(
                        "worktree_path '{}' must stay under {}",
                        path.display(),
                        default_root.display()
                    )));
                }
            }
        }
        None => default_root.join(branch_worktree_slug(branch)),
    };
    let normalized = normalize_path_lexically(&path);
    let repo_canonical = canonicalize_or_self(repo_root);
    if relative_to_root(&normalized, &repo_canonical).is_some() {
        return Err(ToolError::invalid_input(format!(
            "worktree_path must not be inside the parent checkout: {} is under {}",
            normalized.display(),
            repo_canonical.display()
        )));
    }
    Ok(normalized)
}

/// The part of `candidate` below `root`, or `None` when it is not under it.
/// On Windows the two may spell one directory differently, so they are
/// compared in a simplified, case-insensitive form.
fn relative_to_root(candidate: &Path, root: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows_relative_to_root(&candidate.to_string_lossy(), &root.to_string_lossy())
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        candidate.strip_prefix(root).ok().map(Path::to_path_buf)
    }
}

/// String form of [`relative_to_root`] for Windows paths: `/` and `\` are one
/// separator, the `\\?\` and `\\?\UNC\` verbatim prefixes are dropped, and
/// ASCII case is ignored. The match must end on a component boundary, and a
/// remainder with a `..` component is refused.
#[cfg(any(windows, test))]
fn windows_relative_to_root(candidate: &str, root: &str) -> Option<String> {
    fn simplify(path: &str) -> String {
        let mut simple = path.replace('/', "\\");
        if let Some(rest) = simple.strip_prefix(r"\\?\UNC\") {
            simple = format!(r"\\{rest}");
        } else if let Some(rest) = simple.strip_prefix(r"\\?\") {
            simple = rest.to_string();
        }
        while simple.len() > 3 && simple.ends_with('\\') {
            simple.pop();
        }
        simple
    }
    let candidate = simplify(candidate);
    let root = simplify(root);
    if !candidate
        .get(..root.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(&root))
    {
        return None;
    }
    let rest = &candidate[root.len()..];
    if !(rest.is_empty() || root.ends_with('\\') || rest.starts_with('\\')) {
        return None;
    }
    let rest = rest.trim_start_matches('\\');
    if rest.split('\\').any(|part| part == "..") {
        return None;
    }
    Some(rest.to_string())
}

fn default_worktree_root(repo_root: &Path) -> PathBuf {
    let repo_name = repo_root
        .file_name()
        .and_then(|name| name.to_str())
        .map(sanitize_worktree_slug)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "repo".to_string());
    let parent = repo_root.parent().unwrap_or(repo_root);
    normalize_path_lexically(&parent.join(SUBAGENT_WORKTREE_ROOT_DIR).join(repo_name))
}

/// The default checkout directory for `branch`: its slug, or, when the slug
/// had to be cut to [`WORKTREE_SLUG_MAX`] or collapsed non-ASCII characters,
/// the sanitized prefix with a short hash of the whole branch name, so distinct
/// long or non-ASCII branches get their own checkouts instead of colliding.
fn branch_worktree_slug(branch: &str) -> String {
    let slug = sanitize_worktree_slug(branch);
    let lossy = !branch.is_ascii() || slug != sanitize_worktree_slug_within(branch, usize::MAX);
    if !lossy {
        return slug;
    }
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(branch.as_bytes());
    let suffix: String = digest[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    // The slug is ASCII, so cutting by bytes cannot split a character.
    let mut prefix = slug;
    prefix.truncate(WORKTREE_SLUG_MAX - suffix.len() - 1);
    let prefix = prefix.trim_end_matches(['-', '.', '_']);
    if prefix.is_empty() {
        format!("task-{suffix}")
    } else {
        format!("{prefix}-{suffix}")
    }
}

/// Longest sub-agent worktree path slug.
const WORKTREE_SLUG_MAX: usize = 48;

fn sanitize_worktree_slug(input: &str) -> String {
    sanitize_worktree_slug_within(input, WORKTREE_SLUG_MAX)
}

fn sanitize_worktree_slug_within(input: &str, max: usize) -> String {
    let mut slug = String::new();
    for ch in input.chars() {
        let normalized = if ch.is_ascii_alphanumeric() {
            ch.to_ascii_lowercase()
        } else if matches!(ch, '-' | '_' | '.') {
            ch
        } else {
            '-'
        };
        if normalized == '-' && slug.ends_with('-') {
            continue;
        }
        slug.push(normalized);
        if slug.len() >= max {
            break;
        }
    }
    let slug = slug.trim_matches(['-', '.', '_']).to_string();
    if slug.is_empty() {
        "task".to_string()
    } else {
        slug
    }
}

fn normalize_path_lexically(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn run_git_checked(workspace: &Path, args: &[String], action: &str) -> Result<String, ToolError> {
    let arg_refs = args.iter().map(String::as_str).collect::<Vec<_>>();
    let output = Git::output(&arg_refs, workspace).map_err(|err| {
        ToolError::execution_failed(format!("Failed to {action}: could not run git: {err}"))
    })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).to_string());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!("git exited with status {}", output.status)
    };
    Err(ToolError::execution_failed(format!(
        "Failed to {action}: {detail}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long agent name used to push the unique suffix past the 48-character
    /// path slug, so a retry of the same name collided with the checkout the
    /// previous run kept.
    #[test]
    fn default_worktree_paths_stay_unique_for_long_agent_names() {
        let name = "audit-authentication-middleware-a";
        let first = default_worktree_branch(Some(name), &FleetRole::Worker);
        let second = default_worktree_branch(Some(name), &FleetRole::Worker);
        let sibling = default_worktree_branch(
            Some("audit-authentication-middleware-b"),
            &FleetRole::Worker,
        );
        assert!(
            first.starts_with("codex/agent-audit-authentication-midd"),
            "{first}"
        );
        let paths = [&first, &second, &sibling].map(|branch| branch_worktree_slug(branch));
        for (branch, path) in [&first, &second, &sibling].into_iter().zip(&paths) {
            assert_eq!(
                path.as_str(),
                branch.replace('/', "-"),
                "the default path slug keeps the whole branch, suffix included"
            );
        }
        assert_ne!(paths[0], paths[1], "a retry must get its own checkout");
        assert_ne!(
            paths[0], paths[2],
            "names sharing a prefix must not collide"
        );
    }

    /// An explicit branch with no worktree_path gets its path from the branch
    /// slug, cut at 48 characters. Two long branches sharing that prefix used
    /// to map to one checkout, and the second spawn failed on it.
    #[test]
    fn long_explicit_branches_sharing_a_prefix_get_distinct_paths() {
        let a = "feature/very-long-shared-prefix-authentication-work-a";
        let b = "feature/very-long-shared-prefix-authentication-work-b";
        let (path_a, path_b) = (branch_worktree_slug(a), branch_worktree_slug(b));
        assert_ne!(path_a, path_b);
        for path in [&path_a, &path_b] {
            assert!(path.len() <= WORKTREE_SLUG_MAX, "{path}");
            assert!(
                path.starts_with("feature-very-long-shared-prefix"),
                "{path}"
            );
        }
        assert_eq!(path_a, branch_worktree_slug(a), "the path is stable");
        assert_eq!(
            branch_worktree_slug("feature/short"),
            "feature-short",
            "a branch that fits keeps its plain slug"
        );
    }

    #[test]
    fn non_ascii_branches_get_distinct_stable_worktree_slugs() {
        let all_non_ascii = ["功能", "構造", "таск"].map(branch_worktree_slug);
        assert_ne!(all_non_ascii[0], all_non_ascii[1]);
        assert_ne!(all_non_ascii[0], all_non_ascii[2]);
        assert_ne!(all_non_ascii[1], all_non_ascii[2]);
        for slug in &all_non_ascii {
            assert_ne!(slug, "task");
            assert!(slug.is_ascii());
            assert!(slug.len() <= WORKTREE_SLUG_MAX, "{slug}");
        }

        let same_ascii_tail_a = branch_worktree_slug("功能A");
        let same_ascii_tail_b = branch_worktree_slug("構造A");
        assert_ne!(same_ascii_tail_a, same_ascii_tail_b);
        assert_ne!(same_ascii_tail_a, branch_worktree_slug("a"));

        let prefixed_a = branch_worktree_slug("feature/短名");
        let prefixed_b = branch_worktree_slug("feature/另一名");
        assert_ne!(prefixed_a, prefixed_b);
        assert_ne!(prefixed_a, branch_worktree_slug("feature"));
        assert_eq!(prefixed_a, branch_worktree_slug("feature/短名"));
        assert!(prefixed_a.starts_with("feature-"), "{prefixed_a}");
        assert!(prefixed_a.len() <= WORKTREE_SLUG_MAX, "{prefixed_a}");
    }

    #[test]
    fn cwd_errors_name_the_allowed_root() {
        let workspace = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside");
        let root = workspace
            .path()
            .canonicalize()
            .expect("canonical workspace");

        let err = validate_existing_child_cwd(workspace.path(), outside.path())
            .expect_err("outside cwd refused")
            .to_string();
        assert!(err.contains("Allowed cwd"), "{err}");
        assert!(err.contains(&root.display().to_string()), "{err}");

        let err = validate_existing_child_cwd(workspace.path(), Path::new("missing/dir"))
            .expect_err("missing cwd refused")
            .to_string();
        assert!(err.contains("Allowed cwd"), "{err}");
        assert!(err.contains(&root.display().to_string()), "{err}");

        std::fs::create_dir(workspace.path().join("sub")).expect("sub");
        assert_eq!(
            validate_existing_child_cwd(workspace.path(), Path::new("sub")).expect("inside"),
            root.join("sub")
        );
    }

    #[test]
    fn windows_paths_under_the_root_match_across_spellings() {
        let root = r"C:\Users\runner\.codewhale-worktrees\repo";
        for candidate in [
            r"\\?\C:\Users\runner\.codewhale-worktrees\repo\inside",
            r"c:/users/RUNNER/.codewhale-worktrees/repo/inside",
            r"C:\Users\runner\.codewhale-worktrees\repo\inside\",
        ] {
            assert_eq!(
                windows_relative_to_root(candidate, root).as_deref(),
                Some("inside"),
                "{candidate}"
            );
        }
        assert_eq!(
            windows_relative_to_root(r"\\?\C:\Users\runner\.codewhale-worktrees\repo", root)
                .as_deref(),
            Some("")
        );
        assert_eq!(
            windows_relative_to_root(
                r"\\?\UNC\server\share\wt\repo\a\b",
                r"\\server/share/wt/repo/"
            )
            .as_deref(),
            Some(r"a\b")
        );
        assert_eq!(
            windows_relative_to_root(r"C:\", r"c:\").as_deref(),
            Some("")
        );
    }

    #[test]
    fn windows_paths_outside_the_root_are_refused() {
        let root = r"C:\Users\runner\.codewhale-worktrees\repo";
        for candidate in [
            r"C:\Users\runner\.codewhale-worktrees\repo-evil\x",
            r"D:\Users\runner\.codewhale-worktrees\repo\x",
            r"\\?\C:\Users\runner\.codewhale-worktrees",
            r"C:\Users\runner\.codewhale-worktrees\repo\..\escaped",
            r"C:\Temp\escaped",
        ] {
            assert_eq!(
                windows_relative_to_root(candidate, root),
                None,
                "{candidate}"
            );
        }
    }

    fn init_test_git_repo(path: &Path) {
        let init = std::process::Command::new("git")
            .arg("init")
            .current_dir(path)
            .output()
            .expect("git init");
        assert!(init.status.success(), "git init failed: {init:?}");
        let commit = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=codewhale Tests",
                "-c",
                "user.email=tests@example.com",
                "commit",
                "--allow-empty",
                "-m",
                "init",
            ])
            .current_dir(path)
            .output()
            .expect("git commit");
        assert!(commit.status.success(), "git commit failed: {commit:?}");
    }

    #[test]
    fn linked_sibling_worktree_and_subdirs_are_admitted_as_child_cwd() {
        let harness = tempfile::tempdir().expect("harness");
        let repo = harness.path().join("repo");
        std::fs::create_dir_all(&repo).expect("repo dir");
        init_test_git_repo(&repo);

        let worktree = create_isolated_worktree(
            &repo,
            &SubAgentWorktreeRequest {
                branch: Some("codex/agent-sibling-cwd".to_string()),
                path: Some(PathBuf::from("sibling-one")),
                base_ref: None,
            },
            Some("sibling-one"),
            &FleetRole::Worker,
        )
        .expect("linked sibling worktree");

        assert_eq!(
            validate_existing_child_cwd(&repo, &worktree).expect("linked worktree root admitted"),
            worktree
        );

        let relative_worktree = PathBuf::from("..")
            .join(".codewhale-worktrees")
            .join("repo")
            .join("sibling-one");
        assert_eq!(
            validate_existing_child_cwd(&repo, &relative_worktree)
                .expect("relative linked worktree admitted"),
            worktree
        );

        let tracked_sub = worktree.join("tracked-sub");
        std::fs::create_dir_all(&tracked_sub).expect("tracked sub");
        std::fs::write(tracked_sub.join("file.txt"), "hello").expect("write tracked file");
        let add = std::process::Command::new("git")
            .args(["add", "tracked-sub/file.txt"])
            .current_dir(&worktree)
            .output()
            .expect("git add");
        assert!(add.status.success(), "git add failed: {add:?}");
        let commit = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=codewhale Tests",
                "-c",
                "user.email=tests@example.com",
                "commit",
                "-m",
                "add tracked file",
            ])
            .current_dir(&worktree)
            .output()
            .expect("git commit");
        assert!(commit.status.success(), "git commit failed: {commit:?}");

        assert_eq!(
            validate_existing_child_cwd(&repo, &tracked_sub).expect("tracked subdir admitted"),
            tracked_sub
        );

        let untracked_sub = worktree.join("untracked-sub");
        std::fs::create_dir_all(&untracked_sub).expect("untracked sub");
        assert_eq!(
            validate_existing_child_cwd(&repo, &untracked_sub).expect("untracked subdir admitted"),
            untracked_sub
        );

        let parent_sub = repo.join("parent-sub");
        std::fs::create_dir_all(&parent_sub).expect("parent sub");
        assert_eq!(
            validate_existing_child_cwd(&parent_sub, &worktree)
                .expect("repo subdir parent admits sibling worktree"),
            worktree
        );
        assert_eq!(
            prepare_child_workspace(
                &ChildWorkspaceHost::restricted(&repo),
                Some(&worktree),
                None,
                None,
                &FleetRole::Reviewer
            )
            .expect("prepare_child_workspace admits sibling worktree"),
            Some(worktree)
        );
    }

    #[test]
    fn outside_directories_and_non_managed_worktrees_are_rejected_as_child_cwd() {
        let harness = tempfile::tempdir().expect("harness");
        let repo = harness.path().join("repo");
        std::fs::create_dir_all(&repo).expect("repo dir");
        init_test_git_repo(&repo);

        let outside = tempfile::tempdir().expect("outside");
        let outside_err = validate_existing_child_cwd(&repo, outside.path())
            .expect_err("arbitrary outside directory rejected")
            .to_string();
        assert!(
            outside_err.contains("cwd must be inside the parent workspace")
                && outside_err.contains("Allowed cwd"),
            "{outside_err}"
        );

        let unmanaged_wt = outside.path().join("unmanaged-wt");
        let add_wt = std::process::Command::new("git")
            .args(["worktree", "add", "-b", "codex/agent-unmanaged"])
            .arg(&unmanaged_wt)
            .current_dir(&repo)
            .output()
            .expect("git worktree add");
        assert!(
            add_wt.status.success(),
            "git worktree add failed: {add_wt:?}"
        );
        let unmanaged_err = validate_existing_child_cwd(&repo, &unmanaged_wt)
            .expect_err("linked worktree outside .codewhale-worktrees rejected")
            .to_string();
        assert!(
            unmanaged_err.contains("cwd must be inside the parent workspace"),
            "{unmanaged_err}"
        );

        let repo_root = try_git_toplevel(&repo).expect("repo toplevel");
        let managed_root = default_worktree_root(&repo_root);
        std::fs::create_dir_all(&managed_root).expect("managed root");
        let container_err = validate_existing_child_cwd(&repo, &managed_root)
            .expect_err("managed worktree container root itself rejected")
            .to_string();
        assert!(
            container_err.contains("cwd must be inside the parent workspace"),
            "{container_err}"
        );

        #[cfg(unix)]
        {
            let link = managed_root.join("escape-link");
            std::os::unix::fs::symlink(&unmanaged_wt, &link).expect("symlink");
            let link_err = validate_existing_child_cwd(&repo, &link)
                .expect_err("symlink pointing outside managed root rejected")
                .to_string();
            assert!(
                link_err.contains("cwd must be inside the parent workspace"),
                "{link_err}"
            );
        }
    }

    #[test]
    fn spoofed_and_plain_directories_under_worktree_root_are_rejected_as_child_cwd() {
        let harness = tempfile::tempdir().expect("harness");
        let repo = harness.path().join("repo");
        std::fs::create_dir_all(&repo).expect("repo dir");
        init_test_git_repo(&repo);

        let repo_root = try_git_toplevel(&repo).expect("repo toplevel");
        let managed_root = default_worktree_root(&repo_root);
        let spoof = managed_root.join("spoof");
        std::fs::create_dir_all(&spoof).expect("spoof dir");
        init_test_git_repo(&spoof);

        let spoof_err = validate_existing_child_cwd(&repo, &spoof)
            .expect_err("foreign git repo under worktree root rejected")
            .to_string();
        assert!(
            spoof_err.contains("cwd must be inside the parent workspace")
                && spoof_err.contains("Allowed cwd"),
            "{spoof_err}"
        );

        let plain = managed_root.join("plain");
        std::fs::create_dir_all(&plain).expect("plain dir");
        let plain_err = validate_existing_child_cwd(&repo, &plain)
            .expect_err("non-git directory under worktree root rejected")
            .to_string();
        assert!(
            plain_err.contains("cwd must be inside the parent workspace"),
            "{plain_err}"
        );
    }

    #[test]
    fn subagent_worktree_setup_runs_only_when_trusted_and_approved() {
        use crate::hooks::worktree_setup::{approve_project_worktrees, review_project_worktrees};
        let _lock = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().expect("home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let harness = tempfile::tempdir().expect("harness");
        let repo = harness.path().join("repo");
        std::fs::create_dir_all(repo.join(".codewhale")).expect("manifest dir");
        init_test_git_repo(&repo);
        let manifest = repo.join(".codewhale").join("worktrees.toml");
        std::fs::write(&manifest, "setup = [\"echo ok > setup_ran.txt\"]\n").expect("manifest");
        let repo_root = git_repo_root(&repo).expect("repo root");
        let mut session = WorktreeSetupSession::restricted(&repo);
        if session
            .shell
            .lock()
            .expect("shell")
            .configured_sandbox_type()
            .is_none()
        {
            session.policy = codewhale_sandbox::SandboxPolicy::DangerFullAccess;
        }
        let create = |name: &str| {
            create_isolated_worktree_with_setup(
                &repo,
                &SubAgentWorktreeRequest {
                    branch: Some(format!("codex/agent-{name}")),
                    path: Some(PathBuf::from(name)),
                    base_ref: None,
                },
                Some(name),
                &FleetRole::Worker,
                &session,
            )
            .expect("worktree")
        };

        let (untrusted, notice) = create("untrusted");
        assert!(!untrusted.join("setup_ran.txt").exists());
        assert!(notice.expect("notice").contains("/trust on --save"));

        crate::test_support::trust_workspace(&repo_root);
        let (unapproved, notice) = create("unapproved");
        assert!(!unapproved.join("setup_ran.txt").exists());
        assert!(notice.expect("notice").contains("/worktree"));

        let digest = review_project_worktrees(&repo_root).expect("review").digest;
        approve_project_worktrees(&repo_root, &digest).expect("approve");
        let (approved, _) = create("approved");
        assert!(approved.join("setup_ran.txt").exists());

        std::fs::write(&manifest, "setup = [\"echo new > setup_ran.txt\"]\n").expect("edit");
        let (changed, notice) = create("changed");
        assert!(!changed.join("setup_ran.txt").exists());
        assert!(notice.expect("notice").contains("changed"));
    }

    #[test]
    fn subagent_worktree_cleans_up_when_setup_runner_fails() {
        crate::install_lane_git();
        let harness = tempfile::tempdir().expect("harness");
        let repo = harness.path().join("repo");
        std::fs::create_dir_all(repo.join(".codewhale")).expect("manifest dir");
        init_test_git_repo(&repo);
        std::fs::write(
            repo.join(".codewhale").join("worktrees.toml"),
            "setup = [\"exit 7\"]\n",
        )
        .expect("write failing manifest");

        let repo_root = git_repo_root(&repo).expect("repo root");
        let wt_path = default_worktree_root(&repo_root).join("failing-wt");
        let provisioned = codewhale_lane::provision_worktree(&codewhale_lane::WorktreeProvision {
            repo_root: repo_root.clone(),
            branch: "codex/agent-failing-setup".to_string(),
            path: wt_path.clone(),
            base_ref: Some("HEAD".to_string()),
        })
        .expect("provision worktree");
        let err = provisioned
            .run_setup_with(
                &repo_root,
                true,
                |_| true,
                |_, _, _| anyhow::bail!("worktree setup command failed"),
            )
            .expect_err("failing setup runner must fail setup");
        assert!(err.to_string().contains("worktree setup"), "{err}");
        remove_unstarted_worktree(&wt_path);
        assert!(
            !wt_path.exists(),
            "failed worktree setup must clean up unstarted worktree"
        );
    }

    fn git(directory: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=codewhale Tests",
                "-c",
                "user.email=tests@example.com",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "protocol.file.allow=always",
            ])
            .args(args)
            .current_dir(directory)
            .output()
            .expect("git runs");
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    fn repository(path: &Path) {
        fs::create_dir_all(path).expect("repository directory");
        git(path, &["init", "-q"]);
        fs::write(path.join("payload.txt"), "payload\n").expect("payload");
        git(path, &["add", "payload.txt"]);
        git(path, &["commit", "-qm", "base"]);
    }

    fn linked_worktree(repo: &Path, name: &str) -> PathBuf {
        create_isolated_worktree(
            repo,
            &SubAgentWorktreeRequest {
                branch: Some(format!("codex/agent-{name}")),
                path: Some(PathBuf::from(name)),
                base_ref: None,
            },
            Some(name),
            &FleetRole::Worker,
        )
        .expect("worktree")
    }

    #[cfg(unix)]
    #[test]
    fn finishing_an_unchanged_worktree_uses_the_shared_status_command() {
        use std::os::unix::fs::PermissionsExt;
        let harness = tempfile::tempdir().expect("harness");
        let repo = harness.path().join("repo");
        repository(&repo);
        let seen = harness.path().join("helper-ran");
        let helper = harness.path().join("helper.sh");
        fs::write(
            &helper,
            format!("#!/bin/sh\necho ran >> '{}'\n", seen.display()),
        )
        .expect("helper");
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).expect("chmod");
        let worktree = linked_worktree(&repo, "finished");
        git(
            &repo,
            &["config", "core.fsmonitor", &helper.to_string_lossy()],
        );
        assert!(remove_unchanged_worktree(
            &worktree,
            Some(&std::collections::BTreeSet::new())
        ));
        assert!(!worktree.exists());
        assert!(!seen.exists(), "the configured helper ran during cleanup");
    }

    #[test]
    fn a_worktree_with_submodule_work_is_kept() {
        let harness = tempfile::tempdir().expect("harness");
        let library = harness.path().join("library");
        let repo = harness.path().join("repo");
        repository(&library);
        repository(&repo);
        git(
            &repo,
            &[
                "submodule",
                "add",
                "-q",
                &library.to_string_lossy(),
                "vendor/library",
            ],
        );
        git(&repo, &["commit", "-qm", "submodule"]);
        let unchanged = std::collections::BTreeSet::new();

        let empty = linked_worktree(&repo, "empty");
        assert!(remove_unchanged_worktree(&empty, Some(&unchanged)));
        assert!(!empty.exists());

        let edited = linked_worktree(&repo, "edited");
        git(&edited, &["submodule", "update", "--init", "-q"]);
        fs::write(edited.join("vendor/library/payload.txt"), "unsaved\n").expect("edit");
        assert!(!remove_unchanged_worktree(&edited, Some(&unchanged)));
        assert_eq!(
            fs::read_to_string(edited.join("vendor/library/payload.txt")).expect("kept"),
            "unsaved\n"
        );
    }
}
