//! Cached transcript rendering for the TUI.
//!
//! ## Per-cell revision caching
//!
//! A whole-transcript cache would re-wrap every cell whenever the streaming
//! Assistant mutates. Instead each index has a paired revision and unchanged
//! cells reuse their wrapped lines. Width, options, fold state, or destructive
//! identity changes bust the affected cache. Streaming therefore scales with
//! changed cells rather than history; width/option changes still bust all
//! cells because wrapping and visibility depend on them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ratatui::{
    style::Style,
    text::{Line, Span},
};

use crate::tui::app::{App, TranscriptSpacing};
use crate::tui::history::{
    CellFoldAction, CellFoldActionTarget, HistoryCell, ToolCell, TranscriptActionOwner,
    TranscriptFold, TranscriptRenderOptions,
};
use codewhale_localization::{MessageId, tr};
use codewhale_tui_kit::scrolling::{TranscriptLineMeta, TranscriptScroll};
use codewhale_tui_kit::ui_text::CopyLineSeparator;

/// Revision-bound render output. Arcs keep cache enumeration O(cells) instead
/// of deep-cloning every rendered line on ambient frames (issue #78); the
/// flattened output owns the only per-frame line copy.
#[derive(Debug)]
struct CachedCell {
    /// Revision at which lines and metadata were rendered.
    revision: u64,
    /// Lines and aligned metadata; no inter-cell spacers. OSC 8 targets never
    /// enter the ratatui cell buffer. Copy separators preserve source hard
    /// newlines while allowing copy to remove visual soft-wrap breaks; prefix
    /// widths strip visual rails. All four vectors remain index-aligned.
    lines: Arc<Vec<Line<'static>>>,
    links: Arc<Vec<Vec<codewhale_tui_kit::osc8::LineLink>>>,
    copy_separators: Arc<Vec<CopyLineSeparator>>,
    copy_prefix_widths: Arc<Vec<usize>>,
    /// Empty/blank facts keep spacing decisions independent of rendered text.
    /// A block ending blank has paid for separation and must not get another.
    is_empty: bool,
    ends_blank: bool,
    after_hidden: bool,
    /// Semantic role and tool grouping feed the explicit boundary matrix, so
    /// spacing never depends on strings, palette, terminal depth, or motion.
    kind: TranscriptBlockKind,
    is_tool_groupable: bool,
    keep_paths_intact: bool,
    fold: Option<TranscriptFold>,
    fold_action: Option<CellFoldAction>,
    workspace_links: Vec<(
        String,
        Option<codewhale_tui_kit::markdown_render::ResolvedLink>,
    )>,
    /// Only the changing Assistant cell carries incremental parser state;
    /// stable lines stay above its replaceable-tail index.
    incremental_markdown:
        Option<Box<codewhale_tui_kit::markdown_render::IncrementalMarkdownRenderCache>>,
    /// Settled form of the animation-mutated hot tail, restored on append so
    /// the stable prefix is not reparsed.
    hot_tail_original: Option<(usize, Line<'static>)>,
}

/// Proof that a live Assistant source only gained appended bytes. Visual-only
/// revision bumps can therefore reuse it; revisions are transformed exactly
/// as they are for `ensure_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StreamingSourceReceipt {
    pub cell_index: usize,
    pub from_revision: u64,
    pub to_revision: u64,
    pub content_len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TranscriptBlockKind {
    User,
    Reply,
    Reasoning,
    Answer,
    ToolAction,
    TurnWork,
    DurableWork,
    System,
    Notice,
}

impl TranscriptBlockKind {
    fn for_cell(cell: &HistoryCell) -> Self {
        match cell {
            HistoryCell::User { .. } => Self::User,
            HistoryCell::Answer { .. } => Self::Reply,
            HistoryCell::Thinking { .. } => Self::Reasoning,
            HistoryCell::Assistant { .. } => Self::Answer,
            HistoryCell::Tool(ToolCell::TurnWork(_)) => Self::TurnWork,
            HistoryCell::Tool(tool) if tool.is_durable_work_receipt() => Self::DurableWork,
            HistoryCell::Tool(_) | HistoryCell::SubAgent(_) => Self::ToolAction,
            HistoryCell::System { .. } => Self::System,
            HistoryCell::Error { .. }
            | HistoryCell::Automation(_)
            | HistoryCell::ApprovalReceipt(_)
            | HistoryCell::Notice(_)
            | HistoryCell::ArchivedContext { .. } => Self::Notice,
        }
    }
}

/// A visible boundary costs one row, because terminal separator rows displace
/// content and two rows add no extra legibility. Only an opt-in spacious turn
/// costs two.
const BLOCK_SEPARATOR_ROWS: usize = 1;

/// Complete transcript spacing vocabulary; no blanket per-cell padding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TranscriptBoundary {
    Joined,
    /// Adjacent tool cells share one compact rail with no per-call padding.
    GroupedTool,
    /// Transition between response phases, tools, Work, or notices.
    Activity,
    Paragraph,
    /// Human turn boundary; visible even at compact density.
    Turn,
}

#[derive(Debug)]
pub struct TranscriptViewCache {
    width: u16,
    options: TranscriptRenderOptions,
    workspace: Option<PathBuf>,
    workspace_changed: bool,
    /// Explicit per-cell fold intent affects rendering without changing cell
    /// revisions. Keyed by original virtual cell index.
    cell_folds: HashMap<usize, TranscriptFold>,
    /// Index of the newest durable Work receipt (checklist / plan snapshot)
    /// in the last pass. When a new one lands the previous newest must
    /// re-render collapsed, and its revision alone would not say so.
    newest_work_receipt: Option<usize>,
    /// Index of the newest user turn in the last pass. Only it carries the
    /// elevated-surface background; when a new prompt lands the previous
    /// newest must re-render on the bare ground, and its revision alone
    /// would not say so.
    newest_user_turn: Option<usize>,
    fold_action_target: Option<CellFoldActionTarget>,
    transcript_action_owner: Option<TranscriptActionOwner>,
    pending_thought: Option<(TranscriptActionOwner, usize)>,
    identity_epoch: Option<u64>,
    fold_action_rendered_cell: Option<usize>,
    /// Per-cell renders plus flattened lines and index-aligned link/selection
    /// metadata. Rail prefix widths strip decoration without glyph guessing
    /// (#1163); deterministic counters measure the production cache path.
    per_cell: Vec<CachedCell>,
    /// `per_cell[i].revision`, kept contiguous. The steady-state check and the
    /// first-changed-cell search compare this against the caller's revisions
    /// without touching a single cached render (#6652).
    seen_revisions: Vec<u64>,
    lines: Vec<Line<'static>>,
    line_links: Vec<Vec<codewhale_tui_kit::osc8::LineLink>>,
    line_meta: Vec<TranscriptLineMeta>,
    /// Visual-only prefix widths let selection copy strip rails without glyph guesses.
    rail_prefix_widths: Vec<usize>,
    /// Flat line index at which each cell's rendered lines begin (hidden
    /// cells record where their successor starts). Lets a suffix rebuild
    /// truncate and an action-hint move repaint without scanning every row.
    cell_line_starts: Vec<usize>,
    streaming_source_receipt: Option<StreamingSourceReceipt>,
    streaming_lines_reflattened: u64,
    streaming_meta_rows_scanned: u64,
    /// Cells (re)rendered over the cache's lifetime; proves a settled frame
    /// renders nothing.
    #[cfg(test)]
    cells_rendered: u64,
}

pub(super) fn apply_rendered_fold(app: &mut App, index: usize, intent: TranscriptFold) {
    app.cell_folds.insert(index, intent);
    let viewport = &app.viewport;
    if intent == TranscriptFold::Expanded
        && let Some(line) = viewport
            .transcript_cache
            .reasoning_header_line(index, &app.collapsed_cell_map)
        && let Some(row) = line.checked_sub(viewport.last_transcript_top)
        && row < viewport.last_transcript_visible
    {
        let owner = TranscriptActionOwner {
            cell_index: index,
            identity_epoch: app.transcript_identity_epoch,
        };
        app.viewport.transcript_cache.pending_thought = Some((owner, row));
    }
}

