use super::*;
use tempfile::tempdir;

const SESSION: &str = "workspace";

fn fleet_link() -> FleetBoardLink {
    FleetBoardLink::of(&super::tests::stub_runtime().with_fleet_coordination(true))
}

fn register(manager: &mut SubAgentManager, agent_id: &str) -> String {
    let snapshot = manager.get_result(agent_id).unwrap();
    manager
        .fleet_board_register_worker(
            SESSION,
            &snapshot,
            &fleet_link(),
            None,
            "shared",
            "Check the parser",
        )
        .0
}

fn finish(manager: &mut SubAgentManager, agent_id: &str, status: SubAgentStatus, text: &str) {
    let mut terminal = manager.get_result(agent_id).unwrap();
    terminal.status = status;
    terminal.result = Some(text.to_string());
    assert!(
        manager
            .finish_terminal_result(agent_id, terminal, false, false)
            .unwrap()
    );
}

fn post(manager: &mut SubAgentManager, author: &str, body: &str) -> FleetBoardPost {
    manager.fleet_board_post(
        SESSION,
        author.to_string(),
        None,
        Vec::new(),
        body.to_string(),
        FleetBoardPostKind::Message,
    )
}

fn board(manager: &SubAgentManager) -> FleetBoardSnapshot {
    manager.fleet_board_snapshot(SESSION).unwrap()
}

fn automatic(manager: &SubAgentManager) -> Vec<FleetBoardPost> {
    board(manager)
        .posts
        .into_iter()
        .filter(FleetBoardPost::is_automatic_result)
        .collect()
}

fn row(manager: &SubAgentManager, name: &str) -> FleetBoardMemberCursor {
    board(manager)
        .members
        .into_iter()
        .find(|member| member.name == name)
        .unwrap()
}

