//! Native git status / worktree surface for the TUI chrome.
//!
//! Cached and non-blocking: probes run off the render path on a background
//! thread and the renderer only ever reads [`cached_status`].
//!
//! Repository identity, origin, branch, tracking and status use bounded gix
//! reads. Unsupported layouts retain the Git compatibility path.
//!
//! The worktree list is read in process through `gix`
//! ([`codewhale_util::git_metadata::read_worktrees`]): it starts no `git`
//! and takes no lock. It runs on a worker thread under the same timeout, one
//! per repository, and is cancelled when the timeout passes. When gix cannot
//! read the whole list, for example in a repository trusted only through
//! `safe.directory` or with a linked worktree it cannot open, the probe falls
//! back to `git worktree list --porcelain`. A read that timed out or was
//! refused by the metadata size bounds does not fall back. A list that could
//! not be read is reported in [`GitStatusSnapshot::worktrees_error`], next to
//! the last list read for that repository.
//!
//! This module owns capability and state outside the renderer so
//! `widgets/mod.rs` / `ui.rs` stay projection-only.

use codewhale_dependencies::{ExternalTool, Git, run_bounded_git_with_timeout};
use codewhale_util::git_metadata::{self, GitReadError, GitWorktree};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

/// Snapshot of repository status for chrome / worktree manager.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitStatusSnapshot {
    pub root: Option<PathBuf>,
    pub repository_name: Option<String>,
    pub branch: Option<String>,
    /// `owner/name` when `origin` resolves to a recognised forge, from the
    /// one normalizer that owns that judgement
    /// ([`normalize_observed_git_repo`]): paths,
    /// credentials, and unknown hosts are dropped rather than displayed.
    /// Cached here so chrome can name the repository without probing on the
    /// render path.
    pub remote_slug: Option<String>,
    pub dirty: bool,
    pub ahead: u32,
    pub behind: u32,
    /// Whether the branch tracks an upstream; `ahead`/`behind` mean nothing
    /// without one.
    pub has_upstream: bool,
    /// `branch` holds a short commit id because HEAD is detached.
    pub detached: bool,
    pub changes: ChangeCounts,
    /// Total changed paths before the display list is capped.
    pub changed_path_count: usize,
    /// The first [`MAX_CHANGED_PATHS`] changed paths, in git's order.
    pub changed_paths: Vec<ChangedPath>,
    pub recent_commits: Vec<RecentCommit>,
    /// This checkout is a linked worktree, not the main one.
    pub is_linked_worktree: bool,
    pub worktrees: Vec<WorktreeEntry>,
    pub worktrees_error: Option<String>,
    pub fetched_at: Option<Instant>,
    pub error: Option<String>,
    /// The workspace this snapshot was probed *from*, which is not the same
    /// as [`Self::root`]: launching in a subdirectory gives a `root` of the
    /// repository top level while the workspace stays the subdirectory.
    /// Staleness must compare the probe's own input, not its result.
    pub probed_workspace: Option<PathBuf>,
}

/// Changed paths by kind, classified exactly as the composer badge always
/// did: a path can be both staged and modified; `?` is untracked; `U` is a
/// conflict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeCounts {
    pub staged: usize,
    pub modified: usize,
    pub untracked: usize,
    pub conflicts: usize,
}

impl ChangeCounts {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        *self == Self::default()
    }

    /// `2 staged, 1 modified`, or `clean`.
    #[must_use]
    pub fn summary(&self) -> String {
        let parts = [
            (self.staged, "staged"),
            (self.modified, "modified"),
            (self.untracked, "untracked"),
            (self.conflicts, "conflicts"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, word)| format!("{count} {word}"))
        .collect::<Vec<_>>();
        if parts.is_empty() {
            "clean".to_string()
        } else {
            parts.join(", ")
        }
    }

    fn record(&mut self, x: char, y: char, unmerged: bool) {
        if x == '?' && y == '?' {
            self.untracked = self.untracked.saturating_add(1);
            return;
        }
        // An unmerged path is a conflict and nothing else: its two letters
        // name the merge sides, not a staged and a worktree change (U08-m2).
        if unmerged {
            self.conflicts = self.conflicts.saturating_add(1);
            return;
        }
        if x != ' ' && x != '?' {
            self.staged = self.staged.saturating_add(1);
        }
        if y != ' ' && y != '?' {
            self.modified = self.modified.saturating_add(1);
        }
    }
}

/// One changed path with its two-letter status (`M `, ` M`, `??`, `UU`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedPath {
    pub code: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentCommit {
    pub hash: String,
    pub subject: String,
    /// Relative commit time as git words it (`3 hours ago`).
    pub when: String,
}

/// Changed paths kept for the Git view.
pub const MAX_CHANGED_PATHS: usize = 20;
/// Recent commits kept for the Git view.
const RECENT_COMMITS: &str = "-5";

/// What one `git status --porcelain=v2 --branch -z` says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PorcelainStatus {
    /// Branch name, or `None` for a detached HEAD.
    pub head: Option<String>,
    /// Commit id; `None` on an unborn branch.
    pub oid: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: ChangeCounts,
    pub changed_path_count: usize,
    pub changed_paths: Vec<ChangedPath>,
}

impl PorcelainStatus {
    /// The ref the badge shows: the branch, or `detached:<short id>`.
    #[must_use]
    pub fn branch_label(&self) -> Option<String> {
        match (&self.head, &self.oid) {
            (Some(head), _) => Some(head.clone()),
            (None, Some(oid)) => Some(format!("detached:{}", short_oid(oid))),
            (None, None) => None,
        }
    }
}

