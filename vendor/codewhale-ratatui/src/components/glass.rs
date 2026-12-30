//! A pane of glass, and the line of light.
//!
//! [`Glass`] is what a panel is made of: a plane one step lighter than the
//! water behind it, with as much air above its words as below.
//! There is no box and no rule, so there is nothing to read before the words.
//! [`Tide`] is one number, drawn as how far a line of light reaches.

use std::borrow::Cow;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Modifier,
    symbols::border,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Widget},
};

use crate::{Paint, Plane, Role, Theme, glyphs, light::unit, text};

/// A pane of glass. [`Glass::draw`] paints it and returns the room inside.
///
/// The first and last rows hold no words. They are half a cell of the pane
/// each, so the air is even and a pane never looks taller than what is in it.
/// A pane that [`hangs`](Glass::hangs) from the bar has a lit edge there
/// instead.
#[derive(Clone, Debug)]
pub struct Glass<'a> {
    plane: Plane,
    title: Option<Cow<'a, str>>,
    aside: Option<Cow<'a, str>>,
    bright: f32,
    sole: bool,
    shadow: bool,
    bounds: Option<Rect>,
    asks: bool,
}

impl<'a> Glass<'a> {
    #[must_use]
    pub const fn new(plane: Plane) -> Self {
        Self {
            plane,
            title: None,
            aside: None,
            bright: 1.0,
            sole: true,
            shadow: false,
            bounds: None,
            asks: false,
        }
    }

    /// Your own words, and the box you type in.
    #[must_use]
    pub const fn yours() -> Self {
        Self::new(Plane::Yours)
    }

    /// Something to look at: steps, code, facts beside a list.
    #[must_use]
    pub const fn quiet() -> Self {
        Self::new(Plane::Quiet)
    }

    /// What was just opened. It hangs from the bar and casts a shadow.
    #[must_use]
    pub fn opened() -> Self {
        Self {
            bright: 1.7,
            sole: false,
            shadow: true,
            ..Self::new(Plane::Raised)
        }
    }

    /// Bold, on the first row inside.
    #[must_use]
    pub fn title(mut self, title: impl Into<Cow<'a, str>>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Quiet words at the right of the title: a count, "8s".
    #[must_use]
    pub fn aside(mut self, aside: impl Into<Cow<'a, str>>) -> Self {
        self.aside = Some(aside.into());
        self
    }

    /// This pane needs an answer. Bring light to it with
    /// [`Light::request`](crate::Light::request); where light is not drawn,
    /// its title is inverse video instead.
    #[must_use]
    pub const fn asks(mut self) -> Self {
        self.asks = true;
        self.bright = 2.0;
        self
    }

    /// Whether the pane hangs from something instead of floating.
    #[must_use]
    pub const fn hangs(mut self, hangs: bool) -> Self {
        self.sole = !hangs;
        self
    }

    #[must_use]
    pub const fn shadow(mut self, shadow: bool) -> Self {
        self.shadow = shadow;
        self
    }

    /// Clip the drop shadow to an enclosing frame. Without this, the shadow
    /// stays inside the pane's own area.
    #[must_use]
    pub const fn bounds(mut self, bounds: Rect) -> Self {
        self.bounds = Some(bounds);
        self
    }

    /// Rows the pane adds to what is in it, title aside.
    #[must_use]
    pub const fn frame_rows(&self) -> u16 {
        1 + if self.sole { 1 } else { 0 }
    }

    /// The room inside `area`, without painting.
    #[must_use]
    pub fn inner(&self, area: Rect) -> Rect {
        let side = match area.width {
            0..=7 => 0,
            8..=23 => 1,
            _ => 2,
        };
        let head = 1 + if self.title.is_some() { 2 } else { 0 };
        Rect {
            x: area.x + side,
            y: area.y.saturating_add(head).min(area.bottom()),
            width: area.width - side * 2,
            height: area
                .height
                .saturating_sub(head + if self.sole { 1 } else { 0 }),
        }
    }

    /// Paint the pane and return the room inside.
    pub fn draw(&self, area: Rect, buf: &mut Buffer, theme: &Theme) -> Rect {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return area;
        }
        if self.shadow {
            super::paint_shade_in(area, self.bounds.unwrap_or(area), buf, theme);
        }
        let inner = self.inner(area);
        let ground = theme.plane(self.plane);
        let last = area.bottom() - 1;
        let half = self.sole && area.height > 2 && theme.plane_shows(self.plane) && !theme.ascii();
        let filled = if half {
            Rect {
                y: area.y + 1,
                height: area.height - 2,
                ..area
            }
        } else {
            area
        };
        Clear.render(filled, buf);
        buf.set_style(filled, theme.fg(Role::Foreground).patch(ground));
        if half {
            // Half a cell of glass over whatever was here.
            let ink = theme.plane_ink(self.plane);
            for x in area.left()..area.right() {
                for (y, glyph) in [(area.y, "▄"), (last, "▀")] {
                    let cell = &mut buf[(x, y)];
                    cell.modifier = Modifier::empty();
                    cell.set_symbol(glyph).set_style(ink);
                }
            }
        }
        if self.boxed(theme) {
            let set = if theme.ascii() {
                border::Set {
                    top_left: "+",
                    top_right: "+",
                    bottom_left: "+",
                    bottom_right: "+",
                    vertical_left: "|",
                    vertical_right: "|",
                    horizontal_top: "-",
                    horizontal_bottom: "-",
                }
            } else {
                border::ROUNDED
            };
            Block::default()
                .borders(Borders::ALL)
                .border_set(set)
                .border_style(theme.fg(Role::BorderStrong))
                .render(area, buf);
        } else if !half {
            self.lit_edge(Rect { height: 1, ..area }, buf, theme);
        }
        self.heading(inner, area, buf, theme);
        inner
    }

