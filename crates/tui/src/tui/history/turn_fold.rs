use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use codewhale_engine::core::authority::ToolCategory;
use codewhale_engine::core::authority::auto_review::ToolActionKind;
use codewhale_localization::{Locale, MessageId, tr};

use super::agent_activity::{agent_never_started, is_agent_inspection};
use super::{ExecSource, HistoryCell, SubAgentCell, ToolCell, ToolStatus, TranscriptFold};
use crate::tui::underwater::exec_is_verification;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnFold {
    pub key: usize,
    pub members: Vec<usize>,
    pub running: bool,
    pub steps: usize,
    pub agents: usize,
    pub failed: usize,
    pub files: usize,
    pub added: Option<usize>,
    pub deleted: Option<usize>,
    pub duration: Option<Duration>,
}

impl TurnFold {
    #[must_use]
    pub fn contains(&self, index: usize) -> bool {
        self.members.binary_search(&index).is_ok()
    }

    #[must_use]
    pub fn host(&self) -> Option<usize> {
        self.members.first().copied()
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TurnFoldProjection {
    pub turns: Vec<TurnFold>,
    pub steps: Vec<usize>,
    pub agents: Vec<usize>,
}

impl TurnFoldProjection {
    #[must_use]
    pub fn turn_containing(&self, index: usize) -> Option<&TurnFold> {
        self.turns.iter().find(|turn| turn.contains(index))
    }
}

#[derive(Clone, Copy)]
pub struct TurnFoldInput<'a> {
    pub history: &'a [HistoryCell],
    pub active_entries: &'a [HistoryCell],
    pub open_tail: bool,
    pub open_turn_user_index: Option<usize>,
    pub echoed_queued_users: usize,
    pub superseded_todos: &'a HashSet<usize>,
    pub durations: &'a HashMap<usize, Duration>,
    pub thinking_folds: bool,
    pub cell_folds: &'a HashMap<usize, TranscriptFold>,
}

impl TurnFoldInput<'_> {
    fn subject_at(&self, index: usize) -> Option<String> {
        let cell = self
            .history
            .get(index)
            .or_else(|| self.active_entries.get(index - self.history.len()));
        match cell? {
            HistoryCell::Tool(tool) => subject(tool),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Running,
    Done,
    Failed,
    Stopped,
}

enum Part {
    Aside,
    Agent { count: usize, stays: bool },
    Step { count: usize, outcome: Outcome },
}

#[derive(Default)]
struct OpenTurn {
    key: usize,
    running: bool,
    parts: Vec<(usize, Part)>,
    paths: BTreeSet<String>,
    repeated_file: bool,
    added: usize,
    deleted: usize,
}

pub(crate) fn superseded_todo_write_indices(
    history: &[HistoryCell],
    active_entries: &[HistoryCell],
) -> HashSet<usize> {
    let mut hidden = HashSet::new();
    let mut latest = None;

    for (index, cell) in history.iter().chain(active_entries).enumerate() {
        let HistoryCell::Tool(ToolCell::Generic(tool)) = cell else {
            continue;
        };
        if tool.name != "todo_write" || tool.status != ToolStatus::Success {
            continue;
        }

        if let Some(previous) = latest.replace(index) {
            hidden.insert(previous);
        }
    }

    if let Some(index) = latest {
        let cell = history
            .get(index)
            .or_else(|| active_entries.get(index.saturating_sub(history.len())));
        if cell.is_some_and(todo_write_snapshot_is_empty) {
            hidden.insert(index);
        }
    }

    hidden
}

fn todo_write_snapshot_is_empty(cell: &HistoryCell) -> bool {
    let HistoryCell::Tool(ToolCell::Generic(tool)) = cell else {
        return false;
    };
    let Some(output) = tool.output.as_deref() else {
        return false;
    };
    let Some(json_start) = output.find('{') else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&output[json_start..]) else {
        return false;
    };
    value
        .get("items")
        .and_then(serde_json::Value::as_array)
        .is_some_and(Vec::is_empty)
}

fn infer_open_turn_user_index(
    history: &[HistoryCell],
    active_entries: &[HistoryCell],
    echoed_queued_users: usize,
) -> Option<usize> {
    let total = history.len().saturating_add(active_entries.len());
    let users: Vec<usize> = (0..total)
        .filter(|&idx| {
            history
                .get(idx)
                .or_else(|| active_entries.get(idx - history.len()))
                .is_some_and(|cell| matches!(cell, HistoryCell::User { .. }))
        })
        .collect();
    if echoed_queued_users > 0 && users.len() > echoed_queued_users {
        return Some(users[users.len() - 1 - echoed_queued_users]);
    }
    let &last_user = users.last()?;
    if last_user + 1 == total && users.len() >= 2 {
        let prev_user = users[users.len() - 2];
        let slice = (prev_user + 1)..last_user;
        let has_work = slice.clone().any(|idx| {
            history
                .get(idx)
                .is_some_and(|cell| !matches!(cell, HistoryCell::User { .. }))
        });
        let has_assistant = slice.into_iter().any(|idx| {
            history
                .get(idx)
                .is_some_and(|cell| matches!(cell, HistoryCell::Assistant { .. }))
        });
        if has_work && !has_assistant {
            return Some(prev_user);
        }
    }
    Some(last_user)
}

#[must_use]
pub fn detect_turn_folds(input: TurnFoldInput<'_>) -> TurnFoldProjection {
    let TurnFoldInput {
        history,
        active_entries,
        ..
    } = input;
    let mut projection = TurnFoldProjection::default();
    let open_from = if !input.open_tail {
        None
    } else if input.open_turn_user_index.is_some() {
        input.open_turn_user_index
    } else {
        infer_open_turn_user_index(history, active_entries, input.echoed_queued_users)
    };
    let mut current: Option<OpenTurn> = None;
    let cells = history.iter().chain(active_entries).enumerate();
    for (index, cell) in cells {
        if matches!(cell, HistoryCell::User { .. }) {
            if current.as_ref().is_some_and(|turn| turn.running) {
                continue;
            }
            if let Some(turn) = current.take() {
                close_turn(turn, input, &mut projection);
            }
            current = Some(OpenTurn {
                key: index,
                running: open_from.is_some_and(|open| index >= open),
                ..OpenTurn::default()
            });
            continue;
        }
        let Some(turn) = current.as_mut() else {
            continue;
        };
        if input.superseded_todos.contains(&index) {
            continue;
        }
        match cell {
            HistoryCell::Thinking {
                streaming: false, ..
            } if input.thinking_folds
                && input.cell_folds.get(&index) != Some(&TranscriptFold::Expanded) =>
            {
                turn.parts.push((index, Part::Aside));
            }
            HistoryCell::ApprovalReceipt(_) => turn.parts.push((index, Part::Aside)),
            HistoryCell::SubAgent(agent) => {
                let count = match agent {
                    SubAgentCell::Delegate(_) => 1,
                    SubAgentCell::Fanout(card) => card.workers.len(),
                };
                let stays = !agent.lifecycle().is_terminal() || agent.needs_attention();
                turn.parts.push((index, Part::Agent { count, stays }));
            }
            HistoryCell::Tool(tool) if stays_whole(tool) || draws_nothing(tool) => {}
            HistoryCell::Tool(tool) if leaves_the_computer(tool) => projection.steps.push(index),
            HistoryCell::Tool(tool) => {
                if let ToolCell::PatchSummary(patch) = tool
                    && patch.status == ToolStatus::Success
                    && let Some(receipt) = patch.receipt.as_ref()
                {
                    for file in &receipt.files {
                        if !turn.paths.insert(file.path.clone()) {
                            turn.repeated_file = true;
                        }
                    }
                    turn.added += receipt.added;
                    turn.deleted += receipt.deleted;
                }
                turn.parts.push((
                    index,
                    Part::Step {
                        count: match tool {
                            ToolCell::Exploring(cell) => cell.entries.len().max(1),
                            _ => 1,
                        },
                        outcome: match tool.status() {
                            Some(ToolStatus::Failed | ToolStatus::Warning) => Outcome::Failed,
                            Some(ToolStatus::Stopped) => Outcome::Stopped,
                            Some(status) if status.is_active() => Outcome::Running,
                            _ => Outcome::Done,
                        },
                    },
                ));
            }
            _ => {}
        }
    }
    if let Some(turn) = current.take() {
        close_turn(turn, input, &mut projection);
    }
    projection
}

fn close_turn(turn: OpenTurn, input: TurnFoldInput<'_>, projection: &mut TurnFoldProjection) {
    let mut fold = TurnFold {
        key: turn.key,
        members: Vec::with_capacity(turn.parts.len()),
        running: turn.running,
        steps: 0,
        agents: 0,
        failed: 0,
        files: turn.paths.len(),
        added: (!turn.repeated_file).then_some(turn.added),
        deleted: (!turn.repeated_file).then_some(turn.deleted),
        duration: input.durations.get(&turn.key).copied(),
    };
    let went_well = |part: &Part| {
        matches!(
            part,
            Part::Step {
                outcome: Outcome::Done,
                ..
            }
        )
    };
    let last_success = turn.parts.iter().rposition(|(_, part)| went_well(part));
    for (at, (index, part)) in turn.parts.iter().enumerate() {
        match part {
            Part::Aside => {}
            Part::Agent { stays, .. } if *stays && !turn.running => {
                projection.agents.push(*index);
                continue;
            }
            Part::Agent { count, .. } => fold.agents += count,
            Part::Step { count, outcome } => {
                let unsettled = match outcome {
                    Outcome::Running => true,
                    Outcome::Failed => last_success.is_none_or(|last| at > last),
                    Outcome::Done | Outcome::Stopped => false,
                };
                if unsettled && !turn.running {
                    projection.steps.push(*index);
                    continue;
                }
                fold.steps += count;
                let made_good = || {
                    let failed = input.subject_at(*index);
                    turn.parts[at + 1..].iter().any(|(later, part)| {
                        went_well(part)
                            && settles(input.subject_at(*later).as_deref(), failed.as_deref())
                    })
                };
                if *outcome == Outcome::Failed && !turn.running && !made_good() {
                    fold.failed += 1;
                }
            }
        }
        fold.members.push(*index);
    }
    if fold.steps == 0 && fold.members.len() == 1 {
        if fold.agents > 0 {
            projection.agents.extend(fold.members);
        }
        return;
    }
    if !fold.members.is_empty() {
        projection.turns.push(fold);
    }
}

fn stays_whole(tool: &ToolCell) -> bool {
    match tool {
        ToolCell::Exec(cell) => cell.source == ExecSource::User,
        ToolCell::Review(_) | ToolCell::DataDisplay(_) => true,
        ToolCell::Generic(cell) => cell.waits_for_person() || cell.name == "present",
        _ => false,
    }
}

fn draws_nothing(tool: &ToolCell) -> bool {
    matches!(tool, ToolCell::Generic(cell) if cell.name == "agent"
        && !is_agent_inspection(cell)
        && !agent_never_started(cell))
}

fn leaves_the_computer(tool: &ToolCell) -> bool {
    thread_local! {
        static KNOWN: RefCell<HashMap<String, bool>> = RefCell::default();
    }
    let (call, name, params, category) = match tool {
        ToolCell::Exec(cell) => (&cell.command, "bash", true, ToolCategory::Shell),
        ToolCell::Mcp(cell) => (
            &cell.tool,
            cell.tool.as_str(),
            false,
            ToolCategory::McpAction,
        ),
        _ => return false,
    };
    KNOWN.with_borrow_mut(|known| {
        if let Some(found) = known.get(call) {
            return *found;
        }
        let params = if params {
            serde_json::json!({ "command": call })
        } else {
            serde_json::Value::Null
        };
        let found = sends(call)
            || matches!(
                ToolActionKind::from_tool_call(name, &params, category, None),
                ToolActionKind::Publish | ToolActionKind::Destructive
            );
        known.insert(call.clone(), found);
        found
    })
}

fn sends(command: &str) -> bool {
    command.split(['&', ';', '|', '\n']).any(|run| {
        let mut words = run
            .split_whitespace()
            .skip_while(|word| *word == "sudo" || word.contains('='));
        let program = words.next().unwrap_or_default();
        let mut names_a_place = false;
        let mut words = words.filter(|word| {
            let place = std::mem::replace(
                &mut names_a_place,
                matches!(*word, "-C" | "-c" | "-R" | "--repo"),
            );
            !place && !word.starts_with('-')
        });
        let verb = words.next().unwrap_or_default();
        match program {
            "git" => verb == "push",
            "gh" => words.next().is_some_and(|verb| {
                matches!(
                    verb,
                    "create"
                        | "merge"
                        | "close"
                        | "reopen"
                        | "edit"
                        | "comment"
                        | "review"
                        | "ready"
                        | "delete"
                        | "upload"
                )
            }),
            _ => matches!(verb, "publish" | "deploy"),
        }
    })
}

fn subject(tool: &ToolCell) -> Option<String> {
    match tool {
        ToolCell::PatchSummary(patch) => (!patch.path.is_empty()).then(|| patch.path.clone()),
        ToolCell::Exec(cell) => {
            let check = cell
                .command
                .split("&&")
                .map(str::trim)
                .find(|run| exec_is_verification(run))?;
            let run = check.split(['|', '>', ';', '\n']).next()?;
            let run = run.split(" -- ").next()?;
            let words = run.split_whitespace().filter(|word| *word != "2");
            Some(words.collect::<Vec<_>>().join(" "))
        }
        _ => None,
    }
}

fn settles(later: Option<&str>, failed: Option<&str>) -> bool {
    match (later, failed) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(later), Some(failed)) => failed
            .strip_prefix(later)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')),
    }
}

