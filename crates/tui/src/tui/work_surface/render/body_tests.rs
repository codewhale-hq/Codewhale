use super::*;
use codewhale_runtime::config::Config;
use ratatui::{buffer::Buffer, style::Color};
use std::path::PathBuf;

fn app() -> App {
    let mut app = App::new(
        crate::tui::test_support::test_tui_options(PathBuf::from(".")),
        &Config::default(),
    );
    app.ui_locale = codewhale_localization::Locale::En;
    app.ui_theme.text_body = Color::Rgb(29, 47, 83);
    app.ui_theme.panel_bg = Color::Rgb(13, 31, 59);
    app.ui_theme.border = Color::Rgb(71, 43, 101);
    app.ui_theme.status_working = Color::Rgb(47, 109, 67);
    app
}
#[test]
fn shared_native_scroll_rail_preserves_custom_ground_and_existing_modifiers() {
    let app = app();
    for height in 0..=12 {
        for total in [0, 1, 8, 128] {
            let area = Rect::new(7, 5, 1, height);
            let mut expected = Buffer::empty(Rect::new(2, 3, 30, 20));
            for cell in &mut expected.content {
                cell.set_symbol("~").set_style(
                    Style::default()
                        .bg(Color::Green)
                        .add_modifier(Modifier::ITALIC | Modifier::REVERSED),
                );
            }
            let mut actual = expected.clone();
            // Exact old rail formula with the host's original foreground/background assignments.
            if height > 0 && total > 0 {
                let h = usize::from(height);
                let size = (h * 3 / total).max(1).min(h);
                let start =
                    2usize.saturating_mul(h.saturating_sub(size)) / total.saturating_sub(3).max(1);
                for row in 0..h {
                    let active = row >= start && row < start.saturating_add(size);
                    expected[(7, 5 + row as u16)]
                        .set_symbol(if active { "┃" } else { "│" })
                        .set_fg(if active {
                            app.ui_theme.status_working
                        } else {
                            app.ui_theme.border
                        })
                        .set_bg(app.ui_theme.panel_bg);
                }
            }
            codewhale_ratatui::WorkbarScrollbar {
                offset: 2,
                visible: 3,
                total,
                thumb: "┃",
                track: "│",
                thumb_style: Style::default()
                    .fg(app.ui_theme.status_working)
                    .bg(app.ui_theme.panel_bg),
                track_style: Style::default()
                    .fg(app.ui_theme.border)
                    .bg(app.ui_theme.panel_bg),
            }
            .paint(area, &mut actual);
            assert_eq!(actual, expected, "height={height} total={total}");
        }
    }
}

#[test]
fn body_keeps_row_targets_and_scroll_inside_the_kit_slot() {
    use crate::tui::work_surface::{interaction::dismiss_dock, select_dock_panel};
    use ratatui::{Terminal, backend::TestBackend};

    let mut app = app();
    app.work_surface.effective_placement = WorkSurfacePlacement::Top;
    app.workspace_notes = (1..=6).map(|index| format!("Reminder {index}")).collect();
    select_dock_panel(&mut app, RailPanel::Notepad);
    let area = Rect::new(4, 2, 62, 3);
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    let mut paint = |app: &mut App| {
        terminal
            .draw(|frame| {
                for cell in &mut frame.buffer_mut().content {
                    cell.set_symbol("~");
                }
                render_body(frame, area, app);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let mut text = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                let symbol = buffer[(x, y)].symbol();
                if area.contains((x, y).into()) {
                    text.push_str(symbol);
                } else {
                    assert_eq!(symbol, "~", "{x},{y}");
                }
            }
        }
        text
    };
    let text = paint(&mut app);
    assert!(
        text.contains("Reminder 1") && text.contains("4 more"),
        "{text}"
    );
    assert!(!text.contains("Notes") && !text.contains('╭'), "{text}");
    assert_eq!(app.work_surface.last_area, Some(area));
    assert_eq!(app.work_surface.visible_rows, 2);
    assert_eq!(app.work_surface.total_rows, 6);
    assert!(app.work_surface.dock_tabs.is_empty());
    assert_eq!(app.work_surface.hitboxes.len(), 2);
    assert_eq!(app.work_surface.hitboxes[0].row_y, area.y);
    assert_eq!(app.work_surface.hitboxes[1].row_y, area.y + 1);
    app.work_surface.scroll_offset = 9;
    let text = paint(&mut app);
    assert!(
        text.contains("Reminder 6") && !text.contains("more"),
        "{text}"
    );
    assert_eq!(app.work_surface.hitboxes[0].id.0, "notes:5");
    assert_eq!(app.sidebar_hover.sections.len(), 1);
    dismiss_dock(&mut app);
    assert!(app.sidebar_hover.sections.is_empty());
    assert!(app.work_surface.hitboxes.is_empty());
    assert_eq!(app.work_surface.last_area, None);
    assert!(paint(&mut app).chars().all(|c| c == '~'));
}

#[test]
fn a_live_job_leaves_every_edge_closed_until_chosen() {
    let mut app = app();
    app.work_surface.explicit_view = false;
    app.task_panel.push(crate::tui::app::TaskPanelEntry {
        exit_code: None,
        id: "shell_12".into(),
        status: "running".into(),
        prompt_summary: "shell: build".into(),
        duration_ms: Some(500),
        kind: crate::tui::app::TaskPanelEntryKind::Shell,
        stale: false,
        elapsed_since_output_ms: None,
        owner_agent_id: None,
        owner_agent_name: None,
        current_tool: None,
        role: None,
        files_touched: 0,
    });
    let frame = Rect::new(0, 0, 120, 36);
    for edge in [
        WorkSurfacePlacement::Bottom,
        WorkSurfacePlacement::Top,
        WorkSurfacePlacement::Left,
        WorkSurfacePlacement::Right,
    ] {
        app.work_surface.placement = edge;
        assert_eq!(height(&mut app, frame.width, frame.height, 8), 0);
        assert_eq!(split_chat(&mut app, frame, 0), (frame, None));
        assert!(!app.work_surface.explicit_view);
    }
    crate::tui::work_surface::select_dock_panel(&mut app, RailPanel::Background);
    assert!(split_chat(&mut app, frame, 0).1.is_some());
    let rows = visible_rows_for_panel(&mut app);
    assert!(rows.iter().any(|row| row.id.0 == "shell:shell_12"));
}
