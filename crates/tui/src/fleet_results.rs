use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail, ensure};
use codewhale_app_server::fleet_preview::{self, Preview};
use codewhale_command_contract::fleet_lane::{FleetHistory, FleetReview, FleetReviewKind};
use codewhale_config::private_directory::PrivateDirectory;
use codewhale_engine::fleet::build::history::BuildRecord;
use codewhale_engine::fleet::ledger::{FleetLedger, FleetLedgerState, FleetTaskLedgerStatus};
use codewhale_engine::fleet::manager::FleetCheckCounts;
use codewhale_lane::control::{MAX_DETAIL_LINE_CHARS, sanitize_label};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_protocol::fleet::{
    FleetArtifactKind, FleetCompletion, FleetReceipt, FleetRun, FleetRunStatus, FleetScorerSpec,
    FleetTaskSpec, FleetVerification,
};
use codewhale_runtime::hashing::sha256_hex;
use codewhale_runtime::runtime_control::owner_work;

const PREVIEW_LIMIT: usize = 64 * 1024;
const REVIEW_LIMIT: usize = 256 * 1024;

fn selection_key(workspace: &Path) -> Result<String> {
    let resolved = workspace.canonicalize()?;
    Ok(sha256_hex(resolved.as_os_str().as_encoded_bytes()))
}

fn state_path() -> Result<PathBuf> {
    Ok(codewhale_config::codewhale_home()?.join("fleet-selection"))
}

fn read_saved(key: &str) -> Result<Option<String>> {
    let dir = state_path()?;
    if !dir.try_exists()? {
        return Ok(None);
    }
    let Some(file) = PrivateDirectory::inspect(&dir)?.open_owned_file_for_read(key)? else {
        return Ok(None);
    };
    let mut value = String::new();
    file.take(1025).read_to_string(&mut value)?;
    ensure!(value.len() <= 1024 && !value.is_empty(), "Fleet · {key}");
    Ok(Some(value))
}

pub(crate) fn selected_run(workspace: &Path) -> Result<Option<String>> {
    read_saved(&selection_key(workspace)?)
}

fn select(workspace: &Path, id: &str) -> Result<()> {
    ensure!(!id.is_empty() && id.len() <= 1024, "Fleet · run_id");
    PrivateDirectory::admit(&state_path()?)?.write_owned_file(
        &selection_key(workspace)?,
        id.as_bytes(),
        true,
    )
}

fn build_key(workspace: &Path, run_id: &str) -> Result<String> {
    Ok(format!(
        "{}-{}",
        selection_key(workspace)?,
        sha256_hex(run_id.as_bytes())
    ))
}

pub(crate) async fn remember_build(
    workspace: PathBuf,
    preview: &codewhale_app_server::fleet_preview::Preview,
) {
    let run = preview.run_id.clone();
    let id = preview.id.clone();
    if let Err(error) = owner_work(move || {
        PrivateDirectory::admit(&state_path()?)?.write_owned_file(
            &build_key(&workspace, &run)?,
            id.as_bytes(),
            true,
        )?;
        select(&workspace, &run)
    })
    .await
    {
        tracing::warn!(%error, "Fleet selection");
    }
}

pub(crate) async fn reopen(
    workspace: PathBuf,
    locale: Locale,
) -> Result<codewhale_app_server::fleet_preview::Preview> {
    let (workspace, run_id, id) = owner_work(move || {
        let Some(run_id) = selected_run(&workspace)? else {
            bail!("{}", tr(locale, MessageId::FleetResultChoose));
        };
        let Some(id) = read_saved(&build_key(&workspace, &run_id)?)? else {
            bail!("{}", tr(locale, MessageId::FleetResultNoBuild));
        };
        ensure!(
            id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()),
            "{}",
            tr(locale, MessageId::FleetResultNoBuild)
        );
        Ok((workspace, run_id, id))
    })
    .await?;
    crate::prepare_fleet_build(workspace, run_id, Some(id), true).await
}

fn id_for_status(status: &FleetRunStatus) -> MessageId {
    match status {
        FleetRunStatus::Pending | FleetRunStatus::Queued => MessageId::FleetResultQueued,
        FleetRunStatus::Running => MessageId::SubagentsStatusRunning,
        FleetRunStatus::Paused => MessageId::FleetResultPaused,
        FleetRunStatus::Completed => MessageId::FleetResultFinished,
        FleetRunStatus::Failed => MessageId::SubagentsStatusFailed,
        FleetRunStatus::Cancelled => MessageId::SubagentsStatusInterrupted,
    }
}

pub(crate) fn run_label(locale: Locale, status: &FleetRunStatus) -> String {
    tr(locale, id_for_status(status)).into_owned()
}

fn safe(value: &str) -> String {
    sanitize_label(value, MAX_DETAIL_LINE_CHARS)
}

