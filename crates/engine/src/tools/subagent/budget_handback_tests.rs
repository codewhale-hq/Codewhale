use super::tests::{chat_fixture_response, make_worker_spec, stub_runtime};
use super::*;
use axum::{Json, Router, http::StatusCode, response::IntoResponse, routing::post};
use tempfile::{TempDir, tempdir};
use tokio::sync::Notify;

const SCOUT_READS: usize = 26;

struct Fixture {
    _workspace: TempDir,
    manager: SharedSubAgentManager,
    task: Option<JoinHandle<()>>,
    server: JoinHandle<()>,
    requests: Arc<std::sync::Mutex<Vec<Value>>>,
    request_count: tokio::sync::watch::Receiver<usize>,
    report_started: Arc<Notify>,
    release_report: Arc<Notify>,
    cancel: CancellationToken,
    completions: mpsc::Receiver<SubAgentCompletion>,
    mailbox: MailboxReceiver,
}

impl Fixture {
    async fn finish(&mut self) -> SubAgentResult {
        tokio::time::timeout(Duration::from_secs(30), self.task.take().unwrap())
            .await
            .expect("bounded worker")
            .expect("worker task");
        self.manager
            .read()
            .await
            .get_result("report-worker")
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
        self.server.abort();
    }
}

async fn fixture(mode: &'static str, first_tokens: u64, max_steps: u32) -> Fixture {
    // Only these cases exercise wall/API timeouts. The other cases exercise
    // budget and report semantics, so leave room for full-suite scheduling.
    let timeout_case = matches!(mode, "timeout" | "work-timeout");
    let wall_time_secs = if mode == "timeout" { 5 } else { 30 };
    let workspace = tempdir().unwrap();
    fs::write(
        workspace.path().join("README.md"),
        "TOOL_EVIDENCE: checksum validation is still missing.\n",
    )
    .unwrap();
    if mode == "uncapped-scout" {
        for part in 1..=SCOUT_READS {
            fs::write(
                workspace.path().join(format!("part-{part}.md")),
                format!("checked part {part}"),
            )
            .unwrap();
        }
    }
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (request_progress, request_count) = tokio::sync::watch::channel(0);
    let report_started = Arc::new(Notify::new());
    let release_report = Arc::new(Notify::new());
    let app = Router::new().route("/{*path}", post({
        let requests = Arc::clone(&requests);
        let report_started = Arc::clone(&report_started);
        let release_report = Arc::clone(&release_report);
        move |Json(body): Json<Value>| {
            let requests = Arc::clone(&requests);
            let request_progress = request_progress.clone();
            let report_started = Arc::clone(&report_started);
            let release_report = Arc::clone(&release_report);
            async move {
                let call = {
                    let mut requests = requests.lock().unwrap();
                    requests.push(body.clone());
                    requests.len()
                };
                request_progress.send_replace(call);
                let choice = if call == 1 || mode == "tool-only" || (mode == "uncapped-scout" && call <= SCOUT_READS) {
                    let path = if mode == "uncapped-scout" { format!("part-{call}.md") } else { "README.md".to_string() };
                    let content = match mode {
                        "tool-only" => Value::Null,
                        "mixed" => json!("RECORDED_FINDING: checksum validation is missing. fixture-key"),
                        "truncated" => json!(format!("RECORDED_FINDING{}TAIL", "界".repeat(4_000))),
                        _ => json!("RECORDED_FINDING: checksum validation is missing."),
                    };
                    json!({"index": 0, "message": {"role": "assistant",
                        "content": content,
                        "tool_calls": [{"id": format!("read-{call}"), "type": "function", "function": {
                            "name": "read", "arguments": json!({"path": path}).to_string()
                        }}]}, "finish_reason": "tool_calls"})
                } else {
                    report_started.notify_one();
                    if matches!(mode, "hold" | "timeout" | "work-timeout") { release_report.notified().await; }
                    if mode == "failure" {
                        return (StatusCode::BAD_REQUEST, Json(json!({"error": {"message": "fixture rejection"}}))).into_response();
                    }
                    if mode == "tool" {
                        json!({"index": 0, "message": {"role": "assistant", "content": "REJECTED_REPORT: I wrote report.md.",
                            "tool_calls": [{"id": "must-not-write", "type": "function", "function": {
                                "name": "write_file", "arguments": "{\"path\":\"report.md\",\"content\":\"must not execute\"}"
                            }}]}, "finish_reason": "tool_calls"})
                    } else if mode == "truncated" {
                        json!({"index": 0, "message": {"role": "assistant", "content": "TRUNCATED_REPORT: README evid"}, "finish_reason": "length"})
                    } else {
                        json!({"index": 0, "message": {"role": "assistant", "content":
                            "PARTIAL_REPORT: README evidence identifies missing checksum validation. No report file was produced. Next: implement and verify the checksum check."}, "finish_reason": "stop"})
                    }
                };
                let usage = if (call == 1 && matches!(mode, "unknown" | "resume-unknown")) || (call > 1 && mode == "report-unknown") { Value::Null }
                    else if call == 1 { json!({"prompt_tokens": first_tokens.saturating_sub(5), "completion_tokens": 5, "total_tokens": first_tokens}) }
                    else if mode == "resume-unknown" { json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}) }
                    else { json!({"prompt_tokens": 20, "completion_tokens": 10, "total_tokens": 30}) };
                chat_fixture_response(body.get("stream").and_then(Value::as_bool).unwrap_or(false), json!({"id": format!("handback-{call}"), "model": "deepseek-v4-flash", "choices": [choice], "usage": usage})).into_response()
            }
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let config = {
        let __cw_config_init_0_0 = Some(codewhale_runtime::config::RetryConfig {
            enabled: Some(false),
            max_retries: Some(0),
            initial_delay: Some(0.0),
            max_delay: Some(0.0),
            exponential_base: Some(1.0),
            jitter: None,
            jitter_factor: None,
            respect_retry_after: None,
            rate_limit: Default::default(),
        });
        let mut __cw_config_init_0_value: codewhale_runtime::config::Config = Default::default();
        __cw_config_init_0_value.retry = __cw_config_init_0_0;
        __cw_config_init_0_value
    }
    .with_legacy_root(
        Some("fixture-key".to_string()),
        Some(format!("http://{address}/v1")),
    );
    let manager = Arc::new(RwLock::new(
        SubAgentManager::new(workspace.path().to_path_buf(), 4)
            .with_state_path(workspace.path().join(".codewhale/subagents/state.json")),
    ));
    let mut spec = make_worker_spec("report-worker", workspace.path().to_path_buf());
    spec.max_steps = max_steps;
    spec.runtime_profile.max_steps = max_steps;
    spec.runtime_profile.wall_time_secs = Some(wall_time_secs);
    spec.runtime_profile.wall_deadline_ms = Some(epoch_millis_now() + wall_time_secs * 1_000);
    if mode == "uncapped-scout" {
        spec.runtime_profile.wall_time_secs = None;
        spec.runtime_profile.wall_deadline_ms = None;
    }
    if mode == "work-timeout" {
        spec.runtime_profile.wall_deadline_ms = Some(epoch_millis_now() + 9_000);
    }
    spec.launch_manifest = Some(serde_json::from_value(json!({
        "owner_session": "root", "child_id": "report-worker", "profile": spec.runtime_profile,
        "prompt": "Read README.md and produce report.md", "cwd": workspace.path(), "worktree": false,
        "writable_roots": [], "writable_files": [], "coordination_contracts": [], "deliverables": ["report.md"],
        "resume_identity": null, "generation": 1, "resume_from_agent_id": null
    })).unwrap());
    if matches!(mode, "resume-unknown" | "uncapped-scout") {
        spec.launch_manifest.as_mut().unwrap().deliverables.clear();
    }
    let mut runtime = stub_runtime();
    runtime.client = CodewhaleClient::new(&config).unwrap();
    runtime.api_config = Some(Arc::new(config));
    runtime.context = ToolContext::new(workspace.path().to_path_buf());
    runtime.accounting_origin = SubAgentAccountingOrigin::capture(&runtime.context);
    runtime.manager = Arc::clone(&manager);
    runtime.worker_profile = spec.runtime_profile.clone();
    runtime.spawn_depth = spec.spawn_depth;
    runtime.allow_shell = false;
    runtime.accept_edits = false;
    runtime.step_api_timeout = if mode == "timeout" {
        Duration::from_millis(100)
    } else if mode == "work-timeout" {
        Duration::from_secs(10)
    } else if timeout_case {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(10)
    };
    let cancel = runtime.cancel_token.clone();
    let (parent_tx, completions) = mpsc::channel(16);
    runtime.parent_completion_tx = Some(parent_tx);
    let (mailbox, mailbox_rx) = Mailbox::new(CancellationToken::new());
    runtime.mailbox = Some(mailbox);
    let assignment = SubAgentAssignment::new(
        "Read README.md, report findings and identify what remains.".to_string(),
        None,
    );
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let mut agent = SubAgent::new(
        "report-worker".to_string(),
        FleetRole::Scout,
        assignment.objective.clone(),
        assignment.clone(),
        runtime.model.clone(),
        None,
        Some(vec!["read_file".to_string()]),
        input_tx,
        workspace.path().to_path_buf(),
        manager.read().await.current_session_boot_id.clone(),
    );
    agent.status = SubAgentStatus::Running;
    {
        let mut guard = manager.write().await;
        guard
            .with_store_transaction(|guard| {
                guard.register_worker_for_session(spec, &runtime.context.state_namespace, None);
                guard.agents.insert("report-worker".to_string(), agent);
                guard.persist_state_synchronously()
            })
            .unwrap();
    }
    let task = tokio::spawn(run_subagent_task(SubAgentTask {
        manager_handle: Arc::clone(&manager),
        runtime,
        agent_id: "report-worker".to_string(),
        agent_type: FleetRole::Scout,
        prompt: assignment.objective.clone(),
        assignment,
        allowed_tools: Some(vec!["read_file".to_string()]),
        fork_context: false,
        started_at: Instant::now(),
        max_steps,
        wall_time: (mode != "uncapped-scout").then(|| Duration::from_secs(wall_time_secs)),
        wall_ceiling_ms: None,
        input_rx,
        launch_gate: None,
        _foreground_child_registration: None,
    }));
    Fixture {
        _workspace: workspace,
        manager,
        task: Some(task),
        server,
        requests,
        request_count,
        report_started,
        release_report,
        cancel,
        completions,
        mailbox: mailbox_rx,
    }
}

#[tokio::test]
async fn scout_without_an_owner_limit_finishes_after_twenty_five_reads() {
    let steps = resolve_max_steps(FleetRole::Scout, None, None);
    let mut fixture = fixture("uncapped-scout", 15, steps).await;
    for expected in 1..=SCOUT_READS + 1 {
        tokio::time::timeout(
            Duration::from_secs(30),
            fixture.request_count.wait_for(|seen| *seen >= expected),
        )
        .await
        .unwrap_or_else(|_| panic!("scout stalled before provider request {expected}"))
        .expect("fixture provider");
    }
    let result = fixture.finish().await;
    assert_eq!(result.status, SubAgentStatus::Completed);
    assert_eq!(result.steps_taken as usize, SCOUT_READS + 1);
    let requests = fixture.requests.lock().unwrap();
    assert_eq!(requests.len(), SCOUT_READS + 1);
    for (part, request) in (1..=SCOUT_READS).zip(&requests[1..]) {
        let evidence = format!("checked part {part}");
        assert!(
            request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| {
                    message["role"] == "tool"
                        && message["content"]
                            .as_str()
                            .is_some_and(|text| text.contains(&evidence))
                }),
            "missing read result for part {part}"
        );
    }
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn owner_step_limit_preserves_tool_only_work_without_an_extra_request() {
    let _retry = codewhale_runtime::retry_status::test_guard();
    codewhale_runtime::retry_status::clear_rate_limit();
    let mut fixture = fixture("tool-only", 15, 2).await;
    let result = fixture.finish().await;
    assert_eq!(result.status, SubAgentStatus::BudgetExhausted);
    assert_eq!(terminal_limit_kind(&result), Some(AgentLimitKind::Step));
    assert_eq!(result.steps_taken, 2);
    assert_eq!(result.usage.as_ref().unwrap().total_tokens, Some(45));
    let digest = result.result.as_deref().unwrap();
    assert!(
        digest.contains("Read README.md — result retained"),
        "{digest}"
    );
    assert!(!digest.contains("TOOL_EVIDENCE"), "{digest}");
    assert!(
        result
            .checkpoint
            .as_ref()
            .unwrap()
            .messages
            .iter()
            .flat_map(|message| &message.content)
            .any(
                |block| matches!(block, ContentBlock::ToolResult { tool_use_id, content, .. }
                if tool_use_id == "read-1" && content.contains("TOOL_EVIDENCE"))
            ),
        "the read must execute successfully before reporting: {:?}",
        result.checkpoint,
    );
    let requests = fixture.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["model"], "deepseek-v4-flash");
    assert!(
        requests[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "read")
    );
    drop(requests);
    let guard = fixture.manager.read().await;
    let worker = &guard.worker_records["report-worker"];
    assert_eq!(worker.limit_kind, Some(AgentLimitKind::Step));
    let encoded = serde_json::to_value(worker).unwrap();
    assert_eq!(encoded["limit_kind"], "step");
    let mut legacy = encoded;
    legacy.as_object_mut().unwrap().remove("limit_kind");
    assert_eq!(
        serde_json::from_value::<AgentWorkerRecord>(legacy)
            .unwrap()
            .limit_kind,
        None
    );
    assert_eq!(worker.verification.status, "deliverable_missing");
    assert_eq!(worker.verification.deliverables[0].path, "report.md");
    assert!(
        !worker.spec.runtime_profile.permissions.write,
        "report did not widen the Scout's authority"
    );
    drop(guard);
    let completion = fixture.completions.try_recv().unwrap();
    assert!(completion.payload.contains("budget_exhausted"));
    assert!(
        completion
            .payload
            .contains(r#""failure_class":"step_budget""#)
    );
    assert!(completion.payload.contains("deliverable_missing"));
    assert!(fixture.completions.try_recv().is_err());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn owner_step_limit_handback_combines_report_with_tool_record() {
    let _retry = codewhale_runtime::retry_status::test_guard();
    codewhale_runtime::retry_status::clear_rate_limit();
    let mut fixture = fixture("mixed", 15, 1).await;
    let result = fixture.finish().await;
    assert_eq!(result.status, SubAgentStatus::BudgetExhausted);
    assert_eq!(terminal_limit_kind(&result), Some(AgentLimitKind::Step));
    assert_eq!(fixture.requests.lock().unwrap().len(), 1);
    assert!(!result.checkpoint.as_ref().unwrap().continuable);

    let summary = result.result.as_deref().unwrap();
    let digest = summary.split_once("Partial output:\n").unwrap().1;
    assert!(
        digest.contains("Read README.md — result retained"),
        "{digest}"
    );
    assert!(
        digest.contains("Worker report (unverified):\nRECORDED_FINDING"),
        "{digest}"
    );
    assert!(!digest.contains("fixture-key"), "{digest}");
    assert!(!digest.contains("TOOL_EVIDENCE"), "{digest}");

    let state_root = fixture.manager.read().await.state_root.clone();
    let artifact = checked_subagent_state_path(
        &state_root,
        &Path::new(".codewhale/state/subagent-results").join(format!(
            "{}.md",
            codewhale_runtime::hashing::sha256_hex(b"report-worker")
        )),
    )
    .unwrap();
    assert_eq!(fs::read_to_string(artifact).unwrap(), digest);
    let completion = fixture.completions.try_recv().unwrap();
    assert!(completion.payload.contains("Read README.md"));
    assert!(!completion.payload.contains("fixture-key"));
    assert!(fixture.completions.try_recv().is_err());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn owner_step_limit_keeps_the_digest_as_the_deliverable() {
    let _retry = codewhale_runtime::retry_status::test_guard();
    codewhale_runtime::retry_status::clear_rate_limit();
    let mut fixture = fixture("truncated", 15, 1).await;
    let result = fixture.finish().await;
    assert_eq!(fixture.requests.lock().unwrap().len(), 1);
    assert_eq!(result.status, SubAgentStatus::BudgetExhausted);
    let text = result.result.as_deref().unwrap();
    assert!(
        text.contains("RECORDED_FINDING"),
        "digest is the result: {text}"
    );
    assert!(!text.contains("TRUNCATED_REPORT"), "{text}");
    assert!(text.contains("this child's deliverable"), "{text}");
    let digest = text.split_once("Partial output:\n").unwrap().1;
    let report = digest.split_once("characters shown.").unwrap().1;
    let excerpt = report.split_once("]\n").unwrap().1;
    let shown = excerpt.chars().count();
    assert!(
        digest.contains(&format!("{shown} of 4020 characters shown")),
        "{digest}"
    );
    assert!(digest.chars().count() <= 4_000);
    assert!(text.contains("transcript_handle"), "{text}");
    assert!(excerpt.ends_with(&"界".repeat(shown - "RECORDED_FINDING".len())));
    assert!(
        result
            .checkpoint
            .as_ref()
            .unwrap()
            .messages
            .iter()
            .flat_map(|message| &message.content)
            .any(
                |block| matches!(block, ContentBlock::Text { text, .. } if text.ends_with("TAIL"))
            )
    );
    let completion = fixture.completions.try_recv().unwrap();
    assert!(
        completion
            .payload
            .contains(&format!("{shown} of 4020 characters shown"))
    );

    let state_root = fixture.manager.read().await.state_root.clone();
    let artifact = checked_subagent_state_path(
        &state_root,
        &Path::new(".codewhale/state/subagent-results").join(format!(
            "{}.md",
            codewhale_runtime::hashing::sha256_hex(b"report-worker")
        )),
    )
    .unwrap();
    let saved = fs::read_to_string(&artifact).expect("digest artifact written");
    assert!(saved.contains("RECORDED_FINDING"), "{saved}");
    assert_eq!(saved, digest);
    assert!(!saved.contains("TAIL"), "{saved}");
    assert!(!saved.contains("TRUNCATED_REPORT"), "{saved}");
    assert!(text.contains(&artifact.display().to_string()), "{text}");
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn budget_handback_inflight_wall_timeout_persists_unreported_usage() {
    let _retry = codewhale_runtime::retry_status::test_guard();
    codewhale_runtime::retry_status::clear_rate_limit();
    let mut fixture = fixture("work-timeout", 15, 4).await;
    let result = fixture.finish().await;
    assert_eq!(result.status, SubAgentStatus::BudgetExhausted);
    assert_eq!(terminal_limit_kind(&result), Some(AgentLimitKind::WallTime));
    assert!(
        result
            .result
            .as_deref()
            .unwrap()
            .contains("child wall-time work budget exhausted")
    );
    assert_eq!(
        fixture.requests.lock().unwrap().len(),
        2,
        "the owner deadline does not admit another model request for reporting"
    );
    let manager = fixture.manager.read().await;
    assert_eq!(
        manager.worker_records["report-worker"].limit_kind,
        Some(AgentLimitKind::WallTime)
    );
    assert!(manager.worker_records["report-worker"].has_unreported_usage);
    assert_eq!(
        manager.worker_records["report-worker"].usage.total_tokens,
        Some(15)
    );
}

#[test]
fn budget_handback_coverage_marker_is_sticky_without_reclassifying_legacy_or_measured_zero() {
    let tmp = tempdir().unwrap();
    let mut manager = SubAgentManager::new(tmp.path().to_path_buf(), 4);
    for id in ["worker", "unrelated"] {
        let spec = make_worker_spec(id, tmp.path().to_path_buf());
        manager.register_worker(spec);
    }
    let measured_zero = Usage {
        prompt_cache_hit_tokens: Some(0),
        ..Usage::default()
    };
    manager.record_worker_usage("worker", "zero", &measured_zero, None);
    manager.record_worker_usage("unrelated", "unrelated-missing", &Usage::default(), None);
    assert_eq!(manager.worker_records["worker"].usage.total_tokens, Some(0));
    assert!(!manager.worker_records["worker"].has_unreported_usage);
    let mut legacy = serde_json::to_value(&manager.worker_records["worker"]).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("has_unreported_usage");
    let legacy: AgentWorkerRecord = serde_json::from_value(legacy).unwrap();
    assert!(!legacy.has_unreported_usage);
    manager.worker_records.insert("worker".to_string(), legacy);
    manager.record_worker_usage("worker", "missing", &Usage::default(), None);
    manager.record_worker_usage(
        "worker",
        "known-later",
        &Usage {
            input_tokens: 10,
            output_tokens: 5,
            ..Usage::default()
        },
        None,
    );
    let saved = serde_json::to_vec(&manager.worker_records).unwrap();
    manager.worker_records = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        manager.worker_records["worker"].usage.total_tokens,
        Some(15)
    );
    assert!(manager.worker_records["worker"].has_unreported_usage);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn child_work_cancellation_wins_once() {
    let _retry = codewhale_runtime::retry_status::test_guard();
    codewhale_runtime::retry_status::clear_rate_limit();
    let mut fixture = fixture("hold", 15, 2).await;
    tokio::time::timeout(Duration::from_secs(30), fixture.report_started.notified())
        .await
        .unwrap();
    fixture.cancel.cancel();
    let result = fixture.finish().await;
    assert_eq!(
        result.status,
        SubAgentStatus::Cancelled,
        "{:?} / {:?}",
        result.result,
        fixture.manager.read().await.worker_records["report-worker"].error
    );
    assert_eq!(result.usage.as_ref().unwrap().total_tokens, Some(15));
    assert!(fixture.manager.read().await.worker_records["report-worker"].has_unreported_usage);
    assert!(
        fixture
            .completions
            .try_recv()
            .unwrap()
            .payload
            .contains("cancelled")
    );
    assert!(fixture.completions.try_recv().is_err());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn child_work_cancellation_after_response_preserves_actual_usage() {
    let _retry = codewhale_runtime::retry_status::test_guard();
    codewhale_runtime::retry_status::clear_rate_limit();
    let mut fixture = fixture("hold", 15, 2).await;
    tokio::time::timeout(Duration::from_secs(30), fixture.report_started.notified())
        .await
        .unwrap();
    let manager = Arc::clone(&fixture.manager);
    let guard = manager.write().await;
    fixture.release_report.notify_one();
    // Runtime billing publishes the decoded response before it waits for the
    // worker ledger lock. This makes the cancellation seam deterministic.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let entry = fixture.mailbox.recv().await.unwrap();
            if let MailboxMessage::TokenUsage {
                agent_id,
                source_id,
                usage,
                ..
            } = entry.message
                && agent_id == "report-worker"
                && usage_total_tokens(&usage) == 30
            {
                assert!(source_id.starts_with("child:report-worker:turn:"));
                assert!(source_id.contains(":request:2:dispatch:"));
                break;
            }
        }
    })
    .await
    .unwrap();
    fixture.cancel.cancel();
    drop(guard);
    let result = fixture.finish().await;
    assert_eq!(
        result.status,
        SubAgentStatus::Cancelled,
        "{:?} / {:?}",
        result.result,
        fixture.manager.read().await.worker_records["report-worker"].error
    );
    assert_eq!(result.usage.as_ref().unwrap().total_tokens, Some(45));
    assert!(!fixture.manager.read().await.worker_records["report-worker"].has_unreported_usage);
    assert!(
        fixture
            .completions
            .try_recv()
            .unwrap()
            .payload
            .contains("cancelled")
    );
    assert!(fixture.completions.try_recv().is_err());
}

#[tokio::test]
async fn child_job_preserves_the_original_deadline_without_a_reserve() {
    let tmp = tempdir().unwrap();
    let mut runtime = stub_runtime();
    runtime.context = ToolContext::new(tmp.path().to_path_buf());
    runtime.manager = Arc::new(RwLock::new(SubAgentManager::new(
        tmp.path().to_path_buf(),
        1,
    )));
    runtime
        .manager
        .write()
        .await
        .register_worker(make_worker_spec("expired", tmp.path().to_path_buf()));
    runtime.worker_profile.wall_deadline_ms = Some(epoch_millis_now().saturating_sub(1));
    let authority = engine::ChildAuthority::capture(
        runtime.clone(),
        FleetRole::Worker,
        "expired".into(),
        "report".into(),
        None,
    );
    let job = engine::ChildJob::admitted(
        authority,
        SubAgentAssignment::new("report".into(), None),
        Instant::now(),
        2,
        false,
        None,
    )
    .await
    .unwrap();
    assert!(
        job.deadline
            .is_some_and(|deadline| deadline <= Instant::now())
    );
    assert_eq!(job.steps(), 0, "no model turn was admitted");
    assert!(!runtime.manager.read().await.worker_records["expired"].has_unreported_usage);
}

fn git(root: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Addendum F4 (fleet-5): cancelling keeps the work. A Stop on a
/// write-scoped child appends the same preservation receipt a budget death
/// gets, exactly once, and leaves a read-only child's result alone.
#[tokio::test]
async fn cancel_appends_work_preservation_note_once() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "--quiet"]);
    git(root, &["config", "user.name", "Budget test"]);
    git(root, &["config", "user.email", "budget@example.invalid"]);
    fs::write(root.join("src.rs"), "baseline\n").unwrap();
    git(root, &["add", "--", "src.rs"]);
    git(root, &["commit", "--quiet", "-m", "baseline"]);

    let manager = Arc::new(RwLock::new(SubAgentManager::new(root.to_path_buf(), 2)));
    for (agent_id, write) in [("cancel-writer", true), ("cancel-scout", false)] {
        let mut spec = make_worker_spec(agent_id, root.to_path_buf());
        spec.runtime_profile.permissions.write = write;
        let mut guard = manager.write().await;
        guard.register_worker(spec);
        let (input_tx, _input_rx) = mpsc::unbounded_channel();
        let mut agent = SubAgent::new(
            agent_id.to_string(),
            FleetRole::Worker,
            "work that gets stopped".to_string(),
            SubAgentAssignment {
                native_preset: None,
                objective: "edit".to_string(),
                role: Some("worker".to_string()),
            },
            "deepseek-v4-flash".to_string(),
            None,
            None,
            input_tx,
            root.to_path_buf(),
            guard.current_session_boot_id.clone(),
        );
        agent.task_handle = Some(tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }));
        guard.agents.insert(agent_id.to_string(), agent);
    }
    fs::create_dir_all(root.join("scratch")).unwrap();
    fs::write(root.join("scratch/half-done.rs"), "wip\n").unwrap();

    let stopped = manager.write().await.cancel_agent("cancel-writer").unwrap();
    let preserved = preserve_cancelled_work(&manager, stopped).await;
    let text = preserved.result.as_deref().unwrap_or_default();
    assert!(text.starts_with(CANCELLED_BY_PARENT_RESULT), "{text}");
    assert!(text.contains("scratch/half-done.rs"), "{text}");
    let stored = manager.read().await.get_result("cancel-writer").unwrap();
    assert_eq!(stored.result, preserved.result, "the receipt is persisted");

    // A repeated Stop does not stack a second receipt.
    let again = manager.write().await.cancel_agent("cancel-writer").unwrap();
    let again = preserve_cancelled_work(&manager, again).await;
    assert_eq!(again.result, preserved.result);

    // A read-only child has no baseline: its result stays the plain Stop.
    let scout = manager.write().await.cancel_agent("cancel-scout").unwrap();
    let scout = preserve_cancelled_work(&manager, scout).await;
    assert_eq!(scout.result.as_deref(), Some(CANCELLED_BY_PARENT_RESULT));
}

