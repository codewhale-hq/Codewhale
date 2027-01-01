use std::fs;

use codewhale_release::installs::{RECOVERY_MANIFEST, RecoveryBatch, recovery_folders, restore};

#[test]
fn recovery_size_counts_nested_folders() {
    let home = tempfile::tempdir().unwrap();
    let leftover = home.path().join(".codewhale-update-old");
    fs::create_dir_all(leftover.join("a/b")).unwrap();
    fs::write(leftover.join("top"), [0u8; 10]).unwrap();
    fs::write(leftover.join("a/mid"), [0u8; 20]).unwrap();
    fs::write(leftover.join("a/b/deep"), [0u8; 30]).unwrap();

    let mut batch = RecoveryBatch::open(home.path()).unwrap();
    let moved = batch.move_in(&leftover).unwrap();
    batch.finish();

    assert_eq!(moved.bytes, 60);
    let folders = recovery_folders(home.path());
    assert_eq!(folders[0].bytes(), 60);
}

#[test]
fn restore_refuses_an_unhashed_file_whose_size_changed() {
    let home = tempfile::tempdir().unwrap();
    let original = home.path().join("codewhale.bak");
    fs::write(&original, b"12345").unwrap();

    let mut batch = RecoveryBatch::open(home.path()).unwrap();
    let moved = batch.move_in(&original).unwrap();
    let dir = batch.dir.clone();
    batch.finish();

    let manifest = dir.join(RECOVERY_MANIFEST);
    let line = format!("{}\t{}\t-\t5\n", original.display(), moved.to.display());
    fs::write(&manifest, line).unwrap();
    fs::write(&moved.to, b"123456789").unwrap();

    let (_, report) = restore(home.path(), None).unwrap();
    assert!(report.restored.is_empty());
    assert_eq!(report.skipped.len(), 1);
    assert!(!original.exists());
    assert!(moved.to.exists());
}

#[test]
fn restore_refuses_hashed_record_swapped_for_symlink_or_directory() {
    let home = tempfile::tempdir().unwrap();
    let dir_target = home.path().join("outside");
    fs::create_dir(&dir_target).unwrap();

    for swap_dir in [false, true] {
        let original = home
            .path()
            .join(if swap_dir { "bin_dir" } else { "bin_link" });
        fs::write(&original, b"binary-bytes").unwrap();

        let mut batch = RecoveryBatch::open(home.path()).unwrap();
        let moved = batch.move_in(&original).unwrap();
        batch.finish();

        fs::remove_file(&moved.to).unwrap();
        if swap_dir {
            fs::create_dir(&moved.to).unwrap();
        } else {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&dir_target, &moved.to).unwrap();
            #[cfg(windows)]
            fs::create_dir(&moved.to).unwrap();
        }

        let (_, report) = restore(home.path(), None).unwrap();
        assert!(report.restored.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert!(!original.exists());
        assert!(fs::symlink_metadata(&moved.to).is_ok());

        let _ = fs::remove_dir_all(home.path().join("recovery"));
    }
}

fn private_install_dir() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    builder.prefix("codewhale-install-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().unwrap()
}

