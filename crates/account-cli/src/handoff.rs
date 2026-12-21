use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use codewhale_dependencies::{Git, run_bounded_git_with_timeout};
use codewhale_runtime::hashing::sha256_hex;
use codewhale_secrets::account::AccountSessionSnapshot;
use serde_json::{Value, json};

use super::{
    CloudClient, CloudTransport, HttpMethod, expect_json, json_body, region::refuse_us_offer,
    same_account_session, validate_resource_id,
};

const PLACEMENTS: &str = "/api/placements";
const MAX_PATCH_BYTES: usize = 48 * 1024;
const LOG_INTERVAL: Duration = Duration::from_millis(3500);

#[derive(Debug, Args)]
pub(crate) struct HandoffArgs {
    #[command(subcommand)]
    command: HandoffCommand,
}

#[derive(Debug, Subcommand)]
enum HandoffCommand {
    #[command(about = "List saved cloud environments and their repositories")]
    Environments,
    #[command(about = "Quote and send a task from the current Git workspace")]
    Start(StartArgs),
    #[command(
        visible_alias = "list",
        about = "Check the latest handoff for one or more known thread IDs"
    )]
    Status {
        #[arg(required = true)]
        thread_ids: Vec<String>,
    },
    #[command(about = "Read the retained result; --follow waits for updates")]
    Logs {
        thread_id: String,
        #[arg(long)]
        follow: bool,
    },
    #[command(about = "Reattach to a handoff and follow its status and result")]
    Resume { thread_id: String },
    #[command(about = "Save a verified patch without applying it or overwriting a file")]
    Export {
        thread_id: String,
        #[arg(long)]
        output: PathBuf,
    },
    #[command(about = "Stop the current cloud handoff for a thread")]
    Stop { thread_id: String },
    #[command(about = "Set, move, or clear a cloud Rust setup preference")]
    Preferences {
        #[command(subcommand)]
        command: PreferenceCommand,
    },
}

#[derive(Debug, Args)]
struct StartArgs {
    #[arg(help = "Stable local thread ID to use for status, logs, and export")]
    thread_id: String,
    task: String,
    #[arg(
        long,
        required_unless_present = "snapshot",
        conflicts_with = "snapshot"
    )]
    environment: Option<String>,
    #[arg(
        long,
        help = "Send an unborn Git branch's staged text files as a first snapshot"
    )]
    snapshot: bool,
    #[arg(long)]
    provider: String,
    #[arg(long)]
    model: String,
    #[arg(long)]
    provider_id: Option<String>,
    #[arg(
        long,
        help = "Reuse this key with the same input if the start reply is lost"
    )]
    operation_key: String,
    #[arg(long, help = "Allow cloud compute in the EU or UK")]
    confirm: bool,
    #[arg(long, help = "Allow a new computer to start and consume cloud time")]
    allow_allocation: bool,
    #[arg(
        long,
        help = "Approve sending local tracked edits or staged snapshot files"
    )]
    include_edits: bool,
}

#[derive(Debug, Subcommand)]
enum PreferenceCommand {
    #[command(about = "Set a Rust channel for the account or one GitHub repository")]
    Set {
        channel: String,
        #[arg(long, value_name = "OWNER/REPO")]
        project: Option<String>,
    },
    #[command(about = "Clear the account or repository Rust preference")]
    Clear {
        #[arg(long, value_name = "OWNER/REPO")]
        project: Option<String>,
    },
    #[command(about = "Move the account-wide Rust preference to one repository")]
    MoveToProject { project: String },
}

