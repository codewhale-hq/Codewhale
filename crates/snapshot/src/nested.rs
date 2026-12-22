use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use codewhale_dependencies::ExternalTool as _;

use super::repo::{io_other, run_bounded_git};

pub(super) fn git_command(git_dir: &Path, work_tree: &Path) -> io::Result<Command> {
    let mut cmd = codewhale_dependencies::Git::command()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "git not found on PATH"))?;
    cmd.arg("--git-dir")
        .arg(git_dir)
        .arg("--work-tree")
        .arg(work_tree);
    Ok(cmd)
}

const UPDATE_INDEX_BATCH: usize = 100;

fn checked_out_repositories(
    git: &impl Fn() -> io::Result<Command>,
    work_tree: &Path,
) -> io::Result<Vec<Vec<u8>>> {
    let mut command = git()?;
    command
        .args(["ls-files", "--stage", "--full-name", "-z"])
        .current_dir(work_tree);
    let output = run_bounded_git(&mut command, "ls-files")?;
    if !output.status.success() {
        return Err(io_other(format!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|entry| entry.strip_prefix(b"160000 "))
        .filter_map(|entry| {
            let tab = entry.iter().position(|byte| *byte == b'\t')?;
            Some(entry[tab + 1..].to_vec())
        })
        .filter(|path| {
            work_tree
                .join(path_from_git(path))
                .join(".git")
                .symlink_metadata()
                .is_ok()
        })
        .collect())
}

fn path_from_git(path: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        PathBuf::from(std::ffi::OsStr::from_bytes(path))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(path).into_owned())
    }
}

pub(super) fn add_work_tree(
    git: impl Fn() -> io::Result<Command>,
    work_tree: &Path,
    mode: &str,
) -> io::Result<()> {
    let nested = checked_out_repositories(&git, work_tree)?;
    let record = |paths: &[Vec<u8>]| -> io::Result<bool> {
        let mut command = git()?;
        command
            .args(["update-index", "--"])
            .args(paths.iter().map(|path| path_from_git(path)))
            .current_dir(work_tree);
        let output = run_bounded_git(&mut command, "update-index")?;
        if !output.status.success() {
            tracing::debug!(
                error = %String::from_utf8_lossy(&output.stderr).trim(),
                "snapshot kept the recorded commit of a nested repository"
            );
        }
        Ok(output.status.success())
    };
    for batch in nested.chunks(UPDATE_INDEX_BATCH) {
        if !record(batch)? && batch.len() > 1 {
            for path in batch.chunks(1) {
                record(path)?;
            }
        }
    }
    let mut command = git()?;
    command.args(["add", mode]);
    let pathspecs = if nested.is_empty() {
        command.args(["--", ":/"]);
        None
    } else {
        let mut pathspecs = tempfile::NamedTempFile::new()?;
        pathspecs.write_all(b":/\0")?;
        for path in &nested {
            pathspecs.write_all(b":(top,exclude,literal)")?;
            pathspecs.write_all(path)?;
            pathspecs.write_all(b"\0")?;
        }
        pathspecs.flush()?;
        command
            .arg("--pathspec-file-nul")
            .arg("--pathspec-from-file")
            .arg(pathspecs.path());
        Some(pathspecs)
    };
    let output = run_bounded_git(&mut command, "add")?;
    drop(pathspecs);
    if output.status.success() {
        Ok(())
    } else {
        Err(io_other(format!(
            "git add {mode} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use codewhale_dependencies::{ExternalTool as _, Git};

    use crate::SnapshotRepo;
    use crate::repo::tests::make_repo;

    #[test]
    fn snapshots_start_no_program_from_a_nested_repository() {
        let tmp = tempfile::tempdir().expect("workspace");
        let (repo, _home): (SnapshotRepo, _) = make_repo(tmp.path());
        let nested = repo.work_tree().join("parts/nested repo");
        std::fs::create_dir_all(&nested).expect("nested");
        let marker = tmp.path().join("ran");
        let script = tmp.path().join("helper.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho ran >> '{}'\ncat\n", marker.display()),
        )
        .expect("helper");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let git = |args: &[&str]| {
            let output = Git::output(args, &nested).expect("git spawns");
            assert!(output.status.success(), "git {args:?}: {output:?}");
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "user.name", "Test"]);
        std::fs::write(nested.join(".gitattributes"), "*.txt filter=evil\n").expect("attributes");
        std::fs::write(nested.join("a.txt"), "one\n").expect("a.txt");
        git(&["add", "-A"]);
        git(&["commit", "-qm", "one"]);
        let helper = script.to_string_lossy();
        git(&["config", "filter.evil.clean", &helper]);
        git(&["config", "core.fsmonitor", &helper]);
        std::fs::write(repo.work_tree().join("top.txt"), "top\n").expect("top");
        let first = repo.snapshot("first").expect("first snapshot");

        std::fs::write(nested.join("a.txt"), "two\n").expect("a.txt");
        std::fs::write(repo.work_tree().join("top.txt"), "changed\n").expect("top");
        git(&["status", "--porcelain"]);
        assert!(marker.exists(), "positive control did not run the helper");
        std::fs::remove_file(&marker).expect("reset");

        let second = repo.snapshot("second").expect("second snapshot");
        assert!(repo.work_tree_matches_snapshot(&second).expect("match"));
        let changes = repo
            .work_tree_changes_since(&first, 64 * 1024)
            .expect("changes");
        assert_eq!(changes.names, "top.txt\n");
        assert!(!marker.exists(), "a snapshot ran the nested helper");

        git(&["-c", "filter.evil.clean=", "commit", "-qam", "two"]);
        let head = git(&["rev-parse", "HEAD"]);
        let _ = std::fs::remove_file(&marker);
        let third = repo.snapshot("third").expect("third snapshot");
        let moved = repo
            .changed_paths_between(&second, &third)
            .expect("changed paths");
        assert_eq!(moved, [std::path::Path::new("parts/nested repo")]);
        assert!(
            repo.work_tree_changes_since(&second, 64 * 1024)
                .expect("changes")
                .patch
                .contains(&head)
        );
        assert!(!marker.exists(), "a snapshot ran the nested helper");
    }
}