#[test]
fn command_restore_preserves_ownership_and_undo() {
    use codewhale_release::installs::{RECEIPT_COMMANDS, RECEIPT_FILE, sha256_hex};
    for (prior_receipt, same_bytes) in [(false, false), (true, false), (false, true)] {
        let home = private_install_dir();
        let dir = home.path();
        let old = b"previous command";
        let new = if same_bytes {
            old.as_slice()
        } else {
            b"new command"
        };
        let receipt = dir.join(RECEIPT_FILE);
        let claims = |bytes: &[u8]| {
            RECEIPT_COMMANDS
                .iter()
                .map(|name| format!("{}  {name}\n", sha256_hex(bytes)))
                .collect::<String>()
        };
        let mut batch = RecoveryBatch::open(dir).unwrap();
        let original = batch.stamp.clone();
        if prior_receipt {
            fs::write(&receipt, claims(old)).unwrap();
            batch.move_in(&receipt).unwrap();
        }
        for name in RECEIPT_COMMANDS {
            let command = dir.join(name);
            fs::write(&command, old).unwrap();
            batch.move_in(&command).unwrap();
            fs::write(&command, new).unwrap();
        }
        batch.finish();
        fs::write(&receipt, claims(new)).unwrap();
        let unrelated = dir.join("unrelated");
        fs::write(&unrelated, b"keep me").unwrap();
        let edited = dir.join(RECEIPT_COMMANDS[1]);
        fs::write(&edited, b"my replacement").unwrap();
        assert!(restore(dir, Some(&original)).is_err());
        assert_eq!(fs::read(&edited).unwrap(), b"my replacement");
        assert_eq!(fs::read_to_string(&receipt).unwrap(), claims(new));
        assert_eq!(recovery_folders(dir).len(), 1);
        fs::write(edited, new).unwrap();
        fs::write(&receipt, b"personal note").unwrap();
        assert!(restore(dir, Some(&original)).is_err());
        assert_eq!(fs::read(&receipt).unwrap(), b"personal note");
        fs::write(&receipt, claims(new)).unwrap();
        let backup = recovery_folders(dir)[0]
            .records
            .iter()
            .find(|entry| entry.original == dir.join(RECEIPT_COMMANDS[0]))
            .unwrap()
            .stored
            .clone();
        fs::write(&backup, b"changed backup").unwrap();
        if !same_bytes || prior_receipt {
            assert!(restore(dir, Some(&original)).is_err());
            assert_eq!(fs::read_to_string(&receipt).unwrap(), claims(new));
            assert_eq!(recovery_folders(dir).len(), 1);
        }
        fs::write(backup, old).unwrap();
        let (_, report) = restore(dir, Some(&original)).unwrap();
        assert!(report.skipped.is_empty());
        for name in RECEIPT_COMMANDS {
            assert_eq!(fs::read(dir.join(name)).unwrap(), old);
        }
        assert_eq!(receipt.exists(), prior_receipt || same_bytes);
        if receipt.exists() {
            assert_eq!(fs::read_to_string(&receipt).unwrap(), claims(old));
        }
        let undo = report.displaced.unwrap();
        let folders = recovery_folders(dir);
        let saved = folders.iter().find(|f| f.stamp == undo).unwrap();
        assert_eq!(
            saved.records.iter().any(|r| r.original == receipt),
            !same_bytes
        );
        let (_, undone) = restore(dir, Some(&undo)).unwrap();
        assert!(undone.skipped.is_empty());
        for name in RECEIPT_COMMANDS {
            assert_eq!(fs::read(dir.join(name)).unwrap(), new);
        }
        assert_eq!(fs::read_to_string(&receipt).unwrap(), claims(new));
        assert_eq!(fs::read(unrelated).unwrap(), b"keep me");
    }
}

#[test]
fn partial_restore_keeps_other_claims_and_only_undoes_its_own_replacement() {
    use codewhale_release::installs::{
        RECEIPT_COMMANDS, RECEIPT_FILE, parse_command_receipt, sha256_hex,
    };
    for backup_missing_sibling in [false, true] {
        let home = private_install_dir();
        let dir = home.path();
        let prior = dir.join(RECEIPT_COMMANDS[0]);
        let untouched = dir.join(RECEIPT_COMMANDS[1]);
        let receipt = dir.join(RECEIPT_FILE);
        let original_claims = [RECEIPT_COMMANDS[0], RECEIPT_COMMANDS[1]]
            .map(|name| format!("{}  {name}\n", sha256_hex(b"new")))
            .concat();
        fs::write(&prior, b"old").unwrap();
        let mut batch = RecoveryBatch::open(dir).unwrap();
        let stamp = batch.stamp.clone();
        if backup_missing_sibling {
            fs::write(&untouched, b"new").unwrap();
            batch.move_in(&untouched).unwrap();
        }
        batch.move_in(&prior).unwrap();
        batch.finish();
        fs::write(&prior, b"new").unwrap();
        if !backup_missing_sibling {
            fs::write(&untouched, b"new").unwrap();
        }
        fs::write(&receipt, &original_claims).unwrap();
        let (_, report) = restore(dir, Some(&stamp)).unwrap();
        assert!(report.skipped.is_empty());
        let retained = parse_command_receipt(&fs::read_to_string(&receipt).unwrap()).unwrap();
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[RECEIPT_COMMANDS[1]], sha256_hex(b"new"));
        assert_eq!(fs::read(&prior).unwrap(), b"old");
        assert_eq!(fs::read(&untouched).unwrap(), b"new");
        let undo = report.displaced.unwrap();
        fs::write(&prior, b"my changes").unwrap();
        assert!(restore(dir, Some(&undo)).is_err());
        assert_eq!(fs::read(&prior).unwrap(), b"my changes");
        assert_eq!(
            retained,
            parse_command_receipt(&fs::read_to_string(&receipt).unwrap()).unwrap()
        );
        fs::write(&prior, b"old").unwrap();
        let (_, report) = restore(dir, Some(&undo)).unwrap();
        assert!(report.skipped.is_empty());
        assert_eq!(fs::read(&prior).unwrap(), b"new");
        assert_eq!(fs::read(&untouched).unwrap(), b"new");
        assert_eq!(fs::read_to_string(&receipt).unwrap(), original_claims);
    }
}

