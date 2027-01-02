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

fn head_commit(repo: &SnapshotRepo) -> String {
    let out = run_git(repo.git_dir(), repo.work_tree(), &["rev-parse", "HEAD"]).unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn raw_commit_count(repo: &SnapshotRepo) -> usize {
    let out = run_git(
        repo.git_dir(),
        repo.work_tree(),
        &["rev-list", "--count", "HEAD"],
    )
    .unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

#[test]
fn first_cleanup_and_following_tool_call_do_not_rebuild_survivor_chain() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("a.txt");
    let mut since = None;
    let mut first_cleanup = None;
    for n in 0..6 {
        std::fs::write(&file, format!("v{n}")).unwrap();
        let recorded = repo
            .record_snapshot(&format!("tool:{n}"), None, since.as_ref(), 4)
            .unwrap();
        since = Some(recorded.taken.tree.clone());
        if n == 5 {
            assert_eq!(recorded.pruned.unwrap(), 2);
            first_cleanup = Some(recorded.taken);
        } else {
            assert_eq!(recorded.pruned.unwrap(), 0);
        }
    }
    let cleanup_taken = first_cleanup.unwrap();
    assert_eq!(
        head_commit(&repo),
        cleanup_taken.id.as_str(),
        "first cleanup must not rebuild HEAD synchronously"
    );
    assert_eq!(
        raw_commit_count(&repo),
        6,
        "dropped commits stay in git history until deferred rebuild runs"
    );
    assert!(repo.reclaim_is_pending());

    std::fs::write(&file, "v6").unwrap();
    let next_tool = repo
        .record_snapshot("tool:6", None, since.as_ref(), 4)
        .unwrap();
    assert_eq!(next_tool.pruned.unwrap(), 0);
    assert_eq!(head_commit(&repo), next_tool.taken.id.as_str());
    assert_eq!(raw_commit_count(&repo), 7);

    let fast_tool = repo
        .record_snapshot_on_tree("tool:7", None, &next_tool.taken.tree, 4)
        .unwrap();
    assert_eq!(fast_tool.pruned.unwrap(), 2);
    assert_eq!(head_commit(&repo), fast_tool.taken.id.as_str());
    assert_eq!(raw_commit_count(&repo), 8);
}

#[test]
fn survivors_are_listed_and_restorable_while_pruned_are_hidden_before_rebuild() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("a.txt");
    std::fs::write(&file, "v0").unwrap();
    let boundary = repo
        .record_snapshot("pre-turn:0", Some("sess-1"), None, 4)
        .unwrap();
    assert_eq!(boundary.pruned.unwrap(), 0);

    let mut since = Some(boundary.taken.tree.clone());
    for n in 1..=6 {
        std::fs::write(&file, format!("v{n}")).unwrap();
        let recorded = repo
            .record_snapshot(&format!("tool:{n}"), Some("sess-1"), since.as_ref(), 4)
            .unwrap();
        since = Some(recorded.taken.tree.clone());
        assert_eq!(recorded.pruned.unwrap(), if n == 6 { 2 } else { 0 });
    }

    assert_eq!(raw_commit_count(&repo), 7);
    let live = repo.list(usize::MAX).unwrap();
    let labels: Vec<&str> = live.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(
        labels,
        ["tool:6", "tool:5", "tool:4", "tool:3", "pre-turn:0"]
    );
    assert!(
        live.iter()
            .all(|s| s.session_id.as_deref() == Some("sess-1"))
    );

    let limited: Vec<String> = repo.list(3).unwrap().into_iter().map(|s| s.label).collect();
    assert_eq!(limited, ["tool:6", "tool:5", "tool:4"]);

    let pre_turn = live.last().unwrap().id.clone();
    repo.restore(&pre_turn).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "v0");

    let tool_3 = live[3].id.clone();
    repo.restore(&tool_3).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "v3");
}

