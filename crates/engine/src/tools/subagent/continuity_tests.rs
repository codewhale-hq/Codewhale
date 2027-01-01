use super::tests::{delayed_chat_client, stub_runtime};
use super::*;
use tempfile::{TempDir, tempdir};

fn text_message(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.into(),
            cache_control: None,
        }],
    }
}

fn shared_store() -> (TempDir, PathBuf, SubAgentManager, SubAgentManager) {
    let dir = tempdir().unwrap();
    let workspace = dir.path().canonicalize().unwrap();
    let open = || {
        SubAgentManager::new(workspace.clone(), 4)
            .with_state_path(default_state_path(&workspace).unwrap())
    };
    let (first, second) = (open(), open());
    (dir, workspace, first, second)
}

fn use_direct_child(manager: &mut SubAgentManager, id: &str) {
    let record = manager.worker_records.get_mut(id).unwrap();
    record.parent_run_id = None;
    record.spec.parent_run_id = None;
    record.spec.model = "deepseek-v4-flash".into();
    record.spec.agent_type = FleetRole::Scout;
    record.spec.runtime_profile = WorkerRuntimeProfile::for_role(FleetRole::Scout);
    let agent = manager.agents.get_mut(id).unwrap();
    agent.agent_type = FleetRole::Scout;
    agent.model = "deepseek-v4-flash".into();
}

fn publish(manager: &mut SubAgentManager) {
    manager
        .with_store_transaction(|held| held.persist_state_synchronously())
        .unwrap();
}

async fn settled(manager: &SharedSubAgentManager, agent_id: &str) -> SubAgentResult {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let result = manager.read().await.get_result(agent_id).unwrap();
            if result.status != SubAgentStatus::Running {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("child settles")
}

async fn runtime_with_delay(
    manager: &SharedSubAgentManager,
    workspace: &Path,
    delay: Duration,
    answer: &str,
) -> (
    SubAgentRuntime,
    Arc<std::sync::atomic::AtomicUsize>,
    Arc<std::sync::Mutex<Vec<Value>>>,
) {
    let (client, calls, bodies, config) = delayed_chat_client(delay, answer).await;
    let mut runtime = stub_runtime();
    runtime.manager = Arc::clone(manager);
    runtime.context = ToolContext::new(workspace);
    runtime.client = client;
    runtime.api_config = Some(Arc::new(config));
    runtime.model = "deepseek-v4-flash".into();
    (runtime, calls, bodies)
}

async fn wait_for_request(calls: &std::sync::atomic::AtomicUsize) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while calls.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("child reaches its model request");
}

