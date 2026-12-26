use super::*;
use crate::tools::goal::GoalSnapshot;
use codewhale_protocol::ThreadGoalStatus;

fn confirmed_goal() -> GoalSnapshot {
    GoalSnapshot {
        goal_id: Some("goal_confirmed".to_string()),
        objective: Some("ship the second goal".to_string()),
        status: "active".to_string(),
        token_budget: Some(5_000),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_goal_confirmed_after_a_completed_goal_survives_the_next_turn() -> Result<()> {
    let runtime_dir = test_runtime_dir();
    let manager = test_manager(runtime_dir.clone())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut finished = active_test_goal(&thread.id, "goal_finished");
    finished.status = ThreadGoalStatus::Complete;
    manager.store.save_goal(&finished)?;
    let mut harness = install_mock_engine(&manager, &thread.id).await;

    for (prompt, tokens_used) in [("start another goal", 20), ("keep going", 40)] {
        let turn = manager
            .start_turn(
                &thread.id,
                StartTurnRequest {
                    prompt: prompt.to_string(),
                    ..StartTurnRequest::default()
                },
            )
            .await?;
        while !matches!(
            harness.rx_op.recv().await.expect("the turn is sent"),
            Op::SendMessage(_)
        ) {}
        harness
            .tx_event
            .send(EngineEvent::GoalUpdated {
                snapshot: confirmed_goal(),
            })
            .await?;
        harness
            .tx_event
            .send(EngineEvent::TurnComplete {
                error_source: None,
                source_accounting: false,
                turn_id: None,
                submission_id: None,
                compaction_id: None,
                usage: Usage {
                    input_tokens: 10,
                    output_tokens: 10,
                    ..Usage::default()
                },
                parent_route_usage: Usage::default(),
                routed_usage_dropped_records: 0,
                status: TurnOutcomeStatus::Completed,
                error: None,
                tool_catalog: Some(vec![catalog_tool("read")]),
                base_url: None,
            })
            .await?;
        wait_for_terminal_turn(&manager, &turn.id).await?;
        let deadline = Instant::now() + TURN_SETTLEMENT_DEADLOCK_TIMEOUT;
        let goal = loop {
            let goal = manager.store.load_goal(&thread.id)?.expect("a saved goal");
            if goal.tokens_used == tokens_used || Instant::now() > deadline {
                break goal;
            }
            sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(goal.goal_id, "goal_confirmed");
        assert_eq!(goal.objective, "ship the second goal");
        assert_eq!(goal.status, ThreadGoalStatus::Active);
        assert_eq!(goal.token_budget, Some(5_000));
        assert_eq!(goal.tokens_used, tokens_used);
    }
    drop(harness);
    tokio::time::timeout(Duration::from_secs(10), manager.shutdown_and_wait()).await??;
    drop(manager);
    let reopened = test_manager(runtime_dir)?;
    let goal = reopened.store.load_goal(&thread.id)?.expect("a saved goal");
    assert_eq!(goal.goal_id, "goal_confirmed");
    assert_eq!(goal.objective, "ship the second goal");
    assert_eq!(goal.status, ThreadGoalStatus::Active);
    assert_eq!(goal.tokens_used, 40);
    Ok(())
}

#[tokio::test]
async fn a_confirmed_goal_replaces_only_the_admitted_completed_goal() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let adopt = |admitted: Option<&str>| {
        manager
            .store
            .adopt_goal_from_snapshot(&thread.id, admitted, &confirmed_goal())
    };
    assert_eq!(adopt(Some("goal_deleted"))?, None);
    assert!(manager.store.load_goal(&thread.id)?.is_none());

    let mut goal = active_test_goal(&thread.id, "goal_a");
    for status in [
        ThreadGoalStatus::Active,
        ThreadGoalStatus::Paused,
        ThreadGoalStatus::Blocked,
    ] {
        goal.status = status;
        manager.store.save_goal(&goal)?;
        assert_eq!(adopt(Some("goal_a"))?, None);
    }
    goal.status = ThreadGoalStatus::Complete;
    manager.store.save_goal(&goal)?;
    assert_eq!(adopt(None)?, None);
    assert_eq!(adopt(Some("goal_older"))?, None);
    assert_eq!(
        manager.store.load_goal(&thread.id)?.unwrap().goal_id,
        "goal_a"
    );
    assert_eq!(adopt(Some("goal_a"))?.as_deref(), Some("goal_confirmed"));
    Ok(())
}