#[tokio::test]
async fn fleet_board_posts_each_kind_of_ending_once_as_the_worker() {
    let dir = tempdir().unwrap();
    let answer =
        "Report\n\n### SUMMARY\nParser fixed in\ntwo files. @scout-peer\n\n### CHANGES\nlong list";
    for (status, text, body, state) in [
        (
            SubAgentStatus::Completed,
            answer,
            "[done] Automatic result: Parser fixed in two files. @scout-peer",
            FleetBoardMemberState::Done,
        ),
        (
            SubAgentStatus::Failed("stream dropped".into()),
            "",
            "[failed] stream dropped",
            FleetBoardMemberState::Failed,
        ),
        (
            SubAgentStatus::Interrupted("paused by the user".into()),
            "",
            "[stopped] paused by the user",
            FleetBoardMemberState::Stopped,
        ),
        (
            SubAgentStatus::Cancelled,
            "Cancelled by parent",
            "[cancelled] Cancelled by parent",
            FleetBoardMemberState::Killed,
        ),
    ] {
        let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
        let id = manager.insert_test_running_agent("remote7899", dir.path());
        let (peer, mut peer_rx) =
            manager.insert_test_running_agent_with_input("scout-peer", dir.path());
        assert_eq!(register(&mut manager, &id), "remote7899");
        register(&mut manager, &peer);

        finish(&mut manager, &id, status.clone(), text);
        let mut again = manager.get_result(&id).unwrap();
        again.status = status;
        assert!(
            !manager
                .finish_terminal_result(&id, again, false, false)
                .unwrap()
        );
        assert_eq!(manager.fleet_board_settle_worker(&id).len(), 1);

        let posts = automatic(&manager);
        assert_eq!(posts.len(), 1, "{posts:?}");
        assert_eq!(posts[0].author, "remote7899");
        assert_eq!(posts[0].kind, FleetBoardPostKind::System);
        assert_eq!(posts[0].mentions, ["coordinator"]);
        assert_eq!(posts[0].body, body);
        assert_eq!(row(&manager, "remote7899").state, state);
        assert!(peer_rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn fleet_board_keeps_the_workers_own_done_post_and_ignores_plain_children() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let id = manager.insert_test_running_agent("scout-a", dir.path());
    register(&mut manager, &id);
    post(
        &mut manager,
        "scout-a",
        "@coordinator [done] parser is fine",
    );
    finish(
        &mut manager,
        &id,
        SubAgentStatus::Completed,
        "Parser is fine",
    );
    assert!(automatic(&manager).is_empty());
    assert_eq!(row(&manager, "scout-a").state, FleetBoardMemberState::Done);

    let plain = manager.insert_test_running_agent("plain", dir.path());
    let before = board(&manager);
    finish(&mut manager, &plain, SubAgentStatus::Completed, "Finished");
    assert_eq!(board(&manager), before);

    let mut other = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let id = other.insert_test_running_agent("plain", dir.path());
    finish(&mut other, &id, SubAgentStatus::Completed, "Finished");
    assert!(other.fleet_board_snapshot(SESSION).is_none());
}

#[tokio::test]
async fn fleet_board_only_a_real_done_post_replaces_the_automatic_result() {
    let dir = tempdir().unwrap();
    for (body, status, expected) in [
        (
            "I will check the parser and post [done] when finished",
            SubAgentStatus::Completed,
            Some("[done] Automatic result: Parser is fine"),
        ),
        (
            "@coordinator waiting for @scout-b's [done]",
            SubAgentStatus::Completed,
            Some("[done] Automatic result: Parser is fine"),
        ),
        (
            "@coordinator [done] parser is fine",
            SubAgentStatus::Failed("stream dropped".into()),
            Some("[failed] stream dropped"),
        ),
        (
            "@coordinator @user **[Done]** parser is fine",
            SubAgentStatus::Completed,
            None,
        ),
    ] {
        let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
        let id = manager.insert_test_running_agent("scout-a", dir.path());
        register(&mut manager, &id);
        post(&mut manager, "scout-a", body);
        finish(&mut manager, &id, status, "Parser is fine");
        let posts: Vec<_> = automatic(&manager)
            .into_iter()
            .map(|post| post.body)
            .collect();
        assert_eq!(posts, expected.into_iter().collect::<Vec<_>>(), "{body}");
    }
}

#[tokio::test]
async fn fleet_board_registration_after_an_early_finish_still_settles_the_worker() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let id = manager.insert_test_running_agent("quick", dir.path());
    finish(
        &mut manager,
        &id,
        SubAgentStatus::Completed,
        "Nothing to fix",
    );
    register(&mut manager, &id);
    assert_eq!(row(&manager, "quick").state, FleetBoardMemberState::Done);
    assert_eq!(automatic(&manager).len(), 1);
}

#[tokio::test]
async fn fleet_board_automatic_result_never_counts_as_unread_worker_news() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let id = manager.insert_test_running_agent("scout-a", dir.path());
    register(&mut manager, &id);
    finish(
        &mut manager,
        &id,
        SubAgentStatus::Completed,
        "Parser is fine",
    );
    let result = automatic(&manager).remove(0);
    for later in [30_000, 600_000] {
        assert!(
            manager
                .check_and_nudge_fleet_stall(SESSION, false, result.created_at_ms + later)
                .is_none()
        );
    }
    let news = post(&mut manager, "scout-a", "one more finding");
    assert!(
        manager
            .check_and_nudge_fleet_stall(SESSION, false, news.created_at_ms + 30_000)
            .is_some()
    );
}

#[tokio::test]
async fn fleet_board_automatic_result_is_sent_to_the_screen_once() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let id = manager.insert_test_running_agent("scout-a", dir.path());
    register(&mut manager, &id);
    let (tx, mut rx) = mpsc::channel(64);
    let mut runtime = super::tests::stub_runtime();
    runtime.event_tx = Some(tx);
    runtime.context.state_namespace = SESSION.to_string();
    manager.agents.get_mut(&id).unwrap().terminal_delivery =
        Some(SubAgentTerminalDeliveryContext::from_runtime(&runtime));
    finish(
        &mut manager,
        &id,
        SubAgentStatus::Completed,
        "Parser is fine",
    );
    let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    let posts = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                Event::SubAgentMailbox {
                    message: MailboxMessage::FleetBoardPost { .. },
                    ..
                }
            )
        })
        .count();
    let rows: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::SubAgentMailbox {
                message: MailboxMessage::FleetMemberState { member, .. },
                ..
            } => Some(member.state),
            _ => None,
        })
        .collect();
    assert_eq!(posts, 1);
    assert_eq!(rows, [FleetBoardMemberState::Done]);
}

