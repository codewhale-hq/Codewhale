use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::tui::active_cell::ActiveCell;
use crate::tui::app::{App, ToolCollapseMode};
use crate::tui::history::{
    ExecCell, ExecSource, GenericToolCell, HistoryCell, ToolCell, ToolStatus,
};
use crate::tui::test_support::{test_app_with_options, test_tui_options};
use crate::tui::widgets::ChatWidget;
use crate::tui::widgets::renderable::Renderable;

fn test_app() -> App {
    let mut app = test_app_with_options(test_tui_options(std::env::temp_dir()));
    app.low_motion = true;
    app.tool_collapse_mode = ToolCollapseMode::Compact;
    app.tool_collapse_threshold = 3;
    app
}

fn buffer_text(buf: &Buffer, area: Rect) -> String {
    let mut out = String::new();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn tool_cell(name: &str, status: ToolStatus) -> HistoryCell {
    HistoryCell::Tool(ToolCell::Generic(GenericToolCell {
        name: name.to_string(),
        status,
        input_summary: Some(format!("arg for {name}")),
        output: Some(format!("output from {name}")),
        prompts: None,
        spillover_path: None,
        output_summary: None,
        is_diff: false,
    }))
}

fn exec_cell(command: &str, status: ToolStatus) -> HistoryCell {
    HistoryCell::Tool(ToolCell::Exec(ExecCell {
        command: command.to_string(),
        status,
        output: None,
        live_output: None,
        shell_task_id: None,
        owner_agent_id: None,
        owner_agent_name: None,
        started_at: Some(Instant::now()),
        duration_ms: None,
        stale_elapsed_since_output_ms: None,
        waiting: None,
        source: ExecSource::Assistant,
        description: None,
        interaction: None,
        output_summary: None,
    }))
}

#[test]
fn a_separate_command_updates_the_cached_failure_count_without_joining_the_fold() {
    let mut app = test_app();
    app.add_message(HistoryCell::User {
        content: "go".into(),
    });
    app.add_message(tool_cell("read_file", ToolStatus::Success));
    app.add_message(exec_cell("git push origin tide", ToolStatus::Running));
    let area = Rect::new(0, 0, 80, 24);
    let draw = |app: &mut App| {
        let mut buf = Buffer::empty(area);
        ChatWidget::new(app, area).render(area, &mut buf);
        buffer_text(&buf, area)
    };
    assert!(!draw(&mut app).contains("1 failed"));
    let HistoryCell::Tool(ToolCell::Exec(exec)) = &mut app.history[2] else {
        panic!("missing push");
    };
    exec.status = ToolStatus::Failed;
    exec.output = Some("error: remote unavailable".into());
    app.bump_history_cell(2);
    let failed = draw(&mut app);
    assert!(failed.contains("remote unavailable"), "{failed}");
    assert!(
        app.turn_work_at(1).unwrap().words().contains("1 failed"),
        "{failed}"
    );
    assert_eq!(app.collapsed_cell_map, [0, 1, 2]);

    app.add_message(exec_cell("git push origin tide", ToolStatus::Success));
    let retried = draw(&mut app);
    assert!(
        !app.turn_work_at(1).unwrap().words().contains("1 failed"),
        "{retried}"
    );
    assert_eq!(app.collapsed_cell_map, [0, 1, 2, 3]);
}

#[test]
fn a_short_tool_label_never_overrides_the_recorded_arguments() {
    use crate::tui::app::ToolDetailRecord;
    let mut app = test_app();
    app.add_message(HistoryCell::User {
        content: "go".into(),
    });
    for (index, status) in [(1, ToolStatus::Failed), (2, ToolStatus::Success)] {
        app.add_message(tool_cell("read_file", status));
        app.tool_details_by_cell.insert(
            index,
            ToolDetailRecord {
                tool_id: index.to_string(),
                tool_name: "read_file".into(),
                input: serde_json::json!({"path": "log.txt", "offset": index}),
                output: None,
            },
        );
    }
    let projection = app.turn_fold_projection();
    assert_eq!(projection.steps, [1]);
    assert_eq!(projection.turns[0].failed, 1);

    app.tool_details_by_cell.get_mut(&2).unwrap().input["offset"] = serde_json::json!(1);
    let retried = app.turn_fold_projection();
    assert!(retried.steps.is_empty());
    assert_eq!(retried.turns[0].failed, 0);
}

fn exploration_retry(name: &str, input: &serde_json::Value) -> App {
    use crate::tui::tool_routing::{handle_tool_call_complete, handle_tool_call_started};
    use codewhale_engine::tools::spec::ToolResult;

    let mut app = test_app();
    app.add_message(HistoryCell::User {
        content: "look for tide".into(),
    });
    for (id, result) in [
        ("first", ToolResult::error("temporarily unavailable")),
        ("retry", ToolResult::success("found")),
    ] {
        handle_tool_call_started(&mut app, id, name, input);
        handle_tool_call_complete(&mut app, id, name, &Ok(result));
    }
    app.flush_active_cell();
    assert!(matches!(
        app.history[1],
        HistoryCell::Tool(ToolCell::Exploring(_))
    ));
    app
}

#[test]
fn old_exploration_retires_only_the_successful_result_and_preserves_inputs() {
    let input = serde_json::json!({"path":"log.txt"});
    let mut app = exploration_retry("read_file", &input);
    app.extend_history((1..App::COMMAND_OUTPUT_WINDOW).map(|_| HistoryCell::User {
        content: "later".into(),
    }));
    assert_eq!(
        app.tool_details_by_cell[&2].output.as_deref(),
        Some("found")
    );
    app.add_message(HistoryCell::User {
        content: "next".into(),
    });
    assert_eq!(
        app.tool_details_by_cell[&1].output.as_deref(),
        Some("temporarily unavailable")
    );
    assert!(app.tool_details_by_cell[&2].output.is_none());
    assert_eq!(app.tool_details_by_cell[&2].input, input);
}

#[test]
fn an_exploration_failure_folds_only_after_the_same_recorded_call_succeeds() {
    use serde_json::json;

    for (name, input) in [
        ("read", json!({"path":"log.txt", "offset":1})),
        ("read_file", json!({"path":"log.txt", "offset":1})),
        ("grep_files", json!({"pattern":"tide", "path":"src"})),
        ("list_dir", json!({"path":"src"})),
        ("list_files", json!({"path":"src"})),
    ] {
        let mut app = exploration_retry(name, &input);
        let retried = app.turn_fold_projection();
        assert!(retried.steps.is_empty(), "{name}");
        assert_eq!(retried.turns[0].failed, 0, "{name}");
        assert_eq!(retried.turns[0].steps, 2, "{name}");

        app.tool_details_by_cell.get_mut(&2).unwrap().input["offset"] = json!(2);
        let different = app.turn_fold_projection();
        assert_eq!(different.steps, [1], "{name}");
        assert_eq!(different.turns[0].failed, 1, "{name}");

        let detail = app.tool_details_by_cell.get_mut(&2).unwrap();
        detail.input = input;
        detail.tool_name = "other".into();
        assert_eq!(app.turn_fold_projection().steps, [1], "{name}");

        app.tool_details_by_cell.clear();
        assert_eq!(app.turn_fold_projection().steps, [1], "{name}");
    }
}

#[test]
fn a_single_record_never_settles_a_group_of_failed_reads() {
    let mut app = exploration_retry("read", &serde_json::json!({"path":"a.rs"}));
    let HistoryCell::Tool(ToolCell::Exploring(group)) = &mut app.history[1] else {
        panic!("expected an exploration");
    };
    let mut other = group.entries[0].clone();
    other.label = "b.rs".into();
    group.entries.push(other);
    let unresolved = app.turn_fold_projection();
    assert_eq!(unresolved.steps, [1]);
    assert_eq!(unresolved.turns[0].failed, 2);
}

#[test]
fn recorded_retries_must_match_the_command_directory_owner_and_patch_contents() {
    use crate::tui::app::ToolDetailRecord;
    use crate::tui::history::PatchSummaryCell;
    use serde_json::json;

    for name in ["exec_shell", "edit_file"] {
        let mut app = test_app();
        app.add_message(HistoryCell::User {
            content: "go".into(),
        });
        for (index, status, value) in [(1, ToolStatus::Failed, "a"), (2, ToolStatus::Success, "b")]
        {
            let (cell, input) = if name == "exec_shell" {
                (
                    exec_cell("cargo test", status),
                    json!({"command":"cargo test", "cwd":value}),
                )
            } else {
                (
                    HistoryCell::Tool(ToolCell::PatchSummary(PatchSummaryCell {
                        path: "lib.rs".into(),
                        summary: String::new(),
                        status,
                        error: None,
                        receipt: None,
                    })),
                    json!({"path":"lib.rs","old_string":"old","new_string":value}),
                )
            };
            app.add_message(cell);
            app.tool_details_by_cell.insert(
                index,
                ToolDetailRecord {
                    tool_id: index.to_string(),
                    tool_name: name.into(),
                    input,
                    output: None,
                },
            );
        }
        let unresolved = app.turn_fold_projection();
        assert_eq!(unresolved.steps, [1], "{name}");
        assert_eq!(unresolved.turns[0].failed, 1, "{name}");
        let original = app.tool_details_by_cell[&1].input.clone();
        app.tool_details_by_cell.get_mut(&2).unwrap().input = original;
        let retried = app.turn_fold_projection();
        assert!(retried.steps.is_empty(), "{name}");
        assert_eq!(retried.turns[0].failed, 0, "{name}");
        if let HistoryCell::Tool(ToolCell::Exec(exec)) = &mut app.history[2] {
            exec.owner_agent_id = Some("other".into());
            assert_eq!(app.turn_fold_projection().steps, [1]);
        }
        app.tool_details_by_cell.remove(&1);
        assert_eq!(app.turn_fold_projection().steps, [1], "{name}");
    }
}

#[test]
fn streaming_text_appends_skip_collapse_projection_rebuild_while_tool_and_active_changes_rebuild() {
    let mut app = test_app();
    app.add_message(tool_cell("read_file", ToolStatus::Success));
    app.add_message(tool_cell("list_dir", ToolStatus::Success));
    app.add_message(tool_cell("web_search", ToolStatus::Success));
    app.add_message(HistoryCell::Assistant {
        content: "hello".to_string(),
        streaming: true,
    });
    let assistant_idx = app.history.len() - 1;
    app.streaming_message_index = Some(assistant_idx);

    let area = Rect::new(0, 0, 90, 24);
    let render = |app: &mut App| -> String {
        let mut buf = Buffer::empty(area);
        ChatWidget::new(app, area).render(area, &mut buf);
        buffer_text(&buf, area)
    };

    let first = render(&mut app);
    assert!(first.contains("hello"), "{first}");
    assert_eq!(app.tool_run_cache.projection_builds, 1);

    crate::tui::ui::append_streaming_text(&mut app, assistant_idx, " world");
    let second = render(&mut app);
    assert!(second.contains("hello world"), "{second}");
    assert_eq!(app.tool_run_cache.projection_builds, 1);

    crate::tui::ui::append_streaming_text(&mut app, assistant_idx, "!");
    let third = render(&mut app);
    assert!(third.contains("hello world!"), "{third}");
    assert_eq!(app.tool_run_cache.projection_builds, 1);

    let active = app.active_cell.get_or_insert_with(ActiveCell::new);
    let active_idx = active.push_tool("t-live", exec_cell("cargo check", ToolStatus::Running));
    app.bump_active_cell_revision();
    let with_active = render(&mut app);
    assert!(with_active.contains("cargo check"), "{with_active}");
    assert_eq!(app.tool_run_cache.projection_builds, 2);

    if let Some(active) = app.active_cell.as_mut()
        && let Some(HistoryCell::Tool(ToolCell::Exec(exec))) = active.entry_mut(active_idx)
    {
        exec.status = ToolStatus::Success;
    }
    app.bump_active_cell_revision();
    let _ = render(&mut app);
    assert_eq!(app.tool_run_cache.projection_builds, 3);

    if let Some(HistoryCell::Tool(ToolCell::Generic(generic))) = app.history.get_mut(0) {
        generic.status = ToolStatus::Failed;
    }
    app.bump_history_cell(0);
    let _ = render(&mut app);
    assert_eq!(app.tool_run_cache.projection_builds, 4);

    app.flush_active_cell();
    let _ = render(&mut app);
    assert_eq!(app.tool_run_cache.projection_builds, 5);
}

#[test]
fn live_motion_tick_only_bumps_active_entries_with_live_motion() {
    let mut app = test_app();
    let active = app.active_cell.get_or_insert_with(ActiveCell::new);
    let done_idx = active.push_tool("done", exec_cell("echo ok", ToolStatus::Success));
    let live_idx = active.push_tool("live", exec_cell("sleep 10", ToolStatus::Running));
    let done_rev = active.entry_revision(done_idx).unwrap();
    let live_rev = active.entry_revision(live_idx).unwrap();

    app.mark_live_motion_updated();
    let active = app.active_cell.as_ref().unwrap();
    assert_eq!(active.entry_revision(done_idx), Some(done_rev));
    assert_ne!(active.entry_revision(live_idx), Some(live_rev));
}

#[test]
fn streaming_thinking_append_at_bumps_target_non_active_entry_and_live_overlay_keeps_valid_checkpoints()
 {
    use crate::tui::live_transcript::LiveTranscriptOverlay;

    let mut app = test_app();
    let active = app.active_cell.get_or_insert_with(ActiveCell::new);
    let first_idx = active.push_thinking(HistoryCell::Thinking {
        content: "first".to_string(),
        streaming: true,
        duration_secs: None,
    });
    let second_idx = active.push_thinking(HistoryCell::Thinking {
        content: "second".to_string(),
        streaming: true,
        duration_secs: None,
    });
    app.streaming_thinking_active_entry = Some(second_idx);
    let first_rev_before = app.active_cell.as_ref().unwrap().entry_revision(first_idx);
    let second_rev_before = app.active_cell.as_ref().unwrap().entry_revision(second_idx);
    let now = Instant::now();
    crate::tui::streaming_thinking::append_at(&mut app, first_idx, " updated", now);
    assert_ne!(
        app.active_cell.as_ref().unwrap().entry_revision(first_idx),
        first_rev_before
    );
    assert_eq!(
        app.active_cell.as_ref().unwrap().entry_revision(second_idx),
        second_rev_before
    );

    let mut overlay = LiveTranscriptOverlay::new();
    app.viewport.last_transcript_area = Some(Rect::new(0, 0, 60, 20));
    app.show_thinking = true;
    app.streaming_thinking_active_entry = Some(second_idx);
    crate::tui::streaming_thinking::append_at(
        &mut app,
        second_idx,
        " passage one\n\npassage two\n\ntail",
        now,
    );
    overlay.refresh_from_app(&mut app);
    let mut settled = Buffer::empty(Rect::new(0, 0, 60, 20));
    crate::tui::views::ModalView::render(&overlay, Rect::new(0, 0, 60, 20), &mut settled);

    crate::tui::streaming_thinking::append_at(
        &mut app,
        second_idx,
        "\n\npassage three\n\npassage four\n\nmore debounced tail",
        now + std::time::Duration::from_millis(10),
    );
    overlay.refresh_from_app(&mut app);
    let mut buf = Buffer::empty(Rect::new(0, 0, 60, 20));
    crate::tui::views::ModalView::render(&overlay, Rect::new(0, 0, 60, 20), &mut buf);
    assert_eq!(buf, settled);
}

#[test]
fn long_transcript_scrolls_back_to_first_turn_after_command_output_expires() {
    use crate::tui::app::ToolDetailRecord;

    let mut app = test_app();
    app.calm_mode = true;
    app.add_message(HistoryCell::User {
        content: "First question".into(),
    });
    let command = |status| {
        let mut cell = exec_cell("cargo test", status);
        let HistoryCell::Tool(ToolCell::Exec(exec)) = &mut cell else {
            unreachable!()
        };
        exec.output = Some("many lines of output".repeat(2048));
        cell
    };
    app.add_message(command(ToolStatus::Success));
    app.tool_details_by_cell.insert(
        1,
        ToolDetailRecord {
            tool_id: "original".into(),
            tool_name: "Bash".into(),
            input: serde_json::json!({"command": "cargo test"}),
            output: Some("detailed output".repeat(2048)),
        },
    );
    app.add_message(HistoryCell::Answer {
        content: "My first choice".into(),
    });
    app.add_message(HistoryCell::Assistant {
        content: "First reply".into(),
        streaming: false,
    });
    app.add_message(command(ToolStatus::Failed));
    app.add_message(command(ToolStatus::Running));
    app.extend_history((0..5_001).map(|index| HistoryCell::User {
        content: format!("Later question {index}"),
    }));
    app.push_history_cell(command(ToolStatus::Success));
    app.add_message(HistoryCell::Assistant {
        content: "Last reply".into(),
        streaming: false,
    });

    let area = Rect::new(0, 0, 80, 24);
    let render = |app: &mut App| {
        let mut buf = Buffer::empty(area);
        ChatWidget::new(app, area).render(area, &mut buf);
        buffer_text(&buf, area)
    };
    let tail = render(&mut app);
    assert!(tail.contains("Last reply"), "{tail}");
    assert!(app.viewport.last_transcript_total > 5_000);
    app.scroll_up(app.viewport.last_transcript_total);
    let start = render(&mut app);
    for words in ["First question", "My first choice", "First reply"] {
        assert!(start.contains(words), "missing {words}: {start}");
    }
    assert_eq!(app.viewport.last_transcript_top, 0);
    assert!(app.folded_turn_at(1).is_some());
    let narrow = Rect::new(0, 0, 52, 20);
    let mut resized = Buffer::empty(narrow);
    ChatWidget::new(&mut app, narrow).render(narrow, &mut resized);
    let text = buffer_text(&resized, narrow);
    assert!(
        text.contains("First question") && text.contains("First reply"),
        "{text}"
    );
    app.scroll_to_bottom();
    assert!(render(&mut app).contains("Last reply"));
    let detail = &app.tool_details_by_cell[&1];
    assert_eq!(detail.input["command"], "cargo test");
    assert!(detail.output.is_none());
    let HistoryCell::Tool(ToolCell::Exec(first)) = &app.history[1] else {
        panic!("lost command")
    };
    assert_eq!(first.command, "cargo test");
    assert!(first.output.is_none() && first.live_output.is_none());
    for index in [4, 5, app.history.len() - 2] {
        assert!(
            matches!(&app.history[index], HistoryCell::Tool(ToolCell::Exec(exec)) if exec.output.is_some())
        );
    }
}

#[test]
fn inspector_releases_success_before_older_failure() {
    use crate::tui::app::ToolDetailRecord;
    let mut app = test_app();
    for index in 0..129 {
        let status = if index == 0 {
            ToolStatus::Failed
        } else {
            ToolStatus::Success
        };
        app.push_history_cell(exec_cell("cargo test", status));
        app.tool_details_by_cell.insert(
            index,
            ToolDetailRecord {
                tool_id: index.to_string(),
                tool_name: "Bash".into(),
                input: serde_json::Value::Null,
                output: Some("x".repeat(64 * 1024)),
            },
        );
    }
    crate::tui::tool_routing::release_oldest_tool_detail_outputs(&mut app);
    assert!(app.tool_details_by_cell[&0].output.is_some());
    assert!(app.tool_details_by_cell[&1].output.is_none());
    assert!(app.tool_details_by_cell[&128].output.is_some());
}

fn retained_output_bytes(app: &App) -> usize {
    let cells: usize = app
        .history
        .iter()
        .map(|cell| match cell {
            HistoryCell::Tool(ToolCell::Exec(cell)) => {
                [&cell.output, &cell.live_output, &cell.output_summary]
                    .into_iter()
                    .flatten()
                    .map(String::len)
                    .sum()
            }
            HistoryCell::Tool(ToolCell::Generic(cell)) => [&cell.output, &cell.output_summary]
                .into_iter()
                .flatten()
                .map(String::len)
                .sum(),
            HistoryCell::Tool(ToolCell::Mcp(cell)) => cell.content.as_ref().map_or(0, String::len),
            _ => 0,
        })
        .sum();
    let details: usize = app
        .tool_details_by_cell
        .values()
        .map(|detail| detail.output.as_ref().map_or(0, String::len))
        .sum();
    cells + details
}

#[allow(
    clippy::print_stdout,
    reason = "Isolated memory measurement with --nocapture"
)]
fn transcript_measurement(phase: &str, app: &App) {
    println!(
        "{phase}: {} cells, {} output bytes",
        app.history.len(),
        retained_output_bytes(app)
    );
    #[cfg(unix)]
    if std::env::var_os("CODEWHALE_TEST_MEASURE_RSS").is_some() {
        let output = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .expect("measure isolated test process");
        assert!(output.status.success());
        let kib = String::from_utf8(output.stdout)
            .unwrap()
            .trim()
            .parse::<u64>()
            .unwrap();
        println!("{phase}: {kib} KiB resident");
    }
}