pub(crate) fn run<T: CloudTransport>(
    args: HandoffArgs,
    client: &CloudClient<'_, T>,
    out: &mut impl Write,
    sleeper: &mut dyn FnMut(Duration),
) -> Result<()> {
    let mut account = HandoffAccount {
        client,
        snapshot: client.account_store.snapshot()?,
        follow: false,
    };
    match args.command {
        HandoffCommand::Environments => {
            let reply = account.get("/api/environments")?;
            let environments = reply["environments"]
                .as_array()
                .context("The service did not return an environment list")?;
            output(
                out,
                &json!({
                    "placement": reply["placement"],
                    "environments": environments.iter().map(|env| json!({
                        "id": env["id"], "label": env["label"], "repositories": env["repositories"],
                    })).collect::<Vec<_>>(),
                }),
            )
        }
        HandoffCommand::Start(args) => {
            let workspace = std::env::current_dir()?;
            output(out, &start(&mut account, &workspace, args)?)
        }
        HandoffCommand::Status { thread_ids } => {
            for id in &thread_ids {
                validate_id(id, "thread ID")?;
            }
            for id in thread_ids {
                let placement = account.placement(&id)?;
                output(out, &json!({ "thread_id": id, "placement": placement }))?;
            }
            Ok(())
        }
        HandoffCommand::Logs { thread_id, follow } => {
            logs(&mut account, &thread_id, follow, out, sleeper)
        }
        HandoffCommand::Resume { thread_id } => logs(&mut account, &thread_id, true, out, sleeper),
        HandoffCommand::Stop { thread_id } => {
            let placement = account.placement(&thread_id)?;
            let id = placement["id"]
                .as_str()
                .context("No cloud handoff for this thread")?;
            let reply = account.post(
                PLACEMENTS,
                json!({ "thread_id": thread_id, "handoff_id": id, "to": { "kind": "this-mac" } }),
                202,
                None,
            )?;
            ensure!(
                reply["placement"]["id"] == id,
                "The service returned a different handoff"
            );
            output(out, &reply)
        }
        HandoffCommand::Export {
            thread_id,
            output: path,
        } => {
            let workspace = std::env::current_dir()?;
            export(&mut account, &workspace, &thread_id, &path)?;
            writeln!(
                out,
                "Saved a verified cloud patch; local edits were not changed."
            )?;
            Ok(())
        }
        HandoffCommand::Preferences { command } => {
            let (channel, project, move_to_project) = match command {
                PreferenceCommand::Set { channel, project } => (Some(channel), project, false),
                PreferenceCommand::Clear { project } => (None, project, false),
                PreferenceCommand::MoveToProject { project } => (None, Some(project), true),
            };
            if let Some(project) = &project {
                ensure!(
                    valid_repo(project),
                    "Specify a GitHub repository as OWNER/REPO"
                );
            }
            let scope = if project.is_some() {
                "project"
            } else {
                "account"
            };
            let mut body = json!({ "scope": scope, "channel": channel });
            if let Some(project) = project {
                body["project"] = json!(project);
            }
            if move_to_project {
                body["move_to_project"] = json!(true);
            }
            let reply = account.post("/api/placements/preferences", body, 200, None)?;
            ensure!(
                reply["saved"] == true,
                "The service did not confirm the preference"
            );
            output(out, &reply)
        }
    }
}

struct HandoffAccount<'a, 'b, T: CloudTransport> {
    client: &'a CloudClient<'b, T>,
    snapshot: AccountSessionSnapshot,
    follow: bool,
}

impl<T: CloudTransport> HandoffAccount<'_, '_, T> {
    fn request(
        &mut self,
        method: HttpMethod,
        path: &str,
        body: Option<Value>,
        status: u16,
        key: Option<&str>,
    ) -> Result<Value> {
        let snapshot = self
            .client
            .account_store
            .with_transaction(|transaction| -> Result<_> {
                if transaction.matches(&self.snapshot) {
                    return Ok(self.snapshot.clone());
                }
                ensure!(
                    self.follow,
                    "The signed-in account changed; run the command again"
                );
                let current = transaction.snapshot();
                let original = self.snapshot.load()?;
                let latest = current.load()?;
                ensure!(
                    original.zip(latest).is_some_and(|(original, latest)| {
                        same_account_session(&original.bundle, &latest.bundle)
                    }),
                    "The signed-in account changed; run the command again"
                );
                current.device_access()?;
                Ok(current)
            })?;
        let (response, snapshot) = self.client.execute_from_snapshot_with_key(
            method,
            path,
            body.map(|body| json_body(&body)).transpose()?,
            snapshot,
            key,
            self.follow,
        )?;
        self.snapshot = snapshot;
        expect_json(response, &[status])
    }