#[tokio::test]
async fn closing_the_session_keeps_a_writer_resumable_with_its_scope_and_unread_mail() {
    let dir = tempdir().unwrap();
    let workspace = dir.path().canonicalize().unwrap();
    std::fs::create_dir(workspace.join("src")).unwrap();
    let manager = new_shared_subagent_manager(workspace.clone(), 4);
    let (runtime, calls, _) =
        runtime_with_delay(&manager, &workspace, Duration::from_secs(60), "late").await;
    let agent_id = manager
        .write()
        .await
        .spawn_background_with_assignment_options(
            Arc::clone(&manager),
            runtime,
            FleetRole::Builder,
            "edit src".into(),
            SubAgentAssignment::new("fixture".into(), None),
            Some(vec![]),
            SubAgentSpawnOptions {
                write_claim: Some(WriteScopeClaim {
                    owner: String::new(),
                    roots: vec!["src".into()],
                    exact_files: vec![],
                    contracts: vec![],
                }),
                ..Default::default()
            },
            None,
        )
        .unwrap()
        .agent_id;
    wait_for_request(&calls).await;
    let receipt = manager
        .write()
        .await
        .queue_running_parent_message(&agent_id, "Keep the public names.".into())
        .unwrap();
    assert!(receipt.woke, "{}", receipt.note);

    let closing = Arc::clone(&manager);
    tokio::task::spawn_blocking(move || {
        closing
            .blocking_write()
            .interrupt_children_for_shutdown("workspace")
            .unwrap();
    })
    .await
    .unwrap();
    let closed = settled(&manager, &agent_id).await;
    assert_eq!(
        closed.status,
        SubAgentStatus::Interrupted(SUBAGENT_SESSION_CLOSED_REASON.into())
    );
    assert!(subagent_checkpoint_is_continuable(&closed));
    assert!(manager.read().await.active_coordination_owners().is_empty());
    drop(manager);

    let reopened = new_shared_subagent_manager(workspace.clone(), 4);
    assert_eq!(
        reopened.read().await.queued_mail_depth(&agent_id),
        Some(1),
        "an unread message survives the restart"
    );
    let (runtime, _, bodies) =
        runtime_with_delay(&reopened, &workspace, Duration::ZERO, "done").await;
    let successor = reopened
        .write()
        .await
        .resume_from_checkpoint(
            Arc::clone(&reopened),
            runtime,
            &agent_id,
            "Continue the edit.",
        )
        .unwrap()
        .agent_id;
    let claim = reopened
        .read()
        .await
        .saved_write_claim(&successor)
        .expect("the continuation keeps its write scope");
    assert_eq!(claim.0.roots, vec!["src"]);
    assert_eq!(
        settled(&reopened, &successor).await.status,
        SubAgentStatus::Completed
    );
    let request = bodies.lock().unwrap()[0].to_string();
    let unread = request.find("Keep the public names.").expect("unread mail");
    let latest = request.find("Continue the edit.").expect("latest message");
    assert!(unread < latest, "older mail comes first");
    assert_eq!(reopened.read().await.queued_mail_depth(&agent_id), None);
}

#[tokio::test]
async fn a_message_is_either_read_by_the_child_or_kept_queued() {
    let dir = tempdir().unwrap();
    let workspace = dir.path().canonicalize().unwrap();
    let manager = new_shared_subagent_manager(workspace.clone(), 4);
    let (runtime, calls, bodies) =
        runtime_with_delay(&manager, &workspace, Duration::from_millis(400), "done").await;
    let agent_id = manager
        .write()
        .await
        .spawn_background_with_assignment_options(
            Arc::clone(&manager),
            runtime,
            FleetRole::Scout,
            "read the notes".into(),
            SubAgentAssignment::new("fixture".into(), None),
            Some(vec![]),
            SubAgentSpawnOptions::default(),
            None,
        )
        .unwrap()
        .agent_id;
    wait_for_request(&calls).await;
    manager
        .write()
        .await
        .queue_running_parent_message(&agent_id, "Also read the index.".into())
        .unwrap();
    assert_eq!(
        settled(&manager, &agent_id).await.status,
        SubAgentStatus::Completed
    );
    let read = bodies
        .lock()
        .unwrap()
        .iter()
        .any(|body| body.to_string().contains("Also read the index."));
    let held = manager.read().await;
    assert!(held.handed_mail.is_empty());
    assert_eq!(held.queued_mail_depth(&agent_id).is_none(), read);
}

#[tokio::test]
async fn another_process_cannot_stop_interrupt_or_message_a_live_worker() {
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let agent_id = owner.insert_test_running_direct_child("held", &workspace);
    publish(&mut owner);
    publish(&mut other);
    assert_eq!(
        other.get_result(&agent_id).unwrap().status,
        SubAgentStatus::Running
    );
    for error in [
        other
            .cancel_agent_for_session("workspace", &agent_id)
            .unwrap_err(),
        other
            .interrupt_child(&agent_id, None, "stop".into())
            .unwrap_err(),
        other.followup_child(&agent_id, "hello".into()).unwrap_err(),
    ] {
        assert!(
            error.to_string().contains("another Codewhale process"),
            "{error}"
        );
    }
    assert_eq!(
        other
            .finalize_session_close_for_session("workspace")
            .unwrap(),
        0
    );
    other.interrupt_children_for_shutdown("workspace").unwrap();
    publish(&mut owner);
    assert_eq!(
        owner.get_result(&agent_id).unwrap().status,
        SubAgentStatus::Running
    );

    drop(owner);
    publish(&mut other);
    assert_eq!(
        other.get_result(&agent_id).unwrap().status,
        SubAgentStatus::Interrupted(SUBAGENT_RESTART_REASON.into())
    );
    assert!(!other.is_live_coordination_owner(&agent_id));
}