fn token(value: &str) -> bool {
    value.len() <= 160
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

fn path_text(path: &Path) -> String {
    safe(&path.to_string_lossy())
}

fn check_label(check: &FleetScorerSpec) -> String {
    match check {
        FleetScorerSpec::ExitCode => "exit_code".to_owned(),
        FleetScorerSpec::FileExists { path } => format!("file_exists · {}", path_text(path)),
        FleetScorerSpec::RegexMatch { path, .. } => format!("regex_match · {}", path_text(path)),
        FleetScorerSpec::JsonPath { path, .. } => format!("json_path · {}", path_text(path)),
        FleetScorerSpec::Command { command, .. } => format!("command · {}", safe(command)),
        FleetScorerSpec::CodeWhaleVerifierPrompt { .. } => "verifier".to_owned(),
        FleetScorerSpec::Manual => "manual".to_owned(),
    }
}

struct ReviewPage {
    values: Vec<String>,
    total: usize,
    next: Option<usize>,
}

impl ReviewPage {
    fn new<T>(
        entries: &[T],
        query: &FleetReview,
        size: usize,
        label: impl Fn(&T) -> String,
    ) -> Self {
        let page = query.page.map_or(1, std::num::NonZeroUsize::get);
        let offset = (page - 1).saturating_mul(size);
        let total = entries.len();
        let values = entries.iter().skip(offset).take(size).map(label).collect();
        Self {
            values,
            total,
            next: (offset.saturating_add(size) < total).then_some(page.saturating_add(1)),
        }
    }

    fn counts(&self, key: &str) -> String {
        let mut text = format!(
            "  {key}_total={} · {key}_omitted={}",
            self.total,
            self.total - self.values.len()
        );
        if let Some(next) = self.next {
            text.push_str(&format!(" · --page {next}"));
        }
        text
    }

    fn append_json(page: Option<Self>, row: &mut serde_json::Value, key: &str) {
        use serde_json::json;
        if let Some(page) = page {
            row[format!("{key}_total")] = json!(page.total);
            row[format!("{key}_omitted")] = json!(page.total - page.values.len());
            row[format!("{key}_next_page")] = json!(page.next);
            row[key] = json!(page.values);
        } else {
            row[key] = if key == "changed_files" {
                json!([])
            } else {
                serde_json::Value::Null
            };
            row[format!("{key}_total")] = serde_json::Value::Null;
            row[format!("{key}_omitted")] = serde_json::Value::Null;
            row[format!("{key}_next_page")] = serde_json::Value::Null;
        }
    }
}

fn changed_files(receipt: Option<&FleetReceipt>, query: &FleetReview) -> Option<ReviewPage> {
    let outcome = receipt.filter(|r| r.attempt.is_some())?.outcome.as_ref()?;
    Some(ReviewPage::new(&outcome.changed_files, query, 100, |f| {
        safe(f)
    }))
}

fn writable_paths(task: &FleetTaskSpec, query: &FleetReview) -> Option<ReviewPage> {
    Some(ReviewPage::new(
        &task.workspace.as_ref()?.writable_paths,
        query,
        16,
        |p| path_text(p),
    ))
}

fn tools(task: &FleetTaskSpec, result: &TaskResult<'_>, query: &FleetReview) -> Option<ReviewPage> {
    let tools = result
        .receipt
        .and_then(|r| r.effective_permissions.as_ref())
        .map(|p| &p.tools)
        .or_else(|| task.worker.as_ref().map(|w| &w.tools))?;
    Some(ReviewPage::new(tools, query, 32, |t| safe(t)))
}

struct TaskResult<'a> {
    completion: MessageId,
    verification: MessageId,
    attempt: u32,
    receipt: Option<&'a FleetReceipt>,
}

fn task_result<'a>(
    state: &'a FleetLedgerState,
    run: &FleetRun,
    task: &FleetTaskSpec,
) -> TaskResult<'a> {
    let row = state
        .tasks
        .get(&format!("{}:{}", run.id.0, task.id))
        .filter(|row| row.entry.run_id == run.id && row.entry.task_id == task.id);
    let receipt = state.task_result(&run.id, &task.id);
    let attempt = row.map_or(0, |row| row.entry.attempts);
    let mut completion = match row.map(|r| &r.status) {
        Some(FleetTaskLedgerStatus::Enqueued) => MessageId::FleetResultQueued,
        Some(FleetTaskLedgerStatus::Leased) => MessageId::SubagentsStatusRunning,
        Some(FleetTaskLedgerStatus::Completed) => MessageId::FleetResultFinished,
        Some(FleetTaskLedgerStatus::Failed) => MessageId::SubagentsStatusFailed,
        Some(FleetTaskLedgerStatus::Cancelled) => MessageId::SubagentsStatusInterrupted,
        None => MessageId::ApprovalCategoryUnknown,
    };
    let mut verification = MessageId::FleetResultUnchecked;
    if let Some(r) = receipt {
        completion = match r.completion() {
            FleetCompletion::Finished => MessageId::FleetResultFinished,
            FleetCompletion::Failed => MessageId::SubagentsStatusFailed,
            FleetCompletion::Interrupted => MessageId::SubagentsStatusInterrupted,
            FleetCompletion::Skipped => MessageId::FleetResultSkipped,
        };
        verification = match r.verification() {
            FleetVerification::Passed => MessageId::FleetResultPassed,
            FleetVerification::Failed => MessageId::SubagentsStatusFailed,
            FleetVerification::Unchecked => MessageId::FleetResultUnchecked,
        };
    }
    TaskResult {
        completion,
        verification,
        attempt,
        receipt,
    }
}

impl TaskResult<'_> {
    fn summary(&self, task: &FleetTaskSpec, locale: Locale, preview: bool) -> String {
        let mut summary = format!("{} · {}", safe(&task.name), tr(locale, self.completion));
        if self.completion == MessageId::FleetResultFinished {
            summary.push_str(&format!(" · {}", tr(locale, self.verification)));
        }
        if let Some(receipt) = self.receipt {
            if let Some(outcome) = receipt
                .outcome
                .as_ref()
                .filter(|_| receipt.attempt.is_some())
            {
                if preview && let Some(first) = outcome.changed_files.first() {
                    summary.push_str(&format!(" · {}", safe(first)));
                    if outcome.changed_files.len() > 1 {
                        summary.push_str(&format!(" +{}", outcome.changed_files.len() - 1));
                    }
                }
            } else if let Some(file) = codewhale_engine::fleet::control::result_filename(receipt) {
                summary.push_str(&format!(" · {file}"));
            }
        }
        if self.attempt > 0 {
            summary.push_str(&format!(
                " · {} {}",
                tr(locale, MessageId::FleetResultAttempt),
                self.attempt
            ));
        }
        summary
    }
}

pub(crate) struct TaskRow {
    pub(crate) id: String,
    pub(crate) text: String,
    pub(crate) session: Option<(u32, String)>,
}

pub(crate) async fn session_for_attempt(
    workspace: PathBuf,
    run_id: String,
    task_id: String,
    expected: (u32, String),
    locale: Locale,
) -> Result<String> {
    owner_work(move || {
        let state = FleetLedger::inspect_existing_state(&workspace)?;
        let receipt = state
            .runs
            .get(&run_id)
            .filter(|run| run.id.0 == run_id && run.task_specs.iter().any(|t| t.id == task_id))
            .and_then(|run| state.task_result(&run.id, &task_id));
        ensure!(
            receipt.is_some_and(|r| r.attempt == Some(expected.0)
                && r.saved_session_id.as_ref() == Some(&expected.1))
                && token(&expected.1),
            "{} · {}",
            tr(locale, MessageId::FleetResultMissing),
            tr(locale, MessageId::SubagentsActionRefresh)
        );
        Ok(expected.1)
    })
    .await
}

