use super::*;
use crate::runtime_threads::manager::child_outcome::{
    CHILD_OUTCOME_METADATA_KEY, child_outcome_item_id,
};
use crate::tools::subagent::{
    AgentWorkerSpec, AgentWorkerStatus, AgentWorkerToolProfile, SharedSubAgentManager,
    SubAgentManager,
};
use codewhale_agent_contract::role::FleetRole;
use codewhale_agent_contract::worker_profile::{ChildLaunchManifest, WorkerRuntimeProfile};

fn child_spec(id: &str, workspace: &Path) -> AgentWorkerSpec {
    AgentWorkerSpec {
        worker_id: id.into(),
        run_id: id.into(),
        parent_run_id: None,
        workflow_run_id: None,
        session_name: Some(format!("{id} session")),
        objective: "fixture".into(),
        role: None,
        agent_type: FleetRole::Verifier,
        model: "fixture".into(),
        workspace: workspace.to_path_buf(),
        git_branch: None,
        context_mode: "fresh".into(),
        fork_context: false,
        tool_profile: AgentWorkerToolProfile::Inherited,
        runtime_profile: WorkerRuntimeProfile::default(),
        max_steps: 2,
        spawn_depth: 1,
        max_spawn_depth: 2,
        child_route: None,
        launch_manifest: None,
    }
}

async fn home_thread(
    manager: &RuntimeThreadManager,
    whale: bool,
) -> Result<(ThreadRecord, String)> {
    let thread = manager
        .create_thread(CreateThreadRequest {
            whale_id: whale.then(|| "default".to_string()),
            ..Default::default()
        })
        .await?;
    let turn_id = format!("turn_home_{}", thread.id);
    manager.store.save_turn(&sample_turn(
        &thread.id,
        &turn_id,
        RuntimeTurnStatus::Completed,
    ))?;
    let mut record = manager.store.load_thread(&thread.id)?;
    record.latest_turn_id = Some(turn_id.clone());
    manager.store.save_thread(&record)?;
    Ok((record, turn_id))
}

fn memory_workers(workspace: &Path) -> SharedSubAgentManager {
    Arc::new(tokio::sync::RwLock::new(SubAgentManager::new(
        workspace.to_path_buf(),
        4,
    )))
}

fn ledger_workers(workspace: &Path, state_root: &Path) -> SharedSubAgentManager {
    crate::tools::subagent::new_shared_subagent_manager_with_state_root_and_timeout(
        workspace.to_path_buf(),
        state_root.to_path_buf(),
        4,
        4,
        Duration::from_secs(600),
        4,
        None,
        None,
    )
}

async fn register_child(
    workers: &SharedSubAgentManager,
    id: &str,
    home: &ThreadRecord,
    origin_turn: &str,
    status: AgentWorkerStatus,
    summary: &str,
) -> Result<()> {
    let mut workers = workers.write().await;
    workers.register_worker_for_session_with_origin(
        child_spec(id, &home.workspace),
        &home.id,
        None,
        Some(origin_turn.to_string()),
    );
    workers.settle_test_worker_for_parent_outcome(
        id,
        home.whale_id.as_ref().map(|_| home.id.as_str()),
        status,
        summary,
    )
}

fn outcome_items(manager: &RuntimeThreadManager, thread_id: &str) -> Result<Vec<TurnItemRecord>> {
    let mut items = Vec::new();
    for turn in manager.store.list_turns_for_thread(thread_id)? {
        for id in &turn.item_ids {
            let item = manager.store.load_item(id)?;
            if item
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get(CHILD_OUTCOME_METADATA_KEY))
                .is_some()
            {
                items.push(item);
            }
        }
    }
    Ok(items)
}

async fn wait_for_outcomes(
    manager: &RuntimeThreadManager,
    thread_id: &str,
    count: usize,
) -> Result<Vec<TurnItemRecord>> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let items = outcome_items(manager, thread_id)?;
            if items.len() >= count {
                return Ok::<_, anyhow::Error>(items);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .context("child outcome did not arrive")?
}

fn outcome(item: &TurnItemRecord) -> &Value {
    &item.metadata.as_ref().unwrap()[CHILD_OUTCOME_METADATA_KEY]
}

fn agent_complete(owner: &str, id: &str, outcome: SubAgentStatus) -> EngineEvent {
    EngineEvent::AgentComplete {
        limit_kind: None,
        display_name: Some(format!("{id} session")),
        owner_session_id: owner.to_string(),
        id: id.into(),
        result: "fixture result".into(),
        outcome: Some(outcome),
        parent_run_id: None,
        spawn_depth: Some(1),
        continuable: Some(false),
        usage: None,
    }
}

async fn agent_completed_events(
    manager: &RuntimeThreadManager,
    thread_id: &str,
    agent_id: &str,
    count: usize,
) -> Result<Vec<RuntimeEventRecord>> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let events = manager
                .events_since(thread_id, None)?
                .into_iter()
                .filter(|event| {
                    event.event == "agent.completed" && event.payload["agent_id"] == agent_id
                })
                .collect::<Vec<_>>();
            if events.len() >= count {
                return Ok::<_, anyhow::Error>(events);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .context("agent.completed receipt did not arrive")?
}

