use super::*;

#[test]
fn concurrent_writers_always_leave_one_whole_index() {
    let dir = test_runtime_dir();
    let store = RuntimeThreadStore::open(dir.clone()).expect("open store");
    let by_item: HashMap<String, String> = (0..2_000)
        .map(|index| (format!("itm_{index}"), format!("trn_{}", index % 7)))
        .collect();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..10 {
                    store
                        .write_persisted_item_index(&by_item)
                        .expect("publish the index");
                    assert_eq!(store.load_persisted_item_index(), by_item);
                }
            });
        }
    });
    let leftovers = std::fs::read_dir(&dir)
        .expect("read store")
        .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .filter(|name| name.contains("tmp"))
        .collect::<Vec<_>>();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_unreadable_item_does_not_cost_the_next_process_the_rest_of_the_index() {
    let dir = test_runtime_dir();
    let bad = {
        let store = RuntimeThreadStore::open(dir.clone()).expect("open store");
        for index in 0..4 {
            store
                .save_item(&sample_item(
                    &format!("trn_{index}"),
                    &format!("itm_{index}"),
                    TurnItemLifecycleStatus::Completed,
                ))
                .expect("save item");
        }
        store.items_dir.join("itm_bad.json")
    };
    std::fs::write(&bad, "{").expect("write an unreadable record");

    let store = RuntimeThreadStore::open(dir.clone()).expect("reopen store");
    store
        .cache_item_index()
        .expect_err("an unreadable record is still reported");

    let store = RuntimeThreadStore::open(dir.clone()).expect("reopen store");
    store
        .item_dir_files_read
        .store(0, std::sync::atomic::Ordering::SeqCst);
    store
        .cache_item_index()
        .expect_err("an unreadable record is still reported");
    assert_eq!(
        store
            .item_dir_files_read
            .load(std::sync::atomic::Ordering::SeqCst),
        1,
        "only the unreadable record is read again"
    );

    std::fs::remove_file(&bad).expect("remove the unreadable record");
    let items = store
        .list_items_for_turns_map(&["trn_2".to_string()])
        .expect("read a thread's items");
    assert_eq!(items["trn_2"].len(), 1);

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn auto_turns_do_not_reread_every_item_in_the_store() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    for index in 0..5 {
        manager.store.save_item(&sample_item(
            &format!("trn_{index}"),
            &format!("itm_{index}"),
            TurnItemLifecycleStatus::Completed,
        ))?;
    }
    manager.warm_item_index()?;
    manager.reset_whole_store_scan_file_reads();

    let (_, replay) = manager.reserve_auto_turn_operation(None, &thread, "trn_new", "fp")?;
    assert!(replay.is_none());
    assert_eq!(manager.store.load_turn("trn_new")?.thread_id, thread.id);
    let error = manager
        .reserve_auto_turn_operation(None, &thread, "trn_3", "fp")
        .expect_err("a turn id that already owns items is refused");
    assert!(error.to_string().contains("unrelated work"), "{error}");
    assert_eq!(manager.whole_store_scan_file_reads().1, 0);
    Ok(())
}

