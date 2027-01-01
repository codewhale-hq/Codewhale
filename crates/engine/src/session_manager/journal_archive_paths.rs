use super::{JOURNAL_ARCHIVE_DIR, JOURNAL_ARCHIVE_SEGMENT_SUFFIX};
use std::io;
use std::path::{Component, Path, PathBuf};

pub(super) fn is_valid_journal_archive_session_id(id: &str) -> bool {
    if id.is_empty() || id.starts_with('.') {
        return false;
    }
    let mut components = Path::new(id).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

pub(super) fn journal_archive_path(sessions_dir: &Path, session_id: &str) -> io::Result<PathBuf> {
    let id = session_id.trim();
    if !is_valid_journal_archive_session_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid session id for journal archive",
        ));
    }
    Ok(sessions_dir
        .join(JOURNAL_ARCHIVE_DIR)
        .join(format!("{id}.jsonl")))
}

pub(super) fn journal_archive_segment_path(
    sessions_dir: &Path,
    session_id: &str,
    seq: u32,
) -> io::Result<PathBuf> {
    let id = session_id.trim();
    if !is_valid_journal_archive_session_id(id) || seq == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid session id or segment sequence for journal archive",
        ));
    }
    Ok(sessions_dir
        .join(JOURNAL_ARCHIVE_DIR)
        .join(format!("{id}.{seq:06}{JOURNAL_ARCHIVE_SEGMENT_SUFFIX}")))
}

pub(super) fn parse_journal_archive_filename(name: &str) -> Option<(String, Option<u32>)> {
    if name.starts_with('.') {
        return None;
    }
    if let Some(stem) = name.strip_suffix(JOURNAL_ARCHIVE_SEGMENT_SUFFIX) {
        let (session_id, seq_str) = stem.rsplit_once('.')?;
        if !is_valid_journal_archive_session_id(session_id)
            || seq_str.is_empty()
            || seq_str.len() > 10
            || !seq_str.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let seq = seq_str.parse::<u32>().ok().filter(|seq| *seq >= 1)?;
        return Some((session_id.to_string(), Some(seq)));
    }
    if let Some(session_id) = name.strip_suffix(".jsonl")
        && is_valid_journal_archive_session_id(session_id)
    {
        return Some((session_id.to_string(), None));
    }
    None
}
