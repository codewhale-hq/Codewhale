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
