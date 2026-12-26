use super::*;
use crate::core::engine::HumanDecision;
use crate::profile_constitution::{AccountFence, pin_account_epoch_for_test};

fn open(root: &Path) -> Result<RuntimeThreadManager> {
    let data = root.join("runtime");
    RuntimeThreadManager::open(
        Config::default(),
        root.to_owned(),
        RuntimeThreadManagerConfig {
            data_dir: data.clone(),
            task_data_dir: data,
            mcp_auth_context: Default::default(),
            sessions_dir: None,
            max_active_threads: 4,
        },
    )
}

async fn call(coordinator: &Coordinator, ctx: &ToolContext, input: Value) -> Result<Value> {
    let approved = ctx
        .clone()
        .with_human_decision(HumanDecision::for_test(TOOL, &input));
    let result = coordinator
        .execute(input, &approved)
        .await
        .map_err(|error| anyhow!(error.to_string()))?;
    Ok(serde_json::from_str(&result.content)?)
}

#[tokio::test]
async fn coordination_requires_an_exact_owner_and_workspace_and_survives_restart() -> Result<()> {
    let account = pin_account_epoch_for_test(Some("local-a"));
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let manager = open(&root)?;
    let source = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(root.clone()),
            allow_shell: Some(false),
            ..Default::default()
        })
        .await?;
    assert!(
        services(&manager, &source, true)
            .session_coordination
            .is_none()
    );
    let mut ctx = ToolContext::new(root.clone());
    ctx.runtime.active_thread_id = Some(source.id.clone());
    ctx.account_fence = Some(Arc::new(AccountFence::capture(None).await));
    let coordinator = Coordinator {
        source: source.id.clone(),
        manager,
    };
    let start = json!({"action":"start","session":"analysis","message_id":"first","summary":"Check the rationale","placement":"queued"});
    assert!(coordinator.execute(start.clone(), &ctx).await.is_err());
    let wrong = ctx
        .clone()
        .with_human_decision(HumanDecision::for_test(TOOL, &json!({"action":"list"})));
    assert!(coordinator.execute(start.clone(), &wrong).await.is_err());
    let mut other = ctx.clone();
    other.workspace = root.join("runtime");
    assert!(call(&coordinator, &other, start.clone()).await.is_err());
    let first = call(&coordinator, &ctx, start.clone()).await?;
    assert_eq!(first["delivery"], "queued");
    assert_eq!(first["replay"], false);
    let id = first["thread_id"].as_str().unwrap();
    let target = coordinator.manager.get_thread(id).await?;
    assert!(target.parent_thread_id.is_none() && !target.allow_shell);
    assert_eq!(target.allowed_tools, Some(vec![]));
    assert!(
        services(&coordinator.manager, &target, false)
            .session_coordination
            .is_none()
    );
    assert_eq!(
        call(&coordinator, &ctx, start.clone()).await?["replay"],
        true
    );
    let mut changed = start.clone();
    changed["summary"] = json!("A different instruction");
    assert!(call(&coordinator, &ctx, changed).await.is_err());
    assert_eq!(
        coordinator
            .manager
            .list_agent_mail_for_thread(id)
            .await?
            .len(),
        1
    );
    assert!(coordinator.manager.thread_turns(id).await?.is_empty());
    call(
        &coordinator,
        &ctx,
        json!({"action":"rename","session":"analysis","title":"Notes"}),
    )
    .await?;
    call(
        &coordinator,
        &ctx,
        json!({"action":"pin","session":"analysis","pinned":true}),
    )
    .await?;
    call(
        &coordinator,
        &ctx,
        json!({"action":"archive","session":"analysis"}),
    )
    .await?;
    coordinator.manager.shutdown_and_wait().await?;
    drop(coordinator);
    let coordinator = Coordinator {
        source: source.id,
        manager: open(&root)?,
    };
    let list = json!({"action":"list"});
    let rows = call(&coordinator, &ctx, list.clone()).await?;
    assert_eq!(rows["sessions"][0]["pinned"], true);
    assert_eq!(rows["sessions"][0]["archived"], true);
    call(
        &coordinator,
        &ctx,
        json!({"action":"restore","session":"analysis"}),
    )
    .await?;
    assert_eq!(
        coordinator.manager.get_thread(id).await?.title.as_deref(),
        Some("Notes")
    );
    account.set(Some("local-b"));
    assert!(call(&coordinator, &ctx, list.clone()).await.is_err());
    ctx.account_fence = Some(Arc::new(AccountFence::capture(None).await));
    assert_eq!(call(&coordinator, &ctx, list).await?["sessions"], json!([]));
    assert!(
        call(
            &coordinator,
            &ctx,
            json!({"action":"archive","session":"analysis"})
        )
        .await
        .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn coordination_hands_back_one_mock_turn_for_replayed_delivery() -> Result<()> {
    let _account = pin_account_epoch_for_test(Some("local"));
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let manager = open(&root)?;
    let source = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(root.clone()),
            allow_shell: Some(false),
            ..Default::default()
        })
        .await?;
    let mut ctx = ToolContext::new(root);
    ctx.runtime.active_thread_id = Some(source.id.clone());
    ctx.account_fence = Some(Arc::new(AccountFence::capture(None).await));
    let coordinator = Coordinator {
        source: source.id,
        manager,
    };
    let mut input = json!({"action":"start","session":"review","message_id":"one","summary":"Check this example","placement":"queued"});
    let created = call(&coordinator, &ctx, input.clone()).await?;
    let id = created["thread_id"].as_str().unwrap();
    let mut harness = install_mock_engine(&coordinator.manager, id).await;
    input["action"] = json!("message");
    input["placement"] = json!("detached");
    let receipt = call(&coordinator, &ctx, input.clone()).await?;
    assert_eq!(receipt["delivery"], "delivered");
    assert!(
        tokio::time::timeout(Duration::from_secs(5), harness.rx_op.recv())
            .await?
            .is_some()
    );
    harness
        .tx_event
        .send(EngineEvent::MessageStarted { index: 0 })
        .await?;
    harness
        .tx_event
        .send(EngineEvent::MessageDelta {
            index: 0,
            content: "A bounded answer".into(),
        })
        .await?;
    harness
        .tx_event
        .send(EngineEvent::MessageComplete { index: 0 })
        .await?;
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
    let answer = call(
        &coordinator,
        &ctx,
        json!({"action":"wait","session":"review","message_id":"one"}),
    )
    .await?;
    assert_eq!(answer["handback"]["answer"], "A bounded answer");
    input["placement"] = json!("attached");
    let replay = call(&coordinator, &ctx, input).await?;
    assert_eq!(replay["turn_id"], receipt["turn_id"]);
    assert_eq!(replay["handback"], answer["handback"]);
    assert_eq!(coordinator.manager.thread_turns(id).await?.len(), 1);
    Ok(())
}
