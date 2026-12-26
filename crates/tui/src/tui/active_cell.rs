//! Active in-flight tool/exec cell — single mutable group that buffers parallel
//! tool work for the current turn.
//!
//! ## Why
//!
//! When the model issues parallel tool calls in a single assistant turn (e.g.
//! two `read_file` and one `grep_files` running concurrently), naively
//! appending each tool start as its own history cell makes the transcript
//! "bounce" as completions arrive out of order. Codex's pattern is to keep all
//! in-flight tool work in ONE active cell that mutates in place; once the turn
//! resolves the active cell finalizes into the transcript.
//!
//! ## Contract
//!
//! - At most one [`ActiveCell`] per turn. It holds zero or more
//!   [`HistoryCell`]s that are still being mutated (status `Running`, output
//!   pending, etc.).
//! - The owning [`crate::tui::app::App`] renders the active cell's contents
//!   AFTER `App.history` so they appear at the live tail.
//! - Cell indices used by helpers like `tool_cells` / `tool_details_by_cell`
//!   address the virtual sequence `App.history ++ active_cell.entries`. Each
//!   entry's index is `App.history.len() + entry_offset`.
//! - When a tool completes whose `tool_id` does not match any active entry
//!   (orphan), the caller pushes a finalized standalone cell into `App.history`
//!   instead of mutating the active group. This keeps `active_cell` a stable
//!   reflection of what was actually started, and avoids merging unrelated
//!   tool work.
//! - On `TurnComplete` (or cancellation) the active cell is "flushed":
//!   in-progress entries are marked with the supplied terminal status, then
//!   every entry is appended to `App.history`. Companion maps
//!   (`tool_cells`, `tool_details_by_cell`) are rewritten to point at the new
//!   `App.history` indices.
//!
//! ## Revision counter
//!
//! Cells inside the active group mutate without changing pointer identity, so
//! the transcript cache cannot rely on enum-equality for invalidation. Each
//! entry carries its own revision (`entry_revision()` / `bump_entry_revision()`)
//! so mutating one entry leaves sibling entries cached, while `revision()` and
//! `bump_revision()` track overall active-cell mutations.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::tui::history::{HistoryCell, ToolCell, ToolStatus};

static NEXT_ACTIVE_ENTRY_REVISION: AtomicU64 = AtomicU64::new(1);

fn fresh_active_entry_revision() -> u64 {
    NEXT_ACTIVE_ENTRY_REVISION.fetch_add(1, Ordering::Relaxed)
}

/// In-flight active cell: a sequence of mutable [`HistoryCell`] entries.
///
/// Conceptually a single "live tail" cell in the Codex sense: it appears as
/// one logical block at the end of the transcript, but internally it is
/// composed of one or more entries (each rendered as its own
/// [`HistoryCell`]). The reason we keep them as separate entries — rather
/// than fusing into a single conceptual block — is that they may have
/// different shapes (an `ExecCell`, an `ExploringCell` aggregate, an MCP
/// tool result, …) and the existing renderers already know how to draw each
/// shape correctly. Coalescing into a single render path would duplicate
/// logic we already have.
#[derive(Debug, Clone, Default)]
pub struct ActiveCell {
    entries: Vec<HistoryCell>,
    entry_revisions: Vec<u64>,
    /// Tool ids currently associated with this active cell. The map values are
    /// indices into [`Self::entries`], with one entry per tool call.
    tool_to_entry: std::collections::HashMap<String, usize>,
    /// Bumped on every mutation. Used by the transcript cache to know that
    /// the active cell needs re-rendering even though its position in the
    /// virtual cell list is unchanged.
    revision: u64,
}

impl ActiveCell {
    /// Create an empty active cell.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of entries (each rendered as its own [`HistoryCell`]).
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Whether the active cell has any entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Read-only access to the underlying entries (for rendering).
    #[must_use]
    pub fn entries(&self) -> &[HistoryCell] {
        &self.entries
    }

    #[must_use]
    pub fn entry_revisions(&self) -> &[u64] {
        &self.entry_revisions
    }

