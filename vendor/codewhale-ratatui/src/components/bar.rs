//! The bar: one set of facts, on whichever edge you put it.
//!
//! Status lines, tab strips, sidebars and docks all answer the same question,
//! *what else is going on?*, so here they are one component. It has a place, a
//! size, some tabs and an ordered list of facts, and it works the same way on
//! every edge.
//!
//! What makes it movable is the order things are done in. The bar takes its
//! edge first ([`Bar::layout`]), and every screen is drawn in what is left. No
//! screen knows where the bar is, so none has to change when it moves.
//!
//! A person moves it by carrying it: press anywhere on the bar that is not a
//! button, drag toward an edge, let go. [`BarState`] is that conversation, and
//! [`BarPreview`] shows where it would land. The same works from the keyboard
//! ([`BarState::pick_up`], arrows, Enter). Pulling its inner edge opens, closes
//! or widens it.
//!
//! How full the context is shows twice: the water gets darker, and one fact
//! says it in numbers. A [steady](BarFact::steady) fact keeps its reading on a
//! narrow bar and says more where there is room ([`BarFact::longer`]).

mod compact;

use std::borrow::Cow;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Position, Rect},
    style::Modifier,
    text::{Line, Span},
    widgets::Widget,
};

use crate::{
    DockIcon, DockIconKind, Hue, KeyHints, Light, LightFall, Logo, LogoShow, Paint, Picture, Plane,
    Role, State, Surface, Theme, WorkbarPanel, WorkbarPlacement, glyphs, text,
};

/// How much of the bar is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BarSize {
    /// Gone, but for a mark in the corner that brings it back.
    Closed,
    /// One row, or a column just wide enough for names.
    #[default]
    Line,
    /// Room for more: a few rows, or a full column.
    Open,
}

impl BarSize {
    /// The next size on the one key that steps through them.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Closed => Self::Line,
            Self::Line => Self::Open,
            Self::Open => Self::Closed,
        }
    }
}

/// One thing worth knowing at a glance, or a dock tool icon with a live reading.
#[derive(Clone, Debug)]
pub struct BarFact<'a> {
    pub id: Cow<'a, str>,
    /// What it is called where there is room to say: "Context".
    pub name: Cow<'a, str>,
    /// What it says, in pieces so `+5 −6` can have two colors.
    pub parts: Vec<(Cow<'a, str>, Role)>,
    pub strong: bool,
    /// The last to go when the bar gets narrow. Lowest goes first.
    pub keep: u8,
    /// Optional dock icon drawn beside the reading (2 cells wide in a strip).
    pub icon: Option<DockIcon<'a>>,
    /// Optional provider logo drawn beside the reading (2 cells wide in a strip).
    pub logo: Option<Logo<'a>>,
    /// Short summary line shown in [`BarTooltip`] on hover.
    pub summary: Cow<'a, str>,
    /// Keyboard shortcut hint shown in [`BarTooltip`] on hover (e.g. `Alt+5`).
    pub shortcut: Cow<'a, str>,
    /// Rare tools (`Jobs`, `Notes`) stay hidden when empty and closed.
    pub rare: bool,
    pub longer: Vec<Cow<'a, str>>,
    pub steady: bool,
}

impl<'a> BarFact<'a> {
    #[must_use]
    pub fn new(
        id: impl Into<Cow<'a, str>>,
        name: impl Into<Cow<'a, str>>,
        value: impl Into<Cow<'a, str>>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            parts: vec![(value.into(), Role::Muted)],
            strong: false,
            keep: 5,
            icon: None,
            logo: None,
            summary: Cow::Borrowed(""),
            shortcut: Cow::Borrowed(""),
            rare: false,
            longer: Vec::new(),
            steady: false,
        }
    }

    /// Build a dock fact for one of the nine [`WorkbarPanel`]s with its
    /// canonical icon, hue, label, and rarity.
    #[must_use]
    pub fn panel(panel: WorkbarPanel, value: impl Into<Cow<'a, str>>) -> Self {
        let kind = DockIconKind::from_panel(panel);
        let id = match panel {
            WorkbarPanel::Tasks => "tasks",
            WorkbarPanel::Fleet => "fleet",
            WorkbarPanel::Terminal => "terminal",
            WorkbarPanel::Files => "files",
            WorkbarPanel::Context => "context",
            WorkbarPanel::Git => "git",
            WorkbarPanel::Cost => "cost",
            WorkbarPanel::Jobs => "jobs",
            WorkbarPanel::Notes => "notes",
        };
        let keep = match panel {
            WorkbarPanel::Context => 8,
            WorkbarPanel::Cost => 7,
            WorkbarPanel::Tasks => 6,
            WorkbarPanel::Git => 5,
            WorkbarPanel::Fleet => 4,
            WorkbarPanel::Terminal => 3,
            WorkbarPanel::Files => 2,
            WorkbarPanel::Jobs | WorkbarPanel::Notes => 1,
        };
        Self::new(id, panel.label(), value)
            .icon(DockIcon::new(kind))
            .rare(kind.rare())
            .keep(keep)
    }

    /// The first part's role. Facts are quiet unless one of them is news.
    #[must_use]
    pub fn role(mut self, role: Role) -> Self {
        if let Some(part) = self.parts.first_mut() {
            part.1 = role;
        }
        self
    }

    /// Another piece, one space after the last.
    #[must_use]
    pub fn and(mut self, value: impl Into<Cow<'a, str>>, role: Role) -> Self {
        self.parts.push((value.into(), role));
        self
    }

    /// The one fact people look for first.
    #[must_use]
    pub fn strong(mut self) -> Self {
        self.strong = true;
        self.role(Role::Foreground)
    }

    #[must_use]
    pub const fn keep(mut self, keep: u8) -> Self {
        self.keep = keep;
        self
    }

    #[must_use]
    pub const fn icon(mut self, icon: DockIcon<'a>) -> Self {
        self.icon = Some(icon);
        self
    }

    #[must_use]
    pub fn logo(mut self, logo: Logo<'a>) -> Self {
        self.logo = Some(logo);
        self
    }

    #[must_use]
    pub fn summary(mut self, summary: impl Into<Cow<'a, str>>) -> Self {
        self.summary = summary.into();
        self
    }

    #[must_use]
    pub fn shortcut(mut self, shortcut: impl Into<Cow<'a, str>>) -> Self {
        self.shortcut = shortcut.into();
        self
    }

    #[must_use]
    pub const fn rare(mut self, rare: bool) -> Self {
        self.rare = rare;
        self
    }

    #[must_use]
    pub fn longer(mut self, readings: Vec<Cow<'a, str>>) -> Self {
        self.longer = readings;
        self
    }

    #[must_use]
    pub const fn steady(mut self) -> Self {
        self.steady = true;
        self
    }

    const fn has_mark(&self) -> bool {
        self.icon.is_some() || self.logo.is_some()
    }

    fn value_width(&self) -> usize {
        let mut total = 0;
        let mut non_empty = 0usize;
        for (value, _) in &self.parts {
            let w = text::width(&text::display_safe(value));
            if w > 0 {
                total += w;
                non_empty += 1;
            }
        }
        total + non_empty.saturating_sub(1)
    }

    fn is_empty_value(&self) -> bool {
        self.value_width() == 0
    }

    fn strip_width(&self, open: bool) -> usize {
        let vw = self.value_width();
        if open {
            let nw = text::width(&text::display_safe(&self.name));
            let mark = if self.has_mark() { 3 } else { 0 };
            let val = if vw > 0 { 1 + vw } else { 0 };
            // `▐ ` + [mark + ` `] + name + [` ` + value] + ` ▌`
            4 + mark + nw + val
        } else if self.has_mark() {
            if vw == 0 { 2 } else { 3 + vw }
        } else {
            vw
        }
    }

    fn spans(&self, theme: &Theme) -> Vec<Span<'static>> {
        let mut spans = Vec::with_capacity(self.parts.len() * 2);
        for (value, role) in &self.parts {
            let safe = text::display_safe(value);
            if safe.is_empty() {
                continue;
            }
            if !spans.is_empty() {
                spans.push(Span::raw(" "));
            }
            let mut style = theme.fg(*role);
            if self.strong {
                style = style.add_modifier(Modifier::BOLD);
            }
            spans.push(Span::styled(safe.into_owned(), style));
        }
        spans
    }

    /// The value in at most `room` cells. Whole parts go before any is cut,
    /// and a cut one says so, because half a number is a different number.
    fn short(&self, room: usize, theme: &Theme) -> Line<'static> {
        Self::cut(Line::from(self.spans(theme)), room, theme)
    }

    fn cut(mut line: Line<'static>, room: usize, theme: &Theme) -> Line<'static> {
        while line.spans.len() > 1 && line.width() > room {
            line.spans.truncate(line.spans.len() - 2);
        }
        if line.width() > room
            && let Some(only) = line.spans.first_mut()
        {
            only.content = text::truncate(&only.content, room, theme.ascii())
                .into_owned()
                .into();
        }
        line
    }
}

/// A conversation, or a page, that can be switched to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarTab<'a> {
    pub id: Cow<'a, str>,
    pub label: Cow<'a, str>,
    pub state: Option<State>,
    /// A page opened over the conversation: it can be closed from its tab.
    pub page: bool,
    /// Quiet words at the end of its row, where there is a row: "6m".
    pub when: Cow<'a, str>,
    /// Its own color, to tell it from the others. See [`BarTab::hue`].
    pub hue: Option<Hue>,
}