#[tokio::test]
async fn fleet_board_names_unnamed_workers_apart_and_matches_the_name_they_post_under() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let mut names = Vec::new();
    let mut inputs = Vec::new();
    for seed in ["1a2b3c4d", "5e6f7a8b"] {
        let (id, input) = manager.insert_test_running_agent_with_input(seed, dir.path());
        inputs.push(input);
        manager.agents.get_mut(&id).unwrap().session_name = id.clone();
        let before = manager.fleet_board_resolve_caller_name(Some(&id));
        let name = register(&mut manager, &id);
        assert_eq!(before, name);
        assert_eq!(manager.fleet_board_resolve_caller_name(Some(&id)), name);
        assert_ne!(name, id);
        names.push(name);
    }
    assert_ne!(names[0], names[1]);
    let sent = post(
        &mut manager,
        "coordinator",
        &format!("@{} look here", names[0]),
    );
    assert_eq!(
        manager.fleet_board_route_mentions(SESSION, &sent),
        [names[0].clone()]
    );
    assert!(inputs[0].try_recv().unwrap().text.contains("look here"));
    assert!(inputs[1].try_recv().is_err());
}

#[tokio::test]
async fn wait_board_acknowledges_only_the_returned_page_and_never_a_timeout() {
    let dir = tempdir().unwrap();
    let manager = new_shared_subagent_manager(dir.path().to_path_buf(), 4);
    let mut runtime = super::tests::stub_runtime().with_fleet_coordination(true);
    runtime.manager = Arc::clone(&manager);
    let mut held = manager.write().await;
    let id = held.insert_test_running_agent("scout", dir.path());
    register(&mut held, &id);
    runtime.parent_agent_id = Some(id.clone());
    let tool = AgentTool::new(Arc::clone(&manager), runtime);
    let since = board(&held).head_seq;
    for _ in 0..board::DEFAULT_BOARD_READ_LIMIT {
        post(&mut held, "coordinator", "unrelated");
    }
    let ping = post(&mut held, "coordinator", &format!("@{id} please review"));
    post(&mut held, "coordinator", "later");
    drop(held);
    let (posts, head) = tool
        .wait_for_board(SESSION, since, None, true, Duration::ZERO)
        .await;
    assert_eq!(posts.as_slice(), std::slice::from_ref(&ping));
    assert_eq!(head, ping.seq + 1);
    let (posts, _) = tool
        .wait_for_board(SESSION, ping.seq, None, true, Duration::ZERO)
        .await;
    assert!(posts.is_empty());
    let held = manager.read().await;
    let member = row(&held, "scout");
    assert_eq!(member.last_read_seq, ping.seq);
    assert_eq!(member.state, FleetBoardMemberState::Working);
}

#[tokio::test]
async fn a_parked_coordinator_cannot_read_or_update_the_next_mission() {
    let dir = tempdir().unwrap();
    let manager = new_shared_subagent_manager(dir.path().to_path_buf(), 4);
    let mut runtime = super::tests::stub_runtime().with_fleet_coordination(true);
    runtime.manager = Arc::clone(&manager);
    let tool = AgentTool::new(Arc::clone(&manager), runtime);
    let wait = tool.wait_for_board(SESSION, 0, None, true, Duration::from_secs(30));
    tokio::pin!(wait);
    tokio::select! {
        biased;
        _ = &mut wait => panic!("wait ended before a new mission"),
        () = tokio::task::yield_now() => {}
    }
    let mut held = manager.write().await;
    assert_eq!(
        row(&held, "coordinator").state,
        FleetBoardMemberState::Waiting
    );
    assert!(held.start_fleet_mission(SESSION, 1, None));
    post(&mut held, "scout", "@coordinator new mission");
    drop(held);
    let (posts, head) = tokio::time::timeout(Duration::from_secs(2), wait)
        .await
        .unwrap();
    assert!(posts.is_empty());
    assert_eq!(head, 0);
    let held = manager.read().await;
    assert!(board(&held).members.iter().all(|m| m.name != "coordinator"));
}

