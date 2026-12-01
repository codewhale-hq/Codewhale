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
}

impl InspectionCoverage {
    pub(super) fn gap(&mut self, kind: &str) {
        let count = self.gaps.entry(kind.to_string()).or_default();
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
    pub exact_error_signature_recovery_rate: Option<f64>,
    pub failure_rate_percent: Option<f64>,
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
    pub latest_prepared_request_components: Option<Value>,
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

struct Collector<'a> {
    args: &'a MetricsArgs,
    report: StatsReport,
    sources: BTreeMap<String, BTreeMap<u64, SourceEntry>>,
    tools: BTreeMap<String, ToolObservation>,
    threads: BTreeMap<String, ThreadScope>,
    turns: BTreeMap<String, TurnScope>,
    workspaces: BTreeSet<PathBuf>,
    matched_session_ids: BTreeSet<String>,
    session_tokens: Vec<u64>,
    retained_bytes: usize,
    retention_limit: usize,
    inspection_cap_reached: bool,
    compaction_items: BTreeSet<String>,
    compaction_details: BTreeSet<String>,
    compaction_identities: BTreeSet<String>,
    compaction_usage_identities: BTreeSet<String>,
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
            "compaction source-to-money linkage",
            "Fleet role-to-native-money linkage",
            "Fleet worker/run attempt lifecycle and recovery linkage",
        ] {
            report.coverage.unknown_fields.insert(field.to_string());
        }
        Self {
            args,
            report,
            sources: BTreeMap::new(),
            tools: BTreeMap::new(),
            threads: BTreeMap::new(),
            turns: BTreeMap::new(),
            workspaces: BTreeSet::new(),
            matched_session_ids: BTreeSet::new(),
            session_tokens: Vec::new(),
            retained_bytes: 0,
            retention_limit: SESSION_METADATA_READ_LIMIT,
            inspection_cap_reached: false,
            compaction_items: BTreeSet::new(),
            compaction_details: BTreeSet::new(),
            compaction_identities: BTreeSet::new(),
            compaction_usage_identities: BTreeSet::new(),
        }
    }

    fn retain<T: Serialize>(&mut self, value: &T) -> Result<bool> {
        if self.inspection_cap_reached {
            return Ok(false);
        }
        let size = serde_json::to_vec(value)?
            .len()
            .checked_add(128)
            .context("Stats retained size overflow")?;
        let next = self.retained_bytes.checked_add(size);
        if next.is_none_or(|total| total > self.retention_limit) {
            self.inspection_cap_reached = true;
            self.report.coverage.inspection_cap_reached = true;
            self.report.coverage.gap("inspection_limit_reached");
            return Ok(false);
        }
        self.retained_bytes = next.unwrap_or(self.retention_limit);
        Ok(true)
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

    fn source(&mut self, contribution: UsageSourceContribution) -> Result<()> {
        if self.inspection_cap_reached {
            return Ok(());
        }
        if contribution.validate().is_err() {
            self.report.coverage.gap("invalid_source_contribution");
            return Ok(());
        }
        let record = &contribution.record;
        let Some(revision) = record.settlement.as_ref() else {
            self.report.coverage.gap("legacy_unidentified_source");
            return Ok(());
        };
        if !self.in_window(record.usage.route.dispatched_at) {
            return Ok(());
        }
        if self.args.project.is_some() {
            checked_sum(
                &mut self.report.coverage.project_ownership_ambiguous_sources,
                1,
            )?;
            return Ok(());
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
                return Ok(());
            }
            self.sources.entry(key).or_default().insert(revision, entry);
        }
        Ok(())
    }

    fn session(&mut self, root: &Path, metadata: SessionMetadata) -> Result<()> {
        if self.inspection_cap_reached
            || !self.in_project(Some(&metadata.workspace))
            || !self.in_window(metadata.updated_at)
        {
            return Ok(());
        }
        self.remember_workspace(&metadata.workspace)?;
        if self.inspection_cap_reached {
            return Ok(());
        }
        if !self.retain(&metadata.total_tokens)? {
            return Ok(());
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
        if display_valid && !self.retain(&display)? {
            return Ok(());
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
        for contribution in metadata.cost.accounted_usage_sources.into_values() {
            if self.inspection_cap_reached {
                break;
            }
            self.source(contribution)?;
        }
        Ok(())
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
        self.remember_workspace(&thread.workspace)?;
        if self.inspection_cap_reached {
            return Ok(());
        }
        checked_sum(&mut self.report.overview.runtime_threads, 1)?;
        if thread.session_id.is_none() {
            checked_sum(&mut self.report.coverage.unlinked_runtime_threads, 1)?;
        }
        let row = ThreadScope {
            workspace: thread.workspace,
        };
        if !self.retain(&row)? {
            return Ok(());
        }
        self.threads.insert(scoped(root, &thread.id), row);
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
        if let Some(old) = self.tools.get_mut(&key) {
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
        if self.inspection_cap_reached || event.event != "item.completed" {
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
        self.compaction_details.insert(key.clone());
        if let Some(cid) = event
            .payload
            .pointer("/item/metadata/compaction_id")
            .and_then(Value::as_str)
        {
            self.compaction_identities
                .insert(format!("{}:{cid}", event.thread_id));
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

    fn audit_compaction(&mut self, value: &Value) -> Result<()> {
        if self.inspection_cap_reached {
            return Ok(());
        }
        let event = value.get("event").and_then(Value::as_str).unwrap_or("");
        if !matches!(event, "compaction.completed" | "context.compaction") {
            return Ok(());
        }
        let ts = super::parse_ts_field(value, "ts");
        if let Some(cutoff) = self.args.since
            && ts.is_some_and(|t| t < cutoff)
        {
            return Ok(());
        }
        if self.args.project.is_some() {
            let session_id = value.pointer("/details/session_id").and_then(Value::as_str);
            if session_id.is_none_or(|id| !self.matched_session_ids.contains(id)) {
                return Ok(());
            }
        }
        let identity = super::compaction_receipt_identity(value, false);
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
            if let Some(id) = identity {
                if !self.retain(&id)? {
                    return Ok(());
                }
                self.compaction_usage_identities.insert(id);
            }
            optional_sum(
                &mut self.report.compaction.summarizer_input_tokens_known,
                input,
            )?;
            optional_sum(
                &mut self.report.compaction.summarizer_output_tokens_known,
                output,
            )?;
        }
        Ok(())
    }

    fn session_tools(&mut self, value: &Value, metadata: &SessionMetadata) -> Result<()> {
        use codewhale_runtime::session_tree::{SessionEntryKind, SessionJournal};
        if !self.in_project(Some(&metadata.workspace)) {
            return Ok(());
        }
        let mut names = BTreeMap::new();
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
                if let SessionEntryKind::Message { message } = entry.kind.as_ref() {
                    self.session_message_tools(
                        &serde_json::to_value(message)?,
                        Some(entry.created_at),
                        &mut names,
                    )?;
                }
            }
            return Ok(());
        }
        if let Some(messages) = value.get("messages").and_then(Value::as_array) {
            for message in messages {
                self.session_message_tools(message, None, &mut names)?;
            }
        }
        Ok(())
    }

    fn session_message_tools(
        &mut self,
        message: &Value,
        timestamp: Option<DateTime<Utc>>,
        names: &mut BTreeMap<String, String>,
    ) -> Result<()> {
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
        for block in message
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    if let Some(execution) = block.get("execution_id").and_then(Value::as_str) {
                        let name = label(
                            block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown"),
                        );
                        names.insert(execution.to_string(), name.clone());
                        if include {
                            self.tool(
                                Some(execution),
                                ToolObservation {
                                    name,
                                    ..Default::default()
                                },
                            )?;
                        }
                    } else if include {
                        checked_sum(&mut self.report.unattributed_tool_receipts, 1)?;
                    }
                }
                Some("tool_result") if include => {
                    let execution = block.get("execution_id").and_then(Value::as_str);
                    let name = execution
                        .and_then(|id| names.get(id))
                        .cloned()
                        .unwrap_or_else(|| "unknown".to_string());
                    let content = block.get("content").and_then(Value::as_str);
                    let outcome = block
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .map(|error| !error);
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
        if !self.in_project(Some(workspace)) {
            return Ok(());
        }
        let mut state = FleetLedgerState::default();
        let mut replay_bytes = 0usize;
        let result = FleetLedger::visit_diagnostic_records(workspace, |record| {
            let record = record?;
            replay_bytes = replay_bytes
                .checked_add(serde_json::to_vec(&record)?.len())
                .context("Stats Fleet inspection size overflow")?;
            if replay_bytes > SESSION_METADATA_READ_LIMIT {
                bail!("Stats Fleet replay exceeds the bounded inspection limit");
            }
            apply_record(&mut state, record);
            Ok(())
        });
        if result.is_err() {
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
                break;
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
            if key != usage_source_fingerprint(&record.source_id) {
                self.report.coverage.gap("runtime_source_key_mismatch");
                continue;
            }
            self.source(UsageSourceContribution::for_record(&record))?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<StatsReport> {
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
            if row.truncated == Some(true) {
                checked_sum(&mut report.truncated_samples, 1)?;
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
            let judged = report.successful_executions + report.failed_executions;
            report.failure_rate_percent =
                (judged > 0).then(|| 100.0 * report.failed_executions as f64 / judged as f64);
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
    if let Some(workspace) = &args.project {
        collector.remember_workspace(workspace)?;
    }
    match SessionManager::open_read_only(sessions.to_path_buf()) {
        Ok(Some(manager)) => {
            for entry in std::fs::read_dir(manager.sessions_dir())? {
                if collector.inspection_cap_reached {
                    break;
                }
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(_) => {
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
                let metadata = match manager.load_usage_metadata(id) {
                    Ok(metadata) => metadata,
                    Err(_) => {
                        collector
                            .report
                            .coverage
                            .gap("session_metadata_or_accounting_unreadable");
                        continue;
                    }
                };
                let matches_session = collector.in_project(Some(&metadata.workspace))
                    && collector.in_window(metadata.updated_at);
                if matches_session {
                    match super::read_diagnostic_json(&entry.path()) {
                        Ok(value) => {
                            if value.get("schema_version").and_then(Value::as_u64).is_some_and(|version| version > u64::from(codewhale_engine::session_manager::CURRENT_SESSION_SCHEMA_VERSION)) {
                                collector.report.coverage.gap("session_schema_unsupported");
                                continue;
                            }
                            collector.session_tools(&value, &metadata)?;
                        }
                        Err(_) => collector
                            .report
                            .coverage
                            .gap("session_tool_projection_unreadable"),
                    }
                }
                collector.session(manager.sessions_dir(), metadata)?;
            }
        }
        Ok(None) => {}
        Err(_) => collector.report.coverage.gap("session_store_unreadable"),
    }
    let mut roots = BTreeSet::new();
    for directory in events {
        if collector.inspection_cap_reached {
            break;
        }
        let Some(root) = directory.parent() else {
            collector.report.coverage.gap("runtime_root_unavailable");
            continue;
        };
        if !roots.insert(path_id(root)) {
            continue;
        }
        match RuntimeThreadStore::open_read_only(root.to_path_buf()) {
            Ok(Some(store)) => {
                store.visit_diagnostic_records(|record| {
                    if collector.inspection_cap_reached {
                        return Ok(());
                    }
                    match record {
                        Ok(record) => collector.runtime(root, record),
                        Err(_) => {
                            collector.report.coverage.gap("runtime_record_unreadable");
                            Ok(())
                        }
                    }
                })?;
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
    for root in audit_roots {
        if collector.inspection_cap_reached {
            break;
        }
        for name in ["audit.log.1", "audit.log"] {
            if collector.inspection_cap_reached {
                break;
            }
            let path = root.join(name);
            let Ok(file) = super::open_diagnostic_file(&path) else {
                continue;
            };
            for raw_line in super::diagnostic_lines(file) {
                if collector.inspection_cap_reached {
                    break;
                }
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
            }
        }
    }
    let workspaces = collector.workspaces.iter().cloned().collect::<Vec<_>>();
    for workspace in workspaces {
        if collector.inspection_cap_reached {
            break;
        }
        collector.fleet(&workspace)?;
    }
    collector.finish()
}

fn format_human_header(report: &StatsReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    if report.coverage.inspection_cap_reached {
        let _ = writeln!(
            out,
            "Warning: partial report — retained inspection index reached the 16 MiB cap; remaining records were skipped without evicting collected evidence (narrow --days, --since, or --project)."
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
        "Latest prepared-request components: unavailable; no layer estimate is inferred from prefix hashes."
    );
    for (name, tool) in &report.tools {
        println!(
            "Tool {}: {} identified executions, {} success, {} failure, {} unknown outcomes; retained-text token estimate {} ({} samples).",
            serde_json::to_string(name).unwrap_or_default(),
            tool.identified_executions,
            tool.successful_executions,
            tool.failed_executions,
            tool.unknown_outcomes,
            optional_count(tool.retained_text_token_estimate_known),
            tool.retained_text_samples
        );
    }
    match (
        report.compaction.summarizer_input_tokens_known,
        report.compaction.summarizer_output_tokens_known,
    ) {
        (Some(input), Some(output)) => {
            println!(
                "Compaction: {} completed observations; summarizer {} input / {} output tokens; attributable cost and dropped-history tokens unavailable.",
                report.compaction.completed_items, input, output
            );
        }
        _ => {
            println!(
                "Compaction: {} completed observations; summarizer usage, attributable cost and dropped-history tokens unavailable.",
                report.compaction.completed_items
            );
        }
    }
    for (name, role) in &report.roles {
        println!(
            "Role {}: {} observed tasks; states {}; source-linked cost/usage and recovery rate unavailable.",
            serde_json::to_string(name).unwrap_or_default(),
            role.recorded_tasks,
            serde_json::to_string(&role.task_states).unwrap_or_default()
        );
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
        names: &mut BTreeMap<String, String>,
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
            .session_message_tools(&call, None, names)
            .expect("record tool_use");
        collector
            .session_message_tools(&result, None, names)
            .expect("record tool_result");
    }

    #[test]
    fn failed_tool_result_populates_command_exit_failure_category() {
        let args = MetricsArgs::default();
        let mut collector = Collector::new(&args);
        let mut names = BTreeMap::new();
        record_session_tool_pair(
            &mut collector,
            &mut names,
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
        let mut names = BTreeMap::new();
        for (id, flag) in [
            ("ok", Some(json!(false))),
            ("legacy", None),
            ("null", Some(Value::Null)),
            ("str", Some(json!("yes"))),
        ] {
            record_session_tool_pair(&mut collector, &mut names, id, "read_file", flag, "hello");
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
            record_session_tool_pair(&mut collector, &mut names, id, "read_file", None, "hello");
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
        let mut names = BTreeMap::new();
        record_session_tool_pair(
            &mut collector,
            &mut names,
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
        let mut names = BTreeMap::new();
        record_session_tool_pair(
            &mut collector,
            &mut names,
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
        let mut names = BTreeMap::new();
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
            .session_message_tools(&call, None, &mut names)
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
        let mut names = BTreeMap::new();
        for idx in 0..10 {
            record_session_tool_pair(
                &mut collector,
                &mut names,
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
