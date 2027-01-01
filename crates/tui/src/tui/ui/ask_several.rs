use super::{App, AppMode, Config, EngineHandle, StatusToastLevel, dispatch_completion_permit};
use crate::tui::model_picker::ModelPickerView;
use crate::tui::views::setup_window::{SetupRow, SetupText, SetupWindow, Tone};
use crate::tui::views::{ActionHint, ModalKind, ModalView, ViewAction, ViewEvent};
use codewhale_engine::fleet::manager::FleetManager;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_runtime::runtime_control::owner_work;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    widgets::{Block, Borders, Clear, Paragraph, Widget, Wrap},
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;

mod launch;

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Route {
    Native {
        provider: String,
        model: String,
        endpoint: String,
    },
    External {
        id: String,
        transport: Option<String>,
    },
}

impl Route {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Native {
                provider, model, ..
            } => format!("{provider}/{model}"),
            Self::External { id, transport } => match transport {
                Some(kind) => format!("{id} · {kind}"),
                None => id.clone(),
            },
        }
    }
}

struct Plan {
    workspace: PathBuf,
    session: Option<String>,
    draft: String,
    base: String,
    routes: Vec<Route>,
}

pub(crate) struct ComparisonView {
    locale: Locale,
    plan: Plan,
    selected: BTreeSet<usize>,
    cursor: usize,
    query: String,
    review: bool,
    scroll: Cell<u16>,
    confirmed: bool,
    confirm_visible: Cell<bool>,
    buttons: RefCell<Vec<(Rect, usize)>>,
    actions: RefCell<Vec<(Rect, KeyEvent)>>,
}

