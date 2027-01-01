use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use codewhale_engine::fleet::ledger::{
    FleetLedger, FleetLedgerState, FleetTaskLedgerStatus, fleet_ledger_path,
};
use codewhale_engine::session_manager::{SessionManager, SessionMetadata};
use codewhale_engine::tools::subagent::{SubAgentResult, SubAgentStatus};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_protocol::fleet::FleetRunStatus;
use codewhale_ratatui::{
    Caps, MeterSegment, Paint, Role, SegmentedMeter, State, StatusMark, Theme,
};
use codewhale_tui_kit::ui_text::{semantic_truncate, text_display_width, truncate_line_to_width};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};

use crate::tui::app::App;
use crate::tui::key_shortcuts;
use crate::tui::open_sessions::{OpenSessions, board_id};
use crate::tui::views::{
    ActionHint, CommandPaletteAction, ListDetailLayout, ModalKind, ModalView, SurfaceFrame,
    ViewAction, ViewEvent, render_modal_footer, render_panel_scroll_rail, render_surface_frame,
    render_vertical_divider, render_wrapped_detail,
};
use crate::tui::widgets::workflow_panel::{
    WorkflowPanel, WorkflowPanelLifecycle, WorkflowRowStatus,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum BoardState {
    NeedsYou,
    Working,
    Completed,
    Failed,
    Idle,
}

impl BoardState {
    pub(crate) const ALL: [Self; 5] = [
        Self::NeedsYou,
        Self::Working,
        Self::Completed,
        Self::Failed,
        Self::Idle,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Working => "Working",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Idle => "Idle",
        }
    }

    const fn ratatui_state(self) -> State {
        match self {
            Self::NeedsYou => State::NeedsYou,
            Self::Working => State::Working,
            Self::Completed => State::Done,
            Self::Failed => State::Failed,
            Self::Idle => State::Resting,
        }
    }

    const fn meter_role(self) -> Role {
        match self {
            Self::NeedsYou => Role::Attention,
            Self::Working => Role::Accent,
            Self::Completed => Role::Live,
            Self::Failed => Role::Danger,
            Self::Idle => Role::Muted,
        }
    }
}

pub(crate) const fn ratatui_state(state: BoardState) -> State {
    state.ratatui_state()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BoardItemTarget {
    Session {
        session_id: String,
        workspace: PathBuf,
    },
    SubAgent {
        agent_id: String,
    },
    FleetRun {
        run_id: String,
    },
    Workflow,
}

#[derive(Debug, Clone)]
pub(crate) struct BoardMeter {
    pub(crate) label: String,
    pub(crate) segments: Vec<(String, f64, Role)>,
    pub(crate) total: f64,
    pub(crate) summary: String,
}

#[derive(Debug, Clone)]
pub(crate) struct BoardItem {
    pub(crate) id: String,
    pub(crate) state: BoardState,
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) detail_summary: String,
    pub(crate) model: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) workspace: Option<PathBuf>,
    pub(crate) tokens: u64,
    pub(crate) steps: Option<u32>,
    pub(crate) elapsed_label: Option<String>,
    pub(crate) peek_lines: Vec<String>,
    pub(crate) meter: Option<BoardMeter>,
    pub(crate) target: BoardItemTarget,
    pub(crate) sort_ts: i64,
}

impl BoardItem {
    fn session_id(&self) -> Option<&str> {
        match &self.target {
            BoardItemTarget::Session { session_id, .. } => Some(session_id),
            _ => None,
        }
    }
}

enum DisplayRow {
    GroupHeader { state: BoardState, count: usize },
    Item { item_index: usize },
}

pub(crate) struct AgentBoardView {
    items: Vec<BoardItem>,
    selected: usize,
    scroll_offset: Cell<usize>,
    detail_scroll: usize,
    list_area: Cell<Rect>,
    row_item_indices: RefCell<Vec<Option<usize>>>,
    filter_active: bool,
    filter_query: String,
    worktree_on_launch: bool,
    pinned: HashSet<String>,
    pin_store_path: Option<PathBuf>,
    status_notice: Option<String>,
    caps: Caps,
    open_sessions: OpenSessions,
    dragging: bool,
    locale: Locale,
}

impl AgentBoardView {
    pub(crate) fn from_app(app: &App) -> Self {
        let mut items = Vec::new();
        let active_session_id = app.current_session_id.as_deref();
        let active_loading = app.is_loading;
        let active_waits = crate::tui::agent_view::current_session_waits(app);

        if let Ok(manager) = SessionManager::default_location()
            && let Ok((sessions, recovery_ids, _)) =
                codewhale_engine::visible_sessions_with_recovery(&manager)
        {
            for metadata in sessions {
                if metadata.archived {
                    continue;
                }
                let is_recovery = recovery_ids.contains(&metadata.id);
                let is_active_loading =
                    active_loading && active_session_id == Some(metadata.id.as_str());
                let waits = active_waits && active_session_id == Some(metadata.id.as_str());
                let mut item = item_from_session(metadata, is_recovery, is_active_loading);
                if waits {
                    item.state = BoardState::NeedsYou;
                }
                items.push(item);
            }
        }

        for agent in &app.subagent_cache {
            items.push(item_from_subagent(agent));
        }

        let ledger_path = fleet_ledger_path(&app.workspace);
        if ledger_path.is_file()
            && let Ok(ledger) = FleetLedger::open(&app.workspace)
            && let Ok(state) = ledger.rebuild_state()
        {
            items.extend(items_from_fleet_ledger(&state, &app.workspace));
        }

        for workflow in &app.workflow_runs {
            items.push(item_from_workflow(workflow));
        }

        let pin_store_path = default_pin_store_path();
        let pinned = pin_store_path.as_deref().map(load_pins).unwrap_or_default();

        let mut caps = app.viewport.ocean_caps.unwrap_or_else(Caps::detect);
        if crate::tui::color_compat::ascii_safe_enabled() {
            caps.ascii = true;
        }

        let mut open_sessions = OpenSessions::load();
        open_sessions.set_current(active_session_id);

        let mut view = Self {
            items,
            selected: 0,
            scroll_offset: Cell::new(0),
            detail_scroll: 0,
            list_area: Cell::new(Rect::default()),
            row_item_indices: RefCell::new(Vec::new()),
            filter_active: false,
            filter_query: String::new(),
            worktree_on_launch: false,
            pinned,
            pin_store_path,
            status_notice: None,
            caps,
            open_sessions,
            dragging: false,
            locale: app.ui_locale,
        };
        view.sort_items();
        view
    }

    #[cfg(test)]
    pub(crate) fn from_items_for_test(
        items: Vec<BoardItem>,
        pin_store_path: Option<PathBuf>,
        ascii: bool,
    ) -> Self {
        let pinned = pin_store_path.as_deref().map(load_pins).unwrap_or_default();
        let mut caps = Caps::detect();
        caps.ascii = ascii;
        let mut view = Self {
            items,
            selected: 0,
            scroll_offset: Cell::new(0),
            detail_scroll: 0,
            list_area: Cell::new(Rect::default()),
            row_item_indices: RefCell::new(Vec::new()),
            filter_active: false,
            filter_query: String::new(),
            worktree_on_launch: false,
            pinned,
            pin_store_path,
            status_notice: None,
            caps,
            open_sessions: OpenSessions::default(),
            dragging: false,
            locale: Locale::En,
        };
        view.sort_items();
        view
    }

