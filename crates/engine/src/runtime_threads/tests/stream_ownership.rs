use super::*;

#[test]
fn repeated_saves_skip_only_indexed_same_turn_owner_reads() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    let mut item = sample_item("turn_a", "item_a", TurnItemLifecycleStatus::InProgress);
    store.save_item(&item)?;
    store.cache_item_index()?;
    let cold = RuntimeThreadStore::open(dir.path().to_owned())?;
    OWNER_READS.set(0);
    cold.save_item(&item)?;
    assert_eq!(OWNER_READS.replace(0), 1);
    store.save_item(&item)?;
    assert_eq!(OWNER_READS.replace(0), 0);
    item.turn_id = "turn_b".into();
    store.save_items_batch(&[&item])?;
    assert_eq!(OWNER_READS.replace(0), 1);
    Ok(())
}

#[test]
fn removing_an_item_forgets_warm_and_pending_owners_before_reuse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = RuntimeThreadStore::open(dir.path().to_owned())?;
    let mut item = sample_item("turn_a", "item_a", TurnItemLifecycleStatus::InProgress);
    let turns = ["turn_a".to_string(), "turn_b".to_string()];
    let check = |store: &RuntimeThreadStore, owner: usize| -> Result<()> {
        let items = store.list_items_for_turns_map(&turns)?;
        assert_eq!(items.values().map(Vec::len).sum::<usize>(), 1);
        assert_eq!(items[&turns[owner]][0].turn_id, turns[owner]);
        Ok(())
    };
    store.save_item(&item)?;
    check(&store, 0)?;
    store.remove_item(&item.id)?;
    item.turn_id = turns[1].clone();
    store.save_item(&item)?;
    check(&store, 1)?;
    store.cache_item_index()?;
    item.turn_id = turns[0].clone();
    store.save_item(&item)?;
    check(&store, 0)?;
    check(&RuntimeThreadStore::open(dir.path().to_owned())?, 0)?;
    let reopened = RuntimeThreadStore::open(dir.path().to_owned())?;
    {
        let _seed = reopened.item_index_seed.lock();
        reopened.save_item(&item)?;
        reopened.remove_item(&item.id)?;
        item.turn_id = turns[1].clone();
        reopened.save_item(&item)?;
    }
    check(&reopened, 1)?;
    check(&RuntimeThreadStore::open(dir.path().to_owned())?, 1)?;
    Ok(())
}