impl ComparisonView {
    fn candidates(&self) -> Vec<usize> {
        let needle = self.query.to_lowercase();
        self.plan
            .routes
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                row.label()
                    .to_lowercase()
                    .contains(&needle)
                    .then_some(index)
            })
            .collect()
    }

    fn toggle(&mut self, index: usize) {
        if !self.selected.remove(&index) {
            self.selected.insert(index);
        }
    }

    fn window(&self) -> SetupWindow {
        let words = |id| tr(self.locale, id);
        let mut window = SetupWindow::new(words(MessageId::AskSeveral));
        window.text(SetupText::new(
            Tone::Muted,
            format!(
                "{} · {} / {}",
                words(MessageId::AskSeveralSelect),
                self.selected.len(),
                self.query
            ),
        ));
        let rows = self
            .candidates()
            .into_iter()
            .enumerate()
            .map(|(position, index)| {
                let mark = if self.selected.contains(&index) {
                    "[x]"
                } else {
                    "[ ]"
                };
                SetupRow::choice(
                    index,
                    format!("{mark} {}", self.plan.routes[index].label()),
                    self.cursor == position,
                )
            })
            .collect();
        window.list(rows);
        window.actions(vec![
            ActionHint::new("Space", words(MessageId::StatusPickerActionToggle)),
            ActionHint::new("Enter", words(MessageId::SetupStepVerificationTitle)),
            ActionHint::new("Esc", words(MessageId::PickerActionCancel)),
        ]);
        window
    }

    fn review_area(&self, area: Rect) -> Rect {
        let width = area.width.min(94);
        let height = area.height.min(32);
        Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        )
    }

    fn render_review(&self, area: Rect, buf: &mut Buffer) {
        let words = |id| tr(self.locale, id);
        self.confirm_visible.set(false);
        let area = self.review_area(area);
        Clear.render(area, buf);
        let border = Block::default()
            .borders(Borders::ALL)
            .title(words(MessageId::AskSeveral));
        let inner = border.inner(area);
        border.render(area, buf);
        if inner.is_empty() {
            return;
        }
        let wrap = Wrap { trim: false };
        let notice = Paragraph::new(format!(
            "HEAD {}\n{}",
            &self.plan.base[..12],
            words(MessageId::AskSeveralCost)
        ))
        .wrap(wrap);
        let fixed = notice.line_count(inner.width) as u16;
        let send = format!("Ctrl+Y {}", words(MessageId::OneSeaSend));
        let back = format!("Esc {}", words(MessageId::SetupActionBack));
        let send_width = ratatui::text::Line::from(send.as_str()).width() as u16;
        let back_width = ratatui::text::Line::from(back.as_str()).width() as u16;
        if inner.height <= fixed + 1 || inner.width < send_width + back_width + 2 {
            Paragraph::new(words(MessageId::AskSeveralResize))
                .wrap(wrap)
                .render(inner, buf);
            return;
        }
        let heading = Rect::new(inner.x, inner.y, inner.width, fixed);
        let body = Rect::new(
            inner.x,
            inner.y + fixed,
            inner.width,
            inner.height - fixed - 1,
        );
        notice.render(heading, buf);
        let mut text = self
            .selected
            .iter()
            .map(|&index| self.plan.routes[index].label())
            .collect::<Vec<_>>()
            .join("\n");
        text.push_str("\n\n");
        text.push_str(&self.plan.draft);
        let details = Paragraph::new(text).wrap(wrap);
        let rows = details.line_count(body.width).min(u16::MAX as usize) as u16;
        let last = rows.saturating_sub(body.height);
        let offset = self.scroll.get().min(last);
        self.scroll.set(offset);
        details.scroll((offset, 0)).render(body, buf);
        self.confirm_visible.set(!self.confirmed && offset == last);
        let back_area = Rect::new(
            inner.right() - back_width,
            inner.bottom() - 1,
            back_width,
            1,
        );
        let mut actions = self.actions.borrow_mut();
        let style = ratatui::style::Style::default().fg(codewhale_palette::WHALE_ACTION);
        Paragraph::new(back).style(style).render(back_area, buf);
        actions.push((back_area, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        if offset == last {
            let send_area = Rect::new(inner.x, inner.bottom() - 1, send_width, 1);
            Paragraph::new(send).style(style).render(send_area, buf);
            actions.push((
                send_area,
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL),
            ));
        } else {
            let hint = Rect::new(inner.x, inner.bottom() - 1, inner.width - back_width - 1, 1);
            Paragraph::new(format!("↓ {}", words(MessageId::AskSeveralScroll)))
                .style(style)
                .render(hint, buf);
            actions.push((hint, KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)));
        }
    }
}

