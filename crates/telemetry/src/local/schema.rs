//! The schema 7 wire types: bounded facts and sums that carry no installation
//! identifier.
//!
//! Every value below is a closed enum, an integer, or a counter struct. The two
//! strings in `model_outcome` follow the `model_usage` rules of
//! [`crate::event`]. A call site cannot invent a value, and
//! [`LocalEvent::is_bounded`] re-establishes every range for facts read back
//! from the ledger file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::event::{Arch, Libc, Os, Surface, is_known_provider_id, is_reported_model_id};

/// Wire schema version of a local-aggregates batch.
pub const LOCAL_SCHEMA_VERSION: u32 = 7;

/// Disclosure version a local-aggregates batch declares.
pub const LOCAL_NOTICE_VERSION: u32 = 9;

/// Most events one batch may carry.
pub const LOCAL_BATCH_MAX_EVENTS: usize = 32;

/// Most `model_outcome` rows one batch may carry.
pub const LOCAL_MAX_MODEL_ROWS: usize = 16;

/// The most any counter in a sum event may report in one batch.
pub const LOCAL_COUNTER_MAX: u32 = 1_000_000;

/// Most `feedback_response` events one batch may carry.
pub const LOCAL_MAX_FEEDBACK: usize = 4;

/// Oldest activity day a batch may report, in UTC days before sending.
pub const LOCAL_MAX_DAYS_AGO: u8 = 7;

/// The cap for `gap_days` and `age_days`, meaning "this many or more, or
/// unknown".
pub const LOCAL_DAY_CAP: u8 = 31;

/// Surfaces that may send a local-aggregates batch.
pub const LOCAL_SURFACES: &[Surface] = &[
    Surface::Tui,
    Surface::Exec,
    Surface::Serve,
    Surface::McpServer,
    Surface::Desktop,
    Surface::WebApp,
    Surface::VscodeExtension,
];

/// Whether `value` is an app version a local-aggregates batch may carry:
/// `X.Y.Z` with major at most 99, minor and patch at most 999, no leading
/// zeros, and an optional pre-release suffix.
#[must_use]
pub fn is_local_app_version(value: &str) -> bool {
    if !crate::event::is_release_version_string(value) {
        return false;
    }
    let core = value.split('-').next().unwrap_or_default();
    core.split('.').zip([99u32, 999, 999]).all(|(part, max)| {
        (part == "0" || !part.starts_with('0')) && part.parse::<u32>().is_ok_and(|n| n <= max)
    })
}

/// Whether `surface` may keep a ledger and send local aggregates.
#[must_use]
pub fn is_local_surface(surface: Surface) -> bool {
    LOCAL_SURFACES.contains(&surface)
}