impl<'a> BarTab<'a> {
    #[must_use]
    pub fn new(id: impl Into<Cow<'a, str>>, label: impl Into<Cow<'a, str>>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            state: None,
            page: false,
            when: Cow::Borrowed(""),
            hue: None,
        }
    }

    #[must_use]
    pub const fn state(mut self, state: State) -> Self {
        self.state = Some(state);
        self
    }

    #[must_use]
    pub const fn page(mut self) -> Self {
        self.page = true;
        self
    }

    #[must_use]
    pub fn when(mut self, when: impl Into<Cow<'a, str>>) -> Self {
        self.when = when.into();
        self
    }

    /// Color its mark by whose it is and not by its state:
    /// [`Hue::of`]`(id)` gives a conversation the same color everywhere. The
    /// mark's shape still says the state, and a state that is news (it needs
    /// you, it failed, it is blocked) keeps its own ink.
    #[must_use]
    pub const fn hue(mut self, hue: Hue) -> Self {
        self.hue = Some(hue);
        self
    }

    fn needs_you(&self) -> bool {
        self.state == Some(State::NeedsYou)
    }

    fn mark(&self, theme: &Theme) -> Option<Span<'static>> {
        let state = self.state?;
        let ink = match (state, self.hue) {
            (State::NeedsYou, _) => theme.asks(),
            (State::Failed | State::Blocked, _) | (_, None) => theme.fg(state.role()),
            (_, Some(hue)) => theme.hue(hue),
        };
        Some(Span::styled(
            glyphs::pick(state.glyph(), theme.ascii()),
            ink,
        ))
    }
}

/// The bar's own words. Everything else on it comes from the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarWords {
    pub new_tab: Cow<'static, str>,
    pub top: Cow<'static, str>,
    pub left: Cow<'static, str>,
    pub right: Cow<'static, str>,
    pub bottom: Cow<'static, str>,
    pub drop: Cow<'static, str>,
    pub esc: Cow<'static, str>,
    pub cancel: Cow<'static, str>,
    pub new_short: Cow<'static, str>,
    pub new_hint: Cow<'static, str>,
    pub new_key: Cow<'static, str>,
    pub more: Cow<'static, str>,
    pub list: Cow<'static, str>,
    pub list_key: Cow<'static, str>,
    pub switch_hint: Cow<'static, str>,
    pub open_hint: Cow<'static, str>,
}

impl Default for BarWords {
    fn default() -> Self {
        Self {
            new_tab: "New conversation".into(),
            top: "Top".into(),
            left: "Left".into(),
            right: "Right".into(),
            bottom: "Bottom".into(),
            drop: "Let go to put it here".into(),
            esc: "esc".into(),
            cancel: "keeps it where it was".into(),
            new_short: "New".into(),
            new_hint: "".into(),
            new_key: "".into(),
            more: "{count} more".into(),
            list: "Conversations".into(),
            list_key: "".into(),
            switch_hint: "".into(),
            open_hint: "".into(),
        }
    }
}

impl BarWords {
    fn place(&self, place: WorkbarPlacement) -> &str {
        match place {
            WorkbarPlacement::Top => &self.top,
            WorkbarPlacement::Left => &self.left,
            WorkbarPlacement::Right => &self.right,
            WorkbarPlacement::Bottom | WorkbarPlacement::Off => &self.bottom,
        }
    }
}

/// Something on the bar a pointer can reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarTarget {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    /// The number of tabs that did not fit.
    MoreTabs,
    Fact(usize),
    /// Opens the bar, or closes it again.
    Chevron,
    /// The bar's inner edge: pull it to open, close or widen.
    Edge,
    /// Any part of the bar that is not one of the others: pick it up here.
    Grip,
}

/// A target and the cells it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarHitbox {
    pub target: BarTarget,
    pub area: Rect,
}

/// Where everything goes. Ask for it once a frame, then draw the screen in
/// [`content`](Self::content).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarLayout {
    /// Where the bar really is: a side needs [`Bar::SIDE_NEEDS`] columns and
    /// goes to the top without them.
    pub place: WorkbarPlacement,
    pub size: BarSize,
    /// Every cell of the bar.
    pub bar: Rect,
    /// One cell thick, along the bar's inner edge: where it is pulled. On top
    /// it is the row under the bar, which is where the surface of the water is.
    pub edge: Rect,
    /// Where the screen goes. A sheet opened from the bar may cover its edge
    /// too, and so does a [`Pier`](crate::Pier): see [`room`](Self::room).
    pub content: Rect,
    /// The row of tabs and facts; empty at a side.
    pub line: Rect,
    /// The logo, or the name where the terminal draws no pictures. Empty at
    /// the bottom, and where a strip is too narrow to spend room on it.
    pub brand: Rect,
    /// Room for the host to draw in, inside an open bar.
    pub body: Rect,
}

impl BarLayout {
    /// Everything that is not the bar, its edge included: where the water is, and
    /// what goes dim when something is opened over the screen.
    #[must_use]
    pub fn room(&self) -> Rect {
        match self.place {
            _ if self.edge.is_empty() => self.content,
            WorkbarPlacement::Top | WorkbarPlacement::Left => self.content.union(self.edge),
            _ => self.content,
        }
    }

    /// Where a pane this size goes: whatever is opened comes out of the bar.
    /// On top it is let down from it, at a side it slides out of it, and at
    /// the bottom it rises from it. `toward` places it along a bar that runs
    /// across the screen.
    #[must_use]
    pub fn sheet(&self, width: u16, height: u16, toward: Alignment) -> Rect {
        let room = self.room();
        let width = width.min(room.width);
        let height = height.min(room.height);
        let edge = 2.min((room.width - width) / 2);
        let x = match (self.place, self.size) {
            (_, BarSize::Closed) => room.x + (room.width - width) / 2,
            (WorkbarPlacement::Left, _) => room.x + 1.min(room.width - width),
            (WorkbarPlacement::Right, _) => room.right() - width,
            _ => match toward {
                Alignment::Left => room.x + edge,
                Alignment::Center => room.x + (room.width - width) / 2,
                Alignment::Right => room.right() - width - edge,
            },
        };
        let y = if self.place == WorkbarPlacement::Bottom {
            room.bottom() - height
        } else {
            room.y
        };
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// The light this layout calls for.
    #[must_use]
    pub const fn surface(&self) -> Surface {
        Surface::at(
            self.place,
            match self.place {
                WorkbarPlacement::Left | WorkbarPlacement::Right => self.bar.width,
                _ => self.bar.height,
            },
        )
    }

    pub(crate) const fn upright(&self) -> bool {
        matches!(self.place, WorkbarPlacement::Left | WorkbarPlacement::Right)
    }
}

/// The bar: one set of facts, tabs and dock icons, on whichever edge you put it.
#[derive(Clone, Debug)]
pub struct Bar<'a> {
    place: WorkbarPlacement,
    size: BarSize,
    side_width: u16,
    open_rows: u16,
    tabs: &'a [BarTab<'a>],
    selected: Option<usize>,
    facts: &'a [BarFact<'a>],
    open_fact: Option<usize>,
    show: LogoShow,
    keys: Option<&'a KeyHints>,
    about: Cow<'a, str>,
    hovered: Option<BarTarget>,
    words: Cow<'a, BarWords>,
    whale: Option<Picture<'a>>,
    compact: bool,
    strip_brand: bool,
    beyond: usize,
}

impl<'a> Bar<'a> {
    /// The name, said in words.
    const NAME: &'static str = "codewhale";
    /// The narrowest strip that spends room on the name.
    const NAME_NEEDS: u16 = 100;
    /// The narrowest frame a side bar is given. Below it, the bar is on top.
    pub const SIDE_NEEDS: u16 = 72;
    pub const SIDE_WIDTHS: std::ops::RangeInclusive<u16> = 26..=48;
    /// A column with names in it and nothing more.
    const NARROW: u16 = 28;
    /// Rows the screen keeps, however much the bar would like.
    const LEAST: u16 = 5;
    /// A tab needs its edges, padding and one cell of text.
    const TAB_MIN: u16 = 5;
    /// Space after the selected tab for a gap and the new-tab or overflow control.
    const TAB_CONTROLS: u16 = 5;

