pub(crate) mod conversation;
pub(crate) mod model;
mod render;
#[cfg(test)]
mod tests;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use codewhale_engine::fleet::ledger::{FleetLedger, fleet_ledger_path};
use codewhale_engine::session_manager::{SessionManager, SessionMutator};
use codewhale_engine::tools::subagent::{SubAgentResult, SubAgentStatus};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_ratatui::Caps;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{buffer::Buffer, layout::Rect};

use crate::tui::agent_board::{
    BoardItemTarget, BoardState, default_pin_store_path, item_from_session, item_from_subagent,
    item_from_workflow, items_from_fleet_ledger, load_pins, save_pins,
};
use crate::tui::app::App;
use crate::tui::approval::ReviewDecision;
use crate::tui::key_shortcuts;
use crate::tui::views::{CommandPaletteAction, ModalKind, ModalView, ViewAction, ViewEvent};

use conversation::{ConversationPane, project_messages};
use model::{
    AgentViewMarks, ConversationKind, ConversationRow, GroupedRow, PendingDecision, matches_query,
    needs_you_total, order_rows,
};

const DISK_REFRESH_INTERVAL: Duration = Duration::from_secs(15);
const MAX_RENAME_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentViewLayout {
    Split,
    ListOnly,
    ConversationOnly,
}

impl AgentViewLayout {
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Split => Self::ListOnly,
            Self::ListOnly => Self::ConversationOnly,
            Self::ConversationOnly => Self::Split,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputMode {
    Normal,
    Search,
    Rename,
}

#[derive(Debug, Default)]
pub(crate) struct AgentViewSnapshot {
    pub(crate) rows: Vec<ConversationRow>,
    pub(crate) live_panes: HashMap<String, ConversationPane>,
    pub(crate) sessions_included: bool,
}

pub(crate) struct AgentView {
    rows: Vec<ConversationRow>,
    pinned: HashSet<String>,
    pin_store_path: Option<PathBuf>,
    marks: AgentViewMarks,
    marks_path: Option<PathBuf>,
    layout: AgentViewLayout,
    mode: InputMode,
    query: String,
    rename_input: String,
    selected_id: Option<String>,
    conversation_scroll: usize,
    pane_cache: RefCell<HashMap<String, (i64, ConversationPane)>>,
    live_panes: HashMap<String, ConversationPane>,
    notice: Option<String>,
    locale: Locale,
    caps: Caps,
    now_ts: i64,
    row_hitboxes: RefCell<Vec<(Rect, String)>>,
    last_disk_refresh: Cell<Option<Instant>>,
}

impl AgentView {
    pub(crate) fn new(
        snapshot: AgentViewSnapshot,
        locale: Locale,
        caps: Caps,
        pin_store_path: Option<PathBuf>,
        marks_path: Option<PathBuf>,
        now_ts: i64,
    ) -> Self {
        let pinned = pin_store_path.as_deref().map(load_pins).unwrap_or_default();
        let marks = marks_path
            .as_deref()
            .map(AgentViewMarks::load)
            .unwrap_or_default();
        let mut view = Self {
            rows: Vec::new(),
            pinned,
            pin_store_path,
            marks,
            marks_path,
            layout: AgentViewLayout::Split,
            mode: InputMode::Normal,
            query: String::new(),
            rename_input: String::new(),
            selected_id: None,
            conversation_scroll: 0,
            pane_cache: RefCell::new(HashMap::new()),
            live_panes: HashMap::new(),
            notice: None,
            locale,
            caps,
            now_ts,
            row_hitboxes: RefCell::new(Vec::new()),
            last_disk_refresh: Cell::new(None),
        };
        view.apply_snapshot(snapshot);
        if let Some(first) = view.ordered().first() {
            view.selected_id = Some(view.rows[first.row_index].id().to_string());
        }
        if let Some(current) = view.rows.iter().find(|row| row.is_current) {
            view.selected_id = Some(current.id().to_string());
        }
        if let Some(first_needing) = view
            .ordered()
            .into_iter()
            .find(|entry| view.rows[entry.row_index].needs_you())
        {
            view.selected_id = Some(view.rows[first_needing.row_index].id().to_string());
        }
        view.note_selection_seen();
        view
    }