pub(crate) fn task_rows(
    state: &FleetLedgerState,
    run: &FleetRun,
    locale: Locale,
) -> (String, Vec<TaskRow>) {
    let mut finished = 0;
    let mut checks = FleetCheckCounts::default();
    let mut rows = Vec::new();
    for task in &run.task_specs {
        let result = task_result(state, run, task);
        finished += usize::from(result.completion == MessageId::FleetResultFinished);
        if let Some(receipt) = result.receipt {
            checks.record(receipt);
        } else if result.completion == MessageId::FleetResultFinished {
            checks.unchecked += 1;
        }
        rows.push(TaskRow {
            id: task.id.clone(),
            text: result.summary(task, locale, true),
            session: result.receipt.and_then(|r| {
                Some((
                    r.attempt?,
                    r.saved_session_id.as_ref().filter(|id| token(id))?.clone(),
                ))
            }),
        });
    }
    let total = rows.len();
    let FleetCheckCounts {
        passed,
        failed,
        unchecked,
    } = checks;
    let mut summary = format!(
        "{finished}/{total} {} · {} {passed}",
        tr(locale, MessageId::FleetResultFinished),
        tr(locale, MessageId::FleetResultPassed)
    );
    if failed > 0 {
        summary.push_str(&format!(
            " · {} {failed}",
            tr(locale, MessageId::SubagentsStatusFailed)
        ));
    }
    if unchecked > 0 {
        summary.push_str(&format!(
            " · {} {unchecked}",
            tr(locale, MessageId::FleetResultUnchecked)
        ));
    }
    (summary, rows)
}

fn diff_text(receipt: Option<&FleetReceipt>) -> (Option<String>, bool) {
    let Some(outcome) = receipt
        .filter(|r| r.attempt.is_some())
        .and_then(|r| r.outcome.as_ref())
    else {
        return (None, false);
    };
    let Some(diff) = outcome.diff.as_deref().filter(|d| !d.trim().is_empty()) else {
        return (None, outcome.diff_truncated);
    };
    let mut text = String::new();
    let mut clipped = outcome.diff_truncated || diff.len() > PREVIEW_LIMIT;
    let end = diff.floor_char_boundary(PREVIEW_LIMIT);
    for line in diff[..end].lines() {
        if text.len() >= PREVIEW_LIMIT {
            clipped = true;
            break;
        }
        let mut safe_line = String::new();
        codewhale_sanitize::sanitize::strip_ansi_into(line, &mut safe_line);
        let bounded: String = codewhale_sanitize::redact::redact_secrets(&safe_line)
            .chars()
            .filter(|ch| {
                (*ch == '\t' || !ch.is_control())
                    && !codewhale_sanitize::sanitize::is_bidi_control(*ch)
            })
            .take(2049)
            .collect();
        clipped |= bounded.chars().count() > 2048;
        text.extend(bounded.chars().take(2048));
        text.push('\n');
    }
    (Some(text), clipped)
}

fn task_details(
    task: &FleetTaskSpec,
    result: &TaskResult<'_>,
    locale: Locale,
    query: &FleetReview,
) -> Vec<String> {
    let mut lines = vec![format!("  task_id · {}", safe(&task.id))];
    if let Some(page) = writable_paths(task, query) {
        let mut paths = page.values.clone();
        if let Some(root) = task.workspace.as_ref().and_then(|w| w.root.as_ref()) {
            paths.insert(0, path_text(root));
        }
        if !paths.is_empty() {
            lines.push(format!(
                "  {} · {}",
                tr(locale, MessageId::CtxInspWorkspace),
                paths.join(", ")
            ));
        }
        lines.push(page.counts("writable_paths"));
    }
    if let Some(page) = tools(task, result, query) {
        if !page.values.is_empty() {
            lines.push(format!(
                "  {} · {}",
                tr(locale, MessageId::FleetReviewTools),
                page.values.join(", ")
            ));
        }
        lines.push(page.counts("tools"));
    }
    if let Some(budget) = &task.budget {
        let mut limits = Vec::new();
        if let Some(n) = budget.max_tokens {
            limits.push(format!("max_tokens={n}"));
        }
        if let Some(n) = budget.max_steps {
            limits.push(format!("max_steps={n}"));
        }
        if let Some(n) = budget.max_tool_calls {
            limits.push(format!("max_tool_calls={n}"));
        }
        if let Some(n) = budget.max_seconds {
            limits.push(format!("max_seconds={n}"));
        }
        if !limits.is_empty() {
            lines.push(format!(
                "  {} · {}",
                tr(locale, MessageId::FleetResultLimits),
                limits.join(" · ")
            ));
        }
    }
    if let Some(r) = result.receipt {
        lines.push(format!("  worker_id · {}", safe(&r.worker_id)));
        if let Some(id) = r.saved_session_id.as_deref().filter(|id| token(id)) {
            lines.push(format!(
                "  {} · /sessions open {id}",
                tr(locale, MessageId::CtxInspSession)
            ));
        }
        if r.attempt == Some(1) {
            let mut names = std::collections::BTreeSet::new();
            for name in r
                .artifacts
                .iter()
                .filter(|a| a.kind == FleetArtifactKind::Log)
                .filter_map(|a| a.path.file_name())
                .map(|name| safe(&name.to_string_lossy()))
                .filter(|name| !name.is_empty() && names.insert(name.clone()))
                .take(3)
            {
                lines.push(format!("  log · {name}"));
            }
        }
    }
    lines
}

