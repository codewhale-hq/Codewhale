//! Local aggregates: bounded facts and sums that carry no installation
//! identifier.
//!
//! The device keeps a small ledger ([`store::ledger_path`]) of which days and
//! milestones it already reported, and each process keeps its own sums in
//! memory. At a flush point both go out in one schema 7 batch whose
//! `install_id` is a random value minted for that request alone.
//!
//! Every function a call site uses is cheap and infallible, and does nothing
//! unless [`session_started`] ran in an armed process on a surface that keeps
//! a ledger. Short `cli` commands never get that far, so they never create,
//! read or send any of this.

pub mod inspect;
pub(crate) mod ledger;
pub mod run_class;
pub mod schema;
pub(crate) mod send;
pub mod sent;
mod session;
pub(crate) mod store;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::hash::{Hash as _, Hasher as _};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use schema::{
    Answer, FailureClass, Feature, FeatureStage, HealthCounters, LOCAL_NOTICE_VERSION,
    LOCAL_SCHEMA_VERSION, Level, LocalBatch, LocalEvent, ModelOutcomeCounters, OutcomeCounters,
    PickerCounters, Prompt, Reason, RunClass, Scope, Stage, is_local_surface,
};
pub use session::{RECOVERY_WINDOW, ToolEnd, TurnReport};

use self::ledger::{Day, Ledger};
use self::session::Session;
use self::store::Wait;
use crate::counters::{Counter, TurnOutcome};
use crate::event::{ExitClass, SessionSource, Surface};

/// An optional question is shown at most once in this many days per home.
pub const PROMPT_INTERVAL_DAYS: i64 = 30;

/// A service run that exits with an error sooner than this is a short run.
pub const SHORT_RUN: Duration = Duration::from_secs(60);

const MAX_QUEUED_OPS: usize = 64;

#[derive(Debug, Clone, Copy)]
enum Op {
    Active {
        level: Level,
        day: Day,
    },
    Stage {
        stage: Stage,
        now_sec: i64,
        day: Day,
    },
    FailedTurn,
    Feature {
        feature: Feature,
        day: Day,
    },
    Feedback {
        prompt: Prompt,
        answer: Answer,
        reason: Option<Reason>,
        day: Day,
    },
    PromptShown {
        prompt: Prompt,
        day: Day,
    },
}

#[derive(Debug)]
struct State {
    session: Session,
    ops: Vec<Op>,
    engaged_day: Option<Day>,
    features_day: Option<Day>,
    features_seen: u16,
    first_turn_submitted: bool,
    activation_open: bool,
    sums_sent: bool,
    prompts: BTreeMap<Prompt, Day>,
}

#[derive(Debug)]
pub(crate) struct Local {
    root: PathBuf,
    surface: Surface,
    run_class: RunClass,
    preexisting: bool,
    state: Mutex<State>,
    ledger_turn: Mutex<()>,
}

static LOCAL: OnceLock<Arc<Local>> = OnceLock::new();

static EVENTS_DROPPED: AtomicU32 = AtomicU32::new(0);
static SPOOLS_RECOVERED: AtomicU32 = AtomicU32::new(0);
static SPOOLS_EXPIRED: AtomicU32 = AtomicU32::new(0);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unix_now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn now_ms() -> u64 {
    u64::try_from(unix_now().as_millis()).unwrap_or(u64::MAX)
}

fn now_sec() -> i64 {
    i64::try_from(unix_now().as_secs()).unwrap_or(i64::MAX)
}

pub(crate) fn note_events_dropped(count: usize) {
    EVENTS_DROPPED.fetch_add(u32::try_from(count).unwrap_or(u32::MAX), Ordering::Relaxed);
}

pub(crate) fn note_spools_recovered(count: usize) {
    SPOOLS_RECOVERED.fetch_add(u32::try_from(count).unwrap_or(u32::MAX), Ordering::Relaxed);
}

pub(crate) fn note_spool_expired() {
    SPOOLS_EXPIRED.fetch_add(1, Ordering::Relaxed);
}

fn take_health_delta() -> HealthCounters {
    HealthCounters {
        events_dropped: EVENTS_DROPPED.swap(0, Ordering::Relaxed),
        spools_recovered: SPOOLS_RECOVERED.swap(0, Ordering::Relaxed),
        spools_expired: SPOOLS_EXPIRED.swap(0, Ordering::Relaxed),
        ..HealthCounters::default()
    }
}

fn restore_health_delta(delta: &HealthCounters) {
    EVENTS_DROPPED.fetch_add(delta.events_dropped, Ordering::Relaxed);
    SPOOLS_RECOVERED.fetch_add(delta.spools_recovered, Ordering::Relaxed);
    SPOOLS_EXPIRED.fetch_add(delta.spools_expired, Ordering::Relaxed);
}

