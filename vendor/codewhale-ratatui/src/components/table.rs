//! A table whose names lead somewhere.
//!
//! A row in a list is about one thing, but it mentions others: the provider
//! that runs a model, the folder a conversation is in, the file a step
//! changed. Each of those has a page of its own, so here each of those names
//! is a door. Click it, or step to it with the arrow keys, and you are there.
//!
//! Three rules keep that from turning into a page of blue links:
//!
//! - **Names look like names until you reach for them.** Only the one under
//!   the pointer, or the one the keyboard is on, wears a line.
//! - **The foot of the screen says where Enter goes** before you press it
//!   ([`Table::hints`]).
//! - **You can always go back the way you came**: left from the first column
//!   is [`TableOutcome::Back`], and [`Crumbs`](super::Crumbs) shows the path.
//!
//! Column names sort. In a narrow window a column gives up its words before
//! its logo, and only then goes away.

use std::borrow::Cow;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Position, Rect},
    style::Modifier,
};

use crate::{Beam, Hue, KeyHint, Logo, LogoShow, Paint, Role, Theme, glyphs, text};

/// Which way a column is sorted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TableOrder {
    Rising,
    Falling,
}

impl TableOrder {
    #[must_use]
    pub const fn reversed(self) -> Self {
        match self {
            Self::Rising => Self::Falling,
            Self::Falling => Self::Rising,
        }
    }
}

/// A column beside the name.
#[derive(Clone, Debug)]
pub struct TableColumn<'a> {
    pub head: Cow<'a, str>,
    pub width: u16,
    pub align: Alignment,
    /// The narrowest table that shows it. Below that it shrinks to its logos,
    /// or goes.
    pub needs: u16,
    /// The way it sorts first, or `None` when it does not sort: cheapest
    /// first for a price, newest first for a date.
    pub sorts: Option<TableOrder>,
}

impl<'a> TableColumn<'a> {
    #[must_use]
    pub fn new(head: impl Into<Cow<'a, str>>, width: u16) -> Self {
        Self {
            head: head.into(),
            width,
            align: Alignment::Left,
            needs: 0,
            sorts: None,
        }
    }

    /// Numbers line up on their last digit.
    #[must_use]
    pub const fn right(mut self) -> Self {
        self.align = Alignment::Right;
        self
    }

    #[must_use]
    pub const fn needs(mut self, width: u16) -> Self {
        self.needs = width;
        self
    }

    #[must_use]
    pub const fn sorts(mut self, first: TableOrder) -> Self {
        self.sorts = Some(first);
        self
    }
}

/// What one row says in one column.
#[derive(Clone, Debug, Default)]
pub struct TableCell<'a> {
    pub words: Cow<'a, str>,
    pub role: Option<Role>,
    pub logo: Option<Logo<'a>>,
    /// Where it leads, in words: "See OpenCode Go". `None` for plain facts.
    pub leads: Option<Cow<'a, str>>,
}

