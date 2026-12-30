use std::path::PathBuf;

use codewhale_engine::session_secret_scrub::{doctor_files, scrub_files};
use serde_json::{Value, json};

const TOKEN: &str = "sk-ant-oat01-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcdefghij";

fn session_with_tool_output(output: &str) -> Value {
    json!({
        "schema_version": 1,
        "metadata": {"id": "s1"},
        "messages": [
            {"role": "user", "content": [{"type": "text", "text": "show auth"}]},
            {"role": "user", "content": [{
                "type": "tool_result",
                "tool_use_id": "call-1",
                "content": output,
                "content_blocks": [{"type": "text", "text": output}]
            }]}
        ],
        "journal": {"entries": [{"message": {"role": "user", "content": [{
            "type": "tool_result", "tool_use_id": "call-1", "content": output
        }]}}]}
    })
}

#[cfg(unix)]
#[test]
fn unreadable_directory_keeps_partial_scan() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let blocked = root.join("blocked-session");
    std::fs::create_dir(&blocked).unwrap();
    let transcript = root.join("s1.json");
    std::fs::write(&transcript, session_with_tool_output(TOKEN).to_string()).unwrap();
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut unreadable = Vec::new();
    let files = codewhale_engine::session_secret_scrub::session_files(
        &root,
        &root.join("absent-runtime"),
        &mut unreadable,
    );
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(unreadable, vec![blocked]);
    assert_eq!(files, vec![transcript]);
    let mut report = scrub_files(&files, None, &[]).unwrap();
    report.unreadable = unreadable;
    assert_eq!(report.flagged_files.len(), 1);
    let summary = crate::doctor_stored_secrets_summary(&report, files.len());
    assert!(summary.contains("scan incomplete") && summary.contains("blocked-session"));
    assert!(!summary.contains('✓'));
}

#[test]
fn doctor_reserves_transcript_scan_budget() {
    // Already ordered newest-first: an active store has over 50 receipts,
    // all newer than the credential-bearing transcript and checkpoint.
    let mut files: Vec<PathBuf> = (0..60)
        .map(|i| PathBuf::from(format!("s1/runtime/items/{i}.json")))
        .collect();
    let tmp = tempfile::tempdir().unwrap();
    let transcript = tmp.path().join("s1.json");
    let checkpoint = tmp.path().join("checkpoints/s1.json");
    std::fs::create_dir_all(checkpoint.parent().unwrap()).unwrap();
    for path in [&transcript, &checkpoint] {
        std::fs::write(path, session_with_tool_output(TOKEN).to_string()).unwrap();
        files.push(path.clone());
    }
    let checked = doctor_files(files, crate::DOCTOR_SECRET_SCAN_FILES);
    assert_eq!(checked.len(), 52);
    assert!(checked.contains(&transcript) && checked.contains(&checkpoint));
    let report = scrub_files(&checked, None, &[]).unwrap();
    assert_eq!(report.flagged_files, vec![transcript, checkpoint]);
    let summary = crate::doctor_stored_secrets_summary(&report, 62);
    assert!(summary.contains("per category") && summary.contains("sessions/checkpoints"));
}

#[test]
fn doctor_journal_archives_summary_reports_counts_orphans_and_advisory() {
    let empty = codewhale_engine::session_manager::JournalArchiveInventory::default();
    assert!(crate::doctor_journal_archives_summary(&Ok(empty)).is_none());

    let healthy = codewhale_engine::session_manager::JournalArchiveInventory {
        archive_dir: PathBuf::from("/tmp/sessions/.journal-archive"),
        present: true,
        sessions: vec![codewhale_engine::session_manager::JournalArchiveRecord {
            session_id: "s1".to_string(),
            status: codewhale_engine::session_manager::JournalArchiveSessionStatus::Active,
            segment_count: 1,
            compressed_segments: 1,
            has_hot_tail: false,
            raw_bytes: 0,
            compressed_bytes: 2048,
            total_bytes: 2048,
            modified_at: None,
        }],
        total_bytes: 2048,
        raw_bytes: 0,
        compressed_bytes: 2048,
        compressed_segments: 1,
        orphaned_sessions: 0,
        orphaned_bytes: 0,
        unreadable: Vec::new(),
    };
    let healthy_text = crate::doctor_journal_archives_summary(&Ok(healthy)).unwrap();
    assert!(healthy_text.contains("✓ journal archives: 1 session(s)"));
    assert!(!healthy_text.contains("prune --orphans-only"));

    let orphaned = codewhale_engine::session_manager::JournalArchiveInventory {
        archive_dir: PathBuf::from("/tmp/sessions/.journal-archive"),
        present: true,
        sessions: vec![codewhale_engine::session_manager::JournalArchiveRecord {
            session_id: "orphan-1".to_string(),
            status: codewhale_engine::session_manager::JournalArchiveSessionStatus::Orphaned,
            segment_count: 1,
            compressed_segments: 0,
            has_hot_tail: true,
            raw_bytes: 4096,
            compressed_bytes: 0,
            total_bytes: 4096,
            modified_at: None,
        }],
        total_bytes: 4096,
        raw_bytes: 4096,
        compressed_bytes: 0,
        compressed_segments: 0,
        orphaned_sessions: 1,
        orphaned_bytes: 4096,
        unreadable: Vec::new(),
    };
    let orphaned_text = crate::doctor_journal_archives_summary(&Ok(orphaned)).unwrap();
    assert!(orphaned_text.contains("! journal archives: 1 session(s)"));
    assert!(orphaned_text.contains("1 orphaned"));
    assert!(orphaned_text.contains("codewhale sessions archive"));
    assert!(orphaned_text.contains("codewhale sessions archive compact --apply"));
    assert!(orphaned_text.contains("codewhale sessions archive prune --orphans-only --apply"));
}
