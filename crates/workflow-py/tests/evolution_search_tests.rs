use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use codewhale_workflow_py::testing::{FakeDriver, FakeReply};
use codewhale_workflow_py::{
    DriverError, ProgressEvent, SpawnedTask, TaskRequest, WorkflowDriver, WorkflowVm,
};
use serde_json::{Value, json};

const RECIPE: &str =
    include_str!("../../../.codewhale/workflows/operate_evolution_search.workflow.py");

#[derive(Clone, Copy)]
struct Verdicts {
    first_generation: &'static str,
    replay: &'static str,
    review_material: bool,
}

struct EvaluatorDriver {
    tasks: FakeDriver,
    verdicts: Verdicts,
    actions: Mutex<Vec<String>>,
}

impl EvaluatorDriver {
    fn new(verdicts: Verdicts, review: &str) -> Arc<Self> {
        let tasks = FakeDriver::new();
        tasks.on(
            "implementation plan",
            FakeReply::Complete(json!({"plan": "change one line"}).to_string()),
        );
        tasks.on("read-only", FakeReply::Complete(review.to_owned()));
        Arc::new(Self {
            tasks,
            verdicts,
            actions: Mutex::new(Vec::new()),
        })
    }

    fn actions(&self) -> Vec<String> {
        self.actions.lock().unwrap().clone()
    }

    fn writers(&self) -> Vec<TaskRequest> {
        self.tasks
            .requests()
            .into_iter()
            .filter(|request| request.write_authority.as_deref() == Some("worktree_write"))
            .collect()
    }
}

#[async_trait]
impl WorkflowDriver for EvaluatorDriver {
    async fn spawn_task(&self, request: TaskRequest) -> Result<SpawnedTask, DriverError> {
        self.tasks.spawn_task(request).await
    }

    async fn verify_candidate(&self, request: Value) -> Result<Value, DriverError> {
        let action = request["action"].as_str().unwrap();
        let id = request["candidate_id"].as_str().unwrap_or_default();
        self.actions.lock().unwrap().push(format!("{action}:{id}"));
        let status = match action {
            "summary" => return Ok(json!({"baseline_sha": "base"})),
            "stage_parent" => {
                let parent = request["parent_candidate_id"].as_str().unwrap();
                return Ok(json!({"parent_artifact_id": format!("artifact-{parent}")}));
            }
            "evaluate" if id.starts_with("cand_g0") => self.verdicts.first_generation,
            "evaluate" => "PASS",
            "replay" => self.verdicts.replay,
            other => panic!("unexpected action {other}"),
        };
        let mut receipt = json!({
            "status": status,
            "artifact_id": format!("artifact-{id}"),
            "gates": [{"passed_count": u64::from(status == "PASS")}],
            "test_count": 1,
            "changed_paths": ["candidate.py"],
            "public_failure_feedback": "case 1: expected 2, got 1",
            "review_complete": self.verdicts.review_material,
            "review_material_sha256": "material",
        });
        if self.verdicts.review_material {
            receipt["review_material"] = json!("FILE candidate.py");
        }
        Ok(receipt)
    }

    fn cancel_all(&self) {
        self.tasks.cancel_all();
    }

    fn progress(&self, event: ProgressEvent) {
        self.tasks.progress(event);
    }
}

fn approval() -> String {
    json!({"verdict": "pass", "blocking_issues": [], "advisory_notes": ["rename later"]})
        .to_string()
}

fn args() -> Value {
    json!({
        "strategy": "search",
        "brief": "Increment the input integer",
        "evaluator": {"manifestPath": "/trusted/evaluator.json"},
        "writeRoots": ["candidate.py"],
        "n": 2
    })
}

async fn run(driver: &Arc<EvaluatorDriver>, args: Value) -> Value {
    WorkflowVm::new()
        .run_script(RECIPE, args, driver.clone())
        .await
        .expect("recipe completes")
}

