use super::*;
use crate::runtime_threads::manager::ask_ceiling::HeldTurn;
use crate::tools::subagent::{SubAgentManager, SubAgentStatus};
use codewhale_execpolicy::ApprovalMode;

async fn complete_turn(tx_event: &tokio::sync::mpsc::Sender<EngineEvent>) -> Result<()> {
    for event in [
        EngineEvent::MessageStarted { index: 0 },
        EngineEvent::MessageDelta {
            index: 0,
            content: "started".into(),
        },
        EngineEvent::MessageComplete { index: 0 },
    ] {
        tx_event.send(event).await?;
    }
    tx_event
        .send(EngineEvent::TurnComplete {
            error_source: None,
            source_accounting: false,
            turn_id: None,
            submission_id: None,
            compaction_id: None,
            usage: Usage::default(),
            parent_route_usage: Usage::default(),
            routed_usage_dropped_records: 0,
            status: TurnOutcomeStatus::Completed,
            error: None,
            tool_catalog: None,
            base_url: None,
        })
        .await?;
    Ok(())
}

async fn wake_after(ask_ceiling: bool, shared_control: bool) -> Result<[(ApprovalMode, bool); 2]> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest {
            auto_approve: Some(true),
            ..Default::default()
        })
        .await?;
    let mut harness = mock_engine_handle();
    let subagents = Arc::new(tokio::sync::RwLock::new(SubAgentManager::new(
        thread.workspace.clone(),
        1,
    )));
    harness.handle.set_subagent_manager(subagents.clone());
    manager
        .install_test_engine(&thread.id, harness.handle.clone())
        .await?;
    let turn = manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "start something in the background".into(),
                shared_control,
                ask_ceiling,
                ..Default::default()
            },
        )
        .await?;
    let Some(Op::SendMessage(first)) =
        tokio::time::timeout(Duration::from_secs(2), harness.rx_op.recv()).await?
    else {
        bail!("missing first operation");
    };
    let agent = {
        let mut guard = subagents.write().await;
        let id = guard.insert_test_terminal_direct_child("background", &thread.workspace);
        guard.assign_test_session_owner(&id, &thread.id);
        id
    };
    harness
        .tx_event
        .send(EngineEvent::AgentComplete {
            limit_kind: None,
            display_name: None,
            owner_session_id: thread.id.clone(),
            id: agent,
            result: "done".into(),
            outcome: Some(SubAgentStatus::Completed),
            parent_run_id: None,
            spawn_depth: Some(1),
            continuable: Some(false),
            usage: None,
        })
        .await?;
    complete_turn(&harness.tx_event).await?;
    wait_for_terminal_turn(&manager, &turn.id).await?;
    let Some(Op::SendMessage(wake)) =
        tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, harness.rx_op.recv()).await?
    else {
        bail!("missing wake operation");
    };
    assert_eq!(wake.content, "[runtime] Background work finished");
    Ok([
        (first.approval_mode, first.auto_approve),
        (wake.approval_mode, wake.auto_approve),
    ])
}

#[tokio::test]
async fn background_work_from_a_held_turn_wakes_the_session_still_asking() -> Result<()> {
    assert_eq!(
        wake_after(true, false).await?,
        [(ApprovalMode::Suggest, false); 2]
    );
    Ok(())
}

#[tokio::test]
async fn background_work_from_the_owners_turn_keeps_the_sessions_access() -> Result<()> {
    let [first, wake] = wake_after(false, false).await?;
    assert_eq!(first, wake);
    assert!(wake.1);
    assert_eq!(wake_after(false, true).await?, [first, wake]);
    Ok(())
}

async fn stopped_after(shared_control: bool) -> Result<(bool, bool, bool)> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let harness = install_mock_engine(&manager, &thread.id).await;
    manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "keep going".into(),
                shared_control,
                ..Default::default()
            },
        )
        .await?;
    let stopped = manager.stop_remote_work(&thread.id).await?;
    let mut wake = StartTurnRequest::default();
    let wakes = manager
        .hold_to_ask(
            &thread,
            &RuntimeTurnInputSource::AsyncCompletionWake,
            &mut wake,
        )
        .await
        .is_ok();
    Ok((stopped, harness.cancel_token.is_cancelled(), wakes))
}

