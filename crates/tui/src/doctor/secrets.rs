//! Stored-secret and journal archive summaries for doctor reports.

use crate::*;

/// Newest files per category (sessions/checkpoints and Runtime receipts) inspected;
/// `codewhale sessions scrub-secrets` covers every file.
pub(crate) const DOCTOR_SECRET_SCAN_FILES: usize = 50;

/// B1 finding: sessions written before tool output was redacted at the
/// transcript boundary can still hold live credentials. Report, never
/// rewrite — scrubbing is the explicit `scrub-secrets` command. Doctor is a
/// read-only diagnostic, so this resolves the sessions directory with the
/// read-path resolver: it never creates the home or migrates a legacy tree.
pub(crate) async fn print_doctor_stored_secrets_report(
    config_path: Option<PathBuf>,
    profile: Option<String>,
) {
    use colored::Colorize;

    let scan = tokio::task::spawn_blocking(move || -> Result<_> {
        let sessions_dir = codewhale_config::resolve_state_dir("sessions")?;
        let runtime = runtime_threads::manager::RuntimeThreadManagerConfig::from_task_data_dir(
            task_manager::default_tasks_dir(),
        );
        let mut unreadable = Vec::new();
        let files =
            session_secret_scrub::session_files(&sessions_dir, &runtime.data_dir, &mut unreadable);
        let total = files.len();
        let checked = session_secret_scrub::doctor_files(files, DOCTOR_SECRET_SCAN_FILES);
        let secrets = session_secret_scrub::configured_secrets(config_path, profile.as_deref())?;
        let mut report = session_secret_scrub::scrub_files(&checked, None, &secrets)?;
        report.unreadable.extend(unreadable);
        let archives = SessionManager::inspect_journal_archives_read_only(&sessions_dir);
        Ok((report, total, archives))
    })
    .await;
    println!();
    println!("{}", "Stored Sessions:".bold());
    match scan {
        Ok(Ok((report, total, archives))) => {
            println!("{}", doctor_stored_secrets_summary(&report, total));
            if let Some(archive_summary) = doctor_journal_archives_summary(&archives) {
                println!("{archive_summary}");
            }
        }
        _ => println!("  ! stored credential scan could not be completed"),
    }
}

pub(crate) fn doctor_journal_archives_summary(
    inventory: &std::io::Result<session_manager::JournalArchiveInventory>,
) -> Option<String> {
    let inv = match inventory {
        Ok(inv) => inv,
        Err(error) => {
            return Some(format!(
                "  ! journal archives could not be inspected: {error}"
            ));
        }
    };
    if !inv.present || (inv.sessions.is_empty() && inv.unreadable.is_empty()) {
        return None;
    }
    let warn = inv.total_bytes >= session_manager::JOURNAL_ARCHIVE_DOCTOR_WARN_BYTES
        || inv.orphaned_sessions > 0
        || !inv.unreadable.is_empty();
    let mark = if warn { "!" } else { "✓" };
    let mut lines = Vec::new();
    if !inv.sessions.is_empty() {
        let mut details = vec![format!("{} compressed segment(s)", inv.compressed_segments)];
        if inv.orphaned_sessions > 0 {
            details.push(format!("{} orphaned", inv.orphaned_sessions));
        }
        lines.push(format!(
            "  {mark} journal archives: {} session(s), {} ({})",
            inv.sessions.len(),
            format_bytes(inv.total_bytes),
            details.join(", "),
        ));
    }
    if inv.total_bytes >= session_manager::JOURNAL_ARCHIVE_DOCTOR_WARN_BYTES
        || inv.orphaned_sessions > 0
    {
        lines.push(
            "    inspect: `codewhale sessions archive`; compress losslessly: `codewhale sessions archive compact --apply`; remove orphans: `codewhale sessions archive prune --orphans-only --apply`"
                .to_string(),
        );
    }
    if !inv.unreadable.is_empty() {
        lines.push(format!(
            "  ! journal archive inspection skipped {} unreadable or linked path(s)",
            inv.unreadable.len()
        ));
    }
    Some(lines.join("\n"))
}

pub(crate) fn doctor_stored_secrets_summary(
    report: &session_secret_scrub::ScrubReport,
    total: usize,
) -> String {
    let scope = if total > report.files_scanned {
        format!(
            "{} of {total}; newest up to {DOCTOR_SECRET_SCAN_FILES} per category: sessions/checkpoints and Runtime receipts",
            report.files_scanned
        )
    } else {
        format!("{total}")
    };
    let mut lines = Vec::new();
    if report.flagged_files.is_empty() && report.unreadable.is_empty() {
        lines.push(format!(
            "  ✓ no credentials found in stored tool output ({scope} files)"
        ));
    }
    if !report.flagged_files.is_empty() {
        lines.push(format!(
            "  ✗ {} files hold credentials in stored tool output ({scope} checked)",
            report.flagged_files.len()
        ));
        lines.push(format!(
            "    fix: `{}` to review, then `--apply` to mask them; rotate any exposed credential",
            session_secret_scrub::SCRUB_COMMAND
        ));
    }
    if !report.unreadable.is_empty() {
        lines.push(format!(
            "  ! scan incomplete: {} files or directories could not be read or parsed ({scope} checked)",
            report.unreadable.len()
        ));
        for path in &report.unreadable {
            lines.push(format!("    {}", path.display()));
        }
    }
    lines.join("\n")
}
