use super::*;

/// The thread rail's preview is read from each row's own newest turn.
///
/// The batch read this replaced walked the whole items directory to answer the
/// same question, which on a 658MB / 58k-item store cost ~1.4s on every
/// summary. The row still has to carry the newest message the turn appended —
/// not the first one it wrote, and not a trailing status or tool record.
#[tokio::test]
async fn thread_list_facts_reads_each_preview_from_its_own_turn() -> Result<()> {
    let dir = test_runtime_dir();
    let manager = test_manager(dir.clone())?;
    let thread = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(dir.clone()),
            ..CreateThreadRequest::default()
        })
        .await?;

    let message = |turn_id: &str, item_id: &str, kind: TurnItemKind, text: &str| {
        let mut item = sample_item(turn_id, item_id, TurnItemLifecycleStatus::Completed);
        item.kind = kind;
        item.summary = text.to_string();
        item.detail = Some(text.to_string());
        item
    };

    let older_at = Utc::now() - chrono::Duration::seconds(60);
    let mut older = sample_turn(&thread.id, "trn_older", RuntimeTurnStatus::Completed);
    older.created_at = older_at;
    older.started_at = Some(older_at);
    let newer_at = Utc::now();
    let mut newer = sample_turn(&thread.id, "trn_newer", RuntimeTurnStatus::Completed);
    newer.created_at = newer_at;
    newer.started_at = Some(newer_at);

    // The older turn's reply must not win, and the newer turn's own prompt has
    // to lose to its reply: both are earlier in the turn's append order.
    let older_items = [
        message(
            "trn_older",
            "itm_older_prompt",
            TurnItemKind::UserMessage,
            "older prompt",
        ),
        message(
            "trn_older",
            "itm_older_reply",
            TurnItemKind::AgentMessage,
            "older reply",
        ),
    ];
    let mut newer_items = [
        message(
            "trn_newer",
            "itm_newer_prompt",
            TurnItemKind::UserMessage,
            "newest prompt",
        ),
        message(
            "trn_newer",
            "itm_newer_reply",
            TurnItemKind::AgentMessage,
            "newest reply",
        ),
        // A trailing blank message and a trailing non-message both have to be
        // stepped over: the walk ends on the reply above, not on either of
        // these, and not on the three records after them.
        message(
            "trn_newer",
            "itm_newer_blank",
            TurnItemKind::AgentMessage,
            "   ",
        ),
        sample_item(
            "trn_newer",
            "itm_newer_tool",
            TurnItemLifecycleStatus::Completed,
        ),
        sample_item(
            "trn_newer",
            "itm_newer_status",
            TurnItemLifecycleStatus::Completed,
        ),
    ];
    newer_items.iter_mut().for_each(|item| {
        item.started_at = Some(newer_at);
    });
    older.item_ids = older_items.iter().map(|item| item.id.clone()).collect();
    newer.item_ids = newer_items.iter().map(|item| item.id.clone()).collect();

    for item in older_items.iter().chain(newer_items.iter()) {
        manager.store.save_item(item)?;
    }
    manager.store.save_turn(&older)?;
    manager.store.save_turn(&newer)?;

    // A second thread whose items the walk must never need. If the rail went
    // back to scanning the items directory, the read count below would cover
    // these too.
    let decoy = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut decoy_turn = sample_turn(&decoy.id, "trn_decoy", RuntimeTurnStatus::Completed);
    decoy_turn.item_ids = vec!["itm_decoy".to_string()];
    manager.store.save_item(&message(
        "trn_decoy",
        "itm_decoy",
        TurnItemKind::AgentMessage,
        "decoy reply",
    ))?;
    manager.store.save_turn(&decoy_turn)?;

    manager.warm_thread_indexes()?;
    manager.reset_whole_store_scan_file_reads();
    let facts = manager
        .thread_list_facts(std::slice::from_ref(&thread.id))
        .await?;
    let (turn_reads, item_reads) = manager.whole_store_scan_file_reads();

    assert_eq!(
        (turn_reads, item_reads),
        (0, 0),
        "a warmed summary must not walk either store directory"
    );
    assert_eq!(
        manager.turn_record_files_read(),
        2,
        "only the requested thread's two turns are opened, not the decoy's"
    );
    assert_eq!(
        facts[&thread.id].preview.as_deref(),
        Some("newest reply"),
        "expected the last message the newest turn appended"
    );

    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[tokio::test]
