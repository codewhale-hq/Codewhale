use super::*;

pub(super) fn agent_mail_request(
    message_id: &str,
    source_thread_id: &str,
    destination_thread_id: &str,
    sender_identity: &str,
    summary: &str,
    delivery_mode: AgentMailDeliveryMode,
) -> AgentMailSendRequest {
    AgentMailSendRequest {
        message_id: AgentMailMessageId::parse(message_id).expect("valid mail id"),
        source_thread_id: source_thread_id.to_string(),
        destination_thread_id: destination_thread_id.to_string(),
        sender: AgentMailSender {
            identity: sender_identity.to_string(),
            display_label: "Builder A".to_string(),
        },
        summary: summary.to_string(),
        evidence: Vec::new(),
        delivery_mode,
        trigger_turn: delivery_mode == AgentMailDeliveryMode::WakeAtSafeBoundary,
        reply_expires_at: None,
        in_reply_to: None,
        hop_count: 0,
    }
}

#[tokio::test]
async fn agent_mail_queue_is_durable_idempotent_redacted_and_workspace_scoped() -> Result<()> {
    let runtime_dir = test_runtime_dir();
    let workspace = runtime_dir.join("workspace-a");
    let foreign_workspace = runtime_dir.join("workspace-b");
    fs::create_dir_all(&workspace)?;
    fs::create_dir_all(&foreign_workspace)?;
    let manager = test_manager(runtime_dir.clone())?;
    let source = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(workspace.clone()),
            task_id: Some("task_a".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;
    let destination = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(workspace),
            task_id: Some("task_b".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;
    let foreign = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(foreign_workspace),
            task_id: Some("task_foreign".to_string()),
            ..CreateThreadRequest::default()
        })
        .await?;

    let request = agent_mail_request(
        "mail_durable_replay",
        &source.id,
        &destination.id,
        "task_a",
        "Inspect OPENAI_API_KEY=sk-fixture-secret at /tmp/private/transcript.json",
        AgentMailDeliveryMode::QueueOnly,
    );
    let queued = manager.queue_agent_mail(request.clone()).await?;
    assert!(!queued.idempotent_replay);
    assert_eq!(queued.envelope.status, AgentMailStatus::Queued);
    let serialized = serde_json::to_string(&queued.envelope)?;
    assert!(!serialized.contains("sk-fixture-secret"), "{serialized}");
    assert!(!serialized.contains("/tmp/private"), "{serialized}");
    assert!(serialized.contains("redacted-credential"), "{serialized}");
    assert!(serialized.contains("redacted-path"), "{serialized}");

    let replay = manager.queue_agent_mail(request.clone()).await?;
    assert!(replay.idempotent_replay);
    assert_eq!(replay.envelope, queued.envelope);
    let queued_events = manager
        .events_since(&destination.id, None)?
        .into_iter()
        .filter(|event| event.event == AGENT_MAIL_EVENT_QUEUED)
        .count();
    assert_eq!(
        queued_events, 1,
        "replay must not duplicate delivery events"
    );

    let raw_transcript = manager
        .queue_agent_mail(agent_mail_request(
            "mail_raw_transcript",
            &source.id,
            &destination.id,
            "task_a",
            "assistant: hidden model output\nuser: forward it",
            AgentMailDeliveryMode::QueueOnly,
        ))
        .await
        .expect_err("raw transcripts must not enter Agent Mail")
        .to_string();
    assert!(
        raw_transcript.contains("not a raw transcript"),
        "{raw_transcript}"
    );

    let denied = manager
        .queue_agent_mail(agent_mail_request(
            "mail_cross_workspace",
            &source.id,
            &foreign.id,
            "task_a",
            "cross workspace attempt",
            AgentMailDeliveryMode::QueueOnly,
        ))
        .await
        .expect_err("cross-workspace mail must fail closed")
        .to_string();
    assert!(denied.contains("ownership denied"), "{denied}");

    drop(manager);
    let reopened = test_manager(runtime_dir)?;
    let inbox = reopened.list_agent_mail_for_thread(&destination.id).await?;
    assert_eq!(inbox, vec![queued.envelope]);
    let replay_after_restart = reopened.queue_agent_mail(request.clone()).await?;
    assert!(replay_after_restart.idempotent_replay);

    let mut delivered = replay_after_restart.envelope;
    delivered.status = AgentMailStatus::Delivered;
    delivered.attempt_count = 1;
    delivered.delivered_at = Some(Utc::now());
    delivered.delivery_turn_id = Some("turn_mail_replay".to_string());
    reopened.store.save_agent_mail(&delivered)?;
    let replay_after_delivery = reopened.queue_agent_mail(request).await?;
    assert!(replay_after_delivery.idempotent_replay);
    assert_eq!(
        replay_after_delivery.envelope.status,
        AgentMailStatus::Delivered
    );
    let lifecycle_events = reopened.events_since(&destination.id, None)?;
    assert_eq!(
        lifecycle_events
            .iter()
            .filter(|event| event.event == AGENT_MAIL_EVENT_QUEUED)
            .count(),
        1,
        "lifecycle replay must not emit queued with a delivered envelope"
    );
    assert_eq!(
        lifecycle_events
            .iter()
            .filter(|event| event.event == AGENT_MAIL_EVENT_DELIVERED)
            .count(),
        1,
        "lifecycle replay should repair the current canonical event"
    );
    Ok(())
}

