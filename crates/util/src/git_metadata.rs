/// Whether one path component names the repository metadata directory as the
/// filesystem resolves it, not just as spelled: `.git` in any letter case
/// (macOS and Windows default to case-insensitive names) and, on Windows,
/// with the trailing dots/spaces or `:stream` suffix it drops and the `GIT~N`
/// short-name alias. The one `.git` rule for workspace file routes, file
/// restore, displayed workspace paths, the write carve-out and sub-agent
/// deliverables.
pub fn is_git_metadata_name(name: &std::ffi::OsStr) -> bool {
    git_metadata_name(&name.to_string_lossy(), cfg!(windows))
}

pub fn git_metadata_name(name: &str, windows: bool) -> bool {
    let name = if windows {
        name.split(':')
            .next()
            .unwrap_or_default()
            .trim_end_matches(['.', ' '])
    } else {
        name
    };
    name.eq_ignore_ascii_case(".git")
        || (windows
            && name.len() > 4
            && name
                .get(..4)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("git~"))
            && name[4..].bytes().all(|byte| byte.is_ascii_digit()))
}

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_GITDIR_POINTER_BYTES: u64 = 64 * 1024;
const MAX_HEAD_OR_CONFIG_BYTES: u64 = 1024 * 1024;
const ABBREVIATED_ID_LEN: usize = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHead {
    pub branch: Option<String>,
    pub id: Option<String>,
}

