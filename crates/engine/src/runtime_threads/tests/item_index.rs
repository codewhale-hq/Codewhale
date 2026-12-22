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
        .err()
        .expect("a turn id that already owns items is refused");
    assert!(error.to_string().contains("unrelated work"), "{error}");
    assert_eq!(manager.whole_store_scan_file_reads().1, 0);
    Ok(())
}