    pub(crate) fn tr(&self, id: MessageId) -> String {
        tr(self.locale, id).into_owned()
    }

    #[cfg(test)]
    pub(crate) fn rows(&self) -> &[ConversationRow] {
        &self.rows
    }

    #[cfg(test)]
    pub(crate) fn layout(&self) -> AgentViewLayout {
        self.layout
    }

    pub(crate) fn selected_id(&self) -> Option<&str> {
        self.selected_id.as_deref()
    }

    pub(crate) fn needs_you(&self) -> usize {
        needs_you_total(&self.rows)
    }

    pub(crate) fn wants_disk_refresh(&self, now: Instant) -> bool {
        self.last_disk_refresh
            .get()
            .is_none_or(|last| now.duration_since(last) >= DISK_REFRESH_INTERVAL)
    }

    pub(crate) fn apply_snapshot(&mut self, snapshot: AgentViewSnapshot) {
        if snapshot.sessions_included {
            self.rows = snapshot.rows;
            self.last_disk_refresh.set(Some(Instant::now()));
            let known: HashSet<String> = self.rows.iter().map(|row| row.id().to_string()).collect();
            self.marks.retain_known(&known);
        } else {
            let mut sessions: Vec<ConversationRow> = self
                .rows
                .drain(..)
                .filter(|row| {
                    matches!(
                        row.kind,
                        ConversationKind::Session | ConversationKind::FleetRun
                    )
                })
                .collect();
            let mut live = snapshot.rows;
            for incoming in live.iter_mut().filter(|row| row.is_current) {
                if let Some(pos) = sessions.iter().position(|row| row.id() == incoming.id()) {
                    sessions.remove(pos);
                }
            }
            for row in &mut sessions {
                row.is_current = false;
            }
            sessions.extend(live);
            self.rows = sessions;
        }
        self.live_panes = snapshot.live_panes;
        self.clamp_selection();
    }

    fn visible_indices(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches_query(row, &self.query))
            .map(|(idx, _)| idx)
            .collect()
    }

    pub(crate) fn ordered(&self) -> Vec<GroupedRow> {
        order_rows(
            &self.rows,
            &self.visible_indices(),
            &self.pinned,
            &self.marks,
            self.now_ts,
        )
    }

    pub(crate) fn selected_row(&self) -> Option<&ConversationRow> {
        let id = self.selected_id.as_deref()?;
        self.rows.iter().find(|row| row.id() == id)
    }

    fn clamp_selection(&mut self) {
        let ordered = self.ordered();
        let still_visible = self.selected_id.as_deref().is_some_and(|id| {
            ordered
                .iter()
                .any(|entry| self.rows[entry.row_index].id() == id)
        });
        if !still_visible {
            self.selected_id = ordered
                .first()
                .map(|entry| self.rows[entry.row_index].id().to_string());
            self.conversation_scroll = 0;
        }
    }

    fn move_selection(&mut self, delta: isize) {
        let ordered = self.ordered();
        if ordered.is_empty() {
            self.selected_id = None;
            return;
        }
        let current = self
            .selected_id
            .as_deref()
            .and_then(|id| {
                ordered
                    .iter()
                    .position(|entry| self.rows[entry.row_index].id() == id)
            })
            .unwrap_or(0);
        let next = if delta < 0 {
            current.saturating_sub(delta.unsigned_abs())
        } else {
            (current + delta.unsigned_abs()).min(ordered.len() - 1)
        };
        self.select_id(self.rows[ordered[next].row_index].id().to_string());
    }

    fn select_id(&mut self, id: String) {
        if self.selected_id.as_deref() != Some(id.as_str()) {
            self.selected_id = Some(id);
            self.conversation_scroll = 0;
            self.mode = InputMode::Normal;
            self.note_selection_seen();
        }
    }

    fn note_selection_seen(&mut self) {
        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        if self.marks.mark_seen(&row)
            && let Some(path) = self.marks_path.as_deref()
        {
            self.marks.save(path);
        }
    }