impl<'a> TableCell<'a> {
    #[must_use]
    pub fn new(words: impl Into<Cow<'a, str>>) -> Self {
        Self {
            words: words.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn role(mut self, role: Role) -> Self {
        self.role = Some(role);
        self
    }

    #[must_use]
    pub fn logo(mut self, logo: Logo<'a>) -> Self {
        self.logo = Some(logo);
        self
    }

    /// Make it a door, and say where it goes.
    #[must_use]
    pub fn leads(mut self, to: impl Into<Cow<'a, str>>) -> Self {
        self.leads = Some(to.into());
        self
    }
}

/// A line of the table.
#[derive(Clone, Debug)]
pub enum TableRow<'a> {
    /// A heading over the rows that follow, with how many there are.
    Group {
        label: Cow<'a, str>,
        count: Option<usize>,
    },
    Item(TableItem<'a>),
}

#[derive(Clone, Debug)]
pub struct TableItem<'a> {
    pub name: Cow<'a, str>,
    pub logo: Option<Logo<'a>>,
    /// A mark before the name, and its role: the one in use, a failed key.
    pub mark: Option<(&'static str, Role)>,
    /// Color the mark by whose it is, to tell it from its neighbours.
    pub hue: Option<Hue>,
    pub cells: Vec<TableCell<'a>>,
}

impl<'a> TableItem<'a> {
    #[must_use]
    pub fn new(name: impl Into<Cow<'a, str>>, cells: Vec<TableCell<'a>>) -> Self {
        Self {
            name: name.into(),
            logo: None,
            mark: None,
            hue: None,
            cells,
        }
    }

    #[must_use]
    pub fn logo(mut self, logo: Logo<'a>) -> Self {
        self.logo = Some(logo);
        self
    }

    #[must_use]
    pub const fn mark(mut self, glyph: &'static str, role: Role) -> Self {
        self.mark = Some((glyph, role));
        self
    }

    #[must_use]
    pub const fn hue(mut self, hue: Hue) -> Self {
        self.hue = Some(hue);
        self
    }
}

/// Something in the table a pointer can reach. Items are counted without
/// their group headings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TableTarget {
    Item(usize),
    /// A name in another column.
    Door {
        item: usize,
        column: usize,
    },
    /// A column's own name.
    Head(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableHitbox {
    pub target: TableTarget,
    pub area: Rect,
}

/// What a key or a click asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableOutcome {
    Ignored,
    /// Only the selection or the view changed.
    Moved,
    /// Enter on a row: its own main action.
    Chose(usize),
    /// Follow a name to its own page.
    Followed {
        item: usize,
        column: usize,
    },
    /// Sort by this, or put the groups back when it is `None`.
    Sorted(Option<(usize, TableOrder)>),
    /// Left from the first column, or Esc: up one level.
    Back,
}

/// Selection, the door the keyboard is on, sorting and scroll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableState {
    pub selected: usize,
    /// The column the keyboard has stepped to, kept while moving down the
    /// table so a whole column can be walked.
    pub column: Option<usize>,
    pub sorted: Option<(usize, TableOrder)>,
    pub offset: usize,
    pub hovered: Option<TableTarget>,
}

impl TableState {
    #[must_use]
    pub const fn new(selected: usize) -> Self {
        Self {
            selected,
            column: None,
            sorted: None,
            offset: 0,
            hovered: None,
        }
    }

    /// Step to the next order of `column`: its own first, then the other way,
    /// then back to groups.
    pub fn sort(&mut self, column: usize, table: &Table<'_>) -> TableOutcome {
        let Some(first) = table.columns.get(column).and_then(|c| c.sorts) else {
            return TableOutcome::Ignored;
        };
        self.sorted = match self.sorted {
            Some((at, order)) if at == column && order == first => Some((column, first.reversed())),
            Some((at, _)) if at == column => None,
            _ => Some((column, first)),
        };
        self.selected = 0;
        self.offset = 0;
        TableOutcome::Sorted(self.sorted)
    }

    /// Up and down walk rows; right and left walk the doors in a row; Enter
    /// follows the door the keyboard is on, or chooses the row.
    pub fn handle_key(&mut self, key: KeyEvent, table: &Table<'_>, area: Rect) -> TableOutcome {
        let held = KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER;
        if key.kind == KeyEventKind::Release || key.modifiers.intersects(held) {
            return TableOutcome::Ignored;
        }
        let items = table.items().count();
        if items == 0 {
            return match key.code {
                KeyCode::Left | KeyCode::Esc => TableOutcome::Back,
                _ => TableOutcome::Ignored,
            };
        }
        self.selected = self.selected.min(items - 1);
        let page = usize::from(area.height.saturating_sub(2).max(1));
        let to = match key.code {
            KeyCode::Up => self.selected.saturating_sub(1),
            KeyCode::Down => (self.selected + 1).min(items - 1),
            KeyCode::PageUp => self.selected.saturating_sub(page),
            KeyCode::PageDown => (self.selected + page).min(items - 1),
            KeyCode::Home => 0,
            KeyCode::End => items - 1,
            KeyCode::Right => {
                let doors = table.doors(self.selected, area.width);
                let next = match self.column {
                    None => doors.first(),
                    Some(at) => doors.iter().find(|c| **c > at),
                };
                return match next {
                    Some(column) => {
                        self.column = Some(*column);
                        TableOutcome::Moved
                    }
                    None => TableOutcome::Ignored,
                };
            }
            KeyCode::Left => {
                let Some(at) = self.column else {
                    return TableOutcome::Back;
                };
                let doors = table.doors(self.selected, area.width);
                self.column = doors.iter().rev().find(|c| **c < at).copied();
                return TableOutcome::Moved;
            }
            KeyCode::Esc => {
                return if self.column.take().is_some() {
                    TableOutcome::Moved
                } else {
                    TableOutcome::Back
                };
            }
            KeyCode::Enter if key.kind == KeyEventKind::Repeat => return TableOutcome::Ignored,
            KeyCode::Enter => {
                return match self.door(table, area.width) {
                    Some(column) => TableOutcome::Followed {
                        item: self.selected,
                        column,
                    },
                    None => TableOutcome::Chose(self.selected),
                };
            }
            _ => return TableOutcome::Ignored,
        };
        if to == self.selected {
            return TableOutcome::Ignored;
        }
        self.selected = to;
        TableOutcome::Moved
    }

