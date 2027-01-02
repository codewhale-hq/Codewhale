use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use codewhale_engine::cost_status::{UsageSourceContribution, usage_source_fingerprint};
use codewhale_engine::llm_client::ProviderUsageCoverage;
use codewhale_engine::runtime_threads::{
    RuntimeDiagnosticRecord, RuntimeEventRecord, RuntimeThreadStore, ThreadRecord, TurnItemKind,
    TurnItemLifecycleStatus, TurnItemRecord, TurnRecord,
};
use codewhale_engine::session_manager::{
    SESSION_METADATA_READ_LIMIT, SessionManager, SessionMetadata,
};
use serde::Serialize;
use serde_json::{Value, json};

use super::MetricsArgs;
mod evidence;
use evidence::{RequestComponents, Transcript};

#[derive(Debug, Default, Serialize)]
pub(super) struct InspectionCoverage {
    pub gaps: BTreeMap<String, u64>,
    pub unknown_fields: BTreeSet<String>,
    pub inherited_runtime_turns_excluded: u64,
    pub source_copies_deduplicated: u64,
    pub source_conflicts: u64,
    pub project_ownership_ambiguous_sources: u64,
    pub legacy_session_projections: u64,
    pub unlinked_runtime_threads: u64,
    pub inspection_cap_reached: bool,
    pub retained_bytes: usize,
    pub retention_limit_bytes: usize,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skipped_after_cap: BTreeMap<String, u64>,
}

impl InspectionCoverage {
    pub(super) fn gap(&mut self, kind: &str) {
        let count = self.gaps.entry(kind.to_string()).or_default();
        *count = count.saturating_add(1);
    }

    pub(super) fn skip_after_cap(&mut self, stage: &str) {
        let count = self.skipped_after_cap.entry(stage.to_string()).or_default();
        *count = count.saturating_add(1);
    }
}