    #[must_use]
    pub fn new(tabs: &'a [BarTab<'a>], facts: &'a [BarFact<'a>]) -> Self {
        Self {
            place: WorkbarPlacement::Top,
            size: BarSize::Line,
            side_width: 32,
            open_rows: 5,
            tabs,
            selected: None,
            facts,
            open_fact: None,
            show: LogoShow::Letters,
            keys: None,
            about: Cow::Borrowed(""),
            hovered: None,
            words: Cow::Owned(BarWords::default()),
            whale: None,
            compact: false,
            strip_brand: true,
            beyond: 0,
        }
    }

    #[must_use]
    pub const fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    #[must_use]
    pub const fn strip_brand(mut self, show: bool) -> Self {
        self.strip_brand = show;
        self
    }

    #[must_use]
    pub const fn beyond(mut self, tabs: usize) -> Self {
        self.beyond = tabs;
        self
    }

    /// The logo as a picture, two cells by one: see
    /// [`PictureShelf::whale`](crate::PictureShelf::whale). Without it a wide
    /// strip says the name, because a row of dots does not look like a whale.
    #[must_use]
    pub const fn whale(mut self, whale: Picture<'a>) -> Self {
        self.whale = Some(whale);
        self
    }

    fn name_width(&self, frame: Rect) -> u16 {
        if !self.strip_brand {
            0
        } else if self.whale.is_some() && self.show == LogoShow::Pictures {
            2
        } else if frame.width >= Self::NAME_NEEDS + if self.compact { 40 } else { 0 } {
            Self::NAME.len() as u16
        } else {
            0
        }
    }

    /// Take the place, size, width and hover from a [`BarState`].
    #[must_use]
    pub const fn state(mut self, state: &BarState) -> Self {
        self.place = state.place;
        self.size = state.size;
        self.side_width = state.side_width;
        self.hovered = state.hovered;
        self
    }

    #[must_use]
    pub const fn place(mut self, place: WorkbarPlacement) -> Self {
        self.place = place;
        self
    }

    #[must_use]
    pub const fn size(mut self, size: BarSize) -> Self {
        self.size = size;
        self
    }

    #[must_use]
    pub const fn side_width(mut self, width: u16) -> Self {
        self.side_width = width;
        self
    }

    /// Rows of [`body`](BarLayout::body) you have something for in an open
    /// bar. A column keeps them free between its tabs and its facts.
    #[must_use]
    pub const fn open_rows(mut self, rows: u16) -> Self {
        self.open_rows = rows;
        self
    }

    #[must_use]
    pub const fn selected(mut self, tab: Option<usize>) -> Self {
        self.selected = tab;
        self
    }

    /// Which fact/dock tool is currently open in place.
    #[must_use]
    pub const fn open_fact(mut self, fact: Option<usize>) -> Self {
        self.open_fact = fact;
        self
    }

    /// How dock icons and logos render (pictures, dots, or letters).
    #[must_use]
    pub const fn show(mut self, show: LogoShow) -> Self {
        self.show = show;
        self
    }

    /// Show these keys in place of the facts: a page is open.
    #[must_use]
    pub const fn keys(mut self, keys: &'a KeyHints) -> Self {
        self.keys = Some(keys);
        self
    }

    /// One quiet line under the name at the head of a column: where this is.
    /// What it is doing belongs to the conversation, and is not said twice.
    #[must_use]
    pub fn about(mut self, line: impl Into<Cow<'a, str>>) -> Self {
        self.about = line.into();
        self
    }

    #[must_use]
    pub const fn hovered(mut self, target: Option<BarTarget>) -> Self {
        self.hovered = target;
        self
    }

    #[must_use]
    pub fn words(mut self, words: &'a BarWords) -> Self {
        self.words = Cow::Borrowed(words);
        self
    }

    /// Give the bar its edge of `frame` and say what is left.
    #[must_use]
    pub fn layout(&self, frame: Rect) -> BarLayout {
        let nothing = Rect {
            width: 0,
            height: 0,
            ..frame
        };
        let mut place = self.place;
        let sides = matches!(place, WorkbarPlacement::Left | WorkbarPlacement::Right);
        if sides && frame.width < Self::SIDE_NEEDS {
            place = WorkbarPlacement::Top;
        }
        let closed = self.size == BarSize::Closed || place == WorkbarPlacement::Off;
        // Below this the screen itself needs every row.
        if closed || frame.height < 8 || frame.width < 16 {
            return BarLayout {
                place,
                size: BarSize::Closed,
                bar: nothing,
                edge: nothing,
                content: frame,
                line: nothing,
                brand: nothing,
                body: nothing,
            };
        }
        match place {
            WorkbarPlacement::Left | WorkbarPlacement::Right => self.column(frame, place, nothing),
            _ => self.strip(frame, place, nothing),
        }
    }

    fn strip(&self, frame: Rect, place: WorkbarPlacement, nothing: Rect) -> BarLayout {
        let top = place == WorkbarPlacement::Top;
        let spare = frame.height.saturating_sub(2 + Self::LEAST);
        // A blank row above and below what an open bar holds.
        let open = if self.size == BarSize::Open {
            (self.open_rows + 2).min(frame.height / 2).min(spare)
        } else {
            0
        };
        let row = |y: u16, height: u16| Rect { y, height, ..frame };
        if top {
            let bar = row(frame.y, 1 + open);
            let edge = u16::from(!self.compact || open > 0);
            return BarLayout {
                place,
                size: self.size,
                bar,
                edge: if edge > 0 {
                    row(bar.bottom(), edge)
                } else {
                    nothing
                },
                content: row(bar.bottom() + edge, frame.height - bar.height - edge),
                line: row(frame.y, 1),
                brand: Rect {
                    x: frame.x + 2,
                    width: self.name_width(frame),
                    ..row(frame.y, 1)
                },
                body: inset(row(frame.y + 2, open.saturating_sub(2)), 4),
            };
        }
        let bar = row(frame.bottom() - 1 - open, 1 + open);
        BarLayout {
            place,
            size: self.size,
            bar,
            // One row of tabs has no edge to pull: the chevron opens it.
            edge: if open > 0 { row(bar.y, 1) } else { nothing },
            content: row(frame.y, frame.height - bar.height),
            line: row(frame.bottom() - 1, 1),
            brand: nothing,
            body: inset(row(bar.y + 1, open.saturating_sub(2)), 4),
        }
    }

    fn column(&self, frame: Rect, place: WorkbarPlacement, nothing: Rect) -> BarLayout {
        let left = place == WorkbarPlacement::Left;
        let base = if self.open_fact.is_some() {
            self.side_width.max(34)
        } else if self.size == BarSize::Line {
            Self::NARROW
        } else {
            self.side_width
        };
        let width = base
            .clamp(*Self::SIDE_WIDTHS.start(), *Self::SIDE_WIDTHS.end())
            .min(frame.width.saturating_sub(40));
        let bar = Rect {
            x: if left { frame.x } else { frame.right() - width },
            width,
            ..frame
        };
        // The edge is the content's first column at the left, and the bar's own
        // first column at the right.
        let edge = Rect {
            x: if left { bar.right() } else { bar.x },
            width: 1,
            ..frame
        };
        let content = if left {
            Rect {
                x: edge.right(),
                width: frame.width - width - 1,
                ..frame
            }
        } else {
            Rect {
                width: frame.width - width,
                ..frame
            }
        };
        let brand = Rect {
            x: bar.x + 3,
            y: frame.y + 1,
            width: width.saturating_sub(6),
            height: (1 + u16::from(!self.about.is_empty())).min(frame.height - 1),
        };
        let mut layout = BarLayout {
            place,
            size: self.size,
            bar,
            edge,
            content,
            line: nothing,
            brand,
            body: nothing,
        };
        if self.size == BarSize::Open {
            layout.body = self.between(&layout);
        }
        layout
    }

    /// What is free in a column between its tabs and its facts.
    fn between(&self, layout: &BarLayout) -> Rect {
        let plan = self.plan_column(layout);
        let from = [
            plan.more.map(|(_, area)| area),
            plan.tabs.last().map(|(_, area)| *area),
            plan.new_tab,
        ]
        .into_iter()
        .flatten()
        .next()
        .unwrap_or(layout.brand)
        .bottom()
            + 1;
        let to = plan
            .facts
            .first()
            .map_or(layout.bar.bottom(), |f| f.area.y)
            .saturating_sub(1);
        Rect {
            x: layout.bar.x + 3,
            y: from.min(to),
            width: layout.bar.width.saturating_sub(6),
            height: to.saturating_sub(from),
        }
    }

    fn has_dock_marks(&self) -> bool {
        self.facts.iter().any(BarFact::has_mark)
    }

    fn fact_visible(&self, i: usize) -> bool {
        let fact = &self.facts[i];
        let open = self.open_fact == Some(i);
        if fact.rare && fact.is_empty_value() && !open {
            return false;
        }
        fact.has_mark() || !fact.is_empty_value() || open
    }

    /// The facts that fit in `room` cells using three-stage shedding:
    /// 1. drop plain, non-strong text facts by lowest `keep`;
    /// 2. shed quiet readings, then shorten strong and open labels to retain controls;
    /// 3. drop remaining facts by lowest `keep` (keeping the open fact longest).
    fn fitted(&self, room: usize, compact_strip: bool) -> Vec<FittedFact> {
        let gap: usize = if compact_strip {
            1
        } else if self.has_dock_marks() {
            2
        } else {
            3
        };
        let mut items: Vec<_> = (0..self.facts.len())
            .filter(|&i| self.fact_visible(i))
            .map(|index| {
                let open = self.open_fact == Some(index);
                FittedFact {
                    index,
                    start: 0,
                    width: self.facts[index].strip_width(open),
                    compact: false,
                    open,
                }
            })
            .collect();
        let total_width = |items: &[FittedFact]| {
            items.iter().map(|item| item.width).sum::<usize>() + gap * items.len().saturating_sub(1)
        };

        while total_width(&items) > room {
            let least = items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    let fact = &self.facts[item.index];
                    !fact.has_mark() && !fact.strong && !item.open
                })
                .min_by_key(|(_, item)| self.facts[item.index].keep);
            let Some((at, _)) = least else { break };
            items.remove(at);
        }

        while total_width(&items) > room {
            let least = items
                .iter_mut()
                .filter(|item| {
                    let fact = &self.facts[item.index];
                    item.width > 2 && fact.has_mark() && !fact.strong && !item.open
                })
                .min_by_key(|item| self.facts[item.index].keep);
            let Some(item) = least else { break };
            item.compact = true;
            item.width = 2;
        }

        let mut excess = total_width(&items).saturating_sub(room);
        if excess > 0 && !compact_strip {
            let shrinkable = |item: &FittedFact| {
                let fact = &self.facts[item.index];
                if !item.open && !fact.strong {
                    return 0;
                }
                let mark = if fact.has_mark() { 3 } else { 0 };
                let fixed = if item.open {
                    let value = fact.value_width();
                    4 + value + usize::from(value > 0)
                } else {
                    0
                };
                item.width.saturating_sub(mark + fixed + 4)
            };
            if items.iter().map(shrinkable).sum::<usize>() >= excess {
                while excess > 0 {
                    let Some(item) = items
                        .iter_mut()
                        .filter(|item| shrinkable(item) > 0)
                        .min_by_key(|item| (item.open, self.facts[item.index].keep))
                    else {
                        break;
                    };
                    let cut = excess.min(shrinkable(item));
                    item.width -= cut;
                    excess -= cut;
                }
            }
        }

        if compact_strip {
            for item in &mut items {
                if self.facts[item.index].strong && room >= 7 {
                    item.width = item.width.min(room);
                }
            }
        }

        while total_width(&items) > room {
            let least = items.iter().enumerate().min_by_key(|(_, item)| {
                let fact = &self.facts[item.index];
                (item.open, fact.strong, fact.has_mark(), fact.keep)
            });
            let Some((at, _)) = least else { break };
            items.remove(at);
        }

        let mut x = 0;
        for item in &mut items {
            item.start = x;
            x += item.width + gap;
        }
        items
    }

    fn plan(&self, layout: &BarLayout, theme: Option<&Theme>) -> Plan {
        if layout.size == BarSize::Closed {
            return Plan::default();
        }
        if layout.upright() {
            self.plan_column(layout)
        } else {
            self.plan_strip(layout, theme)
        }
    }

    fn plan_strip(&self, layout: &BarLayout, theme: Option<&Theme>) -> Plan {
        let line = layout.line;
        let at = |x: u16, width: u16| Rect {
            x,
            width: width.min(line.right().saturating_sub(x)),
            ..line
        };
        let mut plan = Plan::default();
        let compact_strip = line.width < 80 && self.open_fact.is_none() && self.keys.is_none();
        let overflow = if compact_strip {
            self.overflow_width()
        } else {
            0
        };
        let start = if layout.place == WorkbarPlacement::Top && layout.brand.width > 0 {
            layout.brand.right() + 2
        } else {
            line.x + 3u16.saturating_sub(overflow)
        };
        let tab_gap = if compact_strip { 1 } else { 2 };
        let mut end = line.right().saturating_sub(1);
        if self.keys.is_some() {
            let width = self
                .keys
                .zip(theme)
                .and_then(|(keys, theme)| {
                    let room = line.width.saturating_sub(48);
                    keys.lines(room, theme).first().map(|l| l.width() as u16)
                })
                .unwrap_or(0);
            end = end.saturating_sub(width + 1);
            plan.keys = Some(at(end, width));
        } else {
            let chevron = at(line.right().saturating_sub(4), 3);
            plan.chevron = Some(chevron);
            end = chevron.x.saturating_sub(1);
            if self.compact && !self.tabs.is_empty() {
                let mut plan = self.plan_compact(line, start, end);
                plan.chevron = Some(chevron);
                return plan;
            }
            // Leave a usable tab and its controls, then give any unused
            // space back to the tab labels once the facts have been fitted.
            let mut room = end.saturating_sub(start);
            if !self.tabs.is_empty() {
                room = room.saturating_sub(Self::TAB_MIN + Self::TAB_CONTROLS + tab_gap + overflow);
            }
            let facts = self.fitted(usize::from(room), compact_strip);
            let wide = facts.last().map_or(0, |f| f.start + f.width);
            end -= wide as u16;
            for item in facts {
                plan.facts.push(PlannedFact {
                    index: item.index,
                    area: at(end + item.start as u16, item.width as u16),
                    compact: item.compact,
                    open: item.open,
                    bare: false,
                    long: None,
                });
            }
        }
        self.plan_tabs(&mut plan, start, end.saturating_sub(tab_gap), at);
        plan
    }

    fn overflow_width(&self) -> u16 {
        let hidden = self
            .tabs
            .len()
            .saturating_sub(1)
            .saturating_add(self.hidden_tabs());
        if self.selected.is_some_and(|i| i < self.tabs.len()) && hidden > 0 {
            hidden.ilog10() as u16 + 2
        } else {
            0
        }
    }

    /// The open tab keeps its name longest; the others share what is left.
    fn plan_tabs(&self, plan: &mut Plan, start: u16, end: u16, at: impl Fn(u16, u16) -> Rect) {
        let room = end.saturating_sub(start);
        if room < Self::TAB_MIN + Self::TAB_CONTROLS || self.tabs.is_empty() {
            return;
        }
        let full = |tab: &BarTab<'_>| {
            let mark = if tab.state.is_some() { 6 } else { 4 };
            let close = if tab.page { 2 } else { 0 };
            text::width(&text::display_safe(&tab.label)) as u16 + mark + close
        };
        let mut left = room - Self::TAB_CONTROLS;
        let current = self.selected.filter(|i| *i < self.tabs.len());
        if left < Self::TAB_MIN + 17 {
            left = left
                .saturating_sub(self.overflow_width())
                .max(Self::TAB_MIN);
        }
        let mine = current.map_or(0, |i| {
            full(&self.tabs[i]).min(left.saturating_sub(4).clamp(18.min(left), 40))
        });
        left = left.saturating_sub(mine);
        let others: Vec<usize> = (0..self.tabs.len())
            .filter(|i| Some(*i) != current)
            .collect();
        let fit = usize::from(left / 17).min(others.len());
        let each = if fit > 0 {
            (left / fit as u16).min(28)
        } else {
            0
        };
        let mut x = start;
        for (i, tab) in self.tabs.iter().enumerate() {
            let width = if Some(i) == current {
                mine
            } else if others.iter().position(|o| *o == i).is_some_and(|n| n < fit) {
                full(tab).min(each - 1)
            } else {
                continue;
            };
            plan.tabs.push((i, at(x, width)));
            x += width + 1;
        }
        let hidden = (others.len() - fit).saturating_add(self.hidden_tabs());
        if hidden > 0 {
            let label = format!("+{hidden}");
            let width = label.len() as u16;
            if x + width < end {
                plan.more = Some((hidden, at(x, width)));
                x += width + 1;
            }
        }
        if x + 2 < end {
            plan.new_tab = Some(at(x, 3));
        }
    }

    fn plan_column(&self, layout: &BarLayout) -> Plan {
        let bar = layout.bar;
        let x = bar.x + 3;
        let width = bar.width.saturating_sub(6);
        let row = |y: u16| Rect::new(x, y, width, 1);
        let mut plan = Plan::default();
        let mut y = layout.brand.bottom() + 1;
        // One row to a fact, the most useful lowest, nearest the hands.
        let room = usize::from(bar.bottom().saturating_sub(y + 6));
        let mut shown: Vec<usize> = (0..self.facts.len())
            .filter(|&i| self.fact_visible(i))
            .collect();
        while shown.len() > room {
            let least = shown
                .iter()
                .enumerate()
                .min_by_key(|(_, i)| (self.open_fact == Some(**i), self.facts[**i].keep))
                .map(|(at, _)| at);
            if let Some(least) = least {
                shown.remove(least);
            }
        }
        let first = bar.bottom().saturating_sub(1 + shown.len() as u16);
        for (n, i) in shown.into_iter().enumerate() {
            plan.facts.push(PlannedFact {
                index: i,
                area: row(first + n as u16),
                compact: false,
                open: self.open_fact == Some(i),
                bare: false,
                long: None,
            });
        }
        let foot = first;
        if y + 2 < foot {
            plan.new_tab = Some(row(y));
            y += 2;
        }
        // Keep the host's rows free, once there are three tabs to choose from.
        let kept = if layout.size == BarSize::Line || self.open_rows == 0 {
            0
        } else {
            self.open_rows + 1
        };
        let end = foot.saturating_sub(kept).max((y + 4).min(foot));
        for i in 0..self.tabs.len() {
            let last = i + 1 == self.tabs.len();
            if y + 1 >= end && !(last && self.hidden_tabs() == 0 && y < end) {
                plan.more = Some((
                    (self.tabs.len() - i).saturating_add(self.hidden_tabs()),
                    row(y.min(foot.saturating_sub(1))),
                ));
                break;
            }
            plan.tabs.push((i, row(y)));
            y += 1;
        }
        if plan.more.is_none() && self.hidden_tabs() > 0 && y < end {
            plan.more = Some((self.hidden_tabs(), row(y)));
        }
        plan
    }

    /// What a pointer can reach, nearest first. The last is the bar itself.
    #[must_use]
    pub fn hitboxes(&self, frame: Rect, theme: &Theme) -> Vec<BarHitbox> {
        let layout = self.layout(frame);
        let plan = self.plan(&layout, Some(theme));
        let mut out = Vec::new();
        let mut hit = |target, area: Rect| {
            if !area.is_empty() {
                out.push(BarHitbox { target, area });
            }
        };
        if layout.size == BarSize::Closed {
            hit(BarTarget::Chevron, closed_mark(self.place, frame));
            return out;
        }
        for (i, area) in &plan.tabs {
            if self.tabs[*i].page && area.width > 8 {
                let close = Rect {
                    x: area.right() - 4,
                    width: 3,
                    ..*area
                };
                hit(BarTarget::CloseTab(*i), close);
            }
            hit(BarTarget::Tab(*i), *area);
        }
        for planned in &plan.facts {
            hit(BarTarget::Fact(planned.index), planned.area);
        }
        if let Some((_, area)) = plan.more {
            hit(BarTarget::MoreTabs, area);
        }
        if let Some(area) = plan.new_tab {
            hit(BarTarget::NewTab, area);
        }
        if let Some(area) = plan.chevron {
            hit(BarTarget::Chevron, area);
        }
        hit(BarTarget::Edge, layout.edge);
        hit(BarTarget::Grip, layout.bar);
        out
    }

    /// What is under the pointer, if any of the bar is.
    #[must_use]
    pub fn target_at(&self, frame: Rect, at: Position, theme: &Theme) -> Option<BarTarget> {
        self.hitboxes(frame, theme)
            .into_iter()
            .find(|hit| hit.area.contains(at))
            .map(|hit| hit.target)
    }

    /// The light this bar calls for: on the first tab, other than the open
    /// one, that needs the person. Add it to the frame's
    /// [`LightField`](crate::LightField).
    #[must_use]
    pub fn light(&self, frame: Rect, theme: &Theme) -> Option<Light> {
        let layout = self.layout(frame);
        let plan = self.plan(&layout, Some(theme));
        let (_, area) = plan
            .tabs
            .iter()
            .find(|(i, _)| Some(*i) != self.selected && self.tabs[*i].needs_you())?;
        Some(if layout.upright() {
            Light::row(beside(*area))
        } else {
            Light {
                fall: LightFall::Even,
                ..Light::row(*area)
            }
        })
    }

    /// Where the bar's own plane does not show, a line says where it ends.
    fn paint_edge(&self, layout: &BarLayout, buf: &mut Buffer, theme: &Theme) {
        let edge = layout.edge.intersection(buf.area);
        if theme.plane_shows(Plane::Bar) {
            return;
        }
        let glyph = match (layout.upright(), theme.ascii()) {
            (true, false) => "│",
            (true, true) => "|",
            (false, false) => "─",
            (false, true) => "-",
        };
        for at in edge.positions() {
            buf[at].set_symbol(glyph).set_style(theme.fg(Role::Border));
        }
    }

    fn hot(&self, target: BarTarget) -> bool {
        self.hovered == Some(target)
    }

    fn paint_closed(&self, frame: Rect, buf: &mut Buffer, theme: &Theme) {
        let mark = closed_mark(self.place, frame).intersection(buf.area);
        if mark.is_empty() {
            return;
        }
        let glyph = match self.place {
            WorkbarPlacement::Left => "›",
            WorkbarPlacement::Right => "‹",
            WorkbarPlacement::Bottom => "▴",
            _ => "▾",
        };
        let waiting = self
            .tabs
            .iter()
            .enumerate()
            .any(|(i, tab)| Some(i) != self.selected && tab.needs_you());
        let left = self.place == WorkbarPlacement::Left;
        let (at, alert) = if mark.width == 1 {
            (mark.x, None)
        } else if left {
            (mark.x + 1, (mark.width >= 4).then_some(mark.x + 3))
        } else {
            (
                mark.right() - 2,
                (mark.width >= 4).then_some(mark.right() - 4),
            )
        };
        let role = if self.hot(BarTarget::Chevron) {
            Role::Accent
        } else {
            Role::Muted
        };
        buf.set_string(
            at,
            mark.y,
            glyphs::pick(glyph, theme.ascii()),
            theme.fg(role),
        );
        if waiting
            && let Some(alert) = alert
            && mark.contains((alert, mark.y).into())
        {
            let ink = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
            buf.set_string(
                alert,
                mark.y,
                glyphs::pick(glyphs::ATTENTION, theme.ascii()),
                ink,
            );
        }
    }

    fn paint_strip(&self, layout: &BarLayout, plan: &Plan, buf: &mut Buffer, theme: &Theme) {
        let line = layout.line;
        let top = layout.place == WorkbarPlacement::Top;
        if top {
            self.paint_name(layout.brand, buf, theme);
        }
        if let (Some(keys), Some(area)) = (self.keys, plan.keys)
            && let Some(row) = keys.lines(area.width.max(1), theme).into_iter().next()
        {
            row.render(area, buf);
        }
        for planned in &plan.facts {
            self.paint_strip_fact(planned, buf, theme);
        }
        if let Some(area) = plan.chevron {
            let open = layout.size == BarSize::Open;
            let glyph = if open == top { "▴" } else { "▾" };
            let role = if self.hot(BarTarget::Chevron) {
                Role::Accent
            } else {
                Role::Muted
            };
            buf.set_string(
                area.x + 1,
                line.y,
                glyphs::pick(glyph, theme.ascii()),
                theme.fg(role),
            );
        }
        for (i, area) in &plan.tabs {
            self.paint_tab(*i, *area, top, buf, theme);
        }
        if let Some((n, area)) = plan.more {
            let label = plan.more_label.clone().unwrap_or_else(|| format!("+{n}"));
            buf.set_string(area.x, area.y, label, theme.fg(Role::Muted));
            self.touch(BarTarget::MoreTabs, area, buf, theme);
        }
        if let Some(area) = plan.new_tab {
            let ink = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
            buf.set_string(area.x + 1, area.y, "+", ink);
            if area.width > 4 {
                let word = text::display_safe(&self.words.new_short);
                let word = text::truncate(&word, usize::from(area.width) - 4, theme.ascii());
                buf.set_string(area.x + 3, area.y, word, theme.fg(Role::Foreground));
            }
            self.touch(BarTarget::NewTab, area, buf, theme);
        }
    }

    /// The logo and the name on one line, and where this is under them.
    fn paint_heading(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let mut x = area.x;
        if self.show == LogoShow::Pictures
            && let Some(whale) = &self.whale
            && area.width > 3
            && whale.place(Rect::new(x, area.y, 2, 1), buf)
        {
            x += 3;
        }
        let room = usize::from(area.right() - x);
        let bold = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
        buf.set_stringn(x, area.y, Self::NAME, room, bold);
        if area.height > 1 {
            let about = text::display_safe(&self.about);
            let about = text::truncate(&about, room, theme.ascii());
            buf.set_string(x, area.y + 1, about, theme.fg(Role::Muted));
        }
    }

    fn paint_name(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        if self.show == LogoShow::Pictures
            && let Some(whale) = &self.whale
            && whale.place(area, buf)
        {
            return;
        }
        let ink = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
        buf.set_stringn(area.x, area.y, Self::NAME, usize::from(area.width), ink);
    }

    /// The open tab is cut out of the bar, so it belongs to the page beside
    /// it. At the bottom the page is not beside it, and it is a lit pane.
    fn paint_tab(&self, i: usize, area: Rect, top: bool, buf: &mut Buffer, theme: &Theme) {
        if area.width < Self::TAB_MIN {
            return;
        }
        let tab = &self.tabs[i];
        let current = self.selected == Some(i);
        let mut x = area.x + 1;
        let mut room = area.width - 2;
        if current {
            let ground = if top {
                theme.bg(Role::Background)
            } else {
                theme.plane(Plane::Picked)
            };
            let edge = if top {
                theme.page_ink()
            } else {
                theme.plane_ink(Plane::Picked)
            };
            let middle = Rect {
                x,
                width: room,
                ..area
            };
            buf.set_style(middle, ground);
            if ground.bg.is_some() && !theme.ascii() {
                buf[(area.x, area.y)].set_symbol("▐").set_style(edge);
                buf[(area.right() - 1, area.y)]
                    .set_symbol("▌")
                    .set_style(edge);
            } else {
                // No ground to cut: brackets say which tab is open.
                let ink = theme.fg(Role::Accent);
                buf.set_string(area.x, area.y, "[", ink);
                buf.set_string(area.right() - 1, area.y, "]", ink);
            }
            x += 1;
            room -= 2;
        }
        if let Some(mark) = tab.mark(theme) {
            buf.set_span(x, area.y, &mark, 1);
            x += 2;
            room = room.saturating_sub(2);
        }
        if tab.page && area.width > 8 {
            let role = if self.hot(BarTarget::CloseTab(i)) {
                Role::Accent
            } else {
                Role::Hint
            };
            buf.set_string(
                area.right() - 3,
                area.y,
                glyphs::pick(glyphs::FAILED, theme.ascii()),
                theme.fg(role),
            );
            room = room.saturating_sub(2);
        }
        let label = text::display_safe(&tab.label);
        let label = text::truncate(&label, usize::from(room), theme.ascii());
        let ink = if current || tab.needs_you() {
            theme.fg(Role::Foreground).add_modifier(Modifier::BOLD)
        } else {
            theme.fg(Role::Muted)
        };
        buf.set_string(x, area.y, label, ink);
        if !current {
            self.touch(BarTarget::Tab(i), area, buf, theme);
        }
    }

    fn paint_column(&self, layout: &BarLayout, plan: &Plan, buf: &mut Buffer, theme: &Theme) {
        self.paint_heading(layout.brand, buf, theme);
        if let Some(area) = plan.new_tab
            && area.width >= 2
        {
            let word = text::display_safe(&self.words.new_tab);
            Line::from(vec![
                Span::styled(
                    "+ ",
                    theme.fg(Role::Foreground).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    text::truncate(&word, usize::from(area.width) - 2, theme.ascii()).into_owned(),
                    theme.fg(Role::Foreground),
                ),
            ])
            .render(area, buf);
            self.touch(BarTarget::NewTab, area, buf, theme);
        }
        for (i, area) in &plan.tabs {
            let tab = &self.tabs[*i];
            let current = self.selected == Some(*i);
            let wide = beside(*area).intersection(layout.bar);
            if current {
                super::Beam::new().paint(wide, buf, theme);
            }
            let mark = tab.mark(theme).unwrap_or_else(|| {
                Span::styled(
                    glyphs::pick(glyphs::NEUTRAL, theme.ascii()),
                    theme.fg(Role::Muted),
                )
            });
            buf.set_span(area.x, area.y, &mark, 1);
            let when = text::display_safe(&tab.when);
            let taken = if when.is_empty() {
                0
            } else {
                text::width(&when) + 1
            };
            let room = usize::from(area.width).saturating_sub(2 + taken);
            let label = text::display_safe(&tab.label);
            let ink = theme.fg(Role::Foreground);
            buf.set_string(
                area.x + 2,
                area.y,
                text::truncate(&label, room, theme.ascii()),
                if current || tab.needs_you() {
                    ink.add_modifier(Modifier::BOLD)
                } else {
                    ink
                },
            );
            if taken > 0 {
                let x = area.right() - (taken - 1) as u16;
                buf.set_string(x, area.y, &when, theme.fg(Role::Muted));
            }
            if !current {
                self.touch(BarTarget::Tab(*i), wide, buf, theme);
            }
        }
        if let Some((n, area)) = plan.more {
            let label = text::truncate(
                &self.more_words(n),
                usize::from(area.width).saturating_sub(2),
                theme.ascii(),
            )
            .into_owned();
            buf.set_string(area.x + 2, area.y, label, theme.fg(Role::Muted));
            self.touch(BarTarget::MoreTabs, area, buf, theme);
        }
        for planned in &plan.facts {
            let i = planned.index;
            let area = planned.area;
            let fact = &self.facts[i];
            let wide = beside(area).intersection(layout.bar);
            if planned.open {
                super::Beam::new().paint(wide, buf, theme);
            }
            let marked = if fact.has_mark() { 3 } else { 0 };
            let value = fact.short(usize::from(area.width).saturating_sub(marked), theme);
            let taken = if value.width() > 0 {
                value.width() + 2
            } else {
                0
            };
            let mut x = area.x;
            let mut left_room = usize::from(area.width).saturating_sub(taken);
            if fact.has_mark() && area.width >= 2 {
                self.paint_fact_mark(fact, planned.open, Rect::new(x, area.y, 2, 1), buf, theme);
                x = x.saturating_add(3);
                left_room = left_room.saturating_sub(3);
            }
            let name = text::display_safe(&fact.name);
            let name_ink = if planned.open {
                theme.fg(Role::Foreground).add_modifier(Modifier::BOLD)
            } else {
                theme.fg(Role::Muted)
            };
            if x < area.right() && left_room > 0 {
                buf.set_string(
                    x,
                    area.y,
                    text::truncate(&name, left_room, theme.ascii()),
                    name_ink,
                );
            }
            if value.width() > 0 {
                value.right_aligned().render(area, buf);
            }
            if !planned.open {
                self.touch(BarTarget::Fact(i), wide, buf, theme);
            }
        }
    }

    fn paint_fact_mark(
        &self,
        fact: &BarFact<'_>,
        open: bool,
        area: Rect,
        buf: &mut Buffer,
        theme: &Theme,
    ) {
        if let Some(icon) = &fact.icon {
            let quiet = icon.is_quiet() || (fact.is_empty_value() && !open);
            let mut icon = icon.clone().quiet(quiet).show(self.show);
            let role = fact.parts.first().map(|(_, role)| *role);
            if let Some(role @ (Role::Attention | Role::Danger)) = role {
                icon = icon.role(role);
            }
            icon.paint(area, buf, theme);
        } else if let Some(logo) = &fact.logo {
            logo.show(self.show).paint(area, buf, theme);
        }
    }

    fn paint_strip_fact(&self, planned: &PlannedFact, buf: &mut Buffer, theme: &Theme) {
        let i = planned.index;
        let area = planned.area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let fact = &self.facts[i];
        if planned.open && area.width >= 4 {
            let ground = theme.plane(Plane::Picked);
            let edge = theme.plane_ink(Plane::Picked);
            let middle = Rect {
                x: area.x + 1,
                width: area.width - 2,
                ..area
            };
            buf.set_style(middle, ground);
            if ground.bg.is_some() && !theme.ascii() {
                buf[(area.x, area.y)].set_symbol("▐").set_style(edge);
                buf[(area.right() - 1, area.y)]
                    .set_symbol("▌")
                    .set_style(edge);
            } else {
                let ink = theme.fg(Role::Accent);
                buf.set_string(area.x, area.y, "[", ink);
                buf.set_string(area.right() - 1, area.y, "]", ink);
            }
            let mut x = area.x + 2;
            let limit = area.right().saturating_sub(2);
            if fact.has_mark() && x + 2 <= limit {
                self.paint_fact_mark(fact, true, Rect::new(x, area.y, 2, 1), buf, theme);
                x = x.saturating_add(3);
            }
            if x < limit {
                let name = text::display_safe(&fact.name);
                let value = fact.value_width();
                let room = usize::from(limit - x).saturating_sub(value + usize::from(value > 0));
                let shown = text::truncate(&name, room, theme.ascii());
                let bold = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
                buf.set_string(x, area.y, &shown, bold);
                x = x.saturating_add(text::width(&shown) as u16 + 1);
            }
            if x < limit && !fact.is_empty_value() {
                let rest = Rect::new(x, area.y, limit - x, 1);
                Line::from(fact.spans(theme)).render(rest, buf);
            }
            return;
        }

        let mut x = area.x;
        if fact.has_mark() && !planned.bare {
            let w = 2.min(area.width);
            self.paint_fact_mark(fact, false, Rect::new(x, area.y, w, 1), buf, theme);
            x = x.saturating_add(w + 1);
        }
        let long = planned.long.and_then(|form| fact.longer.get(form));
        if !planned.compact && x < area.right() && (long.is_some() || !fact.is_empty_value()) {
            let rest = Rect::new(x, area.y, area.right() - x, 1);
            let room = usize::from(rest.width);
            match long {
                Some(long) => {
                    let role = fact.parts.first().map_or(Role::Muted, |part| part.1);
                    let words = text::display_safe(long).into_owned();
                    BarFact::cut(Line::from(Span::styled(words, theme.fg(role))), room, theme)
                }
                None => fact.short(room, theme),
            }
            .render(rest, buf);
        }
        self.touch(BarTarget::Fact(i), area, buf, theme);
    }

    /// Hover tooltip for the hovered dock fact, tab or tab control, anchored
    /// inside `frame`.
    ///
    /// Returns `None` when none is hovered, when that fact is already open,
    /// or when it carries neither an icon/logo nor tooltip text.
    #[must_use]
    pub fn tooltip(&self, frame: Rect, theme: &Theme) -> Option<(Rect, BarTooltip<'a>)> {
        let layout = self.layout(frame);
        let plan = self.plan(&layout, Some(theme));
        let (anchor, tip) = match self.hovered? {
            BarTarget::Fact(i) => self.fact_tip(i, &plan, frame)?,
            target => self.control_tip(target, &plan, frame)?,
        };
        let title_w = text::width(&text::display_safe(&tip.name))
            + if tip.shortcut.is_empty() {
                0
            } else {
                2 + text::width(&text::display_safe(&tip.shortcut))
            };
        let body_w = text::width(&text::display_safe(&tip.summary));
        let width = (title_w.max(body_w) + 6).clamp(18, 48) as u16;
        let width = width.min(frame.width);
        let height = if tip.summary.is_empty() { 3 } else { 4 }.min(frame.height);
        if width < 6 || height < 3 {
            return None;
        }
        let (x, y) = match layout.place {
            WorkbarPlacement::Top => {
                let x = anchor
                    .x
                    .min(frame.right().saturating_sub(width))
                    .max(frame.x);
                let y = layout
                    .room()
                    .y
                    .max(layout.edge.bottom())
                    .min(frame.bottom().saturating_sub(height));
                (x, y)
            }
            WorkbarPlacement::Bottom => {
                let x = anchor
                    .x
                    .min(frame.right().saturating_sub(width))
                    .max(frame.x);
                let y = layout.bar.y.saturating_sub(height).max(frame.y);
                (x, y)
            }
            WorkbarPlacement::Left => {
                let x = layout.edge.right().min(frame.right().saturating_sub(width));
                let y = anchor
                    .y
                    .saturating_sub(1)
                    .min(frame.bottom().saturating_sub(height))
                    .max(frame.y);
                (x, y)
            }
            WorkbarPlacement::Right => {
                let x = layout.bar.x.saturating_sub(width).max(frame.x);
                let y = anchor
                    .y
                    .saturating_sub(1)
                    .min(frame.bottom().saturating_sub(height))
                    .max(frame.y);
                (x, y)
            }
            WorkbarPlacement::Off => return None,
        };
        Some((Rect::new(x, y, width, height), tip))
    }

    fn fact_tip(&self, i: usize, plan: &Plan, bounds: Rect) -> Option<(Rect, BarTooltip<'a>)> {
        if self.open_fact == Some(i) {
            return None;
        }
        let fact = self.facts.get(i)?;
        if !fact.has_mark() && fact.summary.is_empty() && fact.shortcut.is_empty() {
            return None;
        }
        let planned = plan.facts.iter().find(|f| f.index == i)?;
        let summary = if !fact.summary.is_empty() {
            fact.summary.clone()
        } else {
            let joined: String = fact
                .parts
                .iter()
                .map(|(v, _)| v.as_ref())
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            Cow::Owned(joined)
        };
        let tip = BarTooltip {
            name: fact.name.clone(),
            shortcut: fact.shortcut.clone(),
            summary,
            bounds,
        };
        Some((planned.area, tip))
    }

    /// A name that leads somewhere shows it when the pointer is on it.
    fn touch(&self, target: BarTarget, area: Rect, buf: &mut Buffer, theme: &Theme) {
        if self.hot(target) {
            super::paint_link(area, buf, theme);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FittedFact {
    index: usize,
    start: usize,
    width: usize,
    compact: bool,
    open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlannedFact {
    index: usize,
    area: Rect,
    compact: bool,
    open: bool,
    bare: bool,
    long: Option<usize>,
}

/// Where everything on the bar goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Plan {
    tabs: Vec<(usize, Rect)>,
    facts: Vec<PlannedFact>,
    more: Option<(usize, Rect)>,
    more_label: Option<String>,
    new_tab: Option<Rect>,
    chevron: Option<Rect>,
    keys: Option<Rect>,
}

/// A hover tooltip anchored to a dock icon on the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarTooltip<'a> {
    pub name: Cow<'a, str>,
    pub shortcut: Cow<'a, str>,
    pub summary: Cow<'a, str>,
    bounds: Rect,
}

impl Paint for BarTooltip<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.width < 6 || area.height < 3 {
            return;
        }
        let bounds = self.bounds.intersection(buf.area);
        let glass = if bounds.is_empty() {
            super::Glass::opened()
        } else {
            super::Glass::opened().bounds(bounds)
        };
        glass.draw(area, buf, theme);
        let inner = Rect::new(
            area.x + 2,
            area.y + 1,
            area.width.saturating_sub(4),
            area.height.saturating_sub(2),
        );
        if inner.is_empty() {
            return;
        }
        let name = text::display_safe(&self.name);
        let key = text::display_safe(&self.shortcut);
        let key_w = text::width(&key);
        let name_room =
            usize::from(inner.width).saturating_sub(if key_w > 0 { key_w + 1 } else { 0 });
        buf.set_string(
            inner.x,
            inner.y,
            text::truncate(&name, name_room, theme.ascii()),
            theme.fg(Role::Foreground).add_modifier(Modifier::BOLD),
        );
        if key_w > 0 && inner.width as usize >= key_w {
            buf.set_string(
                inner.right() - key_w as u16,
                inner.y,
                &key,
                theme.fg(Role::Hint),
            );
        }
        if inner.height >= 2 && !self.summary.is_empty() {
            let summary = text::display_safe(&self.summary);
            buf.set_string(
                inner.x,
                inner.y + 1,
                text::truncate(&summary, usize::from(inner.width), theme.ascii()),
                theme.fg(Role::Muted),
            );
        }
    }
}