    fn get(&mut self, path: &str) -> Result<Value> {
        self.request(HttpMethod::Get, path, None, 200, None)
    }

    fn post(&mut self, path: &str, body: Value, status: u16, key: Option<&str>) -> Result<Value> {
        self.request(HttpMethod::Post, path, Some(body), status, key)
    }

    fn placement(&mut self, thread_id: &str) -> Result<Value> {
        validate_id(thread_id, "thread ID")?;
        let reply = self.get(&format!("{PLACEMENTS}?thread_id={thread_id}"))?;
        let placement = reply
            .get("placement")
            .context("The service did not return a placement")?;
        if !placement.is_null() {
            placement_id(placement)?;
        }
        Ok(placement.clone())
    }
}

fn placement_id(placement: &Value) -> Result<&str> {
    let id = placement["id"]
        .as_str()
        .context("The service did not return a handoff ID")?;
    validate_id(id, "handoff ID")?;
    Ok(id)
}

fn validate_id(id: &str, what: &str) -> Result<()> {
    ensure!(
        id.len() <= 160
            && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-')),
        "Invalid {what}: use up to 160 letters, digits, dots, underscores, colons, or dashes, starting with a letter or digit"
    );
    Ok(())
}

fn start<T: CloudTransport>(
    account: &mut HandoffAccount<'_, '_, T>,
    workspace: &Path,
    args: StartArgs,
) -> Result<Value> {
    validate_id(&args.thread_id, "thread ID")?;
    validate_id(&args.operation_key, "operation key")?;
    validate_id(&args.provider, "model provider")?;
    if let Some(provider_id) = &args.provider_id {
        validate_id(provider_id, "model provider ID")?;
    }
    ensure!(
        !args.model.trim().is_empty() && args.model.encode_utf16().count() <= 200,
        "Select a model of at most 200 characters"
    );
    ensure!(
        !args.task.trim().is_empty() && args.task.len() <= 16_384,
        "Provide a task of at most 16 KiB"
    );
    ensure!(
        args.confirm,
        "Review the task and pass --confirm to allow EU or UK cloud compute"
    );
    if args.snapshot {
        ensure!(
            args.include_edits && args.allow_allocation,
            "A first snapshot requires --include-edits and --allow-allocation"
        );
    }
    if let Some(env) = &args.environment {
        validate_id(env, "environment ID")?;
    }
    let source = WorkspaceSource::read(workspace, args.snapshot)?;
    ensure!(
        source.patch.is_empty() || args.include_edits,
        "Review the tracked Git diff and pass --include-edits to send it"
    );
    refuse_us_offer(
        &account.get("/api/computers")?,
        "Workspace handoff",
        &format!("codewhale account handoff status {}", args.thread_id),
    )?;
    let to = match args.environment {
        Some(id) => json!({ "kind": "cloud", "environment_id": id }),
        None => json!({ "kind": "cloud" }),
    };
    let quote = account.post(
        "/api/placements/quote",
        json!({ "thread_id": args.thread_id, "to": to, "source": source.revision }),
        200,
        None,
    )?;
    ensure!(
        quote["cost"] != "none_left",
        "No cloud time is available for this handoff"
    );
    ensure!(
        quote["cost"] == "computer_time",
        "The service did not return a supported cloud quote"
    );
    ensure!(
        quote["requires_allocation"] == false || args.allow_allocation,
        "A new cloud computer is needed; pass --allow-allocation to approve using cloud time"
    );
    let digest = source.digest();
    let reply = account.post(
        PLACEMENTS,
        json!({
            "thread_id": args.thread_id, "to": to, "source": source.revision, "task": args.task,
            "unsaved": { "patch": source.patch, "sha256": digest, "consent": args.include_edits },
            "authorization": { "eu_compute": true, "allocate": args.allow_allocation },
            "route": { "model": args.model, "provider": args.provider, "provider_id": args.provider_id },
        }),
        202,
        Some(&args.operation_key),
    ).context("Check handoff status before retrying an unconfirmed start with the same operation key")?;
    placement_id(&reply["placement"])?;
    Ok(reply)
}

