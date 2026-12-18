//! Progress from reported counts, never from an animation or elapsed time.
//!
//! [`CountBar`] says how many of how many in words (`3 of 5 phases`), because
//! the count is the fact. A bar beside it is optional ink and is drawn only
//! when the total is known:
//!
//! - no percentage, no time-remaining estimate, no smoothing: the bar fills
//!   in eighth cells (whole cells in ASCII), never reaches full before
//!   `done` reaches `total`, and never shows work that has not happened;
//! - when `done` passes `total` the words keep the real numbers (`7 of 5`);
//!   only the painted fill is clamped;
//! - when the total is unknown there is no bar at all, and the words say so
//!   (`12 files so far, total unknown`) instead of guessing a fraction.
//!
//! The state (and so the mark and word) comes from the host; the bar never
//! infers "done" from the counts.

use std::borrow::Cow;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    symbols::block,
    text::{Line, Span},
    widgets::Widget,
};

use crate::{
    Paint, Role, State, StateWords, StatusMark, Theme, color, detect::Appearance, glyphs, text,
};

/// Words a count bar prints. `Default` is English.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountBarWords {
    /// The word beside the mark.
    pub states: StateWords,
    /// `12 files so far, total unknown`: what follows the count.
    pub unknown_total: Cow<'static, str>,
    /// `3 of 5 phases`.
    pub of: Cow<'static, str>,
    /// `12 files so far`.
    pub so_far: Cow<'static, str>,
}

impl Default for CountBarWords {
    fn default() -> Self {
        Self {
            states: StateWords::default(),
            unknown_total: Cow::Borrowed("total unknown"),
            of: Cow::Borrowed("of"),
            so_far: Cow::Borrowed("so far"),
        }
    }
}

/// `● Working  3 of 5 phases  [██████░░░░░░]`.
///
/// The host reports the state and the exact counts. Only the painted
/// fraction is clamped: `12 of 10` stays `12 of 10`. A zero total paints no
/// completed ink; an unknown total has no bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountBar {
    pub done: u64,
    /// `None` when nobody knows how many there will be.
    pub total: Option<u64>,
    pub state: State,
    /// What is being counted: `phases`, `files`.
    pub label: Cow<'static, str>,
    pub words: CountBarWords,
}

impl CountBar {
    /// `done` of `total`, working.
    #[must_use]
    pub fn new(done: u64, total: u64) -> Self {
        Self {
            done,
            total: Some(total),
            state: State::Working,
            label: Cow::Borrowed(""),
            words: CountBarWords::default(),
        }
    }

    /// `done` so far, with no known total: the indeterminate form.
    #[must_use]
    pub fn unknown(done: u64) -> Self {
        Self {
            total: None,
            state: State::Unknown,
            ..Self::new(done, 0)
        }
    }

    #[must_use]
    pub fn state(mut self, state: State) -> Self {
        self.state = state;
        self
    }

    #[must_use]
    pub fn label(mut self, label: impl Into<Cow<'static, str>>) -> Self {
        self.label = label.into();
        self
    }

    #[must_use]
    pub fn with_words(mut self, words: &CountBarWords) -> Self {
        self.words = words.clone();
        self
    }

    /// How many bar cells are filled out of `cells`: whole cells, rounded
    /// down, and never all of them before the work is complete.
    #[must_use]
    pub fn filled(&self, cells: u16) -> u16 {
        let Some(total) = self.total else { return 0 };
        if total == 0 || cells == 0 {
            return 0;
        }
        if self.done >= total {
            return cells;
        }
        let part = u128::from(self.done) * u128::from(cells) / u128::from(total);
        u16::try_from(part).unwrap_or(cells).min(cells - 1)
    }

    /// The words: `3 of 5 phases`, or `12 files so far, total unknown`.
    fn counting(&self) -> String {
        let label = text::display_safe(&self.label);
        let unit = if label.is_empty() {
            String::new()
        } else {
            format!(" {label}")
        };
        match self.total {
            Some(total) => format!(
                "{} {} {total}{unit}",
                self.done,
                text::display_safe(&self.words.of)
            ),
            None => {
                let sep = if unit.is_empty() { "" } else { " " };
                format!(
                    "{}{unit}{sep}{}, {}",
                    self.done,
                    text::display_safe(&self.words.so_far),
                    text::display_safe(&self.words.unknown_total)
                )
            }
        }
    }
}

