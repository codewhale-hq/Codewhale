//! Parked-draft stash for the composer (#440).
//!
//! A stash is a side-channel from history: it holds drafts the user
//! parked deliberately (Ctrl+G or Ctrl+S) instead of submissions made in the
//! past (which live in `composer_history.rs`). Pop semantics make it
//! a LIFO — the most recent stash comes back first.
//!
//! ## On-disk format
//!
//! `~/.codewhale/composer_stash.jsonl` — one JSON object per line:
//!
//! ```jsonl
//! {"ts":"2026-05-04T01:23:45Z","text":"draft here"}
//! ```
//!
//! Listing skips malformed lines. Before a push or pop they move to
//! `composer_stash.damaged.jsonl` and the readable lines stay. The parser doesn't
//! require any specific field order; only `text` is mandatory.
//!
//! ## Why JSONL and not a plain text file?
//!
//! Drafts can contain newlines (they're prompts, not single-line
//! commands), so a `\n`-delimited plain file would mangle multi-line
//! drafts. JSONL escapes newlines inside JSON strings without
//! ambiguity and the timestamp / future fields land cleanly.

use std::fs;
use std::io;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use crate::tui::app::{App, StatusToastLevel};
use crate::tui::paste;
use codewhale_localization::{MessageId, tr};
use serde::{Deserialize, Serialize};

const STASH_FILE_NAME: &str = "composer_stash.jsonl";
const DAMAGED_FILE_NAME: &str = "composer_stash.damaged.jsonl";

/// Read-only stash facts for diagnostic output.
///
/// Unlike the ordinary composer helpers, this report never creates a state
/// directory or falls back outside an explicit `CODEWHALE_HOME` boundary. It
/// rejects a stash-file symlink observed during inspection; Unix opens also
/// use `O_NOFOLLOW` for the final leaf open.
#[derive(Debug, Clone)]
pub(crate) struct DiagnosticStashReport {
    /// Candidate stash path, when the Codewhale home could be resolved.
    pub(crate) path: Option<PathBuf>,
    /// Whether a regular stash file was present at that path.
    pub(crate) present: bool,
    /// Number of valid, non-empty draft records observed without mutation.
    pub(crate) count: usize,
    /// A safe path-shape or read error, if inspection could not complete.
    pub(crate) error: Option<String>,
}

/// Hard cap so a runaway script can't fill the user's home with
/// parked drafts. A full stash rejects new drafts.
pub const MAX_STASH_ENTRIES: usize = 200;

/// One parked draft. Fields are `#[serde(default)]` so legacy /
/// truncated records still parse instead of poisoning the stash.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StashedDraft {
    /// RFC 3339 timestamp; omitted on legacy records.
    #[serde(default)]
    pub ts: String,
    /// The parked text. Required — entries with no `text` are
    /// dropped during load (treated as malformed).
    pub text: String,
}

fn default_stash_path() -> io::Result<PathBuf> {
    let path = codewhale_paths::codewhale_home()
        .map_err(io::Error::other)?
        .map(|home| home.join(STASH_FILE_NAME))
        .ok_or_else(|| io::Error::other("stash path unavailable"))?;
    follow_stash_link(path)
}

fn follow_stash_link(path: PathBuf) -> io::Result<PathBuf> {
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_symlink() => fs::canonicalize(&path),
        _ => Ok(path),
    }
}

/// Inspect the composer stash for `doctor` without changing product state.
///
/// Only the canonical `~/.codewhale` stash is inspected (or the explicit
/// `CODEWHALE_HOME` stash); a legacy `~/.deepseek` stash is never read.
pub(crate) fn diagnostic_stash_report() -> DiagnosticStashReport {
    match codewhale_config::codewhale_home() {
        Ok(home) => diagnostic_stash_report_at(home.join(STASH_FILE_NAME)),
        Err(error) => DiagnosticStashReport {
            path: None,
            present: false,
            count: 0,
            error: Some(format!(
                "could not resolve the Codewhale stash path: {error}"
            )),
        },
    }
}

