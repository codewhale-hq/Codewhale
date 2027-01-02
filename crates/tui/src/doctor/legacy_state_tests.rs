use std::path::{Path, PathBuf};

use super::legacy_state::*;
use crate::{
    doctor_stored_secrets_summary, run_sessions_scrub_secrets, session_manager,
    session_secret_scrub,
};
use std::env;
use std::ffi::OsString;
use std::fs;
use tempfile::TempDir;

#[test]
fn doctor_reports_unreadable_files_without_clean_marker() {
    let tmp = TempDir::new().unwrap();
    let broken = tmp.path().join("broken.json");
    fs::write(&broken, "{\"access_token\": unfinished").unwrap();
    let mut report =
        session_secret_scrub::scrub_files(std::slice::from_ref(&broken), None, &[]).unwrap();
    let summary = doctor_stored_secrets_summary(&report, 1);
    assert!(summary.contains("scan incomplete") && summary.contains("broken.json"));
    assert!(!summary.contains('✓') && !summary.contains("no credentials found"));
    report.flagged_files.push(tmp.path().join("dirty.json"));
    let summary = doctor_stored_secrets_summary(&report, 2);
    assert!(summary.contains("hold credentials") && summary.contains("scan incomplete"));
}

#[tokio::test(flavor = "current_thread")]
async fn scrub_does_not_block_tokio_worker() {
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    let _env = lock_test_env();
    let tmp = TempDir::new().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", tmp.path());
    let _runtime = EnvVarGuard::set("CODEWHALE_RUNTIME_DIR", tmp.path().join("runtime"));
    let manager = session_manager::SessionManager::default_location().unwrap();
    fs::write(manager.sessions_dir().join("dirty.json"), serde_json::json!({"type":"tool_result", "content":"sk-ant-oat01-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcdefghij"}).to_string()).unwrap();
    let (locked_tx, locked_rx) = mpsc::channel();
    let progressed = Arc::new(AtomicBool::new(false));
    let progress_for_lock = progressed.clone();
    let holder = std::thread::spawn(move || {
        manager
            .with_session_file_lock("dirty", || {
                locked_tx.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(250));
                Ok(progress_for_lock.load(Ordering::SeqCst))
            })
            .unwrap()
            .unwrap()
    });
    locked_rx.recv().unwrap();
    let tick = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        progressed.store(true, Ordering::SeqCst);
    });
    run_sessions_scrub_secrets(true, None, None).await.unwrap();
    assert!(
        holder.join().unwrap(),
        "the timer must run while the scrub waits on the file lock"
    );
    tick.await.unwrap();
}

struct EnvVarRestore {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarRestore {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = env::var_os(key);
        unsafe {
            env::set_var(key, value);
        }
        Self { key, previous }
    }
}

impl Drop for EnvVarRestore {
    fn drop(&mut self) {
        unsafe {
            match &self.previous {
                Some(value) => env::set_var(self.key, value),
                None => env::remove_var(self.key),
            }
        }
    }
}

fn roots(tmp: &TempDir) -> (PathBuf, PathBuf) {
    (tmp.path().join(".codewhale"), tmp.path().join(".deepseek"))
}

fn entry<'a>(report: &'a [DoctorLegacyStateEntry], name: &str) -> &'a DoctorLegacyStateEntry {
    report
        .iter()
        .find(|entry| entry.name == name)
        .expect("legacy state entry should exist")
}

#[test]
fn doctor_legacy_state_report_marks_unmigrated_legacy_entries() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    fs::create_dir_all(legacy_root.join("sessions")).expect("legacy sessions");
    fs::create_dir_all(legacy_root.join("tasks")).expect("legacy tasks");
    fs::create_dir_all(&primary_root).expect("primary root");
    fs::write(legacy_root.join("config.toml"), "api_key = 'old'").expect("legacy config");

    let report = doctor_legacy_state_report(&primary_root, &legacy_root);
    let session_recovery = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(
        entry(&report, "sessions").status,
        DoctorLegacyStateStatus::LegacyOnly
    );
    assert_eq!(
        entry(&report, "config.toml").status,
        DoctorLegacyStateStatus::LegacyOnly
    );
    assert_eq!(
        entry(&report, "skills").status,
        DoctorLegacyStateStatus::Absent
    );

    let json = doctor_legacy_state_json(&primary_root, &legacy_root, &report, &session_recovery);
    assert_eq!(json["needs_attention"], true);
    assert_eq!(json["legacy_only_count"], 3);
    assert_eq!(json["dual_present_count"], 0);
}

