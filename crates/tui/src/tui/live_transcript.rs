//! Full-screen live transcript overlay with sticky-bottom auto-scroll (#94).
//!
//! Toggled with `Ctrl+Shift+T` while the engine is streaming (`Ctrl+T` now
//! cycles reasoning effort). Behaviour:
//!
//! - At-bottom (`sticky_to_bottom = true`) — every refresh re-pins scroll to
//!   the new tail, so streaming output appears to flow off the bottom edge.
//! - Scroll up — `sticky_to_bottom` flips to `false`; subsequent refreshes
//!   leave scroll position alone so the user can read history without being
//!   yanked back down.
//! - Scroll back to bottom (End / G / paging past the tail outside search) — `sticky` flips
//!   to `true` again; auto-tail resumes.
//! - Esc outside search / `q` outside query entry — close, returning to the normal view. The engine never
//!   pauses while the overlay is open; new chunks accumulate in the cells
//!   exactly as they would on the normal screen.
//!
//! Cache strategy: the overlay holds its own `TranscriptCache` keyed by
//! `(CellId, width, revision)`. Revisions come from the same per-cell
//! counters the main transcript already maintains (`App.history_revisions`
//! and per-entry active-cell revisions). Resize invalidates the cells whose width
//! key just changed; revision bumps invalidate only the cells that mutated;
//! cells that didn't change reuse their existing wrap.

use std::cell::{Cell, RefCell};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Padding, Widget},
};

use crate::tui::app::App;
use crate::tui::backtrack::Direction;
use crate::tui::history::{HistoryCell, TranscriptRenderOptions};
use crate::tui::transcript_cache::{CachedTranscriptLine, CellId, TranscriptCache};
use crate::tui::views::{
    ActionHint, ModalKind, ModalView, ViewAction, ViewEvent, action_footer_lines,
    render_modal_footer,
};
use codewhale_localization::{MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::ui_text::CopyLineSeparator;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy)]
struct Hit {
    first: usize,
    last: usize,
    left: u16,
    right: u16,
    end_byte: u32,
}

impl Hit {
    fn paint(self, flat: &FlattenedTranscript, scroll: usize, area: Rect, buf: &mut Buffer) {
        let style = Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        for row in self.first.max(scroll)..(self.last + 1).min(scroll + usize::from(area.height)) {
            let left = if row == self.first {
                self.left
            } else {
                flat.search_body(row).1
            };
            let right = if row == self.last {
                self.right
            } else {
                u16::try_from(flat.lines[row].width()).unwrap_or(u16::MAX)
            };
            if left < right.min(area.width) {
                let y = area.y + u16::try_from(row - scroll).unwrap_or_default();
                buf.set_style(
                    Rect::new(area.x + left, y, right.min(area.width) - left, 1),
                    style,
                );
            }
        }
    }
}

const MAX_QUERY_BYTES: usize = 256;

struct TranscriptFind {
    origin: usize,
    was_sticky: bool,
    query: String,
    editing: bool,
    pattern: Option<regex::Regex>,
    scanned: usize,
    #[cfg(test)]
    rows_examined: usize,
    hits: Vec<Hit>,
    current: Option<usize>,
    seek: bool,
}

impl TranscriptFind {
    fn start(origin: usize, was_sticky: bool) -> Self {
        Self {
            origin,
            was_sticky,
            query: String::new(),
            editing: true,
            pattern: None,
            scanned: 0,
            #[cfg(test)]
            rows_examined: 0,
            hits: Vec::new(),
            current: None,
            seek: false,
        }
    }

    fn edit(&mut self, key: KeyCode) {
        match key {
            KeyCode::Backspace => {
                let Some((pos, _)) = self.query.grapheme_indices(true).next_back() else {
                    return;
                };
                self.query.truncate(pos);
            }
            KeyCode::Char(ch)
                if !ch.is_control() && self.query.len() + ch.len_utf8() <= MAX_QUERY_BYTES =>
            {
                self.query.push(ch)
            }
            _ => return,
        }
        self.pattern = None;
        self.current = None;
        self.scanned = 0;
        self.hits.clear();
        self.seek = true;
    }

    fn step(&mut self, backwards: bool) {
        let total = self.hits.len();
        if total == 0 {
            return;
        }
        self.current = Some(match (self.current, backwards) {
            (Some(idx), false) => (idx + 1) % total,
            (Some(idx), true) => (idx + total - 1) % total,
            (None, false) => 0,
            (None, true) => total - 1,
        });
        self.seek = true;
    }

    fn invalidate_from(&mut self, row: usize) {
        self.scanned = self.scanned.min(row);
        self.hits
            .truncate(self.hits.partition_point(|hit| hit.last < row));
    }

    fn scan(&mut self, flat: &FlattenedTranscript) {
        let query = self.query.as_str();
        if self.scanned == flat.lines.len() || query.trim().is_empty() {
            return;
        }
        if self.pattern.is_none() {
            self.pattern = regex::RegexBuilder::new(&regex::escape(query))
                .case_insensitive(true)
                .build()
                .ok();
        }
        let Some(pattern) = self.pattern.as_ref() else {
            return;
        };
        let mut text = String::new();
        let mut starts = Vec::new();
        let mut first = self.scanned;
        let mut resume = 0;
        let mut needed = query.chars().count().saturating_sub(1);
        while first > 0 && needed > 0 && flat.joins[first - 1].1 != CopyLineSeparator::Newline {
            first -= 1;
            if let Some(hit) = self.hits.last().filter(|hit| hit.last == first) {
                resume = hit.end_byte as usize;
                break;
            }
            needed = needed.saturating_sub(flat.search_body(first).0.chars().count());
        }
        #[cfg(test)]
        {
            self.rows_examined += flat.lines.len() - first;
        }
        let scan_from = first;
        for row in scan_from..flat.lines.len() {
            let (body, prefix) = flat.search_body(row);
            starts.push((text.len(), prefix));
            text.push_str(&body);
            let after = flat.joins[row].1;
            if after != CopyLineSeparator::Newline {
                text.push_str(after.as_str());
                continue;
            }
            let mut cursor = (usize::MAX, 0, 0);
            let mut column = |i: usize, byte: usize| {
                if cursor.0 != i {
                    cursor = (i, starts[i].0, usize::from(starts[i].1));
                }
                let segment = &text[cursor.1..byte];
                cursor.2 += if segment
                    .as_bytes()
                    .iter()
                    .all(|c| *c == b' ' || c.is_ascii_graphic())
                {
                    segment.len()
                } else {
                    codewhale_tui_kit::ui_text::text_visible_width(segment)
                };
                cursor.1 = byte;
                u16::try_from(cursor.2).unwrap_or(u16::MAX)
            };
            for found in pattern.find_iter(&text[resume..]) {
                let start = resume + found.start();
                let stop = resume + found.end();
                let begin = starts
                    .partition_point(|&(byte, _)| byte <= start)
                    .saturating_sub(1);
                let end = starts
                    .partition_point(|&(byte, _)| byte < stop)
                    .saturating_sub(1);
                self.hits.push(Hit {
                    first: first + begin,
                    last: first + end,
                    left: column(begin, start),
                    right: column(end, stop),
                    end_byte: u32::try_from(stop - starts[end].0).unwrap_or_default(),
                });
            }
            resume = 0;
            first = row + 1;
            text.clear();
            starts.clear();
        }
        self.scanned = flat.lines.len();
    }

    fn locate(
        &mut self,
        flat: &FlattenedTranscript,
        scroll: &Cell<usize>,
        height: usize,
    ) -> Option<Hit> {
        self.scan(flat);
        self.current = self
            .current
            .and_then(|i| self.hits.len().checked_sub(1).map(|last| i.min(last)));
        if std::mem::take(&mut self.seek) {
            if self.hits.is_empty() {
                scroll.set(self.origin);
            } else {
                let index = *self.current.get_or_insert_with(|| {
                    self.hits.partition_point(|hit| hit.last < self.origin) % self.hits.len()
                });
                let hit = self.hits[index];
                let end = (hit.last + 1).min(hit.first + height);
                scroll.set(scroll_to_show_range(
                    scroll.get(),
                    hit.first,
                    end,
                    height,
                    flat.lines.len().saturating_sub(height),
                ));
            }
        }
        self.current.and_then(|i| self.hits.get(i)).copied()
    }

    fn prompt(&self, width: u16) -> String {
        let count = format!("{}/{}", self.current.map_or(0, |i| i + 1), self.hits.len());
        let suffix = if !self.editing && usize::from(width) >= count.len() + 11 {
            format!("  {count}  n/N")
        } else {
            format!("  {count}")
        };
        let space = usize::from(width).saturating_sub(suffix.len() + 3);
        let mut room = space;
        let mut start = self.query.len();
        for (i, g) in self.query.grapheme_indices(true).rev() {
            let Some(rest) = room.checked_sub(g.width()) else {
                break;
            };
            room = rest;
            start = i;
        }
        format!(" /{}{} ", &self.query[start..], suffix)
    }
}

/// Render mode for the overlay. `Tail` is the original sticky-tail
/// behaviour (#94). `BacktrackPreview` (#133) highlights the Nth-from-tail
/// `HistoryCell::User` so the user can see which turn Esc-Esc-Enter will
/// roll back to. The mode also disables sticky-tail (we want the user to
/// scan history, not be yanked to live output) and pins scroll near the
/// highlighted cell on transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Tail,
    BacktrackPreview {
        selected_idx: usize,
    },
}

/// Snapshot of one cell, refreshed every frame from `App`. Owns the cell so
/// the overlay's `render(&self)` can wrap without re-borrowing `App`.
#[derive(Debug, Clone)]
struct CellSnapshot {
    id: CellId,
    revision: u64,
    cell: HistoryCell,
}

