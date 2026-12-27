//! Frame-scoped hover registry for transcript / diff / tool surfaces.
//!
//! Collects hit targets during render, resolves the pointer once, and applies
//! restrained aura / copy / link glow. Reuses [`super::hover_hit`] primitives
//! and context-menu hover-follow patterns without growing `ui.rs`.

use std::cell::RefCell;
use std::sync::Mutex;
use std::time::Instant;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    widgets::{Block, Borders, Clear, Paragraph, Widget, Wrap},
};
use unicode_width::UnicodeWidthStr;

use super::hover_hit::{HoverHit, HoverTargetKind, copy_affordance, hit_test, link_hover_style};
use codewhale_palette as palette;

/// Pointer position from the last mouse move (column, row).
static POINTER: Mutex<Option<(u16, u16)>> = Mutex::new(None);

#[cfg(any(test, feature = "test-support"))]
pub static HOVER_TEST_LOCK: Mutex<()> = Mutex::new(());

// Targets registered for the current frame (thread-local for render path).
thread_local! {
    static FRAME_TARGETS: RefCell<Vec<HoverHit>> = const { RefCell::new(Vec::new()) };
    static FRAME_HOVER: RefCell<Option<HoverHit>> = const { RefCell::new(None) };
    static FRAME_START: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

/// Clear targets at the start of a draw.
pub fn begin_frame() {
    FRAME_TARGETS.with(|t| t.borrow_mut().clear());
    FRAME_HOVER.with(|h| *h.borrow_mut() = None);
    FRAME_START.with(|s| *s.borrow_mut() = Some(Instant::now()));
}

/// Record an interactive region for hit-testing this frame.
pub fn register(hit: HoverHit) {
    FRAME_TARGETS.with(|t| t.borrow_mut().push(hit));
}

#[cfg(any(test, feature = "test-support"))]
pub fn registered_targets() -> Vec<HoverHit> {
    FRAME_TARGETS.with(|targets| targets.borrow().clone())
}

/// Convenience: register a rectangular target.
pub fn register_rect(kind: HoverTargetKind, area: Rect, label: impl Into<String>, copyable: bool) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    register(HoverHit {
        kind,
        area,
        label: label.into(),
        copyable,
    });
}

/// Update the shared pointer from mouse motion (call from mouse_ui).
pub fn set_pointer(column: u16, row: u16) {
    if let Ok(mut guard) = POINTER.lock() {
        *guard = Some((column, row));
    }
}

/// Forget the pointer. Called on terminal `FocusLost`: terminals stop
/// reporting motion once the window is inactive, so the last position would
/// otherwise keep a hover glow painted until the mouse moves again (#6503).
/// Tests also use it to reset the process-wide pointer.
pub fn clear_pointer() {
    if let Ok(mut guard) = POINTER.lock() {
        *guard = None;
    }
}

/// Resolve hover after targets are registered; call once near end of draw.
pub fn resolve_hover() {
    let pointer = POINTER.lock().ok().and_then(|g| *g);
    let Some((col, row)) = pointer else {
        FRAME_HOVER.with(|h| *h.borrow_mut() = None);
        return;
    };
    FRAME_TARGETS.with(|t| {
        let targets = t.borrow();
        let hit = hit_test(col, row, &targets).cloned();
        FRAME_HOVER.with(|h| *h.borrow_mut() = hit);
    });
}

/// Current hover hit, if any.
#[must_use]
pub fn current_hover() -> Option<HoverHit> {
    FRAME_HOVER.with(|h| h.borrow().clone())
}

/// Elapsed ms since frame begin for pulse math.
fn elapsed_ms() -> u128 {
    FRAME_START
        .with(|s| s.borrow().map(|t| t.elapsed().as_millis()))
        .unwrap_or(0)
}

/// Paint OSC-8 / file-ref underline glow on a hovered link span row.
///
/// Underline is a text-line decoration, so only a one-row target gets it. A
/// multi-row control — the 3x3 jump-to-latest button, a workbar panel — is a
/// box: underlining every row ruled a line through its borders and under its
/// bottom edge (#6697). Those keep the foreground glow alone.
pub fn paint_link_glow(
    buf: &mut Buffer,
    area: Rect,
    fg: ratatui::style::Color,
    reduced_motion: bool,
) {
    let ms = elapsed_ms();
    let style = link_hover_style(fg, reduced_motion, ms);
    let underline = area.height == 1;
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            if x >= buf.area.x.saturating_add(buf.area.width)
                || y >= buf.area.y.saturating_add(buf.area.height)
            {
                continue;
            }
            let cell = &mut buf[(x, y)];
            if let Some(color) = style.fg {
                cell.set_fg(color);
            }
            if underline {
                cell.modifier.insert(Modifier::UNDERLINED);
            }
        }
    }
}

/// Apply all hover effects for the resolved target onto `buf`.
pub fn apply_resolved_effects(buf: &mut Buffer, reduced_motion: bool, theme: &palette::UiTheme) {
    resolve_hover();
    let Some(hit) = current_hover() else {
        return;
    };
    match hit.kind {
        HoverTargetKind::Link => {
            paint_link_glow(buf, hit.area, theme.accent_primary, reduced_motion);
            // Hover-only copy chip on the trailing edge of copyable targets.
            if hit.copyable && hit.area.width > 8 {
                let chip = copy_affordance();
                let chip_w = UnicodeWidthStr::width(chip) as u16;
                if chip_w < hit.area.width {
                    let x = hit
                        .area
                        .x
                        .saturating_add(hit.area.width.saturating_sub(chip_w + 1));
                    let y = hit.area.y;
                    for (i, ch) in chip.chars().enumerate() {
                        let cx = x.saturating_add(i as u16);
                        if cx >= buf.area.x.saturating_add(buf.area.width) {
                            break;
                        }
                        let cell = &mut buf[(cx, y)];
                        cell.set_symbol(&ch.to_string());
                        cell.set_fg(theme.text_hint);
                        cell.modifier.insert(Modifier::DIM);
                    }
                }
            }
        }
        HoverTargetKind::TruncatedText => {
            paint_link_glow(buf, hit.area, theme.accent_primary, true);
            paint_full_text_popover(buf, &hit, theme);
        }
    }
}