#[cfg(unix)]
#[test]
fn prune_expired_preserves_manifest_when_record_metadata_fails() {
    use codewhale_release::installs::{RECOVERY_DIR, prune_expired};

    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join(RECOVERY_DIR).join("20200101-000000");
    fs::create_dir_all(&folder).unwrap();
    // A regular file where a parent dir is expected triggers ENOTDIR even under root.
    let blocker = folder.join("blocker");
    fs::write(&blocker, b"data").unwrap();
    let unreadable = blocker.join("child");
    let manifest = folder.join(RECOVERY_MANIFEST);
    let line = format!(
        "{}\t{}\t-\t4\n",
        home.path().join("orig").display(),
        unreadable.display()
    );
    fs::write(&manifest, line).unwrap();

    let pruned = prune_expired(home.path());
    assert!(pruned.is_empty(), "unreadable record must block pruning");
    assert!(
        manifest.exists(),
        "recovery manifest must survive a metadata read error"
    );
    assert!(blocker.exists());
}

#[test]
fn prune_expired_removes_folder_when_stored_file_is_already_absent() {
    use codewhale_release::installs::{RECOVERY_DIR, prune_expired};

    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join(RECOVERY_DIR).join("20200101-000000");
    fs::create_dir_all(&folder).unwrap();
    let missing = folder.join("gone");
    let manifest = folder.join(RECOVERY_MANIFEST);
    let line = format!(
        "{}\t{}\t-\t4\n",
        home.path().join("orig").display(),
        missing.display()
    );
    fs::write(&manifest, line).unwrap();

    let pruned = prune_expired(home.path());
    assert_eq!(pruned.len(), 1);
    assert!(!folder.exists());
}

#[test]
fn write_file_atomically_replaces_without_leaving_temp_files() {
    use codewhale_release::installs::write_file_atomically;

    let dir = tempfile::tempdir().unwrap();
    write_file_atomically(dir.path(), "payload", b"first", false).unwrap();
    assert_eq!(fs::read(dir.path().join("payload")).unwrap(), b"first");

    write_file_atomically(dir.path(), "payload", b"second", true).unwrap();
    assert_eq!(fs::read(dir.path().join("payload")).unwrap(), b"second");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.path().join("payload"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o755);
    }

    // Attempting to overwrite a directory must fail and clean up its temp file.
    fs::create_dir(dir.path().join("dir-target")).unwrap();
    assert!(write_file_atomically(dir.path(), "dir-target", b"x", false).is_err());

    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

