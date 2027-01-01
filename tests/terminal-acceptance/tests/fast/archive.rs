use std::path::PathBuf;

use crate::support::*;

fn export(sandbox: &Sandbox, id: &str, name: &str, extra: &[&str]) -> (PathBuf, Output) {
    let path = sandbox.sealed.home().join(name);
    let mut args = vec!["sessions", "export", id, "-o", path.to_str().expect("path")];
    args.extend_from_slice(extra);
    let output = sandbox.cli(&args);
    (path, output)
}

#[test]
fn the_lowest_and_highest_compression_both_export() {
    let sandbox = Sandbox::trusted();
    let id = sandbox.exec_session("fixture:answer exported");
    for level in ["0", "9"] {
        let (path, output) = export(
            &sandbox,
            &id,
            &format!("level-{level}.tar.xz"),
            &["--compression", level],
        );
        assert_eq!(output.code, Some(0), "{level}\n{}", output.dump());
        let bytes = std::fs::read(&path).expect("archive");
        assert!(
            bytes.starts_with(b"\xfd7zXZ\0"),
            "{level} is not an xz file"
        );
    }
}

#[test]
fn an_invalid_compression_level_is_rejected() {
    let sandbox = Sandbox::trusted();
    let id = sandbox.exec_session("fixture:answer exported");
    for level in ["10", "fast"] {
        let (path, output) = export(&sandbox, &id, "bad.tar.xz", &["--compression", level]);
        assert_ne!(output.code, Some(0), "{level}\n{}", output.dump());
        assert!(!path.exists(), "{level} left an archive behind");
    }
}

#[test]
fn an_existing_archive_is_never_overwritten_by_accident() {
    let sandbox = Sandbox::trusted();
    let id = sandbox.exec_session("fixture:answer exported");
    let (path, first) = export(&sandbox, &id, "kept.tar.xz", &[]);
    assert_eq!(first.code, Some(0), "{}", first.dump());
    let before = std::fs::read(&path).expect("archive");
    let (_, second) = export(&sandbox, &id, "kept.tar.xz", &["--compression", "0"]);
    assert_ne!(second.code, Some(0), "{}", second.dump());
    assert_eq!(before, std::fs::read(&path).expect("archive"));
    let (_, forced) = export(&sandbox, &id, "kept.tar.xz", &["--force"]);
    assert_eq!(forced.code, Some(0), "{}", forced.dump());
}

#[test]
fn a_receipt_is_found_by_a_short_session_id() {
    let sandbox = Sandbox::trusted();
    let id = sandbox.exec_session("fixture:write receipt-proof.txt");
    assert!(sandbox.workspace().join("receipt-proof.txt").exists());
    let output = sandbox.cli(&["receipts", &id[..8]]);
    assert_eq!(output.code, Some(0), "{}", output.dump());
    assert!(
        output.stdout.contains(&id[..8]) && output.stdout.contains("receipt-proof.txt"),
        "{}",
        output.dump()
    );
}

fn seeded_archive() -> (Sandbox, String, PathBuf) {
    let source = Sandbox::trusted();
    let id = source.exec_session("fixture:write imported-proof.txt");
    let again = source.cli(&[
        "exec",
        "--auto",
        "--resume",
        &id,
        "fixture:answer remembered",
    ]);
    assert_eq!(again.code, Some(0), "{}", again.dump());
    let (archive, output) = export(&source, &id, "round-trip.tar.xz", &[]);
    assert_eq!(output.code, Some(0), "{}", output.dump());
    (source, id, archive)
}

fn conversation(sandbox: &Sandbox) -> serde_json::Value {
    let saved = sandbox.saved_sessions();
    assert_eq!(saved.len(), 1, "{saved:?}");
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&saved[0]).expect("session")).expect("session JSON");
    value["messages"].clone()
}

#[test]
fn an_exported_session_imports_into_another_home() {
    let (source, id, archive) = seeded_archive();
    let archive = archive.to_str().expect("path");
    let target = Sandbox::trusted();

    let restored = target.cli(&["sessions", "import", archive]);
    assert_eq!(restored.code, Some(0), "{}", restored.dump());
    assert!(restored.all().contains(&id[..8]), "{}", restored.dump());
    assert_eq!(target.only_session_id(), id);
    assert_eq!(conversation(&source), conversation(&target));

    let again = target.cli(&["sessions", "import", archive]);
    assert_eq!(target.only_session_id(), id, "{}", again.dump());

    let resumed = target.cli(&[
        "exec",
        "--auto",
        "--resume",
        &id,
        "fixture:answer continued",
    ]);
    assert_eq!(resumed.code, Some(0), "{}", resumed.dump());
    let sent = target
        .provider
        .turns()
        .last()
        .expect("a resumed turn")
        .to_string();
    assert!(
        sent.contains("fixture answer remembered") && sent.contains("imported-proof.txt"),
        "the resumed turn lost the imported history"
    );
}

#[test]
fn a_damaged_archive_imports_nothing() {
    let (_source, _, archive) = seeded_archive();
    let target = Sandbox::trusted();
    let mut bytes = std::fs::read(&archive).expect("archive");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    let damaged = target.sealed.home().join("damaged.tar.xz");
    std::fs::write(&damaged, bytes).expect("damaged archive");
    let output = target.cli(&["sessions", "import", damaged.to_str().expect("path")]);
    assert_ne!(output.code, Some(0), "{}", output.dump());
    assert!(
        !output.stderr.contains("unrecognized subcommand"),
        "sessions import does not exist"
    );
    assert!(target.saved_sessions().is_empty());
}
