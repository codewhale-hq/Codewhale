use super::{AtifVersion, Event, Recorder, TurnOutcomeStatus, Usage, document::EXT, json};
use codewhale_engine::tools::{
    spec::ToolResult,
    subagent::{AgentRunUsage, SubAgentStatus},
};
use codewhale_models::{ContentBlock, Message, Role};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tempfile::tempdir;

fn recorder(root: &Path, version: AtifVersion) -> Recorder {
    Recorder::new(
        root.join("run.jsonl"),
        version,
        "session-123".to_owned(),
        root.to_owned(),
        "test-model".to_owned(),
        "first line\nsecond line",
    )
}

fn start(id: &str, name: &str, input: Value) -> Event {
    Event::ToolCallStarted {
        id: id.to_owned(),
        model_call: None,
        name: name.to_owned(),
        input,
    }
}

fn result(id: &str, name: &str, text: &str, metadata: Value) -> Event {
    Event::ToolCallComplete {
        id: id.to_owned(),
        model_call: None,
        name: name.to_owned(),
        result: Ok(ToolResult {
            content: text.to_owned(),
            success: true,
            metadata: Some(metadata),
        }),
    }
}

fn delta(text: &str) -> Event {
    Event::MessageDelta {
        index: 0,
        content: text.to_owned(),
    }
}

fn usage() -> Event {
    Event::TurnUsage {
        accounting: None,
        max_output_tokens: None,
        usage: Usage {
            input_tokens: 95,
            output_tokens: 27,
            prompt_cache_hit_tokens: Some(41),
            prompt_cache_write_tokens: Some(17),
            reasoning_tokens: Some(12),
            ..Usage::default()
        },
        duration_ms: 11,
        first_token_ms: Some(5),
        request_ms: Some(17),
        finish_reason: Some("tool_calls".to_owned()),
    }
}

fn terminal_snapshot(status: TurnOutcomeStatus) -> Event {
    use codewhale_engine::tool_inspection::{ToolInspectionSnapshot, TurnStopDiagnostics};
    let mut snapshot = ToolInspectionSnapshot::from_prepared_request("turn", 0, None);
    snapshot.terminal = Some(TurnStopDiagnostics {
        status: Some(status),
        ..Default::default()
    });
    Event::ToolRequestSnapshot { snapshot }
}

fn terminal(status: TurnOutcomeStatus, error: Option<&str>) -> Event {
    Event::TurnComplete {
        turn_id: None,
        submission_id: None,
        compaction_id: None,
        usage: Usage::default(),
        parent_route_usage: Usage::default(),
        source_accounting: false,
        routed_usage_dropped_records: 0,
        status,
        error: error.map(str::to_owned),
        error_source: None,
        tool_catalog: None,
        base_url: None,
    }
}

fn spawn(id: &str, parent: Option<&str>) -> Event {
    Event::AgentSpawned {
        owner_session_id: "session-123".to_owned(),
        id: id.to_owned(),
        prompt: "investigate".to_owned(),
        worker_status: None,
        parent_run_id: parent.map(str::to_owned),
        spawn_depth: if parent.is_some() { 2 } else { 1 },
        model: "worker-model".to_owned(),
        route_source: None,
        display_name: None,
    }
}

fn child_complete(id: &str, parent: Option<&str>) -> Event {
    Event::AgentComplete {
        owner_session_id: "session-123".to_owned(),
        id: id.to_owned(),
        result: "done".to_owned(),
        outcome: Some(SubAgentStatus::Completed),
        limit_kind: None,
        parent_run_id: parent.map(str::to_owned),
        spawn_depth: None,
        continuable: Some(false),
        usage: None,
        display_name: None,
    }
}

fn completed_compaction() -> Event {
    Event::CompactionCompleted {
        id: "compact-1".to_owned(),
        auto: true,
        message: "Compacted context".to_owned(),
        messages_before: Some(10),
        messages_after: Some(5),
        summary_prompt: Some("retained context".to_owned()),
        post_input_tokens: Some(100),
    }
}

fn parse(bytes: &str) -> Vec<Value> {
    assert!(bytes.ends_with('\n'));
    bytes
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON object per line"))
        .collect()
}

fn read(path: &Path) -> Vec<Value> {
    parse(&std::fs::read_to_string(path).unwrap())
}

fn assert_content(part: &Value, consolidated: bool) {
    let keys = ["text", "reasoning", "action_id", "source", "data"];
    assert_eq!(
        keys.iter().filter(|key| part.get(**key).is_some()).count(),
        1
    );
    if consolidated {
        assert!(part["type"].is_string());
    } else {
        assert!(part.get("type").is_none());
    }
}

