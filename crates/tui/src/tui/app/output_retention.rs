use super::App;
use crate::tui::history::{HistoryCell, ToolCell};
use crate::tui::widgets::tool_card::{ToolFamily, tool_family_for_name};
use codewhale_app_server::exec_agent::summarize_tool_output;

fn brief(output: &str) -> String {
    let text = summarize_tool_output(output);
    let first = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    first[..first.floor_char_boundary(first.len().min(384))].to_owned()
}

fn is_command(name: &str) -> bool {
    matches!(
        tool_family_for_name(name),
        ToolFamily::Run | ToolFamily::Verify
    ) || name.eq_ignore_ascii_case("bash")
}

fn is_lookup(name: &str) -> bool {
    matches!(
        tool_family_for_name(name),
        ToolFamily::Read | ToolFamily::Find
    ) || name.starts_with("mcp_")
        || ["read", "grep", "glob", "search"]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
}

impl App {
    pub(super) fn release_old_command_outputs(&mut self, previous_len: usize) {
        let first = previous_len.saturating_sub(Self::COMMAND_OUTPUT_WINDOW);
        let end = self
            .history
            .len()
            .saturating_sub(Self::COMMAND_OUTPUT_WINDOW);
        for index in first..end {
            self.release_command_output(index);
        }
    }

    pub(in crate::tui) fn release_command_output(&mut self, index: usize) {
        let Some(HistoryCell::Tool(tool)) = self.history.get_mut(index) else {
            return;
        };
        if !tool.is_success() {
            return;
        }
        match tool {
            ToolCell::Exploring(_) => {}
            ToolCell::Exec(exec) if exec.waiting.is_none() => {
                if let Some(output) = exec.output.take().or(exec.live_output.take()) {
                    exec.output_summary.get_or_insert_with(|| brief(&output));
                }
            }
            ToolCell::Generic(cell) if is_command(&cell.name) || is_lookup(&cell.name) => {
                if let Some(output) = cell.output.take() {
                    cell.output_summary = Some(brief(&output));
                }
            }
            ToolCell::Mcp(cell) if !cell.is_image => {
                if let Some(content) = cell.content.take() {
                    cell.content = Some(brief(&content));
                }
            }
            ToolCell::WebSearch(cell) => {
                if let Some(summary) = cell.summary.take() {
                    cell.summary = Some(brief(&summary));
                }
            }
            _ => return,
        }
        if let Some(detail) = self.tool_details_by_cell.get_mut(&index) {
            detail.output = None;
        }
        self.bump_history_cell(index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::history::{GenericToolCell, McpToolCell, ToolStatus, WebSearchCell};

    fn generic(name: &str, status: ToolStatus) -> HistoryCell {
        HistoryCell::Tool(ToolCell::Generic(GenericToolCell {
            name: name.into(),
            status,
            input_summary: Some("path: a.rs".into()),
            output: Some("line\n".repeat(4_000)),
            prompts: None,
            spillover_path: None,
            output_summary: None,
            is_diff: false,
        }))
    }

    fn kept(app: &App, index: usize) -> usize {
        match &app.history[index] {
            HistoryCell::Tool(ToolCell::Generic(cell)) => {
                cell.output.as_ref().map_or(0, String::len)
            }
            HistoryCell::Tool(ToolCell::Mcp(cell)) => cell.content.as_ref().map_or(0, String::len),
            HistoryCell::Tool(ToolCell::WebSearch(cell)) => {
                cell.summary.as_ref().map_or(0, String::len)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn old_reads_searches_and_mcp_results_are_let_go_but_failures_and_plans_stay() {
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(std::env::temp_dir()),
        );
        app.history.clear();
        let long = "result\n".repeat(4_000);
        let released = [
            generic("read_file", ToolStatus::Success),
            generic("grep_files", ToolStatus::Success),
            generic("mcp_docs_lookup", ToolStatus::Success),
            HistoryCell::Tool(ToolCell::Mcp(McpToolCell {
                tool: "lookup".into(),
                status: ToolStatus::Success,
                content: Some(long.clone()),
                is_image: false,
            })),
            HistoryCell::Tool(ToolCell::WebSearch(WebSearchCell {
                images: false,
                query: "tides".into(),
                status: ToolStatus::Success,
                summary: Some(long.clone()),
                source: None,
                degraded: None,
                ref_count: 1,
            })),
        ];
        let stays = [
            generic("read_file", ToolStatus::Failed),
            generic("todo_write", ToolStatus::Success),
            generic("present", ToolStatus::Success),
        ];
        let split = released.len();
        app.extend_history(released.into_iter().chain(stays));
        app.extend_history(
            (0..App::COMMAND_OUTPUT_WINDOW).map(|index| HistoryCell::User {
                content: format!("prompt {index}"),
            }),
        );
        for index in 0..split {
            assert!(kept(&app, index) < 400, "{index}: {}", kept(&app, index));
        }
        for index in split..split + 3 {
            assert_eq!(kept(&app, index), 20_000, "{index}");
        }
    }
}
