use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, bail, ensure};
use codewhale_lane::control::sanitize_line;
use codewhale_protocol::fleet::{
    FleetHostSpec, FleetRunStatus, FleetRuntimeTarget, FleetTaskResult,
};
use codewhale_util::files::{
    WorkspaceFile, path_is_confined, read_confined_dir, workspace_is_user_home,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::ledger::{FleetLedger, FleetTaskLedgerStatus};

pub mod history;

const PLAN: &str = "fleet.build.json";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    base: Option<String>,
    workers: BTreeMap<String, String>,
}

pub struct Build {
    pub project: String,
    pub id: String,
    pub tasks: Vec<String>,
    pub attempts: BTreeMap<String, history::AttemptRecord>,
    pub unscored: Vec<String>,
    pub layered: bool,
    pub source: &'static str,
    pub files: BTreeMap<String, Vec<u8>>,
    stamp: PathBuf,
}

#[must_use]
pub fn media_type(path: &str) -> Option<&'static str> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "html" | "htm" => Some("text/html; charset=utf-8"),
        "css" => Some("text/css; charset=utf-8"),
        "js" | "mjs" => Some("text/javascript; charset=utf-8"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "ico" => Some("image/x-icon"),
        "svg" => Some("image/svg+xml"),
        "woff" => Some("font/woff"),
        "woff2" => Some("font/woff2"),
        "mp3" => Some("audio/mpeg"),
        "wav" => Some("audio/wav"),
        "ogg" => Some("audio/ogg"),
        "mp4" => Some("video/mp4"),
        _ => None,
    }
}

fn read(workspace: &Path, path: &Path, max: usize) -> Result<Option<Vec<u8>>> {
    let file = match WorkspaceFile::open(workspace, path, false)
        .and_then(|target| target.open_file_shared())
    {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).context("Cannot safely read this build input"),
    };
    let size = file.metadata()?.len();
    ensure!(
        size <= max as u64,
        "Fleet build input exceeds the remaining size limit"
    );
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(size + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == size,
        "Build input changed while reading"
    );
    Ok(Some(bytes))
}

fn visible(name: &str) -> bool {
    !name.starts_with('.')
        && !name.contains(['\\', ':', '#', '?', '%'])
        && !name.chars().any(char::is_control)
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "node_modules" | "target" | "vendor" | "coverage" | "dist" | "build"
        )
}

fn layer_root(value: &str) -> Result<&Path> {
    let root = Path::new(value);
    ensure!(
        path_is_confined(root)
            && value
                .split('/')
                .all(|part| !part.is_empty() && visible(part)),
        "Choose a project-relative source folder in {PLAN}, without hidden or generated paths"
    );
    Ok(root)
}

type ExpectedFile = (
    Option<chrono::DateTime<chrono::Utc>>,
    u64,
    usize,
    String,
    Option<String>,
);

#[derive(Default)]
struct Bundle {
    files: BTreeMap<String, Vec<u8>>,
    owners: BTreeMap<String, String>,
    visited: usize,
    bytes: usize,
}

