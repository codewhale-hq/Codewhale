use super::{GitReadError, check_cancelled};
use gix::{ObjectId, Repository, remote::Direction};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicBool;

const MAX_COMMITS: usize = 16_384;
const MAX_HISTORY_BYTES: u64 = 32 * 1024 * 1024;
const MAX_COMMIT_BYTES: u64 = 1024 * 1024;

fn corrupt(error: impl std::fmt::Display) -> GitReadError {
    GitReadError::Corrupt(error.to_string())
}

pub fn ahead_behind(
    repo: &Repository,
    cancel: &AtomicBool,
) -> Result<Option<(String, usize, usize)>, GitReadError> {
    check_cancelled(cancel)?;
    let Some(mut branch) = repo.head_ref().map_err(corrupt)? else {
        return Ok(None);
    };
    let fetch = Direction::Fetch;
    let Some(merge) = branch.remote_ref_name(fetch) else {
        return Ok(None);
    };
    let merge = merge.map_err(corrupt)?;
    if repo
        .config_snapshot()
        .plumbing()
        .strings_by("branch", Some(branch.name().shorten()), "merge")
        .is_some_and(|merges| merges.len() > 1)
    {
        return Err(GitReadError::Unsupported(
            "multiple upstream merge refs".into(),
        ));
    }
    let tracking = if branch
        .remote_name(fetch)
        .is_some_and(|name| name.as_bstr() == ".")
    {
        merge
    } else {
        branch
            .remote_tracking_ref_name(fetch)
            .transpose()
            .map_err(corrupt)?
            .ok_or_else(|| GitReadError::Unsupported("unmapped upstream".into()))?
    };
    let name = std::str::from_utf8(tracking.shorten())
        .map_err(corrupt)?
        .to_owned();
    let mut upstream = repo
        .try_find_reference(tracking.as_bstr())
        .map_err(corrupt)?
        .ok_or_else(|| GitReadError::Unsupported("upstream is gone".into()))?;
    let tip = branch.follow_to_object().map_err(corrupt)?.detach();
    let base = upstream.follow_to_object().map_err(corrupt)?.detach();
    let (ahead, behind) = count_exclusive(repo, tip, base, cancel)?;
    check_cancelled(cancel)?;
    Ok(Some((name, ahead, behind)))
}

const LOCAL: u8 = 1;
const UPSTREAM: u8 = 2;
const SHARED: u8 = LOCAL | UPSTREAM;

#[derive(Default)]
struct Visit {
    sides: u8,
    expanded: bool,
}

