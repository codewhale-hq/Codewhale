//! Tool-run grouping for transcript collapse.

use super::{HistoryCell, ToolCell};
use codewhale_localization::{Locale, MessageId, tr};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRun {
    /// Original index of the first tool cell in `App::history`.
    pub start: usize,
    /// Number of collapsed cells in the run.
    pub count: usize,
    /// Dominant tool names, deduplicated and capped for summary rendering.
    pub tool_families: Vec<String>,
    /// Human-facing activity buckets for Cursor-style metadata rows.
    pub activity: ToolRunActivitySummary,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ToolRunActivitySummary {
    pub files: usize,
    pub searches: usize,
    pub commands: usize,
    pub edits: usize,
    pub delegates: usize,
    pub metadata: usize,
    pub other: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolRunActivity {
    File,
    Search,
    Command,
    Edit,
    Delegate,
    Metadata,
    Other,
}

impl ToolRunActivitySummary {
    fn record(&mut self, tool: &ToolCell) {
        match classify_tool_run_activity(tool) {
            ToolRunActivity::File => self.files += 1,
            ToolRunActivity::Search => self.searches += 1,
            ToolRunActivity::Command => self.commands += 1,
            ToolRunActivity::Edit => self.edits += 1,
            ToolRunActivity::Delegate => self.delegates += 1,
            ToolRunActivity::Metadata => self.metadata += 1,
            ToolRunActivity::Other => self.other += 1,
        }
    }
}

/// Detect contiguous runs of successful, low-risk tool cells.
///
/// Failed, running, command, MCP, patch, review, diff, and plan-update cells
/// split runs so important state never disappears into a summary row
/// (`ToolCell::is_collapsible_guard`); `v` / expansion keeps the grouped
/// cells' raw details available.
#[cfg(test)]
pub fn detect_tool_runs(history: &[HistoryCell], min_size: usize) -> Vec<ToolRun> {
    detect_tool_runs_from_slices(history, &[], min_size)
}

/// Detect contiguous runs across committed history plus the active in-flight
/// tail. `ToolRun::start` is always the virtual transcript index:
/// `history.len() + active_offset` for active entries.
pub fn detect_tool_runs_from_slices(
    history: &[HistoryCell],
    active_entries: &[HistoryCell],
    min_size: usize,
) -> Vec<ToolRun> {
    if min_size == 0 {
        return Vec::new();
    }

    let mut runs = Vec::new();
    let mut index = 0;
    let total_len = history.len().saturating_add(active_entries.len());
    while index < total_len {
        if !cell_at_virtual_index(history, active_entries, index)
            .is_some_and(is_collapsible_tool_cell)
        {
            index += 1;
            continue;
        }

        let start = index;
        let mut names: Vec<String> = Vec::new();
        let mut activity = ToolRunActivitySummary::default();
        while index < total_len
            && cell_at_virtual_index(history, active_entries, index)
                .is_some_and(is_collapsible_tool_cell)
        {
            if let Some(HistoryCell::Tool(tool)) =
                cell_at_virtual_index(history, active_entries, index)
            {
                let name = tool_display_name(tool);
                if !names.iter().any(|existing| existing == name) {
                    names.push(name.to_string());
                }
                activity.record(tool);
            }
            index += 1;
        }

        let count = index - start;
        if count >= min_size {
            names.truncate(3);
            runs.push(ToolRun {
                start,
                count,
                tool_families: names,
                activity,
            });
        }
    }

    runs
}

fn cell_at_virtual_index<'a>(
    history: &'a [HistoryCell],
    active_entries: &'a [HistoryCell],
    index: usize,
) -> Option<&'a HistoryCell> {
    history
        .get(index)
        .or_else(|| active_entries.get(index.checked_sub(history.len())?))
}

fn is_collapsible_tool_cell(cell: &HistoryCell) -> bool {
    matches!(cell, HistoryCell::Tool(tool) if tool.is_success() && !tool.is_collapsible_guard())
}

pub(super) fn generic_tool_name_is_collapse_guard(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    if is_metadata_tool_name(&normalized) {
        return false;
    }

    normalized.contains("patch")
        || normalized.contains("write")
        || normalized.contains("edit")
        || normalized.contains("delete")
        || normalized.contains("remove")
        || normalized.contains("commit")
        || normalized.contains("push")
        || normalized.contains("review")
}

