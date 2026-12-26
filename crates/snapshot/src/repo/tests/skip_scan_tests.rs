use super::*;
use std::sync::atomic::Ordering;

#[test]
fn skip_scan_snapshot_creates_labelled_commit_on_known_tree() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    std::fs::write(repo.work_tree().join("f.txt"), b"v0").unwrap();
    let first = repo.snapshot("pre-turn:1").unwrap();
    let tree = repo.list(10).unwrap()[0].tree.clone();
    let before = crate::work_tree_scans();
    let second = repo
        .record_snapshot_on_tree("tool:1", None, &tree, 1000)
        .unwrap();
    assert_eq!(
        crate::work_tree_scans() - before,
        0,
        "the skip path records the known tree without scanning the workspace"
    );
    assert_ne!(second.taken.id.as_str(), first.as_str());
    assert_eq!(second.taken.tree.as_str(), tree.as_str());
    assert!(matches!(second.changed, Some(Ok(paths)) if paths.is_empty()));
    let snapshots = repo.list(10).unwrap();
    assert_eq!(snapshots[0].label, "tool:1");
    assert_eq!(snapshots[0].tree.as_str(), tree.as_str());
    repo.restore(&first).unwrap();
}

#[test]
fn skip_scan_refuses_when_another_writer_moved_head_tree() {
    let tmp = tempdir().unwrap();
    let (first, _home) = make_repo(tmp.path());
    let workspace = first.work_tree().to_path_buf();
    std::fs::write(workspace.join("f.txt"), b"v0").unwrap();
    first.snapshot("pre-turn:1").unwrap();
    let known_tree = first.list(10).unwrap()[0].tree.clone();
    let second = SnapshotRepo::open_existing(&workspace).unwrap().unwrap();
    std::fs::write(workspace.join("other.txt"), b"from session A").unwrap();
    let moved = second.snapshot("tool:session-a").unwrap();
    assert_eq!(second.list(10).unwrap()[0].id.as_str(), moved.as_str());

    let error = first
        .record_snapshot_on_tree("tool:2", None, &known_tree, 1000)
        .expect_err("the skip path must refuse a stale known tree");
    assert!(error.to_string().contains("does not match the known tree"));
    assert_eq!(second.list(10).unwrap()[0].id.as_str(), moved.as_str());

    let scans_before = crate::work_tree_scans();
    let recovered = first
        .record_snapshot("tool:2", None, Some(&known_tree), 1000)
        .unwrap();
    assert_eq!(crate::work_tree_scans() - scans_before, 1);
    assert!(workspace.join("other.txt").exists());
    assert_ne!(recovered.taken.id.as_str(), moved.as_str());
}

#[test]
fn prune_still_runs_when_store_is_over_cap() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    for label in ["pre-turn:1", "tool:a", "tool:b", "tool:c"] {
        std::fs::write(repo.work_tree().join("f.txt"), label).unwrap();
        repo.snapshot(label).unwrap();
    }
    let before = repo.list(10).unwrap().len();
    assert_eq!(before, 4);
    let removed = repo.prune_size_pressure(0, 0).expect("prune_size_pressure");
    assert!(removed > 0, "a zero cap must prune the side repo");
    assert!(repo.list(10).unwrap().len() < before);
}

#[test]
fn measurement_error_does_not_abort_the_snapshot() {
    crate::repo::size_state::FAIL_MEASUREMENT.store(false, Ordering::SeqCst);
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let workspace = repo.work_tree().to_path_buf();
    std::fs::write(workspace.join("f.txt"), b"v0").unwrap();
    repo.snapshot("pre-turn:1").unwrap();
    let known_tree = repo.list(10).unwrap()[0].tree.clone();

    crate::repo::size_state::FAIL_MEASUREMENT.store(true, Ordering::SeqCst);
    let recorded = repo
        .snapshot("post-tool:1")
        .expect("a measurement error must not abort the full snapshot");
    assert_eq!(repo.list(10).unwrap()[0].id.as_str(), recorded.as_str());

    let skip_recorded = repo
        .record_snapshot_on_tree("tool:2", None, &known_tree, 1000)
        .expect("the skip path must also survive a measurement error");
    assert_eq!(skip_recorded.taken.tree, known_tree);
    let tree = repo.list(10).unwrap()[0].tree.clone();
    let skip_recorded = repo
        .record_snapshot_on_tree("tool:3", None, &tree, 1000)
        .expect("the skip path must survive a measurement error");
    assert_eq!(skip_recorded.taken.tree, tree);

    crate::repo::size_state::FAIL_MEASUREMENT.store(false, Ordering::SeqCst);
    assert!(repo.snapshot("post-tool:3").is_ok());
}