pub(crate) fn comparison(run: &FleetRun) -> bool {
    run.labels.get("comparison_base").is_some_and(|base| {
        matches!(base.len(), 40 | 64) && base.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

pub(crate) fn comparison_delivered(
    state: &FleetLedgerState,
    run: &FleetRun,
    expected: usize,
) -> bool {
    comparison(run)
        && expected >= 2
        && run.task_specs.len() == expected
        && run.task_specs.iter().all(|task| {
            state
                .task_result(&run.id, &task.id)
                .and_then(|receipt| comparison_answer(state, receipt))
                .is_some()
        })
}

fn comparison_answer(state: &FleetLedgerState, receipt: &FleetReceipt) -> Option<String> {
    if receipt.failure_kind.is_some()
        || receipt.completion() != FleetCompletion::Finished
        || receipt.verification() == FleetVerification::Failed
    {
        return None;
    }
    let key = format!(
        "{}:{}:{}",
        receipt.worker_id, receipt.run_id.0, receipt.task_id
    );
    let event = state.latest_events.get(&key)?;
    if event.run_id != receipt.run_id
        || event.task_id != receipt.task_id
        || event.worker_id != receipt.worker_id
        || Some(event.seq) != receipt.terminal_seq
    {
        return None;
    }
    let codewhale_protocol::fleet::FleetWorkerEventPayload::Completed {
        summary: Some(summary),
        ..
    } = &event.payload
    else {
        return None;
    };
    let answer = codewhale_sanitize::redact::redact_secrets(summary);
    let text = codewhale_lane::control::sanitize_label(&answer, 4096);
    (!text.trim().is_empty()).then_some(text)
}

pub(crate) fn render(
    state: &FleetLedgerState,
    run: &FleetRun,
    query: &FleetReview,
    locale: Locale,
) -> Result<String> {
    let status = state
        .run_status_overrides
        .get(&run.id.0)
        .unwrap_or(&run.status);
    let (totals, _) = task_rows(state, run, locale);
    let mut text = format!(
        "{} · {}\n{totals}",
        safe(&run.name),
        run_label(locale, status)
    );
    if query.kind == FleetReviewKind::Resources {
        let usage = resources(state, run);
        text.push_str(&format!(
            "\n{} · {}\n{} · {}",
            tr(locale, MessageId::SubagentsStatusRunning),
            usage.active_assignments,
            tr(locale, MessageId::CtxInspTokens),
            usage.total_tokens.map_or_else(
                || tr(locale, MessageId::ApprovalCategoryUnknown).into_owned(),
                |n| n.to_string()
            )
        ));
        if let Some(limit) = usage.token_limit {
            text.push_str(&format!(" / {limit}"));
        }
        for worker in usage.workers {
            text.push_str(&format!("\n\n{}", worker.assignment));
            if let Some(stamp) = worker.sample_at {
                text.push_str(&format!(" · {stamp}"));
            }
            let percent = |value: Option<f32>| {
                value.map_or_else(
                    || tr(locale, MessageId::ApprovalCategoryUnknown).into_owned(),
                    |n| format!("{n:.1}%"),
                )
            };
            text.push_str(&format!(
                "\n  CPU {} · RAM {}",
                percent(worker.cpu_percent),
                worker.memory_mb.map_or_else(
                    || tr(locale, MessageId::ApprovalCategoryUnknown).into_owned(),
                    |n| format!("{n} MB"),
                )
            ));
        }
        return Ok(text);
    }
    let mut seen = false;
    for task in run
        .task_specs
        .iter()
        .filter(|task| query.task.as_ref().is_none_or(|id| id == &task.id))
    {
        let before = text.len();
        seen = true;
        let result = task_result(state, run, task);
        text.push_str(&format!("\n\n{}", result.summary(task, locale, false)));
        let answer = result
            .receipt
            .filter(|_| query.details && comparison(run))
            .and_then(|receipt| comparison_answer(state, receipt));
        if let Some(answer) = &answer {
            text.push_str(&format!("\n  {answer}"));
        }
        if let Some(page) = changed_files(result.receipt, query) {
            text.push_str(&format!("\n{}", page.counts("changed_files")));
            for file in page.values {
                text.push_str(&format!("\n  {file}"));
            }
        }
        if query.kind == FleetReviewKind::Checks || query.details {
            if let Some(scorer) = &task.scorer {
                text.push_str(&format!(
                    "\n  {} · {}",
                    tr(locale, MessageId::FleetResultChecks),
                    check_label(scorer)
                ));
            }
            if (answer.is_none() || task.scorer.is_some())
                && let Some(notes) = result
                    .receipt
                    .and_then(|r| r.score.as_ref())
                    .and_then(|s| s.notes.as_deref())
            {
                text.push_str(&format!("\n  {}", safe(notes)));
            }
        }
        if let Some(error) = result
            .receipt
            .and_then(|r| r.outcome.as_ref())
            .and_then(|outcome| outcome.last_error.as_deref())
        {
            text.push_str(&format!("\n  {}", safe(error)));
        }
        if result.verification == MessageId::SubagentsStatusFailed {
            text.push_str(&format!(
                "\n  {}",
                tr(locale, MessageId::FleetResultFixCheck)
            ));
        } else if result.completion == MessageId::SubagentsStatusFailed {
            text.push_str(&format!(
                "\n  {}",
                tr(locale, MessageId::FleetResultRetryTask)
            ));
        }
        if query.details {
            text.push('\n');
            text.push_str(&task_details(task, &result, locale, query).join("\n"));
        }
        if query.kind == FleetReviewKind::Changes {
            text.push('\n');
            let (diff, clipped) = diff_text(result.receipt);
            text.push_str(
                &diff.unwrap_or_else(|| tr(locale, MessageId::FleetResultNoDiff).into_owned()),
            );
            if clipped {
                text.push_str(&format!("\n{}", tr(locale, MessageId::FleetResultClipped)));
            }
        }
        if text.len() > REVIEW_LIMIT - 2048 {
            text.truncate(before);
            text.push_str(&format!("\n… · --task {}", safe(&task.id)));
            break;
        }
    }
    ensure!(
        seen || query.task.is_none(),
        "{}",
        tr(locale, MessageId::FleetResultMissing)
    );
    if query.details || query.kind == FleetReviewKind::Select {
        text.push_str(&format!("\n\nFleet · {}", safe(&run.id.0)));
    }
    Ok(text)
}

#[derive(serde::Serialize)]
struct Resources {
    active_assignments: usize,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
    token_limit: Option<u64>,
    workers: Vec<WorkerSample>,
}

#[derive(serde::Serialize)]
struct WorkerSample {
    assignment: String,
    sample_at: Option<String>,
    cpu_percent: Option<f32>,
    memory_mb: Option<u64>,
}

fn resources(state: &FleetLedgerState, run: &FleetRun) -> Resources {
    let usage = state.run_usage.get(&run.id.0);
    let mut workers = Vec::new();
    let mut active_assignments = 0;
    for task in &run.task_specs {
        let Some(row) = state
            .tasks
            .get(&format!("{}:{}", run.id.0, task.id))
            .filter(|row| {
                row.entry.run_id == run.id
                    && row.entry.task_id == task.id
                    && row.status == FleetTaskLedgerStatus::Leased
            })
        else {
            continue;
        };
        active_assignments += 1;
        if workers.len() >= 64 {
            continue;
        }
        let heartbeat = row
            .leased_to
            .as_ref()
            .and_then(|id| state.heartbeats.get(id))
            .filter(|sample| {
                row.leased_at
                    .as_ref()
                    .is_some_and(|start| sample.timestamp >= *start)
            });
        workers.push(WorkerSample {
            assignment: safe(&task.name),
            sample_at: heartbeat.map(|s| safe(&s.timestamp)),
            cpu_percent: heartbeat
                .and_then(|s| s.cpu_percent)
                .filter(|n| n.is_finite() && *n >= 0.),
            memory_mb: heartbeat.and_then(|s| s.memory_mb),
        });
    }
    Resources {
        active_assignments,
        input_tokens: usage.map(|u| u.input_tokens),
        output_tokens: usage.map(|u| u.output_tokens),
        total_tokens: usage.map(|u| u.total_tokens()),
        token_limit: run.usage_ceiling.as_ref().map(|c| c.max_total_tokens),
        workers,
    }
}

fn report_json(
    state: &FleetLedgerState,
    run: &FleetRun,
    query: &FleetReview,
    locale: Locale,
) -> Result<String> {
    use serde_json::json;
    let status = state
        .run_status_overrides
        .get(&run.id.0)
        .unwrap_or(&run.status);
    let mut report = json!({
        "version":1,
        "run_id":run.id.0,
        "name":safe(&run.name),
        "status":status,
    });
    if query.kind == FleetReviewKind::Resources {
        report["resources"] = json!(resources(state, run));
    } else {
        let mut tasks = Vec::new();
        let mut bytes = 0;
        for task in run
            .task_specs
            .iter()
            .filter(|task| query.task.as_ref().is_none_or(|id| id == &task.id))
        {
            let result = task_result(state, run, task);
            let receipt = result.receipt;
            let outcome = receipt
                .filter(|r| r.attempt.is_some())
                .and_then(|r| r.outcome.as_ref());
            let completion = match result.completion {
                MessageId::FleetResultFinished => "finished",
                MessageId::FleetResultQueued => "queued",
                MessageId::SubagentsStatusRunning => "running",
                MessageId::SubagentsStatusInterrupted => "interrupted",
                MessageId::SubagentsStatusFailed => "failed",
                MessageId::FleetResultSkipped => "skipped",
                _ => "unknown",
            };
            let mut row = json!({
                "task_id":task.id,
                "name":safe(&task.name),
                "attempt":result.attempt,
                "completion":completion,
                "verification":receipt.map_or(FleetVerification::Unchecked,FleetReceipt::verification),
                "last_error":outcome.and_then(|o|o.last_error.as_deref()).map(safe),
            });
            ReviewPage::append_json(changed_files(receipt, query), &mut row, "changed_files");
            if query.kind == FleetReviewKind::Changes {
                let (diff, clipped) = diff_text(receipt);
                row["diff"] = json!(diff);
                row["diff_truncated"] = json!(clipped);
            }
            if query.kind == FleetReviewKind::Checks || query.details {
                row["check"] = json!(task.scorer.as_ref().map(check_label));
                row["notes"] = json!(
                    receipt
                        .and_then(|r| r.score.as_ref())
                        .and_then(|s| s.notes.as_deref())
                        .map(safe)
                );
            }
            if query.details {
                row["session_id"] = json!(
                    receipt
                        .and_then(|r| r.saved_session_id.as_deref())
                        .filter(|id| token(id))
                );
                row["worker_id"] = json!(receipt.map(|r| safe(&r.worker_id)));
                row["limits"] = json!(task.budget);
                ReviewPage::append_json(writable_paths(task, query), &mut row, "writable_paths");
                ReviewPage::append_json(tools(task, &result, query), &mut row, "tools");
            }
            bytes += serde_json::to_vec(&row)?.len();
            ensure!(
                bytes <= REVIEW_LIMIT,
                "{} · --task {}",
                tr(locale, MessageId::FleetResultClipped),
                safe(&task.id)
            );
            tasks.push(row);
        }
        ensure!(
            !tasks.is_empty() || query.task.is_none(),
            "{}",
            tr(locale, MessageId::FleetResultMissing)
        );
        report["tasks"] = serde_json::Value::Array(tasks);
    }
    let encoded = serde_json::to_string(&report)?;
    ensure!(
        encoded.len() <= REVIEW_LIMIT,
        "{} · --task <id>",
        tr(locale, MessageId::FleetResultClipped)
    );
    Ok(encoded)
}

fn resolve<'a>(
    state: &'a FleetLedgerState,
    workspace: &Path,
    requested: Option<&str>,
    locale: Locale,
) -> Result<&'a FleetRun> {
    let exact = |id: &str| state.runs.get(id).filter(|run| run.id.0 == id);
    let choose = || {
        anyhow::anyhow!(
            "{} · /fleet select <run-id>",
            tr(locale, MessageId::FleetResultChoose)
        )
    };
    let missing = |id: &str| {
        anyhow::anyhow!(
            "{} · {}",
            tr(locale, MessageId::FleetResultMissing),
            safe(id)
        )
    };
    if let Some(id) = requested {
        if let Some(run) = exact(id) {
            return Ok(run);
        }
        let prefix = id.strip_prefix("fleet-").unwrap_or(id);
        if (4..8).contains(&prefix.len()) && prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            let mut candidates = state.runs.values().filter(|run| {
                run.id.0.strip_prefix("fleet-").is_some_and(|suffix| {
                    suffix.len() == 8
                        && suffix.starts_with(prefix)
                        && suffix.bytes().all(|b| b.is_ascii_hexdigit())
                })
            });
            let run = candidates.next().ok_or_else(|| missing(id))?;
            if candidates.next().is_some() {
                return Err(choose());
            }
            return Ok(run);
        }
        return Err(missing(id));
    }
    if let Some(id) = selected_run(workspace)? {
        return exact(&id).ok_or_else(|| missing(&id));
    }
    if state.runs.len() == 1 {
        return state.runs.values().next().ok_or_else(choose);
    }
    Err(choose())
}