#[tokio::test]
async fn whale_home_receives_one_outcome_per_child_with_its_terminal_state() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    assert!(manager.thread_reports_child_outcomes(&home.id)?);
    let workers = memory_workers(&home.workspace);
    for id in ["child_done", "child_failed", "child_cancelled"] {
        register_child(
            &workers,
            id,
            &home,
            &turn_id,
            AgentWorkerStatus::Running,
            "working",
        )
        .await?;
    }
    let mut harness = mock_engine_handle();
    harness.handle.set_subagent_manager(workers.clone());
    manager
        .install_test_engine(&home.id, harness.handle.clone())
        .await?;
    let tx_event = harness.tx_event.clone();

    for (count, (id, status, outcome, summary)) in [
        (
            "child_done",
            AgentWorkerStatus::Completed,
            SubAgentStatus::Completed,
            "Docs audited",
        ),
        (
            "child_failed",
            AgentWorkerStatus::Failed,
            SubAgentStatus::Failed("tests broke".into()),
            "Tests broke",
        ),
        (
            "child_cancelled",
            AgentWorkerStatus::Cancelled,
            SubAgentStatus::Cancelled,
            "Stopped by owner",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        workers
            .write()
            .await
            .settle_test_worker_for_parent_outcome(id, None, status, summary)?;
        tx_event.send(agent_complete(&home.id, id, outcome)).await?;
        wait_for_outcomes(&manager, &home.id, count + 1).await?;
    }
    tx_event
        .send(agent_complete(
            &home.id,
            "child_done",
            SubAgentStatus::Completed,
        ))
        .await?;
    agent_completed_events(&manager, &home.id, "child_done", 1).await?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        0
    );

    let items = outcome_items(&manager, &home.id)?;
    assert_eq!(items.len(), 3, "exactly one outcome per child");
    let by_agent = |agent: &str| {
        items
            .iter()
            .find(|item| outcome(item)["agent_id"] == agent)
            .unwrap()
    };
    for (agent, state, verb) in [
        ("child_done", "completed", "finished"),
        ("child_failed", "failed", "failed"),
        ("child_cancelled", "cancelled", "stopped"),
    ] {
        let item = by_agent(agent);
        assert_eq!(item.kind, TurnItemKind::Status);
        assert_eq!(item.status, TurnItemLifecycleStatus::Completed);
        assert_eq!(manager.store.load_turn(&item.turn_id)?.thread_id, home.id);
        assert_eq!(item.summary, format!("Session \"{agent} session\" {verb}"));
        assert!(!item.summary.starts_with("Sub-agent "));
        let meta = outcome(item);
        assert_eq!(meta["version"], 1);
        assert_eq!(meta["state"], state);
        assert_eq!(meta["edge"], "spawned");
        assert_eq!(meta["title"], format!("{agent} session"));
        assert_eq!(meta["child_thread_id"], Value::Null);
        assert_eq!(meta["pull_request"], Value::Null);
        assert_eq!(meta["pull_request_lookup"], "skipped");
        assert_eq!(meta["continuable"], false);
        assert_eq!(meta["origin_turn_id"], turn_id);
        assert!(meta["terminal_seq"].as_u64().is_some());
        let record = workers.read().await.get_worker_record(agent).unwrap();
        assert_eq!(
            item.id,
            child_outcome_item_id(&home.id, agent, record.terminal_seq().unwrap())
        );
        assert!(!record.parent_outcome_due());
    }
    assert_eq!(outcome(by_agent("child_done"))["summary"], "Docs audited");
    assert_eq!(
        by_agent("child_failed").detail.as_deref(),
        Some("Tests broke")
    );

    let events = manager.events_since(&home.id, None)?;
    for item in &items {
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event == "item.completed"
                    && event.item_id.as_deref() == Some(item.id.as_str()))
                .count(),
            1
        );
    }
    let receipts = agent_completed_events(&manager, &home.id, "child_done", 1).await?;
    assert_eq!(receipts.len(), 1, "the existing receipt keeps its dedupe");
    assert!(receipts[0].payload.get("item").is_none());
    assert!(receipts[0].item_id.is_none());
    assert_eq!(receipts[0].payload["worker_status"], "completed");
    for id in manager.store.load_turn(&turn_id)?.item_ids {
        assert!(
            !manager
                .store
                .load_item(&id)?
                .summary
                .starts_with("Sub-agent ")
        );
    }
    Ok(())
}

#[tokio::test]
async fn ordinary_parent_keeps_its_receipt_and_gets_no_outcome() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let (parent, turn_id) = home_thread(&manager, false).await?;
    assert!(!manager.thread_reports_child_outcomes(&parent.id)?);
    let workers = memory_workers(&parent.workspace);
    register_child(
        &workers,
        "plain_child",
        &parent,
        &turn_id,
        AgentWorkerStatus::Completed,
        "Done",
    )
    .await?;
    let mut harness = mock_engine_handle();
    harness.handle.set_subagent_manager(workers.clone());
    manager
        .install_test_engine(&parent.id, harness.handle.clone())
        .await?;
    harness
        .tx_event
        .send(agent_complete(
            &parent.id,
            "plain_child",
            SubAgentStatus::Completed,
        ))
        .await?;
    let receipts = agent_completed_events(&manager, &parent.id, "plain_child", 1).await?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&parent, workers.clone())
            .await?,
        0
    );
    assert!(outcome_items(&manager, &parent.id)?.is_empty());
    assert!(
        !workers
            .read()
            .await
            .get_worker_record("plain_child")
            .unwrap()
            .parent_outcome_due()
    );
    let payload = receipts[0].payload.as_object().unwrap();
    let mut keys = payload.keys().map(String::as_str).collect::<Vec<_>>();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "agent_id",
            "agent_name",
            "continuable",
            "item",
            "parent_run_id",
            "spawn_depth",
            "usage",
            "worker_status"
        ]
    );
    let item = &receipts[0].payload["item"];
    assert_eq!(
        item["summary"],
        "Sub-agent plain_child session completed: fixture result"
    );
    assert_eq!(item["kind"], "status");
    assert!(item.get("metadata").is_none());
    assert_eq!(
        item["id"],
        format!(
            "item_{}",
            codewhale_runtime::hashing::sha256_hex(format!(
                "{turn_id}\0plain_child\0agent.completed"
            ))
        )
    );
    Ok(())
}