fn is_metadata_tool_name(name: &str) -> bool {
    matches!(
        name,
        "update_plan"
            | "work_update"
            | "todo_write"
            | "todo_add"
            | "todo_update"
            | "checklist_write"
            | "checklist_add"
            | "checklist_update"
            | "checklist_list"
    )
}

fn tool_display_name(tool: &ToolCell) -> &str {
    match tool {
        ToolCell::Generic(cell) => cell.name.as_str(),
        ToolCell::Mcp(cell) => cell.tool.as_str(),
        ToolCell::WebSearch(_) => "web_search",
        ToolCell::ViewImage(_) => "view_image",
        ToolCell::DataDisplay(_) => "show_data",
        ToolCell::Exploring(_) => "explore",
        ToolCell::Exec(_) => "shell",
        ToolCell::PlanUpdate(_) => "update_plan",
        ToolCell::PatchSummary(_) => "apply_patch",
        ToolCell::Review(_) => "review",
        ToolCell::TurnWork(_) => "turn_work",
    }
}

fn classify_tool_run_activity(tool: &ToolCell) -> ToolRunActivity {
    let name = tool_display_name(tool);
    classify_tool_name_activity(name)
}

fn classify_tool_name_activity(name: &str) -> ToolRunActivity {
    let normalized = name.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "read_file" | "list_dir" | "view_image" | "explore" | "git_status" | "git_diff"
        | "git_log" | "git_show" | "git_blame" | "git_commit_plan" => ToolRunActivity::File,
        "grep_files" | "file_search" | "web_search" | "fetch_url" | "registry_sync" => {
            ToolRunActivity::Search
        }
        "shell"
        | "exec_shell"
        | "exec_shell_wait"
        | "exec_shell_interact"
        | "exec_shell_cancel"
        | "task_shell_start"
        | "task_shell_wait"
        | "start_registry_mcp_server"
        | "run_tests"
        | "run_verifiers"
        | "wait_for_dev_server"
        | "task_gate_run"
        | "validate_data" => ToolRunActivity::Command,
        "edit_file" | "apply_patch" | "write_file" | "diff" => ToolRunActivity::Edit,
        "agent" | "rlm_open" | "rlm_eval" | "rlm_configure" | "rlm_close" | "rlm" => {
            ToolRunActivity::Delegate
        }
        _ if is_metadata_tool_name(&normalized) => ToolRunActivity::Metadata,
        _ if normalized.contains("search")
            || normalized.contains("grep")
            || normalized.contains("find") =>
        {
            ToolRunActivity::Search
        }
        _ if normalized.contains("read")
            || normalized.contains("list")
            || normalized.contains("view")
            || normalized.contains("open") =>
        {
            ToolRunActivity::File
        }
        _ if normalized.contains("patch")
            || normalized.contains("write")
            || normalized.contains("edit")
            || normalized.contains("diff") =>
        {
            ToolRunActivity::Edit
        }
        _ if normalized.contains("run")
            || normalized.contains("exec")
            || normalized.contains("shell")
            || normalized.contains("test")
            || normalized.contains("check") =>
        {
            ToolRunActivity::Command
        }
        _ if normalized.contains("agent")
            || normalized.contains("delegate")
            || normalized.contains("fanout")
            || normalized.contains("rlm") =>
        {
            ToolRunActivity::Delegate
        }
        _ if normalized.contains("metadata")
            || normalized.contains("session")
            || normalized.contains("context")
            || normalized.contains("plan")
            || normalized.contains("todo") =>
        {
            ToolRunActivity::Metadata
        }
        _ => ToolRunActivity::Other,
    }
}

