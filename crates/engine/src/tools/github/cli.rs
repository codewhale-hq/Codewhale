//! Command construction: every `gh` and `git` process this tool runs.
//!
//! Nothing above this file assembles an argv or resolves a binary path, so
//! "what did the tool actually shell out to" has exactly one answer.

use serde_json::Value;

use crate::tools::spec::{ToolContext, ToolError};
use codewhale_dependencies::ExternalTool;

const DEFAULT_GH: &str = "/opt/homebrew/bin/gh";
const FALLBACK_GH_PATHS: &[&str] = &[
    "/usr/bin/gh",                       // Linux system package manager
    "/usr/local/bin/gh",                 // macOS Intel Homebrew / manual install
    "/home/linuxbrew/.linuxbrew/bin/gh", // Linux Homebrew (official prefix)
    "/opt/homebrew/bin/gh",              // macOS Apple Silicon Homebrew
];

const GH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

fn gh_bin() -> String {
    if let Ok(bin) = std::env::var("CODEWHALE_GH_BIN").or_else(|_| std::env::var("DEEPSEEK_GH_BIN"))
    {
        return bin;
    }
    for path in FALLBACK_GH_PATHS {
        if std::path::Path::new(path).is_file() {
            return path.to_string();
        }
    }
    DEFAULT_GH.to_string()
}