    fn sort_items(&mut self) {
        let pinned = &self.pinned;
        let open = |item: &BoardItem| {
            item.session_id()
                .and_then(|id| self.open_sessions.rank(id))
                .unwrap_or(usize::MAX)
        };
        self.items.sort_by(|a, b| {
            a.state
                .cmp(&b.state)
                .then_with(|| pinned.contains(&b.id).cmp(&pinned.contains(&a.id)))
                .then_with(|| open(a).cmp(&open(b)))
                .then_with(|| b.sort_ts.cmp(&a.sort_ts))
                .then_with(|| a.title.cmp(&b.title))
        });
    }

    fn filtered_indices(&self) -> Vec<usize> {
        let needle = self.filter_query.trim().to_ascii_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                if needle.is_empty() {
                    return true;
                }
                item.title.to_ascii_lowercase().contains(&needle)
                    || item.subtitle.to_ascii_lowercase().contains(&needle)
                    || item.detail_summary.to_ascii_lowercase().contains(&needle)
                    || item.state.label().to_ascii_lowercase().contains(&needle)
                    || item
                        .model
                        .as_deref()
                        .is_some_and(|m| m.to_ascii_lowercase().contains(&needle))
                    || item
                        .branch
                        .as_deref()
                        .is_some_and(|b| b.to_ascii_lowercase().contains(&needle))
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    fn clamp_selection(&mut self) {
        let count = self.filtered_indices().len();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    fn selected_item(&self) -> Option<&BoardItem> {
        let indices = self.filtered_indices();
        let idx = *indices.get(self.selected)?;
        self.items.get(idx)
    }

    fn move_selection(&mut self, delta: isize) {
        let count = self.filtered_indices().len();
        if count == 0 {
            self.selected = 0;
            return;
        }
        let next = if delta < 0 {
            self.selected.saturating_sub(delta.unsigned_abs())
        } else {
            (self.selected + delta as usize).min(count - 1)
        };
        if next != self.selected {
            self.selected = next;
            self.detail_scroll = 0;
        }
    }

    fn toggle_worktree(&mut self) {
        self.worktree_on_launch = !self.worktree_on_launch;
        self.status_notice = Some(if self.worktree_on_launch {
            "New-agent launch posture: isolated git worktree ON".to_string()
        } else {
            "New-agent launch posture: isolated git worktree OFF".to_string()
        });
    }

    fn toggle_pin(&mut self) {
        let Some(selected_id) = self.selected_item().map(|item| item.id.clone()) else {
            return;
        };
        let pinned_now = if self.pinned.remove(&selected_id) {
            false
        } else {
            self.pinned.insert(selected_id.clone());
            if let Some(session_id) = selected_id.strip_prefix("session:") {
                self.open_sessions.open(session_id);
            }
            true
        };
        if let Some(path) = self.pin_store_path.as_deref() {
            save_pins(path, &self.pinned);
        }
        self.sort_keeping(&selected_id);
        self.status_notice = Some(if pinned_now {
            "Pinned entry to top of its state group.".to_string()
        } else {
            "Unpinned entry.".to_string()
        });
    }

    fn sort_keeping(&mut self, id: &str) {
        self.sort_items();
        if let Some(position) = self
            .filtered_indices()
            .iter()
            .position(|&index| self.items[index].id == id)
        {
            self.selected = position;
        } else {
            self.clamp_selection();
        }
    }

    fn selected_session_id(&self) -> Option<String> {
        self.selected_item()
            .and_then(BoardItem::session_id)
            .map(str::to_string)
    }

    fn notice(&mut self, id: MessageId) {
        self.status_notice = Some(tr(self.locale, id).into_owned());
    }

    fn toggle_open(&mut self) {
        let Some(id) = self.selected_session_id() else {
            self.notice(MessageId::SessionsMoveOpenOnly);
            return;
        };
        if self.open_sessions.is_open(&id) {
            self.open_sessions.close(&id);
            self.status_notice =
                Some(tr(self.locale, MessageId::SessionsClosedNotice).replace("{key}", "u"));
        } else {
            self.open_sessions.open(&id);
            self.notice(MessageId::SessionsKeptOpen);
        }
        self.sort_keeping(&board_id(&id));
    }

    fn reopen_last(&mut self) {
        let known: HashSet<&str> = self
            .items
            .iter()
            .filter_map(BoardItem::session_id)
            .collect();
        let Some(id) = self.open_sessions.reopen_last(|id| known.contains(id)) else {
            self.notice(MessageId::SessionsNothingToReopen);
            return;
        };
        self.filter_query.clear();
        self.sort_keeping(&board_id(&id));
        self.notice(MessageId::SessionsKeptOpen);
    }

    fn move_open(&mut self, down: bool) -> bool {
        let indices = self.filtered_indices();
        let neighbor = if down {
            self.selected.checked_add(1)
        } else {
            self.selected.checked_sub(1)
        };
        let Some(id) = self
            .selected_session_id()
            .filter(|id| self.open_sessions.is_open(id))
        else {
            self.notice(MessageId::SessionsMoveOpenOnly);
            return false;
        };
        let Some((item, other)) = self.selected_item().zip(
            neighbor
                .and_then(|at| indices.get(at))
                .map(|&at| &self.items[at]),
        ) else {
            return false;
        };
        let Some(other_id) = other
            .session_id()
            .filter(|id| self.open_sessions.is_open(id))
            .filter(|_| {
                item.state == other.state
                    && self.pinned.contains(&item.id) == self.pinned.contains(&other.id)
            })
            .map(str::to_string)
        else {
            return false;
        };
        let moved = self.open_sessions.swap(&id, &other_id);
        self.sort_keeping(&board_id(&id));
        moved
    }

    fn session_cue(&self, item: &BoardItem) -> String {
        let Some(id) = item.session_id() else {
            return String::new();
        };
        let word = if self.open_sessions.is_unread(id, item.sort_ts) {
            MessageId::AgentViewGroupUnread
        } else if self.open_sessions.is_open(id) {
            MessageId::SessionsOpenCompact
        } else {
            return String::new();
        };
        format!("{}: ", tr(self.locale, word))
    }

    fn item_at(&self, mouse: &MouseEvent) -> Option<usize> {
        let list = self.list_area.get();
        if !list.contains((mouse.column, mouse.row).into()) {
            return None;
        }
        let row = usize::from(mouse.row.saturating_sub(list.y));
        self.row_item_indices.borrow().get(row).copied().flatten()
    }

    fn launch_new_agent_action(&self) -> ViewAction {
        let text = if self.worktree_on_launch {
            "/agent --worktree ".to_string()
        } else {
            "/agent ".to_string()
        };
        ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
            action: CommandPaletteAction::InsertText { text },
        })
    }