impl ModalView for ComparisonView {
    fn kind(&self) -> ModalKind {
        ModalKind::FleetSetup
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if self.confirmed || key.kind != KeyEventKind::Press {
            return ViewAction::None;
        }
        self.actions.get_mut().clear();
        if self.review {
            match key.code {
                KeyCode::Esc => self.review = false,
                KeyCode::Down => self.scroll.set(self.scroll.get().saturating_add(1)),
                KeyCode::Up => self.scroll.set(self.scroll.get().saturating_sub(1)),
                KeyCode::PageDown => self.scroll.set(self.scroll.get().saturating_add(8)),
                KeyCode::PageUp => self.scroll.set(self.scroll.get().saturating_sub(8)),
                KeyCode::Char('y' | 'Y')
                    if key.modifiers == KeyModifiers::CONTROL
                        && self.confirm_visible.replace(false) =>
                {
                    self.confirmed = true;
                    return ViewAction::Emit(ViewEvent::ConfirmComparison);
                }
                _ => return ViewAction::None,
            }
            self.confirm_visible.set(false);
            return ViewAction::Redraw;
        }
        let rows = self.candidates();
        match key.code {
            KeyCode::Esc => return ViewAction::Close,
            KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down => self.cursor = (self.cursor + 1).min(rows.len().saturating_sub(1)),
            KeyCode::Char(' ') => {
                if let Some(&index) = rows.get(self.cursor) {
                    self.toggle(index);
                }
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.cursor = 0;
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
                    && self.query.len() < 128
                    && !c.is_control() =>
            {
                self.query.push(c);
                self.cursor = 0;
            }
            KeyCode::Enter if self.selected.len() >= 2 => {
                self.review = true;
                self.confirm_visible.set(false);
                self.scroll.set(0);
            }
            _ => return ViewAction::None,
        }
        ViewAction::Redraw
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        match mouse.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let code = if mouse.kind == MouseEventKind::ScrollUp {
                    KeyCode::Up
                } else {
                    KeyCode::Down
                };
                self.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let key = self.actions.borrow().iter().find_map(|(rect, key)| {
                    crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*rect)).then_some(*key)
                });
                if let Some(key) = key {
                    return self.handle_key(key);
                }
                if self.review {
                    return ViewAction::None;
                }
                let index = self.buttons.borrow().iter().find_map(|(rect, index)| {
                    crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*rect)).then_some(*index)
                });
                if let Some(index) = index {
                    self.toggle(index);
                    return ViewAction::Redraw;
                }
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        if self.review {
            self.review_area(area)
        } else {
            self.window().region(area)
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.actions.borrow_mut().clear();
        if self.review {
            self.render_review(area, buf);
        } else {
            let hits = self.window().render(area, buf);
            *self.buttons.borrow_mut() = hits.rows;
            let keys = [KeyCode::Char(' '), KeyCode::Enter, KeyCode::Esc];
            self.actions
                .borrow_mut()
                .extend(hits.actions.into_iter().filter_map(|(rect, index)| {
                    keys.get(index)
                        .map(|&code| (rect, KeyEvent::new(code, KeyModifiers::NONE)))
                }));
        }
    }
}

fn allowed(app: &App) -> Result<(), MessageId> {
    if app.mode != AppMode::Agent
        || app.session_transition_blocked()
        || app.redaction_gate
        || app.offline_mode
        || !app.approval_session_denied.is_empty()
        || app.approval_policy_locked()
        || !app.allow_shell
        || app
            .configured_sandbox_mode
            .as_deref()
            .is_some_and(|mode| mode.contains("read"))
    {
        return Err(MessageId::AskSeveralBlocked);
    }
    if app.input.trim().is_empty()
        || app.input.len() > 32_768
        || app.input.trim_start().starts_with(['/', '!'])
        || app.composer_attachment_count() != 0
        || app.oversized_paste_full_text.is_some()
        || app.pending_paste_reference.is_some()
        || codewhale_sanitize::sanitize::contains_secret(&app.input)
        || app.input.chars().any(|ch| {
            ch.is_control() && !matches!(ch, '\n' | '\t')
                || codewhale_sanitize::sanitize::is_bidi_control(ch)
        })
    {
        return Err(MessageId::AskSeveralDraft);
    }
    Ok(())
}

fn message(app: &mut App, id: MessageId) {
    let reason = app.tr(id).into_owned();
    error(app, reason);
}

fn error(app: &mut App, reason: impl std::fmt::Display) {
    let message = codewhale_sanitize::redact::redact_secrets(&reason.to_string());
    let message = codewhale_lane::control::sanitize_label(&message, 220);
    if let Some(picker) = app.view_stack.top_model_picker() {
        picker.set_notice(message, StatusToastLevel::Error);
        app.needs_redraw = true;
    } else {
        app.show_command_result(message, StatusToastLevel::Error);
    }
}

