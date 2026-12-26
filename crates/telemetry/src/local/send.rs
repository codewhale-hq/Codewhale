//! Building and delivering the schema 7 batch.
//!
//! This path never reads the persistent install identity. The batch envelope
//! mints its own random value per request ([`LocalBatch::new`]).

use super::ledger::{Day, Ledger, PendingFact};
use super::schema::{LOCAL_BATCH_MAX_EVENTS, LocalBatch, LocalEvent};
use super::sent::{self, SentMode};
use super::store::{self, Wait};
use super::{Local, apply, lock, note_events_dropped, now_ms};
use crate::actor::Context;
use crate::buffer;
use crate::client::{self, SendOutcome};

/// Which flush point is sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The end of this process's session: pending facts and its sums.
    Exit,
    /// A start that found facts an earlier process left: pending facts only.
    Recovery,
}

fn permitted(context: &Context) -> bool {
    crate::actor::destination_still_enabled(context) && !buffer::tombstone_present(&context.root)
}

fn release_reservation(ledger: &mut Ledger, reserved: &[PendingFact]) {
    for fact in &mut ledger.pending {
        if reserved.contains(fact) {
            fact.in_flight = None;
        }
    }
}

pub(crate) fn write_dry_run(root: &std::path::Path, receipt: &str) -> Option<SendOutcome> {
    buffer::append_header(root, &buffer::dryrun_path(root), receipt)
        .ok()?
        .then_some(SendOutcome::DryRun)
}

/// Send what this process may send now, in one request.
///
/// Consent and the tombstone are checked before anything is read and again
/// immediately before the request. Pending facts are marked in flight under
/// the ordering lock, and removed only when the request is accepted or written
/// to the dry-run sink. The session's sums go once and are never retried. A
/// health report rides along with other events and is never sent alone.
pub(crate) fn flush(local: &Local, context: &Context, kind: Kind) -> Option<SendOutcome> {
    if local.root != context.root {
        return None;
    }
    flush_with(
        local,
        &context.app_version,
        kind,
        || permitted(context),
        |body, receipt| {
            if !crate::decision::permission_still_enabled(
                context.config_path.as_deref(),
                &context.root,
            ) {
                return None;
            }
            match context.endpoint.as_deref() {
                Some(endpoint) => client::post_for_config(
                    endpoint,
                    &context.app_version,
                    body,
                    context.config_path.as_deref(),
                ),
                None => write_dry_run(&context.root, receipt),
            }
        },
    )
}

pub(crate) fn flush_with(
    local: &Local,
    app_version: &str,
    kind: Kind,
    permitted: impl Fn() -> bool,
    deliver: impl FnOnce(String, &str) -> Option<SendOutcome>,
) -> Option<SendOutcome> {
    if !permitted() {
        return None;
    }
    let turn = lock(&local.ledger_turn);
    let (ops, sums) = {
        let mut state = lock(&local.state);
        let ops = std::mem::take(&mut state.ops);
        let sums = if kind == Kind::Exit && !state.sums_sent {
            state.sums_sent = true;
            state
                .session
                .events(local.run_class, local.reports_person_facts())
        } else {
            Vec::new()
        };
        (ops, sums)
    };
    let offered = sums.len();
    let sums: Vec<LocalEvent> = sums.into_iter().filter(LocalEvent::is_bounded).collect();
    note_events_dropped(offered - sums.len());
    let health_delta = super::take_health_delta();
    let room = LOCAL_BATCH_MAX_EVENTS.saturating_sub(sums.len() + 1);
    let now_ms = now_ms();
    let today = Day::today();
    let taken = store::update(&local.root, Wait::Turn, local.preexisting, |ledger| {
        apply(ledger, local, &ops);
        ledger.health.add(&health_delta);
        let mark = ledger.fresh_mark(now_ms);
        let events = ledger.take_pending(
            local.surface,
            today,
            now_ms,
            room,
            Some(mark),
            (local.reports_activation(), local.reports_person_facts()),
        );
        let reserved = ledger
            .pending
            .iter()
            .filter(|fact| fact.in_flight == Some(mark))
            .cloned()
            .collect::<Vec<_>>();
        (events, mark, reserved)
    });
    drop(turn);
    let Some((mut events, mark, reserved)) = taken else {
        local.requeue(ops);
        super::restore_health_delta(&health_delta);
        return None;
    };
    events.extend(sums);
    let allowed = !events.is_empty() && permitted();
    let result = store::update(&local.root, Wait::Turn, local.preexisting, |ledger| {
        let mark = if reserved.is_empty() {
            ledger.fresh_mark(now_ms)
        } else {
            if !ledger
                .pending
                .iter()
                .filter(|fact| fact.in_flight == Some(mark))
                .eq(reserved.iter())
            {
                release_reservation(ledger, &reserved);
                return None;
            }
            mark
        };
        if !allowed {
            ledger.unmark(mark);
            return None;
        }
        let health = ledger.take_health();
        if let Some(counters) = health {
            events.push(LocalEvent::ClientHealth { counters });
        }
        let batch = LocalBatch::new(local.surface, app_version.to_string(), events);
        let delivered = (|| {
            if !batch.is_bounded() {
                return None;
            }
            let body = serde_json::to_string(&batch).ok()?;
            let receipt = batch.receipt()?;
            let outcome = deliver(body, &receipt)?;
            match outcome {
                SendOutcome::Accepted => {
                    sent::remember_under_lock(&local.root, SentMode::Sent, &receipt)
                }
                SendOutcome::DryRun => {
                    sent::remember_under_lock(&local.root, SentMode::DryRun, &receipt)
                }
                SendOutcome::Dropped => {}
            }
            Some(outcome)
        })();
        match delivered {
            Some(SendOutcome::Dropped) => ledger.release_mark(mark),
            Some(_) => {
                ledger.acknowledge_mark(mark);
                if let Some(health) = health {
                    ledger.clear_health(&health);
                }
            }
            None => ledger.unmark(mark),
        }
        delivered
    });
    if result.is_none() && !reserved.is_empty() {
        store::update(&local.root, Wait::Bounded, local.preexisting, |ledger| {
            release_reservation(ledger, &reserved);
        });
    }
    if result == Some(Some(SendOutcome::DryRun)) {
        buffer::enforce_ring(&local.root, &buffer::dryrun_path(&local.root));
    }
    result.flatten()
}