    pub(crate) fn conversation_for_selected(&self) -> Option<ConversationPane> {
        let row = self.selected_row()?;
        if let Some(pane) = self.live_panes.get(row.id()) {
            return Some(pane.clone());
        }
        match (&row.item.target, row.kind) {
            (BoardItemTarget::Session { session_id, .. }, _) => {
                if let Some((ts, pane)) = self.pane_cache.borrow().get(row.id())
                    && *ts == row.updated_ts
                {
                    return Some(pane.clone());
                }
                let pane = load_session_pane(session_id);
                self.pane_cache
                    .borrow_mut()
                    .insert(row.id().to_string(), (row.updated_ts, pane.clone()));
                Some(pane)
            }
            (BoardItemTarget::FleetRun { run_id }, _) => {
                let mut text = String::new();
                text.push_str(&row.item.detail_summary);
                text.push('\n');
                for line in &row.item.peek_lines {
                    text.push_str(line);
                    text.push('\n');
                }
                for worker in self
                    .rows
                    .iter()
                    .filter(|worker| worker.parent_run.as_deref() == Some(run_id.as_str()))
                {
                    text.push_str(&format!("· {} — {}\n", worker.item.title, worker.digest()));
                }
                Some(ConversationPane::from_text(&text))
            }
            _ => {
                let mut text = row.item.detail_summary.clone();
                for line in &row.item.peek_lines {
                    text.push('\n');
                    text.push_str(line);
                }
                Some(ConversationPane::from_text(&text))
            }
        }
    }

    fn toggle_pin(&mut self) {
        let Some(id) = self.selected_id.clone() else {
            return;
        };
        let pinned_now = if self.pinned.remove(&id) {
            false
        } else {
            self.pinned.insert(id);
            true
        };
        if let Some(path) = self.pin_store_path.as_deref() {
            save_pins(path, &self.pinned);
        }
        self.notice = Some(self.tr(if pinned_now {
            MessageId::AgentViewNoticePinned
        } else {
            MessageId::AgentViewNoticeUnpinned
        }));
    }

    fn toggle_unread(&mut self) {
        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        let unread_now = self.marks.toggle_unread(&row);
        if let Some(path) = self.marks_path.as_deref() {
            self.marks.save(path);
        }
        self.notice = Some(self.tr(if unread_now {
            MessageId::AgentViewNoticeUnread
        } else {
            MessageId::AgentViewNoticeRead
        }));
    }

    fn decide(&mut self, decision: ReviewDecision) -> ViewAction {
        let Some(pending) = self
            .selected_row()
            .and_then(|row| row.decisions.first().cloned())
        else {
            self.notice = Some(self.tr(MessageId::AgentViewNoticeNothingToDecide));
            return ViewAction::Redraw;
        };
        self.remove_decision(&pending.id);
        ViewAction::Emit(decision_event(pending, decision))
    }

    fn remove_decision(&mut self, id: &str) {
        for row in &mut self.rows {
            row.decisions.retain(|decision| decision.id != id);
        }
    }

    fn stop_selected(&mut self) -> ViewAction {
        let Some(row) = self.selected_row() else {
            return ViewAction::None;
        };
        let working = row.item.state == BoardState::Working || row.needs_you();
        match (&row.item.target, row.is_current) {
            (BoardItemTarget::SubAgent { agent_id }, _) if working => {
                let agent_id = agent_id.clone();
                self.notice = Some(self.tr(MessageId::AgentViewNoticeStopping));
                ViewAction::Emit(ViewEvent::SidebarAgentCancel { agent_id })
            }
            (BoardItemTarget::Session { .. }, true) if working => {
                self.notice = Some(self.tr(MessageId::AgentViewNoticeStopping));
                ViewAction::Emit(ViewEvent::StopActiveTurn)
            }
            _ => {
                self.notice = Some(self.tr(MessageId::AgentViewNoticeNothingToStop));
                ViewAction::Redraw
            }
        }
    }