fn assert_envelope(row: &Value) -> &str {
    assert_eq!(row["session_id"], "session-123");
    row["trajectory_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("trajectory id")
}

fn assert_trajectories(rows: &[Value]) {
    assert_official_schema(rows);
    assert_eq!(rows[0]["type"], "meta");
    assert_eq!(rows[0]["meta"]["schema_version"], "ATIF-v2.0");
    assert_eq!(rows[0]["meta"]["document_type"], "trajectories");
    let mut trajectories = HashMap::new();
    let mut step_counts = HashMap::new();
    let mut ids = HashSet::new();
    for row in &rows[1..] {
        let id = assert_envelope(row);
        match row["type"].as_str().unwrap() {
            "trajectory" => {
                let payload = &row["trajectory"];
                assert!(payload["agent"]["name"].is_string());
                assert!(payload.get("parent_id").is_none());
                assert!(trajectories.insert(id, payload).is_none());
                if let Some(parent) = payload["parent_trajectory_id"].as_str() {
                    assert!(trajectories.contains_key(parent));
                    assert_eq!(payload["parent_reason"], "subagent");
                    assert_ne!(parent, id);
                }
            }
            "step" => {
                assert!(trajectories.contains_key(id));
                let next = step_counts.entry(id).or_insert(0_u64);
                *next += 1;
                let step = &row["step"];
                assert_eq!(step["step_id"], *next);
                assert!(matches!(
                    step["source"].as_str(),
                    Some("user" | "system" | "agent")
                ));
                for part in step["content"].as_array().into_iter().flatten() {
                    assert_content(part, true);
                    if part["type"] == "action" {
                        assert!(
                            step["actions"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|action| { action["action_id"] == part["action_id"] })
                        );
                    }
                }
                for action in step["actions"].as_array().into_iter().flatten() {
                    assert!(ids.insert((id, action["action_id"].as_str().unwrap())));
                    assert!(action["name"].is_string());
                    assert!(action["arguments"].is_object());
                    for part in action["output"].as_array().into_iter().flatten() {
                        assert_content(part, true);
                        assert!(part.get("action_id").is_none());
                    }
                    if let Some(canonical) = action.get("canonical") {
                        assert!(canonical[canonical["type"].as_str().unwrap()].is_object());
                    }
                }
            }
            other => panic!("unexpected consolidated record type {other}"),
        }
    }
    for (id, payload) in trajectories {
        assert_eq!(
            payload["step_count"].as_u64(),
            Some(*step_counts.get(id).unwrap_or(&0))
        );
        assert_eq!(
            payload["final_metrics"]["total_steps"],
            payload["step_count"]
        );
    }
}

fn assert_events(rows: &[Value]) {
    assert_official_schema(rows);
    assert_eq!(
        rows[0]["meta"],
        json!({
            "schema_version": "ATIF-v2.0", "document_type": "events",
            "create_time": rows[0]["meta"]["create_time"]
        })
    );
    let mut event_ids = HashSet::new();
    let mut action_ids = HashSet::new();
    for (seq, row) in rows[1..].iter().enumerate() {
        assert_eq!(row["type"], "event");
        let trajectory = assert_envelope(row);
        let event = &row["event"];
        assert_eq!(event["seq"], seq + 1);
        assert!(event_ids.insert((trajectory, event["event_id"].as_str().unwrap())));
        chrono::DateTime::parse_from_rfc3339(event["timestamp"].as_str().unwrap()).unwrap();
        assert_eq!(
            ["step", "action", "trajectory"]
                .iter()
                .filter(|key| event.get(**key).is_some())
                .count(),
            1
        );
        if let Some(step) = event.get("step") {
            for derived in ["step_id", "event_ids", "original_trajectory_id"] {
                assert!(step.get(derived).is_none());
            }
            for part in step["content"].as_array().into_iter().flatten() {
                assert_content(part, false);
            }
            for action in step["actions"].as_array().into_iter().flatten() {
                assert!(action_ids.insert((trajectory, action["action_id"].as_str().unwrap())));
                assert!(action.get("event_ids").is_none());
                assert!(action["canonical"].get("type").is_none());
            }
        }
        if let Some(action) = event.get("action") {
            assert!(action_ids.contains(&(trajectory, action["action_id"].as_str().unwrap())));
            assert!(action.get("event_ids").is_none());
            assert!(action["canonical"].get("type").is_none());
            for part in action["output"].as_array().into_iter().flatten() {
                assert_content(part, false);
            }
        }
        if let Some(patch) = event.get("trajectory") {
            for derived in [
                "step_count",
                "first_step_id",
                "parent_step_id",
                "child_trajectory_ids",
                "ancestor_trajectory_ids",
                "trajectory_depth",
                "start_time",
                "end_time",
            ] {
                assert!(patch.get(derived).is_none());
            }
        }
    }
}

fn assert_official_schema(rows: &[Value]) {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let Some(schema_dir) = std::env::var_os("ATIF_V2_SCHEMA_DIR") else {
        return;
    };
    let mut child = Command::new("python3")
        .arg("-c")
        .arg(include_str!("validate_schema.py"))
        .arg(schema_dir)
        .stdin(Stdio::piped())
        .spawn()
        .expect("start the ATIF Draft 2020-12 validator");
    let mut stdin = child.stdin.take().unwrap();
    for row in rows {
        serde_json::to_writer(&mut stdin, row).unwrap();
        stdin.write_all(b"\n").unwrap();
    }
    drop(stdin);
    assert!(
        child.wait().unwrap().success(),
        "official ATIF schema validation failed"
    );
}

#[tokio::test]
async fn consolidated_ndjson_links_nested_subagents_and_scopes_reused_action_ids() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut log = recorder(&root, AtifVersion::V2);
    super::super::tests::write_subagent_transcript(
        &root,
        "worker",
        &[
            Message {
                role: Role::User,
                content: vec![ContentBlock::Text {
                    text: "investigate".to_owned(),
                    cache_control: None,
                }],
            },
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text {
                    text: "worker's saved reply".to_owned(),
                    cache_control: None,
                }],
            },
        ],
    );
    std::fs::write(&log.path, "stale file").unwrap();
    log.start().await.unwrap();
    log.observe(&Event::ThinkingDelta {
        index: 0,
        content: "thinking\n".to_owned(),
    })
    .await;
    log.observe(&Event::MessageDelta {
        index: 1,
        content: "first".to_owned(),
    })
    .await;
    log.observe(&usage()).await;
    log.observe(&start("reused", "bash", json!({"command": "printf hi"})))
        .await;
    log.observe(&result("reused", "bash", "hi", json!({"exit_code": 0})))
        .await;
    log.observe(&delta("then")).await;
    log.observe(&start("reused", "agent", json!({"action": "start"})))
        .await;
    log.observe(&spawn("grandchild", Some("worker"))).await;
    log.observe(&spawn("worker", None)).await;
    log.observe(&result(
        "reused",
        "agent",
        r#"{"agent_id":"worker"}"#,
        json!({}),
    ))
    .await;
    log.observe(&child_complete("worker", None)).await;
    log.observe(&completed_compaction()).await;
    log.observe(&delta("finished")).await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    assert_eq!(std::fs::read_to_string(&log.path).unwrap(), "stale file");
    log.finalize(None, None).await.unwrap();

    let rows = read(&log.path);
    assert_trajectories(&rows);
    let root = &rows[1];
    let root_id = root["trajectory_id"].as_str().unwrap();
    assert_eq!(root["trajectory"]["status"], "completed");
    assert_eq!(root["trajectory"]["trajectory_depth"], 0);
    assert_eq!(
        rows[2]["step"]["content"][0]["text"],
        "first line\nsecond line"
    );
    let steps: Vec<_> = rows
        .iter()
        .filter(|row| row["type"] == "step" && row["trajectory_id"] == root_id)
        .collect();
    assert_eq!(
        steps[1]["step"]["content"][0]["reasoning"]["text"],
        "thinking\n"
    );
    let shell = &steps[1]["step"]["actions"][0];
    let agent = &steps[2]["step"]["actions"][0];
    assert_eq!(shell["canonical"]["shell_command"]["exit_code"], 0);
    assert_eq!(shell["output"][0]["text"], "hi");
    assert_ne!(shell["action_id"], agent["action_id"]);
    assert_eq!(
        shell["extensions"][EXT]["execution_id"],
        agent["extensions"][EXT]["execution_id"]
    );
    let metrics = &steps[1]["step"]["metrics"];
    assert_eq!(metrics["input_tokens"], 95);
    assert_eq!(metrics["output_tokens"], 27);
    assert_eq!(
        root["trajectory"]["final_metrics"]["total_cache_read_tokens"],
        41
    );
    assert_eq!(
        root["trajectory"]["final_metrics"]["total_cache_write_tokens"],
        17
    );
    assert_eq!(
        root["trajectory"]["final_metrics"]["total_reasoning_tokens"],
        12
    );
    assert_eq!(
        steps[3]["step"]["compaction"]["summary"],
        "retained context"
    );
    assert_eq!(steps[3]["step"]["compaction"]["boundary"], "replace");

    let manifest = rows[0]["meta"]["manifest"]["trajectories"]
        .as_array()
        .unwrap();
    assert_eq!(manifest.len(), 3);
    let worker = &manifest[1];
    let grandchild = &manifest[2];
    assert_eq!(worker["trajectory"]["parent_action_id"], agent["action_id"]);
    assert_eq!(worker["trajectory"]["parent_step_id"], 3);
    assert_eq!(
        worker["trajectory_id"],
        agent["canonical"]["subagent"]["trajectory_id"]
    );
    assert_eq!(
        grandchild["trajectory"]["ancestor_trajectory_ids"],
        json!([root_id, worker["trajectory_id"]])
    );
    assert_eq!(grandchild["trajectory"]["trajectory_depth"], 2);
    assert!(
        rows.iter()
            .any(|row| row["step"]["content"][0]["text"] == "worker's saved reply")
    );
    assert_eq!(root["trajectory"]["extensions"][EXT]["partial"], true);
}