pub(super) async fn run_gh_text(context: &ToolContext, args: &[&str]) -> Result<String, ToolError> {
    let mut command = tokio::process::Command::new(gh_bin());
    codewhale_util::utils::suppress_tokio_console_window(&mut command);
    command
        .args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(&context.workspace);
    let cancel = context.cancel_token.clone().unwrap_or_default();
    let stop = async {
        tokio::select! {
            () = tokio::time::sleep(GH_TIMEOUT) => {}
            () = cancel.cancelled() => {}
        }
    };
    let run = codewhale_runtime::process_tree::contained_output_until(&mut command, stop)
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ToolError::not_available("gh CLI not found; install it or set DEEPSEEK_GH_BIN")
            } else {
                ToolError::execution_failed(format!("failed to run gh: {e}"))
            }
        })?;
    if run.stopped {
        return Err(if cancel.is_cancelled() {
            ToolError::cancelled("gh cancelled")
        } else {
            ToolError::execution_failed(format!(
                "gh {} timed out after {}s",
                args.join(" "),
                GH_TIMEOUT.as_secs()
            ))
        });
    }
    let out = run.output;
    if !out.status.success() {
        return Err(ToolError::execution_failed(format!(
            "gh {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub(super) async fn run_gh_json(context: &ToolContext, args: &[&str]) -> Result<Value, ToolError> {
    let text = run_gh_text(context, args).await?;
    serde_json::from_str(&text).map_err(|e| ToolError::execution_failed(e.to_string()))
}

pub(super) fn ensure_github_repo(context: &ToolContext) -> Result<(), ToolError> {
    let out = codewhale_dependencies::Git::output(
        &["rev-parse", "--is-inside-work-tree"],
        &context.workspace,
    )
    .map_err(|e| ToolError::execution_failed(format!("failed to run git: {e}")))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(ToolError::not_available(
            "current workspace is not a git repository",
        ))
    }
}

pub(super) fn git_status_porcelain(context: &ToolContext) -> Result<String, ToolError> {
    let out = codewhale_dependencies::Git::status_command(&context.workspace)
        .map_err(|e| ToolError::execution_failed(format!("failed to prepare git status: {e}")))?
        .arg("--porcelain")
        .output()
        .map_err(|e| ToolError::execution_failed(format!("failed to run git status: {e}")))?;
    if !out.status.success() {
        return Err(ToolError::execution_failed(format!(
            "git status failed ({}); cannot verify that the worktree is clean",
            out.status
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// One captured Core repo selection, reused for every step (including comment-before-close).
pub(super) struct HostTarget {
    repo: String,
    host: String,
}
pub(super) async fn host_target(
    context: &ToolContext,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<HostTarget, ToolError> {
    let override_repo = std::env::var("GH_REPO")
        .ok()
        .filter(|value| !value.is_empty());
    let (host, repo) = if let Some(repo) = override_repo {
        let parts = repo.split('/').collect::<Vec<_>>();
        match parts.as_slice() {
            [owner, name] => (
                std::env::var("GH_HOST").unwrap_or_else(|_| "github.com".into()),
                format!("{owner}/{name}"),
            ),
            [host, owner, name] => (host.to_string(), format!("{owner}/{name}")),
            _ => {
                return Err(ToolError::invalid_input(
                    "GitHub repository override is invalid",
                ));
            }
        }
    } else {
        let remote = host_git(context, &["remote", "get-url", "origin"], cancel).await?;
        let remote = remote.trim();
        let parsed = if remote.contains("://") {
            url::Url::parse(remote)
        } else if let Some((host, path)) = remote.split_once(':') {
            url::Url::parse(&format!("ssh://{host}/{path}"))
        } else {
            return Err(ToolError::not_available(
                "GitHub requires a network origin repository",
            ));
        };
        let url = parsed.map_err(|_| ToolError::invalid_input("GitHub origin is invalid"))?;
        if !matches!(url.scheme(), "https" | "http" | "ssh")
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(ToolError::invalid_input("GitHub origin is invalid"));
        }
        let host = std::env::var("GH_HOST")
            .ok()
            .filter(|host| !host.is_empty())
            .or_else(|| url.host_str().map(str::to_string))
            .ok_or_else(|| ToolError::invalid_input("GitHub origin host missing"))?;
        (
            host,
            url.path()
                .trim_matches('/')
                .trim_end_matches(".git")
                .to_string(),
        )
    };
    if host.is_empty()
        || host
            .chars()
            .any(|c| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-'))
        || repo.split('/').count() != 2
        || repo.split('/').any(|part| {
            part.is_empty()
                || part
                    .chars()
                    .any(|c| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '_' | '-'))
        })
    {
        return Err(ToolError::invalid_input(
            "GitHub repository selection is invalid",
        ));
    }
    Ok(HostTarget {
        repo: format!("{host}/{repo}"),
        host,
    })
}
pub(super) async fn host_gh(
    context: &ToolContext,
    target: &HostTarget,
    args: &[&str],
    input: Option<&[u8]>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<String, ToolError> {
    use codewhale_net::network_policy::Decision;
    if context
        .tool_authority
        .as_ref()
        .is_some_and(|authority| authority.network_access == Some(false))
    {
        return Err(ToolError::permission_denied(
            "GitHub network access exceeds the current authority",
        ));
    }
    if context
        .network_policy
        .as_ref()
        .is_some_and(|policy| policy.evaluate(&target.host, "github") != Decision::Allow)
    {
        return Err(ToolError::permission_denied(
            "GitHub access is blocked or awaiting network approval",
        ));
    }
    let mut command = if let Ok(binary) =
        std::env::var("CODEWHALE_GH_BIN").or_else(|_| std::env::var("DEEPSEEK_GH_BIN"))
    {
        tokio::process::Command::new(binary)
    } else {
        codewhale_dependencies::Gh::tokio_command()
            .ok_or_else(|| ToolError::not_available("gh CLI is unavailable"))?
    };
    codewhale_util::utils::suppress_tokio_console_window(&mut command);
    command
        .args(args)
        .args(["--repo", &target.repo])
        .env("GH_HOST", &target.host)
        .env_remove("GH_REPO")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(&context.workspace);
    host_output(&mut command, input.unwrap_or_default(), cancel, "GitHub").await
}
pub(super) async fn host_git(
    context: &ToolContext,
    args: &[&str],
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<String, ToolError> {
    let mut command = codewhale_dependencies::Git::tokio_command()
        .ok_or_else(|| ToolError::not_available("git is unavailable"))?;
    command.args(args).current_dir(&context.workspace);
    host_output(&mut command, &[], cancel, "Git repository inspection").await
}
pub(super) async fn host_git_status(
    context: &ToolContext,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<String, ToolError> {
    let command = codewhale_dependencies::Git::status_command(&context.workspace)
        .map_err(|error| ToolError::not_available(format!("git is unavailable: {error}")))?;
    let mut command = tokio::process::Command::from(command);
    command.arg("--porcelain=v1");
    host_output(&mut command, &[], cancel, "Git repository inspection").await
}
async fn host_output(
    command: &mut tokio::process::Command,
    input: &[u8],
    cancel: &tokio_util::sync::CancellationToken,
    label: &str,
) -> Result<String, ToolError> {
    if cancel.is_cancelled() {
        return Err(ToolError::not_available("GitHub operation cancelled"));
    }
    let output = codewhale_runtime::process_tree::contained_output_with_input_bounded(
        command,
        input.to_vec(),
        1024 * 1024,
        64 * 1024,
        cancel.cancelled(),
    )
    .await
    .map_err(|_| {
        ToolError::execution_failed(format!(
            "{label} process failed or exceeded its output bound"
        ))
    })?;
    if output.stopped {
        return Err(ToolError::cancelled("GitHub operation cancelled"));
    }
    if !output.output.status.success() {
        return Err(ToolError::execution_failed(format!(
            "{label} process failed; private command arguments and diagnostics were withheld"
        )));
    }
    String::from_utf8(output.output.stdout)
        .map_err(|_| ToolError::execution_failed(format!("{label} output was not UTF-8")))
}

const BRANCH_PULL_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BranchPullRequestLookup {
    Found(crate::runtime_threads::ThreadPullRequestRef),
    None,
    Unavailable,
    Skipped,
}

impl BranchPullRequestLookup {
    pub(crate) const fn as_str(&self) -> &'static str {
        match self {
            Self::Found(_) => "found",
            Self::None => "none",
            Self::Unavailable => "unavailable",
            Self::Skipped => "skipped",
        }
    }
}

pub(crate) fn github_repository_from_remote(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let path = if let Some(rest) = remote.strip_prefix("git@github.com:") {
        rest.to_string()
    } else {
        let url = url::Url::parse(remote).ok()?;
        if !matches!(url.scheme(), "https" | "ssh")
            || !url
                .host_str()
                .is_some_and(|host| host.eq_ignore_ascii_case("github.com"))
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        url.path().to_string()
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts = path.split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        [owner, name]
            if !owner.is_empty()
                && !name.is_empty()
                && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) =>
        {
            Some(format!("{owner}/{name}"))
        }
        _ => None,
    }
}

pub(crate) fn branch_pull_request_skipped(
    branch: &str,
    parent_branch: Option<&str>,
    default_branch: Option<&str>,
) -> bool {
    branch.is_empty()
        || branch == "HEAD"
        || branch.starts_with('-')
        || matches!(branch, "main" | "master")
        || parent_branch == Some(branch)
        || default_branch == Some(branch)
}

pub(crate) fn parse_branch_pull_request(
    text: &str,
    repository: &str,
) -> anyhow::Result<Option<crate::runtime_threads::ThreadPullRequestRef>> {
    use crate::runtime_threads::{ThreadPullRequestRef, ThreadPullRequestState};
    let rows: Vec<Value> = serde_json::from_str(text)?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let number = row
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("gh pull request number is missing"))?;
    let url = row
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("gh pull request url is missing"))?;
    let draft = row.get("isDraft").and_then(Value::as_bool).unwrap_or(false);
    let state = match row.get("state").and_then(Value::as_str) {
        Some(state) if state.eq_ignore_ascii_case("open") && draft => ThreadPullRequestState::Draft,
        Some(state) if state.eq_ignore_ascii_case("open") => ThreadPullRequestState::Open,
        Some(state) if state.eq_ignore_ascii_case("merged") => ThreadPullRequestState::Merged,
        Some(state) if state.eq_ignore_ascii_case("closed") => ThreadPullRequestState::Closed,
        _ => anyhow::bail!("gh pull request state is unknown"),
    };
    ThreadPullRequestRef::from_github_url(
        url,
        Some(repository),
        Some(number),
        state,
        row.get("headRefOid").and_then(Value::as_str),
    )
    .map(Some)
}

async fn bounded_git_line(workspace: &std::path::Path, args: &[&str]) -> Option<String> {
    let mut command = codewhale_dependencies::Git::tokio_command()?;
    command.args(args).current_dir(workspace);
    let cancel = tokio_util::sync::CancellationToken::new();
    let timer = cancel.clone();
    let guard = tokio::spawn(async move {
        tokio::time::sleep(BRANCH_PULL_REQUEST_TIMEOUT).await;
        timer.cancel();
    });
    let output = host_output(&mut command, &[], &cancel, "Git repository inspection").await;
    guard.abort();
    output
        .ok()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
}

pub(crate) async fn lookup_branch_pull_request(
    workspace: &std::path::Path,
    parent_workspace: &std::path::Path,
    network_policy: Option<&codewhale_net::network_policy::NetworkPolicyDecider>,
) -> BranchPullRequestLookup {
    use codewhale_net::network_policy::Decision;
    let Some(branch) = bounded_git_line(workspace, &["rev-parse", "--abbrev-ref", "HEAD"]).await
    else {
        return BranchPullRequestLookup::Skipped;
    };
    let parent_branch =
        bounded_git_line(parent_workspace, &["rev-parse", "--abbrev-ref", "HEAD"]).await;
    let default_branch = bounded_git_line(
        workspace,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .await
    .map(|name| name.trim_start_matches("origin/").to_string());
    if branch_pull_request_skipped(&branch, parent_branch.as_deref(), default_branch.as_deref()) {
        return BranchPullRequestLookup::Skipped;
    }
    let Some(repository) = bounded_git_line(workspace, &["remote", "get-url", "origin"])
        .await
        .as_deref()
        .and_then(github_repository_from_remote)
    else {
        return BranchPullRequestLookup::Skipped;
    };
    if network_policy
        .is_some_and(|policy| policy.evaluate("github.com", "github") != Decision::Allow)
    {
        return BranchPullRequestLookup::Unavailable;
    }
    let mut command = if let Ok(binary) =
        std::env::var("CODEWHALE_GH_BIN").or_else(|_| std::env::var("DEEPSEEK_GH_BIN"))
    {
        tokio::process::Command::new(binary)
    } else {
        match codewhale_dependencies::Gh::tokio_command() {
            Some(command) => command,
            None => return BranchPullRequestLookup::Unavailable,
        }
    };
    codewhale_util::utils::suppress_tokio_console_window(&mut command);
    command
        .args([
            "pr",
            "list",
            "--head",
            &branch,
            "--state",
            "all",
            "--limit",
            "1",
            "--json",
            "number,url,state,isDraft,headRefOid",
            "--repo",
            &format!("github.com/{repository}"),
        ])
        .env("GH_HOST", "github.com")
        .env_remove("GH_REPO")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(workspace);
    let cancel = tokio_util::sync::CancellationToken::new();
    let timer = cancel.clone();
    let guard = tokio::spawn(async move {
        tokio::time::sleep(BRANCH_PULL_REQUEST_TIMEOUT).await;
        timer.cancel();
    });
    let output = host_output(&mut command, &[], &cancel, "GitHub").await;
    guard.abort();
    match output
        .ok()
        .map(|text| parse_branch_pull_request(&text, &repository))
    {
        Some(Ok(Some(pull_request))) => BranchPullRequestLookup::Found(pull_request),
        Some(Ok(None)) => BranchPullRequestLookup::None,
        _ => BranchPullRequestLookup::Unavailable,
    }
}

#[cfg(test)]
mod branch_pull_request_tests {
    use super::*;
    use crate::runtime_threads::ThreadPullRequestState;

    #[test]
    fn github_remote_forms_resolve_to_one_repository() {
        for remote in [
            "git@github.com:octo/widgets.git",
            "https://github.com/octo/widgets",
            "https://github.com/octo/widgets.git",
            "ssh://git@github.com/octo/widgets.git",
        ] {
            assert_eq!(
                github_repository_from_remote(remote).as_deref(),
                Some("octo/widgets"),
                "{remote}"
            );
        }
        for remote in [
            "https://gitlab.com/octo/widgets.git",
            "https://github.com/octo",
            "https://user:secret@github.com/octo/widgets.git",
            "file:///tmp/widgets",
            "https://github.com/octo/widgets/extra",
        ] {
            assert_eq!(github_repository_from_remote(remote), None, "{remote}");
        }
    }

    #[test]
    fn branch_skip_rules_refuse_default_and_parent_branches() {
        assert!(branch_pull_request_skipped("main", None, None));
        assert!(branch_pull_request_skipped("master", None, None));
        assert!(branch_pull_request_skipped("HEAD", None, None));
        assert!(branch_pull_request_skipped("trunk", None, Some("trunk")));
        assert!(branch_pull_request_skipped(
            "feature/x",
            Some("feature/x"),
            Some("main")
        ));
        assert!(!branch_pull_request_skipped(
            "codewhale/child-1",
            Some("feature/x"),
            Some("main")
        ));
    }

    #[test]
    fn gh_pull_request_json_maps_state_and_validates_identity() {
        let sha = "a".repeat(40);
        let open = format!(
            r#"[{{"number":43,"url":"https://github.com/octo/widgets/pull/43","state":"OPEN","isDraft":true,"headRefOid":"{sha}"}}]"#
        );
        let parsed = parse_branch_pull_request(&open, "octo/widgets")
            .unwrap()
            .unwrap();
        assert_eq!(parsed.number, 43);
        assert_eq!(parsed.repository, "octo/widgets");
        assert_eq!(parsed.url, "https://github.com/octo/widgets/pull/43");
        assert_eq!(parsed.state, ThreadPullRequestState::Draft);
        assert_eq!(parsed.head_sha.as_deref(), Some(sha.as_str()));
        for (state, draft, expected) in [
            ("OPEN", false, ThreadPullRequestState::Open),
            ("MERGED", false, ThreadPullRequestState::Merged),
            ("CLOSED", false, ThreadPullRequestState::Closed),
        ] {
            let text = format!(
                r#"[{{"number":7,"url":"https://github.com/octo/widgets/pull/7","state":"{state}","isDraft":{draft}}}]"#
            );
            assert_eq!(
                parse_branch_pull_request(&text, "octo/widgets")
                    .unwrap()
                    .unwrap()
                    .state,
                expected
            );
        }
        assert_eq!(
            parse_branch_pull_request("[]", "octo/widgets").unwrap(),
            None
        );
        let foreign = r#"[{"number":7,"url":"https://github.com/other/repo/pull/7","state":"OPEN","isDraft":false}]"#;
        assert!(parse_branch_pull_request(foreign, "octo/widgets").is_err());
        let mismatched = r#"[{"number":8,"url":"https://github.com/octo/widgets/pull/7","state":"OPEN","isDraft":false}]"#;
        assert!(parse_branch_pull_request(mismatched, "octo/widgets").is_err());
        assert!(parse_branch_pull_request("not json", "octo/widgets").is_err());
    }
}

#[cfg(all(test, unix))]
mod host_tests {
    use super::*;
    #[tokio::test(flavor = "current_thread")]
    async fn bounded_github_output_refuses_oversize_and_cancelled_children() {
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", "head -c 1048584 /dev/zero"]);
        let error = host_output(
            &mut command,
            &[],
            &tokio_util::sync::CancellationToken::new(),
            "GitHub",
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("bound"));
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", "sleep 30"]);
        let cancel = tokio_util::sync::CancellationToken::new();
        let stop = cancel.clone();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            stop.cancel();
            done_tx.send(()).unwrap();
        });
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            host_output(&mut command, &[], &cancel, "GitHub"),
        )
        .await
        .unwrap();
        assert!(result.unwrap_err().to_string().contains("cancelled"));
        done_rx.await.unwrap();
    }
}
