use super::*;
#[cfg(unix)]
use codewhale_util::files::TEST_SYNC_COUNT;

#[cfg(unix)]
#[test]
fn stream_batches_sync_only_the_replaced_files_their_parents_and_the_log() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    let mut item = sample_item("turn_a", "item_a", TurnItemLifecycleStatus::InProgress);
    item.kind = TurnItemKind::AgentMessage;
    TEST_SYNC_COUNT.set(0);
    let mut counts = Vec::new();
    for text in ["a", "ab"] {
        item.detail = Some(text.into());
        store.save_item(&item)?;
        let item_syncs = TEST_SYNC_COUNT.replace(0);
        store.append_event_transaction(
            "thr_a".into(),
            Some(item.turn_id.clone()),
            Some(item.id.clone()),
            "item.delta".into(),
            json!({"delta": &text[text.len() - 1..]}),
            EVENT_TRANSACTION_LOCK_TIMEOUT,
        )?;
        counts.push((item_syncs, TEST_SYNC_COUNT.replace(0)));
    }
    assert_eq!(counts, [(2, 3), (2, 3)]);
    std::fs::rename(&store.items_dir, dir.path().join("old_items"))?;
    store.save_item(&item)?;
    assert_eq!(TEST_SYNC_COUNT.replace(0), 3);
    item.status = TurnItemLifecycleStatus::Completed;
    store.save_item(&item)?;
    assert_eq!(TEST_SYNC_COUNT.replace(0), 2);
    Ok(())
}

#[cfg(unix)]
#[test]
fn writable_open_syncs_the_store_and_its_parent_even_on_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("runtime");
    TEST_SYNC_COUNT.set(0);
    RuntimeThreadStore::open(root.clone())?;
    let first = TEST_SYNC_COUNT.replace(0);
    RuntimeThreadStore::open(root.clone())?;
    let reopened = TEST_SYNC_COUNT.replace(0);
    RuntimeThreadStore::open_read_only(root)?;
    assert_eq!((first, reopened, TEST_SYNC_COUNT.replace(0)), (8, 2, 0));
    Ok(())
}
