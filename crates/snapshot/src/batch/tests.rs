use super::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn one_comparison_covers_every_kind_of_path() {
    let tmp = tempdir().unwrap();
    let workspace = tmp.path().join("workspace");
    let home = tmp.path().join("home");
    fs::create_dir_all(workspace.join("dir with space/ünï")).unwrap();
    fs::create_dir_all(&home).unwrap();
    let _guard = crate::repo::tests::scoped_home(&home);
    fs::write(
        workspace.join(".gitattributes"),
        "*.crlf text eol=crlf\n*.raw -text\n",
    )
    .unwrap();
    fs::write(workspace.join(".gitignore"), "ignored/\n*.log\n").unwrap();
    let names = [
        "-dash.txt",
        "[brackets].txt",
        "dir with space/ünï/file.crlf",
        "dir with space/file.raw",
        "deleted.txt",
        "same.txt",
        "#hash!.txt",
    ];
    for name in names {
        fs::write(workspace.join(name), "one\r\ntwo\n").unwrap();
    }
    let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
    let before = repo.snapshot("pre-turn:1").unwrap();
    for name in names {
        fs::write(workspace.join(name), format!("changed {name}\r\n")).unwrap();
    }
    fs::write(workspace.join("same.txt"), "one\r\ntwo\n").unwrap();
    fs::write(workspace.join("created.txt"), "new").unwrap();
    fs::remove_file(workspace.join("deleted.txt")).unwrap();
    let after = repo.snapshot("post-turn:1").unwrap();
    fs::write(workspace.join("[brackets].txt"), "edited later").unwrap();

    let expected = [
        ("-dash.txt", false, true),
        ("[brackets].txt", false, false),
        ("dir with space/ünï/file.crlf", false, true),
        ("dir with space/file.raw", false, true),
        ("deleted.txt", false, true),
        ("same.txt", true, true),
        ("#hash!.txt", false, true),
        ("created.txt", false, true),
        ("never.txt", true, true),
    ];
    let pairs: Vec<_> = expected
        .iter()
        .flat_map(|(name, _, _)| [(&before, Path::new(name)), (&after, Path::new(name))])
        .collect();
    let matches = repo.paths_match_snapshots(&pairs).unwrap();
    for ((name, before, after), found) in expected.iter().zip(matches.chunks(2)) {
        assert_eq!(found, [*before, *after], "{name}");
    }

    let candidates: Vec<PathBuf> = ["same.txt", "a.log", "ignored/x", "[brackets].txt", "new/y"]
        .map(PathBuf::from)
        .to_vec();
    let excluded: HashSet<PathBuf> = candidates
        .iter()
        .filter(|rel| repo.path_is_excluded(rel).unwrap())
        .cloned()
        .collect();
    assert_eq!(excluded.len(), 2);
    assert_eq!(repo.excluded_paths(&candidates).unwrap(), excluded);
    assert!(repo.excluded_paths(&[]).unwrap().is_empty());
    assert!(repo.paths_match_snapshots(&[]).unwrap().is_empty());
}

#[test]
fn a_file_that_replaced_a_directory_is_still_refused() {
    let tmp = tempdir().unwrap();
    let workspace = tmp.path().join("workspace");
    let home = tmp.path().join("home");
    fs::create_dir_all(workspace.join("node")).unwrap();
    fs::create_dir_all(&home).unwrap();
    let _guard = crate::repo::tests::scoped_home(&home);
    fs::write(workspace.join("node/leaf.txt"), "leaf").unwrap();
    let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
    let id = repo.snapshot("pre-turn:1").unwrap();
    for rels in [
        vec![Path::new("node")],
        vec![Path::new("node"), Path::new("node/leaf.txt")],
    ] {
        let pairs: Vec<_> = rels.into_iter().map(|rel| (&id, rel)).collect();
        let error = repo.snapshot_file_blobs(&pairs).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}

#[test]
fn restoring_many_files_does_not_start_git_once_per_file() {
    let tmp = tempdir().unwrap();
    let workspace = tmp.path().join("workspace");
    let home = tmp.path().join("home");
    let dir = format!("src/{}", "long-directory-name".repeat(5));
    fs::create_dir_all(workspace.join(&dir)).unwrap();
    fs::create_dir_all(&home).unwrap();
    let _guard = crate::repo::tests::scoped_home(&home);
    let rels: Vec<PathBuf> = (0..400)
        .map(|index| PathBuf::from(format!("{dir}/file-{index:04}.txt")))
        .collect();
    for rel in &rels {
        fs::write(workspace.join(rel), "before").unwrap();
    }
    let repo = SnapshotRepo::open_or_init(&workspace).unwrap();
    let before = repo.snapshot("pre-turn:1").unwrap();
    for rel in &rels {
        fs::write(workspace.join(rel), "after").unwrap();
    }
    let after = repo.snapshot("post-turn:1").unwrap();

    let started = GIT_BATCHES.with(std::cell::Cell::get);
    let pairs: Vec<_> = rels.iter().map(|rel| (&after, rel.as_path())).collect();
    assert_eq!(
        repo.paths_match_snapshots(&pairs).unwrap(),
        vec![true; rels.len()]
    );
    assert!(GIT_BATCHES.with(std::cell::Cell::get) - started <= 10);

    let restored = repo.restore_paths(&before, &rels).unwrap();
    assert_eq!(restored.len(), rels.len());
    for rel in &rels {
        assert_eq!(fs::read(workspace.join(rel)).unwrap(), b"before");
    }
}