    #[cfg(test)]
    #[must_use]
    pub fn entry_revision(&self, index: usize) -> Option<u64> {
        self.entry_revisions.get(index).copied()
    }

    pub fn bump_entry_revision(&mut self, index: usize) {
        if let Some(rev) = self.entry_revisions.get_mut(index) {
            *rev = fresh_active_entry_revision();
        }
    }

    pub(crate) fn entry_mut_unbumped(&mut self, index: usize) -> Option<&mut HistoryCell> {
        self.entries.get_mut(index)
    }

    /// Mutable access to a specific entry. Bumps the revision counter so the
    /// renderer knows the cached lines are stale.
    pub fn entry_mut(&mut self, index: usize) -> Option<&mut HistoryCell> {
        if index < self.entries.len() {
            self.bump_entry_revision(index);
            self.bump_revision();
            self.entries.get_mut(index)
        } else {
            None
        }
    }

    pub fn bump_live_motion_entries(&mut self) -> bool {
        let mut bumped = false;
        for (idx, cell) in self.entries.iter().enumerate() {
            if cell.has_live_motion() {
                if let Some(rev) = self.entry_revisions.get_mut(idx) {
                    *rev = fresh_active_entry_revision();
                }
                bumped = true;
            }
        }
        if bumped {
            self.bump_revision();
        }
        bumped
    }

    /// Current revision counter. Wraps on overflow which is fine for cache
    /// invalidation; the chance of a wrap-around collision is astronomical
    /// over a single session and any miss only causes one extra re-render.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Increment the revision counter. Call any time an entry is mutated.
    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Add a tool entry to the active cell.
    ///
    /// Returns the entry index (which the caller can record in
    /// `tool_cells_in_active`).
    ///
    /// `tool_id` is registered for the new entry so future
    /// completion lookups can find it.
    pub fn push_tool(&mut self, tool_id: impl Into<String>, cell: HistoryCell) -> usize {
        let tool_id = tool_id.into();
        let entry_idx = self.entries.len();
        self.entries.push(cell);
        self.entry_revisions.push(fresh_active_entry_revision());
        self.tool_to_entry.insert(tool_id, entry_idx);
        self.bump_revision();
        entry_idx
    }

    /// Push an entry with no tool id binding. Approval notices use this path
    /// so they can remain in the transcript without shifting the virtual
    /// indices of tools that are still running in `active_cell`.
    pub fn push_untracked(&mut self, cell: HistoryCell) -> usize {
        let entry_idx = self.entries.len();
        self.entries.push(cell);
        self.entry_revisions.push(fresh_active_entry_revision());
        self.bump_revision();
        entry_idx
    }

    /// Push a thinking entry as a new active-cell entry. Sibling to
    /// [`Self::push_tool`] but for `HistoryCell::Thinking` content. Returns the
    /// entry index. Thinking entries do not participate in `tool_to_entry`.
    ///
    /// P2.3: thinking lives in the active cell so a `Thinking → Tool → Tool`
    /// sequence renders as one logical "Working…" block until the next
    /// assistant prose chunk flushes the group into history.
    pub fn push_thinking(&mut self, cell: HistoryCell) -> usize {
        debug_assert!(
            matches!(cell, HistoryCell::Thinking { .. }),
            "push_thinking expects HistoryCell::Thinking",
        );
        let entry_idx = self.entries.len();
        self.entries.push(cell);
        self.entry_revisions.push(fresh_active_entry_revision());
        self.bump_revision();
        entry_idx
    }

    /// Look up the entry index that holds the given tool id.
    #[must_use]
    pub fn entry_index_for_tool(&self, tool_id: &str) -> Option<usize> {
        self.tool_to_entry.get(tool_id).copied()
    }

    /// Drain every entry, returning them in insertion order. Resets internal
    /// state (revision is bumped via `bump_revision`).
    ///
    /// Callers use this on `TurnComplete` (or cancellation) to flush the
    /// active group into `App.history`.
    pub fn drain(&mut self) -> Vec<HistoryCell> {
        let entries = std::mem::take(&mut self.entries);
        self.entry_revisions.clear();
        self.tool_to_entry.clear();
        self.bump_revision();
        entries
    }