#[test]
fn reclaim_pending_rebuilds_survivor_chain_and_reclaims_pruned_objects() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("a.txt");
    std::fs::write(&file, "v0").unwrap();
    let boundary = repo
        .record_snapshot("pre-turn:0", Some("sess-1"), None, 4)
        .unwrap();

    let mut dropped_ids = Vec::new();
    let mut since = Some(boundary.taken.tree.clone());
    for n in 1..=6 {
        std::fs::write(&file, format!("v{n}")).unwrap();
        let recorded = repo
            .record_snapshot(&format!("tool:{n}"), Some("sess-1"), since.as_ref(), 4)
            .unwrap();
        since = Some(recorded.taken.tree.clone());
        if n == 1 || n == 2 {
            dropped_ids.push(recorded.taken.id);
        }
    }

    let before_reclaim = repo.list(usize::MAX).unwrap();
    assert_eq!(before_reclaim.len(), 5);
    assert_eq!(raw_commit_count(&repo), 7);

    assert!(repo.reclaim_pending().unwrap());
    assert!(!repo.reclaim_is_pending());
    assert!(!repo.reclaim_pending().unwrap());
    assert_eq!(raw_commit_count(&repo), 5);
    for dropped in &dropped_ids {
        assert!(!has_object(&repo, dropped.as_str()));
    }

    let after_reclaim = repo.list(usize::MAX).unwrap();
    assert_eq!(after_reclaim.len(), before_reclaim.len());
    for (before, after) in before_reclaim.iter().zip(after_reclaim.iter()) {
        assert_eq!(before.label, after.label);
        assert_eq!(before.tree, after.tree);
        assert_eq!(before.session_id, after.session_id);
        assert_eq!(before.timestamp, after.timestamp);
    }

    repo.restore(&after_reclaim[4].id).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "v0");
}

#[test]
fn multiple_deferred_prunes_coalesce_and_preserve_newer_snapshots() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("a.txt");
    let mut dropped = Vec::new();
    for n in 0..9 {
        std::fs::write(&file, format!("v{n}")).unwrap();
        let recorded = repo
            .record_snapshot(&format!("tool:{n}"), None, None, 4)
            .unwrap();
        if n < 4 {
            dropped.push(recorded.taken.id);
        }
        let expected_pruned = if n == 5 || n == 7 { 2 } else { 0 };
        assert_eq!(recorded.pruned.unwrap(), expected_pruned);
    }

    assert_eq!(raw_commit_count(&repo), 9);
    let live_before: Vec<String> = repo
        .list(usize::MAX)
        .unwrap()
        .into_iter()
        .map(|s| s.label)
        .collect();
    assert_eq!(
        live_before,
        ["tool:8", "tool:7", "tool:6", "tool:5", "tool:4"]
    );

    assert!(repo.reclaim_pending().unwrap());
    assert_eq!(raw_commit_count(&repo), 5);
    for id in &dropped {
        assert!(!has_object(&repo, id.as_str()));
    }
    let live_after: Vec<String> = repo
        .list(usize::MAX)
        .unwrap()
        .into_iter()
        .map(|s| s.label)
        .collect();
    assert_eq!(live_after, live_before);
}

#[test]
fn concurrent_snapshots_reads_and_reclaim_never_lose_survivors() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("a.txt");
    let mut dropped_labels = std::collections::HashSet::new();
    for n in 0..6 {
        std::fs::write(&file, format!("seed-{n}")).unwrap();
        let recorded = repo
            .record_snapshot(&format!("tool:seed-{n}"), None, None, 4)
            .unwrap();
        if n < 2 {
            dropped_labels.insert(format!("tool:seed-{n}"));
        }
        assert_eq!(recorded.pruned.unwrap(), if n == 5 { 2 } else { 0 });
    }
    assert_eq!(raw_commit_count(&repo), 6);

    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let git_dir = repo.git_dir().to_path_buf();
    let work_tree = repo.work_tree().to_path_buf();

    let reader_git = git_dir.clone();
    let reader_work = work_tree.clone();
    let reader_done = std::sync::Arc::clone(&done);
    let reader_dropped = dropped_labels.clone();
    let reader = std::thread::spawn(move || {
        let reader_repo = SnapshotRepo {
            git_dir: reader_git,
            work_tree: reader_work,
        };
        while !reader_done.load(std::sync::atomic::Ordering::Relaxed) {
            if let Ok(list) = reader_repo.list(usize::MAX) {
                for snap in &list {
                    assert!(
                        !reader_dropped.contains(&snap.label),
                        "pruned snapshot {} must never reappear during concurrent reclaim",
                        snap.label
                    );
                }
            }
        }
    });

    let reclaimer_git = git_dir.clone();
    let reclaimer_work = work_tree.clone();
    let reclaimer = std::thread::spawn(move || {
        let reclaim_repo = SnapshotRepo {
            git_dir: reclaimer_git,
            work_tree: reclaimer_work,
        };
        reclaim_repo.reclaim_pending().unwrap()
    });

    let writer_git = git_dir;
    let writer_work = work_tree;
    let writer = std::thread::spawn(move || {
        let writer_repo = SnapshotRepo {
            git_dir: writer_git,
            work_tree: writer_work,
        };
        for i in 0..3 {
            std::fs::write(writer_repo.work_tree().join("b.txt"), format!("live-{i}")).unwrap();
            writer_repo
                .record_snapshot(&format!("tool:concurrent-{i}"), None, None, 20)
                .unwrap();
        }
    });

    let _ = reclaimer.join().unwrap();
    writer.join().unwrap();
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    reader.join().unwrap();

    let _ = repo.reclaim_pending().unwrap();
    assert!(!repo.repair_broken_head().unwrap());
    let final_list = repo.list(usize::MAX).unwrap();
    let final_labels: Vec<&str> = final_list.iter().map(|s| s.label.as_str()).collect();
    for expected in [
        "tool:concurrent-2",
        "tool:concurrent-1",
        "tool:concurrent-0",
        "tool:seed-5",
        "tool:seed-4",
        "tool:seed-3",
        "tool:seed-2",
    ] {
        assert!(
            final_labels.contains(&expected),
            "missing survivor {expected} in {final_labels:?}"
        );
    }
    for dropped in &dropped_labels {
        assert!(!final_labels.contains(&dropped.as_str()));
    }
    assert_eq!(raw_commit_count(&repo), final_list.len());
}