#[tokio::test]
async fn fleet_board_continued_worker_keeps_its_name_row_and_missed_mentions() {
    let dir = tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let manager = new_shared_subagent_manager(base.clone(), 4);
    let (client, _calls, _, config) =
        super::tests::delayed_chat_client(Duration::from_secs(30), "fixture").await;
    let mut runtime = super::tests::stub_runtime().with_fleet_coordination(true);
    runtime.client = client;
    runtime.api_config = Some(Arc::new(config));
    runtime.manager = Arc::clone(&manager);
    runtime.context = ToolContext::new(&base);
    let mut guard = manager.write().await;
    let source = guard.insert_test_running_direct_child("remote7899", &base);
    guard.agents.get_mut(&source).unwrap().model = "deepseek-v4-flash".into();
    guard
        .worker_records
        .get_mut(&source)
        .unwrap()
        .spec
        .runtime_profile = WorkerRuntimeProfile::for_role(FleetRole::Scout);
    register(&mut guard, &source);
    post(&mut guard, "remote7899", "@coordinator [done] first half");
    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "retained work".into(),
            cache_control: None,
        }],
    }];
    let mut terminal = guard.get_result(&source).unwrap();
    terminal.status = SubAgentStatus::Interrupted("stream dropped".into());
    terminal.checkpoint = Some(build_subagent_checkpoint(
        &source,
        "stream dropped",
        &messages,
        1,
        true,
    ));
    assert!(
        guard
            .finish_terminal_result(&source, terminal, false, false)
            .unwrap()
    );
    assert_eq!(
        row(&guard, "remote7899").state,
        FleetBoardMemberState::Stopped
    );
    post(&mut guard, "coordinator", "@remote7899 use the new schema");
    post(
        &mut guard,
        "coordinator",
        &format!("@{source} check the parser"),
    );
    post(&mut guard, "coordinator", "nothing for that worker");

    let successor = guard
        .resume_from_checkpoint(Arc::clone(&manager), runtime, &source, "Continue")
        .unwrap()
        .agent_id;
    assert_ne!(successor, source);
    let prompt = guard.agents[&successor].prompt.clone();
    assert!(prompt.contains("from @coordinator]: @remote7899 use the new schema"));
    assert!(prompt.contains(&format!("from @coordinator]: @{source} check the parser")));
    assert!(!prompt.contains("nothing for that worker"));
    let member = row(&guard, "remote7899");
    assert_eq!(member.agent_id.as_deref(), Some(successor.as_str()));
    assert_eq!(member.state, FleetBoardMemberState::Working);
    assert_eq!(member.parked_on, None);
    let workers = board(&guard)
        .members
        .iter()
        .filter(|member| member.name != "coordinator")
        .count();
    assert_eq!(workers, 1);
    for id in [&source, &successor] {
        assert_eq!(
            guard.fleet_board_resolve_caller_name(Some(id)),
            "remote7899"
        );
    }
    let sent = post(&mut guard, "coordinator", "@remote7899 status?");
    assert_eq!(
        guard.fleet_board_route_mentions(SESSION, &sent),
        ["remote7899"]
    );

    finish(
        &mut guard,
        &successor,
        SubAgentStatus::Completed,
        "Second half finished",
    );
    let posts = automatic(&guard);
    assert_eq!(posts.len(), 2, "{posts:?}");
    assert!(posts.iter().all(|post| post.author == "remote7899"));
    assert_eq!(posts[0].body, "[stopped] stream dropped");
    assert!(posts[1].body.contains("Second half finished"));
}

#[tokio::test]
async fn fleet_board_model_switch_holds_the_stop_post_until_the_switch_fails() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let id = manager.insert_test_running_agent("scout-a", dir.path());
    register(&mut manager, &id);
    let held = manager.fleet_board_hold_result(SESSION, &id);
    assert!(held.is_some());
    finish(
        &mut manager,
        &id,
        SubAgentStatus::Interrupted("Switching model".into()),
        "",
    );
    assert!(automatic(&manager).is_empty());
    manager.fleet_board_release_result(SESSION, &id, held);
    let posts = automatic(&manager);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].body, "[stopped] Switching model");
    assert!(
        manager
            .fleet_board_release_result(SESSION, &id, None)
            .is_empty()
    );
}