pub(crate) struct Report {
    pub(crate) text: String,
    pub(crate) run_id: String,
    pub(crate) follow: bool,
}

pub(crate) async fn snapshot(
    workspace: PathBuf,
    query: FleetReview,
    locale: Locale,
    json: bool,
) -> Result<Report> {
    owner_work(move || {
        let state = FleetLedger::inspect_existing_state(&workspace)?;
        let run = resolve(&state, &workspace, query.run_id.as_deref(), locale)?;
        let status = state
            .run_status_overrides
            .get(&run.id.0)
            .unwrap_or(&run.status);
        let text = if json {
            report_json(&state, run, &query, locale)?
        } else {
            render(&state, run, &query, locale)?
        };
        if query.kind == FleetReviewKind::Select && !comparison(run) {
            select(&workspace, &run.id.0)?;
        }
        Ok(Report {
            text,
            run_id: run.id.0.clone(),
            follow: matches!(
                status,
                FleetRunStatus::Pending | FleetRunStatus::Queued | FleetRunStatus::Running
            ),
        })
    })
    .await
}

pub(crate) async fn review(
    workspace: PathBuf,
    query: FleetReview,
    locale: Locale,
) -> Result<String> {
    Ok(snapshot(workspace, query, locale, false).await?.text)
}

pub(crate) async fn print_reports(
    workspace: &Path,
    mut query: FleetReview,
    json: bool,
    watch: bool,
) -> Result<()> {
    let mut previous = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let report = snapshot(workspace.to_path_buf(), query.clone(), Locale::En, json).await?;
        if previous.as_ref() != Some(&report.text) {
            let mut out = std::io::stdout().lock();
            writeln!(out, "{}", report.text)?;
            out.flush()?;
            previous = Some(report.text);
        }
        if !watch || !report.follow {
            break;
        }
        query.run_id = Some(report.run_id);
        if tokio::time::Instant::now() + Duration::from_secs(2) > deadline {
            break;
        }
        tokio::select! {
            result=tokio::signal::ctrl_c()=>{ result?; break; }
            _=tokio::time::sleep(Duration::from_secs(2))=>{}
        }
    }
    Ok(())
}

