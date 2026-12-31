use super::{GitReadError, check_cancelled};
use gix::diff::index::ChangeRef;
use gix::index::entry::{Flags, Mode};
use gix::status::index_worktree::Item as Worktree;
use gix::status::plumbing::index_as_worktree::{Change, Conflict, EntryStatus};
use gix::status::{Item, UntrackedFiles};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, atomic::AtomicBool};

const MAX_INDEX_BYTES: u64 = 64 * 1024 * 1024;

fn checked_index(
    repo: &gix::Repository,
    cancel: &AtomicBool,
) -> Result<gix::worktree::Index, GitReadError> {
    check_cancelled(cancel)?;
    let config = repo.config_snapshot();
    if ["filter", "include", "includeIf", "submodule"]
        .iter()
        .any(|name| config.sections_by_name(name).is_some())
        || config.sections_by_name("diff").is_some_and(|mut sections| {
            sections.any(|section| section.header().subsection_name().is_some())
        })
        || [
            "core.worktree",
            "core.attributesFile",
            "core.excludesFile",
            "diff.external",
        ]
        .iter()
        .any(|key| config.string(*key).is_some())
        || config
            .string("core.autocrlf")
            .is_some_and(|v| !v.eq_ignore_ascii_case(b"false"))
        || gix::path::env::xdg_config("attributes", &mut |key| std::env::var_os(key))
            .is_some_and(|path| path.try_exists().unwrap_or(true))
        || config.boolean("core.sparseCheckout") == Some(true)
        || config
            .string("status.showUntrackedFiles")
            .is_some_and(|value| value.eq_ignore_ascii_case(b"no"))
    {
        return Err(GitReadError::Unsupported(
            "unsupported status configuration".into(),
        ));
    }

    match repo.index_path().symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_INDEX_BYTES => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => {
            return Err(GitReadError::Unsupported(
                "unsupported status index file".into(),
            ));
        }
    }
    let index = repo.index_or_empty().map_err(unsupported)?;
    for entry in index.entries() {
        check_cancelled(cancel)?;
        if entry.mode.is_dir_for_pattern_matching() || entry.flags.contains(Flags::INTENT_TO_ADD) {
            return Err(GitReadError::Unsupported(
                "unsupported status index entry".into(),
            ));
        }
    }
    Ok(index)
}

pub(super) fn porcelain(
    repo: &gix::Repository,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<u8>, GitReadError> {
    let index = checked_index(repo, cancel)?;
    let status = repo
        .status(gix::progress::Discard)
        .map_err(unsupported)?
        .index(index.into())
        .index_worktree_submodules(None)
        .untracked_files(UntrackedFiles::Collapsed)
        .should_interrupt_owned(Arc::clone(cancel))
        .into_iter([]);
    check_cancelled(cancel)?;
    let mut tracked = BTreeMap::<Vec<u8>, Record>::new();
    let mut untracked = BTreeSet::new();
    for item in status.map_err(unsupported)? {
        check_cancelled(cancel)?;
        let item = item.map_err(unsupported)?;
        if let Item::IndexWorktree(change) = &item
            && change.summary().is_none()
        {
            continue;
        }
        let mut path = item.location().to_vec();
        match item {
            Item::IndexWorktree(Worktree::DirectoryContents { entry, .. }) => {
                if entry.disk_kind.is_some_and(|kind| kind.is_dir()) && !path.ends_with(b"/") {
                    path.push(b'/');
                }
                untracked.insert(path);
            }
            Item::IndexWorktree(Worktree::Modification { status, .. }) => {
                let record = tracked.entry(path).or_default();
                match status {
                    EntryStatus::Conflict { summary, .. } => {
                        record.conflict = Some(conflict(summary))
                    }
                    EntryStatus::Change(Change::Removed) => record.xy[1] = b'D',
                    EntryStatus::Change(Change::Modification { .. }) => record.xy[1] = b'M',
                    EntryStatus::Change(Change::Type { .. }) => record.xy[1] = b'T',
                    EntryStatus::NeedsUpdate(_) => continue,
                    _ => {
                        return Err(GitReadError::Unsupported(
                            "unsupported worktree status".into(),
                        ));
                    }
                }
            }
            Item::IndexWorktree(Worktree::Rewrite { .. }) => {
                return Err(GitReadError::Unsupported("unstaged rewrite".into()));
            }
            Item::TreeIndex(change) => {
                let record = tracked.entry(path).or_default();
                record.xy[0] = match change {
                    ChangeRef::Addition { .. } => b'A',
                    ChangeRef::Deletion { .. } => b'D',
                    ChangeRef::Modification {
                        previous_entry_mode,
                        entry_mode,
                        ..
                    } if (previous_entry_mode == Mode::SYMLINK)
                        != (entry_mode == Mode::SYMLINK) =>
                    {
                        b'T'
                    }
                    ChangeRef::Modification { .. } => b'M',
                    ChangeRef::Rewrite {
                        source_location,
                        copy,
                        ..
                    } => {
                        record.source = Some(source_location.to_vec());
                        if copy { b'C' } else { b'R' }
                    }
                };
            }
        }
    }
    let mut output = Vec::new();
    for (path, record) in tracked {
        check_cancelled(cancel)?;
        output.extend(record.conflict.unwrap_or(record.xy));
        output.push(b' ');
        output.extend(path);
        output.push(0);
        if record.conflict.is_none()
            && let Some(source) = record.source
        {
            output.extend(source);
            output.push(0);
        }
    }
    for path in untracked {
        check_cancelled(cancel)?;
        output.extend(b"?? ");
        output.extend(path);
        output.push(0);
    }
    check_cancelled(cancel)?;
    Ok(output)
}

fn unsupported(error: impl std::fmt::Display) -> GitReadError {
    GitReadError::Unsupported(error.to_string())
}

struct Record {
    xy: [u8; 2],
    conflict: Option<[u8; 2]>,
    source: Option<Vec<u8>>,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            xy: *b"  ",
            conflict: None,
            source: None,
        }
    }
}

