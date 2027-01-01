//! Default-on, user-disableable aggregate product usage counting for Codewhale.
//!
//! Payloads are defined in [`event`] and [`local::schema`]. The whole of what
//! decides whether it may send anything is [`decision`]. Nothing else in the
//! tree is permitted to construct a payload or to reach the wire, and nothing in
//! here reads a prompt, a completion, a tool argument, a file, a path, a git
//! remote, a branch, a custom or private model id, a provider table name, an MCP server name, an
//! approval rule, an error body, a panic message, or a credential.
//!
//! # The shape of the guarantee
//!
//! Permission is a **value**, not a convention. [`decide`] is the only constructor
//! of [`TelemetryConsent`]; [`init`] takes one by value and there is no
//! bool-taking sibling. Six init sites cannot each drift from the predicate,
//! because they never see the predicate.
//!
//! Arming is a **`OnceLock`**, consulted by every write path including
//! [`record_blocking`]. This matters because the process panic hook is installed
//! before the command line is even parsed, long before any config resolution: it
//! cannot consult a resolved value, but it can consult a lock that is by
//! construction empty until resolution completes. A disabled user's panic
//! therefore writes nothing and creates no directory.
//!
//! Arming also gives the process its own spool file and, when the machine was
//! opted out until now, deletes every spool left from before.
//!
//! # Failure posture
//!
//! Fail-open is absolute. Every fallible step ends in `.ok()?` or `let _ =`.
//! Nothing here returns an error to a caller, blocks a turn, blocks a tool, or
//! blocks process exit. Telemetry that costs a user their session is worse than
//! no telemetry.

#![deny(missing_docs)]

mod actor;
pub mod buffer;
pub mod client;
pub mod counters;
pub mod decision;
pub mod envelope;
pub mod event;
pub mod local;
mod managed;
pub mod notice;
pub mod spool;

#[cfg(test)]
mod tests;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub use actor::{BATCH_MAX_BYTES, BATCH_MAX_EVENTS, FlushOutcome};
pub use counters::{Counter, ErrorCounter, SessionCounters, TurnOutcome, TurnTokens};
pub use decision::{
    EndpointError, TELEMETRY_DIR, TelemetryConsent, TelemetryDecision, decide, decide_in_home,
    load_setup_state_for_decision, load_setup_state_for_decision_at, re_decide, validate_endpoint,
};
pub use envelope::reduce_panic_site;
pub use event::{
    Arch, Batch, ColdStartBucket, Counters, DurationBucket, Errors, Event, ExitClass, InstallKind,
    Libc, ModelCounters, NOTICE_VERSION, Os, ProductCounters, SCHEMA_VERSION, SessionSource,
    Surface, TurnWall,
};
pub use local::{FailureClass, Feature, ToolEnd, TurnReport};
pub use managed::{managed_telemetry_off, telemetry_off_for_run};

/// How long the shutdown flush may hold the process.
///
/// The terminal is still in alt-screen while this runs. The persistence actor's
/// unbounded `task.await` next door is not a pattern to copy: a hung TLS
/// handshake would hold a user's terminal past exit.
pub const SHUTDOWN_FLUSH_TIMEOUT: Duration = Duration::from_secs(3);

/// How long the send attempt on a terminating signal or a broken pipe may hold
/// the process.
///
/// Shorter than [`SHUTDOWN_FLUSH_TIMEOUT`] so that, run alongside the runtime's
/// two second signal drain, it fits inside the two second grace a supervisor
/// gives SIGTERM before it escalates.
pub const SIGNAL_FLUSH_TIMEOUT: Duration = Duration::from_millis(1500);

const COLD_START_UNSET: u64 = u64::MAX;

static COLD_START_MS: AtomicU64 = AtomicU64::new(COLD_START_UNSET);

/// Everything a write path needs once the process is armed.
struct Armed {
    handle: actor::Handle,
    context: actor::Context,
    root: std::path::PathBuf,
    spool: std::path::PathBuf,
    surface: Surface,
    started: Instant,
    exit_class: AtomicU8,
    session_end_recorded: AtomicBool,
    preexisting: bool,
    suppressed: AtomicBool,
}

/// The one gate. Unset means every write path is a hard no-op.
static ARMED: OnceLock<Armed> = OnceLock::new();

