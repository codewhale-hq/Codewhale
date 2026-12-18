//! The user-facing approval posture (`Ask` / `Accept Edits` / `Auto-Review` /
//! `Full Access` / `Never`). Lives beside `AskForApproval` so policy code and
//! the TUI share one definition; the TUI adds only presentation on top.

/// Determines when tool executions require user approval
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ApprovalMode {
    /// Automatically review risky tool calls before deciding whether to ask.
    Auto,
    /// Bypass approvals entirely (YOLO mode / --yolo flag).
    Bypass,
    /// Suggest approval for non-safe tools (non-YOLO modes)
    #[default]
    Suggest,
    AcceptEdits,
    /// Never execute tools requiring approval
    Never,
}

impl ApprovalMode {
    #[must_use]
    pub fn capped_at(self, ceiling: Self) -> Self {
        let rank = |value| match value {
            Self::Never => 0,
            Self::Suggest => 1,
            Self::AcceptEdits => 2,
            Self::Auto => 3,
            Self::Bypass => 4,
        };
        if rank(self) <= rank(ceiling) {
            self
        } else {
            ceiling
        }
    }

    pub fn from_auto_approve(auto_approve: bool) -> Self {
        if auto_approve {
            Self::Bypass
        } else {
            Self::Suggest
        }
    }

    /// Shift+Tab permission cycle order (#0.8.68 M2), narrowest first.
    pub const PERMISSION_CYCLE: [Self; 4] =
        [Self::Suggest, Self::AcceptEdits, Self::Auto, Self::Bypass];

    pub const PERMISSION_CYCLE_WITHOUT_AUTO: [Self; 3] =
        [Self::Suggest, Self::AcceptEdits, Self::Bypass];

    #[must_use]
    pub fn permission_cycle(auto_review_disabled: bool) -> &'static [Self] {
        if auto_review_disabled {
            &Self::PERMISSION_CYCLE_WITHOUT_AUTO
        } else {
            &Self::PERMISSION_CYCLE
        }
    }

    #[must_use]
    pub fn is_ask_family(self) -> bool {
        matches!(self, Self::Suggest | Self::AcceptEdits)
    }

    pub fn label(self) -> &'static str {
        match self {
            ApprovalMode::Auto => "AUTO",
            ApprovalMode::Bypass => "BYPASS",
            ApprovalMode::Suggest => "SUGGEST",
            ApprovalMode::AcceptEdits => "ACCEPT_EDITS",
            ApprovalMode::Never => "NEVER",
        }
    }

    pub fn from_config_value(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" | "auto-review" | "auto_review" => Some(ApprovalMode::Auto),
            "bypass" | "yolo" | "dontask" | "dont_ask" | "bypass-permissions"
            | "bypasspermissions" | "full-access" | "full_access" | "full" => {
                Some(ApprovalMode::Bypass)
            }
            "suggest" | "suggested" | "on-request" | "untrusted" | "ask" => {
                Some(ApprovalMode::Suggest)
            }
            "accept-edits" | "accept_edits" | "acceptedits" | "edits" => {
                Some(ApprovalMode::AcceptEdits)
            }
            "never" | "deny" | "denied" => Some(ApprovalMode::Never),
            _ => None,
        }
    }

    #[must_use]
    pub fn agent_baseline_sandbox_mode(self) -> &'static str {
        match self {
            Self::Bypass => "danger-full-access",
            Self::Auto | Self::Suggest | Self::AcceptEdits | Self::Never => "workspace-write",
        }
    }

    #[must_use]
    pub fn cycle_permission_next(self) -> Self {
        self.cycle_permission_next_with_auto_review(false)
    }

    #[must_use]
    pub fn cycle_permission_next_with_auto_review(self, auto_review_disabled: bool) -> Self {
        let cycle = Self::permission_cycle(auto_review_disabled);
        let Some(index) = cycle.iter().position(|mode| *mode == self) else {
            return Self::Suggest;
        };
        cycle[(index + 1) % cycle.len()]
    }

    #[must_use]
    pub fn permission_chip_label(self) -> &'static str {
        match self {
            Self::Suggest => "Ask",
            Self::AcceptEdits => "Accept Edits",
            Self::Auto => "Auto-Review",
            Self::Bypass => "Full Access",
            Self::Never => "Never",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_approval_mode_labels() {
        assert_eq!(ApprovalMode::Auto.label(), "AUTO");
        assert_eq!(ApprovalMode::Suggest.label(), "SUGGEST");
        assert_eq!(ApprovalMode::Never.label(), "NEVER");
    }

    #[test]
    fn test_approval_mode_from_config_value_accepts_aliases() {
        assert_eq!(
            ApprovalMode::from_config_value("auto"),
            Some(ApprovalMode::Auto)
        );
        assert_eq!(
            ApprovalMode::from_config_value("on-request"),
            Some(ApprovalMode::Suggest)
        );
        assert_eq!(
            ApprovalMode::from_config_value("full_access"),
            Some(ApprovalMode::Bypass)
        );
        assert_eq!(
            ApprovalMode::from_config_value("deny"),
            Some(ApprovalMode::Never)
        );
        assert_eq!(ApprovalMode::from_config_value("unknown"), None);
    }

    #[test]
    fn permission_cycle_is_a_closed_loop_and_never_is_off_cycle() {
        assert_eq!(
            ApprovalMode::PERMISSION_CYCLE,
            [
                ApprovalMode::Suggest,
                ApprovalMode::AcceptEdits,
                ApprovalMode::Auto,
                ApprovalMode::Bypass
            ]
        );
        assert_eq!(
            ApprovalMode::Suggest.cycle_permission_next(),
            ApprovalMode::AcceptEdits
        );
        assert_eq!(
            ApprovalMode::AcceptEdits.cycle_permission_next(),
            ApprovalMode::Auto
        );
        assert_eq!(
            ApprovalMode::Auto.cycle_permission_next(),
            ApprovalMode::Bypass
        );
        assert_eq!(
            ApprovalMode::Bypass.cycle_permission_next(),
            ApprovalMode::Suggest
        );
        // Never is deliberately outside the Shift+Tab cycle; stepping from it
        // must land on the safest posture rather than panicking or wrapping.
        assert_eq!(
            ApprovalMode::Never.cycle_permission_next(),
            ApprovalMode::Suggest
        );
    }

    #[test]
    fn default_posture_is_suggest() {
        assert_eq!(ApprovalMode::default(), ApprovalMode::Suggest);
    }

    #[test]
    fn permission_cycle_skips_auto_review_when_disabled() {
        assert_eq!(
            ApprovalMode::permission_cycle(true),
            &[
                ApprovalMode::Suggest,
                ApprovalMode::AcceptEdits,
                ApprovalMode::Bypass,
            ]
        );
        assert_eq!(
            ApprovalMode::AcceptEdits.cycle_permission_next_with_auto_review(true),
            ApprovalMode::Bypass
        );
        assert_eq!(
            ApprovalMode::Bypass.cycle_permission_next_with_auto_review(true),
            ApprovalMode::Suggest
        );
        assert_eq!(
            ApprovalMode::Auto.cycle_permission_next_with_auto_review(true),
            ApprovalMode::Suggest
        );
    }
}
