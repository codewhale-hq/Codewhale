use std::cell::{Cell, RefCell};
use std::time::Instant;

use codewhale_engine::external_agents::sign_in::AgentSignInOffer;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::menu_style;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

use super::search_consent::wrap_text;
use crate::tui::approval::{ENTER_ARMING_DELAY, ENTER_QUIET_GAP};
use crate::tui::views::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent, action_footer_lines,
    render_modal_footer, render_rounded_modal,
};

struct Row {
    id: String,
    name: String,
    description: Option<String>,
    command: Option<String>,
}

pub struct AgentSignInView {
    agent_name: String,
    rows: Vec<Row>,
    selected: usize,
    locale: Locale,
    answerable_since: Option<Instant>,
    last_key_at: Option<Instant>,
    hitboxes: RefCell<Vec<(usize, Rect)>>,
    command_hidden: Cell<bool>,
}

impl AgentSignInView {
    #[must_use]
    pub fn new(offer: &AgentSignInOffer, locale: Locale) -> Self {
        Self {
            agent_name: offer.agent_name.clone(),
            rows: offer
                .methods
                .iter()
                .map(|method| Row {
                    id: method.id.clone(),
                    name: method.name.clone(),
                    description: method.description.clone(),
                    command: offer.terminal_command_text(&method.id),
                })
                .collect(),
            selected: 0,
            locale,
            answerable_since: None,
            last_key_at: None,
            hitboxes: RefCell::new(Vec::new()),
            command_hidden: Cell::new(false),
        }
    }

    fn text(&self, id: MessageId) -> String {
        tr(self.locale, id).replace("{agent}", &self.agent_name)
    }

    fn move_selection(&mut self, forward: bool) {
        let len = self.rows.len() + 1;
        self.selected = if forward {
            (self.selected + 1) % len
        } else {
            (self.selected + len - 1) % len
        };
    }

    fn commit(&self) -> ViewAction {
        match self.rows.get(self.selected) {
            Some(row) if row.command.is_some() && self.command_hidden.get() => {
                ViewAction::Emit(ViewEvent::StatusToast {
                    message: tr(self.locale, MessageId::AgentSignInCommandHidden).into_owned(),
                    level: crate::tui::app::StatusToastLevel::Warning,
                })
            }
            Some(row) => {
                ViewAction::EmitAndClose(ViewEvent::AgentSignInChosen { id: row.id.clone() })
            }
            None => ViewAction::Close,
        }
    }

    fn armed(&mut self, now: Instant, previous_key: Option<Instant>) -> bool {
        let since = *self.answerable_since.get_or_insert(now);
        now.saturating_duration_since(since) >= ENTER_ARMING_DELAY
            && previous_key.is_none_or(|at| now.saturating_duration_since(at) >= ENTER_QUIET_GAP)
    }

    fn hints(&self) -> Vec<ActionHint> {
        let confirm = if self.selected < self.rows.len() {
            MessageId::AgentSignInStart
        } else {
            MessageId::AgentSignInNotNow
        };
        vec![
            ActionHint::new("↑/↓", tr(self.locale, MessageId::AgentSignInChoose)),
            ActionHint::new("Enter", tr(self.locale, confirm)),
            ActionHint::new("Esc", tr(self.locale, MessageId::AgentSignInNotNow)),
        ]
    }

    fn detail(&self, row: &Row, width: u16) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(command) = &row.command {
            let text =
                tr(self.locale, MessageId::AgentSignInRunsCommand).replace("{command}", command);
            lines.extend(wrap_text(&text, width));
        }
        if let Some(text) = &row.description {
            lines.extend(wrap_text(text, width));
        }
        lines
    }

    fn lines(&self, width: u16) -> (Vec<Line<'static>>, usize) {
        let primary = Style::default().fg(palette::TEXT_PRIMARY);
        let muted = Style::default().fg(palette::TEXT_MUTED);
        let mut lines: Vec<Line<'static>> =
            wrap_text(&self.text(MessageId::AgentSignInBody), width)
                .into_iter()
                .map(|line| Line::from(Span::styled(line, primary)))
                .collect();
        lines.push(Line::default());
        let top = lines.len();
        let not_now = tr(self.locale, MessageId::AgentSignInNotNow).into_owned();
        for (index, name) in self
            .rows
            .iter()
            .map(|row| &row.name)
            .chain(std::iter::once(&not_now))
            .enumerate()
        {
            let selected = index == self.selected;
            let style = if selected {
                menu_style::selected_row_style()
            } else {
                primary
            };
            let pointer = codewhale_tui_kit::glyphs::selection_marker(selected);
            let room = usize::from(width);
            let row =
                codewhale_tui_kit::ui_text::semantic_truncate(&format!("{pointer} {name}"), room);
            let pad = room.saturating_sub(UnicodeWidthStr::width(row.as_str()));
            lines.push(Line::from(Span::styled(
                format!("{row}{}", " ".repeat(pad)),
                style,
            )));
        }
        if let Some(row) = self.rows.get(self.selected) {
            let detail = self.detail(row, width);
            if !detail.is_empty() {
                lines.push(Line::default());
                lines.extend(
                    detail
                        .into_iter()
                        .map(|line| Line::from(Span::styled(line, muted))),
                );
            }
        }
        (lines, top)
    }
}