/// Arm telemetry for this process.
///
/// Takes [`TelemetryConsent`] **by value**: there is no way to call this without
/// having gone through [`decide`], and no overload that accepts a `bool`.
///
/// Idempotent — a second call is ignored, so a surface that dispatches twice
/// cannot start two writers against one buffer.
pub fn init(consent: TelemetryConsent) {
    if ARMED.get().is_some() {
        return;
    }
    let root = consent.root().to_path_buf();
    let observed_generation = consent.tombstone_generation().cloned();
    let config_path = consent.config_path().map(std::path::Path::to_path_buf);

    // Re-check durable permission under the same ordering lock as wipe. The
    // generation match prevents consent resolved before a newer opt-out from
    // clearing that opt-out; the fresh predicate preserves intentional
    // `config set telemetry true` re-enablement.
    if let Err(error) = buffer::arm(&root, observed_generation.as_ref(), || {
        decision::permission_still_enabled(config_path.as_deref(), &root)
    }) {
        tracing::debug!("telemetry could not prepare its buffer: {error}");
        return;
    }

    let preexisting = local::store::had_prior_state(&root);

    notice::show_startup_disclosure(consent.surface());

    let header = spool::SpoolContext::new(
        consent.surface(),
        APP_VERSION.to_string(),
        envelope::release_build_sha(),
        envelope::current_tty(),
    );
    let (spool_path, nonce) = spool::open(&root, &header);

    let context = actor::Context {
        root: root.clone(),
        endpoint: consent.endpoint().map(str::to_string),
        surface: consent.surface(),
        config_path: consent.config_path().map(std::path::Path::to_path_buf),
        app_version: APP_VERSION.to_string(),
        git_sha: envelope::release_build_sha(),
        tty: envelope::current_tty(),
        spool: spool_path.clone(),
        nonce,
    };
    actor::spawn_recovery(context.clone());

    let _ = ARMED.set(Armed {
        handle: actor::Handle::spawn(context.clone()),
        context,
        root: root.clone(),
        spool: spool_path,
        surface: consent.surface(),
        started: Instant::now(),
        exit_class: AtomicU8::new(ExitClass::Clean.as_u8()),
        session_end_recorded: AtomicBool::new(false),
        preexisting,
        suppressed: AtomicBool::new(false),
    });

    record_install_or_upgrade(&root);
}

/// Note that this binary's version differs from the one last seen on this
/// machine, at most once per version.
///
/// The previous version comes from `$CODEWHALE_HOME/telemetry/state.json` and
/// from nowhere else. Session history and config mtimes would answer the same
/// question and carry a different privacy contract; reading them here would put
/// this crate one refactor away from the thread store.
///
/// The state file is updated before the event is queued, so a process that dies
/// between the two reports nothing rather than reporting the same upgrade on
/// every launch.
fn record_install_or_upgrade(root: &std::path::Path) {
    let current = APP_VERSION;
    let mut state = envelope::read_state(root);
    if state.last_version.as_deref() == Some(current) {
        return;
    }
    let kind = match state.last_version.as_deref() {
        None => InstallKind::Install,
        Some(previous) if version_is_older(previous, current) => InstallKind::Upgrade,
        Some(_) => InstallKind::Downgrade,
    };
    let previous_version = state.last_version.clone();
    state.ledger_aware |= previous_version.is_none();
    state.schema_version = SCHEMA_VERSION;
    state.last_version = Some(current.to_string());
    if envelope::write_state(root, &state).is_err() {
        // Nothing was recorded, so the next launch will try again. Emitting
        // without the write would re-report the same upgrade forever.
        return;
    }
    record(Event::InstallOrUpgrade {
        kind,
        previous_version,
    });
}

const APP_VERSION: &str = match option_env!("CODEWHALE_NIGHTLY_VERSION") {
    Some(nightly) => nightly,
    None => env!("CARGO_PKG_VERSION"),
};

/// Compare two dotted release numbers, ignoring any pre-release suffix except
/// a nightly date, which orders two nightlies and puts both before the release.
///
/// Deliberately not a semver dependency: the only question asked is which of
/// install / upgrade / downgrade to name, and a version this crate cannot parse
/// answers "not older", which reports a downgrade — the conservative direction,
/// since it never invents an upgrade that did not happen.
fn version_is_older(previous: &str, current: &str) -> bool {
    fn parts(value: &str) -> Vec<u64> {
        value
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or_default())
            .collect()
    }
    let (previous_date, current_date) = (nightly_date(previous), nightly_date(current));
    let (previous, current) = (parts(previous), parts(current));
    let width = previous.len().max(current.len());
    for index in 0..width {
        let left = previous.get(index).copied().unwrap_or_default();
        let right = current.get(index).copied().unwrap_or_default();
        if left != right {
            return left < right;
        }
    }
    previous_date < current_date
}