pub(super) fn open(app: &mut App, config: &Config) {
    if config.session_provider_keys_only {
        message(app, MessageId::AskSeveralBlocked);
        return;
    }
    if let Err(id) = allowed(app) {
        message(app, id);
        return;
    }
    let mut routes = ModelPickerView::new(app, config).comparison_routes();
    if routes.len() < 2 {
        message(app, MessageId::AskSeveralSelect);
        return;
    }
    let permit = match dispatch_completion_permit(app) {
        Ok(permit) => permit,
        Err(reason) => return error(app, reason),
    };
    let workspace = app.workspace.clone();
    let config = config.clone();
    let health = app.provider_health.clone();
    let session = app.current_session_id.clone();
    let draft = app.input.clone();
    tokio::spawn(async move {
        let project = workspace.clone();
        let checked = owner_work(move || {
            launch::project_ready(&project)?;
            let base = crate::tui::worktree_manager::comparison_base(&project)?;
            let mut choices = std::collections::HashMap::new();
            routes.retain(|route| match route {
                Route::External { transport, .. } => transport
                    .as_deref()
                    .is_none_or(|value| matches!(value, "cli" | "acp")),
                Route::Native {
                    provider, model, ..
                } => choices
                    .entry(provider.clone())
                    .or_insert_with(|| {
                        config
                            .resolve_provider_pin_identity(provider)
                            .ok()
                            .and_then(|id| {
                                FleetManager::comparison_models(&config, &id, &health).ok()
                            })
                            .unwrap_or_default()
                    })
                    .contains(model),
            });
            Ok((base, routes))
        })
        .await;
        permit.send(Box::new(move |app, _, _| {
            if app.workspace != workspace
                || session != app.current_session_id
                || draft != app.input
                || app.view_stack.top_model_picker().is_none()
            {
                return Ok(());
            }
            match checked {
                Ok((_, routes)) if routes.len() < 2 => message(app, MessageId::AskSeveralSelect),
                Ok((base, routes)) => app.view_stack.push(ComparisonView {
                    locale: app.ui_locale,
                    plan: Plan {
                        workspace,
                        session,
                        draft,
                        base,
                        routes,
                    },
                    selected: BTreeSet::new(),
                    cursor: 0,
                    query: String::new(),
                    review: false,
                    scroll: Cell::new(0),
                    confirmed: false,
                    confirm_visible: Cell::new(false),
                    buttons: RefCell::default(),
                    actions: RefCell::default(),
                }),
                Err(reason) => error(app, reason),
            }
            app.needs_redraw = true;
            Ok(())
        }));
    });
}