#[must_use]
pub fn turn_fold_headline(fold: &TurnFold, locale: Locale) -> String {
    let counted = super::tool_run::counted;
    let agents = (fold.agents > 0).then(|| {
        counted(
            fold.agents,
            locale,
            MessageId::FooterAgentSingular,
            MessageId::FooterAgentsPlural,
        )
    });
    let worked = fold
        .duration
        .filter(|duration| !fold.running && duration.as_secs() > 0)
        .map(|duration| {
            tr(locale, MessageId::TurnWorkedFor).replace(
                "{duration}",
                &codewhale_command_contract::elapsed::format_elapsed_secs(duration.as_secs()),
            )
        });
    let steps = (worked.is_none() && fold.steps > 0).then(|| {
        counted(
            fold.steps,
            locale,
            MessageId::TurnStepOne,
            MessageId::TurnStepMany,
        )
    });
    let mut parts: Vec<_> = worked.into_iter().chain(steps).chain(agents).collect();
    if parts.is_empty() {
        parts.push(tr(locale, MessageId::TranscriptThought).into_owned());
    }
    super::tool_run::sentence_case_activity(parts.join(" \u{00B7} "))
}

#[must_use]
pub fn turn_fold_files(fold: &TurnFold, locale: Locale) -> Option<String> {
    (fold.files > 0 && !fold.running).then(|| {
        super::tool_run::counted(
            fold.files,
            locale,
            MessageId::TurnFileChangedOne,
            MessageId::BackgroundFilesChanged,
        )
    })
}