#[test]
#[allow(
    clippy::print_stdout,
    reason = "Isolated memory measurement with --nocapture"
)]
fn five_thousand_prompts_survive_compaction_expanded_work_and_resizing() {
    use crate::tui::app::ToolDetailRecord;
    use crate::tui::history::{McpToolCell, NoticeKind};
    use crate::tui::tool_routing::{handle_tool_call_complete, handle_tool_call_started};
    use crate::tui::ui::{apply_compaction_completed, apply_compaction_started};
    use codewhale_engine::tools::spec::ToolResult;

    const OUTPUT: usize = 16 * 1024;
    const TURNS: usize = 200;
    let mut app = test_app();
    app.current_session_id = Some("long-session".into());
    transcript_measurement("empty conversation", &app);
    let output = |kind: &str| format!("{kind} line\n").repeat(OUTPUT / (kind.len() + 6));
    for turn in 0..TURNS {
        app.add_message(HistoryCell::User {
            content: format!("Prompt {turn} asks for exactly this"),
        });
        let mut run = exec_cell("cargo build", ToolStatus::Success);
        if let HistoryCell::Tool(ToolCell::Exec(exec)) = &mut run {
            exec.output = Some(output("build"));
        }
        let mcp = HistoryCell::Tool(ToolCell::Mcp(McpToolCell {
            tool: "docs lookup".into(),
            status: ToolStatus::Success,
            content: Some(output("mcp")),
            is_image: false,
        }));
        for (name, cell) in [("exec_shell", run), ("mcp_docs_lookup", mcp)] {
            app.tool_details_by_cell.insert(
                app.history.len(),
                ToolDetailRecord {
                    tool_id: format!("call-{}", app.history.len()),
                    tool_name: name.into(),
                    input: serde_json::json!({ "turn": turn }),
                    output: Some(output("detail")),
                },
            );
            app.add_message(cell);
        }
        for (name, input) in [
            (
                "read_file",
                serde_json::json!({ "path": format!("src/{turn}.rs") }),
            ),
            (
                "grep_files",
                serde_json::json!({ "pattern": format!("test_{turn}") }),
            ),
        ] {
            let id = format!("{name}-{turn}");
            handle_tool_call_started(&mut app, &id, name, &input);
            handle_tool_call_complete(&mut app, &id, name, &Ok(ToolResult::success(output(name))));
        }
        app.flush_active_cell();
        if turn == 3 {
            let mut failed = exec_cell("./deploy-check.sh", ToolStatus::Failed);
            if let HistoryCell::Tool(ToolCell::Exec(exec)) = &mut failed {
                exec.output = Some("error: the signing key has expired".into());
            }
            app.add_message(failed);
        }
        app.add_message(HistoryCell::Assistant {
            content: format!("Reply {turn} in full"),
            streaming: false,
        });
        crate::tui::tool_routing::release_oldest_tool_detail_outputs(&mut app);
    }
    transcript_measurement("before compaction", &app);
    let lookups = |app: &App| {
        app.tool_details_by_cell
            .iter()
            .filter(|(index, detail)| {
                matches!(
                    app.history[**index],
                    HistoryCell::Tool(ToolCell::Exploring(_))
                ) && detail.output.is_some()
            })
            .count()
    };
    assert!(lookups(&app) > 0);
    let before = retained_output_bytes(&app);
    assert!(before > 8 * 1024 * 1024, "{before}");

    apply_compaction_started(&mut app, "room".into(), true);
    apply_compaction_completed(
        &mut app,
        "room",
        true,
        "Saved a checkpoint".into(),
        Some(1_200),
        Some(12),
        Some("What it kept".into()),
    );
    app.extend_history((0..5_001).map(|index| HistoryCell::User {
        content: format!("Later question {index}"),
    }));
    app.add_message(HistoryCell::Assistant {
        content: "Last reply".into(),
        streaming: false,
    });
    transcript_measurement("after 5001 more prompts", &app);
    assert_eq!(lookups(&app), 0);
    let after = retained_output_bytes(&app);
    let rows = app.history.len();
    println!("tool output kept: {before} bytes before, {after} bytes after, {rows} cells");
    assert!(after * 50 < before, "{after} of {before}");

    let said: Vec<_> = app
        .history
        .iter()
        .filter_map(|cell| match cell {
            HistoryCell::User { content } | HistoryCell::Assistant { content, .. } => {
                Some(content.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), TURNS * 2 + 5_002);
    for turn in 0..TURNS {
        assert_eq!(
            said[turn * 2],
            format!("Prompt {turn} asks for exactly this")
        );
        assert_eq!(said[turn * 2 + 1], format!("Reply {turn} in full"));
    }
    let made_room = app.history.iter().filter(
        |cell| matches!(cell, HistoryCell::Notice(notice) if notice.kind == NoticeKind::MadeRoom),
    );
    assert_eq!(made_room.count(), 1);

    let render = |app: &mut App, width: u16, height: u16| {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        ChatWidget::new(app, area).render(area, &mut buf);
        buffer_text(&buf, area)
    };
    assert!(render(&mut app, 80, 24).contains("Last reply"));
    println!(
        "retained transcript rows at 80x24: {}",
        app.viewport.last_transcript_total
    );
    assert!(app.viewport.last_transcript_total > 5_000);
    app.scroll_up(app.viewport.last_transcript_total);
    let start = render(&mut app, 80, 24);
    assert!(start.contains("Prompt 0 asks for exactly this"), "{start}");
    assert!(start.contains("Reply 0 in full"), "{start}");
    assert_eq!(app.viewport.last_transcript_top, 0);

    let host = (1..5)
        .find(|index| app.turn_work_at(*index).is_some())
        .expect("the first turn folds its work");
    assert!(app.toggle_tool_run_expansion_at(host));
    let open = render(&mut app, 80, 24);
    assert!(open.contains("Prompt 0 asks for exactly this"), "{open}");
    assert!(open.contains("cargo build"), "{open}");
    for (width, height) in [(52, 20), (120, 36), (40, 12), (80, 24)] {
        let text = render(&mut app, width, height);
        assert!(text.contains("Prompt 0 asks"), "{width}x{height}: {text}");
    }
    let tall = render(&mut app, 120, 60);
    assert!(tall.contains("the signing key has expired"), "{tall}");
    app.scroll_to_bottom();
    assert!(render(&mut app, 80, 24).contains("Last reply"));
    transcript_measurement("after resize and Latest", &app);
}
