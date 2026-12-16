use std::collections::BTreeMap;
use std::path::{Component, Path};

use codewhale_protocol::fleet::{
    FleetCompletion, FleetOutcome, FleetReceipt, FleetScorerSpec, FleetTaskResult, FleetTaskSpec,
    FleetVerification, FleetWorkerEventPayload,
};
use codewhale_sanitize::{redact::redact_secrets, sanitize::is_bidi_control};
use serde_json::Value;

const MAX_FILES: usize = 64;
const MAX_DIFF: usize = 32 * 1024;

#[derive(Clone, Debug, Default)]
pub struct ObservedChanges {
    pending: BTreeMap<String, (String, Option<String>)>,
    files: BTreeMap<String, (usize, Option<String>)>,
    observed: usize,
    diff: String,
    truncated: bool,
    last_error: Option<String>,
    check_detail: Option<String>,
}

fn bounded_raw_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.chars().any(|c| c.is_control() || is_bidi_control(c))
}

fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path
            .chars()
            .any(|c| c.is_control() || is_bidi_control(c) || c == '\\')
        && !Path::new(path).components().any(|component| {
            let Component::Normal(name) = component else {
                return !matches!(component, Component::CurDir);
            };
            let name = name.to_string_lossy().to_ascii_lowercase();
            name.starts_with(".env")
                || matches!(
                    name.as_str(),
                    ".git"
                        | ".codewhale"
                        | ".ssh"
                        | ".npmrc"
                        | "credentials"
                        | "id_rsa"
                        | "id_ed25519"
                )
                || name.ends_with(".pem")
                || name.ends_with(".key")
        })
}

fn clean(text: &str) -> String {
    redact_secrets(text)
        .chars()
        .filter(|c| !is_bidi_control(*c) && (!c.is_control() || matches!(c, '\n' | '\t')))
        .collect()
}

impl ObservedChanges {
    pub(super) fn with_check_detail(mut self, detail: Option<String>) -> Self {
        self.check_detail = detail.filter(|text| text.len() <= 4096);
        self
    }

    pub(super) fn observe(&mut self, value: &Value) {
        let (Some(id), Some(name)) = (value["id"].as_str(), value["name"].as_str()) else {
            return;
        };
        if id.is_empty() || id.len() > 256 || name.len() > 64 {
            return;
        }
        match value["type"].as_str() {
            Some("tool_use") if self.pending.len() < 64 => {
                let path = value["input"]["path"]
                    .as_str()
                    .filter(|p| safe_path(p))
                    .map(str::to_owned);
                self.pending.insert(id.to_owned(), (name.to_owned(), path));
                return;
            }
            Some("tool_result") => {}
            _ => return,
        }
        let Some((tool, path)) = self.pending.remove(id) else {
            return;
        };
        if tool != name {
            return;
        }
        if value["status"] == "success" {
            self.observe_mutation(name, &value["result_metadata"]);
        } else {
            self.observe_failure(
                name,
                path.as_deref(),
                value["error"]
                    .as_str()
                    .or_else(|| value["output"].as_str())
                    .or_else(|| value["content"].as_str()),
            );
        }
    }

    pub(super) fn observe_native(&mut self, item: &crate::runtime_threads::TurnItemRecord) {
        use crate::runtime_threads::{TurnItemKind, TurnItemLifecycleStatus};
        if !matches!(item.kind, TurnItemKind::FileChange | TurnItemKind::ToolCall) {
            return;
        }
        let Some(meta) = &item.metadata else { return };
        let (Some(id), Some(name)) = (meta["tool_use_id"].as_str(), meta["tool_name"].as_str())
        else {
            return;
        };
        if id.is_empty() || name.len() > 64 || meta["tool_result_for"].as_str() != Some(id) {
            return;
        }
        match (&item.status, meta["is_error"].as_bool()) {
            (TurnItemLifecycleStatus::Completed, Some(false)) => self.observe_mutation(name, meta),
            (TurnItemLifecycleStatus::Failed, Some(true)) => {
                let input = meta["tool_input"]
                    .as_str()
                    .filter(|s| s.len() <= 65536)
                    .and_then(|s| serde_json::from_str::<Value>(s).ok());
                let path = input
                    .as_ref()
                    .and_then(|v| v["path"].as_str())
                    .filter(|p| safe_path(p));
                self.observe_failure(name, path, item.detail.as_deref());
            }
            _ => {}
        }
    }