pub(super) fn position_expanded_thought(app: &mut App, visible: usize) {
    let Some((owner, row)) = app.viewport.transcript_cache.pending_thought.take() else {
        return;
    };
    if app.transcript_identity_epoch != owner.identity_epoch
        || app.cell_folds.get(&owner.cell_index) != Some(&TranscriptFold::Expanded)
    {
        return;
    }
    let viewport = &mut app.viewport;
    let cache = &viewport.transcript_cache;
    let Some(line) = cache.reasoning_header_line(owner.cell_index, &app.collapsed_cell_map) else {
        return;
    };
    let followed = viewport
        .last_transcript_top
        .saturating_add(viewport.last_transcript_visible)
        >= viewport.last_transcript_total;
    let body = visible.saturating_sub(usize::from(app.pin_last_prompt && visible > 1));
    if followed && cache.total_lines().saturating_sub(body) <= line {
        viewport.transcript_scroll = TranscriptScroll::to_bottom();
    } else {
        viewport.transcript_scroll =
            TranscriptScroll::at_line(line.saturating_sub(row.min(body.saturating_sub(2))));
        app.user_scrolled_during_stream = true;
    }
}

impl TranscriptViewCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            width: 0,
            options: TranscriptRenderOptions::default(),
            workspace: None,
            workspace_changed: false,
            cell_folds: HashMap::new(),
            newest_work_receipt: None,
            newest_user_turn: None,
            fold_action_target: None,
            transcript_action_owner: None,
            pending_thought: None,
            identity_epoch: None,
            fold_action_rendered_cell: None,
            per_cell: Vec::new(),
            seen_revisions: Vec::new(),
            lines: Vec::new(),
            line_links: Vec::new(),
            line_meta: Vec::new(),
            rail_prefix_widths: Vec::new(),
            cell_line_starts: Vec::new(),
            streaming_source_receipt: None,
            streaming_lines_reflattened: 0,
            streaming_meta_rows_scanned: 0,
            #[cfg(test)]
            cells_rendered: 0,
        }
    }

    pub(crate) fn set_streaming_source_receipt(&mut self, receipt: Option<StreamingSourceReceipt>) {
        self.streaming_source_receipt = receipt;
    }

    pub fn set_workspace(&mut self, workspace: Option<&Path>) {
        if self.workspace.as_deref() != workspace {
            self.workspace = workspace.map(Path::to_path_buf);
            self.workspace_changed = true;
        }
    }

    #[cfg(test)]
    pub(crate) fn streaming_render_work(
        &self,
        cell_index: usize,
    ) -> Option<codewhale_tui_kit::markdown_render::MarkdownRenderWork> {
        self.per_cell
            .get(cell_index)?
            .incremental_markdown
            .as_ref()
            .map(|cache| cache.work())
    }

    fn reasoning_header_line(&self, index: usize, map: &[usize]) -> Option<usize> {
        let rendered = if map.is_empty() {
            index
        } else {
            map.iter().position(|&original| original == index)?
        };
        let &line = self.cell_line_starts.get(rendered)?;
        (self.per_cell.get(rendered)?.kind == TranscriptBlockKind::Reasoning
            && self.line_meta.get(line)?.cell_line()? == (rendered, 0))
            .then_some(line)
    }

    pub(super) fn reasoning_header_action(
        &self,
        rendered: usize,
        epoch: u64,
        streaming: bool,
    ) -> Option<TranscriptFold> {
        let cell = self.per_cell.get(rendered)?;
        if self.identity_epoch != Some(epoch)
            || cell.kind != TranscriptBlockKind::Reasoning
            || (streaming && self.options.live_thinking_elsewhere)
        {
            return None;
        }
        Some(match cell.fold_action? {
            CellFoldAction::Expand => TranscriptFold::Expanded,
            CellFoldAction::Collapse => TranscriptFold::Collapsed,
        })
    }

    pub(crate) fn take_transcript_action(
        &mut self,
    ) -> Option<(TranscriptActionOwner, Option<CellFoldActionTarget>)> {
        Some((
            self.transcript_action_owner.take()?,
            self.fold_action_target.take(),
        ))
    }

    pub(crate) fn retarget(
        &mut self,
        owner: Option<TranscriptActionOwner>,
        original_index_map: Option<&[usize]>,
    ) {
        // Scrolling moves the owner to the newest visible cell, so this runs
        // on scroll frames. The hint only rewrites one line of the previous
        // and next owner, so repaint those rows in place instead of
        // re-flattening the transcript tail below them (#6652).
        if let Some(change) = self.set_action_owner(owner, original_index_map)
            && !self.repaint_action_hints(change)
        {
            self.flatten_from(
                self.options.spacing,
                first_hint_cell(change).saturating_sub(1),
            );
        }
    }

    /// Convenience entry point; the live path uses shards to avoid cloning.
    #[cfg(test)]
    pub fn ensure(
        &mut self,
        cells: &[HistoryCell],
        cell_revisions: &[u64],
        width: u16,
        options: TranscriptRenderOptions,
    ) {
        self.ensure_split(
            &[cells],
            cell_revisions,
            width,
            options,
            &HashMap::new(),
            None,
            None,
        );
    }

    /// Ensure logically concatenated shards without cloning history plus the
    /// active tail each frame. Explicit cache inputs keep identity/fold/map indices
    /// attached to original virtual cells even when filtering changes positions.
    #[allow(clippy::too_many_arguments)]
    pub fn ensure_split(
        &mut self,
        cell_shards: &[&[HistoryCell]],
        cell_revisions: &[u64],
        width: u16,
        options: TranscriptRenderOptions,
        cell_folds: &HashMap<usize, TranscriptFold>,
        original_index_map: Option<&[usize]>,
        action_owner: Option<TranscriptActionOwner>,
    ) {
        let total_cells: usize = cell_shards.iter().map(|s| s.len()).sum();
        self.ensure_iter(
            total_cells,
            |index| {
                let mut remaining = index;
                for shard in cell_shards {
                    if let Some(cell) = shard.get(remaining) {
                        return cell;
                    }
                    remaining -= shard.len();
                }
                unreachable!("cell index {index} is below total_cells")
            },
            cell_revisions,
            width,
            options,
            cell_folds,
            original_index_map,
            action_owner,
        );
    }

    /// Ensure an already-filtered list plus its original-index map. Collapse
    /// may skip cells or substitute tool summaries, so the map is the contract
    /// that keeps fold/action state attached to original virtual indices
    /// rather than positional rendered indices (#3896).
    #[allow(clippy::too_many_arguments)]
    pub fn ensure_filtered(
        &mut self,
        cells: &[&HistoryCell],
        cell_revisions: &[u64],
        width: u16,
        options: TranscriptRenderOptions,
        cell_folds: &HashMap<usize, TranscriptFold>,
        original_index_map: Option<&[usize]>,
        action_owner: Option<TranscriptActionOwner>,
    ) {
        self.ensure_iter(
            cells.len(),
            |index| cells[index],
            cell_revisions,
            width,
            options,
            cell_folds,
            original_index_map,
            action_owner,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn ensure_iter<'a>(
        &mut self,
        total_cells: usize,
        cell_at: impl Fn(usize) -> &'a HistoryCell,
        cell_revisions: &[u64],
        width: u16,
        options: TranscriptRenderOptions,
        cell_folds: &HashMap<usize, TranscriptFold>,
        original_index_map: Option<&[usize]>,
        action_owner: Option<TranscriptActionOwner>,
    ) {
        let identity_changed = action_owner.is_some_and(|owner| {
            self.identity_epoch
                .is_some_and(|epoch| epoch != owner.identity_epoch)
        });
        if let Some(owner) = action_owner {
            self.identity_epoch = Some(owner.identity_epoch);
        }
        self.transcript_action_owner = action_owner;
        // Collapsed reasoning has a fixed preview budget; viewport height
        // does not participate in wrapping or cached cell identity.
        self.options.thinking_checkpoints = options.thinking_checkpoints;
        self.options.live_thinking_elsewhere = options.live_thinking_elsewhere;
        self.options.question_elsewhere = options.question_elsewhere;
        let workspace_changed = std::mem::take(&mut self.workspace_changed);
        let layout_changed =
            self.width != width || self.options != options || identity_changed || workspace_changed;
        let folded_changed = self.cell_folds != *cell_folds;
        let revisions_match = cell_revisions.len() == total_cells;
        // Cells `0..unchanged` were rendered at exactly these revisions, so
        // their content and kind are current. Layout or a mismatched revision
        // vector (never trusted) leaves no such prefix; folds, supersession,
        // and changed file links shorten it below. In steady state this is all
        // of them, and the frame ends below without rendering, moving, or even
        // looking at a cell (#6652).
        let mut unchanged = if layout_changed || !revisions_match {
            0
        } else {
            self.seen_revisions
                .iter()
                .zip(cell_revisions)
                .position(|(seen, current)| seen != current)
                .unwrap_or_else(|| self.seen_revisions.len().min(total_cells))
        };
        // `todo_write` replaces the whole list on every call, so only the
        // newest snapshot is worth a full card (#5871). When a new one lands
        // the previous newest must re-render collapsed; its own revision has
        // not changed, so supersession has to invalidate the cache itself.
        let newest_work_receipt = newest_matching_cell(
            total_cells,
            unchanged,
            self.newest_work_receipt,
            &cell_at,
            |cell| matches!(cell, HistoryCell::Tool(tool) if tool.is_durable_work_receipt()),
        );
        let previous_work_receipt =
            std::mem::replace(&mut self.newest_work_receipt, newest_work_receipt);
        // Same supersession shape as the work receipt: the highlight lives on
        // the newest user turn only, so a newly sent prompt must un-highlight
        // its predecessor even though that cell's own revision never moved.
        let newest_user_turn = newest_matching_cell(
            total_cells,
            unchanged,
            self.newest_user_turn,
            &cell_at,
            |cell| matches!(cell, HistoryCell::User { .. }),
        );
        let previous_user_turn = std::mem::replace(&mut self.newest_user_turn, newest_user_turn);
        let workspace = self.workspace.clone();
        let mut link_memo: HashMap<
            String,
            Option<codewhale_tui_kit::markdown_render::ResolvedLink>,
        > = HashMap::new();
        let mut workspace_resolver = workspace.as_deref().map(|ws| {
            move |candidate: &str| -> Option<codewhale_tui_kit::markdown_render::ResolvedLink> {
                if let Some(cached) = link_memo.get(candidate) {
                    return cached.clone();
                }
                let resolved = crate::tui::history::parse_workspace_link_candidate(candidate, ws)
                    .and_then(|(target, line)| {
                        crate::tui::history::file_uri_for_path(&target.path).map(|uri| {
                            codewhale_tui_kit::markdown_render::ResolvedLink { target: uri, line }
                        })
                    });
                link_memo.insert(candidate.to_string(), resolved.clone());
                resolved
            }
        });
        if layout_changed {
            self.per_cell.clear();
            self.seen_revisions.clear();
        } else if revisions_match {
            let mut invalidate = |index: usize| {
                if let (Some(seen), Some(current)) = (
                    self.seen_revisions.get_mut(index),
                    cell_revisions.get(index),
                ) {
                    *seen = current.wrapping_add(1);
                    unchanged = unchanged.min(index);
                }
            };
            let mut recheck_links = folded_changed;
            for (previous, newest) in [
                (previous_work_receipt, newest_work_receipt),
                (previous_user_turn, newest_user_turn),
            ] {
                if previous != newest {
                    recheck_links = true;
                    previous.into_iter().chain(newest).for_each(&mut invalidate);
                }
            }
            if folded_changed {
                for (index, cached) in self.per_cell.iter().enumerate().take(total_cells) {
                    let original = original_index_map
                        .and_then(|map| map.get(index).copied())
                        .unwrap_or(index);
                    if cached.fold != cell_folds.get(&original).copied() {
                        invalidate(index);
                    }
                }
            }
            if recheck_links && let Some(resolve) = workspace_resolver.as_mut() {
                for (index, cached) in self.per_cell.iter().enumerate().take(total_cells) {
                    if cached
                        .workspace_links
                        .iter()
                        .any(|(candidate, seen)| resolve(candidate) != *seen)
                    {
                        invalidate(index);
                    }
                }
            }
        }
        self.width = width;
        self.options = options;
        // Cloning the map every frame is wasted work for the usual unchanged
        // case (#6652); `folded_changed` already compared the two.
        if folded_changed {
            self.cell_folds.clone_from(cell_folds);
        }
        let previous_rendered_target = self.fold_action_rendered_cell;

        // Same-index revision reuse is intentional: insert/remove shifts must
        // cold-render rather than attach cached lines to another cell. The
        // destructive identity epoch also prevents revision reuse after an
        // index is removed and later filled by a different cell.
        let old_len = self.per_cell.len();
        let mut any_dirty = layout_changed || old_len != total_cells;
        let mut first_dirty: Option<usize> = if old_len != total_cells {
            Some(old_len.min(total_cells))
        } else {
            None
        };

        // Update the cache where it stands: a frame that changes only the tail
        // renders only the tail instead of moving every cached cell out and
        // back (#6652).
        self.per_cell.truncate(total_cells);
        self.seen_revisions.truncate(total_cells);
        let mut dirty_cells = 0usize;
        let mut streaming_tail_update = None;
        for idx in unchanged..total_cells {
            // A mismatched revision vector is never trusted.
            let current_rev = cell_revisions
                .get(idx)
                .copied()
                .filter(|_| revisions_match)
                .unwrap_or(u64::MAX);
            if revisions_match && self.seen_revisions.get(idx) == Some(&current_rev) {
                continue;
            }
            let cell = cell_at(idx);
            let original_idx = original_index_map
                .map(|m| *m.get(idx).unwrap_or(&idx))
                .unwrap_or(idx);
            let is_tool_groupable = shares_tool_rail(cell);
            let render_width = if is_tool_groupable {
                width.saturating_sub(2).max(1)
            } else {
                width
            };
            let fold = cell_folds.get(&original_idx).copied();
            any_dirty = true;
            dirty_cells = dirty_cells.saturating_add(1);
            #[cfg(test)]
            {
                self.cells_rendered += 1;
            }
            first_dirty = Some(first_dirty.map_or(idx, |current| current.min(idx)));

            if fold != Some(TranscriptFold::Collapsed)
                && matches!(
                    cell,
                    HistoryCell::Assistant {
                        streaming: true,
                        ..
                    }
                )
            {
                if idx >= self.per_cell.len() {
                    self.per_cell.push(CachedCell {
                        revision: current_rev,
                        lines: Arc::new(Vec::new()),
                        links: Arc::new(Vec::new()),
                        copy_separators: Arc::new(Vec::new()),
                        copy_prefix_widths: Arc::new(Vec::new()),
                        is_empty: true,
                        ends_blank: false,
                        after_hidden: false,
                        kind: TranscriptBlockKind::Answer,
                        is_tool_groupable: false,
                        keep_paths_intact: false,
                        fold,
                        fold_action: None,
                        workspace_links: Vec::new(),
                        incremental_markdown: Some(Box::default()),
                        hot_tail_original: None,
                    });
                    self.seen_revisions.push(current_rev);
                }
                let receipt = self.streaming_source_receipt;
                let cached = &mut self.per_cell[idx];
                let shape_before = (cached.kind, cached.is_tool_groupable, cached.is_empty);
                if let Some((line_index, original)) = cached.hot_tail_original.take()
                    && let Some(line) = Arc::make_mut(&mut cached.lines).get_mut(line_index)
                {
                    *line = original;
                }
                let content_len = match cell {
                    HistoryCell::Assistant { content, .. } => content.len(),
                    _ => 0,
                };
                let verified_append = receipt.is_some_and(|receipt| {
                    receipt.cell_index == original_idx
                        && receipt.from_revision == cached.revision
                        && receipt.to_revision == current_rev
                        && receipt.content_len == content_len
                });
                let incremental = cached.incremental_markdown.get_or_insert_with(Box::default);
                let replace_from = cell
                    .update_incremental_streaming_render(
                        render_width,
                        options,
                        verified_append,
                        incremental,
                        Arc::make_mut(&mut cached.lines),
                        Arc::make_mut(&mut cached.links),
                        Arc::make_mut(&mut cached.copy_separators),
                        Arc::make_mut(&mut cached.copy_prefix_widths),
                    )
                    .expect("streaming Assistant matched above");
                let cached_lines = Arc::make_mut(&mut cached.lines);
                let last_index = cached_lines.len().checked_sub(1);
                if let Some((index, last)) = last_index
                    .and_then(|index| cached_lines.get_mut(index).map(|line| (index, line)))
                {
                    cached.hot_tail_original = Some((index, last.clone()));
                    crate::tui::history::apply_hot_tail_to_line(last);
                }
                cached.revision = current_rev;
                cached.is_empty = cached.lines.is_empty();
                cached.ends_blank = last_line_is_blank(&cached.lines);
                cached.kind = TranscriptBlockKind::Answer;
                cached.is_tool_groupable = false;
                cached.keep_paths_intact = false;
                cached.fold = fold;
                cached.fold_action = None;
                cached.workspace_links.clear();
                // The spacer and group rail between this cell and its
                // predecessor depend on what this cell is. A tool, hidden, or
                // other cell becoming a streaming answer in place (a filter
                // shifting rows under it) changes them, so only an answer that
                // stays an answer may take the tail-only shortcut.
                let same_shape =
                    shape_before == (cached.kind, cached.is_tool_groupable, cached.is_empty);
                self.seen_revisions[idx] = current_rev;
                // Hot-tail styling can affect the preceding settled line.
                streaming_tail_update = same_shape.then_some((idx, replace_from.saturating_sub(1)));
                continue;
            }

            let mut cell_options = options;
            cell_options.superseded_work_receipt = matches!(
                cell,
                HistoryCell::Tool(tool) if tool.is_durable_work_receipt()
            ) && newest_work_receipt
                .is_some_and(|newest| newest != idx);
            cell_options.newest_user_turn = matches!(cell, HistoryCell::User { .. })
                && newest_user_turn.is_some_and(|newest| newest == idx);
            let rendered = render_cached_cell(
                cell,
                current_rev,
                width,
                cell_options,
                fold,
                workspace_resolver.as_mut().map(|resolver| {
                    resolver as &mut codewhale_tui_kit::markdown_render::WorkspaceLinkResolver<'_>
                }),
            );
            if let Some(slot) = self.per_cell.get_mut(idx) {
                *slot = rendered;
                self.seen_revisions[idx] = current_rev;
            } else {
                self.per_cell.push(rendered);
                self.seen_revisions.push(current_rev);
            }
        }
        debug_assert_eq!(self.per_cell.len(), total_cells);
        debug_assert_eq!(self.seen_revisions.len(), total_cells);
        for (idx, cell) in self.per_cell.iter_mut().enumerate() {
            let after_hidden = original_index_map
                .and_then(|map| map.get(idx.checked_sub(1)?).zip(map.get(idx)))
                .is_some_and(|(before, here)| before + 1 < *here);
            if cell.after_hidden != after_hidden {
                cell.after_hidden = after_hidden;
                any_dirty = true;
                first_dirty = Some(first_dirty.map_or(idx, |current| current.min(idx)));
                streaming_tail_update = None;
            }
        }
        // Rows from here down are rebuilt this frame; rows above it are
        // untouched and still sit at their recorded `cell_line_starts`.
        let mut rebuild_from = if !any_dirty {
            usize::MAX
        } else if layout_changed {
            0
        } else {
            self.visible_rebuild_start(first_dirty.unwrap_or(0).saturating_sub(1))
        };
        let mut hint_settled = true;
        if let Some(change) = self.set_action_owner(action_owner, original_index_map) {
            // Scrolling moves the owner to the newest visible cell, including
            // while a reply streams and its cell is dirty every frame. A
            // hinted cell inside the rebuilt suffix is re-flattened with the
            // new hint anyway; one above it keeps its geometry, so repaint its
            // single hint row instead of rebuilding the tail below it (#6652).
            let above = |cell: Option<usize>| cell.filter(|&cell| cell < rebuild_from);
            let in_place = HintChange {
                previous: above(change.previous),
                next: above(change.next),
            };
            let repainted = self.repaint_action_hints(in_place);
            if !repainted {
                any_dirty = true;
                rebuild_from = self.visible_rebuild_start(
                    rebuild_from.min(first_hint_cell(change).saturating_sub(1)),
                );
            }
            hint_settled = repainted && in_place == change;
        }

        if !any_dirty {
            return;
        }

        if !layout_changed
            && !folded_changed
            && (hint_settled || previous_rendered_target == self.fold_action_rendered_cell)
            && old_len == total_cells
            && dirty_cells == 1
            && let Some((cell_index, line_from)) = streaming_tail_update
            && cell_index + 1 == total_cells
            && self.flatten_streaming_tail(cell_index, line_from)
        {
            return;
        }

        self.flatten_from(options.spacing, rebuild_from);
    }

    /// A hidden cell has no line boundary at which to truncate. Rebuild from
    /// a visible predecessor so appearance/disappearance cannot leave its old
    /// spacer or the following cell's boundary behind.
    fn visible_rebuild_start(&self, mut from: usize) -> usize {
        while from > 0 && self.per_cell.get(from).is_some_and(|cell| cell.is_empty) {
            from -= 1;
        }
        from
    }

    /// Returns the previous and next hinted cells when the hint moved.
    fn set_action_owner(
        &mut self,
        owner: Option<TranscriptActionOwner>,
        original_index_map: Option<&[usize]>,
    ) -> Option<HintChange> {
        self.transcript_action_owner = owner;
        let rendered = owner.and_then(|owner| match original_index_map {
            Some(map) => map.iter().position(|&index| index == owner.cell_index),
            None => (owner.cell_index < self.per_cell.len()).then_some(owner.cell_index),
        });
        self.fold_action_target = owner.and_then(|owner| {
            Some(CellFoldActionTarget {
                owner,
                action: self.per_cell.get(rendered?)?.fold_action?,
            })
        });
        let next = self
            .fold_action_target
            .filter(|target| target.action == CellFoldAction::Expand)
            .and(rendered);
        let previous = self.fold_action_rendered_cell;
        self.fold_action_rendered_cell = next;
        (previous != next).then_some(HintChange { previous, next })
    }

    /// Rewrite the affordance row of the cells whose hint changed. The hint
    /// only swaps the final span of a cell's header, so geometry, spacers,
    /// and every other row are unchanged. Returns false when the flat index
    /// cannot vouch for a cell, and the caller falls back to a rebuild.
    fn repaint_action_hints(&mut self, change: HintChange) -> bool {
        let hint = self.action_hint();
        for cell_index in [change.previous, change.next].into_iter().flatten() {
            let Some(cached) = self.per_cell.get(cell_index) else {
                return false;
            };
            if cached.lines.is_empty() {
                continue;
            }
            let line_in_cell = 0;
            let Some(at) = self
                .cell_line_starts
                .get(cell_index)
                .map(|start| start + line_in_cell)
            else {
                return false;
            };
            if self
                .line_meta
                .get(at)
                .and_then(TranscriptLineMeta::cell_line)
                != Some((cell_index, line_in_cell))
            {
                return false;
            }
            if self
                .line_meta
                .get(at + 1)
                .and_then(TranscriptLineMeta::cell_line)
                == Some((cell_index, line_in_cell))
            {
                return false;
            }
            let mut rows = self.flat_cell_line(hint.as_deref(), cell_index, line_in_cell);
            // A wrapped hint spans several rows; let the caller rebuild the tail.
            if rows.len() != 1 {
                return false;
            }
            let (line, links, rail_prefix_width, meta) = rows.remove(0);
            self.lines[at] = line;
            self.line_links[at] = links;
            self.rail_prefix_widths[at] = rail_prefix_width;
            self.line_meta[at] = meta;
            self.streaming_lines_reflattened = self.streaming_lines_reflattened.saturating_add(1);
        }
        true
    }

    /// Localized Space affordance, or None when it cannot fit the width.
    fn action_hint(&self) -> Option<String> {
        if self.options.live_thinking_elsewhere {
            return None;
        }
        let hint = format!(
            "Space:{}",
            tr(self.options.locale, MessageId::TranscriptReasoningExpand)
        );
        (unicode_width::UnicodeWidthStr::width(hint.as_str())
            <= usize::from(self.width).saturating_sub(2))
        .then_some(hint)
    }

    /// Final flat form of one cached cell line: hint, group rail, links, and
    /// copy metadata. Shared by flattening and in-place hint repaint. A line
    /// longer than the terminal wraps into several rows, each mapped back to
    /// the same cell line.
    fn flat_cell_line(
        &self,
        hint: Option<&str>,
        cell_index: usize,
        line_in_cell: usize,
    ) -> Vec<(
        Line<'static>,
        Vec<codewhale_tui_kit::osc8::LineLink>,
        usize,
        TranscriptLineMeta,
    )> {
        let cached = &self.per_cell[cell_index];
        let rendered_line_count = cached.lines.len();
        let line = &cached.lines[line_in_cell];
        let hint = hint.filter(|hint| {
            self.fold_action_rendered_cell == Some(cell_index)
                && line_in_cell == 0
                && line
                    .width()
                    .saturating_sub(line.spans.last().map_or(0, Span::width))
                    + unicode_width::UnicodeWidthStr::width(*hint)
                    < usize::from(self.width)
        });
        let is_hint = hint.is_some();
        let hinted = hint.map(|hint| {
            let mut hinted = line.clone();
            if let Some(span) = hinted.spans.last_mut() {
                span.content = format!(" {hint}").into();
            }
            hinted
        });
        let line = hinted.as_ref().unwrap_or(line);
        let rail = if self.options.calm_cards() && cached.is_tool_groupable {
            (line_in_cell > 0).then_some(crate::tui::widgets::tool_card::CardRail::Indent)
        } else {
            tool_group_rail(
                self.per_cell.as_slice(),
                cell_index,
                line_in_cell,
                rendered_line_count,
            )
        };
        let keep_intact =
            cached.keep_paths_intact && crate::tui::history::tool_output::is_intact_path_line(line);
        let wrapped = line_with_group_rail_inner(line, rail, usize::from(self.width), keep_intact);
        let final_lines = wrapped.lines;
        let outer_prefix_width = wrapped.outer_prefix_width;
        let inner_rail_width = wrapped.inner_rail_width;
        let rail_prefix_width = final_lines.first().map_or(0, |final_line| {
            if outer_prefix_width > 0 {
                outer_prefix_width
                    .saturating_add(compute_rail_prefix_width(line))
                    .min(final_line.width())
            } else {
                compute_rail_prefix_width(final_line)
            }
        });
        let continuation_prefix_width = outer_prefix_width.saturating_add(inner_rail_width);
        let copy_prefix_width = if is_hint {
            final_lines.first().map_or(0, |final_line| {
                final_line.width().saturating_sub(rail_prefix_width)
            })
        } else {
            cached
                .copy_prefix_widths
                .get(line_in_cell)
                .copied()
                .unwrap_or(0)
        };
        let copy_separator_after = cached
            .copy_separators
            .get(line_in_cell)
            .copied()
            .unwrap_or(CopyLineSeparator::Newline);
        let row_links = if is_hint {
            Vec::new()
        } else {
            Self::split_links_by_row(
                cached.links.get(line_in_cell).map_or(&[], Vec::as_slice),
                &final_lines,
                outer_prefix_width,
                inner_rail_width,
                usize::from(self.width),
            )
        };
        let last_row = final_lines.len().saturating_sub(1);
        final_lines
            .into_iter()
            .enumerate()
            .map(|(index, final_line)| {
                let row_prefix_width = if index == 0 {
                    rail_prefix_width
                } else {
                    continuation_prefix_width
                };
                let meta = TranscriptLineMeta::CellLine {
                    cell_index,
                    line_in_cell,
                    copy_prefix_width: if index == 0 { copy_prefix_width } else { 0 },
                    copy_separator_after: if index == last_row {
                        copy_separator_after
                    } else {
                        CopyLineSeparator::Newline
                    },
                };
                let links = row_links.get(index).cloned().unwrap_or_default();
                (final_line, links, row_prefix_width, meta)
            })
            .collect()
    }

    fn split_links_by_row(
        links: &[codewhale_tui_kit::osc8::LineLink],
        rows: &[Line<'static>],
        outer_prefix_width: usize,
        inner_rail_width: usize,
        max_width: usize,
    ) -> Vec<Vec<codewhale_tui_kit::osc8::LineLink>> {
        let mut result = vec![Vec::new(); rows.len()];
        if links.is_empty() || max_width == 0 {
            return result;
        }
        let rendered_prefix = outer_prefix_width.saturating_add(inner_rail_width);
        let mut orig_cursor = inner_rail_width;
        for (index, row) in rows.iter().enumerate() {
            let content_width = row.width().saturating_sub(rendered_prefix);
            let orig_start = orig_cursor;
            orig_cursor = orig_cursor.saturating_add(content_width);
            if content_width == 0 {
                continue;
            }
            let orig_end_incl = orig_start.saturating_add(content_width - 1);
            for link in links {
                let start = link.col_start.max(orig_start);
                let end = link.col_end.min(orig_end_incl);
                if start > end {
                    continue;
                }
                let col_start = rendered_prefix.saturating_add(start - orig_start);
                if col_start >= max_width {
                    continue;
                }
                let col_end = rendered_prefix
                    .saturating_add(end - orig_start)
                    .min(max_width - 1);
                result[index].push(codewhale_tui_kit::osc8::LineLink {
                    col_start,
                    col_end,
                    target: link.target.clone(),
                    line: link.line,
                });
            }
        }
        result
    }

    fn flatten(&mut self, spacing: TranscriptSpacing) {
        self.lines.clear();
        self.line_links.clear();
        self.line_meta.clear();
        self.rail_prefix_widths.clear();
        self.cell_line_starts.clear();
        self.append_flattened_cells(spacing, 0);
    }

    /// Rebuild only a suffix while preserving its predecessor spacer.
    /// Streaming normally changes only the active tail; rebuilding from the
    /// previous cell preserves boundary correctness without flattening all
    /// transcript lines on every token chunk.
    fn flatten_from(&mut self, spacing: TranscriptSpacing, first_cell: usize) {
        if first_cell == 0 || self.lines.is_empty() || self.line_meta.is_empty() {
            self.flatten(spacing);
            return;
        }

        let truncate_at = match self.cell_line_starts.get(first_cell) {
            Some(&start) => start,
            None => self
                .line_meta
                .iter()
                .position(|meta| match meta {
                    TranscriptLineMeta::CellLine { cell_index, .. } => *cell_index >= first_cell,
                    TranscriptLineMeta::Spacer { .. } => false,
                })
                .unwrap_or(self.lines.len()),
        };
        self.cell_line_starts
            .truncate(first_cell.min(self.cell_line_starts.len()));
        self.lines.truncate(truncate_at);
        self.line_links.truncate(truncate_at);
        self.line_meta.truncate(truncate_at);
        self.rail_prefix_widths.truncate(truncate_at);
        self.append_flattened_cells(spacing, first_cell);
    }

    /// Replace only the final streaming cell's changing Markdown tail. Search
    /// backward from the old hot tail, so append-only updates scan the small
    /// replaceable suffix; return false when no canonical boundary exists.
    fn flatten_streaming_tail(&mut self, cell_index: usize, line_from: usize) -> bool {
        let matches_row = |meta: &TranscriptLineMeta| {
            matches!(
                meta,
                TranscriptLineMeta::CellLine {
                    cell_index: candidate,
                    line_in_cell,
                    ..
                } if *candidate == cell_index && *line_in_cell == line_from
            )
        };
        let mut truncate_at = None;
        for (index, meta) in self.line_meta.iter().enumerate().rev() {
            self.streaming_meta_rows_scanned = self.streaming_meta_rows_scanned.saturating_add(1);
            if matches_row(meta) {
                // A wrapped line owns several rows; truncate at the first one.
                let mut first = index;
                while first > 0 && matches_row(&self.line_meta[first - 1]) {
                    first -= 1;
                }
                truncate_at = Some(first);
                break;
            }
        }
        let Some(truncate_at) = truncate_at else {
            return false;
        };
        self.lines.truncate(truncate_at);
        self.line_links.truncate(truncate_at);
        self.line_meta.truncate(truncate_at);
        self.rail_prefix_widths.truncate(truncate_at);

        let Some(cached) = self.per_cell.get(cell_index) else {
            return false;
        };
        let rendered_line_count = cached.lines.len();
        for line_in_cell in line_from..rendered_line_count {
            for (final_line, final_links, rail_prefix_width, meta) in
                self.flat_cell_line(None, cell_index, line_in_cell)
            {
                self.rail_prefix_widths.push(rail_prefix_width);
                self.lines.push(final_line);
                self.line_links.push(final_links);
                self.line_meta.push(meta);
                self.streaming_lines_reflattened =
                    self.streaming_lines_reflattened.saturating_add(1);
            }
        }
        true
    }

    fn append_flattened_cells(&mut self, spacing: TranscriptSpacing, start_cell: usize) {
        let hint = self.action_hint();
        // A start beyond the recorded prefix is only reachable through the
        // fallback scan; pad so indices stay aligned with cells.
        let pad_to = start_cell.min(self.per_cell.len());
        while self.cell_line_starts.len() < pad_to {
            self.cell_line_starts.push(self.lines.len());
        }
        for cell_index in start_cell..self.per_cell.len() {
            self.cell_line_starts.push(self.lines.len());
            let cached = &self.per_cell[cell_index];
            if cached.is_empty {
                continue;
            }
            for line_in_cell in 0..cached.lines.len() {
                for (final_line, final_links, rail_prefix_width, meta) in
                    self.flat_cell_line(hint.as_deref(), cell_index, line_in_cell)
                {
                    self.rail_prefix_widths.push(rail_prefix_width);
                    self.lines.push(final_line);
                    self.line_links.push(final_links);
                    self.line_meta.push(meta);
                    self.streaming_lines_reflattened =
                        self.streaming_lines_reflattened.saturating_add(1);
                }
            }

            let cached = &self.per_cell[cell_index];
            if let Some(next) = next_visible_cell(&self.per_cell, cell_index) {
                let hides_work = hides_work_after(&self.per_cell, cell_index);
                let separator = separator_between(cached, next, hides_work, spacing);
                let rail = (separator.railed && !self.options.calm_cards())
                    .then_some(crate::tui::widgets::tool_card::CardRail::Middle);
                for _ in 0..separator.rows {
                    let line = line_with_group_rail(&Line::from(""), rail, usize::from(self.width))
                        .into_iter()
                        .next()
                        .unwrap_or_default();
                    let copy_prefix_width = compute_rail_prefix_width(&line);
                    self.rail_prefix_widths.push(copy_prefix_width);
                    self.lines.push(line);
                    self.line_links.push(Vec::new());
                    self.line_meta
                        .push(TranscriptLineMeta::Spacer { copy_prefix_width });
                }
            }
        }
    }

    #[must_use]
    pub fn lines(&self) -> &[Line<'static>] {
        &self.lines
    }

    #[must_use]
    pub fn line_links(&self) -> &[Vec<codewhale_tui_kit::osc8::LineLink>] {
        &self.line_links
    }

    #[must_use]
    pub fn line_meta(&self) -> &[TranscriptLineMeta] {
        &self.line_meta
    }

    #[must_use]
    pub fn total_lines(&self) -> usize {
        self.lines.len()
    }

    #[must_use]
    pub fn rail_prefix_width(&self, line_index: usize) -> usize {
        self.rail_prefix_widths
            .get(line_index)
            .copied()
            .unwrap_or(0)
    }
}

/// Index of the last cell satisfying `is_match`.
///
/// The previous pass already classified cells `0..unchanged` (they are
/// rendered at the same revisions), so only the changed suffix is searched
/// and a settled transcript costs nothing. A prefix answer is reused only
/// while it still names a cell inside the prefix; otherwise the prefix is
/// searched too (#6652).
fn newest_matching_cell<'a>(
    total_cells: usize,
    unchanged: usize,
    previous: Option<usize>,
    cell_at: &impl Fn(usize) -> &'a HistoryCell,
    is_match: impl Fn(&HistoryCell) -> bool,
) -> Option<usize> {
    let found = (unchanged..total_cells)
        .rev()
        .find(|&index| is_match(cell_at(index)))
        .or_else(|| match previous {
            None => None,
            Some(index) if index < unchanged => Some(index),
            Some(_) => (0..unchanged).rev().find(|&index| is_match(cell_at(index))),
        });
    // The shortcut above is only as good as the revision contract. Tests
    // prove it against the full scan; production never pays for it.
    #[cfg(test)]
    assert_eq!(
        found,
        (0..total_cells)
            .rev()
            .find(|&index| is_match(cell_at(index))),
        "a cell changed without its revision changing"
    );
    found
}