#[test]
fn reopening_repo_recovers_pending_rebuild_and_ignores_stale_journal_after_head_move() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let workspace = repo.work_tree().to_path_buf();
    let file = workspace.join("a.txt");
    let mut dropped = Vec::new();
    for n in 0..6 {
        std::fs::write(&file, format!("v{n}")).unwrap();
        let recorded = repo
            .record_snapshot(&format!("tool:{n}"), None, None, 4)
            .unwrap();
        if n < 2 {
            dropped.push(recorded.taken.id);
        }
    }
    let saved_journal = std::fs::read(repo.git_dir().join("codewhale-reclaim-pending")).unwrap();
    drop(repo);

    let reopened = SnapshotRepo::open_existing(&workspace).unwrap().unwrap();
    assert_eq!(raw_commit_count(&reopened), 6);
    assert_eq!(reopened.list(usize::MAX).unwrap().len(), 4);
    assert!(reopened.reclaim_pending().unwrap());
    assert_eq!(raw_commit_count(&reopened), 4);
    for id in &dropped {
        assert!(!has_object(&reopened, id.as_str()));
    }

    std::fs::write(
        reopened.git_dir().join("codewhale-reclaim-pending"),
        &saved_journal,
    )
    .unwrap();
    let after_crash = SnapshotRepo::open_existing(&workspace).unwrap().unwrap();
    let listed = after_crash.list(usize::MAX).unwrap();
    assert_eq!(listed.len(), 4);
    assert_eq!(listed[0].label, "tool:5");
    assert!(after_crash.reclaim_pending().unwrap());
    assert!(!after_crash.reclaim_is_pending());
    assert_eq!(after_crash.list(usize::MAX).unwrap().len(), 4);
    assert_eq!(raw_commit_count(&after_crash), 4);
}

#[test]
fn duplicate_same_second_commits_stay_visible_if_stale_journal_survives_crash() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("a.txt");
    std::fs::write(&file, "same").unwrap();
    for _ in 0..3 {
        repo.record_snapshot("tool:dup", None, None, 2).unwrap();
    }
    let saved_journal = std::fs::read(repo.git_dir().join("codewhale-reclaim-pending")).unwrap();
    assert!(!saved_journal.is_empty());
    assert!(repo.reclaim_pending().unwrap());
    assert_eq!(repo.list(usize::MAX).unwrap().len(), 2);

    std::fs::write(
        repo.git_dir().join("codewhale-reclaim-pending"),
        &saved_journal,
    )
    .unwrap();
    assert_eq!(repo.list(usize::MAX).unwrap().len(), 2);
    assert!(repo.reclaim_pending().unwrap());
    assert_eq!(repo.list(usize::MAX).unwrap().len(), 2);
}

#[test]
fn size_pressure_flushing_deferred_rebuild_reports_head_move_and_keeps_next_snapshot_valid() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("blob.txt");
    for n in 0..4 {
        std::fs::write(&file, noise(n + 1, 256 * 1024)).unwrap();
        repo.record_snapshot(&format!("tool:{n}"), None, None, 2)
            .unwrap();
    }
    assert_eq!(raw_commit_count(&repo), 4);
    assert!(repo.reclaim_is_pending());
    let head_before = head_commit(&repo);
    let size = repo.measure_store_size().unwrap();

    let (removed, head_moved) = repo.prune_size_pressure_inner(size - 1, 0).unwrap();
    assert_eq!(removed, 0);
    assert!(head_moved);
    assert_ne!(head_commit(&repo), head_before);
    assert_eq!(raw_commit_count(&repo), 2);
    assert!(!repo.reclaim_is_pending());

    std::fs::write(&file, "after-pressure").unwrap();
    let next = repo.snapshot("tool:after").unwrap();
    assert_eq!(head_commit(&repo), next.as_str());
    assert_eq!(repo.list(usize::MAX).unwrap().len(), 3);
}

