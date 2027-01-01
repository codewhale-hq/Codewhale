use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Paragraph, Widget, Wrap},
};
use unicode_width::UnicodeWidthStr;

use super::{ActionHint, ModalKind, ModalThemeScope, rounded};
use crate::tui::color_compat::ascii_safe_enabled;
use crate::tui::onboarding::wrap_words;
use codewhale_palette as palette;
use codewhale_ratatui::color::{self as ink, ColorDepth};
use codewhale_ratatui::{Logo, Paint};
use codewhale_tui_kit::ui_text::semantic_truncate;

mod browse;
mod key_menu;

pub(crate) use browse::{
    SetupChoices, SetupOption, SetupSearch, SetupTable, Table, TableRow, sentence_case,
};
pub(crate) use key_menu::{KeyMenuRow, KeyMenuStep, key_menu_step, key_menu_window};

pub(crate) const WINDOW_WIDTH: u16 = 66;
const SIDE_MARGIN: u16 = 4;
const SCROLL_FLOOR: u16 = 8;
const SCROLL_FROM: usize = 6;
const TIGHTEST: u8 = 4;
const SHORTEST: u8 = TIGHTEST + 1;
const NEVER_DROPPED: u8 = SHORTEST + 1;
const NOTICE_ROWS: u16 = 4;
const ACTION_GAP: usize = 3;
const STRIP_BELOW: u16 = 20;
const MOVE_KEYS: &str = "↑↓";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Normal,
    Muted,
    Accent,
    Error,
    Warning,
    Success,
}

#[derive(Debug, Clone)]
pub(crate) struct SetupText {
    spans: Vec<(Tone, String)>,
    link: bool,
    dropped_at: u8,
    cut: Cut,
    least: u16,
    most: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    First,
    Next,
    Last,
}