fn apply(ledger: &mut Ledger, local: &Local, ops: &[Op]) {
    for op in ops {
        match *op {
            Op::Active { level, day } => {
                ledger.mark_active(local.surface, level, local.run_class, day);
            }
            Op::Stage {
                stage,
                now_sec,
                day,
            } if local.reports_activation() => {
                ledger.mark_stage(local.surface, local.run_class, stage, now_sec, day);
            }
            Op::FailedTurn if local.reports_activation() => {
                ledger.note_failed_turn(local.run_class);
            }
            Op::Feature { feature, day } => {
                ledger.mark_feature(local.surface, local.run_class, feature, day);
            }
            Op::Feedback {
                prompt,
                answer,
                reason,
                day,
            } if local.reports_person_facts() => {
                ledger.add_feedback(local.surface, prompt, answer, reason, day);
            }
            Op::PromptShown { prompt, day } if local.reports_person_facts() => {
                ledger.prompts.insert(prompt, day);
            }
            Op::Stage { .. } | Op::FailedTurn | Op::Feedback { .. } | Op::PromptShown { .. } => {}
        }
    }
}

impl Local {
    /// Whether this Engine reports first-use milestones itself. One launched
    /// by an application leaves them to the application window.
    pub(crate) fn reports_activation(&self) -> bool {
        !matches!(
            self.surface,
            Surface::Desktop | Surface::WebApp | Surface::VscodeExtension
        )
    }

    /// Whether this Engine reports what a person did at its own interface:
    /// picker counts and feedback answers. Only the interactive terminal UI
    /// does; an application window reports its own.
    pub(crate) fn reports_person_facts(&self) -> bool {
        self.surface == Surface::Tui && self.run_class == RunClass::Interactive
    }

    pub(crate) fn start(
        root: PathBuf,
        surface: Surface,
        run_class: RunClass,
        preexisting: bool,
        started: Instant,
    ) -> Arc<Self> {
        let today = Day::today();
        Arc::new(Self {
            root,
            surface,
            run_class,
            preexisting,
            state: Mutex::new(State {
                session: Session::new(started),
                ops: vec![
                    Op::Active {
                        level: Level::Launch,
                        day: today,
                    },
                    Op::Stage {
                        stage: Stage::FirstLaunch,
                        now_sec: now_sec(),
                        day: today,
                    },
                ],
                engaged_day: None,
                features_day: None,
                features_seen: 0,
                first_turn_submitted: false,
                activation_open: false,
                sums_sent: false,
                prompts: BTreeMap::new(),
            }),
            ledger_turn: Mutex::new(()),
        })
    }

    fn requeue(&self, ops: Vec<Op>) {
        let mut state = lock(&self.state);
        let mut merged = ops;
        merged.append(&mut state.ops);
        if merged.len() > MAX_QUEUED_OPS {
            let surplus = merged.len() - MAX_QUEUED_OPS;
            merged.drain(..surplus);
            note_events_dropped(surplus);
        }
        state.ops = merged;
    }

    /// Write every queued ledger change. Returns whether the ledger already
    /// held facts this surface could send, or `None` when nothing was written.
    pub(crate) fn drain(&self, wait: Wait) -> Option<bool> {
        let _turn = lock(&self.ledger_turn);
        let ops = std::mem::take(&mut lock(&self.state).ops);
        let now_ms = now_ms();
        let result = store::update(&self.root, wait, self.preexisting, |ledger| {
            let leftovers = ledger.has_sendable(self.surface, now_ms)
                && (!matches!(self.surface, Surface::Serve | Surface::McpServer)
                    || !ledger.in_restart_loop(now_sec()));
            apply(ledger, self, &ops);
            let activation_open = self.reports_activation()
                && !ledger.preexisting
                && !ledger
                    .activation
                    .get(&self.run_class)
                    .is_some_and(|state| state.done.contains(&Stage::FirstTurnOk));
            (leftovers, activation_open, ledger.prompts.clone())
        });
        match result {
            Some((leftovers, activation_open, prompts)) => {
                let mut state = lock(&self.state);
                state.activation_open = activation_open;
                state.prompts = prompts;
                Some(leftovers)
            }
            None => {
                self.requeue(ops);
                None
            }
        }
    }