#[tokio::test]
async fn a_background_save_keeps_a_continuation_started_by_another_process() {
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let (source, _) = owner.insert_test_interrupted_continuable_agent(
        "paused",
        &workspace,
        vec![text_message(Role::User, "earlier work")],
    );
    owner.record_worker_event(
        &source,
        AgentWorkerStatus::Interrupted,
        Some("test interrupt".into()),
        None,
        None,
    );
    publish(&mut owner);
    let successor = other
        .with_store_transaction(|held| {
            let successor = held.insert_test_running_direct_child("resumed", &workspace);
            held.resume_targets
                .insert(source.clone(), successor.clone());
            held.persist_state_synchronously()?;
            Ok(successor)
        })
        .unwrap();

    owner.persist_state().unwrap().join().unwrap();
    publish(&mut owner);
    assert_eq!(owner.resume_targets.get(&source), Some(&successor));
    assert_eq!(owner.continuation_target(&source).unwrap(), successor);
}

#[tokio::test]
async fn a_refused_operation_keeps_workers_that_were_not_saved_yet() {
    let (_dir, workspace, mut manager, _other) = shared_store();
    publish(&mut manager);
    let agent_id = manager.insert_test_running_direct_child("fresh", &workspace);
    assert!(
        manager
            .with_store_transaction(|_| -> Result<()> { Err(anyhow!("refused")) })
            .is_err()
    );
    assert!(manager.get_worker_record(&agent_id).is_some());
    publish(&mut manager);
    assert_eq!(
        manager.get_result(&agent_id).unwrap().status,
        SubAgentStatus::Running
    );
    manager.cancel_agent(&agent_id).unwrap();
    assert_eq!(
        manager.get_worker_record(&agent_id).unwrap().status,
        AgentWorkerStatus::Cancelled
    );
}

#[tokio::test]
async fn a_second_stop_keeps_the_write_claim_if_teardown_is_uncertain() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let agent_id = manager.insert_test_running_direct_child("stuck", dir.path());
    std::fs::create_dir(dir.path().join("src")).unwrap();
    manager
        .register_test_write_claim(&agent_id, vec!["src".into()], dir.path())
        .unwrap();
    let token = CancellationToken::new();
    manager.agents.get_mut(&agent_id).unwrap().stop_token = Some(token.clone());
    assert_eq!(
        manager.cancel_agent(&agent_id).unwrap().status,
        SubAgentStatus::Running
    );
    assert!(token.is_cancelled());
    let agent = manager.agents.get_mut(&agent_id).unwrap();
    agent.unsettled_launch = Some(Vec::new());
    assert_eq!(
        manager.cancel_agent(&agent_id).unwrap().status,
        SubAgentStatus::Running,
        "a task that is still alive keeps its scope"
    );
    let task = manager
        .agents
        .get_mut(&agent_id)
        .unwrap()
        .task_handle
        .take()
        .unwrap();
    task.abort();
    let _ = task.await;
    assert_eq!(
        manager.cancel_agent(&agent_id).unwrap().status,
        SubAgentStatus::Running
    );
    manager
        .interrupt_children_for_shutdown("workspace")
        .unwrap();
    assert!(manager.is_live_coordination_owner(&agent_id));
    assert!(manager.agents[&agent_id].unsettled_launch.is_some());
}