/// F4: a Stop cascades to descendants, and each write-scoped descendant
/// stopped with the parent gets its own receipt; a read-only one does not.
#[tokio::test]
async fn cancel_receipts_each_writing_descendant_stopped_with_its_parent() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "--quiet"]);
    git(root, &["config", "user.name", "Budget test"]);
    git(root, &["config", "user.email", "budget@example.invalid"]);
    fs::write(root.join("src.rs"), "baseline\n").unwrap();
    git(root, &["add", "--", "src.rs"]);
    git(root, &["commit", "--quiet", "-m", "baseline"]);

    let manager = Arc::new(RwLock::new(SubAgentManager::new(root.to_path_buf(), 4)));
    for (agent_id, write, parent) in [
        ("tree-parent", true, None),
        ("tree-writer", true, Some("tree-parent")),
        ("tree-scout", false, Some("tree-parent")),
        ("tree-stranger", true, None),
    ] {
        let mut spec = make_worker_spec(agent_id, root.to_path_buf());
        spec.runtime_profile.permissions.write = write;
        spec.parent_run_id = parent.map(str::to_string);
        let mut guard = manager.write().await;
        guard.register_worker(spec);
        let (input_tx, _input_rx) = mpsc::unbounded_channel();
        let mut agent = SubAgent::new(
            agent_id.to_string(),
            FleetRole::Worker,
            "work that gets stopped".to_string(),
            SubAgentAssignment {
                native_preset: None,
                objective: "edit".to_string(),
                role: Some("worker".to_string()),
            },
            "deepseek-v4-flash".to_string(),
            None,
            None,
            input_tx,
            root.to_path_buf(),
            guard.current_session_boot_id.clone(),
        );
        agent.task_handle = Some(tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }));
        guard.agents.insert(agent_id.to_string(), agent);
    }
    fs::create_dir_all(root.join("scratch")).unwrap();
    fs::write(root.join("scratch/half-done.rs"), "wip\n").unwrap();

    // The cascade order of `cancel_agent_for_session`: descendants, then the
    // target. The unrelated writer is stopped too but is not a descendant.
    let parent = {
        let mut guard = manager.write().await;
        for id in ["tree-writer", "tree-scout", "tree-stranger"] {
            guard.cancel_agent(id).unwrap();
        }
        guard.cancel_agent("tree-parent").unwrap()
    };
    let parent = preserve_cancelled_work(&manager, parent).await;
    assert!(
        parent
            .result
            .as_deref()
            .is_some_and(|text| text.contains("scratch/half-done.rs")),
        "{:?}",
        parent.result
    );

    let guard = manager.read().await;
    let writer = guard.get_result("tree-writer").unwrap();
    let writer_text = writer.result.as_deref().unwrap_or_default();
    assert!(
        writer_text.starts_with(CANCELLED_BY_PARENT_RESULT),
        "{writer_text}"
    );
    assert!(
        writer_text.contains("scratch/half-done.rs"),
        "{writer_text}"
    );
    let scout = guard.get_result("tree-scout").unwrap();
    assert_eq!(scout.result.as_deref(), Some(CANCELLED_BY_PARENT_RESULT));
    let stranger = guard.get_result("tree-stranger").unwrap();
    assert_eq!(stranger.result.as_deref(), Some(CANCELLED_BY_PARENT_RESULT));
}

