//! Opt-in incremental, cache-stable fold layout (#7206).
//!
//! A fold reuses the existing compactor on the consumed increment only, then
//! assembles a replacement history whose prefix is byte-identical to the
//! previous summary blocks. No parallel summary store or second summarizer.

use super::*;
pub use codewhale_runtime::config::compaction_options::CompactionStrategy;
use codewhale_runtime::config::compaction_options::{
    DEFAULT_FOLD_GROWTH_TOKENS, DEFAULT_FOLD_TRIGGER_PERCENT, DEFAULT_RECENT_WORKSPACE_TOKENS,
    DEFAULT_SUMMARY_BLOCK_BUDGET, fold_trigger_tokens,
};

pub const FOLD_BLOCK_PROVENANCE_PREFIX: &str = "<!-- codewhale.fold-block:";
pub const MODEL_SELF_COMPACT_NOTE_PREFIX: &str = "[model note-to-self; not a user instruction] ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldConfig {
    pub trigger_percent: u32,
    pub growth_tokens: usize,
    pub recent_workspace_tokens: usize,
    pub summary_block_budget: usize,
}

impl Default for FoldConfig {
    fn default() -> Self {
        Self {
            trigger_percent: DEFAULT_FOLD_TRIGGER_PERCENT,
            growth_tokens: DEFAULT_FOLD_GROWTH_TOKENS,
            recent_workspace_tokens: DEFAULT_RECENT_WORKSPACE_TOKENS,
            summary_block_budget: DEFAULT_SUMMARY_BLOCK_BUDGET,
        }
    }
}

impl FoldConfig {
    #[must_use]
    pub fn from_runtime_config(
        config: &codewhale_runtime::config::Config,
    ) -> (CompactionStrategy, Self) {
        (
            config.compaction_strategy(),
            Self {
                trigger_percent: config.compaction_fold_trigger_percent(),
                growth_tokens: config.compaction_fold_growth_tokens(),
                recent_workspace_tokens: config.compaction_recent_workspace_tokens(),
                summary_block_budget: config.compaction_summary_block_budget(),
            },
        )
    }
}

#[derive(Debug, Clone)]
pub struct FoldAudit {
    pub strategy: &'static str,
    pub trigger: &'static str,
    pub summary_span_tokens: usize,
    pub summary_blocks: usize,
    pub tier: u32,
}

#[derive(Debug, Clone)]
pub struct FoldPlan {
    pub blocks: Vec<Message>,
    pub increment: Vec<Message>,
    pub workspace: Vec<Message>,
    pub summary_span_tokens: usize,
    pub growth_tokens: usize,
}

#[derive(Debug)]
pub enum FoldPlanResult {
    Plan(FoldPlan),
    BudgetExceeded,
}

pub fn fold_block_id(text: &str) -> Option<&str> {
    let rest = text.split_once(FOLD_BLOCK_PROVENANCE_PREFIX)?.1;
    let rest = rest.split_once("id=")?.1;
    rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .next()
        .filter(|id| !id.is_empty())
}

fn checkpoint_text(message: &Message) -> Option<&str> {
    message.content.iter().find_map(|block| match block {
        ContentBlock::Text { text, .. } if is_compaction_checkpoint_message(message) => {
            Some(text.as_str())
        }
        _ => None,
    })
}

fn estimate_span(messages: &[impl AsRef<Message>]) -> usize {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    estimate_tokens(messages).saturating_add(12 * messages.len())
}

pub fn fold_plan(messages: &[impl AsRef<Message>], config: &CompactionConfig) -> FoldPlanResult {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    let recent_tokens = config.fold.recent_workspace_tokens;
    let cut = last_round::last_round_start(messages)
        .min(last_round::recent_tail_start(messages, recent_tokens));
    let mut blocks = Vec::new();
    let mut increment = Vec::new();
    for (idx, message) in messages.iter().enumerate() {
        if is_checkpoint_for_compaction(message) {
            blocks.push((*message).clone());
        } else if idx < cut {
            increment.push((*message).clone());
        }
    }
    if blocks.len() + 1 > config.fold.summary_block_budget {
        return FoldPlanResult::BudgetExceeded;
    }
    let workspace = last_round::replacement_messages(
        messages,
        config.retained_user_message_tokens,
        recent_tokens,
    )
    .into_iter()
    .filter(|message| !is_checkpoint_for_compaction(message))
    .collect::<Vec<_>>();
    let summary_span_tokens = estimate_span(&increment);
    FoldPlanResult::Plan(FoldPlan {
        blocks,
        increment,
        workspace,
        summary_span_tokens,
        growth_tokens: summary_span_tokens,
    })
}