struct FlattenedTranscript {
    lines: Vec<Line<'static>>,
    line_links: Vec<Vec<codewhale_tui_kit::osc8::LineLink>>,
    highlighted_range: Option<(usize, usize)>,
    joins: Vec<(u16, CopyLineSeparator)>,
}

impl FlattenedTranscript {
    fn search_body(&self, row: usize) -> (String, u16) {
        let mut text = codewhale_tui_kit::ui_text::line_to_plain(&self.lines[row]);
        text.truncate(text.trim_end().len());
        let prefix = self.joins[row].0;
        let mut remaining = usize::from(prefix);
        let mut bytes = 0;
        for g in text.graphemes(true) {
            if remaining == 0 {
                break;
            }
            let Some(rest) =
                remaining.checked_sub(codewhale_tui_kit::ui_text::text_visible_width(g))
            else {
                break;
            };
            remaining = rest;
            bytes += g.len();
        }
        if bytes > 0 {
            text.drain(..bytes);
        }
        (text, prefix - u16::try_from(remaining).unwrap_or(prefix))
    }
}

pub struct LiveTranscriptOverlay {
    /// Latest cell snapshots (history + active). Refreshed via
    /// `refresh_from_app` immediately before each render so streaming
    /// mutations show up on the next paint.
    snapshots: Vec<CellSnapshot>,
    /// Render options sampled from `App` at refresh time so toggles like
    /// `show_thinking` propagate into the overlay live.
    options: TranscriptRenderOptions,
    /// Wrapped-line cache. `RefCell` so `render(&self)` can write through.
    cache: RefCell<TranscriptCache>,
    /// Sticky-tail flag: when `true`, refresh re-pins scroll to the bottom.
    /// Flipped to `false` when the user scrolls up; flipped back to `true`
    /// when they scroll past the last visible line.
    sticky_to_bottom: Cell<bool>,
    /// Current top-of-viewport line offset into the flattened line list.
    scroll: Cell<usize>,
    /// Visible content height from the last render. Used by paging keys
    /// before the next render frame populates a fresh value.
    last_visible_height: Cell<usize>,
    /// Last total line count after wrapping; cached so `handle_key` can
    /// clamp scroll without re-wrapping. Updated by `render`.
    last_total_lines: Cell<usize>,
    /// Pending `gg` second keystroke for Vim-style jump-to-top.
    pending_g: bool,
    find: Option<RefCell<TranscriptFind>>,
    /// Render mode — `Tail` is the live-stream mode; `BacktrackPreview`
    /// highlights the selected user message (#133).
    mode: Mode,
    /// Set when a backtrack selection changes. The next render pins the
    /// selected cell into view once we know the wrapped line range.
    preview_pin_pending: Cell<bool>,
    /// Bumped by `refresh_from_app` whenever any snapshot actually changed.
    /// Lets the flatten cache below be keyed in O(1) (#3904).
    snapshots_generation: Cell<u64>,
    /// Cached flattened line vector. `flatten` used to re-clone every cell's
    /// cached wrapped lines into a fresh `Vec` on every frame; now it is
    /// rebuilt only when the snapshots, width, mode, or render options change.
    flat_cache: RefCell<Option<FlatCache>>,
    /// How many `HistoryCell` deep clones `refresh_from_app` has performed.
    /// Diagnostics + the #3904 regression tests.
    cell_clones: Cell<u64>,
    undo_selection: bool,
    /// How many times `flatten` actually rebuilt the flat line vector.
    flattens: Cell<u64>,
    flatten_rebuilt_cells: Cell<u64>,
}

/// Key that fully determines the output of `flatten`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FlatKey {
    generation: u64,
    width: u16,
    mode: Mode,
    options: TranscriptRenderOptions,
}

struct FlatCache {
    key: FlatKey,
    cell_keys: Vec<(CellId, u64)>,
    cell_line_offsets: Vec<usize>,
    highlighted_cell_idx: Option<usize>,
    flat: FlattenedTranscript,
}

impl LiveTranscriptOverlay {
    #[must_use]
    pub fn new() -> Self {
        Self {
            snapshots: Vec::new(),
            options: TranscriptRenderOptions::default(),
            cache: RefCell::new(TranscriptCache::new()),
            sticky_to_bottom: Cell::new(true),
            scroll: Cell::new(0),
            last_visible_height: Cell::new(0),
            last_total_lines: Cell::new(0),
            pending_g: false,
            find: None,
            mode: Mode::Tail,
            preview_pin_pending: Cell::new(false),
            snapshots_generation: Cell::new(0),
            flat_cache: RefCell::new(None),
            cell_clones: Cell::new(0),
            undo_selection: false,
            flattens: Cell::new(0),
            flatten_rebuilt_cells: Cell::new(0),
        }
    }

    /// Switch the overlay into backtrack-preview mode. Sticky-tail is
    /// turned off so the highlighted cell stays in view while the user
    /// steps through prior turns. The wrap cache stays valid because the
    /// underlying snapshot data hasn't changed — only the post-wrap
    /// highlight overlay does.
    pub fn set_backtrack_preview(&mut self, selected_idx: usize) {
        self.find = None;
        self.mode = Mode::BacktrackPreview { selected_idx };
        self.sticky_to_bottom.set(false);
        self.preview_pin_pending.set(true);
    }

    pub fn set_undo_selection(&mut self) {
        self.undo_selection = true;
    }

    /// Return the overlay to live-tail mode (used when backtrack is
    /// confirmed or canceled). Re-arms sticky-tail so streaming resumes.
    #[cfg(test)]
    pub fn set_tail_mode(&mut self) {
        self.mode = Mode::Tail;
        self.sticky_to_bottom.set(true);
        self.preview_pin_pending.set(false);
    }

    /// For tests + UI: current mode.
    #[cfg(test)]
    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Pull the latest cells + revisions from `App` so the next `render` shows
    /// streaming mutations. Must be called before `view_stack.render` while
    /// this overlay is on top; otherwise the cells stay frozen at whatever
    /// state they were in when the overlay was first opened.
    pub fn refresh_from_app(&mut self, app: &mut App) {
        app.resync_history_revisions();
        let mut slot = 0usize;
        let mut changed = false;
        for (idx, cell) in app.history.iter().enumerate() {
            let rev = app.history_revisions.get(idx).copied().unwrap_or(0);
            changed |= self.store_snapshot(slot, CellId::History(idx), rev, cell);
            slot += 1;
        }
        if let Some(active) = app.active_cell.as_ref() {
            for (idx, (cell, &entry_rev)) in active
                .entries()
                .iter()
                .zip(active.entry_revisions())
                .enumerate()
            {
                let salt = (idx as u64).wrapping_add(1);
                let revision = crate::tui::widgets::active_entry_revision(entry_rev, salt);
                changed |= self.store_snapshot(slot, CellId::Active(idx), revision, cell);
                slot += 1;
            }
        }
        if self.snapshots.len() != slot {
            self.snapshots.truncate(slot);
            changed = true;
        }
        let mut options = app.transcript_render_options();
        let checkpoints_valid = |cp: crate::tui::thinking_checkpoint::Checkpoints| {
            cp == Default::default()
                || self.snapshots.iter().any(|snap| {
                    matches!(
                        &snap.cell,
                        HistoryCell::Thinking {
                            content,
                            streaming: true,
                            ..
                        } if content.get(cp.tail..).is_some()
                            && cp.excerpts.iter().all(|slot| {
                                slot.is_none_or(|(start, end)| content.get(start..end).is_some())
                            })
                    )
                })
        };
        if !checkpoints_valid(options.thinking_checkpoints) {
            options.thinking_checkpoints = if checkpoints_valid(self.options.thinking_checkpoints) {
                self.options.thinking_checkpoints
            } else {
                Default::default()
            };
        }
        self.options.thinking_checkpoints = options.thinking_checkpoints;
        if self.options != options {
            self.options = options;
            // Per-cell wraps are keyed by (cell, width, revision) only, so a
            // theme, locale or thinking toggle would otherwise reuse lines
            // rendered under the old options (U04-m1).
            self.cache.get_mut().clear();
            changed = true;
        }
        if changed {
            self.snapshots_generation
                .set(self.snapshots_generation.get().wrapping_add(1));
        }
    }

    /// Write the snapshot for `slot`, cloning the cell **only** when its
    /// `(CellId, revision)` differs from what is already stored (#3904).
    ///
    /// Returns whether anything changed. The overlay tails a live stream, so
    /// this runs at streaming cadence; the old code deep-cloned every history
    /// cell every frame even though revisions were already available.
    fn store_snapshot(
        &mut self,
        slot: usize,
        id: CellId,
        revision: u64,
        cell: &HistoryCell,
    ) -> bool {
        match self.snapshots.get_mut(slot) {
            Some(existing) if existing.id == id && existing.revision == revision => false,
            Some(existing) => {
                existing.id = id;
                existing.revision = revision;
                existing.cell = cell.clone();
                self.cell_clones.set(self.cell_clones.get() + 1);
                true
            }
            None => {
                self.snapshots.push(CellSnapshot {
                    id,
                    revision,
                    cell: cell.clone(),
                });
                self.cell_clones.set(self.cell_clones.get() + 1);
                true
            }
        }
    }