pub(crate) enum Request {
    Mission(FleetReview),
    History(FleetHistory),
}

pub(crate) enum Response {
    Text(String),
    Preview(Box<Preview>),
    Watch(String),
}

fn record_summary(record: &BuildRecord, locale: Locale) -> String {
    let files = tr(
        locale,
        if record.files == 1 {
            MessageId::ActivityFileOne
        } else {
            MessageId::ActivityFileMany
        },
    )
    .replace("{count}", &record.files.to_string());
    format!(
        "{} · {} · {}\n  {} · {} · {} {} · {} {}\n  {}",
        safe(&record.project),
        safe(&record.prepared_at),
        files,
        safe(&record.run_id),
        safe(&record.source),
        tr(locale, MessageId::ConfigChoiceRailTasks),
        record.tasks.len(),
        tr(locale, MessageId::FleetResultUnchecked),
        record.unscored.len(),
        safe(&record.id)
    )
}

fn check_id(id: &str) -> Result<()> {
    ensure!(
        id.len() == 64
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
        "Fleet · <full-build-id>"
    );
    Ok(())
}

async fn history(workspace: PathBuf, request: FleetHistory, locale: Locale) -> Result<Response> {
    match request {
        FleetHistory::Builds { run_id, json } => {
            let records = fleet_preview::list_builds(workspace, run_id).await?;
            if json {
                return Ok(Response::Text(serde_json::to_string(&records)?));
            }
            let mut text = format!(
                "Fleet · {} ({})",
                tr(locale, MessageId::ConfigSectionHistory),
                records.len()
            );
            for record in &records {
                text.push_str("\n\n");
                text.push_str(&record_summary(record, locale));
            }
            Ok(Response::Text(text))
        }
        FleetHistory::Compare {
            before,
            after,
            json,
        } => {
            check_id(&before)?;
            check_id(&after)?;
            let comparison = fleet_preview::compare_builds(workspace, before, after).await?;
            if json {
                return Ok(Response::Text(serde_json::to_string(&comparison)?));
            }
            let mut text = format!(
                "− {}\n+ {}\n\n{}",
                record_summary(&comparison.before, locale),
                record_summary(&comparison.after, locale),
                tr(locale, MessageId::BackgroundFilesChanged)
                    .replace("{count}", &comparison.changed_files.len().to_string())
            );
            for file in &comparison.changed_files {
                text.push_str(&format!("\n  {}", safe(file)));
            }
            if !comparison.diff.is_empty() {
                text.push_str("\n\n");
                text.push_str(&comparison.diff);
            }
            if comparison.truncated {
                text.push_str(&format!("\n{}", tr(locale, MessageId::FleetResultClipped)));
            }
            Ok(Response::Text(text))
        }
        FleetHistory::Restore { id } => {
            check_id(&id)?;
            let preview = fleet_preview::restore(workspace, id.clone()).await?;
            ensure!(preview.id == id, "Fleet · <full-build-id>");
            Ok(Response::Preview(Box::new(preview)))
        }
    }
}

pub(crate) async fn print_history(workspace: PathBuf, request: FleetHistory) -> Result<()> {
    match history(workspace, request, Locale::En)
        .await
        .map_err(|error| anyhow::anyhow!("{}", safe(&error.to_string())))?
    {
        Response::Text(text) => writeln!(std::io::stdout().lock(), "{text}")?,
        Response::Preview(preview) => {
            println!("{}", preview.summary());
            std::io::stdout().flush()?;
            preview.wait_until_closed().await;
        }
        Response::Watch(_) => unreachable!(),
    }
    Ok(())
}