#[derive(PartialEq, Eq)]
struct WorkspaceSource {
    revision: Value,
    patch: String,
}

impl WorkspaceSource {
    fn read(workspace: &Path, snapshot: bool) -> Result<Self> {
        let first = Self::capture(workspace, snapshot)?;
        ensure!(
            first == Self::capture(workspace, snapshot)?,
            "The Git workspace changed while reading it; review and try again"
        );
        Ok(first)
    }

    fn capture(workspace: &Path, snapshot: bool) -> Result<Self> {
        let root = PathBuf::from(
            git_text(workspace, &["rev-parse", "--show-toplevel"])?.trim_end_matches(['\r', '\n']),
        );
        let head = git_text(&root, &["symbolic-ref", "--quiet", "HEAD"])?;
        let head = head.trim_end_matches(['\r', '\n']);
        let branch = head
            .strip_prefix("refs/heads/")
            .context("Check out a named Git branch")?;
        ensure!(
            branch.len() <= 200
                && branch
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                && !branch.contains("..")
                && branch
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-')),
            "The current Git branch is not supported for cloud handoff"
        );
        let mut diff = vec![
            "diff",
            "--unified=3",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        diff.extend(Git::REVIEW_DIFF_ARGS);
        let revision = if snapshot {
            let present = git_output(&root, &["show-ref", "--verify", "--quiet", head])?;
            ensure!(
                present.status.code() == Some(1),
                "--snapshot requires an unborn Git branch"
            );
            let entries = git_text(&root, &["ls-files", "--stage", "-z"])?;
            ensure!(
                entries.split_terminator('\0').all(|entry| {
                    entry.split_once('\t').is_some_and(|(index, _)| {
                        (index.starts_with("100644 ") || index.starts_with("100755 "))
                            && index.ends_with(" 0")
                    })
                }),
                "First snapshots support only regular staged files"
            );
            diff.push("--cached");
            json!({ "kind": "snapshot", "branch": branch })
        } else {
            let remote = git_text(&root, &["config", "--local", "--get", "remote.origin.url"])
                .context("Connect the checkout's origin to a GitHub repository")?;
            let repository = github_origin(&remote)
                .context("The Git origin is not a supported GitHub repository")?;
            let commit = git_text(&root, &["rev-parse", "--verify", "HEAD^{commit}"])
                .context("A committed revision is required unless you use --snapshot")?;
            let commit = commit.trim_end_matches(['\r', '\n']);
            ensure!(valid_sha40(commit), "Expected a 40-digit Git commit");
            diff.extend(["--binary", commit]);
            diff.push("--");
            let patch = capture_patch(&root, &diff, false)?;
            return Ok(Self {
                revision: json!({ "repository": repository, "branch": branch, "commit_sha": commit }),
                patch,
            });
        };
        diff.push("--");
        let patch = capture_patch(&root, &diff, true)?;
        Ok(Self { revision, patch })
    }

    fn digest(&self) -> String {
        if self.patch.is_empty() {
            String::new()
        } else {
            sha256_hex(self.patch.as_bytes())
        }
    }
}

fn git_output(root: &Path, args: &[&str]) -> Result<std::process::Output> {
    let mut command = if args[0] == "diff" {
        Git::review_command(root)?
    } else {
        Git::review_base(root)?
    };
    command.args(args);
    run_bounded_git_with_timeout(&mut command, args[0], Duration::from_secs(15))
        .with_context(|| format!("Could not run git {}", args[0]))
}

fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    let output = git_output(root, args)?;
    ensure!(
        output.status.success(),
        "git {} failed; use a Git checkout on a named branch",
        args[0]
    );
    String::from_utf8(output.stdout).context("Git returned non-UTF-8 workspace data")
}

