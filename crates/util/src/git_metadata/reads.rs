use super::{
    GitHead, GitReadError, check_cancelled, discover_with_permissions, layout, repository_head,
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};
use std::time::Duration;

type Read<T> = Result<T, GitReadError>;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

fn unsupported() -> GitReadError {
    GitReadError::Unsupported("repository requires Git compatibility checks".into())
}

fn validate_layout(root: &Path) -> Read<(PathBuf, PathBuf)> {
    let git = layout::named_git_dir(root).ok_or_else(unsupported)?;
    let linked = git != root.join(".git");
    let common = if linked {
        git.parent()
            .filter(|p| p.file_name() == Some("worktrees".as_ref()))
            .and_then(Path::parent)
            .ok_or_else(unsupported)?
            .to_owned()
    } else {
        git.clone()
    };
    for dir in [&git, &common] {
        for name in ["HEAD", "config", "config.worktree", "commondir", "gitdir"] {
            match dir.join(name).symlink_metadata() {
                Ok(m) if m.is_file() && m.len() <= super::MAX_HEAD_OR_CONFIG_BYTES => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Err(unsupported()),
            }
        }
    }
    if linked && !layout::names_linked_worktree(&git, root) {
        return Err(unsupported());
    }
    if common
        .join("objects/info/alternates")
        .try_exists()
        .unwrap_or(true)
        || common.join("info/exclude").is_symlink()
    {
        return Err(unsupported());
    }
    layout::ensure_links_stay([&git, &common], &[git.clone(), common.clone()])
        .map_err(|_| unsupported())?;
    Ok((git, common))
}

fn checked<T: Send + 'static>(
    workspace: &Path,
    timeout: Duration,
    read: impl FnOnce(&gix::Repository, &Arc<AtomicBool>, PathBuf, PathBuf) -> Read<T> + Send + 'static,
) -> Read<T> {
    let workspace = workspace.to_owned();
    ACTIVE
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < 8).then_some(n + 1)
        })
        .map_err(|_| GitReadError::Cancelled)?;
    let slot = Slot;
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("git-read".into())
        .spawn(move || {
            let _slot = slot;
            let cancel = worker_cancel;
            let result =
                (|| {
                    let workspace = workspace.canonicalize().map_err(|_| unsupported())?;
                    let root = workspace
                        .ancestors()
                        .find(|p| p.join(".git").try_exists().unwrap_or(true))
                        .ok_or(GitReadError::NotRepository)?;
                    let (git, common) = validate_layout(root)?;
                    let mut permissions = gix::open::Permissions::isolated();
                    let env = gix::open::permissions::Environment::all();
                    permissions.env.home = env.home;
                    permissions.env.xdg_config_home = env.xdg_config_home;
                    if [
                        "GIT_INDEX_FILE",
                        "GIT_SHALLOW_FILE",
                        "GIT_NAMESPACE",
                        "GIT_WORK_TREE",
                    ]
                    .iter()
                    .any(|name| std::env::var_os(name).is_some())
                    {
                        return Err(unsupported());
                    }
                    permissions.env.git_prefix = env.git_prefix;
                    permissions.config.git = true;
                    permissions.config.user = true;
                    permissions.config.system = true;
                    let repo = discover_with_permissions(&workspace, &cancel, permissions)
                        .map_err(|err| match err {
                            GitReadError::Refused(reason) => GitReadError::Unsupported(reason),
                            other => other,
                        })?;
                    if repo
                        .workdir()
                        .and_then(|p| p.canonicalize().ok())
                        .as_deref()
                        != Some(root)
                        || repo.git_dir().canonicalize().ok().as_ref() != Some(&git)
                        || repo.common_dir().canonicalize().ok().as_ref() != Some(&common)
                    {
                        return Err(unsupported());
                    }
                    let snapshot = repo.config_snapshot();
                    let config = snapshot.plumbing();
                    if ["include", "includeIf"]
                        .iter()
                        .any(|key| config.sections_by_name(key).is_some())
                        || config.string("core.worktree").is_some()
                    {
                        return Err(unsupported());
                    }
                    check_cancelled(&cancel)?;
                    read(&repo, &cancel, root.to_owned(), workspace)
                })();
            let _ = tx.send(result);
        })
        .map_err(|_| GitReadError::Unsupported("cannot start git reader".into()))?;
    rx.recv_timeout(timeout).unwrap_or_else(|_| {
        cancel.store(true, Ordering::Relaxed);
        Err(GitReadError::Cancelled)
    })
}