#[must_use]
pub fn tool_run_summary(run: &ToolRun, locale: Locale) -> String {
    let activity = &run.activity;
    let mut parts = Vec::new();
    if activity.files > 0 {
        parts.push(counted(
            activity.files,
            locale,
            MessageId::ActivityFileOne,
            MessageId::ActivityFileMany,
        ));
    }
    if activity.searches > 0 {
        parts.push(counted(
            activity.searches,
            locale,
            MessageId::ActivitySearchOne,
            MessageId::ActivitySearchMany,
        ));
    }

    let mut clauses = Vec::new();
    if !parts.is_empty() {
        let clause = tr(locale, MessageId::ActivityExplored).replace(
            "{items}",
            &parts.join(&tr(locale, MessageId::ListSeparator)),
        );
        clauses.push(with_activity_families(
            clause,
            run,
            &[ToolRunActivity::File, ToolRunActivity::Search],
            locale,
        ));
    }
    if activity.commands > 0 {
        let count = counted(
            activity.commands,
            locale,
            MessageId::ActivityCommandOne,
            MessageId::ActivityCommandMany,
        );
        let clause = tr(locale, MessageId::ActivityRan).replace("{items}", &count);
        clauses.push(with_activity_families(
            clause,
            run,
            &[ToolRunActivity::Command],
            locale,
        ));
    }
    if activity.edits > 0 {
        let count = counted(
            activity.edits,
            locale,
            MessageId::ActivityFileOne,
            MessageId::ActivityFileMany,
        );
        clauses.push(tr(locale, MessageId::ActivityEdited).replace("{items}", &count));
    }
    if activity.delegates > 0 {
        let count = counted(
            activity.delegates,
            locale,
            MessageId::ActivityTaskOne,
            MessageId::ActivityTaskMany,
        );
        clauses.push(tr(locale, MessageId::ActivityDelegated).replace("{items}", &count));
    }
    if clauses.is_empty() {
        clauses.push(tr(locale, MessageId::ActivityUpdatedMetadata).into_owned());
    }
    sentence_case_activity(clauses.join(&tr(locale, MessageId::ActivityClauseSeparator)))
}

fn with_activity_families(
    clause: String,
    run: &ToolRun,
    activities: &[ToolRunActivity],
    locale: Locale,
) -> String {
    let mut families: Vec<String> = Vec::new();
    for family in &run.tool_families {
        let label = super::tool_display_label(family).replace('_', " ");
        if label != "explore"
            && activities.contains(&classify_tool_name_activity(family))
            && !families.contains(&label)
        {
            families.push(label);
        }
    }

    if families.is_empty() {
        return clause;
    }
    tr(locale, MessageId::ActivityFamilies)
        .replace("{clause}", &clause)
        .replace(
            "{families}",
            &families.join(&tr(locale, MessageId::ListSeparator)),
        )
}

pub(super) fn counted(
    count: usize,
    locale: Locale,
    singular: MessageId,
    plural: MessageId,
) -> String {
    tr(locale, if count == 1 { singular } else { plural }).replace("{count}", &count.to_string())
}

pub(super) fn sentence_case_activity(text: String) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return text;
    };
    let mut out = String::new();
    out.extend(first.to_uppercase());
    out.push_str(chars.as_str());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_execpolicy::canonical_action::canonical_action_alias;
    use serde_json::json;

    #[test]
    fn canonical_file_mutations_never_collapse_behind_summary_rows() {
        for action in ["write", "edit", "patch"] {
            let input = json!({"action": action});
            let semantic_name = canonical_action_alias("File", &input);
            assert!(
                generic_tool_name_is_collapse_guard(semantic_name),
                "File.{action}"
            );
        }

        for action in ["read", "list", "search_name", "search_content"] {
            let input = json!({"action": action});
            let semantic_name = canonical_action_alias("File", &input);
            assert!(
                !generic_tool_name_is_collapse_guard(semantic_name),
                "File.{action}"
            );
        }
    }

    #[test]
    fn normalized_git_and_run_actions_keep_truthful_activity_buckets() {
        for action in ["status", "diff", "log", "show", "blame", "commit_plan"] {
            let input = json!({"action": action});
            assert_eq!(
                classify_tool_name_activity(canonical_action_alias("Git", &input)),
                ToolRunActivity::File,
                "Git.{action}"
            );
        }
        for action in ["tests", "verifiers"] {
            let input = json!({"action": action});
            assert_eq!(
                classify_tool_name_activity(canonical_action_alias("Run", &input)),
                ToolRunActivity::Command,
                "Run.{action}"
            );
        }
    }
}