    fn kick(self: &Arc<Self>) {
        let local = Arc::clone(self);
        if let Err(error) = std::thread::Builder::new()
            .name("codewhale-telemetry-ledger".to_string())
            .spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    local.drain(Wait::Turn);
                }));
            })
        {
            tracing::debug!("telemetry ledger worker unavailable: {error}");
        }
    }

    pub(crate) fn turn_submitted(self: &Arc<Self>) {
        let today = Day::today();
        let queued = {
            let mut state = lock(&self.state);
            state.session.turn_submitted(Instant::now());
            let mut queued = false;
            if state.engaged_day != Some(today) {
                state.engaged_day = Some(today);
                for level in [Level::Launch, Level::Engaged] {
                    state.ops.push(Op::Active { level, day: today });
                }
                queued = true;
            }
            if !state.first_turn_submitted {
                state.first_turn_submitted = true;
                state.ops.push(Op::Stage {
                    stage: Stage::FirstTurnSubmitted,
                    now_sec: now_sec(),
                    day: today,
                });
                queued = true;
            }
            queued
        };
        if queued {
            self.kick();
        }
    }

    pub(crate) fn turn_finished(self: &Arc<Self>, report: &TurnReport<'_>) {
        let queued = {
            let mut state = lock(&self.state);
            state.session.turn_finished(report, Instant::now());
            match report.outcome {
                TurnOutcome::Failed if state.activation_open => {
                    state.ops.push(Op::FailedTurn);
                    true
                }
                TurnOutcome::Ok if state.activation_open => {
                    state.activation_open = false;
                    state.ops.push(Op::Stage {
                        stage: Stage::FirstTurnOk,
                        now_sec: now_sec(),
                        day: Day::today(),
                    });
                    true
                }
                _ => false,
            }
        };
        if queued {
            self.kick();
        }
    }

    pub(crate) fn tool_finished(self: &Arc<Self>, name: &str, is_mcp: bool, end: ToolEnd) {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (name, is_mcp).hash(&mut hasher);
        let code_mode = !is_mcp && matches!(name, "execute_tools" | "code_execution");
        lock(&self.state)
            .session
            .tool_finished(hasher.finish(), end, code_mode);
        if let Some(feature) = feature_for_tool(name, is_mcp) {
            self.feature_used(feature);
        }
    }

    pub(crate) fn feature_used(self: &Arc<Self>, feature: Feature) {
        let today = Day::today();
        let bit = 1u16
            << Feature::ALL
                .iter()
                .position(|known| *known == feature)
                .unwrap_or(0);
        {
            let mut state = lock(&self.state);
            if state.features_day != Some(today) {
                state.features_day = Some(today);
                state.features_seen = 0;
            }
            if state.features_seen & bit != 0 {
                return;
            }
            state.features_seen |= bit;
            state.ops.push(Op::Feature {
                feature,
                day: today,
            });
        }
        self.kick();
    }

    pub(crate) fn feedback(
        self: &Arc<Self>,
        prompt: Prompt,
        answer: Answer,
        reason: Option<Reason>,
    ) {
        lock(&self.state).ops.push(Op::Feedback {
            prompt,
            answer,
            reason,
            day: Day::today(),
        });
        self.kick();
    }

    pub(crate) fn prompt_due(&self, prompt: Prompt) -> bool {
        let today = Day::today();
        self.reports_person_facts()
            && !crate::buffer::tombstone_present(&self.root)
            && lock(&self.state)
                .prompts
                .get(&prompt)
                .is_none_or(|shown| today.days_since(*shown).abs() >= PROMPT_INTERVAL_DAYS)
    }

    pub(crate) fn prompt_shown(self: &Arc<Self>, prompt: Prompt) {
        let today = Day::today();
        {
            let mut state = lock(&self.state);
            state.prompts.insert(prompt, today);
            state.ops.push(Op::PromptShown { prompt, day: today });
        }
        self.kick();
    }

    pub(crate) fn with_session<T>(&self, change: impl FnOnce(&mut Session) -> T) -> T {
        change(&mut lock(&self.state).session)
    }
}

/// Whether this process keeps local aggregates.
#[must_use]
pub fn is_active() -> bool {
    LOCAL.get().is_some()
}

/// The run class this process reports under, when it keeps local aggregates.
#[must_use]
pub fn run_class() -> Option<RunClass> {
    LOCAL.get().map(|local| local.run_class)
}

/// Begin local aggregates for this process: decide the run class, and mark
/// today's launch tracks and the first-launch milestone in the ledger.
///
/// Called once, right after [`crate::init`]. A no-op when the process is not
/// armed and on surfaces that keep no ledger, which includes every short `cli`
/// command.
pub fn session_started(source: SessionSource) {
    let Some(armed) = crate::ARMED.get() else {
        return;
    };
    if !is_local_surface(armed.surface) || LOCAL.get().is_some() {
        return;
    }
    let run_class = run_class::detect(armed.surface, source, armed.context.config_path.as_deref());
    let local = Local::start(
        armed.root.clone(),
        armed.surface,
        run_class,
        armed.preexisting,
        armed.started,
    );
    if LOCAL.set(Arc::clone(&local)).is_err() {
        return;
    }
    if local.drain(Wait::Bounded) == Some(true) {
        let context = armed.context.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("codewhale-telemetry-local-recover".to_string())
            .spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    send::flush(&local, &context, send::Kind::Recovery);
                }));
            })
        {
            tracing::debug!("telemetry local-recover worker unavailable: {error}");
        }
    }
}