/// #5529: a budget death must name the work the worker left on disk. The
/// spawn-time delivery baseline is what makes the inventory attributable to
/// this worker rather than the parent's own dirty files.
#[tokio::test]
async fn run_death_preservation_note_names_surviving_workspace_changes() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "--quiet"]);
    git(root, &["config", "user.name", "Budget test"]);
    git(root, &["config", "user.email", "budget@example.invalid"]);
    fs::write(root.join("src.rs"), "baseline\n").unwrap();
    git(root, &["add", "--", "src.rs"]);
    git(root, &["commit", "--quiet", "-m", "baseline"]);

    let manager = Arc::new(RwLock::new(SubAgentManager::new(root.to_path_buf(), 2)));
    let mut spec = make_worker_spec("preserve-worker", root.to_path_buf());
    spec.runtime_profile.permissions.write = true;
    manager.write().await.register_worker(spec);

    // The worker's unfinished work lands after the baseline was captured.
    fs::create_dir_all(root.join("scratch")).unwrap();
    fs::write(root.join("scratch/leftover.rs"), "wip\n").unwrap();

    let mut runtime = stub_runtime();
    runtime.manager = Arc::clone(&manager);

    let note =
        budget_work_preservation_note(&runtime.manager, "preserve-worker", "wall_time_budget")
            .await
            .expect("write-scoped worker has a baseline");
    assert!(
        note.contains("scratch/leftover.rs"),
        "note should name the surviving path: {note}"
    );
    assert!(note.contains(&root.display().to_string()), "{note}");

    // A read-only worker captured no baseline — there is no file work to
    // inventory and the note stays absent rather than lying.
    let mut scout_spec = make_worker_spec("scout-worker", root.to_path_buf());
    scout_spec.runtime_profile.permissions.write = false;
    manager.write().await.register_worker(scout_spec);
    assert!(
        budget_work_preservation_note(&runtime.manager, "scout-worker", "wall_time_budget")
            .await
            .is_none()
    );

    // A write-scoped worker that changed nothing still gets an explicit
    // "no changes" receipt instead of silence.
    let mut clean_spec = make_worker_spec("clean-worker", root.to_path_buf());
    clean_spec.runtime_profile.permissions.write = true;
    clean_spec.workspace = root.to_path_buf();
    let clean_root = tempdir().unwrap();
    let clean_path = clean_root.path();
    git(clean_path, &["init", "--quiet"]);
    git(clean_path, &["config", "user.name", "Budget test"]);
    git(
        clean_path,
        &["config", "user.email", "budget@example.invalid"],
    );
    fs::write(clean_path.join("src.rs"), "baseline\n").unwrap();
    git(clean_path, &["add", "--", "src.rs"]);
    git(clean_path, &["commit", "--quiet", "-m", "baseline"]);
    clean_spec.workspace = clean_path.to_path_buf();
    manager.write().await.register_worker(clean_spec);
    let note = budget_work_preservation_note(&runtime.manager, "clean-worker", "wall_time_budget")
        .await
        .expect("baseline exists");
    assert!(note.contains("No workspace changes"), "{note}");
}