pub(super) fn confirm(app: &mut App, config: &Config, engine: &EngineHandle) {
    let Some(view) = app.view_stack.top_comparison() else {
        return;
    };
    if !view.review || !view.confirmed || view.selected.len() < 2 {
        return;
    }
    let plan = Plan {
        workspace: view.plan.workspace.clone(),
        session: view.plan.session.clone(),
        draft: view.plan.draft.clone(),
        base: view.plan.base.clone(),
        routes: view
            .selected
            .iter()
            .map(|&i| view.plan.routes[i].clone())
            .collect(),
    };
    app.view_stack.pop();
    if config.session_provider_keys_only {
        message(app, MessageId::AskSeveralBlocked);
        return;
    }
    if let Err(id) = allowed(app) {
        message(app, id);
        return;
    }
    let available = ModelPickerView::new(app, config).comparison_routes();
    if app.workspace != plan.workspace
        || app.current_session_id != plan.session
        || plan.draft != app.input
        || plan.routes.iter().any(|route| !available.contains(route))
    {
        message(app, MessageId::AskSeveralBlocked);
        return;
    }
    if app.view_stack.top_model_picker().is_some() {
        app.view_stack.pop();
    }
    if let Err(reason) = launch::dispatch(app, config, engine, plan) {
        error(app, reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ComparisonView {
        ComparisonView {
            locale: Locale::En,
            plan: Plan {
                workspace: "project".into(),
                session: None,
                draft: "What changes would you make?".into(),
                base: "a".repeat(40),
                routes: vec![
                    Route::Native {
                        provider: "deepseek".into(),
                        model: "deepseek-v4-flash".into(),
                        endpoint: "loopback".into(),
                    },
                    Route::External {
                        id: "codex".into(),
                        transport: Some("cli".into()),
                    },
                ],
            },
            selected: BTreeSet::new(),
            cursor: 0,
            query: String::new(),
            review: false,
            scroll: Cell::new(0),
            confirm_visible: Cell::new(false),
            confirmed: false,
            buttons: RefCell::default(),
            actions: RefCell::default(),
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
    fn send() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL)
    }

    #[test]
    fn selection_needs_two_workers_and_visible_confirmation() {
        for (w, h) in [(40, 12), (80, 24), (116, 48)] {
            let mut view = sample();
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            view.handle_key(key(KeyCode::Char(' ')));
            view.handle_key(key(KeyCode::Enter));
            assert!(!view.review);
            view.handle_key(key(KeyCode::Down));
            view.handle_key(key(KeyCode::Char(' ')));
            view.handle_key(key(KeyCode::Enter));
            assert!(view.review);
            assert!(matches!(view.handle_key(send()), ViewAction::None));
            view.render(area, &mut buf);
            if !view.confirm_visible.get() {
                view.handle_key(key(KeyCode::PageDown));
                view.render(area, &mut buf);
            }
            let screen = buf.content.iter().map(|c| c.symbol()).collect::<String>();
            assert!(
                screen.contains("HEAD aaaaaaaaaaaa") && screen.contains("Ctrl+Y"),
                "{screen}"
            );
            assert!(!screen.contains("loopback"));
            assert!(matches!(
                view.handle_key(key(KeyCode::Enter)),
                ViewAction::None
            ));
            assert!(matches!(
                view.handle_key(send()),
                ViewAction::Emit(ViewEvent::ConfirmComparison)
            ));
            assert!(matches!(view.handle_key(send()), ViewAction::None));
            view.render(area, &mut buf);
            assert!(matches!(view.handle_key(send()), ViewAction::None));
        }
    }

    #[test]
    fn mouse_review_keeps_the_send_target_out_of_the_selection_view() {
        let mut view = sample();
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        let click = |rect: Rect| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };
        view.render(area, &mut buf);
        let rows = view.buttons.borrow().clone();
        for (target, _) in rows {
            assert!(matches!(
                view.handle_mouse(click(target)),
                ViewAction::Redraw
            ));
        }
        assert_eq!(view.selected.len(), 2);
        view.render(area, &mut buf);
        let target = view
            .actions
            .borrow()
            .iter()
            .find(|(_, key)| key.code == KeyCode::Enter)
            .unwrap()
            .0;
        assert!(matches!(
            view.handle_mouse(click(target)),
            ViewAction::Redraw
        ));
        assert!(view.review);
        assert!(!view.confirmed);
        view.render(area, &mut buf);
        let target = view
            .actions
            .borrow()
            .iter()
            .find(|(_, key)| *key == send())
            .unwrap()
            .0;
        assert!(matches!(
            view.handle_mouse(click(target)),
            ViewAction::Emit(ViewEvent::ConfirmComparison)
        ));
        assert!(view.confirmed);
    }

    #[test]
    fn cancel_leaves_the_draft_and_selecting_through_search_never_sends() {
        let mut view = sample();
        view.handle_key(key(KeyCode::Char(' ')));
        view.handle_key(key(KeyCode::Char('x')));
        assert_eq!(view.candidates(), [1]);
        view.handle_key(key(KeyCode::Char(' ')));
        view.handle_key(key(KeyCode::Enter));
        let area = Rect::new(0, 0, 24, 7);
        view.render(area, &mut Buffer::empty(area));
        assert!(matches!(view.handle_key(send()), ViewAction::None));
        view.handle_key(key(KeyCode::Esc));
        assert!(!view.review);
        assert!(matches!(
            view.handle_key(key(KeyCode::Esc)),
            ViewAction::Close
        ));
        assert_eq!(view.plan.draft, "What changes would you make?");
    }
}