fn conflict(summary: Conflict) -> [u8; 2] {
    *match summary {
        Conflict::BothDeleted => b"DD",
        Conflict::AddedByUs => b"AU",
        Conflict::DeletedByThem => b"UD",
        Conflict::AddedByThem => b"UA",
        Conflict::DeletedByUs => b"DU",
        Conflict::BothAdded => b"AA",
        Conflict::BothModified => b"UU",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, process::Command};

    fn git(root: &Path, args: &[&str]) -> Vec<u8> {
        let output = Command::new("git")
            .current_dir(root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", root.join("nonexistent"))
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args([
                "-c",
                "user.name=Status",
                "-c",
                "user.email=status@example.com",
            ])
            .args(args)
            .output()
            .expect("git");
        assert!(output.status.success(), "{args:?} {output:?}");
        output.stdout
    }

    fn read(root: &Path) -> Result<Vec<u8>, GitReadError> {
        let options = gix::open::Options::isolated().strict_config(true);
        let repo = gix::open_opts(root, options).expect("open");
        porcelain(&repo, &Arc::new(AtomicBool::new(false)))
    }

    fn parity(root: &Path) {
        let expected = git(
            root,
            &["status", "--porcelain=v1", "-z", "--untracked-files=normal"],
        );
        let actual = read(root).expect("read status");
        assert_eq!(
            String::from_utf8_lossy(&actual),
            String::from_utf8_lossy(&expected)
        );
        assert_eq!(actual, expected);
    }

    #[test]
    fn matches_git_with_staging_renames_untracked_dirs_and_index_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        git(root, &["init", "-q"]);
        parity(root);
        for name in ["modified", "deleted", "old name", "recreated"] {
            fs::write(root.join(name), name).expect("file");
        }
        git(root, &["add", "."]);
        parity(root);
        git(root, &["commit", "-qm", "base"]);
        git(root, &["mv", "old name", "renamed"]);
        git(root, &["rm", "--cached", "recreated"]);
        fs::remove_file(root.join("deleted")).expect("delete");
        fs::write(root.join("modified"), "staged change").expect("file");
        git(root, &["add", "modified"]);
        fs::write(root.join("modified"), "worktree change").expect("file");
        fs::write(root.join("renamed"), "more work").expect("file");
        fs::create_dir(root.join("sub")).expect("directory");
        fs::write(root.join("sub/new"), "text").expect("untracked");
        fs::write(root.join("ignored"), "ignored").expect("ignored");
        fs::write(root.join(".git/info/exclude"), "ignored\n").expect("exclude");
        let index = fs::read(root.join(".git/index")).expect("index");
        fs::write(root.join(".git/index.lock"), "held").expect("lock");
        parity(root);
        assert_eq!(index, fs::read(root.join(".git/index")).expect("index"));
        assert_eq!(
            fs::read(root.join(".git/index.lock")).expect("lock"),
            b"held"
        );
    }

    #[test]
    fn matches_git_for_unmerged_index_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        git(root, &["init", "-q"]);
        fs::write(root.join("file"), "base").expect("file");
        git(root, &["add", "file"]);
        git(root, &["commit", "-qm", "base"]);
        git(root, &["checkout", "-qb", "other"]);
        fs::write(root.join("file"), "other").expect("file");
        git(root, &["commit", "-qam", "other"]);
        git(root, &["checkout", "-q", "-"]);
        fs::write(root.join("file"), "ours").expect("file");
        git(root, &["commit", "-qam", "ours"]);
        git(root, &["read-tree", "-m", "HEAD^", "HEAD", "other"]);
        assert_eq!(read(root).expect("conflict"), b"UU file\0");
        parity(root);
    }

    #[test]
    fn rejects_filter_drivers_and_honors_cancellation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        git(root, &["init", "-q"]);
        git(root, &["config", "filter.example.clean", "unused"]);
        assert!(matches!(read(root), Err(GitReadError::Unsupported(_))));
        let repo = gix::open_opts(root, gix::open::Options::isolated()).expect("repo");
        assert!(matches!(
            porcelain(&repo, &Arc::new(AtomicBool::new(true))),
            Err(GitReadError::Cancelled)
        ));
    }
}
