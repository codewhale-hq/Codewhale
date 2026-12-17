use std::path::PathBuf;

use codewhale_localization::Locale;
use codewhale_tui_kit::ui_text::{line_to_plain, text_display_width};
use ratatui::style::Color;
use ratatui::text::Line;

use super::super::{
    ExecCell, ExecSource, ExploringCell, ExploringEntry, GenericToolCell, HistoryCell, McpToolCell,
    RenderMode, ReviewCell, ToolCell, ToolStatus, TranscriptRenderOptions,
};
use crate::tui::key_shortcuts::tool_details_shortcut_label;
use crate::tui::transcript::TranscriptViewCache;

const MISSING: &str = "Tool 'prune_context' is not available in the current tool catalog. \
    Did you mean: prune_context, Run? You can also use tools.search in execute_tools to \
    discover tools.";
const DENIED: &str = "Failed to authorize tool execution: Tool 'Bash' denied by user — the call \
    was not approved. Do not retry the same call; present what you intended and wait.";
const UNREADABLE: &str = "Failed to execute tool: Failed to read \
    /workspace/crates/tui/src/report-2026.txt: No such file or directory (os error 2)";
const WIDTHS: [u16; 3] = [40, 80, 160];

fn generic(name: &str, status: ToolStatus, output: &str) -> GenericToolCell {
    GenericToolCell {
        name: name.to_string(),
        status,
        input_summary: None,
        output: Some(output.to_string()),
        prompts: None,
        spillover_path: None,
        output_summary: None,
        is_diff: false,
    }
}

fn shell(status: ToolStatus, output: &str) -> HistoryCell {
    HistoryCell::Tool(ToolCell::Exec(ExecCell {
        command: "cargo build".to_string(),
        description: None,
        status,
        output: Some(output.to_string()),
        live_output: None,
        shell_task_id: None,
        owner_agent_id: None,
        owner_agent_name: None,
        started_at: None,
        duration_ms: None,
        stale_elapsed_since_output_ms: None,
        waiting: None,
        source: ExecSource::Assistant,
        interaction: None,
        output_summary: None,
    }))
}

fn failed(name: &str, output: &str) -> HistoryCell {
    HistoryCell::Tool(ToolCell::Generic(generic(name, ToolStatus::Failed, output)))
}

fn densities() -> [TranscriptRenderOptions; 2] {
    [false, true].map(|calm_mode| TranscriptRenderOptions {
        calm_mode,
        show_tool_details: !calm_mode,
        low_motion: true,
        ..TranscriptRenderOptions::default()
    })
}

fn rows(cell: &HistoryCell, width: u16, options: TranscriptRenderOptions) -> Vec<Line<'static>> {
    let mut cache = TranscriptViewCache::new();
    cache.ensure(std::slice::from_ref(cell), &[1], width, options);
    cache.lines().to_vec()
}

fn is_rail(word: &str) -> bool {
    word.chars()
        .all(|ch| ('\u{2500}'..='\u{259F}').contains(&ch))
}

