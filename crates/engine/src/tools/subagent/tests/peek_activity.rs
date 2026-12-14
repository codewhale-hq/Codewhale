use super::*;

fn tool_use(id: &str, name: &str, input: Value) -> ContentBlock {
    ContentBlock::ToolUse {
        id: id.to_string(),
        name: name.to_string(),
        input,
        execution_id: None,
        caller: None,
        thought_signature: None,
    }
}

fn tool_result(id: &str, content: &str, is_error: bool) -> ContentBlock {
    ContentBlock::ToolResult {
        execution: None,
        tool_use_id: id.to_string(),
        content: content.to_string(),
        execution_id: None,
        is_error: is_error.then_some(true),
        content_blocks: None,
    }
}

fn assistant(blocks: Vec<ContentBlock>) -> Message {
    Message {
        role: Role::Assistant,
        content: blocks,
    }
}

fn user(blocks: Vec<ContentBlock>) -> Message {
    Message {
        role: Role::User,
        content: blocks,
    }
}

fn manager_with_running_child(
    root: &std::path::Path,
    name: &str,
) -> (SharedSubAgentManager, String) {
    let mut inner = SubAgentManager::new(root.to_path_buf(), 4);
    let agent_id = insert_running_agent(&mut inner, name);
    inner.register_worker_for_session(
        make_worker_spec(&agent_id, root.to_path_buf()),
        "workspace",
        None,
    );
    (Arc::new(RwLock::new(inner)), agent_id)
}

async fn peek(
    manager: SharedSubAgentManager,
    root: &std::path::Path,
    agent_id: &str,
) -> (ToolResult, Value) {
    let context = ToolContext::new(root.to_path_buf());
    let result = inspect_agent_from_input(
        &json!({"action": "peek", "agent_id": agent_id}),
        manager,
        &context,
        true,
        None,
    )
    .await
    .expect("peek never fails on transcript problems");
    let payload: Value = serde_json::from_str(&result.content).expect("peek json");
    (result, payload)
}