    fn archive_selected(&mut self) -> ViewAction {
        let Some(row) = self.selected_row().cloned() else {
            return ViewAction::None;
        };
        let Some(session_id) = row.session_id().map(str::to_string) else {
            self.notice = Some(self.tr(MessageId::AgentViewNoticeSessionsOnly));
            return ViewAction::Redraw;
        };
        if row.item.state == BoardState::Working {
            self.notice = Some(self.tr(MessageId::AgentViewNoticeBusy));
            return ViewAction::Redraw;
        }
        let result = (|| -> Result<_, String> {
            if row.is_current {
                crate::tui::persistence_actor::flush_before_transition()?;
            }
            let manager = SessionManager::default_location().map_err(|err| err.to_string())?;
            manager
                .set_session_archived(&session_id, true, SessionMutator::Owner)
                .map_err(|err| err.to_string())
        })();
        match result {
            Ok(metadata) => {
                self.rows.retain(|candidate| candidate.id() != row.id());
                self.clamp_selection();
                self.notice = Some(self.tr(MessageId::AgentViewNoticeArchived));
                ViewAction::Emit(ViewEvent::SessionArchived {
                    metadata: Box::new(metadata),
                })
            }
            Err(error) => {
                self.notice = Some(
                    self.tr(MessageId::AgentViewNoticeActionFailed)
                        .replace("{error}", &error),
                );
                ViewAction::Redraw
            }
        }
    }

    fn begin_rename(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        if row.session_id().is_none() {
            self.notice = Some(self.tr(MessageId::AgentViewNoticeSessionsOnly));
            return;
        }
        self.rename_input = row.item.title.clone();
        self.mode = InputMode::Rename;
    }

    fn commit_rename(&mut self) -> ViewAction {
        self.mode = InputMode::Normal;
        let title = self.rename_input.trim().to_string();
        let Some(row) = self.selected_row().cloned() else {
            return ViewAction::Redraw;
        };
        let Some(session_id) = row.session_id().map(str::to_string) else {
            return ViewAction::Redraw;
        };
        if title.is_empty() || title == row.item.title {
            return ViewAction::Redraw;
        }
        let result = (|| -> Result<_, String> {
            if row.is_current {
                crate::tui::persistence_actor::flush_before_transition()?;
            }
            let manager = SessionManager::default_location().map_err(|err| err.to_string())?;
            manager
                .rename_session(&session_id, &title, SessionMutator::Owner)
                .map_err(|err| err.to_string())
        })();
        match result {
            Ok(metadata) => {
                if let Some(target) = self.rows.iter_mut().find(|r| r.id() == row.id()) {
                    target.item.title = metadata.title.clone();
                }
                self.notice = Some(self.tr(MessageId::AgentViewNoticeRenamed));
                ViewAction::Emit(ViewEvent::SessionRenamed {
                    metadata: Box::new(metadata),
                })
            }
            Err(error) => {
                self.notice = Some(
                    self.tr(MessageId::AgentViewNoticeActionFailed)
                        .replace("{error}", &error),
                );
                ViewAction::Redraw
            }
        }
    }