#[tokio::test]
async fn outcome_is_posted_once_after_restart_between_terminal_state_and_post() -> Result<()> {
    let root = test_runtime_dir();
    let state_root = root.join("ledger");
    std::fs::create_dir_all(&state_root)?;
    let manager = test_manager(root.clone())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let workers = ledger_workers(&home.workspace, &state_root);
    register_child(
        &workers,
        "child_restart",
        &home,
        &turn_id,
        AgentWorkerStatus::Completed,
        "Finished before the crash",
    )
    .await?;
    drop(workers);
    tokio::time::timeout(Duration::from_secs(10), manager.shutdown_and_wait()).await??;
    drop(manager);

    let reopened = test_manager(root.clone())?;
    let workers = ledger_workers(&home.workspace, &state_root);
    assert!(
        workers
            .read()
            .await
            .get_worker_record("child_restart")
            .context("ledger kept the child")?
            .parent_outcome_due()
    );
    assert_eq!(
        reopened
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        1
    );
    assert_eq!(
        reopened
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        0
    );
    let mut harness = mock_engine_handle();
    harness.handle.set_subagent_manager(workers.clone());
    reopened
        .install_test_engine(&home.id, harness.handle.clone())
        .await?;
    assert_eq!(
        reopened
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        0
    );
    let items = outcome_items(&reopened, &home.id)?;
    assert_eq!(items.len(), 1);
    assert_eq!(outcome(&items[0])["state"], "completed");
    drop(workers);
    tokio::time::timeout(Duration::from_secs(10), reopened.shutdown_and_wait()).await??;
    drop(reopened);
    drop(harness);

    let ledger = ledger_workers(&home.workspace, &state_root);
    let record = ledger
        .read()
        .await
        .get_worker_record("child_restart")
        .context("ledger kept the child")?;
    assert_eq!(
        record
            .parent_outcome
            .as_ref()
            .and_then(|marker| marker.posted_seq),
        record.terminal_seq()
    );
    Ok(())
}

#[tokio::test]
async fn crash_after_item_save_converges_without_a_duplicate() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let workers = memory_workers(&home.workspace);
    register_child(
        &workers,
        "child_saved",
        &home,
        &turn_id,
        AgentWorkerStatus::Completed,
        "Saved",
    )
    .await?;
    let terminal_seq = workers
        .read()
        .await
        .get_worker_record("child_saved")
        .and_then(|record| record.terminal_seq())
        .context("terminal")?;
    let item_id = child_outcome_item_id(&home.id, "child_saved", terminal_seq);
    let now = Utc::now();
    manager.store.save_item(&TurnItemRecord {
        schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
        id: item_id.clone(),
        turn_id: turn_id.clone(),
        kind: TurnItemKind::Status,
        status: TurnItemLifecycleStatus::Completed,
        summary: "Session \"child_saved session\" finished".into(),
        detail: Some("Saved".into()),
        metadata: Some(json!({ CHILD_OUTCOME_METADATA_KEY: { "state": "completed" } })),
        artifact_refs: Vec::new(),
        artifacts: Vec::new(),
        started_at: Some(now),
        ended_at: Some(now),
    })?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        1
    );
    assert!(
        manager
            .store
            .load_turn(&turn_id)?
            .item_ids
            .contains(&item_id)
    );
    assert_eq!(outcome_items(&manager, &home.id)?.len(), 1);
    let pending = memory_workers(&home.workspace);
    register_child(
        &pending,
        "child_saved",
        &home,
        &turn_id,
        AgentWorkerStatus::Completed,
        "Saved",
    )
    .await?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, pending)
            .await?,
        0
    );
    assert_eq!(
        manager
            .events_since(&home.id, None)?
            .iter()
            .filter(|event| event.event == "item.completed"
                && event.item_id.as_deref() == Some(item_id.as_str()))
            .count(),
        1
    );
    assert!(
        !workers
            .read()
            .await
            .get_worker_record("child_saved")
            .unwrap()
            .parent_outcome_due()
    );
    Ok(())
}