#[tokio::test]
async fn failed_parents_seed_a_second_generation_and_stay_a_proposal() {
    let driver = EvaluatorDriver::new(
        Verdicts {
            first_generation: "FAIL",
            replay: "PASS",
            review_material: true,
        },
        &approval(),
    );
    let out = run(&driver, args()).await;

    assert_eq!(out["winner_id"], "cand_g1_1");
    assert_eq!(out["promotion"], "proposal_only");
    assert_eq!(out["review"]["artifact_id"], "artifact-cand_g1_1");
    assert_eq!(
        out["run_trace"]["lineage_edges"],
        json!([
            {"parent": "cand_g0_1", "child": "cand_g1_1", "parent_artifact_id": "artifact-cand_g0_1"},
            {"parent": "cand_g0_2", "child": "cand_g1_2", "parent_artifact_id": "artifact-cand_g0_2"}
        ])
    );
    assert_eq!(
        driver.actions(),
        [
            "summary:",
            "evaluate:cand_g0_1",
            "evaluate:cand_g0_2",
            "stage_parent:cand_g1_1",
            "stage_parent:cand_g1_2",
            "evaluate:cand_g1_1",
            "evaluate:cand_g1_2",
            "replay:cand_g1_1",
        ]
    );
    let writers = driver.writers();
    assert_eq!(writers.len(), 4);
    assert!(writers.iter().all(|request| request.worktree
        && request.write_roots == ["candidate.py"]
        && request.label.is_some()));
    let child = writers
        .iter()
        .find(|request| request.label.as_deref() == Some("cand_g1_1"))
        .unwrap();
    assert!(child.description.contains("SEEDED PARENT: cand_g0_1"));
    assert!(child.description.contains("case 1: expected 2, got 1"));
    assert!(
        driver
            .tasks
            .requests()
            .iter()
            .filter(|request| request.write_authority.as_deref() == Some("read_only"))
            .all(|request| !request.worktree && request.allowed_tools.as_deref() == Some(&[]))
    );
}

#[tokio::test]
async fn no_winner_without_a_clean_replay_and_a_complete_passing_review() {
    let blocked =
        json!({"verdict": "pass", "blocking_issues": ["breaks NaN"], "advisory_notes": []})
            .to_string();
    for (replay, review_material, review) in [
        ("FAIL", true, approval()),
        ("PASS", false, approval()),
        ("PASS", true, blocked),
    ] {
        let driver = EvaluatorDriver::new(
            Verdicts {
                first_generation: "PASS",
                replay,
                review_material,
            },
            &review,
        );
        let out = run(&driver, args()).await;
        assert_eq!(out["winner_id"], "NONE", "{replay} {review_material}");
        assert_eq!(out["promotion"], "proposal_only");
    }
}

#[tokio::test]
async fn rejected_candidates_are_never_used_as_parents() {
    let driver = EvaluatorDriver::new(
        Verdicts {
            first_generation: "REJECTED",
            replay: "PASS",
            review_material: true,
        },
        &approval(),
    );
    let out = run(&driver, args()).await;
    assert_eq!(out["winner_id"], "NONE");
    assert_eq!(out["replay"], Value::Null);
    assert_eq!(driver.writers().len(), 2);
    assert!(
        !driver
            .actions()
            .iter()
            .any(|action| action.starts_with("stage_parent"))
    );
}

#[tokio::test]
async fn unbounded_or_unverified_requests_start_no_tasks() {
    for missing in ["evaluator", "writeRoots", "strategy", "brief"] {
        let driver = EvaluatorDriver::new(
            Verdicts {
                first_generation: "PASS",
                replay: "PASS",
                review_material: true,
            },
            &approval(),
        );
        let mut request = args();
        request.as_object_mut().unwrap().remove(missing);
        WorkflowVm::new()
            .run_script(RECIPE, request, driver.clone())
            .await
            .expect_err(missing);
        assert_eq!(driver.tasks.spawn_count(), 0);
        assert!(driver.actions().is_empty());
    }
}
