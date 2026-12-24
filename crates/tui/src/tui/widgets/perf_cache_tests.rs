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
