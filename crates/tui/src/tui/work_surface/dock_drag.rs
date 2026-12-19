use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    widgets::{Block, BorderType, Borders, Widget},
};

use crate::tui::app::{App, StatusToastLevel};

use super::model::{SIDE_WIDTH_MIN, TOP_HEIGHT_MIN, WorkSurfacePlacement};
use super::render::layout::effective_placement;

pub(super) const GRIP_WIDTH: u16 = 2;
pub(super) const GRIP_MIN_BAR_WIDTH: u16 = 16;
const DRAG_THRESHOLD_CELLS: u16 = 2;

#[derive(Debug, Clone, Default)]
pub(super) struct DockDragState {
    pub(super) active: bool,
    pub(super) hovered: bool,
    pub(super) grip_area: Option<Rect>,
    pub(super) viewport: Option<Rect>,
    pub(super) start_column: u16,
    pub(super) start_row: u16,
    pub(super) target: Option<WorkSurfacePlacement>,
}

impl DockDragState {
    pub(super) fn cancel(&mut self) {
        self.active = false;
        self.target = None;
    }

    pub(super) fn clear_all(&mut self) {
        self.active = false;
        self.hovered = false;
        self.grip_area = None;
        self.target = None;
    }
}

pub(super) fn grip_rect(area: Rect, framed: bool) -> Option<Rect> {
    if framed && area.width >= GRIP_MIN_BAR_WIDTH && area.height >= 3 {
        Some(Rect::new(area.x.saturating_add(1), area.y, GRIP_WIDTH, 1))
    } else {
        None
    }
}

pub(super) fn moved_past_threshold(drag: &DockDragState, column: u16, row: u16) -> bool {
    let dx = column.abs_diff(drag.start_column);
    let dy = row.abs_diff(drag.start_row);
    dx.saturating_add(dy) >= DRAG_THRESHOLD_CELLS
}

pub(super) fn target_edge(viewport: Rect, column: u16, row: u16) -> WorkSurfacePlacement {
    if viewport.width == 0 || viewport.height == 0 {
        return WorkSurfacePlacement::Bottom;
    }
    let clamped_x = column.clamp(viewport.left(), viewport.right().saturating_sub(1));
    let clamped_y = row.clamp(viewport.top(), viewport.bottom().saturating_sub(1));

    let norm_x = f32::from(clamped_x.saturating_sub(viewport.left()))
        / f32::from(viewport.width.saturating_sub(1).max(1));
    let norm_y = f32::from(clamped_y.saturating_sub(viewport.top()))
        / f32::from(viewport.height.saturating_sub(1).max(1));

    let dist_left = norm_x;
    let dist_right = 1.0 - norm_x;
    let dist_top = norm_y;
    let dist_bottom = 1.0 - norm_y;

    let min_vertical = dist_top.min(dist_bottom);
    let min_horizontal = dist_left.min(dist_right);

    let candidate = if min_horizontal < min_vertical {
        if dist_left <= dist_right {
            WorkSurfacePlacement::Left
        } else {
            WorkSurfacePlacement::Right
        }
    } else if dist_top <= dist_bottom {
        WorkSurfacePlacement::Top
    } else {
        WorkSurfacePlacement::Bottom
    };

    let resolved = effective_placement(candidate, viewport.width);
    if resolved != candidate {
        if dist_top <= dist_bottom {
            WorkSurfacePlacement::Top
        } else {
            WorkSurfacePlacement::Bottom
        }
    } else {
        candidate
    }
}

pub(super) fn preview_rect(
    viewport: Rect,
    target: WorkSurfacePlacement,
    top_height: u16,
    side_width: u16,
) -> Option<Rect> {
    if viewport.width < 4 || viewport.height < 3 {
        return None;
    }
    match target {
        WorkSurfacePlacement::Top => {
            let h = top_height
                .max(TOP_HEIGHT_MIN)
                .min(viewport.height.saturating_div(2).max(3))
                .min(viewport.height);
            Some(Rect::new(viewport.x, viewport.y, viewport.width, h))
        }
        WorkSurfacePlacement::Bottom => {
            let h = top_height
                .max(TOP_HEIGHT_MIN)
                .min(viewport.height.saturating_div(2).max(3))
                .min(viewport.height);
            Some(Rect::new(
                viewport.x,
                viewport.bottom().saturating_sub(h),
                viewport.width,
                h,
            ))
        }
        WorkSurfacePlacement::Left => {
            let w = side_width
                .max(SIDE_WIDTH_MIN)
                .min(viewport.width.saturating_div(2).max(4))
                .min(viewport.width);
            Some(Rect::new(viewport.x, viewport.y, w, viewport.height))
        }
        WorkSurfacePlacement::Right => {
            let w = side_width
                .max(SIDE_WIDTH_MIN)
                .min(viewport.width.saturating_div(2).max(4))
                .min(viewport.width);
            Some(Rect::new(
                viewport.right().saturating_sub(w),
                viewport.y,
                w,
                viewport.height,
            ))
        }
        WorkSurfacePlacement::Off => None,
    }
}