async fn thread_list_facts_projects_latest_completed_prompt() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = test_manager(dir.path().to_path_buf())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let empty = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let base = Utc::now();
    let at = |seconds| base + chrono::Duration::seconds(seconds);
    let mut direct = sample_turn(
        &thread.id,
        "turn_direct_prompt",
        RuntimeTurnStatus::Completed,
    );
    direct.mode = Some("agent".into());
    direct.created_at = at(0);
    direct.steer_count = 1;
    for (id, offset, kind, status) in [
        (
            "item_direct",
            0,
            TurnItemKind::UserMessage,
            TurnItemLifecycleStatus::Completed,
        ),
        (
            "item_steer",
            1,
            TurnItemKind::UserMessage,
            TurnItemLifecycleStatus::Completed,
        ),
        (
            "item_dropped",
            2,
            TurnItemKind::UserMessage,
            TurnItemLifecycleStatus::Canceled,
        ),
        (
            "item_answer",
            3,
            TurnItemKind::AgentMessage,
            TurnItemLifecycleStatus::Completed,
        ),
    ] {
        let mut item = sample_item(&direct.id, id, status);
        item.kind = kind;
        item.started_at = Some(at(offset));
        if id == "item_steer" {
            item.ended_at = Some(at(offset + 1));
        }
        manager.store.save_item(&item)?;
        direct.item_ids.push(item.id);
    }
    manager.store.save_turn(&direct)?;

    let mut automatic = sample_turn(
        &thread.id,
        "turn_scheduled_prompt",
        RuntimeTurnStatus::Completed,
    );
    automatic.mode = Some("agent".into());
    automatic.created_at = at(4);
    let mut scheduled = sample_item(
        &automatic.id,
        "item_scheduled",
        TurnItemLifecycleStatus::Completed,
    );
    scheduled.kind = TurnItemKind::UserMessage;
    scheduled.metadata = Some(json!({"input_provenance": "scheduled", "task_id": "task_1"}));
    scheduled.started_at = Some(at(4));
    automatic.item_ids.push(scheduled.id.clone());
    manager.store.save_item(&scheduled)?;
    manager.store.save_turn(&automatic)?;

    let mut imported = sample_turn(
        &thread.id,
        "turn_imported_prompt",
        RuntimeTurnStatus::Completed,
    );
    imported.created_at = at(5);
    let mut imported_message = sample_item(
        &imported.id,
        "item_imported",
        TurnItemLifecycleStatus::Completed,
    );
    imported_message.kind = TurnItemKind::UserMessage;
    imported_message.started_at = Some(at(5));
    imported.item_ids.push(imported_message.id.clone());
    manager.store.save_item(&imported_message)?;
    manager.store.save_turn(&imported)?;

    manager.reset_whole_store_scan_file_reads();
    let row_ids = [thread.id.clone(), empty.id.clone()];
    let indexed = manager.thread_list_facts(&row_ids).await?;
    assert_eq!(indexed[&thread.id].last_prompt_at, Some(at(2)));
    assert_eq!(indexed[&empty.id].last_prompt_at, None);
    assert_eq!(manager.whole_store_scan_file_reads().1, 0);

    let mut compaction = sample_turn(&thread.id, "turn_compaction", RuntimeTurnStatus::Completed);
    compaction.mode = Some("agent".into());
    compaction.created_at = at(6);
    manager.store.save_turn(&compaction)?;
    let after_compaction = manager.thread_list_facts(&row_ids).await?;
    assert_eq!(after_compaction[&thread.id].last_prompt_at, Some(at(2)));

    scheduled.metadata = None;
    scheduled.started_at = None;
    manager.store.save_item(&scheduled)?;
    let missing_time = manager.thread_list_facts(&row_ids).await?;
    assert_eq!(missing_time[&thread.id].last_prompt_at, None);
    Ok(())
}

