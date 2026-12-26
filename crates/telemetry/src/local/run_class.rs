//! The run class: which kind of run a fact is counted under.

use std::path::Path;

use super::schema::RunClass;
use crate::event::{SessionSource, Surface};

/// Environment variable a staff machine sets to `internal`.
pub const COHORT_ENV: &str = "CODEWHALE_TELEMETRY_COHORT";

/// Variables whose presence, other than empty, `0` or `false`, marks a
/// continuous-integration environment.
pub const CI_ENV: &[&str] = &[
    "CI",
    "GITHUB_ACTIONS",
    "GITLAB_CI",
    "BUILDKITE",
    "CIRCLECI",
    "JENKINS_URL",
    "TF_BUILD",
    "TEAMCITY_VERSION",
];

/// The facts the run class is decided from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunFacts {
    /// The owner marked this machine as staff.
    pub internal: bool,
    /// A continuous-integration environment was detected.
    pub ci: bool,
    /// The binary carries a release commit stamp.
    pub release_build: bool,
    /// The surface this process serves.
    pub surface: Surface,
    /// Both standard input and output are terminals.
    pub tty: bool,
    /// How the session was started.
    pub source: SessionSource,
}

/// Decide the run class. The first matching rule wins.
#[must_use]
pub fn classify(facts: RunFacts) -> RunClass {
    if facts.internal {
        return RunClass::Internal;
    }
    if facts.ci {
        return RunClass::Ci;
    }
    if !facts.release_build {
        return RunClass::Dev;
    }
    let person_at_terminal = facts.surface == Surface::Tui
        && facts.tty
        && matches!(
            facts.source,
            SessionSource::Interactive | SessionSource::Resume | SessionSource::Fork
        );
    let application = matches!(
        facts.surface,
        Surface::Desktop | Surface::VscodeExtension | Surface::WebApp
    );
    if person_at_terminal || application {
        return RunClass::Interactive;
    }
    if matches!(facts.surface, Surface::Serve | Surface::McpServer) {
        return RunClass::Service;
    }
    RunClass::Automation
}

/// Whether a flag-style variable value means "set".
#[must_use]
pub fn env_flag_is_set(value: Option<&str>) -> bool {
    value.is_some_and(|value| !matches!(value.trim(), "" | "0" | "false"))
}

/// Whether a cohort value names the staff cohort.
#[must_use]
pub fn is_internal_cohort(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.trim() == "internal")
}

pub(crate) fn detect(
    surface: Surface,
    source: SessionSource,
    config_path: Option<&Path>,
) -> RunClass {
    let env = |name: &str| std::env::var(name).ok();
    let configured = codewhale_config::ConfigStore::load(config_path.map(Path::to_path_buf))
        .ok()
        .and_then(|store| store.config.telemetry_cohort);
    classify(RunFacts {
        internal: is_internal_cohort(env(COHORT_ENV).as_deref())
            || is_internal_cohort(configured.as_deref()),
        ci: CI_ENV
            .iter()
            .any(|name| env_flag_is_set(env(name).as_deref())),
        release_build: crate::envelope::release_build_sha().is_some(),
        surface,
        tty: crate::envelope::current_tty(),
        source,
    })
}