fn diagnostic_stash_report_at(path: PathBuf) -> DiagnosticStashReport {
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return DiagnosticStashReport {
                path: Some(path),
                present: false,
                count: 0,
                error: None,
            };
        }
        Err(error) => {
            return DiagnosticStashReport {
                path: Some(path),
                present: false,
                count: 0,
                error: Some(format!(
                    "could not inspect composer stash metadata: {error}"
                )),
            };
        }
    };
    if metadata.file_type().is_symlink() {
        return DiagnosticStashReport {
            path: Some(path),
            present: false,
            count: 0,
            error: Some("composer stash path is a symlink; doctor did not follow it".to_string()),
        };
    }
    if !metadata.file_type().is_file() {
        return DiagnosticStashReport {
            path: Some(path),
            present: false,
            count: 0,
            error: Some("composer stash path is not a regular file".to_string()),
        };
    }

    match read_valid_drafts(&path) {
        Ok(entries) => DiagnosticStashReport {
            path: Some(path),
            present: true,
            count: entries.len(),
            error: None,
        },
        Err(error) => DiagnosticStashReport {
            path: Some(path),
            present: false,
            count: 0,
            error: Some(error),
        },
    }
}

fn read_valid_drafts(path: &Path) -> Result<Vec<StashedDraft>, String> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;

        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
    };
    #[cfg(not(unix))]
    let file = fs::File::open(path);
    let file = file.map_err(|error| format!("could not open composer stash read-only: {error}"))?;

    let mut entries = Vec::new();
    for line in BufReader::new(file).split(b'\n') {
        let line = line.map_err(|error| format!("could not read composer stash: {error}"))?;
        if let Ok(draft) = serde_json::from_slice::<StashedDraft>(&line)
            && !draft.text.trim().is_empty()
        {
            entries.push(draft);
        }
    }
    Ok(entries)
}

/// Load every stashed draft from disk in the order they were
/// written (oldest first). Self-healing: malformed lines are
/// dropped silently. Returns an empty vec when the file doesn't
/// exist.
pub fn load_stash() -> io::Result<Vec<StashedDraft>> {
    load_stash_from(&default_stash_path()?)
}

fn load_stash_from(path: &Path) -> io::Result<Vec<StashedDraft>> {
    if !stash_exists(path)? {
        return Ok(Vec::new());
    }
    read_valid_drafts(path).map_err(io::Error::other)
}

struct StashLock(fs::File);

impl Drop for StashLock {
    fn drop(&mut self) {
        codewhale_util::lock::unlock(&self.0);
    }
}

fn stash_lock(path: &Path) -> io::Result<StashLock> {
    let lock = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    codewhale_util::lock::try_lock_exclusive(&lock)?;
    Ok(StashLock(lock))
}

fn stash_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
        Ok(meta) if !meta.is_file() => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid stash file",
        )),
        Ok(_) => Ok(true),
    }
}