    fn activate_selected(&self) -> ViewAction {
        let Some(item) = self.selected_item() else {
            return ViewAction::None;
        };
        match &item.target {
            BoardItemTarget::Session {
                session_id,
                workspace,
            } => ViewAction::EmitAndClose(ViewEvent::SessionSelected {
                session_id: session_id.clone(),
                workspace: workspace.clone(),
            }),
            BoardItemTarget::SubAgent { agent_id } => {
                ViewAction::EmitAndClose(ViewEvent::OpenAgentTranscript {
                    agent_id: agent_id.clone(),
                })
            }
            BoardItemTarget::FleetRun { run_id } => {
                ViewAction::EmitAndClose(ViewEvent::OpenTextPager {
                    title: format!("Fleet run {run_id}"),
                    content: self.item_detail_text(item),
                })
            }
            BoardItemTarget::Workflow => {
                ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
                    action: CommandPaletteAction::ExecuteCommand {
                        command: "/workflows".to_string(),
                    },
                })
            }
        }
    }

    fn item_detail_text(&self, item: &BoardItem) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# {}", item.title);
        let _ = writeln!(out, "State: {}", item.state.label());
        if let Some(model) = item.model.as_deref() {
            let _ = writeln!(out, "Model: {model}");
        }
        if let Some(branch) = item.branch.as_deref() {
            let _ = writeln!(out, "Branch: {branch}");
        }
        if let Some(ws) = item.workspace.as_deref() {
            let _ = writeln!(out, "Workspace: {}", ws.display());
        }
        if item.tokens > 0 {
            let _ = writeln!(out, "Tokens: {}", format_tokens(item.tokens));
        }
        if !item.detail_summary.is_empty() {
            let _ = writeln!(out, "\n{}", item.detail_summary);
        }
        for line in &item.peek_lines {
            let _ = writeln!(out, "{line}");
        }
        out
    }

    pub(crate) fn catch_up_markdown(&self) -> String {
        let indices = self.filtered_indices();
        let mut out = String::new();
        let _ = writeln!(out, "# Agent Board Catch-Up");
        let _ = writeln!(
            out,
            "\nTotal: {} | Worktree on launch: {}",
            indices.len(),
            if self.worktree_on_launch { "on" } else { "off" }
        );
        if !self.filter_query.trim().is_empty() {
            let _ = writeln!(out, "Filter: `{}`", self.filter_query.trim());
        }
        for state in BoardState::ALL {
            let group: Vec<&BoardItem> = indices
                .iter()
                .map(|&idx| &self.items[idx])
                .filter(|item| item.state == state)
                .collect();
            if group.is_empty() {
                continue;
            }
            let _ = writeln!(out, "\n## {} ({})", state.label(), group.len());
            for item in group {
                let pin_tag = if self.pinned.contains(&item.id) {
                    " [pinned]"
                } else {
                    ""
                };
                let mut meta = Vec::new();
                if let Some(model) = item.model.as_deref().filter(|m| !m.is_empty()) {
                    meta.push(model.to_string());
                }
                if let Some(branch) = item.branch.as_deref().filter(|b| !b.is_empty()) {
                    meta.push(format!("branch:{branch}"));
                }
                if item.tokens > 0 {
                    meta.push(format!("{} tok", format_tokens(item.tokens)));
                }
                let meta_str = if meta.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", meta.join(", "))
                };
                let _ = writeln!(
                    out,
                    "- **{}**{}{}: {}",
                    item.title, pin_tag, meta_str, item.detail_summary
                );
            }
        }
        out
    }

    fn effective_theme(&self) -> Theme {
        let mut caps = self.caps;
        if crate::tui::color_compat::ascii_safe_enabled() {
            caps.ascii = true;
        }
        Theme::new(caps)
    }

    fn build_display_rows(&self, filtered: &[usize]) -> Vec<DisplayRow> {
        let mut rows = Vec::new();
        for state in BoardState::ALL {
            let group_items: Vec<usize> = filtered
                .iter()
                .enumerate()
                .filter(|(_, item_idx)| self.items[**item_idx].state == state)
                .map(|(filtered_pos, _)| filtered_pos)
                .collect();
            if group_items.is_empty() {
                continue;
            }
            rows.push(DisplayRow::GroupHeader {
                state,
                count: group_items.len(),
            });
            for filtered_pos in group_items {
                rows.push(DisplayRow::Item {
                    item_index: filtered_pos,
                });
            }
        }
        rows
    }

    fn render_list_pane(&self, area: Rect, buf: &mut Buffer, filtered: &[usize], theme: &Theme) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let mut y = area.y;
        let show_filter = self.filter_active || !self.filter_query.is_empty();
        if show_filter && y < area.bottom() {
            let cursor = if self.filter_active { "_" } else { "" };
            let filter_text = format!("/{}{}", self.filter_query, cursor);
            let style = if self.filter_active {
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(palette::TEXT_MUTED)
            };
            Paragraph::new(Line::from(Span::styled(
                truncate_line_to_width(&filter_text, usize::from(area.width)),
                style,
            )))
            .render(Rect::new(area.x, y, area.width, 1), buf);
            y = y.saturating_add(1);
        }

        let list_rect = Rect {
            x: area.x,
            y,
            width: area.width,
            height: area.bottom().saturating_sub(y),
        };
        self.list_area.set(list_rect);

        if list_rect.height == 0 {
            return;
        }

        if filtered.is_empty() {
            self.row_item_indices.borrow_mut().clear();
            let empty_msg = if self.filter_query.trim().is_empty() {
                "No sessions, sub-agents, fleet runs, or workflows yet. Press n to launch."
            } else {
                "No entries match the current filter."
            };
            Paragraph::new(Line::from(Span::styled(
                truncate_line_to_width(empty_msg, usize::from(list_rect.width)),
                Style::default().fg(palette::TEXT_MUTED),
            )))
            .render(list_rect, buf);
            return;
        }

        let rows = self.build_display_rows(filtered);
        let selected_row_pos = rows
            .iter()
            .position(|row| matches!(row, DisplayRow::Item { item_index } if *item_index == self.selected))
            .unwrap_or(0);

        let visible_rows = usize::from(list_rect.height).max(1);
        let mut offset = self.scroll_offset.get();
        if selected_row_pos < offset {
            offset = if visible_rows > 1 {
                selected_row_pos.saturating_sub(1)
            } else {
                selected_row_pos
            };
        }
        if selected_row_pos >= offset.saturating_add(visible_rows) {
            offset = selected_row_pos
                .saturating_add(1)
                .saturating_sub(visible_rows);
        }
        let max_offset = rows.len().saturating_sub(visible_rows);
        offset = offset.min(max_offset);
        self.scroll_offset.set(offset);

        let content_rect =
            render_panel_scroll_rail(list_rect, buf, rows.len(), offset, visible_rows, true);

        let ascii = theme.ascii();
        let mut row_map = self.row_item_indices.borrow_mut();
        row_map.clear();

        for (slot, row) in rows.iter().skip(offset).take(visible_rows).enumerate() {
            let row_y = content_rect.y.saturating_add(slot as u16);
            let row_rect = Rect::new(content_rect.x, row_y, content_rect.width, 1);
            match *row {
                DisplayRow::GroupHeader { state, count } => {
                    row_map.push(None);
                    let mark = StatusMark::new(state.ratatui_state())
                        .word(format!("{} ({})", state.label(), count))
                        .tinted();
                    mark.paint(row_rect, buf, theme);
                }
                DisplayRow::Item { item_index } => {
                    row_map.push(Some(item_index));
                    let item = &self.items[filtered[item_index]];
                    let is_selected = item_index == self.selected;
                    let is_pinned = self.pinned.contains(&item.id);
                    let prefix = if is_selected {
                        if ascii { "> " } else { "▸ " }
                    } else {
                        "  "
                    };
                    let pin_mark = if is_pinned {
                        if ascii { "* " } else { "★ " }
                    } else {
                        ""
                    };
                    let glyph = StatusMark::new(item.state.ratatui_state()).glyph(theme);
                    let meta = if !item.subtitle.is_empty() {
                        format!("  {}", item.subtitle)
                    } else {
                        String::new()
                    };
                    let cue = self.session_cue(item);
                    let max_title = usize::from(content_rect.width).saturating_sub(
                        prefix.len()
                            + pin_mark.len()
                            + text_display_width(&cue)
                            + 3
                            + meta.len().min(20),
                    );
                    let title = semantic_truncate(&item.title, max_title.max(8));
                    let line_text = format!("{prefix}{pin_mark}{glyph} {cue}{title}{meta}");
                    let fitted =
                        truncate_line_to_width(&line_text, usize::from(content_rect.width));
                    let style = if is_selected {
                        Style::default()
                            .fg(palette::TEXT_PRIMARY)
                            .bg(palette::SURFACE_ELEVATED)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(palette::TEXT_PRIMARY)
                    };
                    Paragraph::new(Line::from(Span::styled(fitted, style))).render(row_rect, buf);
                }
            }
        }
    }

    fn render_peek_pane(&self, area: Rect, buf: &mut Buffer, filtered: &[usize], theme: &Theme) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let mut y = area.y;

        if !self.items.is_empty() && y < area.bottom() {
            let mut state_segments: Vec<MeterSegment<'static>> = Vec::new();
            for state in BoardState::ALL {
                let count = self.items.iter().filter(|i| i.state == state).count();
                if count > 0 {
                    state_segments.push(MeterSegment::new(
                        state.label(),
                        count as f64,
                        state.meter_role(),
                    ));
                }
            }
            let summary = format!("{} total", self.items.len());
            let board_meter = SegmentedMeter::new(&state_segments, self.items.len() as f64)
                .label("Board")
                .summary(summary);
            board_meter.paint(Rect::new(area.x, y, area.width, 1), buf, theme);
            y = y.saturating_add(2);
        }

        let Some(item) = filtered
            .get(self.selected)
            .and_then(|&idx| self.items.get(idx))
        else {
            if y < area.bottom() {
                Paragraph::new(Line::from(Span::styled(
                    "Select an entry to preview details.",
                    Style::default().fg(palette::TEXT_MUTED),
                )))
                .render(Rect::new(area.x, y, area.width, 1), buf);
            }
            return;
        };

        if y < area.bottom() {
            let title_line = truncate_line_to_width(&item.title, usize::from(area.width));
            Paragraph::new(Line::from(Span::styled(
                title_line,
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            )))
            .render(Rect::new(area.x, y, area.width, 1), buf);
            y = y.saturating_add(1);
        }

        if y < area.bottom() {
            let mut mark = StatusMark::new(item.state.ratatui_state()).word(item.state.label());
            if let Some(elapsed) = item.elapsed_label.as_deref() {
                mark = mark.detail(elapsed.to_string());
            } else if !item.subtitle.is_empty() {
                mark = mark.detail(item.subtitle.clone());
            }
            mark.paint(Rect::new(area.x, y, area.width, 1), buf, theme);
            y = y.saturating_add(1);
        }

        if let Some(meter_spec) = item.meter.as_ref()
            && y < area.bottom()
        {
            let segments: Vec<MeterSegment<'_>> = meter_spec
                .segments
                .iter()
                .map(|(label, value, role)| MeterSegment::new(label.as_str(), *value, *role))
                .collect();
            let meter = SegmentedMeter::new(&segments, meter_spec.total)
                .label(meter_spec.label.as_str())
                .summary(meter_spec.summary.as_str());
            meter.paint(Rect::new(area.x, y, area.width, 1), buf, theme);
            y = y.saturating_add(1);
        }

        if y < area.bottom() {
            y = y.saturating_add(1);
        }

        let body_rect = Rect {
            x: area.x,
            y,
            width: area.width,
            height: area.bottom().saturating_sub(y),
        };
        if body_rect.height == 0 {
            return;
        }

        let mut lines: Vec<Line<'static>> = Vec::new();
        if self.pinned.contains(&item.id) {
            lines.push(Line::from(Span::styled(
                "Pinned",
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD),
            )));
        }
        if let Some(model) = item.model.as_deref().filter(|m| !m.is_empty()) {
            lines.push(detail_kv("Model", model));
        }
        if let Some(branch) = item.branch.as_deref().filter(|b| !b.is_empty()) {
            lines.push(detail_kv("Branch", branch));
        }
        if let Some(ws) = item.workspace.as_deref() {
            lines.push(detail_kv("Workspace", &ws.display().to_string()));
        }
        if item.tokens > 0 {
            lines.push(detail_kv("Tokens", &format_tokens(item.tokens)));
        }
        if let Some(steps) = item.steps {
            lines.push(detail_kv("Steps", &steps.to_string()));
        }
        if !item.detail_summary.is_empty() {
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled(
                item.detail_summary.clone(),
                Style::default().fg(palette::TEXT_PRIMARY),
            )));
        }
        if !item.peek_lines.is_empty() {
            lines.push(Line::raw(""));
            for peek in &item.peek_lines {
                lines.push(Line::from(Span::styled(
                    peek.clone(),
                    Style::default().fg(palette::TEXT_MUTED),
                )));
            }
        }

        render_wrapped_detail(lines, body_rect, buf, self.detail_scroll);
    }
}