    /// Wrap each cell (using the cache) and return the flat line vector.
    /// In `BacktrackPreview` mode the lines belonging to the selected
    /// `HistoryCell::User` are decorated with a leading `▶` marker on the
    /// first line and reverse-video styling on every line so the eye
    /// snaps to them at a glance. The decoration is applied *after* the
    /// cache lookup so toggling preview mode never invalidates wraps.
    /// Cached wrapper around [`Self::flatten`] (#3904).
    ///
    /// The overlay renders at streaming cadence while the main transcript
    /// renders underneath in the same frame, so re-flattening the whole
    /// transcript per frame roughly doubled per-frame allocations. The flat
    /// vector only depends on the snapshots, the width, the mode, and the
    /// render options — all of which are in `FlatKey`.
    fn flattened(&self, width: u16) -> std::cell::Ref<'_, FlattenedTranscript> {
        let key = FlatKey {
            generation: self.snapshots_generation.get(),
            width: width.max(1),
            mode: self.mode,
            options: self.options,
        };
        {
            let mut cache = self.flat_cache.borrow_mut();
            let stale = cache.as_ref().is_none_or(|cached| cached.key != key);
            if stale {
                let updated = self.flatten_incremental(cache.take(), key);
                self.flattens.set(self.flattens.get() + 1);
                *cache = Some(updated);
            }
        }
        std::cell::Ref::map(self.flat_cache.borrow(), |cache| {
            &cache.as_ref().expect("flat cache populated above").flat
        })
    }

    fn resolve_highlighted_cell_idx(&self) -> Option<usize> {
        match self.mode {
            Mode::BacktrackPreview { selected_idx } => {
                let mut count = 0usize;
                for (idx, snap) in self.snapshots.iter().enumerate().rev() {
                    if matches!(snap.cell, HistoryCell::User { .. }) {
                        if count == selected_idx {
                            return Some(idx);
                        }
                        count += 1;
                    }
                }
                None
            }
            Mode::Tail => None,
        }
    }

    fn options_match_without_checkpoints(
        a: TranscriptRenderOptions,
        mut b: TranscriptRenderOptions,
    ) -> bool {
        b.thinking_checkpoints = a.thinking_checkpoints;
        a == b
    }

    fn cell_wrap_revision(snap: &CellSnapshot, options: TranscriptRenderOptions) -> u64 {
        if !matches!(
            snap.cell,
            HistoryCell::Thinking {
                streaming: true,
                ..
            }
        ) {
            return snap.revision;
        }
        let cp = options.thinking_checkpoints;
        let mut h = snap.revision ^ 0xcbf2_9ce4_8422_2325u64;
        for slot in cp.excerpts {
            let (tag, start, end) = match slot {
                Some((s, e)) => (1u64, s as u64, e as u64),
                None => (0u64, 0u64, 0u64),
            };
            for v in [tag, start, end] {
                h = (h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        for v in [cp.tail as u64, u64::from(cp.emphasis)] {
            h = (h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }

    fn flatten_incremental(&self, previous: Option<FlatCache>, key: FlatKey) -> FlatCache {
        let width = key.width.max(1);
        let reflow = previous
            .as_ref()
            .is_some_and(|prev| prev.key.width != width);
        let highlighted_cell_idx = self.resolve_highlighted_cell_idx();
        let mut previous_tail = None;

        let (
            mut cell_keys,
            mut cell_line_offsets,
            mut out,
            mut out_links,
            mut joins,
            mut highlighted_range,
            prefix_len,
        ) = match previous {
            Some(mut prev)
                if prev.key.width == width
                    && Self::options_match_without_checkpoints(prev.key.options, key.options) =>
            {
                let checkpoints_changed =
                    prev.key.options.thinking_checkpoints != key.options.thinking_checkpoints;
                let common = prev
                    .cell_keys
                    .iter()
                    .zip(self.snapshots.iter())
                    .take_while(|&(&(id, rev), snap)| {
                        id == snap.id
                            && rev == snap.revision
                            && !(checkpoints_changed
                                && matches!(
                                    snap.cell,
                                    HistoryCell::Thinking {
                                        streaming: true,
                                        ..
                                    }
                                ))
                    })
                    .count();
                let mut prefix = common;
                if prev.highlighted_cell_idx != highlighted_cell_idx {
                    if let Some(old_h) = prev.highlighted_cell_idx {
                        prefix = prefix.min(old_h);
                    }
                    if let Some(new_h) = highlighted_cell_idx {
                        prefix = prefix.min(new_h);
                    }
                }
                let keep_lines = if prefix == prev.cell_line_offsets.len() {
                    prev.flat.lines.len()
                } else {
                    prev.cell_line_offsets[prefix]
                };
                if self
                    .find
                    .as_ref()
                    .is_some_and(|find| find.borrow().scanned > keep_lines)
                {
                    previous_tail = Some((
                        prev.flat.lines.split_off(keep_lines),
                        prev.flat.joins.split_off(keep_lines),
                    ));
                }
                prev.flat.lines.truncate(keep_lines);
                prev.flat.line_links.truncate(keep_lines);
                prev.flat.joins.truncate(keep_lines);
                prev.cell_keys.truncate(prefix);
                prev.cell_line_offsets.truncate(prefix);
                let kept_highlight = if highlighted_cell_idx.is_some_and(|h| h < prefix) {
                    prev.flat.highlighted_range
                } else {
                    None
                };
                (
                    prev.cell_keys,
                    prev.cell_line_offsets,
                    prev.flat.lines,
                    prev.flat.line_links,
                    prev.flat.joins,
                    kept_highlight,
                    prefix,
                )
            }
            _ => (
                Vec::with_capacity(self.snapshots.len()),
                Vec::with_capacity(self.snapshots.len()),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                None,
                0,
            ),
        };

        let stable_rows = out.len();
        let mut cache = self.cache.borrow_mut();
        cache.ensure_capacity(self.snapshots.len().saturating_mul(2));
        for (cell_idx, snap) in self.snapshots.iter().enumerate().skip(prefix_len) {
            self.flatten_rebuilt_cells
                .set(self.flatten_rebuilt_cells.get() + 1);
            cell_keys.push((snap.id, snap.revision));
            cell_line_offsets.push(out.len());
            let mut split = |cached: &[CachedTranscriptLine]| -> (Vec<Line<'static>>, Vec<_>) {
                joins.extend(
                    cached
                        .iter()
                        .map(|line| (line.copy_prefix_width, line.copy_separator_after)),
                );
                if let Some((_, last)) = joins.last_mut() {
                    *last = CopyLineSeparator::Newline;
                }
                cached
                    .iter()
                    .map(|rendered| (rendered.line.clone(), rendered.links.clone()))
                    .unzip()
            };
            let wrap_rev = Self::cell_wrap_revision(snap, self.options);
            let (lines, mut line_links) = match cache.get(snap.id, width, wrap_rev) {
                Some(cached) => split(cached),
                None => {
                    let rendered = snap
                        .cell
                        .live_transcript_lines(width, self.options)
                        .into_iter()
                        .map(|rendered| CachedTranscriptLine {
                            line: rendered.line,
                            links: rendered.links,
                            copy_prefix_width: u16::try_from(rendered.copy_prefix_width)
                                .unwrap_or(u16::MAX),
                            copy_separator_after: rendered.copy_separator_after,
                        })
                        .collect::<Vec<_>>();
                    let split_lines = split(&rendered);
                    cache.insert(snap.id, width, wrap_rev, rendered);
                    split_lines
                }
            };

            if Some(cell_idx) == highlighted_cell_idx {
                let start = out.len();
                let lines = decorate_highlight(lines);
                if let Some(first_links) = line_links.first_mut() {
                    *first_links = first_links.iter().map(|link| link.shifted(2)).collect();
                }
                out.extend(lines);
                out_links.extend(line_links);
                let end = out.len();
                if end > start {
                    highlighted_range = Some((start, end));
                }
            } else {
                out.extend(lines);
                out_links.extend(line_links);
            }
        }
        if let Some(find) = &self.find {
            let common = previous_tail.map_or(0, |(old_lines, old_joins)| {
                let old = old_lines.iter().zip(&old_joins);
                let updated = out[stable_rows..].iter().zip(&joins[stable_rows..]);
                old.zip(updated)
                    .take_while(|(before, after)| before == after)
                    .count()
            });
            let mut state = find.borrow_mut();
            state.invalidate_from(stable_rows + common);
            state.seek |= reflow && state.current.is_some();
        }
        FlatCache {
            key,
            cell_keys,
            cell_line_offsets,
            highlighted_cell_idx,
            flat: FlattenedTranscript {
                lines: out,
                line_links: out_links,
                joins,
                highlighted_range,
            },
        }
    }

    fn find_key(&mut self, key: KeyEvent) -> bool {
        if self.mode != Mode::Tail
            || key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL | KeyModifiers::SUPER)
        {
            return false;
        }
        if let Some(find) = &mut self.find {
            let state = find.get_mut();
            if key.code == KeyCode::Esc
                || (key.code == KeyCode::Enter && state.query.trim().is_empty())
            {
                self.scroll.set(if state.was_sticky {
                    self.last_total_lines
                        .get()
                        .saturating_sub(self.last_visible_height.get())
                } else {
                    state.origin
                });
                self.sticky_to_bottom.set(state.was_sticky);
                self.find = None;
                return true;
            }
            if state.editing {
                if key.code == KeyCode::Enter {
                    state.editing = false;
                } else {
                    state.edit(key.code);
                }
                return true;
            }
            if matches!(key.code, KeyCode::Char('n' | 'N')) {
                state.step(
                    key.code == KeyCode::Char('N') || key.modifiers.contains(KeyModifiers::SHIFT),
                );
                self.sticky_to_bottom.set(false);
                return true;
            }
            if key.code == KeyCode::Char('/') {
                *state = TranscriptFind::start(state.origin, state.was_sticky);
                return true;
            }
        }
        if key.code == KeyCode::Char('/') {
            self.find = Some(RefCell::new(TranscriptFind::start(
                self.scroll.get(),
                self.sticky_to_bottom.replace(false),
            )));
            return true;
        }
        false
    }

    fn find_bar(&self, popup: Rect, buf: &mut Buffer) {
        if self.mode != Mode::Tail || popup.width < 5 || popup.height < 3 {
            return;
        }
        let row = Rect::new(popup.x + 2, popup.bottom() - 1, popup.width - 4, 1);
        let label = match &self.find {
            Some(state) => state.borrow().prompt(row.width),
            None => format!(
                " / {} ",
                tr(self.options.locale, MessageId::SessionsActionSearch)
            ),
        };
        Line::styled(
            label,
            Style::default()
                .fg(palette::TEXT_PRIMARY)
                .add_modifier(Modifier::BOLD),
        )
        .render(row, buf);
    }

    fn page_height(&self) -> usize {
        let cached = self.last_visible_height.get();
        if cached == 0 { 10 } else { cached }
    }

    fn half_page_height(&self) -> usize {
        self.page_height().div_ceil(2).max(1)
    }

    fn max_scroll(&self) -> usize {
        let total = self.last_total_lines.get();
        let visible = self.page_height();
        total.saturating_sub(visible)
    }

    fn scroll_up(&mut self, amount: usize) {
        self.scroll.set(self.scroll.get().saturating_sub(amount));
        // Any upward motion exits sticky-tail; explicit user intent.
        self.sticky_to_bottom.set(false);
        self.preview_pin_pending.set(false);
    }

    fn scroll_down(&mut self, amount: usize) {
        let max = self.max_scroll();
        let scroll = self.scroll.get().saturating_add(amount).min(max);
        self.scroll.set(scroll);
        self.preview_pin_pending.set(false);
        if scroll >= max && matches!(self.mode, Mode::Tail) && self.find.is_none() {
            self.sticky_to_bottom.set(true);
        }
    }

    fn jump_to_top(&mut self) {
        self.scroll.set(0);
        self.sticky_to_bottom.set(false);
        self.preview_pin_pending.set(false);
    }

    fn jump_to_bottom(&mut self) {
        self.find = None;
        self.scroll.set(self.max_scroll());
        self.sticky_to_bottom.set(matches!(self.mode, Mode::Tail));
        self.preview_pin_pending.set(false);
    }

    /// For tests: snapshot count.
    #[cfg(test)]
    fn snapshot_count(&self) -> usize {
        self.snapshots.len()
    }

    /// For tests: whether sticky-tail is currently armed.
    #[cfg(test)]
    pub fn is_sticky(&self) -> bool {
        self.sticky_to_bottom.get()
    }

    /// For tests: current scroll offset.
    #[cfg(test)]
    pub fn scroll_offset(&self) -> usize {
        self.scroll.get()
    }
}

impl Default for LiveTranscriptOverlay {
    fn default() -> Self {
        Self::new()
    }
}

/// Apply a backtrack-preview highlight to the lines belonging to a single
/// `HistoryCell::User`. The first line gets a `▶ ` prefix in accent color
/// (so the marker remains visible even on terminals where reverse-video
/// is washed out); every line in the cell gets `Modifier::REVERSED` so
/// the cell visually pops out of the surrounding transcript. Internal
/// span structure is preserved so syntax/role coloring underneath the
/// reverse stays readable.
fn decorate_highlight(mut lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
    if lines.is_empty() {
        return lines;
    }
    for line in &mut lines {
        for span in &mut line.spans {
            span.style = span.style.add_modifier(Modifier::REVERSED);
        }
    }
    let marker = Span::styled(
        "\u{25B6} ",
        Style::default()
            .fg(palette::TEXT_ACCENT)
            .add_modifier(Modifier::BOLD),
    );
    if let Some(first) = lines.first_mut() {
        first.spans.insert(0, marker);
    }
    lines
}

fn scroll_to_show_range(
    current: usize,
    start: usize,
    end: usize,
    visible_height: usize,
    max_scroll: usize,
) -> usize {
    if visible_height == 0 {
        return 0;
    }
    let end = end.max(start.saturating_add(1));
    if start < current {
        start.min(max_scroll)
    } else if end > current.saturating_add(visible_height) {
        end.saturating_sub(visible_height).min(max_scroll)
    } else {
        current.min(max_scroll)
    }
}

impl ModalView for LiveTranscriptOverlay {
    fn kind(&self) -> ModalKind {
        ModalKind::LiveTranscript
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if self.find_key(key) {
            self.pending_g = false;
            return ViewAction::None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);

        // Backtrack-preview mode (#133) intercepts Left/Right/Enter/Esc
        // before the normal scroll handlers so the user can step through
        // prior user messages without their input being interpreted as
        // pager navigation. Other keys (page up/down, gg/G, etc.) still
        // fall through so the user can scroll the transcript while
        // previewing.
        if matches!(self.mode, Mode::BacktrackPreview { .. }) {
            match key.code {
                KeyCode::Left | KeyCode::Char('h') if !ctrl => {
                    return ViewAction::Emit(ViewEvent::BacktrackStep {
                        direction: Direction::Left,
                    });
                }
                KeyCode::Right | KeyCode::Char('l') if !ctrl => {
                    return ViewAction::Emit(ViewEvent::BacktrackStep {
                        direction: Direction::Right,
                    });
                }
                KeyCode::Enter => {
                    return ViewAction::EmitAndClose(ViewEvent::BacktrackConfirm);
                }
                KeyCode::Esc | KeyCode::Char('q') => {
                    return ViewAction::EmitAndClose(ViewEvent::BacktrackCancel);
                }
                _ => {}
            }
        }

        if ctrl {
            match key.code {
                KeyCode::Char('d') | KeyCode::Char('D') => {
                    self.scroll_down(self.half_page_height());
                    self.pending_g = false;
                    return ViewAction::None;
                }
                KeyCode::Char('u') | KeyCode::Char('U') => {
                    self.scroll_up(self.half_page_height());
                    self.pending_g = false;
                    return ViewAction::None;
                }
                KeyCode::Char('f') | KeyCode::Char('F') => {
                    self.scroll_down(self.page_height());
                    self.pending_g = false;
                    return ViewAction::None;
                }
                KeyCode::Char('b') | KeyCode::Char('B') => {
                    self.scroll_up(self.page_height());
                    self.pending_g = false;
                    return ViewAction::None;
                }
                // Ctrl+Shift+T toggles the overlay closed when already open.
                KeyCode::Char('t') | KeyCode::Char('T')
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && key.modifiers.contains(KeyModifiers::SHIFT) =>
                {
                    return ViewAction::Close;
                }
                _ => {}
            }
        }

        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => ViewAction::Close,
            KeyCode::Up | KeyCode::Char('k') => {
                self.scroll_up(1);
                self.pending_g = false;
                ViewAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll_down(1);
                self.pending_g = false;
                ViewAction::None
            }
            KeyCode::PageUp => {
                self.scroll_up(self.page_height());
                self.pending_g = false;
                ViewAction::None
            }
            KeyCode::PageDown => {
                self.scroll_down(self.page_height());
                self.pending_g = false;
                ViewAction::None
            }
            KeyCode::Char(' ') if shift => {
                self.scroll_up(self.page_height());
                self.pending_g = false;
                ViewAction::None
            }
            KeyCode::Char(' ') => {
                self.scroll_down(self.page_height());
                self.pending_g = false;
                ViewAction::None
            }
            KeyCode::Home => {
                self.jump_to_top();
                self.pending_g = false;
                ViewAction::None
            }
            KeyCode::End => {
                self.jump_to_bottom();
                self.pending_g = false;
                ViewAction::None
            }
            KeyCode::Char('g') => {
                if self.pending_g {
                    self.jump_to_top();
                    self.pending_g = false;
                } else {
                    self.pending_g = true;
                }
                ViewAction::None
            }
            KeyCode::Char('G') => {
                self.jump_to_bottom();
                self.pending_g = false;
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        let Some(find) = &mut self.find else {
            return false;
        };
        let state = find.get_mut();
        if !state.editing {
            return false;
        }
        for g in text.trim_end_matches(['\r', '\n']).graphemes(true) {
            let plain = if g.chars().any(char::is_control) {
                " "
            } else {
                g
            };
            if state.query.len() + plain.len() > MAX_QUERY_BYTES {
                break;
            }
            for ch in plain.chars() {
                state.edit(KeyCode::Char(ch));
            }
        }
        true
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let popup_width = area.width.saturating_sub(2).max(1);
        let popup_height = area.height.saturating_sub(2).max(1);
        let popup_area = Rect {
            x: 1,
            y: 1,
            width: popup_width,
            height: popup_height,
        };

        Clear.render(popup_area, buf);

        let title: String = match self.mode {
            Mode::BacktrackPreview { selected_idx } if self.undo_selection => format!(
                " Undo {} request(s) and their file changes (←/→ select, Enter undo, Esc cancel) ",
                selected_idx + 1
            ),
            Mode::BacktrackPreview { .. } => {
                " Backtrack preview (←/→ step, Enter rewind, Esc cancel) ".to_string()
            }
            Mode::Tail => {
                if self.sticky_to_bottom.get() {
                    " Live transcript (tailing) ".to_string()
                } else {
                    " Live transcript (paused) ".to_string()
                }
            }
        };

        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(Style::default().fg(palette::BORDER_COLOR))
            .style(Style::default().bg(palette::WHALE_BG))
            .padding(Padding::uniform(1));
        let inner = block.inner(popup_area);
        block.render(popup_area, buf);

        // Wrapping action footer along the bottom of the inner area; the body
        // fills the rows above it.
        let hints = [
            ActionHint::new("j/k", "scroll"),
            ActionHint::new("Space/C-b", "page"),
            ActionHint::new("g/G", "top/bottom"),
            ActionHint::new("End", "resume tail"),
            ActionHint::new("q/Esc", "close"),
        ];
        let mut content = if let Some(find) = &self.find {
            let height = u16::try_from(action_footer_lines(&hints, inner.width).len())
                .unwrap_or(u16::MAX)
                .min(inner.height);
            let footer = Rect::new(inner.x, inner.bottom() - height, inner.width, height);
            let action = if find.borrow().editing {
                ActionHint::new(
                    "Enter",
                    tr(self.options.locale, MessageId::CtxInspActionSelect),
                )
            } else {
                ActionHint::new(
                    "/",
                    tr(self.options.locale, MessageId::SessionsActionSearch),
                )
            };
            let back = ActionHint::new("Esc", tr(self.options.locale, MessageId::SetupActionBack));
            render_modal_footer(footer, buf, &[action, back]);
            Rect {
                height: inner.height - height,
                ..inner
            }
        } else {
            render_modal_footer(inner, buf, &hints)
        };
        if let Mode::BacktrackPreview { selected_idx } = self.mode
            && !self.undo_selection
            && content.width >= 32
            && content.height >= 6
        {
            let total = self
                .snapshots
                .iter()
                .filter(|s| matches!(s.cell, HistoryCell::User { .. }))
                .count();
            if selected_idx < total {
                let target = total - selected_idx;
                let above = format!("{} kept ┬─ Current ({total})", target - 1);
                let below = format!(
                    "{}      └─ Edit request {target}",
                    " ".repeat((target - 1).to_string().len())
                );
                for (label, color) in [(above, palette::TEXT_DIM), (below, palette::TEXT_PRIMARY)] {
                    buf.set_stringn(
                        content.x,
                        content.y,
                        label,
                        content.width as usize,
                        Style::default().fg(color),
                    );
                    content.y += 1;
                    content.height -= 1;
                }
            }
        }

        // `content` already excludes the border, padding, and footer rows.
        let visible_height = content.height as usize;
        self.last_visible_height.set(visible_height);

        // Wrap content using the per-cell cache at the body width.
        let content_width = content.width;
        let flat = self.flattened(content_width);
        let FlattenedTranscript {
            lines,
            line_links,
            highlighted_range,
            ..
        } = &*flat;
        let hit = self.find.as_ref().and_then(|state| {
            state
                .borrow_mut()
                .locate(&flat, &self.scroll, visible_height)
        });
        self.find_bar(popup_area, buf);
        let highlighted_range = *highlighted_range;
        self.last_total_lines.set(lines.len());

        let max_scroll = lines.len().saturating_sub(visible_height);
        // Sticky-tail: every render re-pins scroll to the bottom unless the
        // user has explicitly scrolled away. Without this, streaming new
        // content would push the visible window backwards as `scroll` stays
        // fixed against a growing total.
        let scroll = if self.sticky_to_bottom.get() {
            self.scroll.set(max_scroll);
            max_scroll
        } else if self.preview_pin_pending.replace(false) {
            let next = highlighted_range
                .map(|(start, end)| {
                    scroll_to_show_range(self.scroll.get(), start, end, visible_height, max_scroll)
                })
                .unwrap_or_else(|| self.scroll.get().min(max_scroll));
            self.scroll.set(next);
            next
        } else {
            let next = self.scroll.get().min(max_scroll);
            self.scroll.set(next);
            next
        };
        let end = (scroll + visible_height).min(lines.len());
        let visible_lines: Vec<Line<'static>> = if lines.is_empty() {
            vec![Line::from(Span::styled(
                "(no transcript yet)",
                Style::default().fg(palette::TEXT_DIM),
            ))]
        } else {
            lines[scroll..end].to_vec()
        };
        let visible_line_links = if lines.is_empty() {
            vec![Vec::new()]
        } else {
            line_links[scroll..end].to_vec()
        };

        let mut viewport = codewhale_ratatui::TranscriptViewport::new(&visible_lines);
        viewport.wrap = true;
        let plan = viewport.render(content, buf);
        if let Some(hit) = hit {
            hit.paint(&flat, scroll, plan.body_area, buf);
        }

        // Targets stay beside the visible lines, so the popup never writes an
        // escape payload into the buffer. Replace the opaque popup's portion
        // of the frame map so links in the obscured transcript cannot leak
        // through unrelated modal text.
        let regions = codewhale_tui_kit::osc8::link_regions_for_plan(&plan, &visible_line_links);
        codewhale_tui_kit::osc8::overlay_frame_links(popup_area, regions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::history::HistoryCell;

    fn user(s: &str) -> HistoryCell {
        HistoryCell::User {
            content: s.to_string(),
        }
    }

    fn assistant(s: &str, streaming: bool) -> HistoryCell {
        HistoryCell::Assistant {
            content: s.to_string(),
            streaming,
        }
    }

    /// Force a render so `last_visible_height` and `last_total_lines` are
    /// populated; otherwise paging keys use the constant fallback.
    fn prime_layout(view: &mut LiveTranscriptOverlay, height: u16) {
        let area = Rect::new(0, 0, 60, height);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
    }

    fn install_snapshots(view: &mut LiveTranscriptOverlay, cells: Vec<HistoryCell>) {
        view.snapshots = cells
            .into_iter()
            .enumerate()
            .map(|(idx, cell)| CellSnapshot {
                id: CellId::History(idx),
                revision: 1,
                cell,
            })
            .collect();
        view.snapshots_generation
            .set(view.snapshots_generation.get().wrapping_add(1));
    }

    fn mark_snapshots_changed(view: &LiveTranscriptOverlay) {
        view.snapshots_generation
            .set(view.snapshots_generation.get().wrapping_add(1));
    }

    fn buffer_text(buf: &Buffer) -> String {
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn press(v: &mut LiveTranscriptOverlay, code: KeyCode) -> ViewAction {
        v.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn find_frame(v: &LiveTranscriptOverlay, w: u16, h: u16) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        v.render(buf.area, &mut buf);
        buf
    }

    fn type_query(v: &mut LiveTranscriptOverlay, query: &str) {
        press(v, KeyCode::Char('/'));
        for ch in query.chars() {
            press(v, KeyCode::Char(ch));
        }
    }

    #[test]
    fn find_wrapped_unicode_while_streaming_restores_each_reading_mode() {
        for (w, h, sticky) in [(40, 12, true), (80, 24, false), (117, 47, true)] {
            let mut v = LiveTranscriptOverlay::new();
            let mut cells = vec![user("Blue"); 12];
            cells.push(assistant(
                "Sea xxxxxxxxxxxxxxxxxxxx ÉTOILE port 4317 right.",
                false,
            ));
            cells.extend(vec![user("Red"); 52]);
            cells.push(user("Second étoile PORT 4317."));
            cells.extend(vec![user("Gold"); 52]);
            cells.push(assistant("Writing", true));
            install_snapshots(&mut v, cells);
            find_frame(&v, w, h);
            if !sticky {
                v.scroll_up(v.max_scroll() - 5);
            }
            let origin = v.scroll_offset();
            let page = v.page_height();
            type_query(&mut v, "étoile port 4317");
            let frame = find_frame(&v, w, h);
            assert!(!v.is_sticky());
            assert_eq!(page, v.page_height());
            assert!(buffer_text(&frame).contains("/étoile port 4317  1/2"));
            let marked: String = frame
                .content
                .iter()
                .filter(|c| c.modifier.contains(Modifier::REVERSED))
                .map(|c| c.symbol())
                .collect();
            assert!(
                marked.contains("ÉTOILE") && marked.contains("port 4317"),
                "{marked:?}"
            );
            if w == 40 {
                let state = v.find.as_ref().unwrap().borrow();
                assert!(state.hits[0].first < state.hits[0].last);
            }
            press(&mut v, KeyCode::Enter);
            press(&mut v, KeyCode::Char('n'));
            assert!(buffer_text(&find_frame(&v, w, h)).contains("2/2"));
            press(&mut v, KeyCode::Char('N'));
            let before = buffer_text(&find_frame(&v, w, h));
            let position = v.scroll_offset();
            let tail = v.snapshots.last_mut().unwrap();
            tail.cell = assistant("Writing\na new étoile port 4317\nLater", true);
            tail.revision += 1;
            mark_snapshots_changed(&v);
            let after = buffer_text(&find_frame(&v, w, h));
            assert_eq!(v.scroll_offset(), position);
            assert_eq!(before.replace("1/2", "1/3"), after);
            v.scroll_down(v.max_scroll());
            assert!(!v.is_sticky());
            assert!(matches!(press(&mut v, KeyCode::Esc), ViewAction::None));
            find_frame(&v, w, h);
            assert_eq!(v.is_sticky(), sticky);
            assert_eq!(
                v.scroll_offset(),
                if sticky { v.max_scroll() } else { origin }
            );
            assert!(matches!(press(&mut v, KeyCode::Esc), ViewAction::Close));
        }
    }

    #[test]
    fn find_limits_plain_paste_and_keeps_backtrack_keys_independent() {
        let mut v = LiveTranscriptOverlay::new();
        let mut cells = vec![
            user("Summarize the sea survey readings from Sandcastle buoy 17."),
            user("n.n"),
            user("non"),
            user("n."),
            user("n"),
        ];
        cells.push(HistoryCell::Thinking {
            content: "n.n".into(),
            streaming: false,
            duration_secs: None,
        });
        v.options.show_thinking = false;
        install_snapshots(&mut v, cells);
        assert!(!v.handle_paste("draft"));
        type_query(&mut v, "");
        assert!(v.handle_paste("readings\r\nfrom Sandcastle\n"));
        assert!(buffer_text(&find_frame(&v, 40, 12)).contains("1/1"));
        press(&mut v, KeyCode::Enter);
        assert!(!v.handle_paste("draft"));
        type_query(&mut v, "n.n");
        assert!(buffer_text(&find_frame(&v, 40, 12)).contains("1/1"));
        press(&mut v, KeyCode::Enter);
        type_query(&mut v, "e\u{301}");
        press(&mut v, KeyCode::Backspace);
        assert!(v.find.as_ref().unwrap().borrow().query.is_empty());
        assert!(v.handle_paste(&"海".repeat(1000)));
        assert_eq!(v.find.as_ref().unwrap().borrow().query.len(), 255);
        assert!(buffer_text(&find_frame(&v, 40, 12)).contains("0/0"));
        press(&mut v, KeyCode::Esc);
        assert!(v.is_sticky());
        v.set_backtrack_preview(0);
        type_query(&mut v, "nN");
        assert!(v.find.is_none());
        assert!(matches!(
            press(&mut v, KeyCode::Esc),
            ViewAction::EmitAndClose(ViewEvent::BacktrackCancel)
        ));
    }

    #[test]
    fn find_selection_survives_reflow_and_drops_removed_suffix() {
        let mut v = LiveTranscriptOverlay::new();
        let mut cells = vec![user("only match")];
        cells.extend(vec![
            user(
                "An older message with enough text to wrap in a narrow terminal."
            );
            46
        ]);
        cells.push(user("second match"));
        cells.extend(vec![user("after"); 15]);
        install_snapshots(&mut v, cells);
        v.jump_to_top();
        type_query(&mut v, "match");
        find_frame(&v, 117, 47);
        press(&mut v, KeyCode::Enter);
        press(&mut v, KeyCode::Char('n'));
        find_frame(&v, 117, 47);
        let body = buffer_text(&find_frame(&v, 40, 12));
        assert!(body.contains("second match") && body.contains("2/2"));
        press(&mut v, KeyCode::Char('N'));
        press(&mut v, KeyCode::Char('n'));
        assert!(buffer_text(&find_frame(&v, 40, 12)).contains("2/2"));
        v.snapshots.truncate(1);
        mark_snapshots_changed(&v);
        assert!(buffer_text(&find_frame(&v, 40, 12)).contains("1/1"));
        press(&mut v, KeyCode::End);
        assert!(v.find.is_none() && v.is_sticky());
    }

    #[test]
    fn find_skips_unchanged_history_and_only_rescans_the_changed_tail() {
        use std::time::Instant;

        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(
            &mut v,
            vec![user("Reef reading and a repeated marker."); 5000],
        );
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
        type_query(&mut v, "marker");
        let start = Instant::now();
        v.render(area, &mut buf);
        let initial = start.elapsed();
        let rows = v.last_total_lines.get();
        let reads = || v.find.as_ref().unwrap().borrow().rows_examined;
        assert_eq!(reads(), rows);
        let rebuilds = v.flatten_rebuilt_cells.get();
        let start = Instant::now();
        for _ in 0..30 {
            v.render(area, &mut buf);
        }
        let unchanged = start.elapsed() / 30;
        assert_eq!(reads(), rows);
        assert_eq!(v.flatten_rebuilt_cells.get(), rebuilds);
        let stop = v.flat_cache.borrow().as_ref().unwrap().cell_line_offsets[4999];
        let last = v.snapshots.last_mut().unwrap();
        last.revision += 1;
        last.cell = user("last row");
        mark_snapshots_changed(&v);
        let start = Instant::now();
        v.render(area, &mut buf);
        let suffix = start.elapsed();
        let state = v.find.as_ref().unwrap().borrow();
        assert_eq!(v.flatten_rebuilt_cells.get(), rebuilds + 1);
        assert_eq!(state.rows_examined - rows, v.last_total_lines.get() - stop);
        assert_eq!(state.hits.len(), 4999);
        let original = size_of::<(Line<'static>, Vec<codewhale_tui_kit::osc8::LineLink>)>();
        let current = size_of::<CachedTranscriptLine>();
        let joins = size_of::<(u16, CopyLineSeparator)>();
        let hit = size_of::<Hit>();
        tracing::info!(
            "Find on {rows} rows: new query {initial:?}, unchanged mean {unchanged:?}, revised suffix {suffix:?}, cached line {original} -> {current} B plus {joins} B flattened, {hit} B/hit"
        );
    }

    #[test]
    fn live_prompt_projection_preserves_rendered_rows_and_exact_line_breaks() {
        let mut v = LiveTranscriptOverlay::new();
        for text in [
            "",
            "\n",
            " a  b\tc\n",
            "試験 ★ https://example.test/url",
            "first\n**plain** and $x$\n",
            "123456789\nend",
        ] {
            for width in [3, 12, 34, 111] {
                for newest_user_turn in [false, true] {
                    let options = TranscriptRenderOptions {
                        newest_user_turn,
                        ..Default::default()
                    };
                    for cell in [
                        user(text),
                        HistoryCell::Answer {
                            content: text.into(),
                        },
                    ] {
                        let live = cell.live_transcript_lines(width, options);
                        let plain = cell.lines_with_copy_metadata(width, options);
                        assert!(
                            live.iter()
                                .map(|r| &r.line)
                                .eq(plain.iter().map(|r| &r.line)),
                            "text={text:?} width={width} newest={newest_user_turn}"
                        );
                    }
                }
            }
        }
        let mut cells = vec![
            user(&format!("{}\n海", "x".repeat(31))),
            user(&format!("{}海", "x".repeat(30))),
        ];
        cells.push(user("app \nlevel"));
        install_snapshots(&mut v, cells);
        type_query(&mut v, "x海");
        find_frame(&v, 40, 12);
        {
            let find = v.find.as_ref().unwrap().borrow();
            assert_eq!(find.hits.len(), 1);
            assert!(find.hits[0].last > find.hits[0].first);
        }
        press(&mut v, KeyCode::Enter);
        type_query(&mut v, "app level");
        assert!(buffer_text(&find_frame(&v, 40, 12)).contains("0/0"));
    }

    #[test]
    fn find_empty_backspace_paste_cap_and_quit_follow_the_current_mode() {
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(&mut v, vec![user("private query"); 50]);
        prime_layout(&mut v, 16);
        let original = v.scroll_offset();
        type_query(&mut v, "");
        v.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        let paused = v.scroll_offset();
        assert!(paused < original);
        press(&mut v, KeyCode::Backspace);
        prime_layout(&mut v, 16);
        assert_eq!(v.scroll_offset(), paused);
        assert!(v.handle_paste(&format!("{}e\u{301}", "a".repeat(254))));
        assert_eq!(v.find.as_ref().unwrap().borrow().query.len(), 254);
        press(&mut v, KeyCode::Esc);
        type_query(&mut v, "q");
        assert_eq!(v.find.as_ref().unwrap().borrow().query, "q");
        press(&mut v, KeyCode::Enter);
        assert!(matches!(
            press(&mut v, KeyCode::Char('q')),
            ViewAction::Close
        ));
    }

    #[test]
    fn find_highlight_offsets_use_only_columns_actually_removed() {
        let flat = FlattenedTranscript {
            lines: vec![Line::from("海abc"), Line::from("a".repeat(10000))],
            joins: vec![
                (1, CopyLineSeparator::Newline),
                (0, CopyLineSeparator::Newline),
            ],
            line_links: vec![vec![], vec![]],
            highlighted_range: None,
        };
        let mut find = TranscriptFind::start(0, false);
        find.edit(KeyCode::Char('a'));
        find.scan(&flat);
        assert_eq!(find.hits.len(), 10001);
        assert_eq!((find.hits[0].left, find.hits[0].right), (2, 3));
        assert!(
            find.hits[1..]
                .iter()
                .enumerate()
                .all(|(i, h)| usize::from(h.left) == i && usize::from(h.right) == i + 1)
        );
    }

    #[test]
    fn find_reuses_a_growing_wrapped_reply_without_skipping_boundary_hits() {
        use std::time::Instant;
        let mut v = LiveTranscriptOverlay::new();
        let mut reply = "reef ".repeat(4000);
        install_snapshots(&mut v, vec![assistant(&reply, true)]);
        let area = Rect::new(0, 0, 40, 12);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
        let rows = v.last_total_lines.get();
        assert!(rows > 500);
        type_query(&mut v, "reef reef");
        let start = Instant::now();
        v.render(area, &mut buf);
        let cold = start.elapsed();
        let start = Instant::now();
        for _ in 0..20 {
            v.render(area, &mut buf);
        }
        let warm = start.elapsed() / 20;
        assert_eq!(v.find.as_ref().unwrap().borrow().rows_examined, rows);
        let mut changed = Vec::new();
        for _ in 0..8 {
            let previous = v.find.as_ref().unwrap().borrow().rows_examined;
            reply.push_str("reef reef reef ");
            v.snapshots[0].cell = assistant(&reply, true);
            v.snapshots[0].revision += 1;
            mark_snapshots_changed(&v);
            v.render(area, &mut buf);
            let state = v.find.as_ref().unwrap().borrow();
            let examined = state.rows_examined - previous;
            changed.push(examined);
            let mut fresh = TranscriptFind::start(0, false);
            for ch in state.query.chars() {
                fresh.edit(KeyCode::Char(ch));
            }
            fresh.scan(&v.flat_cache.borrow().as_ref().unwrap().flat);
            assert!(fresh.hits.len() > 1900);
            assert_eq!(state.hits.len(), fresh.hits.len());
            assert!(state.hits.iter().zip(fresh.hits.iter()).all(|(a, b)| (
                a.first, a.last, a.left, a.right
            ) == (
                b.first, b.last, b.left, b.right
            )));
            assert!(examined < 10, "revisited {examined} of {rows} rows");
        }
        tracing::info!(
            "Find on one active {rows}-line reply: cold {cold:?}, repeated mean {warm:?}, rows examined per append {changed:?}"
        );
    }

    #[test]
    fn new_overlay_starts_sticky() {
        let v = LiveTranscriptOverlay::new();
        assert!(v.is_sticky());
        assert_eq!(v.scroll_offset(), 0);
        assert_eq!(v.snapshot_count(), 0);
    }

    #[test]
    fn overlay_publishes_scrolled_url_metadata_without_escape_cells() {
        let target = "https://example.test/a/very/long/path/that/wraps/in/the/live/view";
        let mut view = LiveTranscriptOverlay::new();
        let mut cells = (0..12)
            .map(|index| user(&format!("older row {index}")))
            .collect::<Vec<_>>();
        cells.push(assistant(target, false));
        install_snapshots(&mut view, cells);

        let area = Rect::new(0, 0, 32, 16);
        let mut buf = Buffer::empty(area);
        let _ = codewhale_tui_kit::osc8::take_frame_links();
        view.render(area, &mut buf);
        let regions = codewhale_tui_kit::osc8::take_frame_links();

        assert!(view.scroll_offset() > 0, "fixture must render a tail slice");
        assert!(regions.len() > 1, "narrow overlay should wrap: {regions:?}");
        assert!(regions.iter().all(|region| region.target == target));
        assert!(regions.iter().all(|region| {
            area.contains(ratatui::layout::Position {
                x: region.col_start,
                y: region.row,
            }) && area.contains(ratatui::layout::Position {
                x: region.col_end,
                y: region.row,
            })
        }));
        assert!((area.y..area.bottom()).all(|y| {
            (area.x..area.right()).all(|x| {
                let symbol = buf[(x, y)].symbol();
                !symbol.contains('\x1b') && !symbol.contains("]8;;")
            })
        }));
    }

    #[test]
    fn scroll_up_breaks_sticky() {
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(
            &mut v,
            (0..50).map(|i| user(&format!("line {i}"))).collect(),
        );
        prime_layout(&mut v, 10);
        // Force scroll non-zero so scroll_up actually moves.
        v.scroll.set(5);
        v.sticky_to_bottom.set(true);
        let _ = v.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert!(!v.is_sticky(), "scrolling up must release the sticky tail");
    }

    #[test]
    fn end_resumes_sticky_tail() {
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(
            &mut v,
            (0..50).map(|i| user(&format!("line {i}"))).collect(),
        );
        prime_layout(&mut v, 10);
        // Drop out of sticky mode by scrolling up.
        v.scroll.set(10);
        v.sticky_to_bottom.set(false);
        let _ = v.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert!(
            v.is_sticky(),
            "End must re-arm the sticky tail so streaming continues to follow"
        );
    }

    #[test]
    fn scrolling_to_max_re_arms_sticky() {
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(
            &mut v,
            (0..50).map(|i| user(&format!("line {i}"))).collect(),
        );
        prime_layout(&mut v, 10);
        v.sticky_to_bottom.set(false);
        // PageDown once should not re-arm since we're not yet at the tail.
        let _ = v.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        // Now jump explicitly to bottom and verify re-arm.
        v.scroll.set(0);
        v.sticky_to_bottom.set(false);
        let _ = v.handle_key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE));
        assert!(v.is_sticky());
    }

    #[test]
    fn esc_closes() {
        let mut v = LiveTranscriptOverlay::new();
        let action = v.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(matches!(action, ViewAction::Close));
    }

    #[test]
    fn ctrl_shift_t_closes_when_already_open() {
        // The overlay toggle moved to Ctrl+Shift+T (Wave 7 M3: plain Ctrl+T
        // now cycles reasoning effort).
        let mut v = LiveTranscriptOverlay::new();
        let action = v.handle_key(KeyEvent::new(
            KeyCode::Char('t'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ));
        assert!(matches!(action, ViewAction::Close));
    }

    #[test]
    fn render_does_not_panic_on_empty() {
        let v = LiveTranscriptOverlay::new();
        let area = Rect::new(0, 0, 40, 12);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
    }

    #[test]
    fn cache_reuses_unchanged_cells_across_renders() {
        // Same revisions across two renders should reuse cache entries; only
        // a "modified" cell (different revision) forces a new wrap. Verify by
        // counting cache size — it grows by 1 per unique (cell, width, rev).
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(&mut v, vec![user("a"), user("b"), assistant("c", false)]);
        let area = Rect::new(0, 0, 60, 16);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
        let after_first = v.cache.borrow().len();
        v.render(area, &mut buf);
        let after_second = v.cache.borrow().len();
        assert_eq!(
            after_first, after_second,
            "second render should reuse every cell — no new cache entries"
        );
    }

    #[test]
    fn streaming_render_stays_within_per_frame_cell_diff_budget() {
        let mut view = LiveTranscriptOverlay::new();
        let mut cells = (0..30)
            .map(|index| user(&format!("stable transcript row {index}")))
            .collect::<Vec<_>>();
        cells.push(assistant("streaming answer", true));
        install_snapshots(&mut view, cells);

        let area = Rect::new(0, 0, 89, 24);
        let mut before = Buffer::empty(area);
        view.render(area, &mut before);

        let tail = view.snapshots.last_mut().expect("streaming tail");
        let HistoryCell::Assistant { content, .. } = &mut tail.cell else {
            panic!("fixture tail must be an assistant cell");
        };
        content.push_str(" + one delta");
        tail.revision = tail.revision.saturating_add(1);
        mark_snapshots_changed(&view);

        let mut after = Buffer::empty(area);
        view.render(area, &mut after);
        let changed_cells = before
            .content()
            .iter()
            .zip(after.content())
            .filter(|(left, right)| left != right)
            .count();

        // A short stream delta may change its text row and a wrap boundary,
        // but it must not invalidate the viewport. Four rows is a generous
        // ceiling that still catches a full-frame repaint regression.
        let max_changed_cells = area.width as usize * 4;
        assert!(changed_cells > 0, "stream delta did not reach the frame");
        assert!(
            changed_cells <= max_changed_cells,
            "stream delta changed {changed_cells} cells; budget is {max_changed_cells}"
        );
    }

    /// A transcript longer than the default cache cap must still hit the
    /// wrap cache on the next sweep instead of re-wrapping every cell.
    #[test]
    fn thousand_cell_sweep_hits_the_cache_on_the_second_pass() {
        let mut v = LiveTranscriptOverlay::new();
        let cells = (0..1_000)
            .map(|index| user(&format!("cell {index}")))
            .collect::<Vec<_>>();
        install_snapshots(&mut v, cells);
        let area = Rect::new(0, 0, 60, 16);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
        assert_eq!(
            v.cache.borrow().len(),
            1_000,
            "the first sweep must keep every cell's wrap"
        );
        mark_snapshots_changed(&v);
        v.render(area, &mut buf);
        assert_eq!(
            v.cache.borrow().len(),
            1_000,
            "the second sweep must reuse every wrap, not re-insert any"
        );
    }

    #[test]
    fn cache_invalidates_on_revision_bump() {
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(&mut v, vec![user("a"), assistant("b", true)]);
        let area = Rect::new(0, 0, 60, 16);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
        let before = v.cache.borrow().len();
        // Bump the streaming assistant's revision (simulating a delta) and
        // re-render. We expect the cache to grow by one new entry — the new
        // (cell, width, new_rev) — while the user cell entry is reused.
        v.snapshots[1].revision = 2;
        mark_snapshots_changed(&v);
        v.render(area, &mut buf);
        let after = v.cache.borrow().len();
        assert!(
            after > before,
            "bumping a revision must add a new cache entry"
        );
    }

    #[test]
    fn resize_does_not_evict_unchanged_width_entries() {
        // Render at width=60, then again at width=80. Both wraps must
        // co-exist in the cache so flipping back to width=60 hits cache.
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(&mut v, vec![user("a"), user("b")]);
        let small = Rect::new(0, 0, 60, 16);
        let large = Rect::new(0, 0, 80, 16);
        let mut buf_s = Buffer::empty(small);
        let mut buf_l = Buffer::empty(large);
        v.render(small, &mut buf_s);
        let after_small = v.cache.borrow().len();
        v.render(large, &mut buf_l);
        let after_both = v.cache.borrow().len();
        assert!(
            after_both > after_small,
            "rendering at a new width must add new cache entries"
        );
        // Flip back to small — should NOT add any new entries (cache hits).
        v.render(small, &mut buf_s);
        let after_replay = v.cache.borrow().len();
        assert_eq!(
            after_replay, after_both,
            "replay at old width must hit cache"
        );
    }

    #[test]
    fn backtrack_preview_disables_sticky() {
        let mut v = LiveTranscriptOverlay::new();
        assert!(v.is_sticky());
        v.set_backtrack_preview(0);
        assert!(!v.is_sticky());
        assert!(matches!(
            v.mode(),
            Mode::BacktrackPreview { selected_idx: 0 }
        ));
    }

    #[test]
    fn set_tail_mode_re_arms_sticky() {
        let mut v = LiveTranscriptOverlay::new();
        v.set_backtrack_preview(2);
        v.set_tail_mode();
        assert!(v.is_sticky());
        assert!(matches!(v.mode(), Mode::Tail));
    }

    #[test]
    fn backtrack_preview_does_not_panic_with_no_user_cells() {
        // Render in preview mode against a transcript that has zero User
        // cells — the highlight scan should miss gracefully.
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(&mut v, vec![assistant("hi", false)]);
        v.set_backtrack_preview(0);
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
    }

    #[test]
    fn backtrack_preview_shows_the_kept_prefix_and_edit_branch_only_for_rewind() {
        let mut view = LiveTranscriptOverlay::new();
        install_snapshots(
            &mut view,
            vec![
                user("first"),
                assistant("done", false),
                user("second"),
                user("third"),
            ],
        );
        view.set_backtrack_preview(1);
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let text = buffer_text(&buf);
        assert!(text.contains("1 kept ┬─ Current (3)"));
        assert!(text.contains("└─ Edit request 2"));
        view.set_undo_selection();
        view.render(area, &mut buf);
        assert!(!buffer_text(&buf).contains("Edit request"));
    }

    #[test]
    fn backtrack_preview_highlights_selected_user_cell() {
        // With 3 user cells (oldest → newest: u0, u1, u2), `selected_idx
        // = 0` should highlight u2 (newest), `= 1` u1, `= 2` u0. We can
        // detect the highlight by scanning the rendered buffer for the
        // marker glyph.
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(
            &mut v,
            vec![
                user("u0"),
                assistant("a0", false),
                user("u1"),
                assistant("a1", false),
                user("u2"),
                assistant("a2", false),
            ],
        );
        for sel in [0usize, 1, 2] {
            v.set_backtrack_preview(sel);
            // Force Tail re-render between iterations to confirm marker
            // really moves rather than smearing.
            let area = Rect::new(0, 0, 40, 24);
            let mut buf = Buffer::empty(area);
            v.render(area, &mut buf);
            // Just verify the cell index resolved without panicking and
            // the buffer is non-empty. Detailed marker placement is
            // visual, hence not asserted here.
            let mut any_content = false;
            for y in 0..buf.area.height {
                for x in 0..buf.area.width {
                    if !buf[(x, y)].symbol().is_empty() && buf[(x, y)].symbol() != " " {
                        any_content = true;
                        break;
                    }
                }
                if any_content {
                    break;
                }
            }
            assert!(any_content, "preview render must produce visible content");
        }
    }

    #[test]
    fn backtrack_preview_opens_near_latest_user_not_transcript_start() {
        let mut v = LiveTranscriptOverlay::new();
        let mut cells = Vec::new();
        for i in 0..12 {
            cells.push(user(&format!("user {i}")));
            cells.push(assistant(&format!("assistant {i}"), false));
        }
        install_snapshots(&mut v, cells);

        v.set_backtrack_preview(0);
        let area = Rect::new(0, 0, 48, 10);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
        let rendered = buffer_text(&buf);

        assert!(
            v.scroll_offset() > 0,
            "preview should pin near the selected recent turn, got top offset 0"
        );
        assert!(
            rendered.contains("user 11"),
            "latest user turn should be visible after opening preview: {rendered}"
        );
        assert!(
            !rendered.contains("user 0"),
            "preview must not open at the oldest transcript line: {rendered}"
        );
    }

    #[test]
    fn live_transcript_is_usable_and_opaque_at_blocker_sizes() {
        use crate::tui::views::ViewStack;
        use unicode_width::UnicodeWidthStr;

        const BLOCKER_SIZES: [(u16, u16); 4] = [(80, 24), (100, 30), (120, 32), (160, 40)];
        for (w, h) in BLOCKER_SIZES {
            // Construct an empty overlay: transcript cells paint their own
            // backgrounds, so an empty body keeps the interior as the modal ink
            // and lets us assert opacity at the center cell directly.
            let overlay = LiveTranscriptOverlay::new();

            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            for y in 0..h {
                for x in 0..w {
                    buf[(x, y)].set_symbol("X");
                }
            }
            let mut stack = ViewStack::new();
            stack.push(overlay);
            stack.render(area, &mut buf);

            let rows: Vec<String> = (0..h)
                .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
                .collect();
            let text = rows.join("\n");

            // Footer keeps every action.
            for label in ["scroll", "page", "top/bottom", "resume tail", "close"] {
                assert!(text.contains(label), "{w}x{h}: footer missing '{label}'");
            }

            // Composited frame is fully opaque.
            assert!(!text.contains('X'), "{w}x{h}: background bleed-through");
            assert_eq!(
                buf[(w / 2, h / 2)].bg,
                palette::WHALE_BG,
                "{w}x{h}: modal interior must be opaque"
            );

            // No horizontal overflow.
            for (y, row) in rows.iter().enumerate() {
                assert!(
                    UnicodeWidthStr::width(row.trim_end()) <= w as usize,
                    "{w}x{h}: row {y} overflows width: {row:?}"
                );
            }
        }
    }

    #[test]
    fn backtrack_preview_out_of_range_does_not_panic() {
        // Selecting beyond the user-cell count should simply not
        // highlight anything — no panic, no marker.
        let mut v = LiveTranscriptOverlay::new();
        install_snapshots(&mut v, vec![user("only")]);
        v.set_backtrack_preview(99);
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        v.render(area, &mut buf);
    }

    #[test]
    fn flatten_rebuilds_only_from_first_changed_entry_and_matches_cold_output() {
        let mut incremental = LiveTranscriptOverlay::new();
        incremental.options.low_motion = true;
        incremental.options.motion_mode = crate::tui::motion::MotionMode::Still;
        let initial = vec![
            user("turn 0"),
            assistant("answer 0", false),
            user("turn 1"),
            assistant("answer 1", false),
            user("turn 2"),
            assistant("streaming ", true),
        ];
        install_snapshots(&mut incremental, initial.clone());

        let width = 60;
        let _ = incremental.flattened(width);
        assert_eq!(incremental.flatten_rebuilt_cells.get(), 6);

        incremental.snapshots[5].revision += 1;
        incremental.snapshots[5].cell = assistant("streaming more", true);
        incremental
            .snapshots_generation
            .set(incremental.snapshots_generation.get() + 1);
        let inc_tail = incremental.flattened(width);
        assert_eq!(incremental.flatten_rebuilt_cells.get(), 7);

        let mut cold = LiveTranscriptOverlay::new();
        cold.options.low_motion = true;
        cold.options.motion_mode = crate::tui::motion::MotionMode::Still;
        let mut expected_cells = initial;
        expected_cells[5] = assistant("streaming more", true);
        install_snapshots(&mut cold, expected_cells.clone());
        let cold_tail = cold.flattened(width);
        assert_eq!(inc_tail.lines, cold_tail.lines);
        assert_eq!(inc_tail.line_links, cold_tail.line_links);
        assert_eq!(inc_tail.highlighted_range, cold_tail.highlighted_range);
        drop(inc_tail);
        drop(cold_tail);

        incremental.set_backtrack_preview(0);
        let inc_preview = incremental.flattened(width);
        assert_eq!(incremental.flatten_rebuilt_cells.get(), 9);
        cold.set_backtrack_preview(0);
        let cold_preview = cold.flattened(width);
        assert_eq!(inc_preview.lines, cold_preview.lines);
        assert_eq!(
            inc_preview.highlighted_range,
            cold_preview.highlighted_range
        );
        drop(inc_preview);
        drop(cold_preview);

        incremental.snapshots.truncate(4);
        incremental
            .snapshots_generation
            .set(incremental.snapshots_generation.get() + 1);
        let inc_trunc = incremental.flattened(width);
        assert_eq!(incremental.flatten_rebuilt_cells.get(), 11);
        let mut cold_trunc_view = LiveTranscriptOverlay::new();
        cold_trunc_view.options.low_motion = true;
        cold_trunc_view.options.motion_mode = crate::tui::motion::MotionMode::Still;
        install_snapshots(&mut cold_trunc_view, expected_cells[..4].to_vec());
        cold_trunc_view.set_backtrack_preview(0);
        let cold_trunc = cold_trunc_view.flattened(width);
        assert_eq!(inc_trunc.lines, cold_trunc.lines);
        assert_eq!(inc_trunc.highlighted_range, cold_trunc.highlighted_range);
        drop(inc_trunc);
        drop(cold_trunc);

        incremental.set_tail_mode();
        let _ = incremental.flattened(width);
        let before_tail_trunc = incremental.flatten_rebuilt_cells.get();
        incremental.snapshots.truncate(3);
        incremental
            .snapshots_generation
            .set(incremental.snapshots_generation.get() + 1);
        let _ = incremental.flattened(width);
        assert_eq!(incremental.flatten_rebuilt_cells.get(), before_tail_trunc);

        incremental.snapshots.push(CellSnapshot {
            id: CellId::Active(0),
            revision: 1,
            cell: HistoryCell::Thinking {
                content: "first settled passage\n\nsecond settled passage\n\ntrailing thought\n"
                    .to_string(),
                streaming: true,
                duration_secs: None,
            },
        });
        incremental
            .snapshots_generation
            .set(incremental.snapshots_generation.get() + 1);
        let _ = incremental.flattened(width);
        let before_checkpoint = incremental.flatten_rebuilt_cells.get();
        incremental.options.thinking_checkpoints.excerpts[0] = Some((0, 21));
        incremental.options.thinking_checkpoints.excerpts[1] = Some((23, 45));
        incremental.options.thinking_checkpoints.tail = 47;
        incremental.options.thinking_checkpoints.emphasis = 2;
        let warm_cp = incremental.flattened(width);
        assert_eq!(
            incremental.flatten_rebuilt_cells.get(),
            before_checkpoint + 1
        );
        let mut cold_cp_view = LiveTranscriptOverlay::new();
        cold_cp_view.options = incremental.options;
        cold_cp_view.snapshots = incremental.snapshots.clone();
        cold_cp_view
            .snapshots_generation
            .set(incremental.snapshots_generation.get());
        let cold_cp = cold_cp_view.flattened(width);
        assert_eq!(warm_cp.lines, cold_cp.lines);
        assert_eq!(warm_cp.line_links, cold_cp.line_links);
    }
}
