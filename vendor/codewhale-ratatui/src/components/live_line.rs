//! The one line that says what is being done now, and light on words.
//!
//! There is only one such line, and it is where the person already looks: over
//! what they type, beside the whale. Light passes over it while the work goes
//! on. While it waits for the person it holds still, with a mark.

use std::{borrow::Cow, time::Duration};

use ratatui::{
    buffer::{Buffer, Cell},
    layout::Rect,
    style::Style,
};

use crate::{MotionMode, Paint, Role, Theme, glyphs, light::unit, text};

/// What is being done now.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveLine<'a> {
    pub words: Cow<'a, str>,
    /// How long it has taken: "4s".
    pub took: Cow<'a, str>,
    waits: bool,
    since: Option<Duration>,
    elapsed: Duration,
    motion: MotionMode,
}

impl<'a> LiveLine<'a> {
    /// How long new words take to come in.
    const ARRIVE: Duration = Duration::from_millis(320);

    #[must_use]
    pub fn new(words: impl Into<Cow<'a, str>>) -> Self {
        Self {
            words: words.into(),
            took: Cow::Borrowed(""),
            waits: false,
            since: None,
            elapsed: Duration::ZERO,
            motion: MotionMode::Still,
        }
    }

    #[must_use]
    pub fn took(mut self, took: impl Into<Cow<'a, str>>) -> Self {
        self.took = took.into();
        self
    }

    /// It is the person's turn: the line has a mark and holds still.
    #[must_use]
    pub const fn waits(mut self, waits: bool) -> Self {
        self.waits = waits;
        self
    }

    /// How long these have been the words. New ones come in from the left.
    #[must_use]
    pub const fn since(mut self, since: Duration) -> Self {
        self.since = Some(since);
        self
    }

    #[must_use]
    pub const fn clock(mut self, elapsed: Duration, motion: MotionMode) -> Self {
        self.elapsed = elapsed;
        self.motion = motion;
        self
    }
}

impl Paint for LiveLine<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        let ascii = theme.ascii();
        let words = text::display_safe(&self.words);
        if area.is_empty() || words.is_empty() {
            return;
        }
        let mut x = area.x;
        if self.waits && area.width > 4 {
            let mark = glyphs::pick(glyphs::ATTENTION, ascii);
            buf.set_string(x, area.y, mark, theme.fg(Role::Attention));
            x += 2;
        }
        let took = text::display_safe(&self.took);
        let room = usize::from(area.right() - x);
        let shown = !took.is_empty() && room > text::width(&took) + 10;
        let taken = if shown { text::width(&took) + 2 } else { 0 };
        let words = text::truncate_words(&words, room - taken, ascii);
        let role = if self.waits {
            Role::Foreground
        } else {
            Role::Muted
        };
        let (end, _) = buf.set_stringn(x, area.y, &words, room, theme.fg(role));
        if shown {
            buf.set_string(end + 2, area.y, &took, theme.fg(Role::Hint));
        }
        if !self.motion.animates() {
            return;
        }
        let row = Rect::new(x, area.y, end - x, 1);
        if !self.waits {
            sweep(row, self.elapsed, buf, theme);
        }
        if let Some(since) = self.since.filter(|since| *since < Self::ARRIVE) {
            let done = since.as_secs_f32() / Self::ARRIVE.as_secs_f32();
            arrive(row, done, buf, theme);
        }
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        1
    }
}

/// Light passing over words, left to right, and then a rest.
fn sweep(row: Rect, elapsed: Duration, buf: &mut Buffer, theme: &Theme) {
    let Some(crest) = theme.color(Role::Foreground) else {
        return;
    };
    let turn = (elapsed.as_millis() % 2_600) as f32 / 2_600.0;
    let front = turn / 0.72 * (f32::from(row.width) + 14.0) - 7.0;
    for i in 0..row.width {
        let near = 0.9 * (-((f32::from(i) - front) / 3.4).powi(2)).exp();
        let cell = &mut buf[(row.x + i, row.y)];
        cell.set_style(theme.toward(Style::new().fg(cell.fg), crest, near));
    }
}

/// Words coming in from their left, out of the dark: `done` is `0.0` when they
/// arrive and `1.0` when they are there. Does nothing where colors cannot be
/// mixed.
pub fn arrive(row: Rect, done: f32, buf: &mut Buffer, theme: &Theme) {
    let row = row.intersection(buf.area);
    let width = f32::from(row.width.max(1));
    for i in 0..row.width {
        let here = unit(done * 1.6 - 0.6 * f32::from(i) / width);
        dim(&mut buf[(row.x + i, row.y)], 0.92 * (1.0 - here), theme);
    }
}

/// The newest words of an answer come up out of the water instead of appearing
/// all at once.
///
/// `end` is the column after the last word on `row`. `amount` is `1.0` while
/// words are still coming and falls to `0.0` when the answer is whole.
pub fn surfacing(row: Rect, end: u16, amount: f32, buf: &mut Buffer, theme: &Theme) {
    const REACH: u16 = 16;
    let row = row.intersection(buf.area);
    let end = end.min(row.right());
    if row.is_empty() || amount <= 0.0 {
        return;
    }
    for x in end.saturating_sub(REACH).max(row.x)..end {
        let near = 1.0 - f32::from(end - 1 - x) / f32::from(REACH);
        dim(
            &mut buf[(x, row.y)],
            0.7 * near * near * unit(amount),
            theme,
        );
    }
}

fn dim(cell: &mut Cell, amount: f32, theme: &Theme) {
    if amount > 0.01
        && let Some(ink) = theme.faded(cell.fg, cell.bg, amount)
        && let Some(fg) = ink.fg
    {
        cell.set_fg(fg);
    }
}

/// A reading that just changed is bright, and settles: `fresh` is `1.0` at the
/// change and `0.0` once it is old news. A picture beside it keeps its color,
/// which is how a terminal knows which picture it is.
pub fn freshen(area: Rect, fresh: f32, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    let Some(crest) = theme.color(Role::Foreground).filter(|_| fresh > 0.0) else {
        return;
    };
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            let word = !cell.symbol().trim().is_empty() && !cell.symbol().starts_with('\u{10eeee}');
            if word {
                cell.set_style(theme.toward(Style::new().fg(cell.fg), crest, unit(fresh)));
            }
        }
    }
}
