use std::path::{Path, PathBuf};

use anyhow::Result;
use codewhale_engine::session_export::{
    SessionArchiveOptions, SessionArchiveSummary, default_archive_file_name, session_id_argument,
    write_session_archive,
};
use codewhale_engine::session_import::{
    SessionImportError, SessionImportReport, SessionImportStatus,
};
use codewhale_engine::session_manager::{SessionManager, shell_quote_path, truncate_id};
use codewhale_error_taxonomy::ErrorCategory;
use codewhale_localization::{Locale, MessageId, resolve_locale, tr};

use super::format_bytes;

fn saved_locale() -> Locale {
    let settings = codewhale_runtime::settings::Settings::load_read_only().unwrap_or_default();
    resolve_locale(&settings.locale)
}

pub(super) fn export(
    id: &str,
    output: Option<&Path>,
    skip_artifacts: bool,
    compression: u32,
    force: bool,
) -> Result<()> {
    let manager = SessionManager::default_location()?;
    let session = match manager.load_session_snapshot(id) {
        Ok(session) => session,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            manager.load_session_snapshot(&manager.resolve_session_id_prefix(id)?)?
        }
        Err(error) => return Err(error.into()),
    };

    let output_path = output.map_or_else(
        || PathBuf::from(default_archive_file_name(&session.metadata)),
        Path::to_path_buf,
    );
    let summary = write_session_archive(
        &session,
        Some(manager.sessions_dir()),
        &output_path,
        SessionArchiveOptions {
            include_artifacts: !skip_artifacts,
            compression_level: compression,
            overwrite: force,
        },
    )?;
    for line in export_lines(saved_locale(), &summary, skip_artifacts) {
        println!("{line}");
    }
    Ok(())
}

fn export_lines(
    locale: Locale,
    summary: &SessionArchiveSummary,
    skip_artifacts: bool,
) -> Vec<String> {
    let mut lines = vec![
        format!(
            "{} {} → {}",
            tr(locale, MessageId::SessionArchiveExported),
            truncate_id(&summary.session_id),
            summary.output.display()
        ),
        format!(
            "  {}",
            tr(locale, MessageId::SessionArchiveSizes)
                .replace("{files}", &summary.members.len().to_string())
                .replace("{size}", &format_bytes(summary.total_member_bytes()))
                .replace("{archive}", &format_bytes(summary.compressed_bytes()))
        ),
    ];
    if !summary.includes_artifacts && !skip_artifacts {
        lines.push(format!(
            "  {}",
            tr(locale, MessageId::SessionArchiveNoArtifacts)
        ));
    }
    lines.push(format!(
        "  {}",
        tr(locale, MessageId::SessionArchiveRestoreHint).replace(
            "{command}",
            &format!(
                "codewhale sessions import {}",
                shell_quote_path(&summary.output)
            )
        )
    ));
    lines
}

pub(super) fn import(archive: &Path, copy: bool, json: bool) -> Result<()> {
    let locale = saved_locale();
    let outcome = SessionManager::default_location()
        .map_err(SessionImportError::from)
        .and_then(|manager| manager.import_session_archive(archive, copy));
    match outcome {
        Ok(report) if json => {
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Ok(report) => {
            for line in import_lines(locale, &report) {
                println!("{}", printable(&line));
            }
            Ok(())
        }
        Err(error) => {
            let message = import_failure(locale, archive, &error);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&failure_json(&error, &message))?
                );
            }
            Err(anyhow::anyhow!(printable(&message)))
        }
    }
}

fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            let direction = matches!(
                c,
                '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            );
            if c.is_control() || direction {
                char::REPLACEMENT_CHARACTER
            } else {
                c
            }
        })
        .collect()
}

