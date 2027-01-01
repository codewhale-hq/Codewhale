use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use codewhale_engine::session_manager::SessionMetadata;
use codewhale_localization::{MessageId, tr};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use super::SessionPickerView;
use crate::tui::agent_board::{default_pin_store_path, load_pins, save_pins};
use crate::tui::app::App;
use crate::tui::key_shortcuts::is_session_switcher_shortcut;
use crate::tui::open_sessions::{OpenSessions, board_id};
use crate::tui::views::{ActionHint, ViewAction, ViewEvent};

pub(super) const SWITCHER_KEY: &str = "F7";
const REOPEN_KEY: &str = "u";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LiveCue {
    Waiting,
    Working,
}

#[derive(Default)]
pub(super) struct OpenRows {
    pub(super) sessions: OpenSessions,
    pub(super) pinned: HashSet<String>,
    pub(super) pins_path: Option<PathBuf>,
    pub(super) live: Option<LiveCue>,
    pub(super) only: bool,
    switching: bool,
    pressed: Option<usize>,
    dragging: bool,
}

impl OpenRows {
    pub(super) fn load() -> Self {
        let pins_path = default_pin_store_path();
        Self {
            sessions: OpenSessions::load(),
            pinned: pins_path.as_deref().map(load_pins).unwrap_or_default(),
            pins_path,
            ..Self::default()
        }
    }

    pub(super) fn is_open(&self, session: &SessionMetadata) -> bool {
        !session.archived && self.sessions.is_open(&session.id)
    }

    pub(super) fn is_pinned(&self, id: &str) -> bool {
        self.pinned.contains(&board_id(id))
    }

    pub(super) fn admits(&self, session: &SessionMetadata) -> bool {
        !self.only || self.is_open(session)
    }

    pub(super) fn order(&self, sessions: &[SessionMetadata], rows: &mut [usize]) {
        if self.sessions.is_active() {
            rows.sort_by_cached_key(|&index| {
                let session = &sessions[index];
                let rank = self
                    .sessions
                    .rank(&session.id)
                    .filter(|_| !session.archived);
                (
                    Reverse(rank.is_some() && self.is_pinned(&session.id)),
                    rank.unwrap_or(usize::MAX),
                )
            });
        }
    }
}

impl SessionPickerView {
    pub(crate) fn for_app(app: &App) -> Self {
        Self::load(
            &app.workspace,
            app.ui_locale,
            None,
            Some(super::idle_archive::Scope::new(app)),
        )
        .with_live_session(app)
    }

    pub(crate) fn switcher_for_app(app: &App) -> Self {
        let mut view = Self::for_app(app);
        view.begin_switching();
        view
    }

    #[must_use]
    pub(crate) fn with_live_session(mut self, app: &App) -> Self {
        self.open_rows.live = if crate::tui::agent_view::current_session_waits(app) {
            Some(LiveCue::Waiting)
        } else if app.is_loading {
            Some(LiveCue::Working)
        } else {
            None
        };
        self.with_current_session(app.current_session_id.as_deref())
    }

    pub(super) fn adopt_open_current(&mut self) {
        if !self.open_rows.sessions.is_active() {
            return;
        }
        let keep = self.selected_session().map(|session| session.id.clone());
        self.open_rows
            .sessions
            .set_current(self.current_session_id.as_deref());
        self.rebuild_list(keep.as_deref());
    }

    pub(super) fn begin_switching(&mut self) {
        self.show_all_workspaces = true;
        self.open_rows.switching = true;
        if self.pending_list.is_none() {
            self.finish_switching();
        }
    }

    pub(super) fn finish_switching(&mut self) {
        if !std::mem::take(&mut self.open_rows.switching) {
            return;
        }
        let open = self
            .sessions
            .iter()
            .filter(|session| self.open_rows.is_open(session))
            .count();
        self.open_rows.only = open > 1;
        self.rebuild_list(None);
        let target = self
            .open_rows
            .sessions
            .previous()
            .filter(|id| self.order.iter().any(|&i| self.sessions[i].id == *id))
            .map(str::to_string)
            .or_else(|| {
                self.filtered
                    .iter()
                    .find(|session| self.current_session_id.as_deref() != Some(session.id.as_str()))
                    .map(|session| session.id.clone())
            });
        if let Some(target) = target {
            self.select_session_id(&target);
        }
    }

    fn message(&self, id: MessageId) -> String {
        tr(self.locale, id).into_owned()
    }

    fn rebuild_on(&mut self, id: &str) {
        self.rebuild_list(Some(id));
    }

    fn toggle_only(&mut self) {
        let keep = self.selected_session().map(|session| session.id.clone());
        self.open_rows.only = !self.open_rows.only;
        self.status = Some(self.message(if self.open_rows.only {
            MessageId::SessionsShowingOpen
        } else {
            MessageId::SessionsShowingAll
        }));
        self.rebuild_list(keep.as_deref());
        self.leave_empty_only();
    }