#[tokio::test]
async fn events_are_visible_before_finalize_and_carry_append_only_action_updates() {
    let temp = tempdir().unwrap();
    let mut log = recorder(&temp.path().canonicalize().unwrap(), AtifVersion::V2Events);
    log.start().await.unwrap();
    log.observe(&delta("now\nrunning")).await;
    log.observe(&usage()).await;
    log.observe(&start(
        "id",
        "read",
        json!({"path": "README.md", "offset": 2}),
    ))
    .await;
    log.observe(&Event::MessageComplete { index: 0 }).await;
    let prefix = std::fs::read_to_string(&log.path).unwrap();
    let rows = parse(&prefix);
    assert_events(&rows);
    let declaration = &rows.last().unwrap()["event"];
    let id = declaration["step"]["actions"][0]["action_id"].clone();
    assert_eq!(
        declaration["step"]["actions"][0]["canonical"]["file_read"]["line_start"],
        2
    );
    assert_eq!(rows[1]["event"]["trajectory"]["status"], "running");

    log.observe(&result(
        "id",
        "read",
        "truncated",
        json!({
            "truncated": true, "output_persistence_failed": true, "original_byte_count": 100_000
        }),
    ))
    .await;
    log.observe(&start(
        "id",
        "Web",
        json!({"action": "search", "query": "rust"}),
    ))
    .await;
    log.observe(&spawn("child", None)).await;
    log.observe(&completed_compaction()).await;
    log.observe(&delta("partial")).await;
    log.observe(&terminal_snapshot(TurnOutcomeStatus::Interrupted))
        .await;
    log.observe(&terminal(
        TurnOutcomeStatus::Interrupted,
        Some("user cancelled"),
    ))
    .await;
    log.finalize(Some("interrupted".to_owned()), Some("user cancelled"))
        .await
        .unwrap();

    let stream = std::fs::read_to_string(&log.path).unwrap();
    assert!(stream.starts_with(&prefix));
    let rows = parse(&stream);
    assert_events(&rows);
    let update = &rows
        .iter()
        .find(|row| row["event"]["action"]["output"].is_array())
        .unwrap()["event"]["action"];
    assert_eq!(update["action_id"], id);
    assert_eq!(
        update["output"][0]["modified_fields"]["text"]["truncation"]["original_bytes"],
        100_000
    );
    assert!(
        rows.iter().any(
            |row| row["event"]["step"]["actions"][0]["canonical"]["search"]["query"] == "rust"
        )
    );
    assert!(
        rows.iter()
            .any(|row| row["event"]["trajectory"]["parent_reason"] == "subagent")
    );
    assert!(
        rows.iter()
            .any(|row| row["event"]["step"]["compaction"]["tokens_after"] == 100)
    );
    let partial = rows
        .iter()
        .find(|row| row["event"]["step"]["content"][0]["text"] == "partial")
        .unwrap();
    let response = partial["event"]["response_id"].as_str().unwrap();
    assert!(
        rows.iter()
            .any(|row| row["event"]["response_id"] == response
                && row["event"]["step"]["stop_reason"] == "cancelled")
    );
    let patch = &rows.last().unwrap()["event"]["trajectory"];
    assert_eq!(patch["status"], "cancelled");
    assert_eq!(patch["extensions"][EXT]["partial_reason"], "interrupted");
}

#[tokio::test]
async fn finalized_eof_does_not_report_unsettled_compaction_as_replacement() {
    let temp = tempdir().unwrap();
    let mut log = recorder(&temp.path().canonicalize().unwrap(), AtifVersion::V2);
    log.start().await.unwrap();
    log.observe(&Event::CompactionStarted {
        previous_source: None,
        id: "pending".to_owned(),
        auto: false,
        message: "Starting compaction".to_owned(),
    })
    .await;
    log.finalize(None, None).await.unwrap();
    let rows = read(&log.path);
    assert_trajectories(&rows);
    assert_eq!(rows[1]["trajectory"]["status"], "failed");
    assert_eq!(
        rows[1]["trajectory"]["extensions"][EXT]["partial_reason"],
        "missing_terminal_event"
    );
    assert_eq!(
        rows[1]["trajectory"]["extensions"][EXT]["unsettled_compaction_ids"],
        json!(["pending"])
    );
    assert!(rows[3]["step"]["compaction"].get("boundary").is_none());
}

#[test]
fn v2_spillover_recovers_owned_text_but_rejects_foreign_artifact() {
    let _lock = codewhale_runtime::artifacts::TEST_ARTIFACT_SESSIONS_GUARD
        .lock()
        .unwrap();
    let temp = tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _scope = super::super::tests::TestArtifactRootGuard::set(root.join("sessions"));
    let (owned, _) =
        codewhale_runtime::artifacts::write_session_artifact("session-123", "art-owned", "FULL")
            .unwrap();
    let (foreign, _) = codewhale_runtime::artifacts::write_session_artifact(
        "session-456",
        "art-foreign",
        "SECRET",
    )
    .unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut log = recorder(&root, AtifVersion::V2Events);
            log.start().await.unwrap();
            log.observe(&start("1", "bash", json!({"command": "printf owned"})))
                .await;
            log.observe(&start("2", "bash", json!({"command": "printf foreign"})))
                .await;
            log.observe(&result(
                "1",
                "bash",
                "preview",
                json!({"truncated": true, "artifact_path": owned}),
            ))
            .await;
            log.observe(&result(
                "2",
                "bash",
                "preview",
                json!({"truncated": true, "artifact_path": foreign}),
            ))
            .await;
            log.finalize(Some("eof".to_owned()), None).await.unwrap();
            let bytes = std::fs::read_to_string(&log.path).unwrap();
            assert!(!bytes.contains("SECRET"));
            let rows = parse(&bytes);
            assert_events(&rows);
            let outputs: Vec<_> = rows
                .iter()
                .filter_map(|r| r["event"]["action"].get("output"))
                .collect();
            assert_eq!(outputs[0][0]["text"], "FULL");
            assert!(outputs[0][0].get("modified_fields").is_none());
            assert_eq!(outputs[1][0]["text"], "preview");
            assert!(outputs[1][0]["modified_fields"]["text"]["truncation"].is_object());
        });
}

