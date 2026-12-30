//! A shelf of cards, for things you know by sight.
//!
//! A list is for reading. When people already know what they are looking for
//! by its logo, rows of cards are faster: the eye finds the picture and the
//! hand follows it. The arrow keys move the way the shelf looks, across a row
//! and down a column, even from one group to the next.

use std::borrow::Cow;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Modifier,
};

use crate::{Beam, Logo, LogoShow, Paint, Role, Theme, text};

/// One card: a logo, and up to three short lines beside it.
#[derive(Clone, Debug)]
pub struct ShelfCard<'a> {
    pub logo: Logo<'a>,
    pub name: Cow<'a, str>,
    /// A fact worth knowing before choosing: "15 models".
    pub note: Cow<'a, str>,
    /// What choosing it does: "Add a key".
    pub action: Cow<'a, str>,
}

/// Cards under one heading.
#[derive(Clone, Debug)]
pub struct ShelfGroup<'a> {
    pub label: Cow<'a, str>,
    pub cards: Vec<ShelfCard<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfOutcome {
    Ignored,
    Moved,
    Chose(usize),
    Cancelled,
}

/// The chosen card, counted across every group, and the scroll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShelfState {
    pub selected: usize,
    pub offset: u16,
    pub hovered: Option<usize>,
}

/// The shelf. Cards are as wide as the room allows and never narrower than
/// [`Shelf::card_width`].
#[derive(Clone, Debug)]
pub struct Shelf<'a> {
    groups: &'a [ShelfGroup<'a>],
    card_width: u16,
    show: LogoShow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    card: usize,
    column: u16,
    /// Row of the shelf, before scrolling.
    y: u16,
}

impl<'a> Shelf<'a> {
    const CARD: u16 = 3;
    const GAP: u16 = 3;
    const LOGO: u16 = 6;

    #[must_use]
    pub const fn new(groups: &'a [ShelfGroup<'a>]) -> Self {
        Self {
            groups,
            card_width: 22,
            show: LogoShow::Letters,
        }
    }

    #[must_use]
    pub const fn card_width(mut self, width: u16) -> Self {
        self.card_width = if width < 14 { 14 } else { width };
        self
    }

    #[must_use]
    pub const fn show(mut self, show: LogoShow) -> Self {
        self.show = show;
        self
    }

    fn cards(&self) -> impl Iterator<Item = &ShelfCard<'a>> {
        self.groups.iter().flat_map(|group| &group.cards)
    }

    /// Cards in a row, and how wide each is.
    fn columns(&self, width: u16) -> (u16, u16) {
        // One column is kept for the beam's edge, one for the scrollbar.
        let width = width.saturating_sub(2);
        let count = ((width + Self::GAP) / (self.card_width + Self::GAP)).max(1);
        (count, (width + Self::GAP) / count - Self::GAP.min(width))
    }

    /// Every card's place, every heading's row, and the height of it all.
    fn plan(&self, width: u16) -> (Vec<Place>, Vec<(usize, u16)>, u16) {
        let (count, _) = self.columns(width);
        let (mut places, mut heads) = (Vec::new(), Vec::new());
        let (mut y, mut card) = (0_u16, 0);
        for (i, group) in self.groups.iter().enumerate() {
            if group.cards.is_empty() {
                continue;
            }
            heads.push((i, y));
            y = y.saturating_add(2);
            for n in 0..group.cards.len() {
                let column = (n as u16) % count;
                if n > 0 && column == 0 {
                    y = y.saturating_add(Self::CARD + 1);
                }
                places.push(Place { card, column, y });
                card += 1;
            }
            y = y.saturating_add(Self::CARD + 1);
        }
        (places, heads, y.saturating_sub(1))
    }

    fn scroll(&self, area: Rect, state: &ShelfState) -> u16 {
        let (places, _, total) = self.plan(area.width);
        if total <= area.height {
            return 0;
        }
        let Some(at) = places.iter().find(|p| p.card == state.selected) else {
            return 0;
        };
        let low = (at.y + Self::CARD).saturating_sub(area.height);
        // The first row of a group is seen with its heading.
        let high = at.y.saturating_sub(2);
        state
            .offset
            .clamp(low, high.max(low))
            .min(total - area.height)
    }

    fn card_area(&self, area: Rect, place: Place, offset: u16) -> Option<Rect> {
        let (_, width) = self.columns(area.width);
        let y = place.y.checked_sub(offset)?;
        // A card is shown whole or not at all, so a picture is never cut.
        (y + Self::CARD <= area.height).then(|| {
            Rect::new(
                area.x + 1 + place.column * (width + Self::GAP),
                area.y + y,
                width,
                Self::CARD,
            )
        })
    }

    /// Each card that shows, and its cells.
    #[must_use]
    pub fn hitboxes(&self, area: Rect, state: &ShelfState) -> Vec<(usize, Rect)> {
        let offset = self.scroll(area, state);
        let (places, _, _) = self.plan(area.width);
        places
            .into_iter()
            .filter_map(|p| self.card_area(area, p, offset).map(|a| (p.card, a)))
            .collect()
    }

    #[must_use]
    pub fn card_at(&self, area: Rect, at: Position, state: &ShelfState) -> Option<usize> {
        self.hitboxes(area, state)
            .into_iter()
            .find(|(_, card)| card.contains(at))
            .map(|(i, _)| i)
    }

    /// Paint with a selection. [`Paint::paint`] paints the first card chosen.
    pub fn render(&self, area: Rect, buf: &mut Buffer, state: &mut ShelfState, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        state.offset = self.scroll(area, state);
        let ascii = theme.ascii();
        let (places, heads, total) = self.plan(area.width);
        for (i, y) in heads {
            let Some(y) = y.checked_sub(state.offset).filter(|y| *y < area.height) else {
                continue;
            };
            if area.width < 2 {
                continue;
            }
            let label = text::display_safe(&self.groups[i].label);
            let room = usize::from(area.width.saturating_sub(2));
            let (x, _) = buf.set_stringn(
                area.x + 1,
                area.y + y,
                text::truncate(&label, room, ascii),
                room,
                theme.fg(Role::Muted),
            );
            let count = self.groups[i].cards.len().to_string();
            if x.saturating_add(1).saturating_add(count.len() as u16) <= area.right() {
                buf.set_string(x + 1, area.y + y, count, theme.fg(Role::Hint));
            }
        }
        let cards: Vec<&ShelfCard<'_>> = self.cards().collect();
        for place in places {
            let Some(spot) = self.card_area(area, place, state.offset) else {
                continue;
            };
            let here = place.card == state.selected;
            self.paint_card(cards[place.card], spot, area, here, buf, theme);
            if state.hovered == Some(place.card) && !here {
                let action = Rect {
                    x: spot.x + Self::LOGO + 1,
                    y: spot.y + 2,
                    width: spot.width.saturating_sub(Self::LOGO + 1),
                    height: 1,
                };
                super::paint_link(action, buf, theme);
            }
        }
        if total > area.height && area.width > 24 {
            let height = f32::from(area.height);
            let thumb = (height * height / f32::from(total)).round().max(2.0);
            let at = (height - thumb) * f32::from(state.offset) / f32::from(total - area.height);
            for i in 0..thumb as u16 {
                let y = area.y + at.round() as u16 + i;
                if y < area.bottom() {
                    let glyph = if ascii { "#" } else { "▐" };
                    buf.set_string(area.right() - 1, y, glyph, theme.fg(Role::Border));
                }
            }
        }
    }

    fn paint_card(
        &self,
        card: &ShelfCard<'_>,
        area: Rect,
        bounds: Rect,
        here: bool,
        buf: &mut Buffer,
        theme: &Theme,
    ) {
        if here {
            let lit = Rect {
                x: area.x.saturating_sub(1),
                width: area.width.saturating_add(1),
                ..area
            }
            .intersection(bounds);
            Beam::new().paint(lit, buf, theme);
        }
        let logo = Rect {
            width: Self::LOGO.min(area.width),
            ..area
        };
        card.logo.show(self.show).paint(logo, buf, theme);
        let x = area.x.saturating_add(Self::LOGO).saturating_add(1);
        let room = usize::from(area.right().saturating_sub(x));
        if room == 0 {
            return;
        }
        let name = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
        for (i, (words, ink)) in [
            (&card.name, name),
            (&card.note, theme.fg(Role::Muted)),
            (&card.action, theme.fg(Role::Accent)),
        ]
        .into_iter()
        .enumerate()
        {
            let y = area.y.saturating_add(i as u16);
            if y >= area.bottom() {
                break;
            }
            let words = text::display_safe(words);
            buf.set_string(x, y, text::truncate(&words, room, theme.ascii()), ink);
        }
    }
}

