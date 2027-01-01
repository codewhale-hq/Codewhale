use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Result, bail};
use clap::Args;
use codewhale_engine::session_manager::{
    self, COMPACT_BACKGROUND_BUDGET, COMPACT_COMMAND, COMPACT_COMMAND_BUDGET,
    COMPACT_MIN_IDLE_DAYS, CompactOptions, CompactReport, SessionManager,
};
use codewhale_localization::{MessageId, resolve_locale, tr};

use crate::{ExecArgs, SessionsArchiveCommand, format_bytes};

fn text(id: MessageId, values: &[(&str, String)]) -> String {
    values.iter().fold(
        tr(resolve_locale("auto"), id).into_owned(),
        |message, (name, value)| message.replace(&format!("{{{name}}}"), value),
    )
}

#[derive(Args, Debug, Clone)]
pub(crate) struct SessionsCompactArgs {
    #[arg(long, default_value_t = false, help = tr(resolve_locale("auto"), MessageId::SessionsCompactApplyHelp))]
    apply: bool,
    #[arg(long, default_value_t = false, help = tr(resolve_locale("auto"), MessageId::SessionsCompactRestoreHelp))]
    restore: bool,
    #[arg(
        long = "older-than-days",
        value_name = "DAYS",
        default_value_t = COMPACT_MIN_IDLE_DAYS,
        value_parser = clap::value_parser!(u64).range(COMPACT_MIN_IDLE_DAYS..=36_500),
        conflicts_with = "restore",
        help = tr(resolve_locale("auto"), MessageId::SessionsCompactDaysHelp)
    )]
    older_than_days: u64,
    #[arg(long, default_value_t = false, help = "JSON")]
    json: bool,
}

pub(crate) async fn run_sessions_compact(args: SessionsCompactArgs) -> Result<()> {
    #[cfg(test)]
    let ticket = crate::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = crate::test_support::join_env_scope(ticket);
        let report = compact_report(&args)?;
        if args.json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            for line in compact_lines(&args, &report) {
                println!("{line}");
            }
        }
        if report.failed.is_empty() {
            Ok(())
        } else {
            bail!(
                text(
                    MessageId::SessionsCompactFailed,
                    &[("count", report.failed.len().to_string())],
                )
                .trim_end_matches([':', '：'])
                .trim_end()
                .to_string()
            )
        }
    })
    .await?
}

fn compact_report(args: &SessionsCompactArgs) -> Result<CompactReport> {
    let manager = if args.apply {
        SessionManager::default_location()?
    } else {
        let sessions = codewhale_config::resolve_state_dir("sessions")?;
        match SessionManager::open_read_only(sessions)? {
            Some(manager) => manager,
            None => return Ok(CompactReport::default()),
        }
    };
    if args.restore {
        return Ok(manager.restore_compacted_sessions(args.apply, || false)?);
    }
    Ok(manager.compact_sessions(
        &CompactOptions {
            apply: args.apply,
            min_idle: Duration::from_secs(args.older_than_days.saturating_mul(24 * 60 * 60)),
            budget: COMPACT_COMMAND_BUDGET,
        },
        || false,
    )?)
}

fn compact_lines(args: &SessionsCompactArgs, report: &CompactReport) -> Vec<String> {
    let count = |count: usize| ("count", count.to_string());
    let mut lines = Vec::new();
    let mut command = COMPACT_COMMAND.to_string();
    if args.restore {
        command.push_str(" --restore");
    } else if args.older_than_days != COMPACT_MIN_IDLE_DAYS {
        command.push_str(&format!(" --older-than-days {}", args.older_than_days));
    }
    command.push_str(" --apply");
    let (nothing, done) = if args.restore {
        (
            MessageId::SessionsRestoreNothing,
            MessageId::SessionsRestoreDone,
        )
    } else {
        (
            MessageId::SessionsCompactNothing,
            MessageId::SessionsCompactDone,
        )
    };
    if report.eligible == 0 {
        lines.push(text(nothing, &[]));
    } else if report.applied {
        lines.push(text(
            done,
            &[
                count(report.changed),
                ("before", format_bytes(report.bytes_before)),
                ("after", format_bytes(report.bytes_after)),
            ],
        ));
    } else if args.restore {
        lines.push(text(
            MessageId::SessionsRestorePlan,
            &[
                count(report.eligible),
                ("size", format_bytes(report.eligible_bytes)),
                ("command", command),
            ],
        ));
    } else {
        lines.push(text(
            MessageId::SessionsCompactPlan,
            &[
                count(report.eligible),
                ("size", format_bytes(report.eligible_bytes)),
                (
                    "after",
                    format_bytes(report.estimated_bytes.unwrap_or(report.eligible_bytes)),
                ),
            ],
        ));
        lines.push(text(
            MessageId::SessionsCompactPlanNote,
            &[("command", command)],
        ));
    }
    if !report.in_use.is_empty() {
        lines.push(text(
            MessageId::SessionsCompactInUse,
            &[count(report.in_use.len())],
        ));
        lines.extend(report.in_use.iter().map(|id| format!("  {id}")));
    }
    if !report.unreadable.is_empty() {
        lines.push(text(
            MessageId::SessionsCompactUnreadable,
            &[count(report.unreadable.len())],
        ));
        lines.extend(
            report
                .unreadable
                .iter()
                .map(|(path, error)| format!("  {path}: {error}")),
        );
    }
    if !report.failed.is_empty() {
        lines.push(text(
            MessageId::SessionsCompactFailed,
            &[count(report.failed.len())],
        ));
        lines.extend(
            report
                .failed
                .iter()
                .map(|(id, error)| format!("  {id}: {error}")),
        );
    }
    if report.budget_reached {
        lines.push(text(MessageId::SessionsCompactMore, &[]));
    }
    if !args.restore && report.compacted_total > 0 {
        lines.push(text(
            MessageId::SessionsCompactTotal,
            &[count(report.compacted_total)],
        ));
    }
    lines
}