#[test]
fn a_continuation_names_tool_calls_that_have_no_recorded_result() {
    let call = |id: &str| ContentBlock::ToolUse {
        id: id.into(),
        name: "Bash".into(),
        input: json!({"command": "deploy"}),
        caller: None,
        thought_signature: None,
        execution_id: None,
    };
    let mut messages = vec![
        text_message(Role::User, "ship it"),
        Message {
            role: Role::Assistant,
            content: vec![call("call-open")],
        },
    ];
    let prompt = |messages: &[Message]| {
        build_resume_prompt(
            "ship it",
            &build_subagent_checkpoint("agent_a", "stopped", messages, 1, true),
            "Continue.",
        )
    };
    let open = prompt(&messages);
    assert!(open.contains("No result was recorded for these tool calls: Bash (id call-open)"));
    messages.push(Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "call-open".into(),
            content: "deployed".into(),
            is_error: None,
            content_blocks: None,
            execution: None,
            execution_id: None,
        }],
    });
    assert!(!prompt(&messages).contains("No result was recorded"));
    messages.push(Message {
        role: Role::Assistant,
        content: vec![call("call-open")],
    });
    assert!(
        prompt(&messages).contains("No result was recorded"),
        "a reused call id is still unresolved"
    );
}

#[tokio::test]
async fn read_only_and_separate_file_workers_run_beside_a_writer() {
    let dir = tempdir().unwrap();
    let workspace = dir.path().canonicalize().unwrap();
    let manager = new_shared_subagent_manager(workspace.clone(), 8);
    let (runtime, calls, _) =
        runtime_with_delay(&manager, &workspace, Duration::from_secs(60), "late").await;
    let mut held = manager.write().await;
    let mut start = |role: FleetRole, file: Option<&str>| {
        held.spawn_background_with_assignment_options(
            Arc::clone(&manager),
            runtime.clone(),
            role,
            "fixture".into(),
            SubAgentAssignment::new("fixture".into(), None),
            Some(vec![]),
            SubAgentSpawnOptions {
                write_claim: file.map(|file| WriteScopeClaim {
                    owner: String::new(),
                    roots: vec![],
                    exact_files: vec![file.into()],
                    contracts: vec![],
                }),
                ..Default::default()
            },
            None,
        )
    };
    let first = start(FleetRole::Builder, Some("a.txt")).unwrap().agent_id;
    let refused = start(FleetRole::Builder, Some("a.txt")).unwrap_err();
    assert!(refused.to_string().contains(&first), "{refused}");
    let mut running = vec![
        first,
        start(FleetRole::Builder, Some("b.txt")).unwrap().agent_id,
        start(FleetRole::Scout, None).unwrap().agent_id,
        start(FleetRole::Scout, None).unwrap().agent_id,
    ];
    drop(held);
    wait_for_request(&calls).await;
    let mut held = manager.write().await;
    for agent_id in &running {
        assert_eq!(
            held.get_result(agent_id).unwrap().status,
            SubAgentStatus::Running
        );
        assert!(held.get_worker_record(agent_id).is_some());
    }
    for agent_id in running.drain(..) {
        held.cancel_agent(&agent_id).unwrap();
        drop(held);
        assert_eq!(
            settled(&manager, &agent_id).await.status,
            SubAgentStatus::Cancelled
        );
        held = manager.write().await;
    }
    assert!(held.active_coordination_owners().is_empty());
}

#[tokio::test]
async fn a_worker_whose_process_exited_can_be_messaged_without_another_refresh() {
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let agent_id = owner.insert_test_running_direct_child("gone", &workspace);
    publish(&mut owner);
    publish(&mut other);
    assert!(other.followup_child(&agent_id, "early".into()).is_err());
    drop(owner);
    let receipt = other.followup_child(&agent_id, "late".into()).unwrap();
    assert_eq!(receipt.status, "interrupted");
    assert_eq!(receipt.queue_depth, 1);
}

#[tokio::test]
async fn a_message_read_in_another_process_is_not_delivered_again_after_it_exits() {
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let agent_id = owner.insert_test_running_direct_child("reader", &workspace);
    let mail = |text: &str, queued_at_ms| QueuedParentMessage {
        text: text.into(),
        queued_at_ms,
        wake: true,
    };
    owner.handed_mail.insert(
        agent_id.clone(),
        VecDeque::from([mail("read", 1), mail("unread", 2)]),
    );
    publish(&mut owner);
    publish(&mut other);
    assert_eq!(other.queued_mail_depth(&agent_id), None);
    let owner = Arc::new(RwLock::new(owner));
    let mut runtime = stub_runtime();
    runtime.manager = Arc::clone(&owner);
    let checkpoint = build_subagent_checkpoint(
        &agent_id,
        "checkpoint",
        &[text_message(Role::User, "read")],
        1,
        true,
    );
    continuity::project_checkpoint(&runtime, &agent_id, checkpoint, vec!["read".into()])
        .await
        .unwrap();
    drop(runtime);
    drop(owner);
    publish(&mut other);
    assert_eq!(
        other.followup_with_unread_parent_mail(&agent_id, "next"),
        "Earlier parent messages that were not read before the session stopped, oldest first:\n\nunread\n\nLatest parent message:\n\nnext"
    );
}

