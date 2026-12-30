//! Light on a row, a line under a name, and dusk behind a panel: the three
//! ways one part of a screen says "here" without any words moving.

use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};

use crate::{Paint, Plane, Role, Theme, glyphs, light::smooth};

/// The row you are on. Light comes in from its left edge, where the eye
/// already is, and fades along it.
///
/// It paints grounds and one mark in its first column, and never touches a
/// word, so moving the selection never moves a letter. Keep the first column
/// free. Without color the mark is what is left, so also set the row's name in
/// bold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beam {
    full: bool,
    mark: bool,
}

impl Default for Beam {
    fn default() -> Self {
        Self::new()
    }
}

impl Beam {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            full: false,
            mark: true,
        }
    }

    /// Light the whole row evenly: a card, a button.
    #[must_use]
    pub const fn even(mut self) -> Self {
        self.full = true;
        self
    }

    /// Leave the first column alone.
    #[must_use]
    pub const fn unmarked(mut self) -> Self {
        self.mark = false;
        self
    }
}

impl Paint for Beam {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let visible = area.intersection(buf.area);
        for y in visible.top()..visible.bottom() {
            for x in visible.left()..visible.right() {
                let t = f32::from(x - area.x) / f32::from(area.width.saturating_sub(1).max(1));
                let amount = if self.full {
                    1.0
                } else {
                    1.0 - 0.7 * smooth(0.25, 1.0, t)
                };
                let ground = theme.plane_over(buf[(x, y)].bg, Plane::Picked, amount);
                buf[(x, y)].set_style(ground);
            }
            if self.mark && area.x >= buf.area.x && area.x < buf.area.right() {
                let glyph = if theme.ascii() { ">" } else { glyphs::USER };
                buf[(area.x, y)]
                    .set_symbol(glyph)
                    .set_style(theme.fg(Role::Accent));
            }
        }
    }
}

/// Show that a name leads somewhere: the pointer is on it, or the keyboard
/// has stepped to it. The words take the link ink and a line under them.
///
/// Names do not wear this all the time. A table where everything is blue and
/// underlined has nothing to look at.
pub fn paint_link(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    let ink = theme.fg(Role::Accent).add_modifier(Modifier::UNDERLINED);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            if cell.symbol() != " "
                && !cell.symbol().is_empty()
                && !cell.symbol().starts_with('\u{10eeee}')
            {
                cell.set_style(ink);
            }
        }
    }
}

/// The soft shadow a pane leaves on what is behind it: two cells to the
/// right, one row below. It darkens grounds and moves nothing.
pub fn paint_shade(pane: Rect, buf: &mut Buffer, theme: &Theme) {
    paint_shade_in(pane, buf.area, buf, theme);
}

/// Like [`paint_shade`], clipped to `bounds` so a pane inside a sub-frame
/// never casts a shadow past the caller's bounds.
pub fn paint_shade_in(pane: Rect, bounds: Rect, buf: &mut Buffer, theme: &Theme) {
    let clip = bounds.intersection(buf.area);
    if clip.is_empty() {
        return;
    }
    let right = Rect {
        x: pane.right(),
        y: pane.y.saturating_add(1),
        width: 2,
        height: pane.height,
    };
    let below = Rect {
        x: pane.x.saturating_add(2),
        y: pane.bottom(),
        width: pane.width.saturating_sub(2),
        height: 1,
    };
    for area in [right, below] {
        let area = area.intersection(clip);
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                let cell = &mut buf[(x, y)];
                if let Some(shade) = theme.shaded(cell.bg) {
                    cell.set_style(shade);
                }
            }
        }
    }
}

/// What is behind a panel sinks: its words fade toward their own ground.
///
/// Give the same area and amount to
/// [`LightField::dusk`](crate::LightField::dusk) and the water darkens too.
/// Where colors cannot be mixed, the words are dimmed.
pub fn paint_dusk(area: Rect, buf: &mut Buffer, theme: &Theme, amount: f32) {
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            if cell.symbol().starts_with('\u{10eeee}') {
                // Kitty placeholders encode the 24-bit image ID in `fg`.
                if let Some(style) = theme.faded(cell.fg, cell.bg, amount)
                    && let Some(bg) = style.bg
                {
                    cell.set_bg(bg);
                }
                continue;
            }
            match theme.faded(cell.fg, cell.bg, amount) {
                Some(mut style) => {
                    // Half a cell of a pane is ground, though it is drawn in
                    // ink: it goes as dark as the pane it is the edge of.
                    if matches!(cell.symbol(), "▀" | "▄")
                        && let Some(edge) = theme.faded(cell.fg, cell.fg, amount)
                    {
                        style.fg = edge.bg;
                    }
                    cell.set_style(style);
                }
                None => {
                    cell.modifier.remove(Modifier::BOLD);
                    cell.modifier.insert(Modifier::DIM);
                }
            }
        }
    }
}