fn import_lines(locale: Locale, report: &SessionImportReport) -> Vec<String> {
    let headline = match report.status {
        SessionImportStatus::Restored => MessageId::SessionImportRestored,
        SessionImportStatus::Copied => MessageId::SessionImportCopied,
        SessionImportStatus::AlreadyExists => MessageId::SessionImportExists,
    };
    let mut lines = vec![
        tr(locale, headline)
            .replace("{source}", &report.source_session_id)
            .replace("{id}", &report.session_id),
    ];
    if report.status != SessionImportStatus::AlreadyExists {
        lines.push(format!(
            "  {}",
            tr(locale, MessageId::SessionImportDetails)
                .replace("{messages}", &report.messages.to_string())
                .replace("{files}", &report.files.to_string())
                .replace("{size}", &format_bytes(report.file_bytes))
        ));
    }
    if !report.checksums_verified {
        lines.push(format!(
            "  {}",
            tr(locale, MessageId::SessionImportNoChecksums)
        ));
    }
    if let Some(parent) = report
        .parent_session_id
        .as_deref()
        .filter(|_| !report.parent_exists)
    {
        lines.push(format!(
            "  {}",
            tr(locale, MessageId::SessionImportParentMissing).replace("{id}", parent)
        ));
    }
    if !report.workspace_exists {
        lines.push(format!(
            "  {}",
            tr(locale, MessageId::SessionImportFolderMissing)
                .replace("{path}", &report.workspace.display().to_string())
                .replace(
                    "{command}",
                    &format!(
                        "codewhale sessions migrate --old-path {} --new-path <PATH> --session={}",
                        shell_quote_path(&report.workspace),
                        report.session_id
                    )
                )
        ));
    }
    lines.push(format!(
        "  {}",
        tr(locale, MessageId::SessionImportOpenHint).replace(
            "{command}",
            &format!(
                "codewhale resume {}",
                session_id_argument(&report.session_id)
            )
        )
    ));
    lines
}

fn import_failure(locale: Locale, archive: &Path, error: &SessionImportError) -> String {
    match error {
        SessionImportError::Conflict { session_id } => {
            tr(locale, MessageId::SessionImportConflict).replace("{id}", session_id)
        }
        SessionImportError::Busy { session_id } => {
            tr(locale, MessageId::SessionImportBusy).replace("{id}", session_id)
        }
        SessionImportError::Rejected(_) | SessionImportError::Io(_) => {
            tr(locale, MessageId::SessionImportRejected)
                .replace("{archive}", &archive.display().to_string())
                .replace("{reason}", &error.to_string())
        }
    }
}

fn failure_json(error: &SessionImportError, message: &str) -> serde_json::Value {
    let (code, category, session_id) = match error {
        SessionImportError::Rejected(_) => ("invalid_archive", ErrorCategory::InvalidInput, None),
        SessionImportError::Conflict { session_id } => (
            "session_exists",
            ErrorCategory::InvalidInput,
            Some(session_id),
        ),
        SessionImportError::Busy { session_id } => {
            ("session_busy", ErrorCategory::State, Some(session_id))
        }
        SessionImportError::Io(_) => ("io_error", ErrorCategory::Internal, None),
    };
    serde_json::json!({
        "status": "failed",
        "error_code": code,
        "error_category": category,
        "error": message,
        "session_id": session_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_an_archive_cannot_control_the_terminal() {
        let report = SessionImportReport {
            status: SessionImportStatus::Restored,
            session_id: "s1".to_string(),
            source_session_id: "s1".to_string(),
            title: String::new(),
            messages: 1,
            files: 0,
            file_bytes: 0,
            workspace: PathBuf::from("/missing\u{1b}]0;x\u{7}\nRun this"),
            workspace_exists: false,
            parent_session_id: Some("p\u{1b}[2J\u{202e}".to_string()),
            parent_exists: false,
            archive_format_version: 1,
            generator_version: String::new(),
            checksums_verified: true,
        };
        for line in import_lines(Locale::En, &report) {
            let shown = printable(&line);
            assert!(
                !shown.chars().any(|c| c.is_control() || c == '\u{202e}'),
                "{shown:?}"
            );
        }
        assert_eq!(printable("héllo 🐋 完了"), "héllo 🐋 完了");
    }
}