#[test]
fn restore_and_prune_reject_traversal_self_manifest_and_volume_escape() {
    use codewhale_release::installs::{RECOVERY_DIR, prune_expired};

    let home = tempfile::tempdir().unwrap();
    let outside = home.path().join("outside.txt");
    fs::write(&outside, b"keep-me").unwrap();
    let volume_root = home.path().join("vol").join(".codewhale-recovery");
    let stamp = "20200101-000000";
    let volume_stamp = volume_root.join(stamp);
    fs::create_dir_all(&volume_stamp).unwrap();
    let volume_sibling = volume_root.join("sibling.txt");
    fs::write(&volume_sibling, b"keep-sibling").unwrap();
    let other_dir_file = volume_stamp.join("001-other-dir");
    fs::write(&other_dir_file, b"keep-me").unwrap();

    let folder = home.path().join(RECOVERY_DIR).join(stamp);
    fs::create_dir_all(&folder).unwrap();
    let manifest = folder.join(RECOVERY_MANIFEST);
    let target = home.path().join("restored-target");

    let cases = [
        folder.join("..").join("..").join("outside.txt"),
        folder.clone(),
        folder.join(RECOVERY_MANIFEST),
        folder.join("MANIFEST.TSV"),
        volume_stamp.join(".."),
        volume_stamp.join("..").join("sibling.txt"),
        other_dir_file.clone(),
    ];

    for bad_stored in cases {
        let line = format!("{}\t{}\t-\t7\n", target.display(), bad_stored.display());
        fs::write(&manifest, line).unwrap();

        let pruned = prune_expired(home.path());
        assert!(pruned.is_empty(), "pruned {}", bad_stored.display());
        assert!(outside.exists());
        assert!(volume_sibling.exists());
        assert!(other_dir_file.exists());
        assert!(volume_stamp.exists());
        assert!(manifest.exists());

        let (_, report) = restore(home.path(), Some(stamp)).unwrap();
        assert!(
            report.restored.is_empty(),
            "restored {}",
            bad_stored.display()
        );
        assert_eq!(report.skipped.len(), 1, "skipped {}", bad_stored.display());
        assert!(!target.exists());
        fs::create_dir_all(&folder).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn recovery_batch_open_refuses_symlinked_recovery_root() {
    use codewhale_release::installs::RECOVERY_DIR;
    use std::os::unix::fs::symlink;

    let home = tempfile::tempdir().unwrap();
    let target = home.path().join("external-archive");
    fs::create_dir_all(&target).unwrap();
    symlink(&target, home.path().join(RECOVERY_DIR)).unwrap();

    assert!(RecoveryBatch::open(home.path()).is_err());
}

#[test]
fn recovery_accepts_double_slash_home_prefix_from_shell_installer() {
    use codewhale_release::installs::RECOVERY_DIR;

    let home = tempfile::tempdir().unwrap();
    let stamp = "20200101-000000";
    let folder = home.path().join(RECOVERY_DIR).join(stamp);
    fs::create_dir_all(&folder).unwrap();
    let stored = folder.join("001-codewhale");
    fs::write(&stored, b"payload").unwrap();

    let doubled = format!(
        "{}//{RECOVERY_DIR}/{stamp}/001-codewhale",
        home.path().display()
    );
    let orig = home.path().join("restored-codewhale");
    fs::write(
        folder.join(RECOVERY_MANIFEST),
        format!("{}\t{doubled}\t-\t7\n", orig.display()),
    )
    .unwrap();

    let (_, report) = restore(home.path(), Some(stamp)).unwrap();
    assert_eq!(report.restored, vec![orig.clone()]);
    assert!(report.skipped.is_empty());
    assert_eq!(fs::read(&orig).unwrap(), b"payload");
}

#[cfg(unix)]
#[test]
fn restore_and_prune_reject_symlinked_intermediate_trailing_dot_and_volume_dirs() {
    use codewhale_release::installs::{RECOVERY_DIR, prune_expired};
    use std::os::unix::fs::symlink;

    let home = tempfile::tempdir().unwrap();
    let outside_dir = home.path().join("outside-dir");
    fs::create_dir_all(&outside_dir).unwrap();
    let victim = outside_dir.join("victim.txt");
    fs::write(&victim, b"secret").unwrap();

    let stamp = "20200101-000000";
    let folder = home.path().join(RECOVERY_DIR).join(stamp);
    fs::create_dir_all(&folder).unwrap();
    let link_inside = folder.join("escape");
    symlink(&outside_dir, &link_inside).unwrap();

    let vol_parent = home.path().join("vol");
    let vol_dir = vol_parent.join(".codewhale-recovery");
    fs::create_dir_all(&vol_dir).unwrap();
    let vol_stamp_link = vol_dir.join(stamp);
    symlink(&outside_dir, &vol_stamp_link).unwrap();

    let vol2_parent = home.path().join("vol2");
    fs::create_dir_all(&vol2_parent).unwrap();
    let vol2_target = home.path().join("vol2-real");
    fs::create_dir_all(vol2_target.join(stamp)).unwrap();
    let vol2_victim = vol2_target.join(stamp).join("victim2.txt");
    fs::write(&vol2_victim, b"secret").unwrap();
    symlink(&vol2_target, vol2_parent.join(".codewhale-recovery")).unwrap();

    let manifest = folder.join(RECOVERY_MANIFEST);

    for (orig, bad_stored) in [
        (
            home.path().join("restored-1"),
            link_inside.join("victim.txt"),
        ),
        (home.path().join("restored-2"), link_inside.join(".")),
        (
            vol_parent.join("restored-3"),
            vol_stamp_link.join("victim.txt"),
        ),
        (
            vol2_parent.join("restored-4"),
            vol2_parent
                .join(".codewhale-recovery")
                .join(stamp)
                .join("victim2.txt"),
        ),
    ] {
        let line = format!("{}\t{}\t-\t6\n", orig.display(), bad_stored.display());
        fs::write(&manifest, line).unwrap();

        let (_, report) = restore(home.path(), Some(stamp)).unwrap();
        assert!(
            report.restored.is_empty(),
            "restored {}",
            bad_stored.display()
        );
        assert_eq!(report.skipped.len(), 1);
        assert!(!orig.exists());

        let pruned = prune_expired(home.path());
        assert!(pruned.is_empty(), "pruned {}", bad_stored.display());
        assert!(victim.exists());
        assert!(vol2_victim.exists());
        assert!(manifest.exists());
    }
}

#[test]
fn valid_volume_recovery_record_can_restore_and_prune() {
    use codewhale_release::installs::{RECOVERY_DIR, prune_expired};

    let home = tempfile::tempdir().unwrap();
    let stamp = "20200101-000000";
    let folder = home.path().join(RECOVERY_DIR).join(stamp);
    fs::create_dir_all(&folder).unwrap();

    let volume_stamp = home
        .path()
        .join("other-vol")
        .join(".codewhale-recovery")
        .join(stamp);
    fs::create_dir_all(&volume_stamp).unwrap();
    let stored_restore = volume_stamp.join("001-restore-me");
    fs::write(&stored_restore, b"payload").unwrap();

    let manifest = folder.join(RECOVERY_MANIFEST);
    let orig_restore = home.path().join("other-vol").join("restore-me");
    fs::write(
        &manifest,
        format!(
            "{}\t{}\t-\t7\n",
            orig_restore.display(),
            stored_restore.display()
        ),
    )
    .unwrap();

    let (_, report) = restore(home.path(), Some(stamp)).unwrap();
    assert_eq!(report.restored, vec![orig_restore.clone()]);
    assert!(report.skipped.is_empty());
    assert_eq!(fs::read(&orig_restore).unwrap(), b"payload");

    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(&volume_stamp).unwrap();
    let stored_prune = volume_stamp.join("001-prune-me");
    fs::write(&stored_prune, b"payload").unwrap();
    let orig_prune = home.path().join("other-vol").join("prune-me");
    fs::write(
        &manifest,
        format!(
            "{}\t{}\t-\t7\n",
            orig_prune.display(),
            stored_prune.display()
        ),
    )
    .unwrap();

    let pruned = prune_expired(home.path());
    assert_eq!(pruned.len(), 1);
    assert!(!stored_prune.exists());
    assert!(!volume_stamp.exists());
    assert!(!folder.exists());
}

#[cfg(unix)]
#[test]
fn recovery_round_trips_literal_backslash_suffixes() {
    for name in ["saved\\", "saved\\."] {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join(name);
        fs::write(&file, b"original").unwrap();
        let mut batch = RecoveryBatch::open(home.path()).unwrap();
        batch.move_in(&file).unwrap();
        batch.finish();
        assert!(!file.exists());
        let (_, report) = restore(home.path(), None).unwrap();
        assert_eq!(report.restored, vec![file.clone()]);
        assert_eq!(fs::read(file).unwrap(), b"original");
    }
}