fn short_oid(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// Parse `git status --porcelain=v2 --branch -z`. `None` when the output has
/// no `# branch.` header (a git too old for porcelain v2), so the caller can
/// fall back.
#[must_use]
pub fn parse_porcelain_v2(raw: &str) -> Option<PorcelainStatus> {
    let mut status = PorcelainStatus::default();
    let mut saw_branch_header = false;
    let mut records = raw.split('\0').filter(|record| !record.is_empty());
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix("# branch.") {
            saw_branch_header = true;
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "oid" if value != "(initial)" => status.oid = Some(value.to_string()),
                "head" if value != "(detached)" => status.head = Some(value.to_string()),
                "upstream" => status.upstream = Some(value.to_string()),
                "ab" => {
                    for part in value.split_whitespace() {
                        if let Some(ahead) = part.strip_prefix('+') {
                            status.ahead = ahead.parse().unwrap_or(0);
                        } else if let Some(behind) = part.strip_prefix('-') {
                            status.behind = behind.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let (kind, rest) = record.split_at(record.len().min(2));
        let (code, path) = match kind {
            // `1 XY sub mH mI mW hH hI path`
            "1 " => (rest.get(..2), rest.splitn(8, ' ').nth(7)),
            // `2 XY sub mH mI mW hH hI Xscore path`, then the original path.
            "2 " => {
                let _original = records.next();
                (rest.get(..2), rest.splitn(9, ' ').nth(8))
            }
            // `u XY sub m1 m2 m3 mW h1 h2 h3 path`
            "u " => (rest.get(..2), rest.splitn(10, ' ').nth(9)),
            "? " => (Some("??"), Some(rest)),
            _ => continue,
        };
        let (Some(code), Some(path)) = (code, path) else {
            continue;
        };
        let mut letters = code.chars().map(|c| if c == '.' { ' ' } else { c });
        let x = letters.next().unwrap_or(' ');
        let y = letters.next().unwrap_or(' ');
        status.changes.record(x, y, kind == "u ");
        status.changed_path_count += 1;
        if status.changed_paths.len() < MAX_CHANGED_PATHS {
            status.changed_paths.push(ChangedPath {
                code: format!("{x}{y}"),
                path: path.to_string(),
            });
        }
    }
    saw_branch_header.then_some(status)
}

/// Porcelain v1 entries (`git status --porcelain`), for git older than 2.11
/// and the `git_status` tool: counts and paths only, without the `-b` header.
pub(crate) fn parse_porcelain_v1(raw: &str) -> (ChangeCounts, Vec<ChangedPath>, usize) {
    let mut counts = ChangeCounts::default();
    let mut paths = Vec::new();
    let mut path_count = 0;
    for line in raw.lines() {
        let mut chars = line.chars();
        let (Some(x), Some(y)) = (chars.next(), chars.next()) else {
            continue;
        };
        if x == ' ' && y == ' ' {
            continue;
        }
        counts.record(
            x,
            y,
            x == 'U' || y == 'U' || matches!((x, y), ('A', 'A') | ('D', 'D')),
        );
        path_count += 1;
        if paths.len() < MAX_CHANGED_PATHS {
            paths.push(ChangedPath {
                code: format!("{x}{y}"),
                path: line.get(3..).unwrap_or_default().to_string(),
            });
        }
    }
    (counts, paths, path_count)
}

/// Branch, upstream and changes for `workspace`. Errors outside a repository or when status fails.
/// Concurrent calls for the same repository and working directory share the
/// single in-flight probe.
///
/// # Errors
/// Returns the Git diagnostic if status cannot be read.
pub fn probe_workspace_status(workspace: &Path) -> Result<PorcelainStatus, String> {
    let root = crate::project_context::find_git_root(workspace).ok_or("not a git repository")?;
    let key = status_flight_key(&root, workspace);
    single_flight_status(key, || probe_workspace_status_inner(workspace))
}

/// Like [`probe_workspace_status`], but never returns a `git status` that
/// started before this call. Callers waiting on the same running probe share
/// the one that follows it. This is the whole cost of the engine's per-turn git
/// line.
fn probe_workspace_status_fresh(workspace: &Path) -> Result<PorcelainStatus, String> {
    let root = crate::project_context::find_git_root(workspace).ok_or("not a git repository")?;
    let key = status_flight_key(&root, workspace);
    single_flight_status_fresh(key, || probe_workspace_status_inner(workspace))
}

fn probe_workspace_status_inner(workspace: &Path) -> Result<PorcelainStatus, String> {
    match git_metadata::read_status(workspace, GIT_READ_TIMEOUT) {
        Ok(native) => {
            let mut status = PorcelainStatus {
                head: native.head.branch,
                oid: native.head.id,
                changed_path_count: native.entries.len(),
                ..Default::default()
            };
            if let Some((name, ahead, behind)) = native.tracking {
                status.upstream = Some(name);
                status.ahead = ahead as u32;
                status.behind = behind as u32;
            }
            for entry in native.entries {
                let [x, y] = entry.code;
                status.changes.record(
                    x as char,
                    y as char,
                    x == b'U' || y == b'U' || matches!(&entry.code, b"AA" | b"DD"),
                );
                if status.changed_paths.len() < MAX_CHANGED_PATHS {
                    status.changed_paths.push(ChangedPath {
                        code: format!("{}{}", x as char, y as char),
                        path: entry.path,
                    });
                }
            }
            return Ok(status);
        }
        Err(GitReadError::Unsupported(_)) => {}
        Err(error) => return Err(error.to_string()),
    }
    match git_output_with_locale(
        workspace,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=normal",
            "--ignore-submodules=dirty",
        ],
        true,
    ) {
        Ok(raw) => {
            if let Some(status) = parse_porcelain_v2(&raw) {
                return Ok(status);
            }
            legacy_workspace_status(workspace)
        }
        Err(error) if porcelain_v2_rejected(&error) => legacy_workspace_status(workspace),
        Err(error) => Err(error),
    }
}

/// Whether a failed `git status --porcelain=v2` failed because this git does
/// not understand the option rather than because status could not be read.
/// Git before 2.11 parses `--porcelain` as a valueless switch and rejects
/// `--porcelain=v2` as taking no value or being unknown; only that rejection
/// means the legacy calls can answer. An unreadable index, a timeout or any
/// other failure must still be reported rather than hidden behind a fallback.
fn porcelain_v2_rejected(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("unsupported porcelain version")
        || (lower.contains("porcelain")
            && (lower.contains("takes no value") || lower.contains("unknown option")))
}

/// The pre-2.11 path: the three calls porcelain v2 replaced.
fn legacy_workspace_status(workspace: &Path) -> Result<PorcelainStatus, String> {
    let raw = git_output(
        workspace,
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignore-submodules=dirty",
        ],
    )?;
    let (changes, changed_paths, changed_path_count) = parse_porcelain_v1(&raw);
    let head = git_output(workspace, &["symbolic-ref", "--short", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let oid = git_output(workspace, &["rev-parse", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut status = PorcelainStatus {
        head,
        oid,
        changes,
        changed_paths,
        changed_path_count,
        ..PorcelainStatus::default()
    };
    if let Ok(counts) = git_output(
        workspace,
        &["rev-list", "--left-right", "--count", "@{upstream}...HEAD"],
    ) {
        let mut parts = counts.split_whitespace();
        if let (Some(behind), Some(ahead)) = (parts.next(), parts.next()) {
            status.behind = behind.parse().unwrap_or(0);
            status.ahead = ahead.parse().unwrap_or(0);
            status.upstream = Some("@{upstream}".to_string());
        }
    }
    Ok(status)
}

/// `branch | 2 staged, 1 modified` — the composer badge and the engine's
/// per-turn git line, from a status probe.
#[must_use]
pub fn status_line(status: &PorcelainStatus) -> Option<String> {
    Some(format!(
        "{} | {}",
        status.branch_label()?,
        status.changes.summary()
    ))
}

/// [`status_line`] from a cached snapshot. `None` when the snapshot has not
/// found a repository.
#[must_use]
pub fn context_line(snap: &GitStatusSnapshot) -> Option<String> {
    snap.root.as_ref()?;
    if let Some(error) = &snap.error {
        return Some(error.clone());
    }
    let branch = snap.branch.as_deref()?;
    let branch = if snap.detached {
        format!("detached:{branch}")
    } else {
        branch.to_string()
    };
    Some(format!("{branch} | {}", snap.changes.summary()))
}

fn relative_time(seconds: i64) -> String {
    fn unit(count: i64, name: &str) -> String {
        format!("{count} {name}{}", if count == 1 { "" } else { "s" })
    }
    let now = chrono::Utc::now().timestamp();
    if seconds > now {
        return "in the future".into();
    }
    let mut age = now.saturating_sub(seconds);
    for (limit, divisor, name) in [
        (90, 60, "second"),
        (90, 60, "minute"),
        (36, 24, "hour"),
        (14, 7, "day"),
    ] {
        if age < limit {
            return format!("{} ago", unit(age, name));
        }
        if name == "day" {
            break;
        }
        age = (age + divisor / 2) / divisor;
    }
    if age < 70 {
        return format!("{} ago", unit((age + 3) / 7, "week"));
    }
    if age < 365 {
        return format!("{} ago", unit((age + 15) / 30, "month"));
    }
    if age < 1825 {
        let months = (age * 12 + 182) / 365;
        if months % 12 != 0 {
            return format!(
                "{}, {} ago",
                unit(months / 12, "year"),
                unit(months % 12, "month")
            );
        }
    }
    format!("{} ago", unit((age + 183) / 365, "year"))
}

fn parse_recent_commits(raw: &str) -> Vec<RecentCommit> {
    raw.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\u{1f}');
            Some(RecentCommit {
                hash: parts.next()?.trim().to_string(),
                subject: parts.next()?.trim().to_string(),
                when: parts.next().unwrap_or_default().trim().to_string(),
            })
        })
        .filter(|commit| !commit.hash.is_empty())
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
}

const CACHE_TTL: Duration = Duration::from_secs(2);

/// Probe cadence while the session is in use.
pub const ACTIVE_PROBE_INTERVAL: Duration = CACHE_TTL;

/// How long a session must see no input and no engine event before the probe
/// backs off to [`QUIET_PROBE_INTERVAL`] (#6728).
pub const QUIET_PROBE_AFTER: Duration = Duration::from_secs(30);

/// Probe cadence of a session nobody is touching. Input or any engine event
/// (a tool finishing, a turn ending) ends the quiet and the next tick probes.
pub const QUIET_PROBE_INTERVAL: Duration = Duration::from_secs(15);

/// Cache lifetime while backed off. Just under [`QUIET_PROBE_INTERVAL`], so
/// the 15 s workspace-context refresh finds the loop's probe fresh instead of
/// adding a second one of its own.
const QUIET_CACHE_TTL: Duration = Duration::from_secs(14);

static PROBE_BACKED_OFF: AtomicBool = AtomicBool::new(false);

/// Whether a session quiet for `quiet_for` is on the slow probe schedule.
#[must_use]
pub fn probe_is_backed_off(quiet_for: Duration) -> bool {
    quiet_for >= QUIET_PROBE_AFTER
}

/// The gap between probes for a session quiet for `quiet_for`.
#[must_use]
pub fn probe_interval(quiet_for: Duration) -> Duration {
    if probe_is_backed_off(quiet_for) {
        QUIET_PROBE_INTERVAL
    } else {
        ACTIVE_PROBE_INTERVAL
    }
}

/// Whether a probe is due, `last_probe_age` after the previous one (`None`:
/// never probed). Fresh input shortens the interval, so a probe that is
/// older than the fast cadence fires on the very next tick.
#[must_use]
pub fn probe_due(last_probe_age: Option<Duration>, quiet_for: Duration) -> bool {
    last_probe_age.is_none_or(|age| age >= probe_interval(quiet_for))
}

/// Tell the cache which schedule the loop is on, so [`refresh_if_stale`]
/// callers agree with it about what "fresh" means.
pub fn set_probe_backoff(backed_off: bool) {
    PROBE_BACKED_OFF.store(backed_off, Ordering::Relaxed);
}

fn cache_ttl() -> Duration {
    if PROBE_BACKED_OFF.load(Ordering::Relaxed) {
        QUIET_CACHE_TTL
    } else {
        CACHE_TTL
    }
}

static CACHE: OnceLock<Mutex<GitStatusSnapshot>> = OnceLock::new();

fn cache() -> &'static Mutex<GitStatusSnapshot> {
    CACHE.get_or_init(|| Mutex::new(GitStatusSnapshot::default()))
}

/// Per-repository gates for full probes: one slow probe must not block
/// probes of unrelated worktrees (#7809).
static PROBE_GATES: OnceLock<Mutex<HashMap<PathBuf, Arc<ProbeGate>>>> = OnceLock::new();

#[derive(Default)]
struct ProbeGate {
    fresh_started: AtomicU64,
    last_fresh: Mutex<Option<(u64, GitStatusSnapshot)>>,
}

fn probe_gates() -> &'static Mutex<HashMap<PathBuf, Arc<ProbeGate>>> {
    PROBE_GATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn probe_gate_for(key: &Path) -> Arc<ProbeGate> {
    let mut gates = probe_gates()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(gates.entry(key.to_path_buf()).or_default())
}

/// One in-flight `git status` and the result every concurrent caller shares.
type StatusResult = Result<PorcelainStatus, String>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StatusFlightKey {
    root: PathBuf,
    workspace: PathBuf,
}

#[derive(Default)]
struct StatusFlight {
    started: AtomicBool,
    result: Mutex<Option<StatusResult>>,
    ready: Condvar,
}

/// In-flight `git status` calls, keyed by the repository root and the working
/// directory they read.
static STATUS_FLIGHTS: OnceLock<Mutex<HashMap<StatusFlightKey, Arc<StatusFlight>>>> =
    OnceLock::new();

fn status_flights() -> &'static Mutex<HashMap<StatusFlightKey, Arc<StatusFlight>>> {
    STATUS_FLIGHTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn canonical_probe_key(root: &Path) -> PathBuf {
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

fn status_flight_key(root: &Path, workspace: &Path) -> StatusFlightKey {
    StatusFlightKey {
        root: canonical_probe_key(root),
        workspace: canonical_probe_key(workspace),
    }
}

/// The repository identity full-probe gates key on: the checkout root (so
/// subdirectories share it), normalized.
fn probe_gate_key(workspace: &Path) -> PathBuf {
    match crate::project_context::find_git_root(workspace) {
        Some(root) => canonical_probe_key(&root),
        None => canonical_probe_key(workspace),
    }
}

/// Publishes the leader's result and wakes every waiter, even if the leader
/// unwinds.
struct StatusFlightLeader {
    key: StatusFlightKey,
    flight: Arc<StatusFlight>,
    finished: bool,
}

impl StatusFlightLeader {
    fn publish(&mut self, result: StatusResult) {
        let mut flights = status_flights()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *self
            .flight
            .result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(result);
        if flights
            .get(&self.key)
            .is_some_and(|current| Arc::ptr_eq(current, &self.flight))
        {
            flights.remove(&self.key);
        }
        drop(flights);
        self.flight.ready.notify_all();
        self.finished = true;
    }
}

impl Drop for StatusFlightLeader {
    fn drop(&mut self) {
        if !self.finished {
            self.publish(Err("git status probe aborted".to_string()));
        }
    }
}

fn join_or_create_flight(key: &StatusFlightKey) -> (Arc<StatusFlight>, bool) {
    let mut flights = status_flights()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(existing) = flights.get(key) {
        (Arc::clone(existing), false)
    } else {
        let flight = Arc::new(StatusFlight::default());
        flights.insert(key.clone(), Arc::clone(&flight));
        (flight, true)
    }
}

fn wait_for_flight(flight: &StatusFlight) -> StatusResult {
    let mut result = flight
        .result
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    loop {
        if let Some(done) = result.clone() {
            return done;
        }
        result = flight
            .ready
            .wait(result)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

fn run_flight_leader(
    key: StatusFlightKey,
    flight: Arc<StatusFlight>,
    run: impl FnOnce() -> StatusResult,
) -> StatusResult {
    let mut leader = StatusFlightLeader {
        key,
        flight,
        finished: false,
    };
    {
        let _flights = status_flights()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        leader.flight.started.store(true, Ordering::SeqCst);
    }
    let result = run();
    leader.publish(result.clone());
    result
}

fn single_flight_status(key: StatusFlightKey, run: impl FnOnce() -> StatusResult) -> StatusResult {
    let (flight, is_leader) = join_or_create_flight(&key);
    if !is_leader {
        return wait_for_flight(&flight);
    }
    run_flight_leader(key, flight, run)
}

fn single_flight_status_fresh(
    key: StatusFlightKey,
    run: impl FnOnce() -> StatusResult,
) -> StatusResult {
    let (previous, flight) = {
        let mut flights = status_flights()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = flights.get(&key).map(Arc::clone);
        if let Some(pending) = previous
            .as_ref()
            .filter(|flight| !flight.started.load(Ordering::SeqCst))
        {
            let pending = Arc::clone(pending);
            drop(flights);
            return wait_for_flight(&pending);
        }
        let flight = Arc::new(StatusFlight::default());
        flights.insert(key.clone(), Arc::clone(&flight));
        (previous, flight)
    };
    if let Some(previous) = previous {
        let _stale_result = wait_for_flight(&previous);
    }
    run_flight_leader(key, flight, run)
}

/// Return the last known snapshot without blocking.
#[must_use]
pub fn cached_status() -> GitStatusSnapshot {
    cache().lock().map(|g| g.clone()).unwrap_or_default()
}

/// Refresh status if the cache is stale. Safe to call from a background
/// worker; the render path should only read [`cached_status`].
/// Whether `snap` must be re-probed for `workspace`.
///
/// Split out and pure so the cache contract is testable without spawning
/// git. The workspace comparison uses [`GitStatusSnapshot::probed_workspace`]
/// deliberately: comparing `root` instead meant that any session launched
/// below the repository top level saw `root != workspace` forever, so this
/// returned `true` on every call and `CACHE_TTL` never applied. That turned
/// the two-second chrome tick into an unconditional six-command probe —
/// including the `git status` that contends for `.git/index.lock` (#5617).
fn snapshot_is_stale(snap: &GitStatusSnapshot, workspace: &Path) -> bool {
    snap.fetched_at.is_none_or(|t| t.elapsed() > cache_ttl())
        || snap.probed_workspace.as_deref() != Some(workspace)
}

/// Returns the snapshot for `workspace`: the cached one while fresh, else a
/// new probe (which also becomes the cache).
pub fn refresh_if_stale(workspace: &Path) -> GitStatusSnapshot {
    let cached = cache().lock().ok().map(|g| g.clone());
    if let Some(snap) = cached.as_ref().filter(|g| !snapshot_is_stale(g, workspace)) {
        return snap.clone();
    }
    let gate = probe_gate_for(&probe_gate_key(workspace));
    let _guard = match gate.last_fresh.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            if let Some(snap) = cached.filter(|g| g.probed_workspace.as_deref() == Some(workspace))
            {
                return snap;
            }
            gate.last_fresh
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }
    };
    let cached = cache().lock().ok().map(|g| g.clone());
    if let Some(snap) = cached.as_ref().filter(|g| !snapshot_is_stale(g, workspace)) {
        return snap.clone();
    }
    // Backed off, with a healthy snapshot of this workspace in hand: re-read
    // the status only (#6728).
    if PROBE_BACKED_OFF.load(Ordering::Relaxed)
        && let Some(prev) = cached.filter(|prev| can_probe_status_only(prev, workspace))
    {
        let snap = probe_status_only(&prev);
        if let Ok(mut guard) = cache().lock() {
            *guard = snap.clone();
        }
        return snap;
    }
    probe_and_store_locked(workspace, false)
}

/// Force a refresh (e.g. after checkout / worktree create).
pub fn force_refresh(workspace: &Path) -> GitStatusSnapshot {
    coalesced_refresh(
        &probe_gate_for(&probe_gate_key(workspace)),
        workspace,
        || probe_and_store_locked(workspace, true),
    )
}

fn coalesced_refresh(
    gate: &ProbeGate,
    workspace: &Path,
    probe: impl FnOnce() -> GitStatusSnapshot,
) -> GitStatusSnapshot {
    let requested = gate.fresh_started.load(Ordering::SeqCst);
    let mut last_fresh = gate
        .last_fresh
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((started, snap)) = last_fresh.as_ref()
        && *started > requested
        && snap.probed_workspace.as_deref() == Some(workspace)
    {
        return snap.clone();
    }
    let started = gate.fresh_started.fetch_add(1, Ordering::SeqCst) + 1;
    let snap = probe();
    *last_fresh = Some((started, snap.clone()));
    snap
}

fn probe_and_store_locked(workspace: &Path, fresh_status: bool) -> GitStatusSnapshot {
    let mut snap = probe_status_locked(workspace, fresh_status);
    if let Ok(mut guard) = cache().lock() {
        keep_last_worktrees(&mut snap, &guard);
        *guard = snap.clone();
    }
    snap
}

pub fn probe_status(workspace: &Path) -> GitStatusSnapshot {
    let gate = probe_gate_for(&probe_gate_key(workspace));
    let _guard = gate
        .last_fresh
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    probe_status_locked(workspace, false)
}

fn probe_status_locked(workspace: &Path, fresh_status: bool) -> GitStatusSnapshot {
    let mut snap = probe_status_inner(workspace, fresh_status, read_worktrees);
    snap.fetched_at = Some(Instant::now());
    snap
}

fn probe_status_inner(
    workspace: &Path,
    fresh_status: bool,
    list_worktrees: impl FnOnce(&Path) -> Result<Vec<WorktreeEntry>, String>,
) -> GitStatusSnapshot {
    let mut snap = GitStatusSnapshot {
        probed_workspace: Some(workspace.to_path_buf()),
        ..GitStatusSnapshot::default()
    };

    // Fast-fail outside a repository. Without this a non-git workspace
    // spawns a doomed `git` process on every tick forever. `find_git_root`
    // walks parents and understands the `gitdir:` pointer file, so linked
    // worktrees and submodules are still recognised — a bare `.git`
    // directory test would not be (#5617).
    if crate::project_context::find_git_root(workspace).is_none() {
        snap.error = Some("not a git repository".into());
        return snap;
    }

    let (root, repository_name, is_linked_worktree, remote_slug) =
        match git_metadata::repository_info(workspace, GIT_READ_TIMEOUT) {
            Ok(info) => {
                let name = repository_name_from_common_dir(&info.root, &info.common_dir);
                (
                    PathBuf::from(crate::mcp::strip_windows_verbatim_for_child(&info.root)),
                    name,
                    info.linked,
                    info.origin.as_deref().and_then(normalize_observed_git_repo),
                )
            }
            Err(GitReadError::Unsupported(_)) => {
                let root = match git_output(workspace, &["rev-parse", "--show-toplevel"]) {
                    Ok(root) => PathBuf::from(root.trim()),
                    Err(error) => {
                        snap.error = Some(error);
                        return snap;
                    }
                };
                let (name, linked) = repository_identity(&root);
                let origin = cli_origin(&root);
                (root, name, linked, origin)
            }
            Err(error) => {
                snap.error = Some(error.to_string());
                return snap;
            }
        };
    snap.root = Some(root.clone());
    snap.repository_name = repository_name;
    snap.is_linked_worktree = is_linked_worktree;

    // Branch, upstream, ahead/behind and every changed path: one call.
    let status = if fresh_status {
        probe_workspace_status_fresh(&root)
    } else {
        probe_workspace_status(&root)
    };
    match status {
        Ok(status) => apply_porcelain(&mut snap, status),
        Err(error) => {
            snap.error = Some(format!("git status failed: {}", error.trim()));
            return snap;
        }
    }

    // The forge slug (`owner/name`). Rides this cached probe so the topbar
    // never shells out per frame.
    snap.remote_slug = remote_slug;

    match git_metadata::recent_commits(&root, GIT_READ_TIMEOUT) {
        Ok(commits) => {
            snap.recent_commits = commits
                .into_iter()
                .map(|commit| RecentCommit {
                    hash: commit.hash,
                    subject: commit.subject,
                    when: relative_time(commit.seconds),
                })
                .collect()
        }
        Err(GitReadError::Unsupported(_)) => {
            if let Ok(log) = git_output(&root, &["log", RECENT_COMMITS, "--format=%h%x1f%s%x1f%cr"])
            {
                snap.recent_commits = parse_recent_commits(&log);
            }
        }
        Err(error) => tracing::warn!(%error, "recent commits unavailable"),
    }

    match list_worktrees(&root) {
        Ok(worktrees) => snap.worktrees = worktrees,
        Err(error) => {
            tracing::warn!(%error, "worktree list read failed");
            snap.worktrees_error = Some(error);
        }
    }

    snap
}

/// Fold one `git status` reading into `snap`: branch, upstream, ahead/behind
/// and every changed path.
fn apply_porcelain(snap: &mut GitStatusSnapshot, status: PorcelainStatus) {
    snap.detached = status.head.is_none();
    snap.branch = status
        .head
        .clone()
        .or_else(|| status.oid.as_deref().map(|oid| short_oid(oid).to_string()));
    snap.has_upstream = status.upstream.is_some();
    snap.ahead = status.ahead;
    snap.behind = status.behind;
    snap.dirty = !status.changes.is_clean();
    snap.changes = status.changes;
    snap.changed_paths = status.changed_paths;
    snap.changed_path_count = status.changed_path_count;
}

/// Whether a backed-off refresh may re-read only `git status` on top of
/// `prev`. It needs a healthy earlier probe of the same workspace: the rest
/// (repository identity, forge slug, recent commits, worktrees) only changes
/// through something the person or the agent does, and that is activity,
/// which ends the back-off and brings the full probe back.
fn can_probe_status_only(prev: &GitStatusSnapshot, workspace: &Path) -> bool {
    prev.probed_workspace.as_deref() == Some(workspace)
        && prev.error.is_none()
        && prev.worktrees_error.is_none()
        && prev.root.is_some()
}

/// The back-off probe refreshes status in `prev`. Branch, dirty state and
/// ahead/behind still follow whatever happens in another terminal; the
/// commit list and worktree list wait for the next full probe (#6728).
///
/// Known limits: while backed off, a commit or worktree change made in another
/// terminal shows in the branch and dirty state within [`QUIET_PROBE_INTERVAL`]
/// but not in the recent-commit and worktree lists, and the relative ages in
/// those lists stand still, until the next input or engine event brings the
/// full probe back.
fn probe_status_only(prev: &GitStatusSnapshot) -> GitStatusSnapshot {
    let mut snap = prev.clone();
    if let Some(root) = prev.root.as_deref() {
        match probe_workspace_status(root) {
            Ok(status) => apply_porcelain(&mut snap, status),
            Err(error) => snap.error = Some(format!("git status failed: {}", error.trim())),
        }
    }
    snap.fetched_at = Some(Instant::now());
    snap
}

type WorktreeRead = Result<Vec<GitWorktree>, GitReadError>;

static WORKTREE_READS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn worktree_reads() -> &'static Mutex<HashSet<PathBuf>> {
    WORKTREE_READS.get_or_init(|| Mutex::new(HashSet::new()))
}

struct WorktreeReadSlot(PathBuf);

impl WorktreeReadSlot {
    fn claim(root: &Path) -> Option<Self> {
        worktree_reads()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(root.to_path_buf())
            .then(|| Self(root.to_path_buf()))
    }
}

impl Drop for WorktreeReadSlot {
    fn drop(&mut self) {
        worktree_reads()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

fn read_worktrees(root: &Path) -> Result<Vec<WorktreeEntry>, String> {
    let read = bounded_worktree_read(
        root,
        GIT_READ_TIMEOUT,
        codewhale_util::git_metadata::read_worktrees,
    )?;
    worktrees_from_read(read, || {
        git_output(root, &["worktree", "list", "--porcelain"])
    })
}

fn bounded_worktree_read(
    root: &Path,
    budget: Duration,
    read: impl FnOnce(&Path, &AtomicBool) -> WorktreeRead + Send + 'static,
) -> Result<WorktreeRead, String> {
    let slot = WorktreeReadSlot::claim(root)
        .ok_or("an earlier worktree list read has not finished yet")?;
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let worker_root = root.to_path_buf();
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("worktree-list-read".to_string())
        .spawn(move || {
            let slot = slot;
            let result = read(&worker_root, &worker_cancel);
            drop(slot);
            let _ = sender.send(result);
        })
        .map_err(|error| format!("worktree list read could not start: {error}"))?;
    receiver.recv_timeout(budget).map_err(|error| {
        cancel.store(true, Ordering::Relaxed);
        match error {
            mpsc::RecvTimeoutError::Timeout => {
                format!("worktree list read timed out after {budget:?}")
            }
            mpsc::RecvTimeoutError::Disconnected => "worktree list read aborted".to_string(),
        }
    })
}

fn worktrees_from_read(
    read: WorktreeRead,
    git_list: impl FnOnce() -> Result<String, String>,
) -> Result<Vec<WorktreeEntry>, String> {
    match read {
        Ok(worktrees) => Ok(worktrees
            .into_iter()
            .map(|worktree| WorktreeEntry {
                path: worktree.path,
                branch: worktree.branch,
                bare: worktree.bare,
                locked: worktree.locked,
            })
            .collect()),
        Err(error @ (GitReadError::Cancelled | GitReadError::Refused(_))) => Err(error.to_string()),
        Err(error) => git_list()
            .map(|list| parse_worktree_list(&list))
            .map_err(|git| format!("{error}; git worktree list failed: {}", git.trim())),
    }
}

fn keep_last_worktrees(snap: &mut GitStatusSnapshot, last: &GitStatusSnapshot) {
    if snap.worktrees_error.is_some() && snap.root.is_some() && snap.root == last.root {
        snap.worktrees.clone_from(&last.worktrees);
    }
}

fn parse_worktree_list(porcelain: &str) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    for line in porcelain.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some(WorktreeEntry {
                path: PathBuf::from(path),
                branch: None,
                bare: false,
                locked: false,
            });
        } else if let Some(entry) = current.as_mut() {
            if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                entry.branch = Some(branch.to_string());
            } else if line == "bare" {
                entry.bare = true;
            } else if line.starts_with("locked") {
                entry.locked = true;
            }
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    entries
}

const GIT_READ_TIMEOUT: Duration = Duration::from_secs(60);

fn git_output(cwd: &Path, args: &[&str]) -> Result<String, String> {
    git_output_with_locale(cwd, args, false)
}

fn git_output_with_locale(
    cwd: &Path,
    args: &[&str],
    stable_locale: bool,
) -> Result<String, String> {
    let mut command = git_read_command(cwd, args, stable_locale)?;
    let output = run_bounded_git_with_timeout(
        &mut command,
        args.first().copied().unwrap_or("git"),
        GIT_READ_TIMEOUT,
    )
    .map_err(|e| e.to_string())?;
    finish_git_output(output)
}

fn git_read_command(
    cwd: &Path,
    args: &[&str],
    stable_locale: bool,
) -> Result<std::process::Command, String> {
    // Shared read policy disables repository-selected helpers and lazy
    // fetch while keeping the sanitized environment and optional locks off.
    let mut command = Git::review_command(cwd).map_err(|e| format!("{e:#}"))?;
    command.args(["-c", "log.showSignature=false"]).args(args);
    if stable_locale {
        command
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .env_remove("LANGUAGE");
    }
    Ok(command)
}

// Explicit writes keep the user's own configured behavior. The shared Git
// command still scrubs parent credentials and never opens a hidden prompt.
fn git_write(cwd: &Path, args: &[&str]) -> Result<String, String> {
    finish_git_output(Git::output(args, cwd).map_err(|e| e.to_string())?)
}

fn finish_git_output(output: std::process::Output) -> Result<String, String> {
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The repository's name (from the common git directory, so a linked
/// worktree names its repository) and whether this checkout is a linked
/// worktree, from one `rev-parse`.
fn repository_identity(worktree_root: &Path) -> (Option<String>, bool) {
    let Ok(paths) = git_output(
        worktree_root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
    ) else {
        return (None, false);
    };
    let mut lines = paths.lines().map(str::trim);
    let (Some(git_dir), Some(common_dir)) = (lines.next(), lines.next()) else {
        return (None, false);
    };
    (
        repository_name_from_common_dir(worktree_root, Path::new(common_dir)),
        git_dir != common_dir,
    )
}

fn repository_name_from_common_dir(worktree_root: &Path, common_dir: &Path) -> Option<String> {
    let common_dir = if common_dir.is_absolute() {
        common_dir.to_path_buf()
    } else {
        worktree_root.join(common_dir)
    };
    common_dir
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
}

/// Compact chrome label: `CodeWhale · main* ↑2` or
/// `CodeWhale/feature · feature*` for a linked worktree.
///
/// Omits the segment when Git has not named a location or ref. A known
/// location without a branch still renders — the header must not invent a
/// ref to fill the slot.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn chrome_label(snap: &GitStatusSnapshot) -> Option<String> {
    let worktree_name = snap
        .root
        .as_deref()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy());
    let location = match (snap.repository_name.as_deref(), worktree_name.as_deref()) {
        (Some(repository), Some(worktree)) if repository != worktree => {
            Some(format!("{repository}/{worktree}"))
        }
        (Some(repository), _) => Some(repository.to_string()),
        (None, Some(worktree)) => Some(worktree.to_string()),
        (None, None) => None,
    };
    let mut label = match (location, snap.branch.as_deref()) {
        (Some(location), Some(branch)) => format!("{location} · {branch}"),
        (Some(location), None) => location,
        (None, Some(branch)) => branch.to_string(),
        (None, None) => return None,
    };
    if snap.dirty {
        label.push('*');
    }
    if snap.ahead > 0 {
        label.push_str(&format!(" ↑{}", snap.ahead));
    }
    if snap.behind > 0 {
        label.push_str(&format!(" ↓{}", snap.behind));
    }
    Some(label)
}

/// Create a new worktree at `path` tracking `branch` (or a new branch name).
pub fn create_worktree(
    repo: &Path,
    path: &Path,
    branch: &str,
    new_branch: bool,
) -> Result<(), String> {
    let mut args = vec!["worktree", "add"];
    if new_branch {
        args.push("-b");
        args.push(branch);
    }
    args.push("--");
    args.push(path.to_str().ok_or("invalid path")?);
    if !new_branch {
        args.push(branch);
    }
    git_write(repo, &args).map(|_| ())
}

/// Build the human-readable workspace context string ("branch | status")
/// from one `git status --porcelain=v2 --branch` call, through the same
/// parser and formatter the Git view uses. Returns `None` if the workspace is
/// not a git repository or git itself is unavailable. The engine's per-turn
/// git line reads this.
pub fn collect(workspace: &Path) -> Option<String> {
    probe_workspace_status_fresh(workspace)
        .ok()
        .as_ref()
        .and_then(status_line)
}

/// Collapse a git remote to `owner/name`. Paths, credentials, and unknown
/// hosts are dropped so the control plane never receives a folder identity.
pub fn normalize_observed_git_repo(input: &str) -> Option<String> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }
    let allowed_host = |host: &str| {
        matches!(
            host.to_ascii_lowercase().as_str(),
            "github.com" | "www.github.com" | "gitee.com" | "cnb.cool"
        )
    };
    let path = if let Some((authority, path)) = raw.split_once(':')
        && !raw.contains("://")
        && authority.starts_with("git@")
        && allowed_host(authority.trim_start_matches("git@"))
    {
        path.to_string()
    } else {
        let url = reqwest::Url::parse(raw).ok()?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !allowed_host(url.host_str()?)
        {
            return None;
        }
        url.path().trim_start_matches('/').to_string()
    };
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = path.split('/');
    let owner = parts.next()?;
    let name = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if owner.len() > 80 || name.len() > 80 {
        return None;
    }
    if !owner
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return None;
    }
    if matches!(owner, "." | "..") || matches!(name, "." | "..") {
        return None;
    }
    Some(format!("{owner}/{name}"))
}