fn capture_patch(root: &Path, args: &[&str], snapshot: bool) -> Result<String> {
    let patch = git_text(root, args)?;
    ensure!(
        patch.len() <= MAX_PATCH_BYTES && !patch.contains('\0'),
        "Cloud handoffs support Git patches up to 48 KiB without NUL bytes"
    );
    ensure!(
        !snapshot
            || !patch
                .lines()
                .any(|line| line.starts_with("Binary files ") && line.ends_with(" differ")),
        "First snapshots support staged text files only"
    );
    if !patch.is_empty() {
        let mut paths_args = vec!["diff", "--name-only", "-z", "--no-renames"];
        paths_args.extend_from_slice(&args[1..]);
        let paths = git_text(root, &paths_args)?;
        ensure!(
            !paths.is_empty() && paths.ends_with('\0'),
            "Could not identify the paths in the cloud handoff patch"
        );
        for cached in [true, false]
            .into_iter()
            .filter(|cached| *cached || !snapshot)
        {
            let mut attrs_args = vec!["check-attr", "--all", "-z"];
            if cached {
                attrs_args.push("--cached");
            }
            attrs_args.push("--");
            attrs_args.extend(paths.split_terminator('\0'));
            let attrs = git_text(root, &attrs_args)?;
            let mut fields = attrs.split_terminator('\0');
            while fields.next().is_some() {
                let attr = fields
                    .next()
                    .context("Git returned an incomplete attribute")?;
                let value = fields
                    .next()
                    .context("Git returned an incomplete attribute")?;
                ensure!(
                    attr != "filter" || !has_filter_driver(root, value)?,
                    "Cloud handoff patches cannot include paths with Git filter attributes (such as Git LFS); commit and push those changes first"
                );
            }
        }
    }
    Ok(patch)
}

fn has_filter_driver(root: &Path, value: &str) -> Result<bool> {
    if !matches!(value, "unset" | "unspecified" | "set" | "") {
        return Ok(true);
    }
    let pattern = format!(r"^filter\.{value}\.(clean|smudge|process|required)$");
    let output = git_output(root, &["config", "--name-only", "--get-regexp", &pattern])?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) if output.stdout.is_empty() && output.stderr.is_empty() => Ok(false),
        _ => bail!("Could not verify the cloud handoff's Git filter configuration"),
    }
}

fn github_origin(remote: &str) -> Option<&str> {
    let remote = remote.trim_end_matches(['\r', '\n']);
    let repo = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .into_iter()
    .find_map(|prefix| remote.strip_prefix(prefix))?;
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    valid_repo(repo).then_some(repo)
}

fn valid_repo(repo: &str) -> bool {
    repo.split_once('/').is_some_and(|(owner, repo)| {
        let slug = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-');
        owner.len() <= 100
            && owner
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && owner.bytes().all(slug)
            && !repo.is_empty()
            && repo.len() <= 100
            && !matches!(repo, "." | "..")
            && repo.bytes().all(|b| slug(b) || b == b'_')
    })
}