macro_rules! closed_enum {
    (
        $(#[$meta:meta])*
        $name:ident { $( $(#[$vmeta:meta])* $variant:ident => $wire:literal ),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum $name {
            $( $(#[$vmeta])* #[serde(rename = $wire)] $variant ),+
        }

        impl $name {
            /// Every value, for exhaustive iteration.
            pub const ALL: &'static [Self] = &[ $( Self::$variant ),+ ];

            /// The wire spelling.
            #[must_use]
            pub fn as_str(self) -> &'static str {
                match self { $( Self::$variant => $wire ),+ }
            }

            /// The inverse of [`Self::as_str`].
            #[must_use]
            pub fn parse(value: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|item| item.as_str() == value)
            }
        }
    };
}

closed_enum! {
    /// What kind of run produced a fact, decided on the device.
    RunClass {
        /// A person at the terminal UI or an application window.
        Interactive => "interactive",
        /// Scripted and agent-spawned runs.
        Automation => "automation",
        /// A long-lived server process.
        Service => "service",
        /// A continuous-integration environment.
        Ci => "ci",
        /// A build without a release commit stamp.
        Dev => "dev",
        /// A machine its owner marked as staff.
        Internal => "internal",
    }
}

closed_enum! {
    /// How far a day's activity went.
    Level {
        /// The product was started.
        Launch => "launch",
        /// At least one top-level turn was submitted.
        Engaged => "engaged",
    }
}

closed_enum! {
    /// Which ledger track an activity fact belongs to.
    Scope {
        /// The whole Codewhale home, across surfaces.
        Home => "home",
        /// The surface named by the batch envelope.
        Surface => "surface",
    }
}

closed_enum! {
    /// A first-use milestone.
    Stage {
        /// The first start in a run class.
        FirstLaunch => "first_launch",
        /// A model route became usable.
        ModelReady => "model_ready",
        /// The first top-level turn was submitted.
        FirstTurnSubmitted => "first_turn_submitted",
        /// The first top-level turn completed.
        FirstTurnOk => "first_turn_ok",
    }
}

closed_enum! {
    /// Time since the run class's first launch, bucketed.
    Elapsed {
        /// Under five minutes.
        Lt5m => "lt_5m",
        /// Five minutes to under an hour.
        FiveTo60m => "5_60m",
        /// One hour to under a day.
        OneTo24h => "1_24h",
        /// One day to under seven days.
        OneTo7d => "1_7d",
        /// Seven days or more.
        Gte7d => "gte_7d",
    }
}

impl Elapsed {
    /// Bucket a duration in whole seconds.
    #[must_use]
    pub fn from_secs(secs: i64) -> Self {
        match secs {
            i64::MIN..300 => Self::Lt5m,
            300..3600 => Self::FiveTo60m,
            3600..86_400 => Self::OneTo24h,
            86_400..604_800 => Self::OneTo7d,
            _ => Self::Gte7d,
        }
    }
}

closed_enum! {
    /// Failed top-level turns before the first successful one, bucketed.
    FailedBefore {
        /// None.
        Zero => "0",
        /// One or two.
        OneOrTwo => "1_2",
        /// Three or more.
        ThreePlus => "3_plus",
    }
}

impl FailedBefore {
    /// Bucket a count of failed turns.
    #[must_use]
    pub fn from_count(count: u32) -> Self {
        match count {
            0 => Self::Zero,
            1 | 2 => Self::OneOrTwo,
            _ => Self::ThreePlus,
        }
    }
}

closed_enum! {
    /// A product feature whose first use on a day is reported.
    Feature {
        /// A sub-agent was spawned.
        Agent => "agent",
        /// A fleet dispatch started.
        Fleet => "fleet",
        /// A workflow run started.
        Workflow => "workflow",
        /// An MCP tool was called.
        Mcp => "mcp",
        /// A skill was loaded or invoked.
        Skills => "skills",
        /// `execute_tools` or `code_execution` was called.
        CodeMode => "code_mode",
        /// A web search or fetch tool was called.
        WebSearch => "web_search",
        /// A memory search or write ran.
        Memory => "memory",
        /// An automation was created or run.
        Automations => "automations",
        /// The plan or todo tool was used.
        Plan => "plan",
        /// A review ran.
        Review => "review",
        /// A user hook executed.
        Hooks => "hooks",
        /// A plugin-provided tool or command was used.
        Plugins => "plugins",
    }
}

closed_enum! {
    /// How a feature's use on a day relates to its previous use.
    FeatureStage {
        /// Never used before on this ledger.
        First => "first",
        /// Previous use within 28 days.
        Repeat => "repeat",
        /// Previous use more than 28 days ago.
        Returning => "returning",
    }
}

closed_enum! {
    /// Which optional question was shown.
    Prompt {
        /// Shown after a turn succeeds following a failed one.
        DidThatFixIt => "did_that_fix_it",
        /// Shown after a response.
        WasThisHelpful => "was_this_helpful",
        /// Shown when setup was not completed.
        SetupBlocker => "setup_blocker",
    }
}

closed_enum! {
    /// The choice made on an optional question.
    Answer {
        /// Yes.
        Yes => "yes",
        /// No.
        No => "no",
        /// Dismissed for now.
        Skip => "skip",
        /// The question went away without a choice.
        Ignored => "ignored",
        /// Do not ask again.
        NeverAsk => "never_ask",
    }
}

closed_enum! {
    /// The closed reason list offered after a "no".
    Reason {
        /// Setup got in the way.
        Setup => "setup",
        /// It was too slow.
        Slow => "slow",
        /// The result was wrong.
        WrongResult => "wrong_result",
        /// Permissions got in the way.
        Permissions => "permissions",
        /// It was confusing.
        Confusing => "confusing",
        /// Something else.
        Other => "other",
    }
}

closed_enum! {
    /// Why a top-level turn failed.
    FailureClass {
        /// Non-auth HTTP 4xx or 5xx response, rate limit or exhausted quota.
        Provider => "provider",
        /// Failure to connect or receive headers, or a network error reading the response.
        Network => "network",
        /// Credentials were missing or rejected.
        Auth => "auth",
        /// Anything else.
        Other => "other",
    }
}

macro_rules! counters {
    (
        $(#[$meta:meta])*
        $name:ident { $( $(#[$fmeta:meta])* $field:ident ),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            $( $(#[$fmeta])* pub $field: u32 ),+
        }

        impl $name {
            /// Wire keys, in declaration order.
            pub const FIELDS: &'static [&'static str] = &[ $( stringify!($field) ),+ ];

            /// Whether every counter is zero.
            #[must_use]
            pub fn is_zero(&self) -> bool {
                true $( && self.$field == 0 )+
            }

            /// Subtract `sent`, never going below zero.
            pub fn subtract(&mut self, sent: &Self) {
                $( self.$field = self.$field.saturating_sub(sent.$field); )+
            }

            /// Add `other`, saturating.
            pub fn add(&mut self, other: &Self) {
                $( self.$field = self.$field.saturating_add(other.$field); )+
            }

            /// A copy with every counter held at [`LOCAL_COUNTER_MAX`].
            #[must_use]
            pub fn capped(&self) -> Self {
                Self { $( $field: self.$field.min(LOCAL_COUNTER_MAX) ),+ }
            }

            /// Whether every counter is at most [`LOCAL_COUNTER_MAX`].
            #[must_use]
            pub fn is_capped(&self) -> bool {
                true $( && self.$field <= LOCAL_COUNTER_MAX )+
            }
        }
    };
}

counters! {
    /// Sums for one process's session.
    OutcomeCounters {
        /// Sessions.
        sessions,
        /// Sessions with at least one top-level turn.
        sessions_with_turn,
        /// Sessions whose last top-level turn failed.
        sessions_ended_on_failure,
        /// Top-level turns submitted.
        turns_submitted,
        /// Top-level turns that completed.
        turns_ok,
        /// Top-level turns that failed.
        turns_failed,
        /// Top-level turns interrupted by the person or the runtime.
        turns_interrupted,
        /// Automatic request retries.
        auto_retries,
        /// Turns that completed after at least one automatic retry.
        turns_ok_after_retry,
        /// A provider failure followed by a successful turn.
        recovered_provider,
        /// A provider failure followed by another failed turn.
        repeat_failure_provider,
        /// A provider failure with no further turn observed.
        unresolved_provider,
        /// A network failure followed by a successful turn.
        recovered_network,
        /// A network failure followed by another failed turn.
        repeat_failure_network,
        /// A network failure with no further turn observed.
        unresolved_network,
        /// A credential failure followed by a successful turn.
        recovered_auth,
        /// A credential failure followed by another failed turn.
        repeat_failure_auth,
        /// A credential failure with no further turn observed.
        unresolved_auth,
        /// Another failure followed by a successful turn.
        recovered_other,
        /// Another failure followed by another failed turn.
        repeat_failure_other,
        /// Another failure with no further turn observed.
        unresolved_other,
        /// Turns whose first output arrived in under one second.
        ttft_lt_1s,
        /// Turns whose first output arrived in one to under three seconds.
        ttft_1_3s,
        /// Turns whose first output arrived in three to under ten seconds.
        ttft_3_10s,
        /// Turns whose first output took ten seconds or more.
        ttft_gte_10s,
        /// Sessions whose first successful turn completed in under 30 seconds.
        first_response_lt_30s,
        /// Sessions whose first successful turn completed in 30 to under 120 seconds.
        first_response_30_120s,
        /// Sessions whose first successful turn completed in two to under ten minutes.
        first_response_2_10m,
        /// Sessions whose first successful turn took ten minutes or more.
        first_response_gte_10m,
        /// Sessions with no successful turn.
        first_response_none,
        /// Tool calls.
        tool_calls,
        /// Tool calls that returned an error.
        tool_errors,
        /// Failed tool calls followed, in the same turn, by a successful call
        /// of the same tool.
        tool_errors_recovered,
        /// Tool calls that were cancelled.
        tool_cancelled,
        /// Sessions whose catalog offered a code-mode tool.
        code_mode_offered,
        /// Sessions that called a code-mode tool.
        code_mode_used,
        /// Sessions in which a code-mode call succeeded.
        code_mode_succeeded,
    }
}

counters! {
    /// Turn outcomes, first-output and wall-time buckets for one provider and
    /// model.
    ModelOutcomeCounters {
        /// Turns that completed.
        turns_ok,
        /// Turns that failed.
        turns_failed,
        /// Turns interrupted by the person or the runtime.
        turns_interrupted,
        /// Automatic request retries.
        auto_retries,
        /// First output in under one second.
        ttft_lt_1s,
        /// First output in one to under three seconds.
        ttft_1_3s,
        /// First output in three to under ten seconds.
        ttft_3_10s,
        /// First output in ten seconds or more.
        ttft_gte_10s,
        /// Turns under five seconds.
        wall_lt_5s,
        /// Turns of five to under thirty seconds.
        wall_5_30s,
        /// Turns of thirty to under 120 seconds.
        wall_30_120s,
        /// Turns of 120 seconds or more.
        wall_gte_120s,
    }
}

counters! {
    /// Provider picker opens and explicit selections.
    PickerCounters {
        /// Times the provider list was shown.
        opens,
        /// Times a provider row was explicitly activated.
        selections,
    }
}

counters! {
    /// Reporting health since the last delivered health report.
    HealthCounters {
        /// Local-aggregate flushes that were delivered.
        flush_ok,
        /// Flushes that reached the network step without a 2xx.
        flush_failed,
        /// Events lost to ring limits or bounds checks.
        events_dropped,
        /// Leftover spools sent at a later start.
        spools_recovered,
        /// Leftover spools deleted unsent.
        spools_expired,
        /// Ledger facts dropped after seven days undelivered.
        reports_expired,
        /// Service starts not reported because the process was restart-looping.
        restart_loop_suppressed,
    }
}

/// Most provider picker opens one batch may report.
pub const PICKER_MAX_OPENS: u32 = 200;

/// One local-aggregates event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum LocalEvent {
    /// One ledger track was active on one UTC day.
    ActivityDay {
        /// Home or the envelope surface.
        scope: Scope,
        /// Launch or engaged.
        level: Level,
        /// The run class of the track.
        run_class: RunClass,
        /// UTC days between the activity day and the day of sending.
        days_ago: u8,
        /// UTC days since the track's previous active day, or `null` on its
        /// first.
        gap_days: Option<u8>,
        /// UTC days since the track's first active day.
        age_days: u8,
    },
    /// A first-use milestone was reached.
    Activation {
        /// Which milestone.
        stage: Stage,
        /// The run class it was reached in.
        run_class: RunClass,
        /// UTC days between the milestone and the day of sending.
        days_ago: u8,
        /// Time since that class's first launch.
        elapsed: Elapsed,
        /// Failed top-level turns before the first successful one.
        failed_before: FailedBefore,
    },
    /// Features used for the first time on one UTC day.
    FeatureDay {
        /// The run class they were used in.
        run_class: RunClass,
        /// UTC days between that day and the day of sending.
        days_ago: u8,
        /// A non-empty closed map of feature to stage.
        features: BTreeMap<Feature, FeatureStage>,
    },
    /// Sums for the reporting process's session.
    OutcomeUsage {
        /// The run class of the session.
        run_class: RunClass,
        /// The sums.
        counters: OutcomeCounters,
    },
    /// Turn outcomes for one provider and model.
    ModelOutcome {
        /// A known provider id.
        provider: String,
        /// A bundled public-catalog model id, or `other`.
        model: String,
        /// The sums.
        counters: ModelOutcomeCounters,
    },
    /// Provider picker counts.
    ProviderPickerUsage {
        /// Opens and selections.
        counters: PickerCounters,
    },
    /// One answer to an optional question.
    FeedbackResponse {
        /// Which question.
        prompt: Prompt,
        /// The choice.
        answer: Answer,
        /// A closed reason, only after a "no".
        reason: Option<Reason>,
    },
    /// Reporting health counts.
    ClientHealth {
        /// The counts.
        counters: HealthCounters,
    },
}

impl LocalEvent {
    /// The `event` discriminant.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::ActivityDay { .. } => "activity_day",
            Self::Activation { .. } => "activation",
            Self::FeatureDay { .. } => "feature_day",
            Self::OutcomeUsage { .. } => "outcome_usage",
            Self::ModelOutcome { .. } => "model_outcome",
            Self::ProviderPickerUsage { .. } => "provider_picker_usage",
            Self::FeedbackResponse { .. } => "feedback_response",
            Self::ClientHealth { .. } => "client_health",
        }
    }

    /// Whether every value this event carries is inside its declared range.
    ///
    /// Facts are read back from the ledger file before a batch is assembled,
    /// so the ranges are re-established here instead of inherited from the
    /// code that first wrote them. A fact that fails is dropped, never edited.
    #[must_use]
    pub fn is_bounded(&self) -> bool {
        match self {
            Self::ActivityDay {
                days_ago,
                gap_days,
                age_days,
                ..
            } => {
                *days_ago <= LOCAL_MAX_DAYS_AGO
                    && *age_days <= LOCAL_DAY_CAP
                    && gap_days.is_none_or(|gap| (1..=*age_days).contains(&gap))
                    && (*age_days == 0) == gap_days.is_none()
            }
            Self::Activation {
                stage,
                days_ago,
                elapsed,
                failed_before,
                ..
            } => {
                *days_ago <= LOCAL_MAX_DAYS_AGO
                    && (*stage == Stage::FirstTurnOk || *failed_before == FailedBefore::Zero)
                    && (*stage != Stage::FirstLaunch || *elapsed == Elapsed::Lt5m)
            }
            Self::FeatureDay {
                days_ago, features, ..
            } => *days_ago <= LOCAL_MAX_DAYS_AGO && !features.is_empty(),
            Self::ModelOutcome {
                provider,
                model,
                counters,
            } => {
                is_known_provider_id(provider)
                    && is_reported_model_id(model)
                    && counters.is_capped()
            }
            Self::ProviderPickerUsage { counters } => {
                (1..=PICKER_MAX_OPENS).contains(&counters.opens)
                    && counters.selections <= counters.opens
            }
            Self::FeedbackResponse { answer, reason, .. } => {
                reason.is_none() || *answer == Answer::No
            }
            Self::OutcomeUsage { counters, .. } => counters.is_capped(),
            Self::ClientHealth { counters } => counters.is_capped(),
        }
    }

    /// What makes this event the same fact as another in one batch, or `None`
    /// for an event that may only appear once anyway.
    fn fact_key(&self) -> Option<(&'static str, String)> {
        match self {
            Self::ActivityDay {
                scope,
                level,
                run_class,
                days_ago,
                ..
            } => Some((
                "activity_day",
                format!(
                    "{}|{}|{}|{days_ago}",
                    scope.as_str(),
                    level.as_str(),
                    run_class.as_str()
                ),
            )),
            Self::Activation {
                stage, run_class, ..
            } => Some((
                "activation",
                format!("{}|{}", stage.as_str(), run_class.as_str()),
            )),
            Self::FeatureDay {
                run_class,
                days_ago,
                ..
            } => Some(("feature_day", format!("{}|{days_ago}", run_class.as_str()))),
            Self::ModelOutcome {
                provider, model, ..
            } => Some(("model_outcome", format!("{provider}|{model}"))),
            _ => None,
        }
    }

    /// Whether `self` and `other` are the same fact, which one batch may carry
    /// only once.
    #[must_use]
    pub fn is_same_fact(&self, other: &Self) -> bool {
        self.fact_key().is_some() && self.fact_key() == other.fact_key()
    }

    /// One representative instance per event, for schema and golden tests.
    #[must_use]
    pub fn sample_all() -> Vec<Self> {
        vec![
            Self::ActivityDay {
                scope: Scope::Home,
                level: Level::Engaged,
                run_class: RunClass::Interactive,
                days_ago: 0,
                gap_days: Some(3),
                age_days: 12,
            },
            Self::ActivityDay {
                scope: Scope::Surface,
                level: Level::Launch,
                run_class: RunClass::Interactive,
                days_ago: 1,
                gap_days: None,
                age_days: 0,
            },
            Self::Activation {
                stage: Stage::FirstTurnOk,
                run_class: RunClass::Interactive,
                days_ago: 0,
                elapsed: Elapsed::FiveTo60m,
                failed_before: FailedBefore::OneOrTwo,
            },
            Self::FeatureDay {
                run_class: RunClass::Interactive,
                days_ago: 0,
                features: BTreeMap::from([
                    (Feature::Agent, FeatureStage::Repeat),
                    (Feature::CodeMode, FeatureStage::First),
                    (Feature::Mcp, FeatureStage::Returning),
                ]),
            },
            Self::OutcomeUsage {
                run_class: RunClass::Interactive,
                counters: OutcomeCounters {
                    sessions: 1,
                    sessions_with_turn: 1,
                    sessions_ended_on_failure: 0,
                    turns_submitted: 11,
                    turns_ok: 9,
                    turns_failed: 1,
                    turns_interrupted: 1,
                    auto_retries: 2,
                    turns_ok_after_retry: 1,
                    recovered_provider: 1,
                    repeat_failure_provider: 0,
                    unresolved_provider: 0,
                    recovered_network: 0,
                    repeat_failure_network: 0,
                    unresolved_network: 0,
                    recovered_auth: 0,
                    repeat_failure_auth: 0,
                    unresolved_auth: 0,
                    recovered_other: 0,
                    repeat_failure_other: 0,
                    unresolved_other: 0,
                    ttft_lt_1s: 4,
                    ttft_1_3s: 5,
                    ttft_3_10s: 1,
                    ttft_gte_10s: 0,
                    first_response_lt_30s: 1,
                    first_response_30_120s: 0,
                    first_response_2_10m: 0,
                    first_response_gte_10m: 0,
                    first_response_none: 0,
                    tool_calls: 61,
                    tool_errors: 3,
                    tool_errors_recovered: 2,
                    tool_cancelled: 1,
                    code_mode_offered: 1,
                    code_mode_used: 1,
                    code_mode_succeeded: 1,
                },
            },
            Self::ModelOutcome {
                provider: "deepseek".to_string(),
                model: "other".to_string(),
                counters: ModelOutcomeCounters {
                    turns_ok: 9,
                    turns_failed: 1,
                    turns_interrupted: 1,
                    auto_retries: 2,
                    ttft_lt_1s: 4,
                    ttft_1_3s: 5,
                    ttft_3_10s: 1,
                    ttft_gte_10s: 0,
                    wall_lt_5s: 2,
                    wall_5_30s: 5,
                    wall_30_120s: 3,
                    wall_gte_120s: 1,
                },
            },
            Self::ProviderPickerUsage {
                counters: PickerCounters {
                    opens: 6,
                    selections: 4,
                },
            },
            Self::FeedbackResponse {
                prompt: Prompt::DidThatFixIt,
                answer: Answer::No,
                reason: Some(Reason::WrongResult),
            },
            Self::ClientHealth {
                counters: HealthCounters {
                    flush_ok: 3,
                    flush_failed: 1,
                    events_dropped: 0,
                    spools_recovered: 0,
                    spools_expired: 0,
                    reports_expired: 0,
                    restart_loop_suppressed: 0,
                },
            },
        ]
    }
}

/// The schema 7 POST body.
///
/// Built only by [`LocalBatch::new`], which mints a random UUID for this one
/// request and fills the envelope constants. Nothing here can read the
/// persistent install id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalBatch {
    schema_version: u32,
    notice_version: u32,
    sent_at: String,
    install_id: String,
    app_version: String,
    git_sha: Option<String>,
    surface: Surface,
    os: Os,
    arch: Arch,
    libc: Libc,
    tty: bool,
    events: Vec<LocalEvent>,
}

impl LocalBatch {
    /// Envelope field names in declaration order.
    pub const FIELDS: &'static [&'static str] = crate::event::Batch::FIELDS;

    /// Assemble a batch for `surface` carrying `events`.
    #[must_use]
    pub fn new(surface: Surface, app_version: String, events: Vec<LocalEvent>) -> Self {
        Self {
            schema_version: LOCAL_SCHEMA_VERSION,
            notice_version: LOCAL_NOTICE_VERSION,
            sent_at: crate::envelope::now_rfc3339(),
            install_id: uuid::Uuid::new_v4().to_string(),
            app_version,
            git_sha: None,
            surface,
            os: crate::envelope::current_os(),
            arch: Arch::Other,
            libc: Libc::None,
            tty: false,
            events,
        }
    }

    pub(crate) fn receipt(mut self) -> Option<String> {
        self.install_id = "00000000-0000-4000-8000-000000000000".to_owned();
        serde_json::to_string(&self).ok()
    }

    #[cfg(test)]
    pub(crate) fn fixed(
        surface: Surface,
        app_version: &str,
        sent_at: &str,
        install_id: &str,
        os: Os,
        events: Vec<LocalEvent>,
    ) -> Self {
        Self {
            sent_at: sent_at.to_string(),
            install_id: install_id.to_string(),
            os,
            ..Self::new(surface, app_version.to_string(), events)
        }
    }

    /// The events this batch carries.
    #[must_use]
    pub fn events(&self) -> &[LocalEvent] {
        &self.events
    }

    /// The surface this batch was sent from.
    #[must_use]
    pub fn surface(&self) -> Surface {
        self.surface
    }

    /// Whether the batch satisfies every envelope and per-batch rule.
    #[must_use]
    pub fn is_bounded(&self) -> bool {
        let count = |name: &str| self.events.iter().filter(|e| e.name() == name).count();
        let picker_surface = matches!(
            self.surface,
            Surface::Tui | Surface::Desktop | Surface::WebApp
        );
        self.schema_version == LOCAL_SCHEMA_VERSION
            && self.notice_version == LOCAL_NOTICE_VERSION
            && is_local_surface(self.surface)
            && is_local_app_version(&self.app_version)
            && self.git_sha.is_none()
            && self.arch == Arch::Other
            && self.libc == Libc::None
            && !self.tty
            && (1..=LOCAL_BATCH_MAX_EVENTS).contains(&self.events.len())
            && self.events.iter().all(LocalEvent::is_bounded)
            && self.events.iter().enumerate().all(|(index, event)| {
                !self.events[..index]
                    .iter()
                    .any(|earlier| earlier.is_same_fact(event))
            })
            && count("outcome_usage") <= 1
            && count("provider_picker_usage") <= usize::from(picker_surface)
            && count("client_health") <= 1
            && count("model_outcome") <= LOCAL_MAX_MODEL_ROWS
            && count("feedback_response") <= LOCAL_MAX_FEEDBACK
    }
}