    /// The door the keyboard is on, if this row has it.
    fn door(&self, table: &Table<'_>, width: u16) -> Option<usize> {
        let at = self.column?;
        let doors = table.doors(self.selected, width);
        doors
            .iter()
            .rev()
            .find(|c| **c <= at)
            .or(doors.first())
            .copied()
    }

    /// The pointer moved.
    pub fn hover(&mut self, target: Option<TableTarget>) -> TableOutcome {
        if self.hovered == target {
            return TableOutcome::Ignored;
        }
        self.hovered = target;
        TableOutcome::Moved
    }

    /// A click. The first click on a row selects it and the next one chooses
    /// it; a door opens at once.
    pub fn click(&mut self, target: TableTarget, table: &Table<'_>) -> TableOutcome {
        match target {
            TableTarget::Head(column) => self.sort(column, table),
            TableTarget::Door { item, column } => {
                self.selected = item;
                TableOutcome::Followed { item, column }
            }
            TableTarget::Item(item) if item == self.selected => TableOutcome::Chose(item),
            TableTarget::Item(item) => {
                self.selected = item;
                self.column = None;
                TableOutcome::Moved
            }
        }
    }
}

/// The table. The host sorts, filters and groups; this draws and navigates.
#[derive(Clone, Debug)]
pub struct Table<'a> {
    pub name: Cow<'a, str>,
    pub columns: &'a [TableColumn<'a>],
    pub rows: &'a [TableRow<'a>],
    show: LogoShow,
    by: Option<usize>,
}

/// One column as it fits: where it starts, how wide, and logos only or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    column: usize,
    x: u16,
    width: u16,
    logos: bool,
}

impl<'a> Table<'a> {
    /// Cells a logo takes in a row, and the space after it.
    const LOGO: u16 = 3;