pub(crate) async fn inspect(
    workspace: PathBuf,
    request: Request,
    locale: Locale,
) -> Result<Response> {
    match request {
        Request::Mission(query) => {
            let watch = query.kind == FleetReviewKind::Watch;
            let report = snapshot(workspace, query, locale, false).await?;
            if watch {
                Ok(Response::Watch(report.run_id))
            } else {
                Ok(Response::Text(report.text))
            }
        }
        Request::History(request) => history(workspace, request, locale).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::fleet::ledger::{FleetHeartbeatState, FleetRunUsage, FleetTaskState};
    use serde_json::{Value, json};

    fn data() -> (FleetRun, FleetLedgerState, FleetReview) {
        let at = "2026-12-01T10:00:00Z";
        let run: FleetRun = serde_json::from_value(json!({
            "id":"fleet-1234abcd","name":"Counter","status":"completed","created_at":at,
            "task_specs":[{"id":"layout","name":"Layout","instructions":"Do not echo the brief",
                "workspace":{"writable_paths":["ui"]},
                "worker":{"tools":["write"]},
                "budget":{"max_steps":4},
                "scorer":{"kind":"file_exists","path":"ui/target.css"}
            }]
        }))
        .unwrap();
        let mut state = FleetLedgerState::default();
        state.runs.insert(run.id.0.clone(), run.clone());
        let entry = serde_json::from_value(json!({
            "run_id":run.id,"task_id":"layout","priority":0,"attempts":2,"enqueued_at":at
        }))
        .unwrap();
        state.tasks.insert(
            "fleet-1234abcd:layout".into(),
            FleetTaskState {
                entry,
                status: FleetTaskLedgerStatus::Completed,
                lifecycle_seq: 7,
                leased_to: Some("worker-2".into()),
                leased_at: Some(at.into()),
                completed_at: Some(at.into()),
            },
        );
        let receipt=serde_json::from_value(json!({
            "run_id":run.id, "task_id":"layout","worker_id":"worker-2","attempt":2,"completed_at":at,
            "result":"partial","saved_session_id":"session-2",
            "outcome":{"completion":"finished","verification":"unchecked",
                "changed_files":["ui/theme.css","ui/button.css"],
                "diff":"--- a/ui/theme.css\n+++ b/ui/theme.css\n@@ -1 +1 @@\n-plain\n+\u{1b}[31mred\u{1b}[0m\u{202e}\n"},
            "artifacts":[{"kind":"log","path":"private/old.log"}]
        })).unwrap();
        state
            .receipts
            .insert("fleet-1234abcd:layout".into(), receipt);
        let query = FleetReview {
            page: None,
            kind: FleetReviewKind::Changes,
            run_id: Some(run.id.0.clone()),
            task: None,
            details: false,
        };
        (run, state, query)
    }

    #[test]
    fn comparison_only_includes_the_answer_from_the_receipted_attempt() {
        let (mut run, mut state, mut review) = data();
        run.labels.insert("comparison_base".into(), "a".repeat(40));
        review.details = true;
        review.kind = FleetReviewKind::Select;
        let receipt = state.receipts.get_mut("fleet-1234abcd:layout").unwrap();
        receipt.terminal_seq = Some(7);
        let key = "worker-2:fleet-1234abcd:layout";
        state.latest_events.insert(
            key.into(),
            codewhale_protocol::fleet::FleetWorkerEvent {
                seq: 7,
                run_id: run.id.clone(),
                worker_id: "worker-2".into(),
                task_id: "layout".into(),
                timestamp: "now".into(),
                payload: codewhale_protocol::fleet::FleetWorkerEventPayload::Completed {
                    exit_code: Some(0),
                    summary: Some("My answer".into()),
                },
                extra: Default::default(),
            },
        );
        assert!(
            render(&state, &run, &review, Locale::En)
                .unwrap()
                .contains("My answer")
        );
        state.latest_events.get_mut(key).unwrap().seq = 6;
        assert!(
            !render(&state, &run, &review, Locale::En)
                .unwrap()
                .contains("My answer")
        );
    }

    #[test]
    fn fleet_review_pages_each_evidence_list_and_reports_omissions() {
        for (files, paths, tools) in [
            (101usize, 16usize, 32usize),
            (100, 17, 32),
            (100, 16, 33),
            (101, 17, 33),
            (0, 0, 0),
        ] {
            let (mut run, mut state, mut query) = data();
            query.details = true;
            let task = &mut run.task_specs[0];
            task.workspace.as_mut().unwrap().writable_paths = (0..paths)
                .map(|i| PathBuf::from(format!("path-{i}")))
                .collect();
            task.worker.as_mut().unwrap().tools = (0..tools).map(|i| format!("tool-{i}")).collect();
            state
                .receipts
                .values_mut()
                .next()
                .unwrap()
                .outcome
                .as_mut()
                .unwrap()
                .changed_files = (0..files).map(|i| format!("file-{i}")).collect();
            for page in [1, 2] {
                query.page = std::num::NonZeroUsize::new(page);
                let text = render(&state, &run, &query, Locale::En).unwrap();
                let report: Value =
                    serde_json::from_str(&report_json(&state, &run, &query, Locale::En).unwrap())
                        .unwrap();
                let row = &report["tasks"][0];
                for (key, stem, count, size) in [
                    ("changed_files", "file", files, 100usize),
                    ("writable_paths", "path", paths, 16),
                    ("tools", "tool", tools, 32),
                ] {
                    let expected: Vec<_> = ((page - 1) * size..count.min(page * size))
                        .map(|i| format!("{stem}-{i}"))
                        .collect();
                    assert_eq!(row[key], json!(expected));
                    assert_eq!(row[format!("{key}_total")], count);
                    assert_eq!(row[format!("{key}_omitted")], count - expected.len());
                    assert_eq!(
                        row[format!("{key}_next_page")],
                        json!((page * size < count).then_some(page + 1))
                    );
                    assert!(text.contains(&format!(
                        "{key}_total={count} · {key}_omitted={}",
                        count - expected.len()
                    )));
                    if count > size {
                        assert_eq!(text.contains(&format!("{stem}-{size}")), page == 2);
                        assert_eq!(text.contains("--page 2"), page == 1);
                    }
                }
            }
        }
    }

    #[test]
    fn fleet_review_missing_evidence_is_not_an_empty_list() {
        let (mut run, mut state, mut query) = data();
        query.details = true;
        run.task_specs[0].workspace = None;
        run.task_specs[0].worker = None;
        state.receipts.clear();
        let report: Value =
            serde_json::from_str(&report_json(&state, &run, &query, Locale::En).unwrap()).unwrap();
        let row = &report["tasks"][0];
        for key in ["changed_files", "writable_paths", "tools"] {
            assert_eq!(row.get(format!("{key}_total")), Some(&Value::Null));
        }
        assert_eq!(row["changed_files"], json!([]));
        assert!(row["tools"].is_null());
        assert!(row["writable_paths"].is_null());
    }

    #[test]
    fn fleet_report_keeps_attempt_evidence_and_verification_separate() {
        let (run, mut state, mut query) = data();
        let text = render(&state, &run, &query, Locale::En).unwrap();
        for value in [
            "Finished · Unchecked",
            "ui/theme.css",
            "ui/button.css",
            "Attempt 2",
            "+red",
        ] {
            assert!(text.contains(value), "{text}");
        }
        for value in [
            "session-2",
            "echo the brief",
            "old.log",
            "\u{1b}",
            "\u{202e}",
        ] {
            assert!(!text.contains(value), "{text}");
        }
        query.details = true;
        let text = render(&state, &run, &query, Locale::En).unwrap();
        for value in [
            "file_exists · ui/target.css",
            "max_steps=4",
            "Tools · write",
            "/sessions open session-2",
        ] {
            assert!(text.contains(value), "{text}");
        }
        let json: Value =
            serde_json::from_str(&report_json(&state, &run, &query, Locale::En).unwrap()).unwrap();
        let row = &json["tasks"][0];
        assert_eq!(row["completion"], "finished");
        assert_eq!(row["verification"], "unchecked");
        assert_eq!(row["attempt"], 2);
        assert_eq!(
            row["changed_files"],
            json!(["ui/theme.css", "ui/button.css"])
        );
        assert_eq!(row["session_id"], "session-2");
        let outcome = state
            .receipts
            .values_mut()
            .next()
            .unwrap()
            .outcome
            .as_mut()
            .unwrap();
        outcome.verification = FleetVerification::Failed;
        outcome.last_error = Some("ui/target.css missing".into());
        let text = render(&state, &run, &query, Locale::En).unwrap();
        assert!(text.contains("Finished · Failed"));
        assert!(text.contains("ui/target.css missing"));
        assert!(text.contains("Review the failed check"));
        state.tasks.values_mut().next().unwrap().entry.attempts = 3;
        let text = render(&state, &run, &query, Locale::En).unwrap();
        assert!(text.contains("Attempt 3"));
        for stale in [
            "session-2",
            "ui/theme.css",
            "ui/button.css",
            "ui/target.css missing",
            "+red",
        ] {
            assert!(!text.contains(stale), "{text}");
        }
        query.task = Some("absent".into());
        assert!(render(&state, &run, &query, Locale::En).is_err());
        assert!(report_json(&state, &run, &query, Locale::En).is_err());
    }

    #[test]
    fn fleet_pending_retry_has_no_check_count_or_previous_result() {
        let (run, mut state, _) = data();
        let (summary, _) = task_rows(&state, &run, Locale::En);
        assert!(summary.contains("Unchecked 1"));
        let task = state.tasks.values_mut().next().unwrap();
        task.entry.attempts = 3;
        task.status = FleetTaskLedgerStatus::Leased;
        let (summary, rows) = task_rows(&state, &run, Locale::En);
        assert!(summary.contains("0/1 Finished"));
        assert!(!summary.contains("Unchecked"));
        assert!(!rows[0].text.contains("Unchecked"));
        assert!(!rows[0].text.contains("ui/theme.css"));
        assert!(rows[0].session.is_none());
    }

    #[test]
    fn fleet_details_show_a_log_name_once_without_losing_other_logs() {
        let (run, mut state, mut query) = data();
        query.details = true;
        state.tasks.values_mut().next().unwrap().entry.attempts = 1;
        let receipt = state.receipts.values_mut().next().unwrap();
        receipt.attempt = Some(1);
        for path in ["worker/old.log", "output/next.log", "output/last.log"] {
            receipt
                .artifacts
                .push(serde_json::from_value(json!({"kind":"log","path":path})).unwrap());
        }
        let text = render(&state, &run, &query, Locale::En).unwrap();
        assert_eq!(text.matches("log · old.log").count(), 1, "{text}");
        assert!(text.contains("log · next.log"));
        assert!(text.contains("log · last.log"));
    }

    #[test]
    fn fleet_resources_only_show_worker_samples_for_current_leases() {
        let (run, mut state, _) = data();
        let usage = resources(&state, &run);
        assert_eq!(usage.active_assignments, 0);
        assert_eq!(usage.total_tokens, None);
        state.tasks.values_mut().next().unwrap().status = FleetTaskLedgerStatus::Leased;
        state.heartbeats.insert(
            "worker-2".into(),
            FleetHeartbeatState {
                timestamp: "2026-12-01T09:00:00Z".into(),
                cpu_percent: Some(19.0),
                memory_mb: Some(128),
            },
        );
        assert!(resources(&state, &run).workers[0].sample_at.is_none());
        state.heartbeats.values_mut().next().unwrap().timestamp = "2026-12-01T10:00:01Z".into();
        state.run_usage.insert(
            run.id.0.clone(),
            FleetRunUsage {
                input_tokens: 13,
                output_tokens: 6,
            },
        );
        let usage = resources(&state, &run);
        assert_eq!(usage.active_assignments, 1);
        assert_eq!(usage.total_tokens, Some(19));
        assert_eq!(usage.workers[0].cpu_percent, Some(19.));
        assert_eq!(usage.workers[0].memory_mb, Some(128));
    }

    #[test]
    fn fleet_selection_is_exact_when_saved_and_prefixes_require_unique_runs() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let _env = lock_test_env();
        let profile = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", profile.path());
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let (run, mut state, _) = data();
        let resolve_id = |state: &FleetLedgerState, id: Option<&str>| {
            resolve(state, project.path(), id, Locale::En).map(|run| run.id.0.clone())
        };
        assert_eq!(resolve_id(&state, None).unwrap(), run.id.0);
        assert_eq!(resolve_id(&state, Some("fleet-1234")).unwrap(), run.id.0);
        assert!(!state_path().unwrap().exists());
        let mut second = run.clone();
        second.id.0 = "fleet-1234ef01".into();
        state.runs.insert(second.id.0.clone(), second);
        assert!(resolve_id(&state, None).is_err());
        assert!(resolve_id(&state, Some("fleet-1234")).is_err());
        assert_eq!(resolve_id(&state, Some("1234a")).unwrap(), run.id.0);
        select(project.path(), &run.id.0).unwrap();
        assert_eq!(resolve_id(&state, None).unwrap(), run.id.0);
        assert!(selected_run(other.path()).unwrap().is_none());
        state.runs.remove(&run.id.0);
        assert!(resolve_id(&state, None).is_err());
        assert!(!project.path().join(".codewhale").exists());
    }
}
