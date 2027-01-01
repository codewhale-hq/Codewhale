//! A quiet conversation: what you said, what it said, and one line for
//! everything it did.
//!
//! What people and models say stays on the page. What it did to get there is a
//! [`WorkLine`]: "4 steps" while it works, "Worked for 24s" when it is done,
//! with what changed. Open it for the steps, and open a step for its command and
//! what came of it. Nothing is shown until someone asks, and nothing is hidden
//! from someone who does.

use std::borrow::Cow;

use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    text::{Line, Text},
    widgets::{Paragraph, Widget, Wrap},
};

use crate::{Paint, Plane, Role, State, Theme, glyphs, light::smooth, text};

/// Something you said: a little light on it, and a mark where it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YourMessage<'a> {
    pub words: Cow<'a, str>,
    /// When, or that it is waiting to be sent: quiet, at the right.
    pub aside: Cow<'a, str>,
}

impl<'a> YourMessage<'a> {
    /// Columns before the words, so they line up with everything else said.
    pub const INDENT: u16 = 2;

    #[must_use]
    pub fn new(words: impl Into<Cow<'a, str>>) -> Self {
        Self {
            words: words.into(),
            aside: Cow::Borrowed(""),
        }
    }

    #[must_use]
    pub fn aside(mut self, aside: impl Into<Cow<'a, str>>) -> Self {
        self.aside = aside.into();
        self
    }

    fn body(&self, theme: &Theme) -> Paragraph<'static> {
        let ink = theme.fg(Role::Foreground);
        let lines: Vec<Line<'static>> = self
            .words
            .split('\n')
            .map(|line| Line::styled(text::display_safe(line).into_owned(), ink))
            .collect();
        Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false })
    }

    fn aside_width(&self, width: u16) -> u16 {
        let aside = text::width(&text::display_safe(&self.aside));
        let space = width.saturating_sub(Self::INDENT + 2 + 2);
        if aside <= usize::from(space) {
            aside as u16
        } else {
            0
        }
    }

    fn room(&self, area: Rect) -> Rect {
        let aside = self.aside_width(area.width);
        let taken = if aside > 0 { aside + 2 } else { 0 };
        Rect {
            x: area.x + Self::INDENT.min(area.width),
            width: area.width.saturating_sub(Self::INDENT + taken).max(1),
            ..area
        }
    }
}

impl Paint for YourMessage<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.width <= Self::INDENT {
            return;
        }
        let height = self.height(area.width, theme).min(area.height);
        let area = Rect { height, ..area };
        if area.is_empty() {
            return;
        }
        // The light on it fades out toward the open water.
        let lit = area.width;
        for y in area.top()..area.bottom() {
            for x in 0..lit {
                let fades = 1.0 - smooth(0.7, 1.0, f32::from(x) / f32::from(lit));
                let cell = &mut buf[(area.x + x, y)];
                let ground = theme.plane_over(cell.bg, Plane::Yours, 0.55 * fades);
                cell.set_style(ground);
            }
            buf[(area.x, y)]
                .set_symbol(glyphs::pick(glyphs::USER, theme.ascii()))
                .set_style(theme.fg(Role::Accent));
        }
        self.body(theme).render(self.room(area), buf);
        let width = self.aside_width(area.width);
        if width > 0 {
            let x = area.right() - width;
            let aside = text::display_safe(&self.aside);
            buf.set_string(x, area.y, &aside, theme.fg(Role::Hint));
        }
    }

    fn height(&self, width: u16, theme: &Theme) -> u16 {
        let room = self.room(Rect::new(0, 0, width, u16::MAX));
        u16::try_from(self.body(theme).line_count(room.width)).unwrap_or(u16::MAX)
    }
}

/// One thing it did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step<'a> {
    /// What it did, in the host's words: "Read", "Ran the parser tests".
    pub verb: Cow<'a, str>,
    /// What it did it to.
    pub object: Cow<'a, str>,
    /// What came of it, in pieces: `+5` and `−6` have a color each.
    pub result: Vec<(Cow<'a, str>, Role)>,
    /// Anything other than [`State::Done`] has a mark.
    pub state: State,
}

impl<'a> Step<'a> {
    #[must_use]
    pub fn new(verb: impl Into<Cow<'a, str>>, object: impl Into<Cow<'a, str>>) -> Self {
        Self {
            verb: verb.into(),
            object: object.into(),
            result: Vec::new(),
            state: State::Done,
        }
    }

    #[must_use]
    pub fn result(mut self, words: impl Into<Cow<'a, str>>, role: Role) -> Self {
        self.result.push((words.into(), role));
        self
    }

    #[must_use]
    pub const fn state(mut self, state: State) -> Self {
        self.state = state;
        self
    }
}

/// What a pointer is on in a [`WorkLine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkTarget {
    /// The line itself: open it, or close it again.
    Line,
    /// One of its steps, by its place in the list.
    Step(usize),
}