#[test]
fn doctor_legacy_state_report_marks_dual_present_entries() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    fs::create_dir_all(primary_root.join("sessions")).expect("primary sessions");
    fs::create_dir_all(legacy_root.join("sessions")).expect("legacy sessions");
    fs::write(primary_root.join("mcp.json"), "{}").expect("primary mcp");
    fs::write(legacy_root.join("mcp.json"), "{}").expect("legacy mcp");

    let report = doctor_legacy_state_report(&primary_root, &legacy_root);
    let session_recovery = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(
        entry(&report, "sessions").status,
        DoctorLegacyStateStatus::Both
    );
    assert_eq!(
        entry(&report, "mcp.json").status,
        DoctorLegacyStateStatus::Both
    );

    let json = doctor_legacy_state_json(&primary_root, &legacy_root, &report, &session_recovery);
    assert_eq!(json["needs_attention"], true);
    assert_eq!(json["legacy_only_count"], 0);
    assert_eq!(json["dual_present_count"], 2);
}

#[test]
fn doctor_legacy_state_report_is_clear_when_only_primary_exists() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    fs::create_dir_all(primary_root.join("sessions")).expect("primary sessions");
    fs::write(primary_root.join("settings.toml"), "default_mode = 'ask'")
        .expect("primary settings");

    let report = doctor_legacy_state_report(&primary_root, &legacy_root);
    let session_recovery = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(
        entry(&report, "sessions").status,
        DoctorLegacyStateStatus::PrimaryOnly
    );
    assert!(!report.iter().any(legacy_state_needs_attention));

    let json = doctor_legacy_state_json(&primary_root, &legacy_root, &report, &session_recovery);
    assert_eq!(json["needs_attention"], false);
    assert_eq!(json["legacy_only_count"], 0);
    assert_eq!(json["dual_present_count"], 0);
}

#[test]
fn doctor_legacy_state_report_is_clear_when_neither_root_exists() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);

    let report = doctor_legacy_state_report(&primary_root, &legacy_root);
    let session_recovery = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert!(
        report
            .iter()
            .all(|entry| entry.status == DoctorLegacyStateStatus::Absent)
    );
    assert!(!report.iter().any(legacy_state_needs_attention));

    let json = doctor_legacy_state_json(&primary_root, &legacy_root, &report, &session_recovery);
    assert_eq!(json["needs_attention"], false);
    assert_eq!(json["legacy_only_count"], 0);
    assert_eq!(json["dual_present_count"], 0);
}

#[test]
fn doctor_reports_incomplete_session_migration_without_mutating_files() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    let primary_sessions = primary_root.join("sessions");
    let legacy_sessions = legacy_root.join("sessions");
    fs::create_dir_all(&primary_sessions).expect("primary sessions");
    fs::create_dir_all(legacy_sessions.join("checkpoints")).expect("legacy checkpoints");
    fs::write(primary_sessions.join("already-there.json"), b"primary").expect("primary session");
    fs::write(legacy_sessions.join("already-there.json"), b"legacy")
        .expect("legacy matching session");
    fs::write(
        legacy_sessions.join("recover-me.json"),
        b"not parsed by doctor",
    )
    .expect("legacy recoverable session");
    fs::write(
        legacy_sessions.join("checkpoints").join("latest.json"),
        b"checkpoint not inspected",
    )
    .expect("legacy checkpoint");

    let legacy_before = fs::read(legacy_sessions.join("recover-me.json"))
        .expect("read legacy fixture before diagnostic");
    let report = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(
        report.status,
        DoctorSessionRecoveryStatus::MigrationIncomplete
    );
    assert_eq!(report.legacy_session_file_count, 2);
    assert_eq!(report.already_present_file_count, 1);
    assert_eq!(report.recoverable_file_count, 1);
    assert_eq!(report.recoverable.len(), 1);
    assert_eq!(report.recoverable[0].name, PathBuf::from("recover-me.json"));
    assert!(
        !primary_sessions.join("recover-me.json").exists(),
        "doctor must not copy a recoverable session"
    );
    assert_eq!(
        fs::read(legacy_sessions.join("recover-me.json"))
            .expect("legacy file remains after diagnostic"),
        legacy_before,
        "doctor must not rewrite or delete the legacy source"
    );

    let json = doctor_session_recovery_json(&report);
    assert_eq!(json["needs_attention"], true);
    assert_eq!(json["read_only"], true);
    assert_eq!(json["chat_contents_read"], false);
    assert_eq!(json["checkpoint_internals_scanned"], false);
    assert_eq!(json["recoverable_file_count"], 1);
    assert_eq!(json["recovery_command"], "codewhale sessions");
    assert_eq!(json["recoverable_files"][0]["name"], "recover-me.json");
    let serialized = json.to_string();
    assert!(
        !serialized.contains("not parsed by doctor"),
        "the report must not expose session contents"
    );
    assert!(
        !serialized.contains("checkpoint not inspected"),
        "the report must not expose checkpoint contents"
    );
}