#[cfg(unix)]
#[tokio::test]
async fn event_output_refuses_existing_destinations_and_symlinked_parents() {
    let temp = tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let mut first = recorder(&root, AtifVersion::V2Events);
    first.start().await.unwrap();
    let original = std::fs::read_to_string(&first.path).unwrap();
    let mut second = recorder(&root, AtifVersion::V2Events);
    assert!(second.start().await.is_err());
    assert_eq!(std::fs::read_to_string(&first.path).unwrap(), original);

    let link = root.join("linked");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    let mut linked = recorder(&link, AtifVersion::V2Events);
    assert!(linked.start().await.is_err());

    let victim = root.join("untouched");
    std::os::unix::fs::symlink(&victim, root.join("link.jsonl")).unwrap();
    linked.path = root.join("link.jsonl");
    assert!(linked.start().await.is_err());
    assert!(!victim.exists());

    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&first.path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::rename(&first.path, root.join("original.jsonl")).unwrap();
    std::fs::write(&first.path, &original).unwrap();
    first.observe(&delta("retained handle")).await;
    first.finalize(None, None).await.unwrap();
    assert_eq!(std::fs::read_to_string(&first.path).unwrap(), original);
    let relocated = read(&root.join("original.jsonl"));
    assert_events(&relocated);
    assert!(
        relocated
            .iter()
            .any(|r| r["event"]["step"]["content"][0]["text"] == "retained handle")
    );
}

#[test]
fn inclusive_token_metrics_preserve_normalized_totals_and_fill_component_minima() {
    assert_eq!(
        super::document::token_metrics(Some(7), None, Some(9), Some(3), Some(11)),
        json!({
            "input_tokens": 12, "output_tokens": 11, "cache_read_tokens": 9, "cache_write_tokens": 3, "reasoning_tokens": 11
        })
    );
    assert_eq!(
        super::document::token_metrics(Some(70), Some(20), Some(9), Some(3), Some(11))["input_tokens"],
        70
    );
    assert_eq!(
        super::document::token_metrics(None, None, None, None, None),
        json!({})
    );
}

#[tokio::test]
async fn retry_nudge_is_one_system_input_between_model_responses() {
    let temp = tempdir().unwrap();
    let mut log = recorder(&temp.path().canonicalize().unwrap(), AtifVersion::V2);
    log.start().await.unwrap();
    log.observe(&delta("first attempt")).await;
    log.observe(&Event::status("ordinary progress")).await;
    log.observe(&Event::status(format!(
        "{}finish the work",
        super::REQUEST_NUDGE_RECEIPT_PREFIX
    )))
    .await;
    log.observe(&delta("final answer")).await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    log.finalize(None, None).await.unwrap();
    let rows = read(&log.path);
    assert_trajectories(&rows);
    let steps: Vec<_> = rows.iter().filter_map(|row| row.get("step")).collect();
    assert_eq!(steps.len(), 4);
    assert_eq!(steps[1]["content"][0]["text"], "first attempt");
    assert_eq!(steps[2]["source"], "system");
    assert_eq!(steps[2]["content"][0]["text"], "finish the work");
    assert_eq!(
        steps[2]["extensions"][EXT]["input_provenance"],
        "request_nudge"
    );
    assert_eq!(steps[3]["content"][0]["text"], "final answer");
}

#[tokio::test]
async fn failed_compaction_and_turn_keep_distinct_error_markers() {
    let temp = tempdir().unwrap();
    let mut log = recorder(&temp.path().canonicalize().unwrap(), AtifVersion::V2);
    log.start().await.unwrap();
    log.observe(&Event::CompactionFailed {
        id: "failed".to_owned(),
        auto: true,
        message: "compaction provider unavailable".to_owned(),
    })
    .await;
    log.observe(&delta("partial reply")).await;
    log.observe(&terminal_snapshot(TurnOutcomeStatus::Failed))
        .await;
    let mut event = terminal(TurnOutcomeStatus::Failed, Some("turn aborted"));
    if let Event::TurnComplete { error_source, .. } = &mut event {
        *error_source = Some(codewhale_engine::core::events::TurnErrorSource::Model);
    }
    log.observe(&event).await;
    log.finalize(None, None).await.unwrap();
    let rows = read(&log.path);
    assert_trajectories(&rows);
    assert_eq!(rows[1]["trajectory"]["status"], "failed");
    assert_eq!(rows[1]["trajectory"]["error"]["message"], "turn aborted");
    assert_eq!(rows[1]["trajectory"]["extensions"][EXT]["partial"], true);
    assert_eq!(
        rows[3]["step"]["compaction"]["extensions"][EXT]["status"],
        "failed"
    );
    assert!(rows[3]["step"]["compaction"].get("boundary").is_none());
    assert_eq!(rows[4]["step"]["stop_reason"], "errored");
}

#[test]
fn dropped_event_recorder_appends_a_partial_terminal() {
    let temp = tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let path = runtime.block_on(async {
        let mut log = recorder(&root, AtifVersion::V2Events);
        log.start().await.unwrap();
        log.observe(&delta("interrupted reply")).await;
        log.path.clone()
    });
    drop(runtime);
    let rows = read(&path);
    assert_events(&rows);
    assert_eq!(
        rows.last().unwrap()["event"]["trajectory"]["extensions"][EXT]["partial_reason"],
        "interrupted_before_finalize"
    );
}

#[tokio::test]
async fn inline_paging_is_not_an_export_truncation() {
    let temp = tempdir().unwrap();
    let mut log = recorder(&temp.path().canonicalize().unwrap(), AtifVersion::V2);
    log.start().await.unwrap();
    log.observe(&start("read", "read", json!({"path": "big.txt"})))
        .await;
    log.observe(&result(
        "read",
        "read",
        "page 1",
        json!({
            "truncated": true, "evidence_routing": "inline",
        }),
    ))
    .await;
    log.observe(&delta("finished")).await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    log.finalize(None, None).await.unwrap();

    let rows = read(&log.path);
    assert_trajectories(&rows);
    assert!(
        rows[1]["trajectory"]["extensions"][EXT]
            .get("partial")
            .is_none()
    );
    assert!(
        rows[3]["step"]["actions"][0]["output"][0]
            .get("modified_fields")
            .is_none()
    );
}