/// Previous and next cells carrying the Space affordance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HintChange {
    previous: Option<usize>,
    next: Option<usize>,
}

/// Earliest cell whose hint changed; rebuilds start one cell earlier.
fn first_hint_cell(change: HintChange) -> usize {
    [change.previous, change.next]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(0)
}

fn render_cached_cell(
    cell: &HistoryCell,
    revision: u64,
    width: u16,
    options: TranscriptRenderOptions,
    fold: Option<TranscriptFold>,
    link_resolver: Option<&mut codewhale_tui_kit::markdown_render::WorkspaceLinkResolver<'_>>,
) -> CachedCell {
    let is_tool_groupable = shares_tool_rail(cell);
    let keep_paths_intact = matches!(cell, HistoryCell::Tool(tool) if !tool.is_failed());
    let render_width = if is_tool_groupable {
        width.saturating_sub(2).max(1)
    } else {
        width
    };
    let mut workspace_links = Vec::new();
    let recorded = &mut workspace_links;
    let mut recording = link_resolver.map(move |resolver| {
        move |candidate: &str| -> Option<codewhale_tui_kit::markdown_render::ResolvedLink> {
            let resolved = resolver(candidate);
            recorded.push((candidate.to_string(), resolved.clone()));
            resolved
        }
    });
    let (rendered, fold_action) = cell.lines_with_copy_metadata_folded_and_links(
        render_width,
        options,
        fold,
        recording.as_mut().map(|resolver| {
            resolver as &mut codewhale_tui_kit::markdown_render::WorkspaceLinkResolver<'_>
        }),
    );
    let mut lines = Vec::with_capacity(rendered.len());
    let mut links = Vec::with_capacity(rendered.len());
    let mut copy_separators = Vec::with_capacity(rendered.len());
    let mut copy_prefix_widths = Vec::with_capacity(rendered.len());
    for rendered_line in rendered {
        let mut line = rendered_line.line;
        if is_tool_groupable {
            strip_cell_local_tool_rail(&mut line);
        }
        lines.push(line);
        links.push(rendered_line.links);
        copy_prefix_widths.push(rendered_line.copy_prefix_width);
        copy_separators.push(rendered_line.copy_separator_after);
    }
    if fold_action == Some(CellFoldAction::Expand)
        && let Some(line) = lines.first()
    {
        let prefix = line.width().saturating_sub(compute_rail_prefix_width(line));
        *copy_prefix_widths
            .first_mut()
            .expect("fold affordance header") = prefix;
        links.first_mut().expect("fold affordance header").clear();
    }
    let is_empty = lines.is_empty();
    let ends_blank = last_line_is_blank(&lines);
    CachedCell {
        revision,
        lines: Arc::new(lines),
        links: Arc::new(links),
        copy_separators: Arc::new(copy_separators),
        copy_prefix_widths: Arc::new(copy_prefix_widths),
        is_empty,
        ends_blank,
        after_hidden: false,
        kind: TranscriptBlockKind::for_cell(cell),
        is_tool_groupable,
        keep_paths_intact,
        fold,
        fold_action,
        workspace_links,
        incremental_markdown: None,
        hot_tail_original: None,
    }
}