fn detail_kv(key: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{key}: "), Style::default().fg(palette::TEXT_MUTED)),
        Span::styled(
            value.to_string(),
            Style::default().fg(palette::TEXT_PRIMARY),
        ),
    ])
}

impl ModalView for AgentBoardView {
    fn kind(&self) -> ModalKind {
        ModalKind::AgentBoard
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        let sanitized: String = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let trimmed = sanitized.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.filter_active = true;
        self.filter_query.push_str(trimmed);
        self.clamp_selection();
        true
    }

    fn update_subagents(&mut self, agents: &[SubAgentResult]) -> bool {
        self.items
            .retain(|item| !matches!(item.target, BoardItemTarget::SubAgent { .. }));
        for agent in agents {
            self.items.push(item_from_subagent(agent));
        }
        self.sort_items();
        self.clamp_selection();
        true
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key_shortcuts::is_agent_board_shortcut(&key) {
            return ViewAction::Close;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('w' | 'W'))
        {
            self.toggle_worktree();
            return ViewAction::Redraw;
        }

        if self.filter_active {
            match key.code {
                KeyCode::Esc => {
                    self.filter_active = false;
                    if !self.filter_query.is_empty() {
                        self.filter_query.clear();
                        self.clamp_selection();
                    }
                    return ViewAction::Redraw;
                }
                KeyCode::Enter => {
                    self.filter_active = false;
                    return ViewAction::Redraw;
                }
                KeyCode::Backspace => {
                    self.filter_query.pop();
                    self.clamp_selection();
                    return ViewAction::Redraw;
                }
                KeyCode::Up => {
                    self.move_selection(-1);
                    return ViewAction::Redraw;
                }
                KeyCode::Down => {
                    self.move_selection(1);
                    return ViewAction::Redraw;
                }
                KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.filter_query.push(ch);
                    self.clamp_selection();
                    return ViewAction::Redraw;
                }
                _ => return ViewAction::None,
            }
        }

        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => ViewAction::Close,
            KeyCode::Up if shift => {
                self.move_open(false);
                ViewAction::Redraw
            }
            KeyCode::Down if shift => {
                self.move_open(true);
                ViewAction::Redraw
            }
            KeyCode::Char('[') => {
                self.move_open(false);
                ViewAction::Redraw
            }
            KeyCode::Char(']') => {
                self.move_open(true);
                ViewAction::Redraw
            }
            KeyCode::Char('o') => {
                self.toggle_open();
                ViewAction::Redraw
            }
            KeyCode::Char('u') => {
                self.reopen_last();
                ViewAction::Redraw
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_selection(1);
                ViewAction::Redraw
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_selection(-1);
                ViewAction::Redraw
            }
            KeyCode::PageDown => {
                self.move_selection(10);
                ViewAction::Redraw
            }
            KeyCode::PageUp => {
                self.move_selection(-10);
                ViewAction::Redraw
            }
            KeyCode::Home => {
                self.selected = 0;
                self.detail_scroll = 0;
                ViewAction::Redraw
            }
            KeyCode::End => {
                let count = self.filtered_indices().len();
                self.selected = count.saturating_sub(1);
                self.detail_scroll = 0;
                ViewAction::Redraw
            }
            KeyCode::Enter => self.activate_selected(),
            KeyCode::Char('w' | 'W') => {
                self.toggle_worktree();
                ViewAction::Redraw
            }
            KeyCode::Char('n') => self.launch_new_agent_action(),
            KeyCode::Char('p') => {
                self.toggle_pin();
                ViewAction::Redraw
            }
            KeyCode::Char('/') => {
                self.filter_active = true;
                ViewAction::Redraw
            }
            KeyCode::Char('c') => {
                let digest = self.catch_up_markdown();
                self.status_notice = Some("Copied Markdown catch-up digest.".to_string());
                ViewAction::Emit(ViewEvent::CopyToClipboard {
                    text: digest,
                    label: "Agent board catch-up".to_string(),
                })
            }
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.move_selection(-1);
                ViewAction::Redraw
            }
            MouseEventKind::ScrollDown => {
                self.move_selection(1);
                ViewAction::Redraw
            }
            MouseEventKind::Down(button) => {
                let Some(index) = self.item_at(&mouse) else {
                    self.dragging = false;
                    return ViewAction::None;
                };
                let was_selected = self.selected == index;
                self.selected = index;
                if !was_selected {
                    self.detail_scroll = 0;
                }
                match button {
                    MouseButton::Left => self.dragging = true,
                    MouseButton::Middle => self.toggle_open(),
                    MouseButton::Right => self.toggle_pin(),
                }
                ViewAction::Redraw
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging => {
                if let Some(target) = self.item_at(&mouse) {
                    for _ in 0..target.abs_diff(self.selected) {
                        if !self.move_open(target > self.selected) {
                            break;
                        }
                    }
                }
                ViewAction::Redraw
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.dragging = false;
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        if area.width < 12 || area.height < 6 {
            return;
        }
        let worktree_pill = if self.worktree_on_launch {
            "worktree: on"
        } else {
            "worktree: off"
        };
        let pill_style = if self.worktree_on_launch {
            Style::default()
                .fg(palette::STATUS_SUCCESS)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette::TEXT_MUTED)
        };
        let mut frame = SurfaceFrame::new("Agent Board").right_pill(worktree_pill, pill_style);
        if let Some(notice) = self.status_notice.as_deref() {
            frame = frame.bottom_right(notice, Style::default().fg(palette::WHALE_ACTION));
        }
        let (inner, _) = render_surface_frame(area, buf, frame);
        let body_fits_session_hints = inner.height >= 12;
        let hints: Vec<ActionHint> = if self.filter_active {
            vec![
                ActionHint::new("↑/↓", "select"),
                ActionHint::new("Enter", "done"),
                ActionHint::new("Backspace", "delete"),
                ActionHint::new("Esc", "clear filter"),
            ]
        } else {
            let mut hints = vec![
                ActionHint::new("↑/↓ j/k", "select"),
                ActionHint::new("Enter", "open"),
                ActionHint::new("n", "new agent"),
                ActionHint::new("w", worktree_pill),
                ActionHint::new("p", "pin"),
                ActionHint::new("/", "filter"),
                ActionHint::new("c", "copy catch-up"),
            ];
            if let Some(id) = self.selected_session_id()
                && self.open_sessions.is_active()
            {
                let open = self.open_sessions.is_open(&id);
                let hint = |key: &'static str, id| ActionHint::new(key, tr(self.locale, id));
                hints.push(hint(
                    "o",
                    if open {
                        MessageId::SessionsActionClose
                    } else {
                        MessageId::SessionsActionKeepOpen
                    },
                ));
                if open && body_fits_session_hints {
                    hints.push(hint("Shift+↑/↓", MessageId::SessionsActionMove));
                    hints.push(hint("u", MessageId::SessionsActionReopen));
                }
            }
            hints.push(ActionHint::new("Esc", "close board"));
            hints
        };
        let body = render_modal_footer(inner, buf, &hints);
        let layout = ListDetailLayout::split(body, 36);
        let filtered = self.filtered_indices();
        let theme = self.effective_theme();

        self.render_list_pane(layout.list, buf, &filtered, &theme);
        if !layout.stacked && layout.detail.x > layout.list.right() {
            let divider_area = Rect {
                x: layout.list.right(),
                y: body.y,
                width: 1,
                height: body.height,
            };
            render_vertical_divider(divider_area, buf, palette::BORDER_COLOR);
        }
        self.render_peek_pane(layout.detail, buf, &filtered, &theme);
    }
}