/// `area` and one cell on either side of it.
fn beside(area: Rect) -> Rect {
    Rect {
        x: area.x.saturating_sub(1),
        width: area.width + 2,
        ..area
    }
}

fn inset(area: Rect, side: u16) -> Rect {
    let side = side.min(area.width / 2);
    Rect {
        x: area.x + side,
        width: area.width - side * 2,
        ..area
    }
}

fn closed_mark(place: WorkbarPlacement, frame: Rect) -> Rect {
    let width = 5.min(frame.width);
    Rect {
        x: if place == WorkbarPlacement::Left {
            frame.x
        } else {
            frame.right() - width
        },
        y: if place == WorkbarPlacement::Bottom {
            frame.bottom().saturating_sub(1)
        } else {
            frame.y
        },
        width,
        height: 1.min(frame.height),
    }
}

impl Paint for Bar<'_> {
    /// Paint the bar on its edge of the frame. Draw the screen in
    /// [`Bar::layout`]'s content; order does not matter, except that a sheet
    /// which covers the bar's edge goes last.
    fn paint(&self, frame: Rect, buf: &mut Buffer, theme: &Theme) {
        let frame = frame.intersection(buf.area);
        let layout = self.layout(frame);
        if layout.size == BarSize::Closed {
            self.paint_closed(frame, buf, theme);
            return;
        }
        let plan = self.plan(&layout, Some(theme));
        buf.set_style(
            layout.bar,
            theme.fg(Role::Foreground).patch(theme.plane(Plane::Bar)),
        );
        if layout.upright() {
            self.paint_column(&layout, &plan, buf, theme);
        } else {
            self.paint_strip(&layout, &plan, buf, theme);
        }
        self.paint_edge(&layout, buf, theme);
    }

    fn height(&self, width: u16, _theme: &Theme) -> u16 {
        let layout = self.layout(Rect::new(0, 0, width, 60));
        if layout.upright() {
            60
        } else {
            layout.bar.height
        }
    }
}