/// Strip the cell-local rail because the flat cache owns cross-cell grouping;
/// retaining both produces doubled prefixes such as `╭ ╭`.
fn strip_cell_local_tool_rail(line: &mut Line<'static>) {
    if line
        .spans
        .first()
        .is_some_and(|span| matches!(span.content.as_ref(), "─ " | "╭ " | "│ " | "╰ "))
    {
        line.spans.remove(0);
    }
}

fn last_line_is_blank(lines: &[Line<'static>]) -> bool {
    lines
        .last()
        .is_some_and(|line| line.spans.iter().all(|span| span.content.trim().is_empty()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockSeparator {
    rows: usize,
    railed: bool,
}

fn separator_between(
    current: &CachedCell,
    next: &CachedCell,
    hides_work: bool,
    spacing: TranscriptSpacing,
) -> BlockSeparator {
    let boundary = if hides_work
        && (current.kind, next.kind) == (TranscriptBlockKind::Answer, TranscriptBlockKind::Answer)
    {
        TranscriptBoundary::Paragraph
    } else {
        transcript_boundary(
            current.kind,
            next.kind,
            same_tool_activity_group(current, next),
        )
    };
    let mut rows = spacer_rows_for_boundary(boundary, spacing);
    // A cell ending blank already paid for separation; a grouped tool rail is
    // not blank and must remain continuous.
    if !current.ends_blank {
        return BlockSeparator {
            rows,
            railed: boundary == TranscriptBoundary::GroupedTool,
        };
    }
    if boundary == TranscriptBoundary::GroupedTool {
        return BlockSeparator { rows, railed: true };
    }
    rows = rows.saturating_sub(1);
    BlockSeparator {
        rows,
        railed: false,
    }
}

fn shares_tool_rail(cell: &HistoryCell) -> bool {
    matches!(cell, HistoryCell::Tool(tool) if !matches!(tool, ToolCell::TurnWork(_)))
}

fn same_tool_activity_group(current: &CachedCell, next: &CachedCell) -> bool {
    // Durable Work receipts are persisted state, not another transient tool
    // action; crossing that semantic seam closes the rail even at compact.
    current.is_tool_groupable && next.is_tool_groupable && current.kind == next.kind
}

fn transcript_boundary(
    current: TranscriptBlockKind,
    next: TranscriptBlockKind,
    same_tool_group: bool,
) -> TranscriptBoundary {
    if same_tool_group {
        debug_assert_eq!(current, next);
        // Distinct calls sharing a rail are one compact activity group. The
        // rail itself carries the grouping; padding every low-level call would
        // recreate the density problem this boundary matrix exists to solve.
        return TranscriptBoundary::GroupedTool;
    }

    if (current, next) == (TranscriptBlockKind::User, TranscriptBlockKind::TurnWork) {
        return TranscriptBoundary::Activity;
    }

    // User cells are the only unambiguous turn delimiter. Keep prompt→tool
    // distinct too: a model need not emit answer prose before acting.
    if current == TranscriptBlockKind::User || next == TranscriptBlockKind::User {
        return TranscriptBoundary::Turn;
    }

    if current == next
        && matches!(
            current,
            TranscriptBlockKind::Reasoning
                | TranscriptBlockKind::Answer
                | TranscriptBlockKind::TurnWork
                | TranscriptBlockKind::System
        )
    {
        return TranscriptBoundary::Joined;
    }

    // Every other phase transition is reader-visible. In particular,
    // reasoning running into final prose was the density bug this matrix
    // exists to prevent.
    TranscriptBoundary::Activity
}

const fn spacer_rows_for_boundary(
    boundary: TranscriptBoundary,
    spacing: TranscriptSpacing,
) -> usize {
    match (boundary, spacing) {
        (TranscriptBoundary::Joined | TranscriptBoundary::GroupedTool, _) => 0,
        (TranscriptBoundary::Activity, TranscriptSpacing::Compact) => 0,
        (TranscriptBoundary::Activity, TranscriptSpacing::Spacious)
        | (TranscriptBoundary::Paragraph, _) => BLOCK_SEPARATOR_ROWS,
        (TranscriptBoundary::Turn, TranscriptSpacing::Compact) => BLOCK_SEPARATOR_ROWS,
        (TranscriptBoundary::Turn, TranscriptSpacing::Spacious) => BLOCK_SEPARATOR_ROWS + 1,
    }
}

fn previous_visible_cell(cells: &[CachedCell], cell_index: usize) -> Option<&CachedCell> {
    cells[..cell_index].iter().rev().find(|cell| !cell.is_empty)
}

fn hides_work_after(cells: &[CachedCell], cell_index: usize) -> bool {
    let after = &cells[cell_index + 1..];
    let next = after.iter().position(|cell| !cell.is_empty);
    next.is_some_and(|next| after[..=next].iter().any(|cell| cell.after_hidden))
}

fn next_visible_cell(cells: &[CachedCell], cell_index: usize) -> Option<&CachedCell> {
    cells
        .get(cell_index + 1..)?
        .iter()
        .find(|cell| !cell.is_empty)
}

fn tool_group_rail(
    cells: &[CachedCell],
    cell_index: usize,
    line_in_cell: usize,
    rendered_line_count: usize,
) -> Option<crate::tui::widgets::tool_card::CardRail> {
    let cached = cells.get(cell_index)?;
    if !cached.is_tool_groupable || rendered_line_count == 0 {
        return None;
    }

    let previous_shares_group = previous_visible_cell(cells, cell_index)
        .is_some_and(|previous| same_tool_activity_group(previous, cached));
    let next_shares_group = next_visible_cell(cells, cell_index)
        .is_some_and(|next| same_tool_activity_group(cached, next));
    let first_line_in_group = !previous_shares_group && line_in_cell == 0;
    let last_line_in_group = !next_shares_group && line_in_cell + 1 == rendered_line_count;

    let rail = match (first_line_in_group, last_line_in_group) {
        (true, true) if rendered_line_count == 1 => {
            crate::tui::widgets::tool_card::CardRail::Single
        }
        (true, _) => crate::tui::widgets::tool_card::CardRail::Top,
        (_, true) => crate::tui::widgets::tool_card::CardRail::Bottom,
        _ => crate::tui::widgets::tool_card::CardRail::Middle,
    };
    Some(rail)
}

struct WrappedRailedLine {
    lines: Vec<Line<'static>>,
    outer_prefix_width: usize,
    inner_rail_width: usize,
}

fn line_with_metadata(line: &Line<'static>, spans: Vec<Span<'static>>) -> Line<'static> {
    let mut rendered = Line::from(spans).style(line.style);
    rendered.alignment = line.alignment;
    rendered
}

fn line_with_group_rail(
    line: &Line<'static>,
    rail: Option<crate::tui::widgets::tool_card::CardRail>,
    max_width: usize,
) -> Vec<Line<'static>> {
    line_with_group_rail_inner(line, rail, max_width, false).lines
}

fn line_with_group_rail_inner(
    line: &Line<'static>,
    rail: Option<crate::tui::widgets::tool_card::CardRail>,
    max_width: usize,
    keep_intact: bool,
) -> WrappedRailedLine {
    use crate::tui::widgets::tool_card::{CardRail, rail_glyph};

    let Some(rail) = rail else {
        return WrappedRailedLine {
            lines: vec![line.clone()],
            outer_prefix_width: 0,
            inner_rail_width: 0,
        };
    };
    let glyph = rail_glyph(rail);
    if glyph.is_empty() {
        let rows = if keep_intact {
            vec![line_with_metadata(
                line,
                truncate_spans_to_width(line.spans.clone(), max_width),
            )]
        } else {
            wrap_spans_to_width(line.spans.clone(), max_width)
                .into_iter()
                .map(|spans| line_with_metadata(line, spans))
                .collect()
        };
        return WrappedRailedLine {
            lines: rows,
            outer_prefix_width: 0,
            inner_rail_width: 0,
        };
    }

    let prefix_width = unicode_width::UnicodeWidthStr::width(glyph) + 1;
    let content_width = max_width.saturating_sub(prefix_width);
    if content_width == 0 {
        return WrappedRailedLine {
            lines: vec![line_with_metadata(
                line,
                truncate_spans_to_width(line.spans.clone(), max_width),
            )],
            outer_prefix_width: 0,
            inner_rail_width: 0,
        };
    }
    let prefix_style = Style::default().fg(codewhale_palette::TEXT_DIM);
    if keep_intact {
        let mut row = Vec::with_capacity(line.spans.len() + 1);
        row.push(Span::styled(format!("{glyph} "), prefix_style));
        row.extend(line.spans.iter().cloned());
        return WrappedRailedLine {
            lines: vec![line_with_metadata(
                line,
                truncate_spans_to_width(row, max_width),
            )],
            outer_prefix_width: prefix_width,
            inner_rail_width: 0,
        };
    }
    let inner_rail = if rail == CardRail::Indent {
        line.spans
            .first()
            .filter(|span| span.content.as_ref() == codewhale_tui_kit::glyphs::TRANSCRIPT_RAIL)
            .and_then(|span| {
                let width = codewhale_tui_kit::ui_text::text_display_width(span.content.as_ref());
                (content_width > width).then(|| (span.clone(), width))
            })
    } else {
        None
    };
    let (body_spans, inner_rail_width, wrap_width) = match &inner_rail {
        Some((_, width)) => (line.spans[1..].to_vec(), *width, content_width - *width),
        None => (line.spans.clone(), 0, content_width),
    };
    let wrapped = wrap_spans_to_width(body_spans, wrap_width);
    let last_row = wrapped.len().saturating_sub(1);
    let lines = wrapped
        .into_iter()
        .enumerate()
        .map(|(index, spans)| {
            let mut row = Vec::with_capacity(spans.len() + 1 + usize::from(inner_rail.is_some()));
            let rail_text = match rail {
                CardRail::Top if index == 0 => format!("{glyph} "),
                CardRail::Top | CardRail::Middle => {
                    format!("{} ", rail_glyph(CardRail::Middle))
                }
                CardRail::Bottom if index == last_row => format!("{glyph} "),
                CardRail::Bottom => format!("{} ", rail_glyph(CardRail::Middle)),
                CardRail::Indent | CardRail::Single => " ".repeat(prefix_width),
            };
            row.push(if rail == CardRail::Indent {
                Span::raw(rail_text)
            } else {
                Span::styled(rail_text, prefix_style)
            });
            if let Some((inner, _)) = &inner_rail {
                row.push(inner.clone());
            }
            row.extend(spans);
            line_with_metadata(line, row)
        })
        .collect();
    WrappedRailedLine {
        lines,
        outer_prefix_width: prefix_width,
        inner_rail_width,
    }
}

/// Wrap styled spans to `max_width` display columns, keeping every grapheme in
/// order. Rows break between words when they can; a word longer than a row is
/// split between graphemes.
fn wrap_spans_to_width(spans: Vec<Span<'static>>, max_width: usize) -> Vec<Vec<Span<'static>>> {
    if max_width == 0 {
        return vec![Vec::new()];
    }
    let mut graphemes: Vec<(String, Style, usize)> = Vec::new();
    for span in spans {
        for grapheme in
            unicode_segmentation::UnicodeSegmentation::graphemes(span.content.as_ref(), true)
        {
            graphemes.push((
                grapheme.to_string(),
                span.style,
                codewhale_tui_kit::ui_text::text_display_width(grapheme),
            ));
        }
    }

    let mut rows: Vec<Vec<(String, Style, usize)>> = Vec::new();
    let mut row: Vec<(String, Style, usize)> = Vec::new();
    let mut row_width = 0usize;
    for grapheme in graphemes {
        if row_width + grapheme.2 > max_width && !row.is_empty() {
            let split = row
                .iter()
                .rposition(|(text, _, _)| text.chars().all(char::is_whitespace))
                .filter(|&index| {
                    index + 1 < row.len()
                        && row[..index]
                            .iter()
                            .any(|(text, _, _)| !text.chars().all(char::is_whitespace))
                })
                .map(|index| index + 1);
            match split {
                Some(at) => {
                    let rest = row.split_off(at);
                    rows.push(std::mem::take(&mut row));
                    row_width = rest.iter().map(|(_, _, width)| width).sum();
                    row = rest;
                    if row_width + grapheme.2 > max_width && !row.is_empty() {
                        rows.push(std::mem::take(&mut row));
                        row_width = 0;
                    }
                }
                None => {
                    rows.push(std::mem::take(&mut row));
                    row_width = 0;
                }
            }
        }
        row_width += grapheme.2;
        row.push(grapheme);
    }
    if !row.is_empty() || rows.is_empty() {
        rows.push(row);
    }

    rows.into_iter().map(merge_graphemes).collect()
}

fn merge_graphemes(graphemes: Vec<(String, Style, usize)>) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (text, style, _) in graphemes {
        match spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push_str(&text),
            _ => spans.push(Span::styled(text, style)),
        }
    }
    spans
}

/// Return the display-column count of consecutive visual-only decorative
/// spans at the start of a rendered transcript line. Iterates through
/// leading spans matching either of two patterns:
///
/// * Pattern A — span is `"<glyph>[<glyph>…]<space>"` where every character
///   except the trailing space is a rail-drawing character (e.g. `▏ `,
///   `▶ `, `⋮⋮ `). The entire span width is accumulated.
/// * Pattern B — span is `"<glyph>"` (1 drawing char) followed by a lone
///   space span `" "` (e.g. `●` then ` `, `▎` then ` `).
///
/// Stops at the first non-matching span. Every decorated glyph used by the
/// TUI is a single display-column character, so char-count = display width.
///
/// Returns `0` for lines whose first span is not a decorative prefix.
pub(super) fn compute_rail_prefix_width(line: &Line<'static>) -> usize {
    let spans = line.spans.as_slice();
    let mut total = 0;
    let mut i = 0;

    while i < spans.len() {
        let content = spans[i].content.as_ref();
        let n_chars = content.chars().count();

        // Pattern A — span "<glyph>[<glyph>…]<space>" (≥ 2 chars, trailing
        // space, all preceding chars are drawing chars).
        if n_chars >= 2
            && content.ends_with(' ')
            && content
                .chars()
                .take(n_chars.saturating_sub(1))
                .all(is_rail_drawing_char)
        {
            total += n_chars;
            i += 1;
            continue;
        }

        // Pattern B — span "<glyph>" (1 drawing char) + next span " ".
        if n_chars == 1
            && content.chars().next().is_some_and(is_rail_drawing_char)
            && spans.get(i + 1).is_some_and(|s| s.content.as_ref() == " ")
        {
            total += 2;
            i += 2;
            continue;
        }

        break;
    }

    total
}

/// Characters that serve as decoration glyphs in the TUI left-rail and
/// tool-header prefix system. All are single display-column characters.
fn is_rail_drawing_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{2500}'..='\u{257F}'   // Box Drawing (╭ ╮ ╰ ╯ │ ╎ …)
        | '\u{2580}'..='\u{259F}' // Block Elements (▏ ▎ ▍ ▌ …)
        | '\u{25A0}'..='\u{25FF}' // Geometric Shapes (● ▶ ▷ ◆ ◐ …)
        | '\u{2022}'              // • bullet (tool status / generic tool)
        | '\u{2026}'              // … ellipsis (reasoning opener)
        | '\u{00B7}'              // · middle dot (tool running symbol)
        | '\u{2315}'              // ⌕ telephone recorder (find/search tool)
        | '\u{22EE}'              // ⋮ vertical ellipsis (fanout/rlm tool)
    )
}