pub(crate) fn open_from_app(app: &mut App) {
    if app.view_stack.top_kind() != Some(ModalKind::AgentBoard) {
        app.view_stack.push(AgentBoardView::from_app(app));
    }
}

pub(crate) fn item_from_session(
    metadata: SessionMetadata,
    is_recovery: bool,
    is_active_loading: bool,
) -> BoardItem {
    let state = if is_recovery {
        BoardState::NeedsYou
    } else if is_active_loading {
        BoardState::Working
    } else {
        BoardState::Idle
    };
    let title = if metadata.title.trim().is_empty() {
        format!("Session {}", short_id(&metadata.id))
    } else {
        metadata.title.clone()
    };
    let detail_summary = if is_recovery {
        format!(
            "Interrupted session ready for recovery ({} messages).",
            metadata.message_count
        )
    } else {
        format!(
            "Local session with {} messages ({}).",
            metadata.message_count, metadata.model
        )
    };
    let subtitle = format!("{} msgs", metadata.message_count);
    let meter = if metadata.total_tokens > 0 {
        let cap = 262_144_f64.max(metadata.total_tokens as f64);
        Some(BoardMeter {
            label: "Usage".to_string(),
            segments: vec![(
                "tokens".to_string(),
                metadata.total_tokens as f64,
                state.meter_role(),
            )],
            total: cap,
            summary: format!("{} tok", format_tokens(metadata.total_tokens)),
        })
    } else {
        None
    };
    let mut peek_lines = vec![format!(
        "Updated: {}",
        metadata.updated_at.format("%Y-%m-%d %H:%M UTC")
    )];
    if metadata.cumulative_turn_secs > 0 {
        peek_lines.push(format!(
            "Worked: {}",
            format_duration_secs(metadata.cumulative_turn_secs)
        ));
    }
    BoardItem {
        id: board_id(&metadata.id),
        state,
        title,
        subtitle,
        detail_summary,
        model: (!metadata.model.is_empty()).then_some(metadata.model),
        branch: None,
        workspace: Some(metadata.workspace.clone()),
        tokens: metadata.total_tokens,
        steps: None,
        elapsed_label: (metadata.cumulative_turn_secs > 0)
            .then(|| format_duration_secs(metadata.cumulative_turn_secs)),
        peek_lines,
        meter,
        target: BoardItemTarget::Session {
            session_id: metadata.id,
            workspace: metadata.workspace,
        },
        sort_ts: metadata.updated_at.timestamp(),
    }
}

