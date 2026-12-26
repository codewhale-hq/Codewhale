//! The device-side ledger: what was already reported, and what is waiting.
//!
//! One JSON document, `ledger.json`, beside the other telemetry state. It holds
//! days, closed categories and counts. It holds no identifier. Every function
//! here is pure over a [`Ledger`] value so the rules can be checked against the
//! shared reference vectors; [`super::store`] owns the file.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::schema::{
    Answer, Elapsed, FailedBefore, Feature, FeatureStage, HealthCounters, LOCAL_DAY_CAP,
    LOCAL_MAX_DAYS_AGO, Level, LocalEvent, Prompt, Reason, RunClass, Scope, Stage,
};
use crate::event::Surface;

/// Format version of the ledger file.
pub(crate) const LEDGER_VERSION: u32 = 1;

/// A feature used again within this many days is a repeat, later a return.
const REPEAT_DAYS: i64 = 28;

/// An in-flight mark older than this is ignored.
pub(crate) const IN_FLIGHT_STALE_MS: u64 = 60_000;

/// Most facts the ledger keeps waiting. The oldest are dropped past this.
pub(crate) const MAX_PENDING: usize = 256;

/// Short error exits of a service inside this window count towards a restart
/// loop.
const SERVICE_FAILURE_WINDOW_SECS: i64 = 3600;

/// This many short error exits in the window suppress the next ones.
pub(crate) const SERVICE_FAILURE_THRESHOLD: usize = 3;

const SERVICE_FAILURES_KEPT: usize = 8;

/// A UTC calendar day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Day(chrono::NaiveDate);

impl Day {
    pub(crate) fn today() -> Self {
        Self(chrono::Utc::now().date_naive())
    }

    pub(crate) fn from_unix_secs(secs: i64) -> Option<Self> {
        chrono::DateTime::from_timestamp(secs, 0).map(|at| Self(at.date_naive()))
    }

    pub(crate) fn days_since(self, earlier: Self) -> i64 {
        self.0.signed_duration_since(earlier.0).num_days()
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.format("%Y-%m-%d"))
    }
}

impl FromStr for Day {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.len() != 10 {
            return Err(());
        }
        chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .map(Self)
            .map_err(|_| ())
    }
}

macro_rules! string_serde {
    ($name:ident, $expecting:literal) => {
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(deserializer)?;
                raw.parse()
                    .map_err(|()| serde::de::Error::custom($expecting))
            }
        }
    };
}

string_serde!(Day, "a UTC day written YYYY-MM-DD");

/// Which track a key names: the whole home, or one surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackScope {
    Home,
    Surface(Surface),
}

impl TrackScope {
    fn rank(self) -> (u8, &'static str) {
        match self {
            Self::Home => (0, ""),
            Self::Surface(surface) => (1, surface.as_str()),
        }
    }
}

impl Ord for TrackScope {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank().cmp(&other.rank())
    }
}

impl PartialOrd for TrackScope {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// `home|engaged|interactive` or `<surface>|launch|ci`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TrackKey {
    pub scope: TrackScope,
    pub level: Level,
    pub run_class: RunClass,
}

impl fmt::Display for TrackKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scope = match self.scope {
            TrackScope::Home => "home",
            TrackScope::Surface(surface) => surface.as_str(),
        };
        write!(
            f,
            "{scope}|{}|{}",
            self.level.as_str(),
            self.run_class.as_str()
        )
    }
}

impl FromStr for TrackKey {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let mut parts = value.split('|');
        let (Some(scope), Some(level), Some(run_class), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(());
        };
        let scope = if scope == "home" {
            TrackScope::Home
        } else {
            let surface = Surface::parse(scope).ok_or(())?;
            if !super::schema::is_local_surface(surface) {
                return Err(());
            }
            TrackScope::Surface(surface)
        };
        Ok(Self {
            scope,
            level: Level::parse(level).ok_or(())?,
            run_class: RunClass::parse(run_class).ok_or(())?,
        })
    }
}

string_serde!(TrackKey, "a track key written scope|level|run_class");

/// `interactive|agent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FeatureKey {
    pub run_class: RunClass,
    pub feature: Feature,
}