    fn leave_empty_only(&mut self) {
        if self.open_rows.only && self.filtered.is_empty() && self.search_input.is_empty() {
            self.open_rows.only = false;
            self.rebuild_list(None);
        }
    }

    fn toggle_open_selected(&mut self) {
        let Some(session) = self.selected_session().cloned() else {
            self.status = Some(self.message(MessageId::SessionsNoSelection));
            return;
        };
        if session.archived {
            self.status = Some(self.message(MessageId::SessionsMoveOpenOnly));
            return;
        }
        if !self.open_rows.is_open(&session) {
            self.open_rows.sessions.open(&session.id);
            self.status = Some(self.message(MessageId::SessionsKeptOpen));
            self.rebuild_on(&session.id);
            return;
        }
        self.open_rows.sessions.close(&session.id);
        self.status = Some(
            self.message(MessageId::SessionsClosedNotice)
                .replace("{key}", REOPEN_KEY),
        );
        if self.open_rows.only {
            let last = self.filtered.len().saturating_sub(2);
            self.selected = self.selected.min(last);
            self.rebuild_list(None);
            self.leave_empty_only();
        } else {
            self.rebuild_on(&session.id);
        }
    }

    fn reopen_last(&mut self) {
        let known: HashSet<&str> = self
            .sessions
            .iter()
            .filter(|session| !session.archived)
            .map(|session| session.id.as_str())
            .collect();
        let reopened = self.open_rows.sessions.reopen_last(|id| known.contains(id));
        let Some(id) = reopened else {
            self.status = Some(self.message(MessageId::SessionsNothingToReopen));
            return;
        };
        self.status = Some(self.message(MessageId::SessionsKeptOpen));
        self.rebuild_on(&id);
        if self.selected_session().map(|session| session.id.as_str()) != Some(id.as_str()) {
            self.search_input.clear();
            self.rebuild_on(&id);
            if self.selected_session().map(|session| session.id.as_str()) != Some(id.as_str()) {
                self.open_rows.only = true;
                self.rebuild_on(&id);
            }
        }
    }

    fn toggle_pin_selected(&mut self) {
        let Some(session) = self.selected_session().cloned() else {
            return;
        };
        if let Some(path) = self.open_rows.pins_path.as_deref() {
            self.open_rows.pinned = load_pins(path);
        }
        let id = board_id(&session.id);
        let pinned = !self.open_rows.pinned.remove(&id);
        if pinned {
            self.open_rows.pinned.insert(id);
            if !session.archived {
                self.open_rows.sessions.open(&session.id);
            }
        }
        if let Some(path) = self.open_rows.pins_path.as_deref() {
            save_pins(path, &self.open_rows.pinned);
        }
        self.status = Some(self.message(if pinned {
            MessageId::AgentViewNoticePinned
        } else {
            MessageId::AgentViewNoticeUnpinned
        }));
        self.rebuild_on(&session.id);
    }

    fn move_selected_to(&mut self, target: usize) -> bool {
        let (Some(session), Some(neighbor)) =
            (self.filtered.get(self.selected), self.filtered.get(target))
        else {
            return false;
        };
        if self.selected == target
            || !self.open_rows.is_open(session)
            || !self.open_rows.is_open(neighbor)
            || self.open_rows.is_pinned(&session.id) != self.open_rows.is_pinned(&neighbor.id)
        {
            return false;
        }
        let (id, neighbor) = (session.id.clone(), neighbor.id.clone());
        let moved = self.open_rows.sessions.swap(&id, &neighbor);
        self.rebuild_on(&id);
        moved
    }

    fn move_selected(&mut self, down: bool) {
        let target = if down {
            Some(self.selected.saturating_add(1))
        } else {
            self.selected.checked_sub(1)
        };
        self.status = None;
        if self
            .selected_session()
            .is_some_and(|session| !self.open_rows.is_open(session))
        {
            self.status = Some(self.message(MessageId::SessionsMoveOpenOnly));
        } else if let Some(target) = target {
            self.move_selected_to(target);
        }
    }