fn truncate_spans_to_width(spans: Vec<Span<'static>>, max_width: usize) -> Vec<Span<'static>> {
    if max_width == 0 || spans.is_empty() {
        return Vec::new();
    }
    let current_width: usize = spans
        .iter()
        .map(|span| codewhale_tui_kit::ui_text::text_display_width(span.content.as_ref()))
        .sum();
    if current_width <= max_width {
        return spans;
    }

    let ellipsis = if max_width > 3 { "..." } else { "" };
    let content_budget = max_width.saturating_sub(ellipsis.len());
    let mut used = 0usize;
    let mut truncated = Vec::with_capacity(spans.len() + usize::from(!ellipsis.is_empty()));
    let mut last_style = Style::default();

    'outer: for span in spans {
        last_style = span.style;
        let mut content = String::new();
        for grapheme in
            unicode_segmentation::UnicodeSegmentation::graphemes(span.content.as_ref(), true)
        {
            let width = codewhale_tui_kit::ui_text::text_display_width(grapheme);
            if used + width > content_budget {
                if !content.is_empty() {
                    truncated.push(Span::styled(content, span.style));
                }
                break 'outer;
            }
            content.push_str(grapheme);
            used += width;
        }
        if !content.is_empty() {
            truncated.push(Span::styled(content, span.style));
        }
    }

    if !ellipsis.is_empty() {
        truncated.push(Span::styled(ellipsis.to_string(), last_style));
    }
    truncated
}

#[cfg(test)]
#[path = "transcript/tests.rs"]
mod tests;