#[tokio::test]
async fn child_outcome_waits_for_a_readable_unarchived_home() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let workers = memory_workers(&home.workspace);
    register_child(
        &workers,
        "child_retry",
        &home,
        &turn_id,
        AgentWorkerStatus::Completed,
        "Retry",
    )
    .await?;
    let mut future = home.clone();
    future.schema_version = MAX_SUPPORTED_RUNTIME_SCHEMA_VERSION + 1;
    std::fs::write(
        manager.store.thread_path(&home.id)?,
        serde_json::to_vec(&future)?,
    )?;
    assert!(manager.thread_reports_child_outcomes(&home.id).is_err());
    assert!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await
            .is_err()
    );
    let mut archived = home.clone();
    archived.archived = true;
    manager.store.save_thread(&archived)?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        0
    );
    assert!(
        workers
            .read()
            .await
            .get_worker_record("child_retry")
            .context("child")?
            .parent_outcome_due()
    );
    let manager = Arc::new(manager);
    manager.attach_subagent_manager(workers.clone()).await?;
    manager
        .update_thread(
            &home.id,
            UpdateThreadRequest {
                archived: Some(false),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers)
            .await?,
        0
    );
    assert_eq!(outcome_items(&manager, &home.id)?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn child_started_while_archived_reports_once_after_restart_and_restore() -> Result<()> {
    let root = test_runtime_dir();
    let state_root = root.join("ledger");
    std::fs::create_dir_all(&state_root)?;
    let manager = test_manager(root.clone())?;
    let (mut home, turn_id) = home_thread(&manager, true).await?;
    home.archived = true;
    manager.store.save_thread(&home)?;
    let workers = ledger_workers(&home.workspace, &state_root);
    let eligible = manager.thread_reports_child_outcomes(&home.id)?;
    assert!(eligible);
    {
        let mut workers = workers.write().await;
        workers.register_worker_for_session_with_origin(
            child_spec("child_late", &home.workspace),
            &home.id,
            None,
            Some(turn_id),
        );
        workers.settle_test_worker_for_parent_outcome(
            "child_late",
            eligible.then_some(home.id.as_str()),
            AgentWorkerStatus::Running,
            "Starting",
        )?;
    }
    drop(workers);
    let workers = ledger_workers(&home.workspace, &state_root);
    let manager = Arc::new(manager);
    manager.attach_subagent_manager(workers.clone()).await?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        0
    );
    assert!(outcome_items(&manager, &home.id)?.is_empty());
    manager
        .update_thread(
            &home.id,
            UpdateThreadRequest {
                archived: Some(false),
                ..Default::default()
            },
        )
        .await?;
    let items = outcome_items(&manager, &home.id)?;
    assert_eq!(items.len(), 1);
    assert_eq!(outcome(&items[0])["state"], "interrupted");
    let restored = manager.store.load_thread(&home.id)?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&restored, workers)
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn child_interrupted_by_restart_reports_once_as_continuable() -> Result<()> {
    let root = test_runtime_dir();
    let state_root = root.join("ledger");
    std::fs::create_dir_all(&state_root)?;
    let manager = test_manager(root.clone())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let workers = ledger_workers(&home.workspace, &state_root);
    register_child(
        &workers,
        "child_running",
        &home,
        &turn_id,
        AgentWorkerStatus::Running,
        "midway",
    )
    .await?;
    drop(workers);

    let workers = ledger_workers(&home.workspace, &state_root);
    let record = workers
        .read()
        .await
        .get_worker_record("child_running")
        .context("ledger kept the child")?;
    assert_eq!(record.status, AgentWorkerStatus::Interrupted);
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        1
    );
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        0
    );
    drop(workers);
    let reopened = ledger_workers(&home.workspace, &state_root);
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, reopened)
            .await?,
        0
    );
    let items = outcome_items(&manager, &home.id)?;
    assert_eq!(items.len(), 1);
    assert_eq!(outcome(&items[0])["state"], "interrupted");
    assert_eq!(outcome(&items[0])["continuable"], true);
    assert_eq!(
        items[0].summary,
        "Session \"child_running session\" interrupted"
    );
    Ok(())
}

#[tokio::test]
async fn resumed_child_that_finishes_again_posts_a_second_outcome() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let workers = memory_workers(&home.workspace);
    register_child(
        &workers,
        "child_resumed",
        &home,
        &turn_id,
        AgentWorkerStatus::Interrupted,
        "paused",
    )
    .await?;
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        1
    );
    {
        let mut workers = workers.write().await;
        workers.settle_test_worker_for_parent_outcome(
            "child_resumed",
            None,
            AgentWorkerStatus::Running,
            "resumed",
        )?;
        workers.settle_test_worker_for_parent_outcome(
            "child_resumed",
            None,
            AgentWorkerStatus::Completed,
            "done after resume",
        )?;
    }
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        1
    );
    let items = outcome_items(&manager, &home.id)?;
    assert_eq!(items.len(), 2);
    assert_ne!(items[0].id, items[1].id);
    let states = items
        .iter()
        .map(|item| outcome(item)["state"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert!(states.contains(&"interrupted".to_string()));
    assert!(states.contains(&"completed".to_string()));
    Ok(())
}

#[tokio::test]
async fn terminal_children_without_the_marker_are_not_backfilled() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let workers = memory_workers(&home.workspace);
    {
        let mut workers = workers.write().await;
        workers.register_worker_for_session_with_origin(
            child_spec("legacy_child", &home.workspace),
            &home.id,
            None,
            Some(turn_id.clone()),
        );
        workers.settle_test_worker_for_parent_outcome(
            "legacy_child",
            None,
            AgentWorkerStatus::Completed,
            "old",
        )?;
    }
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        0
    );
    assert!(outcome_items(&manager, &home.id)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn recorded_pull_request_is_carried_into_the_outcome_and_not_forked() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let child = manager
        .create_thread(CreateThreadRequest {
            parent_thread_id: Some(home.id.clone()),
            parent_edge_kind: Some(ThreadEdgeKind::Spawned),
            origin: Some(ThreadOrigin::Subagent),
            ..Default::default()
        })
        .await?;
    let mut titled = manager.store.load_thread(&child.id)?;
    titled.title = Some("Fix the parser".into());
    manager.store.save_thread(&titled)?;
    let recorded = manager
        .set_thread_pull_request(
            &child.id,
            ThreadPullRequestRef::from_github_url(
                "https://github.com/octo/widgets/pull/43",
                Some("octo/widgets"),
                Some(43),
                ThreadPullRequestState::Draft,
                None,
            )?,
        )
        .await?;
    assert_eq!(recorded.pull_request.as_ref().map(|pr| pr.number), Some(43));
    let workers = memory_workers(&home.workspace);
    register_child(
        &workers,
        "child_pr",
        &home,
        &turn_id,
        AgentWorkerStatus::Completed,
        "Opened a draft",
    )
    .await?;
    workers
        .write()
        .await
        .set_worker_runtime_thread_id("child_pr", child.id.clone());
    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        1
    );
    let items = outcome_items(&manager, &home.id)?;
    let meta = outcome(&items[0]);
    assert_eq!(meta["child_thread_id"], child.id);
    assert_eq!(meta["title"], "Fix the parser");
    assert_eq!(meta["pull_request"]["number"], 43);
    assert_eq!(meta["pull_request"]["state"], "draft");
    assert_eq!(meta["pull_request"]["repository"], "octo/widgets");
    assert_eq!(meta["pull_request_lookup"], "skipped");
    assert_eq!(items[0].summary, "Session \"Fix the parser\" finished");

    let fork = manager.fork_thread(&child.id).await?;
    assert_eq!(fork.parent_edge_kind, Some(ThreadEdgeKind::Fork));
    assert!(fork.pull_request.is_none());
    Ok(())
}