fn git_out(root: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// #6194 item 4 / #5529: on an isolated worktree a budget death commits the
/// worker's uncommitted changes as labeled salvage instead of leaving them
/// for manual recovery.
#[tokio::test]
async fn budget_death_checkpoint_commits_uncommitted_work_on_isolated_worktree() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "--quiet"]);
    git(root, &["config", "user.name", "Budget test"]);
    git(root, &["config", "user.email", "budget@example.invalid"]);
    fs::write(root.join("src.rs"), "baseline\n").unwrap();
    git(root, &["add", "--", "src.rs"]);
    git(root, &["commit", "--quiet", "-m", "baseline"]);

    let manager = Arc::new(RwLock::new(SubAgentManager::new(root.to_path_buf(), 2)));
    let mut spec = make_worker_spec("checkpoint-worker", root.to_path_buf());
    spec.runtime_profile.permissions.write = true;
    spec.launch_manifest = Some(ChildLaunchManifest {
        activation: None,
        owner_session: "root".to_string(),
        child_id: "checkpoint-worker".to_string(),
        profile: spec.runtime_profile.clone(),
        prompt: spec.objective.clone(),
        cwd: Some(root.display().to_string()),
        worktree: true,
        writable_roots: vec![root.display().to_string()],
        writable_files: Vec::new(),
        coordination_contracts: Vec::new(),
        expected_artifact: None,
        deliverables: Vec::new(),
        resume_identity: None,
        generation: 1,
        resume_from_agent_id: None,
        worktree_root: None,
    });
    manager.write().await.register_worker(spec);
    fs::write(root.join("src.rs"), "baseline\nuncommitted fix\n").unwrap();
    fs::write(root.join("new.rs"), "wip\n").unwrap();

    let mut runtime = stub_runtime();
    runtime.manager = Arc::clone(&manager);
    let note =
        budget_work_preservation_note(&runtime.manager, "checkpoint-worker", "wall_time_budget")
            .await
            .expect("note");
    assert!(
        note.contains("checkpointed in commit"),
        "note should name the salvage commit: {note}"
    );
    let subject = git_out(root, &["log", "--format=%s", "-1"]);
    assert!(
        subject.starts_with("checkpoint: checkpoint-worker (wall_time_budget)"),
        "marker message names the worker and cause: {subject}"
    );
    assert!(
        git_out(root, &["status", "--porcelain=v1", "--"]).is_empty(),
        "checkpoint leaves a clean tree"
    );
}