#[tokio::test]
async fn two_processes_cannot_both_continue_one_interrupted_worker() {
    let (_dir, workspace, mut first, mut second) = shared_store();
    let (source, _) = first.insert_test_interrupted_continuable_agent(
        "paused",
        &workspace,
        vec![text_message(Role::User, "earlier work")],
    );
    use_direct_child(&mut first, &source);
    first.record_worker_event(
        &source,
        AgentWorkerStatus::Interrupted,
        Some("test interrupt".into()),
        None,
        None,
    );
    publish(&mut first);
    publish(&mut second);
    let (first, second) = (Arc::new(RwLock::new(first)), Arc::new(RwLock::new(second)));
    let (runtime, calls, _) =
        runtime_with_delay(&first, &workspace, Duration::from_secs(60), "late").await;
    let successor = first
        .write()
        .await
        .resume_from_checkpoint(Arc::clone(&first), runtime, &source, "go on")
        .unwrap()
        .agent_id;
    wait_for_request(&calls).await;
    let (runtime, duplicate_calls, _) =
        runtime_with_delay(&second, &workspace, Duration::ZERO, "duplicate").await;
    second
        .write()
        .await
        .resume_from_checkpoint(Arc::clone(&second), runtime, &source, "go on")
        .unwrap_err();
    assert_eq!(duplicate_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    publish(&mut *second.write().await);
    assert_eq!(
        second.read().await.continuation_target(&source).unwrap(),
        successor
    );
    first.write().await.cancel_agent(&successor).unwrap();
    assert_eq!(
        settled(&first, &successor).await.status,
        SubAgentStatus::Cancelled
    );
}

#[tokio::test]
async fn stopping_a_parent_reports_a_child_that_runs_in_another_process() {
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let parent = owner.insert_test_running_direct_child("parent", &workspace);
    let local = owner.insert_test_running_direct_child("local", &workspace);
    publish(&mut owner);
    publish(&mut other);
    let remote = other.insert_test_running_direct_child("remote", &workspace);
    for (manager, child) in [(&mut owner, &local), (&mut other, &remote)] {
        let record = manager.worker_records.get_mut(child).unwrap();
        record.parent_run_id = Some(parent.clone());
        record.spec.parent_run_id = Some(parent.clone());
    }
    publish(&mut other);
    publish(&mut owner);
    let error = owner
        .cancel_agent_for_session("workspace", &parent)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(&remote) && !error.contains(&local),
        "{error}"
    );
    for stopped in [&parent, &local] {
        assert_eq!(
            owner.get_result(stopped).unwrap().status,
            SubAgentStatus::Cancelled
        );
    }
    publish(&mut other);
    assert_eq!(
        other.get_result(&remote).unwrap().status,
        SubAgentStatus::Running
    );
}