impl GitHead {
    pub fn short_id(&self) -> Option<&str> {
        self.id
            .as_deref()
            .map(|id| id.get(..ABBREVIATED_ID_LEN).unwrap_or(id))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GitReadError {
    #[error("not inside a git repository")]
    NotRepository,
    #[error("unsupported git repository: {0}")]
    Unsupported(String),
    #[error("corrupt git repository: {0}")]
    Corrupt(String),
    #[error("incomplete git read: {0}")]
    Incomplete(String),
    #[error("git read refused: {0}")]
    Refused(String),
    #[error("git read cancelled")]
    Cancelled,
}

pub fn read_head(workspace: &Path, cancel: &AtomicBool) -> Result<GitHead, GitReadError> {
    let repository = discover(workspace, cancel)?;
    repository_head(&repository, cancel)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
}

pub fn read_worktrees(
    workspace: &Path,
    cancel: &AtomicBool,
) -> Result<Vec<GitWorktree>, GitReadError> {
    let repository = discover(workspace, cancel)?;
    let repositories = repository
        .worktrees_including_main()
        .map_err(|error| GitReadError::Corrupt(error.to_string()))?;
    let mut worktrees = Vec::new();
    for (index, worktree) in repositories.enumerate() {
        check_cancelled(cancel)?;
        let worktree = match worktree {
            Ok(worktree) => worktree,
            Err(error) if index > 0 => {
                return Err(GitReadError::Incomplete(format!(
                    "a linked worktree could not be opened: {error}"
                )));
            }
            Err(error) => return Err(GitReadError::Corrupt(error.to_string())),
        };
        let (path, bare) = match worktree.workdir() {
            Some(path) => (path, false),
            None if index == 0 => (worktree.git_dir(), true),
            None => {
                return Err(GitReadError::Incomplete(format!(
                    "linked worktree {} has no readable checkout path",
                    worktree.git_dir().display()
                )));
            }
        };
        let path = gix::path::normalize(path.into(), Path::new(""))
            .map_or_else(|| path.to_path_buf(), std::borrow::Cow::into_owned);
        let head = match worktree.head() {
            Ok(head) => Some(head),
            Err(_) if index > 0 => None,
            Err(error) => return Err(GitReadError::Corrupt(error.to_string())),
        };
        let branch = head
            .filter(|_| !bare)
            .and_then(|head| head.referent_name().map(|name| name.as_bstr().to_owned()))
            .and_then(|name| {
                name.strip_prefix(b"refs/heads/")
                    .and_then(|branch| std::str::from_utf8(branch).ok())
                    .map(str::to_owned)
            });
        let locked = worktree
            .worktree()
            .is_some_and(|worktree| worktree.is_locked());
        worktrees.push(GitWorktree {
            path,
            branch,
            bare,
            locked,
        });
    }
    let ignore_case = repository
        .config_snapshot()
        .boolean("core.ignoreCase")
        .unwrap_or(false);
    if let Some(linked) = worktrees.get_mut(1..) {
        linked.sort_by(|a, b| {
            let (a, b) = (
                a.path.as_os_str().as_encoded_bytes(),
                b.path.as_os_str().as_encoded_bytes(),
            );
            if ignore_case {
                a.iter()
                    .map(u8::to_ascii_lowercase)
                    .cmp(b.iter().map(u8::to_ascii_lowercase))
            } else {
                a.cmp(b)
            }
        });
    }
    check_cancelled(cancel)?;
    Ok(worktrees)
}

fn discover(workspace: &Path, cancel: &AtomicBool) -> Result<gix::Repository, GitReadError> {
    discover_with_permissions(workspace, cancel, gix::open::Permissions::isolated())
}

fn discover_with_permissions(
    workspace: &Path,
    cancel: &AtomicBool,
    permissions: gix::open::Permissions,
) -> Result<gix::Repository, GitReadError> {
    check_cancelled(cancel)?;
    precheck_metadata_sizes(workspace)?;
    let options = gix::open::Options::isolated()
        .permissions(permissions)
        .bail_if_untrusted(true)
        .strict_config(true)
        .config_overrides(["core.useReplaceRefs=false", "core.fsmonitor=false"]);
    let repository = match gix::discover_opts(workspace, Default::default(), options) {
        Ok(repository) => repository,
        Err(error) => {
            return Err(
                match error.downcast_any_ref::<gix::discover::upwards::Error>() {
                    Some(
                        gix::discover::upwards::Error::NoGitRepository { .. }
                        | gix::discover::upwards::Error::NoGitRepositoryWithinCeiling { .. }
                        | gix::discover::upwards::Error::NoGitRepositoryWithinFs { .. },
                    ) => GitReadError::NotRepository,
                    _ => GitReadError::Unsupported(error.to_string()),
                },
            );
        }
    };
    if repository.workdir().is_none() {
        return Err(GitReadError::NotRepository);
    }
    check_cancelled(cancel)?;
    Ok(repository)
}

fn repository_head(
    repository: &gix::Repository,
    cancel: &AtomicBool,
) -> Result<GitHead, GitReadError> {
    let head = repository
        .head()
        .map_err(|error| GitReadError::Corrupt(error.to_string()))?;
    let branch = match head.referent_name() {
        Some(name) => Some(
            name.as_bstr()
                .strip_prefix(b"refs/heads/")
                .and_then(|branch| std::str::from_utf8(branch).ok())
                .map(str::to_owned)
                .ok_or_else(|| {
                    GitReadError::Corrupt("HEAD does not name a local branch".to_string())
                })?,
        ),
        None => None,
    };
    let id = head.id().map(|id| id.to_string());
    check_cancelled(cancel)?;
    Ok(GitHead { branch, id })
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), GitReadError> {
    if cancel.load(Ordering::Relaxed) {
        Err(GitReadError::Cancelled)
    } else {
        Ok(())
    }
}

fn precheck_metadata_sizes(workspace: &Path) -> Result<(), GitReadError> {
    for directory in workspace.ancestors() {
        let marker = directory.join(".git");
        let Ok(metadata) = std::fs::metadata(&marker) else {
            continue;
        };
        if metadata.is_file() {
            if metadata.len() > MAX_GITDIR_POINTER_BYTES {
                return Err(GitReadError::Refused(
                    ".git pointer file is too large".to_string(),
                ));
            }
        } else if metadata.is_dir() {
            for name in ["HEAD", "config"] {
                if let Ok(metadata) = std::fs::metadata(marker.join(name))
                    && (!metadata.is_file() || metadata.len() > MAX_HEAD_OR_CONFIG_BYTES)
                {
                    return Err(GitReadError::Refused(format!(
                        ".git/{name} is not a regular file within the size bound"
                    )));
                }
            }
        }
        return Ok(());
    }
    Ok(())
}

pub mod layout;
mod reads;
pub use reads::*;
mod diff;
mod status;
mod tracking;