fn full_text_popover_area(hit: &HoverHit, bounds: Rect) -> Option<Rect> {
    if bounds.width < 4 || bounds.height < 3 || hit.label.is_empty() {
        return None;
    }

    let widest_line = hit
        .label
        .lines()
        .map(UnicodeWidthStr::width)
        .max()
        .unwrap_or(1);
    let max_width = bounds.width.min(72);
    let width = u16::try_from(widest_line.saturating_add(2))
        .unwrap_or(u16::MAX)
        .clamp(4, max_width);
    let content_width = width.saturating_sub(2).max(1);
    let paragraph = Paragraph::new(hit.label.as_str()).wrap(Wrap { trim: false });
    let content_height = u16::try_from(paragraph.line_count(content_width))
        .unwrap_or(u16::MAX)
        .max(1);
    let height = content_height.saturating_add(2).min(bounds.height);

    let rightmost_x = bounds.x.saturating_add(bounds.width).saturating_sub(width);
    let x = hit.area.x.clamp(bounds.x, rightmost_x);
    let bounds_bottom = bounds.y.saturating_add(bounds.height);
    let below_y = hit.area.y.saturating_add(hit.area.height);
    let y = if below_y.saturating_add(height) <= bounds_bottom {
        below_y
    } else {
        hit.area.y.saturating_sub(height).max(bounds.y)
    };
    Some(Rect::new(x, y, width, height))
}

fn paint_full_text_popover(buf: &mut Buffer, hit: &HoverHit, theme: &palette::UiTheme) {
    let Some(area) = full_text_popover_area(hit, buf.area) else {
        return;
    };
    Clear.render(area, buf);
    Paragraph::new(hit.label.as_str())
        .style(Style::default().fg(theme.text_body).bg(theme.elevated_bg))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.accent_primary))
                .style(Style::default().bg(theme.elevated_bg)),
        )
        .wrap(Wrap { trim: false })
        .render(area, buf);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_and_resolve_hit() {
        let _guard = HOVER_TEST_LOCK.lock().unwrap();
        clear_pointer();
        begin_frame();
        set_pointer(5, 2);
        register_rect(
            HoverTargetKind::Link,
            Rect::new(0, 2, 20, 1),
            "fn main",
            true,
        );
        resolve_hover();
        let hit = current_hover().expect("hover");
        assert_eq!(hit.kind, HoverTargetKind::Link);
        assert!(hit.copyable);
        clear_pointer();
    }

    /// #6697: hovering the 3x3 jump-to-latest button drew a horizontal rule
    /// under each of its rows. A box control glows; only a one-row link
    /// underlines.
    #[test]
    fn multi_row_button_hover_glows_without_underline_rules() {
        let _guard = HOVER_TEST_LOCK.lock().unwrap();
        let theme = palette::UI_THEME;
        let glow = link_hover_style(theme.accent_primary, true, 0)
            .fg
            .expect("glow colour");
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 5));
        let button = Rect::new(4, 1, 3, 3);
        Block::default()
            .borders(Borders::ALL)
            .border_type(ratatui::widgets::BorderType::Rounded)
            .render(button, &mut buf);
        let link = Rect::new(0, 0, 3, 1);

        for (target, pointer) in [(button, (5, 2)), (link, (1, 0))] {
            clear_pointer();
            begin_frame();
            set_pointer(pointer.0, pointer.1);
            register_rect(HoverTargetKind::Link, target, "control", false);
            apply_resolved_effects(&mut buf, true, &theme);
        }
        clear_pointer();

        for y in button.y..button.bottom() {
            for x in button.x..button.right() {
                let cell = &buf[(x, y)];
                assert!(
                    !cell.modifier.contains(Modifier::UNDERLINED),
                    "button cell ({x},{y}) {:?} must not be underlined",
                    cell.symbol()
                );
                assert_eq!(cell.fg, glow, "button cell ({x},{y}) keeps the glow");
            }
        }
        for x in link.x..link.right() {
            assert!(buf[(x, 0)].modifier.contains(Modifier::UNDERLINED));
        }
    }

    #[test]
    fn truncated_text_popover_wraps_and_stays_inside_bottom_edge() {
        let hit = HoverHit {
            kind: HoverTargetKind::TruncatedText,
            area: Rect::new(8, 8, 22, 1),
            label: "完整的中文说明 keeps the full underlying copy".into(),
            copyable: false,
        };
        let bounds = Rect::new(0, 0, 32, 10);
        let area = full_text_popover_area(&hit, bounds).expect("popover");
        assert!(
            area.y < hit.area.y,
            "bottom row should place above: {area:?}"
        );
        assert!(area.right() <= bounds.right());
        assert!(area.bottom() <= bounds.bottom());

        let mut buf = Buffer::empty(bounds);
        paint_full_text_popover(&mut buf, &hit, &palette::UI_THEME);
        let rendered = buf
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        for glyph in ['完', '整', '中', '文', '说', '明'] {
            assert!(rendered.contains(glyph), "missing {glyph:?}: {rendered:?}");
        }
        assert!(
            rendered.contains("underlying copy"),
            "rendered: {rendered:?}"
        );
    }
}