pub(super) fn render_grip(frame: &mut Frame, grip: Rect, app: &App, ascii: bool) {
    let active = app.work_surface.dock_drag.active || app.work_surface.dock_drag.hovered;
    let bg = app.ui_theme.composer_bg;
    let fg = if active {
        codewhale_palette::enforce_contrast(app.ui_theme.accent_primary, bg, 4.5)
    } else {
        codewhale_palette::chrome_style(&app.ui_theme, codewhale_palette::ChromeInk::MetadataHint)
            .fg
            .unwrap_or(app.ui_theme.text_muted)
    };
    let symbol = if ascii { "::" } else { "⠿ " };
    let style = if active {
        Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(fg).bg(bg)
    };
    let buf = frame.buffer_mut();
    for (offset, ch) in symbol.chars().enumerate() {
        let x = grip.x.saturating_add(offset as u16);
        if x >= grip.right() {
            break;
        }
        if let Some(cell) = buf.cell_mut((x, grip.y)) {
            cell.set_char(ch).set_style(style);
        }
    }
}

pub fn render_dock_preview(frame: &mut Frame, viewport: Rect, app: &mut App) {
    app.work_surface.dock_drag.viewport = Some(viewport);
    if !app.work_surface.dock_drag.active {
        return;
    }
    let Some(target) = app.work_surface.dock_drag.target else {
        return;
    };
    let Some(rect) = preview_rect(
        viewport,
        target,
        app.work_surface.top_height,
        app.work_surface.side_width,
    ) else {
        return;
    };
    let bg = app.ui_theme.composer_bg;
    let fg = codewhale_palette::enforce_contrast(app.ui_theme.accent_primary, bg, 4.5);
    let ascii = crate::tui::color_compat::ascii_safe_enabled();
    let label = match target {
        WorkSurfacePlacement::Top => " Dock Top ",
        WorkSurfacePlacement::Bottom => " Dock Bottom ",
        WorkSurfacePlacement::Left => " Dock Left ",
        WorkSurfacePlacement::Right => " Dock Right ",
        WorkSurfacePlacement::Off => return,
    };
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(if ascii {
            BorderType::Plain
        } else {
            BorderType::Rounded
        })
        .border_style(Style::default().fg(fg).add_modifier(Modifier::BOLD));
    if !ascii {
        block = block.border_type(BorderType::Rounded);
    }
    block.render(rect, frame.buffer_mut());
    let label_len = label.len() as u16;
    if rect.width > label_len.saturating_add(2) {
        let x = rect
            .x
            .saturating_add(rect.width.saturating_sub(label_len) / 2);
        let y = if target == WorkSurfacePlacement::Bottom {
            rect.top()
        } else if target == WorkSurfacePlacement::Top {
            rect.bottom().saturating_sub(1)
        } else {
            rect.y.saturating_add(rect.height / 2)
        };
        let style = Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD);
        let buf = frame.buffer_mut();
        for (offset, ch) in label.chars().enumerate() {
            let col = x.saturating_add(offset as u16);
            if col >= rect.right().saturating_sub(1) {
                break;
            }
            if let Some(cell) = buf.cell_mut((col, y)) {
                cell.set_char(ch).set_style(style);
            }
        }
    }
}