#[tokio::test]
async fn whale_id_patch_only_sets_an_unset_root_home() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let home = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let updated = manager
        .update_thread(
            &home.id,
            UpdateThreadRequest {
                whale_id: Some("default".into()),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(updated.whale_id.as_deref(), Some("default"));
    assert!(manager.thread_reports_child_outcomes(&home.id)?);
    manager
        .update_thread(
            &home.id,
            UpdateThreadRequest {
                whale_id: Some("default".into()),
                ..Default::default()
            },
        )
        .await?;
    let error = manager
        .update_thread(
            &home.id,
            UpdateThreadRequest {
                whale_id: Some("whale_other".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("only be set once"), "{error:#}");
    let invalid = manager
        .update_thread(
            &home.id,
            UpdateThreadRequest {
                whale_id: Some("../escape".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(invalid.to_string().contains("Invalid whale ID"));
    let child = manager
        .create_thread(CreateThreadRequest {
            parent_thread_id: Some(home.id.clone()),
            parent_edge_kind: Some(ThreadEdgeKind::Spawned),
            ..Default::default()
        })
        .await?;
    assert!(
        manager
            .update_thread(
                &child.id,
                UpdateThreadRequest {
                    whale_id: Some("default".into()),
                    ..Default::default()
                },
            )
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn whale_id_patch_applies_the_saved_whale_profile() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let manager = test_manager(test_runtime_dir())?;
    let save = |id: &str, fields: serde_json::Value| {
        let serde_json::Value::Object(fields) = fields else {
            unreachable!()
        };
        crate::saved_whales::save(id, fields, None)
    };
    save(
        "reviewer",
        json!({"permission_posture": "accept_edits", "child_posture": "ask"}),
    )?;
    save("ceiling", json!({"child_posture": "full_access"}))?;
    save(
        "relay",
        json!({"external_agent_id": "devin", "external_agent_transport": "acp"}),
    )?;

    let adopt = |thread_id: String, whale_id: &'static str| {
        let manager = &manager;
        async move {
            manager
                .update_thread(
                    &thread_id,
                    UpdateThreadRequest {
                        whale_id: Some(whale_id.into()),
                        ..Default::default()
                    },
                )
                .await
        }
    };

    let home = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let adopted = adopt(home.id.clone(), "reviewer").await?;
    assert_eq!(adopted.whale_id.as_deref(), Some("reviewer"));
    assert_eq!(adopted.permission_posture.as_deref(), Some("accept_edits"));
    assert_eq!(adopted.child_posture.as_deref(), Some("ask"));
    assert!(adopted.schema_version >= super::super::required_thread_schema_version(&[], true));
    let stored = manager.get_thread(&home.id).await?;
    assert_eq!(stored.child_posture.as_deref(), Some("ask"));

    let capped = manager
        .create_thread(CreateThreadRequest {
            permission_posture: Some("accept_edits".into()),
            ..Default::default()
        })
        .await?;
    let capped = adopt(capped.id, "ceiling").await?;
    assert_eq!(capped.child_posture.as_deref(), Some("accept_edits"));
    assert_eq!(capped.permission_posture.as_deref(), Some("accept_edits"));

    for (whale_id, message) in [("relay", "ACP agent"), ("nosuchwhale", "Save the whale")] {
        let plain = manager
            .create_thread(CreateThreadRequest::default())
            .await?;
        let error = adopt(plain.id.clone(), whale_id).await.unwrap_err();
        assert!(error.to_string().contains(message), "{error:#}");
        let untouched = manager.get_thread(&plain.id).await?;
        assert!(untouched.whale_id.is_none());
        assert!(untouched.child_posture.is_none());
        assert!(!manager.thread_reports_child_outcomes(&plain.id)?);
    }
    Ok(())
}

fn isolated(mut spec: AgentWorkerSpec) -> AgentWorkerSpec {
    spec.launch_manifest = Some(ChildLaunchManifest {
        activation: None,
        owner_session: "fixture".into(),
        child_id: spec.worker_id.clone(),
        profile: spec.runtime_profile.clone(),
        prompt: spec.objective.clone(),
        cwd: Some(spec.workspace.display().to_string()),
        worktree: true,
        writable_roots: Vec::new(),
        writable_files: Vec::new(),
        coordination_contracts: Vec::new(),
        expected_artifact: None,
        deliverables: Vec::new(),
        resume_identity: None,
        generation: 1,
        resume_from_agent_id: None,
        worktree_root: None,
    });
    spec
}

fn run_git(workspace: &Path, args: &[&str]) -> Result<String> {
    let output = codewhale_dependencies::Git::workspace_command(workspace)?
        .args(args)
        .output()?;
    anyhow::ensure!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_string())
}

#[tokio::test]
async fn an_outcome_stays_listed_until_a_person_closes_it() -> Result<()> {
    let root = test_runtime_dir();
    let state_root = root.join("ledger");
    std::fs::create_dir_all(&state_root)?;
    let manager = test_manager(root.clone())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let (other, _) = home_thread(&manager, false).await?;
    let workers = ledger_workers(&home.workspace, &state_root);
    register_child(
        &workers,
        "child_close",
        &home,
        &turn_id,
        AgentWorkerStatus::Failed,
        "Tests failed",
    )
    .await?;
    manager
        .reconcile_child_outcomes_for_thread(&home, workers.clone())
        .await?;

    let listing = manager.list_child_outcomes().await?;
    assert_eq!(listing.outcomes.len(), 1);
    assert_eq!(listing.outcomes[0].thread_id, home.id);
    assert!(listing.closed_agent_ids.is_empty());
    let item_id = listing.outcomes[0].item.id.clone();

    let refused = manager.close_child_outcome(&other.id, &item_id).await;
    assert!(
        refused
            .expect_err("another chat cannot close it")
            .to_string()
            .starts_with("Outcome not found:")
    );
    assert_eq!(manager.list_child_outcomes().await?.outcomes.len(), 1);

    let closed = manager.close_child_outcome(&home.id, &item_id).await?;
    let closed_at = outcome(&closed)["closed_at"].clone();
    assert!(closed_at.is_string());
    let again = manager.close_child_outcome(&home.id, &item_id).await?;
    assert_eq!(outcome(&again)["closed_at"], closed_at);
    let index = manager.store.items_dir.with_file_name("outcomes");
    std::fs::remove_dir_all(&index)?;
    let repaired = manager.close_child_outcome(&home.id, &item_id).await?;
    assert_eq!(outcome(&repaired)["closed_at"], closed_at);
    let listing = manager.list_child_outcomes().await?;
    assert!(listing.outcomes.is_empty());
    assert_eq!(listing.closed_agent_ids, ["child_close"]);

    let mut archived = manager.store.load_thread(&home.id)?;
    archived.archived = true;
    manager.store.save_thread(&archived)?;
    assert_eq!(
        manager.list_child_outcomes().await?.closed_agent_ids,
        ["child_close"]
    );
    archived.archived = false;
    manager.store.save_thread(&archived)?;

    assert_eq!(
        manager
            .reconcile_child_outcomes_for_thread(&home, workers.clone())
            .await?,
        0
    );
    drop(workers);
    tokio::time::timeout(Duration::from_secs(10), manager.shutdown_and_wait()).await??;
    drop(manager);

    let reopened = test_manager(root.clone())?;
    let listing = reopened.list_child_outcomes().await?;
    assert!(listing.outcomes.is_empty());
    assert_eq!(listing.closed_agent_ids, ["child_close"]);
    let items = outcome_items(&reopened, &home.id)?;
    assert_eq!(outcome(&items[0])["closed_at"], closed_at);
    reopened.delete_thread(&home.id).await?;
    assert_eq!(
        reopened.list_child_outcomes().await?.closed_agent_ids,
        ["child_close"],
        "a closed worker stays closed after its chat is deleted"
    );
    tokio::time::timeout(Duration::from_secs(10), reopened.shutdown_and_wait()).await??;
    Ok(())
}

#[tokio::test]
async fn deleting_a_chat_removes_its_open_outcomes_only() -> Result<()> {
    let root = test_runtime_dir();
    let state_root = root.join("ledger");
    std::fs::create_dir_all(&state_root)?;
    let manager = test_manager(root.clone())?;
    let mut homes = Vec::new();
    for id in ["child_gone", "child_kept"] {
        let (home, turn_id) = home_thread(&manager, true).await?;
        let workers = ledger_workers(&home.workspace, &state_root.join(id));
        register_child(
            &workers,
            id,
            &home,
            &turn_id,
            AgentWorkerStatus::Completed,
            "Done",
        )
        .await?;
        manager
            .reconcile_child_outcomes_for_thread(&home, workers)
            .await?;
        homes.push(home);
    }
    manager.delete_thread(&homes[0].id).await?;
    let listing = manager.list_child_outcomes().await?;
    assert_eq!(listing.outcomes.len(), 1);
    assert_eq!(listing.outcomes[0].thread_id, homes[1].id);
    let index = manager.store.items_dir.with_file_name("outcomes");
    assert_eq!(std::fs::read_dir(index)?.count(), 1);
    tokio::time::timeout(Duration::from_secs(10), manager.shutdown_and_wait()).await??;
    Ok(())
}

#[tokio::test]
async fn an_outcome_names_the_workers_own_checkout_and_omits_a_shared_folder() -> Result<()> {
    let root = test_runtime_dir();
    let repo = root.join("repo");
    let worktree = root.join("worker");
    std::fs::create_dir_all(&repo)?;
    run_git(&repo, &["init", "-q"])?;
    run_git(&repo, &["config", "user.email", "test@example.invalid"])?;
    run_git(&repo, &["config", "user.name", "Test"])?;
    run_git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"])?;
    let base = run_git(&repo, &["rev-parse", "HEAD"])?;
    let worktree_arg = worktree.display().to_string();
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "codex/agent-own",
            &worktree_arg,
        ],
    )?;
    let by_hand = root.join("by-hand");
    let by_hand_arg = by_hand.display().to_string();
    run_git(
        &repo,
        &["worktree", "add", "-q", "-b", "person/own", &by_hand_arg],
    )?;
    let subfolder = repo.join("packages");
    std::fs::create_dir_all(&subfolder)?;
    run_git(&worktree, &["commit", "-q", "--allow-empty", "-m", "work"])?;

    let manager = test_manager(root.clone())?;
    let (created, turn_id) = home_thread(&manager, true).await?;
    let mut home = manager.store.load_thread(&created.id)?;
    home.workspace = repo.clone();
    manager.store.save_thread(&home)?;
    let workers = memory_workers(&repo);
    {
        let mut workers = workers.write().await;
        for (id, workspace) in [
            ("child_own", &worktree),
            ("child_shared", &repo),
            ("child_nested", &subfolder),
            ("child_by_hand", &by_hand),
        ] {
            let spec = child_spec(id, workspace);
            workers.register_worker_for_session_with_origin(
                if id == "child_by_hand" {
                    spec
                } else {
                    isolated(spec)
                },
                &home.id,
                None,
                Some(turn_id.clone()),
            );
            workers.settle_test_worker_for_parent_outcome(
                id,
                Some(home.id.as_str()),
                AgentWorkerStatus::Completed,
                "Done",
            )?;
        }
    }
    manager
        .reconcile_child_outcomes_for_thread(&home, workers.clone())
        .await?;

    let items = outcome_items(&manager, &home.id)?;
    let of = |id: &str| {
        items
            .iter()
            .map(outcome)
            .find(|value| value["agent_id"] == id)
            .cloned()
            .with_context(|| format!("no outcome for {id}"))
    };
    let own = of("child_own")?;
    assert_eq!(own["workspace"], json!(worktree.canonicalize()?));
    assert_eq!(own["branch"], "codex/agent-own");
    assert_eq!(own["base_revision"], base);
    assert_eq!(
        own["head_revision"],
        run_git(&worktree, &["rev-parse", "HEAD"])?
    );
    for id in ["child_shared", "child_nested", "child_by_hand"] {
        let shared = of(id)?;
        assert!(shared.get("workspace").is_none(), "{id}");
        assert!(shared.get("base_revision").is_none(), "{id}");
    }
    drop(workers);
    tokio::time::timeout(Duration::from_secs(10), manager.shutdown_and_wait()).await??;
    Ok(())
}

#[tokio::test]
async fn an_outcome_keeps_the_commit_the_worker_started_from() -> Result<()> {
    let root = test_runtime_dir();
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo)?;
    run_git(&repo, &["init", "-q", "-b", "main"])?;
    run_git(&repo, &["config", "user.email", "test@example.invalid"])?;
    run_git(&repo, &["config", "user.name", "Test"])?;
    run_git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"])?;
    let start = run_git(&repo, &["rev-parse", "HEAD"])?;
    run_git(&repo, &["checkout", "-q", "-b", "other"])?;
    run_git(&repo, &["commit", "-q", "--allow-empty", "-m", "other"])?;
    let other = run_git(&repo, &["rev-parse", "HEAD"])?;
    run_git(&repo, &["checkout", "-q", "main"])?;
    let add = |name: &str, from: &str| -> Result<std::path::PathBuf> {
        let path = root.join(name);
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                name,
                &path.display().to_string(),
                from,
            ],
        )?;
        run_git(&path, &["commit", "-q", "--allow-empty", "-m", name])?;
        Ok(path)
    };
    let from_other = add("from-other", "other")?;
    let rebased = add("rebased", "main")?;
    let merged = add("merged", "main")?;
    run_git(&repo, &["merge", "-q", "--ff-only", "merged"])?;
    let moved = run_git(&repo, &["rev-parse", "HEAD"])?;
    run_git(&rebased, &["rebase", "-q", "--keep-empty", "main"])?;

    let manager = test_manager(root.clone())?;
    let (created, turn_id) = home_thread(&manager, true).await?;
    let mut home = manager.store.load_thread(&created.id)?;
    home.workspace = repo.clone();
    manager.store.save_thread(&home)?;
    let workers = memory_workers(&repo);
    let cases = [
        ("child_other", &from_other, &other),
        ("child_rebased", &rebased, &moved),
        ("child_merged", &merged, &start),
    ];
    {
        let mut workers = workers.write().await;
        for (id, workspace, _) in cases {
            workers.register_worker_for_session_with_origin(
                isolated(child_spec(id, workspace)),
                &home.id,
                None,
                Some(turn_id.clone()),
            );
            workers.settle_test_worker_for_parent_outcome(
                id,
                Some(home.id.as_str()),
                AgentWorkerStatus::Completed,
                "Done",
            )?;
        }
    }
    manager
        .reconcile_child_outcomes_for_thread(&home, workers.clone())
        .await?;
    let items = outcome_items(&manager, &home.id)?;
    for (id, _, expected) in cases {
        let found = items
            .iter()
            .map(outcome)
            .find(|value| value["agent_id"] == id)
            .with_context(|| format!("no outcome for {id}"))?;
        assert_eq!(found["base_revision"], json!(expected), "{id}");
    }
    drop(workers);
    tokio::time::timeout(Duration::from_secs(10), manager.shutdown_and_wait()).await??;
    Ok(())
}