impl SetupText {
    pub(crate) fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            spans: vec![(tone, text.into())],
            link: false,
            dropped_at: NEVER_DROPPED,
            cut: Cut::Next,
            least: 0,
            most: u16::MAX,
        }
    }

    pub(crate) fn then(mut self, tone: Tone, text: impl Into<String>) -> Self {
        self.spans.push((tone, text.into()));
        self
    }

    pub(crate) fn link(mut self) -> Self {
        self.link = true;
        self
    }

    pub(crate) fn if_room(mut self) -> Self {
        self.dropped_at = 2;
        self
    }

    pub(crate) fn cut_last(mut self) -> Self {
        self.cut = Cut::Last;
        self
    }

    pub(crate) fn between(mut self, least: u16, most: u16) -> Self {
        self.least = least;
        self.most = most;
        self
    }

    pub(crate) fn until_tightest(mut self) -> Self {
        self.dropped_at = TIGHTEST;
        self
    }

    fn cut_first(mut self) -> Self {
        self.cut = Cut::First;
        self
    }

    pub(crate) fn problem(text: impl Into<String>) -> Self {
        Self::new(
            Tone::Error,
            format!("{} ", codewhale_tui_kit::glyphs::FAILED),
        )
        .then(Tone::Error, text)
    }

    fn height(&self, width: u16) -> u16 {
        let line = Line::from(
            self.spans
                .iter()
                .map(|(_, text)| Span::raw(text.as_str()))
                .collect::<Vec<_>>(),
        );
        rows(
            Paragraph::new(line)
                .wrap(Wrap { trim: true })
                .line_count(width.max(1)),
        )
    }

    fn shown_height(&self, width: u16) -> u16 {
        self.height(width).max(self.least).min(self.most)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupNotice {
    pub(crate) tone: Tone,
    pub(crate) text: String,
}

impl SetupNotice {
    pub(crate) fn is_problem(&self) -> bool {
        matches!(self.tone, Tone::Error | Tone::Warning)
    }

    pub(crate) fn line(&self) -> SetupText {
        if self.tone == Tone::Error {
            SetupText::problem(self.text.as_str())
        } else {
            SetupText::new(self.tone, self.text.as_str())
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SetupField {
    pub(crate) mark: String,
    pub(crate) typed: String,
    pub(crate) resting: String,
    pub(crate) resting_tone: Tone,
    pub(crate) aside: String,
    pub(crate) refused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Choice(usize),
    Heading,
    Blank,
}

#[derive(Debug, Clone)]
pub(crate) struct SetupRow {
    kind: RowKind,
    logo: Option<Logo<'static>>,
    lead: String,
    name: String,
    short: String,
    name_tone: Tone,
    detail: String,
    status: String,
    status_tone: Tone,
    selected: bool,
    hovered: bool,
}

impl SetupRow {
    fn empty(kind: RowKind, name: String) -> Self {
        Self {
            kind,
            logo: None,
            lead: String::new(),
            name,
            short: String::new(),
            name_tone: Tone::Normal,
            detail: String::new(),
            status: String::new(),
            status_tone: Tone::Muted,
            selected: false,
            hovered: false,
        }
    }

    pub(crate) fn choice(id: usize, name: impl Into<String>, selected: bool) -> Self {
        Self {
            selected,
            ..Self::empty(RowKind::Choice(id), name.into())
        }
    }

    pub(crate) fn heading(name: impl Into<String>) -> Self {
        Self::empty(RowKind::Heading, name.into())
    }

    pub(crate) fn blank() -> Self {
        Self::empty(RowKind::Blank, String::new())
    }

    pub(crate) fn lead(mut self, lead: impl Into<String>) -> Self {
        self.lead = lead.into();
        self
    }

    pub(crate) fn short(mut self, short: impl Into<String>) -> Self {
        self.short = short.into();
        self
    }

    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub(crate) fn name_tone(mut self, tone: Tone) -> Self {
        self.name_tone = tone;
        self
    }

    pub(crate) fn status(mut self, tone: Tone, status: impl Into<String>) -> Self {
        self.status = status.into();
        self.status_tone = tone;
        self
    }

    pub(crate) fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    pub(crate) fn logo(mut self, logo: Logo<'static>) -> Self {
        self.logo = Some(logo);
        self
    }

    fn lead_width(&self, width: usize) -> usize {
        if self.logo.is_some() && width >= 32 {
            3
        } else if self.lead.is_empty() {
            0
        } else {
            self.lead.width() + 2
        }
    }

    fn status_text(&self, width: u16) -> String {
        let width = usize::from(width);
        let name = (self.lead_width(width) + self.name.width() + 2).min(width / 2);
        semantic_truncate(&self.status, width - name)
    }

    fn name_lines(&self, width: u16, tight: u8) -> Vec<String> {
        if tight >= SHORTEST && !self.short.is_empty() {
            let room = usize::from(width).saturating_sub(self.lead_width(usize::from(width)));
            return vec![semantic_truncate(&self.short, room)];
        }
        let status = self.status_text(width).width();
        let taken = self.lead_width(usize::from(width)) + if status == 0 { 0 } else { status + 2 };
        wrap_words(&self.name, usize::from(width).saturating_sub(taken))
    }

    fn detail_lines(&self, width: u16, tight: u8) -> Vec<String> {
        if self.detail.is_empty() || tight >= TIGHTEST || tight == TIGHTEST - 1 && !self.selected {
            Vec::new()
        } else {
            wrap_words(
                &self.detail,
                usize::from(width).saturating_sub(self.lead_width(usize::from(width))),
            )
        }
    }

    fn height(&self, width: u16, tight: u8) -> u16 {
        match self.kind {
            RowKind::Blank => u16::from(tight == 0),
            RowKind::Heading => 1,
            RowKind::Choice(_) => {
                rows(self.name_lines(width, tight).len() + self.detail_lines(width, tight).len())
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Part {
    Gap,
    Space,
    Text(SetupText),
    Field(SetupField),
    Search(SetupSearch),
    Choices(SetupChoices),
    List(Vec<SetupRow>),
    Table(SetupTable),
    Shelf(u16),
}

#[derive(Debug, Default)]
pub(crate) struct SetupHits {
    pub(crate) title: Option<Rect>,
    pub(crate) shelf: Option<Rect>,
    pub(crate) rows: Vec<(Rect, usize)>,
    pub(crate) link: Option<Rect>,
    pub(crate) list: Option<Rect>,
    pub(crate) choices: Option<Rect>,
    pub(crate) headers: Vec<(Rect, usize)>,
    pub(crate) tabs: Vec<(Rect, usize)>,
    pub(crate) options: Vec<(Rect, usize)>,
    pub(crate) actions: Vec<(Rect, usize)>,
}

pub(crate) struct SetupWindow {
    title: String,
    short_title: String,
    aside: String,
    parts: Vec<Part>,
    actions: Vec<ActionHint>,
    widest: u16,
    browses: bool,
    custom_table: bool,
    logo: Option<Logo<'static>>,
}

struct Look {
    ground: Color,
    ink: Color,
    muted: Color,
    accent: Color,
    error: Color,
    warning: Color,
    success: Color,
    border: Color,
    light: Color,
    selection: Color,
    field: Color,
    plain: bool,
}

struct Plan {
    tight: u8,
    footer: u16,
    height: u16,
    list_height: u16,
    heights: Vec<u16>,
}

fn rows(count: usize) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX)
}

fn color_or(color: Color, fallback: Color) -> Color {
    if color == Color::Reset {
        fallback
    } else {
        color
    }
}

impl Look {
    fn current() -> Self {
        let paint = super::ACTIVE_MODAL_THEME.with(std::cell::Cell::get);
        let theme = paint.theme.unwrap_or(palette::UI_THEME);
        let ground = rounded::resolved_surface_bg(&theme);
        let selection = color_or(theme.selection_bg, palette::SELECTION_BG);
        let readable = |color: Color, fallback: Color| {
            palette::enforce_contrast(color_or(color, fallback), ground, palette::AA_BODY_CONTRAST)
        };
        let fill_shows = match paint.caps.map(|caps| caps.depth) {
            Some(ColorDepth::Monochrome | ColorDepth::Ansi16) => false,
            Some(ColorDepth::Ansi256) => {
                palette::adapt_bg(selection, palette::ColorDepth::Ansi256)
                    != palette::adapt_bg(ground, palette::ColorDepth::Ansi256)
            }
            Some(ColorDepth::TrueColor) | None => true,
        };
        Self {
            ground,
            ink: readable(theme.text_body, palette::TEXT_PRIMARY),
            muted: readable(theme.text_muted, palette::TEXT_MUTED),
            accent: readable(theme.accent_primary, palette::WHALE_ACTION),
            error: readable(theme.error_fg, palette::STATUS_ERROR),
            warning: readable(theme.warning, palette::STATUS_WARNING),
            success: readable(theme.success, palette::STATUS_SUCCESS),
            border: color_or(theme.border, palette::BORDER_COLOR),
            light: color_or(theme.accent_secondary, palette::WHALE_ACTION),
            selection,
            field: color_or(theme.elevated_bg, palette::SURFACE_ELEVATED),
            plain: ascii_safe_enabled() || !fill_shows || theme.selection_bg == Color::Reset,
        }
    }

    fn marker(&self) -> &'static str {
        if self.plain {
            codewhale_tui_kit::glyphs::selection_marker(true)
        } else {
            "▌"
        }
    }

    fn tone(&self, tone: Tone) -> Color {
        match tone {
            Tone::Normal => self.ink,
            Tone::Muted => self.muted,
            Tone::Accent => self.accent,
            Tone::Error => self.error,
            Tone::Warning => self.warning,
            Tone::Success => self.success,
        }
    }

    fn on(&self, tone: Tone, ground: Color) -> Style {
        Style::default().fg(palette::enforce_contrast(
            self.tone(tone),
            ground,
            palette::AA_BODY_CONTRAST,
        ))
    }
}

fn action_lines(actions: &[ActionHint], width: u16, tight: u8) -> Vec<Vec<(usize, &ActionHint)>> {
    let mut lines: Vec<Vec<(usize, &ActionHint)>> = Vec::new();
    let mut used = 0;
    for (index, action) in actions.iter().enumerate() {
        if tight >= TIGHTEST - 1 && action.key.starts_with(MOVE_KEYS) {
            continue;
        }
        let wanted = action.width();
        let fits = used + ACTION_GAP + wanted <= usize::from(width);
        match lines.last_mut() {
            Some(line) if fits => {
                line.push((index, action));
                used += ACTION_GAP + wanted;
            }
            _ => {
                lines.push(vec![(index, action)]);
                used = wanted;
            }
        }
    }
    lines
}

fn tail_of(text: &str, width: usize) -> String {
    let mut kept = Vec::new();
    let mut used = 0;
    for ch in text.chars().rev() {
        let mut bytes = [0; 4];
        let cells = ch.encode_utf8(&mut bytes).width();
        if used + cells > width {
            break;
        }
        used += cells;
        kept.push(ch);
    }
    kept.iter().rev().collect()
}

fn aside_lines(text: &str, width: usize, tight: u8) -> Vec<String> {
    if text.width() <= width {
        return vec![text.to_string()];
    }
    if tight >= 2 {
        return vec![format!("…{}", tail_of(text, width.saturating_sub(1)))];
    }
    let mut lines = Vec::new();
    let mut rest = text;
    while rest.width() > width {
        let mut used = 0;
        let fits = rest
            .char_indices()
            .find(|(_, ch)| {
                used += ch.encode_utf8(&mut [0; 4]).width();
                used > width
            })
            .map_or(rest.len(), |(at, _)| at);
        let cut = rest[..fits]
            .rfind(['/', '\\', ' '])
            .filter(|at| *at > 0)
            .map_or(fits, |at| at + 1);
        if cut == 0 {
            break;
        }
        lines.push(rest[..cut].to_string());
        rest = &rest[cut..];
    }
    lines.push(rest.to_string());
    lines
}

pub(crate) fn dim_behind(area: Rect, window: Rect, buf: &mut Buffer) {
    let paint = super::ACTIVE_MODAL_THEME.with(std::cell::Cell::get);
    let Some(caps) = paint.caps else {
        return;
    };
    let theme = paint.theme.unwrap_or(palette::UI_THEME);
    let id = palette::ThemeId::from_name(theme.name).unwrap_or(palette::ThemeId::System);
    let panel = rounded::resolved_surface_bg(&theme);
    let pale = ink::relative_luminance(panel).is_some_and(|light| light >= 0.5);
    for position in area.intersection(buf.area).positions() {
        if window.contains(position) {
            continue;
        }
        let cell = &mut buf[position];
        // A one-cell gutter would expose a single letter of the transcript
        // or editor behind a nearly full-width picker. Keep only its ground.
        if area.width.saturating_sub(window.width) <= 2
            && (window.y..window.bottom()).contains(&position.y)
        {
            cell.set_char(' ');
        }
        if caps.depth != ColorDepth::TrueColor {
            cell.modifier.insert(Modifier::DIM);
            continue;
        }
        let ground = palette::adapt_bg_for_palette_mode(
            palette::adapt_bg_for_theme(cell.bg, id, &theme),
            theme.mode,
        );
        if !matches!(ground, Color::Rgb(..)) {
            cell.modifier.insert(Modifier::DIM);
            continue;
        }
        let text = palette::adapt_fg_for_palette_mode(
            palette::adapt_fg_for_theme(color_or(cell.fg, theme.text_body), id, &theme),
            ground,
            theme.mode,
        );
        let ground = if pale {
            ink::mix_oklab(ground, panel, 0.45)
        } else {
            ink::depth_shade(ground, 0.34)
        };
        cell.set_bg(ground);
        cell.set_fg(ink::mix_oklab(text, ground, 0.55));
    }
}

impl SetupWindow {
    pub(crate) fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            short_title: String::new(),
            aside: String::new(),
            parts: Vec::new(),
            actions: Vec::new(),
            widest: WINDOW_WIDTH,
            browses: false,
            custom_table: false,
            logo: None,
        }
    }

    pub(crate) fn aside(mut self, aside: impl Into<String>) -> Self {
        self.aside = aside.into();
        self
    }

    pub(crate) fn short_title(mut self, title: impl Into<String>) -> Self {
        self.short_title = title.into();
        self
    }

    pub(crate) fn logo(mut self, logo: Logo<'static>) -> Self {
        self.logo = Some(logo);
        self
    }

    pub(crate) fn custom_table(&mut self, area: Rect) -> u16 {
        self.custom_table = true;
        let width = self.width_in(area);
        Self::content_width(width) + Self::side(width)
    }

    pub(crate) fn shelf(&mut self, height: u16) {
        self.parts.push(Part::Shelf(height));
    }

    pub(crate) fn text(&mut self, text: SetupText) {
        self.parts.push(Part::Text(text));
    }

    pub(crate) fn notice(&mut self, notice: Option<&SetupNotice>) {
        if let Some(notice) = notice {
            self.text(notice.line().cut_first());
            self.gap();
        }
    }

    pub(crate) fn gap(&mut self) {
        if !matches!(self.parts.last(), None | Some(Part::Gap)) {
            self.parts.push(Part::Gap);
        }
    }

    pub(crate) fn space(&mut self) {
        self.parts.push(Part::Space);
    }

    pub(crate) fn search(&mut self, search: SetupSearch) {
        self.parts.push(Part::Search(search));
    }

    pub(crate) fn choices(&mut self, choices: SetupChoices) {
        self.parts.push(Part::Choices(choices));
    }

    pub(crate) fn table(&mut self, table: SetupTable) {
        self.parts.push(Part::Table(table));
    }

    pub(crate) fn field(&mut self, field: SetupField) {
        self.parts.push(Part::Field(field));
    }

    pub(crate) fn list(&mut self, rows: Vec<SetupRow>) {
        self.parts.push(Part::List(rows));
    }

    pub(crate) fn actions(&mut self, actions: Vec<ActionHint>) {
        self.actions = actions;
    }

    fn side(width: u16) -> u16 {
        if width >= 60 { 3 } else { 2 }
    }

    fn content_width(width: u16) -> u16 {
        width.saturating_sub(2 * Self::side(width)).max(1)
    }

    fn row_width(width: u16) -> u16 {
        Self::content_width(width).saturating_sub(2).max(1)
    }

    fn title_lines(&self, content: u16, tight: u8) -> Vec<(Tone, String)> {
        let content = usize::from(content);
        if tight >= SHORTEST {
            let title = if self.title.width() <= content {
                &self.title
            } else {
                &self.short_title
            };
            let title = (Tone::Normal, semantic_truncate(title, content));
            let aside = (!self.aside.is_empty() && !self.has_notice()).then(|| {
                let aside = aside_lines(&self.aside, content, tight).remove(0);
                (Tone::Muted, aside)
            });
            return std::iter::once(title).chain(aside).collect();
        }
        if self.title.width() + 2 + self.aside.width() <= content || self.aside.is_empty() {
            return wrap_words(&self.title, content)
                .into_iter()
                .map(|line| (Tone::Normal, line))
                .collect();
        }
        let title = wrap_words(&self.title, content)
            .into_iter()
            .map(|line| (Tone::Normal, line));
        let aside = aside_lines(&self.aside, content, tight)
            .into_iter()
            .map(|line| (Tone::Muted, line));
        title.chain(aside).collect()
    }

    fn part_height(part: &Part, width: u16, tight: u8) -> u16 {
        match part {
            Part::Gap => u16::from(tight == 0),
            Part::Space => u16::from(tight < 2),
            Part::Search(_) | Part::Choices(_) => 1,
            Part::Table(table) => table.natural_height(tight),
            Part::Shelf(height) => *height,
            Part::Text(text) if tight >= text.dropped_at => 0,
            Part::Text(text) => {
                let mut height = text.shown_height(Self::content_width(width));
                if tight == TIGHTEST && text.least > 0 {
                    height = height.min(2);
                }
                if text.cut == Cut::First && tight >= 2 {
                    height.min(NOTICE_ROWS)
                } else {
                    height
                }
            }
            Part::Field(_) => {
                if tight >= 2 {
                    1
                } else {
                    2
                }
            }
            Part::List(list) => list
                .iter()
                .map(|row| row.height(Self::row_width(width), tight))
                .sum(),
        }
    }

    fn title_size(&self, content: u16, tight: u8) -> (u16, u16) {
        let marked =
            self.logo.is_some() && content >= 40 && (tight == 0 || self.custom_table && tight <= 2);
        let width = content.saturating_sub(if marked { 10 } else { 0 });
        let height = rows(self.title_lines(width, tight).len());
        (width, if marked { height.max(4) } else { height })
    }

    fn chrome_height(&self, width: u16, tight: u8) -> u16 {
        2 + self.title_size(Self::content_width(width), tight).1 + if tight == 0 { 2 } else { 0 }
    }

    fn has_notice(&self) -> bool {
        self.parts
            .iter()
            .any(|part| matches!(part, Part::Text(text) if text.cut == Cut::First))
    }

    fn shortens(&self) -> bool {
        !self.short_title.is_empty()
    }

    fn has_long_list(&self) -> bool {
        self.parts.iter().any(|part| {
            matches!(part, Part::List(list) if list
                .iter()
                .filter(|row| matches!(row.kind, RowKind::Choice(_)))
                .count() > SCROLL_FROM)
        })
    }

    fn cut_text(&self, heights: &mut [u16], mut over: u16) {
        for (cut, least) in [
            (Cut::First, 1),
            (Cut::Next, 1),
            (Cut::Next, 0),
            (Cut::Last, 1),
            (Cut::First, u16::from(self.shortens())),
            (Cut::Last, 0),
        ] {
            for (part, height) in self.parts.iter().zip(heights.iter_mut()).rev() {
                if matches!(part, Part::Text(text) if text.cut == cut) {
                    let taken = height.saturating_sub(least).min(over);
                    *height -= taken;
                    over -= taken;
                }
            }
        }
    }

    fn plan_at(&self, width: u16, room: u16, tight: u8) -> (Plan, bool) {
        let mut heights: Vec<u16> = self
            .parts
            .iter()
            .map(|part| Self::part_height(part, width, tight))
            .collect();
        let list = self
            .parts
            .iter()
            .zip(&heights)
            .filter(|(part, _)| matches!(part, Part::List(_) | Part::Table(_) | Part::Shelf(_)))
            .fold(0u16, |sum, (_, height)| sum.saturating_add(*height));
        let mut chrome = self.chrome_height(width, tight);
        let mut footer = rows(action_lines(&self.actions, Self::content_width(width), tight).len());
        if tight >= SHORTEST && chrome + list + footer + u16::from(self.has_notice()) > room {
            footer = 0;
        }
        chrome += footer;
        let total = |heights: &[u16]| {
            heights
                .iter()
                .fold(chrome, |sum, height| sum.saturating_add(*height))
        };
        let table = self.parts.iter().find_map(|part| match part {
            Part::Table(table) => Some(table.least_height(tight)),
            Part::Shelf(height) => {
                Some((*height).min([17, 13, 9, 5, 3][usize::from(tight.min(TIGHTEST))]))
            }
            _ => None,
        });
        let long_list = self.has_long_list();
        let mut wanted = total(&heights);
        if tight >= TIGHTEST && table.is_none() && !long_list && wanted > room {
            self.cut_text(&mut heights, wanted - room);
            wanted = total(&heights);
        }
        let fixed = wanted.saturating_sub(list);
        let least = if let Some(table) = table {
            fixed.saturating_add(table)
        } else if long_list {
            fixed.saturating_add(list.min(SCROLL_FLOOR))
        } else {
            wanted
        };
        let height = wanted.min(room);
        let plan = Plan {
            tight,
            footer,
            height,
            list_height: height.saturating_sub(fixed).max(u16::from(list > 0)),
            heights,
        };
        (plan, least <= room)
    }

    fn plan(&self, width: u16, room: u16) -> Plan {
        for tight in 0..TIGHTEST {
            let (plan, fits) = self.plan_at(width, room, tight);
            if fits {
                return plan;
            }
        }
        let (plan, fits) = self.plan_at(width, room, TIGHTEST);
        if fits || !self.shortens() {
            plan
        } else {
            self.plan_at(width, room, SHORTEST).0
        }
    }

    fn width_in(&self, area: Rect) -> u16 {
        if area.width >= self.widest + SIDE_MARGIN {
            self.widest
        } else if area.width >= WINDOW_WIDTH + SIDE_MARGIN {
            area.width - 2
        } else {
            area.width
        }
    }

    fn room_in(area: Rect) -> u16 {
        if area.height >= 24 {
            area.height - 2
        } else {
            area.height
        }
    }

    fn plan_in(&self, area: Rect) -> Plan {
        let width = self.width_in(area);
        let plan = self.plan(width, Self::room_in(area));
        if plan.tight < if self.browses { 1 } else { 2 } {
            plan
        } else {
            self.plan(width, area.height)
        }
    }

    pub(crate) fn table_width(&self, area: Rect) -> usize {
        usize::from(
            Self::content_width(self.width_in(area))
                .saturating_sub(2)
                .max(1),
        )
    }

    pub(crate) fn region(&self, area: Rect) -> Rect {
        let width = self.width_in(area);
        let height = self.plan_in(area).height;
        Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        )
    }

    pub(crate) fn render_with_details(
        &self,
        area: Rect,
        buf: &mut Buffer,
        page: &mut usize,
    ) -> SetupHits {
        let area = area.intersection(buf.area);
        let room = usize::from(area.height.saturating_sub(self.choice_count()));
        if *page > 0 && room > 0 && area.width >= 8 {
            let width = usize::from(area.width);
            let mut lines = wrap_words(&self.aside, width);
            for part in &self.parts {
                if let Part::Text(text) = part {
                    let words: String =
                        text.spans.iter().map(|(_, words)| words.as_str()).collect();
                    lines.extend(wrap_words(&words, width));
                }
            }
            let hint = usize::from(room > 1 && width >= 12);
            let per_page = room - hint;
            let start = (*page - 1).saturating_mul(per_page);
            if start < lines.len() {
                let look = Look::current();
                let mut hits = SetupHits::default();
                self.render_strip(area, buf, &look, &mut hits);
                let text = Rect {
                    height: room as u16,
                    ..area
                };
                Clear.render(text, buf);
                buf.set_style(text, Style::default().bg(look.ground).fg(look.ink));
                let style = Style::default().fg(look.ink);
                for (y, line) in (text.y..text.bottom() - hint as u16).zip(&lines[start..]) {
                    buf.set_stringn(text.x, y, line, width, style);
                }
                if hint > 0 {
                    buf.set_string(
                        text.x,
                        text.bottom() - 1,
                        "PgUp  PgDn",
                        style.fg(look.accent),
                    );
                }
                return hits;
            }
        }
        *page = 0;
        self.render(area, buf)
    }

    pub(crate) fn render(&self, area: Rect, buf: &mut Buffer) -> SetupHits {
        let area = area.intersection(buf.area);
        let mut hits = SetupHits::default();
        if area.height < 3 || area.width < 4 || area.width < 8 && !self.shortens() {
            return hits;
        }
        let look = Look::current();
        if self.shortens() && area.width < 8 {
            self.render_strip(area, buf, &look, &mut hits);
            return hits;
        }
        let window = self.region(area);
        let plan = self.plan_in(area);
        if self.shortens() && self.outgrows(area, &plan) {
            self.render_strip(area, buf, &look, &mut hits);
            return hits;
        }
        Self::paint_panel(area, window, buf, &look);
        if self.shortens() && plan.tight >= TIGHTEST && window.width >= STRIP_BELOW {
            buf.set_string(
                window.right() - 8,
                window.bottom() - 1,
                " PgDn ",
                Style::default().fg(look.accent),
            );
        }

        let side = Self::side(window.width);
        let content = Rect::new(
            window.x + side,
            window.y + 1,
            Self::content_width(window.width),
            window.height.saturating_sub(2),
        );
        let actions = action_lines(&self.actions, content.width, plan.tight);
        let footer = plan.footer.min(content.height);
        let body_bottom = content.bottom() - footer;
        let (title_width, title_height) = self.title_size(content.width, plan.tight);
        let title_height = title_height.min(body_bottom.saturating_sub(content.y));
        let mut title = Rect::new(
            content.right() - title_width,
            content.y,
            title_width,
            title_height,
        );
        if let Some(logo) = &self.logo
            && title_width < content.width
            && title_height >= 4
        {
            logo.paint(
                Rect::new(content.x, content.y, 8, 4),
                buf,
                &crate::tui::ocean::modal_theme(),
            );
            let lines = rows(self.title_lines(title.width, plan.tight).len());
            title.y += title_height.saturating_sub(lines) / 2;
            title.height = lines.min(title_height);
        }
        self.paint_title(title, title.bottom(), plan.tight, buf, &look);
        if !title.is_empty() {
            hits.title = Some(title);
        }
        let mut y = content.y + title_height;
        if plan.tight == 0 {
            y += 1;
        }
        for (part, height) in self.parts.iter().zip(&plan.heights) {
            let height = match part {
                Part::List(_) | Part::Table(_) | Part::Shelf(_) => plan.list_height,
                _ => *height,
            }
            .min(body_bottom.saturating_sub(y));
            if height == 0 {
                continue;
            }
            let rect = Rect::new(content.x, y, content.width, height);
            match part {
                Part::Gap | Part::Space => {}
                Part::Search(search) => search.paint(rect, buf, &look, &mut hits),
                Part::Choices(choices) => choices.paint(rect, buf, &look, &mut hits),
                Part::Shelf(_) => hits.shelf = Some(rect),
                Part::Table(_) if self.custom_table => {
                    hits.list = Some(Self::list_rect(rect, side));
                }
                Part::Table(table) => {
                    table.paint(
                        Self::list_rect(rect, side),
                        content.width,
                        buf,
                        &look,
                        &mut hits,
                    );
                }
                Part::Text(text) => {
                    let line = Line::from(
                        text.spans
                            .iter()
                            .map(|(tone, words)| {
                                Span::styled(words.as_str(), Style::default().fg(look.tone(*tone)))
                            })
                            .collect::<Vec<_>>(),
                    );
                    Paragraph::new(line)
                        .wrap(Wrap { trim: true })
                        .render(rect, buf);
                    if text.height(rect.width) > rect.height {
                        let (mut x, y) = (rect.right() - 1, rect.bottom() - 1);
                        if x > rect.x && buf[(x - 1, y)].symbol().width() > 1 {
                            buf[(x, y)].set_symbol(" ");
                            x -= 1;
                        }
                        buf[(x, y)].set_symbol("…").set_fg(look.muted);
                    }
                    if text.link {
                        hits.link = Some(rect);
                    }
                }
                Part::Field(field) => Self::paint_field(field, rect, buf, &look),
                Part::List(list) => {
                    Self::paint_list(
                        list,
                        Self::list_rect(rect, side),
                        content.width,
                        plan.tight,
                        buf,
                        &look,
                        &mut hits,
                    );
                }
            }
            y += height;
        }
        Self::paint_actions(&actions, content, footer, buf, &look, &mut hits);
        hits
    }

    fn outgrows(&self, area: Rect, plan: &Plan) -> bool {
        let content = Self::content_width(self.width_in(area));
        plan.tight >= SHORTEST
            && (area.width < STRIP_BELOW
                || self.chrome_height(area.width, SHORTEST)
                    + self.choice_count()
                    + u16::from(self.has_notice())
                    > area.height
                || content < 8)
    }

    fn choice_count(&self) -> u16 {
        rows(self.choices_shown().count())
    }

    fn choices_shown(&self) -> impl Iterator<Item = (usize, &SetupRow)> {
        self.parts
            .iter()
            .filter_map(|part| match part {
                Part::List(list) => Some(list),
                _ => None,
            })
            .flatten()
            .filter_map(|row| match row.kind {
                RowKind::Choice(id) => Some((id, row)),
                _ => None,
            })
    }

    fn render_strip(&self, area: Rect, buf: &mut Buffer, look: &Look, hits: &mut SetupHits) {
        Clear.render(area, buf);
        buf.set_style(area, Style::default().bg(look.ground).fg(look.ink));
        let choices = self.choice_count().min(area.height);
        let mut heads = self.title_lines(area.width, SHORTEST);
        if let Some(Part::Text(text)) = self
            .parts
            .iter()
            .find(|part| matches!(part, Part::Text(text) if text.cut == Cut::First))
        {
            let words: String = text.spans.iter().map(|(_, words)| words.as_str()).collect();
            let tone = text.spans.last().map_or(Tone::Normal, |(tone, _)| *tone);
            let line = semantic_truncate(&words, usize::from(area.width));
            heads.insert(usize::from(area.height > choices + 1), (tone, line));
        }
        let top = area.height - choices;
        for (y, (tone, line)) in (area.y..area.y + top).zip(heads) {
            let style = Style::default().fg(look.tone(tone));
            buf.set_stringn(area.x, y, line, usize::from(area.width), style);
        }
        for (y, (id, row)) in (area.y + top..area.bottom()).zip(self.choices_shown()) {
            let ground = if row.selected {
                look.selection
            } else {
                look.ground
            };
            let band = Rect::new(area.x, y, area.width, 1);
            buf.set_style(band, Style::default().bg(ground));
            let mark = if row.selected { look.marker() } else { " " };
            let accent = look.on(Tone::Accent, ground).add_modifier(Modifier::BOLD);
            let (x, _) = buf.set_stringn(area.x, y, mark, 1, accent);
            let (x, _) = buf.set_stringn(x, y, &row.lead, 1, accent);
            let room = usize::from(area.right().saturating_sub(x + 1));
            let name = semantic_truncate(&row.short, room);
            buf.set_string(x + 1, y, name, look.on(row.name_tone, ground));
            hits.rows.push((band, id));
        }
    }

    fn list_rect(rect: Rect, side: u16) -> Rect {
        Rect {
            x: rect.x - 1,
            width: rect.width + side,
            ..rect
        }
    }

    fn paint_panel(area: Rect, window: Rect, buf: &mut Buffer, look: &Look) {
        dim_behind(area, window, buf);
        rounded::paint_room_shadow(area, window, buf);
        Clear.render(window, buf);
        let block = rounded::rounded_block_with_colors(look.border, look.ink, look.ground);
        let inner = block.inner(window);
        block.render(window, buf);
        let _water = ModalThemeScope::for_view(ModalKind::ProviderPicker, area);
        super::paint_settings_surface(inner, buf, look.ground);
        ink::paint_sculpted_border_colors(
            window,
            buf,
            look.border,
            look.light,
            look.ground,
            ascii_safe_enabled(),
        );
    }

    fn paint_title(
        &self,
        content: Rect,
        bottom: u16,
        tight: u8,
        buf: &mut Buffer,
        look: &Look,
    ) -> u16 {
        let lines = self.title_lines(content.width, tight);
        let aside_shares_row = !lines.iter().any(|(tone, _)| *tone == Tone::Muted);
        let mut y = content.y;
        for (tone, line) in lines {
            if y >= bottom {
                return y;
            }
            let style = Style::default().fg(look.tone(tone));
            let style = if tone == Tone::Normal {
                style.add_modifier(Modifier::BOLD)
            } else {
                style
            };
            buf.set_stringn(content.x, y, line, usize::from(content.width), style);
            y += 1;
        }
        let aside = rows(self.aside.width());
        if aside_shares_row
            && aside > 0
            && self.title.width() + 2 + self.aside.width() <= usize::from(content.width)
            && content.y < bottom
        {
            buf.set_string(
                content.right() - aside,
                content.y,
                &self.aside,
                Style::default().fg(look.muted),
            );
        }
        y
    }

    fn paint_field(field: &SetupField, rect: Rect, buf: &mut Buffer, look: &Look) {
        let row = Rect { height: 1, ..rect };
        let underlined = rect.height < 2;
        let mut fill = Style::default().bg(look.field);
        if underlined {
            fill = fill.add_modifier(Modifier::UNDERLINED);
        }
        buf.set_style(row, fill);
        let caret = "▏";
        let accent = look.on(Tone::Accent, look.field);
        let bold = Modifier::BOLD;
        let mut spans = vec![Span::raw(" ")];
        if !field.mark.is_empty() {
            spans.push(Span::styled(
                format!("{} ", field.mark),
                look.on(Tone::Muted, look.field),
            ));
        }
        let aside = rows(field.aside.width());
        let reserved = 4 + field.mark.width() + usize::from(aside);
        if field.typed.is_empty() {
            spans.push(Span::styled(caret, accent));
            spans.push(Span::styled(
                field.resting.as_str(),
                look.on(field.resting_tone, look.field),
            ));
        } else {
            spans.push(Span::styled(
                tail_of(
                    &field.typed,
                    usize::from(row.width).saturating_sub(reserved),
                ),
                look.on(Tone::Normal, look.field).add_modifier(bold),
            ));
            spans.push(Span::styled(caret, accent));
        }
        Paragraph::new(Line::from(spans)).render(row, buf);
        if aside > 0 && aside + 2 < row.width {
            buf.set_string(
                row.right() - aside - 1,
                row.y,
                &field.aside,
                look.on(Tone::Muted, look.field),
            );
        }
        if !underlined {
            let rule = if ascii_safe_enabled() { "-" } else { "▔" };
            let color = if field.refused {
                look.error
            } else {
                look.accent
            };
            for x in rect.left()..rect.right() {
                buf[(x, rect.y + 1)].set_symbol(rule).set_fg(color);
            }
        }
    }

    fn first_shown(list: &[SetupRow], width: u16, tight: u8, room: u16) -> usize {
        let selected = list.iter().position(|row| row.selected).unwrap_or(0);
        let through = |start: usize| {
            list[start..=selected]
                .iter()
                .map(|row| row.height(width, tight))
                .sum::<u16>()
        };
        let mut start = 0;
        while start < selected && through(start) > room {
            start += 1;
        }
        if start > 0 && list[start - 1].kind == RowKind::Heading && through(start - 1) <= room {
            start -= 1;
        }
        start
    }

    fn paint_list(
        list: &[SetupRow],
        rect: Rect,
        content_width: u16,
        tight: u8,
        buf: &mut Buffer,
        look: &Look,
        hits: &mut SetupHits,
    ) {
        let width = content_width.saturating_sub(2).max(1);
        let total = list.iter().map(|row| row.height(width, tight)).sum::<u16>();
        let start = if total > rect.height {
            Self::first_shown(list, width, tight, rect.height)
        } else {
            0
        };
        let above = list[..start]
            .iter()
            .map(|row| row.height(width, tight))
            .sum::<u16>();
        super::render_panel_scroll_rail(
            rect,
            buf,
            usize::from(total),
            usize::from(above),
            usize::from(rect.height),
            true,
        );
        let mut y = rect.y;
        for row in &list[start..] {
            let height = row
                .height(width, tight)
                .min(rect.bottom().saturating_sub(y));
            if height == 0 {
                if y >= rect.bottom() {
                    break;
                }
                continue;
            }
            let band = Rect::new(rect.x, y, content_width + 2, height);
            Self::paint_row(row, band, width, tight, buf, look);
            if let RowKind::Choice(id) = row.kind {
                hits.rows.push((band, id));
            }
            y += height;
        }
    }

    fn paint_row(row: &SetupRow, band: Rect, width: u16, tight: u8, buf: &mut Buffer, look: &Look) {
        let x = band.x + 2;
        let ground = if row.selected {
            look.selection
        } else if row.hovered {
            look.field
        } else {
            look.ground
        };
        if row.selected {
            buf.set_style(band, Style::default().bg(look.selection));
            let marked = if look.plain { 1 } else { band.height };
            for y in band.top()..band.top() + marked {
                buf.set_string(
                    band.x,
                    y,
                    look.marker(),
                    look.on(Tone::Accent, ground).add_modifier(Modifier::BOLD),
                );
            }
        } else if row.hovered {
            let mut hover = Style::default().bg(look.field);
            if look.plain {
                hover = hover.add_modifier(Modifier::UNDERLINED);
            }
            buf.set_style(band, hover);
        }
        if row.kind == RowKind::Heading {
            buf.set_stringn(
                x,
                band.y,
                &row.name,
                usize::from(width),
                Style::default().fg(look.muted),
            );
            return;
        }
        let lead = rows(row.lead_width(usize::from(width)));
        if let Some(logo) = &row.logo
            && lead == 3
        {
            logo.paint(
                Rect::new(x, band.y, 2, 1),
                buf,
                &crate::tui::ocean::modal_theme(),
            );
        } else if lead > 0 {
            buf.set_string(
                x,
                band.y,
                &row.lead,
                look.on(Tone::Accent, ground).add_modifier(Modifier::BOLD),
            );
        }
        let mut name_style = look.on(row.name_tone, ground);
        if row.selected {
            name_style = name_style.add_modifier(Modifier::BOLD);
        }
        let detail_style = look.on(Tone::Muted, ground);
        let lines = row
            .name_lines(width, tight)
            .into_iter()
            .map(|line| (line, name_style))
            .chain(
                row.detail_lines(width, tight)
                    .into_iter()
                    .map(|line| (line, detail_style)),
            );
        for (offset, (line, style)) in (0..band.height).zip(lines) {
            buf.set_stringn(
                x + lead,
                band.y + offset,
                line,
                usize::from(width.saturating_sub(lead)),
                style,
            );
        }
        let status = row.status_text(width);
        if !status.is_empty() {
            let tone = if row.selected && row.status_tone == Tone::Muted {
                Tone::Normal
            } else {
                row.status_tone
            };
            buf.set_string(
                x + width.saturating_sub(rows(status.width())),
                band.y,
                status,
                look.on(tone, ground),
            );
        }
    }

    fn paint_actions(
        lines: &[Vec<(usize, &ActionHint)>],
        content: Rect,
        footer: u16,
        buf: &mut Buffer,
        look: &Look,
        hits: &mut SetupHits,
    ) {
        let top = content.bottom() - footer;
        for (offset, line) in (0..footer).zip(lines) {
            let mut spans = Vec::new();
            let row = Rect::new(content.x, top + offset, content.width, 1);
            let mut at = 0;
            for (index, action) in line {
                if !spans.is_empty() {
                    spans.push(Span::raw(" ".repeat(ACTION_GAP)));
                    at += ACTION_GAP;
                }
                let hit = Rect {
                    x: row.x + rows(at),
                    width: rows(action.width()),
                    ..row
                };
                hits.actions.push((hit.intersection(row), *index));
                at += action.width();
                let key = if *index == 0 && action.key != "Esc" {
                    look.accent
                } else {
                    look.ink
                };
                spans.push(Span::styled(
                    &*action.key,
                    Style::default().fg(key).add_modifier(Modifier::BOLD),
                ));
                spans.push(Span::styled(
                    format!(" {}", action.label),
                    Style::default().fg(look.muted),
                ));
            }
            Paragraph::new(Line::from(spans)).render(row, buf);
        }
    }
}

#[cfg(test)]
mod tests;