pub(crate) struct StopMaintenance(Arc<AtomicBool>);

impl Drop for StopMaintenance {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(crate) fn maintenance_stop() -> (StopMaintenance, impl Fn() -> bool + Send + Sync + 'static) {
    let stopped = Arc::new(AtomicBool::new(false));
    let guard = StopMaintenance(Arc::clone(&stopped));
    (guard, move || stopped.load(Ordering::Acquire))
}

pub(crate) fn maintain_in_background(compact: bool, stop: impl Fn() -> bool + Sync) {
    if stop() {
        return;
    }
    let Ok(manager) = SessionManager::default_location() else {
        return;
    };
    match manager.backfill_metadata_index(&stop) {
        Ok(report) => tracing::debug!(
            target: "session",
            documents = report.documents,
            indexed = report.indexed,
            complete = report.complete,
            "session index checked"
        ),
        Err(error) => tracing::warn!(target: "session", %error, "session index was not checked"),
    }
    if !compact || stop() {
        return;
    }
    let options = CompactOptions {
        apply: true,
        min_idle: Duration::from_secs(COMPACT_MIN_IDLE_DAYS * 24 * 60 * 60),
        budget: COMPACT_BACKGROUND_BUDGET,
    };
    match manager.compact_sessions(&options, &stop) {
        Ok(report) => tracing::info!(
            target: "session",
            compacted = report.changed,
            in_use = report.in_use.len(),
            failed = report.failed.len(),
            more = report.budget_reached || report.stopped,
            "archived sessions compacted in the background"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::ResourceBusy => {}
        Err(error) => {
            tracing::warn!(target: "session", %error, "archived sessions were not compacted");
        }
    }
}

pub(crate) fn begin_exec_ephemeral(
    args: &ExecArgs,
    agent: Option<&str>,
) -> Result<Option<codewhale_config::ephemeral_sessions::EphemeralSessions>> {
    if !args.ephemeral {
        return Ok(None);
    }
    let needs_a_record = [
        (args.resume.is_some(), "--resume"),
        (args.session_id.is_some(), "--session-id"),
        (args.continue_session, "--continue"),
        (agent.is_some(), "--agent"),
        (
            args.tool_authority_json.is_some()
                || std::env::var_os("CODEWHALE_FLEET_CAPTURE_ID").is_some(),
            "Fleet",
        ),
    ];
    if let Some((_, flag)) = needs_a_record.iter().find(|(present, _)| *present) {
        bail!(text(
            MessageId::ExecEphemeralConflict,
            &[("flag", (*flag).to_string())],
        ));
    }
    codewhale_config::ephemeral_sessions::begin_ephemeral_sessions().map(Some)
}

pub(crate) async fn run_sessions_archive(
    command: Option<SessionsArchiveCommand>,
    json: bool,
) -> Result<()> {
    #[cfg(test)]
    let ticket = crate::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = crate::test_support::join_env_scope(ticket);
        match command {
            None => run_sessions_archive_list_blocking(json),
            Some(SessionsArchiveCommand::List { json: list_json }) => {
                run_sessions_archive_list_blocking(json || list_json)
            }
            Some(SessionsArchiveCommand::Compact {
                session_id,
                apply,
                json: compact_json,
            }) => run_sessions_archive_compact_blocking(
                session_id.as_deref(),
                apply,
                json || compact_json,
            ),
            Some(SessionsArchiveCommand::Prune {
                orphans_only,
                session,
                older_than_days,
                apply,
                json: prune_json,
            }) => run_sessions_archive_prune_blocking(
                orphans_only,
                session.as_deref(),
                older_than_days,
                apply,
                json || prune_json,
            ),
        }
    })
    .await?
}