pub fn observed_git_repo(workspace: &Path) -> Option<String> {
    match git_metadata::repository_info(workspace, GIT_READ_TIMEOUT) {
        Ok(info) => info.origin.as_deref().and_then(normalize_observed_git_repo),
        Err(GitReadError::Unsupported(_)) => cli_origin(workspace),
        Err(_) => None,
    }
}

fn cli_origin(workspace: &Path) -> Option<String> {
    let mut command = Git::review_base(workspace).ok()?;
    command.args(["remote", "get-url", "origin"]);
    let output = run_bounded_git_with_timeout(&mut command, "remote", GIT_READ_TIMEOUT).ok()?;
    if !output.status.success() {
        return None;
    }
    normalize_observed_git_repo(std::str::from_utf8(&output.stdout).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probed(workspace: &Path, root: &Path) -> GitStatusSnapshot {
        GitStatusSnapshot {
            root: Some(root.to_path_buf()),
            probed_workspace: Some(workspace.to_path_buf()),
            fetched_at: Some(Instant::now()),
            ..GitStatusSnapshot::default()
        }
    }

    /// The cache TTL must actually apply when the session was launched below
    /// the repository top level. Comparing `root` to the workspace made this
    /// permanently stale, so the two-second chrome probe ran unconditionally
    /// and `git status` contended for the user's index lock (#5617).
    #[test]
    fn fresh_snapshot_from_a_subdirectory_is_not_stale() {
        let root = PathBuf::from("/repo");
        let workspace = PathBuf::from("/repo/crates/tui");
        let snap = probed(&workspace, &root);
        assert_ne!(snap.root.as_deref(), Some(workspace.as_path()));
        assert!(
            !snapshot_is_stale(&snap, &workspace),
            "a fresh probe from a subdirectory must satisfy the TTL"
        );
    }

    /// The probe schedule of #6728: two seconds while the session is in use,
    /// fifteen once nothing has touched it for thirty, and the fast cadence
    /// back on the very next tick after any activity.
    #[test]
    fn the_probe_backs_off_only_after_thirty_quiet_seconds() {
        let secs = Duration::from_secs;
        assert_eq!(probe_interval(secs(0)), secs(2));
        assert_eq!(probe_interval(secs(29)), secs(2));
        assert!(!probe_is_backed_off(secs(29)));
        assert_eq!(probe_interval(secs(30)), secs(15));
        assert!(probe_is_backed_off(secs(30)));
        assert_eq!(probe_interval(secs(3_600)), secs(15));
    }

    #[test]
    fn a_probe_is_due_on_its_interval_and_at_once_after_activity() {
        let secs = Duration::from_secs;
        // Never probed: always due.
        assert!(probe_due(None, secs(0)));
        assert!(probe_due(None, secs(600)));
        // In use: the 2 s cadence.
        assert!(!probe_due(Some(secs(1)), secs(5)));
        assert!(probe_due(Some(secs(2)), secs(5)));
        // Quiet: nothing until 15 s.
        assert!(!probe_due(Some(secs(2)), secs(60)));
        assert!(!probe_due(Some(secs(14)), secs(60)));
        assert!(probe_due(Some(secs(15)), secs(60)));
        // The next input resets the quiet clock; a probe 9 s old is now due.
        assert!(!probe_due(Some(secs(9)), secs(60)));
        assert!(probe_due(Some(secs(9)), secs(0)));
    }

    #[test]
    fn a_status_only_refresh_needs_a_healthy_snapshot_of_the_same_workspace() {
        let workspace = PathBuf::from("/repo/crates/tui");
        let healthy = probed(&workspace, Path::new("/repo"));
        assert!(can_probe_status_only(&healthy, &workspace));
        assert!(
            !can_probe_status_only(&healthy, Path::new("/other")),
            "another workspace gets the full probe"
        );
        let mut errored = healthy.clone();
        errored.error = Some("git status failed: boom".into());
        assert!(!can_probe_status_only(&errored, &workspace));
        let mut rootless = healthy;
        rootless.root = None;
        assert!(!can_probe_status_only(&rootless, &workspace));
        assert!(!can_probe_status_only(
            &GitStatusSnapshot::default(),
            &workspace
        ));
    }

    /// The back-off probe reads status once and leaves everything else
    /// the full probe learned in place.
    #[test]
    fn a_status_only_refresh_keeps_identity_commits_and_worktrees() {
        let dir = tempfile::tempdir().expect("tempdir");
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .current_dir(dir.path())
                .output()
                .expect("git runs");
            assert!(out.status.success(), "git {args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.path().join("a.txt"), "a\n").expect("write");
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "first"]);

        let full = probe_status(dir.path());
        assert!(full.error.is_none(), "{:?}", full.error);
        assert!(!full.dirty);
        assert_eq!(full.recent_commits.len(), 1);
        assert!(can_probe_status_only(&full, dir.path()));

        std::fs::write(dir.path().join("b.txt"), "b\n").expect("write");
        let light = probe_status_only(&full);
        assert!(light.error.is_none(), "{:?}", light.error);
        assert!(light.dirty, "the new untracked file shows up");
        assert_eq!(light.changes.untracked, 1);
        assert_eq!(light.branch.as_deref(), Some("main"));
        assert_eq!(light.recent_commits, full.recent_commits);
        assert_eq!(light.worktrees, full.worktrees);
        assert_eq!(light.repository_name, full.repository_name);
        assert_eq!(light.root, full.root);
        assert_eq!(light.probed_workspace, full.probed_workspace);
        assert!(light.fetched_at >= full.fetched_at);
    }

    #[test]
    fn the_quiet_cache_lifetime_stays_below_the_quiet_probe_interval() {
        // Otherwise the loop's own probe would find its previous result
        // fresh and skip, and the cadence would silently double.
        assert!(QUIET_CACHE_TTL < QUIET_PROBE_INTERVAL);
        assert!(QUIET_CACHE_TTL > CACHE_TTL);
    }

    #[test]
    fn a_different_workspace_is_always_stale() {
        let snap = probed(Path::new("/repo/crates/tui"), Path::new("/repo"));
        assert!(snapshot_is_stale(&snap, Path::new("/other")));
    }

    #[test]
    fn an_unprobed_snapshot_is_stale() {
        assert!(snapshot_is_stale(
            &GitStatusSnapshot::default(),
            Path::new("/repo")
        ));
    }

    /// A workspace outside any repository must resolve without spawning git,
    /// and must record its own input so the TTL suppresses the next tick.
    #[test]
    fn non_git_workspace_fast_fails_and_caches_its_workspace() {
        let dir = tempfile::tempdir().expect("tempdir");
        let snap = probe_status(dir.path());
        assert_eq!(snap.error.as_deref(), Some("not a git repository"));
        assert_eq!(snap.root, None);
        assert_eq!(snap.probed_workspace.as_deref(), Some(dir.path()));
        assert!(
            !snapshot_is_stale(&snap, dir.path()),
            "the negative result must be cached, not re-probed every tick"
        );
    }

    /// #7809: a stale refresh that lands while another probe is running must
    /// hand back the cache instead of spawning a second probe on top of it.
    #[test]
    fn a_stale_refresh_does_not_start_a_second_probe_while_one_is_in_flight() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cached = GitStatusSnapshot {
            probed_workspace: Some(dir.path().to_path_buf()),
            branch: Some("cached".to_string()),
            ..GitStatusSnapshot::default()
        };
        let workspace = dir.path().to_path_buf();
        let gate = probe_gate_for(&probe_gate_key(dir.path()));
        let in_flight = gate.last_fresh.lock().expect("gate");
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            *cache().lock().expect("cache") = cached;
            done_tx
                .send(refresh_if_stale(&workspace))
                .expect("send snapshot");
        });
        let snap = done_rx.recv_timeout(Duration::from_secs(5));
        drop(in_flight);
        reader.join().expect("reader");
        assert_eq!(
            snap.expect("the busy slot returns the cache").branch,
            Some("cached".to_string())
        );
    }

    /// #7809: while a probe runs, a snapshot of some other workspace is not an
    /// answer for this one.
    #[test]
    fn a_busy_refresh_never_returns_another_workspace() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().to_path_buf();
        let gate = probe_gate_for(&probe_gate_key(dir.path()));
        let in_flight = gate.last_fresh.lock().expect("gate");
        let reader = std::thread::spawn(move || {
            *cache().lock().expect("cache") = GitStatusSnapshot {
                probed_workspace: Some(PathBuf::from("/test-other-workspace")),
                ..GitStatusSnapshot::default()
            };
            refresh_if_stale(&workspace)
        });
        std::thread::sleep(Duration::from_millis(100));
        assert!(!reader.is_finished(), "the reader waits for the probe");
        drop(in_flight);
        assert_eq!(
            reader.join().expect("reader").probed_workspace.as_deref(),
            Some(dir.path())
        );
    }

    /// #7809: every finished tool call forces a refresh, so a burst must share
    /// one follow-up probe instead of queueing one each.
    #[test]
    fn a_burst_of_forced_refreshes_shares_one_follow_up() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;
        let gate = Arc::new(ProbeGate::default());
        let workspace = PathBuf::from("/test-burst-workspace");
        let probes = Arc::new(AtomicUsize::new(0));
        let refresh = |entered: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>| {
            let (gate, workspace, probes) =
                (Arc::clone(&gate), workspace.clone(), Arc::clone(&probes));
            std::thread::spawn(move || {
                coalesced_refresh(&gate, &workspace, || {
                    let run = probes.fetch_add(1, Ordering::SeqCst) + 1;
                    if let Some((started, release)) = entered {
                        started.send(()).expect("signal start");
                        release.recv().expect("release");
                    }
                    GitStatusSnapshot {
                        probed_workspace: Some(workspace.clone()),
                        branch: Some(format!("run-{run}")),
                        ..GitStatusSnapshot::default()
                    }
                })
            })
        };
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let first = refresh(Some((started_tx, release_rx)));
        started_rx.recv().expect("first probe started");
        let burst: Vec<_> = (0..30).map(|_| refresh(None)).collect();
        std::thread::sleep(Duration::from_millis(200));
        release_tx.send(()).expect("release first probe");
        assert_eq!(
            first.join().expect("first").branch.as_deref(),
            Some("run-1")
        );
        for waiter in burst {
            assert_eq!(
                waiter.join().expect("waiter").branch.as_deref(),
                Some("run-2"),
                "a waiter gets the probe that began after it asked"
            );
        }
        assert_eq!(probes.load(Ordering::SeqCst), 2);
    }

    /// #7809: the per-turn git lines of many agents share one fresh status.
    #[test]
    fn waiting_fresh_callers_share_the_pending_status() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;
        let key = StatusFlightKey {
            root: PathBuf::from("/test-shared-fresh-root"),
            workspace: PathBuf::from("/test-shared-fresh-root"),
        };
        let runs = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let leader_key = key.clone();
        let leader = std::thread::spawn(move || {
            single_flight_status(leader_key, move || {
                started_tx.send(()).expect("signal start");
                release_rx.recv().expect("release");
                Err("old".to_string())
            })
        });
        started_rx.recv().expect("leader started");
        let fresh: Vec<_> = (0..12)
            .map(|_| {
                let (key, runs) = (key.clone(), Arc::clone(&runs));
                std::thread::spawn(move || {
                    single_flight_status_fresh(key, move || {
                        runs.fetch_add(1, Ordering::SeqCst);
                        Err("new".to_string())
                    })
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(200));
        release_tx.send(()).expect("release leader");
        assert_eq!(leader.join().expect("leader"), Err("old".to_string()));
        for caller in fresh {
            assert_eq!(caller.join().expect("caller"), Err("new".to_string()));
        }
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    /// #7809: full-probe gates are per repository, so one slow repository
    /// cannot block a refresh of an unrelated worktree, while two callers
    /// for the same repository share one gate.
    #[test]
    fn full_probe_gates_are_per_repository() {
        let a = probe_gate_for(Path::new("/test-gate-repository-a"));
        let b = probe_gate_for(Path::new("/test-gate-repository-b"));
        assert!(!Arc::ptr_eq(&a, &b));
        assert!(Arc::ptr_eq(
            &a,
            &probe_gate_for(Path::new("/test-gate-repository-a"))
        ));
        let held = a.last_fresh.lock().expect("gate a");
        assert!(
            b.last_fresh.try_lock().is_ok(),
            "holding one repository's gate must not block another repository"
        );
        assert!(
            a.last_fresh.try_lock().is_err(),
            "the same repository shares its gate"
        );
        drop(held);
    }

    /// #7809: concurrent `git status` callers for one repository and working
    /// directory share the in-flight result instead of each spawning git.
    #[test]
    fn status_probes_for_one_repository_share_the_in_flight_result() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;
        let key = StatusFlightKey {
            root: PathBuf::from("/test-status-single-flight-root"),
            workspace: PathBuf::from("/test-status-single-flight-root"),
        };
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let leader_calls = Arc::clone(&calls);
        let leader_key = key.clone();
        let leader = std::thread::spawn(move || {
            single_flight_status(leader_key, move || {
                leader_calls.fetch_add(1, Ordering::SeqCst);
                started_tx.send(()).expect("signal leader start");
                release_rx.recv().expect("release leader");
                Err("fixture status".to_string())
            })
        });
        started_rx.recv().expect("leader started");
        let follower_key = key.clone();
        let follower = std::thread::spawn(move || {
            single_flight_status(follower_key, || {
                panic!("a follower must share the in-flight result, not run git again")
            })
        });
        // Wait until the follower holds a clone of the in-flight entry (the
        // leader and the map hold two), then let the leader finish so both
        // threads are guaranteed to overlap.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let attached = status_flights()
                .lock()
                .ok()
                .and_then(|flights| flights.get(&key).map(Arc::strong_count))
                .is_some_and(|count| count >= 3);
            if attached {
                break;
            }
            assert!(Instant::now() < deadline, "follower never attached");
            std::thread::sleep(Duration::from_millis(10));
        }
        release_tx.send(()).expect("release leader");
        let (leader_result, follower_result) = (
            leader.join().expect("leader thread"),
            follower.join().expect("follower thread"),
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(leader_result, follower_result);
        assert!(leader_result.is_err());
    }

    /// #7809: a subdirectory reads changed paths relative to itself, so only
    /// callers reading from the same working directory share a status flight.
    #[test]
    fn status_flights_do_not_merge_different_working_directories() {
        let root = Path::new("/test-flight-repository");
        let sub = Path::new("/test-flight-repository/sub");
        let at_root = status_flight_key(root, root);
        let from_sub = status_flight_key(root, sub);
        assert_ne!(at_root, from_sub);
        assert_eq!(at_root, status_flight_key(root, root));
        assert_eq!(from_sub, status_flight_key(root, sub));
    }

    /// #7809: a forced refresh must not reuse a probe that started before the
    /// change it is refreshing after; it reserves the successor slot at once,
    /// waits for the older probe, then runs its own.
    #[test]
    fn a_fresh_probe_waits_for_the_in_flight_one_then_runs_its_own() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;
        let key = StatusFlightKey {
            root: PathBuf::from("/test-fresh-flight-root"),
            workspace: PathBuf::from("/test-fresh-flight-root"),
        };
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let leader_calls = Arc::clone(&calls);
        let leader_key = key.clone();
        let leader = std::thread::spawn(move || {
            single_flight_status(leader_key, move || {
                leader_calls.fetch_add(1, Ordering::SeqCst);
                started_tx.send(()).expect("signal leader start");
                release_rx.recv().expect("release leader");
                Err("stale status".to_string())
            })
        });
        started_rx.recv().expect("leader started");
        let first_flight = status_flights()
            .lock()
            .expect("flights")
            .get(&key)
            .cloned()
            .expect("leader flight");
        let fresh_calls = Arc::clone(&calls);
        let fresh_key = key.clone();
        let fresh = std::thread::spawn(move || {
            single_flight_status_fresh(fresh_key, move || {
                fresh_calls.fetch_add(1, Ordering::SeqCst);
                Err("fresh status".to_string())
            })
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let reserved = status_flights()
                .lock()
                .ok()
                .and_then(|flights| flights.get(&key).cloned())
                .is_some_and(|current| !Arc::ptr_eq(&current, &first_flight));
            if reserved {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "fresh caller never reserved the slot"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        release_tx.send(()).expect("release leader");
        let leader_result = leader.join().expect("leader thread");
        let fresh_result = fresh.join().expect("fresh thread");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(leader_result, Err("stale status".to_string()));
        assert_eq!(fresh_result, Err("fresh status".to_string()));
        assert!(
            !status_flights().lock().expect("flights").contains_key(&key),
            "the completed fresh flight leaves no slot behind"
        );
    }

    /// #7809: a fresh caller keeps its reserved slot when ordinary callers
    /// arrive, so they cannot starve it by opening new flights in between.
    #[test]
    fn a_fresh_caller_cannot_be_starved_by_ordinary_callers() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;
        let key = StatusFlightKey {
            root: PathBuf::from("/test-starve-flight-root"),
            workspace: PathBuf::from("/test-starve-flight-root"),
        };
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let leader_calls = Arc::clone(&calls);
        let leader_key = key.clone();
        let leader = std::thread::spawn(move || {
            single_flight_status(leader_key, move || {
                leader_calls.fetch_add(1, Ordering::SeqCst);
                started_tx.send(()).expect("signal leader start");
                release_rx.recv().expect("release leader");
                Err("stale status".to_string())
            })
        });
        started_rx.recv().expect("leader started");
        let first_flight = status_flights()
            .lock()
            .expect("flights")
            .get(&key)
            .cloned()
            .expect("leader flight");
        let fresh_calls = Arc::clone(&calls);
        let fresh_key = key.clone();
        let fresh = std::thread::spawn(move || {
            single_flight_status_fresh(fresh_key, move || {
                fresh_calls.fetch_add(1, Ordering::SeqCst);
                Err("fresh status".to_string())
            })
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let fresh_flight = loop {
            let reserved = status_flights()
                .lock()
                .ok()
                .and_then(|flights| flights.get(&key).cloned());
            if let Some(current) = reserved.filter(|current| !Arc::ptr_eq(current, &first_flight)) {
                break current;
            }
            assert!(
                Instant::now() < deadline,
                "fresh caller never reserved the slot"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let ordinary_calls = Arc::clone(&calls);
        let ordinary_key = key.clone();
        let ordinary = std::thread::spawn(move || {
            single_flight_status(ordinary_key, move || {
                ordinary_calls.fetch_add(1, Ordering::SeqCst);
                Err("ordinary status".to_string())
            })
        });
        loop {
            if Arc::strong_count(&fresh_flight) >= 4 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "ordinary caller never joined the reserved fresh flight"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        release_tx.send(()).expect("release leader");
        let leader_result = leader.join().expect("leader thread");
        let fresh_result = fresh.join().expect("fresh thread");
        let ordinary_result = ordinary.join().expect("ordinary thread");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(leader_result, Err("stale status".to_string()));
        assert_eq!(
            fresh_result,
            Err("fresh status".to_string()),
            "the reserved fresh probe runs its own command"
        );
        assert_eq!(ordinary_result, fresh_result);
    }

    /// #7809: porcelain v2 capability classification must not depend on the
    /// user's locale translating git diagnostics.
    #[test]
    fn status_probe_runs_with_a_stable_locale() {
        let dir = tempfile::tempdir().expect("tempdir");
        let command =
            git_read_command(dir.path(), &["status", "--porcelain=v2"], true).expect("git command");
        let envs: std::collections::HashMap<String, Option<std::ffi::OsString>> = command
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(std::ffi::OsStr::to_os_string),
                )
            })
            .collect();
        assert_eq!(
            envs.get("LC_ALL"),
            Some(&Some(std::ffi::OsString::from("C")))
        );
        assert_eq!(envs.get("LANG"), Some(&Some(std::ffi::OsString::from("C"))));
        assert!(
            matches!(envs.get("LANGUAGE"), None | Some(None)),
            "LANGUAGE must not survive into the status probe: {envs:?}"
        );
    }

    /// #7809: only a git that rejects the porcelain v2 option itself may fall
    /// back to the legacy calls; every other status failure must be reported.
    #[test]
    fn only_a_rejected_porcelain_v2_option_falls_back_to_legacy_git() {
        assert!(porcelain_v2_rejected(
            "error: option `porcelain' takes no value\n"
        ));
        assert!(porcelain_v2_rejected(
            "error: unknown option `porcelain=v2'\n"
        ));
        assert!(porcelain_v2_rejected(
            "fatal: unsupported porcelain version 'v9'"
        ));
        assert!(!porcelain_v2_rejected(
            "fatal: index file smaller than expected"
        ));
        assert!(!porcelain_v2_rejected("git status timed out after 60s"));
    }

    #[test]
    fn parse_worktree_porcelain() {
        let raw = "\
worktree /repo
HEAD abc
branch refs/heads/main

worktree /repo/.cw-worktrees/feat
HEAD def
branch refs/heads/feat
locked
";
        let entries = parse_worktree_list(raw);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].branch.as_deref(), Some("main"));
        assert!(entries[1].locked);
        assert_eq!(entries[1].branch.as_deref(), Some("feat"));
    }

    #[test]
    fn chrome_label_marks_dirty_and_divergence() {
        let snap = GitStatusSnapshot {
            root: Some("/repo".into()),
            repository_name: Some("repo".into()),
            branch: Some("main".into()),
            dirty: true,
            ahead: 2,
            behind: 1,
            ..GitStatusSnapshot::default()
        };
        assert_eq!(chrome_label(&snap).as_deref(), Some("repo · main* ↑2 ↓1"));
    }

    #[test]
    fn chrome_label_identifies_a_linked_worktree() {
        let snap = GitStatusSnapshot {
            root: Some("/repo/.cw-worktrees/feature".into()),
            repository_name: Some("repo".into()),
            branch: Some("feature".into()),
            dirty: true,
            ..GitStatusSnapshot::default()
        };

        assert_eq!(
            chrome_label(&snap).as_deref(),
            Some("repo/feature · feature*")
        );
    }

    #[test]
    fn chrome_label_omits_dirty_marker_when_clean() {
        let snap = GitStatusSnapshot {
            root: Some("/repo".into()),
            repository_name: Some("repo".into()),
            branch: Some("main".into()),
            dirty: false,
            ..GitStatusSnapshot::default()
        };
        assert_eq!(chrome_label(&snap).as_deref(), Some("repo · main"));
    }

    #[test]
    fn chrome_label_keeps_location_when_the_ref_is_unknown() {
        let snap = GitStatusSnapshot {
            root: Some("/repo/.cw-worktrees/feature".into()),
            repository_name: Some("repo".into()),
            branch: None,
            dirty: true,
            ..GitStatusSnapshot::default()
        };
        assert_eq!(chrome_label(&snap).as_deref(), Some("repo/feature*"));
    }

    #[test]
    fn chrome_label_is_absent_without_a_repo_or_ref() {
        assert_eq!(
            chrome_label(&GitStatusSnapshot {
                error: Some("not a git repository".into()),
                ..GitStatusSnapshot::default()
            }),
            None
        );
    }

    #[test]
    fn repository_name_uses_the_common_git_directory_for_worktrees() {
        assert_eq!(
            repository_name_from_common_dir(
                Path::new("/repo/.cw-worktrees/feature"),
                Path::new("/repo/.git")
            )
            .as_deref(),
            Some("repo")
        );
        assert_eq!(
            repository_name_from_common_dir(Path::new("/repo"), Path::new(".git")).as_deref(),
            Some("repo")
        );
    }

    #[test]
    fn porcelain_v2_carries_branch_upstream_divergence_and_every_change() {
        let raw = [
            "# branch.oid 1234567890abcdef1234567890abcdef12345678",
            "# branch.head main",
            "# branch.upstream origin/main",
            "# branch.ab +2 -1",
            "1 M. N... 100644 100644 100644 aaa bbb src/lib.rs",
            "1 .M N... 100644 100644 100644 aaa bbb docs/a file.md",
            "2 R. N... 100644 100644 100644 aaa bbb R100 new.rs",
            "old.rs",
            "u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict.rs",
            "? scratch.txt",
            "! target",
            "",
        ]
        .join("\0");
        let status = parse_porcelain_v2(&raw).expect("porcelain v2");
        assert_eq!(status.head.as_deref(), Some("main"));
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert_eq!((status.ahead, status.behind), (2, 1));
        assert_eq!(
            status.changes,
            ChangeCounts {
                // The UU record is a conflict only, not also staged and
                // modified (U08-m2).
                staged: 2,
                modified: 1,
                untracked: 1,
                conflicts: 1,
            }
        );
        let paths = status
            .changed_paths
            .iter()
            .map(|path| (path.code.as_str(), path.path.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                ("M ", "src/lib.rs"),
                (" M", "docs/a file.md"),
                ("R ", "new.rs"),
                ("UU", "conflict.rs"),
                ("??", "scratch.txt"),
            ]
        );
        assert_eq!(
            status_line(&status).as_deref(),
            Some("main | 2 staged, 1 modified, 1 untracked, 1 conflicts")
        );
    }

    #[test]
    fn all_unmerged_records_are_conflicts() {
        for code in ["AA", "DD", "AU", "UA", "DU", "UD", "UU"] {
            let raw = format!(
                "# branch.head main\0u {code} N... 100644 100644 100644 100644 aaa bbb ccc conflict.rs\0"
            );
            let status = parse_porcelain_v2(&raw).unwrap();
            assert_eq!(status.changes.conflicts, 1, "{code}");
            assert_eq!(
                (status.changes.staged, status.changes.modified),
                (0, 0),
                "{code} is not also staged or modified"
            );
            assert!(status_line(&status).unwrap().contains("1 conflicts"));
            let (legacy, _, _) = parse_porcelain_v1(&format!("{code} conflict.rs\n"));
            assert_eq!(legacy.conflicts, 1, "legacy {code}");
            assert_eq!((legacy.staged, legacy.modified), (0, 0), "legacy {code}");
        }
    }

    #[test]
    fn changed_path_count_survives_the_display_cap() {
        for count in [1, MAX_CHANGED_PATHS, MAX_CHANGED_PATHS + 1] {
            let mut raw = "# branch.head main\0".to_string();
            let mut legacy = String::new();
            for index in 0..count {
                raw.push_str(&format!(
                    "1 MM N... 100644 100644 100644 aaa bbb file-{index}\0"
                ));
                legacy.push_str(&format!("MM file-{index}\n"));
            }
            let status = parse_porcelain_v2(&raw).unwrap();
            assert_eq!(status.changed_path_count, count);
            assert_eq!(status.changed_paths.len(), count.min(MAX_CHANGED_PATHS));
            let (_, paths, path_count) = parse_porcelain_v1(&legacy);
            assert_eq!(path_count, count);
            assert_eq!(paths.len(), count.min(MAX_CHANGED_PATHS));
        }
    }

    #[test]
    fn porcelain_v2_detached_and_unborn_heads() {
        let detached =
            parse_porcelain_v2("# branch.oid 1234567890abcdef\0# branch.head (detached)\0")
                .expect("v2");
        assert_eq!(detached.head, None);
        assert_eq!(
            status_line(&detached).as_deref(),
            Some("detached:1234567 | clean")
        );
        let unborn =
            parse_porcelain_v2("# branch.oid (initial)\0# branch.head main\0").expect("v2");
        assert_eq!(unborn.oid, None);
        assert_eq!(status_line(&unborn).as_deref(), Some("main | clean"));
        // Porcelain v1 (a git too old for v2) has no branch header: the
        // caller falls back to the old calls.
        assert_eq!(parse_porcelain_v2(" M src/lib.rs\n?? new.rs\n"), None);
        let (counts, paths, _) = parse_porcelain_v1(" M src/lib.rs\n?? new.rs\n");
        assert_eq!((counts.modified, counts.untracked), (1, 1));
        assert_eq!(paths[1].path, "new.rs");
    }

    #[test]
    fn recent_commits_parse_the_unit_separated_log() {
        let commits = parse_recent_commits("abc1234\u{1f}fix: a thing\u{1f}3 hours ago\nbad\n");
        assert_eq!(
            commits,
            [RecentCommit {
                hash: "abc1234".to_string(),
                subject: "fix: a thing".to_string(),
                when: "3 hours ago".to_string(),
            }]
        );
    }

    fn git(dir: &Path, args: &[&str]) {
        let mut all = vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ];
        all.extend_from_slice(args);
        git_write(dir, &all).expect("git");
    }

    /// Even status may run repository-selected fsmonitor or clean-filter
    /// code. A background read must neither run it nor expose parent env.
    #[cfg(unix)]
    #[test]
    fn automatic_git_status_does_not_execute_repository_helpers() {
        use std::os::unix::fs::PermissionsExt;
        let _lock = crate::test_support::lock_test_env();
        let _sentinel = crate::test_support::EnvVarGuard::set(
            "CODEWHALE_TEST_GIT_POLL_SECRET",
            "git-poll-sentinel",
        );
        let dir = tempfile::tempdir().expect("repo");
        let hooks = tempfile::tempdir().expect("private hooks");
        let repo = dir.path();
        git(repo, &["init", "--initial-branch=main"]);
        std::fs::write(repo.join("tracked.txt"), "one\n").unwrap();
        std::fs::write(repo.join(".gitattributes"), "*.txt filter=fixture\n").unwrap();
        git(repo, &["add", "."]);
        git(repo, &["commit", "-m", "first commit"]);
        let fsmonitor_seen = hooks.path().join("fsmonitor-seen");
        let filter_seen = hooks.path().join("filter-seen");
        for (name, marker, ending) in [
            ("fsmonitor.sh", &fsmonitor_seen, "exit 1"),
            ("clean.sh", &filter_seen, "cat"),
        ] {
            let script = hooks.path().join(name);
            std::fs::write(
                &script,
                format!(
                    "#!/bin/sh\nprintf 'leak=%s\\n' \"${{CODEWHALE_TEST_GIT_POLL_SECRET-unset}}\" >> '{}'\n{ending}\n",
                    marker.display(),
                ),
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        git(
            repo,
            &[
                "config",
                "core.fsmonitor",
                &hooks.path().join("fsmonitor.sh").to_string_lossy(),
            ],
        );
        git(
            repo,
            &[
                "config",
                "filter.fixture.clean",
                &hooks.path().join("clean.sh").to_string_lossy(),
            ],
        );
        git(repo, &["config", "filter.fixture.required", "true"]);
        // Same length forces content comparison instead of the cheap size check.
        std::fs::write(repo.join("tracked.txt"), "two\n").unwrap();
        let snapshot = probe_status(repo);
        assert_eq!(snapshot.error, None);
        assert_eq!(snapshot.branch.as_deref(), Some("main"));
        assert!(
            snapshot.dirty && snapshot.changes.modified >= 1,
            "{snapshot:?}"
        );
        for marker in [&fsmonitor_seen, &filter_seen] {
            assert!(
                !marker.exists(),
                "automatic read ran a repository helper: {}",
                std::fs::read_to_string(marker).unwrap_or_default(),
            );
        }
    }

    /// log.showSignature can run the repository's gpg.program even with
    /// captured stdout. Recent-commit polling never requests verification.
    #[cfg(unix)]
    #[test]
    fn automatic_git_log_does_not_execute_a_signature_helper() {
        use std::io::Write as _;
        use std::os::unix::fs::PermissionsExt;
        use std::process::Stdio;
        let _lock = crate::test_support::lock_test_env();
        let _sentinel = crate::test_support::EnvVarGuard::set(
            "CODEWHALE_TEST_GIT_POLL_SECRET",
            "git-poll-sentinel",
        );
        let dir = tempfile::tempdir().expect("repo");
        let hooks = tempfile::tempdir().expect("private hooks");
        let repo = dir.path();
        git(repo, &["init", "--initial-branch=main"]);
        std::fs::write(repo.join("tracked.txt"), "one\n").unwrap();
        git(repo, &["add", "."]);
        git(repo, &["commit", "-m", "first commit"]);
        let unsigned = git_write(repo, &["cat-file", "commit", "HEAD"]).unwrap();
        let (headers, message) = unsigned.split_once("\n\n").unwrap();
        let signed = format!(
            "{headers}\ngpgsig -----BEGIN PGP SIGNATURE-----\n fixture\n -----END PGP SIGNATURE-----\n\n{message}"
        );
        let mut child = Git::command()
            .expect("git available")
            .args(["hash-object", "-t", "commit", "-w", "--stdin"])
            .current_dir(repo)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(signed.as_bytes())
            .unwrap();
        let object = child.wait_with_output().unwrap();
        assert!(object.status.success());
        let oid = String::from_utf8(object.stdout).unwrap();
        git(repo, &["update-ref", "HEAD", oid.trim()]);
        let marker = hooks.path().join("signature-seen");
        let script = hooks.path().join("signature.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf 'leak=%s\\n' \"${{CODEWHALE_TEST_GIT_POLL_SECRET-unset}}\" >> '{}'\nexit 1\n",
                marker.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(repo, &["config", "gpg.program", &script.to_string_lossy()]);
        git(
            repo,
            &["config", "gpg.openpgp.program", &script.to_string_lossy()],
        );
        git(repo, &["config", "log.showSignature", "true"]);
        let log = git_output(repo, &["log", "-1", "--format=%s"]).unwrap();
        assert!(log.contains("first commit"), "{log}");
        assert!(
            !marker.exists(),
            "automatic log ran a signature helper: {}",
            std::fs::read_to_string(marker).unwrap_or_default(),
        );
    }

    /// One probe of a real repository: branch, changes, commits, and the
    /// badge string, through the shared status reader.
    #[test]
    fn a_probe_of_a_real_repository_fills_the_git_view() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path();
        git(repo, &["init", "--initial-branch=main"]);
        std::fs::write(repo.join("tracked.txt"), "one\n").unwrap();
        git(repo, &["add", "tracked.txt"]);
        git(repo, &["commit", "-m", "first commit"]);
        std::fs::write(repo.join("tracked.txt"), "two\n").unwrap();
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();

        let snap = probe_status(repo);
        assert_eq!(snap.error, None);
        assert_eq!(snap.branch.as_deref(), Some("main"));
        assert!(!snap.detached && !snap.has_upstream && !snap.is_linked_worktree);
        assert_eq!((snap.changes.modified, snap.changes.untracked), (1, 1));
        assert!(snap.dirty);
        assert_eq!(snap.changed_path_count, 2);
        assert_eq!(snap.recent_commits.len(), 1);
        assert_eq!(snap.recent_commits[0].subject, "first commit");
        assert_eq!(
            context_line(&snap).as_deref(),
            Some("main | 1 modified, 1 untracked")
        );
        // The engine's per-turn line reads the same parser and formatter.
        assert_eq!(
            crate::git_status::collect(repo).as_deref(),
            Some("main | 1 modified, 1 untracked")
        );
    }
    fn git_fixture_root(dir: &tempfile::TempDir) -> PathBuf {
        let root = dir.path().canonicalize().expect("canonical tempdir");
        #[cfg(windows)]
        if let Some(path) = root.to_str() {
            if let Some(share) = path.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{share}"));
            }
            if let Some(drive) = path.strip_prefix(r"\\?\") {
                return PathBuf::from(drive);
            }
        }
        root
    }

    fn worktree_fixture() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = git_fixture_root(&dir);
        let main = base.join("main");
        std::fs::create_dir(&main).expect("main dir");
        git(&main, &["init", "-q", "-b", "main"]);
        std::fs::write(main.join("a.txt"), "a\n").expect("write");
        git(&main, &["add", "-A"]);
        git(&main, &["commit", "-q", "-m", "first"]);
        let linked = base.join("linked").display().to_string();
        let locked = base.join("locked").display().to_string();
        let detached = base.join("detached").display().to_string();
        git(&main, &["worktree", "add", "-q", "-b", "feat", &linked]);
        git(&main, &["worktree", "add", "-q", "-b", "held", &locked]);
        git(&main, &["worktree", "lock", "--reason", "usb", &locked]);
        git(&main, &["worktree", "add", "-q", "--detach", &detached]);
        (dir, main)
    }

    fn git_worktree_list(workspace: &Path) -> Vec<WorktreeEntry> {
        parse_worktree_list(
            &git_output(workspace, &["worktree", "list", "--porcelain"]).expect("worktree list"),
        )
    }

    #[test]
    fn gix_worktree_list_matches_git() {
        let (dir, main) = worktree_fixture();
        let expected = git_worktree_list(&main);
        assert_eq!(expected.len(), 4, "{expected:?}");
        assert!(expected.iter().any(|entry| entry.locked));
        assert!(expected.iter().any(|entry| entry.branch.is_none()));
        assert_eq!(read_worktrees(&main), Ok(expected));
        let linked = git_fixture_root(&dir).join("linked");
        assert_eq!(read_worktrees(&linked), Ok(git_worktree_list(&linked)));
    }

    #[test]
    fn gix_worktree_list_follows_git_path_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = git_fixture_root(&dir);
        let main = base.join("main");
        std::fs::create_dir(&main).expect("main dir");
        git(&main, &["init", "-q", "-b", "main"]);
        std::fs::write(main.join("a.txt"), "a\n").expect("write");
        git(&main, &["add", "-A"]);
        git(&main, &["commit", "-q", "-m", "first"]);
        for (branch, path) in [
            ("zeta", "a/zeta"),
            ("alpha", "b/alpha"),
            ("upper", "c/Beta"),
            ("lower", "c/alpha"),
            ("moved", "d/first"),
        ] {
            let path = base.join(path).display().to_string();
            git(&main, &["worktree", "add", "-q", "-b", branch, &path]);
        }
        let first = base.join("d/first").display().to_string();
        let moved = base.join("0/last").display().to_string();
        std::fs::create_dir(base.join("0")).expect("move parent");
        git(&main, &["worktree", "move", &first, &moved]);
        let expected = git_worktree_list(&main);
        assert_eq!(expected.len(), 6, "{expected:?}");
        assert_eq!(read_worktrees(&main), Ok(expected));
    }

    #[test]
    fn gix_worktree_list_matches_git_for_a_bare_repository() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = git_fixture_root(&dir);
        let seed = base.join("seed");
        std::fs::create_dir(&seed).expect("seed dir");
        git(&seed, &["init", "-q", "-b", "main"]);
        std::fs::write(seed.join("a.txt"), "a\n").expect("write");
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "-q", "-m", "first"]);
        let bare = base.join("repo.git");
        git(
            &base,
            &["clone", "-q", "--bare", "seed", &bare.display().to_string()],
        );
        let checkout = base.join("checkout").display().to_string();
        git(&bare, &["worktree", "add", "-q", "-b", "work", &checkout]);
        let checkout = base.join("checkout");
        let expected = git_worktree_list(&checkout);
        assert!(expected[0].bare, "{expected:?}");
        assert_eq!(read_worktrees(&checkout), Ok(expected));
    }

    #[cfg(unix)]
    #[test]
    fn worktree_listing_spawns_no_git() {
        use std::os::unix::fs::PermissionsExt;
        const PROBE: &str = "CODEWHALE_TEST_WORKTREE_SPAWN_PROBE";
        if let Some(main) = std::env::var_os(PROBE) {
            assert_eq!(
                read_worktrees(Path::new(&main)).expect("worktrees").len(),
                4
            );
            let control = std::process::Command::new("git")
                .arg("--version")
                .output()
                .expect("control git");
            assert!(control.status.success());
            return;
        }
        let (dir, main) = worktree_fixture();
        let real_git = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
            .map(|entry| entry.join("git"))
            .find(|candidate| candidate.is_file())
            .expect("git on PATH");
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).expect("bin dir");
        let log = dir.path().join("spawns.log");
        let wrapper = bin.join("git");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\nexec '{}' \"$@\"\n",
                log.display(),
                real_git.display()
            ),
        )
        .expect("wrapper");
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
            &std::env::var_os("PATH").expect("PATH"),
        )))
        .expect("PATH");
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "git_status::tests::worktree_listing_spawns_no_git",
                "--nocapture",
            ])
            .env(PROBE, &main)
            .env("PATH", &path)
            .output()
            .expect("child test process");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        assert_eq!(
            std::fs::read_to_string(&log).unwrap_or_default(),
            "--version\n",
            "only the control start may reach git"
        );
    }

    fn real_git_list(workspace: &Path) -> Result<String, String> {
        git_output(workspace, &["worktree", "list", "--porcelain"])
    }

    #[test]
    fn a_failed_gix_read_falls_back_to_git_worktree_list() {
        let (_dir, main) = worktree_fixture();
        let expected = git_worktree_list(&main);
        assert_eq!(expected.len(), 4, "{expected:?}");
        for error in [
            GitReadError::Unsupported("untrusted".to_string()),
            GitReadError::Corrupt("bad".to_string()),
            GitReadError::Incomplete("one entry".to_string()),
            GitReadError::NotRepository,
        ] {
            assert_eq!(
                worktrees_from_read(Err(error), || real_git_list(&main)),
                Ok(expected.clone())
            );
        }
    }

    #[test]
    fn cancelled_and_refused_worktree_reads_never_reach_git() {
        for error in [
            GitReadError::Cancelled,
            GitReadError::Refused("too large".to_string()),
        ] {
            let message = error.to_string();
            assert_eq!(
                worktrees_from_read(Err(error), || panic!("terminal errors must not start git")),
                Err(message)
            );
        }

        let (_dir, main) = worktree_fixture();
        let config = main.join(".git/config");
        let mut text = std::fs::read_to_string(&config).expect("config");
        text.push_str(&"# padding\n".repeat(120_000));
        std::fs::write(&config, text).expect("oversized config");
        let read = codewhale_util::git_metadata::read_worktrees(&main, &AtomicBool::new(false));
        assert!(matches!(read, Err(GitReadError::Refused(_))), "{read:?}");
        let cancelled = codewhale_util::git_metadata::read_worktrees(&main, &AtomicBool::new(true));
        assert!(
            matches!(cancelled, Err(GitReadError::Cancelled)),
            "{cancelled:?}"
        );
    }

    #[test]
    fn a_linked_worktree_that_fails_to_open_is_not_dropped() {
        let (_dir, main) = worktree_fixture();
        let expected = git_worktree_list(&main);
        git(&main, &["config", "extensions.worktreeConfig", "true"]);
        std::fs::write(
            main.join(".git/worktrees/linked/config.worktree"),
            "[broken\n",
        )
        .expect("break the linked config");
        let read = codewhale_util::git_metadata::read_worktrees(&main, &AtomicBool::new(false));
        assert!(matches!(read, Err(GitReadError::Incomplete(_))), "{read:?}");
        assert_eq!(read_worktrees(&main), Ok(expected));

        let error = worktrees_from_read(read, || Err("git timed out\n".to_string()))
            .expect_err("both reads failed");
        assert!(error.contains("incomplete git read"), "{error}");
        assert!(
            error.ends_with("git worktree list failed: git timed out"),
            "{error}"
        );
    }

    #[test]
    fn a_top_level_worktree_read_failure_falls_back_to_git() {
        let dir = tempfile::tempdir().expect("tempdir");
        let main = git_fixture_root(&dir);
        git(&main, &["init", "-q", "-b", "main"]);
        std::fs::write(main.join("a.txt"), "a\n").expect("write");
        git(&main, &["add", "-A"]);
        git(&main, &["commit", "-q", "-m", "first"]);
        std::fs::write(main.join(".git/worktrees"), "not a directory\n").expect("worktrees file");
        let read = codewhale_util::git_metadata::read_worktrees(&main, &AtomicBool::new(false));
        assert!(matches!(read, Err(GitReadError::Corrupt(_))), "{read:?}");
        let listed = read_worktrees(&main).expect("git fallback");
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed, git_worktree_list(&main));
    }

    #[test]
    fn a_failed_fallback_reports_the_error_and_keeps_the_last_list() {
        let (_dir, main) = worktree_fixture();
        let last = probe_status_inner(&main, false, read_worktrees);
        assert_eq!(last.worktrees.len(), 4);
        assert_eq!(last.worktrees_error, None);

        let mut failed = probe_status_inner(&main, false, |_| {
            worktrees_from_read(Err(GitReadError::Corrupt("bad".to_string())), || {
                Err("git gone".to_string())
            })
        });
        assert_eq!(failed.error, None);
        assert_eq!(failed.branch.as_deref(), Some("main"));
        assert!(failed.worktrees.is_empty());
        assert_eq!(
            failed.worktrees_error.as_deref(),
            Some("corrupt git repository: bad; git worktree list failed: git gone")
        );
        assert!(!can_probe_status_only(&failed, &main));

        keep_last_worktrees(&mut failed, &GitStatusSnapshot::default());
        assert!(
            failed.worktrees.is_empty(),
            "no list from another repository"
        );
        keep_last_worktrees(&mut failed, &last);
        assert_eq!(failed.worktrees, last.worktrees);
        assert!(failed.worktrees_error.is_some());

        let mut recovered = probe_status_inner(&main, false, |_| Ok(Vec::new()));
        keep_last_worktrees(&mut recovered, &last);
        assert!(
            recovered.worktrees.is_empty(),
            "a real empty list stays empty"
        );
    }

    #[test]
    fn a_stalled_worktree_read_is_cancelled_and_its_late_result_discarded() {
        let (_dir, main) = worktree_fixture();
        let budget = Duration::from_millis(50);
        let (release, released) = mpsc::channel::<()>();
        let (finished, finish) = mpsc::channel();
        let stalled = probe_status_inner(&main, false, |root| {
            let read = bounded_worktree_read(root, budget, move |_, cancel| {
                released.recv().expect("release");
                finished
                    .send(cancel.load(Ordering::Relaxed))
                    .expect("report cancellation");
                Ok(vec![GitWorktree {
                    path: PathBuf::from("/late"),
                    branch: None,
                    bare: false,
                    locked: false,
                }])
            })?;
            worktrees_from_read(read, || panic!("a timed out read must not start git"))
        });
        assert_eq!(stalled.error, None);
        assert_eq!(stalled.branch.as_deref(), Some("main"));
        assert!(stalled.worktrees.is_empty());
        assert_eq!(
            stalled.worktrees_error.as_deref(),
            Some("worktree list read timed out after 50ms")
        );

        let claimed_root = stalled.root.as_deref().expect("probed repository root");
        for _ in 0..5 {
            let refused = bounded_worktree_read(claimed_root, budget, |_, _| {
                panic!("a second worker started behind a stalled one")
            });
            assert_eq!(
                refused.expect_err("the stalled read still holds the slot"),
                "an earlier worktree list read has not finished yet"
            );
        }
        let (_other_dir, other) = worktree_fixture();
        assert_eq!(read_worktrees(&other).expect("another repository").len(), 4);

        release.send(()).expect("release the stalled read");
        assert!(finish.recv().expect("late read finished"), "not cancelled");
        let deadline = Instant::now() + Duration::from_secs(30);
        while worktree_reads()
            .lock()
            .expect("reads")
            .contains(claimed_root)
        {
            assert!(Instant::now() < deadline, "the slot was never released");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(read_worktrees(&main), Ok(git_worktree_list(&main)));
    }

    #[test]
    fn an_unreadable_linked_head_keeps_the_rest_of_the_list() {
        let (_dir, main) = worktree_fixture();
        let before = read_worktrees(&main).expect("before");
        let linked = before
            .iter()
            .position(|entry| entry.branch.as_deref() == Some("feat"))
            .expect("linked feat entry");
        std::fs::write(main.join(".git/worktrees/linked/HEAD"), "garbage\n").expect("break HEAD");
        let after = read_worktrees(&main).expect("after");
        assert_eq!(after.len(), before.len(), "{after:?}");
        assert_eq!(after[linked].path, before[linked].path);
        assert_eq!(after[linked].branch, None);
        assert_eq!(after[0], before[0]);
    }

    #[test]
    fn worktree_listing_takes_no_lock() {
        fn tree(dir: &Path, out: &mut Vec<(PathBuf, u64)>) {
            for entry in std::fs::read_dir(dir).expect("read dir") {
                let entry = entry.expect("entry");
                let meta = entry.metadata().expect("metadata");
                if meta.is_dir() {
                    tree(&entry.path(), out);
                } else {
                    out.push((entry.path(), meta.len()));
                }
            }
        }
        let (_dir, main) = worktree_fixture();
        let git_dir = main.join(".git");
        let held = git_dir.join("index.lock");
        std::fs::write(&held, "").expect("held lock");
        let mut before = Vec::new();
        tree(&git_dir, &mut before);
        before.sort();

        assert_eq!(read_worktrees(&main).expect("worktrees").len(), 4);

        let mut after = Vec::new();
        tree(&git_dir, &mut after);
        after.sort();
        assert_eq!(before, after, "the read changed the git directory");
        assert!(held.exists());
        assert!(
            !after
                .iter()
                .any(|(path, _)| path != &held && path.extension().is_some_and(|ext| ext == "lock")),
            "{after:?}"
        );
    }
}