/// What happened when a person touched the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarOutcome {
    /// Not the bar's business.
    Ignored,
    /// Something changed that only needs a repaint.
    Changed,
    /// A button was pressed: the host decides what it does.
    Pressed(BarTarget),
    /// It landed on a new edge. Save it.
    Moved(WorkbarPlacement),
    /// It was opened, closed or widened. Save it.
    Resized,
    /// Put back where it was.
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    /// Pressed, but not yet dragged far enough to mean it.
    Pressed(BarTarget, Position),
    Carrying(Option<Position>, WorkbarPlacement),
    Pulling,
}

/// Where the bar is, how big, and whether it is being carried.
///
/// `place`, `size` and `side_width` are the person's choices: save them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarState {
    pub place: WorkbarPlacement,
    pub size: BarSize,
    pub side_width: u16,
    pub hovered: Option<BarTarget>,
    hold: Option<Hold>,
}

impl Default for BarState {
    fn default() -> Self {
        Self {
            place: WorkbarPlacement::Top,
            size: BarSize::Line,
            side_width: 32,
            hovered: None,
            hold: None,
        }
    }
}

impl BarState {
    /// How far a press moves before it is a drag and not a click.
    pub const THRESHOLD: u16 = 2;

    #[must_use]
    pub fn new(place: WorkbarPlacement, size: BarSize) -> Self {
        Self {
            place,
            size,
            ..Self::default()
        }
    }