#[test]
fn doctor_treats_preserved_legacy_sessions_as_complete_by_filename() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    let primary_sessions = primary_root.join("sessions");
    let legacy_sessions = legacy_root.join("sessions");
    fs::create_dir_all(&primary_sessions).expect("primary sessions");
    fs::create_dir_all(&legacy_sessions).expect("legacy sessions");
    fs::write(primary_sessions.join("same-name.json"), b"primary").expect("primary session");
    fs::write(legacy_sessions.join("same-name.json"), b"legacy").expect("legacy session");

    let report = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(
        report.status,
        DoctorSessionRecoveryStatus::MigrationComplete
    );
    assert!(!report.needs_attention());
    assert_eq!(report.recoverable_file_count, 0);
    assert!(report.recoverable.is_empty());
    assert_eq!(report.already_present_file_count, 1);
    let json = doctor_session_recovery_json(&report);
    assert_eq!(json["session_descriptors_compared"], false);
    assert_eq!(
        json["counterpart_check"],
        "top_level_filename_and_regular_file_only"
    );
}

#[test]
fn doctor_bounds_recoverable_session_filename_samples() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    let legacy_sessions = legacy_root.join("sessions");
    fs::create_dir_all(&legacy_sessions).expect("legacy sessions");
    for index in 0..DOCTOR_SESSION_RECOVERY_JSON_SAMPLE_LIMIT {
        fs::write(
            legacy_sessions.join(format!("late-{index:03}.json")),
            b"fixture",
        )
        .expect("legacy session fixture");
    }
    fs::write(legacy_sessions.join("early-000.json"), b"fixture")
        .expect("earliest legacy session fixture");
    fs::write(legacy_sessions.join("early-001.json"), b"fixture")
        .expect("second earliest legacy session fixture");
    let total = DOCTOR_SESSION_RECOVERY_JSON_SAMPLE_LIMIT + 2;

    let report = doctor_session_recovery_report(&primary_root, &legacy_root, false);
    let json = doctor_session_recovery_json(&report);

    assert_eq!(report.recoverable_file_count, total);
    assert_eq!(
        report.recoverable.len(),
        DOCTOR_SESSION_RECOVERY_JSON_SAMPLE_LIMIT
    );
    assert_eq!(
        json["recoverable_files"].as_array().map(Vec::len),
        Some(DOCTOR_SESSION_RECOVERY_JSON_SAMPLE_LIMIT)
    );
    assert_eq!(
        report.recoverable.first().map(|entry| entry.name.as_path()),
        Some(Path::new("early-000.json")),
        "the bounded sample must not depend on read_dir order"
    );
    assert_eq!(
        report.recoverable.last().map(|entry| entry.name.as_path()),
        Some(Path::new("late-097.json")),
        "the bounded sample must retain the lexical prefix"
    );
    assert_eq!(json["recoverable_files_truncated"], true);
}

#[test]
fn doctor_session_recovery_fails_closed_on_an_unreadable_path_shape() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    fs::create_dir_all(&legacy_root).expect("legacy root");
    fs::write(legacy_root.join("sessions"), b"not a directory")
        .expect("invalid legacy sessions path");

    let report = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(report.status, DoctorSessionRecoveryStatus::ScanFailed);
    assert!(report.needs_attention());
    assert!(report.error.as_deref().is_some_and(|error| {
        error.contains("legacy sessions root") && error.contains("not a directory")
    }));
}

#[test]
fn doctor_session_recovery_rejects_a_non_directory_legacy_state_root() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    fs::write(&legacy_root, b"not a state directory").expect("invalid legacy root");

    let report = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(report.status, DoctorSessionRecoveryStatus::ScanFailed);
    assert!(report.error.as_deref().is_some_and(|error| {
        error.contains("legacy state root") && error.contains("not a directory")
    }));
}

#[test]
fn doctor_session_recovery_rejects_a_non_directory_primary_state_root() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    fs::create_dir_all(legacy_root.join("sessions")).expect("legacy sessions");
    fs::write(&primary_root, b"not a state directory").expect("invalid primary root");

    let report = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(report.status, DoctorSessionRecoveryStatus::ScanFailed);
    assert!(report.error.as_deref().is_some_and(|error| {
        error.contains("primary state root") && error.contains("not a directory")
    }));
}

#[test]
fn doctor_session_recovery_rejects_a_non_directory_primary_sessions_root() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    fs::create_dir_all(legacy_root.join("sessions")).expect("legacy sessions");
    fs::create_dir_all(&primary_root).expect("primary root");
    fs::write(primary_root.join("sessions"), b"not a sessions directory")
        .expect("invalid primary sessions path");

    let report = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    assert_eq!(report.status, DoctorSessionRecoveryStatus::ScanFailed);
    assert!(report.error.as_deref().is_some_and(|error| {
        error.contains("primary sessions root") && error.contains("not a directory")
    }));
}

