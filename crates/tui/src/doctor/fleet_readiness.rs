//! Fleet readiness in one word, from facts doctor has already gathered.

use crate::CredentialAvailability;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FleetReadiness {
    Ready,
    Unverified,
    NeedsAction,
    Broken,
}

pub(crate) struct FleetFacts<'a> {
    pub(crate) credential: CredentialAvailability,
    pub(crate) live_check: Option<bool>,
    pub(crate) runtime_ready: bool,
    pub(crate) roster_loaded: bool,
    pub(crate) disabled_reason: Option<&'a str>,
}

impl FleetReadiness {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Unverified => "unverified",
            Self::NeedsAction => "needs_action",
            Self::Broken => "broken",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NeedsAction => "needs action",
            other => other.id(),
        }
    }

    pub(crate) fn assess(facts: &FleetFacts<'_>) -> (Self, String) {
        if !facts.roster_loaded {
            return (
                Self::Broken,
                "the agent roster could not be loaded; open /fleet to repair it".to_string(),
            );
        }
        if let Some(reason) = facts.disabled_reason {
            return (Self::NeedsAction, format!("workers are off: {reason}"));
        }
        if !facts.runtime_ready {
            return (
                Self::NeedsAction,
                "worker limits leave no room to start one; check [subagents] in config.toml"
                    .to_string(),
            );
        }
        match (facts.live_check, facts.credential) {
            (Some(true), _)
            | (None, CredentialAvailability::Present | CredentialAvailability::NotRequired) => (
                Self::Ready,
                "workers and roster are ready, and the model route has a credential".to_string(),
            ),
            (Some(false), _) => (
                Self::NeedsAction,
                "the live check of the model route failed; see API Connectivity".to_string(),
            ),
            (None, CredentialAvailability::Unavailable) => (
                Self::NeedsAction,
                "the model route has no usable credential; run /connect".to_string(),
            ),
            (None, CredentialAvailability::Unknown | CredentialAvailability::NotProbed) => (
                Self::Unverified,
                "workers and roster are ready; the credential was not checked, `codewhale doctor --probe-api` checks it"
                    .to_string(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_separates_unchecked_from_missing_and_broken() {
        let assess = |credential, live_check, runtime_ready, roster_loaded, disabled_reason| {
            FleetReadiness::assess(&FleetFacts {
                credential,
                live_check,
                runtime_ready,
                roster_loaded,
                disabled_reason,
            })
            .0
        };
        use CredentialAvailability::{NotProbed, NotRequired, Present, Unavailable, Unknown};
        for credential in [Present, NotRequired] {
            assert_eq!(
                assess(credential, None, true, true, None),
                FleetReadiness::Ready
            );
        }
        for credential in [NotProbed, Unknown] {
            assert_eq!(
                assess(credential, None, true, true, None),
                FleetReadiness::Unverified
            );
        }
        assert_eq!(
            assess(NotProbed, Some(true), true, true, None),
            FleetReadiness::Ready
        );
        for needs_action in [
            assess(Unavailable, None, true, true, None),
            assess(Present, Some(false), true, true, None),
            assess(Present, None, false, true, None),
            assess(Present, None, false, true, Some("disabled")),
        ] {
            assert_eq!(needs_action, FleetReadiness::NeedsAction);
        }
        assert_eq!(
            assess(Present, None, true, false, None),
            FleetReadiness::Broken
        );
    }
}