    fn activate_selected(&self) -> ViewAction {
        let Some(row) = self.selected_row() else {
            return ViewAction::None;
        };
        match &row.item.target {
            BoardItemTarget::Session { .. } if row.is_current => ViewAction::Close,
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
            BoardItemTarget::FleetRun { .. } => {
                ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
                    action: CommandPaletteAction::ExecuteCommand {
                        command: "/fleet board".to_string(),
                    },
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

    fn handle_text_input(&mut self, key: KeyEvent) -> Option<ViewAction> {
        let buffer = match self.mode {
            InputMode::Normal => return None,
            InputMode::Search => &mut self.query,
            InputMode::Rename => &mut self.rename_input,
        };
        let action = match key.code {
            KeyCode::Esc => {
                if self.mode == InputMode::Search {
                    self.query.clear();
                }
                self.mode = InputMode::Normal;
                ViewAction::Redraw
            }
            KeyCode::Enter => {
                if self.mode == InputMode::Rename {
                    return Some(self.commit_rename());
                }
                self.mode = InputMode::Normal;
                ViewAction::Redraw
            }
            KeyCode::Backspace => {
                buffer.pop();
                ViewAction::Redraw
            }
            KeyCode::Up => {
                self.move_selection(-1);
                ViewAction::Redraw
            }
            KeyCode::Down => {
                self.move_selection(1);
                ViewAction::Redraw
            }
            KeyCode::Char(ch)
                if !key.modifiers.contains(KeyModifiers::CONTROL) && !ch.is_control() =>
            {
                if self.mode == InputMode::Rename && buffer.chars().count() >= MAX_RENAME_CHARS {
                    return Some(ViewAction::None);
                }
                buffer.push(ch);
                ViewAction::Redraw
            }
            _ => ViewAction::None,
        };
        if self.mode != InputMode::Rename {
            self.clamp_selection();
        }
        Some(action)
    }

    fn scroll_conversation(&mut self, delta: isize) {
        self.conversation_scroll = if delta < 0 {
            self.conversation_scroll
                .saturating_sub(delta.unsigned_abs())
        } else {
            self.conversation_scroll
                .saturating_add(delta.unsigned_abs())
        };
    }
}

fn decision_event(pending: PendingDecision, decision: ReviewDecision) -> ViewEvent {
    ViewEvent::ApprovalDecision {
        tool_id: pending.id,
        tool_name: pending.tool_name,
        decision,
        timed_out: false,
        approval_key: pending.approval_key,
        approval_grouping_key: pending.approval_grouping_key,
        persistent_rules: Vec::new(),
        subject: (!pending.summary.is_empty()).then_some(pending.summary),
    }
}

fn load_session_pane(session_id: &str) -> ConversationPane {
    match SessionManager::default_location().and_then(|manager| manager.load_session(session_id)) {
        Ok(saved) => project_messages(&saved.messages, 0),
        Err(error) => ConversationPane::note(error.to_string()),
    }
}

impl ModalView for AgentView {
    fn kind(&self) -> ModalKind {
        ModalKind::AgentView
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        let cleaned: String = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let cleaned = cleaned.trim();
        if cleaned.is_empty() {
            return false;
        }
        match self.mode {
            InputMode::Rename => self.rename_input.push_str(cleaned),
            InputMode::Search | InputMode::Normal => {
                self.mode = InputMode::Search;
                self.query.push_str(cleaned);
                self.clamp_selection();
            }
        }
        true
    }

    fn update_subagents(&mut self, agents: &[SubAgentResult]) -> bool {
        let mut decisions: HashMap<String, Vec<PendingDecision>> = HashMap::new();
        for row in &mut self.rows {
            if let Some(agent_id) = row.agent_id() {
                decisions.insert(agent_id.to_string(), std::mem::take(&mut row.decisions));
            }
        }
        self.rows.retain(|row| row.agent_id().is_none());
        for agent in agents.iter().filter(|agent| !agent.from_prior_session) {
            let mut row = row_from_subagent(agent, self.now_ts);
            row.decisions = decisions.remove(&agent.agent_id).unwrap_or_default();
            self.rows.push(row);
        }
        self.clamp_selection();
        true
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key_shortcuts::is_agent_board_shortcut(&key)
            || key_shortcuts::is_agent_view_shortcut(&key)
        {
            return ViewAction::Close;
        }
        if let Some(action) = self.handle_text_input(key) {
            return action;
        }
        self.notice = None;
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => ViewAction::Close,
            KeyCode::Down if shift => {
                self.scroll_conversation(-1);
                ViewAction::Redraw
            }
            KeyCode::Up if shift => {
                self.scroll_conversation(1);
                ViewAction::Redraw
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.layout == AgentViewLayout::ConversationOnly {
                    self.scroll_conversation(-1);
                } else {
                    self.move_selection(1);
                }
                ViewAction::Redraw
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.layout == AgentViewLayout::ConversationOnly {
                    self.scroll_conversation(1);
                } else {
                    self.move_selection(-1);
                }
                ViewAction::Redraw
            }
            KeyCode::Char('J') => {
                self.move_selection(1);
                ViewAction::Redraw
            }
            KeyCode::Char('K') => {
                self.move_selection(-1);
                ViewAction::Redraw
            }
            KeyCode::PageUp => {
                self.scroll_conversation(10);
                ViewAction::Redraw
            }
            KeyCode::PageDown => {
                self.scroll_conversation(-10);
                ViewAction::Redraw
            }
            KeyCode::Home => {
                let ordered = self.ordered();
                if let Some(first) = ordered.first() {
                    self.select_id(self.rows[first.row_index].id().to_string());
                }
                ViewAction::Redraw
            }
            KeyCode::End => {
                let ordered = self.ordered();
                if let Some(last) = ordered.last() {
                    self.select_id(self.rows[last.row_index].id().to_string());
                }
                ViewAction::Redraw
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.layout = self.layout.next();
                ViewAction::Redraw
            }
            KeyCode::Enter => self.activate_selected(),
            KeyCode::Char('/') => {
                self.mode = InputMode::Search;
                ViewAction::Redraw
            }
            KeyCode::Char('a') => self.decide(ReviewDecision::Approved),
            KeyCode::Char('d') => self.decide(ReviewDecision::Denied),
            KeyCode::Char('p') => {
                self.toggle_pin();
                ViewAction::Redraw
            }
            KeyCode::Char('u') => {
                self.toggle_unread();
                ViewAction::Redraw
            }
            KeyCode::Char('r') => {
                self.begin_rename();
                ViewAction::Redraw
            }
            KeyCode::Char('s') => self.stop_selected(),
            KeyCode::Char('e') => self.archive_selected(),
            KeyCode::Char('n') => ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
                action: CommandPaletteAction::InsertText {
                    text: "/agent ".to_string(),
                },
            }),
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
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self
                    .row_hitboxes
                    .borrow()
                    .iter()
                    .find(|(rect, _)| {
                        mouse.column >= rect.x
                            && mouse.column < rect.right()
                            && mouse.row >= rect.y
                            && mouse.row < rect.bottom()
                    })
                    .map(|(_, id)| id.clone());
                match hit {
                    Some(id) if self.selected_id.as_deref() == Some(id.as_str()) => {
                        self.activate_selected()
                    }
                    Some(id) => {
                        self.select_id(id);
                        ViewAction::Redraw
                    }
                    None => ViewAction::None,
                }
            }
            _ => ViewAction::None,
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        render::render(self, area, buf);
    }
}