#[cfg(unix)]
#[test]
fn doctor_session_recovery_follows_a_linked_legacy_sessions_root() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    let external_sessions = tmp.path().join("external-sessions");
    fs::create_dir_all(&external_sessions).expect("external sessions");
    fs::write(
        external_sessions.join("relocated.json"),
        b"a relocated session",
    )
    .expect("external session fixture");
    fs::create_dir_all(&legacy_root).expect("legacy root");
    symlink(&external_sessions, legacy_root.join("sessions"))
        .expect("symlinked legacy sessions root");

    let report = doctor_session_recovery_report(&primary_root, &legacy_root, false);

    // A relocated state directory is the user's own; the diagnostic reads it
    // instead of giving up, which is what a junction layout needs to migrate.
    assert!(report.error.is_none(), "{:?}", report.error);
    assert_eq!(report.legacy_session_file_count, 1);
    assert_eq!(report.recoverable_file_count, 1);
    assert_eq!(report.status, DoctorSessionRecoveryStatus::MigrationPending);
}

#[cfg(unix)]
#[test]
fn doctor_session_recovery_follows_linked_primary_root_and_sessions_root() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    let external_primary = tmp.path().join("external-primary");
    fs::create_dir_all(external_primary.join("sessions")).expect("external primary");
    fs::create_dir_all(legacy_root.join("sessions")).expect("legacy sessions");
    symlink(&external_primary, &primary_root).expect("symlinked primary root");

    let root_report = doctor_session_recovery_report(&primary_root, &legacy_root, false);
    assert!(root_report.error.is_none(), "{:?}", root_report.error);
    assert_eq!(
        root_report.status,
        DoctorSessionRecoveryStatus::NoLegacySessions
    );

    fs::remove_file(&primary_root).expect("remove primary root symlink");
    fs::create_dir_all(&primary_root).expect("primary root");
    symlink(&external_primary, primary_root.join("sessions"))
        .expect("symlinked primary sessions root");

    let sessions_report = doctor_session_recovery_report(&primary_root, &legacy_root, false);
    assert!(
        sessions_report.error.is_none(),
        "{:?}",
        sessions_report.error
    );
    assert_eq!(
        sessions_report.status,
        DoctorSessionRecoveryStatus::NoLegacySessions
    );
}

#[test]
fn explicit_codewhale_home_skips_session_recovery_scan() {
    let tmp = TempDir::new().expect("tempdir");
    let (primary_root, legacy_root) = roots(&tmp);
    fs::create_dir_all(legacy_root.join("sessions")).expect("legacy sessions");
    fs::write(legacy_root.join("sessions").join("ambient.json"), b"legacy")
        .expect("legacy session");

    let report = doctor_session_recovery_report(&primary_root, &legacy_root, true);

    assert_eq!(report.status, DoctorSessionRecoveryStatus::Isolated);
    assert!(report.codewhale_home_is_explicit);
    assert_eq!(report.legacy_session_file_count, 0);
    assert_eq!(report.recoverable_file_count, 0);
    assert!(report.recoverable.is_empty());
    assert!(!report.needs_attention());
}

#[test]
fn doctor_state_roots_ignore_ambient_legacy_home_when_codewhale_home_is_explicit() {
    let _env_lock = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let explicit_home = tmp.path().join("isolated-codewhale");
    let ambient_legacy = tmp.path().join(".deepseek");
    fs::create_dir_all(&ambient_legacy).expect("ambient legacy root");
    fs::write(
        ambient_legacy.join("config.toml"),
        "provider = 'deepseek'\n",
    )
    .expect("ambient legacy config");
    let _home = EnvVarRestore::set("HOME", tmp.path());
    let _codewhale_home = EnvVarRestore::set("CODEWHALE_HOME", &explicit_home);

    let (primary_root, legacy_root) = doctor_state_roots();
    let report = doctor_legacy_state_report(&primary_root, &legacy_root);
    let session_recovery = doctor_session_recovery_report(
        &primary_root,
        &legacy_root,
        codewhale_config::codewhale_home_is_explicit(),
    );

    assert_eq!(primary_root, explicit_home);
    assert_eq!(
        legacy_root,
        primary_root.join(codewhale_config::LEGACY_APP_DIR)
    );
    assert!(
        report
            .iter()
            .all(|entry| entry.status == DoctorLegacyStateStatus::Absent),
        "doctor must not report ambient legacy state when CODEWHALE_HOME is explicit"
    );
    assert!(!report.iter().any(legacy_state_needs_attention));
    assert_eq!(
        session_recovery.status,
        DoctorSessionRecoveryStatus::Isolated
    );
    assert!(session_recovery.recoverable.is_empty());
}