/// The bar never grows past this many cells; a longer one says nothing more.
const MAX_BAR: usize = 24;
/// Narrower than this the bar is left out: the words carry the count.
const MIN_BAR: usize = 6;

impl Paint for CountBar {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let width = usize::from(area.width);
        let ascii = theme.ascii();
        let mark = StatusMark::with_words(self.state, &self.words.states);
        let glyph = mark.glyph(theme);
        let word = text::display_safe(&mark.word).into_owned();
        let counting = self.counting();
        // When the row is too narrow the state word goes first (the mark
        // stays), then the end of the count's words; never the numbers.
        let with_word = text::width(glyph) + 1 + text::width(&word) + 2;
        let without_word = text::width(glyph) + 1;
        let counting_w = text::width(&counting);
        let show_word = with_word + counting_w <= width;
        let lead_w = if show_word { with_word } else { without_word };

        let mut spans = vec![Span::styled(glyph, theme.fg(self.state.role()))];
        if show_word {
            spans.push(Span::styled(
                format!(" {word}  "),
                theme.fg(Role::Foreground),
            ));
        } else {
            spans.push(Span::raw(" "));
        }
        let room = width.saturating_sub(lead_w);
        let fits = counting_w <= room;
        let shown = if fits {
            counting
        } else {
            text::truncate(&counting, room, ascii).into_owned()
        };
        spans.push(Span::styled(shown, theme.fg(Role::Foreground)));

        if self.total.is_some() && fits {
            let cells = (room - counting_w).saturating_sub(4).min(MAX_BAR);
            if cells >= MIN_BAR {
                let filled = usize::from(self.filled(cells as u16));
                let fraction = match self.total {
                    Some(total) if !ascii && total > 0 && self.done < total => {
                        ((u128::from(self.done) * cells as u128 * 8 / u128::from(total)) % 8)
                            as usize
                    }
                    _ => 0,
                };
                spans.push(Span::raw("  "));
                spans.push(Span::styled("[", theme.fg(Role::Muted)));
                spans.push(Span::styled(
                    glyphs::pick("\u{2588}", ascii).repeat(filled),
                    theme.fg(self.state.role()),
                ));
                if fraction > 0 {
                    let edge = [
                        "",
                        block::ONE_EIGHTH,
                        block::ONE_QUARTER,
                        block::THREE_EIGHTHS,
                        block::HALF,
                        block::FIVE_EIGHTHS,
                        block::THREE_QUARTERS,
                        block::SEVEN_EIGHTHS,
                    ][fraction];
                    spans.push(Span::styled(edge, theme.fg(self.state.role())));
                }
                spans.push(Span::styled(
                    glyphs::pick("\u{2591}", ascii)
                        .repeat(cells - filled - usize::from(fraction > 0)),
                    theme.fg(Role::Dim),
                ));
                spans.push(Span::styled("]", theme.fg(Role::Muted)));
            }
        }
        Line::from(spans).render(Rect::new(area.x, area.y, area.width, 1), buf);
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        1
    }
}

/// One proportional slice of a [`SegmentedMeter`].
#[derive(Clone, Debug, PartialEq)]
pub struct MeterSegment<'a> {
    pub label: Cow<'a, str>,
    pub value: f64,
    pub role: Role,
}

impl<'a> MeterSegment<'a> {
    /// Create a named proportional segment colored by `role`.
    #[must_use]
    pub fn new(label: impl Into<Cow<'a, str>>, value: f64, role: Role) -> Self {
        Self {
            label: label.into(),
            value,
            role,
        }
    }
}

/// Multi-segment proportional OKLab gradient ribbon with eighth-cell sub-pixel
/// precision and an optional live threshold marker (for example, an 80%
/// context compaction tick).
///
/// On truecolor terminals with painted grounds, filled cells render smoothly
/// across a recessed OKLab trough with a subtle specular frontier glint on the
/// leading cell. On 256-color, 16-color, `NO_COLOR`, and ASCII profiles it
/// degrades cleanly to bracketed ASCII fills and exact text readouts.
#[derive(Clone, Debug)]
pub struct SegmentedMeter<'a> {
    pub label: Cow<'a, str>,
    pub segments: &'a [MeterSegment<'a>],
    pub total: f64,
    pub threshold: Option<f32>,
    pub pressure_gradient: bool,
    pub show_legend: bool,
    pub summary: Option<Cow<'a, str>>,
}