/// A newest turn that holds no message at all falls back to an older turn,
/// exactly as the batch read did: the row would otherwise lose its preview.
#[tokio::test]
async fn thread_list_facts_falls_back_to_an_older_turn_for_a_preview() -> Result<()> {
    let dir = test_runtime_dir();
    let manager = test_manager(dir.clone())?;
    let thread = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(dir.clone()),
            ..CreateThreadRequest::default()
        })
        .await?;

    let older_at = Utc::now() - chrono::Duration::seconds(60);
    let mut older = sample_turn(&thread.id, "trn_older", RuntimeTurnStatus::Completed);
    older.created_at = older_at;
    older.started_at = Some(older_at);
    let mut reply = sample_item("trn_older", "itm_reply", TurnItemLifecycleStatus::Completed);
    reply.kind = TurnItemKind::AgentMessage;
    reply.summary = "older reply".to_string();
    reply.detail = Some("older reply".to_string());
    older.item_ids = vec![reply.id.clone()];

    // The newest turn is a status-only record: a routing settlement, or a turn
    // whose items never carried a message.
    let newer_at = Utc::now();
    let mut newer = sample_turn(&thread.id, "trn_newer", RuntimeTurnStatus::Completed);
    newer.created_at = newer_at;
    newer.started_at = Some(newer_at);
    newer.item_ids = vec!["itm_status".to_string()];

    manager.store.save_item(&reply)?;
    manager.store.save_item(&sample_item(
        "trn_newer",
        "itm_status",
        TurnItemLifecycleStatus::Completed,
    ))?;
    manager.store.save_turn(&older)?;
    manager.store.save_turn(&newer)?;

    manager.reset_whole_store_scan_file_reads();
    let facts = manager
        .thread_list_facts(std::slice::from_ref(&thread.id))
        .await?;
    let (_, item_reads) = manager.whole_store_scan_file_reads();

    assert_eq!(
        item_reads, 0,
        "the fallback still reads turns, not the store"
    );
    assert_eq!(facts[&thread.id].preview.as_deref(), Some("older reply"));

    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

/// A turn written before `item_ids` existed has no item list to read by, so the
/// summary resolves it through the item index: the requested turn's own items
/// are opened and the rest of the store is never walked.
#[tokio::test]
async fn thread_list_facts_still_answers_a_turn_without_item_ids() -> Result<()> {
    let dir = test_runtime_dir();
    let manager = test_manager(dir.clone())?;
    let thread = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(dir.clone()),
            ..CreateThreadRequest::default()
        })
        .await?;

    let mut turn = sample_turn(&thread.id, "trn_legacy", RuntimeTurnStatus::Completed);
    turn.item_ids = Vec::new();
    let mut reply = sample_item(
        "trn_legacy",
        "itm_legacy_reply",
        TurnItemLifecycleStatus::Completed,
    );
    reply.kind = TurnItemKind::AgentMessage;
    reply.summary = "legacy reply".to_string();
    reply.detail = Some("legacy reply".to_string());
    manager.store.save_item(&reply)?;
    manager.store.save_turn(&turn)?;

    manager.warm_thread_indexes()?;
    manager.reset_whole_store_scan_file_reads();
    let facts = manager
        .thread_list_facts(std::slice::from_ref(&thread.id))
        .await?;
    let (turn_reads, item_reads) = manager.whole_store_scan_file_reads();

    assert_eq!(
        (turn_reads, item_reads),
        (0, 0),
        "a legacy turn is resolved through the item index, not a directory scan"
    );
    assert_eq!(
        manager.turn_record_files_read(),
        1,
        "only the legacy turn itself is opened"
    );
    assert_eq!(facts[&thread.id].preview.as_deref(), Some("legacy reply"));

    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

/// Seeding a saved session writes turns through the batch path; a warmed turn
/// index must learn those turns, or the thread would report no status, preview
/// or item for the rest of the process.
#[tokio::test]
async fn thread_list_facts_sees_turns_seeded_after_the_index_is_warm() -> Result<()> {
    let dir = test_runtime_dir();
    let manager = test_manager(dir.clone())?;
    let thread = manager
        .create_thread(CreateThreadRequest {
            workspace: Some(dir.clone()),
            ..CreateThreadRequest::default()
        })
        .await?;
    manager.warm_thread_indexes()?;
    manager.reset_whole_store_scan_file_reads();

    let messages: Vec<Message> = serde_json::from_value(json!([
        {"role":"user","content":[{"type":"text","text":"seeded prompt"}]},
        {"role":"assistant","content":[{"type":"text","text":"seeded answer"}]}
    ]))?;
    manager
        .seed_thread_from_messages(&thread.id, &messages)
        .await?;
    assert_eq!(
        manager.whole_store_scan_file_reads(),
        (0, 0),
        "seeding must update the warmed turn and item indexes, not scan the store"
    );
    assert_eq!(manager.store.turn_ids_for_thread(&thread.id)?.len(), 1);

    let facts = manager
        .thread_list_facts(std::slice::from_ref(&thread.id))
        .await?;
    assert_eq!(
        facts[&thread.id].latest_turn_status.as_deref(),
        Some("completed")
    );
    assert_eq!(facts[&thread.id].preview.as_deref(), Some("seeded answer"));
    assert!(facts[&thread.id].newest_item_id.is_some());

    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}