fn archive_status_label(status: session_manager::JournalArchiveSessionStatus) -> &'static str {
    match status {
        session_manager::JournalArchiveSessionStatus::Active => "active",
        session_manager::JournalArchiveSessionStatus::Archived => "archived",
        session_manager::JournalArchiveSessionStatus::Orphaned => "orphaned",
    }
}

fn run_sessions_archive_list_blocking(json: bool) -> Result<()> {
    let sessions_dir = codewhale_config::resolve_state_dir("sessions")?;
    let inventory = SessionManager::inspect_journal_archives_read_only(&sessions_dir)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&inventory)?);
        return Ok(());
    }
    if inventory.sessions.is_empty() && inventory.unreadable.is_empty() {
        println!(
            "No journal archives found under {}.",
            inventory.archive_dir.display()
        );
        return Ok(());
    }
    println!(
        "Journal archives in {} ({} session(s), {} total; {} raw, {} compressed across {} segment(s)):",
        inventory.archive_dir.display(),
        inventory.sessions.len(),
        format_bytes(inventory.total_bytes),
        format_bytes(inventory.raw_bytes),
        format_bytes(inventory.compressed_bytes),
        inventory.compressed_segments,
    );
    for record in &inventory.sessions {
        let modified = record.modified_at.map_or_else(
            || "unknown".to_string(),
            |ts| ts.format("%Y-%m-%d %H:%M UTC").to_string(),
        );
        println!(
            "  {}  {:<8}  {:>2} seg(s)  {} (raw {}, xz {})  modified {}",
            record.session_id,
            archive_status_label(record.status),
            record.segment_count,
            format_bytes(record.total_bytes),
            format_bytes(record.raw_bytes),
            format_bytes(record.compressed_bytes),
            modified,
        );
    }
    if inventory.orphaned_sessions > 0 {
        println!(
            "  orphaned: {} session(s), {} — run `codewhale sessions archive prune --orphans-only --apply` to remove orphaned files",
            inventory.orphaned_sessions,
            format_bytes(inventory.orphaned_bytes),
        );
    }
    if !inventory.unreadable.is_empty() {
        println!(
            "  skipped {} unreadable or linked path(s):",
            inventory.unreadable.len()
        );
        for item in &inventory.unreadable {
            println!("    {item}");
        }
    }
    Ok(())
}

fn run_sessions_archive_compact_blocking(
    session_id: Option<&str>,
    apply: bool,
    json: bool,
) -> Result<()> {
    let manager = if apply {
        SessionManager::default_location()?
    } else {
        let sessions_dir = codewhale_config::resolve_state_dir("sessions")?;
        let Some(manager) = SessionManager::open_read_only(sessions_dir)? else {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &session_manager::JournalArchiveCompactReport::default()
                    )?
                );
            } else {
                println!("No journal archives found.");
            }
            return Ok(());
        };
        manager
    };
    let report = manager.compact_journal_archives(session_id, apply)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if report.entries.is_empty() && report.skipped_live_sessions.is_empty() {
        println!("No journal archives need compaction.");
        return Ok(());
    }
    let header = if report.applied {
        "Compacted journal archives (lossless, 0 entries deleted):"
    } else {
        "Dry run for lossless journal archive compaction (0 entries deleted):"
    };
    println!("{header}");
    let mut any_live = false;
    for entry in &report.entries {
        any_live |= entry.session_is_live;
        let saved = entry.before_bytes.saturating_sub(entry.after_bytes);
        println!(
            "  {}  {} → {} (saved {}, {} unique entries, {} duplicate line(s) removed, {} → {} seg(s)){}",
            entry.session_id,
            format_bytes(entry.before_bytes),
            format_bytes(entry.after_bytes),
            format_bytes(saved),
            entry.unique_entries,
            entry.duplicate_lines_removed,
            entry.before_segments,
            entry.after_segments,
            if entry.session_is_live {
                " [live session]"
            } else {
                ""
            },
        );
    }
    if !report.entries.is_empty() {
        let total_saved = report.before_bytes.saturating_sub(report.after_bytes);
        println!(
            "  total: {} → {} (saved {}, {} duplicate line(s) removed)",
            format_bytes(report.before_bytes),
            format_bytes(report.after_bytes),
            format_bytes(total_saved),
            report.duplicate_lines_removed,
        );
    }
    if !report.skipped_live_sessions.is_empty() {
        println!(
            "  skipped {} open session(s) (close them and re-run --apply): {}",
            report.skipped_live_sessions.len(),
            report.skipped_live_sessions.join(", "),
        );
    }
    if !report.applied {
        if any_live {
            println!(
                "  warning: one or more sessions appear open in another process; close them before running --apply"
            );
        }
        let target_arg = session_id.map_or_else(String::new, |id| format!(" {id}"));
        println!(
            "  Re-run with --apply to write compressed segments losslessly: codewhale sessions archive compact{target_arg} --apply"
        );
    }
    Ok(())
}