impl<'a> SegmentedMeter<'a> {
    /// Create a segmented meter against `total` capacity.
    #[must_use]
    pub fn new(segments: &'a [MeterSegment<'a>], total: f64) -> Self {
        Self {
            label: Cow::Borrowed(""),
            segments,
            total,
            threshold: None,
            pressure_gradient: false,
            show_legend: false,
            summary: None,
        }
    }

    /// Leading title label (for example, `"Context"`).
    #[must_use]
    pub fn label(mut self, label: impl Into<Cow<'a, str>>) -> Self {
        self.label = label.into();
        self
    }

    /// Optional threshold tick marker in `0.0..=1.0` (for example, `0.80` for
    /// auto-compaction).
    #[must_use]
    pub fn threshold(mut self, threshold: f32) -> Self {
        self.threshold = threshold.is_finite().then(|| threshold.clamp(0.0, 1.0));
        self
    }

    /// Sweep the filled ribbon through a continuous OKLab pressure gradient
    /// (`Accent` → `Live` → `Attention` → `Danger`) instead of flat per-segment
    /// fills.
    #[must_use]
    pub const fn pressure_gradient(mut self, enabled: bool) -> Self {
        self.pressure_gradient = enabled;
        self
    }

    /// Render a compact second-row legend naming each segment and its share.
    #[must_use]
    pub const fn show_legend(mut self, enabled: bool) -> Self {
        self.show_legend = enabled;
        self
    }

    /// Custom trailing summary text (defaults to `{percent}%`).
    #[must_use]
    pub fn summary(mut self, summary: impl Into<Cow<'a, str>>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    /// Sum of finite non-negative segment values.
    #[must_use]
    pub fn used(&self) -> f64 {
        self.segments
            .iter()
            .filter(|s| s.value.is_finite() && s.value > 0.0)
            .map(|s| s.value)
            .sum()
    }

    /// Overall fill ratio clamped to `0.0..=1.0`.
    #[must_use]
    pub fn ratio(&self) -> f32 {
        if !self.total.is_finite() || self.total <= 0.0 {
            return 0.0;
        }
        (self.used() / self.total).clamp(0.0, 1.0) as f32
    }

    /// Exact plain-text summary for transcripts, logs and screen readers.
    #[must_use]
    pub fn describe(&self) -> String {
        let pct = (self.ratio() * 100.0).round() as u32;
        let head = if self.label.is_empty() {
            format!("{pct}%")
        } else {
            format!("{}: {pct}%", text::display_safe(&self.label))
        };
        if self.segments.is_empty() || !self.total.is_finite() || self.total <= 0.0 {
            return head;
        }
        let parts: Vec<String> = self
            .segments
            .iter()
            .filter(|s| s.value.is_finite() && s.value > 0.0)
            .map(|s| {
                let share = ((s.value / self.total) * 100.0).round() as u32;
                format!("{} {share}%", text::display_safe(&s.label))
            })
            .collect();
        if parts.is_empty() {
            head
        } else {
            format!("{head} ({})", parts.join(", "))
        }
    }
}

const METER_EIGHTHS: [&str; 9] = [
    " ",
    block::ONE_EIGHTH,
    block::ONE_QUARTER,
    block::THREE_EIGHTHS,
    block::HALF,
    block::FIVE_EIGHTHS,
    block::THREE_QUARTERS,
    block::SEVEN_EIGHTHS,
    block::FULL,
];

const METER_ASCII_MARKS: [&str; 4] = ["#", "=", "-", "+"];