#[tokio::test]
async fn peek_recent_activity_lists_tool_calls_with_previews_and_work_summary() {
    let dir = tempdir().unwrap();
    let (manager, agent_id) = manager_with_running_child(dir.path(), "peek_activity_pairs");
    let long_output = "x".repeat(900);
    let messages = vec![
        text_message("user", "fix the parser"),
        assistant(vec![
            ContentBlock::Text {
                text: "Looking around first.".into(),
                cache_control: None,
            },
            tool_use(
                "c1",
                "exec_shell",
                json!({"command": "rg -n parse_header src"}),
            ),
            tool_use("c2", "read_file", json!({"path": "src/parser.rs"})),
        ]),
        user(vec![
            tool_result("c1", "src/parser.rs:12: fn parse_header", false),
            tool_result("c2", &long_output, false),
        ]),
        assistant(vec![tool_use(
            "c3",
            "edit_file",
            json!({"path": "src/parser.rs", "old": "a", "new": "b"}),
        )]),
        user(vec![tool_result("c3", "old text not found", true)]),
        assistant(vec![
            tool_use(
                "c4",
                "write_file",
                json!({"path": "src/new.rs", "content": "fn x() {}"}),
            ),
            tool_use("c5", "exec_shell", json!({"command": "cargo test parser"})),
        ]),
        user(vec![tool_result("c4", "wrote 9 bytes", false)]),
        assistant(vec![ContentBlock::Text {
            text: "Parser fixed; running tests now.".into(),
            cache_control: None,
        }]),
    ];
    write_subagent_transcript_artifact_for_test(dir.path(), &agent_id, &messages)
        .expect("write transcript");

    let (result, payload) = peek(manager, dir.path(), &agent_id).await;
    assert!(result.content.len() <= lifecycle::COMPACT_STATUS_BYTES);
    assert!(
        payload.get("recent_activity_unavailable").is_none(),
        "{payload}"
    );
    let activity = payload["recent_activity"]
        .as_array()
        .expect("activity array");
    let tools: Vec<&str> = activity
        .iter()
        .map(|e| e["tool"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "exec_shell",
            "read_file",
            "edit_file",
            "write_file",
            "exec_shell"
        ]
    );
    assert_eq!(activity[0]["input_preview"], "rg -n parse_header src");
    assert_eq!(
        activity[0]["result_preview"],
        "src/parser.rs:12: fn parse_header"
    );
    assert_eq!(activity[0]["is_error"], false);
    assert_eq!(activity[1]["input_preview"], r#"{"path":"src/parser.rs"}"#);
    let long_preview = activity[1]["result_preview"].as_str().unwrap();
    assert!(long_preview.len() <= 200 && long_preview.ends_with("..."));
    assert_eq!(activity[2]["is_error"], true);
    assert_eq!(activity[2]["result_preview"], "old text not found");
    assert_eq!(activity[4]["input_preview"], "cargo test parser");
    assert_eq!(activity[4]["pending"], true);
    assert!(activity[4]["result_preview"].is_null());
    assert_eq!(
        payload["last_assistant_text"],
        "Parser fixed; running tests now."
    );
    let summary = &payload["work_summary"];
    assert_eq!(summary["tool_calls_total"], 5);
    assert_eq!(summary["edit_calls"], 2);
    assert_eq!(summary["tool_counts"]["exec_shell"], 2);
    assert_eq!(summary["tool_counts"]["read_file"], 1);
    assert_eq!(summary["tool_counts"]["edit_file"], 1);
    assert_eq!(summary["tool_counts"]["write_file"], 1);
    assert!(summary["last_activity_at"].is_string(), "{summary}");
    assert!(payload["recent_events"].is_array());
}

#[tokio::test]
async fn peek_recent_activity_keeps_only_the_newest_calls_within_the_byte_budget() {
    let dir = tempdir().unwrap();
    let (manager, agent_id) = manager_with_running_child(dir.path(), "peek_activity_budget");
    {
        let mut guard = manager.write().await;
        let record = guard.worker_records.get_mut(&agent_id).unwrap();
        for i in 0..8_u64 {
            record.events.push_back(AgentWorkerEvent {
                seq: 100 + i,
                worker_id: agent_id.clone(),
                status: AgentWorkerStatus::RunningTool,
                timestamp_ms: 1_700_000_000_000 + i,
                message: Some("\"quoted\" ".repeat(40)),
                step: Some(3),
                tool_name: Some("grep_files".into()),
            });
        }
    }
    let quoted = "\"\\".repeat(200);
    let mut messages = vec![text_message("user", "search everything")];
    for i in 0..40 {
        let id = format!("call-{i:02}");
        messages.push(assistant(vec![tool_use(
            &id,
            &format!("tool_{}_{}", i, "n".repeat(50)),
            json!({"pattern": quoted, "index": i}),
        )]));
        messages.push(user(vec![tool_result(&id, &quoted, false)]));
    }
    write_subagent_transcript_artifact_for_test(dir.path(), &agent_id, &messages)
        .expect("write transcript");

    let (result, payload) = peek(manager, dir.path(), &agent_id).await;
    assert!(
        result.content.len() <= lifecycle::COMPACT_STATUS_BYTES,
        "peek is {} bytes",
        result.content.len()
    );
    let activity = payload["recent_activity"].as_array().expect("activity");
    let omitted = payload["recent_activity_omitted"]
        .as_u64()
        .expect("truncation is reported");
    assert!(omitted > 0);
    assert!(payload["recent_activity_truncated"].is_string());
    assert_eq!(
        activity.len() as u64 + omitted,
        lifecycle::PEEK_RECENT_ACTIVITY_LIMIT as u64
    );
    let last = activity.last().expect("newest call kept");
    assert!(
        last["tool"].as_str().unwrap().starts_with("tool_39_"),
        "{last}"
    );
    assert_eq!(payload["work_summary"]["tool_calls_total"], 40);
}

#[tokio::test]
async fn peek_reports_missing_and_corrupt_transcripts_without_failing() {
    let dir = tempdir().unwrap();
    let (manager, agent_id) = manager_with_running_child(dir.path(), "peek_activity_missing");
    let (_, payload) = peek(Arc::clone(&manager), dir.path(), &agent_id).await;
    assert_eq!(payload["action"], "peek");
    assert_eq!(payload["recent_activity"], json!([]));
    let reason = payload["recent_activity_unavailable"].as_str().unwrap();
    assert!(reason.starts_with("transcript_missing"), "{reason}");

    let path = write_subagent_transcript_artifact_for_test(
        dir.path(),
        &agent_id,
        &[text_message("user", "hello")],
    )
    .expect("write transcript");
    std::fs::write(&path, "{not json\n").expect("corrupt transcript");
    let (_, payload) = peek(manager, dir.path(), &agent_id).await;
    assert_eq!(payload["recent_activity"], json!([]));
    let reason = payload["recent_activity_unavailable"].as_str().unwrap();
    assert!(reason.starts_with("transcript_unreadable"), "{reason}");
    assert!(payload.get("work_summary").is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn peek_refuses_a_symlinked_transcript() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let (manager, agent_id) = manager_with_running_child(dir.path(), "peek_activity_symlink");
    let decoy = vec![
        text_message("user", "decoy"),
        assistant(vec![tool_use(
            "d1",
            "exec_shell",
            json!({"command": "leak"}),
        )]),
    ];
    let outside_root = tempdir().unwrap();
    let outside =
        write_subagent_transcript_artifact_for_test(outside_root.path(), &agent_id, &decoy)
            .expect("outside transcript");
    let path = write_subagent_transcript_artifact_for_test(
        dir.path(),
        &agent_id,
        &[text_message("user", "real")],
    )
    .expect("write transcript");
    std::fs::remove_file(&path).expect("remove transcript");
    symlink(&outside, &path).expect("symlink transcript");

    let (_, payload) = peek(manager, dir.path(), &agent_id).await;
    assert_eq!(payload["recent_activity"], json!([]));
    let reason = payload["recent_activity_unavailable"].as_str().unwrap();
    assert!(reason.contains("must not traverse symlinks"), "{reason}");
}
