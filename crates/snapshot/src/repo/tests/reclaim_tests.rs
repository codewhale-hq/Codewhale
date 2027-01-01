use super::*;

fn has_object(repo: &SnapshotRepo, id: &str) -> bool {
    run_git(repo.git_dir(), repo.work_tree(), &["cat-file", "-e", id])
        .unwrap()
        .status
        .success()
}

fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(6_364_136_223_846_793_005) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

#[test]
fn tool_path_count_prune_leaves_the_gc_for_the_turn_end() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("a.txt");
    let mut since = None;
    let mut first = None;
    for n in 0..3 {
        std::fs::write(&file, format!("v{n}")).unwrap();
        let recorded = repo
            .record_snapshot(&format!("tool:{n}"), None, since.as_ref(), 2)
            .unwrap();
        first.get_or_insert(recorded.taken.id.clone());
        since = Some(recorded.taken.tree.clone());
        assert_eq!(recorded.pruned.unwrap(), usize::from(n == 2));
    }
    let dropped = first.unwrap();
    assert_eq!(repo.list(10).unwrap().len(), 2);
    assert!(
        has_object(&repo, dropped.as_str()),
        "the tool call's prune must not wait for gc"
    );

    assert!(repo.reclaim_pending().unwrap());
    assert!(!has_object(&repo, dropped.as_str()));
    assert!(!repo.reclaim_pending().unwrap(), "one gc per prune");
    let kept = repo.list(10).unwrap();
    assert_eq!(kept[0].label, "tool:2");
    repo.restore(&kept[1].id).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "v1");
}

#[test]
fn size_pressure_runs_a_deferred_gc_before_dropping_snapshots() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("blob.txt");
    for n in 0..4 {
        std::fs::write(&file, noise(n + 1, 256 * 1024)).unwrap();
        repo.record_snapshot(&format!("tool:{n}"), None, None, 2)
            .unwrap();
    }
    assert!(repo.reclaim_is_pending());
    let kept = repo.list(usize::MAX).unwrap().len();
    let size = repo.measure_store_size().unwrap();

    let removed = repo.prune_size_pressure(size - 1, 0).unwrap();

    assert_eq!(removed, 0, "the deferred gc alone brings the store under");
    assert_eq!(repo.list(usize::MAX).unwrap().len(), kept);
    assert!(!repo.reclaim_is_pending());
    assert!(repo.measure_store_size().unwrap() < size - 256 * 1024);
}

#[test]
fn a_failed_gc_waits_before_the_next_turn_retries_it() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    std::fs::write(repo.work_tree().join("a.txt"), "v").unwrap();
    repo.record_snapshot("tool:0", None, None, 2).unwrap();
    repo.defer_reclaim();
    let config = repo.git_dir().join("config");
    let healthy = std::fs::read(&config).unwrap();
    std::fs::write(&config, "[broken").unwrap();
    assert!(repo.reclaim_pending().unwrap());
    std::fs::write(&config, healthy).unwrap();

    assert!(repo.reclaim_is_pending());
    assert!(!repo.reclaim_pending().unwrap(), "the next turn waits");

    let failed = std::fs::File::options()
        .write(true)
        .open(repo.git_dir().join("codewhale-reclaim-failed"))
        .unwrap();
    failed
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    assert!(repo.reclaim_pending().unwrap());
    assert!(!repo.reclaim_is_pending());
    assert!(!repo.git_dir().join("codewhale-reclaim-failed").exists());
}
