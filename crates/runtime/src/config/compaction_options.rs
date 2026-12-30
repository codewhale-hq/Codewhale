//! Opt-in compaction strategy and self-compact tuning ([`CompactionSettings`](super::CompactionSettings)).

use super::Config;
use std::fmt;

pub const DEFAULT_COMPACTION_STRATEGY: &str = "legacy";
pub const DEFAULT_FOLD_TRIGGER_PERCENT: u32 = 45;
pub const MIN_FOLD_TRIGGER_PERCENT: u32 = 20;
pub const MAX_FOLD_TRIGGER_PERCENT: u32 = 70;
pub const DEFAULT_FOLD_GROWTH_TOKENS: usize = 50_000;
pub const MIN_FOLD_GROWTH_TOKENS: usize = 10_000;
pub const MAX_FOLD_GROWTH_TOKENS: usize = 200_000;
pub const DEFAULT_RECENT_WORKSPACE_TOKENS: usize = 50_000;
pub const MIN_RECENT_WORKSPACE_TOKENS: usize = 10_000;
pub const MAX_RECENT_WORKSPACE_TOKENS: usize = 200_000;
pub const DEFAULT_SUMMARY_BLOCK_BUDGET: usize = 8;
pub const MIN_SUMMARY_BLOCK_BUDGET: usize = 2;
pub const MAX_SUMMARY_BLOCK_BUDGET: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompactionStrategy {
    #[default]
    Legacy,
    Fold,
}

impl fmt::Display for CompactionStrategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Legacy => "legacy",
            Self::Fold => "fold",
        })
    }
}

impl CompactionStrategy {
    #[must_use]
    pub fn parse_or_legacy(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("fold") => Self::Fold,
            Some("legacy") | None => Self::Legacy,
            Some(other) => {
                tracing::warn!("[compaction] strategy = {other:?} is unknown; using \"legacy\"");
                Self::Legacy
            }
        }
    }
}

fn clamped(requested: usize, min: usize, max: usize, key: &str) -> usize {
    let clamped = requested.clamp(min, max);
    if clamped != requested {
        tracing::warn!(
            "[compaction] {key} = {requested} is outside {min}..={max}; using {clamped}"
        );
    }
    clamped
}

impl Config {
    #[must_use]
    pub fn compaction_strategy(&self) -> CompactionStrategy {
        CompactionStrategy::parse_or_legacy(
            self.compaction
                .as_ref()
                .and_then(|compaction| compaction.strategy.as_deref()),
        )
    }

    #[must_use]
    pub fn compaction_fold_trigger_percent(&self) -> u32 {
        let requested = self
            .compaction
            .as_ref()
            .and_then(|compaction| compaction.fold_trigger_percent)
            .unwrap_or(DEFAULT_FOLD_TRIGGER_PERCENT);
        clamped(
            requested as usize,
            MIN_FOLD_TRIGGER_PERCENT as usize,
            MAX_FOLD_TRIGGER_PERCENT as usize,
            "fold_trigger_percent",
        ) as u32
    }

    #[must_use]
    pub fn compaction_fold_growth_tokens(&self) -> usize {
        let requested = self
            .compaction
            .as_ref()
            .and_then(|compaction| compaction.fold_growth_tokens)
            .unwrap_or(DEFAULT_FOLD_GROWTH_TOKENS);
        clamped(
            requested,
            MIN_FOLD_GROWTH_TOKENS,
            MAX_FOLD_GROWTH_TOKENS,
            "fold_growth_tokens",
        )
    }

    #[must_use]
    pub fn compaction_recent_workspace_tokens(&self) -> usize {
        let requested = self
            .compaction
            .as_ref()
            .and_then(|compaction| compaction.recent_workspace_tokens)
            .unwrap_or(DEFAULT_RECENT_WORKSPACE_TOKENS);
        clamped(
            requested,
            MIN_RECENT_WORKSPACE_TOKENS,
            MAX_RECENT_WORKSPACE_TOKENS,
            "recent_workspace_tokens",
        )
    }

    #[must_use]
    pub fn compaction_summary_block_budget(&self) -> usize {
        let requested = self
            .compaction
            .as_ref()
            .and_then(|compaction| compaction.summary_block_budget)
            .unwrap_or(DEFAULT_SUMMARY_BLOCK_BUDGET);
        clamped(
            requested,
            MIN_SUMMARY_BLOCK_BUDGET,
            MAX_SUMMARY_BLOCK_BUDGET,
            "summary_block_budget",
        )
    }

    #[must_use]
    pub fn compaction_self_compact_enabled(&self) -> bool {
        self.compaction
            .as_ref()
            .and_then(|compaction| compaction.self_compact)
            .unwrap_or(false)
    }
}

#[must_use]
pub fn fold_trigger_tokens(effective_window: Option<u32>, trigger_percent: u32) -> Option<usize> {
    let window = usize::try_from(effective_window?).ok()?;
    let percent =
        usize::try_from(trigger_percent.clamp(MIN_FOLD_TRIGGER_PERCENT, MAX_FOLD_TRIGGER_PERCENT))
            .ok()?;
    window
        .checked_mul(percent)
        .and_then(|product| product.checked_div(100))
}
