use anyhow::{Context, bail};
use std::path::{Path, PathBuf};
/// The Git directory that `home`'s `.git` entry stands for.
pub fn named_git_dir(home: &Path) -> Option<PathBuf> {
    let entry = home.join(".git");
    let metadata = entry.metadata().ok()?;
    if metadata.is_dir() {
        return entry.canonicalize().ok();
    }
    if !metadata.is_file() || metadata.len() > 64 * 1024 {
        return None;
    }
    let content = std::fs::read(&entry).ok()?;
    let target = path_from(first_path(content.strip_prefix(b"gitdir: ")?)).ok()?;
    home.join(target).canonicalize().ok()
}
pub fn says_gone(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

pub fn within(path: &Path, places: &[PathBuf]) -> bool {
    places.iter().any(|place| path.starts_with(place))
}
pub fn names_linked_worktree(git_dir: &Path, home: &Path) -> bool {
    let Ok(content) = std::fs::read(git_dir.join("gitdir")) else {
        return false;
    };
    let Ok(named) = path_from(first_path(&content)) else {
        return false;
    };
    let named = git_dir.join(named);
    named.file_name() == Some(".git".as_ref())
        && named
            .parent()
            .and_then(|parent| parent.canonicalize().ok())
            .is_some_and(|parent| parent == home)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Top,
    Worktrees,
    Objects,
    Info,
    Other,
    Unread,
    Beside,
}

/// Refuse a Git directory with links that lead out of `places`. Git quotes
/// lines of several of its files in errors. Entries that Git does not print
/// from, and that people do share between repositories, are left alone.
pub fn ensure_links_stay(git_dirs: [&PathBuf; 2], places: &[PathBuf]) -> anyhow::Result<()> {
    let mut pending = git_dirs.map(|folder| (folder.clone(), Part::Top)).to_vec();
    let mut seen = std::collections::HashSet::new();
    while let Some((folder, part)) = pending.pop() {
        if !seen.insert((folder.clone(), part)) {
            continue;
        }
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "Cannot check the repository's Git folder {}",
                        folder.display()
                    )
                });
            }
        };
        for entry in entries {
            let entry = entry.context("Cannot check the repository's Git folder")?;
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(error) if says_gone(&error) => continue,
                Err(error) => {
                    return Err(error).context("Cannot check the repository's Git folder");
                }
            };
            if kind.is_file() {
                continue;
            }
            let next = match (part, entry.file_name().to_str()) {
                (Part::Top, Some("hooks" | "lfs" | "annex" | "modules" | "rr-cache"))
                | (Part::Info, Some("exclude")) => continue,
                (Part::Top, Some("worktrees")) => Part::Worktrees,
                (Part::Top, Some("objects")) => Part::Objects,
                (Part::Top, Some("info")) => Part::Info,
                (Part::Worktrees, _) => Part::Top,
                (Part::Objects, name) if name != Some("info") => Part::Unread,
                _ => Part::Other,
            };
            let path = entry.path();
            let next = match (part, next) {
                (Part::Top, Part::Other)
                    if !kind.is_symlink() && !is_git_folder(&folder, &path) =>
                {
                    Part::Beside
                }
                (Part::Beside, _) if !kind.is_symlink() => Part::Beside,
                (_, next) => next,
            };
            if next == Part::Beside && is_worktree_of(&path, git_dirs[1]) {
                continue;
            }
            let target = if kind.is_symlink() {
                match path.canonicalize() {
                    Ok(target) if within(&target, places) => target,
                    Err(error) if says_gone(&error) => continue,
                    _ => bail!(leaves_git_folder(&path)),
                }
            } else {
                path
            };
            if next != Part::Unread && target.is_dir() {
                pending.push((target, next));
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn is_git_folder(git_dir: &Path, folder: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    const NAMES: [&str; 11] = [
        "info",
        "objects",
        "worktrees",
        "refs",
        "logs",
        "reftable",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "remotes",
        "branches",
    ];
    let Ok(folder) = folder.metadata() else {
        return true;
    };
    NAMES
        .iter()
        .any(|name| match git_dir.join(name).metadata() {
            Ok(known) => known.dev() == folder.dev() && known.ino() == folder.ino(),
            Err(error) => !says_gone(&error),
        })
}

#[cfg(not(unix))]
fn is_git_folder(_git_dir: &Path, _folder: &Path) -> bool {
    true
}

fn is_worktree_of(folder: &Path, common_dir: &Path) -> bool {
    named_git_dir(folder).is_some_and(|git_dir| {
        git_dir.parent() == Some(common_dir.join("worktrees").as_path())
            && names_linked_worktree(&git_dir, folder)
    })
}

pub fn leaves_git_folder(link: &Path) -> String {
    format!(
        "This repository's Git folder has a link to somewhere outside it ({}), so Git was not run",
        link.display()
    )
}

fn first_path(content: &[u8]) -> &[u8] {
    let end = content
        .iter()
        .rposition(|byte| !matches!(byte, b'\n' | b'\r'))
        .map_or(0, |last| last + 1);
    &content[..end]
}

#[cfg(unix)]
pub fn path_from(bytes: &[u8]) -> anyhow::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
pub fn path_from(bytes: &[u8]) -> anyhow::Result<PathBuf> {
    let path = std::str::from_utf8(bytes).context("A repository path is not valid UTF-8")?;
    Ok(PathBuf::from(path))
}
