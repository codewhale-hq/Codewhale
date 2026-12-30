#[cfg(test)]
use ratatui::layout::Rect;

use crate::tui::app::App;
use crate::tui::work_surface::model::WorkSurfacePlacement;
#[cfg(test)]
use crate::tui::work_surface::model::{self, RailPanel, visible_rows_for_panel};

#[cfg(test)]
use super::{progress_shares_goal_row, top_goal_title, top_todo_progress};

#[cfg(test)]
const SIDE_RAIL_MIN_CHAT_WIDTH: u16 = 40;
#[cfg(test)]
const TOP_HEIGHT_MAX_PERCENT: u16 = 60;
#[cfg(test)]
const SIDE_WIDTH_MAX_PERCENT: u16 = 60;

pub(crate) fn effective_placement(
    configured: WorkSurfacePlacement,
    host_width: u16,
) -> WorkSurfacePlacement {
    if configured == WorkSurfacePlacement::Off {
        return WorkSurfacePlacement::Off;
    }
    // Only the side rails need width; strip placements work at any host
    // width, and a narrow host keeps either horizontal placement.
    if matches!(
        configured,
        WorkSurfacePlacement::Left | WorkSurfacePlacement::Right
    ) && host_width < codewhale_ratatui::Bar::SIDE_NEEDS
    {
        WorkSurfacePlacement::Top
    } else {
        configured
    }
}

/// Responsive work-surface height.
///
/// `rail_budget` is the caller's answer to "how many rows can the transcript
/// actually spare this frame" — terminal height minus fixed chrome minus the
/// transcript's own floor. See [`crate::tui::ui::rail_row_budget`]. The rail
/// takes spare rows; it never takes rows the transcript needs.
///
/// Every view auto-fits its content the same way: content rows + optional
/// goal title + the divider, capped by `top_height` and ambient room. A
/// two-item checklist is two rows; eight agents grow to show eight. The only
/// Top title is an active goal. Content alone never opens a panel.
#[cfg(test)]
pub fn height(app: &mut App, width: u16, terminal_height: u16, rail_budget: u16) -> u16 {
    app.work_surface.effective_placement = effective_placement(app.work_surface.placement, width);
    if app.work_surface.effective_placement == WorkSurfacePlacement::Off
        || !app.work_surface.explicit_view
        || app.work_surface.dismissed
    {
        collapse_strip(app);
        return 0;
    }
    let strip = app.work_surface.effective_placement.is_strip();
    if !strip {
        return 0;
    }
    // The strip auto-fits its content: the view's rows plus the optional
    // goal title, the pinned progress receipt, and the divider row, bounded
    // by `top_cap`. An explicitly opened empty view keeps one row for its
    // "nothing here yet" line so cycling never lands on a blank band.
    let cap = top_cap(app, terminal_height, rail_budget);
    if cap < 3 {
        collapse_strip(app);
        return 0;
    }
    if app.work_surface.panel == RailPanel::Terminal {
        return cap;
    }
    let rows = visible_rows_for_panel(app);
    let goal_rows = u16::from(top_goal_title(app).is_some());
    let list_rows = rows.len().max(1);
    let body_width = if width >= 4 { width - 2 } else { width };
    let progress = u16::from(
        top_todo_progress(app, &rows).is_some()
            && !progress_shares_goal_row(body_width, goal_rows > 0),
    );
    let desired = u16::try_from(list_rows)
        .unwrap_or(u16::MAX)
        .saturating_add(progress)
        .saturating_add(goal_rows)
        .saturating_add(2);
    desired.clamp(model::TOP_HEIGHT_MIN.min(cap), cap)
}

/// The ceilings the *terminal* imposes, independent of anything the user
/// asked for, smallest wins:
///
/// - half the terminal: proportional restraint, so a tall rail on a short
///   terminal still reads as a strip over a transcript.
/// - `rail_budget`: the rows the transcript can actually spare. This is the
///   only one that knows the transcript has a floor, and it is the one that
///   lets decorative water outrank a panel nobody is watching.
///
/// Kept separate from [`top_cap`] because the collapse cliff must be charged
/// against ambient room alone. Both are monotone non-decreasing in terminal
/// height, which is what keeps the strip from blinking across a resize.
#[cfg(test)]
fn ambient_cap(terminal_height: u16, rail_budget: u16) -> u16 {
    let proportional =
        (u32::from(terminal_height).saturating_mul(u32::from(TOP_HEIGHT_MAX_PERCENT)) / 100) as u16;
    proportional
        .clamp(model::TOP_HEIGHT_MIN, model::TOP_HEIGHT_MAX)
        .min(rail_budget)
}