/// A shared checkout may hold the parent's or a sibling's dirty files, so no
/// auto-commit happens there — the note keeps the manual-salvage wording.
#[tokio::test]
async fn budget_death_checkpoint_skips_shared_checkout() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "--quiet"]);
    git(root, &["config", "user.name", "Budget test"]);
    git(root, &["config", "user.email", "budget@example.invalid"]);
    fs::write(root.join("src.rs"), "baseline\n").unwrap();
    git(root, &["add", "--", "src.rs"]);
    git(root, &["commit", "--quiet", "-m", "baseline"]);

    let manager = Arc::new(RwLock::new(SubAgentManager::new(root.to_path_buf(), 2)));
    let mut spec = make_worker_spec("shared-worker", root.to_path_buf());
    spec.runtime_profile.permissions.write = true;
    manager.write().await.register_worker(spec);
    fs::write(root.join("src.rs"), "baseline\nuncommitted fix\n").unwrap();

    let mut runtime = stub_runtime();
    runtime.manager = Arc::clone(&manager);
    let note = budget_work_preservation_note(&runtime.manager, "shared-worker", "wall_time_budget")
        .await
        .expect("note");
    assert!(!note.contains("checkpointed in commit"), "{note}");
    assert!(note.contains("survive on disk"), "{note}");
    assert!(
        !git_out(root, &["status", "--porcelain=v1", "--"]).is_empty(),
        "shared checkout stays dirty"
    );
}

