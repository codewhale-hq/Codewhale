//! Where you type: the edge of the pier.
//!
//! It is a ledge across the page with one lit edge, and your words are on it. It
//! says where your words go, what will happen to them, and nothing else. A
//! cursor marks it, not a shell prompt. Under the words is one quiet row: at the
//! left how much Codewhale may do on its own, at the right what the keys do
//! right now.
//!
//! On its own it is plain glass. [`Pier`](crate::Pier) makes it the pier you
//! stand on, and the rock you stand on when you are down below.

use std::borrow::Cow;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Paragraph, Widget, Wrap},
};

use crate::{KeyHints, Paint, Plane, Role, Theme, text};

/// The box you type in.
///
/// A host with its own editor calls [`draw`](Self::draw) and puts the editor
/// in the room it returns. [`Paint`] shows plain words with the cursor after
/// them, which is enough for one that has none.
#[derive(Clone, Debug, Default)]
pub struct MessageBox<'a> {
    words: Cow<'a, str>,
    hint: Cow<'a, str>,
    mode: Cow<'a, str>,
    keys: Option<&'a KeyHints>,
    focused: bool,
    bare: bool,
}

impl<'a> MessageBox<'a> {
    /// Rows of typing it grows to before it scrolls.
    pub const MOST: u16 = 8;

    #[must_use]
    pub fn new(words: impl Into<Cow<'a, str>>) -> Self {
        Self {
            words: words.into(),
            ..Self::default()
        }
    }

    /// What to say while it is empty: "Describe a task".
    #[must_use]
    pub fn hint(mut self, hint: impl Into<Cow<'a, str>>) -> Self {
        self.hint = hint.into();
        self
    }

    /// How much may happen without asking, in plain words: "Asks before
    /// changes".
    #[must_use]
    pub fn mode(mut self, mode: impl Into<Cow<'a, str>>) -> Self {
        self.mode = mode.into();
        self
    }

    /// What the keys do now. Two or three.
    #[must_use]
    pub const fn keys(mut self, keys: &'a KeyHints) -> Self {
        self.keys = Some(keys);
        self
    }

    /// Whether typing goes here. Only then is there a cursor.
    #[must_use]
    pub const fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// No ledge of its own: it is already on something.
    #[must_use]
    pub const fn bare(mut self, bare: bool) -> Self {
        self.bare = bare;
        self
    }

    /// The ledge, and the room for words on it. The first row is its edge.
    fn ledge(&self, area: Rect, buf: &mut Buffer, theme: &Theme) -> Rect {
        let on = Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        };
        buf.set_style(
            on,
            theme.fg(Role::Foreground).patch(theme.plane(Plane::Yours)),
        );
        let (glyph, ink) = match (theme.plane_shows(Plane::Yours), theme.ascii()) {
            (true, false) => ("▄", theme.plane_ink(Plane::Yours)),
            (false, false) => ("─", theme.fg(Role::BorderStrong)),
            (_, true) => ("-", theme.fg(Role::BorderStrong)),
        };
        for x in area.left()..area.right() {
            buf[(x, area.y)].set_symbol(glyph).set_style(ink);
        }
        Self::inside(on)
    }

    /// The words line up with the conversation over them.
    fn inside(on: Rect) -> Rect {
        let inset = match on.width {
            0..=16 => 0,
            17..=47 => 2,
            _ => 4,
        };
        Rect {
            x: on.x + inset,
            width: on.width - 2 * inset,
            ..on
        }
    }

    fn has_foot(&self) -> bool {
        !self.mode.is_empty() || self.keys.is_some_and(|keys| !keys.items.is_empty())
    }

    /// Paint everything but the words, and return the room for them.
    pub fn draw(&self, area: Rect, buf: &mut Buffer, theme: &Theme) -> Rect {
        let area = area.intersection(buf.area);
        let inner = if self.bare || area.height < 3 {
            area
        } else {
            self.ledge(area, buf, theme)
        };
        if !self.has_foot() || inner.height < 2 {
            return inner;
        }
        // Air over the row of keys, and under it, when there are rows to spare.
        let under = u16::from(inner.height > 4);
        let foot = Rect {
            y: inner.bottom() - 1 - under,
            height: 1,
            ..inner
        };
        self.foot(foot, buf, theme);
        let taken = under + if inner.height > 2 { 2 } else { 1 };
        Rect {
            height: inner.height - taken,
            ..inner
        }
    }

    fn foot(&self, row: Rect, buf: &mut Buffer, theme: &Theme) {
        let mode = text::display_safe(&self.mode);
        let room = usize::from(row.width);
        // What may happen without asking matters more than a reminder of keys.
        let said = text::truncate(&mode, room, theme.ascii());
        buf.set_string(row.x, row.y, &said, theme.fg(Role::Muted));
        let taken = text::width(&said);
        let left = room.saturating_sub(if taken > 0 { taken + 3 } else { 0 });
        if left < 8 {
            return;
        }
        if let Some(line) = self
            .keys
            .and_then(|keys| keys.lines(left as u16, theme).into_iter().next())
            && line.width() <= left
        {
            line.right_aligned().render(row, buf);
        }
    }

    fn body(&self, theme: &Theme) -> Paragraph<'static> {
        let ink = theme.fg(Role::Foreground);
        let mut lines: Vec<Line<'static>> = self
            .words
            .split('\n')
            .map(|line| Line::styled(text::display_safe(line).into_owned(), ink))
            .collect();
        if self.focused
            && let Some(last) = lines.last_mut()
        {
            last.push_span(ratatui::text::Span::styled("\u{a0}", cursor(theme)));
        }
        Paragraph::new(lines).wrap(Wrap { trim: false })
    }

    fn typed(&self, width: u16, theme: &Theme) -> u16 {
        if self.words.is_empty() {
            return 1;
        }
        u16::try_from(self.body(theme).line_count(width.max(1))).unwrap_or(u16::MAX)
    }
}

fn cursor(theme: &Theme) -> Style {
    theme.fg(Role::Accent).add_modifier(Modifier::REVERSED)
}

impl Paint for MessageBox<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let room = self.draw(area, buf, theme);
        if room.is_empty() {
            return;
        }
        if !self.words.is_empty() {
            // The end is what you are typing, so the end is what stays.
            let over = self.typed(room.width, theme).saturating_sub(room.height);
            self.body(theme).scroll((over, 0)).render(room, buf);
            return;
        }
        let hint = text::display_safe(&self.hint);
        let hint = text::truncate(&hint, usize::from(room.width), theme.ascii());
        buf.set_string(room.x, room.y, &hint, theme.fg(Role::Muted));
        if self.focused {
            buf[(room.x, room.y)].set_style(cursor(theme));
        }
    }

    fn height(&self, width: u16, theme: &Theme) -> u16 {
        let frame = u16::from(!self.bare);
        let width = if self.bare {
            width
        } else {
            Self::inside(Rect::new(0, 0, width, 1)).width
        };
        let foot = if self.has_foot() { 2 } else { 0 };
        self.typed(width, theme).min(Self::MOST) + foot + frame
    }
}