fn nightly_date(value: &str) -> u64 {
    value
        .split_once("-nightly.")
        .and_then(|(_, date)| date.parse().ok())
        .unwrap_or(u64::MAX)
}

/// Whether this process is armed. Every write path checks this first.
#[must_use]
pub fn is_armed() -> bool {
    ARMED.get().is_some()
}

/// This process's session accumulators.
///
/// Deliberately **not** behind the arming gate. Every bump is a relaxed atomic
/// increment on a counter that never leaves this process unless [`init`] was
/// reached, so gating them would buy nothing and would put an `is_armed()`
/// branch on eleven hot call sites. The gate that matters is on the write
/// paths, and a snapshot of these numbers only ever reaches a payload through
/// one.
pub fn session_counters() -> &'static SessionCounters {
    static COUNTERS: OnceLock<SessionCounters> = OnceLock::new();
    COUNTERS.get_or_init(SessionCounters::default)
}

/// Queue an event for the writer thread.
///
/// Non-blocking, and a no-op when unarmed.
pub fn record(event: Event) {
    let Some(armed) = ARMED.get() else {
        return;
    };
    armed.handle.record(event);
}

/// Write an event synchronously, without the writer thread.
///
/// The synchronous escape hatch for the three paths where the async world is
/// gone or going: the panic hook, `record_caught_panic`, and the signal task
/// immediately before `std::process::exit`. One `O_APPEND` `write(2)` under
/// `PIPE_BUF`, a `sync_data`, and return — microseconds.
///
/// The append takes the shared privacy lock with `try_write()`, never a blocking
/// acquisition. If the actor, a wipe, or another Codewhale process sharing
/// `CODEWHALE_HOME` holds it, the event is dropped immediately. This preserves
/// the panic/SIGINT liveness contract without allowing a write to race past a
/// completed opt-out.
///
/// A no-op when unarmed, which is what makes a disabled user's panic write
/// nothing and create no directory.
pub fn record_blocking(event: Event) {
    let Some(armed) = ARMED.get() else {
        return;
    };
    let Ok(line) = serde_json::to_string(&event) else {
        return;
    };
    let _ = buffer::append(&armed.root, &armed.spool, &line);
}

/// Record how this process is ending.
///
/// Set by the panic hook, by the signal task before `std::process::exit`, and on
/// the clean path from the run's termination reason. **Never derived from an
/// exit code**.
pub fn set_exit_class(class: ExitClass) {
    let Some(armed) = ARMED.get() else {
        return;
    };
    armed.exit_class.store(class.as_u8(), Ordering::Relaxed);
}

/// The exit class recorded so far. `Clean` when unarmed or unset.
#[must_use]
pub fn exit_class() -> ExitClass {
    ARMED.get().map_or(ExitClass::Clean, |armed| {
        ExitClass::from_u8(armed.exit_class.load(Ordering::Relaxed))
    })
}

/// Report how long the interactive event loop took to start. The terminal UI is
/// the only caller; every other surface leaves the cold-start bucket absent.
pub fn set_cold_start_ms(millis: u64) {
    let _ = COLD_START_MS.compare_exchange(
        COLD_START_UNSET,
        millis,
        Ordering::Relaxed,
        Ordering::Relaxed,
    );
}

/// Build `session_end` from what this process actually accumulated.
///
/// The exit class is read from the process-wide atomic and never derived from
/// an exit code. Building the event writes nothing; an unarmed process reports a
/// zero duration and nothing reaches a sink.
#[must_use]
pub fn session_end_event() -> Event {
    let counters = session_counters();
    let cold_start = COLD_START_MS.load(Ordering::Relaxed);
    Event::SessionEnd {
        duration_bucket: DurationBucket::from_secs(
            ARMED
                .get()
                .map_or(0, |armed| armed.started.elapsed().as_secs()),
        ),
        exit_class: exit_class(),
        cold_start_bucket: (cold_start != COLD_START_UNSET)
            .then(|| ColdStartBucket::from_millis(cold_start)),
        providers: counters.providers(),
        counters: counters.counters(),
        errors: counters.errors(),
        turn_wall: counters.turn_wall(),
    }
}