/// When the worker committed everything itself before death, the note says so
/// instead of claiming a checkpoint or manual salvage.
#[tokio::test]
async fn budget_death_checkpoint_reports_worker_committed_tree() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "--quiet"]);
    git(root, &["config", "user.name", "Budget test"]);
    git(root, &["config", "user.email", "budget@example.invalid"]);
    fs::write(root.join("src.rs"), "baseline\n").unwrap();
    git(root, &["add", "--", "src.rs"]);
    git(root, &["commit", "--quiet", "-m", "baseline"]);

    let manager = Arc::new(RwLock::new(SubAgentManager::new(root.to_path_buf(), 2)));
    let mut spec = make_worker_spec("tidy-worker", root.to_path_buf());
    spec.runtime_profile.permissions.write = true;
    spec.launch_manifest = Some(ChildLaunchManifest {
        activation: None,
        owner_session: "root".to_string(),
        child_id: "tidy-worker".to_string(),
        profile: spec.runtime_profile.clone(),
        prompt: spec.objective.clone(),
        cwd: Some(root.display().to_string()),
        worktree: true,
        writable_roots: vec![root.display().to_string()],
        writable_files: Vec::new(),
        coordination_contracts: Vec::new(),
        expected_artifact: None,
        deliverables: Vec::new(),
        resume_identity: None,
        generation: 1,
        resume_from_agent_id: None,
        worktree_root: None,
    });
    manager.write().await.register_worker(spec);
    fs::write(root.join("src.rs"), "baseline\nworker fix\n").unwrap();
    git(root, &["add", "--", "src.rs"]);
    git(root, &["commit", "--quiet", "-m", "worker fix"]);

    let mut runtime = stub_runtime();
    runtime.manager = Arc::clone(&manager);
    let note = budget_work_preservation_note(&runtime.manager, "tidy-worker", "wall_time_budget")
        .await
        .expect("note");
    assert!(note.contains("committed before death"), "{note}");
}