    /// `name` heads the first column: "Model".
    #[must_use]
    pub fn new(
        name: impl Into<Cow<'a, str>>,
        columns: &'a [TableColumn<'a>],
        rows: &'a [TableRow<'a>],
    ) -> Self {
        Self {
            name: name.into(),
            columns,
            rows,
            show: LogoShow::Letters,
            by: None,
        }
    }

    /// Gather the rows by a column: it moves to the front and says its name
    /// once for each run of rows that share it, so forty models from nine
    /// makers read as nine makers. Give the rows in that order.
    #[must_use]
    pub const fn by(mut self, column: usize) -> Self {
        self.by = Some(column);
        self
    }

    /// How this terminal shows logos.
    #[must_use]
    pub const fn show(mut self, show: LogoShow) -> Self {
        self.show = show;
        self
    }

    fn items(&self) -> impl Iterator<Item = &TableItem<'a>> {
        self.rows.iter().filter_map(|row| match row {
            TableRow::Item(item) => Some(item),
            TableRow::Group { .. } => None,
        })
    }

    /// The column the rows are gathered by, at the front.
    fn front(&self, area: Rect) -> Option<Slot> {
        let column = self.by?;
        let spec = self.columns.get(column)?;
        let logos = area.width < spec.needs;
        let width = if logos { 2 } else { spec.width };
        (area.width >= 28).then_some(Slot {
            column,
            x: area.x + 1,
            width,
            logos,
        })
    }

    /// Whether item `number` says what it is gathered by: the first of its
    /// run, the first on screen, and the one you are on.
    fn says_front(&self, number: usize, first: usize, state: &TableState) -> bool {
        let said = |n: usize| {
            let column = self.by?;
            Some(&self.items().nth(n)?.cells.get(column)?.words)
        };
        number == first || number == state.selected || said(number) != said(number - 1)
    }

    /// Every column that shows, the one at the front first.
    fn all_slots(&self, area: Rect) -> Vec<Slot> {
        self.front(area)
            .into_iter()
            .chain(self.slots(area))
            .collect()
    }

    /// Columns after the name that fit in `width`, left to right.
    fn slots(&self, area: Rect) -> Vec<Slot> {
        let mut out = Vec::new();
        let mut end = area.right();
        let front = self.front(area);
        for (column, spec) in self.columns.iter().enumerate().rev() {
            if front.is_some_and(|slot| slot.column == column) {
                continue;
            }
            let has_logos = || {
                self.items()
                    .any(|item| item.cells.get(column).is_some_and(|c| c.logo.is_some()))
            };
            let (width, logos) = if area.width >= spec.needs {
                (spec.width, false)
            } else if area.width >= 28 && has_logos() {
                (2, true)
            } else {
                continue;
            };
            // The name keeps at least a third of the table.
            if end.saturating_sub(area.x) < width + 1 + area.width / 3 {
                continue;
            }
            let x = end - width;
            out.push(Slot {
                column,
                x,
                width,
                logos,
            });
            end = x - 1;
        }
        out.reverse();
        out
    }

    /// The columns of an item that lead somewhere, and show.
    fn doors(&self, item: usize, width: u16) -> Vec<usize> {
        let slots = self.all_slots(Rect::new(0, 0, width, 1));
        self.items().nth(item).map_or_else(Vec::new, |item| {
            slots
                .iter()
                .map(|slot| slot.column)
                .filter(|c| item.cells.get(*c).is_some_and(|cell| cell.leads.is_some()))
                .collect()
        })
    }

    /// Row of the table each line is on: headings take a blank row above.
    fn places(&self) -> (Vec<usize>, usize) {
        let mut y = 0;
        let places = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                if i > 0 && matches!(row, TableRow::Group { .. }) {
                    y += 1;
                }
                let at = y;
                y += 1;
                at
            })
            .collect();
        (places, y)
    }

    /// Whether the first line is a heading, whose row the column names share.
    fn headed(&self) -> bool {
        matches!(self.rows.first(), Some(TableRow::Group { .. }))
    }

    /// Rows the whole table takes, its headings and their air included.
    #[must_use]
    pub fn rows_tall(&self) -> u16 {
        let rows = self.places().1 + usize::from(self.head_rows());
        u16::try_from(rows).unwrap_or(u16::MAX)
    }

    fn head_rows(&self) -> u16 {
        u16::from(!self.headed() && !self.rows.is_empty())
    }

    /// First table row on screen, keeping the selection in view.
    fn scroll(&self, state: &TableState, height: u16) -> usize {
        let (places, total) = self.places();
        let height = usize::from(height);
        if total <= height {
            return 0;
        }
        let mut item = 0;
        let mut at = 0;
        for (i, row) in self.rows.iter().enumerate() {
            if matches!(row, TableRow::Item(_)) {
                if item == state.selected {
                    at = places[i];
                    break;
                }
                item += 1;
            }
        }
        // The first rows are read with their heading.
        let low = at.saturating_sub(height.saturating_sub(2));
        let high = at.saturating_sub(1);
        let offset = if state.selected == 0 { 0 } else { state.offset };
        offset.clamp(low, high.max(low)).min(total - height)
    }

    /// Every line that shows: its index in `rows`, item number and place.
    fn visible(&self, area: Rect, state: &TableState) -> (Vec<(usize, Option<usize>, u16)>, usize) {
        let body = Rect {
            y: area.y + self.head_rows().min(area.height),
            height: area.height.saturating_sub(self.head_rows()),
            ..area
        };
        let (places, _) = self.places();
        let offset = self.scroll(state, body.height);
        let mut item = 0;
        let mut out = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            let number = matches!(row, TableRow::Item(_)).then(|| {
                item += 1;
                item - 1
            });
            if let Some(y) = places[i]
                .checked_sub(offset)
                .and_then(|y| u16::try_from(y).ok())
                .filter(|y| *y < body.height)
            {
                out.push((i, number, body.y + y));
            }
        }
        (out, offset)
    }

    /// Cells of a cell's name, or of its logo when that is all that fits.
    fn door_area(&self, cell: &TableCell<'_>, slot: Slot, y: u16) -> Rect {
        let logo = if cell.logo.is_some() { Self::LOGO } else { 0 };
        if slot.logos {
            return Rect::new(slot.x, y, slot.width.min(2), 1);
        }
        let words = text::width(&text::display_safe(&cell.words)) as u16;
        let width = (logo + words).min(slot.width);
        let x = if self.columns[slot.column].align == Alignment::Right {
            slot.x + slot.width - width
        } else {
            slot.x
        };
        Rect::new(x, y, width, 1)
    }

    /// The row the column names are on, if it shows.
    fn head_row(&self, area: Rect, state: &TableState) -> Option<u16> {
        if area.height == 0 || self.rows.is_empty() {
            return None;
        }
        if !self.headed() {
            return Some(area.y);
        }
        let (visible, _) = self.visible(area, state);
        visible
            .first()
            .filter(|(i, _, _)| *i == 0)
            .map(|(_, _, y)| *y)
    }

    /// What a pointer can reach, doors before the rows they are in.
    #[must_use]
    pub fn hitboxes(&self, area: Rect, state: &TableState) -> Vec<TableHitbox> {
        let slots = self.all_slots(area);
        let mut out = Vec::new();
        if let Some(y) = self.head_row(area, state) {
            for slot in slots.iter().filter(|slot| !slot.logos) {
                if self.columns[slot.column].sorts.is_some() {
                    out.push(TableHitbox {
                        target: TableTarget::Head(slot.column),
                        area: self.head_area(*slot, y, state),
                    });
                }
            }
        }
        let (visible, _) = self.visible(area, state);
        let top = visible.iter().find_map(|(_, n, _)| *n).unwrap_or(0);
        for (i, number, y) in visible {
            let (Some(number), TableRow::Item(item)) = (number, &self.rows[i]) else {
                continue;
            };
            for slot in &slots {
                let silent = self.by == Some(slot.column) && !self.says_front(number, top, state);
                if let Some(cell) = item.cells.get(slot.column)
                    && cell.leads.is_some()
                    && !silent
                {
                    out.push(TableHitbox {
                        target: TableTarget::Door {
                            item: number,
                            column: slot.column,
                        },
                        area: self.door_area(cell, *slot, y),
                    });
                }
            }
            out.push(TableHitbox {
                target: TableTarget::Item(number),
                area: Rect::new(area.x, y, area.width, 1),
            });
        }
        out
    }

    /// Where an item's row is, if it is on screen: to bring
    /// [`Light::row`](crate::Light::row) to the one that needs the person.
    #[must_use]
    pub fn row_of(&self, area: Rect, item: usize, state: &TableState) -> Option<Rect> {
        self.visible(area, state)
            .0
            .into_iter()
            .find(|(_, number, _)| *number == Some(item))
            .map(|(_, _, y)| Rect::new(area.x, y, area.width, 1))
    }

    #[must_use]
    pub fn target_at(&self, area: Rect, at: Position, state: &TableState) -> Option<TableTarget> {
        self.hitboxes(area, state)
            .into_iter()
            .find(|hit| hit.area.contains(at))
            .map(|hit| hit.target)
    }

    /// The first things to say at the foot of the screen: where Enter goes
    /// now, and which name the right arrow would step to. `choose` is what
    /// Enter does to a row.
    #[must_use]
    pub fn hints(
        &self,
        state: &TableState,
        width: u16,
        choose: &str,
        theme: &Theme,
    ) -> Vec<KeyHint> {
        let Some(item) = self.items().nth(state.selected) else {
            return Vec::new();
        };
        let arrow = glyphs::pick("→", theme.ascii());
        let says = |column: usize| {
            item.cells
                .get(column)
                .and_then(|cell| cell.leads.as_deref())
                .map(|leads| text::display_safe(leads).into_owned())
        };
        let doors = self.doors(state.selected, width);
        match state.door(self, width) {
            Some(at) => {
                let mut hints = vec![KeyHint::new("Enter", says(at).unwrap_or_default())];
                if let Some(next) = doors.iter().find(|c| **c > at).and_then(|c| says(*c)) {
                    hints.push(KeyHint::new(arrow, next));
                }
                hints
            }
            None => {
                let mut hints = vec![KeyHint::new("Enter", choose.to_owned())];
                if let Some(next) = doors.first().and_then(|c| says(*c)) {
                    hints.push(KeyHint::new(arrow, next));
                }
                hints
            }
        }
    }

    fn head_area(&self, slot: Slot, y: u16, state: &TableState) -> Rect {
        let spec = &self.columns[slot.column];
        let arrow = if state.sorted.is_some_and(|(at, _)| at == slot.column) {
            2
        } else {
            0
        };
        let width = (text::width(&text::display_safe(&spec.head)) as u16 + arrow).min(slot.width);
        let x = if spec.align == Alignment::Right {
            slot.x + slot.width - width
        } else {
            slot.x
        };
        Rect::new(x, y, width, 1)
    }

    /// Paint with a selection. [`Paint::paint`] paints the first row chosen.
    pub fn render(&self, area: Rect, buf: &mut Buffer, state: &mut TableState, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let items = self.items().count();
        state.selected = state.selected.min(items.saturating_sub(1));
        let (visible, offset) = self.visible(area, state);
        state.offset = offset;
        let slots = self.slots(area);
        let ascii = theme.ascii();
        let name_end = slots.first().map_or(area.right(), |slot| slot.x - 1);
        let front = self.front(area);
        let name_x = front.map_or(area.x, |slot| slot.x + slot.width);
        let top = visible.iter().find_map(|(_, n, _)| *n).unwrap_or(0);
        if let Some(y) = self.head_row(area, state) {
            if !self.headed() && area.width > 1 {
                let name = text::display_safe(&self.name);
                let room = usize::from(name_end.saturating_sub(name_x + 1));
                buf.set_string(
                    name_x + 1,
                    y,
                    text::truncate(&name, room, ascii),
                    theme.fg(Role::Muted),
                );
            }
            for slot in front.iter().chain(&slots).filter(|slot| !slot.logos) {
                self.paint_head(*slot, y, buf, state, theme);
            }
        }
        for (i, number, y) in visible {
            match (&self.rows[i], number) {
                (TableRow::Group { label, count }, _) if area.width > 1 => {
                    let label = text::display_safe(label);
                    let room = usize::from(name_end.saturating_sub(area.x + 1));
                    let label = text::truncate(&label, room, ascii);
                    let (x, _) = buf.set_stringn(area.x + 1, y, label, room, theme.fg(Role::Muted));
                    if let Some(count) = count {
                        let count = count.to_string();
                        if x.saturating_add(1).saturating_add(count.len() as u16) <= name_end {
                            buf.set_string(x + 1, y, count, theme.fg(Role::Hint));
                        }
                    }
                }
                (TableRow::Item(item), Some(number)) => {
                    let row = Rect::new(area.x, y, area.width, 1);
                    let front = front.map(|slot| (slot, self.says_front(number, top, state)));
                    self.paint_item(item, number, row, (front, &slots), buf, state, theme);
                }
                _ => {}
            }
        }
    }

    fn paint_head(&self, slot: Slot, y: u16, buf: &mut Buffer, state: &TableState, theme: &Theme) {
        let spec = &self.columns[slot.column];
        let area = self.head_area(slot, y, state);
        let order = state
            .sorted
            .filter(|(at, _)| *at == slot.column)
            .map(|(_, order)| order);
        let head = text::display_safe(&spec.head);
        let room = usize::from(area.width) - if order.is_some() { 2 } else { 0 };
        let role = if order.is_some() {
            Role::Foreground
        } else {
            Role::Hint
        };
        let (x, _) = buf.set_stringn(
            area.x,
            y,
            text::truncate(&head, room, theme.ascii()),
            room,
            theme.fg(role),
        );
        if let Some(order) = order
            && x.saturating_add(1) < area.right()
        {
            let arrow = match order {
                TableOrder::Rising => "▴",
                TableOrder::Falling => "▾",
            };
            let arrow = glyphs::pick(arrow, theme.ascii());
            buf.set_string(x + 1, y, arrow, theme.fg(Role::Foreground));
        }
        if state.hovered == Some(TableTarget::Head(slot.column)) {
            super::paint_link(area, buf, theme);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_item(
        &self,
        item: &TableItem<'_>,
        number: usize,
        row: Rect,
        (front, slots): (Option<(Slot, bool)>, &[Slot]),
        buf: &mut Buffer,
        state: &TableState,
        theme: &Theme,
    ) {
        let ascii = theme.ascii();
        let here = number == state.selected;
        if here {
            Beam::new().paint(row, buf, theme);
        }
        let end = slots
            .first()
            .map_or(row.right(), |slot| slot.x.saturating_sub(1));
        let mut x = front.map_or(row.x, |(slot, _)| slot.x + slot.width) + 1;
        if let Some((glyph, role)) = item.mark
            && x < end
        {
            let ink = item.hue.map_or(theme.fg(role), |hue| theme.hue(hue));
            buf.set_string(x, row.y, glyphs::pick(glyph, ascii), ink);
            x = x.saturating_add(2);
        }
        if let Some(logo) = &item.logo
            && x.saturating_add(2) < end
        {
            logo.show(self.show)
                .paint(Rect::new(x, row.y, 2, 1), buf, theme);
            x = x.saturating_add(Self::LOGO);
        }
        if x < end {
            let name = text::display_safe(&item.name);
            let ink = theme.fg(Role::Foreground);
            buf.set_string(
                x,
                row.y,
                text::truncate(&name, usize::from(end.saturating_sub(x)), ascii),
                if here {
                    ink.add_modifier(Modifier::BOLD)
                } else {
                    ink
                },
            );
        }
        let at = if here {
            let all: Vec<Slot> = front
                .iter()
                .map(|(s, _)| *s)
                .chain(slots.iter().copied())
                .collect();
            state.door_at(self, &all)
        } else {
            None
        };
        let said = front.filter(|(_, says)| *says).map(|(slot, _)| slot);
        for slot in said.iter().chain(slots) {
            let Some(cell) = item.cells.get(slot.column) else {
                continue;
            };
            let area = self.door_area(cell, *slot, row.y);
            let mut words = area;
            if let Some(logo) = &cell.logo {
                let spot = Rect::new(area.x, row.y, 2.min(area.width), 1);
                logo.show(self.show).paint(spot, buf, theme);
                words.x += Self::LOGO.min(words.width);
                words.width = words.width.saturating_sub(Self::LOGO);
            }
            if !slot.logos {
                let said = text::display_safe(&cell.words);
                buf.set_string(
                    words.x,
                    row.y,
                    text::truncate(&said, usize::from(words.width), ascii),
                    theme.fg(cell.role.unwrap_or(Role::Muted)),
                );
            }
            let door = TableTarget::Door {
                item: number,
                column: slot.column,
            };
            if cell.leads.is_some() && (at == Some(slot.column) || state.hovered == Some(door)) {
                if slot.logos {
                    // A logo has no words to underline, so brackets hold it.
                    self.bracket(area, row, buf, theme);
                } else {
                    super::paint_link(words, buf, theme);
                }
            }
        }
    }

    fn bracket(&self, area: Rect, row: Rect, buf: &mut Buffer, theme: &Theme) {
        let clip = row.intersection(buf.area);
        let ink = theme.fg(Role::Accent).add_modifier(Modifier::BOLD);
        for (x, glyph) in [(area.x.checked_sub(1), "["), (Some(area.right()), "]")] {
            if let Some(x) = x.filter(|x| clip.contains((*x, area.y).into())) {
                buf.set_string(x, area.y, glyph, ink);
            }
        }
    }
}

impl TableState {
    fn door_at(&self, table: &Table<'_>, slots: &[Slot]) -> Option<usize> {
        let at = self.column?;
        let item = table.items().nth(self.selected)?;
        let mut doors = slots
            .iter()
            .map(|slot| slot.column)
            .filter(|c| item.cells.get(*c).is_some_and(|cell| cell.leads.is_some()));
        let first = doors.next()?;
        Some(doors.take_while(|c| *c <= at).last().unwrap_or(first))
    }
}

impl Paint for Table<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        self.render(area, buf, &mut TableState::default(), theme);
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        self.rows_tall()
    }
}
