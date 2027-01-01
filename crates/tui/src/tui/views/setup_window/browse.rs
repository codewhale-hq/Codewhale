use std::rc::Rc;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{Look, SetupHits, SetupText, SetupWindow, TIGHTEST, Tone, rows, tail_of};
use codewhale_tui_kit::ui_text::semantic_truncate;

pub(crate) const BROWSE_WIDTH: u16 = 100;
const COLUMN_GAP: usize = 2;
const ROOMY_GAP: usize = 5;
const LEAST_NAME: usize = 24;
const LEAST_CELL: usize = 8;
const LEAST_LINES: [u16; TIGHTEST as usize + 1] = [16, 10, 8, 6, 3];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupOption {
    pub(crate) id: usize,
    pub(crate) name: String,
    pub(crate) chosen: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SetupSearch {
    pub(crate) typed: String,
    pub(crate) resting: String,
    pub(crate) found: String,
    pub(crate) listening: bool,
    pub(crate) tabs: Vec<SetupOption>,
}

#[derive(Debug, Clone)]
pub(crate) struct SetupChoices {
    pub(crate) label: String,
    pub(crate) options: Vec<SetupOption>,
    pub(crate) focused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableRow {
    pub(crate) heading: Option<String>,
    pub(crate) name: String,
    pub(crate) name_tone: Tone,
    pub(crate) cells: Vec<String>,
    pub(crate) cell_tone: Tone,
    pub(crate) cell_is_name: bool,
    pub(crate) wide: String,
    pub(crate) note: String,
    pub(crate) note_tone: Tone,
    pub(crate) keep_note: bool,
}

impl TableRow {
    pub(crate) fn new(name: impl Into<String>) -> Self {
        Self {
            heading: None,
            name: name.into(),
            name_tone: Tone::Normal,
            cells: Vec::new(),
            cell_tone: Tone::Muted,
            cell_is_name: false,
            wide: String::new(),
            note: String::new(),
            note_tone: Tone::Muted,
            keep_note: false,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Table {
    rows: Vec<TableRow>,
    name: usize,
    cells: Vec<usize>,
    note: usize,
    headings: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Columns {
    name: usize,
    cells: Vec<usize>,
    note: usize,
    gap: usize,
}

impl Columns {
    fn kept_note(&self, row: &TableRow, width: usize) -> Option<(usize, String)> {
        if row.note.is_empty() || self.note == 0 && !row.keep_note {
            return None;
        }
        let note = semantic_truncate(&row.note, width.saturating_sub(LEAST_NAME.min(width / 2)));
        let taken = if self.note > 0 {
            self.note
        } else {
            note.width()
        };
        Some((width - taken, note))
    }

    fn free(&self, row: &TableRow, width: usize) -> usize {
        match self.kept_note(row, width) {
            Some((at, _)) => at.saturating_sub(self.gap),
            None if self.note > 0 => width - self.note - self.gap,
            None => width,
        }
    }
}

impl Table {
    pub(crate) fn new(rows: Vec<TableRow>) -> Self {
        let mut table = Self {
            headings: rows.iter().filter(|row| row.heading.is_some()).count(),
            ..Self::default()
        };
        for row in &rows {
            table.name = table.name.max(row.name.width());
            table.note = table.note.max(row.note.width());
            if table.cells.len() < row.cells.len() {
                table.cells.resize(row.cells.len(), 0);
            }
            for (wanted, cell) in table.cells.iter_mut().zip(&row.cells) {
                *wanted = (*wanted).max(cell.width());
            }
        }
        table.rows = rows;
        table
    }

    pub(crate) fn lines(&self, spaced: bool) -> usize {
        let gaps = if spaced {
            self.headings - usize::from(self.rows.first().is_some_and(|row| row.heading.is_some()))
        } else {
            0
        };
        self.rows.len() + self.headings + gaps
    }

    pub(crate) fn cuts_first_cell(
        &self,
        index: usize,
        headers: &[(String, usize)],
        width: usize,
    ) -> bool {
        let columns = self.columns(headers, width);
        self.rows.get(index).is_some_and(|row| {
            let room = columns.cells.first().copied().unwrap_or(0).min(
                columns
                    .free(row, width)
                    .saturating_sub(columns.name + columns.gap),
            );
            row.cells.first().is_some_and(|cell| cell.width() > room)
        })
    }

    fn columns(&self, headers: &[(String, usize)], width: usize) -> Columns {
        let mut natural = self.cells.clone();
        let mut name = self.name;
        for (index, (header, _)) in headers.iter().enumerate() {
            match index.checked_sub(1) {
                None => name = name.max(header.width()),
                Some(cell) if cell < natural.len() => {
                    natural[cell] = natural[cell].max(header.width());
                }
                Some(_) => natural.push(header.width()),
            }
        }
        let mut fitted = Columns {
            name,
            cells: natural,
            note: self.note,
            gap: COLUMN_GAP,
        };
        let taken = |fitted: &Columns, gap: usize| {
            fitted.name
                + fitted
                    .cells
                    .iter()
                    .chain([&fitted.note])
                    .filter(|cell| **cell > 0)
                    .map(|cell| cell + gap)
                    .sum::<usize>()
        };
        if taken(&fitted, COLUMN_GAP) > width {
            fitted.note = 0;
        }
        while taken(&fitted, COLUMN_GAP) > width {
            let over = taken(&fitted, COLUMN_GAP) - width;
            let least = LEAST_NAME.max(width * 2 / 5);
            if fitted.name > least {
                fitted.name = fitted.name.saturating_sub(over).max(least);
                continue;
            }
            let first = fitted.cells.first().copied().unwrap_or(0);
            let floor = LEAST_CELL.max(width / 5);
            if first > floor {
                fitted.cells[0] = first.saturating_sub(over).max(floor);
                continue;
            }
            if let Some(cell) = fitted.cells.iter().skip(1).rposition(|cell| *cell > 0) {
                fitted.cells[cell + 1] = 0;
            } else if first > LEAST_CELL && first > over {
                fitted.cells[0] = (first - over).max(LEAST_CELL);
            } else {
                fitted.name = fitted.name.saturating_sub(over);
                break;
            }
        }
        while fitted.gap < ROOMY_GAP && taken(&fitted, fitted.gap + 1) <= width {
            fitted.gap += 1;
        }
        let spare = width.saturating_sub(taken(&fitted, fitted.gap));
        fitted.name += spare.min(self.name.saturating_sub(fitted.name));
        fitted
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SetupTable {
    pub(crate) table: Rc<Table>,
    pub(crate) selected: usize,
    pub(crate) hovered: Option<usize>,
    pub(crate) resting: bool,
    pub(crate) headers: Vec<(String, usize)>,
    pub(crate) hold: Option<u16>,
    pub(crate) empty: Vec<SetupText>,
}

impl SetupTable {
    pub(super) fn natural_height(&self, tight: u8) -> u16 {
        let own = if self.table.rows.is_empty() {
            self.empty.len()
        } else {
            self.table.lines(tight == 0) + usize::from(!self.headers.is_empty())
        };
        self.hold.unwrap_or_else(|| rows(own)).max(1)
    }

    pub(super) fn least_height(&self, tight: u8) -> u16 {
        self.natural_height(tight)
            .min(LEAST_LINES[usize::from(tight.min(TIGHTEST))])
    }

    pub(super) fn paint(
        &self,
        rect: Rect,
        content_width: u16,
        buf: &mut Buffer,
        look: &Look,
        hits: &mut SetupHits,
    ) {
        hits.list = Some(rect);
        if self.table.rows.is_empty() {
            for (offset, text) in (0..rect.height).zip(&self.empty) {
                let line = text
                    .spans
                    .iter()
                    .map(|(_, words)| words.as_str())
                    .collect::<String>();
                let tone = text.spans.first().map_or(Tone::Muted, |(tone, _)| *tone);
                buf.set_string(
                    rect.x + 2,
                    rect.y + offset,
                    semantic_truncate(&line, usize::from(content_width.saturating_sub(2))),
                    Style::default().fg(look.tone(tone)),
                );
            }
            return;
        }
        let width = usize::from(content_width.saturating_sub(2).max(1));
        let columns = self.table.columns(&self.headers, width);
        let mut y = rect.y;
        if !self.headers.is_empty() && rect.height > 1 {
            self.paint_headers(rect.x + 2, y, &columns, buf, look, hits);
            y += 1;
        }
        let room = rect.bottom() - y;
        let spaced = self.table.lines(true) <= usize::from(room);
        let (start, end) = table_window(self.selected, &self.table.rows, usize::from(room));
        let body = Rect::new(rect.x, y, rect.width, room);
        super::super::render_panel_scroll_rail(
            body,
            buf,
            self.table.rows.len(),
            start,
            end - start,
            !self.resting,
        );
        for (index, row) in self.table.rows[start..end].iter().enumerate() {
            let index = start + index;
            if let Some(heading) = row.heading.as_ref().filter(|_| room > 1) {
                y += u16::from(spaced && index > 0);
                buf.set_string(
                    rect.x + 1,
                    y,
                    semantic_truncate(heading, width + 1),
                    Style::default().fg(look.muted).add_modifier(Modifier::BOLD),
                );
                y += 1;
            }
            let band = Rect::new(rect.x, y, content_width + 2, 1);
            self.paint_row(index, row, band, width, &columns, buf, look, hits);
            hits.rows.push((band, index));
            y += 1;
        }
    }

    fn paint_headers(
        &self,
        x: u16,
        y: u16,
        columns: &Columns,
        buf: &mut Buffer,
        look: &Look,
        hits: &mut SetupHits,
    ) {
        let mut at = 0;
        for (index, (label, id)) in self.headers.iter().enumerate() {
            let width = match index.checked_sub(1) {
                None => columns.name,
                Some(cell) => columns.cells.get(cell).copied().unwrap_or(0),
            };
            if width == 0 {
                continue;
            }
            let cell = Rect::new(x + rows(at), y, rows(width), 1);
            buf.set_stringn(
                cell.x,
                y,
                label,
                width,
                Style::default()
                    .fg(look.muted)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            );
            hits.headers.push((cell, *id));
            at += width + columns.gap;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_row(
        &self,
        index: usize,
        row: &TableRow,
        band: Rect,
        width: usize,
        columns: &Columns,
        buf: &mut Buffer,
        look: &Look,
        hits: &mut SetupHits,
    ) {
        let selected = index == self.selected;
        let hovered = self.hovered == Some(index);
        let ground = if selected && !self.resting {
            look.selection
        } else if selected || hovered {
            look.field
        } else {
            look.ground
        };
        if selected || hovered {
            let mut fill = Style::default().bg(ground);
            if hovered && !selected && look.plain {
                fill = fill.add_modifier(Modifier::UNDERLINED);
            }
            buf.set_style(band, fill);
        }
        if selected {
            let tone = if self.resting {
                Tone::Muted
            } else {
                Tone::Accent
            };
            buf.set_string(
                band.x,
                band.y,
                look.marker(),
                look.on(tone, ground).add_modifier(Modifier::BOLD),
            );
        }
        let x = band.x + 2;
        let bold = if selected {
            Modifier::BOLD
        } else {
            Modifier::empty()
        };
        let quiet = if selected { Tone::Normal } else { Tone::Muted };
        let toned = |tone: Tone| if tone == Tone::Muted { quiet } else { tone };
        let beyond = columns.name + columns.gap;
        if let Some((at, note)) = columns.kept_note(row, width) {
            buf.set_string(
                x + rows(at),
                band.y,
                note,
                look.on(toned(row.note_tone), ground),
            );
        }
        let free = columns.free(row, width);
        let name_room = if row.wide.is_empty() && row.cells.iter().all(String::is_empty) {
            free
        } else {
            columns.name.min(free)
        };
        buf.set_string(
            x,
            band.y,
            fit_identifier(&row.name, name_room),
            look.on(toned(row.name_tone), ground).add_modifier(bold),
        );
        if !row.wide.is_empty() {
            if free > beyond {
                buf.set_string(
                    x + rows(beyond),
                    band.y,
                    semantic_truncate(&row.wide, free - beyond),
                    look.on(quiet, ground),
                );
            }
            return;
        }
        let mut at = beyond;
        for (cell, (text, cell_width)) in row.cells.iter().zip(&columns.cells).enumerate() {
            if *cell_width == 0 {
                continue;
            }
            let spare: usize = row
                .cells
                .iter()
                .zip(&columns.cells)
                .skip(cell + 1)
                .take_while(|(text, _)| cell == 0 && text.is_empty())
                .filter(|(_, width)| **width > 0)
                .map(|(_, width)| width + columns.gap)
                .sum();
            let room = (cell_width + spare).min(free.saturating_sub(at));
            if room >= text.width() || cell == 0 && room >= LEAST_CELL {
                let tone = if cell == 0 {
                    toned(row.cell_tone)
                } else {
                    quiet
                };
                let text = if cell == 0 && row.cell_is_name {
                    fit_identifier(text, room)
                } else {
                    semantic_truncate(text, room)
                };
                let width = text.width().min(room);
                if width > 0 {
                    hits.cells
                        .push((Rect::new(x + rows(at), band.y, rows(width), 1), index, cell));
                }
                buf.set_string(x + rows(at), band.y, text, look.on(tone, ground));
            }
            at += cell_width + columns.gap;
        }
    }
}

pub(crate) fn table_window(selected: usize, rows: &[TableRow], height: usize) -> (usize, usize) {
    if rows.is_empty() || height == 0 {
        return (0, 0);
    }
    let selected = selected.min(rows.len() - 1);
    let cost = |index: usize| 1 + usize::from(height > 1 && rows[index].heading.is_some());
    let mut start = selected;
    let mut above = 0;
    while start > 0 && above + cost(start - 1) <= height.saturating_sub(cost(selected)) / 2 {
        start -= 1;
        above += cost(start);
    }
    let mut end = start;
    let mut used = 0;
    while end < rows.len() && used + cost(end) <= height {
        used += cost(end);
        end += 1;
    }
    while start > 0 && used + cost(start - 1) <= height {
        start -= 1;
        used += cost(start);
    }
    (start, end)
}

pub(crate) fn fit_identifier(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    if width < LEAST_CELL {
        return semantic_truncate(text, width);
    }
    let budget = width - 1;
    let tail_budget = (budget * 3) / 5;
    let head_budget = budget - tail_budget;
    let mut head = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let cells = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cells > head_budget {
            break;
        }
        used += cells;
        head.push(ch);
    }
    format!("{head}…{}", tail_of(text, tail_budget))
}

fn option_width(option: &SetupOption) -> usize {
    option.name.width() + 2
}

pub(super) fn options_width(options: &[SetupOption]) -> usize {
    options.iter().map(option_width).sum::<usize>() + options.len().saturating_sub(1)
}

fn paint_options(
    options: &[SetupOption],
    rect: Rect,
    filled: bool,
    buf: &mut Buffer,
    look: &Look,
    hits: &mut Vec<(Rect, usize)>,
) {
    let room = usize::from(rect.width);
    let chosen = options.iter().position(|option| option.chosen).unwrap_or(0);
    let mut start = 0;
    while start < chosen && options_width(&options[start..=chosen]) > room {
        start += 1;
    }
    let mut at = 0;
    for option in options.iter().skip(start) {
        let width = option_width(option).min(room.saturating_sub(at));
        if width < 3 || at > 0 && width < option_width(option) {
            break;
        }
        let cell = Rect::new(rect.x + rows(at), rect.y, rows(width), 1);
        let ground = if option.chosen && filled {
            look.selection
        } else {
            look.ground
        };
        let mut words = look.on(
            if option.chosen {
                Tone::Normal
            } else {
                Tone::Muted
            },
            ground,
        );
        if option.chosen {
            words = words.add_modifier(Modifier::BOLD);
            buf.set_style(cell, Style::default().bg(ground));
            buf.set_string(
                cell.x,
                cell.y,
                look.marker(),
                look.on(Tone::Accent, ground).add_modifier(Modifier::BOLD),
            );
        }
        buf.set_string(
            cell.x + 1,
            cell.y,
            semantic_truncate(&option.name, width - 2),
            words,
        );
        hits.push((cell, option.id));
        at += width + 1;
    }
}

impl SetupSearch {
    pub(super) fn paint(&self, rect: Rect, buf: &mut Buffer, look: &Look, hits: &mut SetupHits) {
        let room = usize::from(rect.width);
        let caret = if look.plain { "_" } else { "▏" };
        let accent = Style::default().fg(look.accent);
        let mut left = room;
        if !self.tabs.is_empty() {
            let wanted = options_width(&self.tabs).min(room);
            let tabs = Rect {
                x: rect.right() - rows(wanted),
                width: rows(wanted),
                ..rect
            };
            paint_options(&self.tabs, tabs, true, buf, look, &mut hits.tabs);
            left = room.saturating_sub(wanted + COLUMN_GAP);
        } else if !self.found.is_empty() {
            let found = semantic_truncate(&self.found, room / 2);
            let width = found.width();
            buf.set_string(
                rect.right() - rows(width),
                rect.y,
                found,
                Style::default().fg(look.muted),
            );
            left = room.saturating_sub(width + COLUMN_GAP);
        }
        if left < 2 {
            return;
        }
        if self.typed.is_empty() {
            if self.listening {
                buf.set_string(rect.x, rect.y, caret, accent);
            }
            let from = u16::from(self.listening);
            buf.set_string(
                rect.x + from,
                rect.y,
                semantic_truncate(&self.resting, left - usize::from(from)),
                Style::default().fg(look.muted),
            );
            return;
        }
        let typed = tail_of(&self.typed, left - 1);
        let end = rect.x + rows(typed.width());
        buf.set_string(
            rect.x,
            rect.y,
            typed,
            Style::default().fg(look.ink).add_modifier(Modifier::BOLD),
        );
        buf.set_string(end, rect.y, caret, accent);
    }
}

impl SetupChoices {
    pub(super) fn paint(&self, rect: Rect, buf: &mut Buffer, look: &Look, hits: &mut SetupHits) {
        let label = self.label.width() + COLUMN_GAP;
        let room = usize::from(rect.width);
        let shows_label = label + options_width(&self.options) <= room;
        let from = if shows_label {
            let (color, weight) = if self.focused {
                (look.accent, Modifier::BOLD)
            } else {
                (look.muted, Modifier::empty())
            };
            buf.set_string(
                rect.x,
                rect.y,
                &self.label,
                Style::default().fg(color).add_modifier(weight),
            );
            rows(label)
        } else {
            0
        };
        let options = Rect {
            x: rect.x + from,
            width: rect.width - from,
            ..rect
        };
        hits.choices = Some(rect);
        paint_options(
            &self.options,
            options,
            self.focused,
            buf,
            look,
            &mut hits.options,
        );
    }
}

impl SetupWindow {
    pub(crate) fn browse(title: impl Into<String>) -> Self {
        Self {
            widest: BROWSE_WIDTH,
            browses: true,
            ..Self::new(title)
        }
    }
}

pub(crate) fn sentence_case(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}