fn assistant_message(content: Vec<ContentBlock>) -> Message {
    Message {
        role: Role::Assistant,
        content,
    }
}

fn tool_use(name: &str, input: Value) -> ContentBlock {
    ContentBlock::ToolUse {
        execution_id: None,
        id: format!("call_{name}"),
        name: name.to_string(),
        input,
        caller: None,
        thought_signature: None,
    }
}

#[test]
fn partial_handback_reads_only_worker_owned_history() {
    let worker_call = new_child_execution_id("worker");
    let parent_call = new_child_execution_id("parent");
    let messages: Vec<Message> = serde_json::from_value(json!([
        {"role":"assistant","content":[
            {"type":"text","text":"INHERITED_REPORT"},
            {"type":"tool_use","id":"legacy","name":"read","input":{"path":"inherited-legacy.md"}}
        ]},
        {"role":"user","content":[
            {"type":"tool_result","tool_use_id":"legacy","content":"inherited output"}
        ]},
        {"role":"system","content":[{"type":"text","text":SUBAGENT_CONTEXT_OPEN}]},
        {"role":"assistant","content":[
            {"type":"text","text":"EARLIER_REPORT"},
            {"type":"tool_use","id":"reused","execution_id":parent_call,"name":"read","input":{"path":"parent.md"}},
            {"type":"tool_use","id":"reused","execution_id":worker_call,"name":"read","input":{"path":"worker.md"}}
        ]},
        {"role":"user","content":[
            {"type":"tool_result","tool_use_id":"reused","execution_id":parent_call,"content":"PARENT_OUTPUT"},
            {"type":"tool_result","tool_use_id":"reused","execution_id":worker_call,"content":"WORKER_OUTPUT"}
        ]},
        {"role":codewhale_models::INTERRUPTED_ASSISTANT_ROLE,"content":[
            {"type":"text","text":"LATEST_REPORT"},
            {"type":"text","text":"SECOND_BLOCK"}
        ]}
    ])).unwrap();
    let digest = budget_handback::partial_text(&messages, "worker", true, None, str::to_owned);
    assert!(
        digest.contains("Read worker.md — result retained"),
        "{digest}"
    );
    assert!(
        digest.contains("Worker report (unverified):\nLATEST_REPORT\nSECOND_BLOCK"),
        "{digest}"
    );
    for omitted in [
        "INHERITED_REPORT",
        "inherited-legacy.md",
        "parent.md",
        "EARLIER_REPORT",
        "PARENT_OUTPUT",
        "WORKER_OUTPUT",
    ] {
        assert!(!digest.contains(omitted), "{digest}");
    }

    let markerless: Vec<_> = messages
        .into_iter()
        .filter(|message| message.role != Role::System)
        .collect();
    let digest = budget_handback::partial_text(&markerless, "worker", true, None, str::to_owned);
    assert!(
        digest.contains("Read worker.md — result retained"),
        "{digest}"
    );
    assert!(
        digest.contains("No attributable worker report was retained."),
        "{digest}"
    );
    for omitted in [
        "INHERITED_REPORT",
        "inherited-legacy.md",
        "parent.md",
        "LATEST_REPORT",
    ] {
        assert!(!digest.contains(omitted), "{digest}");
    }
}

#[test]
fn partial_handback_pairs_results_within_their_call_segment() {
    let own = new_child_execution_id("worker");
    let duplicate = new_child_execution_id("worker");
    let wrong_provider = new_child_execution_id("worker");
    let wrong_execution = new_child_execution_id("worker");
    let missing = new_child_execution_id("worker");
    let messages: Vec<Message> = serde_json::from_value(json!([
        {"role":"assistant","content":[
            {"type":"tool_use","id":"reused","name":"read","input":{"path":"legacy-first.md"}},
            {"type":"tool_use","id":"unambiguous","name":"read","input":{"path":"legacy-unambiguous.md"}},
            {"type":"tool_use","id":"duplicate-call","execution_id":duplicate,"name":"read","input":{"path":"duplicate-call-first.md"}}
        ]},
        {"role":"user","content":[
            {"type":"tool_result","tool_use_id":"reused","is_error":true,"content":"first legacy terminal"},
            {"type":"tool_result","tool_use_id":"unambiguous","is_error":true,"content":"retained legacy terminal"},
            {"type":"tool_result","tool_use_id":"duplicate-call","execution_id":duplicate,"content":"duplicate call terminal"}
        ]},
        {"role":"assistant","content":[
            {"type":"tool_use","id":"reused","name":"read","input":{"path":"legacy-second.md"}},
            {"type":"tool_use","id":"pair","execution_id":own,"name":"read","input":{"path":"duplicate-result.md"}},
            {"type":"tool_use","id":"pair","execution_id":wrong_provider,"name":"read","input":{"path":"wrong-provider.md"}},
            {"type":"tool_use","id":"pair","execution_id":missing,"name":"read","input":{"path":"missing.md"}},
            {"type":"tool_use","id":"duplicate-call","execution_id":duplicate,"name":"read","input":{"path":"duplicate-call-second.md"}}
        ]},
        {"role":"user","content":[
            {"type":"tool_result","tool_use_id":"pair","execution_id":own,"content":"duplicate result 1"},
            {"type":"tool_result","tool_use_id":"pair","execution_id":own,"content":"duplicate result 2"},
            {"type":"tool_result","tool_use_id":"different","execution_id":wrong_provider,"content":"wrong provider id"},
            {"type":"tool_result","tool_use_id":"pair","execution_id":wrong_execution,"content":"wrong execution id"},
            {"type":"tool_result","tool_use_id":"pair","content":"legacy mismatch"}
        ]},
        {"role":"assistant","content":[{"type":"text","text":"closing frame"}]},
        {"role":"user","content":[
            {"type":"tool_result","tool_use_id":"reused","content":"late legacy result"},
            {"type":"tool_result","tool_use_id":"pair","execution_id":missing,"content":"late execution result"}
        ]}
    ])).unwrap();
    let digest = budget_handback::partial_text(&messages, "worker", false, None, str::to_owned);
    for expected in [
        "legacy-first.md — ambiguous transcript record",
        "legacy-second.md — ambiguous transcript record",
        "legacy-unambiguous.md — error result retained",
        "duplicate-result.md — ambiguous transcript record",
        "duplicate-call-first.md — ambiguous transcript record",
        "duplicate-call-second.md — ambiguous transcript record",
        "wrong-provider.md — no result evidence",
        "missing.md — no result evidence",
    ] {
        assert!(digest.contains(expected), "{digest}");
    }
}