#[tokio::test]
async fn fleet_board_reminders_stop_when_fleet_is_switched_off_but_the_result_is_kept() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let id = manager.insert_test_running_agent("scout-a", dir.path());
    assert_eq!(manager.fleet_board_last_post_seq_while_live(&id), None);
    let live = Arc::new(AtomicBool::new(true));
    let link = FleetBoardLink::of(
        &super::tests::stub_runtime().with_fleet_coordination_live(Arc::clone(&live)),
    );
    let snapshot = manager.get_result(&id).unwrap();
    manager.fleet_board_register_worker(SESSION, &snapshot, &link, None, "shared", "Look");
    assert_eq!(manager.fleet_board_last_post_seq_while_live(&id), Some(0));
    let sent = post(&mut manager, "scout-a", "started on the parser");
    assert_eq!(
        manager.fleet_board_last_post_seq_while_live(&id),
        Some(sent.seq)
    );
    live.store(false, Ordering::Relaxed);
    assert_eq!(manager.fleet_board_last_post_seq_while_live(&id), None);
    finish(
        &mut manager,
        &id,
        SubAgentStatus::Completed,
        "Parser is fine",
    );
    assert_eq!(automatic(&manager).len(), 1);
}

#[test]
fn fleet_board_reminder_backs_off_and_starts_over_after_a_post() {
    let mut reminder = board::FleetPostReminder::default();
    let due: Vec<u32> = (0..=80).filter(|step| reminder.due(*step, 3)).collect();
    assert_eq!(due, [10, 30, 70]);
    let due: Vec<u32> = (81..=112).filter(|step| reminder.due(*step, 9)).collect();
    assert_eq!(due, [91, 111]);
    assert!(!reminder.due(0, 9));
}

#[test]
fn fleet_board_extract_uses_only_the_workers_own_words() {
    assert_eq!(
        board::final_answer_extract("## Summary\nFixed.\n## Risks\nNone"),
        "Fixed."
    );
    assert_eq!(board::final_answer_extract("### SUMMARY\nFixed."), "Fixed.");
    assert_eq!(
        board::final_answer_extract("  Plain answer \n"),
        "Plain answer"
    );
    assert_eq!(board::final_answer_extract(""), "");
    let long = board::one_line(&"é ".repeat(900), board::MAX_AUTOMATIC_RESULT_BYTES);
    assert!(long.len() <= board::MAX_AUTOMATIC_RESULT_BYTES + '…'.len_utf8());
}

#[tokio::test]
async fn fleet_board_later_workers_see_peer_evidence_and_route_dotted_handles() {
    let dir = tempdir().unwrap();
    let manager = new_shared_subagent_manager(dir.path().to_path_buf(), 4);
    let mut runtime = super::tests::stub_runtime().with_fleet_coordination(true);
    runtime.context = ToolContext::new(dir.path()).with_state_namespace(SESSION);
    runtime.manager = Arc::clone(&manager);
    let mut inputs = Vec::new();
    for (index, name) in ["reader", "reader.2", "reader.3"].iter().enumerate() {
        let mut guard = manager.write().await;
        let (id, rx) = guard.insert_test_running_agent_with_input(name, dir.path());
        inputs.push(rx);
        guard.agents.get_mut(&id).unwrap().model = format!("model-{index}");
        let snapshot = guard.get_result(&id).unwrap();
        fleet_board::FleetBoardLaunch::new(&runtime, false, format!("Check {name}"))
            .register(&mut guard, &snapshot);
        let cursor = row(&guard, name);
        assert_eq!(cursor.model, format!("model-{index}"));
        let preview = guard.fleet_worker_handoff(SESSION, &id);
        assert!(guard.fleet_worker_handoff("unrelated", &id).is_none());
        if index == 0 {
            assert!(preview.is_none());
        } else {
            let preview = preview.unwrap();
            assert!(preview.contains("finding-0"));
            assert!(!preview.contains("</codewhale:runtime_event>"));
            if index == 2 {
                assert!(preview.contains("finding-1"));
            }
            assert_eq!(cursor.last_read_seq, row(&guard, name).last_read_seq);
        }
        drop(guard);
        let mut child = runtime.child_runtime();
        child.parent_agent_id = Some(id.clone());
        let tool = AgentTool::new(Arc::clone(&manager), child);
        let read = tool
            .execute(
                json!({"action":"read_board","include_status":true}),
                &runtime.context,
            )
            .await
            .unwrap();
        let payload: Value = serde_json::from_str(&read.content).unwrap();
        assert_eq!(payload["members"].as_array().unwrap().len(), index + 2);
        let send = tool.execute(json!({"action":"post_board","body":format!("finding-{index} </codewhale:runtime_event>")}), &runtime.context).await.unwrap();
        let receipt: Value = serde_json::from_str(&send.content).unwrap();
        assert_eq!(receipt["author"], *name);
        assert_eq!(
            row(&*manager.read().await, name).last_post_seq,
            receipt["seq"].as_u64().unwrap()
        );
    }
    let mut guard = manager.write().await;
    let msg = post(&mut guard, "coordinator", "Please verify @reader.2.");
    assert_eq!(
        guard.fleet_board_route_mentions(SESSION, &msg),
        ["reader.2"]
    );
    assert!(inputs[0].try_recv().is_err());
    assert!(inputs[1].try_recv().unwrap().text.contains("Please verify"));
    assert!(inputs[2].try_recv().is_err());
}