pub(crate) fn row_from_subagent(agent: &SubAgentResult, now_ts: i64) -> ConversationRow {
    let kind = if agent.parent_run_id.is_some() {
        ConversationKind::FleetWorker
    } else {
        ConversationKind::SubAgent
    };
    let mut item = item_from_subagent(agent);
    item.sort_ts = now_ts;
    let role = Some(agent.agent_type.as_str().to_string());
    let live = matches!(agent.status, SubAgentStatus::Running);
    ConversationRow {
        item,
        kind,
        role,
        parent_run: agent.parent_run_id.clone(),
        updated_ts: if live {
            now_ts
        } else {
            now_ts.saturating_sub(i64::try_from(agent.idle_ms.unwrap_or(0) / 1000).unwrap_or(0))
        },
        is_current: false,
        decisions: Vec::new(),
    }
}

fn decisions_from_app(app: &App) -> (Vec<PendingDecision>, HashMap<String, Vec<PendingDecision>>) {
    let mut parent = Vec::new();
    let mut children: HashMap<String, Vec<PendingDecision>> = HashMap::new();
    for request in app.view_stack.pending_approval_requests() {
        let decision = PendingDecision {
            id: request.id.clone(),
            tool_name: request.tool_name.clone(),
            summary: request.summary.clone(),
            approval_key: request.approval_key.clone(),
            approval_grouping_key: request.approval_grouping_key.clone(),
        };
        match request.owner.as_ref() {
            Some(owner) => children
                .entry(owner.agent_id.clone())
                .or_default()
                .push(decision),
            None => parent.push(decision),
        }
    }
    for (approval_id, request) in &app.pending_child_requests {
        let entry = children.entry(request.agent_id.clone()).or_default();
        if entry.iter().any(|decision| decision.id == *approval_id) {
            continue;
        }
        entry.push(PendingDecision {
            id: approval_id.clone(),
            tool_name: request.tool_name.clone(),
            summary: request
                .intent_summary
                .clone()
                .unwrap_or_else(|| request.description.clone()),
            approval_key: request.approval_key.clone(),
            approval_grouping_key: request.approval_grouping_key.clone(),
        });
    }
    (parent, children)
}