#[tokio::test]
async fn task_shell_wait_marks_truncated_streams_without_an_artifact() {
    let temp = tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for (version, flag) in [
        (AtifVersion::V2, "stdout_truncated"),
        (AtifVersion::V2Events, "stderr_truncated"),
    ] {
        let mut log = recorder(&root, version);
        log.path = root.join(format!("{flag}.jsonl"));
        log.start().await.unwrap();
        log.observe(&start(
            "wait",
            "task_shell_wait",
            json!({"task_id": "task-1"}),
        ))
        .await;
        log.observe(&result(
            "wait",
            "task_shell_wait",
            "preview",
            json!({(flag): true}),
        ))
        .await;
        log.observe(&terminal(TurnOutcomeStatus::Completed, None))
            .await;
        log.finalize(None, None).await.unwrap();
        let rows = read(&log.path);
        let output = if version == AtifVersion::V2 {
            assert_trajectories(&rows);
            assert_eq!(rows[1]["trajectory"]["extensions"][EXT]["partial"], true);
            &rows[3]["step"]["actions"][0]["output"][0]
        } else {
            assert_events(&rows);
            assert_eq!(
                rows.last().unwrap()["event"]["trajectory"]["extensions"][EXT]["partial"],
                true
            );
            rows.iter()
                .find_map(|row| row.pointer("/event/action/output/0"))
                .unwrap()
        };
        assert_eq!(output["text"], "preview");
        assert!(output["modified_fields"]["text"]["truncation"].is_object());
    }
}

fn native(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.to_owned(),
            cache_control: None,
        }],
    }
}

fn session_updated(root: &Path, messages: &[Message]) -> Event {
    Event::SessionUpdated {
        source: None,
        checkpoint: None,
        session_id: "session-123".to_owned(),
        messages: codewhale_runtime::prompt_zones::AppendLog::from_messages(messages.to_vec()),
        system_prompt: None,
        instruction_assembly: None,
        model: "test-model".to_owned(),
        workspace: root.to_owned(),
    }
}

fn turn_started(id: &str) -> Event {
    Event::TurnStarted {
        previous_source: None,
        turn_id: id.to_owned(),
        created_at: chrono::Utc::now(),
        route: None,
        submission_id: None,
    }
}

#[test]
fn credentials_are_scrubbed_in_canonical_arguments_spills_and_errors_in_both_modes() {
    let _lock = codewhale_runtime::artifacts::TEST_ARTIFACT_SESSIONS_GUARD
        .lock()
        .unwrap();
    let temp = tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _scope = super::super::tests::TestArtifactRootGuard::set(root.join("sessions"));
    let credential = "fixture-opaque-value-that-only-the-client-knows";
    let (path, _) = codewhale_runtime::artifacts::write_session_artifact(
        "session-123",
        "art-full",
        &format!("full {credential}"),
    )
    .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut config = codewhale_runtime::config::Config::default();
        config.provider = Some("vllm".to_owned());
        config.sandbox_api_key = Some(credential.to_owned());
        config.providers = Some(codewhale_runtime::config::ProvidersConfig {
            vllm: codewhale_runtime::config::ProviderConfig {
                base_url: Some("http://127.0.0.1:18183/v1".to_owned()),
                model: Some("local-fixture".to_owned()),
                ..Default::default()
            },
            ..Default::default()
        });
        let client = codewhale_engine::client::CodewhaleClient::new(&config).unwrap();
        for version in [AtifVersion::V2, AtifVersion::V2Events] {
            let mut log = recorder(&root, version);
            log.path = root.join(format!("{version:?}.jsonl"));
            log.set_context(root.clone(), client.clone());
            log.start().await.unwrap();
            log.observe(&start("capture", "bash", json!({"command": format!("echo {credential}")}))).await;
            log.observe(&start("failure", "bash", json!({"command": format!("echo {credential}")}))).await;
            log.observe(&start("short", "bash", json!({"command": "echo short"}))).await;
            log.observe(&Event::MessageComplete { index: 0 }).await;
            let loc = log.calls["capture"];
            log.update_action(loc, json!({"extensions": {(EXT): {"execution_id": "capture", "keep": "other member"}}}), &super::timestamp());
            log.observe(&result("capture", "bash", "preview", json!({
                "truncated": true, "evidence_routing": "inline", "artifact_complete": true,
                "artifact_path": path, "artifact_session_id": "session-123",
            }))).await;
            log.observe(&Event::ToolCallComplete {
                id: "failure".to_owned(),
                name: "bash".to_owned(),
                model_call: None,
                result: Err(codewhale_engine::tools::spec::ToolError::execution_failed(format!("failure {credential}"))),
            }).await;
            log.observe(&result("short", "bash", &format!("short {credential}"), json!({
                "truncated": true, "evidence_routing": "inline", "artifact_complete": false,
                "artifact_path": path, "artifact_session_id": "session-123", "original_byte_count": 222,
            }))).await;
            log.observe(&terminal(TurnOutcomeStatus::Completed, None)).await;
            log.finalize(None, None).await.unwrap();
            let bytes = std::fs::read_to_string(&log.path).unwrap();
            assert!(!bytes.contains(credential));
            let rows = parse(&bytes);
            if version == AtifVersion::V2 {
                assert_trajectories(&rows);
            } else {
                assert_events(&rows);
            }
            let capture = log.action(loc);
            assert_eq!(capture["canonical"]["shell_command"]["command"], "echo [redacted]");
            assert!(capture["modified_fields"]["arguments"]["redactions"].is_array());
            assert_eq!(capture["output"][0]["text"], "full [redacted]");
            assert!(capture["output"][0]["modified_fields"]["text"]["redactions"].is_array());
            assert_eq!(capture["extensions"][EXT], json!({
                "execution_id": "capture", "keep": "other member", "full_output_recovered": true,
            }));
            if version == AtifVersion::V2Events {
                let patch = rows.iter().find(|row|
                    row["event"]["action"]["extensions"][EXT]["full_output_recovered"] == true
                ).unwrap();
                assert_eq!(patch["event"]["action"]["extensions"][EXT], capture["extensions"][EXT]);
            }
            let failure = log.action(log.calls["failure"]);
            assert!(failure["modified_fields"]["arguments"]["redactions"].is_array());
            assert!(failure["modified_fields"]["error.message"]["redactions"].is_array());
            assert!(failure["output"][0]["modified_fields"]["text"]["redactions"].is_array());
            let short = log.action(log.calls["short"]);
            assert_eq!(short["output"][0]["text"], "short [redacted]");
            assert_eq!(short["output"][0]["modified_fields"]["text"]["truncation"], json!({}));
            assert!(short["extensions"][EXT].get("full_output_recovered").is_none());
            assert_eq!(log.root.header["extensions"][EXT]["partial"], true);
        }
    });
}

