use crate::tui::history::{GenericToolCell, HistoryCell, ToolCell, ToolStatus};

pub(super) fn long_session_history(turns: usize) -> Vec<HistoryCell> {
    let mut cells = Vec::with_capacity(turns * 4);
    for turn in 0..turns {
        cells.push(HistoryCell::User {
            content: format!("question {turn}: please look at the render path"),
        });
        cells.push(HistoryCell::Thinking {
            content: (0..8)
                .map(|row| format!("reasoning {turn}.{row} about the transcript"))
                .collect::<Vec<_>>()
                .join("\n"),
            streaming: false,
            duration_secs: Some(1.0),
        });
        cells.push(HistoryCell::Tool(ToolCell::Generic(GenericToolCell {
            name: "exec_shell".to_string(),
            status: ToolStatus::Success,
            input_summary: Some(format!("cargo check {turn}")),
            output: Some("ok\nfinished".to_string()),
            prompts: None,
            spillover_path: None,
            output_summary: None,
            is_diff: false,
        })));
        cells.push(HistoryCell::Assistant {
            content: format!(
                "Answer {turn}.\n\n- point one\n- point two\n\n```rust\nfn f() {{}}\n```"
            ),
            streaming: false,
        });
    }
    cells
}

/// A session whose every turn ends in a run of three tool calls, so the
/// collapsed-run projection (and the filtered transcript path) is live.
pub(super) fn collapsing_session_history(turns: usize) -> Vec<HistoryCell> {
    let tool = |name: &str| {
        HistoryCell::Tool(ToolCell::Generic(GenericToolCell {
            name: name.to_string(),
            status: ToolStatus::Success,
            input_summary: Some(format!("path: {name}.txt")),
            output: Some(format!("full output from {name}")),
            prompts: None,
            spillover_path: None,
            output_summary: None,
            is_diff: false,
        }))
    };
    let mut cells = Vec::with_capacity(turns * 5);
    for turn in 0..turns {
        cells.push(HistoryCell::User {
            content: format!("question {turn}: please look at the render path"),
        });
        for name in ["read_file", "list_dir", "web_search"] {
            cells.push(tool(name));
        }
        cells.push(HistoryCell::Assistant {
            content: format!("Answer {turn}.\n\n- point one\n- point two"),
            streaming: false,
        });
    }
    cells
}