impl Paint for SegmentedMeter<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let width = usize::from(area.width);
        let ascii = theme.ascii();
        let ratio = self.ratio();
        let pct = (ratio * 100.0).round() as u32;

        let summary_text = self
            .summary
            .as_deref()
            .map(|s| text::display_safe(s).into_owned())
            .unwrap_or_else(|| format!("{pct}%"));
        let summary_role = if ratio >= 0.92 {
            Role::Danger
        } else if self.threshold.is_some_and(|t| ratio >= t) {
            Role::Attention
        } else {
            Role::Foreground
        };

        let label_safe = text::display_safe(&self.label);
        let label_max = if label_safe.is_empty() {
            0
        } else {
            (width / 3).max(4)
        };
        let label_shown = if label_max > 0 {
            text::truncate(&label_safe, label_max, ascii).into_owned()
        } else {
            String::new()
        };
        let label_w = text::width(&label_shown);
        let summary_w = text::width(&summary_text);

        let lead_gap = if label_w > 0 { 2 } else { 0 };
        let truecolor =
            theme.depth() == color::ColorDepth::TrueColor && theme.paints_grounds() && !ascii;
        let bracket_overhead = if truecolor { 0 } else { 2 };
        let tail_gap = 2;
        let reserved = label_w + lead_gap + bracket_overhead + tail_gap + summary_w;
        let bar_cells = width.saturating_sub(reserved);

        let mut x = area.x;
        let row_y = area.y;

        if label_w > 0 {
            buf.set_stringn(
                x,
                row_y,
                &label_shown,
                label_w.min(usize::from(area.right().saturating_sub(x))),
                theme.fg(Role::Foreground).add_modifier(Modifier::BOLD),
            );
            x = x.saturating_add((label_w + lead_gap) as u16);
        }

        if bar_cells >= MIN_BAR && x < area.right() {
            let total_eighths = bar_cells * 8;
            let mut boundaries: Vec<(usize, usize, Role)> = Vec::new();
            let mut cursor_val = 0.0_f64;
            let denom = if self.total.is_finite() && self.total > 0.0 {
                self.total
            } else {
                0.0
            };
            for seg in self.segments {
                if !seg.value.is_finite() || seg.value <= 0.0 || denom <= 0.0 {
                    continue;
                }
                let start_e =
                    ((cursor_val / denom).clamp(0.0, 1.0) * total_eighths as f64).round() as usize;
                cursor_val += seg.value;
                let mut end_e =
                    ((cursor_val / denom).clamp(0.0, 1.0) * total_eighths as f64).round() as usize;
                if end_e == start_e && start_e < total_eighths {
                    end_e = (start_e + 1).min(total_eighths);
                }
                if end_e > start_e {
                    boundaries.push((start_e, end_e, seg.role));
                }
            }
            let filled_eighths = boundaries.last().map_or(0, |(_, end, _)| *end);
            let frontier_cell = filled_eighths.checked_sub(1).map(|e| e / 8);
            let threshold_cell = self.threshold.map(|t| {
                ((t * bar_cells as f32).round() as usize).min(bar_cells.saturating_sub(1))
            });

            if !truecolor {
                buf.set_stringn(x, row_y, "[", 1, theme.fg(Role::Muted));
                x = x.saturating_add(1);
            }

            let light = theme.caps().appearance == Appearance::Light;
            let track_bg = if truecolor {
                theme
                    .color(Role::Surface)
                    .or_else(|| theme.color(Role::Background))
                    .map(|base| color::depth_shade(base, if light { 0.08 } else { 0.28 }))
            } else {
                None
            };
            let pressure_stops = if truecolor {
                match (
                    theme.color(Role::Accent),
                    theme.color(Role::Live),
                    theme.color(Role::Attention),
                    theme.color(Role::Danger),
                ) {
                    (Some(a), Some(b), Some(c), Some(d)) => Some([a, b, c, d]),
                    _ => None,
                }
            } else {
                None
            };
            let specular_light = theme.color(Role::Foreground);

            for cell_idx in 0..bar_cells {
                if x >= area.right() {
                    break;
                }
                let cell_start = cell_idx * 8;
                let cell_end = cell_start + 8;

                let mut seg_fill = 0usize;
                let mut primary_role = Role::Accent;
                let mut primary_seg_idx = 0usize;
                let mut prev_role: Option<Role> = None;

                for (s_idx, &(s_start, s_end, role)) in boundaries.iter().enumerate() {
                    let overlap_start = s_start.max(cell_start);
                    let overlap_end = s_end.min(cell_end);
                    if overlap_end > overlap_start {
                        let span = overlap_end - overlap_start;
                        if seg_fill == 0 {
                            primary_role = role;
                            primary_seg_idx = s_idx;
                        } else {
                            prev_role = Some(primary_role);
                            primary_role = role;
                            primary_seg_idx = s_idx;
                        }
                        seg_fill = (seg_fill + span).min(8);
                    }
                }

                let is_threshold = threshold_cell == Some(cell_idx);
                let is_frontier = frontier_cell == Some(cell_idx);

                let cell = &mut buf[(x, row_y)];
                if seg_fill == 0 {
                    if is_threshold {
                        let tick = if ascii { "|" } else { "▕" };
                        let mut style = theme.fg(Role::Attention);
                        if let Some(bg) = track_bg {
                            style = style.bg(bg);
                        }
                        cell.set_symbol(tick).set_style(style);
                    } else if let Some(bg) = track_bg {
                        cell.set_symbol(" ").set_style(Style::default().bg(bg));
                    } else {
                        let empty = if ascii { "." } else { "░" };
                        cell.set_symbol(empty).set_style(theme.fg(Role::Dim));
                    }
                } else {
                    let glyph = if is_threshold && !truecolor {
                        if ascii { "|" } else { "▕" }
                    } else if ascii {
                        METER_ASCII_MARKS[primary_seg_idx % METER_ASCII_MARKS.len()]
                    } else {
                        METER_EIGHTHS[seg_fill]
                    };

                    if truecolor {
                        let t = cell_idx as f32 / bar_cells.saturating_sub(1).max(1) as f32;
                        let mut fg_color = if self.pressure_gradient
                            && let Some(stops) = pressure_stops
                        {
                            color::oklab_ramp(&stops, t)
                        } else if let Some(base) = theme.color(primary_role) {
                            let lift = 0.06 + 0.14 * t;
                            if let Some(light_c) = specular_light {
                                color::mix_oklab(base, light_c, lift)
                            } else {
                                base
                            }
                        } else {
                            theme.token(primary_role)
                        };
                        if is_frontier && let Some(light_c) = specular_light {
                            fg_color = color::specular_lift(fg_color, light_c, 0.34);
                        }
                        let mut style = Style::default().fg(fg_color);
                        if is_threshold && let Some(warn) = theme.color(Role::Attention) {
                            style = Style::default().fg(warn);
                            if let Some(bg) = track_bg {
                                style = style.bg(color::mix_oklab(bg, fg_color, 0.55));
                            }
                            cell.set_symbol("▕").set_style(style);
                            x = x.saturating_add(1);
                            continue;
                        }
                        if seg_fill < 8 {
                            if let Some(bg) = track_bg {
                                style = style.bg(bg);
                            }
                        } else if let Some(pr) = prev_role
                            && let Some(prev_c) = theme.color(pr)
                        {
                            style = style.bg(prev_c);
                        }
                        cell.set_symbol(glyph).set_style(style);
                    } else {
                        let role = if is_threshold {
                            Role::Attention
                        } else {
                            primary_role
                        };
                        cell.set_symbol(glyph).set_style(theme.fg(role));
                    }
                }
                x = x.saturating_add(1);
            }

            if !truecolor && x < area.right() {
                buf.set_stringn(x, row_y, "]", 1, theme.fg(Role::Muted));
                x = x.saturating_add(1);
            }
            x = x.saturating_add(tail_gap as u16);
        }

        if x < area.right() {
            let remaining = usize::from(area.right().saturating_sub(x));
            let shown = text::truncate(&summary_text, remaining, ascii);
            buf.set_stringn(
                x,
                row_y,
                &shown,
                remaining,
                theme.fg(summary_role).add_modifier(Modifier::BOLD),
            );
        }

        if self.show_legend && area.height >= 2 && self.total.is_finite() && self.total > 0.0 {
            let dot = glyphs::pick(glyphs::CURRENT, ascii);
            let mut spans = Vec::new();
            for (idx, seg) in self
                .segments
                .iter()
                .filter(|s| s.value.is_finite() && s.value > 0.0)
                .enumerate()
            {
                if idx > 0 {
                    spans.push(Span::raw("  "));
                }
                let share = ((seg.value / self.total) * 100.0).round() as u32;
                spans.push(Span::styled(dot, theme.fg(seg.role)));
                spans.push(Span::styled(
                    format!(" {} ", text::display_safe(&seg.label)),
                    theme.fg(Role::Muted),
                ));
                spans.push(Span::styled(
                    format!("{share}%"),
                    theme.fg(Role::Foreground),
                ));
            }
            if let Some(t) = self.threshold {
                if !spans.is_empty() {
                    spans.push(Span::raw("  "));
                }
                let thresh_pct = (t * 100.0).round() as u32;
                let tick = if ascii { "|" } else { "▕" };
                spans.push(Span::styled(tick, theme.fg(Role::Attention)));
                spans.push(Span::styled(
                    format!(" {thresh_pct}%"),
                    theme.fg(Role::Muted),
                ));
            }
            Line::from(spans).render(Rect::new(area.x, area.y + 1, area.width, 1), buf);
        }
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        if self.show_legend { 2 } else { 1 }
    }
}