pub(crate) fn flush_at_exit(context: &crate::actor::Context) {
    if let Some(local) = LOCAL.get() {
        send::flush(local, context, send::Kind::Exit);
    }
}

/// A top-level turn was submitted. Marks today's engaged tracks on the first
/// one of each UTC day, and the first-turn milestone once.
pub fn turn_submitted() {
    if let Some(local) = LOCAL.get() {
        local.turn_submitted();
    }
}

/// A top-level turn finished.
pub fn turn_finished(report: TurnReport<'_>) {
    if let Some(local) = LOCAL.get() {
        local.turn_finished(&report);
    }
}

/// The feature a tool call counts towards, if any.
///
/// The mapping is closed here so a call site passes a tool name and cannot
/// invent a feature. An MCP tool counts as `mcp` whatever it is called.
#[must_use]
pub fn feature_for_tool(name: &str, is_mcp: bool) -> Option<Feature> {
    if is_mcp {
        return Some(Feature::Mcp);
    }
    match name {
        "execute_tools" | "code_execution" => Some(Feature::CodeMode),
        "web_search" | "fetch_url" | "web.run" => Some(Feature::WebSearch),
        "memory_search" | "remember" => Some(Feature::Memory),
        "todo_write" => Some(Feature::Plan),
        "review" => Some(Feature::Review),
        _ => None,
    }
}

/// A tool call finished. The name is used to match a later call of the same
/// tool within the turn and to decide a feature; it is never stored or sent.
pub fn tool_finished(name: &str, is_mcp: bool, end: ToolEnd) {
    if let Some(local) = LOCAL.get() {
        local.tool_finished(name, is_mcp, end);
    }
}

/// A feature was used. Reported once per UTC day and run class.
pub fn feature_used(feature: Feature) {
    if let Some(local) = LOCAL.get() {
        local.feature_used(feature);
    }
}

pub(crate) fn counter_bumped(counter: Counter) {
    let feature = match counter {
        Counter::FleetDispatch => Feature::Fleet,
        Counter::SubagentSpawn => Feature::Agent,
        Counter::MemorySearch => Feature::Memory,
        _ => return,
    };
    feature_used(feature);
}

/// A code-mode tool is in this session's tool catalog.
pub fn code_mode_offered() {
    if let Some(local) = LOCAL.get() {
        local.with_session(Session::code_mode_offered);
    }
}

/// The provider list was shown once and has closed, with or without an
/// explicit selection. No provider name is taken.
pub fn picker_closed(selected: bool) {
    if let Some(local) = LOCAL.get() {
        local.with_session(|session| session.picker_closed(selected));
    }
}

/// Record one answer to an optional question. A reason is kept only with a
/// "no".
pub fn feedback(prompt: Prompt, answer: Answer, reason: Option<Reason>) {
    if let Some(local) = LOCAL.get() {
        local.feedback(prompt, answer, reason);
    }
}

/// Whether `prompt` may be shown now: local aggregates are on and it was not
/// shown on this home in the last [`PROMPT_INTERVAL_DAYS`] days.
#[must_use]
pub fn feedback_prompt_due(prompt: Prompt) -> bool {
    LOCAL.get().is_some_and(|local| local.prompt_due(prompt))
}

/// Note that `prompt` was shown today.
pub fn feedback_prompt_shown(prompt: Prompt) {
    if let Some(local) = LOCAL.get() {
        local.prompt_shown(prompt);
    }
}

/// Whether a service run that is ending now should go unreported because the
/// process is restart-looping.
///
/// A service process that exits with an error within [`SHORT_RUN`] of its start
/// is noted in the ledger. Once three such exits fall inside one hour, later
/// ones are not reported and are counted in `restart_loop_suppressed`; the
/// first three are reported, so the failure stays visible.
pub(crate) fn restart_loop_suppresses(
    root: &std::path::Path,
    surface: Surface,
    preexisting: bool,
    exit_class: ExitClass,
    ran_for: Duration,
) -> bool {
    if !matches!(surface, Surface::Serve | Surface::McpServer)
        || exit_class != ExitClass::Error
        || ran_for >= SHORT_RUN
    {
        return false;
    }
    let now = now_sec();
    store::update(root, Wait::Turn, preexisting, |ledger| {
        ledger.note_short_error_exit(now)
    })
    .unwrap_or(false)
}
