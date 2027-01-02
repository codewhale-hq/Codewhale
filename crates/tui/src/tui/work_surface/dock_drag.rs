use ratatui::layout::Rect;
#[cfg(test)]
use ratatui::{
    Frame,
    style::{Modifier, Style},
};

use crate::tui::app::{App, StatusToastLevel};

use super::model::WorkSurfacePlacement;
use super::render::layout::effective_placement;

#[cfg(test)]
pub(super) const GRIP_WIDTH: u16 = 2;
#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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
            format!("Failed to save bar placement: {error}"),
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

    fn draw(app: &mut App, width: u16, height: u16) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
        terminal
            .draw(|frame| {
                crate::tui::ui::frame::render(frame, app, &Config::default());
            })
            .expect("draw");
    }

    fn drag_app() -> App {
        let mut app = test_app();
        app.launch.visible = false;
        app.onboarding_needs_api_key = false;
        app.redaction_gate = false;
        app.work_surface.placement = WorkSurfacePlacement::Top;
        app.work_surface.explicit_view = false;
        app.is_loading = true;
        draw(&mut app, 120, 36);
        app
    }

    fn route(app: &mut App, kind: MouseEventKind, x: u16, y: u16) {
        let event = mouse(kind, x, y);
        assert!(!crate::tui::mouse_ui::should_drop_loading_mouse_motion(
            app, event
        ));
        crate::tui::mouse_ui::handle_mouse_event(app, event, std::time::Instant::now());
    }

    #[test]
    fn loading_bar_keeps_drag_capture_until_escape_or_release() {
        let mut app = drag_app();
        let left = MouseButton::Left;
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        route(&mut app, MouseEventKind::Down(left), 0, 0);
        assert!(app.work_surface.is_resizing());
        route(&mut app, MouseEventKind::Drag(left), 1, 0);
        assert!(super::super::handle_key(&mut app, esc).is_none());
        route(&mut app, MouseEventKind::Up(left), 1, 0);
        assert!(!app.work_surface.is_resizing());
        assert!(!app.work_surface.explicit_view);

        route(&mut app, MouseEventKind::Down(left), 0, 0);
        route(&mut app, MouseEventKind::Drag(left), 119, 18);
        draw(&mut app, 120, 36);
        assert!(app.work_surface.is_resizing());
        assert!(super::super::handle_key(&mut app, esc).is_some());
        assert!(!app.work_surface.is_resizing());
        route(&mut app, MouseEventKind::Up(left), 119, 18);
        assert_eq!(app.work_surface.placement, WorkSurfacePlacement::Top);
    }

    #[test]
    fn resizing_the_terminal_cancels_a_pending_move_and_preserves_side_preference() {
        let mut app = drag_app();
        route(&mut app, MouseEventKind::Down(MouseButton::Left), 0, 0);
        route(&mut app, MouseEventKind::Drag(MouseButton::Left), 119, 18);
        assert!(app.work_surface.is_resizing());
        draw(&mut app, 60, 16);
        assert!(!app.work_surface.is_resizing());
        assert_eq!(app.work_surface.placement, WorkSurfacePlacement::Top);

        app.work_surface.placement = WorkSurfacePlacement::Right;
        draw(&mut app, 60, 16);
        assert_eq!(app.work_surface.placement, WorkSurfacePlacement::Right);
        assert_eq!(
            app.work_surface.effective_placement,
            WorkSurfacePlacement::Top
        );
        draw(&mut app, 120, 36);
        assert_eq!(
            app.work_surface.effective_placement,
            WorkSurfacePlacement::Right
        );
    }
}
