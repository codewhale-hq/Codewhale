use super::*;
use crate::config::compaction_options::*;

#[test]
fn compaction_strategy_defaults_to_legacy_and_clamps_unknown() {
    let config = Config::default();
    assert_eq!(config.compaction_strategy(), CompactionStrategy::Legacy);
    assert_eq!(config.compaction_fold_trigger_percent(), 45);
    assert_eq!(config.compaction_fold_growth_tokens(), 50_000);
    assert_eq!(config.compaction_recent_workspace_tokens(), 50_000);
    assert_eq!(config.compaction_summary_block_budget(), 8);
    assert!(!config.compaction_self_compact_enabled());
    assert_eq!(
        CompactionStrategy::parse_or_legacy(Some("fold")),
        CompactionStrategy::Fold
    );
    assert_eq!(
        CompactionStrategy::parse_or_legacy(Some("FOLD ")),
        CompactionStrategy::Legacy
    );
    assert_eq!(
        CompactionStrategy::parse_or_legacy(Some("bogus")),
        CompactionStrategy::Legacy
    );
    assert_eq!(fold_trigger_tokens(Some(1_000_000), 45), Some(450_000));
}

#[test]
fn compaction_fold_knobs_validate_and_clamp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "[compaction]\nstrategy = \"fold\"\nfold_trigger_percent = 5\nfold_growth_tokens = 1\nrecent_workspace_tokens = 999999\nsummary_block_budget = 99\nself_compact = true\n",
    )
    .unwrap();
    let config = Config::load(Some(path), None).unwrap();
    assert_eq!(config.compaction_strategy(), CompactionStrategy::Fold);
    assert_eq!(
        config.compaction_fold_trigger_percent(),
        MIN_FOLD_TRIGGER_PERCENT
    );
    assert_eq!(
        config.compaction_fold_growth_tokens(),
        MIN_FOLD_GROWTH_TOKENS
    );
    assert_eq!(
        config.compaction_recent_workspace_tokens(),
        MAX_RECENT_WORKSPACE_TOKENS
    );
    assert_eq!(
        config.compaction_summary_block_budget(),
        MAX_SUMMARY_BLOCK_BUDGET
    );
    assert!(config.compaction_self_compact_enabled());
}