#[tokio::test]
async fn a_finished_workers_chat_holds_its_own_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = test_manager(dir.path().to_path_buf())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let workers = ledger_workers(&home.workspace, dir.path());
    let message = |role: Role, text: &str| Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.into(),
            cache_control: None,
        }],
    };
    let cases = [
        (
            "alpha",
            "Check\n- role: reviewer\n- resolved_type: explore",
            false,
        ),
        ("beta", "Inspect\n- resolved_type: explore", true),
    ];
    let mut chats = Vec::new();
    for (id, objective, fork_context) in cases {
        let mut spec = child_spec(id, &home.workspace);
        spec.objective = objective.into();
        spec.fork_context = fork_context;
        {
            let mut guard = workers.write().await;
            guard.register_worker_for_session_with_origin(
                spec,
                &home.id,
                None,
                Some(turn_id.clone()),
            );
            guard.settle_test_worker_for_parent_outcome(
                id,
                home.whale_id.as_ref().map(|_| home.id.as_str()),
                AgentWorkerStatus::Completed,
                "done",
            )?;
        }
        let chat = manager
            .create_thread(CreateThreadRequest {
                parent_thread_id: Some(home.id.clone()),
                parent_edge_kind: Some(ThreadEdgeKind::Spawned),
                origin: Some(ThreadOrigin::Subagent),
                task_id: Some(id.into()),
                ..Default::default()
            })
            .await?;
        workers
            .write()
            .await
            .set_worker_runtime_thread_id(id, chat.id.clone());
        let assignment = crate::tools::subagent::SubAgentAssignment {
            objective: objective.into(),
            role: None,
            native_preset: None,
        };
        crate::tools::subagent::write_subagent_transcript_artifact_for_test(
            dir.path(),
            id,
            &[
                message(Role::User, "parent question"),
                message(Role::Assistant, "parent answer"),
                message(
                    Role::User,
                    &crate::tools::subagent::build_assignment_prompt(
                        &format!("{objective}\n\nRuntime limits: none"),
                        &assignment,
                        &FleetRole::Verifier,
                    ),
                ),
                message(Role::Assistant, &format!("{id} first")),
                crate::compaction::compaction_checkpoint_message(
                    &codewhale_models::SystemPrompt::Text(format!(
                        "{}\nsummary",
                        codewhale_models::turn_classify::COMPACTION_SUMMARY_MARKER
                    )),
                ),
                message(Role::Assistant, &format!("{id} answer")),
            ],
        )?;
        manager.get_engine(&chat.id).await?;
        chats.push(chat.id);
    }
    assert_eq!(
        manager
            .import_worker_histories(&home.id, workers.clone())
            .await,
        2
    );
    for (chat, (id, objective, _)) in chats.iter().zip(cases) {
        let detail = manager.get_thread_detail(chat).await?;
        assert_eq!(detail.turns.len(), 1);
        assert!(detail.turns[0].imported_history);
        let shown: Vec<_> = detail
            .items
            .iter()
            .filter_map(|item| item.detail.clone())
            .collect();
        assert_eq!(
            shown,
            [
                objective.to_string(),
                format!("{id} first"),
                format!("{id} answer")
            ]
        );
        assert_eq!(detail.thread.title, Some(format!("{id} session")));
        assert!(
            !manager.active.lock().await.engines.contains_key(chat),
            "an engine loaded before the history arrived must not answer without it"
        );
        let restored = manager.restore_thread_messages(&detail.thread)?;
        assert!(restored.iter().any(|message| message.content.iter().any(
            |block| matches!(block, ContentBlock::Text { text, .. } if text.contains(&format!("{id} first")))
        )));
    }
    assert_eq!(
        manager.import_worker_histories(&home.id, workers).await,
        0,
        "a chat that already has turns is left alone"
    );
    Ok(())
}