pub(crate) fn item_from_subagent(agent: &SubAgentResult) -> BoardItem {
    let state =
        if agent.needs_input.is_some() || matches!(agent.status, SubAgentStatus::Interrupted(_)) {
            BoardState::NeedsYou
        } else {
            match &agent.status {
                SubAgentStatus::Running => BoardState::Working,
                SubAgentStatus::Completed => BoardState::Completed,
                SubAgentStatus::Failed(_)
                | SubAgentStatus::BudgetExhausted
                | SubAgentStatus::Cancelled => BoardState::Failed,
                SubAgentStatus::Interrupted(_) => BoardState::NeedsYou,
            }
        };
    let title = agent
        .nickname
        .as_deref()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or(agent.name.as_str())
        .to_string();
    let tokens = agent
        .usage
        .as_ref()
        .map(|u| {
            u.input_tokens
                .unwrap_or(0)
                .saturating_add(u.output_tokens.unwrap_or(0))
        })
        .unwrap_or(0);
    let detail_summary = if let Some(needs) = agent.needs_input.as_ref() {
        format!("Waiting for input: {}", needs.question)
    } else if let SubAgentStatus::Failed(err) = &agent.status {
        format!("Failed: {err}")
    } else if let SubAgentStatus::Interrupted(reason) = &agent.status {
        format!("Interrupted: {reason}")
    } else if let Some(result) = agent.result.as_deref().filter(|r| !r.trim().is_empty()) {
        semantic_truncate(result.lines().next().unwrap_or(result), 160)
    } else {
        format!("{} steps taken", agent.steps_taken)
    };
    let mut peek_lines = Vec::new();
    if let Some(res) = agent.result.as_deref().filter(|r| !r.trim().is_empty()) {
        for line in res.lines().take(6) {
            peek_lines.push(line.to_string());
        }
    }
    let meter = if agent.steps_taken > 0 {
        let total = (agent.steps_taken as f64).max(10.0);
        Some(BoardMeter {
            label: "Steps".to_string(),
            segments: vec![(
                "steps".to_string(),
                agent.steps_taken as f64,
                state.meter_role(),
            )],
            total,
            summary: format!("{} steps", agent.steps_taken),
        })
    } else {
        None
    };
    let elapsed_secs = agent.duration_ms / 1000;
    BoardItem {
        id: format!("subagent:{}", agent.agent_id),
        state,
        title,
        subtitle: format!("{} steps", agent.steps_taken),
        detail_summary,
        model: (!agent.model.is_empty()).then(|| agent.model.clone()),
        branch: agent.git_branch.clone(),
        workspace: agent.workspace.clone(),
        tokens,
        steps: Some(agent.steps_taken),
        elapsed_label: (elapsed_secs > 0).then(|| format_duration_secs(elapsed_secs)),
        peek_lines,
        meter,
        target: BoardItemTarget::SubAgent {
            agent_id: agent.agent_id.clone(),
        },
        sort_ts: i64::MAX - 1,
    }
}

pub(crate) fn items_from_fleet_ledger(
    state: &FleetLedgerState,
    workspace: &Path,
) -> Vec<BoardItem> {
    let mut out = Vec::new();
    for (run_id, run) in &state.runs {
        let effective_status = state
            .run_status_overrides
            .get(run_id)
            .cloned()
            .unwrap_or_else(|| run.status.clone());
        let has_escalation = state
            .escalated_events
            .keys()
            .any(|key| key.contains(run_id.as_str()));
        let board_state = if effective_status == FleetRunStatus::Paused || has_escalation {
            BoardState::NeedsYou
        } else {
            match effective_status {
                FleetRunStatus::Pending | FleetRunStatus::Queued | FleetRunStatus::Running => {
                    BoardState::Working
                }
                FleetRunStatus::Completed => BoardState::Completed,
                FleetRunStatus::Failed | FleetRunStatus::Cancelled => BoardState::Failed,
                FleetRunStatus::Paused => BoardState::NeedsYou,
            }
        };

        let mut completed = 0usize;
        let mut active = 0usize;
        let mut failed = 0usize;
        let mut queued = 0usize;
        for task in state.tasks.values() {
            if task.entry.run_id.0 != *run_id {
                continue;
            }
            match task.status {
                FleetTaskLedgerStatus::Completed => completed += 1,
                FleetTaskLedgerStatus::Leased => active += 1,
                FleetTaskLedgerStatus::Failed | FleetTaskLedgerStatus::Cancelled => failed += 1,
                FleetTaskLedgerStatus::Enqueued => queued += 1,
            }
        }
        let total_tasks = completed + active + failed + queued;
        let usage = state.run_usage(&run.id);
        let title = if run.name.trim().is_empty() {
            format!("Run {}", short_id(run_id))
        } else {
            run.name.clone()
        };
        let subtitle = if total_tasks > 0 {
            format!("{completed}/{total_tasks} tasks")
        } else {
            format!("{effective_status:?}")
        };
        let detail_summary =
            format!("{completed} done, {active} active, {queued} queued, {failed} failed");
        let mut segments = Vec::new();
        if completed > 0 {
            segments.push(("done".to_string(), completed as f64, Role::Live));
        }
        if active > 0 {
            segments.push(("active".to_string(), active as f64, Role::Accent));
        }
        if failed > 0 {
            segments.push(("failed".to_string(), failed as f64, Role::Danger));
        }
        if queued > 0 {
            segments.push(("queued".to_string(), queued as f64, Role::Muted));
        }
        let meter = (total_tasks > 0).then(|| BoardMeter {
            label: "Tasks".to_string(),
            segments,
            total: total_tasks as f64,
            summary: format!("{completed}/{total_tasks}"),
        });
        let mut peek_lines = Vec::new();
        if !run.roles.is_empty() {
            peek_lines.push(format!("Roles: {}", run.roles.join(", ")));
        }
        if let Some((used, ceiling)) = state.run_ceiling_breached(&run.id) {
            peek_lines.push(format!(
                "Usage ceiling reached: {} / {} tok",
                format_tokens(used),
                format_tokens(ceiling)
            ));
        }

        out.push(BoardItem {
            id: format!("fleet:{run_id}"),
            state: board_state,
            title,
            subtitle,
            detail_summary,
            model: None,
            branch: None,
            workspace: Some(workspace.to_path_buf()),
            tokens: usage.total_tokens(),
            steps: None,
            elapsed_label: None,
            peek_lines,
            meter,
            target: BoardItemTarget::FleetRun {
                run_id: run_id.clone(),
            },
            sort_ts: i64::MAX - 2,
        });
    }
    out
}