/// Everything a turn did, as one line that opens.
///
/// What people and models say stays on the page. What was done to get there is
/// this: "4 steps" while it works, "Worked for 24s" when it is done, with what
/// changed. Open it for the steps, and a step for its command and what came of
/// it. Nothing is shown until someone asks, and nothing is hidden from someone
/// who does.
///
/// It is also what says that room was made in the context: "Made room", and
/// opening it says what was kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkLine<'a> {
    /// "4 steps", "Worked for 24s".
    pub words: Cow<'a, str>,
    /// What came of it. A piece starts a new fact, or goes on with the last.
    pub facts: Vec<WorkFact<'a>>,
    /// The steps, once it is open.
    pub steps: Option<&'a [Step<'a>]>,
    pub hovered: Option<WorkTarget>,
    /// The step that is open somewhere else on the page.
    pub picked: Option<usize>,
}

/// A piece of what came of a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkFact<'a> {
    pub words: Cow<'a, str>,
    pub role: Role,
    /// Whether it goes on with the fact before it: the `+5` after "1 file
    /// changed".
    pub goes_on: bool,
}

impl<'a> WorkLine<'a> {
    /// Columns the steps stand in from the line.
    const INDENT: u16 = 2;

    #[must_use]
    pub fn new(words: impl Into<Cow<'a, str>>) -> Self {
        Self {
            words: words.into(),
            facts: Vec::new(),
            steps: None,
            hovered: None,
            picked: None,
        }
    }

    /// Something that came of it: "1 file changed", "1 failed".
    #[must_use]
    pub fn fact(mut self, words: impl Into<Cow<'a, str>>, role: Role) -> Self {
        self.facts.push(WorkFact {
            words: words.into(),
            role,
            goes_on: false,
        });
        self
    }

    /// More of the last fact, in a color of its own: `+5`.
    #[must_use]
    pub fn and(mut self, words: impl Into<Cow<'a, str>>, role: Role) -> Self {
        self.facts.push(WorkFact {
            words: words.into(),
            role,
            goes_on: true,
        });
        self
    }