#[tokio::test]
async fn stopping_remote_work_ends_its_turn_and_what_would_follow() -> Result<()> {
    assert_eq!(stopped_after(true).await?, (true, true, false));
    Ok(())
}

#[tokio::test]
async fn stopping_remote_work_leaves_the_owners_turn_alone() -> Result<()> {
    assert_eq!(stopped_after(false).await?, (false, false, true));
    Ok(())
}

async fn automatic_turn(
    manager: &RuntimeThreadManager,
    thread_id: &str,
) -> Result<(Option<String>, Option<bool>)> {
    let thread = manager.get_thread(thread_id).await?;
    let mut wake = StartTurnRequest::default();
    manager
        .hold_to_ask(
            &thread,
            &RuntimeTurnInputSource::AsyncCompletionWake,
            &mut wake,
        )
        .await?;
    Ok((wake.permission_posture, wake.trust_mode))
}

#[tokio::test]
async fn a_goal_pass_admitted_while_remote_work_stops_is_interrupted() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let harness = install_mock_engine(&manager, &thread.id).await;
    manager.active.lock().await.record_ask_ceiling(
        &thread.id,
        HeldTurn {
            ask: true,
            remote: true,
            automatic: false,
        },
    );
    manager
        .store
        .save_goal(&active_test_goal(&thread.id, "goal_remote"))?;
    let goal_publication = manager.event_emit.lock().await;
    let stopping = tokio::spawn({
        let manager = manager.clone();
        let thread_id = thread.id.clone();
        async move { manager.stop_remote_work(&thread_id).await }
    });
    tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, async {
        while automatic_turn(&manager, &thread.id).await.is_ok() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let continuing = tokio::spawn({
        let manager = manager.clone();
        let thread_id = thread.id.clone();
        async move { manager.run_goal_continuation(&thread_id).await }
    });
    tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, async {
        while manager.active.lock().await.engines[&thread.id]
            .active_turn
            .is_none()
        {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    drop(goal_publication);
    assert!(stopping.await??);
    continuing.await??;
    assert!(harness.cancel_token.is_cancelled());
    assert_eq!(
        manager.store.load_goal(&thread.id)?.map(|goal| goal.status),
        Some(codewhale_protocol::ThreadGoalStatus::Paused)
    );
    Ok(())
}

#[tokio::test]
async fn what_a_remote_message_starts_still_asks_after_a_restart_and_a_local_message() -> Result<()>
{
    let dir = test_runtime_dir();
    let manager = test_manager(dir.clone())?;
    let thread = manager
        .create_thread(CreateThreadRequest {
            auto_approve: Some(true),
            trust_mode: Some(true),
            ..Default::default()
        })
        .await?;
    assert_eq!(automatic_turn(&manager, &thread.id).await?, (None, None));
    let _harness = install_mock_engine(&manager, &thread.id).await;
    manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "keep going".into(),
                ask_ceiling: true,
                ..Default::default()
            },
        )
        .await?;
    let asks = (Some("ask".to_string()), Some(false));
    let local = HeldTurn {
        ask: false,
        remote: false,
        automatic: false,
    };
    manager
        .active
        .lock()
        .await
        .record_ask_ceiling(&thread.id, local);
    assert_eq!(automatic_turn(&manager, &thread.id).await?, asks);
    assert!(!manager.stop_remote_work(&thread.id).await?);
    manager.active.lock().await.remote_holds.clear();
    assert_eq!(automatic_turn(&manager, &thread.id).await?, asks);
    assert!(manager.get_thread(&thread.id).await?.automatic_turns_ask);
    Ok(())
}

#[tokio::test]
async fn a_fork_keeps_the_hold_and_an_older_thread_loads_without_it() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut older = serde_json::to_value(manager.get_thread(&thread.id).await?)?;
    assert!(older.get("automatic_turns_ask").is_none());
    let mut saved: ThreadRecord = serde_json::from_value(older.take())?;
    assert!(!saved.automatic_turns_ask);
    saved.automatic_turns_ask = true;
    manager.store.save_thread(&saved)?;
    let fork = manager.fork_thread(&thread.id).await?;
    assert!(fork.automatic_turns_ask);
    Ok(())
}