pub(super) fn commit_placement(app: &mut App, target: WorkSurfacePlacement) {
    if target == WorkSurfacePlacement::Off || target == app.work_surface.placement {
        return;
    }
    app.work_surface.placement = target;
    let host_width = app
        .work_surface
        .dock_drag
        .viewport
        .map(|v| v.width)
        .or_else(|| app.work_surface.last_area.map(|a| a.width))
        .unwrap_or(0);
    app.work_surface.effective_placement = effective_placement(target, host_width);
    if let Err(error) = codewhale_runtime::settings::Settings::transact(|settings| {
        settings.work_surface_placement = target.as_setting().to_string();
        Ok(())
    }) {
        app.show_command_result(
            format!("Failed to save To-do/Sub-agent bar placement: {error}"),
            StatusToastLevel::Error,
        );
    }
    app.needs_redraw = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_runtime::config::Config;
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::{Terminal, backend::TestBackend};
    use std::path::PathBuf;

    fn test_app() -> App {
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(PathBuf::from(".")),
            &Config::default(),
        );
        app.onboarding_workspace_trust_gate = false;
        app.onboarding = crate::tui::app::OnboardingState::None;
        app
    }

    fn add_todos(app: &mut App, count: usize) {
        app.work_surface.panel = super::super::model::RailPanel::Tasks;
        app.work_surface.explicit_view = true;
        let mut todos = app.todos.try_lock().expect("todos");
        for index in 0..count {
            todos.add(
                format!("todo {index}"),
                codewhale_engine::tools::todo::TodoStatus::Pending,
            );
        }
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn strip_stretches_past_16_rows_on_tall_terminal_and_clamps_on_compact() {
        let mut app = test_app();
        app.work_surface.placement = WorkSurfacePlacement::Bottom;
        app.work_surface.top_height = 30;
        add_todos(&mut app, 35);

        let tall_budget = crate::tui::ui::rail_row_budget(&app, 140, 60, false);
        let tall_h = super::super::render::height(&mut app, 140, 60, tall_budget);
        assert!(tall_h > 16, "expected >16 rows on 140x60, got {tall_h}");
        assert_eq!(tall_h, 30.min(tall_budget));

        for (w, h) in [(40u16, 12u16), (60, 16), (80, 24)] {
            let budget = crate::tui::ui::rail_row_budget(&app, w, h, false);
            let actual = super::super::render::height(&mut app, w, h, budget);
            assert!(
                actual <= budget && actual <= h,
                "unsafe height {actual} on {w}x{h} (budget={budget})"
            );
        }
    }

    #[test]
    fn side_rail_stretches_past_80_cols_on_wide_terminal_and_preserves_chat_width() {
        let mut app = test_app();
        app.work_surface.placement = WorkSurfacePlacement::Right;
        app.work_surface.side_width = 110;
        add_todos(&mut app, 6);

        let (chat, rail) = super::super::render::split_chat(&mut app, Rect::new(0, 0, 200, 40), 0);
        let rail = rail.expect("wide rail should reserve columns");
        assert_eq!(rail.width, 110);
        assert!(rail.width > 80);
        assert_eq!(chat.width, 90);

        let (chat_mid, rail_mid) =
            super::super::render::split_chat(&mut app, Rect::new(0, 0, 140, 40), 0);
        let rail_mid = rail_mid.expect("140-col rail should reserve columns");
        assert_eq!(rail_mid.width, 84);
        assert_eq!(chat_mid.width, 56);
        assert!(chat_mid.width >= 40);

        let (chat_narrow, rail_narrow) =
            super::super::render::split_chat(&mut app, Rect::new(0, 0, 60, 20), 0);
        assert!(rail_narrow.is_none());
        assert_eq!(chat_narrow.width, 60);
        assert_eq!(
            app.work_surface.effective_placement,
            WorkSurfacePlacement::Top
        );
    }

    #[test]
    fn target_edge_maps_all_four_edges_and_falls_back_on_narrow_viewport() {
        let wide = Rect::new(0, 0, 100, 30);
        assert_eq!(target_edge(wide, 98, 15), WorkSurfacePlacement::Right);
        assert_eq!(target_edge(wide, 1, 15), WorkSurfacePlacement::Left);
        assert_eq!(target_edge(wide, 50, 1), WorkSurfacePlacement::Top);
        assert_eq!(target_edge(wide, 50, 28), WorkSurfacePlacement::Bottom);

        let narrow = Rect::new(0, 0, 60, 24);
        assert_eq!(target_edge(narrow, 58, 4), WorkSurfacePlacement::Top);
        assert_eq!(target_edge(narrow, 58, 20), WorkSurfacePlacement::Bottom);
    }

    #[test]
    fn drag_grip_docks_bottom_to_right_left_top_and_side_to_bottom() {
        let config = Config::default();
        let viewport = Rect::new(0, 0, 100, 30);

        for (start, drag_pos, expected) in [
            (
                WorkSurfacePlacement::Bottom,
                (98, 15),
                WorkSurfacePlacement::Right,
            ),
            (
                WorkSurfacePlacement::Bottom,
                (1, 15),
                WorkSurfacePlacement::Left,
            ),
            (
                WorkSurfacePlacement::Bottom,
                (50, 1),
                WorkSurfacePlacement::Top,
            ),
            (
                WorkSurfacePlacement::Right,
                (50, 28),
                WorkSurfacePlacement::Bottom,
            ),
        ] {
            let mut app = test_app();
            app.work_surface.placement = start;
            app.work_surface.effective_placement = start;
            add_todos(&mut app, 4);

            let mut terminal =
                Terminal::new(TestBackend::new(viewport.width, viewport.height)).expect("terminal");
            terminal
                .draw(|frame| {
                    let _ = crate::tui::ui::render(frame, &mut app, &config);
                })
                .expect("draw");
            let grip = app.work_surface.dock_drag.grip_area.expect("grip area");
            assert!(
                app.work_surface
                    .dock_tabs
                    .iter()
                    .all(|tab| tab.area.left() >= grip.right()),
                "tabs must not overlap grip for {start:?}"
            );

            let down = super::super::input::handle_mouse(
                &mut app,
                mouse(MouseEventKind::Down(MouseButton::Left), grip.x, grip.y),
            );
            assert!(down.consumed);
            assert!(app.work_surface.dock_drag.active);
            assert!(!app.work_surface.resizing);

            let drag = super::super::input::handle_mouse(
                &mut app,
                mouse(
                    MouseEventKind::Drag(MouseButton::Left),
                    drag_pos.0,
                    drag_pos.1,
                ),
            );
            assert!(drag.consumed);
            assert_eq!(app.work_surface.dock_drag.target, Some(expected));

            let up = super::super::input::handle_mouse(
                &mut app,
                mouse(
                    MouseEventKind::Up(MouseButton::Left),
                    drag_pos.0,
                    drag_pos.1,
                ),
            );
            assert!(up.consumed);
            assert!(!app.work_surface.dock_drag.active);
            assert_eq!(
                app.work_surface.placement, expected,
                "failed {start:?} -> {expected:?}"
            );
        }
    }

    #[test]
    fn esc_cancels_dock_drag_and_click_without_drag_is_noop() {
        let mut app = test_app();
        app.work_surface.placement = WorkSurfacePlacement::Bottom;
        app.work_surface.effective_placement = WorkSurfacePlacement::Bottom;
        add_todos(&mut app, 4);

        let config = Config::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("terminal");
        terminal
            .draw(|frame| {
                let _ = crate::tui::ui::render(frame, &mut app, &config);
            })
            .expect("draw");
        let grip = app.work_surface.dock_drag.grip_area.expect("grip area");

        let _ = super::super::input::handle_mouse(
            &mut app,
            mouse(MouseEventKind::Down(MouseButton::Left), grip.x, grip.y),
        );
        let _ = super::super::input::handle_mouse(
            &mut app,
            mouse(MouseEventKind::Drag(MouseButton::Left), 98, 15),
        );
        assert_eq!(
            app.work_surface.dock_drag.target,
            Some(WorkSurfacePlacement::Right)
        );

        let cancelled = super::super::input::handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        );
        assert!(cancelled.is_some());
        assert!(!app.work_surface.dock_drag.active);
        assert!(app.work_surface.dock_drag.target.is_none());
        assert_eq!(app.work_surface.placement, WorkSurfacePlacement::Bottom);

        let _ = super::super::input::handle_mouse(
            &mut app,
            mouse(MouseEventKind::Down(MouseButton::Left), grip.x, grip.y),
        );
        let _ = super::super::input::handle_mouse(
            &mut app,
            mouse(MouseEventKind::Up(MouseButton::Left), grip.x, grip.y),
        );
        assert!(!app.work_surface.dock_drag.active);
        assert_eq!(app.work_surface.placement, WorkSurfacePlacement::Bottom);
    }
}