    fn observe_failure(&mut self, name: &str, path: Option<&str>, reason: Option<&str>) {
        let target = path.map(|p| format!(" {p}")).unwrap_or_default();
        let reason = reason
            .filter(|msg| msg.len() <= 4096)
            .unwrap_or("Check the path and allowed tools before retrying");
        self.last_error = Some(
            clean(&format!("{name}{target} failed: {reason}"))
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(300)
                .collect(),
        );
    }

    fn observe_mutation(&mut self, name: &str, meta: &Value) {
        if meta["event"] != "file.mutation"
            || !matches!(
                name,
                "write" | "edit" | "apply_patch" | "multi_edit" | "write_file" | "edit_file"
            )
        {
            return;
        }
        let mutation = &meta["mutation"];
        let Some(files) = mutation["files"].as_array() else {
            return;
        };
        if files.is_empty() || files.len() > MAX_FILES {
            self.truncated = true;
            return;
        }
        let mut include_diff = true;
        for file in files {
            let Some(path) = file["path"].as_str().filter(|p| bounded_raw_path(p)) else {
                include_diff = false;
                continue;
            };
            if (!self.files.contains_key(path) && self.files.len() >= MAX_FILES)
                || !matches!(
                    file["outcome"].as_str(),
                    Some("created" | "updated" | "deleted" | "renamed")
                )
            {
                include_diff = false;
                continue;
            }
            let sha = file["sha256"]
                .as_str()
                .filter(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit()));
            self.observed += 1;
            self.files
                .insert(path.to_owned(), (self.observed, sha.map(str::to_owned)));
        }
        if let Some(patch) = mutation["diff"].as_str().filter(|s| {
            !s.is_empty() && include_diff && !self.truncated && s.len() < MAX_DIFF - self.diff.len()
        }) {
            let patch = clean(patch);
            if patch.len() < MAX_DIFF - self.diff.len() {
                self.diff.push_str(&patch);
                if !self.diff.ends_with('\n') {
                    self.diff.push('\n');
                }
                return;
            }
        }
        self.truncated = true;
    }

    pub(super) fn finish(
        mut self,
        workspace: &Path,
        task: &FleetTaskSpec,
        payload: &FleetWorkerEventPayload,
        receipt: &FleetReceipt,
    ) -> FleetOutcome {
        let completion = match payload {
            FleetWorkerEventPayload::Completed { .. } => FleetCompletion::Finished,
            FleetWorkerEventPayload::Failed { .. } => FleetCompletion::Failed,
            _ => FleetCompletion::Interrupted,
        };
        let checked = task.scorer.as_ref().is_some_and(|scorer| {
            matches!(
                scorer,
                FleetScorerSpec::ExitCode
                    | FleetScorerSpec::FileExists { .. }
                    | FleetScorerSpec::RegexMatch { .. }
                    | FleetScorerSpec::JsonPath { .. }
            )
        });
        let verification = match (&receipt.result, completion, checked) {
            (FleetTaskResult::Pass, FleetCompletion::Finished, true) => FleetVerification::Passed,
            (FleetTaskResult::Fail, FleetCompletion::Finished, true) => FleetVerification::Failed,
            _ => FleetVerification::Unchecked,
        };
        let mut changed_files = Vec::new();
        let mut file_sha256 = BTreeMap::new();
        let root = workspace.canonicalize().ok();
        let cwd = super::manager::resolve_task_cwd(workspace, task)
            .ok()
            .and_then(|dir| dir.canonicalize().ok());
        let mut ordered: Vec<_> = self.files.into_iter().collect();
        ordered.sort_by_key(|(_, (seq, _))| *seq);
        for (path, (_, sha)) in ordered {
            let relative = cwd.as_ref().zip(root.as_ref()).and_then(|(dir, root)| {
                let candidate = Path::new(&path);
                let resolved = if candidate.is_absolute() {
                    if candidate.starts_with(dir) || candidate.starts_with(root) {
                        candidate.to_path_buf()
                    } else if let Ok(canon) = candidate.canonicalize() {
                        canon
                    } else if let (Some(parent), Some(name)) =
                        (candidate.parent(), candidate.file_name())
                    {
                        parent.canonicalize().ok()?.join(name)
                    } else {
                        return None;
                    }
                } else {
                    dir.join(candidate)
                };
                let scope = task
                    .workspace
                    .as_ref()
                    .map(|w| w.writable_paths.as_slice())
                    .unwrap_or_default();
                if !scope.is_empty()
                    && !scope
                        .iter()
                        .any(|allowed| resolved.starts_with(dir.join(allowed)))
                {
                    return None;
                }
                let relative = resolved.strip_prefix(root).ok()?.to_str()?;
                Some(relative.replace(std::path::MAIN_SEPARATOR, "/"))
            });
            let Some(path) = relative.filter(|p| safe_path(p)) else {
                self.diff.clear();
                self.truncated = true;
                continue;
            };
            match sha {
                Some(sha) => file_sha256.insert(path.clone(), sha),
                None => file_sha256.remove(&path),
            };
            if !changed_files.contains(&path) {
                changed_files.push(path);
            }
        }
        changed_files.sort();
        let check_path = match &task.scorer {
            Some(
                FleetScorerSpec::FileExists { path }
                | FleetScorerSpec::RegexMatch { path, .. }
                | FleetScorerSpec::JsonPath { path, .. },
            ) => path.to_str().filter(|path| safe_path(path)),
            _ => None,
        };
        let problem = match payload {
            FleetWorkerEventPayload::Failed { reason, .. } => {
                self.last_error.or_else(|| Some(reason.clone()))
            }
            FleetWorkerEventPayload::Cancelled { .. }
                if receipt.result == FleetTaskResult::Timeout =>
            {
                Some("Time limit reached. Review partial work and increase the time limit or reduce the scope.".into())
            }
            _ if verification == FleetVerification::Failed => {
                let cause = self
                    .check_detail
                    .or_else(|| receipt.score.as_ref().and_then(|s| s.notes.clone()));
                let missing = cause.as_deref().is_some_and(|text| {
                    text.starts_with("missing file") || text.contains("No such file")
                });
                let last = self.last_error.map(|error| format!(" Last error: {error}"));
                match (check_path, cause) {
                    (Some(path), _) if missing && !changed_files.iter().any(|f| f.ends_with(path)) => {
                        Some(format!(
                            "{path} was not written, so its check could not pass. The assignment expects this file.{}",
                            last.unwrap_or_default()
                        ))
                    }
                    (Some(path), Some(cause)) => {
                        Some(format!("{path} did not pass its check: {cause}"))
                    }
                    (_, cause) => cause,
                }
            }
            _ => None,
        };
        FleetOutcome {
            completion,
            verification,
            changed_files,
            file_sha256,
            diff: (!self.diff.is_empty()).then_some(self.diff),
            diff_truncated: self.truncated,
            last_error: problem.map(|msg| {
                clean(&msg)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(300)
                    .collect()
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_protocol::fleet::FleetRunId;
    use serde_json::json;

    fn sample_task(scorer: Option<FleetScorerSpec>, writable: Vec<&str>) -> FleetTaskSpec {
        serde_json::from_value(json!({
            "id": "task-1",
            "name": "Task 1",
            "instructions": "Update file",
            "workspace": if writable.is_empty() {
                Value::Null
            } else {
                json!({ "writable_paths": writable })
            },
            "scorer": scorer,
        }))
        .unwrap()
    }

    fn sample_receipt(result: FleetTaskResult) -> FleetReceipt {
        serde_json::from_value(json!({
            "run_id": FleetRunId::from("run-1"),
            "task_id": "task-1",
            "worker_id": "worker-1",
            "attempt": 1,
            "completed_at": "2026-12-14T00:00:00Z",
            "result": result,
            "artifacts": []
        }))
        .unwrap()
    }

    #[test]
    fn only_scorers_the_engine_ran_decide_passed_or_failed() {
        let dir = tempfile::tempdir().unwrap();
        let completed = FleetWorkerEventPayload::Completed {
            exit_code: Some(0),
            summary: None,
        };
        let verify = |scorer: Option<FleetScorerSpec>, result: FleetTaskResult| {
            ObservedChanges::default()
                .finish(
                    dir.path(),
                    &sample_task(scorer, vec![]),
                    &completed,
                    &sample_receipt(result),
                )
                .verification
        };
        for scorer in [
            FleetScorerSpec::Command {
                command: "cargo".into(),
                args: vec!["test".into()],
            },
            FleetScorerSpec::CodeWhaleVerifierPrompt {
                prompt: "Verify".into(),
            },
            FleetScorerSpec::Manual,
        ] {
            for result in [
                FleetTaskResult::Pass,
                FleetTaskResult::Partial,
                FleetTaskResult::Fail,
            ] {
                assert_eq!(
                    verify(Some(scorer.clone()), result),
                    FleetVerification::Unchecked,
                    "{scorer:?}"
                );
            }
        }
        for scorer in [
            FleetScorerSpec::ExitCode,
            FleetScorerSpec::FileExists {
                path: "app.js".into(),
            },
        ] {
            assert_eq!(
                verify(Some(scorer.clone()), FleetTaskResult::Pass),
                FleetVerification::Passed
            );
            assert_eq!(
                verify(Some(scorer.clone()), FleetTaskResult::Fail),
                FleetVerification::Failed
            );
            assert_eq!(
                verify(Some(scorer), FleetTaskResult::Partial),
                FleetVerification::Unchecked
            );
        }
        assert_eq!(
            verify(None, FleetTaskResult::Pass),
            FleetVerification::Unchecked
        );
        let failed_worker = ObservedChanges::default().finish(
            dir.path(),
            &sample_task(Some(FleetScorerSpec::ExitCode), vec![]),
            &FleetWorkerEventPayload::Failed {
                reason: "worker stopped".into(),
                recoverable: false,
            },
            &sample_receipt(FleetTaskResult::Fail),
        );
        assert_eq!(failed_worker.completion, FleetCompletion::Failed);
        assert_eq!(failed_worker.verification, FleetVerification::Unchecked);
    }

    #[test]
    fn a_failed_file_check_names_the_file_before_the_scorer_detail() {
        let dir = tempfile::tempdir().unwrap();
        let task = sample_task(
            Some(FleetScorerSpec::RegexMatch {
                path: "behavior/counter.js".into(),
                pattern: "add".into(),
            }),
            vec!["behavior"],
        );
        let completed = FleetWorkerEventPayload::Completed {
            exit_code: Some(0),
            summary: None,
        };
        let mut receipt = sample_receipt(FleetTaskResult::Fail);
        receipt.score = Some(codewhale_protocol::fleet::FleetScore {
            value: 0.0,
            max: Some(1.0),
            notes: Some("regex scorer could not read bounded evidence".into()),
        });
        let mut observed = ObservedChanges::default();
        observed.observe(&json!({
            "type": "tool_use", "id": "c1", "name": "read", "input": {"path": "behavior/counter.js"}
        }));
        observed.observe(&json!({
            "type": "tool_result", "id": "c1", "name": "read", "status": "error",
            "error": "file not found"
        }));
        let missing = observed
            .with_check_detail(Some(
                "cannot read behavior/counter.js: No such file or directory (os error 2)".into(),
            ))
            .finish(dir.path(), &task, &completed, &receipt)
            .last_error
            .unwrap();
        assert!(
            missing.starts_with("behavior/counter.js was not written"),
            "{missing}"
        );
        assert!(missing.contains("Last error: read behavior/counter.js failed: file not found"));
        let mismatch = ObservedChanges::default()
            .with_check_detail(Some("regex did not match behavior/counter.js: add".into()))
            .finish(dir.path(), &task, &completed, &receipt)
            .last_error
            .unwrap();
        assert_eq!(
            mismatch,
            "behavior/counter.js did not pass its check: regex did not match behavior/counter.js: add"
        );
    }

    #[test]
    fn a_path_written_twice_keeps_one_entry_with_the_latest_digest() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("counter.js");
        std::fs::write(&file, "two").unwrap();
        let mut observed = ObservedChanges::default();
        for (id, path, sha) in [
            (
                "call-1",
                file.to_string_lossy().into_owned(),
                "a".repeat(64),
            ),
            ("call-2", "counter.js".to_owned(), "b".repeat(64)),
        ] {
            observed.observe(&json!({
                "type": "tool_use", "id": id, "name": "write", "input": {"path": path}
            }));
            observed.observe(&json!({
                "type": "tool_result", "id": id, "name": "write", "status": "success",
                "result_metadata": {
                    "event": "file.mutation",
                    "mutation": {
                        "diff": "+x\n",
                        "files": [{"path": path, "outcome": "updated", "sha256": sha}]
                    }
                }
            }));
        }
        let outcome = observed.finish(
            dir.path(),
            &sample_task(None, vec![]),
            &FleetWorkerEventPayload::Completed {
                exit_code: Some(0),
                summary: None,
            },
            &sample_receipt(FleetTaskResult::Partial),
        );
        assert_eq!(outcome.changed_files, vec!["counter.js"]);
        assert_eq!(outcome.file_sha256["counter.js"], "b".repeat(64));
    }

    #[test]
    fn absolute_mutation_paths_inside_scope_are_normalized_and_outside_paths_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let editable = dir.path().join("editable");
        std::fs::create_dir_all(&editable).unwrap();
        let inside = editable.join("counter.js");
        std::fs::write(&inside, "const n = 1;\n").unwrap();
        let sha = "a".repeat(64);
        let mut observed = ObservedChanges::default();
        observed.observe(&json!({
            "type": "tool_use",
            "id": "call-1",
            "name": "write",
            "input": {"path": inside.to_string_lossy()}
        }));
        observed.observe(&json!({
            "type": "tool_result",
            "id": "call-1",
            "name": "write",
            "status": "success",
            "result_metadata": {
                "event": "file.mutation",
                "mutation": {
                    "diff": "--- a/counter.js\n+++ b/counter.js\n+const n = 1;\n",
                    "files": [
                        {"path": inside.to_string_lossy(), "outcome": "created", "sha256": sha}
                    ]
                }
            }
        }));
        let task = sample_task(None, vec!["editable"]);
        let outcome = observed.finish(
            dir.path(),
            &task,
            &FleetWorkerEventPayload::Completed {
                exit_code: Some(0),
                summary: None,
            },
            &sample_receipt(FleetTaskResult::Partial),
        );
        assert_eq!(outcome.changed_files, vec!["editable/counter.js"]);
        assert_eq!(
            outcome
                .file_sha256
                .get("editable/counter.js")
                .map(String::as_str),
            Some(sha.as_str())
        );
        assert!(outcome.diff.is_some());

        let outside = dir.path().join("other.js");
        std::fs::write(&outside, "const x = 2;\n").unwrap();
        let mut rejected = ObservedChanges::default();
        rejected.observe(&json!({
            "type": "tool_use",
            "id": "call-2",
            "name": "write",
            "input": {"path": outside.to_string_lossy()}
        }));
        rejected.observe(&json!({
            "type": "tool_result",
            "id": "call-2",
            "name": "write",
            "status": "success",
            "result_metadata": {
                "event": "file.mutation",
                "mutation": {
                    "diff": "+const x = 2;\n",
                    "files": [
                        {"path": outside.to_string_lossy(), "outcome": "created", "sha256": sha}
                    ]
                }
            }
        }));
        let rejected_outcome = rejected.finish(
            dir.path(),
            &task,
            &FleetWorkerEventPayload::Completed {
                exit_code: Some(0),
                summary: None,
            },
            &sample_receipt(FleetTaskResult::Partial),
        );
        assert!(rejected_outcome.changed_files.is_empty());
        assert!(rejected_outcome.diff.is_none());
    }
}