impl fmt::Display for FeatureKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}|{}", self.run_class.as_str(), self.feature.as_str())
    }
}

impl FromStr for FeatureKey {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (run_class, feature) = value.split_once('|').ok_or(())?;
        Ok(Self {
            run_class: RunClass::parse(run_class).ok_or(())?,
            feature: Feature::parse(feature).ok_or(())?,
        })
    }
}

string_serde!(FeatureKey, "a feature key written run_class|feature");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Track {
    pub first: Day,
    pub last: Day,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pre: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Activation {
    pub first_launch_at: i64,
    pub failed_before: u32,
    pub done: Vec<Stage>,
}

/// A fact as it waits in the ledger, before `days_ago` is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum StoredEvent {
    ActivityDay {
        scope: Scope,
        level: Level,
        run_class: RunClass,
        gap_days: Option<u8>,
        age_days: u8,
    },
    Activation {
        stage: Stage,
        run_class: RunClass,
        elapsed: Elapsed,
        failed_before: FailedBefore,
    },
    FeedbackResponse {
        prompt: Prompt,
        answer: Answer,
        reason: Option<Reason>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredFeature {
    pub run_class: RunClass,
    pub feature: Feature,
    pub stage: FeatureStage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FactBody {
    Event(StoredEvent),
    Feature(StoredFeature),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PendingFact {
    pub day: Day,
    pub surface: Option<Surface>,
    #[serde(flatten)]
    pub body: FactBody,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_flight: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ledger {
    pub version: u32,
    pub preexisting: bool,
    #[serde(default)]
    pub created: Option<Day>,
    pub tracks: BTreeMap<TrackKey, Track>,
    pub features: BTreeMap<FeatureKey, Day>,
    pub activation: BTreeMap<RunClass, Activation>,
    pub pending: Vec<PendingFact>,
    pub health: HealthCounters,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_failures: Vec<i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub prompts: BTreeMap<Prompt, Day>,
}

impl Ledger {
    pub(crate) fn new(preexisting: bool) -> Self {
        Self {
            version: LEDGER_VERSION,
            preexisting,
            created: None,
            tracks: BTreeMap::new(),
            features: BTreeMap::new(),
            activation: BTreeMap::new(),
            pending: Vec::new(),
            health: HealthCounters::default(),
            service_failures: Vec::new(),
            prompts: BTreeMap::new(),
        }
    }

    /// A ledger whose file is first written today.
    pub(crate) fn created_today(preexisting: bool) -> Self {
        Self {
            created: Some(Day::today()),
            ..Self::new(preexisting)
        }
    }

    fn push(&mut self, fact: PendingFact) {
        self.pending.push(fact);
        if self.pending.len() > MAX_PENDING {
            let surplus = self.pending.len() - MAX_PENDING;
            self.pending.drain(..surplus);
            self.health.events_dropped = self
                .health
                .events_dropped
                .saturating_add(u32::try_from(surplus).unwrap_or(u32::MAX));
        }
    }

    /// Whether a track or feature first seen on `day` has history this ledger
    /// cannot know: the ledger is pre-existing and `day` is within 31 days of
    /// the day it was created.
    fn unknown_history(&mut self, day: Day) -> bool {
        if !self.preexisting {
            return false;
        }
        let created = *self.created.get_or_insert(day);
        day.days_since(created) <= i64::from(LOCAL_DAY_CAP)
    }

    fn mark_track(&mut self, key: TrackKey, day: Day) -> bool {
        let track = self.tracks.get(&key).copied();
        if track.is_some_and(|track| day <= track.last) {
            return false;
        }
        let capped = |days: i64| u8::try_from(days.min(i64::from(LOCAL_DAY_CAP))).unwrap_or(0);
        let pre = match track {
            Some(track) => track.pre,
            None => self.unknown_history(day),
        };
        let gap_days = match track {
            Some(track) => Some(capped(day.days_since(track.last))),
            None if pre => Some(LOCAL_DAY_CAP),
            None => None,
        };
        let age_days = match track {
            _ if pre => LOCAL_DAY_CAP,
            Some(track) => capped(day.days_since(track.first)),
            None => 0,
        };
        self.tracks.insert(
            key,
            Track {
                first: track.map_or(day, |track| track.first),
                last: day,
                pre,
            },
        );
        let (scope, surface) = match key.scope {
            TrackScope::Home => (Scope::Home, None),
            TrackScope::Surface(surface) => (Scope::Surface, Some(surface)),
        };
        self.push(PendingFact {
            day,
            surface,
            body: FactBody::Event(StoredEvent::ActivityDay {
                scope,
                level: key.level,
                run_class: key.run_class,
                gap_days,
                age_days,
            }),
            in_flight: None,
        });
        true
    }

    /// Mark the home track and `surface`'s own track active on `day`.
    pub(crate) fn mark_active(
        &mut self,
        surface: Surface,
        level: Level,
        run_class: RunClass,
        day: Day,
    ) -> bool {
        let home = self.mark_track(
            TrackKey {
                scope: TrackScope::Home,
                level,
                run_class,
            },
            day,
        );
        let own = self.mark_track(
            TrackKey {
                scope: TrackScope::Surface(surface),
                level,
                run_class,
            },
            day,
        );
        home || own
    }

    /// Note that `feature` was used on `day`, once per day and run class.
    pub(crate) fn mark_feature(
        &mut self,
        surface: Surface,
        run_class: RunClass,
        feature: Feature,
        day: Day,
    ) -> bool {
        let key = FeatureKey { run_class, feature };
        let last = self.features.get(&key).copied();
        if last.is_some_and(|last| day <= last) {
            return false;
        }
        let stage = match last {
            Some(last) if day.days_since(last) <= REPEAT_DAYS => FeatureStage::Repeat,
            Some(_) => FeatureStage::Returning,
            None if self.unknown_history(day) => FeatureStage::Returning,
            None => FeatureStage::First,
        };
        self.features.insert(key, day);
        self.push(PendingFact {
            day,
            surface: Some(surface),
            body: FactBody::Feature(StoredFeature {
                run_class,
                feature,
                stage,
            }),
            in_flight: None,
        });
        true
    }

    /// Count a failed top-level turn towards `first_turn_ok`'s bucket.
    pub(crate) fn note_failed_turn(&mut self, run_class: RunClass) {
        if let Some(state) = self.activation.get_mut(&run_class)
            && !state.done.contains(&Stage::FirstTurnOk)
        {
            state.failed_before = state.failed_before.saturating_add(1);
        }
    }

    /// Record that `stage` was reached, at most once per run class.
    pub(crate) fn mark_stage(
        &mut self,
        surface: Surface,
        run_class: RunClass,
        stage: Stage,
        now_sec: i64,
        day: Day,
    ) -> bool {
        if self.preexisting {
            return false;
        }
        let state = match self.activation.entry(run_class) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(_) if stage != Stage::FirstLaunch => {
                return false;
            }
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Activation {
                first_launch_at: now_sec,
                failed_before: 0,
                done: Vec::new(),
            }),
        };
        if state.done.contains(&stage) {
            return false;
        }
        state.done.push(stage);
        let elapsed = if stage == Stage::FirstLaunch {
            Elapsed::Lt5m
        } else {
            Elapsed::from_secs(now_sec.saturating_sub(state.first_launch_at).max(0))
        };
        let failed_before = if stage == Stage::FirstTurnOk {
            FailedBefore::from_count(state.failed_before)
        } else {
            FailedBefore::Zero
        };
        self.push(PendingFact {
            day,
            surface: Some(surface),
            body: FactBody::Event(StoredEvent::Activation {
                stage,
                run_class,
                elapsed,
                failed_before,
            }),
            in_flight: None,
        });
        true
    }

    /// Queue one answer to an optional question.
    pub(crate) fn add_feedback(
        &mut self,
        surface: Surface,
        prompt: Prompt,
        answer: Answer,
        reason: Option<Reason>,
        day: Day,
    ) {
        let reason = reason.filter(|_| answer == Answer::No);
        self.push(PendingFact {
            day,
            surface: Some(surface),
            body: FactBody::Event(StoredEvent::FeedbackResponse {
                prompt,
                answer,
                reason,
            }),
            in_flight: None,
        });
    }

    /// Drop facts older than seven days and count them.
    pub(crate) fn expire(&mut self, today: Day) {
        let before = self.pending.len();
        self.pending
            .retain(|fact| today.days_since(fact.day) <= i64::from(LOCAL_MAX_DAYS_AGO));
        let dropped = u32::try_from(before - self.pending.len()).unwrap_or(u32::MAX);
        self.health.reports_expired = self.health.reports_expired.saturating_add(dropped);
    }

    /// The facts `surface` may send today, as wire events.
    ///
    /// Home-scope activity may be sent from any surface. Every other fact is
    /// sent only by the surface that recorded it, so the envelope surface is
    /// true for it. A fact another flush marked in flight less than
    /// [`IN_FLIGHT_STALE_MS`] ago is left alone. At most `limit` events are
    /// produced; facts that do not fit stay pending. With `mark`, the taken
    /// facts are marked in flight with it. Without `window_facts`, activation
    /// and feedback facts are left for the application window that owns them.
    pub(crate) fn take_pending(
        &mut self,
        surface: Surface,
        today: Day,
        now_ms: u64,
        limit: usize,
        mark: Option<u64>,
        window_facts: (bool, bool),
    ) -> Vec<LocalEvent> {
        self.expire(today);
        let mut events: Vec<LocalEvent> = Vec::new();
        let mut indices = Vec::new();
        let mut feature_days: Vec<(Day, RunClass, usize)> = Vec::new();
        let mut feedback = 0usize;
        let mut dropped = Vec::new();
        for (index, fact) in self.pending.iter().enumerate() {
            if fact.surface.is_some_and(|owner| owner != surface) {
                continue;
            }
            if fact
                .in_flight
                .is_some_and(|at| now_ms.abs_diff(at) < IN_FLIGHT_STALE_MS)
            {
                continue;
            }
            let days_ago = u8::try_from(today.days_since(fact.day).max(0)).unwrap_or(u8::MAX);
            match &fact.body {
                FactBody::Event(StoredEvent::Activation { .. }) if !window_facts.0 => {}
                FactBody::Event(StoredEvent::FeedbackResponse { .. }) if !window_facts.1 => {}
                FactBody::Event(stored) => {
                    let event = stored.to_wire(days_ago);
                    if !event.is_bounded() || fact.surface.is_none() != stored.is_home_scope() {
                        dropped.push(index);
                        continue;
                    }
                    let is_feedback = matches!(event, LocalEvent::FeedbackResponse { .. });
                    if events.iter().any(|taken| taken.is_same_fact(&event)) {
                        continue;
                    }
                    if events.len() >= limit
                        || (is_feedback && feedback >= super::schema::LOCAL_MAX_FEEDBACK)
                    {
                        continue;
                    }
                    feedback += usize::from(is_feedback);
                    events.push(event);
                    indices.push(index);
                }
                FactBody::Feature(feature) => {
                    if days_ago > LOCAL_MAX_DAYS_AGO {
                        dropped.push(index);
                        continue;
                    }
                    let slot = feature_days
                        .iter()
                        .find(|(day, class, _)| *day == fact.day && *class == feature.run_class)
                        .map(|(_, _, slot)| *slot);
                    let slot = match slot {
                        Some(slot) => slot,
                        None => {
                            let event = LocalEvent::FeatureDay {
                                run_class: feature.run_class,
                                days_ago,
                                features: BTreeMap::new(),
                            };
                            if events.len() >= limit
                                || events.iter().any(|taken| taken.is_same_fact(&event))
                            {
                                continue;
                            }
                            events.push(event);
                            feature_days.push((fact.day, feature.run_class, events.len() - 1));
                            events.len() - 1
                        }
                    };
                    if let LocalEvent::FeatureDay { features, .. } = &mut events[slot] {
                        features.insert(feature.feature, feature.stage);
                    }
                    indices.push(index);
                }
            }
        }
        if let Some(mark) = mark {
            for index in &indices {
                self.pending[*index].in_flight = Some(mark);
            }
        }
        if !dropped.is_empty() {
            self.health.events_dropped = self
                .health
                .events_dropped
                .saturating_add(u32::try_from(dropped.len()).unwrap_or(u32::MAX));
            let mut position = 0usize;
            self.pending.retain(|_| {
                let keep = !dropped.contains(&position);
                position += 1;
                keep
            });
        }
        events
    }

    /// Remove the facts marked in flight with `mark`, and count the flush.
    pub(crate) fn acknowledge_mark(&mut self, mark: u64) {
        self.pending.retain(|fact| fact.in_flight != Some(mark));
        self.health.flush_ok = self.health.flush_ok.saturating_add(1);
    }

    /// Release the facts marked in flight with `mark`, and count the failure.
    pub(crate) fn release_mark(&mut self, mark: u64) {
        self.unmark(mark);
        self.failed();
    }

    /// Count a flush that reached the network step without a 2xx.
    pub(crate) fn failed(&mut self) {
        self.health.flush_failed = self.health.flush_failed.saturating_add(1);
    }

    /// The health report to send, or `None` when every counter is zero.
    pub(crate) fn take_health(&self) -> Option<HealthCounters> {
        (!self.health.is_zero()).then(|| self.health.capped())
    }

    /// Subtract a delivered health report.
    pub(crate) fn clear_health(&mut self, sent: &HealthCounters) {
        self.health.subtract(sent);
    }

    /// Release the facts marked in flight with `mark` without counting.
    pub(crate) fn unmark(&mut self, mark: u64) {
        for fact in &mut self.pending {
            if fact.in_flight == Some(mark) {
                fact.in_flight = None;
            }
        }
    }

    pub(crate) fn in_restart_loop(&self, now_sec: i64) -> bool {
        self.service_failures
            .iter()
            .filter(|at| (0..SERVICE_FAILURE_WINDOW_SECS).contains(&now_sec.saturating_sub(**at)))
            .count()
            >= SERVICE_FAILURE_THRESHOLD
    }

    /// Note a service run that exited with an error shortly after starting,
    /// and say whether it should go unreported.
    ///
    /// Earlier such exits within the last hour are kept. With three or more of
    /// them this run is suppressed and counted.
    pub(crate) fn note_short_error_exit(&mut self, now_sec: i64) -> bool {
        self.service_failures
            .retain(|at| (0..SERVICE_FAILURE_WINDOW_SECS).contains(&now_sec.saturating_sub(*at)));
        let suppress = self.service_failures.len() >= SERVICE_FAILURE_THRESHOLD;
        self.service_failures.push(now_sec);
        if self.service_failures.len() > SERVICE_FAILURES_KEPT {
            let surplus = self.service_failures.len() - SERVICE_FAILURES_KEPT;
            self.service_failures.drain(..surplus);
        }
        if suppress {
            self.health.restart_loop_suppressed =
                self.health.restart_loop_suppressed.saturating_add(1);
        }
        suppress
    }

    /// A mark no fresh in-flight fact already carries.
    pub(crate) fn fresh_mark(&self, now_ms: u64) -> u64 {
        let mut mark = now_ms;
        while self.pending.iter().any(|fact| fact.in_flight == Some(mark)) {
            mark = mark.saturating_add(1);
        }
        mark
    }

    /// Whether `surface` has a fact it could send right now.
    pub(crate) fn has_sendable(&self, surface: Surface, now_ms: u64) -> bool {
        self.pending.iter().any(|fact| {
            fact.surface.is_none_or(|owner| owner == surface)
                && fact
                    .in_flight
                    .is_none_or(|at| now_ms.abs_diff(at) >= IN_FLIGHT_STALE_MS)
        })
    }
}

impl StoredEvent {
    fn is_home_scope(&self) -> bool {
        matches!(
            self,
            Self::ActivityDay {
                scope: Scope::Home,
                ..
            }
        )
    }

    fn to_wire(&self, days_ago: u8) -> LocalEvent {
        match *self {
            Self::ActivityDay {
                scope,
                level,
                run_class,
                gap_days,
                age_days,
            } => LocalEvent::ActivityDay {
                scope,
                level,
                run_class,
                days_ago,
                gap_days,
                age_days,
            },
            Self::Activation {
                stage,
                run_class,
                elapsed,
                failed_before,
            } => LocalEvent::Activation {
                stage,
                run_class,
                days_ago,
                elapsed,
                failed_before,
            },
            Self::FeedbackResponse {
                prompt,
                answer,
                reason,
            } => LocalEvent::FeedbackResponse {
                prompt,
                answer,
                reason,
            },
        }
    }
}