pub(crate) fn snapshot_from_app(
    app: &App,
    selected: Option<&str>,
    include_sessions: bool,
    now_ts: i64,
) -> AgentViewSnapshot {
    let mut rows = Vec::new();
    let mut live_panes = HashMap::new();
    let current_id = app.current_session_id.as_deref();
    let (parent_decisions, mut child_decisions) = decisions_from_app(app);
    let waiting_on_input = app.view_stack.contains_kind(ModalKind::UserInput);

    let mut current_row: Option<ConversationRow> = None;
    if include_sessions
        && let Ok(manager) = SessionManager::default_location()
        && let Ok((sessions, recovery_ids, _)) =
            codewhale_engine::visible_sessions_with_recovery(&manager)
    {
        for metadata in sessions {
            if metadata.archived
                || (metadata.parent_session_id.is_some() && metadata.spawn_depth > 0)
            {
                continue;
            }
            let is_recovery = recovery_ids.contains(&metadata.id);
            let is_current = current_id == Some(metadata.id.as_str());
            let updated_ts = metadata.updated_at.timestamp();
            let model = metadata.model.clone();
            let row = ConversationRow {
                item: item_from_session(metadata, is_recovery, is_current && app.is_loading),
                kind: ConversationKind::Session,
                role: (!model.is_empty()).then_some(model),
                parent_run: None,
                updated_ts,
                is_current,
                decisions: Vec::new(),
            };
            if is_current {
                current_row = Some(row);
            } else {
                rows.push(row);
            }
        }
    }
    if let Some(current_id) = current_id {
        let mut row = current_row.unwrap_or_else(|| current_session_row(app, current_id, now_ts));
        row.is_current = true;
        row.updated_ts = row.updated_ts.max(now_ts);
        row.item.state = if waiting_on_input {
            BoardState::NeedsYou
        } else if app.is_loading {
            BoardState::Working
        } else if row.item.state == BoardState::Working {
            BoardState::Idle
        } else {
            row.item.state
        };
        row.decisions = parent_decisions;
        live_panes.insert(
            row.id().to_string(),
            project_messages(app.api_messages.as_slice(), 0),
        );
        rows.push(row);
    }

    for agent in app
        .subagent_cache
        .iter()
        .filter(|agent| !agent.from_prior_session)
    {
        let mut row = row_from_subagent(agent, now_ts);
        row.decisions = child_decisions.remove(&agent.agent_id).unwrap_or_default();
        if selected == Some(row.id()) {
            let (messages, omitted) =
                crate::tui::agent_focus::resolve_agent_transcript_messages(app, &agent.agent_id);
            live_panes.insert(row.id().to_string(), project_messages(&messages, omitted));
        }
        rows.push(row);
    }

    if include_sessions
        && fleet_ledger_path(&app.workspace).is_file()
        && let Ok(ledger) = FleetLedger::open(&app.workspace)
        && let Ok(state) = ledger.rebuild_state()
    {
        for item in items_from_fleet_ledger(&state, &app.workspace) {
            rows.push(ConversationRow {
                item,
                kind: ConversationKind::FleetRun,
                role: None,
                parent_run: None,
                updated_ts: now_ts,
                is_current: false,
                decisions: Vec::new(),
            });
        }
    }

    for workflow in &app.workflow_runs {
        let item = item_from_workflow(workflow);
        let updated_ts = item.sort_ts;
        rows.push(ConversationRow {
            item,
            kind: ConversationKind::Workflow,
            role: None,
            parent_run: None,
            updated_ts,
            is_current: false,
            decisions: Vec::new(),
        });
    }

    AgentViewSnapshot {
        rows,
        live_panes,
        sessions_included: include_sessions,
    }
}