    /// Glass nobody can see needs an outline when it lies over other words.
    fn boxed(&self, theme: &Theme) -> bool {
        self.plane == Plane::Raised && !theme.plane_shows(self.plane)
    }

    /// The light catching the top of the pane, more of it toward the sun.
    fn lit_edge(&self, row: Rect, buf: &mut Buffer, theme: &Theme) {
        let window = buf.area;
        for x in row.left()..row.right() {
            let u = f32::from(x - window.x) / f32::from(window.width.max(1));
            let sun = 0.13 + 0.36 * (-((u - 0.72) / 0.24).powi(2)).exp();
            let ink = theme.glint(self.plane, unit(sun * self.bright));
            buf[(x, row.y)]
                .set_symbol(if theme.ascii() { "-" } else { "▔" })
                .set_style(ink);
        }
    }

    fn heading(&self, inner: Rect, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let Some(title) = &self.title else {
            return;
        };
        let row = Rect {
            y: area.y + 1,
            height: 1.min(area.height.saturating_sub(1)),
            ..inner
        };
        if row.is_empty() {
            return;
        }
        let room = usize::from(row.width);
        let title = text::display_safe(title);
        let aside = self
            .aside
            .as_deref()
            .map(text::display_safe)
            .filter(|aside| text::width(&title) + 2 + text::width(aside) <= room);
        let taken = aside.as_deref().map_or(0, |a| text::width(a) + 2);
        Line::from(Span::styled(
            text::truncate(&title, room - taken, theme.ascii()).into_owned(),
            if self.asks {
                theme.asks()
            } else {
                theme.fg(Role::Foreground).add_modifier(Modifier::BOLD)
            },
        ))
        .render(row, buf);
        if let Some(aside) = aside {
            Line::from(Span::styled(aside.into_owned(), theme.fg(Role::Muted)))
                .right_aligned()
                .render(row, buf);
        }
    }
}

impl Paint for Glass<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        self.draw(area, buf, theme);
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        self.frame_rows() + if self.title.is_some() { 2 } else { 0 }
    }
}

/// Which way the line of light runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TideLine {
    /// Along a row, under something.
    #[default]
    Under,
    /// Down a column, beside something.
    Beside,
}

/// One number as a line of light: how much of something there is.
///
/// The line is deep where it starts and brightest where it ends, so the eye
/// lands on the end, which is the reading. A line is an at-a-glance sense of
/// *how much*; the exact number belongs in words nearby. With no number
/// ([`Tide::unknown`]) it is a quiet line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tide {
    fraction: Option<f32>,
    line: TideLine,
}

impl Tide {
    /// `fraction` is `0.0..=1.0`.
    #[must_use]
    pub const fn new(fraction: f32) -> Self {
        Self {
            fraction: Some(fraction),
            ..Self::unknown()
        }
    }

    #[must_use]
    pub const fn unknown() -> Self {
        Self {
            fraction: None,
            line: TideLine::Under,
        }
    }

    #[must_use]
    pub const fn line(mut self, line: TideLine) -> Self {
        self.line = line;
        self
    }

    /// How many of `cells` are lit. Any reading above zero lights one.
    #[must_use]
    pub fn lit(&self, cells: u16) -> u16 {
        let Some(fraction) = self.fraction.map(unit).filter(|f| *f > 0.0) else {
            return 0;
        };
        ((fraction * f32::from(cells)).round() as u16).clamp(1.min(cells), cells)
    }
}

impl Paint for Tide {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let beside = self.line == TideLine::Beside;
        let along = if beside { area.height } else { area.width };
        let lit = self.lit(along);
        for i in 0..along {
            let (x, y) = if beside {
                (area.x, area.y.saturating_add(i))
            } else {
                (area.x.saturating_add(i), area.y)
            };
            if area.is_empty() || !buf.area.contains((x, y).into()) {
                continue;
            }
            let full = i < lit;
            let ink = if full {
                theme.line(f32::from(i + 1) / f32::from(lit.max(1)))
            } else {
                theme.fg(Role::Border)
            };
            let glyph = match (beside, theme.ascii(), full) {
                (true, false, _) => glyphs::USER,
                (true, true, true) => "#",
                (true, true, false) => "|",
                (false, false, _) => "▔",
                (false, true, true) => "=",
                (false, true, false) => "-",
            };
            buf[(x, y)].set_symbol(glyph).set_style(ink);
        }
    }
}
