//! `sent.jsonl`: the last request bodies that left this process, kept so a
//! person can inspect the counts without saving per-request UUIDs.
//!
//! One line per body, either POSTed and accepted or written to the dry-run
//! sink. The file never leaves the machine and is deleted by opt-out.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::buffer;

/// Most bodies kept.
pub const SENT_MAX_RECORDS: usize = 20;

const SENT_MAX_BYTES: usize = 256 * 1024;

/// `sent.jsonl`.
#[must_use]
pub fn sent_path(root: &Path) -> PathBuf {
    root.join("sent.jsonl")
}

/// Where a recorded body went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SentMode {
    /// POSTed to the endpoint and accepted.
    Sent,
    /// Written to `dryrun.jsonl`; nothing was sent.
    DryRun,
}

/// One recorded request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentRecord {
    /// When it was recorded, RFC3339 UTC.
    pub at: String,
    /// Where it went.
    pub mode: SentMode,
    /// The body with a fixed placeholder for the schema 7 request UUID.
    pub body: String,
}

/// The recorded bodies, oldest first. Reads only; creates nothing.
#[must_use]
pub fn sent_records(root: &Path) -> Vec<SentRecord> {
    buffer::read_lines(&sent_path(root))
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

pub(crate) fn remember_under_lock(root: &Path, mode: SentMode, body: &str) {
    if buffer::tombstone_present(root) {
        return;
    }
    let record = SentRecord {
        at: crate::envelope::now_rfc3339(),
        mode,
        body: body.to_string(),
    };
    let Ok(line) = serde_json::to_string(&record) else {
        return;
    };
    if line.len() > SENT_MAX_BYTES {
        return;
    }
    let path = sent_path(root);
    let mut lines = buffer::read_lines(&path);
    lines.push(line);
    let size = |lines: &[String]| lines.iter().map(|line| line.len() + 1).sum::<usize>();
    while lines.len() > SENT_MAX_RECORDS || size(&lines) > SENT_MAX_BYTES {
        lines.remove(0);
    }
    let mut contents = lines.join("\n");
    contents.push('\n');
    let _ = buffer::rewrite(&path, contents.as_bytes());
}

pub(crate) fn remember(root: &Path, mode: SentMode, body: &str) {
    let _ = buffer::try_with_lock_in_turn(root, || {
        remember_under_lock(root, mode, body);
        Ok(())
    });
}
