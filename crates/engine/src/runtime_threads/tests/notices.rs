use super::*;

/// Notice projection (#6180): engine events raise watchable notices with
/// thread/turn identity; elevation clears when its tool call completes and
/// the rest clear on ack.
#[tokio::test]
async fn notices_raise_from_engine_events_and_clear_on_settle_or_ack() -> Result<()> {
    exercise_notices(true).await
}

#[tokio::test]
async fn elevation_is_reported_but_denied_without_an_explicit_sandbox_override() -> Result<()> {
    exercise_notices(false).await
}

async fn exercise_notices(allow_retry: bool) -> Result<()> {
    use crate::tools::subagent::{AgentWorkerSpec, AgentWorkerToolProfile, SubAgentManager};
    use codewhale_agent_contract::role::FleetRole;
    use codewhale_agent_contract::worker_profile::WorkerRuntimeProfile;

    let _home = crate::test_support::SealedHome::new();
    let manager = test_manager(test_runtime_dir())?;
    if allow_retry {
        manager.config.write().sandbox_mode = Some("danger-full-access".into());
    }
    let thread = manager
        .create_thread(CreateThreadRequest {
            permission_posture: Some("full_access".into()),
            auto_approve: Some(true),
            ..Default::default()
        })
        .await?;
    let mut harness = mock_engine_handle();
    harness
        .handle
        .set_subagent_manager(Arc::new(tokio::sync::RwLock::new(SubAgentManager::new(
            thread.workspace.clone(),
            1,
        ))));
    manager
        .install_test_engine(&thread.id, harness.handle.clone())
        .await?;
    let turn = manager
        .start_turn(
            &thread.id,
            StartTurnRequest {
                prompt: "raise notices".to_string(),
                ..Default::default()
            },
        )
        .await?;
    assert!(matches!(
        harness.rx_op.recv().await,
        Some(Op::SendMessage(TurnSpec { .. }))
    ));
    harness
        .handle
        .subagent_manager()
        .write()
        .await
        .register_worker_for_session_with_origin(
            AgentWorkerSpec {
                worker_id: "agent_done".into(),
                run_id: "agent_done".into(),
                parent_run_id: None,
                workflow_run_id: None,
                session_name: None,
                objective: "fixture".into(),
                role: None,
                agent_type: FleetRole::Verifier,
                model: "fixture".into(),
                workspace: thread.workspace.clone(),
                git_branch: None,
                context_mode: "fresh".into(),
                fork_context: false,
                tool_profile: AgentWorkerToolProfile::Inherited,
                runtime_profile: WorkerRuntimeProfile::default(),
                max_steps: 2,
                spawn_depth: 1,
                max_spawn_depth: 3,
                child_route: None,
                launch_manifest: None,
            },
            &thread.id,
            None,
            Some(turn.id.clone()),
        );
    harness
        .tx_event
        .send(EngineEvent::TurnStarted {
            previous_source: None,
            turn_id: turn.id.clone(),
            created_at: Utc::now(),
            route: None,
            submission_id: None,
        })
        .await?;

    // Event projection runs on the engine task; wait (bounded) for each
    // notice rather than sleeping a fixed span.
    async fn wait_for_notices(
        manager: &RuntimeThreadManager,
        thread_id: &str,
        count: usize,
    ) -> Vec<ActiveNotice> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let notices = manager.list_notices(thread_id);
            if notices.len() == count || tokio::time::Instant::now() >= deadline {
                return notices;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    harness
        .tx_event
        .send(EngineEvent::AgentComplete {
            limit_kind: None,
            display_name: None,
            owner_session_id: thread.id.clone(),
            id: "agent_done".to_string(),
            result: "did the thing".to_string(),
            outcome: Some(crate::tools::subagent::SubAgentStatus::Completed),
            parent_run_id: None,
            spawn_depth: None,
            continuable: None,
            usage: Some(crate::tools::subagent::AgentRunUsage {
                status: "completed".to_string(),
                input_tokens: Some(800),
                output_tokens: Some(200),
                total_tokens: Some(1000),
                cost_microusd: Some(50),
                note: String::new(),
            }),
        })
        .await?;
    let notices = wait_for_notices(&manager, &thread.id, 1).await;
    assert_eq!(notices.len(), 1, "agent completion raises: {notices:?}");
    // #6315: the completion receipt's usage persists on the event payload
    // so metrics can answer where the child tokens went.
    let events = manager.events_since(&thread.id, None)?;
    let completed = events
        .iter()
        .find(|event| event.event == "agent.completed")
        .expect("agent.completed persisted");
    assert_eq!(completed.payload["usage"]["total_tokens"], 1000);
    assert_eq!(completed.payload["usage"]["cost_microusd"], 50);

    harness
        .tx_event
        .send(EngineEvent::ToolCallComplete {
            model_call: None,
            id: "tool_notify_1".to_string(),
            name: "notify".to_string(),
            result: Ok(crate::tools::spec::ToolResult::success("pinged")),
        })
        .await?;
    let notices = wait_for_notices(&manager, &thread.id, 2).await;
    assert_eq!(notices.len(), 2, "model notify raises: {notices:?}");

    harness
        .tx_event
        .send(EngineEvent::ElevationRequired {
            tool_id: "tool_needs_elev".to_string(),
            tool_name: "exec_command".to_string(),
            command: None,
            denial_reason: "sandbox denied".to_string(),
            blocked_network: false,
            blocked_write: false,
        })
        .await?;
    let id = "tool_needs_elev".to_string();
    let expected = if allow_retry {
        MockApprovalEvent::RetryWithPolicy {
            id,
            policy: codewhale_sandbox::SandboxPolicy::DangerFullAccess,
        }
    } else {
        MockApprovalEvent::Denied { id }
    };
    assert_eq!(harness.recv_approval_event().await, Some(expected));
    let notices = wait_for_notices(&manager, &thread.id, 3).await;
    let kinds: Vec<&str> = notices.iter().map(|n| n.kind.as_str()).collect();
    assert_eq!(notices.len(), 3, "all three kinds raise: {kinds:?}");
    assert!(kinds.contains(&"elevation-needed"));
    assert!(kinds.contains(&"subagent-terminal"));
    assert!(kinds.contains(&"model-notify"));
    assert!(notices.iter().all(|n| n.turn_id == turn.id));
    let notify_id = notices
        .iter()
        .find(|n| n.kind == "model-notify")
        .map(|n| n.id.clone())
        .context("missing model-notify")?;

    // The elevation question ends when its tool call completes.
    harness
        .tx_event
        .send(EngineEvent::ToolCallComplete {
            model_call: None,
            id: "tool_needs_elev".to_string(),
            name: "exec_command".to_string(),
            result: Ok(if allow_retry {
                crate::tools::spec::ToolResult::success("elevated ok")
            } else {
                crate::tools::spec::ToolResult::error("elevation denied")
            }),
        })
        .await?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let notices = manager.list_notices(&thread.id);
        if notices.len() == 2 || tokio::time::Instant::now() >= deadline {
            assert_eq!(notices.len(), 2, "elevation clears on settle");
            assert!(notices.iter().all(|n| n.kind != "elevation-needed"));
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    // Terminal/notify kinds clear on ack; unknown acks report false.
    assert!(manager.ack_notice(&thread.id, &notify_id));
    assert!(!manager.ack_notice(&thread.id, &notify_id));
    assert!(!manager.ack_notice(&thread.id, "notice_nope"));
    assert_eq!(manager.list_notices(&thread.id).len(), 1);

    harness
        .tx_event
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