fn run_sessions_archive_prune_blocking(
    orphans_only: bool,
    session: Option<&str>,
    older_than_days: Option<u64>,
    apply: bool,
    json: bool,
) -> Result<()> {
    if !orphans_only && session.is_none() && older_than_days.is_none() {
        bail!(
            "specify --orphans-only, --session <ID>, or --older-than-days <DAYS> to select which journal archives to prune"
        );
    }
    let manager = if apply {
        SessionManager::default_location()?
    } else {
        let sessions_dir = codewhale_config::resolve_state_dir("sessions")?;
        let Some(manager) = SessionManager::open_read_only(sessions_dir)? else {
            if json {
                let empty = session_manager::JournalArchivePruneReport {
                    orphans_only,
                    ..session_manager::JournalArchivePruneReport::default()
                };
                println!("{}", serde_json::to_string_pretty(&empty)?);
            } else {
                println!("No matching journal archives found.");
            }
            return Ok(());
        };
        manager
    };
    let report = manager.prune_journal_archives(&session_manager::JournalArchivePruneOptions {
        orphans_only,
        session_id: session.map(str::to_owned),
        older_than_days,
        apply,
    })?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if report.targets.is_empty() && report.skipped_live_sessions.is_empty() {
        println!("No matching journal archives found.");
        return Ok(());
    }
    let header = if report.applied {
        "Pruned journal archives:"
    } else {
        "Dry run for journal archive prune:"
    };
    println!("{header}");
    let mut total_bytes = 0u64;
    let mut any_live = false;
    let mut non_orphaned_ids = Vec::new();
    for target in &report.targets {
        total_bytes = total_bytes.saturating_add(target.bytes);
        any_live |= target.session_is_live;
        if target.status != session_manager::JournalArchiveSessionStatus::Orphaned {
            non_orphaned_ids.push(target.session_id.as_str());
        }
        println!(
            "  {}  {:<8}  {:>2} file(s)  {}{}",
            target.session_id,
            archive_status_label(target.status),
            target.segment_count,
            format_bytes(target.bytes),
            if target.session_is_live {
                " [live session]"
            } else {
                ""
            },
        );
    }
    if report.applied {
        if !report.targets.is_empty() {
            println!(
                "  removed {} file(s) ({}) across {} session(s)",
                report.removed_files,
                format_bytes(report.removed_bytes),
                report.targets.len(),
            );
        }
    } else {
        println!(
            "  would remove {} across {} session(s)",
            format_bytes(total_bytes),
            report.targets.len(),
        );
        if any_live {
            println!(
                "  warning: one or more sessions appear open in another process; close them before running --apply"
            );
        }
        if !non_orphaned_ids.is_empty() {
            let example_id = if non_orphaned_ids.len() == 1 {
                non_orphaned_ids[0]
            } else {
                "<id>"
            };
            println!("  Preserve a full backup first: codewhale sessions export {example_id}");
        }
        let mut flags = Vec::new();
        if orphans_only {
            flags.push("--orphans-only".to_string());
        }
        if let Some(id) = session {
            flags.push(format!("--session {id}"));
        }
        if let Some(days) = older_than_days {
            flags.push(format!("--older-than-days {days}"));
        }
        println!(
            "  Re-run with --apply to delete the listed journal archive files: codewhale sessions archive prune {} --apply",
            flags.join(" "),
        );
    }
    if !report.skipped_live_sessions.is_empty() {
        println!(
            "  skipped {} open session(s) (close them and re-run --apply): {}",
            report.skipped_live_sessions.len(),
            report.skipped_live_sessions.join(", "),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_the_interactive_session_stops_maintenance() {
        let (running, stopped) = maintenance_stop();
        assert!(!stopped());
        drop(running);
        assert!(stopped());
    }
}