#[derive(Debug, Default, Serialize)]
pub(super) struct MoneyUsage {
    pub identified_sources: u64,
    pub reported_usage_sources: u64,
    pub incomplete_usage_sources: u64,
    pub missing_usage_sources: u64,
    pub not_dispatched_sources: u64,
    pub rejected_sources: u64,
    pub zero_usage_presence_ambiguous_sources: u64,
    pub observed_physical_attempts: u64,
    pub omitted_physical_attempt_rows: u64,
    pub input_tokens_known: u64,
    pub output_tokens_known: u64,
    pub cache_read_tokens_known: Option<u64>,
    pub cache_miss_tokens_known: Option<u64>,
    pub cache_write_tokens_known: Option<u64>,
    pub cache_read_coverage_sources: u64,
    pub inconsistent_cache_partition_sources: u64,
    pub cache_input_partition_known: u64,
    pub reasoning_tokens_known: Option<u64>,
    pub reasoning_coverage_sources: u64,
    pub reasoning_replay_tokens_known: Option<u64>,
    pub reasoning_replay_coverage_sources: u64,
    pub known_subtotal_usd: f64,
    pub known_subtotal_cny: f64,
    pub usd_price_unknown_sources: u64,
    pub cny_price_unknown_sources: u64,
    pub quote_unavailable_sources: u64,
    pub cache_hit_percent_of_reported_subset: Option<f64>,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct SessionOverview {
    pub saved_documents: u64,
    pub messages_in_saved_documents: u64,
    pub runtime_threads: u64,
    pub runtime_turns: u64,
    pub runtime_message_items: u64,
    pub average_saved_session_tokens: Option<f64>,
    pub median_saved_session_tokens: Option<f64>,
    pub unique_conversations: Option<u64>,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct LegacyDisplay {
    pub document: String,
    pub workspace: String,
    pub known_session_and_agent_usd: f64,
    pub known_session_and_agent_cny: f64,
    pub global_charge_identity_unproved: bool,
    pub recorded_session_coverage: bool,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct ToolReport {
    pub identified_executions: u64,
    pub successful_executions: u64,
    pub failed_executions: u64,
    pub unknown_outcomes: u64,
    pub retained_text_token_estimate_known: Option<u64>,
    pub retained_text_samples: u64,
    pub original_output_bytes_known: Option<u64>,
    pub truncated_samples: u64,
    pub spooled_samples: u64,
    pub output_shape_unknown_executions: u64,
    pub failure_categories: BTreeMap<String, u64>,
    pub most_frequent_exact_failure_count: Option<u64>,
    pub exact_error_signature_retry_samples: u64,
    pub exact_error_signature_recoveries: u64,
    pub exact_error_signature_recovery_rate: Option<f64>,
    pub failure_rate_percent: Option<f64>,
    pub truncated_known_samples: u64,
    pub truncated_share_percent: Option<f64>,
    pub spooled_known_samples: u64,
    pub spooled_share_percent: Option<f64>,
    pub top_failure_category: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct CompactionReport {
    pub completed_items: u64,
    pub before_messages_known: Option<u64>,
    pub after_messages_known: Option<u64>,
    pub summarizer_input_tokens_known: Option<u64>,
    pub summarizer_output_tokens_known: Option<u64>,
    pub attributable_cost_usd: Option<f64>,
    pub attributable_cost_cny: Option<f64>,
    pub history_tokens_dropped: Option<u64>,
    pub triggers: BTreeMap<String, u64>,
    pub trigger_samples: u64,
    pub summarizer_usage_samples: u64,
    pub history_tokens_dropped_samples: u64,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct RoleReport {
    pub recorded_tasks: u64,
    pub usage_report_samples: Option<u64>,
    pub input_tokens_known: Option<u64>,
    pub output_tokens_known: Option<u64>,
    pub task_states: BTreeMap<String, u64>,
    pub failure_sources: BTreeMap<String, u64>,
    pub known_cost_usd: Option<f64>,
    pub known_cost_cny: Option<f64>,
    pub recovery_rate: Option<f64>,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct StatsReport {
    pub since: Option<DateTime<Utc>>,
    pub project: Option<String>,
    pub workspace_ids: BTreeSet<String>,
    pub overview: SessionOverview,
    pub accounting: Option<MoneyUsage>,
    pub models: BTreeMap<String, MoneyUsage>,
    pub legacy_display_subtotals_not_added_to_accounting: Vec<LegacyDisplay>,
    pub latest_prepared_request_components: Option<RequestComponents>,
    pub tools: BTreeMap<String, ToolReport>,
    pub unattributed_tool_receipts: u64,
    pub compaction: CompactionReport,
    pub roles: BTreeMap<String, RoleReport>,
    pub conflicting_source_views_not_added_to_accounting: Vec<Value>,
    pub coverage: InspectionCoverage,
    pub historical_coverage_complete: bool,
    pub accounting_basis: &'static str,
    pub project_filter_basis: &'static str,
    pub legacy_receipt_projections_included: bool,
}

#[derive(Serialize)]
struct SourceEntry {
    contribution: UsageSourceContribution,
    conflict: bool,
}

#[derive(Clone, Serialize)]
struct ThreadScope {
    workspace: PathBuf,
}

#[derive(Clone, Serialize)]
struct TurnScope {
    workspace: Option<PathBuf>,
    inherited: bool,
}

#[derive(Default, Serialize)]
struct ToolObservation {
    call_signature: Option<String>,
    name: String,
    outcome: Option<bool>,
    history_estimate: Option<u64>,
    original_bytes: Option<u64>,
    truncated: Option<bool>,
    spooled: Option<bool>,
    category: Option<String>,
    identity_conflicted: bool,
    outcome_conflicted: bool,
    history_conflicted: bool,
}

#[derive(Default)]
struct CompactionCost {
    usd_sum: f64,
    usd_known: u64,
    usd_unknown: u64,
    cny_sum: f64,
    cny_known: u64,
    cny_unknown: u64,
}

impl CompactionCost {
    fn record(&mut self, usd: Option<f64>, cny: Option<f64>) -> Result<()> {
        match usd {
            Some(value) => {
                money_sum(&mut self.usd_sum, value)?;
                checked_sum(&mut self.usd_known, 1)?;
            }
            None => checked_sum(&mut self.usd_unknown, 1)?,
        }
        match cny {
            Some(value) => {
                money_sum(&mut self.cny_sum, value)?;
                checked_sum(&mut self.cny_known, 1)?;
            }
            None => checked_sum(&mut self.cny_unknown, 1)?,
        }
        Ok(())
    }
}

struct Collector<'a> {
    args: &'a MetricsArgs,
    report: StatsReport,
    sources: BTreeMap<String, BTreeMap<u64, SourceEntry>>,
    tools: BTreeMap<String, ToolObservation>,
    retries: BTreeMap<String, Option<String>>,
    failures: BTreeMap<String, Option<String>>,
    threads: BTreeMap<String, ThreadScope>,
    turns: BTreeMap<String, TurnScope>,
    workspaces: BTreeSet<PathBuf>,
    matched_session_ids: BTreeSet<String>,
    session_tokens: Vec<u64>,
    retained_bytes: usize,
    retention_limit: usize,
    fleet_replay_limit: usize,
    inspection_cap_reached: bool,
    compaction_items: BTreeSet<String>,
    compaction_details: BTreeSet<String>,
    compaction_identities: BTreeSet<String>,
    compaction_usage_identities: BTreeSet<String>,
    compaction_history_identities: BTreeSet<String>,
    compaction_triggers: BTreeMap<String, (u8, String)>,
    compaction_cost: CompactionCost,
    session_sources: BTreeMap<String, BTreeSet<String>>,
    session_roles: BTreeMap<String, String>,
}

fn path_id(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn scoped(root: &Path, id: &str) -> String {
    format!("{}:{id}", usage_source_fingerprint(&path_id(root)))
}

fn checked_sum(total: &mut u64, value: u64) -> Result<()> {
    *total = total
        .checked_add(value)
        .context("Stats token/count overflow; report refused")?;
    Ok(())
}

fn optional_sum(total: &mut Option<u64>, value: u64) -> Result<()> {
    let next = total
        .unwrap_or(0)
        .checked_add(value)
        .context("Stats optional count overflow; report refused")?;
    *total = Some(next);
    Ok(())
}

fn money_sum(total: &mut f64, value: f64) -> Result<()> {
    let next = *total + value;
    if !value.is_finite() || value < 0.0 || !next.is_finite() {
        bail!("Stats invalid/overflowed monetary subtotal; report refused");
    }
    *total = next;
    Ok(())
}

impl MoneyUsage {
    fn add(&mut self, contribution: &UsageSourceContribution) -> Result<()> {
        contribution.validate()?;
        let record = &contribution.record;
        let revision = record
            .settlement
            .as_ref()
            .context("Stats source has no native revision")?;
        checked_sum(&mut self.identified_sources, 1)?;
        checked_sum(
            &mut self.observed_physical_attempts,
            revision.physical_requests.len() as u64,
        )?;
        checked_sum(
            &mut self.omitted_physical_attempt_rows,
            revision.physical_requests_dropped,
        )?;
        let mut usage_known = match revision.coverage {
            ProviderUsageCoverage::Reported => {
                checked_sum(&mut self.reported_usage_sources, 1)?;
                true
            }
            ProviderUsageCoverage::Incomplete => {
                checked_sum(&mut self.incomplete_usage_sources, 1)?;
                true
            }
            ProviderUsageCoverage::Missing => {
                checked_sum(&mut self.missing_usage_sources, 1)?;
                false
            }
            ProviderUsageCoverage::NotDispatched => {
                checked_sum(&mut self.not_dispatched_sources, 1)?;
                false
            }
            ProviderUsageCoverage::Rejected => {
                checked_sum(&mut self.rejected_sources, 1)?;
                false
            }
        };
        let usage = &record.usage.usage;
        let zero_presence_ambiguous = usage_known
            && usage.input_tokens == 0
            && usage.output_tokens == 0
            && [
                usage.prompt_cache_hit_tokens,
                usage.prompt_cache_miss_tokens,
                usage.prompt_cache_write_tokens,
                usage.reasoning_tokens,
                usage.input_audio_tokens,
                usage.output_audio_tokens,
                usage.reasoning_replay_tokens,
            ]
            .into_iter()
            .flatten()
            .all(|tokens| tokens == 0)
            && usage
                .request_usages
                .iter()
                .all(|usage| usage.input_tokens == 0 && usage.output_tokens == 0);
        if zero_presence_ambiguous {
            checked_sum(&mut self.zero_usage_presence_ambiguous_sources, 1)?;
            usage_known = false;
        }
        let zero_money_unknown = zero_presence_ambiguous
            && record
                .usage
                .route
                .audit_frozen(&record.usage.usage)
                .unpriced_reason
                .is_none_or(|reason| reason.counts_toward_money_coverage());
        if usage_known {
            let usage = &record.usage.usage;
            checked_sum(&mut self.input_tokens_known, u64::from(usage.input_tokens))?;
            checked_sum(
                &mut self.output_tokens_known,
                u64::from(usage.output_tokens),
            )?;
            let classes = codewhale_engine::pricing::token_usage_for_pricing(usage);
            let cache_consistent =
                codewhale_engine::pricing::usage_cache_partition_is_consistent(usage);
            if !cache_consistent {
                checked_sum(&mut self.inconsistent_cache_partition_sources, 1)?;
            }
            if cache_consistent && usage.prompt_cache_hit_tokens.is_some() {
                optional_sum(&mut self.cache_read_tokens_known, classes.cache_read)?;
                checked_sum(&mut self.cache_read_coverage_sources, 1)?;
                checked_sum(
                    &mut self.cache_input_partition_known,
                    classes
                        .cache_read
                        .saturating_add(classes.input)
                        .saturating_add(classes.cache_write),
                )?;
            }
            if cache_consistent && let Some(miss) = usage.prompt_cache_miss_tokens {
                optional_sum(&mut self.cache_miss_tokens_known, u64::from(miss))?;
            }
            if cache_consistent && usage.prompt_cache_write_tokens.is_some() {
                optional_sum(&mut self.cache_write_tokens_known, classes.cache_write)?;
            }
            if let Some(reasoning) = usage.reasoning_tokens {
                optional_sum(&mut self.reasoning_tokens_known, u64::from(reasoning))?;
                checked_sum(&mut self.reasoning_coverage_sources, 1)?;
            }
            if let Some(replay) = usage.reasoning_replay_tokens {
                optional_sum(&mut self.reasoning_replay_tokens_known, u64::from(replay))?;
                checked_sum(&mut self.reasoning_replay_coverage_sources, 1)?;
            }
        }
        money_sum(&mut self.known_subtotal_usd, contribution.usd)?;
        money_sum(&mut self.known_subtotal_cny, contribution.cny)?;
        checked_sum(
            &mut self.usd_price_unknown_sources,
            u64::from(contribution.unpriced > 0 || zero_money_unknown),
        )?;
        checked_sum(
            &mut self.cny_price_unknown_sources,
            u64::from(contribution.cny_unpriced > 0 || zero_money_unknown),
        )?;
        if record.usage.route.provider_live_pricing.is_none() {
            checked_sum(&mut self.quote_unavailable_sources, 1)?;
        }
        self.cache_hit_percent_of_reported_subset =
            (self.cache_input_partition_known > 0).then(|| {
                100.0 * self.cache_read_tokens_known.unwrap_or(0) as f64
                    / self.cache_input_partition_known as f64
            });
        Ok(())
    }
}

impl<'a> Collector<'a> {
    fn new(args: &'a MetricsArgs) -> Self {
        let mut report = StatsReport {
            since: args.since,
            project: args.project.as_deref().map(path_id),
            historical_coverage_complete: false,
            accounting: args.project.is_none().then(MoneyUsage::default),
            accounting_basis: "identified persisted native source contributions; known estimates are subtotals, not invoice charges; receipt, transcript, Fleet and legacy display projections are not added again",
            project_filter_basis: "current saved/thread/workspace-ledger views; native money and model subtotals unavailable without captured original source workspace",
            legacy_receipt_projections_included: args.project.is_none(),
            ..StatsReport::default()
        };
        for field in [
            "complete historical coverage/retirement",
            "legacy source contributions and historical quotes",
            "explicit all-zero transport usage presence",
            "cache warm/cold classification and churn causes",
            "latest prepared-request component capture",
            "tool bytes actually replayed on each provider request",
            "exact repeated-error signature/recovery linkage",
            "compaction cost/history reduction without audit estimates",
            "Fleet role-to-native-money linkage without a saved worker session",
            "Fleet worker/run attempt lifecycle and recovery linkage",
        ] {
            report.coverage.unknown_fields.insert(field.to_string());
        }
        Self {
            args,
            report,
            sources: BTreeMap::new(),
            tools: BTreeMap::new(),
            retries: BTreeMap::new(),
            failures: BTreeMap::new(),
            threads: BTreeMap::new(),
            turns: BTreeMap::new(),
            workspaces: BTreeSet::new(),
            matched_session_ids: BTreeSet::new(),
            session_tokens: Vec::new(),
            retained_bytes: 0,
            retention_limit: SESSION_METADATA_READ_LIMIT,
            fleet_replay_limit: SESSION_METADATA_READ_LIMIT,
            inspection_cap_reached: false,
            compaction_items: BTreeSet::new(),
            compaction_details: BTreeSet::new(),
            compaction_identities: BTreeSet::new(),
            compaction_usage_identities: BTreeSet::new(),
            compaction_history_identities: BTreeSet::new(),
            compaction_triggers: BTreeMap::new(),
            compaction_cost: CompactionCost::default(),
            session_sources: BTreeMap::new(),
            session_roles: BTreeMap::new(),
        }
    }

    fn retained_size<T: Serialize>(value: &T) -> Result<usize> {
        serde_json::to_vec(value)?
            .len()
            .checked_add(128)
            .context("Stats retained size overflow")
    }

    fn admit_retained_bytes(&mut self, bytes: usize) -> bool {
        if self.inspection_cap_reached {
            return false;
        }
        let next = self.retained_bytes.checked_add(bytes);
        if next.is_none_or(|total| total > self.retention_limit) {
            self.inspection_cap_reached = true;
            self.report.coverage.inspection_cap_reached = true;
            self.report.coverage.gap("inspection_limit_reached");
            return false;
        }
        self.retained_bytes = next.unwrap_or(self.retention_limit);
        true
    }

    fn retain<T: Serialize>(&mut self, value: &T) -> Result<bool> {
        if self.inspection_cap_reached {
            return Ok(false);
        }
        let size = Self::retained_size(value)?;
        Ok(self.admit_retained_bytes(size))
    }

    fn in_window(&self, timestamp: DateTime<Utc>) -> bool {
        self.args.since.is_none_or(|cutoff| timestamp >= cutoff)
    }

    fn in_project(&self, workspace: Option<&Path>) -> bool {
        self.args.project.as_deref().is_none_or(|expected| {
            workspace.is_some_and(|workspace| path_id(workspace) == path_id(expected))
        })
    }

    fn remember_workspace(&mut self, workspace: &Path) -> Result<()> {
        if !self.workspaces.contains(workspace) {
            if !self.retain(&(workspace, path_id(workspace)))? {
                return Ok(());
            }
            self.workspaces.insert(workspace.to_path_buf());
            self.report.workspace_ids.insert(path_id(workspace));
        }
        Ok(())
    }

    fn source(&mut self, contribution: UsageSourceContribution) -> Result<Option<String>> {
        if self.inspection_cap_reached {
            return Ok(None);
        }
        if contribution.validate().is_err() {
            self.report.coverage.gap("invalid_source_contribution");
            return Ok(None);
        }
        let record = &contribution.record;
        let Some(revision) = record.settlement.as_ref() else {
            self.report.coverage.gap("legacy_unidentified_source");
            return Ok(None);
        };
        if !self.in_window(record.usage.route.dispatched_at) {
            return Ok(None);
        }
        if self.args.project.is_some() {
            checked_sum(
                &mut self.report.coverage.project_ownership_ambiguous_sources,
                1,
            )?;
            return Ok(None);
        }
        let key = format!(
            "{}:{}",
            usage_source_fingerprint(&record.source_id),
            revision.lineage()
        );
        let revision = revision.revision();
        if let Some(old) = self
            .sources
            .get_mut(&key)
            .and_then(|versions| versions.get_mut(&revision))
        {
            checked_sum(&mut self.report.coverage.source_copies_deduplicated, 1)?;
            if old.contribution.record != contribution.record {
                old.conflict = true;
            }
        } else {
            let entry = SourceEntry {
                contribution,
                conflict: false,
            };
            if !self.retain(&entry)? {
                return Ok(None);
            }
            self.sources
                .entry(key.clone())
                .or_default()
                .insert(revision, entry);
        }
        Ok(Some(key))
    }

    fn session(&mut self, root: &Path, metadata: SessionMetadata) -> Result<bool> {
        if self.inspection_cap_reached
            || !self.in_project(Some(&metadata.workspace))
            || !self.in_window(metadata.updated_at)
        {
            return Ok(false);
        }
        let display = LegacyDisplay {
            document: usage_source_fingerprint(&scoped(root, &metadata.id)),
            workspace: path_id(&metadata.workspace),
            known_session_and_agent_usd: metadata.cost.session_cost_usd
                + metadata.cost.subagent_cost_usd,
            known_session_and_agent_cny: metadata.cost.session_cost_cny
                + metadata.cost.subagent_cost_cny,
            global_charge_identity_unproved: true,
            recorded_session_coverage: metadata.cost.coverage_recorded,
        };
        let display_valid = display.known_session_and_agent_usd.is_finite()
            && display.known_session_and_agent_cny.is_finite()
            && display.known_session_and_agent_usd >= 0.0
            && display.known_session_and_agent_cny >= 0.0;
        let new_workspace = !self.workspaces.contains(&metadata.workspace);
        let mut required_bytes = Self::retained_size(&metadata.total_tokens)?;
        if new_workspace {
            required_bytes = required_bytes
                .checked_add(Self::retained_size(&(
                    &metadata.workspace,
                    &display.workspace,
                ))?)
                .context("Stats retained size overflow")?;
        }
        if display_valid {
            required_bytes = required_bytes
                .checked_add(Self::retained_size(&display)?)
                .context("Stats retained size overflow")?;
        }
        if !self.admit_retained_bytes(required_bytes) {
            return Ok(false);
        }
        if new_workspace {
            self.workspaces.insert(metadata.workspace.clone());
            self.report.workspace_ids.insert(display.workspace.clone());
        }
        self.matched_session_ids.insert(metadata.id.clone());
        checked_sum(&mut self.report.overview.saved_documents, 1)?;
        checked_sum(
            &mut self.report.overview.messages_in_saved_documents,
            metadata.message_count as u64,
        )?;
        self.session_tokens.push(metadata.total_tokens);
        if !display_valid {
            self.report.coverage.gap("invalid_legacy_display_subtotal");
        } else {
            self.report
                .legacy_display_subtotals_not_added_to_accounting
                .push(display);
        }
        if !metadata.cost.coverage_recorded {
            checked_sum(&mut self.report.coverage.legacy_session_projections, 1)?;
        }
        if !metadata.cost.unpriced_reasons.is_empty() {
            self.report.coverage.gap("session_usage_coverage_gap");
        }
        if let Some(receipt) = metadata.cost.latest_prepared_request {
            self.prepared(RequestComponents::Estimated(receipt));
        }
        for contribution in metadata.cost.accounted_usage_sources.into_values() {
            if self.inspection_cap_reached {
                break;
            }
            if let Some(key) = self.source(contribution)?
                && self.retain(&(&metadata.id, &key))?
            {
                self.session_sources
                    .entry(metadata.id.clone())
                    .or_default()
                    .insert(key);
            }
        }
        Ok(true)
    }

    fn runtime(&mut self, root: &Path, record: RuntimeDiagnosticRecord) -> Result<()> {
        if self.inspection_cap_reached {
            return Ok(());
        }
        match record {
            RuntimeDiagnosticRecord::Thread(thread) => self.thread(root, *thread),
            RuntimeDiagnosticRecord::Turn(turn) => self.turn(root, *turn),
            RuntimeDiagnosticRecord::Item(item) => self.item(root, *item),
            RuntimeDiagnosticRecord::Event(event) => self.event(root, *event),
        }
    }

    fn thread(&mut self, root: &Path, thread: ThreadRecord) -> Result<()> {
        if self.inspection_cap_reached
            || !self.in_project(Some(&thread.workspace))
            || !self.in_window(thread.updated_at)
        {
            return Ok(());
        }
        let row = ThreadScope {
            workspace: thread.workspace,
        };
        let new_workspace = !self.workspaces.contains(&row.workspace);
        let workspace_id = new_workspace.then(|| path_id(&row.workspace));
        let mut required_bytes = Self::retained_size(&row)?;
        if let Some(workspace_id) = workspace_id.as_ref() {
            required_bytes = required_bytes
                .checked_add(Self::retained_size(&(&row.workspace, workspace_id))?)
                .context("Stats retained size overflow")?;
        }
        if !self.admit_retained_bytes(required_bytes) {
            return Ok(());
        }
        if let Some(workspace_id) = workspace_id {
            self.workspaces.insert(row.workspace.clone());
            self.report.workspace_ids.insert(workspace_id);
        }
        self.threads.insert(scoped(root, &thread.id), row);
        checked_sum(&mut self.report.overview.runtime_threads, 1)?;
        if thread.session_id.is_none() {
            checked_sum(&mut self.report.coverage.unlinked_runtime_threads, 1)?;
        }
        Ok(())
    }

    fn tool(&mut self, execution: Option<&str>, row: ToolObservation) -> Result<()> {
        if self.inspection_cap_reached {
            return Ok(());
        }
        let Some(execution) = execution.filter(|execution| !execution.is_empty()) else {
            checked_sum(&mut self.report.unattributed_tool_receipts, 1)?;
            return Ok(());
        };
        let key = usage_source_fingerprint(execution);
        if let Some(signature) = &row.call_signature
            && self
                .tools
                .get(&key)
                .is_some_and(|old| old.call_signature.is_none())
            && !self.retain(signature)?
        {
            return Ok(());
        }
        if let Some(old) = self.tools.get_mut(&key) {
            if let Some(signature) = row.call_signature {
                if old
                    .call_signature
                    .as_ref()
                    .is_some_and(|previous| previous != &signature)
                {
                    old.identity_conflicted = true;
                    self.report.coverage.gap("tool_execution_identity_conflict");
                } else {
                    old.call_signature = Some(signature);
                }
            }
            if old.name == "unknown" && row.name != "unknown" {
                old.name = row.name.clone();
            } else if row.name != "unknown" && old.name != row.name {
                old.identity_conflicted = true;
                self.report.coverage.gap("tool_execution_identity_conflict");
            }
            if old.outcome.is_some() && row.outcome.is_some() && old.outcome != row.outcome {
                old.outcome_conflicted = true;
                self.report.coverage.gap("tool_execution_outcome_conflict");
            } else if row.outcome.is_some() {
                old.outcome = row.outcome;
            }
            if row.history_estimate.is_some() {
                if old.history_estimate.is_some() && old.history_estimate != row.history_estimate {
                    old.history_conflicted = true;
                    self.report.coverage.gap("tool_retained_projection_differs");
                } else {
                    old.history_estimate = row.history_estimate;
                }
            }
            old.original_bytes = old.original_bytes.or(row.original_bytes);
            old.truncated = old.truncated.or(row.truncated);
            old.spooled = old.spooled.or(row.spooled);
            old.category = old.category.take().or(row.category);
        } else {
            if !self.retain(&row)? {
                return Ok(());
            }
            self.tools.insert(key, row);
        }
        Ok(())
    }

    fn item(&mut self, root: &Path, item: TurnItemRecord) -> Result<()> {
        if self.inspection_cap_reached {
            return Ok(());
        }
        let Some(scope) = self.turns.get(&scoped(root, &item.turn_id)) else {
            if self.args.project.is_none() && self.args.since.is_none() {
                self.report.coverage.gap("runtime_item_turn_unavailable");
            }
            return Ok(());
        };
        if scope.inherited || !self.in_project(scope.workspace.as_deref()) {
            return Ok(());
        }
        let timestamp = item.started_at.or(item.ended_at);
        if self.args.since.is_some() && timestamp.is_none() {
            self.report
                .coverage
                .gap("runtime_item_timestamp_unavailable");
            return Ok(());
        }
        if timestamp.is_some_and(|time| !self.in_window(time)) {
            return Ok(());
        }
        if matches!(
            item.kind,
            TurnItemKind::UserMessage | TurnItemKind::AgentMessage
        ) {
            checked_sum(&mut self.report.overview.runtime_message_items, 1)?;
            return Ok(());
        }
        if item.kind == TurnItemKind::ContextCompaction {
            if item.status == TurnItemLifecycleStatus::Completed {
                let key = scoped(root, &item.id);
                if !self.compaction_items.contains(&key) {
                    if !self.retain(&key)? {
                        return Ok(());
                    }
                    self.compaction_items.insert(key);
                    checked_sum(&mut self.report.compaction.completed_items, 1)?;
                }
            }
            return Ok(());
        }
        if !matches!(
            item.kind,
            TurnItemKind::ToolCall | TurnItemKind::FileChange | TurnItemKind::CommandExecution
        ) {
            return Ok(());
        }
        let metadata = item.metadata.as_ref();
        let field = |name| metadata.and_then(|metadata| metadata.get(name));
        let result = field("tool_result_for").is_some();
        let outcome = item
            .recorded_tool_error()
            .map(|error| !error)
            .or_else(|| (item.status == TurnItemLifecycleStatus::Failed).then_some(false));
        let detail = item.detail.as_deref();
        let row = ToolObservation {
            name: label(
                field("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown"),
            ),
            outcome,
            history_estimate: result.then(|| detail.map(history_tokens)).flatten(),
            original_bytes: field("original_byte_count").and_then(Value::as_u64),
            truncated: field("truncated").and_then(Value::as_bool),
            spooled: field("spooled").and_then(Value::as_bool).or_else(|| {
                field("spillover_path")
                    .and_then(Value::as_str)
                    .map(|_| true)
            }),
            category: (outcome == Some(false))
                .then(|| detail.and_then(failure_category))
                .flatten(),
            ..ToolObservation::default()
        };
        self.tool(field("execution_id").and_then(Value::as_str), row)
    }

    fn event(&mut self, root: &Path, event: RuntimeEventRecord) -> Result<()> {
        if self.inspection_cap_reached
            || !matches!(
                event.event.as_str(),
                "item.completed" | "model.tools.snapshot"
            )
        {
            return Ok(());
        }
        let Some(turn) = event
            .turn_id
            .as_ref()
            .and_then(|id| self.turns.get(&scoped(root, id)))
        else {
            return Ok(());
        };
        if turn.inherited
            || !self.in_project(turn.workspace.as_deref())
            || !self.in_window(event.timestamp)
        {
            return Ok(());
        }
        if event.event == "model.tools.snapshot" {
            self.prepared_event(event);
            return Ok(());
        }
        if event.payload.pointer("/item/kind").and_then(Value::as_str) != Some("context_compaction")
        {
            return Ok(());
        }
        let Some(id) = event.item_id.as_deref() else {
            self.report.coverage.gap("compaction_identity_unavailable");
            return Ok(());
        };
        let key = scoped(root, id);
        if self.compaction_details.contains(&key) {
            return Ok(());
        }
        if !self.retain(&key)? {
            return Ok(());
        }
        let identity = event
            .payload
            .pointer("/item/metadata/compaction_id")
            .and_then(Value::as_str)
            .map(|cid| format!("{}:{cid}", event.thread_id));
        if let Some(auto) = event.payload.get("auto").and_then(Value::as_bool)
            && !self.record_compaction_trigger(
                identity.as_deref(),
                if auto { "auto" } else { "manual" },
                0,
            )?
        {
            return Ok(());
        }
        self.compaction_details.insert(key.clone());
        if let Some(identity) = identity {
            self.compaction_identities.insert(identity);
        }
        if self.compaction_items.insert(key) {
            checked_sum(&mut self.report.compaction.completed_items, 1)?;
        }
        if let Some(before) = event.payload.get("messages_before").and_then(Value::as_u64) {
            optional_sum(&mut self.report.compaction.before_messages_known, before)?;
        }
        if let Some(after) = event.payload.get("messages_after").and_then(Value::as_u64) {
            optional_sum(&mut self.report.compaction.after_messages_known, after)?;
        }
        Ok(())
    }

    fn record_compaction_trigger(
        &mut self,
        identity: Option<&str>,
        trigger: &str,
        priority: u8,
    ) -> Result<bool> {
        let trigger = label(trigger);
        let Some(identity) = identity else {
            checked_sum(
                self.report.compaction.triggers.entry(trigger).or_default(),
                1,
            )?;
            checked_sum(&mut self.report.compaction.trigger_samples, 1)?;
            return Ok(true);
        };
        let existing = self.compaction_triggers.get(identity).cloned();
        if let Some((existing_priority, existing_trigger)) = existing
            && (existing_trigger == trigger || existing_priority >= priority)
        {
            return Ok(true);
        }
        if !self.retain(&(identity, &trigger))? {
            return Ok(false);
        }
        self.compaction_triggers
            .insert(identity.to_string(), (priority, trigger));
        Ok(true)
    }

    fn audit_compaction(&mut self, value: &Value) -> Result<()> {
        if self.inspection_cap_reached {
            return Ok(());
        }
        let event = value.get("event").and_then(Value::as_str).unwrap_or("");
        if !matches!(event, "compaction.completed" | "context.compaction") {
            return Ok(());
        }
        let ts = super::parse_ts_field(value, "ts");
        if self.args.since.is_some() && ts.is_none() {
            self.report
                .coverage
                .gap("audit_compaction_timestamp_unavailable");
            return Ok(());
        }
        if ts.is_some_and(|t| !self.in_window(t)) {
            return Ok(());
        }
        if self.args.project.is_some() {
            let session_id = value.pointer("/details/session_id").and_then(Value::as_str);
            if session_id.is_none_or(|id| !self.matched_session_ids.contains(id)) {
                return Ok(());
            }
        }
        let identity = super::compaction_receipt_identity(value, false);
        if let Some(trigger) = value
            .pointer("/details/trigger")
            .and_then(Value::as_str)
            .filter(|trigger| !trigger.is_empty())
            && !self.record_compaction_trigger(identity.as_deref(), trigger, 1)?
        {
            return Ok(());
        }
        let is_new_completion = match identity.as_ref() {
            Some(id) => !self.compaction_identities.contains(id),
            None => true,
        };
        if is_new_completion {
            if let Some(id) = identity.as_ref() {
                if !self.retain(id)? {
                    return Ok(());
                }
                self.compaction_identities.insert(id.clone());
            }
            checked_sum(&mut self.report.compaction.completed_items, 1)?;
            if let Some(before) = value
                .pointer("/details/messages_before")
                .and_then(Value::as_u64)
            {
                optional_sum(&mut self.report.compaction.before_messages_known, before)?;
            }
            if let Some(after) = value
                .pointer("/details/messages_after")
                .and_then(Value::as_u64)
            {
                optional_sum(&mut self.report.compaction.after_messages_known, after)?;
            }
        }
        let is_new_history = match identity.as_ref() {
            Some(id) => !self.compaction_history_identities.contains(id),
            None => true,
        };
        if is_new_history
            && let (Some(before), Some(after)) = (
                value
                    .pointer("/details/estimated_tokens_before")
                    .and_then(Value::as_u64),
                value
                    .pointer("/details/estimated_tokens_after")
                    .and_then(Value::as_u64),
            )
            && before >= after
        {
            if let Some(id) = identity.as_ref() {
                if !self.retain(id)? {
                    return Ok(());
                }
                self.compaction_history_identities.insert(id.clone());
            }
            optional_sum(
                &mut self.report.compaction.history_tokens_dropped,
                before - after,
            )?;
            checked_sum(
                &mut self.report.compaction.history_tokens_dropped_samples,
                1,
            )?;
        }
        let is_new_usage = match identity.as_ref() {
            Some(id) => !self.compaction_usage_identities.contains(id),
            None => true,
        };
        if is_new_usage
            && let (Some(input), Some(output)) = (
                value
                    .pointer("/details/summarizer_usage/input_tokens")
                    .and_then(Value::as_u64),
                value
                    .pointer("/details/summarizer_usage/output_tokens")
                    .and_then(Value::as_u64),
            )
            && (input > 0
                || output > 0
                || value.pointer("/details/path").and_then(Value::as_str) == Some("summary"))
        {
            if let Some(id) = identity.as_ref() {
                if !self.retain(id)? {
                    return Ok(());
                }
                self.compaction_usage_identities.insert(id.clone());
            }
            optional_sum(
                &mut self.report.compaction.summarizer_input_tokens_known,
                input,
            )?;
            optional_sum(
                &mut self.report.compaction.summarizer_output_tokens_known,
                output,
            )?;
            checked_sum(&mut self.report.compaction.summarizer_usage_samples, 1)?;
            let usd = value
                .pointer("/details/summarizer_cost_usd")
                .and_then(Value::as_f64)
                .filter(|cost| cost.is_finite() && *cost >= 0.0);
            let cny = value
                .pointer("/details/summarizer_cost_cny")
                .and_then(Value::as_f64)
                .filter(|cost| cost.is_finite() && *cost >= 0.0);
            self.compaction_cost.record(usd, cny)?;
        }
        Ok(())
    }

    fn session_tools(&mut self, value: &Value, workspace: &Path) -> Result<()> {
        use codewhale_runtime::session_tree::{SessionEntryKind, SessionJournal};
        if self.inspection_cap_reached || !self.in_project(Some(workspace)) {
            return Ok(());
        }
        let mut transcript = Transcript::default();
        if let Some(journal) = value.get("journal").filter(|journal| !journal.is_null()) {
            let journal: SessionJournal = match serde_json::from_value(journal.clone()) {
                Ok(journal) => journal,
                Err(_) => {
                    self.report.coverage.gap("session_tool_journal_unreadable");
                    return Ok(());
                }
            };
            if journal.validate().is_err() {
                self.report.coverage.gap("session_tool_journal_invalid");
                return Ok(());
            }
            for entry in journal.root_to_leaf() {
                if self.inspection_cap_reached {
                    break;
                }
                if let SessionEntryKind::Message { message } = entry.kind.as_ref() {
                    self.session_message_tools(
                        &serde_json::to_value(message)?,
                        Some(entry.created_at),
                        &mut transcript,
                    )?;
                }
            }
            return Ok(());
        }
        if let Some(messages) = value.get("messages").and_then(Value::as_array) {
            for message in messages {
                if self.inspection_cap_reached {
                    break;
                }
                self.session_message_tools(message, None, &mut transcript)?;
            }
        }
        Ok(())
    }

    fn session_message_tools(
        &mut self,
        message: &Value,
        timestamp: Option<DateTime<Utc>>,
        transcript: &mut Transcript,
    ) -> Result<()> {
        if self.inspection_cap_reached {
            return Ok(());
        }
        let include = match timestamp {
            Some(timestamp) => self.in_window(timestamp),
            None if self.args.since.is_some() => {
                self.report
                    .coverage
                    .gap("legacy_tool_timestamp_unavailable");
                false
            }
            None => true,
        };
        transcript.boundary(message);
        for block in message
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if self.inspection_cap_reached {
                break;
            }
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    if let Some(execution) = block.get("execution_id").and_then(Value::as_str) {
                        let name = label(
                            block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown"),
                        );
                        if include {
                            self.tool(
                                Some(execution),
                                ToolObservation {
                                    name: name.clone(),
                                    call_signature: transcript.call(execution, block)?,
                                    ..Default::default()
                                },
                            )?;
                            if self.inspection_cap_reached {
                                break;
                            }
                        }
                        transcript.names.insert(execution.to_string(), name);
                    } else if include {
                        transcript.call("", block)?;
                        checked_sum(&mut self.report.unattributed_tool_receipts, 1)?;
                    }
                }
                Some("tool_result") if include => {
                    let execution = block.get("execution_id").and_then(Value::as_str);
                    let name = execution
                        .and_then(|id| transcript.names.get(id))
                        .cloned()
                        .unwrap_or_else(|| "unknown".to_string());
                    let content = block.get("content").and_then(Value::as_str);
                    let outcome = block
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .map(|error| !error);
                    if let Some(id) = execution {
                        transcript.result(self, id, outcome, content)?;
                    }
                    self.tool(
                        execution,
                        ToolObservation {
                            name,
                            outcome,
                            history_estimate: content.map(history_tokens),
                            category: (outcome == Some(false))
                                .then(|| content.and_then(failure_category))
                                .flatten(),
                            ..Default::default()
                        },
                    )?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn fleet(&mut self, workspace: &Path) -> Result<()> {
        use codewhale_engine::fleet::ledger::{FleetLedger, FleetLedgerState, apply_record};
        if self.inspection_cap_reached || !self.in_project(Some(workspace)) {
            return Ok(());
        }
        let mut state = FleetLedgerState::default();
        let mut replay_bytes = 0usize;
        let mut replay_cap_hit = false;
        let replay_limit = self.fleet_replay_limit;
        let result = FleetLedger::visit_diagnostic_records(workspace, |record| {
            let record = match record {
                Ok(record) => record,
                Err(error) => {
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|io_err| io_err.kind() == std::io::ErrorKind::FileTooLarge)
                    {
                        replay_cap_hit = true;
                    }
                    return Err(error);
                }
            };
            let record_bytes = serde_json::to_vec(&record)?.len();
            match replay_bytes.checked_add(record_bytes) {
                Some(total) if total <= replay_limit => {
                    replay_bytes = total;
                }
                _ => {
                    replay_cap_hit = true;
                    bail!("Stats Fleet replay exceeds the bounded inspection limit");
                }
            }
            apply_record(&mut state, record);
            Ok(())
        });
        if replay_cap_hit {
            self.report.coverage.inspection_cap_reached = true;
            self.report
                .coverage
                .gap("fleet_replay_inspection_limit_reached");
            self.report.coverage.skip_after_cap("fleet_workspaces");
        } else if result.is_err() {
            self.report
                .coverage
                .gap("fleet_replay_unavailable_or_inspection_limit");
            return Ok(());
        }
        for task in state.tasks.values() {
            let timestamp = chrono::DateTime::parse_from_rfc3339(&task.entry.enqueued_at)
                .ok()
                .map(|time| time.with_timezone(&Utc));
            if self.args.since.is_some() && timestamp.is_none() {
                self.report.coverage.gap("fleet_task_timestamp_unavailable");
                continue;
            }
            if timestamp.is_some_and(|time| !self.in_window(time)) {
                continue;
            }
            let run = state.runs.get(&task.entry.run_id.0);
            let role = run
                .and_then(|run| {
                    run.task_specs
                        .iter()
                        .find(|spec| spec.id == task.entry.task_id)
                })
                .and_then(|spec| spec.worker.as_ref())
                .and_then(|worker| worker.role.as_deref());
            let name = label(role.unwrap_or("unknown-role"));
            if role.is_none() {
                self.report.coverage.gap("fleet_task_role_unavailable");
            }
            let status = serde_json::to_value(task.status)?
                .as_str()
                .unwrap_or("unknown")
                .to_string();
            let receipt = state.receipts.values().find(|receipt| {
                receipt.run_id == task.entry.run_id && receipt.task_id == task.entry.task_id
            });
            let failure = receipt
                .and_then(|receipt| receipt.failure_kind.as_ref())
                .map(serde_json::to_value)
                .transpose()?;
            let failure = failure.as_ref().and_then(Value::as_str).map(label);
            if !self.report.roles.contains_key(&name) && !self.retain(&name)? {
                if !replay_cap_hit {
                    self.report.coverage.skip_after_cap("fleet_workspaces");
                }
                break;
            }
            if let Some(session) = receipt.and_then(|receipt| receipt.saved_session_id.as_ref()) {
                if !self.matched_session_ids.contains(session) {
                    self.report
                        .coverage
                        .gap("fleet_saved_session_not_collected");
                }
                if self.session_roles.contains_key(session) {
                    self.report.coverage.gap("fleet_saved_session_shared");
                } else {
                    if !self.retain(&(session, &name))? {
                        if !replay_cap_hit {
                            self.report.coverage.skip_after_cap("fleet_workspaces");
                        }
                        break;
                    }
                    self.session_roles.insert(session.clone(), name.clone());
                }
            } else {
                self.report
                    .coverage
                    .gap("fleet_task_without_linked_saved_session");
            }
            let report = self.report.roles.entry(name).or_default();
            checked_sum(&mut report.recorded_tasks, 1)?;
            checked_sum(report.task_states.entry(status).or_default(), 1)?;
            if let Some(failure) = failure {
                checked_sum(report.failure_sources.entry(failure).or_default(), 1)?;
            }
        }
        Ok(())
    }

    fn turn(&mut self, root: &Path, turn: TurnRecord) -> Result<()> {
        if self.inspection_cap_reached {
            return Ok(());
        }
        let workspace = self
            .threads
            .get(&scoped(root, &turn.thread_id))
            .map(|scope| scope.workspace.clone());
        if (self.args.project.is_some() || self.args.since.is_some()) && workspace.is_none() {
            return Ok(());
        }
        if self.args.project.is_some() && !self.in_project(workspace.as_deref()) {
            return Ok(());
        }
        let turn_in_window = self.in_window(turn.created_at)
            || turn.started_at.is_some_and(|time| self.in_window(time))
            || turn.ended_at.is_some_and(|time| self.in_window(time))
            || turn
                .effective_dispatched_at
                .is_some_and(|time| self.in_window(time));
        if !turn_in_window {
            return Ok(());
        }
        let inherited = turn
            .source_usage_origin_turn_id
            .as_deref()
            .is_some_and(|original| original != turn.id);
        let row = TurnScope {
            workspace: workspace.clone(),
            inherited,
        };
        if !self.retain(&row)? {
            return Ok(());
        }
        self.turns.insert(scoped(root, &turn.id), row);
        if codewhale_engine::runtime_threads::runtime_usage_partition_parent(&turn).is_none()
            && self.in_project(workspace.as_deref())
        {
            checked_sum(&mut self.report.overview.runtime_turns, 1)?;
        }
        if inherited {
            if codewhale_engine::runtime_threads::runtime_usage_partition_parent(&turn).is_none() {
                checked_sum(
                    &mut self.report.coverage.inherited_runtime_turns_excluded,
                    1,
                )?;
            }
            return Ok(());
        }
        if !turn.source_accounting || turn.routed_usage_dropped_records > 0 {
            self.report.coverage.gap("runtime_usage_coverage_gap");
        }
        for (key, record) in turn.source_usage_records {
            if self.inspection_cap_reached {
                break;
            }
            if key != usage_source_fingerprint(&record.source_id) {
                self.report.coverage.gap("runtime_source_key_mismatch");
                continue;
            }
            self.source(UsageSourceContribution::for_record(&record))?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<StatsReport> {
        let triggers = std::mem::take(&mut self.compaction_triggers);
        for (_, trigger) in triggers.into_values() {
            checked_sum(
                self.report.compaction.triggers.entry(trigger).or_default(),
                1,
            )?;
            checked_sum(&mut self.report.compaction.trigger_samples, 1)?;
        }
        if self.args.project.is_none() {
            self.report.compaction.attributable_cost_usd = (self.compaction_cost.usd_known > 0
                && self.compaction_cost.usd_unknown == 0)
                .then_some(self.compaction_cost.usd_sum);
            self.report.compaction.attributable_cost_cny = (self.compaction_cost.cny_known > 0
                && self.compaction_cost.cny_unknown == 0)
                .then_some(self.compaction_cost.cny_sum);
        }
        let mut selected_sources = BTreeMap::new();
        for (source, versions) in &self.sources {
            let mut selected: Option<&SourceEntry> = None;
            let mut conflict = false;
            for entry in versions.values() {
                conflict |= entry.conflict;
                if let Some(previous) = selected {
                    let prev_rec = &previous.contribution.record;
                    let curr_rec = &entry.contribution.record;
                    let prior_rev = prev_rec
                        .settlement
                        .as_ref()
                        .map(|r| (r.lineage(), r.owner, r.revision()));
                    let curr_rev = curr_rec
                        .settlement
                        .as_ref()
                        .map(|r| (r.lineage(), r.owner, r.revision()));
                    let valid_advance = match (prior_rev, curr_rev) {
                        (Some((pl, po, pr)), Some((cl, co, cr))) => {
                            prev_rec.usage.route == curr_rec.usage.route
                                && pl == cl
                                && po == co
                                && pr.checked_add(1) == Some(cr)
                        }
                        _ => false,
                    };
                    conflict |= !valid_advance;
                }
                selected = Some(entry);
            }
            if conflict {
                checked_sum(&mut self.report.coverage.source_conflicts, 1)?;
                for (revision, entry) in versions {
                    self.report.conflicting_source_views_not_added_to_accounting.push(json!({"source": usage_source_fingerprint(source), "revision": revision, "known_usd": entry.contribution.usd, "known_cny": entry.contribution.cny, "usd_unknown": entry.contribution.unpriced > 0, "cny_unknown": entry.contribution.cny_unpriced > 0}));
                }
                continue;
            }
            let Some(entry) = selected else {
                continue;
            };
            selected_sources.insert(source.as_str(), &entry.contribution);
            checked_sum(
                &mut self.report.coverage.project_ownership_ambiguous_sources,
                1,
            )?;
            if self.args.project.is_some() {
                continue;
            }
            let route = &entry.contribution.record.usage.route;
            let key = format!(
                "{}/{} @ {}",
                route.provider_identity,
                route.model,
                route
                    .endpoint_fingerprint
                    .as_deref()
                    .unwrap_or("unknown-endpoint")
            );
            self.report
                .accounting
                .as_mut()
                .context("global Stats accounting projection unavailable")?
                .add(&entry.contribution)?;
            self.report
                .models
                .entry(key)
                .or_default()
                .add(&entry.contribution)?;
        }
        let known_usage = |usage: &MoneyUsage| {
            usage.reported_usage_sources + usage.incomplete_usage_sources
                - usage.zero_usage_presence_ambiguous_sources
        };
        let mut role_usage = BTreeMap::<&str, (u64, [u64; 2], MoneyUsage)>::new();
        let mut unusable_role_sessions = 0u64;
        for (session, role) in &self.session_roles {
            let (samples, priced, usage) = role_usage.entry(role.as_str()).or_default();
            let known_before = known_usage(usage);
            for key in self.session_sources.get(session).into_iter().flatten() {
                if let Some(contribution) = selected_sources.remove(key.as_str()) {
                    usage.add(contribution)?;
                    checked_sum(&mut priced[0], contribution.priced.into())?;
                    checked_sum(&mut priced[1], contribution.cny_priced.into())?;
                }
            }
            if known_usage(usage) > known_before {
                checked_sum(samples, 1)?;
            } else {
                checked_sum(&mut unusable_role_sessions, 1)?;
            }
        }
        if unusable_role_sessions > 0 {
            checked_sum(
                self.report
                    .coverage
                    .gaps
                    .entry("fleet_saved_session_without_counted_usage".to_string())
                    .or_default(),
                unusable_role_sessions,
            )?;
        }
        for (role, (samples, priced, usage)) in role_usage {
            let Some(report) = self.report.roles.get_mut(role).filter(|_| samples > 0) else {
                continue;
            };
            report.usage_report_samples = Some(samples);
            report.input_tokens_known = Some(usage.input_tokens_known);
            report.output_tokens_known = Some(usage.output_tokens_known);
            report.known_cost_usd = (priced[0] > 0 && usage.usd_price_unknown_sources == 0)
                .then_some(usage.known_subtotal_usd);
            report.known_cost_cny = (priced[1] > 0 && usage.cny_price_unknown_sources == 0)
                .then_some(usage.known_subtotal_cny);
        }
        for row in self.tools.values() {
            let report = self.report.tools.entry(row.name.clone()).or_default();
            checked_sum(&mut report.identified_executions, 1)?;
            match row
                .outcome
                .filter(|_| !row.identity_conflicted && !row.outcome_conflicted)
            {
                Some(true) => checked_sum(&mut report.successful_executions, 1)?,
                Some(false) => checked_sum(&mut report.failed_executions, 1)?,
                None => checked_sum(&mut report.unknown_outcomes, 1)?,
            }
            if let Some(tokens) = row
                .history_estimate
                .filter(|_| !row.identity_conflicted && !row.history_conflicted)
            {
                optional_sum(&mut report.retained_text_token_estimate_known, tokens)?;
                checked_sum(&mut report.retained_text_samples, 1)?;
            }
            if let Some(bytes) = row.original_bytes {
                optional_sum(&mut report.original_output_bytes_known, bytes)?;
            }
            if row.truncated.is_some() {
                checked_sum(&mut report.truncated_known_samples, 1)?;
            }
            if row.truncated == Some(true) {
                checked_sum(&mut report.truncated_samples, 1)?;
            }
            if row.spooled.is_some() {
                checked_sum(&mut report.spooled_known_samples, 1)?;
            }
            if row.spooled == Some(true) {
                checked_sum(&mut report.spooled_samples, 1)?;
            }
            if row.truncated.is_none() || row.spooled.is_none() {
                checked_sum(&mut report.output_shape_unknown_executions, 1)?;
            }
            if let Some(category) = row.category.as_ref().filter(|_| {
                row.outcome == Some(false) && !row.identity_conflicted && !row.outcome_conflicted
            }) {
                checked_sum(
                    report
                        .failure_categories
                        .entry(category.clone())
                        .or_default(),
                    1,
                )?;
            }
        }
        self.finish_evidence()?;
        for report in self.report.tools.values_mut() {
            let judged = report.successful_executions + report.failed_executions;
            report.failure_rate_percent =
                (judged > 0).then(|| 100.0 * report.failed_executions as f64 / judged as f64);
            report.truncated_share_percent = (report.truncated_known_samples > 0).then(|| {
                100.0 * report.truncated_samples as f64 / report.truncated_known_samples as f64
            });
            report.spooled_share_percent = (report.spooled_known_samples > 0).then(|| {
                100.0 * report.spooled_samples as f64 / report.spooled_known_samples as f64
            });
            let mut categories = report.failure_categories.iter().collect::<Vec<_>>();
            categories.sort_by(|(a_name, a_count), (b_name, b_count)| {
                b_count
                    .cmp(a_count)
                    .then_with(|| a_name.as_str().cmp(b_name.as_str()))
            });
            report.top_failure_category = categories
                .first()
                .map(|(name, _)| name.as_str().to_string());
        }
        self.session_tokens.sort_unstable();
        let mut total = 0u64;
        for tokens in &self.session_tokens {
            checked_sum(&mut total, *tokens)?;
        }
        if !self.session_tokens.is_empty() {
            self.report.overview.average_saved_session_tokens =
                Some(total as f64 / self.session_tokens.len() as f64);
            let mid = self.session_tokens.len() / 2;
            self.report.overview.median_saved_session_tokens =
                Some(if self.session_tokens.len().is_multiple_of(2) {
                    self.session_tokens[mid - 1] as f64 / 2.0
                        + self.session_tokens[mid] as f64 / 2.0
                } else {
                    self.session_tokens[mid] as f64
                });
        }
        limit_models(&mut self.report.models, self.args.models);
        limit_tools(&mut self.report.tools, self.args.tools);
        limit_roles(&mut self.report.roles, self.args.roles);
        self.report.coverage.retained_bytes = self.retained_bytes;
        self.report.coverage.retention_limit_bytes = self.retention_limit;
        Ok(self.report)
    }
}

fn label(value: &str) -> String {
    codewhale_runtime::safe_label::sanitize_persisted_route_label(value)
}

fn history_tokens(value: &str) -> u64 {
    codewhale_engine::compaction::estimate_text_tokens_conservative(value) as u64
}

fn failure_category(value: &str) -> Option<String> {
    let signal = json!({"event": "tool_error", "is_error": true, "message": value}).to_string();
    codewhale_runtime::session_diagnostics::analyze_session_failure_jsonl(&signal)
        .counts
        .keys()
        .next()
        .map(ToString::to_string)
}

fn keep_top<T>(values: &mut BTreeMap<String, T>, count: Option<usize>, score: impl Fn(&T) -> u64) {
    let Some(count) = count else {
        return;
    };
    let mut selected = values
        .iter()
        .map(|(name, value)| (name.clone(), score(value)))
        .collect::<Vec<_>>();
    selected.sort_by(|(a_name, a_score), (b_name, b_score)| {
        b_score.cmp(a_score).then_with(|| a_name.cmp(b_name))
    });
    let names = selected
        .into_iter()
        .take(count)
        .map(|(name, _)| name)
        .collect::<BTreeSet<_>>();
    values.retain(|name, _| names.contains(name));
}

fn limit_models(values: &mut BTreeMap<String, MoneyUsage>, count: Option<usize>) {
    keep_top(values, count, |value| {
        value
            .input_tokens_known
            .saturating_add(value.output_tokens_known)
    });
}

fn limit_tools(values: &mut BTreeMap<String, ToolReport>, count: Option<usize>) {
    keep_top(values, count, |value| value.identified_executions);
}

fn limit_roles(values: &mut BTreeMap<String, RoleReport>, count: Option<usize>) {
    keep_top(values, count, |value| value.recorded_tasks);
}

pub(super) fn collect(
    args: &MetricsArgs,
    sessions: &Path,
    events: &[PathBuf],
    audit_roots: &[PathBuf],
) -> Result<StatsReport> {
    let mut collector = Collector::new(args);
    collect_into(&mut collector, sessions, events, audit_roots)?;
    collector.finish()
}

fn collect_saved_session(
    collector: &mut Collector<'_>,
    manager: &SessionManager,
    id: &str,
    path: &Path,
) -> Result<()> {
    let metadata = match manager.load_usage_metadata(id) {
        Ok(metadata) => metadata,
        Err(_) => {
            collector
                .report
                .coverage
                .gap("session_metadata_or_accounting_unreadable");
            return Ok(());
        }
    };
    let workspace = metadata.workspace.clone();
    if !collector.session(manager.sessions_dir(), metadata)? {
        if collector.inspection_cap_reached {
            collector.report.coverage.skip_after_cap("sessions");
        }
        return Ok(());
    }
    if collector.inspection_cap_reached {
        return Ok(());
    }
    match super::read_diagnostic_json(path) {
        Ok(value) => {
            if value
                .get("schema_version")
                .and_then(Value::as_u64)
                .is_some_and(|version| {
                    version
                        > u64::from(
                            codewhale_engine::session_manager::CURRENT_SESSION_SCHEMA_VERSION,
                        )
                })
            {
                collector.report.coverage.gap("session_schema_unsupported");
                return Ok(());
            }
            collector.session_tools(&value, &workspace)?;
        }
        Err(_) => collector
            .report
            .coverage
            .gap("session_tool_projection_unreadable"),
    }
    Ok(())
}

fn collect_into(
    collector: &mut Collector<'_>,
    sessions: &Path,
    events: &[PathBuf],
    audit_roots: &[PathBuf],
) -> Result<()> {
    let args = collector.args;
    if let Some(workspace) = args.project.as_deref() {
        collector.remember_workspace(workspace)?;
    }
    match SessionManager::open_read_only(sessions.to_path_buf()) {
        Ok(Some(manager)) => {
            for entry in std::fs::read_dir(manager.sessions_dir())? {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(_) => {
                        if collector.inspection_cap_reached {
                            break;
                        }
                        collector
                            .report
                            .coverage
                            .gap("session_directory_entry_unreadable");
                        continue;
                    }
                };
                if entry
                    .path()
                    .extension()
                    .is_none_or(|extension| extension != "json")
                {
                    continue;
                }
                if collector.inspection_cap_reached {
                    collector.report.coverage.skip_after_cap("sessions");
                    continue;
                }
                if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    collector.report.coverage.gap("session_record_not_regular");
                    continue;
                }
                let filename = entry.file_name();
                let Some(id) = Path::new(&filename).file_stem().and_then(|id| id.to_str()) else {
                    collector
                        .report
                        .coverage
                        .gap("session_filename_unavailable");
                    continue;
                };
                if manager.validated_session_id(id).is_err() {
                    continue;
                }
                collect_saved_session(collector, &manager, id, &entry.path())?;
            }
            match codewhale_engine::session_manager::unshadowed_cold_documents(
                manager.sessions_dir(),
            ) {
                Ok(documents) => {
                    for document in documents {
                        if collector.inspection_cap_reached {
                            collector.report.coverage.skip_after_cap("sessions");
                            break;
                        }
                        collect_saved_session(collector, &manager, &document.id, &document.path)?;
                    }
                }
                Err(_) => collector
                    .report
                    .coverage
                    .gap("session_directory_entry_unreadable"),
            }
        }
        Ok(None) => {}
        Err(_) => collector.report.coverage.gap("session_store_unreadable"),
    }
    let mut roots = BTreeSet::new();
    for directory in events {
        let Some(root) = directory.parent() else {
            if !collector.inspection_cap_reached {
                collector.report.coverage.gap("runtime_root_unavailable");
            }
            continue;
        };
        if !roots.insert(path_id(root)) {
            continue;
        }
        if collector.inspection_cap_reached {
            if root.join("threads").is_dir() {
                collector.report.coverage.skip_after_cap("runtime_records");
                break;
            }
            continue;
        }
        match RuntimeThreadStore::open_read_only(root.to_path_buf()) {
            Ok(Some(store)) => {
                store.visit_diagnostic_records_while(|record| {
                    if collector.inspection_cap_reached {
                        collector.report.coverage.skip_after_cap("runtime_records");
                        return Ok(std::ops::ControlFlow::Break(()));
                    }
                    match record {
                        Ok(record) => collector.runtime(root, record)?,
                        Err(_) => {
                            collector.report.coverage.gap("runtime_record_unreadable");
                        }
                    }
                    if collector.inspection_cap_reached {
                        collector.report.coverage.skip_after_cap("runtime_records");
                        return Ok(std::ops::ControlFlow::Break(()));
                    }
                    Ok(std::ops::ControlFlow::Continue(()))
                })?;
                if collector.inspection_cap_reached {
                    break;
                }
            }
            Ok(None) => match std::fs::symlink_metadata(root) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => collector
                    .report
                    .coverage
                    .gap("runtime_thread_index_unavailable"),
            },
            Err(_) => collector.report.coverage.gap("runtime_store_unreadable"),
        }
    }
    'audit: for root in audit_roots {
        for name in ["audit.log.1", "audit.log"] {
            let path = root.join(name);
            if collector.inspection_cap_reached {
                if path.is_file() {
                    collector.report.coverage.skip_after_cap("audit_lines");
                    break 'audit;
                }
                continue;
            }
            let Ok(file) = super::open_diagnostic_file(&path) else {
                continue;
            };
            for raw_line in super::diagnostic_lines(file) {
                let Ok(raw_line) = raw_line else {
                    break;
                };
                let line = raw_line.trim();
                if line.is_empty() {
                    continue;
                }
                let Ok(value) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                collector.audit_compaction(&value)?;
                if collector.inspection_cap_reached {
                    collector.report.coverage.skip_after_cap("audit_lines");
                    break 'audit;
                }
            }
        }
    }
    let workspaces = collector.workspaces.iter().cloned().collect::<Vec<_>>();
    for workspace in workspaces {
        if collector.inspection_cap_reached {
            if codewhale_engine::fleet::ledger::fleet_ledger_path(&workspace).is_file() {
                collector.report.coverage.skip_after_cap("fleet_workspaces");
            }
            continue;
        }
        collector.fleet(&workspace)?;
    }
    Ok(())
}

fn format_byte_size(bytes: usize) -> String {
    const MIB: usize = 1024 * 1024;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MiB", bytes / MIB)
    } else if bytes >= MIB {
        format!("{:.2} MiB", bytes as f64 / MIB as f64)
    } else {
        format!("{bytes} B")
    }
}

fn format_human_header(report: &StatsReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    if report.coverage.inspection_cap_reached {
        let limit_bytes = if report.coverage.retention_limit_bytes > 0 {
            report.coverage.retention_limit_bytes
        } else {
            SESSION_METADATA_READ_LIMIT
        };
        let retained = format_byte_size(report.coverage.retained_bytes);
        let limit = format_byte_size(limit_bytes);
        let skipped = if report.coverage.skipped_after_cap.is_empty() {
            String::new()
        } else {
            let details = report
                .coverage
                .skipped_after_cap
                .iter()
                .map(|(stage, count)| format!("{stage}={count}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("; skipped after cap: {details}")
        };
        let _ = writeln!(
            out,
            "Warning: partial report — retained inspection index reached the {limit} cap ({retained} / {limit}{skipped}); remaining records were skipped without evicting collected evidence (narrow --days, --since, or --project)."
        );
    }
    if let Some(since) = report.since {
        let _ = writeln!(out, "Since: {}", since.format("%Y-%m-%d %H:%M UTC"));
    }
    out
}

pub(super) fn print_human(report: &StatsReport) {
    print!("{}", format_human_header(report));
    if let Some(accounting) = &report.accounting {
        println!(
            "Known native-source subtotals: USD {:.6} ({} identified sources with unknown USD coverage), CNY {:.6} ({} identified sources with unknown CNY coverage)",
            accounting.known_subtotal_usd,
            accounting.usd_price_unknown_sources,
            accounting.known_subtotal_cny,
            accounting.cny_price_unknown_sources
        );
        println!(
            "Known source tokens: {} input, {} output; cache read {}, cache write {}, reasoning {}, reasoning replay {}.",
            accounting.input_tokens_known,
            accounting.output_tokens_known,
            optional_count(accounting.cache_read_tokens_known),
            optional_count(accounting.cache_write_tokens_known),
            optional_count(accounting.reasoning_tokens_known),
            optional_count(accounting.reasoning_replay_tokens_known)
        );
    } else {
        println!(
            "Native source money and model subtotals: unavailable for a workspace filter; original source workspace is not captured."
        );
    }
    println!(
        "Historical coverage: incomplete; estimates from identified persisted sources, not provider invoice totals."
    );
    println!(
        "Observed views: {} saved documents, {} saved messages, {} Runtime threads, {} Runtime turns; unique conversations unknown.",
        report.overview.saved_documents,
        report.overview.messages_in_saved_documents,
        report.overview.runtime_threads,
        report.overview.runtime_turns
    );
    for (name, usage) in &report.models {
        println!("{}", model_line(name, usage));
    }
    println!(
        "Latest prepared-request components: {}.",
        report
            .latest_prepared_request_components
            .as_ref()
            .map_or_else(|| "unavailable".to_string(), RequestComponents::line)
    );
    for (name, tool) in &report.tools {
        println!("{}", tool_line(name, tool));
    }
    println!("{}", compaction_line(&report.compaction));
    for (name, role) in &report.roles {
        println!("{}", role_line(name, role));
    }
    if !report.coverage.gaps.is_empty() {
        println!(
            "Inspection gaps: {}",
            serde_json::to_string(&report.coverage.gaps).unwrap_or_default()
        );
    }
    println!(
        "Unavailable or unproven fields: {}",
        report
            .coverage
            .unknown_fields
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn percent_or_unknown(value: Option<f64>) -> String {
    value.map_or_else(|| "unknown".to_string(), |percent| format!("{percent:.1}%"))
}

fn tool_line(name: &str, tool: &ToolReport) -> String {
    let truncated = if tool.truncated_known_samples == 0 {
        "unknown".to_string()
    } else {
        format!(
            "{} of {} known ({})",
            tool.truncated_samples,
            tool.truncated_known_samples,
            percent_or_unknown(tool.truncated_share_percent)
        )
    };
    let spooled = if tool.spooled_known_samples == 0 {
        "unknown".to_string()
    } else {
        format!(
            "{} of {} known ({})",
            tool.spooled_samples,
            tool.spooled_known_samples,
            percent_or_unknown(tool.spooled_share_percent)
        )
    };
    let failure_rate = tool.failure_rate_percent.map_or_else(
        || "unknown".to_string(),
        |rate| {
            format!(
                "{rate:.1}% ({} of {} judged)",
                tool.failed_executions,
                tool.successful_executions + tool.failed_executions
            )
        },
    );
    let frequent = tool
        .most_frequent_exact_failure_count
        .filter(|count| *count > 1)
        .map_or_else(String::new, |count| {
            format!(" Most frequent identical failure appeared {count} times.")
        });
    let recovery = tool
        .exact_error_signature_recovery_rate
        .map_or_else(String::new, |rate| {
            format!(
                " Exact retry recovery {:.1}% ({} of {} judged).",
                100.0 * rate,
                tool.exact_error_signature_recoveries,
                tool.exact_error_signature_retry_samples
            )
        });
    format!(
        "Tool {}: {} identified executions, {} success, {} failure, {} unknown outcomes; retained-text token estimate {} ({} samples); output shape unknown {}; truncated {}; spooled {}; failure rate {}; top error {}.{frequent}{recovery}",
        serde_json::to_string(name).unwrap_or_default(),
        tool.identified_executions,
        tool.successful_executions,
        tool.failed_executions,
        tool.unknown_outcomes,
        optional_count(tool.retained_text_token_estimate_known),
        tool.retained_text_samples,
        tool.output_shape_unknown_executions,
        truncated,
        spooled,
        failure_rate,
        tool.top_failure_category.as_deref().unwrap_or("unknown")
    )
}

fn compaction_line(compaction: &CompactionReport) -> String {
    let triggers = if compaction.triggers.is_empty() {
        "unknown".to_string()
    } else {
        serde_json::to_string(&compaction.triggers).unwrap_or_default()
    };
    format!(
        "Compaction: {} completed observations; triggers {} ({} observed); messages {} before / {} after; summarizer {} input / {} output tokens ({} measured); attributable cost USD {}, CNY {}; history tokens dropped {} ({} measured).",
        compaction.completed_items,
        triggers,
        compaction.trigger_samples,
        optional_count(compaction.before_messages_known),
        optional_count(compaction.after_messages_known),
        optional_count(compaction.summarizer_input_tokens_known),
        optional_count(compaction.summarizer_output_tokens_known),
        compaction.summarizer_usage_samples,
        optional_money(compaction.attributable_cost_usd),
        optional_money(compaction.attributable_cost_cny),
        optional_count(compaction.history_tokens_dropped),
        compaction.history_tokens_dropped_samples
    )
}

fn model_line(name: &str, usage: &MoneyUsage) -> String {
    let hit = usage
        .cache_hit_percent_of_reported_subset
        .map_or_else(|| "unknown".to_string(), |percent| format!("{percent:.1}%"));
    format!(
        "Model {}: USD {:.6}, CNY {:.6}; {} input, {} output; cache read {} (hit {} of reported subset), cache write {}, reasoning {}; unknown USD/CNY sources {}/{}.",
        serde_json::to_string(name).unwrap_or_default(),
        usage.known_subtotal_usd,
        usage.known_subtotal_cny,
        usage.input_tokens_known,
        usage.output_tokens_known,
        optional_count(usage.cache_read_tokens_known),
        hit,
        optional_count(usage.cache_write_tokens_known),
        optional_count(usage.reasoning_tokens_known),
        usage.usd_price_unknown_sources,
        usage.cny_price_unknown_sources
    )
}

fn optional_count(value: Option<u64>) -> String {
    value.map_or_else(|| "unknown".to_string(), |count| count.to_string())
}

fn optional_money(value: Option<f64>) -> String {
    value.map_or_else(|| "unknown".to_string(), |money| format!("{money:.6}"))
}

fn role_line(name: &str, role: &RoleReport) -> String {
    let usage = match role.usage_report_samples {
        Some(samples) => format!(
            "usage from {samples} of {} tasks: {} input, {} output; USD {}, CNY {}",
            role.recorded_tasks,
            optional_count(role.input_tokens_known),
            optional_count(role.output_tokens_known),
            optional_money(role.known_cost_usd),
            optional_money(role.known_cost_cny)
        ),
        None => "source-linked cost/usage unavailable".to_string(),
    };
    format!(
        "Role {}: {} observed tasks; states {}; {usage}; recovery rate unavailable.",
        serde_json::to_string(name).unwrap_or_default(),
        role.recorded_tasks,
        serde_json::to_string(&role.task_states).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime_tool_item(
        id: &str,
        status: TurnItemLifecycleStatus,
        detail: Option<&str>,
        metadata: Value,
    ) -> TurnItemRecord {
        TurnItemRecord {
            schema_version: 2,
            id: id.to_string(),
            turn_id: "turn_1".to_string(),
            kind: TurnItemKind::ToolCall,
            status,
            summary: String::new(),
            detail: detail.map(ToString::to_string),
            metadata: Some(metadata),
            artifact_refs: Vec::new(),
            artifacts: Vec::new(),
            started_at: None,
            ended_at: None,
        }
    }

    fn record_session_tool_pair(
        collector: &mut Collector<'_>,
        transcript: &mut Transcript,
        id: &str,
        tool_name: &str,
        is_error: Option<Value>,
        content: &str,
    ) {
        let call = json!({
            "role": "assistant",
            "content": [{
                "type": "tool_use",
                "id": format!("call_{id}"),
                "execution_id": format!("exec_{id}"),
                "name": tool_name,
                "input": {}
            }]
        });
        let mut result_block = json!({
            "type": "tool_result",
            "tool_use_id": format!("call_{id}"),
            "execution_id": format!("exec_{id}"),
            "content": content
        });
        if let Some(flag) = is_error {
            result_block["is_error"] = flag;
        }
        let result = json!({
            "role": "user",
            "content": [result_block]
        });
        collector
            .session_message_tools(&call, None, transcript)
            .expect("record tool_use");
        collector
            .session_message_tools(&result, None, transcript)
            .expect("record tool_result");
    }

    #[test]
    fn failed_tool_result_populates_command_exit_failure_category() {
        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        let mut transcript = Transcript::default();
        record_session_tool_pair(
            &mut collector,
            &mut transcript,
            "1",
            "exec_shell",
            Some(json!(true)),
            "stdout mentioning sandbox approval\n\nCommand exited with code 7",
        );
        let report = collector.finish().expect("finish report");
        let tool = &report.tools["exec_shell"];
        assert_eq!(tool.successful_executions, 0);
        assert_eq!(tool.failed_executions, 1);
        assert_eq!(tool.unknown_outcomes, 0);
        assert_eq!(tool.failure_categories.get("command_exit"), Some(&1));
        assert_eq!(tool.failure_categories.get("sandbox_approval"), None);
    }

    #[test]
    fn missing_or_invalid_outcomes_need_a_matching_runtime_receipt() {
        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        let mut transcript = Transcript::default();
        for (id, flag) in [
            ("ok", Some(json!(false))),
            ("legacy", None),
            ("null", Some(Value::Null)),
            ("str", Some(json!("yes"))),
        ] {
            record_session_tool_pair(
                &mut collector,
                &mut transcript,
                id,
                "read_file",
                flag,
                "hello",
            );
        }
        let root = Path::new("runtime");
        collector.turns.insert(
            scoped(root, "turn_1"),
            TurnScope {
                workspace: None,
                inherited: false,
            },
        );
        for (id, failed, live) in [
            ("live_success", false, true),
            ("live_failure", true, true),
            ("legacy_seed", false, false),
            ("explicit_seed", false, false),
        ] {
            let execution_id = format!("exec_{id}");
            let mut metadata = json!({
                "execution_id": execution_id,
                "tool_result_for": execution_id,
                "is_error": failed
            });
            if live {
                metadata["tool_use_id"] = json!(execution_id);
                metadata["tool_name"] = json!("read_file");
            } else if id == "explicit_seed" {
                metadata["is_error_explicit"] = json!(true);
            }
            record_session_tool_pair(
                &mut collector,
                &mut transcript,
                id,
                "read_file",
                None,
                "hello",
            );
            collector
                .item(
                    root,
                    runtime_tool_item(
                        id,
                        if failed {
                            TurnItemLifecycleStatus::Failed
                        } else {
                            TurnItemLifecycleStatus::Completed
                        },
                        Some("hello"),
                        metadata,
                    ),
                )
                .expect("record corroborating receipt");
        }
        let report = collector.finish().expect("finish report");
        let tool = &report.tools["read_file"];
        assert_eq!(tool.identified_executions, 8);
        assert_eq!(tool.successful_executions, 3);
        assert_eq!(tool.failed_executions, 1);
        assert_eq!(tool.unknown_outcomes, 4);
    }

    #[test]
    fn tool_result_with_is_error_true_counts_as_failure() {
        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        let mut transcript = Transcript::default();
        record_session_tool_pair(
            &mut collector,
            &mut transcript,
            "err",
            "read_file",
            Some(json!(true)),
            "No such file or directory",
        );
        let report = collector.finish().expect("finish report");
        let tool = &report.tools["read_file"];
        assert_eq!(tool.successful_executions, 0);
        assert_eq!(tool.failed_executions, 1);
        assert_eq!(tool.unknown_outcomes, 0);
        assert_eq!(tool.failure_categories.get("missing_dependency"), Some(&1));
    }

    #[test]
    fn conflicting_outcomes_count_unknown_without_failure_category() {
        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        let mut transcript = Transcript::default();
        record_session_tool_pair(
            &mut collector,
            &mut transcript,
            "c",
            "exec_shell",
            Some(json!(false)),
            "ok output",
        );
        let root = Path::new("runtime");
        collector.turns.insert(
            scoped(root, "turn_1"),
            TurnScope {
                workspace: None,
                inherited: false,
            },
        );
        collector
            .item(
                root,
                runtime_tool_item(
                    "item_c",
                    TurnItemLifecycleStatus::Failed,
                    Some("Command exited with code 7"),
                    json!({
                        "tool_name": "exec_shell",
                        "execution_id": "exec_c",
                        "tool_result_for": "exec_c",
                        "is_error": true
                    }),
                ),
            )
            .expect("record runtime item");
        let report = collector.finish().expect("finish report");
        let tool = &report.tools["exec_shell"];
        assert_eq!(tool.unknown_outcomes, 1);
        assert_eq!(tool.failed_executions, 0);
        assert!(tool.failure_categories.is_empty());
    }

    #[test]
    fn unanswered_tool_call_and_non_result_runtime_items_stay_unknown() {
        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        let mut transcript = Transcript::default();
        let call = json!({
            "role": "assistant",
            "content": [{
                "type": "tool_use",
                "id": "call_open",
                "execution_id": "exec_open",
                "name": "exec_shell",
                "input": {"command": "sleep 10"}
            }]
        });
        collector
            .session_message_tools(&call, None, &mut transcript)
            .expect("record unanswered tool_use");

        let root = Path::new("runtime");
        collector.turns.insert(
            scoped(root, "turn_1"),
            TurnScope {
                workspace: None,
                inherited: false,
            },
        );
        collector
            .item(
                root,
                runtime_tool_item(
                    "item_seed_use",
                    TurnItemLifecycleStatus::Completed,
                    Some("{}"),
                    json!({
                        "tool_name": "exec_shell",
                        "execution_id": "exec_seed_use",
                        "tool_use_id": "exec_seed_use"
                    }),
                ),
            )
            .expect("record seeded tool_use item");
        collector
            .item(
                root,
                runtime_tool_item(
                    "item_interrupted",
                    TurnItemLifecycleStatus::Interrupted,
                    Some("{}"),
                    json!({
                        "tool_name": "exec_shell",
                        "execution_id": "exec_interrupted",
                        "tool_use_id": "exec_interrupted"
                    }),
                ),
            )
            .expect("record interrupted tool item");

        let report = collector.finish().expect("finish report");
        let tool = &report.tools["exec_shell"];
        assert_eq!(tool.identified_executions, 3);
        assert_eq!(tool.successful_executions, 0);
        assert_eq!(tool.failed_executions, 0);
        assert_eq!(tool.unknown_outcomes, 3);
    }

    #[test]
    fn audit_compaction_populates_native_stats_and_deduplicates_runtime() {
        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        let audit_event = json!({
            "ts": "2026-11-29T12:00:00Z",
            "event": "compaction.completed",
            "details": {
                "session_id": "sess-1",
                "compaction_id": "cmp-1",
                "path": "summary",
                "messages_before": 40,
                "messages_after": 12,
                "summarizer_usage": {
                    "input_tokens": 50000,
                    "output_tokens": 1200
                }
            }
        });
        collector
            .audit_compaction(&audit_event)
            .expect("first audit compaction");
        collector
            .audit_compaction(&audit_event)
            .expect("duplicate audit compaction");
        let report = collector.finish().expect("finish report");
        assert_eq!(report.compaction.completed_items, 1);
        assert_eq!(report.compaction.before_messages_known, Some(40));
        assert_eq!(report.compaction.after_messages_known, Some(12));
        assert_eq!(report.compaction.summarizer_input_tokens_known, Some(50000));
        assert_eq!(report.compaction.summarizer_output_tokens_known, Some(1200));
    }

    #[test]
    fn retention_cap_returns_partial_report_instead_of_error() {
        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        collector.retention_limit = 512;
        let mut transcript = Transcript::default();
        for idx in 0..10 {
            record_session_tool_pair(
                &mut collector,
                &mut transcript,
                &idx.to_string(),
                "exec_shell",
                None,
                "ok",
            );
        }
        let report = collector.finish().expect("partial report succeeds");
        assert!(report.coverage.inspection_cap_reached);
        assert_eq!(
            report.coverage.gaps.get("inspection_limit_reached"),
            Some(&1)
        );
        let recorded = report
            .tools
            .get("exec_shell")
            .map_or(0, |tool| tool.identified_executions);
        assert!(recorded > 0 && recorded < 10);
    }

    #[test]
    fn session_collect_skips_unmatched_session_bodies_before_parsing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let sessions = temp.path().join("sessions");
        std::fs::create_dir_all(&sessions).expect("sessions dir");
        let kept_workspace = temp.path().join("kept-project");
        let skipped_workspace = temp.path().join("other-project");
        std::fs::create_dir_all(&kept_workspace).expect("kept workspace");
        std::fs::create_dir_all(&skipped_workspace).expect("skipped workspace");

        let kept = json!({
            "schema_version": codewhale_engine::session_manager::CURRENT_SESSION_SCHEMA_VERSION,
            "metadata": {
                "id": "sess-kept",
                "title": "kept",
                "created_at": "2026-11-29T10:00:00Z",
                "updated_at": "2026-11-29T10:00:00Z",
                "message_count": 2,
                "total_tokens": 100,
                "model": "test-model",
                "workspace": kept_workspace
            },
            "messages": [
                {
                    "role": "assistant",
                    "content": [{
                        "type": "tool_use",
                        "id": "call_1",
                        "execution_id": "exec_kept",
                        "name": "read_file",
                        "input": {}
                    }]
                },
                {
                    "role": "user",
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": "call_1",
                        "execution_id": "exec_kept",
                        "is_error": false,
                        "content": "ok"
                    }]
                }
            ]
        });
        let skipped = json!({
            "schema_version": 99999,
            "metadata": {
                "id": "sess-skipped",
                "title": "skipped",
                "created_at": "2026-11-29T10:00:00Z",
                "updated_at": "2026-11-29T10:00:00Z",
                "message_count": 2,
                "total_tokens": 200,
                "model": "test-model",
                "workspace": skipped_workspace
            },
            "messages": []
        });
        std::fs::write(sessions.join("sess-kept.json"), kept.to_string()).expect("write kept");
        std::fs::write(sessions.join("sess-skipped.json"), skipped.to_string())
            .expect("write skipped");

        let args = MetricsArgs {
            project: Some(kept_workspace),
            ..Default::default()
        };
        let report = collect(&args, &sessions, &[], &[]).expect("collect");
        assert_eq!(report.overview.saved_documents, 1);
        assert_eq!(
            report
                .tools
                .get("read_file")
                .map(|tool| tool.successful_executions),
            Some(1)
        );
        assert_eq!(report.coverage.gaps.get("session_schema_unsupported"), None);
    }

    #[test]
    fn project_and_since_filters_isolate_unmatched_session_accounted_usage_sources() {
        let temp = tempfile::tempdir().expect("tempdir");
        let kept_workspace = temp.path().join("kept-project");
        let other_workspace = temp.path().join("other-project");
        std::fs::create_dir_all(&kept_workspace).expect("kept workspace");
        std::fs::create_dir_all(&other_workspace).expect("other workspace");

        let dispatched_at = "2026-11-29T10:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let route = codewhale_engine::cost_status::EffectiveRouteEnvelope::capture_observed(
            codewhale_config::ProviderKind::Deepseek,
            "deepseek",
            "deepseek-chat",
            Some("https://api.deepseek.com/v1"),
            dispatched_at,
        );
        let usage = serde_json::from_value(json!({
            "input_tokens": 100,
            "output_tokens": 40
        }))
        .expect("usage");
        let valid_record = codewhale_engine::cost_status::NativeUsageSource::capture(
            "src-valid",
            codewhale_engine::cost_status::UsageSpendOwner::Primary,
        )
        .reported(&route, &usage)
        .persisted();
        let valid_contribution = UsageSourceContribution::for_record(&valid_record);

        let mut legacy_record = valid_record.clone();
        legacy_record.source_id = "src-legacy".to_string();
        legacy_record.settlement = None;
        let legacy_contribution = UsageSourceContribution::for_record(&legacy_record);

        let mut invalid_contribution = valid_contribution.clone();
        invalid_contribution.usd = f64::NAN;

        let mut other_meta: SessionMetadata = serde_json::from_value(json!({
            "id": "sess-other",
            "title": "other",
            "created_at": "2026-11-29T10:00:00Z",
            "updated_at": "2026-11-29T10:05:00Z",
            "message_count": 2,
            "total_tokens": 140,
            "model": "deepseek-chat",
            "workspace": other_workspace
        }))
        .expect("other metadata");
        other_meta
            .cost
            .accounted_usage_sources
            .insert("k_valid".to_string(), valid_contribution);
        other_meta
            .cost
            .accounted_usage_sources
            .insert("k_legacy".to_string(), legacy_contribution);
        other_meta
            .cost
            .accounted_usage_sources
            .insert("k_invalid".to_string(), invalid_contribution);

        let kept_meta: SessionMetadata = serde_json::from_value(json!({
            "id": "sess-kept",
            "title": "kept",
            "created_at": "2026-11-29T10:00:00Z",
            "updated_at": "2026-11-29T10:05:00Z",
            "message_count": 1,
            "total_tokens": 50,
            "model": "deepseek-chat",
            "workspace": kept_workspace
        }))
        .expect("kept metadata");

        let project_args = MetricsArgs {
            project: Some(kept_workspace.clone()),
            ..Default::default()
        };
        let mut collector = Collector::new(&project_args);
        collector
            .session(temp.path(), other_meta.clone())
            .expect("skip other project session");
        collector
            .session(temp.path(), kept_meta)
            .expect("keep project session");
        let report = collector.finish().expect("finish project report");
        assert_eq!(report.overview.saved_documents, 1);
        assert_eq!(report.coverage.project_ownership_ambiguous_sources, 0);
        assert_eq!(
            report.coverage.gaps.get("invalid_source_contribution"),
            None
        );
        assert_eq!(report.coverage.gaps.get("legacy_unidentified_source"), None);

        let since_args = MetricsArgs {
            since: Some("2026-11-30T00:00:00Z".parse::<DateTime<Utc>>().unwrap()),
            ..Default::default()
        };
        let mut since_collector = Collector::new(&since_args);
        since_collector
            .session(temp.path(), other_meta)
            .expect("skip out-of-window session");
        let since_report = since_collector.finish().expect("finish since report");
        assert_eq!(since_report.overview.saved_documents, 0);
        assert_eq!(
            since_report
                .coverage
                .gaps
                .get("invalid_source_contribution"),
            None
        );
        assert_eq!(
            since_report.coverage.gaps.get("legacy_unidentified_source"),
            None
        );
    }

    #[test]
    fn since_filter_prefilters_old_turns_before_retention_and_preserves_straddling_turn() {
        let cutoff = "2026-11-29T12:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let args = MetricsArgs {
            since: Some(cutoff),
            ..Default::default()
        };
        let mut collector = Collector::new(&args);
        collector.retention_limit = 1024;
        let root = Path::new("runtime");
        let workspace = PathBuf::from("/tmp/cw-stats-turn-test");

        let thread: ThreadRecord = serde_json::from_value(json!({
            "id": "thread-1",
            "created_at": "2026-10-01T00:00:00Z",
            "updated_at": "2026-11-29T12:10:00Z",
            "model": "deepseek-chat",
            "workspace": workspace,
            "mode": "agent",
            "allow_shell": false,
            "trust_mode": false,
            "auto_approve": false
        }))
        .expect("thread record");
        collector.thread(root, thread).expect("collect thread");

        for idx in 0..40 {
            let old_turn: TurnRecord = serde_json::from_value(json!({
                "id": format!("old-turn-{idx}"),
                "thread_id": "thread-1",
                "status": "completed",
                "input_summary": "old",
                "created_at": "2026-11-01T10:00:00Z",
                "started_at": "2026-11-01T10:00:01Z",
                "ended_at": "2026-11-01T10:00:10Z",
                "source_accounting": false,
                "routed_usage_dropped_records": 2
            }))
            .expect("old turn");
            collector.turn(root, old_turn).expect("skip old turn");

            let old_item = TurnItemRecord {
                schema_version: 2,
                id: format!("old-item-{idx}"),
                turn_id: format!("old-turn-{idx}"),
                kind: TurnItemKind::UserMessage,
                status: TurnItemLifecycleStatus::Completed,
                summary: String::new(),
                detail: None,
                metadata: None,
                artifact_refs: Vec::new(),
                artifacts: Vec::new(),
                started_at: Some("2026-11-01T10:00:02Z".parse::<DateTime<Utc>>().unwrap()),
                ended_at: None,
            };
            collector.item(root, old_item).expect("skip old item");
        }

        let straddling_turn: TurnRecord = serde_json::from_value(json!({
            "id": "turn-straddling",
            "thread_id": "thread-1",
            "status": "completed",
            "input_summary": "straddling",
            "created_at": "2026-11-29T11:59:50Z",
            "started_at": "2026-11-29T11:59:51Z",
            "ended_at": "2026-11-29T12:00:10Z",
            "source_accounting": true
        }))
        .expect("straddling turn");
        collector
            .turn(root, straddling_turn)
            .expect("keep straddling turn");

        let straddling_item = TurnItemRecord {
            schema_version: 2,
            id: "item-straddling".to_string(),
            turn_id: "turn-straddling".to_string(),
            kind: TurnItemKind::AgentMessage,
            status: TurnItemLifecycleStatus::Completed,
            summary: String::new(),
            detail: None,
            metadata: None,
            artifact_refs: Vec::new(),
            artifacts: Vec::new(),
            started_at: Some("2026-11-29T12:00:05Z".parse::<DateTime<Utc>>().unwrap()),
            ended_at: None,
        };
        collector
            .item(root, straddling_item)
            .expect("count straddling item");

        let report = collector.finish().expect("finish report");
        assert!(!report.coverage.inspection_cap_reached);
        assert_eq!(report.coverage.gaps.get("inspection_limit_reached"), None);
        assert_eq!(report.coverage.gaps.get("runtime_usage_coverage_gap"), None);
        assert_eq!(
            report.coverage.gaps.get("runtime_item_turn_unavailable"),
            None
        );
        assert_eq!(report.overview.runtime_turns, 1);
        assert_eq!(report.overview.runtime_message_items, 1);
    }

    #[test]
    fn print_human_header_renders_resolved_since_cutoff_for_empty_and_project_reports() {
        let cutoff = "2026-11-29T15:42:07Z".parse::<DateTime<Utc>>().unwrap();
        let empty_args = MetricsArgs {
            since: Some(cutoff),
            ..Default::default()
        };
        let empty_report = Collector::new(&empty_args).finish().expect("empty report");
        assert_eq!(
            format_human_header(&empty_report),
            "Since: 2026-11-29 15:42 UTC\n"
        );

        let project_args = MetricsArgs {
            since: Some(cutoff),
            project: Some(PathBuf::from("/tmp/cw-project")),
            ..Default::default()
        };
        let project_report = Collector::new(&project_args)
            .finish()
            .expect("project report");
        assert_eq!(
            format_human_header(&project_report),
            "Since: 2026-11-29 15:42 UTC\n"
        );

        let unbounded_report = Collector::new(&MetricsArgs::default())
            .finish()
            .expect("unbounded report");
        assert_eq!(format_human_header(&unbounded_report), "");
    }

    #[test]
    fn session_cap_hit_during_session_tools_preserves_saved_document_and_stops_post_cap_mutations()
    {
        let temp = tempfile::tempdir().expect("tempdir");
        let sessions = temp.path().join("sessions");
        let workspace = temp.path().join("project");
        std::fs::create_dir_all(&sessions).expect("sessions dir");
        std::fs::create_dir_all(&workspace).expect("workspace dir");

        let make_session = |id: &str, exec_prefix: &str| {
            json!({
                "schema_version": codewhale_engine::session_manager::CURRENT_SESSION_SCHEMA_VERSION,
                "metadata": {
                    "id": id,
                    "title": "cap test",
                    "created_at": "2026-11-29T10:00:00Z",
                    "updated_at": "2026-11-29T10:05:00Z",
                    "message_count": 3,
                    "total_tokens": 100,
                    "model": "test-model",
                    "workspace": workspace
                },
                "messages": [
                    {
                        "role": "assistant",
                        "content": [
                            {
                                "type": "tool_use",
                                "id": "call_1",
                                "execution_id": format!("{exec_prefix}_1"),
                                "name": "read_file",
                                "input": {}
                            },
                            {
                                "type": "tool_use",
                                "id": "call_2",
                                "execution_id": format!("{exec_prefix}_2"),
                                "name": "read_file",
                                "input": {}
                            },
                            {
                                "type": "tool_use",
                                "id": "call_unattributed",
                                "name": "read_file",
                                "input": {}
                            }
                        ]
                    },
                    {
                        "role": "assistant",
                        "content": [
                            {
                                "type": "tool_use",
                                "id": "call_unattributed_next_msg",
                                "name": "read_file",
                                "input": {}
                            }
                        ]
                    }
                ]
            })
        };

        let sess_a = make_session("sess-a", "exec_a");
        let sess_b = make_session("sess-b", "exec_b");
        std::fs::write(sessions.join("sess-a.json"), sess_a.to_string()).expect("write sess-a");
        std::fs::write(sessions.join("sess-b.json"), sess_b.to_string()).expect("write sess-b");

        let probe_meta: SessionMetadata =
            serde_json::from_value(sess_a["metadata"].clone()).expect("probe metadata");
        let args = MetricsArgs::default();
        let mut probe = Collector::new(&args);
        assert!(
            probe
                .session(&sessions, probe_meta.clone())
                .expect("probe session")
        );
        let session_bytes = probe.retained_bytes;
        let mut transcript = Transcript::default();
        let signature = transcript
            .call("exec_a_1", &json!({"name":"read_file","input":{}}))
            .expect("read_file signature");
        let one_tool_bytes = Collector::retained_size(&ToolObservation {
            name: "read_file".to_string(),
            call_signature: signature,
            ..Default::default()
        })
        .expect("tool size");

        let mut rejected_collector = Collector::new(&args);
        rejected_collector.retention_limit = session_bytes - 1;
        assert!(
            !rejected_collector
                .session(&sessions, probe_meta)
                .expect("reject over-cap session")
        );
        let rejected_report = rejected_collector.finish().expect("finish rejected report");
        assert!(rejected_report.coverage.inspection_cap_reached);
        assert_eq!(rejected_report.overview.saved_documents, 0);
        assert!(rejected_report.workspace_ids.is_empty());
        assert_eq!(rejected_report.coverage.retained_bytes, 0);

        let mut collector = Collector::new(&args);
        collector.retention_limit = session_bytes + one_tool_bytes;
        collect_into(&mut collector, &sessions, &[], &[]).expect("collect into");
        let report = collector.finish().expect("finish report");

        assert!(report.coverage.inspection_cap_reached);
        assert_eq!(report.overview.saved_documents, 1);
        assert_eq!(report.unattributed_tool_receipts, 0);
        assert_eq!(
            report
                .tools
                .get("read_file")
                .map(|tool| tool.identified_executions),
            Some(1)
        );
        assert_eq!(report.coverage.skipped_after_cap.get("sessions"), Some(&1));
        assert_eq!(
            report.coverage.retained_bytes,
            session_bytes + one_tool_bytes
        );
        assert_eq!(
            report.coverage.retention_limit_bytes,
            session_bytes + one_tool_bytes
        );
        let header = format_human_header(&report);
        assert!(header.contains("skipped after cap: sessions=1"), "{header}");

        let since_args = MetricsArgs {
            since: Some("2026-11-29T00:00:00Z".parse::<DateTime<Utc>>().unwrap()),
            ..Default::default()
        };
        let mut since_collector = Collector::new(&since_args);
        since_collector.inspection_cap_reached = true;
        let mut transcript = Transcript::default();
        since_collector
            .session_tools(&sess_a, &workspace)
            .expect("session_tools after cap");
        since_collector
            .session_message_tools(&sess_a["messages"][0], None, &mut transcript)
            .expect("session_message_tools after cap");
        let since_report = since_collector.finish().expect("finish since report");
        assert!(transcript.names.is_empty());
        assert_eq!(since_report.unattributed_tool_receipts, 0);
        assert_eq!(
            since_report
                .coverage
                .gaps
                .get("legacy_tool_timestamp_unavailable"),
            None
        );
    }

    #[test]
    fn thread_cap_hit_does_not_inflate_runtime_thread_or_unlinked_counters() {
        let args = MetricsArgs::default();
        let root = Path::new("runtime");
        let workspace_one = PathBuf::from("/tmp/cw-stats-thread-cap-1");
        let workspace_two = PathBuf::from("/tmp/cw-stats-thread-cap-2");

        let make_thread = |id: &str, workspace: &Path| -> ThreadRecord {
            serde_json::from_value(json!({
                "id": id,
                "created_at": "2026-11-29T10:00:00Z",
                "updated_at": "2026-11-29T12:10:00Z",
                "model": "deepseek-chat",
                "workspace": workspace,
                "mode": "agent",
                "allow_shell": false,
                "trust_mode": false,
                "auto_approve": false
            }))
            .expect("thread record")
        };

        let thread_one = make_thread("thread-1", &workspace_one);
        let thread_two = make_thread("thread-2", &workspace_two);

        let mut probe = Collector::new(&args);
        probe
            .thread(root, thread_one.clone())
            .expect("probe thread 1");
        let first_thread_bytes = probe.retained_bytes;

        let mut collector = Collector::new(&args);
        collector.retention_limit = first_thread_bytes;
        collector.thread(root, thread_one).expect("admit thread 1");
        collector.thread(root, thread_two).expect("reject thread 2");
        let report = collector.finish().expect("finish report");

        assert!(report.coverage.inspection_cap_reached);
        assert_eq!(
            report.coverage.gaps.get("inspection_limit_reached"),
            Some(&1)
        );
        assert_eq!(report.overview.runtime_threads, 1);
        assert_eq!(report.coverage.unlinked_runtime_threads, 1);
        assert_eq!(report.workspace_ids.len(), 1);
        assert_eq!(report.coverage.retained_bytes, first_thread_bytes);
        assert_eq!(report.coverage.retention_limit_bytes, first_thread_bytes);
    }

    #[test]
    fn visit_diagnostic_records_while_short_circuits_immediately_on_break() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("runtime");
        let threads_dir = root.join("threads");
        let turns_dir = root.join("turns");
        let items_dir = root.join("items");
        let events_dir = root.join("events");
        std::fs::create_dir_all(&threads_dir).expect("threads dir");
        std::fs::create_dir_all(&turns_dir).expect("turns dir");
        std::fs::create_dir_all(&items_dir).expect("items dir");
        std::fs::create_dir_all(&events_dir).expect("events dir");

        let workspace = temp.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace dir");
        let write_thread = |id: &str| {
            let payload = json!({
                "id": id,
                "created_at": "2026-11-29T10:00:00Z",
                "updated_at": "2026-11-29T12:10:00Z",
                "model": "deepseek-chat",
                "workspace": workspace,
                "mode": "agent",
                "allow_shell": false,
                "trust_mode": false,
                "auto_approve": false
            });
            std::fs::write(threads_dir.join(format!("{id}.json")), payload.to_string())
                .expect("write thread");
        };
        write_thread("thread-1");
        write_thread("thread-2");
        std::fs::write(threads_dir.join("thread-3.json"), "{not-valid-json")
            .expect("write corrupt thread");
        std::fs::write(turns_dir.join("turn-1.json"), "{not-valid-json")
            .expect("write corrupt turn");

        let store = RuntimeThreadStore::open_read_only(root.clone())
            .expect("open read-only store")
            .expect("store exists");
        let mut visited = 0usize;
        store
            .visit_diagnostic_records_while(|record| {
                visited += 1;
                assert!(record.is_ok(), "first sorted record should parse cleanly");
                Ok(std::ops::ControlFlow::Break(()))
            })
            .expect("visit with early break");
        assert_eq!(visited, 1);

        let args = MetricsArgs::default();
        let thread_one: ThreadRecord = serde_json::from_str(
            &std::fs::read_to_string(threads_dir.join("thread-1.json")).expect("read thread-1"),
        )
        .expect("parse thread-1");
        let mut probe = Collector::new(&args);
        probe.thread(&root, thread_one).expect("probe thread-1");
        let first_thread_bytes = probe.retained_bytes;

        let empty_sessions = temp.path().join("sessions");
        let mut collector = Collector::new(&args);
        collector.retention_limit = first_thread_bytes;
        collect_into(&mut collector, &empty_sessions, &[events_dir], &[])
            .expect("collect runtime store");
        let report = collector.finish().expect("finish report");

        assert!(report.coverage.inspection_cap_reached);
        assert_eq!(report.overview.runtime_threads, 1);
        assert_eq!(
            report.coverage.skipped_after_cap.get("runtime_records"),
            Some(&1)
        );
        assert_eq!(report.coverage.gaps.get("runtime_record_unreadable"), None);
    }

    #[test]
    fn fleet_replay_cap_sets_inspection_cap_reached_and_preserves_partial_tasks() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("workspace");
        let fleet_dir = workspace.join(".codewhale");
        std::fs::create_dir_all(&fleet_dir).expect("fleet dir");
        std::fs::write(fleet_dir.join("fleet.lock"), b"").expect("fleet lock");

        let run_record = json!({
            "record": "run_created",
            "run": {
                "id": "run-1",
                "name": "smoke",
                "status": "running",
                "task_specs": [
                    {
                        "id": "task-1",
                        "name": "review",
                        "instructions": "review change",
                        "worker": { "role": "reviewer" }
                    },
                    {
                        "id": "task-2",
                        "name": "implement",
                        "instructions": "implement change",
                        "worker": { "role": "implement" }
                    }
                ],
                "created_at": "2026-11-29T10:00:00Z"
            }
        });
        let task_one_record = json!({
            "record": "task_enqueued",
            "entry": {
                "run_id": "run-1",
                "task_id": "task-1",
                "priority": 0,
                "enqueued_at": "2026-11-29T10:00:01Z"
            }
        });
        let task_two_record = json!({
            "record": "task_enqueued",
            "entry": {
                "run_id": "run-1",
                "task_id": "task-2",
                "priority": 0,
                "enqueued_at": "2026-11-29T10:00:02Z"
            }
        });

        let rec_run: codewhale_engine::fleet::ledger::FleetLedgerRecord =
            serde_json::from_value(run_record.clone()).expect("run record");
        let rec_task_one: codewhale_engine::fleet::ledger::FleetLedgerRecord =
            serde_json::from_value(task_one_record.clone()).expect("task 1 record");
        let _rec_task_two: codewhale_engine::fleet::ledger::FleetLedgerRecord =
            serde_json::from_value(task_two_record.clone()).expect("task 2 record");
        let replay_limit = serde_json::to_vec(&rec_run).expect("serialize run").len()
            + serde_json::to_vec(&rec_task_one)
                .expect("serialize task 1")
                .len();

        std::fs::write(
            fleet_dir.join("fleet.jsonl"),
            format!("{run_record}\n{task_one_record}\n{task_two_record}\n"),
        )
        .expect("write fleet ledger");

        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        collector.fleet_replay_limit = replay_limit;
        collector.fleet(&workspace).expect("partial fleet replay");
        let report = collector.finish().expect("finish report");

        assert!(report.coverage.inspection_cap_reached);
        assert_eq!(
            report
                .coverage
                .gaps
                .get("fleet_replay_inspection_limit_reached"),
            Some(&1)
        );
        assert_eq!(
            report
                .coverage
                .gaps
                .get("fleet_replay_unavailable_or_inspection_limit"),
            None
        );
        assert_eq!(
            report.coverage.skipped_after_cap.get("fleet_workspaces"),
            Some(&1)
        );
        assert_eq!(
            report.roles.get("reviewer").map(|role| role.recorded_tasks),
            Some(1)
        );
        assert!(!report.roles.contains_key("implement"));
    }

    #[test]
    fn audit_compaction_skips_undated_rows_under_since_and_records_gap() {
        let args = MetricsArgs {
            since: Some("2026-11-29T00:00:00Z".parse::<DateTime<Utc>>().unwrap()),
            ..Default::default()
        };
        let mut collector = Collector::new(&args);
        let undated = json!({
            "event": "compaction.completed",
            "details": {
                "session_id": "sess-1",
                "compaction_id": "cmp-undated",
                "messages_before": 30,
                "messages_after": 10
            }
        });
        collector
            .audit_compaction(&undated)
            .expect("skip undated audit compaction");
        let report = collector.finish().expect("finish report");
        assert_eq!(report.compaction.completed_items, 0);
        assert_eq!(
            report
                .coverage
                .gaps
                .get("audit_compaction_timestamp_unavailable"),
            Some(&1)
        );
    }

    #[test]
    fn legacy_reported_reason_deduplicates_without_source_conflict() {
        let dispatched_at = "2026-11-29T10:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let route = codewhale_engine::cost_status::EffectiveRouteEnvelope::capture_observed(
            codewhale_config::ProviderKind::Deepseek,
            "deepseek",
            "deepseek-chat",
            Some("https://api.deepseek.com/v1"),
            dispatched_at,
        );
        let usage = serde_json::from_value(json!({
            "input_tokens": 100,
            "output_tokens": 40
        }))
        .expect("usage");
        let record = codewhale_engine::cost_status::NativeUsageSource::capture(
            "src-legacy-reported-reason",
            codewhale_engine::cost_status::UsageSpendOwner::Primary,
        )
        .reported(&route, &usage)
        .persisted();
        let fresh = UsageSourceContribution::for_record(&record);
        let mut legacy_json = serde_json::to_value(&fresh).expect("serialize contribution");
        legacy_json["record"]["settlement"]["reason"] = json!("success_without_usage");
        let legacy: UsageSourceContribution =
            serde_json::from_value(legacy_json).expect("decode legacy contribution");

        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        collector.source(legacy).expect("legacy source");
        collector.source(fresh).expect("fresh source");
        let report = collector.finish().expect("finish report");
        assert_eq!(report.coverage.source_conflicts, 0);
        assert_eq!(report.coverage.source_copies_deduplicated, 1);
        assert_eq!(
            report
                .accounting
                .as_ref()
                .map(|usage| usage.reported_usage_sources),
            Some(1)
        );
    }