    pub(super) fn handle_open_key(&mut self, key: &KeyEvent) -> Option<ViewAction> {
        if !self.open_rows.sessions.is_active() {
            return None;
        }
        if is_session_switcher_shortcut(key) {
            self.toggle_only();
            return Some(ViewAction::Redraw);
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return None;
        }
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Up if shift => self.move_selected(false),
            KeyCode::Down if shift => self.move_selected(true),
            KeyCode::Char('[') => self.move_selected(false),
            KeyCode::Char(']') => self.move_selected(true),
            KeyCode::Char('p' | 'P') => self.toggle_pin_selected(),
            KeyCode::Char('o' | 'O') => self.toggle_open_selected(),
            KeyCode::Char('u' | 'U') => self.reopen_last(),
            KeyCode::Enter
                if self.open_rows.only
                    && self
                        .selected_session()
                        .is_some_and(|session| self.is_current(session)) =>
            {
                return Some(ViewAction::Close);
            }
            _ => return None,
        }
        Some(ViewAction::Redraw)
    }

    fn is_current(&self, session: &SessionMetadata) -> bool {
        self.current_session_id.as_deref() == Some(session.id.as_str())
    }

    fn row_at(&self, row: u16) -> Option<usize> {
        self.last_row_hitboxes
            .borrow()
            .iter()
            .find_map(|(y, index)| (*y == row).then_some(*index))
    }

    pub(super) fn handle_open_mouse(&mut self, mouse: &MouseEvent) -> Option<ViewAction> {
        if !self.open_rows.sessions.is_active() || self.rename_mode {
            return None;
        }
        let row = self.row_at(mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.open_rows.pressed = None;
                self.open_rows.dragging = row.is_some();
                let index = row?;
                if index == self.selected && self.open_rows.is_open(self.filtered.get(index)?) {
                    self.open_rows.pressed = Some(index);
                    return Some(ViewAction::Redraw);
                }
                None
            }
            MouseEventKind::Drag(MouseButton::Left) if self.open_rows.dragging => {
                if let Some(target) = row {
                    for _ in 0..target.abs_diff(self.selected) {
                        self.open_rows.pressed = None;
                        let step = if target > self.selected {
                            self.selected + 1
                        } else {
                            self.selected - 1
                        };
                        if !self.move_selected_to(step) {
                            break;
                        }
                    }
                }
                Some(ViewAction::Redraw)
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.open_rows.dragging = false;
                let pressed = self.open_rows.pressed.take()?;
                let session = self.filtered.get(pressed)?;
                if row != Some(pressed) || pressed != self.selected {
                    return Some(ViewAction::Redraw);
                }
                if self.open_rows.only && self.is_current(session) {
                    return Some(ViewAction::Close);
                }
                Some(ViewAction::EmitAndClose(ViewEvent::SessionSelected {
                    session_id: session.id.clone(),
                    workspace: session.workspace.clone(),
                }))
            }
            MouseEventKind::Down(button @ (MouseButton::Middle | MouseButton::Right)) => {
                let index = row?;
                if index != self.selected {
                    self.selected = index;
                    self.ensure_selected_visible();
                    self.refresh_preview();
                }
                if button == MouseButton::Middle {
                    self.toggle_open_selected();
                } else {
                    self.toggle_pin_selected();
                }
                Some(ViewAction::Redraw)
            }
            _ => None,
        }
    }

    pub(super) fn open_cues(&self) -> HashMap<String, String> {
        let mut cues = HashMap::new();
        if !self.open_rows.sessions.is_active() {
            return cues;
        }
        let ascii = crate::tui::color_compat::ascii_safe_enabled();
        let separator = if ascii { " | " } else { " · " };
        for session in &self.filtered {
            let mut cue = String::new();
            if self.open_rows.is_pinned(&session.id) {
                cue.push_str(if ascii { "* " } else { "★ " });
            }
            let word = match self.open_rows.live.filter(|_| self.is_current(session)) {
                Some(LiveCue::Waiting) => Some(MessageId::AgentViewGroupNeedsYou),
                Some(LiveCue::Working) => Some(MessageId::AgentViewGroupWorking),
                None if self
                    .open_rows
                    .sessions
                    .is_unread(&session.id, session.updated_at.timestamp()) =>
                {
                    Some(MessageId::AgentViewGroupUnread)
                }
                None if !self.open_rows.only && self.open_rows.is_open(session) => {
                    Some(MessageId::SessionsOpenCompact)
                }
                None => None,
            };
            if let Some(word) = word {
                cue.push_str(&self.message(word));
                cue.push_str(separator);
            }
            if !cue.is_empty() {
                cues.insert(session.id.clone(), cue);
            }
        }
        cues
    }

    pub(super) fn open_sessions_hint(&self) -> Option<ActionHint> {
        self.open_rows.sessions.is_active().then(|| {
            ActionHint::new(
                SWITCHER_KEY,
                self.message(MessageId::SessionsActionOpenOnly),
            )
        })
    }

    pub(super) fn open_hints(&self) -> Vec<ActionHint> {
        let hint = |key: &'static str, id| ActionHint::new(key, self.message(id));
        vec![
            hint("Enter", MessageId::AgentViewHintOpen),
            hint("p", MessageId::AgentViewHintPin),
            hint("Shift+↑/↓", MessageId::SessionsActionMove),
            hint("o", MessageId::SessionsActionClose),
            hint(REOPEN_KEY, MessageId::SessionsActionReopen),
            hint(SWITCHER_KEY, MessageId::SessionsActionAll),
            hint("/", MessageId::SessionsActionSearch),
            hint("Esc", MessageId::PickerActionCancel),
        ]
    }
}