    /// The edge it would land on now, and where the pointer is, while it is
    /// being carried. Paint a [`BarPreview`] from it.
    #[must_use]
    pub const fn carrying(&self) -> Option<(WorkbarPlacement, Option<Position>)> {
        match self.hold {
            Some(Hold::Carrying(pointer, to)) => Some((to, pointer)),
            _ => None,
        }
    }

    /// Step through closed, one line and open: the one key for the bar.
    pub fn step(&mut self) -> BarOutcome {
        self.size = self.size.next();
        BarOutcome::Resized
    }

    /// Pick the bar up from the keyboard. The arrow keys choose an edge, Enter
    /// puts it down and Esc puts it back ([`BarState::handle_key`]).
    pub fn pick_up(&mut self) -> BarOutcome {
        self.hold = Some(Hold::Carrying(None, self.place));
        BarOutcome::Changed
    }

    /// The pointer moved with nothing pressed.
    pub fn hover(&mut self, bar: &Bar<'_>, frame: Rect, at: Position, theme: &Theme) -> BarOutcome {
        let now = bar.target_at(frame, at, theme);
        if now == self.hovered {
            return BarOutcome::Ignored;
        }
        self.hovered = now;
        BarOutcome::Changed
    }

    pub fn press(&mut self, bar: &Bar<'_>, frame: Rect, at: Position, theme: &Theme) -> BarOutcome {
        let Some(target) = bar.target_at(frame, at, theme) else {
            return BarOutcome::Ignored;
        };
        self.hold = Some(Hold::Pressed(target, at));
        BarOutcome::Changed
    }