#[test]
fn partial_handback_omits_raw_blocks_and_redacts_before_clipping() {
    let late_secret = "long-canary-credential".repeat(6);
    let secret_values = [late_secret.clone()];
    let report = format!("{}{}", "界".repeat(3_990), late_secret);
    let messages: Vec<Message> = serde_json::from_value(json!([
        {"role":"assistant","content":[
            {"type":"text","text":report},
            {"type":"thinking","thinking":"THINKING_CANARY"},
            {"type":"tool_use","id":"sandbox","name":"Bash","input":{"command":"COMMAND_CANARY"}},
            {"type":"tool_use","id":"search","name":"Grep","input":{"path":"docs","query":"QUERY_CANARY"}},
            {"type":"tool_use","id":"parent","name":"Read","input":{"path":"../PARENT_PATH_CANARY"}},
            {"type":"tool_use","id":"abs","name":"Read","input":{"path":"/tmp/ABSOLUTE_PATH_CANARY"}},
            {"type":"tool_use","id":"drive","name":"Read","input":{"path":"C:/DRIVE_PATH_CANARY"}},
            {"type":"tool_use","id":"private","name":"Read","input":{"path":".env/PRIVATE_PATH_CANARY"}},
            {"type":"tool_use","id":"long","name":"Read","input":{"path":format!("{}{}", "a".repeat(110), late_secret)}},
            {"type":"tool_use","id":"url","name":"TOOL_NAME_CANARY","input":{"url":"https://example.com/URL_CANARY"}}
        ]},
        {"role":"user","content":[
            {"type":"tool_result","tool_use_id":"sandbox","content":"OUTPUT_CANARY","is_error":true},
            {"type":"tool_result","tool_use_id":"search","content":"Tool not executed: request cancelled."},
            {"type":"tool_result","tool_use_id":"abs","content":codewhale_runtime::tool_history_repair::CRASH_REPAIR_CONTENT}
        ]}
    ])).unwrap();
    let digest = budget_handback::partial_text(&messages, "worker", false, None, |text| {
        crate::client::redact_model_bound_text(text, &secret_values)
    });
    assert!(digest.contains("Shell — error result retained"), "{digest}");
    assert!(
        digest.contains("Search files docs — no result evidence"),
        "{digest}"
    );
    assert_eq!(
        digest.matches("Read — no result evidence").count(),
        4,
        "{digest}"
    );
    assert!(digest.contains("Worker report (unverified)"), "{digest}");
    assert!(
        digest.contains(&format!("{}[redacted]", "a".repeat(110))),
        "{digest}"
    );
    for omitted in ["CANARY", "long-can", "https://"] {
        assert!(!digest.contains(omitted), "{digest}");
    }
}

#[test]
fn partial_handback_caps_tool_entries_and_reports_overflow() {
    let mut messages: Vec<Message> = (0..14)
        .map(|i| {
            assistant_message(vec![tool_use(
                "Read",
                json!({"path": format!("file_{i}.rs/{}", "x".repeat(160))}),
            )])
        })
        .collect();
    messages.push(assistant_message(vec![ContentBlock::Text {
        text: "界".repeat(5_000),
        cache_control: None,
    }]));
    let digest = budget_handback::partial_text(&messages, "worker", false, None, str::to_owned);
    assert!(digest.contains("...and 2 more"), "{digest}");
    assert!(!digest.contains("file_0.rs"), "{digest}");
    assert!(digest.contains("file_13.rs"), "{digest}");
    assert!(digest.chars().count() <= 4_000, "{digest}");
    assert_eq!(digest.matches(" — ").count(), 12);
    assert!(digest.contains("of 5000 characters shown"), "{digest}");
    assert!(digest.ends_with('界'), "{digest}");
}

#[test]
fn partial_handback_reports_when_nothing_was_recorded() {
    let messages = [Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "do the thing".to_string(),
            cache_control: None,
        }],
    }];
    let digest = budget_handback::partial_text(&messages, "worker", false, None, str::to_owned);
    assert_eq!(
        digest,
        "No assistant text was recorded. Inspect the retained transcript for details."
    );
}

#[test]
fn budget_repair_only_rewrites_the_newly_synthesized_final_execution() {
    for (first, last) in [(Some("first"), Some("last")), (None, None)] {
        let mut messages: Vec<Message> = serde_json::from_value(json!([
            {"role":"assistant","content":[{"type":"tool_use","id":"reused","execution_id":first,"name":"read","input":{}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"reused","execution_id":first,"content":"earlier completed output"}]},
            {"role":"assistant","content":[{"type":"tool_use","id":"reused","execution_id":last,"name":"read","input":{}}]}
        ])).unwrap();
        let earlier = messages[..2].to_vec();
        budget_handback::repair_stopped_tool_calls(&mut messages, "fixture deadline");
        assert_eq!(&messages[..2], earlier.as_slice());
        assert!(
            matches!(&messages[3].content[0], ContentBlock::ToolResult { execution_id, content, .. }
            if execution_id.as_deref() == last && content.contains("budget_exhausted"))
        );
    }
}