fn prose(lines: &[Line<'static>]) -> String {
    lines
        .iter()
        .map(line_to_plain)
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .filter(|word| !is_rail(word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn letters(text: &str) -> String {
    text.split_whitespace()
        .filter(|word| !is_rail(word))
        .collect()
}

fn joined(lines: &[Line<'static>]) -> String {
    letters(&prose(lines))
}

fn assert_fits(lines: &[Line<'static>], width: u16) {
    for line in lines {
        let plain = line_to_plain(line);
        assert!(
            text_display_width(&plain) <= usize::from(width),
            "row is wider than {width}: {plain:?}"
        );
    }
}

#[test]
fn every_kind_of_failure_reads_in_full_at_every_width() {
    let reviewed = HistoryCell::Tool(ToolCell::Review(ReviewCell {
        target: "working tree".to_string(),
        status: ToolStatus::Failed,
        output: None,
        error: Some(UNREADABLE.to_string()),
    }));
    let explored = HistoryCell::Tool(ToolCell::Exploring(ExploringCell {
        entries: vec![ExploringEntry {
            label: "Read report".to_string(),
            search: false,
            status: ToolStatus::Failed,
            error: Some(UNREADABLE.to_string()),
        }],
    }));
    let mcp = HistoryCell::Tool(ToolCell::Mcp(McpToolCell {
        tool: "linear_get_issue".to_string(),
        status: ToolStatus::Failed,
        content: Some(UNREADABLE.to_string()),
        is_image: false,
    }));
    let mut waited = generic("agent", ToolStatus::Failed, UNREADABLE);
    waited.input_summary = Some("action: wait".to_string());
    let cases = [
        ("missing tool", failed("prune_context", MISSING), MISSING),
        ("plain error", failed("read_file", UNREADABLE), UNREADABLE),
        ("denied call", failed("bash", DENIED), DENIED),
        ("shell", shell(ToolStatus::Failed, UNREADABLE), UNREADABLE),
        ("denied shell", shell(ToolStatus::Failed, DENIED), DENIED),
        ("review", reviewed, UNREADABLE),
        ("read", explored, UNREADABLE),
        ("mcp", mcp, UNREADABLE),
        (
            "agent wait",
            HistoryCell::Tool(ToolCell::Generic(waited)),
            UNREADABLE,
        ),
        ("agent start", failed("agent", DENIED), DENIED),
    ];
    for (label, cell, reason) in cases {
        for width in WIDTHS {
            for options in densities() {
                let lines = rows(&cell, width, options);
                assert_fits(&lines, width);
                assert!(
                    joined(&lines).contains(&letters(reason)),
                    "{label} at {width} (calm {}): {lines:#?}",
                    options.calm_mode
                );
            }
        }
    }
}

#[test]
fn a_successful_call_still_takes_one_row() {
    for width in WIDTHS {
        for options in densities() {
            for name in ["read_file", "prune_context", "grep_files"] {
                let cell = HistoryCell::Tool(ToolCell::Generic(generic(
                    name,
                    ToolStatus::Success,
                    &UNREADABLE.repeat(4),
                )));
                assert_eq!(rows(&cell, width, options).len(), 1, "{name}");
            }
        }
    }
}

#[test]
fn a_successful_shell_preview_keeps_one_row_per_path_line() {
    let output = format!("{UNREADABLE}\n{UNREADABLE}");
    for options in densities() {
        let lines = rows(&shell(ToolStatus::Success, &output), 40, options);
        assert_eq!(lines.len(), 3, "{lines:#?}");
    }
}

#[test]
fn a_very_long_failure_is_bounded_and_names_the_details_key() {
    let reason = format!("{MISSING} {}", "retry with a narrower request ".repeat(200));
    let key = tool_details_shortcut_label();
    for name in ["prune_context", "read_file"] {
        for width in WIDTHS {
            for options in densities() {
                let lines = rows(&failed(name, &reason), width, options);
                assert_fits(&lines, width);
                assert!(lines.len() <= 8, "{name} at {width}: {lines:#?}");
                assert!(prose(&lines).contains("Tool 'prune_context' is not"));
                assert_eq!(prose(&lines).matches(key.as_ref()).count(), 1);
            }
        }
    }
}

#[test]
fn a_shortened_shell_failure_shows_its_error_without_the_storage_path() {
    let build = (0..40)
        .map(|index| format!("Compiling crate-{index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let output = format!(
        "{build}\n\n… 64.0 KB of output omitted (900 lines) — full output at \
         /Users/private/.codewhale/sessions/a/artifacts/hash.txt; {} call retrieve_tool_result \
         with ref=\"art_1\"\n\n…\nerror[E0308]: mismatched types in src/lib.rs",
        codewhale_tools::names::SPILLOVER_RECOVERY_HINT
    );
    let key = tool_details_shortcut_label();
    let mut spilled = generic("run_tests", ToolStatus::Failed, &output);
    spilled.spillover_path = Some(PathBuf::from("/Users/private/hash.txt"));
    for cell in [
        shell(ToolStatus::Failed, &output),
        HistoryCell::Tool(ToolCell::Generic(spilled)),
    ] {
        for width in WIDTHS {
            for options in densities() {
                let lines = rows(&cell, width, options);
                let text = prose(&lines);
                assert_fits(&lines, width);
                assert!(text.contains("error[E0308]: mismatched"), "{text}");
                assert!(!text.contains("/Users/private"), "{text}");
                assert!(!text.contains("retrieve_tool_result"), "{text}");
                assert_eq!(text.matches(key.as_ref()).count(), 1, "{text}");
            }
        }
    }
    for options in densities() {
        let text = prose(&rows(&shell(ToolStatus::Success, &output), 80, options));
        assert!(!text.contains("E0308"), "{text}");
    }
}

#[test]
fn the_schema_echo_for_the_model_does_not_crowd_out_the_reason() {
    let echo = format!(
        "Error: {MISSING}\nTool validation feedback: {{\"valid_shape\":\"{}\"}}",
        "x".repeat(600)
    );
    for name in ["prune_context", "read_file"] {
        let cell = failed(name, &echo);
        let lines = rows(&cell, 40, densities()[1]);
        assert!(joined(&lines).contains(&letters(MISSING)), "{lines:#?}");
        assert!(!prose(&lines).contains("valid_shape"), "{lines:#?}");
        assert!(prose(&cell.transcript_lines(80)).contains("valid_shape"));
    }
}

#[test]
fn wide_characters_and_colour_survive_the_wrap() {
    let family = "👩\u{200d}👩\u{200d}👧";
    let reason = format!(
        "无法读取 /工作区/报告.txt：文件不存在，请检查路径后重试 {family} \
         \u{1b}[31merror\u{1b}[0m in src/lib.rs {family} 整理上下文"
    );
    let plain = reason.replace("\u{1b}[31m", "").replace("\u{1b}[0m", "");
    for width in [32, 40, 80] {
        for cell in [
            failed("read_file", &reason),
            shell(ToolStatus::Failed, &reason),
        ] {
            let lines = rows(&cell, width, densities()[1]);
            assert_fits(&lines, width);
            assert!(joined(&lines).contains(&letters(&plain)), "{lines:#?}");
            assert!(
                lines.iter().any(|line| line.to_string().contains(family)),
                "a joined emoji stays on one row: {lines:#?}"
            );
            let coloured = lines
                .iter()
                .flat_map(|line| &line.spans)
                .filter(|span| span.content.contains("error"))
                .collect::<Vec<_>>();
            assert!(!coloured.is_empty());
            assert!(
                coloured
                    .iter()
                    .all(|span| span.style.fg == Some(Color::Red)),
                "{coloured:#?}"
            );
        }
    }
}

#[test]
fn an_agent_that_started_leaves_its_failure_to_the_delegate_card() {
    let cell = generic(
        "agent",
        ToolStatus::Failed,
        r#"{"agent_id":"agent_scout_1","status":"failed"}"#,
    );
    for mode in [RenderMode::Live, RenderMode::Transcript] {
        assert!(
            cell.lines_with_mode_and_locale(80, true, mode, Locale::En)
                .is_empty()
        );
    }
}