fn valid_sha40(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn export<T: CloudTransport>(
    account: &mut HandoffAccount<'_, '_, T>,
    workspace: &Path,
    thread_id: &str,
    path: &Path,
) -> Result<()> {
    let placement = account.placement(thread_id)?;
    ensure!(!placement.is_null(), "No cloud handoff for this thread");
    ensure!(
        placement["execution"]["snapshot"] != true,
        "First snapshots do not support patch export"
    );
    let source = WorkspaceSource::read(workspace, false)?;
    let base = &source.revision["commit_sha"];
    let reply = account.post(
        "/api/placements/export",
        json!({ "thread_id": thread_id, "expected_base": base, "expected_edits": source.digest() }),
        200,
        None,
    )?;
    let patch = reply["patch"]
        .as_str()
        .context("The service did not return a patch")?;
    ensure!(
        &reply["baseSha"] == base
            && patch.len() <= MAX_PATCH_BYTES
            && !patch.contains('\0')
            && reply["sha256"] == sha256_hex(patch.as_bytes()),
        "The cloud patch did not match its expected base or checksum"
    );
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .context("Could not create a temporary patch file")?;
    file.write_all(patch.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .context("Could not save the patch without overwriting a file")?;
    Ok(())
}

fn logs<T: CloudTransport>(
    account: &mut HandoffAccount<'_, '_, T>,
    thread_id: &str,
    follow: bool,
    out: &mut impl Write,
    sleeper: &mut dyn FnMut(Duration),
) -> Result<()> {
    account.follow = follow;
    let mut previous = Value::Null;
    let mut followed_id = None;
    loop {
        let placement = account.placement(thread_id)?;
        let id = placement_id(&placement).context("No cloud handoff for this thread")?;
        ensure!(
            followed_id.get_or_insert_with(|| id.to_owned()) == id,
            "The latest handoff changed; check its status before following it"
        );
        let execution = &placement["execution"];
        let result = execution_result(account, execution)?;
        let finished = result["turns"].as_array().is_some_and(|turns| {
            execution["turnId"].as_str().is_some_and(|turn_id| {
                turns.iter().any(|turn| {
                    turn["id"] == turn_id
                        && matches!(
                            turn["status"].as_str(),
                            Some("completed" | "failed" | "interrupted" | "canceled")
                        )
                })
            })
        });
        let ended = match execution["phase"].as_str() {
            Some("home" | "failed") => true,
            Some("accepted" | "starting" | "preparing" | "dispatching" | "moved" | "stopping") => {
                false
            }
            _ => bail!("The service returned an unknown handoff phase"),
        };
        let view = json!({ "thread_id": thread_id, "placement": placement, "result": result });
        if view != previous {
            output(out, &view)?;
            previous = view;
        }
        if !follow || ended || finished {
            return Ok(());
        }
        sleeper(LOG_INTERVAL);
    }
}

fn execution_result<T: CloudTransport>(
    account: &mut HandoffAccount<'_, '_, T>,
    execution: &Value,
) -> Result<Value> {
    let Some(thread) = execution["threadId"].as_str() else {
        return Ok(Value::Null);
    };
    ensure!(
        validate_resource_id(thread, "Cloud execution thread")? == thread,
        "The service returned an invalid cloud execution thread ID"
    );
    let path = format!("/v1/threads/{thread}/computer");
    let history = account.get(&path)?;
    if !history["result"].is_null() {
        return Ok(history["result"].clone());
    }
    if execution["phase"] != "moved" || execution["cloudTimeRunning"] != true {
        return Ok(Value::Null);
    }
    let computer = execution["computerId"]
        .as_str()
        .context("The service did not return the handoff computer ID")?;
    let runtime = super::computer::check_binding(&history, thread, computer)?;
    let read = account.post(
        &path,
        json!({ "operation": { "kind": "read", "request": {} } }),
        200,
        None,
    )?;
    ensure!(
        super::computer::check_binding(&read, thread, computer)? == runtime
            && read["result"]["thread"]["id"] == runtime
            && read["result"]["turns"].is_array()
            && read["result"]["items"].is_array(),
        "The computer did not confirm the original handoff's task history"
    );
    Ok(read["result"].clone())
}

fn output(out: &mut impl Write, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests;