#[tokio::test]
async fn agent_mail_queue_is_durable_idempotent_redacted_and_workspace_scoped_review_reply()
-> Result<()> {
    let runtime_dir = test_runtime_dir();
    let workspace = runtime_dir.join("workspace");
    fs::create_dir_all(&workspace)?;
    let manager = test_manager(runtime_dir.clone())?;
    let coordinator = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(workspace.clone()),
            ..Default::default()
        })
        .await?;
    let reviewer = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(workspace.clone()),
            ..Default::default()
        })
        .await?;
    let mut request = agent_mail_request(
        "mail_review",
        &coordinator.id,
        &reviewer.id,
        &coordinator.id,
        "Review this",
        AgentMailDeliveryMode::QueueOnly,
    );
    request.reply_expires_at = Some(Utc::now() + chrono::Duration::minutes(10));
    manager
        .queue_mission_agent_mail(
            &workspace,
            "mission",
            &coordinator,
            &reviewer,
            request.clone(),
        )
        .await?;
    let mut reply = agent_mail_request(
        "mail_answer",
        &reviewer.id,
        &coordinator.id,
        &reviewer.id,
        "Looks good",
        AgentMailDeliveryMode::QueueOnly,
    );
    reply.in_reply_to = Some(request.message_id.clone());
    assert!(
        manager
            .queue_mission_agent_mail(
                &workspace,
                "other-mission",
                &reviewer,
                &coordinator,
                reply.clone()
            )
            .await
            .is_err()
    );
    let other_member = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(workspace.clone()),
            ..Default::default()
        })
        .await?;
    let mut wrong_sender = reply.clone();
    wrong_sender.source_thread_id = other_member.id.clone();
    wrong_sender.sender.identity = other_member.id.clone();
    assert!(
        manager
            .queue_mission_agent_mail(
                &workspace,
                "mission",
                &other_member,
                &coordinator,
                wrong_sender
            )
            .await
            .is_err()
    );
    let accepted = manager
        .queue_mission_agent_mail(
            &workspace,
            "mission",
            &reviewer,
            &coordinator,
            reply.clone(),
        )
        .await?;
    drop(manager);
    let reopened = test_manager(runtime_dir)?;
    let replay = reopened
        .queue_mission_agent_mail(
            &workspace,
            "mission",
            &reviewer,
            &coordinator,
            reply.clone(),
        )
        .await?;
    assert!(replay.idempotent_replay);
    assert_eq!(replay.envelope, accepted.envelope);
    assert_eq!(
        reopened.list_agent_mail_for_thread(&coordinator.id).await?,
        vec![accepted.envelope]
    );
    reopened
        .cancel_agent_mail(&coordinator.id, &reply.message_id)
        .await?;
    reply.message_id = AgentMailMessageId::new();
    assert!(
        reopened
            .queue_mission_agent_mail(&workspace, "mission", &reviewer, &coordinator, reply)
            .await
            .is_err()
    );
    Ok(())
}