    #[test]
    fn fleet_roles_take_usage_and_cost_from_the_worker_saved_session() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("workspace");
        let fleet_dir = workspace.join(".codewhale");
        std::fs::create_dir_all(&fleet_dir).expect("fleet dir");
        std::fs::write(fleet_dir.join("fleet.lock"), b"").expect("fleet lock");

        let dispatched_at = "2026-11-29T10:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let route = |model: &str| {
            codewhale_engine::cost_status::EffectiveRouteEnvelope::capture_observed(
                codewhale_config::ProviderKind::Deepseek,
                "deepseek",
                model,
                Some("https://api.deepseek.com/v1"),
                dispatched_at,
            )
        };
        let contribution = |route: &codewhale_engine::cost_status::EffectiveRouteEnvelope,
                            source: &str,
                            input: u64,
                            output: u64| {
            let usage = serde_json::from_value(json!({
                "input_tokens": input,
                "output_tokens": output
            }))
            .expect("usage");
            UsageSourceContribution::for_record(
                &codewhale_engine::cost_status::NativeUsageSource::capture(
                    source,
                    codewhale_engine::cost_status::UsageSpendOwner::Primary,
                )
                .reported(route, &usage)
                .persisted(),
            )
        };
        let session = |id: &str, source: UsageSourceContribution| {
            let mut metadata: SessionMetadata = serde_json::from_value(json!({
                "id": id,
                "title": id,
                "created_at": "2026-11-29T10:00:00Z",
                "updated_at": "2026-11-29T10:05:00Z",
                "message_count": 2,
                "total_tokens": 140,
                "model": "deepseek-chat",
                "workspace": workspace
            }))
            .expect("metadata");
            metadata
                .cost
                .accounted_usage_sources
                .insert(source.record.source_id.clone(), source);
            metadata
        };
        let priced = route("deepseek-chat");
        let reviewer_source = contribution(&priced, "src-review", 100, 40);
        assert!(reviewer_source.usd > 0.0 && reviewer_source.cny > 0.0);
        let implement_source = contribution(&route("unpriced-test-model"), "src-implement", 30, 10);
        assert!(implement_source.unpriced > 0 && implement_source.cny_unpriced > 0);
        let planner_source = UsageSourceContribution::for_record(
            &codewhale_engine::cost_status::NativeUsageSource::capture(
                "src-planner",
                codewhale_engine::cost_status::UsageSpendOwner::Primary,
            )
            .prepare(
                &priced,
                &serde_json::from_value(json!({"input_tokens": 0, "output_tokens": 0}))
                    .expect("zero usage"),
                ProviderUsageCoverage::Reported,
                codewhale_engine::cost_status::RuntimeUsageMissingReason::SuccessWithoutUsage,
            )
            .persisted(),
        );
        let mut local = route("deepseek-chat");
        local.billing_mode = codewhale_engine::cost_status::RouteBillingMode::Local;

        let task = |id: &str, role: &str| json!({"id": id, "name": id, "instructions": id, "worker": { "role": role }});
        let mut ledger = vec![json!({
            "record": "run_created",
            "run": {
                "id": "run-1",
                "name": "smoke",
                "status": "running",
                "task_specs": [
                    task("task-1", "reviewer"),
                    task("task-2", "implement"),
                    task("task-3", "reviewer"),
                    task("task-4", "planner"),
                    task("task-5", "local"),
                    task("task-6", "mixed")
                ],
                "created_at": "2026-11-29T10:00:00Z"
            }
        })];
        for (task_id, session_id) in [
            ("task-1", "sess-review"),
            ("task-2", "sess-implement"),
            ("task-3", "sess-implement"),
            ("task-4", "sess-planner"),
            ("task-5", "sess-local"),
            ("task-6", "sess-mixed"),
        ] {
            ledger.push(json!({
                "record": "task_enqueued",
                "entry": {
                    "run_id": "run-1",
                    "task_id": task_id,
                    "priority": 0,
                    "enqueued_at": "2026-11-29T10:00:01Z"
                }
            }));
            ledger.push(json!({
                "record": "receipt_recorded",
                "receipt": {
                    "run_id": "run-1",
                    "task_id": task_id,
                    "worker_id": "worker-1",
                    "completed_at": "2026-11-29T10:04:00Z",
                    "result": "pass",
                    "saved_session_id": session_id
                }
            }));
        }
        let ledger = ledger
            .iter()
            .map(|record| format!("{record}\n"))
            .collect::<String>();
        std::fs::write(fleet_dir.join("fleet.jsonl"), ledger).expect("write fleet ledger");

        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        for (id, source) in [
            ("sess-review", reviewer_source.clone()),
            ("sess-implement", implement_source),
            ("sess-planner", planner_source),
            ("sess-local", contribution(&local, "src-local", 50, 20)),
        ] {
            collector
                .session(temp.path(), session(id, source))
                .expect("saved session");
        }
        let mut mixed_session = session(
            "sess-mixed",
            contribution(&priced, "src-mixed-priced", 20, 5),
        );
        let mixed_unpriced =
            contribution(&route("unpriced-test-model"), "src-mixed-unpriced", 7, 3);
        mixed_session
            .cost
            .accounted_usage_sources
            .insert(mixed_unpriced.record.source_id.clone(), mixed_unpriced);
        collector
            .session(temp.path(), mixed_session)
            .expect("mixed saved session");
        collector.fleet(&workspace).expect("fleet replay");
        let report = collector.finish().expect("finish report");

        let reviewer = &report.roles["reviewer"];
        assert_eq!(reviewer.recorded_tasks, 2);
        assert_eq!(reviewer.usage_report_samples, Some(1));
        assert_eq!(reviewer.input_tokens_known, Some(100));
        assert_eq!(reviewer.output_tokens_known, Some(40));
        assert_eq!(reviewer.known_cost_usd, Some(reviewer_source.usd));
        assert_eq!(reviewer.known_cost_cny, Some(reviewer_source.cny));
        let implement = &report.roles["implement"];
        assert_eq!(implement.recorded_tasks, 1);
        assert_eq!(implement.usage_report_samples, Some(1));
        assert_eq!(implement.input_tokens_known, Some(30));
        assert_eq!(implement.output_tokens_known, Some(10));
        assert_eq!(implement.known_cost_usd, None);
        assert_eq!(implement.known_cost_cny, None);
        assert_eq!(
            report.coverage.gaps.get("fleet_saved_session_shared"),
            Some(&1)
        );
        let planner = &report.roles["planner"];
        assert_eq!(planner.recorded_tasks, 1);
        assert_eq!(planner.usage_report_samples, None);
        assert_eq!(planner.input_tokens_known, None);
        assert_eq!(planner.known_cost_usd, None);
        let local = &report.roles["local"];
        assert_eq!(local.input_tokens_known, Some(50));
        assert_eq!((local.known_cost_usd, local.known_cost_cny), (None, None));
        let mixed = &report.roles["mixed"];
        assert_eq!(mixed.usage_report_samples, Some(1));
        assert_eq!(mixed.input_tokens_known, Some(27));
        assert_eq!(mixed.output_tokens_known, Some(8));
        assert_eq!((mixed.known_cost_usd, mixed.known_cost_cny), (None, None));

        let mut bare = session("sess-review", reviewer_source.clone());
        bare.cost.accounted_usage_sources.clear();
        let mut collector = Collector::new(&args);
        collector
            .session(temp.path(), bare)
            .expect("session without sources");
        let source_key = format!(
            "{}:{}",
            usage_source_fingerprint(&reviewer_source.record.source_id),
            reviewer_source
                .record
                .settlement
                .as_ref()
                .expect("settled source")
                .lineage()
        );
        let unlinked_bytes = collector.retained_bytes
            + Collector::retained_size(&SourceEntry {
                contribution: reviewer_source.clone(),
                conflict: false,
            })
            .expect("source size");
        let link_bytes = Collector::retained_size(&(&"sess-review".to_string(), &source_key))
            .expect("link size");
        let mut collector = Collector::new(&args);
        collector
            .session(temp.path(), session("sess-review", reviewer_source.clone()))
            .expect("unbounded reviewer session");
        assert_eq!(collector.retained_bytes, unlinked_bytes + link_bytes);
        assert_eq!(
            collector.session_sources["sess-review"],
            BTreeSet::from([source_key])
        );
        let mut collector = Collector::new(&args);
        collector.retention_limit = unlinked_bytes + link_bytes - 1;
        collector
            .session(temp.path(), session("sess-review", reviewer_source.clone()))
            .expect("capped reviewer session");
        assert_eq!(collector.sources.len(), 1);
        assert!(collector.session_sources.is_empty());
        assert!(collector.inspection_cap_reached);

        let mut collector = Collector::new(&args);
        collector.retention_limit =
            Collector::retained_size(&"reviewer".to_string()).expect("role size");
        collector.fleet(&workspace).expect("capped fleet replay");
        let report = collector.finish().expect("finish capped report");
        assert!(report.roles.is_empty());
        assert!(report.coverage.inspection_cap_reached);
        assert_eq!(
            report.coverage.skipped_after_cap.get("fleet_workspaces"),
            Some(&1)
        );

        let project_args = MetricsArgs {
            project: Some(workspace.clone()),
            ..Default::default()
        };
        let mut collector = Collector::new(&project_args);
        collector
            .session(temp.path(), session("sess-review", reviewer_source))
            .expect("project reviewer session");
        collector.fleet(&workspace).expect("project fleet replay");
        let report = collector.finish().expect("finish project report");
        assert_eq!(report.roles["reviewer"].usage_report_samples, None);
        assert_eq!(report.roles["reviewer"].known_cost_usd, None);
    }

    #[test]
    fn role_line_shows_linked_usage_or_unavailable() {
        let mut role = RoleReport {
            recorded_tasks: 12,
            ..Default::default()
        };
        role.task_states.insert("completed".to_string(), 12);
        assert_eq!(
            role_line("reviewer", &role),
            "Role \"reviewer\": 12 observed tasks; states {\"completed\":12}; source-linked cost/usage unavailable; recovery rate unavailable."
        );
        role.usage_report_samples = Some(9);
        role.input_tokens_known = Some(120_400);
        role.output_tokens_known = Some(8_800);
        role.known_cost_usd = Some(0.0412);
        assert_eq!(
            role_line("reviewer", &role),
            "Role \"reviewer\": 12 observed tasks; states {\"completed\":12}; usage from 9 of 12 tasks: 120400 input, 8800 output; USD 0.041200, CNY unknown; recovery rate unavailable."
        );
    }

    #[test]
    fn model_line_shows_cache_and_reasoning_or_unknown() {
        let cached = MoneyUsage {
            known_subtotal_usd: 0.4123,
            input_tokens_known: 1_204_331,
            output_tokens_known: 88_210,
            cache_read_tokens_known: Some(1_012_004),
            cache_write_tokens_known: Some(3_120),
            reasoning_tokens_known: Some(40_112),
            cache_hit_percent_of_reported_subset: Some(84.04),
            ..Default::default()
        };
        assert_eq!(
            model_line("deepseek-v4", &cached),
            "Model \"deepseek-v4\": USD 0.412300, CNY 0.000000; 1204331 input, 88210 output; cache read 1012004 (hit 84.0% of reported subset), cache write 3120, reasoning 40112; unknown USD/CNY sources 0/0."
        );

        let unreported = MoneyUsage {
            input_tokens_known: 10,
            output_tokens_known: 5,
            usd_price_unknown_sources: 1,
            cny_price_unknown_sources: 1,
            ..Default::default()
        };
        assert_eq!(
            model_line("local", &unreported),
            "Model \"local\": USD 0.000000, CNY 0.000000; 10 input, 5 output; cache read unknown (hit unknown of reported subset), cache write unknown, reasoning unknown; unknown USD/CNY sources 1/1."
        );
    }
}

#[cfg(test)]
mod extra_tests;