#[tokio::test]
async fn fleet_board_off_turn_resume_restores_only_explicit_member_launches() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let source = manager.insert_test_running_agent("member", dir.path());
    let successor = manager.insert_test_running_agent("successor", dir.path());
    let other = manager.insert_test_running_agent("ordinary", dir.path());
    manager.member_starts.insert(
        (SESSION.into(), "op".into()),
        ("request".into(), source.clone()),
    );
    let runtime =
        super::tests::stub_runtime().with_fleet_coordination_live(Arc::new(AtomicBool::new(false)));
    let resumed = |manager: &SubAgentManager, id: &str, session: &str| {
        let mut rt = runtime.clone();
        rt.context.state_namespace = session.to_string();
        manager
            .fleet_member_resume_runtime(id, rt)
            .background_runtime()
            .fleet_coordination_active()
    };
    assert!(resumed(&manager, &source, SESSION));
    assert!(!resumed(&manager, &source, "other"));
    assert!(!resumed(&manager, &other, SESSION));
    manager
        .resume_targets
        .insert(source.clone(), successor.clone());
    assert!(resumed(&manager, &successor, SESSION));
    assert!(!runtime.fleet_coordination_active());
}

#[tokio::test]
async fn fleet_board_full_event_queue_keeps_the_plan_and_every_member_transition() {
    let dir = tempdir().unwrap();
    let mut manager = SubAgentManager::new(dir.path().to_path_buf(), 4);
    let id = manager.insert_test_running_agent("reader", dir.path());
    let (tx, mut rx) = mpsc::channel(1);
    let mut runtime = super::tests::stub_runtime().with_fleet_coordination(true);
    runtime.event_tx = Some(tx.clone());
    runtime.context.state_namespace = SESSION.into();
    manager.agents.get_mut(&id).unwrap().terminal_delivery =
        Some(SubAgentTerminalDeliveryContext::from_runtime(&runtime));
    let plan = || MailboxMessage::FleetPlanUpdated {
        agent_id: "coordinator".into(),
        plan: FleetPlan::default(),
    };
    emit_fleet_mailbox_event(Some(&tx), SESSION, plan());
    assert_eq!(tx.capacity(), 0);
    let snapshot = manager.get_result(&id).unwrap();
    fleet_board::FleetBoardLaunch::new(&runtime, false, "Look".into())
        .register(&mut manager, &snapshot);
    emit_fleet_mailbox_event(Some(&tx), SESSION, plan());
    finish(&mut manager, &id, SubAgentStatus::Completed, "Complete");
    let mut events = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while events.len() < 6 {
            if let Some(Event::SubAgentMailbox {
                seq,
                message,
                owner_session_id,
                ..
            }) = rx.recv().await
            {
                assert_eq!(owner_session_id, SESSION);
                events.push((seq, message));
            }
        }
    })
    .await
    .expect("pending board events arrive once the queue drains");
    events.sort_by_key(|(seq, _)| *seq);
    assert!(events.windows(2).all(|pair| pair[0].0 < pair[1].0));
    let mut states = Vec::new();
    let mut plans = 0;
    let mut posts = Vec::new();
    for (_, message) in events {
        match message {
            MailboxMessage::FleetPlanUpdated { .. } => plans += 1,
            MailboxMessage::FleetMemberState { member, .. } => states.push(member.state),
            MailboxMessage::FleetBoardPost { post, .. } => posts.push(post.kind),
            _ => panic!("unexpected mailbox event"),
        }
    }
    assert_eq!(plans, 2);
    assert_eq!(
        states,
        [FleetBoardMemberState::Working, FleetBoardMemberState::Done]
    );
    assert_eq!(
        posts,
        [FleetBoardPostKind::Brief, FleetBoardPostKind::System]
    );
}