#[tokio::test]
async fn an_interrupted_worker_keeps_its_chat_empty_until_it_finishes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = test_manager(dir.path().to_path_buf())?;
    let (home, turn_id) = home_thread(&manager, true).await?;
    let workers = ledger_workers(&home.workspace, dir.path());
    register_child(
        &workers,
        "alpha",
        &home,
        &turn_id,
        AgentWorkerStatus::Interrupted,
        "stopped",
    )
    .await?;
    let chat = manager
        .create_thread(CreateThreadRequest {
            parent_thread_id: Some(home.id.clone()),
            parent_edge_kind: Some(ThreadEdgeKind::Spawned),
            origin: Some(ThreadOrigin::Subagent),
            task_id: Some("alpha".into()),
            ..Default::default()
        })
        .await?;
    workers
        .write()
        .await
        .set_worker_runtime_thread_id("alpha", chat.id.clone());
    crate::tools::subagent::write_subagent_transcript_artifact_for_test(
        dir.path(),
        "alpha",
        &[Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "partial".into(),
                cache_control: None,
            }],
        }],
    )?;
    assert_eq!(manager.import_worker_histories(&home.id, workers).await, 0);
    assert!(
        manager
            .store
            .load_thread(&chat.id)?
            .latest_turn_id
            .is_none()
    );
    Ok(())
}
