//! Read-only views for "show me exactly what is sent".
//!
//! Nothing here arms telemetry, takes a lock, or creates a file.

use std::path::Path;

use super::ledger::Day;
use super::schema::LocalEvent;
use super::store::{self, Stored};
use crate::event::{Event, Surface};
use crate::{actor, buffer, spool};

pub use super::sent::{SENT_MAX_RECORDS, SentMode, SentRecord, sent_records};

/// Facts waiting in the ledger for one sender.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingFacts {
    /// The surface that may send these, or `None` when any surface may.
    pub sender: Option<Surface>,
    /// The events as the next flush from that sender would send them today.
    pub events: Vec<LocalEvent>,
}

/// The facts the ledger under `root` is waiting to send, grouped by sender.
///
/// Sums a running session keeps in memory are not here; they are added by that
/// session when it ends and appear in [`sent_records`] afterwards.
#[must_use]
pub fn pending_facts(root: &Path) -> Vec<PendingFacts> {
    let Stored::Ledger(ledger) = store::read(root) else {
        return Vec::new();
    };
    let today = Day::today();
    let mut senders: Vec<Option<Surface>> = Vec::new();
    for fact in &ledger.pending {
        if !senders.contains(&fact.surface) {
            senders.push(fact.surface);
        }
    }
    senders
        .into_iter()
        .filter_map(|sender| {
            let mut view = (*ledger).clone();
            view.pending.retain(|fact| fact.surface == sender);
            for fact in &mut view.pending {
                fact.in_flight = None;
            }
            let events = view.take_pending(
                sender.unwrap_or(Surface::Tui),
                today,
                0,
                usize::MAX,
                None,
                (true, true),
            );
            (!events.is_empty()).then_some(PendingFacts { sender, events })
        })
        .collect()
}

/// A session report saved on this machine that has not been sent.
#[derive(Debug, Clone, PartialEq)]
pub struct UnsentSession {
    /// The surface that recorded the session.
    pub surface: Surface,
    /// The Codewhale version that recorded it.
    pub app_version: String,
    /// Its events as they would be sent, without the envelope added at send time.
    pub events: Vec<Event>,
}

/// The session reports under `root` that have not been sent, including those of
/// sessions still running.
#[must_use]
pub fn unsent_sessions(root: &Path) -> Vec<UnsentSession> {
    if buffer::tombstone_present(root) {
        return Vec::new();
    }
    spool::data_files(root)
        .iter()
        .filter_map(|path| {
            let lines = buffer::read_lines(path);
            let (header, events) = lines.split_first()?;
            let context = serde_json::from_str::<spool::SpoolContext>(header).ok()?;
            let events = actor::parse_events(events);
            (context.is_sendable() && !events.is_empty()).then_some(UnsentSession {
                surface: context.surface,
                app_version: context.app_version,
                events,
            })
        })
        .collect()
}
