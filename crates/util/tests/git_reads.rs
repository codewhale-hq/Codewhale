use codewhale_util::git_metadata::{
    DiffScope, GitReadError, read_diff, read_status, recent_commits, repository_info,
};
use std::{fs, path::Path, process::Command, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(10);

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("unused"))
        .args([
            "-c",
            "user.name=Parity",
            "-c",
            "user.email=parity@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn staged_and_unstaged_diffs_never_include_the_other_side() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-b", "main"]);
    fs::write(root.join("a"), "original\n").unwrap();
    git(root, &["add", "a"]);
    git(root, &["commit", "-m", "initial"]);
    fs::write(root.join("a"), "first\n").unwrap();
    assert_eq!(
        read_diff(root, DiffScope::Unstaged, TIMEOUT).unwrap(),
        git(root, &["diff"])
    );
    git(root, &["add", "a"]);
    assert_eq!(
        read_diff(root, DiffScope::Staged, TIMEOUT).unwrap(),
        git(root, &["diff", "--cached"])
    );
    fs::write(root.join("a"), "second\n").unwrap();
    for scope in [DiffScope::Staged, DiffScope::Unstaged] {
        assert!(matches!(
            read_diff(root, scope, TIMEOUT),
            Err(GitReadError::Unsupported(_))
        ));
    }
    assert_eq!(
        read_diff(root, DiffScope::Head, TIMEOUT).unwrap(),
        git(root, &["diff", "HEAD"])
    );
}

#[test]
fn origin_rewrites_and_config_includes_require_compatibility_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-b", "main"]);
    git(root, &["remote", "add", "origin", "demo:repo"]);
    git(
        root,
        &["config", "url.https://example.invalid/.insteadOf", "demo:"],
    );
    assert!(matches!(
        repository_info(root, TIMEOUT),
        Err(GitReadError::Unsupported(_))
    ));
    git(root, &["config", "include.path", "missing"]);
    assert!(matches!(
        read_status(root, TIMEOUT),
        Err(GitReadError::Unsupported(_))
    ));
}

#[test]
fn sha256_status_history_and_patch_match_git() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "--object-format=sha256", "-b", "main"]);
    for n in 0..7 {
        fs::write(root.join("file"), format!("version {n}\n")).unwrap();
        git(root, &["add", "file"]);
        git(root, &["commit", "-m", &format!("commit {n}")]);
    }
    fs::write(root.join("file"), "last\n").unwrap();
    let status = read_status(root, TIMEOUT).unwrap();
    assert_eq!(
        status.head.id.as_deref(),
        Some(git(root, &["rev-parse", "HEAD"]).trim())
    );
    assert_eq!(
        status.porcelain(true),
        git(root, &["status", "--porcelain", "-b"])
    );
    assert_eq!(
        read_diff(root, DiffScope::Head, TIMEOUT).unwrap(),
        git(root, &["diff", "HEAD"])
    );
    let log = recent_commits(root, TIMEOUT)
        .unwrap()
        .into_iter()
        .map(|c| format!("{} {}\n", c.hash, c.subject))
        .collect::<String>();
    assert_eq!(log, git(root, &["log", "-5", "--format=%h %s"]));
}