fn read_for_update(path: &Path) -> io::Result<Vec<StashedDraft>> {
    if !stash_exists(path)? {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for line in BufReader::new(fs::File::open(path)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let draft: StashedDraft = serde_json::from_str(&line)?;
        if !draft.text.trim().is_empty() {
            entries.push(draft);
        }
    }
    Ok(entries)
}

pub(crate) fn set_damaged_aside() -> io::Result<Option<PathBuf>> {
    set_damaged_aside_at(&default_stash_path()?)
}

fn set_damaged_aside_at(path: &Path) -> io::Result<Option<PathBuf>> {
    if !stash_exists(path)? {
        return Ok(None);
    }
    let _lock = stash_lock(path)?;
    let content = fs::read(path)?;
    let (mut kept, mut damaged) = (Vec::new(), Vec::new());
    for line in content.split(|byte| *byte == b'\n') {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let target = if serde_json::from_slice::<StashedDraft>(line).is_ok() {
            &mut kept
        } else {
            &mut damaged
        };
        target.extend_from_slice(line);
        target.push(b'\n');
    }
    if damaged.is_empty() {
        return Ok(None);
    }
    let aside = path.with_file_name(DAMAGED_FILE_NAME);
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(&aside)?;
    file.write_all(&damaged)?;
    file.sync_all()?;
    codewhale_util::utils::write_atomic(path, &kept)?;
    Ok(Some(aside))
}

pub(crate) fn report_damaged(app: &mut App, aside: &Path) {
    let notice = tr(app.ui_locale, MessageId::ComposerStashDamaged)
        .replace("{path}", &aside.display().to_string());
    app.push_status_toast(notice, StatusToastLevel::Warning, Some(12_000));
}

#[derive(Debug, PartialEq, Eq)]
enum PushOutcome {
    Empty,
    Full,
    Saved,
}

fn prepare_stash(app: &mut App) -> Option<String> {
    paste::poll_pending_paste(app);
    let text = app
        .oversized_paste_full_text
        .as_deref()
        .unwrap_or(&app.input);
    if text.trim().is_empty() {
        return None;
    }
    if paste::composer_paste_pending(app) {
        let warning = format!(
            "{} · {} · {}",
            app.tr(MessageId::CtxMenuPaste),
            app.tr(MessageId::SetupStatusInProgress),
            app.tr(MessageId::ComposerStashFailed),
        );
        app.push_status_toast(warning, StatusToastLevel::Warning, Some(8_000));
        return None;
    }
    Some(text.to_owned())
}

pub(crate) async fn stash_input(app: &mut App) {
    let Some(text) = prepare_stash(app) else {
        return;
    };
    let result = tokio::task::spawn_blocking(move || {
        let path = default_stash_path()?;
        let aside = set_damaged_aside_at(&path)?;
        Ok((aside, push_stash_to(&path, &text)))
    })
    .await
    .map_err(io::Error::other)
    .flatten();
    let (aside, result) = match result {
        Ok((aside, result)) => (aside, result),
        Err(error) => (None, Err(error)),
    };
    finish_stash(app, result);
    if let Some(aside) = aside {
        report_damaged(app, &aside);
    }
}

fn finish_stash(app: &mut App, result: io::Result<PushOutcome>) {
    let (message, level, ttl) = match result {
        Ok(PushOutcome::Empty) => return,
        Ok(PushOutcome::Saved) => {
            if app.queued_draft.is_some() {
                let _ = app.cancel_queued_draft_edit();
            } else {
                app.clear_input_recoverable();
            }
            (MessageId::ComposerStashSaved, StatusToastLevel::Info, 3000)
        }
        Ok(PushOutcome::Full) => (
            MessageId::ComposerStashFull,
            StatusToastLevel::Warning,
            8000,
        ),
        Err(error) => {
            tracing::warn!(%error, "could not persist composer stash");
            (
                MessageId::ComposerStashFailed,
                StatusToastLevel::Error,
                8000,
            )
        }
    };
    app.push_status_toast(tr(app.ui_locale, message), level, Some(ttl));
}

fn push_stash_to(path: &Path, text: &str) -> io::Result<PushOutcome> {
    if text.trim().is_empty() {
        return Ok(PushOutcome::Empty);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _lock = stash_lock(path)?;
    let mut entries = read_for_update(path)?;
    if entries.len() >= MAX_STASH_ENTRIES {
        return Ok(PushOutcome::Full);
    }
    entries.push(StashedDraft {
        ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        text: text.to_string(),
    });
    write_stash_to(path, &entries)?;
    Ok(PushOutcome::Saved)
}

/// Remove and return the most recently pushed draft, if any.
/// Rewrites the on-disk file with the remaining entries.
pub fn pop_stash() -> io::Result<Option<(StashedDraft, usize)>> {
    let path = default_stash_path()?;
    pop_stash_from(&path)
}

/// Wipe the stash file entirely. Returns the number of entries
/// that were dropped (so the caller can report it). Returns 0
/// when the file doesn't exist or had no entries.
pub fn clear_stash() -> io::Result<usize> {
    clear_stash_at(&default_stash_path()?)
}

fn clear_stash_at(path: &Path) -> io::Result<usize> {
    if !stash_exists(path)? {
        return Ok(0);
    }
    let _lock = stash_lock(path)?;
    let count = read_valid_drafts(path).map_err(io::Error::other)?.len();
    // Clear means the file is empty afterwards, not that no *valid* draft was
    // found: malformed-only lines are still stashed text on disk (U01-m3).
    if count == 0 && fs::metadata(path)?.len() == 0 {
        return Ok(0);
    }
    codewhale_util::utils::write_atomic(path, b"")?;
    Ok(count)
}

fn pop_stash_from(path: &Path) -> io::Result<Option<(StashedDraft, usize)>> {
    if !stash_exists(path)? {
        return Ok(None);
    }
    let _lock = stash_lock(path)?;
    let mut entries = read_for_update(path)?;
    let Some(popped) = entries.pop() else {
        return Ok(None);
    };
    write_stash_to(path, &entries)?;
    Ok(Some((popped, entries.len())))
}

fn write_stash_to(path: &Path, entries: &[StashedDraft]) -> io::Result<()> {
    let mut payload = Vec::new();
    for entry in entries {
        serde_json::to_writer(&mut payload, entry)?;
        payload.push(b'\n');
    }
    codewhale_util::utils::write_atomic(path, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn temp_stash_path() -> (TempDir, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("composer_stash.jsonl");
        (tmp, path)
    }

    #[test]
    fn push_and_load_round_trip() {
        let (_tmp, path) = temp_stash_path();
        push_stash_to(&path, "first draft").unwrap();
        push_stash_to(&path, "second draft").unwrap();
        let entries = load_stash_from(&path).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "first draft");
        assert_eq!(entries[1].text, "second draft");
        assert!(!entries[1].ts.is_empty(), "timestamp stamped on push");
    }

    #[test]
    fn pop_returns_lifo_and_rewrites_file() {
        let (_tmp, path) = temp_stash_path();
        push_stash_to(&path, "first").unwrap();
        push_stash_to(&path, "second").unwrap();
        let (popped, count) = pop_stash_from(&path).unwrap().expect("non-empty stash");
        assert_eq!(count, 1);
        assert_eq!(popped.text, "second");
        let remaining = load_stash_from(&path).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].text, "first");
    }

    #[test]
    fn pop_on_empty_stash_returns_none() {
        let (_tmp, path) = temp_stash_path();
        assert!(pop_stash_from(&path).unwrap().is_none());
    }

    #[test]
    fn unavailable_storage_is_not_an_empty_stash() {
        let (_tmp, path) = temp_stash_path();
        assert!(load_stash_from(&path).unwrap().is_empty());
        fs::create_dir(&path).unwrap();
        assert!(load_stash_from(&path).is_err());
        assert!(pop_stash_from(&path).is_err());
        assert!(push_stash_to(&path, "keep").is_err());
        assert!(clear_stash_at(&path).is_err());
        assert!(path.is_dir());
    }

    #[test]
    fn empty_text_is_dropped() {
        let (_tmp, path) = temp_stash_path();
        push_stash_to(&path, "").unwrap();
        push_stash_to(&path, "   \n  ").unwrap();
        assert!(load_stash_from(&path).unwrap().is_empty());
    }

    #[test]
    fn empty_legacy_records_take_no_slots_and_are_never_restored() {
        let (_tmp, path) = temp_stash_path();
        let old = "{\"text\":\"\"}\n".repeat(MAX_STASH_ENTRIES);
        fs::write(&path, &old).unwrap();
        assert!(load_stash_from(&path).unwrap().is_empty());
        assert!(pop_stash_from(&path).unwrap().is_none());
        assert_eq!(
            push_stash_to(&path, "  first\n ").unwrap(),
            PushOutcome::Saved
        );

        let saved = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{saved}{old}{{\"text\":\"   \"}}\n")).unwrap();
        assert_eq!(load_stash_from(&path).unwrap().len(), 1);
        let (entry, remaining) = pop_stash_from(&path).unwrap().unwrap();
        assert_eq!(entry.text, "  first\n ");
        assert_eq!(remaining, 0);
        assert!(pop_stash_from(&path).unwrap().is_none());
    }

    #[test]
    fn multiline_drafts_are_preserved_intact() {
        let (_tmp, path) = temp_stash_path();
        let multiline = "first line\nsecond line\n  third line";
        push_stash_to(&path, multiline).unwrap();
        let entries = load_stash_from(&path).unwrap();
        assert_eq!(entries.len(), 1);
        // Multi-line text round-trips because JSON escapes the newlines.
        assert_eq!(entries[0].text, multiline);
    }

    #[test]
    fn malformed_lines_are_skipped_and_valid_lines_survive() {
        let (_tmp, path) = temp_stash_path();
        // Mix of valid JSON, garbage, and partial-write truncation.
        let raw = "\
{\"ts\":\"2026-05-04T01:23:45Z\",\"text\":\"good one\"}
this is not json
{\"text\":\"good two\"}
{\"ts\":\"2026-05-04T01:24:00Z\"
{\"text\":\"\"}
{}
";
        std::fs::write(&path, raw).unwrap();
        let entries = load_stash_from(&path).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "good one");
        assert_eq!(entries[1].text, "good two");
    }

    #[test]
    fn clear_returns_zero_when_file_is_absent() {
        let (_tmp, path) = temp_stash_path();
        // Path doesn't exist yet.
        assert_eq!(clear_stash_at(&path).unwrap(), 0);
    }

    #[test]
    fn clear_returns_zero_when_file_is_empty() {
        let (_tmp, path) = temp_stash_path();
        std::fs::write(&path, "").unwrap();
        assert_eq!(clear_stash_at(&path).unwrap(), 0);
    }

    /// U01-m3: a file holding only unparseable lines still holds stashed
    /// text; `/stash clear` must leave it empty, not report success over it.
    #[test]
    fn clear_empties_a_file_of_malformed_lines() {
        let (_tmp, path) = temp_stash_path();
        std::fs::write(&path, "not json\n{\"ts\":1}\n").unwrap();
        assert_eq!(clear_stash_at(&path).unwrap(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), b"");
    }

    #[test]
    fn clear_drops_entries_and_reports_count() {
        let (_tmp, path) = temp_stash_path();
        push_stash_to(&path, "first").unwrap();
        push_stash_to(&path, "second").unwrap();
        push_stash_to(&path, "third").unwrap();
        let dropped = clear_stash_at(&path).expect("clear succeeds");
        assert_eq!(dropped, 3);
        // File still exists but is empty so subsequent loads come back clean.
        assert!(load_stash_from(&path).unwrap().is_empty());
    }

    #[test]
    fn capacity_preserves_every_draft_across_restart_and_rejection() {
        let (tmp, path) = temp_stash_path();
        for i in 0..MAX_STASH_ENTRIES {
            assert_eq!(
                push_stash_to(&path, &format!("draft {i}\nbody")).unwrap(),
                PushOutcome::Saved
            );
        }
        let saved = fs::read(&path).unwrap();
        let mut app = test_app(tmp.path());
        app.input = "incoming".into();
        finish_stash(&mut app, push_stash_to(&path, "incoming"));
        assert_eq!(app.input, "incoming");
        assert_eq!(
            app.status_toasts.back().unwrap().level,
            StatusToastLevel::Warning
        );
        assert_eq!(fs::read(&path).unwrap(), saved);
        let drafts = read_for_update(&path).unwrap();
        assert_eq!(drafts.len(), MAX_STASH_ENTRIES);
        for (i, draft) in drafts.iter().enumerate() {
            assert_eq!(draft.text, format!("draft {i}\nbody"));
        }
        assert_eq!(
            pop_stash_from(&path).unwrap().unwrap().0.text,
            "draft 199\nbody"
        );
        assert_eq!(
            push_stash_to(&path, "incoming").unwrap(),
            PushOutcome::Saved
        );
        assert_eq!(pop_stash_from(&path).unwrap().unwrap().0.text, "incoming");
        assert_eq!(
            pop_stash_from(&path).unwrap().unwrap().0.text,
            "draft 198\nbody"
        );
    }

    fn test_app(path: &Path) -> App {
        App::new(
            crate::tui::test_support::test_tui_options(path),
            &codewhale_runtime::config::Config::default(),
        )
    }

    #[test]
    fn unreadable_records_never_get_rewritten_by_push_or_pop() {
        let (_tmp, path) = temp_stash_path();
        for data in [
            b"{\"text\":\"good\"}\n\xff".as_slice(),
            b"{\"text\":\"good\"}\n{",
        ] {
            fs::write(&path, data).unwrap();
            assert!(push_stash_to(&path, "incoming").is_err());
            assert!(pop_stash_from(&path).is_err());
            assert_eq!(fs::read(&path).unwrap(), data);
        }
    }

    #[test]
    fn damaged_lines_move_aside_and_readable_drafts_keep_working() {
        let (tmp, path) = temp_stash_path();
        let bad: &[&[u8]] = &[b"\xff\xfe", b"{\"text\":\"cut", b"{\"ts\":\"later\"}"];
        let mut raw = b"{\"text\":\"one\",\"kept\":1}\n".to_vec();
        for line in bad {
            raw.extend_from_slice(line);
            raw.push(b'\n');
        }
        raw.extend_from_slice(b"{\"text\":\"two\"}");
        fs::write(&path, &raw).unwrap();
        assert_eq!(load_stash_from(&path).unwrap().len(), 2);

        let aside = set_damaged_aside_at(&path).unwrap().unwrap();
        let mut expected = bad.join(&b'\n');
        expected.push(b'\n');
        assert_eq!(fs::read(&aside).unwrap(), expected);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\"text\":\"one\",\"kept\":1}\n{\"text\":\"two\"}\n"
        );
        assert!(set_damaged_aside_at(&path).unwrap().is_none());
        assert_eq!(fs::read(&aside).unwrap(), expected);

        assert_eq!(push_stash_to(&path, "three").unwrap(), PushOutcome::Saved);
        for text in ["three", "two", "one"] {
            assert_eq!(pop_stash_from(&path).unwrap().unwrap().0.text, text);
        }

        fs::write(&path, b"again\n").unwrap();
        assert_eq!(set_damaged_aside_at(&path).unwrap().unwrap(), aside);
        expected.extend_from_slice(b"again\n");
        assert_eq!(fs::read(&aside).unwrap(), expected);
        let mut app = test_app(tmp.path());
        report_damaged(&mut app, &aside);
        let toast = app.status_toasts.back().unwrap();
        assert_eq!(toast.level, StatusToastLevel::Warning);
        assert!(toast.text.contains(DAMAGED_FILE_NAME));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_stash_is_updated_at_its_target() {
        let (tmp, link) = temp_stash_path();
        let target = tmp.path().join("dotfiles.jsonl");
        fs::write(&target, "{\"text\":\"old\"}\n").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let path = follow_stash_link(link.clone()).unwrap();
        assert_eq!(push_stash_to(&path, "new").unwrap(), PushOutcome::Saved);
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(load_stash_from(&target).unwrap().len(), 2);
    }

    #[test]
    fn stash_waits_for_a_pending_clipboard_read_before_parking_the_whole_draft() {
        use crate::tui::clipboard::{ClipboardContent, ClipboardHandler};
        use crate::tui::paste::{PasteSource, handle_paste};

        let (tmp, path) = temp_stash_path();
        let mut app = test_app(tmp.path());
        app.insert_str("prefix ");
        let (clipboard, reply) = ClipboardHandler::with_pending_read_for_test();
        app.clipboard = clipboard;
        assert!(handle_paste(&mut app, PasteSource::Shortcut));
        assert!(prepare_stash(&mut app).is_none());
        assert_eq!(app.input, "prefix ");
        assert!(paste::composer_paste_pending(&app));
        assert_eq!(
            app.status_toasts.back().unwrap().level,
            StatusToastLevel::Warning
        );

        reply
            .send(Some(ClipboardContent::Text("鲸\r\n  tail".into())))
            .unwrap();
        let text = prepare_stash(&mut app).unwrap();
        assert_eq!(text, "prefix 鲸\n  tail");
        finish_stash(&mut app, push_stash_to(&path, &text));
        assert_eq!(pop_stash_from(&path).unwrap().unwrap().0.text, text);
        assert!(!paste::composer_paste_pending(&app));
        assert!(app.input.is_empty());
    }

    #[test]
    fn stash_preserves_full_paste_through_a_failed_save_and_retry() {
        let (tmp, path) = temp_stash_path();
        let mut app = test_app(tmp.path());
        let full = "secretariat".repeat(1000);
        app.input = "truncated preview".into();
        app.oversized_paste_full_text = Some(full.clone());
        finish_stash(&mut app, Err(io::Error::other("write refused")));
        assert_eq!(app.input, "truncated preview");
        let result = push_stash_to(&path, &prepare_stash(&mut app).unwrap());
        finish_stash(&mut app, result);
        assert!(app.input.is_empty());
        assert_eq!(pop_stash_from(&path).unwrap().unwrap().0.text, full);
    }

    #[test]
    fn failed_storage_keeps_a_queued_edit_until_cancelled_or_saved() {
        use crate::tui::app::QueuedMessage;
        let (tmp, path) = temp_stash_path();
        let mut app = test_app(tmp.path());
        app.queue_message(QueuedMessage::new("original".into(), None));
        assert!(app.pop_last_queued_into_draft());
        app.input = "edited\ntext".into();
        let blocked = tmp.path().join("file");
        fs::write(&blocked, b"not a directory").unwrap();
        finish_stash(
            &mut app,
            push_stash_to(&blocked.join(STASH_FILE_NAME), "edited\ntext"),
        );
        assert_eq!(
            app.status_toasts.back().unwrap().level,
            StatusToastLevel::Error
        );
        assert_eq!(app.queued_draft.as_ref().unwrap().display, "original");
        assert_eq!(app.input, "edited\ntext");
        assert!(app.cancel_queued_draft_edit());
        assert_eq!(app.queued_messages.back().unwrap().display, "original");
        assert!(app.pop_last_queued_into_draft());
        app.input = "edited\ntext".into();
        finish_stash(&mut app, push_stash_to(&path, "edited\ntext"));
        assert!(app.input.is_empty());
        assert!(app.queued_draft.is_none());
        assert_eq!(app.queued_messages.back().unwrap().display, "original");
        assert_eq!(
            pop_stash_from(&path).unwrap().unwrap().0.text,
            "edited\ntext"
        );
    }

    #[test]
    fn diagnostic_stash_never_falls_back_to_a_legacy_deepseek_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let primary = tmp.path().join("isolated-codewhale").join(STASH_FILE_NAME);
        let legacy = tmp.path().join("ambient-deepseek").join(STASH_FILE_NAME);
        std::fs::create_dir_all(legacy.parent().expect("legacy parent")).expect("legacy parent");
        std::fs::write(&legacy, r#"{"text":"ambient draft"}"#).expect("legacy stash");

        let report = diagnostic_stash_report_at(primary.clone());

        assert_eq!(report.path.as_deref(), Some(primary.as_path()));
        assert!(!report.present);
        assert_eq!(report.count, 0);
        assert!(report.error.is_none());
        assert!(
            !primary.parent().expect("primary parent").exists(),
            "diagnostic lookup must not create an explicit state home"
        );
    }

    #[cfg(unix)]
    #[test]
    fn diagnostic_stash_rejects_a_symlink_leaf_without_following_it() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().expect("tempdir");
        let external = tmp.path().join("external-stash.jsonl");
        let primary = tmp.path().join("composer_stash.jsonl");
        std::fs::write(&external, r#"{"text":"external draft"}"#).expect("external stash");
        symlink(&external, &primary).expect("symlink stash");

        let report = diagnostic_stash_report_at(primary.clone());

        assert_eq!(report.path.as_deref(), Some(primary.as_path()));
        assert!(!report.present);
        assert_eq!(report.count, 0);
        assert!(
            report
                .error
                .as_deref()
                .is_some_and(|error| error.contains("symlink"))
        );
    }
}