/// Queue this session's usage rows and `session_end` once.
///
/// Whichever of the clean path, the signal path or a broken pipe gets here
/// first reports; later callers do nothing, so one session never ends twice.
/// A no-op when unarmed.
///
/// Once local aggregates are started, a service process that is
/// restart-looping reports nothing: once three runs
/// within an hour have each exited with an error inside a minute of starting,
/// a further such run discards its own spool and is only counted locally.
pub fn record_session_end() {
    let Some(armed) = ARMED.get() else {
        return;
    };
    if armed.session_end_recorded.swap(true, Ordering::AcqRel) {
        return;
    }
    if local::is_active()
        && local::restart_loop_suppresses(
            &armed.root,
            armed.surface,
            armed.preexisting,
            exit_class(),
            armed.started.elapsed(),
        )
    {
        armed.suppressed.store(true, Ordering::Release);
        let _ = spool::take_own(&armed.root, &armed.spool);
        return;
    }
    for event in session_counters().usage_events() {
        record(event);
    }
    record(session_end_event());
}

/// Close the session synchronously, for a path that cannot wait for the writer.
///
/// States `class`, then appends the usage rows and `session_end` to the local
/// buffer with the same lock-free-for-the-caller write as [`record_blocking`].
/// A no-op when unarmed, and a no-op for the events when the session already
/// ended.
pub fn record_session_end_blocking(class: ExitClass) {
    let Some(armed) = ARMED.get() else {
        return;
    };
    set_exit_class(class);
    if armed.session_end_recorded.swap(true, Ordering::AcqRel) {
        return;
    }
    for event in session_counters().usage_events() {
        record_blocking(event);
    }
    record_blocking(session_end_event());
}

/// One bounded network attempt for a process that is being terminated.
///
/// Runs the ordinary flush, so consent, the opt-out tombstone and the run kill
/// switch are re-checked immediately beforehand and a person who has opted out
/// sends nothing. Short CLI commands stay disk-only. Never retried, and the
/// caller is released after `deadline` whether or not the request finished.
#[must_use]
pub fn flush_for_termination(deadline: Duration) -> FlushOutcome {
    let Some(armed) = ARMED.get() else {
        return FlushOutcome::Empty;
    };
    if armed.surface == Surface::Cli {
        return FlushOutcome::Buffered;
    }
    if armed.suppressed.load(Ordering::Acquire) {
        return FlushOutcome::Suppressed;
    }
    armed.handle.shutdown(deadline)
}

/// Record the session end and make the one bounded send attempt, for a process
/// that is about to be ended by a signal. Returns [`FlushOutcome::Empty`] when
/// unarmed.
pub fn report_termination(class: ExitClass, deadline: Duration) -> FlushOutcome {
    record_session_end_blocking(class);
    flush_for_termination(deadline)
}

/// Final flush, then stop the writer thread.
///
/// Returns [`FlushOutcome::Empty`] when unarmed.
pub fn shutdown_blocking(deadline: Duration) -> FlushOutcome {
    ARMED.get().map_or(FlushOutcome::Empty, |armed| {
        if armed.suppressed.load(Ordering::Acquire) {
            return FlushOutcome::Suppressed;
        }
        armed.handle.shutdown(deadline)
    })
}

/// Persist every queued event locally, then stop the writer without networking.
///
/// With an explicitly empty endpoint this finalizes the local dry-run batch.
/// With a configured endpoint it leaves events in the pending buffer for the
/// next full flush. Returns [`FlushOutcome::Empty`] when unarmed.
///
/// This joins the writer instead of racing it (#6269). The local path seals
/// at most a consent re-check, a tombstone probe, and one fsync append —
/// bounded disk work with no network in it. A deadline here buys nothing the
/// rest of the CLI does not already forgo: startup reads config from the
/// same disk with no timeout either. The writer always acknowledges, even on
/// panic, so the only fail-open outcome is a writer that is already gone.
/// Only the network flush keeps a deadline.
#[must_use]
pub fn persist_local_blocking() -> FlushOutcome {
    ARMED
        .get()
        .map_or(FlushOutcome::Empty, |armed| armed.handle.persist_local())
}