#[must_use]
pub fn turn_fold_failed(fold: &TurnFold, locale: Locale) -> Option<String> {
    (fold.failed > 0).then(|| {
        tr(locale, MessageId::WorkflowCountFailed).replace("{count}", &fold.failed.to_string())
    })
}

#[must_use]
pub fn turn_fold_changes(fold: &TurnFold, locale: Locale, ascii_safe: bool) -> Option<String> {
    let files = turn_fold_files(fold, locale)?;
    Some(match (fold.added, fold.deleted) {
        (Some(added), Some(deleted)) => {
            let minus = if ascii_safe { "-" } else { "\u{2212}" };
            format!("{files} +{added} {minus}{deleted}")
        }
        _ => files,
    })
}

#[cfg(test)]
#[must_use]
pub fn turn_fold_diff(fold: &TurnFold, cells: impl Fn(usize) -> Option<HistoryCell>) -> String {
    turn_fold_diff_with_external_paths(fold, cells, false)
}

#[must_use]
pub fn turn_fold_diff_with_external_paths(
    fold: &TurnFold,
    cells: impl Fn(usize) -> Option<HistoryCell>,
    show_external_paths: bool,
) -> String {
    let mut diff = String::new();
    for &index in &fold.members {
        if let Some(HistoryCell::Tool(ToolCell::PatchSummary(patch))) = cells(index)
            && let Some(receipt) = patch.receipt.as_ref()
        {
            diff.push_str(receipt.display_diff_for(show_external_paths));
            if !diff.ends_with('\n') {
                diff.push('\n');
            }
        }
    }
    diff
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::history::file_mutation::{
        FileMutationFile, FileMutationOutcome, FileMutationReceipt,
    };
    use crate::tui::history::{PatchSummaryCell, ToolCell};

    fn patch_cell(path: &str, added: usize, deleted: usize) -> HistoryCell {
        HistoryCell::Tool(ToolCell::PatchSummary(PatchSummaryCell {
            path: path.to_string(),
            summary: String::new(),
            status: ToolStatus::Success,
            error: None,
            receipt: Some(FileMutationReceipt {
                exact_diff: String::new(),
                display_diff: String::new(),
                files: vec![FileMutationFile {
                    path: path.to_string(),
                    previous_path: None,
                    outcome: FileMutationOutcome::Updated,
                }],
                external_display: None,
                added,
                deleted,
            }),
        }))
    }

    fn folds(history: &[HistoryCell]) -> TurnFoldProjection {
        detect_turn_folds(TurnFoldInput {
            history,
            active_entries: &[],
            open_tail: false,
            open_turn_user_index: None,
            echoed_queued_users: 0,
            superseded_todos: &HashSet::new(),
            durations: &HashMap::new(),
            thinking_folds: true,
            cell_folds: &HashMap::new(),
        })
    }

    #[test]
    fn turn_fold_changes_uses_typographic_minus_and_ascii_fallback() {
        let fold = TurnFold {
            key: 0,
            members: vec![1],
            running: false,
            steps: 1,
            agents: 0,
            failed: 0,
            files: 2,
            added: Some(10),
            deleted: Some(3),
            duration: None,
        };
        assert_eq!(
            turn_fold_changes(&fold, Locale::En, false).as_deref(),
            Some("2 files changed +10 \u{2212}3")
        );
        assert_eq!(
            turn_fold_changes(&fold, Locale::En, true).as_deref(),
            Some("2 files changed +10 -3")
        );
    }

    #[test]
    fn repeated_edits_to_same_file_clear_ambiguous_line_counts() {
        let history = vec![
            HistoryCell::User {
                content: "edit".to_string(),
            },
            patch_cell("src/a.rs", 5, 2),
            patch_cell("src/a.rs", 3, 1),
        ];
        let projection = folds(&history);
        assert_eq!(projection.turns.len(), 1);
        let fold = &projection.turns[0];
        assert_eq!(fold.files, 1);
        assert_eq!(fold.added, None);
        assert_eq!(fold.deleted, None);
        assert_eq!(
            turn_fold_changes(fold, Locale::En, false).as_deref(),
            Some("1 file changed")
        );
    }

    #[test]
    fn turn_fold_diff_respects_external_path_opt_in() {
        let result = codewhale_engine::tools::spec::ToolResult::success("ok").with_metadata(
            serde_json::json!({
                "mutation": {
                    "diff": "--- a//Users/alice/private.rs\n+++ b//Users/alice/private.rs\n@@ -1 +1 @@\n-old\n+new\n",
                    "files": [{ "path": "/Users/alice/private.rs", "outcome": "updated" }],
                    "renames": []
                }
            }),
        );
        let receipt =
            FileMutationReceipt::from_success(std::path::Path::new("/workspace/project"), &result)
                .expect("receipt");
        let cell = || {
            HistoryCell::Tool(ToolCell::PatchSummary(PatchSummaryCell {
                path: "<external file>".to_string(),
                summary: String::new(),
                status: ToolStatus::Success,
                error: None,
                receipt: Some(receipt.clone()),
            }))
        };
        let fold = TurnFold {
            key: 0,
            members: vec![0],
            running: false,
            steps: 1,
            agents: 0,
            failed: 0,
            files: 1,
            added: Some(1),
            deleted: Some(1),
            duration: None,
        };
        let redacted = turn_fold_diff(&fold, |_| Some(cell()));
        assert!(redacted.contains("--- a/<external file>"), "{redacted}");
        assert!(!redacted.contains("alice"), "{redacted}");
        let shown = turn_fold_diff_with_external_paths(&fold, |_| Some(cell()), true);
        assert!(shown.contains("--- a//Users/alice/private.rs"), "{shown}");
        assert!(!shown.contains("<external file>"), "{shown}");
    }
}