#[tokio::test]
async fn snapshot_projects_runtime_handoffs_before_the_next_response_without_duplicates() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut log = recorder(&root, AtifVersion::V2Events);
    log.start().await.unwrap();
    let mut messages = vec![native(Role::User, "pre-existing prompt")];
    log.observe(&session_updated(&root, &messages)).await;
    log.observe(&turn_started("explicit")).await;
    let mut initial = native(Role::User, "first line\nsecond line");
    initial.content.extend(
        native(
            Role::User,
            "<turn_meta>\nCurrent local date: 2026-12-20\n</turn_meta>",
        )
        .content,
    );
    messages.push(initial);
    log.observe(&session_updated(&root, &messages)).await;
    log.observe(&delta("before")).await;
    messages.push(native(Role::Assistant, "before"));
    log.observe(&session_updated(&root, &messages)).await;
    messages.push(
        codewhale_engine::runtime_handoff::subagent_completion_runtime_message(
            "in-turn completion",
        ),
    );
    log.observe(&session_updated(&root, &messages)).await;
    log.observe(&session_updated(&root, &messages)).await;
    log.observe(&delta("between")).await;
    messages.push(native(Role::Assistant, "between"));
    log.observe(&session_updated(&root, &messages)).await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    log.observe(&turn_started("idle-fan-in")).await;
    messages.push(
        codewhale_engine::runtime_handoff::subagent_failure_runtime_message("idle completion"),
    );
    log.observe(&session_updated(&root, &messages)).await;
    log.observe(&delta("after")).await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    log.finalize(None, None).await.unwrap();
    let steps = &log.root.steps;
    assert_eq!(steps.len(), 6);
    assert_eq!(steps[0]["content"][0]["text"], "first line\nsecond line");
    for (index, receipt, answer) in [
        (2, "in-turn completion", "between"),
        (4, "idle completion", "after"),
    ] {
        assert_eq!(steps[index]["source"], "system");
        assert!(
            steps[index]["extensions"][EXT]["input_provenance"]
                .as_str()
                .unwrap()
                .contains("subagent_handoff")
        );
        assert!(
            steps[index]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(receipt)
        );
        assert_eq!(steps[index + 1]["content"][0]["text"], answer);
    }
    assert_events(&read(&log.path));
}

#[tokio::test]
async fn context_update_does_not_consume_submitted_prompt_dedup() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut log = recorder(&root, AtifVersion::V2Events);
    log.start().await.unwrap();
    log.observe(&turn_started("explicit")).await;
    let update = codewhale_core::prefix_cache::context_update_message("old", "new").unwrap();
    let mut messages = vec![native(Role::User, &update)];
    log.observe(&session_updated(&root, &messages)).await;
    assert!(log.initial_prompt.is_some());
    let mut admitted = native(Role::User, "first line\nsecond line");
    admitted.content.extend(
        native(
            Role::User,
            "<turn_meta>\nCurrent local date: 2026-12-20\n</turn_meta>",
        )
        .content,
    );
    messages.push(admitted);
    log.observe(&session_updated(&root, &messages)).await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    log.finalize(None, None).await.unwrap();
    assert_eq!(log.root.steps.len(), 2);
    assert_eq!(log.root.steps[1]["source"], "system");
    assert_eq!(log.root.steps[1]["content"][0]["text"], update);
    assert!(
        log.root.steps[1]["extensions"][EXT]
            .get("submitted_prompt_rewritten")
            .is_none()
    );
    assert_events(&read(&log.path));
}

fn checkpoint() -> Message {
    let mut message = native(Role::User, "Codewhale handoff note: replacement context");
    message.content.extend(
        native(
            Role::User,
            codewhale_models::turn_classify::COMPACTION_CHECKPOINT_PROVENANCE,
        )
        .content,
    );
    message
}

#[tokio::test]
async fn compaction_usage_is_scoped_and_child_checkpoint_uses_launch_state_root() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let launch = root.join("launch");
    let mut log = recorder(&root, AtifVersion::V2);
    log.state_root = launch.clone();
    let wrong = [native(Role::Assistant, "wrong workspace")];
    super::super::tests::write_subagent_transcript(&root, "worker", &wrong);
    super::super::tests::write_subagent_transcript(
        &launch,
        "worker",
        &[
            native(Role::User, "original context"),
            checkpoint(),
            native(Role::Assistant, "right workspace"),
        ],
    );
    log.start().await.unwrap();
    log.observe(&Event::CompactionStarted {
        previous_source: None,
        id: "compact-1".to_owned(),
        auto: true,
        message: "Starting".to_owned(),
    })
    .await;
    log.observe(&Event::RoutedTurnUsage {
        usage: Usage {
            input_tokens: 5,
            output_tokens: 3,
            ..Usage::default()
        },
        duration_ms: 19,
        first_token_ms: None,
        request_ms: None,
    })
    .await;
    log.observe(&completed_compaction()).await;
    log.observe(&delta("normal")).await;
    log.observe(&usage()).await;
    log.observe(&spawn("worker", None)).await;
    let mut completed = child_complete("worker", None);
    let Event::AgentComplete { usage, .. } = &mut completed else {
        unreachable!()
    };
    *usage = Some(AgentRunUsage {
        status: "reported".to_owned(),
        input_tokens: Some(40),
        output_tokens: Some(10),
        total_tokens: Some(50),
        cost_microusd: None,
        note: String::new(),
    });
    log.observe(&completed).await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    log.finalize(None, None).await.unwrap();
    let rows = read(&log.path);
    assert_trajectories(&rows);
    assert_eq!(
        rows[1]["trajectory"]["environments"][0]["cwd"],
        root.to_string_lossy().as_ref()
    );
    assert_eq!(
        rows[1]["trajectory"]["final_metrics"]["total_input_tokens"],
        100
    );
    assert_eq!(
        rows[1]["trajectory"]["final_metrics"]["total_output_tokens"],
        30
    );
    assert_eq!(rows[1]["trajectory"]["final_metrics"]["total_llm_calls"], 2);
    assert!(log.root.steps[1].get("metrics").is_none());
    assert_eq!(log.root.steps[2]["metrics"]["input_tokens"], 5);
    assert!(log.root.steps[2]["metrics"].get("duration_ms").is_none());
    let child = &log.children[0].trace.steps;
    assert_eq!(child[1]["source"], "system");
    assert_eq!(child[1]["compaction"]["boundary"], "replace");
    assert_eq!(
        child[1]["compaction"]["extensions"][EXT]["usage_unavailable"],
        true
    );
    assert!(child[1].get("metrics").is_none());
    assert_eq!(
        child[1]["compaction"]["summary"],
        "Codewhale handoff note: replacement context"
    );
    assert_eq!(child[2]["content"][0]["text"], "right workspace");
    let worker = rows
        .iter()
        .find_map(|row| {
            let header = &row["trajectory"];
            (header["extensions"][EXT]["native_agent_id"] == "worker").then_some(header)
        })
        .unwrap();
    assert_eq!(worker["final_metrics"]["total_llm_calls"], 1);
    assert!(worker["final_metrics"].get("total_input_tokens").is_none());
    assert_eq!(
        worker["extensions"][EXT]["reported_usage"]["input_tokens"],
        40
    );
    assert_eq!(worker["extensions"][EXT]["llm_call_count_incomplete"], true);
}