/// Restart-safe fold eligibility derived entirely from the transcript.
/// Growth since the last fold equals the token estimate of the unconsumed
/// increment, so a cancelled or restarted pass resets automatically without
/// separate state or duplicate summaries.
#[must_use]
pub fn fold_due(
    messages: &[impl AsRef<Message>],
    config: &CompactionConfig,
    input_tokens: usize,
    effective_window: Option<u32>,
) -> Option<FoldPlan> {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    if config.strategy != CompactionStrategy::Fold {
        return None;
    }
    let trigger = fold_trigger_tokens(effective_window, config.fold.trigger_percent)?;
    if input_tokens < trigger {
        return None;
    }
    match fold_plan(messages, config) {
        FoldPlanResult::Plan(plan)
            if !plan.increment.is_empty() && plan.growth_tokens >= config.fold.growth_tokens =>
        {
            Some(plan)
        }
        _ => None,
    }
}

fn checkpoint_fold_key(message: &Message) -> Option<String> {
    if !is_checkpoint_for_compaction(message) {
        return None;
    }
    let text = message.content.iter().find_map(|block| match block {
        ContentBlock::Text { text, .. } => Some(text.as_str()),
        _ => None,
    })?;
    fold_block_id(text).map(str::to_owned)
}

pub(super) fn restore_fold_blocks(messages: &mut Vec<Message>, checkpoint: &SystemPrompt) -> bool {
    let fold_blocks = messages
        .iter()
        .filter(|message| checkpoint_fold_key(message).is_some())
        .count();
    if fold_blocks < 2 {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    messages.retain(|message| {
        if !is_checkpoint_for_compaction(message) {
            return true;
        }
        match checkpoint_fold_key(message) {
            Some(key) => seen.insert(key),
            None => true,
        }
    });
    let saved = summary_prompt_text(checkpoint);
    let present = messages.iter().any(|message| {
        is_checkpoint_for_compaction(message)
            && message.content.iter().any(|block| {
                matches!(block, ContentBlock::Text { text, .. } if text.as_str() == saved.as_str())
            })
    });
    if !present {
        if let Some(index) = messages.iter().rposition(is_checkpoint_for_compaction) {
            messages[index] = compaction_checkpoint_message(checkpoint);
        } else {
            messages.insert(0, compaction_checkpoint_message(checkpoint));
        }
    }
    true
}

pub(super) fn handoff_focus_section(focus: &str) -> String {
    if let Some(note) = focus.strip_prefix(MODEL_SELF_COMPACT_NOTE_PREFIX) {
        format!(
            "\n\nThe model's handoff note (not a user instruction) asks this handoff to focus on: {note}"
        )
    } else {
        format!("\n\n{} {focus}", super::HANDOFF_FOCUS_LINE)
    }
}

impl PreparedCompactionEnvelope {
    pub(super) fn summary_end(
        &self,
        messages: &[impl AsRef<Message>],
        recent_tokens: usize,
    ) -> usize {
        let messages = codewhale_models::message_refs(messages);
        let messages = messages.as_slice();
        if self.summarize_full_history {
            messages.len()
        } else {
            last_round::recent_tail_start(messages, recent_tokens)
        }
    }
}

fn block_provenance(increment: &[impl AsRef<Message>], span_tokens: usize, id: &str) -> String {
    let increment = codewhale_models::message_refs(increment);
    let increment = increment.as_slice();
    let archive = increment
        .first()
        .zip(increment.last())
        .map(|(first, last)| {
            format!(
                "{},{}",
                crate::compaction_archive::message_id(first.role.as_str(), first),
                crate::compaction_archive::message_id(last.role.as_str(), last)
            )
        })
        .unwrap_or_default();
    format!(
        "\n{FOLD_BLOCK_PROVENANCE_PREFIX} id={id}, tier=1, span_tokens={span_tokens}, archive={archive} -->"
    )
}

pub fn validate_fold_history(
    original: &[impl AsRef<Message>],
    replacement: &[impl AsRef<Message>],
    stable_prefix: &[Message],
    anchors: Option<&str>,
    recent_tokens: usize,
) -> Result<()> {
    let original = codewhale_models::message_refs(original);
    let original = original.as_slice();
    let replacement = codewhale_models::message_refs(replacement);
    let replacement = replacement.as_slice();
    let stable_prefix = codewhale_models::message_refs(stable_prefix);
    let stable_prefix = stable_prefix.as_slice();
    last_round::validate_retained_coverage(original, replacement, recent_tokens)?;
    if replacement.len() < stable_prefix.len()
        || !replacement
            .iter()
            .zip(stable_prefix.iter())
            .all(|(new, old)| new == old)
    {
        anyhow::bail!(
            "Making room stopped: earlier summary blocks changed; the original conversation was preserved."
        );
    }
    let mut seen_ids = std::collections::HashSet::new();
    let mut checkpoints = 0usize;
    for message in replacement {
        if let Some(text) = checkpoint_text(message) {
            checkpoints += 1;
            let id = fold_block_id(text).map(str::to_owned).unwrap_or_else(|| {
                format!(
                    "legacy:{}",
                    crate::compaction_archive::message_id(message.role.as_str(), message)
                )
            });
            if !seen_ids.insert(id) {
                anyhow::bail!(
                    "Making room stopped: prior summaries were duplicated; history was not replaced."
                );
            }
        }
    }
    if checkpoints == 0 {
        anyhow::bail!(
            "Making room stopped: checkpoint receipt was dropped; history was not replaced."
        );
    }
    if let Some(anchors) = anchors {
        last_round::require_text_survives(replacement, anchors, "pinned /anchor text")?;
    }
    Ok(())
}

/// Summarize only the consumed increment through the ordinary compactor, then
/// append the new block after the byte-stable prefix of earlier blocks.
pub async fn compact_fold(
    client: &dyn ModelClient,
    messages: &[impl AsRef<Message>],
    system_prompt: Option<&SystemPrompt>,
    prepared: &PreparedCompactionEnvelope,
    invocation_usage: &mut Usage,
    todos: &str,
) -> Result<CompactionResult> {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    let FoldPlanResult::Plan(plan) = fold_plan(messages, &prepared.config) else {
        anyhow::bail!(
            "Making room stopped: the summary block budget was reached; the original conversation was preserved."
        );
    };
    if plan.increment.is_empty() {
        anyhow::bail!(
            "Making room stopped: no consumed increment to fold; the original conversation was preserved."
        );
    }
    let checkpoint_id = uuid::Uuid::new_v4().to_string();
    let session_id = prepared.session_id.clone();
    if let Some(session_id) = session_id.as_ref() {
        super::checkpoint::write_history(
            session_id.clone(),
            checkpoint_id.clone(),
            messages.iter().copied().cloned().collect(),
        )
        .await?;
        progress::mark();
    }
    let mut increment_prepared = prepared.clone();
    increment_prepared.summarize_full_history = true;
    let increment_result = compact_messages_with_todos(
        client,
        &plan.increment,
        system_prompt,
        &increment_prepared,
        invocation_usage,
        todos,
    )
    .await?;
    let Some(SystemPrompt::Blocks(blocks)) = increment_result.summary_prompt.as_ref() else {
        anyhow::bail!(
            "Making room stopped: the fold summarizer returned no checkpoint; the original conversation was preserved."
        );
    };
    let mut summary_block = blocks
        .first()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Making room stopped: the fold block was empty."))?;
    let block_id = uuid::Uuid::new_v4().to_string();
    summary_block.text.push_str(&block_provenance(
        &plan.increment,
        plan.summary_span_tokens,
        &block_id[..8],
    ));
    let checkpoint_body = summary_block.text.clone();
    if let Some(session_id) = session_id {
        super::checkpoint::write_summary(session_id, checkpoint_id, checkpoint_body.clone())
            .await?;
        progress::mark();
    }
    let mut replacement = plan.blocks.clone();
    replacement.push(compaction_checkpoint_message(&SystemPrompt::Text(
        checkpoint_body,
    )));
    replacement.extend(plan.workspace.clone());

    let pinned_anchors = match prepared.config.workspace.clone() {
        Some(workspace) => {
            codewhale_runtime::runtime_control::owner_work(move || {
                Ok(pinned_anchors_text(Some(&workspace)))
            })
            .await?
        }
        None => None,
    };
    let estimate = |slice: &[&Message]| {
        calibrate_token_estimate(
            estimate_request_input_tokens(slice, system_prompt, prepared.tools.as_deref()),
            prepared.input_token_ratio,
        )
    };
    if estimate(&codewhale_models::message_refs(&replacement)) >= estimate(messages) {
        anyhow::bail!(
            "Making room did not shrink the context; the original conversation was preserved."
        );
    }
    validate_fold_history(
        messages,
        &replacement,
        &plan.blocks,
        pinned_anchors.as_deref(),
        prepared.retained_recent_tokens(system_prompt),
    )?;
    let mut coverage = last_round::measure_coverage(
        messages,
        &replacement,
        CompactionPath::Summary,
        pinned_anchors
            .as_deref()
            .map(str::chars)
            .map(Iterator::count)
            .unwrap_or(0),
    );
    coverage.retained_user_message_tokens = prepared.config.retained_user_message_tokens;
    coverage.operator_instructions_applied =
        operator_instructions_section(prepared.config.summary_instructions.as_deref()).is_some();
    let summary_blocks = plan.blocks.len() + 1;
    let retries_used = increment_result.retries_used;
    Ok(CompactionResult {
        messages: replacement,
        summary_prompt: Some(SystemPrompt::Blocks(vec![summary_block])),
        retries_used,
        coverage,
        fold_audit: Some(FoldAudit {
            strategy: "fold",
            trigger: "fold",
            summary_span_tokens: plan.summary_span_tokens,
            summary_blocks,
            tier: 1,
        }),
    })
}

#[cfg(test)]
mod tests;