#[test]
fn a_killed_process_releases_its_worker_and_files_but_a_live_one_keeps_them() {
    const WORKSPACE_ENV: &str = "CODEWHALE_TEST_KILLED_OWNER_WORKSPACE";
    const TEST_NAME: &str = "tools::subagent::continuity_tests::a_killed_process_releases_its_worker_and_files_but_a_live_one_keeps_them";
    let open = |workspace: &Path| {
        let mut manager = SubAgentManager::new(workspace.to_path_buf(), 4)
            .with_state_path(default_state_path(workspace).unwrap());
        manager.load_state().unwrap();
        manager
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _entered = runtime.enter();
    if let Some(workspace) = std::env::var_os(WORKSPACE_ENV) {
        let workspace = PathBuf::from(workspace);
        let mut manager = open(&workspace);
        let agent_id = manager
            .with_store_transaction(|held| {
                let agent_id = held.insert_test_running_direct_child("owner", &workspace);
                held.register_test_write_claim(&agent_id, vec!["src".into()], &workspace)
                    .map_err(anyhow::Error::msg)?;
                held.agents.get_mut(&agent_id).unwrap().checkpoint =
                    Some(build_subagent_checkpoint(
                        &agent_id,
                        "step",
                        &[text_message(Role::User, "halfway")],
                        1,
                        true,
                    ));
                held.persist_state_synchronously()?;
                Ok(agent_id)
            })
            .unwrap();
        std::fs::write(workspace.join("ready.tmp"), agent_id).unwrap();
        std::fs::rename(workspace.join("ready.tmp"), workspace.join("ready")).unwrap();
        std::thread::sleep(Duration::from_secs(120));
        return;
    }

    let dir = tempdir().unwrap();
    let workspace = dir.path().canonicalize().unwrap();
    std::fs::create_dir(workspace.join("src")).unwrap();
    let mut process = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST_NAME])
        .env(WORKSPACE_ENV, &workspace)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !workspace.join("ready").exists() {
        if Instant::now() >= deadline {
            let _ = process.kill();
            panic!("the owning process never became ready");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let agent_id = std::fs::read_to_string(workspace.join("ready")).unwrap();
    let mut manager = open(&workspace);
    let claim = |manager: &mut SubAgentManager| {
        manager.with_store_transaction(|held| {
            let writer = held.insert_test_running_direct_child("writer", &workspace);
            held.register_test_write_claim(&writer, vec!["src".into()], &workspace)
                .map_err(anyhow::Error::msg)
        })
    };
    let refused = claim(&mut manager);
    let stop = manager.cancel_agent(&agent_id);
    let alive = process.try_wait().unwrap().is_none();
    process.kill().unwrap();
    process.wait().unwrap();
    assert!(alive, "the owning process was still running");
    assert!(refused.unwrap_err().to_string().contains(&agent_id));
    assert!(
        stop.unwrap_err()
            .to_string()
            .contains("another Codewhale process")
    );

    claim(&mut manager).expect("the files are free once the process is gone");
    let recovered = manager.get_result(&agent_id).unwrap();
    assert_eq!(
        recovered.status,
        SubAgentStatus::Interrupted(SUBAGENT_RESTART_REASON.into())
    );
    assert!(subagent_checkpoint_is_continuable(&recovered));
}

#[cfg(unix)]
#[tokio::test]
async fn interrupting_a_running_command_stops_it_and_the_worker_can_continue() {
    use axum::{Json, Router, routing::post};
    let dir = tempdir().unwrap();
    let workspace = dir.path().canonicalize().unwrap();
    std::fs::create_dir(workspace.join("src")).unwrap();
    let bodies = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let app = Router::new().route(
        "/{*path}",
        post({
            let bodies = Arc::clone(&bodies);
            move |Json(body): Json<Value>| {
                let first = {
                    let mut bodies = bodies.lock().unwrap();
                    bodies.push(body.clone());
                    bodies.len() == 1
                };
                let message = if first {
                    json!({"role": "assistant", "content": "Starting.", "tool_calls": [{
                        "id": "call_slow", "type": "function", "function": {
                            "name": "bash",
                            "arguments": json!({
                                "command": "touch src/started; sleep 4; touch src/finished"
                            }).to_string()
                        }
                    }]})
                } else {
                    json!({"role": "assistant", "content": "done"})
                };
                let response = super::tests::chat_fixture_response(
                    body["stream"].as_bool().unwrap_or(false),
                    json!({
                        "id": "chatcmpl-slow", "model": "deepseek-v4-flash",
                        "choices": [{"index": 0, "message": message,
                            "finish_reason": if first { "tool_calls" } else { "stop" }}],
                        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
                    }),
                );
                async move { response }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let config = codewhale_runtime::config::Config::default().with_legacy_root(
        Some("test-key".into()),
        Some(format!("http://{address}/v1")),
    );
    let manager = new_shared_subagent_manager(workspace.clone(), 4);
    let mut runtime = stub_runtime();
    runtime.manager = Arc::clone(&manager);
    runtime.context = ToolContext::new(&workspace);
    runtime.context.auto_approve = true;
    runtime.context.approval_mode = codewhale_execpolicy::ApprovalMode::Bypass;
    runtime.client = CodewhaleClient::new(&config).unwrap();
    runtime.api_config = Some(Arc::new(config));
    let scope = || {
        Some(WriteScopeClaim {
            owner: String::new(),
            roots: vec!["src".into()],
            exact_files: vec![],
            contracts: vec![],
        })
    };
    let agent_id = manager
        .write()
        .await
        .spawn_background_with_assignment_options(
            Arc::clone(&manager),
            runtime.clone(),
            FleetRole::Builder,
            "run the slow command".into(),
            SubAgentAssignment::new("fixture".into(), None),
            None,
            SubAgentSpawnOptions {
                write_claim: scope(),
                ..Default::default()
            },
            None,
        )
        .unwrap()
        .agent_id;
    let started = tokio::time::timeout(Duration::from_secs(20), async {
        while !workspace.join("src/started").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        started.is_ok(),
        "the command never started: {:?}",
        manager.read().await.get_result(&agent_id).unwrap()
    );
    manager
        .write()
        .await
        .interrupt_child(&agent_id, None, "pause".into())
        .unwrap();
    let stopped = settled(&manager, &agent_id).await;
    assert_eq!(stopped.status, SubAgentStatus::Interrupted("pause".into()));
    assert!(subagent_checkpoint_is_continuable(&stopped));
    assert!(manager.read().await.active_coordination_owners().is_empty());
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        !workspace.join("src/finished").exists(),
        "the interrupted command does not keep running"
    );
    let successor = manager
        .write()
        .await
        .resume_from_checkpoint(Arc::clone(&manager), runtime, &agent_id, "Carry on.")
        .unwrap()
        .agent_id;
    assert_eq!(
        settled(&manager, &successor).await.status,
        SubAgentStatus::Completed
    );
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 2, "the command is not sent again by itself");
    let request = bodies[1].to_string();
    assert!(request.contains("touch src/started"), "{request}");
    assert!(request.contains("Carry on."));
}

#[tokio::test]
async fn queued_mail_is_durable_before_return_and_survives_a_dropped_channel() {
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let (agent, rx) = owner.insert_test_running_agent_with_input("queue", &workspace);
    drop(rx);
    let receipt = owner
        .queue_running_parent_message(&agent, "pending".into())
        .unwrap();
    assert!(!receipt.woke);
    assert_eq!(receipt.queue_depth, 1);
    drop(owner);
    other.load_state().unwrap();
    assert_eq!(other.queued_mail[&agent][0].text, "pending");
}

#[tokio::test]
async fn failed_mail_storage_does_not_hand_a_message_to_the_worker() {
    let (_dir, workspace, mut owner, _other) = shared_store();
    let (agent, mut rx) = owner.insert_test_running_agent_with_input("queue", &workspace);
    owner.store_authority = None;
    let error = owner
        .queue_running_parent_message(&agent, "pending".into())
        .unwrap_err();
    assert!(error.to_string().contains("Could not save"));
    assert!(rx.try_recv().is_err());
    assert_eq!(owner.queued_mail_depth(&agent), None);
}

#[tokio::test]
async fn a_cold_reload_keeps_identical_messages_in_the_same_millisecond() {
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let id = owner.insert_test_running_direct_child("queue", &workspace);
    let note = QueuedParentMessage {
        text: "again".into(),
        queued_at_ms: 7,
        wake: true,
    };
    owner
        .queued_mail
        .insert(id.clone(), VecDeque::from([note.clone(), note]));
    publish(&mut owner);
    drop(owner);
    other.load_state().unwrap();
    assert_eq!(other.queued_mail_depth(&id), Some(2));
    publish(&mut other);
    assert_eq!(other.queued_mail_depth(&id), Some(2));
}

#[tokio::test]
async fn a_second_manager_cannot_claim_to_save_mail_to_a_foreign_terminal_record() {
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let (id, _) = owner.insert_test_interrupted_continuable_agent(
        "reader",
        &workspace,
        vec![text_message(Role::User, "earlier work")],
    );
    use_direct_child(&mut owner, &id);
    owner.record_worker_event(
        &id,
        AgentWorkerStatus::Interrupted,
        Some("paused".into()),
        None,
        None,
    );
    publish(&mut owner);
    publish(&mut other);
    let error = other.followup_child(&id, "new".into()).unwrap_err();
    assert!(
        error.to_string().contains("another Codewhale process"),
        "{error}"
    );
    assert_eq!(other.queued_mail_depth(&id), None);
    drop(owner);
    assert_eq!(
        other.followup_child(&id, "new".into()).unwrap().queue_depth,
        1
    );
}

#[tokio::test]
async fn resuming_a_compacted_worker_recovers_tool_output_and_late_queued_mail() {
    use codewhale_models::turn_classify::{
        COMPACTION_CHECKPOINT_PROVENANCE, COMPACTION_SUMMARY_MARKER,
    };
    let (_dir, workspace, mut owner, mut other) = shared_store();
    let mut summary = text_message(Role::User, COMPACTION_SUMMARY_MARKER);
    summary.content.push(ContentBlock::Text {
        text: COMPACTION_CHECKPOINT_PROVENANCE.into(),
        cache_control: None,
    });
    assert!(codewhale_models::turn_classify::is_wire_compaction_checkpoint_message(&summary));
    let history = vec![
        summary,
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "call_read".into(),
                name: "read_file".into(),
                input: json!({"path": "notes.txt"}),
                caller: None,
                thought_signature: None,
                execution_id: None,
            }],
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "call_read".into(),
                content: "retained tool output 5041".into(),
                is_error: None,
                content_blocks: None,
                execution: None,
                execution_id: None,
            }],
        },
    ];
    let (id, _) =
        owner.insert_test_interrupted_continuable_agent("reader", &workspace, history.clone());
    use_direct_child(&mut owner, &id);
    owner.record_worker_event(
        &id,
        AgentWorkerStatus::Interrupted,
        Some("paused".into()),
        None,
        None,
    );
    write_subagent_transcript_artifact_for_test(&workspace, &id, &history).unwrap();
    publish(&mut owner);
    other.load_state().unwrap();
    assert!(
        other
            .get_result(&id)
            .unwrap()
            .checkpoint
            .unwrap()
            .messages
            .is_empty()
    );
    owner
        .followup_child(&id, "late queued note".into())
        .unwrap();
    let manager = Arc::new(RwLock::new(other));
    let (runtime, _, bodies) =
        runtime_with_delay(&manager, &workspace, Duration::ZERO, "done").await;
    let successor = manager
        .write()
        .await
        .resume_from_checkpoint(Arc::clone(&manager), runtime, &id, "continue")
        .unwrap()
        .agent_id;
    assert_eq!(
        settled(&manager, &successor).await.status,
        SubAgentStatus::Completed
    );
    let request = bodies.lock().unwrap()[0].to_string();
    assert!(request.contains("retained tool output 5041"), "{request}");
    assert!(request.contains("late queued note"), "{request}");
    assert!(!request.contains("No result was recorded for these tool calls"));
    owner.persist_state().unwrap().join().unwrap();
    let stale = owner.followup_child(&id, "new note".into()).unwrap_err();
    assert!(stale.to_string().contains(&successor), "{stale}");
    assert_eq!(owner.queued_mail_depth(&id), None);
    drop(owner);
    let mut reloaded = SubAgentManager::new(workspace.clone(), 4)
        .with_state_path(default_state_path(&workspace).unwrap());
    reloaded.load_state().unwrap();
    assert_eq!(reloaded.continuation_target(&id).unwrap(), successor);
    assert_eq!(reloaded.queued_mail_depth(&id), None);
}