#[test]
fn turn_index_is_cached_and_reused_by_the_next_process() {
    let dir = test_runtime_dir();
    {
        let store = RuntimeThreadStore::open(dir.clone()).expect("open store");
        for index in 0..4 {
            let mut turn = sample_turn(
                &format!("thr_{}", index % 2),
                &format!("trn_{index}"),
                RuntimeTurnStatus::Completed,
            );
            turn.created_at = Utc::now() + chrono::Duration::seconds(index);
            store.save_turn(&turn).expect("save turn");
        }
        store.cache_turn_index().expect("cache turn index");
    }
    let store = RuntimeThreadStore::open(dir.clone()).expect("reopen store");
    store
        .turn_dir_files_read
        .store(0, std::sync::atomic::Ordering::SeqCst);
    let ids = store
        .turn_ids_for_thread("thr_0")
        .expect("read a thread's turns");
    assert_eq!(ids, vec!["trn_0".to_string(), "trn_2".to_string()]);
    assert_eq!(
        store
            .turn_dir_files_read
            .load(std::sync::atomic::Ordering::SeqCst),
        0,
        "the cached turn index is reused without re-reading turn records"
    );

    // A turn saved after the index is built joins it without a directory read.
    let cache = store.turn_index_path().expect("cache path");
    let original = std::fs::read(&cache).expect("read original index");
    let mut late = sample_turn("thr_0", "trn_late", RuntimeTurnStatus::Completed);
    late.created_at = Utc::now() + chrono::Duration::seconds(10);
    store.save_turn(&late).expect("save late turn");
    let ids = store
        .turn_ids_for_thread("thr_0")
        .expect("read a thread's turns");
    assert_eq!(
        ids,
        vec![
            "trn_0".to_string(),
            "trn_2".to_string(),
            "trn_late".to_string()
        ]
    );
    assert_eq!(
        store
            .turn_dir_files_read
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(
        std::fs::read(&cache).expect("read retained index"),
        original
    );
    store.cache_turn_index().expect("cache late turn");
    drop(store);

    let reopened = RuntimeThreadStore::open(dir.clone()).expect("reopen after late turn");
    assert_eq!(
        reopened.turn_ids_for_thread("thr_1").expect("other thread"),
        ["trn_1", "trn_3"]
    );
    assert_eq!(
        reopened
            .turn_dir_files_read
            .load(std::sync::atomic::Ordering::SeqCst),
        0,
        "opening the other thread must not reread the late turn"
    );
    assert_eq!(
        reopened.turn_ids_for_thread("thr_0").expect("late turn"),
        ids
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn legacy_preview_opens_only_its_turn_items() {
    let dir = test_runtime_dir();
    let store = RuntimeThreadStore::open(dir.clone()).expect("open store");
    let legacy_turn = "trn_legacy".to_string();
    let mut reply = sample_item(
        &legacy_turn,
        "itm_legacy_reply",
        TurnItemLifecycleStatus::Completed,
    );
    reply.kind = TurnItemKind::AgentMessage;
    reply.summary = "legacy reply".to_string();
    reply.detail = Some("legacy reply".to_string());
    store.save_item(&reply).expect("save legacy item");
    for index in 0..20 {
        store
            .save_item(&sample_item(
                &format!("trn_other_{index}"),
                &format!("itm_other_{index}"),
                TurnItemLifecycleStatus::Completed,
            ))
            .expect("save decoy item");
    }
    store.cache_item_index().expect("warm the item index");
    store
        .item_dir_files_read
        .store(0, std::sync::atomic::Ordering::SeqCst);
    let found = store
        .newest_message_text_by_turn(std::slice::from_ref(&legacy_turn))
        .expect("legacy preview");
    assert_eq!(
        found.get(&legacy_turn).map(String::as_str),
        Some("legacy reply")
    );
    assert_eq!(
        store
            .item_dir_files_read
            .load(std::sync::atomic::Ordering::SeqCst),
        0,
        "a legacy turn's preview must not read the store's other items"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn removing_a_turn_clears_it_from_the_turn_index() {
    let dir = test_runtime_dir();
    let store = RuntimeThreadStore::open(dir.clone()).expect("open store");
    store
        .save_turn(&sample_turn("thr_1", "trn_1", RuntimeTurnStatus::Completed))
        .expect("save turn");
    store.cache_turn_index().expect("cache turn index");
    store.remove_turn("trn_1").expect("remove turn");
    assert!(
        store
            .turn_ids_for_thread("thr_1")
            .expect("read turns")
            .is_empty()
    );
    assert!(
        !store.turn_index_path().expect("path").exists(),
        "the cached index must not name a removed turn"
    );
    drop(store);
    let store = RuntimeThreadStore::open(dir.clone()).expect("reopen store");
    assert!(
        store
            .turn_ids_for_thread("thr_1")
            .expect("read turns")
            .is_empty()
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_reused_turn_id_leaves_its_old_thread_bucket() {
    let dir = test_runtime_dir();
    let store = RuntimeThreadStore::open(dir.clone()).expect("open store");
    store
        .save_turn(&sample_turn(
            "thr_old",
            "trn_reused",
            RuntimeTurnStatus::Completed,
        ))
        .expect("save old turn");
    store.cache_turn_index().expect("cache turn index");
    store
        .save_turn(&sample_turn(
            "thr_new",
            "trn_reused",
            RuntimeTurnStatus::Completed,
        ))
        .expect("save reused turn");
    assert!(
        store
            .turn_ids_for_thread("thr_old")
            .expect("old turns")
            .is_empty()
    );
    assert_eq!(
        store.turn_ids_for_thread("thr_new").expect("new turns"),
        vec!["trn_reused".to_string()]
    );
    assert!(
        !store.turn_index_path().expect("path").exists(),
        "the cached index must not keep naming the old owner"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn opening_a_thread_reads_only_its_own_turn_files() {
    let dir = test_runtime_dir();
    let store = RuntimeThreadStore::open(dir.clone()).expect("open store");
    let base = Utc::now();
    for (index, (thread_id, turn_id)) in [
        ("thr_own", "trn_own_1"),
        ("thr_other", "trn_other_1"),
        ("thr_own", "trn_own_2"),
        ("thr_other", "trn_other_2"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut turn = sample_turn(thread_id, turn_id, RuntimeTurnStatus::Completed);
        turn.created_at = base + chrono::Duration::seconds(index as i64);
        store.save_turn(&turn).expect("save turn");
    }
    store.cache_turn_index().expect("cache turn index");

    store
        .turn_dir_files_read
        .store(0, std::sync::atomic::Ordering::SeqCst);
    let own = store
        .list_turns_for_thread("thr_own")
        .expect("list own turns");
    assert_eq!(
        own.iter().map(|turn| turn.id.as_str()).collect::<Vec<_>>(),
        ["trn_own_1", "trn_own_2"]
    );
    assert_eq!(
        store
            .turn_dir_files_read
            .load(std::sync::atomic::Ordering::SeqCst),
        0,
        "opening a thread must read no turn record from another thread"
    );

    // A turn written after the index was claimed joins its thread's listing.
    let mut late = sample_turn("thr_own", "trn_own_late", RuntimeTurnStatus::Queued);
    late.created_at = base + chrono::Duration::seconds(10);
    store.save_turn(&late).expect("save late turn");
    let own = store
        .list_turns_for_thread("thr_own")
        .expect("list own turns");
    assert_eq!(
        own.iter().map(|turn| turn.id.as_str()).collect::<Vec<_>>(),
        ["trn_own_1", "trn_own_2", "trn_own_late"]
    );
    let scanned = store
        .list_all_turns()
        .expect("list all turns")
        .into_iter()
        .filter(|turn| turn.thread_id == "thr_own")
        .map(|turn| turn.id)
        .collect::<Vec<_>>();
    assert_eq!(
        own.into_iter().map(|turn| turn.id).collect::<Vec<_>>(),
        scanned,
        "indexed listing keeps the whole-store scan's order"
    );

    store.remove_turn("trn_own_2").expect("remove turn");
    let own = store
        .list_turns_for_thread("thr_own")
        .expect("list own turns");
    assert_eq!(
        own.iter().map(|turn| turn.id.as_str()).collect::<Vec<_>>(),
        ["trn_own_1", "trn_own_late"]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reused_turn_id_saved_before_the_first_lookup_lists_under_its_new_thread() {
    let dir = test_runtime_dir();
    {
        let store = RuntimeThreadStore::open(dir.clone()).expect("open store");
        store
            .save_turn(&sample_turn(
                "thr_old",
                "trn_reused",
                RuntimeTurnStatus::Completed,
            ))
            .expect("save old turn");
        store.cache_turn_index().expect("cache turn index");
    }

    let check = |store: &RuntimeThreadStore| {
        let all = store.list_all_turns().expect("full scan");
        for thread in ["thr_old", "thr_new"] {
            let mut expected: Vec<String> = all
                .iter()
                .filter(|turn| turn.thread_id == thread)
                .map(|turn| turn.id.clone())
                .collect();
            expected.sort();
            let mut listed: Vec<String> = store
                .list_turns_for_thread(thread)
                .expect("list thread turns")
                .into_iter()
                .map(|turn| turn.id)
                .collect();
            listed.sort();
            assert_eq!(
                listed, expected,
                "thread listing for {thread} must agree with the full scan"
            );
        }
    };

    let store = RuntimeThreadStore::open(dir.clone()).expect("reopen store");
    store
        .save_turn(&sample_turn(
            "thr_new",
            "trn_reused",
            RuntimeTurnStatus::Completed,
        ))
        .expect("save reused turn before the first lookup");
    check(&store);
    assert!(
        store
            .list_turns_for_thread("thr_old")
            .expect("old turns")
            .is_empty(),
        "the reused turn must leave its old thread's listing"
    );
    assert_eq!(
        store
            .list_turns_for_thread("thr_new")
            .expect("new turns")
            .iter()
            .map(|turn| turn.id.as_str())
            .collect::<Vec<_>>(),
        ["trn_reused"],
        "the reused turn must appear under the thread that saved it"
    );
    drop(store);

    let store = RuntimeThreadStore::open(dir.clone()).expect("reopen again");
    check(&store);
    assert_eq!(
        store
            .list_turns_for_thread("thr_new")
            .expect("new turns")
            .iter()
            .map(|turn| turn.id.as_str())
            .collect::<Vec<_>>(),
        ["trn_reused"]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn turn_owner_changes_survive_a_writer_that_never_opens_the_index() -> Result<()> {
    for batch in [false, true] {
        let dir = test_runtime_dir();
        let mut turn = sample_turn("thr_old", "trn_moving", RuntimeTurnStatus::Completed);
        {
            let store = RuntimeThreadStore::open(dir.clone())?;
            store.save_turn(&turn)?;
            store.cache_turn_index()?;
        }
        {
            let writer = RuntimeThreadStore::open(dir.clone())?;
            writer.save_turn(&turn)?;
            assert!(writer.turn_index_path().expect("cache path").exists());
            turn.thread_id = "thr_new".to_owned();
            if batch {
                writer.save_turns_batch(&[&turn])?;
            } else {
                writer.save_turn(&turn)?;
            }
            assert!(writer.turn_index.read().pending.is_empty());
        }
        let reader = RuntimeThreadStore::open(dir.clone())?;
        assert!(reader.list_turns_for_thread("thr_old")?.is_empty());
        let turns = reader.list_turns_for_thread("thr_new")?;
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].id, "trn_moving");
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[test]
fn failed_turn_removal_keeps_the_live_index_entry() -> Result<()> {
    let dir = test_runtime_dir();
    let store = RuntimeThreadStore::open(dir.clone())?;
    let turn = sample_turn("thr_keep", "trn_keep", RuntimeTurnStatus::Completed);
    store.save_turn(&turn)?;
    store.cache_turn_index()?;
    let path = store.turn_path(&turn.id)?;
    let backup = path.with_extension("backup");
    std::fs::rename(&path, &backup)?;
    std::fs::create_dir(&path)?;
    assert!(store.remove_turn(&turn.id).is_err());
    std::fs::remove_dir(&path)?;
    std::fs::rename(&backup, &path)?;
    assert_eq!(store.turn_ids_for_thread(&turn.thread_id)?, [turn.id]);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn cache_snapshot_cannot_restore_a_previous_turn_owner() -> Result<()> {
    let dir = test_runtime_dir();
    let store = RuntimeThreadStore::open(dir.clone())?;
    let mut turn = sample_turn("thr_old", "trn_changed", RuntimeTurnStatus::Completed);
    store.save_turn(&turn)?;
    store.cache_turn_index()?;
    let path = store.turn_index_path().expect("cache");
    let snapshot: PersistedTurnIndex = serde_json::from_slice(&std::fs::read(&path)?)?;
    let revision = store.turn_index.read().revision;
    turn.thread_id = "thr_new".into();
    let writer = store.clone();
    std::thread::spawn(move || writer.save_turn(&turn))
        .join()
        .unwrap()?;
    store.write_persisted_turn_index(revision, snapshot.by_turn)?;
    assert!(!path.exists());
    let reopened = RuntimeThreadStore::open(dir.clone())?;
    assert_eq!(reopened.turn_ids_for_thread("thr_new")?, ["trn_changed"]);
    assert!(reopened.turn_ids_for_thread("thr_old")?.is_empty());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn first_turn_scan_reconciles_deletion_and_reuse_before_publication() -> Result<()> {
    let dir = test_runtime_dir();
    let store = RuntimeThreadStore::open(dir.clone())?;
    let mut removed = sample_turn("thr_old", "trn_deleted", RuntimeTurnStatus::Completed);
    let mut moved = sample_turn("thr_old", "trn_moved", RuntimeTurnStatus::Completed);
    store.save_turn(&removed)?;
    store.save_turn(&moved)?;
    let seed = store.turn_index_seed.lock();
    let mut by_turn = HashMap::new();
    let mut entries = Vec::new();
    for turn in [&removed, &moved] {
        entries.push(TurnIndexEntry {
            turn_id: turn.id.clone(),
            created_at: turn.created_at,
        });
        by_turn.insert(
            turn.id.clone(),
            PersistedTurnIndexEntry {
                thread_id: turn.thread_id.clone(),
                created_at: turn.created_at,
            },
        );
    }
    let writer = store.clone();
    std::thread::spawn(move || -> Result<()> {
        removed.thread_id = "thr_transient".into();
        writer.save_turn(&removed)?;
        writer.remove_turn(&removed.id)?;
        writer.remove_turn(&moved.id)?;
        moved.thread_id = "thr_new".into();
        writer.save_turn(&moved)
    })
    .join()
    .unwrap()?;
    store.publish_turn_scan(HashMap::from([("thr_old".into(), entries)]), by_turn, true);
    drop(seed);
    assert!(store.turn_ids_for_thread("thr_old")?.is_empty());
    assert!(store.turn_ids_for_thread("thr_transient")?.is_empty());
    assert_eq!(store.turn_ids_for_thread("thr_new")?, ["trn_moved"]);
    store.cache_turn_index()?;
    let reopened = RuntimeThreadStore::open(dir.clone())?;
    assert_eq!(reopened.turn_ids_for_thread("thr_new")?, ["trn_moved"]);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn simultaneous_store_handles_track_new_moved_and_removed_turns() -> Result<()> {
    let dir = test_runtime_dir();
    let reader = RuntimeThreadStore::open(dir.clone())?;
    let writer = RuntimeThreadStore::open(dir.clone())?;
    assert!(reader.list_turns_for_thread("thr_old")?.is_empty());
    let mut turn = sample_turn("thr_old", "trn_live", RuntimeTurnStatus::Completed);
    writer.save_turn(&turn)?;
    assert_eq!(reader.turn_ids_for_thread("thr_old")?, ["trn_live"]);
    reader.cache_turn_index()?;
    turn.thread_id = "thr_new".into();
    writer.save_turns_batch(&[&turn])?;
    assert!(reader.list_turns_for_thread("thr_old")?.is_empty());
    assert_eq!(reader.turn_ids_for_thread("thr_new")?, ["trn_live"]);
    reader.cache_turn_index()?;
    drop(reader);
    drop(writer);
    let reader = RuntimeThreadStore::open(dir.clone())?;
    assert_eq!(reader.turn_ids_for_thread("thr_new")?, ["trn_live"]);
    RuntimeThreadStore::open(dir.clone())?.remove_turn("trn_live")?;
    assert!(reader.list_turns_for_thread("thr_new")?.is_empty());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn first_store_open_through_an_aliased_parent_shares_the_turn_index() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let physical = dir.path().join("physical");
    std::fs::create_dir(&physical)?;
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&physical, &alias)?;
    let first = RuntimeThreadStore::open(alias.join("new"))?;
    let second = RuntimeThreadStore::open(physical.join("new"))?;
    assert!(Arc::ptr_eq(&first.turn_index, &second.turn_index));
    assert!(Arc::ptr_eq(&first.turn_mutation, &second.turn_mutation));
    Ok(())
}
