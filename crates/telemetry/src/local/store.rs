//! `ledger.json` on disk: read, modify and write under the ordering lock.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;

use super::ledger::{Day, LEDGER_VERSION, Ledger};
use crate::buffer;

const MAX_LEDGER_BYTES: u64 = 256 * 1024;

/// `ledger.json`.
#[must_use]
pub fn ledger_path(root: &Path) -> PathBuf {
    root.join("ledger.json")
}

pub(crate) enum Stored {
    Missing,
    Unreadable,
    Ledger(Box<Ledger>),
}

pub(crate) fn read(root: &Path) -> Stored {
    let path = ledger_path(root);
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Stored::Missing,
        Err(_) => return Stored::Unreadable,
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_LEDGER_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_LEDGER_BYTES
    {
        return Stored::Unreadable;
    }
    match serde_json::from_slice::<Ledger>(&bytes) {
        Ok(ledger) if ledger.version == LEDGER_VERSION => Stored::Ledger(Box::new(ledger)),
        _ => Stored::Unreadable,
    }
}

/// How long a ledger update may wait for the ordering lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    /// Wait for another process, bounded. Startup only.
    Bounded,
    /// Wait for a sibling thread, never for another process.
    Turn,
}

/// Read the ledger, apply `change`, and write it back if it changed.
///
/// A missing ledger starts with `preexisting`. One that cannot be read is
/// replaced by a pre-existing ledger, because state was there before. Returns
/// `None`, having written nothing, when the tombstone is present or the lock is
/// held.
pub(crate) fn update<T>(
    root: &Path,
    wait: Wait,
    preexisting: bool,
    change: impl FnOnce(&mut Ledger) -> T,
) -> Option<T> {
    let operation = || -> Result<Option<T>> {
        if buffer::tombstone_present(root) {
            return Ok(None);
        }
        let (mut ledger, stored) = match read(root) {
            Stored::Ledger(ledger) => (*ledger.clone(), Some(*ledger)),
            Stored::Missing => (Ledger::created_today(preexisting), None),
            Stored::Unreadable => (Ledger::created_today(true), None),
        };
        let result = change(&mut ledger);
        if stored.as_ref() != Some(&ledger) {
            let mut body = serde_json::to_vec(&ledger)?;
            body.push(b'\n');
            buffer::rewrite(&ledger_path(root), &body)?;
        }
        Ok(Some(result))
    };
    match wait {
        Wait::Bounded => buffer::with_lock(root, operation).ok().flatten(),
        Wait::Turn => buffer::try_with_lock_in_turn(root, operation)
            .ok()
            .flatten()
            .flatten(),
    }
}

/// Whether this home held Codewhale telemetry state from before the ledger
/// existed: an install id file written before today, or a last version
/// recorded by a build that kept no ledger.
///
/// Only the install id file's modification time is read, never its contents.
pub(crate) fn had_prior_state(root: &Path) -> bool {
    let minted_before_today = match fs::metadata(buffer::install_id_path(root)) {
        Ok(metadata) => metadata
            .modified()
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .and_then(|age| Day::from_unix_secs(i64::try_from(age.as_secs()).ok()?))
            .is_none_or(|day| day < Day::today()),
        Err(_) => false,
    };
    let state = crate::envelope::read_state(root);
    minted_before_today || (state.last_version.is_some() && !state.ledger_aware)
}