pub struct RepositoryInfo {
    pub root: PathBuf,
    pub common_dir: PathBuf,
    pub linked: bool,
    pub origin: Option<String>,
}

pub fn repository_info(workspace: &Path, timeout: Duration) -> Read<RepositoryInfo> {
    checked(workspace, timeout, |repo, _, root, _| {
        let config = repo.config_snapshot();
        let cfg = config.plumbing();
        if cfg.sections_by_name("url").is_some() {
            return Err(unsupported());
        }
        let urls = cfg.strings("remote.origin.url").unwrap_or_default();
        if urls.len() > 1 {
            return Err(unsupported());
        }
        let origin = urls
            .first()
            .map(|s| {
                std::str::from_utf8(s)
                    .map(str::to_owned)
                    .map_err(|_| unsupported())
            })
            .transpose()?;
        Ok(RepositoryInfo {
            root,
            common_dir: repo.common_dir().to_owned(),
            linked: repo.git_dir() != repo.common_dir(),
            origin,
        })
    })
}

pub struct Status {
    pub workspace: PathBuf,
    pub head: GitHead,
    pub tracking: Option<(String, usize, usize)>,
    pub entries: Vec<StatusEntry>,
    pub root: PathBuf,
}

pub struct StatusEntry {
    pub code: [u8; 2],
    pub path: String,
    pub source: Option<String>,
}

impl Status {
    pub fn porcelain(&self, branch: bool) -> String {
        let mut out = String::new();
        if branch {
            out.push_str("## ");
            match (&self.head.branch, &self.head.id) {
                (None, _) => out.push_str("HEAD (no branch)"),
                (Some(name), id) => {
                    if id.is_none() {
                        out.push_str("No commits yet on ")
                    }
                    out.push_str(name);
                    if let Some((name, a, b)) = &self.tracking {
                        out.push_str("...");
                        out.push_str(name);
                        match (*a, *b) {
                            (0, 0) => {}
                            (0, b) => out.push_str(&format!(" [behind {b}]")),
                            (a, 0) => out.push_str(&format!(" [ahead {a}]")),
                            (a, b) => out.push_str(&format!(" [ahead {a}, behind {b}]")),
                        }
                    }
                }
            }
            out.push('\n');
        }
        for e in &self.entries {
            out.push(e.code[0] as char);
            out.push(e.code[1] as char);
            out.push(' ');
            if let Some(src) = &e.source {
                out.push_str(src);
                out.push_str(" -> ");
            }
            out.push_str(&e.path);
            out.push('\n');
        }
        out
    }
}

fn display_path(path: &[u8]) -> Read<String> {
    let path = std::str::from_utf8(path).map_err(|_| unsupported())?;
    if path.is_empty()
        || path
            .chars()
            .any(|c| c.is_control() || c == '"' || c == '\\')
    {
        return Err(unsupported());
    }
    Ok(path.to_owned())
}

pub fn read_status(workspace: &Path, timeout: Duration) -> Read<Status> {
    checked(workspace, timeout, |repo, cancel, root, workspace| {
        let head = repository_head(repo, cancel)?;
        let tracking = super::tracking::ahead_behind(repo, cancel)?;
        let raw = super::status::porcelain(repo, cancel)?;
        let mut records = raw.split(|b| *b == 0).filter(|r| !r.is_empty());
        let mut entries = Vec::new();
        while let Some(row) = records.next() {
            check_cancelled(cancel)?;
            let [x, y, b' ', path @ ..] = row else {
                return Err(unsupported());
            };
            let source = if matches!(x, b'R' | b'C') {
                Some(display_path(records.next().ok_or_else(unsupported)?)?)
            } else {
                None
            };
            entries.push(StatusEntry {
                code: [*x, *y],
                path: display_path(path)?,
                source,
            });
        }
        Ok(Status {
            workspace,
            head,
            tracking,
            entries,
            root,
        })
    })
}