    /// The pointer moved with the button held.
    pub fn drag(&mut self, frame: Rect, at: Position) -> BarOutcome {
        match self.hold {
            None => BarOutcome::Ignored,
            Some(Hold::Pressed(target, from)) => {
                // A row is about twice as tall as a column is wide.
                let far = at.x.abs_diff(from.x).max(at.y.abs_diff(from.y) * 2);
                if far < Self::THRESHOLD {
                    return BarOutcome::Ignored;
                }
                self.hovered = None;
                match target {
                    BarTarget::Grip => {
                        self.hold = Some(Hold::Carrying(Some(at), nearest_edge(frame, at)));
                        BarOutcome::Changed
                    }
                    BarTarget::Edge => {
                        self.hold = Some(Hold::Pulling);
                        self.pull(frame, at)
                    }
                    // Sliding off a button takes the press back.
                    _ => {
                        self.hold = None;
                        BarOutcome::Changed
                    }
                }
            }
            Some(Hold::Carrying(..)) => {
                let now = Hold::Carrying(Some(at), nearest_edge(frame, at));
                self.change(now)
            }
            Some(Hold::Pulling) => self.pull(frame, at),
        }
    }

    fn change(&mut self, now: Hold) -> BarOutcome {
        if self.hold == Some(now) {
            return BarOutcome::Ignored;
        }
        self.hold = Some(now);
        BarOutcome::Changed
    }

    fn pull(&mut self, frame: Rect, at: Position) -> BarOutcome {
        let before = (self.size, self.side_width);
        let depth = match self.place {
            WorkbarPlacement::Bottom => frame.bottom().saturating_sub(at.y + 1),
            WorkbarPlacement::Left => at.x.saturating_sub(frame.x),
            WorkbarPlacement::Right => frame.right().saturating_sub(at.x + 1),
            _ => at.y.saturating_sub(frame.y),
        };
        let side = matches!(self.place, WorkbarPlacement::Left | WorkbarPlacement::Right);
        let (gone, line) = if side { (4, 18) } else { (1, 4) };
        self.size = if depth < gone {
            BarSize::Closed
        } else if depth < line {
            BarSize::Line
        } else {
            BarSize::Open
        };
        if side && self.size == BarSize::Open {
            self.side_width = depth.clamp(*Bar::SIDE_WIDTHS.start(), *Bar::SIDE_WIDTHS.end());
        }
        if before == (self.size, self.side_width) {
            BarOutcome::Ignored
        } else {
            BarOutcome::Resized
        }
    }

