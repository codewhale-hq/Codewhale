//! Config-optional goal gate policy (#6013).
//!
//! Every field defaults off so an unconfigured run keeps the existing goal
//! loop behavior byte-for-byte. The policy travels with the tool surface from
//! `codewhale_runtime::config::Config` into the engine's `GoalGate`.

/// Default number of attempts for one gate invocation (initial call plus one
/// strict-JSON re-ask on a malformed verdict).
pub const DEFAULT_MAX_JUDGE_ATTEMPTS: u32 = 2;
/// Default ceiling on judge sub-agent calls across one goal run.
pub const DEFAULT_MAX_GATE_ROUNDS: u32 = 5;
/// Default backstop for a single judge sub-agent call.
pub const DEFAULT_JUDGE_TIMEOUT_SECONDS: u64 = 300;
/// Default consecutive agent-declared stalls before escalating to the user.
pub const DEFAULT_STALLED_MAX_CYCLES: u32 = 3;

pub const AFTER_VERIFY_STAGE_BUG_HUNT: &str = "bug_hunt";
pub const AFTER_VERIFY_STAGE_SECURITY: &str = "security";
pub const AFTER_VERIFY_STAGE_CUSTOM: &str = "custom";

/// Bounds accepted from `[goal]` for the gate resilience knobs.
pub const MIN_MAX_JUDGE_ATTEMPTS: u32 = 1;
pub const MAX_MAX_JUDGE_ATTEMPTS: u32 = 4;
pub const MIN_MAX_GATE_ROUNDS: u32 = 1;
pub const MAX_MAX_GATE_ROUNDS: u32 = 50;
pub const MIN_JUDGE_TIMEOUT_SECONDS: u64 = 1;
pub const MAX_JUDGE_TIMEOUT_SECONDS: u64 = 3_600;
pub const MIN_STALLED_MAX_CYCLES: u32 = 1;
pub const MAX_STALLED_MAX_CYCLES: u32 = 10;

/// Runtime-owned policy for independent goal gates and optional statuses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GoalGateOptions {
    /// Gate `update_goal status=complete` behind an independent verifier.
    pub complete_judge: bool,
    /// Gate `update_goal status=blocked` behind an independent verifier.
    pub blocked_judge: bool,
    /// Run one read-only post-verification stage after a upheld `complete`.
    pub after_verify: bool,
    /// `bug_hunt` (default), `security`, or `custom`.
    pub after_verify_stage: String,
    /// Required prompt when `after_verify_stage = "custom"`.
    pub after_verify_prompt: Option<String>,
    /// Accept `status=needs_input` with a concrete question and options.
    pub needs_input: bool,
    /// Accept `status=deferred` with a recorded milestone summary.
    pub deferred: bool,
    /// Accept `status=stalled` with a bounded strategy-switch counter.
    pub stalled: bool,
    /// Attempts per gate invocation (clamped to 1..=4, default 2).
    pub max_judge_attempts: Option<u32>,
    /// Judge sub-agent calls across one goal run (clamped to 1..=50, default 5).
    pub max_gate_rounds: Option<u32>,
    /// Backstop seconds for one judge call (clamped to 1..=3600, default 300).
    pub judge_timeout_seconds: Option<u64>,
    /// Consecutive `stalled` reports before pausing (clamped to 1..=10, default 3).
    pub stalled_max_cycles: Option<u32>,
}

impl GoalGateOptions {
    #[must_use]
    pub fn any(&self) -> bool {
        self.complete_judge
            || self.blocked_judge
            || self.after_verify
            || self.needs_input
            || self.deferred
            || self.stalled
    }

    #[must_use]
    pub fn effective_after_verify_stage(&self) -> &str {
        let stage = self.after_verify_stage.trim();
        if stage.is_empty() {
            AFTER_VERIFY_STAGE_BUG_HUNT
        } else {
            stage
        }
    }

    #[must_use]
    pub fn effective_max_judge_attempts(&self) -> u32 {
        self.max_judge_attempts
            .unwrap_or(DEFAULT_MAX_JUDGE_ATTEMPTS)
            .clamp(MIN_MAX_JUDGE_ATTEMPTS, MAX_MAX_JUDGE_ATTEMPTS)
    }

    #[must_use]
    pub fn effective_max_gate_rounds(&self) -> u32 {
        self.max_gate_rounds
            .unwrap_or(DEFAULT_MAX_GATE_ROUNDS)
            .clamp(MIN_MAX_GATE_ROUNDS, MAX_MAX_GATE_ROUNDS)
    }

    #[must_use]
    pub fn effective_judge_timeout_seconds(&self) -> u64 {
        self.judge_timeout_seconds
            .unwrap_or(DEFAULT_JUDGE_TIMEOUT_SECONDS)
            .clamp(MIN_JUDGE_TIMEOUT_SECONDS, MAX_JUDGE_TIMEOUT_SECONDS)
    }

    #[must_use]
    pub fn effective_stalled_max_cycles(&self) -> u32 {
        self.stalled_max_cycles
            .unwrap_or(DEFAULT_STALLED_MAX_CYCLES)
            .clamp(MIN_STALLED_MAX_CYCLES, MAX_STALLED_MAX_CYCLES)
    }
}