#[derive(Clone, Copy)]
pub enum DiffScope {
    Head,
    Staged,
    Unstaged,
}

pub fn read_diff(workspace: &Path, scope: DiffScope, timeout: Duration) -> Read<String> {
    checked(workspace, timeout, move |repo, cancel, _, _| {
        let records = super::status::porcelain(repo, cancel)?;
        if !matches!(scope, DiffScope::Head) {
            for entry in records
                .split(|b| *b == 0)
                .filter(|e| !e.is_empty() && !e.starts_with(b"?? "))
            {
                match (scope, entry) {
                    (DiffScope::Staged, [b'A' | b'M' | b'D', b' ', b' ', ..])
                    | (DiffScope::Unstaged, [b' ', b'M' | b'D', b' ', ..]) => {}
                    _ => return Err(unsupported()),
                }
            }
        }
        super::diff::patch(repo, &records, cancel, scope)
    })
}

pub struct CommitSummary {
    pub hash: String,
    pub subject: String,
    pub seconds: i64,
}

pub fn recent_commits(workspace: &Path, timeout: Duration) -> Read<Vec<CommitSummary>> {
    checked(workspace, timeout, |repo, cancel, _, _| {
        use std::cmp::Reverse;
        use std::collections::{BinaryHeap, HashSet};
        if repo.is_shallow().map_err(|_| unsupported())?
            || repo
                .config_snapshot()
                .string("i18n.logOutputEncoding")
                .is_some()
        {
            return Err(unsupported());
        }
        let Some(id) = repo.head().map_err(|_| unsupported())?.id() else {
            return Ok(Vec::new());
        };
        let mut result = Vec::new();
        let mut pending = BinaryHeap::new();
        let mut seen = HashSet::new();
        let mut budget = 4 * 1024 * 1024u64;
        let mut add = |id: gix::ObjectId, queue: &mut BinaryHeap<_>| -> Read<()> {
            check_cancelled(cancel)?;
            if !seen.insert(id) {
                return Ok(());
            }
            if seen.len() > 64 {
                return Err(unsupported());
            }
            let size = repo.find_header(id).map_err(|_| unsupported())?.size();
            budget = budget.checked_sub(size).ok_or_else(unsupported)?;
            let commit = repo.find_commit(id).map_err(|_| unsupported())?;
            let time = commit.time().map_err(|_| unsupported())?;
            queue.push((time.seconds, Reverse(seen.len()), id));
            Ok(())
        };
        add(id.detach(), &mut pending)?;
        while let Some((seconds, _, id)) = pending.pop() {
            check_cancelled(cancel)?;
            let commit = repo.find_commit(id).map_err(|_| unsupported())?;
            let hash = commit.short_id().map_err(|_| unsupported())?.to_string();
            let message = commit.message().map_err(|_| unsupported())?;
            let subject = std::str::from_utf8(&message.summary())
                .map_err(|_| unsupported())?
                .trim()
                .to_owned();
            result.push(CommitSummary {
                hash,
                subject,
                seconds,
            });
            if result.len() == 5 {
                break;
            }
            for parent in commit.parent_ids() {
                add(parent.detach(), &mut pending)?
            }
        }
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};
    const WAIT: Duration = Duration::from_secs(5);
    fn git(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", root.join("unused"))
            .args([
                "-c",
                "user.name=Parity",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn in_clean_git_environment(test: &str) -> bool {
        if std::env::var_os("CW_GIX_UNIT_TEST").is_some() {
            return true;
        }
        let tmp = tempfile::tempdir().unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test])
            .env("CW_GIX_UNIT_TEST", "1")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", tmp.path().join("unused"))
            .env("XDG_CONFIG_HOME", tmp.path().join("xdg"))
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{child:?}"
        );
        false
    }

    #[test]
    fn timeout_signals_worker_and_drops_late_result() {
        if !in_clean_git_environment(
            "git_metadata::reads::tests::timeout_signals_worker_and_drops_late_result",
        ) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let tmp = tempfile::tempdir().unwrap();
        git(tmp.path(), &["init", "-b", "main"]);
        let result = checked(
            tmp.path(),
            Duration::from_millis(250),
            move |_, cancel, _, _| {
                while !cancel.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(1))
                }
                tx.send(()).unwrap();
                Ok(42)
            },
        );
        assert!(matches!(result, Err(GitReadError::Cancelled)));
        rx.recv_timeout(WAIT).unwrap();
    }

    #[test]
    fn identity_and_status_match_from_nested_and_linked_directories() {
        if !in_clean_git_environment(
            "git_metadata::reads::tests::identity_and_status_match_from_nested_and_linked_directories",
        ) {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("main");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "-b", "main"]);
        assert_eq!(
            read_status(&root, WAIT).unwrap().porcelain(true),
            git(&root, &["status", "--porcelain", "-b"])
        );
        git(&root, &["commit", "--allow-empty", "-m", "initial"]);
        let other = tmp.path().join("linked");
        git(
            &root,
            &["worktree", "add", "--detach", other.to_str().unwrap()],
        );
        for dir in [&root, &other] {
            let nested = dir.join("nested");
            fs::create_dir(&nested).unwrap();
            fs::write(nested.join("new"), "new").unwrap();
            let info = repository_info(&nested, WAIT).unwrap();
            assert_eq!(info.root, dir.canonicalize().unwrap());
            assert_eq!(info.linked, dir == &other);
            assert_eq!(
                read_status(&nested, WAIT).unwrap().porcelain(true),
                git(dir, &["status", "--porcelain", "-b"])
            );
        }
        git(&root, &["config", "core.worktree", other.to_str().unwrap()]);
        assert!(matches!(
            read_status(&root, WAIT),
            Err(GitReadError::Unsupported(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn reads_without_git_on_path() {
        use std::os::unix::fs::PermissionsExt;
        if let Some(path) = std::env::var_os("CW_GIX_FIXTURE") {
            let root = PathBuf::from(path);
            let info = repository_info(&root, WAIT).unwrap();
            assert_eq!(info.origin.as_deref(), Some("https://example.invalid/o/r"));
            let status = read_status(&root, WAIT).unwrap();
            assert_eq!(
                status.porcelain(true),
                "## main...base [ahead 1]\n M file\n"
            );
            assert!(
                read_diff(&root, DiffScope::Head, WAIT)
                    .unwrap()
                    .contains("-first\n+second\n")
            );
            let log = recent_commits(&root, WAIT).unwrap();
            assert_eq!(
                log.iter().map(|e| e.subject.as_str()).collect::<Vec<_>>(),
                ["latest", "initial"]
            );
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "-b", "main"]);
        git(
            &root,
            &["remote", "add", "origin", "https://example.invalid/o/r"],
        );
        fs::write(root.join("file"), "first\n").unwrap();
        git(&root, &["add", "file"]);
        git(&root, &["commit", "-m", "initial"]);
        git(&root, &["branch", "base"]);
        git(&root, &["branch", "--set-upstream-to=base"]);
        git(&root, &["commit", "--allow-empty", "-m", "latest"]);
        fs::write(root.join("file"), "second\n").unwrap();
        fs::write(root.join(".git/index.lock"), "held").unwrap();
        let wrapper = tmp.path().join("git");
        fs::write(
            &wrapper,
            "#!/bin/sh\necho called > \"$CW_GIX_FIXTURE/../called\"\nexit 1\n",
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "git_metadata::reads::tests::reads_without_git_on_path",
                "--nocapture",
            ])
            .env("CW_GIX_FIXTURE", &root)
            .env("GIT_CONFIG_GLOBAL", tmp.path().join("unused"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("XDG_CONFIG_HOME", tmp.path().join("xdg"))
            .env("PATH", tmp.path())
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{child:?}"
        );
        assert!(!tmp.path().join("called").exists());
        assert_eq!(fs::read(root.join(".git/index.lock")).unwrap(), b"held");
    }
}