impl ShelfState {
    pub fn handle_key(&mut self, key: KeyEvent, shelf: &Shelf<'_>, area: Rect) -> ShelfOutcome {
        let held = KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER;
        if key.kind == KeyEventKind::Release || key.modifiers.intersects(held) {
            return ShelfOutcome::Ignored;
        }
        if key.code == KeyCode::Esc {
            return ShelfOutcome::Cancelled;
        }
        let (places, _, _) = shelf.plan(area.width);
        let Some(last) = places.len().checked_sub(1) else {
            return ShelfOutcome::Ignored;
        };
        self.selected = self.selected.min(last);
        let here = places[self.selected];
        // The nearest card in the next row up or down, whatever its group.
        let across = |rows: &mut dyn Iterator<Item = &Place>, y: u16| {
            rows.filter(|p| p.y == y)
                .min_by_key(|p| p.column.abs_diff(here.column))
                .map(|p| p.card)
        };
        let to = match key.code {
            KeyCode::Left => self.selected.checked_sub(1),
            KeyCode::Right => Some(self.selected + 1).filter(|i| *i <= last),
            KeyCode::Down => places
                .iter()
                .map(|p| p.y)
                .filter(|y| *y > here.y)
                .min()
                .and_then(|y| across(&mut places.iter(), y)),
            KeyCode::Up => places
                .iter()
                .map(|p| p.y)
                .filter(|y| *y < here.y)
                .max()
                .and_then(|y| across(&mut places.iter(), y)),
            KeyCode::Home => Some(0),
            KeyCode::End => Some(last),
            KeyCode::Enter if key.kind == KeyEventKind::Repeat => None,
            KeyCode::Enter => return ShelfOutcome::Chose(self.selected),
            _ => None,
        };
        match to {
            Some(to) if to != self.selected => {
                self.selected = to;
                ShelfOutcome::Moved
            }
            _ => ShelfOutcome::Ignored,
        }
    }
}

impl Paint for Shelf<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        self.render(area, buf, &mut ShelfState::default(), theme);
    }

    fn height(&self, width: u16, _theme: &Theme) -> u16 {
        self.plan(width).2
    }
}