pub(crate) fn item_from_workflow(workflow: &WorkflowPanel) -> BoardItem {
    let has_waiting_gate = workflow
        .gates
        .iter()
        .any(|g| g.blocked_reason.is_some() || g.state.eq_ignore_ascii_case("waiting"));
    let state = if has_waiting_gate || workflow.lifecycle == WorkflowPanelLifecycle::Degraded {
        BoardState::NeedsYou
    } else {
        match workflow.lifecycle {
            WorkflowPanelLifecycle::Pending | WorkflowPanelLifecycle::Running => {
                BoardState::Working
            }
            WorkflowPanelLifecycle::Succeeded => BoardState::Completed,
            WorkflowPanelLifecycle::Failed | WorkflowPanelLifecycle::Cancelled => {
                BoardState::Failed
            }
            WorkflowPanelLifecycle::Degraded => BoardState::NeedsYou,
        }
    };

    let mut done = 0usize;
    let mut running = 0usize;
    let mut failed = 0usize;
    let mut pending = 0usize;
    for phase in &workflow.phases {
        for row in &phase.rows {
            match row.status {
                WorkflowRowStatus::Succeeded => done += 1,
                WorkflowRowStatus::Running | WorkflowRowStatus::Waiting => running += 1,
                WorkflowRowStatus::Failed
                | WorkflowRowStatus::Cancelled
                | WorkflowRowStatus::SchemaFailed => failed += 1,
                WorkflowRowStatus::Pending | WorkflowRowStatus::Unknown => pending += 1,
            }
        }
    }
    let total = done + running + failed + pending;
    let mut segments = Vec::new();
    if done > 0 {
        segments.push(("done".to_string(), done as f64, Role::Live));
    }
    if running > 0 {
        segments.push(("running".to_string(), running as f64, Role::Accent));
    }
    if failed > 0 {
        segments.push(("failed".to_string(), failed as f64, Role::Danger));
    }
    if pending > 0 {
        segments.push(("pending".to_string(), pending as f64, Role::Muted));
    }
    let meter = (total > 0).then(|| BoardMeter {
        label: "Phases".to_string(),
        segments,
        total: total as f64,
        summary: format!("{done}/{total}"),
    });
    let detail_summary = workflow
        .error
        .clone()
        .or_else(|| workflow.result_summary.clone())
        .unwrap_or_else(|| {
            format!(
                "{} phases ({done} done, {running} active, {failed} failed)",
                workflow.phases.len()
            )
        });
    let mut peek_lines = Vec::new();
    for phase in workflow.phases.iter().take(6) {
        peek_lines.push(format!(
            "Phase: {} ({} tasks)",
            phase.title,
            phase.rows.len()
        ));
    }
    let elapsed_secs = workflow
        .completed_at_ms
        .unwrap_or(workflow.started_at_ms)
        .saturating_sub(workflow.started_at_ms)
        / 1000;
    BoardItem {
        id: format!("workflow:{}", workflow.run_id),
        state,
        title: if workflow.label.trim().is_empty() {
            format!("Workflow {}", short_id(&workflow.run_id))
        } else {
            workflow.label.clone()
        },
        subtitle: format!("{done}/{total} tasks"),
        detail_summary,
        model: None,
        branch: None,
        workspace: None,
        tokens: workflow.tokens_so_far().unwrap_or(0),
        steps: None,
        elapsed_label: (elapsed_secs > 0).then(|| format_duration_secs(elapsed_secs)),
        peek_lines,
        meter,
        target: BoardItemTarget::Workflow,
        sort_ts: (workflow.started_at_ms / 1000) as i64,
    }
}

pub(crate) fn default_pin_store_path() -> Option<PathBuf> {
    codewhale_paths::codewhale_home()
        .ok()
        .flatten()
        .map(|home| home.join("agent_board_pins.json"))
}

pub(crate) fn load_pins(path: &Path) -> HashSet<String> {
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return HashSet::new();
        };
        serde_json::from_str::<Vec<String>>(&raw)
            .map(|items| items.into_iter().collect())
            .unwrap_or_default()
    })
    .join()
    .unwrap_or_default()
}

pub(crate) fn save_pins(path: &Path, pins: &HashSet<String>) {
    let path = path.to_path_buf();
    let mut sorted: Vec<String> = pins.iter().cloned().collect();
    sorted.sort();
    let Ok(json) = serde_json::to_string_pretty(&sorted) else {
        return;
    };
    let handle = std::thread::spawn(move || {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, json);
    });
    let _ = handle.join();
}

pub(crate) fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

