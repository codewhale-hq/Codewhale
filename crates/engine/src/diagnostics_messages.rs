//! Stable diagnostics translation keys mapped to the existing catalog.
//! This bridge does not introduce new copy or infer provider prices.

use codewhale_command_contract::facets::CommandPresentationContext;
use codewhale_localization::{Locale, MessageId, tr};

pub fn resolve(key: &str) -> Option<MessageId> {
    if let Some(reason) = key.strip_prefix("cost_reason_") {
        return Some(crate::pricing::UnpricedReason::from_label(reason).message_id());
    }
    Some(match key {
        "cmd_diff_git_unavailable" => MessageId::CmdDiffGitUnavailable,
        "cmd_diff_no_baseline" => MessageId::CmdDiffNoBaseline,
        "cmd_diff_failed" => MessageId::CmdDiffFailed,
        "cmd_diff_no_changes" => MessageId::CmdDiffNoChanges,
        "cmd_diff_changed_files" => MessageId::CmdDiffChangedFiles,
        "cmd_diff_changed_files_renamed" => MessageId::CmdDiffChangedFilesRenamed,
        "cmd_diff_stat_header" => MessageId::CmdDiffStatHeader,
        "cmd_diff_truncated" => MessageId::CmdDiffTruncated,
        "cmd_diff_title" => MessageId::CmdDiffTitle,
        "cmd_undo_unknown_option" => MessageId::CmdUndoUnknownOption,
        "cmd_change_header" => MessageId::CmdChangeHeader,
        "cmd_change_previous_version" => MessageId::CmdChangePreviousVersion,
        "cmd_change_translation_unavailable" => MessageId::CmdChangeTranslationUnavailable,
        "cmd_change_translation_queued" => MessageId::CmdChangeTranslationQueued,
        "cmd_tokens_not_reported" => MessageId::CmdTokensNotReported,
        "cmd_tokens_context_with_window" => MessageId::CmdTokensContextWithWindow,
        "cmd_tokens_cache_both" => MessageId::CmdTokensCacheBoth,
        "cmd_tokens_cache_hit_only" => MessageId::CmdTokensCacheHitOnly,
        "cmd_tokens_cache_miss_only" => MessageId::CmdTokensCacheMissOnly,
        "cmd_tokens_report" => MessageId::CmdTokensReport,
        "cmd_tokens_cache_write_total" => MessageId::CmdTokensCacheWriteTotal,
        "cmd_cost_report" => MessageId::CmdCostReport,
        "cmd_cost_report_subtotal" => MessageId::CmdCostReportSubtotal,
        "cmd_cost_report_unknown" => MessageId::CmdCostReportUnknown,
        "cmd_cost_unknown_value" => MessageId::CmdCostUnknownValue,
        "cmd_cost_estimate_only" => MessageId::CmdCostEstimateOnly,
        "cmd_cost_coverage_unknown_legacy" => MessageId::CmdCostCoverageUnknownLegacy,
        "cmd_cost_coverage" => MessageId::CmdCostCoverage,
        "cmd_cost_unpriced_turns" => MessageId::CmdCostUnpricedTurns,
        "cmd_cost_unpriced_classes" => MessageId::CmdCostUnpricedClasses,
        "cmd_cost_pricing_provenance" => MessageId::CmdCostPricingProvenance,
        "cmd_cost_live_pricing_downgraded" => MessageId::CmdCostLivePricingDowngraded,
        "cmd_cost_live_pricing_unavailable" => MessageId::CmdCostLivePricingUnavailable,
        "cmd_cost_routes_header" => MessageId::CmdCostRoutesHeader,
        "cmd_cache_header" => MessageId::CmdCacheHeader,
        "cmd_cache_no_data" => MessageId::CmdCacheNoData,
        "cmd_cache_totals" => MessageId::CmdCacheTotals,
        "cmd_cache_unpriced_note" => MessageId::CmdCacheUnpricedNote,
        "cmd_cache_advice" => MessageId::CmdCacheAdvice,
        "cmd_cache_footnote" => MessageId::CmdCacheFootnote,
        "cmd_cache_rate_parent" => MessageId::CmdCacheRateParent,
        "cmd_cache_rate_agents" => MessageId::CmdCacheRateAgents,
        "cmd_cache_rate_combined" => MessageId::CmdCacheRateCombined,
        "cmd_cache_session_rates" => MessageId::CmdCacheSessionRates,
        _ => return None,
    })
}

pub fn apply_named_replacements(template: &str, replacements: &[(&str, &str)]) -> Option<String> {
    let supplied: std::collections::BTreeMap<&str, &str> = replacements.iter().copied().collect();
    if supplied.len() != replacements.len() {
        return None;
    }
    let mut placeholders = std::collections::BTreeSet::new();
    let mut cursor = 0usize;
    while let Some(start) = template[cursor..].find('{') {
        let start = cursor + start;
        let Some(end) = template[start + 1..].find('}') else {
            break;
        };
        let end = start + 1 + end;
        let name = &template[start + 1..end];
        if !name.is_empty() {
            placeholders.insert(name);
        }
        cursor = end + 1;
    }
    if placeholders != supplied.keys().copied().collect() {
        return None;
    }
    let placeholders: Vec<_> = replacements
        .iter()
        .map(|(name, _)| format!("{{{name}}}"))
        .collect();
    let replacements: Vec<_> = placeholders
        .iter()
        .zip(replacements)
        .map(|(placeholder, (_, value))| (placeholder.as_str(), *value))
        .collect();
    Some(codewhale_protocol::display::interpolate(
        template,
        &replacements,
    ))
}

/// A refused unknown-outcome request is only refused because the retry budget
/// is off, and that is a setting the operator can change. Name the setting
/// instead of leaving a bare refusal.
pub fn stream_unknown_outcome_retries_off_note(locale_tag: &str) -> String {
    let locale = codewhale_localization::resolve_locale(locale_tag);
    tr(locale, MessageId::StreamUnknownOutcomeRetriesOff).into_owned()
}

pub struct EnglishDiagnostics;

impl CommandPresentationContext for EnglishDiagnostics {
    fn translate(&self, key: &str, replacements: &[(&str, &str)]) -> Result<String, String> {
        let message_id = resolve(key).ok_or_else(|| "unknown translation key".to_string())?;
        apply_named_replacements(&tr(Locale::En, message_id), replacements)
            .ok_or_else(|| "invalid translation replacement contract".to_string())
    }
}