fn count_exclusive(
    repo: &Repository,
    tip: ObjectId,
    base: ObjectId,
    cancel: &AtomicBool,
) -> Result<(usize, usize), GitReadError> {
    if tip == base {
        return Ok((0, 0));
    }
    let boundary = repo.shallow_file().map_err(corrupt)?;
    if boundary != repo.common_dir().join("shallow") {
        return Err(GitReadError::Unsupported("custom shallow path".into()));
    }
    match boundary.symlink_metadata() {
        Ok(metadata) if metadata.is_file() && metadata.len() <= super::MAX_HEAD_OR_CONFIG_BYTES => {
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => {
            return Err(GitReadError::Unsupported(
                "unsupported shallow boundary".into(),
            ));
        }
    }
    let shallow = repo.shallow_commits().map_err(corrupt)?;
    let mut visits = HashMap::<ObjectId, Visit>::new();
    let mut pending = VecDeque::from([tip, base]);
    visits.entry(tip).or_default().sides = LOCAL;
    visits.entry(base).or_default().sides = UPSTREAM;
    let mut reached_root = false;
    let mut remaining = MAX_HISTORY_BYTES;
    while let Some(id) = pending.pop_front() {
        check_cancelled(cancel)?;
        let visit = visits.entry(id).or_default();
        let sides = visit.sides;
        if pending.is_empty() && !reached_root && !visit.expanded && sides == SHARED {
            break;
        }
        visit.expanded = true;
        if shallow
            .as_ref()
            .is_some_and(|ids| ids.binary_search(&id).is_ok())
        {
            reached_root = true;
            continue;
        }
        let size = repo.find_header(id).map_err(corrupt)?.size();
        if size > MAX_COMMIT_BYTES || size > remaining {
            return Err(GitReadError::Unsupported(
                "upstream history exceeds byte budget".into(),
            ));
        }
        remaining -= size;
        let commit = repo.find_commit(id).map_err(corrupt)?;
        let decoded = commit.decode().map_err(corrupt)?;
        reached_root |= decoded.parents.is_empty();
        for parent in decoded.parents {
            let parent = ObjectId::from_hex(parent).map_err(corrupt)?;
            let ancestor = visits.entry(parent).or_default();
            if ancestor.sides & sides == sides {
                continue;
            }
            if ancestor.expanded {
                pending.push_front(parent);
            } else if ancestor.sides == 0 {
                pending.push_back(parent);
            }
            ancestor.sides |= sides;
            if visits.len() > MAX_COMMITS {
                return Err(GitReadError::Unsupported(
                    "upstream history exceeds commit budget".into(),
                ));
            }
        }
    }
    let ahead = visits.values().filter(|visit| visit.sides == LOCAL).count();
    let behind = visits
        .values()
        .filter(|visit| visit.sides == UPSTREAM)
        .count();
    Ok((ahead, behind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn git(path: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", path.join("no-global"))
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn read(path: &Path) -> Result<Option<(String, usize, usize)>, GitReadError> {
        let repo = gix::open_opts(path, gix::open::Options::isolated()).unwrap();
        ahead_behind(&repo, &AtomicBool::new(false))
    }

    fn parity(path: &Path, upstream: &str) {
        let (name, ahead, behind) = read(path).unwrap().unwrap();
        assert_eq!(name, upstream);
        assert_eq!(
            format!("{ahead}\t{behind}"),
            git(
                path,
                &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]
            )
        );
    }

    #[test]
    fn compares_divergence_merges_and_shallow_boundaries_with_git() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        git(path, &["init", "-b", "main"]);
        assert_eq!(read(path).unwrap(), None);
        git(path, &["commit", "--allow-empty", "-m", "base"]);
        assert_eq!(read(path).unwrap(), None);
        git(path, &["branch", "other"]);
        git(path, &["branch", "--set-upstream-to=other"]);
        parity(path, "other");
        git(path, &["commit", "--allow-empty", "-m", "local"]);
        parity(path, "other");
        git(path, &["switch", "other"]);
        git(path, &["commit", "--allow-empty", "-m", "upstream"]);
        git(path, &["switch", "main"]);
        parity(path, "other");
        git(path, &["merge", "--no-ff", "other", "-m", "merge"]);
        parity(path, "other");
        let head = git(path, &["rev-parse", "HEAD"]);
        std::fs::write(path.join(".git/shallow"), format!("{head}\n")).unwrap();
        parity(path, "other");
        git(path, &["switch", "--detach"]);
        assert_eq!(read(path).unwrap(), None);
    }

    #[test]
    fn resolves_fetch_mapping_and_distinguishes_gone_from_unconfigured() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        git(path, &["init", "-b", "main"]);
        git(path, &["commit", "--allow-empty", "-m", "base"]);
        git(
            path,
            &["remote", "add", "origin", "https://example.invalid/repo"],
        );
        git(
            path,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/custom/*",
            ],
        );
        git(path, &["update-ref", "refs/remotes/custom/trunk", "HEAD"]);
        git(path, &["config", "branch.main.remote", "origin"]);
        git(path, &["config", "branch.main.merge", "refs/heads/trunk"]);
        git(path, &["commit", "--allow-empty", "-m", "local"]);
        parity(path, "custom/trunk");
        git(path, &["update-ref", "-d", "refs/remotes/custom/trunk"]);
        assert!(matches!(read(path), Err(GitReadError::Unsupported(_))));
        let repo = gix::open_opts(path, gix::open::Options::isolated()).unwrap();
        assert!(matches!(
            ahead_behind(&repo, &AtomicBool::new(true)),
            Err(GitReadError::Cancelled)
        ));
    }
}