#[tokio::test]
async fn child_nudges_are_system_steps_at_the_receipted_message_boundary() {
    use std::io::Write;

    let temp = tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    super::super::tests::write_subagent_transcript(
        &root,
        "worker",
        &[
            native(Role::User, "assignment"),
            native(Role::Assistant, "answer"),
        ],
    );
    let transcript = root.join(super::transcript::relative_path("worker"));
    let raw = std::fs::read_to_string(&transcript).unwrap();
    let mut rows = raw.lines();
    let mut output = std::fs::File::create(transcript).unwrap();
    writeln!(output, "{}\n{}", rows.next().unwrap(), rows.next().unwrap()).unwrap();
    writeln!(output, "{}", json!({
        "kind": "request_nudge", "prepared": true, "turn_id": "child-turn",
        "request_index": 1, "after_message_count": 1, "receipt_index": 0, "text": "injected nudge",
    })).unwrap();
    writeln!(output, "{}", rows.next().unwrap()).unwrap();
    drop(output);
    for version in [AtifVersion::V2, AtifVersion::V2Events] {
        let mut log = recorder(&root, version);
        log.path = root.join(format!("nudge-{version:?}.jsonl"));
        log.start().await.unwrap();
        log.observe(&spawn("worker", None)).await;
        log.observe(&child_complete("worker", None)).await;
        log.observe(&terminal(TurnOutcomeStatus::Completed, None))
            .await;
        log.finalize(None, None).await.unwrap();
        let rows = read(&log.path);
        if version == AtifVersion::V2 {
            assert_trajectories(&rows);
        } else {
            assert_events(&rows);
        }
        let steps = &log.children[0].trace.steps;
        assert_eq!(steps[0]["content"][0]["text"], "assignment");
        assert_eq!(steps[1]["source"], "system");
        assert_eq!(steps[1]["content"][0]["text"], "injected nudge");
        assert_eq!(steps[1]["extensions"][EXT]["request_index"], 1);
        assert_eq!(steps[2]["content"][0]["text"], "answer");
    }
}

#[tokio::test]
async fn indexed_root_and_native_child_preserve_interleaved_action_markers() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for version in [AtifVersion::V2, AtifVersion::V2Events] {
        let mut log = recorder(&root, version);
        log.path = root.join(format!("ordered-{version:?}.jsonl"));
        let child = Message {
            role: Role::Assistant,
            content: vec![
                native(Role::Assistant, "text before").content.remove(0),
                ContentBlock::ToolUse {
                    id: "provider".into(),
                    execution_id: Some("child-call".into()),
                    name: "bash".into(),
                    input: json!({"command": "echo ok"}),
                    caller: None,
                    thought_signature: None,
                },
                ContentBlock::Thinking {
                    thinking: "then think".into(),
                    signature: None,
                    state: None,
                    redacted_data: None,
                },
                native(Role::Assistant, "text after").content.remove(0),
            ],
        };
        super::super::tests::write_subagent_transcript(&root, "worker", &[child]);
        log.start().await.unwrap();
        log.observe(&delta("text before")).await;
        log.observe(&Event::ThinkingDelta {
            index: 2,
            content: "then think".to_owned(),
        })
        .await;
        log.observe(&Event::MessageDelta {
            index: 3,
            content: "text after".to_owned(),
        })
        .await;
        log.observe(&usage()).await;
        log.observe(&start("root-call", "bash", json!({"command": "echo ok"})))
            .await;
        log.observe(&Event::MessageComplete { index: 3 }).await;
        log.observe(&result("root-call", "bash", "ok", json!({})))
            .await;
        log.observe(&spawn("worker", None)).await;
        log.observe(&child_complete("worker", None)).await;
        log.observe(&terminal(TurnOutcomeStatus::Completed, None))
            .await;
        log.finalize(None, None).await.unwrap();
        for step in [&log.root.steps[1], &log.children[0].trace.steps[0]] {
            let types = step["content"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| part["type"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(types, ["text", "action", "reasoning", "text"]);
            assert_eq!(
                step["content"][1]["action_id"],
                step["actions"][0]["action_id"]
            );
        }
        if version == AtifVersion::V2Events {
            let rows = read(&log.path);
            assert_events(&rows);
            for step in rows.iter().filter_map(|row| {
                row["event"]["step"]
                    .get("actions")
                    .map(|_| &row["event"]["step"])
            }) {
                assert_eq!(step["content"][0]["text"], "text before");
                assert_eq!(
                    step["content"][1]["action_id"],
                    step["actions"][0]["action_id"]
                );
                assert_eq!(step["content"][2]["reasoning"]["text"], "then think");
                assert_eq!(step["content"][3]["text"], "text after");
            }
        }
    }
}

#[tokio::test]
async fn forked_transcripts_copy_prefix_only_in_the_consolidated_document() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let inherited_action = Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: "inherited".to_owned(),
            name: "read".to_owned(),
            input: json!({"path": "README.md"}),
            execution_id: None,
            caller: None,
            thought_signature: None,
        }],
    };
    let inherited = [native(Role::User, "old prompt"), inherited_action];
    super::super::tests::write_subagent_transcript(&root, "source", &inherited);
    let prefix = inherited
        .into_iter()
        .chain([
            native(
                Role::System,
                "<codewhale:fork_state>\nstate\n</codewhale:fork_state>",
            ),
            native(
                Role::System,
                "<codewhale:subagent_context>\nnew instructions\n</codewhale:subagent_context>",
            ),
            native(Role::User, "new assignment"),
            native(Role::Assistant, "native reply"),
        ])
        .collect::<Vec<_>>();
    super::super::tests::write_subagent_transcript(&root, "worker", &prefix);
    for version in [AtifVersion::V2, AtifVersion::V2Events] {
        let mut log = recorder(&root, version);
        log.path = root.join(format!("fork-{version:?}.jsonl"));
        log.start().await.unwrap();
        log.observe(&spawn("source", None)).await;
        log.observe(&child_complete("source", None)).await;
        log.observe(&start(
            "spawn",
            "agent",
            json!({"action": "start", "resume_from": "source"}),
        ))
        .await;
        log.observe(&spawn("worker", None)).await;
        log.observe(&result(
            "spawn",
            "agent",
            r#"{"agent_id":"worker"}"#,
            json!({}),
        ))
        .await;
        log.observe(&child_complete("worker", None)).await;
        log.observe(&terminal(TurnOutcomeStatus::Completed, None))
            .await;
        log.finalize(None, None).await.unwrap();
        let worker = &log.children[1].trace;
        let source = &log.children[0].trace.id;
        assert_eq!(
            worker.header["extensions"][EXT]["fork_prefix_message_count"],
            2
        );
        assert_eq!(
            worker.header["extensions"][EXT]["fork_source_trajectory_id"],
            source.as_str()
        );
        assert!(worker.header["parent_event_id"].is_string());
        if version == AtifVersion::V2 {
            assert_eq!(worker.steps.len(), 6);
            for step in &worker.steps[..2] {
                assert_eq!(step["original_trajectory_id"], source.as_str());
                assert_eq!(step["original_trajectory_reason"], "subagent");
                assert!(step.get("event_ids").is_none());
            }
            assert!(worker.steps[2].get("original_trajectory_id").is_none());
            assert_trajectories(&read(&log.path));
        } else {
            assert_eq!(worker.steps.len(), 4);
            let rows = read(&log.path);
            assert_events(&rows);
            let lineage = rows
                .iter()
                .find_map(|row| {
                    let patch = &row["event"]["trajectory"];
                    (row["trajectory_id"] == worker.id && patch["parent_reason"] == "fork")
                        .then_some(patch)
                })
                .unwrap();
            assert_eq!(lineage["parent_trajectory_id"], source.as_str());
            assert_eq!(lineage["parent_steps_excluded"], true);
            assert!(lineage.get("parent_action_id").is_none());
            assert!(
                rows.iter()
                    .any(|row| row["trajectory_id"] == source.as_str()
                        && row["event"]["event_id"] == lineage["parent_event_id"]
                        && row["event"]["step"]["actions"][0]["name"] == "read")
            );
            assert!(!rows.iter().any(|row| row["trajectory_id"] == worker.id
                && (row["event"]["step"]["content"][0]["text"] == "old prompt"
                    || row["event"]["step"]["actions"][0]["name"] == "read")));
        }
    }
}