/// Validate `[goal]` gate values as early as config load.
pub fn validate_gate_config(config: &crate::config::GoalConfig) -> Result<(), String> {
    if let Some(stage) = config.after_verify_stage.as_deref() {
        let stage = stage.trim();
        if !matches!(
            stage,
            AFTER_VERIFY_STAGE_BUG_HUNT | AFTER_VERIFY_STAGE_SECURITY | AFTER_VERIFY_STAGE_CUSTOM
        ) {
            return Err(format!(
                "[goal] after_verify_stage must be one of `{AFTER_VERIFY_STAGE_BUG_HUNT}`, \
                 `{AFTER_VERIFY_STAGE_SECURITY}`, or `{AFTER_VERIFY_STAGE_CUSTOM}`; got '{stage}'"
            ));
        }
    }
    if config.after_verify == Some(true)
        && config.after_verify_stage.as_deref().map(str::trim) == Some(AFTER_VERIFY_STAGE_CUSTOM)
        && config
            .after_verify_prompt
            .as_deref()
            .is_none_or(|prompt| prompt.trim().is_empty())
    {
        return Err(
            "[goal] after_verify_prompt is required when after_verify_stage is `custom`"
                .to_string(),
        );
    }
    if let Some(attempts) = config.max_judge_attempts
        && !(MIN_MAX_JUDGE_ATTEMPTS..=MAX_MAX_JUDGE_ATTEMPTS).contains(&attempts)
    {
        return Err(format!(
            "[goal] max_judge_attempts must be between {MIN_MAX_JUDGE_ATTEMPTS} and {MAX_MAX_JUDGE_ATTEMPTS}"
        ));
    }
    if let Some(rounds) = config.max_gate_rounds
        && !(MIN_MAX_GATE_ROUNDS..=MAX_MAX_GATE_ROUNDS).contains(&rounds)
    {
        return Err(format!(
            "[goal] max_gate_rounds must be between {MIN_MAX_GATE_ROUNDS} and {MAX_MAX_GATE_ROUNDS}"
        ));
    }
    if let Some(seconds) = config.judge_timeout_seconds
        && !(MIN_JUDGE_TIMEOUT_SECONDS..=MAX_JUDGE_TIMEOUT_SECONDS).contains(&seconds)
    {
        return Err(format!(
            "[goal] judge_timeout_seconds must be between {MIN_JUDGE_TIMEOUT_SECONDS} and {MAX_JUDGE_TIMEOUT_SECONDS}"
        ));
    }
    if let Some(cycles) = config.stalled_max_cycles
        && !(MIN_STALLED_MAX_CYCLES..=MAX_STALLED_MAX_CYCLES).contains(&cycles)
    {
        return Err(format!(
            "[goal] stalled_max_cycles must be between {MIN_STALLED_MAX_CYCLES} and {MAX_STALLED_MAX_CYCLES}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_disables_every_gate() {
        let options = GoalGateOptions::default();
        assert!(!options.any());
        assert_eq!(
            options.effective_after_verify_stage(),
            AFTER_VERIFY_STAGE_BUG_HUNT
        );
        assert_eq!(
            options.effective_max_judge_attempts(),
            DEFAULT_MAX_JUDGE_ATTEMPTS
        );
        assert_eq!(options.effective_max_gate_rounds(), DEFAULT_MAX_GATE_ROUNDS);
        assert_eq!(
            options.effective_judge_timeout_seconds(),
            DEFAULT_JUDGE_TIMEOUT_SECONDS
        );
        assert_eq!(
            options.effective_stalled_max_cycles(),
            DEFAULT_STALLED_MAX_CYCLES
        );
    }

    #[test]
    fn numeric_knobs_are_bounded() {
        let options = GoalGateOptions {
            max_judge_attempts: Some(0),
            max_gate_rounds: Some(u32::MAX),
            judge_timeout_seconds: Some(0),
            stalled_max_cycles: Some(999),
            ..GoalGateOptions::default()
        };
        assert_eq!(
            options.effective_max_judge_attempts(),
            MIN_MAX_JUDGE_ATTEMPTS
        );
        assert_eq!(options.effective_max_gate_rounds(), MAX_MAX_GATE_ROUNDS);
        assert_eq!(
            options.effective_judge_timeout_seconds(),
            MIN_JUDGE_TIMEOUT_SECONDS
        );
        assert_eq!(
            options.effective_stalled_max_cycles(),
            MAX_STALLED_MAX_CYCLES
        );
    }

    #[test]
    fn validate_rejects_unknown_stage_missing_custom_prompt_and_out_of_range_values() {
        let cfg = crate::config::GoalConfig {
            after_verify_stage: Some("nope".to_string()),
            ..crate::config::GoalConfig::default()
        };
        assert!(validate_gate_config(&cfg).is_err());

        let cfg = crate::config::GoalConfig {
            after_verify: Some(true),
            after_verify_stage: Some("custom".to_string()),
            ..crate::config::GoalConfig::default()
        };
        assert!(validate_gate_config(&cfg).is_err());

        let cfg = crate::config::GoalConfig {
            max_judge_attempts: Some(99),
            ..crate::config::GoalConfig::default()
        };
        assert!(validate_gate_config(&cfg).is_err());
        assert!(validate_gate_config(&crate::config::GoalConfig::default()).is_ok());
    }
}