#[tokio::test]
async fn choosing_the_access_again_lifts_the_hold() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut saved = manager.get_thread(&thread.id).await?;
    saved.automatic_turns_ask = true;
    manager.store.save_thread(&saved)?;
    let updated = manager
        .update_thread(
            &thread.id,
            UpdateThreadRequest {
                permission_posture: Some("full-access".into()),
                ..Default::default()
            },
        )
        .await?;
    assert!(!updated.automatic_turns_ask);
    assert_eq!(automatic_turn(&manager, &thread.id).await?, (None, None));
    Ok(())
}

async fn access_after_update(
    ask_ceiling: bool,
    update: UpdateThreadRequest,
) -> Result<(ApprovalMode, bool, bool)> {
    let _home = crate::test_support::SealedHome::new();
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("project");
    fs::create_dir(&workspace)?;
    codewhale_runtime::config::set_workspace_trust(&workspace, true)?;
    let manager = test_manager(dir.path().join("runtime"))?;
    let thread = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(workspace),
            permission_posture: Some("full_access".into()),
            allow_shell: Some(true),
            ..Default::default()
        })
        .await?;
    let mut harness = install_mock_engine(&manager, &thread.id).await;
    manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "keep going".into(),
                ask_ceiling,
                ..Default::default()
            },
        )
        .await?;
    manager.update_thread(&thread.id, update).await?;
    let sent = loop {
        let op = tokio::time::timeout(TURN_SETTLEMENT_DEADLOCK_TIMEOUT, harness.rx_op.recv())
            .await?
            .context("engine mailbox closed")?;
        if let Op::ChangeMode {
            approval_mode,
            auto_approve,
            trust_mode,
            ..
        } = op
        {
            break (approval_mode, auto_approve, trust_mode);
        }
    };
    let engine = manager
        .loaded_engine(&thread.id)
        .await
        .context("loaded engine")?;
    assert_eq!(engine.runtime_permission_authority().approval_mode, sent.0);
    Ok(sent)
}

#[tokio::test]
async fn changing_other_settings_does_not_raise_a_running_remote_reply() -> Result<()> {
    let updates = [
        UpdateThreadRequest {
            mode: Some("plan".into()),
            ..Default::default()
        },
        UpdateThreadRequest {
            allow_shell: Some(false),
            ..Default::default()
        },
        UpdateThreadRequest {
            trust_mode: Some(true),
            ..Default::default()
        },
    ];
    for update in updates {
        assert_eq!(
            access_after_update(true, update.clone()).await?,
            (ApprovalMode::Suggest, false, false)
        );
        if update.mode.is_some() {
            continue;
        }
        let trust = update.trust_mode == Some(true);
        assert_eq!(
            access_after_update(false, update).await?,
            (ApprovalMode::Bypass, true, trust)
        );
    }
    Ok(())
}

#[tokio::test]
async fn choosing_access_during_a_remote_reply_still_applies_to_it() -> Result<()> {
    let update = UpdateThreadRequest {
        permission_posture: Some("full_access".into()),
        trust_mode: Some(true),
        ..Default::default()
    };
    assert_eq!(
        access_after_update(true, update).await?,
        (ApprovalMode::Bypass, true, true)
    );
    Ok(())
}

#[tokio::test]
async fn start_turn_can_override_thread_auto_approve_to_false() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest {
            model: None,
            workspace: None,
            mode: None,
            allow_shell: None,
            trust_mode: None,
            auto_approve: Some(true),
            archived: false,
            system_prompt: None,
            task_id: None,
            ..Default::default()
        })
        .await?;

    let harness = install_mock_engine(&manager, &thread.id).await;
    let mut rx_op = harness.rx_op;

    let turn = manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "disable approval".to_string(),
                input_summary: None,
                model: None,
                mode: None,
                allow_shell: None,
                trust_mode: None,
                auto_approve: Some(false),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(turn.permission_posture.as_deref(), Some("accept_edits"));

    match rx_op.recv().await {
        Some(Op::SendMessage(TurnSpec {
            auto_approve,
            approval_mode,
            ..
        })) => {
            assert!(!auto_approve);
            assert_eq!(approval_mode, ApprovalMode::AcceptEdits);
        }
        other => panic!("expected SendMessage op, got {other:?}"),
    }

    Ok(())
}