impl ModalView for AgentSignInView {
    fn kind(&self) -> ModalKind {
        ModalKind::AgentSignIn
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.kind != KeyEventKind::Press
            || !key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        {
            return ViewAction::None;
        }
        let now = Instant::now();
        let previous_key = if matches!(key.code, KeyCode::Enter | KeyCode::Char(_)) {
            self.last_key_at.replace(now)
        } else {
            self.last_key_at
        };
        match key.code {
            KeyCode::Enter => {
                if self.armed(now, previous_key) {
                    return self.commit();
                }
                return ViewAction::Emit(ViewEvent::StatusToast {
                    message: tr(self.locale, MessageId::ApprovalEnterIgnored).into_owned(),
                    level: crate::tui::app::StatusToastLevel::Info,
                });
            }
            KeyCode::Esc => return ViewAction::Close,
            KeyCode::Char('n' | 'N') if self.armed(now, previous_key) => {
                return ViewAction::Close;
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(false),
            KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => self.move_selection(true),
            _ => {}
        }
        self.answerable_since.get_or_insert(now);
        ViewAction::None
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        match mouse.kind {
            MouseEventKind::ScrollUp => self.move_selection(false),
            MouseEventKind::ScrollDown => self.move_selection(true),
            MouseEventKind::Down(MouseButton::Left) => {
                let pos = Position::new(mouse.column, mouse.row);
                let clicked = self
                    .hitboxes
                    .borrow()
                    .iter()
                    .find_map(|(index, rect)| rect.contains(pos).then_some(*index));
                if let Some(index) = clicked {
                    let already_selected = index == self.selected;
                    self.selected = index;
                    let previous_key = self.last_key_at;
                    if already_selected && self.armed(Instant::now(), previous_key) {
                        return self.commit();
                    }
                }
            }
            _ => {}
        }
        ViewAction::None
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.hitboxes.borrow_mut().clear();
        self.command_hidden.set(true);
        let card = self.occupied_region(area);
        if card.width < 8 || card.height < 3 {
            return;
        }
        let (inner, _) = render_rounded_modal(
            card,
            card,
            buf,
            SurfaceFrame::new(self.text(MessageId::AgentSignInTitle)),
        );
        let content = render_modal_footer(inner, buf, &self.hints());
        let (lines, top) = self.lines(content.width);
        let selected_line = top + self.selected;
        let skip = (selected_line + 1).saturating_sub(usize::from(content.height));
        self.command_hidden
            .set(lines.len() - skip > usize::from(content.height));
        Paragraph::new(lines.into_iter().skip(skip).collect::<Vec<_>>()).render(content, buf);
        let mut hitboxes = self.hitboxes.borrow_mut();
        for index in 0..=self.rows.len() {
            let Some(offset) = (top + index).checked_sub(skip) else {
                continue;
            };
            let y = content
                .y
                .saturating_add(u16::try_from(offset).unwrap_or(u16::MAX));
            if y < content.bottom() {
                hitboxes.push((index, Rect::new(content.x, y, content.width, 1)));
            }
        }
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        let inner = area.width.saturating_sub(4);
        let rows =
            2 + self.lines(inner).0.len() + 1 + action_footer_lines(&self.hints(), inner).len();
        let height = u16::try_from(rows).unwrap_or(u16::MAX).min(area.height);
        Rect::new(
            area.x,
            area.bottom().saturating_sub(height),
            area.width,
            height,
        )
    }

    fn on_became_top(&mut self, at: Instant) {
        self.answerable_since = Some(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn n_leaves_the_window_once_it_accepts_enter() {
        let mut view = AgentSignInView {
            agent_name: "Agent".to_string(),
            rows: Vec::new(),
            selected: 0,
            locale: Locale::En,
            answerable_since: None,
            last_key_at: None,
            hitboxes: RefCell::new(Vec::new()),
            command_hidden: Cell::new(false),
        };
        let n = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE);
        assert!(matches!(view.handle_key(n), ViewAction::None));
        view.answerable_since = Instant::now().checked_sub(ENTER_ARMING_DELAY);
        view.last_key_at = None;
        assert!(matches!(view.handle_key(n), ViewAction::Close));
    }
}