#[test]
fn failed_deferred_rebuild_keeps_journal_and_retries_after_backoff() {
    let tmp = tempdir().unwrap();
    let (repo, _home) = make_repo(tmp.path());
    let file = repo.work_tree().join("a.txt");
    for n in 0..6 {
        std::fs::write(&file, format!("v{n}")).unwrap();
        repo.record_snapshot(&format!("tool:{n}"), None, None, 4)
            .unwrap();
    }
    assert_eq!(raw_commit_count(&repo), 6);

    let config = repo.git_dir().join("config");
    let healthy = std::fs::read(&config).unwrap();
    std::fs::write(&config, "[broken").unwrap();
    let _ = repo.reclaim_pending();
    std::fs::write(&config, healthy).unwrap();

    assert!(repo.reclaim_is_pending());
    assert_eq!(raw_commit_count(&repo), 6);
    assert_eq!(repo.list(usize::MAX).unwrap().len(), 4);
    assert!(!repo.reclaim_pending().unwrap());

    let failed = std::fs::File::options()
        .write(true)
        .open(repo.git_dir().join("codewhale-reclaim-failed"))
        .unwrap();
    failed
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    assert!(repo.reclaim_pending().unwrap());
    assert!(!repo.reclaim_is_pending());
    assert_eq!(raw_commit_count(&repo), 4);
    assert_eq!(repo.list(usize::MAX).unwrap().len(), 4);
}

#[test]
#[ignore = "opt-in timing benchmark for #8124"]
fn benchmark_first_cleanup_and_following_tool_call() {
    let file_count: usize = std::env::var("SNAPSHOT_BENCH_FILES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5_000);
    let runs: usize = std::env::var("SNAPSHOT_BENCH_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let mut cleanup_ms = Vec::new();
    let mut next_tool_ms = Vec::new();
    let mut median_normal_ms = Vec::new();
    let mut reclaim_ms = Vec::new();

    for run in 0..runs {
        let tmp = tempdir().unwrap();
        let (repo, _home) = make_repo(tmp.path());
        for dir_idx in 0..50 {
            std::fs::create_dir_all(repo.work_tree().join(format!("d{dir_idx:02}"))).unwrap();
        }
        for i in 0..file_count {
            let path = repo.work_tree().join(format!("d{:02}/f{i:05}.txt", i % 50));
            std::fs::write(path, format!("seed-{i}\n")).unwrap();
        }
        let target = repo.work_tree().join("d00/f00000.txt");
        let mut since = None;
        let mut normal_calls = Vec::new();
        let mut first_prune_call = None;
        let mut after_prune_call = None;
        let mut prune_seen = false;

        for n in 0..80 {
            std::fs::write(&target, format!("edit-{run}-{n}\n")).unwrap();
            let started = std::time::Instant::now();
            let recorded = repo
                .record_snapshot(
                    &format!("tool:{n}"),
                    None,
                    since.as_ref(),
                    crate::DEFAULT_MAX_SNAPSHOTS,
                )
                .unwrap();
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            since = Some(recorded.taken.tree);
            let pruned = recorded.pruned.unwrap();
            if pruned > 0 && first_prune_call.is_none() {
                first_prune_call = Some((n, pruned, elapsed));
                prune_seen = true;
            } else if prune_seen && after_prune_call.is_none() {
                after_prune_call = Some((n, elapsed));
            } else if n > 0 && !prune_seen {
                normal_calls.push(elapsed);
            }
        }
        let reclaim_started = std::time::Instant::now();
        let reclaimed = repo.reclaim_pending().unwrap();
        let reclaim_elapsed = reclaim_started.elapsed().as_secs_f64() * 1000.0;

        normal_calls.sort_by(|a, b| a.total_cmp(b));
        let med = normal_calls[normal_calls.len() / 2];
        let (prune_idx, pruned_count, prune_elapsed) = first_prune_call.unwrap();
        let (next_idx, next_elapsed) = after_prune_call.unwrap();
        eprintln!(
            "run={run} files={file_count} median_normal_ms={med:.1} first_cleanup_call={prune_idx} pruned={pruned_count} first_cleanup_ms={prune_elapsed:.1} next_tool_call={next_idx} next_tool_ms={next_elapsed:.1} reclaim_ran={reclaimed} reclaim_ms={reclaim_elapsed:.1}"
        );
        median_normal_ms.push(med);
        cleanup_ms.push(prune_elapsed);
        next_tool_ms.push(next_elapsed);
        reclaim_ms.push(reclaim_elapsed);
    }
    eprintln!(
        "SUMMARY files={file_count} runs={runs} median_normal_ms={median_normal_ms:?} first_cleanup_ms={cleanup_ms:?} next_tool_ms={next_tool_ms:?} reclaim_ms={reclaim_ms:?}"
    );
}