    /// Mark every still-running tool entry as `Stopped` (used when the turn is
    /// cancelled or the provider ends it mid-flight). Entries that already
    /// completed are left alone.
    pub fn mark_in_progress_as_interrupted(&mut self) {
        for (idx, cell) in self.entries.iter_mut().enumerate() {
            if mark_running_as_interrupted(cell)
                && let Some(rev) = self.entry_revisions.get_mut(idx)
            {
                *rev = fresh_active_entry_revision();
            }
        }
        self.bump_revision();
    }
}

fn mark_running_as_interrupted(cell: &mut HistoryCell) -> bool {
    if let HistoryCell::Thinking {
        streaming,
        duration_secs,
        ..
    } = cell
    {
        // A thinking cell stuck mid-stream should stop spinning when the turn
        // is cancelled. Leave `duration_secs` as-is if it's already populated;
        // otherwise the renderer simply omits the duration badge.
        let changed = *streaming;
        *streaming = false;
        let _ = duration_secs;
        return changed;
    }
    let HistoryCell::Tool(tool_cell) = cell else {
        return false;
    };
    match tool_cell {
        ToolCell::Exec(exec) if exec.status.is_active() => {
            exec.status = ToolStatus::Stopped;
            exec.waiting = None;
            true
        }
        ToolCell::Exploring(explore) => {
            let mut changed = false;
            for entry in &mut explore.entries {
                if entry.status.is_active() {
                    entry.status = ToolStatus::Stopped;
                    changed = true;
                }
            }
            changed
        }
        ToolCell::PlanUpdate(plan) if plan.status.is_active() => {
            plan.status = ToolStatus::Stopped;
            true
        }
        ToolCell::PatchSummary(patch) if patch.status.is_active() => {
            patch.status = ToolStatus::Stopped;
            true
        }
        ToolCell::Review(review) if review.status.is_active() => {
            review.status = ToolStatus::Stopped;
            true
        }
        ToolCell::Mcp(mcp) if mcp.status.is_active() => {
            mcp.status = ToolStatus::Stopped;
            true
        }
        ToolCell::WebSearch(search) if search.status.is_active() => {
            search.status = ToolStatus::Stopped;
            true
        }
        ToolCell::DataDisplay(data) if data.status.is_active() => {
            data.status = ToolStatus::Stopped;
            true
        }
        ToolCell::Generic(generic) if generic.status.is_active() => {
            generic.status = ToolStatus::Stopped;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::history::{
        ExecCell, ExecSource, ExploringCell, ExploringEntry, GenericToolCell,
    };
    use std::time::Instant;

    fn exec_cell(command: &str) -> HistoryCell {
        HistoryCell::Tool(ToolCell::Exec(ExecCell {
            command: command.to_string(),
            status: ToolStatus::Running,
            output: None,
            live_output: None,
            shell_task_id: None,
            owner_agent_id: None,
            owner_agent_name: None,
            started_at: Some(Instant::now()),
            duration_ms: None,
            stale_elapsed_since_output_ms: None,
            waiting: None,
            source: ExecSource::Assistant,
            description: None,
            interaction: None,
            output_summary: None,
        }))
    }

    fn exploring_cell_with(label: &str) -> HistoryCell {
        HistoryCell::Tool(ToolCell::Exploring(ExploringCell {
            entries: vec![ExploringEntry {
                label: label.to_string(),
                search: false,
                status: ToolStatus::Running,
                error: None,
            }],
        }))
    }

    fn generic_cell(name: &str) -> HistoryCell {
        HistoryCell::Tool(ToolCell::Generic(GenericToolCell {
            name: name.to_string(),
            status: ToolStatus::Running,
            input_summary: None,
            output: None,
            prompts: None,
            spillover_path: None,
            output_summary: None,
            is_diff: false,
        }))
    }

    #[test]
    fn push_tool_records_entry_and_revision_advances() {
        let mut cell = ActiveCell::new();
        let r0 = cell.revision();
        let idx = cell.push_tool("t1", exec_cell("ls"));
        assert_eq!(idx, 0);
        assert_eq!(cell.entry_count(), 1);
        assert!(cell.revision() != r0);
        assert_eq!(cell.entry_index_for_tool("t1"), Some(0));
    }

    #[test]
    fn parallel_exploring_starts_keep_distinct_entries() {
        let mut cell = ActiveCell::new();
        let idx_a = cell.push_tool("a", exploring_cell_with("Read foo.rs"));
        let idx_b = cell.push_tool("b", exploring_cell_with("Read bar.rs"));
        assert_ne!(idx_a, idx_b);
        assert_eq!(cell.entry_count(), 2);
        assert_eq!(cell.entry_index_for_tool("a"), Some(idx_a));
        assert_eq!(cell.entry_index_for_tool("b"), Some(idx_b));
        for entry in cell.entries() {
            let HistoryCell::Tool(ToolCell::Exploring(explore)) = entry else {
                panic!("expected exploring cell")
            };
            assert_eq!(explore.entries.len(), 1);
        }
    }

    #[test]
    fn drain_resets_state_and_returns_in_order() {
        let mut cell = ActiveCell::new();
        cell.push_tool("a", exec_cell("ls"));
        cell.push_tool("b", generic_cell("foo"));
        let drained = cell.drain();
        assert_eq!(drained.len(), 2);
        assert!(cell.is_empty());
        assert_eq!(cell.entry_index_for_tool("a"), None);
    }

    #[test]
    fn interrupt_marks_running_entries_stopped() {
        let mut cell = ActiveCell::new();
        cell.push_tool("a", exec_cell("ls"));
        cell.mark_in_progress_as_interrupted();
        let HistoryCell::Tool(ToolCell::Exec(exec)) = &cell.entries()[0] else {
            panic!("expected exec")
        };
        assert_eq!(exec.status, ToolStatus::Stopped);
    }

    fn thinking_cell(content: &str, streaming: bool) -> HistoryCell {
        HistoryCell::Thinking {
            content: content.to_string(),
            streaming,
            duration_secs: None,
        }
    }

    #[test]
    fn push_thinking_records_entry_at_tail() {
        let mut cell = ActiveCell::new();
        let r0 = cell.revision();
        let idx = cell.push_thinking(thinking_cell("planning…", true));
        assert_eq!(idx, 0);
        assert_eq!(cell.entry_count(), 1);
        assert!(cell.revision() != r0);
    }

    #[test]
    fn thinking_then_tools_group_in_one_active_cell() {
        // P2.3: a turn that emits Thinking → Tool → Tool keeps everything in
        // one active cell until the next prose chunk flushes the group.
        let mut cell = ActiveCell::new();
        cell.push_thinking(thinking_cell("plan…", true));
        cell.push_tool("t-1", exec_cell("ls"));
        cell.push_tool("t-2", exploring_cell_with("Read foo.rs"));
        assert_eq!(
            cell.entry_count(),
            3,
            "thinking, exec, and exploring entries coexist in one active cell"
        );
        assert!(matches!(cell.entries()[0], HistoryCell::Thinking { .. }));
        assert!(matches!(
            cell.entries()[1],
            HistoryCell::Tool(ToolCell::Exec(_))
        ));
        assert!(matches!(
            cell.entries()[2],
            HistoryCell::Tool(ToolCell::Exploring(_))
        ));
    }

    #[test]
    fn drain_flushes_thinking_alongside_tools_in_order() {
        let mut cell = ActiveCell::new();
        cell.push_thinking(thinking_cell("plan…", false));
        cell.push_tool("t", exec_cell("ls"));
        let drained = cell.drain();
        assert_eq!(drained.len(), 2);
        assert!(matches!(drained[0], HistoryCell::Thinking { .. }));
        assert!(matches!(drained[1], HistoryCell::Tool(ToolCell::Exec(_))));
    }

    #[test]
    fn interrupt_stops_streaming_thinking_spinner() {
        let mut cell = ActiveCell::new();
        cell.push_thinking(thinking_cell("plan…", true));
        cell.mark_in_progress_as_interrupted();
        let HistoryCell::Thinking { streaming, .. } = &cell.entries()[0] else {
            panic!("expected thinking cell")
        };
        assert!(
            !*streaming,
            "interrupted thinking should stop streaming so the spinner exits"
        );
    }

    #[test]
    fn interrupt_stops_queued_tools_and_clears_approval_hold() {
        let mut cell = ActiveCell::new();
        let mut exec = exec_cell("sleep 10");
        if let HistoryCell::Tool(ToolCell::Exec(ref mut inner)) = exec {
            inner.status = ToolStatus::Queued;
            inner.waiting = Some(crate::tui::history::ExecWait::Approval);
        }
        cell.push_tool("q-1", exec);
        cell.mark_in_progress_as_interrupted();
        let HistoryCell::Tool(ToolCell::Exec(inner)) = &cell.entries()[0] else {
            panic!("expected exec cell");
        };
        assert_eq!(inner.status, ToolStatus::Stopped);
        assert_eq!(inner.waiting, None);
    }

    #[test]
    fn per_entry_revisions_isolate_finished_entries_from_live_motion_and_mutations() {
        let mut cell = ActiveCell::new();
        let mut finished_exec = exec_cell("echo done");
        if let HistoryCell::Tool(ToolCell::Exec(ref mut inner)) = finished_exec {
            inner.status = ToolStatus::Success;
        }
        let finished_idx = cell.push_tool("done-1", finished_exec);
        let running_idx = cell.push_tool("run-1", exec_cell("sleep 5"));
        let r_done_initial = cell.entry_revision(finished_idx).unwrap();
        let r_run_initial = cell.entry_revision(running_idx).unwrap();
        assert_ne!(r_done_initial, r_run_initial);

        let third_idx = cell.push_thinking(thinking_cell("thinking", true));
        assert_eq!(cell.entry_revision(finished_idx), Some(r_done_initial));
        assert_eq!(cell.entry_revision(running_idx), Some(r_run_initial));
        let r_think_initial = cell.entry_revision(third_idx).unwrap();

        assert!(cell.bump_live_motion_entries());
        assert_eq!(cell.entry_revision(finished_idx), Some(r_done_initial));
        assert_ne!(cell.entry_revision(running_idx), Some(r_run_initial));
        assert_eq!(cell.entry_revision(third_idx), Some(r_think_initial));

        let r_run_after_tick = cell.entry_revision(running_idx).unwrap();
        let r_think_after_tick = cell.entry_revision(third_idx).unwrap();
        if let Some(HistoryCell::Tool(ToolCell::Exec(inner))) = cell.entry_mut(running_idx) {
            inner.status = ToolStatus::Success;
        }
        assert_eq!(cell.entry_revision(finished_idx), Some(r_done_initial));
        assert_ne!(cell.entry_revision(running_idx), Some(r_run_after_tick));
        assert_eq!(cell.entry_revision(third_idx), Some(r_think_after_tick));

        let r_run_completed = cell.entry_revision(running_idx).unwrap();
        cell.mark_in_progress_as_interrupted();
        assert_eq!(cell.entry_revision(finished_idx), Some(r_done_initial));
        assert_eq!(cell.entry_revision(running_idx), Some(r_run_completed));
        assert_ne!(cell.entry_revision(third_idx), Some(r_think_after_tick));
        assert!(!cell.bump_live_motion_entries());

        let prev_revisions = cell.entry_revisions().to_vec();
        let _ = cell.drain();
        assert!(cell.entry_revisions().is_empty());

        let mut next_turn = ActiveCell::new();
        let idx = next_turn.push_tool("next-1", exec_cell("ls"));
        let next_rev = next_turn.entry_revision(idx).unwrap();
        assert!(!prev_revisions.contains(&next_rev));
    }
}