    /// Open, with these steps under it.
    #[must_use]
    pub const fn open(mut self, steps: &'a [Step<'a>]) -> Self {
        self.steps = Some(steps);
        self
    }

    #[must_use]
    pub const fn hovered(mut self, target: Option<WorkTarget>) -> Self {
        self.hovered = target;
        self
    }

    #[must_use]
    pub const fn picked(mut self, step: Option<usize>) -> Self {
        self.picked = step;
        self
    }

    /// What is under a pointer, when the line is painted in `area`.
    #[must_use]
    pub fn target_at(&self, area: Rect, at: Position) -> Option<WorkTarget> {
        if !area.contains(at) {
            return None;
        }
        let row = usize::from(at.y - area.y);
        if row == 0 {
            let wide = self.line(usize::from(area.width), false).1 as u16;
            return (at.x < area.x + wide.min(area.width)).then_some(WorkTarget::Line);
        }
        (row <= self.steps?.len()).then(|| WorkTarget::Step(row - 1))
    }

    /// The pieces of the line that fit, and how wide they are with the mark.
    /// What does not fit is left out whole, last fact first.
    fn line(&self, room: usize, ascii: bool) -> (Vec<(Cow<'_, str>, Role)>, usize) {
        let fold = 2;
        let words = text::display_safe(&self.words);
        let words = text::truncate(&words, room.saturating_sub(fold), ascii).into_owned();
        let mut wide = text::width(&words);
        let mut pieces = vec![(Cow::Owned(words), Role::Muted)];
        for facts in self.facts.chunk_by(|_, next| next.goes_on) {
            let gap = glyphs::pick("·", ascii);
            let mut more: Vec<(Cow<'_, str>, Role)> =
                vec![(Cow::Owned(format!(" {gap} ")), Role::Hint)];
            for (i, fact) in facts.iter().enumerate() {
                if i > 0 {
                    more.push((Cow::Borrowed(" "), Role::Hint));
                }
                let words = text::display_safe(&fact.words).into_owned();
                more.push((Cow::Owned(words), fact.role));
            }
            let takes: usize = more.iter().map(|(words, _)| text::width(words)).sum();
            if wide + takes + fold > room {
                break;
            }
            wide += takes;
            pieces.extend(more);
        }
        (pieces, (wide + fold).min(room))
    }

    fn head(&self, row: Rect, buf: &mut Buffer, theme: &Theme) {
        let ascii = theme.ascii();
        let lit = self.hovered == Some(WorkTarget::Line) || self.steps.is_some();
        let (pieces, wide) = self.line(usize::from(row.width), ascii);
        let mut x = row.x;
        for (words, role) in pieces {
            let role = if lit && role == Role::Muted {
                Role::Foreground
            } else {
                role
            };
            x = buf.set_stringn(x, row.y, &words, wide, theme.fg(role)).0;
        }
        let open = self.steps.is_some();
        let fold = glyphs::pick(if open { "▾" } else { "›" }, ascii);
        if x + 1 < row.right() {
            let role = if lit { Role::Accent } else { Role::Hint };
            buf.set_string(x + 1, row.y, fold, theme.fg(role));
        }
    }

    fn step(&self, i: usize, step: &Step<'_>, row: Rect, buf: &mut Buffer, theme: &Theme) {
        let ascii = theme.ascii();
        let lit = self.hovered == Some(WorkTarget::Step(i)) || self.picked == Some(i);
        if lit {
            for x in 0..row.width {
                let fades = 1.0 - smooth(0.6, 1.0, f32::from(x) / f32::from(row.width));
                let cell = &mut buf[(row.x + x, row.y)];
                let ground = theme.plane_over(cell.bg, Plane::Yours, 0.9 * fades);
                cell.set_style(ground);
            }
        }
        let (mut x, end) = (row.x + Self::INDENT, row.right());
        if step.state != State::Done && row.width > Self::INDENT {
            let mark = glyphs::pick(step.state.glyph(), ascii);
            buf.set_string(row.x, row.y, mark, theme.fg(step.state.role()));
        }
        let mut put = |words: &str, role: Role, gap: u16| {
            let words = text::display_safe(words);
            let room = usize::from(end.saturating_sub(x + gap));
            if words.is_empty() || room < 3 {
                return;
            }
            let words = text::truncate(&words, room, ascii);
            x = buf
                .set_stringn(x + gap, row.y, &words, room, theme.fg(role))
                .0;
        };
        let ink = |quiet| if lit { Role::Foreground } else { quiet };
        put(&step.verb, ink(Role::Muted), 0);
        put(&step.object, ink(Role::Hint), 2);
        for (i, (words, role)) in step.result.iter().enumerate() {
            put(words, *role, if i == 0 { 2 } else { 1 });
        }
    }
}

impl Paint for WorkLine<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        self.head(Rect { height: 1, ..area }, buf, theme);
        let steps = self.steps.unwrap_or_default();
        for ((i, step), y) in steps.iter().enumerate().zip(area.y + 1..area.bottom()) {
            let row = Rect {
                y,
                height: 1,
                ..area
            };
            self.step(i, step, row, buf, theme);
        }
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        u16::try_from(1 + self.steps.map_or(0, <[Step<'_>]>::len)).unwrap_or(u16::MAX)
    }
}

/// Where you are in a long conversation, and the way back down.
///
/// Paint it over the conversation and the row under it. The thumb is at the
/// right edge and only there while someone scrolls. The button is in the last
/// row, for as long as there is something newer below.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollBack<'a> {
    /// Rows of the whole conversation, and the first one shown.
    pub rows: usize,
    pub from: usize,
    /// How much of the thumb there is, `0.0..=1.0`.
    pub thumb: f32,
    /// "Latest".
    pub words: &'a str,
    pub hovered: bool,
}

impl<'a> ScrollBack<'a> {
    #[must_use]
    pub const fn new(rows: usize, from: usize) -> Self {
        Self {
            rows,
            from,
            thumb: 0.0,
            words: "Latest",
            hovered: false,
        }
    }

    #[must_use]
    pub const fn thumb(mut self, shown: f32) -> Self {
        self.thumb = shown;
        self
    }

    #[must_use]
    pub const fn words(mut self, words: &'a str) -> Self {
        self.words = words;
        self
    }

    #[must_use]
    pub const fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    /// The button that goes back down: the end of the last row of `area`.
    #[must_use]
    pub fn latest(&self, area: Rect) -> Option<Rect> {
        let wide = text::width(&text::display_safe(self.words)) as u16 + 2;
        let shown = usize::from(area.height.checked_sub(1)?);
        (self.from + shown < self.rows && area.width > wide + 4).then(|| Rect {
            x: area.right() - wide - 2,
            y: area.bottom() - 1,
            width: wide,
            height: 1,
        })
    }
}

impl Paint for ScrollBack<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        if let Some(at) = self.latest(area)
            && buf.area.intersection(at) == at
        {
            let down = glyphs::pick("↓", theme.ascii());
            let words = format!("{down} {}", text::display_safe(self.words));
            let role = if self.hovered {
                Role::Foreground
            } else {
                Role::Muted
            };
            buf.set_string(at.x, at.y, words, theme.fg(role));
        }
        let area = area.intersection(buf.area);
        let room = usize::from(area.height.saturating_sub(1));
        if self.thumb <= 0.02 || self.rows <= room || area.width < 2 || room == 0 {
            return;
        }
        let tall = (room * room / self.rows).clamp(2.min(room), room);
        let last = self.rows - room;
        let top = (room - tall) * self.from.min(last) / last;
        let ink = theme.fg(Role::Accent);
        for y in 0..tall {
            let cell = &mut buf[(area.right() - 1, area.y + (top + y) as u16)];
            let ink = theme
                .faded(ink.fg.unwrap_or_default(), cell.bg, 1.0 - 0.6 * self.thumb)
                .and_then(|faded| faded.fg)
                .map_or(ink, |fg| ink.fg(fg));
            cell.set_symbol(if theme.ascii() { "|" } else { "▐" })
                .set_style(ink);
        }
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        u16::try_from(self.rows)
            .unwrap_or(u16::MAX)
            .saturating_add(1)
    }
}