/// [`ambient_cap`] plus `top_height` — what the user asked for via
/// drag-resize / settings. This is the ceiling on how *tall* a strip may
/// grow; it is deliberately not the quantity a collapse threshold is
/// compared against.
#[cfg(test)]
fn top_cap(app: &App, terminal_height: u16, rail_budget: u16) -> u16 {
    app.work_surface
        .top_height
        .min(ambient_cap(terminal_height, rail_budget))
}

/// Drop the interaction state that only means anything while a strip is on
/// screen. Every path reporting "no strip this frame" must run this: hitboxes
/// outlive the rows they described, so a strip that yielded its rows would
/// still swallow clicks landing on the transcript that replaced it.
pub(crate) fn collapse_strip(app: &mut App) {
    clear_body_areas(app);
    app.work_surface.visible_rows = 0;
    app.work_surface.total_rows = 0;
    app.work_surface.latest_rows.clear();
    app.work_surface.hitboxes.clear();
    app.work_surface.focused = false;
    app.work_surface.selected = None;
    app.work_surface.opened = None;
    app.work_surface.hovered = None;
    app.work_surface.resizing = false;
    app.work_surface.dock_drag.clear_all();
    app.work_surface.divider_hovered = false;
    app.work_surface.dock_tabs.clear();
    app.work_surface.pressed_tab = None;
    app.work_surface.hovered_tab = None;
}

pub(super) fn clear_body_areas(app: &mut App) {
    if let Some(previous) = app.work_surface.last_area.take() {
        app.sidebar_hover
            .sections
            .retain(|section| previous.intersection(section.content_area) != section.content_area);
    }
}

/// Split the transcript slot for a side rail. Top placement consumes its own
/// vertical row before this point, so it returns the chat area unchanged.
///
/// Only a panel that the user opened reserves the available side room.
///
/// `min_chat_width` is the column-axis twin of `height`'s `rail_budget`: the
/// columns the transcript must keep. When the idle ocean is on screen that is
/// the ambient floor, and a rail that cannot fit beside it hides rather than
/// squeezing the water into a strip too narrow to draw.
#[cfg(test)]
pub fn split_chat(app: &mut App, area: Rect, min_chat_width: u16) -> (Rect, Option<Rect>) {
    let placement = effective_placement(app.work_surface.placement, area.width);
    app.work_surface.effective_placement = placement;
    if placement.is_strip() || placement == WorkSurfacePlacement::Off {
        return (area, None);
    }
    if !app.work_surface.explicit_view || app.work_surface.dismissed {
        collapse_strip(app);
        return (area, None);
    }

    let min_chat_width = min_chat_width.max(SIDE_RAIL_MIN_CHAT_WIDTH);
    let max_proportional =
        (u32::from(area.width).saturating_mul(u32::from(SIDE_WIDTH_MAX_PERCENT)) / 100) as u16;
    let max_side_width = max_proportional
        .clamp(model::SIDE_WIDTH_MIN, model::SIDE_WIDTH_MAX)
        .min(area.width.saturating_sub(min_chat_width));
    let rail_width = app
        .work_surface
        .side_width
        .clamp(
            model::SIDE_WIDTH_MIN,
            max_side_width.max(model::SIDE_WIDTH_MIN),
        )
        .min(area.width.saturating_sub(min_chat_width));
    if rail_width < model::SIDE_WIDTH_MIN {
        // Too narrow for a side column — fall back to Top. The caller will
        // re-ask height() with effective_placement Top so content auto-fits
        // as a strip instead of vanishing.
        app.work_surface.effective_placement = WorkSurfacePlacement::Top;
        collapse_strip(app);
        return (area, None);
    }

    let chat_width = area.width.saturating_sub(rail_width);
    match placement {
        WorkSurfacePlacement::Left => (
            Rect {
                x: area.x.saturating_add(rail_width),
                width: chat_width,
                ..area
            },
            Some(Rect {
                width: rail_width,
                ..area
            }),
        ),
        WorkSurfacePlacement::Right => (
            Rect {
                width: chat_width,
                ..area
            },
            Some(Rect {
                x: area.x.saturating_add(chat_width),
                width: rail_width,
                ..area
            }),
        ),
        WorkSurfacePlacement::Top | WorkSurfacePlacement::Bottom | WorkSurfacePlacement::Off => {
            (area, None)
        }
    }
}