fn format_duration_secs(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::buffer::Buffer;
    use tempfile::tempdir;

    fn sample_items() -> Vec<BoardItem> {
        vec![
            BoardItem {
                id: "session:sess-1".to_string(),
                state: BoardState::Idle,
                title: "Refactor auth middleware".to_string(),
                subtitle: "12 msgs".to_string(),
                detail_summary: "Local session with 12 messages.".to_string(),
                model: Some("deepseek-v4".to_string()),
                branch: Some("main".to_string()),
                workspace: Some(PathBuf::from("/tmp/repo")),
                tokens: 18_400,
                steps: None,
                elapsed_label: Some("3m 10s".to_string()),
                peek_lines: vec!["Updated: 2026-12-01 01:00 UTC".to_string()],
                meter: Some(BoardMeter {
                    label: "Usage".to_string(),
                    segments: vec![("tokens".to_string(), 18_400.0, Role::Muted)],
                    total: 262_144.0,
                    summary: "18.4k tok".to_string(),
                }),
                target: BoardItemTarget::Session {
                    session_id: "sess-1".to_string(),
                    workspace: PathBuf::from("/tmp/repo"),
                },
                sort_ts: 100,
            },
            BoardItem {
                id: "subagent:ag-1".to_string(),
                state: BoardState::Working,
                title: "audit-worker".to_string(),
                subtitle: "4 steps".to_string(),
                detail_summary: "Scanning parser edge cases.".to_string(),
                model: Some("deepseek-v4".to_string()),
                branch: Some("ci/audit".to_string()),
                workspace: Some(PathBuf::from("/tmp/repo")),
                tokens: 4_200,
                steps: Some(4),
                elapsed_label: Some("42s".to_string()),
                peek_lines: vec!["Checking lexer invariants".to_string()],
                meter: Some(BoardMeter {
                    label: "Steps".to_string(),
                    segments: vec![("steps".to_string(), 4.0, Role::Live)],
                    total: 10.0,
                    summary: "4 steps".to_string(),
                }),
                target: BoardItemTarget::SubAgent {
                    agent_id: "ag-1".to_string(),
                },
                sort_ts: 200,
            },
            BoardItem {
                id: "session:sess-rec".to_string(),
                state: BoardState::NeedsYou,
                title: "Interrupted deploy check".to_string(),
                subtitle: "5 msgs".to_string(),
                detail_summary: "Interrupted session ready for recovery.".to_string(),
                model: Some("deepseek-v4".to_string()),
                branch: None,
                workspace: Some(PathBuf::from("/tmp/repo")),
                tokens: 9_100,
                steps: None,
                elapsed_label: None,
                peek_lines: vec![],
                meter: None,
                target: BoardItemTarget::Session {
                    session_id: "sess-rec".to_string(),
                    workspace: PathBuf::from("/tmp/repo"),
                },
                sort_ts: 150,
            },
            BoardItem {
                id: "fleet:run-9".to_string(),
                state: BoardState::Completed,
                title: "Release verification".to_string(),
                subtitle: "3/3 tasks".to_string(),
                detail_summary: "3 done, 0 active, 0 queued, 0 failed".to_string(),
                model: None,
                branch: None,
                workspace: Some(PathBuf::from("/tmp/repo")),
                tokens: 55_000,
                steps: None,
                elapsed_label: None,
                peek_lines: vec!["Roles: verifier".to_string()],
                meter: Some(BoardMeter {
                    label: "Tasks".to_string(),
                    segments: vec![("done".to_string(), 3.0, Role::Live)],
                    total: 3.0,
                    summary: "3/3".to_string(),
                }),
                target: BoardItemTarget::FleetRun {
                    run_id: "run-9".to_string(),
                },
                sort_ts: 300,
            },
            BoardItem {
                id: "workflow:wf-2".to_string(),
                state: BoardState::Failed,
                title: "Nightly benchmark".to_string(),
                subtitle: "1/2 tasks".to_string(),
                detail_summary: "Benchmark timed out".to_string(),
                model: None,
                branch: None,
                workspace: None,
                tokens: 0,
                steps: None,
                elapsed_label: None,
                peek_lines: vec![],
                meter: None,
                target: BoardItemTarget::Workflow,
                sort_ts: 250,
            },
        ]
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

    #[test]
    fn board_groups_by_live_state_and_renders_with_ascii_fallback() {
        let view = AgentBoardView::from_items_for_test(sample_items(), None, true);
        let area = Rect::new(0, 0, 120, 32);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let rendered = buffer_text(&buf);

        assert!(rendered.contains("Agent Board"), "{rendered}");
        assert!(rendered.contains("Needs you (1)"), "{rendered}");
        assert!(rendered.contains("Working (1)"), "{rendered}");
        assert!(rendered.contains("Completed (1)"), "{rendered}");
        assert!(rendered.contains("Failed (1)"), "{rendered}");
        assert!(rendered.contains("Idle (1)"), "{rendered}");
        assert!(rendered.contains("Board"), "{rendered}");
        assert!(rendered.contains("worktree: off"), "{rendered}");
    }

    #[test]
    fn navigation_and_enter_route_to_session_and_subagent() {
        let mut view = AgentBoardView::from_items_for_test(sample_items(), None, true);
        let first = view.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            first,
            ViewAction::EmitAndClose(ViewEvent::SessionSelected { ref session_id, .. })
                if session_id == "sess-rec"
        ));

        view.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        let second = view.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            second,
            ViewAction::EmitAndClose(ViewEvent::OpenAgentTranscript { ref agent_id })
                if agent_id == "ag-1"
        ));

        view.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert_eq!(view.selected, 0);
    }

    #[test]
    fn worktree_toggle_and_new_agent_launch_respect_posture() {
        let mut view = AgentBoardView::from_items_for_test(sample_items(), None, true);
        let action_off = view.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert!(matches!(
            action_off,
            ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
                action: CommandPaletteAction::InsertText { ref text }
            }) if text == "/agent "
        ));

        view.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE));
        assert!(view.worktree_on_launch);
        let action_on = view.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert!(matches!(
            action_on,
            ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
                action: CommandPaletteAction::InsertText { ref text }
            }) if text == "/agent --worktree "
        ));

        view.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert!(!view.worktree_on_launch);
    }

    #[test]
    fn pin_toggle_persists_to_disk_and_sorts_within_group() {
        let dir = tempdir().expect("tempdir");
        let pin_path = dir.path().join("agent_board_pins.json");
        let mut items = sample_items();
        items.push(BoardItem {
            id: "session:sess-2".to_string(),
            state: BoardState::Idle,
            title: "Older idle session".to_string(),
            subtitle: "2 msgs".to_string(),
            detail_summary: "Older".to_string(),
            model: None,
            branch: None,
            workspace: Some(PathBuf::from("/tmp/repo")),
            tokens: 0,
            steps: None,
            elapsed_label: None,
            peek_lines: vec![],
            meter: None,
            target: BoardItemTarget::Session {
                session_id: "sess-2".to_string(),
                workspace: PathBuf::from("/tmp/repo"),
            },
            sort_ts: 50,
        });

        let mut view =
            AgentBoardView::from_items_for_test(items.clone(), Some(pin_path.clone()), true);
        let last_idx = view.items.len() - 1;
        view.selected = last_idx;
        assert_eq!(view.selected_item().unwrap().id, "session:sess-2");

        view.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
        assert!(view.pinned.contains("session:sess-2"));

        let reloaded = AgentBoardView::from_items_for_test(items, Some(pin_path), true);
        assert!(reloaded.pinned.contains("session:sess-2"));
        let idle_ids: Vec<&str> = reloaded
            .items
            .iter()
            .filter(|i| i.state == BoardState::Idle)
            .map(|i| i.id.as_str())
            .collect();
        assert_eq!(idle_ids, vec!["session:sess-2", "session:sess-1"]);
    }

    #[test]
    fn filter_and_paste_and_copy_catch_up_work() {
        let mut view = AgentBoardView::from_items_for_test(sample_items(), None, true);
        view.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
        assert!(view.filter_active);
        assert!(view.handle_paste("audit\n"));
        assert_eq!(view.filter_query, "audit");
        assert_eq!(view.filtered_indices().len(), 1);
        assert_eq!(view.selected_item().unwrap().title, "audit-worker");

        view.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!view.filter_active);
        let copy_action = view.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        match copy_action {
            ViewAction::Emit(ViewEvent::CopyToClipboard { text, label }) => {
                assert_eq!(label, "Agent board catch-up");
                assert!(text.contains("# Agent Board Catch-Up"), "{text}");
                assert!(text.contains("## Working (1)"), "{text}");
                assert!(text.contains("audit-worker"), "{text}");
            }
            other => panic!("expected CopyToClipboard, got {other:?}"),
        }

        let close_esc = view.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(matches!(close_esc, ViewAction::Close));
        let close_chord =
            view.handle_key(KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL));
        assert!(matches!(close_chord, ViewAction::Close));
    }

    #[test]
    fn one_row_list_viewport_keeps_selected_row_visible() {
        let mut view = AgentBoardView::from_items_for_test(sample_items(), None, true);
        view.selected = 0;
        view.scroll_offset.set(4);

        let filtered = view.filtered_indices();
        let theme = view.effective_theme();
        let list_rect = Rect::new(0, 0, 40, 1);
        let mut buf = Buffer::empty(list_rect);
        view.render_list_pane(list_rect, &mut buf, &filtered, &theme);

        let rendered: String = buf.content().iter().map(|cell| cell.symbol()).collect();
        let selected_title = view.selected_item().unwrap().title.clone();
        assert!(
            rendered.contains(&selected_title),
            "expected selected row `{selected_title}` in 1-row viewport: {rendered}"
        );
        assert_eq!(view.scroll_offset.get(), 1);
    }

    #[test]
    fn filter_mode_footer_shows_filter_hints() {
        let mut view = AgentBoardView::from_items_for_test(sample_items(), None, true);
        view.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
        assert!(view.filter_active);

        let area = Rect::new(0, 0, 100, 24);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let rendered: String = buf.content().iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("clear filter"), "{rendered}");
        assert!(rendered.contains("done"), "{rendered}");
        assert!(!rendered.contains("new agent"), "{rendered}");
    }

    fn idle_session(id: &str, sort_ts: i64) -> BoardItem {
        let mut item = sample_items().remove(0);
        item.id = board_id(id);
        item.title = format!("Work {id}");
        item.sort_ts = sort_ts;
        item.target = BoardItemTarget::Session {
            session_id: id.to_string(),
            workspace: PathBuf::from("/tmp/repo"),
        };
        item
    }

    fn board_order(view: &AgentBoardView) -> Vec<&str> {
        view.items
            .iter()
            .filter_map(BoardItem::session_id)
            .collect()
    }

    #[test]
    fn open_sessions_lead_their_group_and_close_reopen_move_by_key_and_mouse() {
        let home = tempdir().expect("home");
        let items = vec![
            idle_session("a", 1),
            idle_session("b", 2),
            idle_session("c", 3),
        ];
        let mut view =
            AgentBoardView::from_items_for_test(items, Some(home.path().join("pins.json")), true);
        view.open_sessions = OpenSessions::at(
            Some(home.path().join("open.json")),
            crate::tui::agent_view::model::AgentViewMarks::default(),
        );
        view.open_sessions.open("a");
        view.open_sessions.open("b");
        view.sort_items();
        assert_eq!(board_order(&view), ["a", "b", "c"]);

        view.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
        assert_eq!(board_order(&view), ["b", "a", "c"]);
        assert_eq!(view.selected_session_id().as_deref(), Some("a"));

        let action = view.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));
        assert!(matches!(action, ViewAction::Redraw));
        assert_eq!(board_order(&view), ["b", "c", "a"]);
        assert_eq!(view.selected_session_id().as_deref(), Some("a"));
        view.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE));
        assert_eq!(board_order(&view), ["b", "a", "c"]);

        let area = Rect::new(0, 0, 100, 24);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        assert!(buffer_text(&buf).contains("Open: Work b"));
        let list = view.list_area.get();
        let mouse = |kind, row| MouseEvent {
            kind,
            column: list.x,
            row: list.y + row,
            modifiers: KeyModifiers::NONE,
        };
        view.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 1));
        view.handle_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 2));
        assert_eq!(board_order(&view), ["a", "b", "c"]);
        view.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Middle), 1));
        assert_eq!(board_order(&view), ["b", "c", "a"]);
    }
}