impl Bundle {
    fn collect(
        &mut self,
        workspace: &Path,
        root: &Path,
        prefix: &str,
        owner: Option<&str>,
    ) -> Result<()> {
        ensure!(
            prefix.matches('/').count() <= 16,
            "Fleet build inputs are nested too deeply"
        );
        let path = root.join(prefix);
        let listing = read_confined_dir(workspace, Some(&path), MAX_ENTRIES - self.visited)
            .context("Cannot list the build folder. Check the paths in fleet.build.json")?;
        self.visited += listing.total_entries;
        ensure!(
            self.visited <= MAX_ENTRIES,
            "Too many files. Choose smaller source folders in {PLAN}"
        );
        for entry in listing.entries {
            if !visible(&entry.name) {
                continue;
            }
            let relative = format!("{prefix}{}", entry.name);
            ensure!(
                entry.undecodable_name.is_none()
                    || !(entry.is_dir || media_type(&relative).is_some()),
                "Rename {}. Web files and folders need valid UTF-8 names",
                sanitize_line(&relative)
            );
            if entry.is_dir {
                self.collect(workspace, root, &format!("{relative}/"), owner)?;
                continue;
            }
            if media_type(&relative).is_none() {
                continue;
            }
            let bytes = read(workspace, &root.join(&relative), MAX_BYTES - self.bytes)?
                .context("A build input disappeared. Try again")?;
            self.bytes += bytes.len();
            if let Some(task) = owner
                && let Some(other) = self.owners.insert(relative.clone(), task.to_owned())
            {
                bail!(
                    "Both {} and {} supply {}. Resolve ownership before building",
                    sanitize_line(&other),
                    sanitize_line(task),
                    sanitize_line(&relative)
                );
            }
            if media_type(&relative).is_some_and(|mime| mime.starts_with("text/")) {
                let text = std::str::from_utf8(&bytes).context("Web sources must be UTF-8")?;
                ensure!(
                    !text
                        .lines()
                        .any(|line| line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> ")),
                    "Unresolved conflict in {}",
                    sanitize_line(&relative)
                );
            }
            self.files.insert(relative, bytes);
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        let index = self.files.get("index.html")
            .context("No index.html. Use a static web project or map the workers’ web folders in fleet.build.json")?;
        let html = std::str::from_utf8(index)?;
        ensure!(!html.trim().is_empty(), "index.html is empty");
        static LINKS: OnceLock<regex::Regex> = OnceLock::new();
        let links = LINKS.get_or_init(|| {
            regex::Regex::new(
                r#"(?is)<(?:script|img|link)\b[^>]*?\s(?:src|href)\s*=\s*["']([^"'<>]+)["']"#,
            )
            .unwrap()
        });
        for capture in links.captures_iter(html) {
            let raw = &capture[1];
            if raw.starts_with("data:") || raw.starts_with('#') {
                continue;
            }
            let path = raw
                .split(['?', '#'])
                .next()
                .unwrap_or_default()
                .trim_start_matches("./");
            ensure!(
                !path.starts_with('/') && self.files.contains_key(path),
                "Missing or unsupported web asset {}. Use a relative path to a local file",
                sanitize_line(path)
            );
        }
        Ok(())
    }
}

fn hash_part(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn snapshot(workspace: &Path, run_id: &str) -> Result<Build> {
    ensure!(
        workspace.parent().is_some() && !workspace_is_user_home(workspace),
        "Choose a project folder first"
    );
    let state = FleetLedger::inspect_existing_state(workspace)?;
    let run = state
        .runs
        .get(run_id)
        .context("No such Fleet mission in this project")?;
    ensure!(
        matches!(run.target, None | Some(FleetRuntimeTarget::ThisComputer))
            && run
                .worker_specs
                .iter()
                .all(|worker| matches!(worker.host, FleetHostSpec::Local)),
        "Fleet builds require local workers"
    );
    ensure!(
        !run.task_specs.is_empty(),
        "This mission has no assignments"
    );
    let mut tasks = BTreeSet::new();
    let mut attempts = BTreeMap::new();
    let mut unscored = Vec::new();
    let mut expected_files = BTreeMap::<String, ExpectedFile>::new();
    let mut hash = Sha256::new();
    hash_part(&mut hash, b"codewhale/fleet/web/1");
    hash_part(&mut hash, workspace.as_os_str().as_encoded_bytes());
    hash_part(&mut hash, run_id.as_bytes());
    hash_part(&mut hash, run.created_at.as_bytes());
    for (task_index, spec) in run.task_specs.iter().enumerate() {
        let id = &spec.id;
        ensure!(
            !id.is_empty() && tasks.insert(id.clone()),
            "Invalid or duplicate task"
        );
        let receipt = state.task_result(&run.id, id).with_context(|| {
            format!(
                "{} has no current completed result. Finish or retry it first",
                sanitize_line(id)
            )
        })?;
        if receipt.verification() == codewhale_protocol::fleet::FleetVerification::Failed {
            bail!(
                "{} failed its check. Review the result in Fleet checks before retrying this assignment",
                sanitize_line(id)
            );
        }
        ensure!(
            receipt.attempt.is_some() && receipt.failure_kind.is_none(),
            "{} has no reliable successful attempt",
            sanitize_line(id)
        );
        if let Some(outcome) = &receipt.outcome {
            ensure!(
                outcome.completion == codewhale_protocol::fleet::FleetCompletion::Finished,
                "{} did not finish",
                sanitize_line(id)
            );
            let completed_at = chrono::DateTime::parse_from_rfc3339(&receipt.completed_at)
                .ok()
                .map(|ts| ts.with_timezone(&chrono::Utc));
            let order = (
                completed_at,
                receipt.terminal_seq.unwrap_or_default(),
                task_index,
            );
            for path in &outcome.changed_files {
                let sha = outcome.file_sha256.get(path).cloned();
                let replace = expected_files
                    .get(path)
                    .is_none_or(|prev| order >= (prev.0, prev.1, prev.2));
                if replace {
                    expected_files
                        .insert(path.clone(), (order.0, order.1, order.2, id.clone(), sha));
                }
            }
            for (path, expected) in &outcome.file_sha256 {
                if outcome.changed_files.contains(path) {
                    continue;
                }
                let replace = expected_files
                    .get(path)
                    .is_none_or(|prev| order >= (prev.0, prev.1, prev.2));
                if replace {
                    expected_files.insert(
                        path.clone(),
                        (
                            order.0,
                            order.1,
                            order.2,
                            id.clone(),
                            Some(expected.clone()),
                        ),
                    );
                }
            }
        }
        attempts.insert(
            id.clone(),
            history::AttemptRecord {
                worker_id: receipt.worker_id.clone(),
                attempt: receipt.attempt.unwrap_or_default(),
                session_id: receipt.saved_session_id.clone(),
                verification: receipt.verification().to_string(),
                changed_files: receipt
                    .outcome
                    .as_ref()
                    .map(|outcome| outcome.changed_files.clone())
                    .unwrap_or_default(),
            },
        );
        match receipt.result {
            FleetTaskResult::Pass
                if receipt.verification()
                    == codewhale_protocol::fleet::FleetVerification::Passed => {}
            FleetTaskResult::Partial if spec.scorer.is_none() => unscored.push(id.clone()),
            _ => bail!(
                "{} has no verified pass. Resolve it before building",
                sanitize_line(id)
            ),
        }
        hash_part(
            &mut hash,
            &serde_json::to_vec(&(
                id,
                &receipt.worker_id,
                receipt.attempt,
                receipt.terminal_seq,
                &receipt.result,
                &receipt.completed_at,
            ))?,
        );
    }
    for (path, (_, _, _, id, expected)) in &expected_files {
        let Some(expected) = expected else {
            continue;
        };
        let current = read(workspace, Path::new(path), MAX_BYTES)?;
        ensure!(
            current.is_some_and(|data| codewhale_runtime::hashing::sha256_hex(&data) == *expected),
            "{} changed since {} finished. Recheck this assignment before building",
            sanitize_line(path),
            sanitize_line(id)
        );
    }
    for task in state.tasks.values() {
        ensure!(
            !matches!(
                task.status,
                FleetTaskLedgerStatus::Leased | FleetTaskLedgerStatus::Enqueued
            ),
            "A Fleet task is still active in this workspace. Finish it before building"
        );
        ensure!(
            task.entry.run_id != run.id
                || (tasks.contains(&task.entry.task_id)
                    && task.status == FleetTaskLedgerStatus::Completed),
            "This mission has incomplete or unrecognized assignments"
        );
    }
    ensure!(
        state
            .run_status_overrides
            .get(run_id)
            .unwrap_or(&run.status)
            == &FleetRunStatus::Completed,
        "Wait for the mission to finish before building"
    );
    let stamp = PathBuf::from(format!(
        ".codewhale/fleet/builds/{}.sha256",
        codewhale_runtime::hashing::hex_bytes(hash.clone().finalize())
    ));
    let plan = read(workspace, Path::new(PLAN), 64 * 1024)?;
    let mut bundle = Bundle::default();
    if let Some(raw) = &plan {
        let spec: Plan = serde_json::from_slice(raw)
            .context("Check the base and workers entries in fleet.build.json")?;
        ensure!(
            spec.workers.keys().eq(tasks.iter()),
            "Map each mission task to its own source folder in {PLAN}"
        );
        hash_part(&mut hash, raw);
        let mut roots: Vec<&Path> = Vec::new();
        for (owner, folder) in spec.base.iter().map(|path| (None, path)).chain(
            spec.workers
                .iter()
                .map(|(id, path)| (Some(id.as_str()), path)),
        ) {
            let root = layer_root(folder)?;
            ensure!(
                roots
                    .iter()
                    .all(|other| !other.starts_with(root) && !root.starts_with(other)),
                "Build folders must be separate and non-overlapping"
            );
            roots.push(root);
            let count = bundle.owners.len();
            bundle.collect(workspace, root, "", owner)?;
            if let Some(task) = owner {
                ensure!(
                    count < bundle.owners.len(),
                    "{} produced no supported web files",
                    sanitize_line(task)
                );
            }
        }
    } else {
        ensure!(
            read(workspace, Path::new("index.html"), MAX_BYTES)?.is_some(),
            "No index.html. Use a static web project or add fleet.build.json"
        );
        bundle.collect(workspace, Path::new(""), "", None)?;
    }
    bundle.validate()?;
    for (path, bytes) in &bundle.files {
        hash_part(&mut hash, path.as_bytes());
        hash_part(&mut hash, bytes);
    }
    let id = codewhale_runtime::hashing::hex_bytes(hash.finalize());
    let source = match read(workspace, &stamp, 64)? {
        Some(saved) if saved == id.as_bytes() => "completion",
        Some(_) => "edited",
        None => "workspace",
    };
    Ok(Build {
        id,
        stamp,
        source,
        files: bundle.files,
        attempts,
        tasks: tasks.into_iter().collect(),
        unscored,
        layered: plan.is_some(),
        project: sanitize_line(
            &workspace
                .file_name()
                .context("Choose a project")?
                .to_string_lossy(),
        ),
    })
}

pub fn prepare(workspace: &Path, run_id: &str) -> Result<Build> {
    let root = workspace.canonicalize()?;
    super::manager::FleetManager::require_workspace_trust(&root)?;
    let first = snapshot(&root, run_id)?;
    let id = first.id;
    drop(first.files);
    let second = snapshot(&root, run_id)?;
    ensure!(
        id == second.id,
        "Build inputs changed while assembling. Rebuild and try again"
    );
    Ok(second)
}

pub(super) fn record_completion(workspace: &Path, run_id: &str) -> Result<()> {
    super::manager::FleetManager::require_workspace_trust(workspace)?;
    if !workspace.join(PLAN).is_file() && !workspace.join("index.html").is_file() {
        return Ok(());
    }
    let build = prepare(workspace, run_id)?;
    let target = WorkspaceFile::open(workspace, &build.stamp, true)?;
    match target.publish(build.id.as_bytes()) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(err.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_protocol::fleet::{FleetRun, FleetRunId};
    use serde_json::json;
    use std::fs;
    use tempfile::TempDir;

    const AT: &str = "2026-12-13T08:00:00Z";

    fn project(result: &str, scored: bool, attempt: u32) -> Result<TempDir> {
        let dir = tempfile::tempdir()?;
        crate::test_support::trust_workspace(dir.path());
        let ledger = FleetLedger::open(dir.path())?;
        let mut tasks = Vec::new();
        for id in ["page", "script"] {
            let mut task = json!({"id":id,"name":id,"instructions":"Build"});
            if scored {
                task["scorer"] = json!({"kind":"manual"});
            }
            tasks.push(task);
        }
        let run: FleetRun = serde_json::from_value(json!({
            "id":"demo","name":"Web","target":"this_computer","status":"running","created_at":AT,"task_specs":tasks
        }))?;
        ledger.create_run(&run)?;
        for task in &run.task_specs {
            let id = &task.id;
            ledger.enqueue(serde_json::from_value(json!({
                "run_id":"demo","task_id":id,"priority":0,"enqueued_at":AT
            }))?)?;
            ledger.lease_task(&run.id, id, id, AT, None)?;
            ledger.mark_task_terminal_status(
                &run.id,
                id,
                Some(id),
                AT,
                FleetTaskLedgerStatus::Completed,
            )?;
            ledger.record_receipt(serde_json::from_value(json!({
                "run_id":"demo","task_id":id,"worker_id":id,"attempt":attempt,
                "completed_at":AT,"result":result,"artifacts":[],"saved_session_id":id
            }))?)?;
        }
        ledger.update_run_status(&run.id, FleetRunStatus::Completed, AT)?;
        fs::write(
            dir.path().join("index.html"),
            r#"<script src="./app.js?v=1"></script>"#,
        )?;
        fs::write(dir.path().join("app.js"), "one")?;
        Ok(dir)
    }

    fn layers(dir: &Path) -> Result<()> {
        for (folder, name) in [("html", "index.html"), ("logic", "app.js")] {
            fs::create_dir(dir.join(folder))?;
            fs::rename(dir.join(name), dir.join(folder).join(name))?;
        }
        fs::write(
            dir.join(PLAN),
            r#"{"workers":{"page":"html","script":"logic"}}"#,
        )?;
        Ok(())
    }

    #[test]
    fn snapshot_pins_bytes_workspace_and_completion() -> Result<()> {
        let dir = project("pass", true, 1)?;
        let root = dir.path();
        let first = prepare(root, "demo")?;
        assert_eq!(first.source, "workspace");
        assert!(first.unscored.is_empty());
        let other = project("pass", true, 1)?;
        assert_ne!(first.id, prepare(other.path(), "demo")?.id);
        record_completion(root, "demo")?;
        assert_eq!(prepare(root, "demo")?.source, "completion");
        fs::write(root.join("app.js"), "two")?;
        record_completion(root, "demo")?;
        let next = prepare(root, "demo")?;
        assert_eq!(next.source, "edited");
        assert_ne!(first.id, next.id);
        assert_eq!(first.files["app.js"], b"one");
        assert_eq!(next.files["app.js"], b"two");
        fs::write(root.join("app.js"), "one")?;
        assert_eq!(first.id, prepare(root, "demo")?.id);
        Ok(())
    }

    #[test]
    fn an_unstarted_revive_gives_back_the_result_and_the_same_build() -> Result<()> {
        let dir = project("pass", true, 1)?;
        let root = dir.path();
        record_completion(root, "demo")?;
        let before = prepare(root, "demo")?;
        let run = FleetRunId::from("demo");
        let manager = crate::fleet::manager::FleetManager::open(root)?;

        let lease = manager.begin_native_revive("page")?;
        assert_eq!(lease.attempt, 2);
        assert!(manager.rebuild_state()?.task_result(&run, "page").is_none());
        assert!(prepare(root, "demo").is_err());
        assert!(manager.withdraw_native_revive(&lease)?);
        assert!(!manager.withdraw_native_revive(&lease)?);

        let ledger = FleetLedger::open(root)?;
        for compacted in [false, true] {
            if compacted {
                ledger.compact()?;
            }
            let state = ledger.rebuild_state()?;
            let result = state
                .task_result(&run, "page")
                .context("the earlier result is current again")?;
            assert_eq!(result.attempt, Some(1));
            let after = prepare(root, "demo")?;
            assert_eq!(after.id, before.id);
            assert_eq!(after.source, "completion");
        }

        fs::write(root.join("app.js"), "two")?;
        let again = manager.begin_native_revive("page")?;
        assert!(manager.withdraw_native_revive(&again)?);
        assert_eq!(prepare(root, "demo")?.source, "edited");
        Ok(())
    }

    #[test]
    fn a_stop_a_started_turn_or_another_revive_is_never_withdrawn() -> Result<()> {
        for stopped in [true, false] {
            let dir = project("pass", true, 1)?;
            let manager = crate::fleet::manager::FleetManager::open(dir.path())?;
            let lease = manager.begin_native_revive("page")?;
            let expected = if stopped {
                manager.interrupt_worker("page")?;
                FleetTaskLedgerStatus::Cancelled
            } else {
                manager.confirm_native_revive(&lease)?;
                FleetTaskLedgerStatus::Leased
            };
            assert!(!manager.withdraw_native_revive(&lease)?);
            let state = manager.rebuild_state()?;
            assert_eq!(state.tasks["demo:page"].status, expected);
            assert_eq!(state.tasks["demo:page"].entry.attempts, 2);
        }

        let dir = project("pass", true, 1)?;
        let manager = crate::fleet::manager::FleetManager::open(dir.path())?;
        let first = manager.begin_native_revive("page")?;
        let second = manager.begin_native_revive("page")?;
        assert_eq!(second.attempt, first.attempt);
        assert!(!manager.withdraw_native_revive(&second)?);
        assert!(manager.withdraw_native_revive(&first)?);
        Ok(())
    }

    #[test]
    fn combines_local_folders_and_marks_unchecked_tasks() -> Result<()> {
        let dir = project("partial", false, 1)?;
        let root = dir.path();
        layers(root)?;
        fs::create_dir(root.join("base"))?;
        fs::write(root.join("base/app.js"), "old")?;
        fs::write(root.join("base/common.css"), "body {}")?;
        fs::write(
            root.join(PLAN),
            r#"{"base":"base","workers":{"page":"html","script":"logic"}}"#,
        )?;
        fs::write(root.join("logic/api.json"), "{}")?;
        fs::write(root.join("html/.hidden.js"), "private")?;
        let build = prepare(root, "demo")?;
        assert_eq!(build.files.len(), 3);
        assert!(build.layered);
        assert_eq!(build.unscored, ["page", "script"]);
        assert_eq!(build.files["app.js"], b"one");
        assert_eq!(fs::read(root.join("base/app.js"))?, b"old");
        fs::write(root.join("html/app.js"), "collision")?;
        let err = prepare(root, "demo").err().unwrap().to_string();
        assert!(err.contains("Both page and script supply app.js"), "{err}");
        Ok(())
    }

    #[test]
    fn blocks_failed_scored_partial_and_stale_attempts() -> Result<()> {
        for (result, scored, attempt) in [
            ("partial", true, 1),
            ("fail", false, 1),
            ("timeout", false, 1),
            ("skip", false, 1),
            ("pass", true, 2),
        ] {
            let dir = project(result, scored, attempt)?;
            assert!(prepare(dir.path(), "demo").is_err(), "{result}");
        }
        Ok(())
    }

    #[test]
    fn failed_check_points_to_the_assignment_before_preview() -> Result<()> {
        let dir = project("fail", true, 1)?;
        let ledger = FleetLedger::open(dir.path())?;
        let mut receipt = ledger.rebuild_state()?.receipts["demo:page"].clone();
        receipt.failure_kind = Some(codewhale_protocol::fleet::FleetTaskFailureKind::Verifier);
        ledger.record_receipt(receipt)?;
        let error = prepare(dir.path(), "demo").err().unwrap().to_string();
        assert!(error.contains("page failed its check"), "{error}");
        assert!(error.contains("Fleet checks"), "{error}");
        Ok(())
    }

    #[test]
    fn requires_finished_local_mission_and_quiet_workspace() -> Result<()> {
        let dir = project("pass", true, 1)?;
        let root = dir.path();
        let ledger = FleetLedger::open(root)?;
        let run = FleetRunId::from("demo");
        ledger.update_run_status(&run, FleetRunStatus::Running, AT)?;
        assert!(prepare(root, "demo").is_err());
        ledger.update_run_status(&run, FleetRunStatus::Completed, AT)?;
        ledger.enqueue(serde_json::from_value(json!({
            "run_id":"other","task_id":"page","priority":0,"enqueued_at":AT
        }))?)?;
        assert!(prepare(root, "demo").is_err());
        Ok(())
    }

    #[test]
    fn rejects_missing_overlapping_and_unconfined_worker_folders() -> Result<()> {
        let dir = project("pass", true, 1)?;
        let root = dir.path();
        layers(root)?;
        for folder in [
            "../outside",
            "/absolute",
            "html",
            "html/sub",
            ".codewhale",
            "dist",
            "missing",
            "",
        ] {
            fs::write(
                root.join(PLAN),
                json!({"workers":{"page":"html","script":folder}}).to_string(),
            )?;
            assert!(prepare(root, "demo").is_err(), "{folder}");
        }
        fs::write(root.join(PLAN), r#"{"workers":{"page":"html"}}"#)?;
        assert!(prepare(root, "demo").is_err());
        Ok(())
    }

    #[test]
    fn rejects_conflicts_and_missing_assets() -> Result<()> {
        let dir = project("pass", true, 1)?;
        let root = dir.path();
        fs::write(
            root.join("app.js"),
            "<<<<<<< HEAD\nold\n=======\nnew\n>>>>>>> next",
        )?;
        assert!(prepare(root, "demo").is_err());
        fs::remove_file(root.join("app.js"))?;
        assert!(prepare(root, "demo").is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn workspace_symlinks_cannot_supply_assets() -> Result<()> {
        let dir = project("pass", true, 1)?;
        let other = project("pass", true, 1)?;
        let root = dir.path();
        fs::remove_file(root.join("app.js"))?;
        std::os::unix::fs::symlink(other.path().join("app.js"), root.join("app.js"))?;
        assert!(prepare(root, "demo").is_err());
        Ok(())
    }

    #[test]
    fn prepare_and_record_completion_require_workspace_trust() -> Result<()> {
        let dir = project("pass", true, 1)?;
        let root = dir.path();
        codewhale_runtime::config::set_workspace_trust(root, false)?;
        assert!(prepare(root, "demo").is_err());
        assert!(record_completion(root, "demo").is_err());
        assert!(!root.join(".codewhale/fleet/builds").exists());
        Ok(())
    }

    #[test]
    fn sequential_multi_task_edits_use_latest_task_digest() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        crate::test_support::trust_workspace(root);
        let ledger = FleetLedger::open(root)?;
        let run: FleetRun = serde_json::from_value(json!({
            "id":"seq","name":"Seq","target":"this_computer","status":"running","created_at":AT,
            "task_specs":[
                {"id":"first","name":"First","instructions":"Create","scorer":{"kind":"file_exists","path":"app.js"}},
                {"id":"second","name":"Second","instructions":"Update","scorer":{"kind":"file_exists","path":"app.js"}}
            ]
        }))?;
        ledger.create_run(&run)?;
        let sha1 = codewhale_runtime::hashing::sha256_hex(b"one");
        let sha2 = codewhale_runtime::hashing::sha256_hex(b"two");
        for (id, at, seq, sha) in [
            ("first", "2026-12-13T08:01:00Z", 1u64, sha1),
            ("second", "2026-12-13T08:02:00Z", 2u64, sha2),
        ] {
            ledger.enqueue(serde_json::from_value(json!({
                "run_id":"seq","task_id":id,"priority":0,"enqueued_at":AT
            }))?)?;
            ledger.lease_task(&run.id, id, "w1", AT, None)?;
            ledger.mark_task_terminal_status(
                &run.id,
                id,
                Some("w1"),
                at,
                FleetTaskLedgerStatus::Completed,
            )?;
            ledger.record_receipt(serde_json::from_value(json!({
                "run_id":"seq","task_id":id,"worker_id":"w1","attempt":1,"terminal_seq":seq,
                "completed_at":at,"result":"pass","artifacts":[],"saved_session_id":id,
                "outcome":{
                    "completion":"finished","verification":"passed",
                    "changed_files":["app.js"],"file_sha256":{"app.js":sha}
                }
            }))?)?;
        }
        ledger.update_run_status(&run.id, FleetRunStatus::Completed, "2026-12-13T08:02:01Z")?;
        fs::write(
            root.join("index.html"),
            r#"<script src="./app.js"></script>"#,
        )?;
        fs::write(root.join("app.js"), "two")?;
        let build = prepare(root, "seq")?;
        assert_eq!(build.files["app.js"], b"two");
        fs::write(root.join("app.js"), "external-drift")?;
        assert!(prepare(root, "seq").is_err());
        Ok(())
    }
}