fn current_session_row(app: &App, session_id: &str, now_ts: i64) -> ConversationRow {
    let item = crate::tui::agent_board::BoardItem {
        id: format!("session:{session_id}"),
        state: BoardState::Idle,
        title: app
            .session_title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| {
                tr(app.ui_locale, MessageId::AgentViewThisConversation).into_owned()
            }),
        subtitle: String::new(),
        detail_summary: String::new(),
        model: Some(app.model.clone()),
        branch: None,
        workspace: Some(app.workspace.clone()),
        tokens: 0,
        steps: None,
        elapsed_label: None,
        peek_lines: Vec::new(),
        meter: None,
        target: BoardItemTarget::Session {
            session_id: session_id.to_string(),
            workspace: app.workspace.clone(),
        },
        sort_ts: now_ts,
    };
    ConversationRow {
        item,
        kind: ConversationKind::Session,
        role: Some(app.model.clone()),
        parent_run: None,
        updated_ts: now_ts,
        is_current: true,
        decisions: Vec::new(),
    }
}

pub(crate) fn current_session_waits(app: &App) -> bool {
    app.view_stack.contains_kind(ModalKind::UserInput)
        || app
            .view_stack
            .pending_approval_requests()
            .iter()
            .any(|request| request.owner.is_none())
}

pub(crate) fn needs_you_count(app: &App) -> usize {
    let (parent, children) = decisions_from_app(app);
    let decisions = parent.len() + children.values().map(Vec::len).sum::<usize>();
    let waiting_children = app
        .subagent_cache
        .iter()
        .filter(|agent| {
            agent.needs_input.is_some()
                && !children.contains_key(&agent.agent_id)
                && !agent.from_prior_session
        })
        .count();
    decisions + waiting_children + usize::from(app.view_stack.contains_kind(ModalKind::UserInput))
}

fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

pub(crate) fn open_from_app(app: &mut App) {
    if app.view_stack.contains_kind(ModalKind::AgentView) {
        if app.view_stack.top_kind() != Some(ModalKind::AgentView) {
            app.view_stack.pop_through_kind(ModalKind::AgentView);
        } else {
            return;
        }
    }
    let now = now_ts();
    let snapshot = snapshot_from_app(app, None, true, now);
    let mut caps = app.viewport.ocean_caps.unwrap_or_else(Caps::detect);
    if crate::tui::color_compat::ascii_safe_enabled() {
        caps.ascii = true;
    }
    let view = AgentView::new(
        snapshot,
        app.ui_locale,
        caps,
        default_pin_store_path(),
        AgentViewMarks::default_path(),
        now,
    );
    app.view_stack.push(view);
}

fn close_under_card(app: &mut App) {
    app.view_stack.pop_through_kind(ModalKind::AgentView);
}

pub(crate) fn shell_shortcut(app: &App, key: &KeyEvent) -> Option<fn(&mut App)> {
    let open = app.view_stack.top_kind();
    if open == Some(ModalKind::AgentView) {
        None
    } else if key_shortcuts::is_agent_view_shortcut(key) {
        let under_card = app.view_stack.top_awaits_answer()
            && app.view_stack.contains_kind(ModalKind::AgentView);
        Some(if under_card {
            close_under_card
        } else {
            open_from_app
        })
    } else if key_shortcuts::is_agent_board_shortcut(key) && open != Some(ModalKind::AgentBoard) {
        Some(crate::tui::agent_board::open_from_app)
    } else if key_shortcuts::is_session_switcher_shortcut(key)
        && open != Some(ModalKind::SessionPicker)
        && !app.view_stack.top_awaits_answer()
    {
        Some(open_session_switcher)
    } else {
        None
    }
}

fn open_session_switcher(app: &mut App) {
    let switcher = crate::tui::session_picker::SessionPickerView::switcher_for_app(app);
    app.view_stack.push(switcher);
}

pub(crate) fn sync_from_app(app: &mut App) {
    if app.view_stack.top_kind() != Some(ModalKind::AgentView) {
        return;
    }
    let (selected, refresh_disk) = {
        let Some(view) = app.view_stack.top_agent_view() else {
            return;
        };
        (
            view.selected_id().map(str::to_string),
            view.wants_disk_refresh(Instant::now()),
        )
    };
    let now = now_ts();
    let snapshot = snapshot_from_app(app, selected.as_deref(), refresh_disk, now);
    if let Some(view) = app.view_stack.top_agent_view() {
        view.now_ts = now;
        view.apply_snapshot(snapshot);
    }
}