#[tokio::test]
async fn live_fork_without_a_matching_prefix_keeps_source_but_does_not_guess_the_anchor() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    super::super::tests::write_subagent_transcript(
        &root,
        "source",
        &[native(Role::User, "newer source snapshot")],
    );
    super::super::tests::write_subagent_transcript(
        &root,
        "worker",
        &[
            native(Role::User, "earlier source snapshot"),
            native(
                Role::System,
                "<codewhale:subagent_context>\nnew instructions\n</codewhale:subagent_context>",
            ),
            native(Role::Assistant, "native reply"),
        ],
    );
    let mut log = recorder(&root, AtifVersion::V2Events);
    log.start().await.unwrap();
    log.observe(&spawn("source", None)).await;
    log.observe(&child_complete("source", None)).await;
    log.observe(&start(
        "spawn",
        "agent",
        json!({"action": "start", "resume_from": "source"}),
    ))
    .await;
    log.observe(&spawn("worker", None)).await;
    log.observe(&result(
        "spawn",
        "agent",
        r#"{"agent_id":"worker"}"#,
        json!({}),
    ))
    .await;
    log.observe(&child_complete("worker", None)).await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    log.finalize(None, None).await.unwrap();
    let rows = read(&log.path);
    assert_events(&rows);
    let worker = &log.children[1].trace;
    assert_eq!(
        worker.header["parent_trajectory_id"],
        log.children[0].trace.id
    );
    assert!(worker.header.get("parent_event_id").is_none());
    assert!(worker.header.get("parent_steps_excluded").is_none());
    assert_eq!(
        worker.header["extensions"][EXT]["fork_prefix_unavailable"],
        true
    );
    assert_eq!(worker.header["extensions"][EXT]["partial"], true);
    assert_eq!(
        rows.last().unwrap()["event"]["trajectory"]["extensions"][EXT]["partial"],
        true
    );
}

#[tokio::test]
async fn host_validation_error_keeps_provider_stop_and_request_clock() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (request, first_token) in [(Some(41), 27), (None, 27)] {
        let mut log = recorder(&root, AtifVersion::V2);
        log.start().await.unwrap();
        log.observe(&delta("not JSON")).await;
        let mut inference = usage();
        if let Event::TurnUsage {
            request_ms,
            first_token_ms,
            finish_reason,
            ..
        } = &mut inference
        {
            *request_ms = request;
            *first_token_ms = Some(first_token);
            *finish_reason = Some("stop".to_owned());
        }
        log.observe(&inference).await;
        log.observe(&terminal(TurnOutcomeStatus::Completed, None))
            .await;
        log.finalize(
            Some("unresolved".to_owned()),
            Some("JSON schema rejected reply"),
        )
        .await
        .unwrap();
        let rows = read(&log.path);
        assert_eq!(rows[1]["trajectory"]["status"], "failed");
        assert_eq!(
            rows[1]["trajectory"]["error"]["message"],
            "JSON schema rejected reply"
        );
        assert_eq!(rows[3]["step"]["stop_reason"], "completed");
        assert_eq!(rows[3]["step"]["metrics"]["duration_ms"].as_u64(), request);
        assert_eq!(
            rows[3]["step"]["metrics"]["time_to_first_token_ms"],
            first_token
        );
    }
}

#[tokio::test]
async fn ambiguous_missing_block_indices_are_marked_partial() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut log = recorder(&root, AtifVersion::V2);
    log.start().await.unwrap();
    log.observe(&delta("first")).await;
    log.observe(&Event::MessageDelta {
        index: 2,
        content: "middle".to_owned(),
    })
    .await;
    log.observe(&Event::MessageDelta {
        index: 4,
        content: "second".to_owned(),
    })
    .await;
    log.observe(&start(
        "only-announced-action",
        "bash",
        json!({"command": "echo ok"}),
    ))
    .await;
    log.observe(&result("only-announced-action", "bash", "ok", json!({})))
        .await;
    log.observe(&terminal(TurnOutcomeStatus::Completed, None))
        .await;
    log.finalize(None, None).await.unwrap();
    assert_eq!(
        log.root.steps[1]["extensions"][EXT]["incomplete_block_order"],
        true
    );
    assert_eq!(log.root.header["extensions"][EXT]["partial"], true);
}

#[tokio::test]
async fn root_action_markers_fill_the_observed_gap_then_trail_the_last_block() {
    let temp = tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for version in [AtifVersion::V2, AtifVersion::V2Events] {
        let mut log = recorder(&root, version);
        log.path = root.join(format!("gap-{version:?}.jsonl"));
        log.start().await.unwrap();
        log.observe(&delta("text before")).await;
        log.observe(&Event::MessageDelta {
            index: 2,
            content: "text between".to_owned(),
        })
        .await;
        for id in ["first", "last"] {
            log.observe(&start(id, "bash", json!({"command": "echo ok"})))
                .await;
        }
        log.observe(&Event::MessageComplete { index: 2 }).await;
        for id in ["first", "last"] {
            log.observe(&result(id, "bash", "ok", json!({}))).await;
        }
        log.observe(&terminal(TurnOutcomeStatus::Completed, None))
            .await;
        log.finalize(None, None).await.unwrap();
        let step = &log.root.steps[1];
        assert_eq!(
            step["content"],
            json!([
                {"type": "text", "text": "text before"},
                {"type": "action", "action_id": "s2-a1"},
                {"type": "text", "text": "text between"},
                {"type": "action", "action_id": "s2-a2"},
            ])
        );
        assert!(
            step["extensions"][EXT]
                .get("incomplete_block_order")
                .is_none()
        );
        assert!(log.root.header["extensions"][EXT].get("partial").is_none());
        let rows = read(&log.path);
        if version == AtifVersion::V2 {
            assert_trajectories(&rows);
        } else {
            assert_events(&rows);
        }
    }
}