    /// The button came up.
    pub fn release(&mut self) -> BarOutcome {
        match self.hold.take() {
            None => BarOutcome::Ignored,
            Some(Hold::Pressed(BarTarget::Grip, _)) => BarOutcome::Changed,
            Some(Hold::Pressed(BarTarget::Chevron | BarTarget::Edge, _)) => {
                self.size = if self.size == BarSize::Open {
                    BarSize::Line
                } else {
                    BarSize::Open
                };
                BarOutcome::Resized
            }
            Some(Hold::Pressed(target, _)) => BarOutcome::Pressed(target),
            Some(Hold::Carrying(_, to)) => self.land(to),
            Some(Hold::Pulling) => BarOutcome::Resized,
        }
    }

    fn land(&mut self, to: WorkbarPlacement) -> BarOutcome {
        if to == self.place {
            return BarOutcome::Cancelled;
        }
        self.place = to;
        if self.size == BarSize::Closed {
            self.size = BarSize::Line;
        }
        BarOutcome::Moved(to)
    }

    /// Esc, focus lost, or a resize while carrying: nothing moves.
    pub fn cancel(&mut self) -> BarOutcome {
        if self.hold.take().is_some() {
            BarOutcome::Cancelled
        } else {
            BarOutcome::Ignored
        }
    }

    /// Keys while the bar is being carried. Every other key is ignored, so
    /// the host can pass all of them through here first.
    pub fn handle_key(&mut self, key: KeyEvent) -> BarOutcome {
        let Some(Hold::Carrying(pointer, _)) = self.hold else {
            return BarOutcome::Ignored;
        };
        if key.kind == KeyEventKind::Release {
            return BarOutcome::Ignored;
        }
        let to = match key.code {
            KeyCode::Up => WorkbarPlacement::Top,
            KeyCode::Down => WorkbarPlacement::Bottom,
            KeyCode::Left => WorkbarPlacement::Left,
            KeyCode::Right => WorkbarPlacement::Right,
            KeyCode::Enter => return self.release(),
            KeyCode::Esc => return self.cancel(),
            _ => return BarOutcome::Ignored,
        };
        self.change(Hold::Carrying(pointer, to))
    }
}

/// The edge of `frame` nearest to a pointer, in the frame's own proportions.
#[must_use]
pub fn nearest_edge(frame: Rect, at: Position) -> WorkbarPlacement {
    let part = |near: u16, far: u16| f32::from(near) / f32::from(far.max(1));
    let (x, y) = (
        at.x.clamp(frame.x, frame.right().max(frame.x + 1) - 1),
        at.y.clamp(frame.y, frame.bottom().max(frame.y + 1) - 1),
    );
    [
        (WorkbarPlacement::Top, part(y - frame.y, frame.height)),
        (
            WorkbarPlacement::Bottom,
            part(frame.bottom().saturating_sub(y + 1), frame.height),
        ),
        (WorkbarPlacement::Left, part(x - frame.x, frame.width)),
        (
            WorkbarPlacement::Right,
            part(frame.right().saturating_sub(x + 1), frame.width),
        ),
    ]
    .into_iter()
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .map_or(WorkbarPlacement::Top, |(edge, _)| edge)
}

/// Where the bar would land: that edge lights up, and everything else dims.
///
/// Paint it last, over the finished frame and before the sea, and add
/// [`BarPreview::light`] to the frame's light.
#[derive(Clone, Debug)]
pub struct BarPreview<'a> {
    to: WorkbarPlacement,
    side_width: u16,
    words: Cow<'a, BarWords>,
}

impl<'a> BarPreview<'a> {
    /// `None` unless `state` is carrying the bar.
    #[must_use]
    pub fn of(state: &BarState) -> Option<Self> {
        let (to, _) = state.carrying()?;
        Some(Self {
            to,
            side_width: state.side_width,
            words: Cow::Owned(BarWords::default()),
        })
    }

    #[must_use]
    pub fn words(mut self, words: &'a BarWords) -> Self {
        self.words = Cow::Borrowed(words);
        self
    }

    /// The cells the bar would take.
    #[must_use]
    pub fn target(&self, frame: Rect) -> Rect {
        match self.to {
            WorkbarPlacement::Left | WorkbarPlacement::Right => {
                let width = self
                    .side_width
                    .clamp(*Bar::SIDE_WIDTHS.start(), *Bar::SIDE_WIDTHS.end())
                    .min(frame.width / 2);
                Rect {
                    x: if self.to == WorkbarPlacement::Left {
                        frame.x
                    } else {
                        frame.right() - width
                    },
                    width,
                    ..frame
                }
            }
            _ => {
                let height = 2.min(frame.height);
                Rect {
                    y: if self.to == WorkbarPlacement::Top {
                        frame.y
                    } else {
                        frame.bottom() - height
                    },
                    height,
                    ..frame
                }
            }
        }
    }

    /// The light on that edge.
    #[must_use]
    pub fn light(&self, frame: Rect) -> Light {
        Light {
            strength: 0.5,
            fall: match self.to {
                WorkbarPlacement::Left => LightFall::Along,
                WorkbarPlacement::Right => LightFall::Back,
                _ => LightFall::Even,
            },
            ..Light::hover(self.target(frame))
        }
    }

    /// One line along an edge.
    fn edge(at: WorkbarPlacement, near: bool, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let ink = theme.fg(if near {
            Role::Accent
        } else {
            Role::BorderStrong
        });
        let (row, glyph, plain) = match (at, near) {
            (WorkbarPlacement::Top, _) => (Some(area.y), "▔", "="),
            (WorkbarPlacement::Left, true) => (None, "▎", "|"),
            (WorkbarPlacement::Left, false) => (None, "▏", "|"),
            (WorkbarPlacement::Right, true) => (None, "▐", "|"),
            (WorkbarPlacement::Right, false) => (None, "▕", "|"),
            _ => (area.bottom().checked_sub(1), "▁", "="),
        };
        let glyph = if theme.ascii() { plain } else { glyph };
        if let Some(y) = row {
            for x in area.left()..area.right() {
                buf.set_string(x, y, glyph, ink);
            }
        } else {
            let x = if at == WorkbarPlacement::Left {
                area.x
            } else {
                area.right().saturating_sub(1)
            };
            for y in area.top()..area.bottom() {
                buf.set_string(x, y, glyph, ink);
            }
        }
    }
}

impl Paint for BarPreview<'_> {
    fn paint(&self, frame: Rect, buf: &mut Buffer, theme: &Theme) {
        let frame = frame.intersection(buf.area);
        if frame.width < 16 || frame.height < 6 {
            return;
        }
        super::paint_dusk(frame, buf, theme, 0.45);
        // The other edges are places too, so each wears a thin line.
        for at in [
            WorkbarPlacement::Top,
            WorkbarPlacement::Left,
            WorkbarPlacement::Right,
            WorkbarPlacement::Bottom,
        ] {
            if at != self.to {
                Self::edge(at, false, frame, buf, theme);
            }
        }
        let target = self.target(frame);
        ratatui::widgets::Clear.render(target, buf);
        buf.set_style(
            target,
            theme.fg(Role::Foreground).patch(theme.plane(Plane::Bar)),
        );
        let side = matches!(self.to, WorkbarPlacement::Left | WorkbarPlacement::Right);
        let ascii = theme.ascii();
        // This one is the brightest line on the screen.
        Self::edge(self.to, true, target, buf, theme);
        let name = text::display_safe(self.words.place(self.to));
        let drop = text::display_safe(&self.words.drop);
        let bold = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
        let plain = theme.fg(Role::Foreground);
        let room = usize::from(target.width).saturating_sub(5);
        if side {
            let x = target.x + 3;
            buf.set_string(x, target.y + 2, text::truncate(&name, room, ascii), bold);
            buf.set_string(x, target.y + 3, text::truncate(&drop, room, ascii), plain);
        } else {
            let y = if self.to == WorkbarPlacement::Top {
                target.y + 1
            } else {
                target.y
            };
            let width = text::width(&name) + 3 + text::width(&drop);
            let x = target.x + (usize::from(target.width).saturating_sub(width) / 2) as u16;
            buf.set_string(x, y, text::truncate(&name, room, ascii), bold);
            let x = x + text::width(&name) as u16 + 3;
            if x < target.right() {
                let left = usize::from(target.right() - x);
                buf.set_string(x, y, text::truncate(&drop, left, ascii), plain);
            }
        }
        self.tip(frame, target, buf, theme);
    }
}

impl BarPreview<'_> {
    /// How to change your mind.
    fn tip(&self, frame: Rect, target: Rect, buf: &mut Buffer, theme: &Theme) {
        let esc = text::display_safe(&self.words.esc);
        let cancel = text::display_safe(&self.words.cancel);
        let width = (text::width(&esc) + 1 + text::width(&cancel) + 6) as u16;
        let free = match self.to {
            WorkbarPlacement::Left => Rect {
                x: target.right(),
                width: frame.width - target.width,
                ..frame
            },
            WorkbarPlacement::Right => Rect {
                width: frame.width - target.width,
                ..frame
            },
            _ => frame,
        };
        if free.width < width || frame.height < 12 {
            return;
        }
        let up = if self.to == WorkbarPlacement::Bottom {
            7
        } else {
            5
        };
        let pane = Rect::new(
            free.x + (free.width - width) / 2,
            frame.bottom() - up,
            width,
            3,
        );
        super::Glass::opened().bounds(frame).draw(pane, buf, theme);
        Line::from(vec![
            Span::styled(
                esc.into_owned(),
                theme.fg(Role::Foreground).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(cancel.into_owned(), theme.fg(Role::Muted)),
        ])
        .render(Rect::new(pane.x + 3, pane.y + 1, width - 4, 1), buf);
    }
}
