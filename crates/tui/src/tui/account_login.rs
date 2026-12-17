use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use codewhale_account_cli::{
    AccountClient, AccountLogin, AccountLoginCancellation, AccountLoginPoll, AccountModels,
};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Padding, Paragraph, Widget, Wrap},
};

use crate::tui::shell_key_routing::{ShellBindingId, binding};
use crate::tui::views::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent, centered_modal_area,
    render_modal_footer, render_rounded_modal,
};

pub(crate) const ACCOUNT_SIGN_IN_ENABLED: bool = codewhale_account_cli::ACCOUNT_SIGN_IN_OPEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountOperationOutcome {
    Complete,
    LocalSignOut,
    Cancelled,
    ModelCancelled,
    Expired,
    Failed,
    SignInClosed,
}

enum WorkerResult {
    Started(AccountLogin),
    Polled(AccountLogin, AccountLoginPoll),
    Models(AccountModels),
    ModelsFailed,
    SignedOut(bool),
    SignedIn,
    Cancelled,
    Failed,
    SignInClosed,
}

pub(crate) struct AccountLoginView {
    locale: Locale,
    signing_out: bool,
    connecting_models: bool,
    profile: Option<String>,
    models: Option<AccountModels>,
    preferred_model: Option<String>,
    models_unavailable: bool,
    models_failed: bool,
    worker: Option<Receiver<WorkerResult>>,
    login: Option<AccountLogin>,
    cancellation: Option<AccountLoginCancellation>,
    url: Option<String>,
    code: Option<String>,
    next_poll: Instant,
    selected: usize,
    buttons: RefCell<Vec<(usize, Rect)>>,
    cancelled: Arc<AtomicBool>,
}

impl AccountLoginView {
    pub(crate) fn new(profile: Option<String>, signing_out: bool, locale: Locale) -> Self {
        Self::start(profile, signing_out, false, locale)
    }

    pub(crate) fn connect(profile: Option<String>, locale: Locale) -> Self {
        Self::start(profile, false, true, locale)
    }

    pub(crate) fn with_preferred_model(mut self, model: Option<String>) -> Self {
        self.preferred_model = model;
        self
    }

    fn start(
        profile: Option<String>,
        signing_out: bool,
        connecting_models: bool,
        locale: Locale,
    ) -> Self {
        let worker_profile = profile.clone();
        let (sender, receiver) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        tokio::task::spawn_blocking(move || {
            let result = AccountClient::new(worker_profile.as_deref(), None).and_then(|client| {
                if worker_cancelled.load(Ordering::Acquire) {
                    return Ok(WorkerResult::Cancelled);
                }
                if signing_out {
                    let snapshot = client.snapshot()?;
                    if worker_cancelled.load(Ordering::Acquire) {
                        return Ok(WorkerResult::Cancelled);
                    }
                    client
                        .logout_if_unchanged(&snapshot)
                        .map(WorkerResult::SignedOut)
                } else if !client.interactive_login_required()? {
                    if connecting_models {
                        Ok(client
                            .connect_models_with_cancel(&worker_cancelled)
                            .map(WorkerResult::Models)
                            .unwrap_or(WorkerResult::ModelsFailed))
                    } else if client.fresh_auth(None)?.is_some() {
                        Ok(WorkerResult::SignedIn)
                    } else {
                        Ok(WorkerResult::Failed)
                    }
                } else if !ACCOUNT_SIGN_IN_ENABLED {
                    Ok(WorkerResult::SignInClosed)
                } else {
                    client
                        .start_login_with_cancel(
                            Duration::from_secs(
                                codewhale_account_cli::DEFAULT_LOGIN_TIMEOUT_SECONDS,
                            ),
                            worker_cancelled.clone(),
                        )
                        .map(WorkerResult::Started)
                }
            });
            let _ = sender.send(result.unwrap_or(WorkerResult::Failed));
        });
        Self::waiting(
            profile,
            signing_out,
            connecting_models,
            locale,
            receiver,
            cancelled,
        )
    }

    fn waiting(
        profile: Option<String>,
        signing_out: bool,
        connecting_models: bool,
        locale: Locale,
        receiver: Receiver<WorkerResult>,
        cancelled: Arc<AtomicBool>,
    ) -> Self {
        Self {
            locale,
            signing_out,
            connecting_models,
            profile,
            models: None,
            preferred_model: None,
            models_unavailable: false,
            models_failed: false,
            worker: Some(receiver),
            login: None,
            cancellation: None,
            url: None,
            code: None,
            next_poll: Instant::now(),
            selected: 0,
            buttons: RefCell::new(Vec::new()),
            cancelled,
        }
    }

    fn finish(&self, outcome: AccountOperationOutcome) -> ViewAction {
        if outcome == AccountOperationOutcome::Cancelled && self.worker.is_some() {
            self.cancelled.store(true, Ordering::Release);
            if let Some(cancellation) = &self.cancellation {
                cancellation.cancel();
            }
            return ViewAction::Redraw;
        }
        if self.signing_out && outcome == AccountOperationOutcome::Cancelled {
            return ViewAction::Close;
        }
        let outcome = if self.connecting_models && outcome == AccountOperationOutcome::Cancelled {
            AccountOperationOutcome::ModelCancelled
        } else {
            outcome
        };
        ViewAction::EmitAndClose(ViewEvent::AccountOperationCompleted {
            signing_out: self.signing_out,
            outcome,
        })
    }

    fn open_browser(&self) {
        if let Some(url) = self.url.clone() {
            let cancelled = self.cancelled.clone();
            tokio::task::spawn_blocking(move || {
                if !cancelled.load(Ordering::Acquire) {
                    let _ = webbrowser::open(&url);
                }
            });
        }
    }

    fn activate(&mut self, selected: usize) -> ViewAction {
        if self.models_unavailable {
            return match selected {
                0 => {
                    self.load_models();
                    ViewAction::Redraw
                }
                1 => ViewAction::EmitAndClose(ViewEvent::AccountConnectionChoice {
                    account: Some(false),
                }),
                _ => self.finish(AccountOperationOutcome::Cancelled),
            };
        }
        if let Some(models) = &mut self.models {
            if let Some(model) = models.models.get(selected) {
                if models.expires_at <= chrono::Utc::now().timestamp() {
                    self.preferred_model = Some(model.id.clone());
                    self.load_models();
                    return ViewAction::Redraw;
                }
                let Some(key) = models.credential.take() else {
                    return self.finish(AccountOperationOutcome::Failed);
                };
                return ViewAction::EmitAndClose(ViewEvent::AccountModelSelected {
                    access: codewhale_runtime::config::AccountModelAccess {
                        session_id: models.session_id.clone(),
                        credential: codewhale_runtime::credentials::Credential::ApiKey { key },
                        expires_at: models.expires_at,
                        profile: self.profile.clone(),
                    },
                    api_base: models.api_base.clone(),
                    account_id: models.account_id.clone(),
                    expected_revision: models.snapshot.fingerprint(),
                    model: model.id.clone(),
                });
            }
            return self.finish(AccountOperationOutcome::Cancelled);
        }
        match selected {
            0 if !self.signing_out && self.url.is_some() => {
                self.open_browser();
                ViewAction::None
            }
            1 if !self.signing_out => self.url.as_ref().map_or(ViewAction::None, |url| {
                ViewAction::Emit(ViewEvent::CopyToClipboard {
                    text: url.clone(),
                    label: tr(self.locale, MessageId::AccountLoginLink).into_owned(),
                })
            }),
            _ => self.finish(AccountOperationOutcome::Cancelled),
        }
    }

    fn load_models(&mut self) {
        self.url = None;
        self.code = None;
        self.models = None;
        self.models_unavailable = false;
        self.models_failed = false;
        self.selected = 0;
        let profile = self.profile.clone();
        let cancelled = self.cancelled.clone();
        let (sender, receiver) = mpsc::channel();
        self.worker = Some(receiver);
        tokio::task::spawn_blocking(move || {
            let result = AccountClient::new(profile.as_deref(), None).and_then(|client| {
                if cancelled.load(Ordering::Acquire) {
                    return Ok(WorkerResult::Cancelled);
                }
                if client.interactive_login_required()? {
                    if !ACCOUNT_SIGN_IN_ENABLED {
                        return Ok(WorkerResult::SignInClosed);
                    }
                    return client
                        .start_login_with_cancel(
                            Duration::from_secs(
                                codewhale_account_cli::DEFAULT_LOGIN_TIMEOUT_SECONDS,
                            ),
                            cancelled.clone(),
                        )
                        .map(WorkerResult::Started);
                }
                Ok(client
                    .connect_models_with_cancel(&cancelled)
                    .map(WorkerResult::Models)
                    .unwrap_or(WorkerResult::ModelsFailed))
            });
            let _ = sender.send(result.unwrap_or(WorkerResult::ModelsFailed));
        });
    }
}

fn preferred_account_model_index(
    models: &[codewhale_account_cli::AccountModel],
    preferred: Option<&str>,
    default: Option<&str>,
) -> usize {
    [preferred, default]
        .into_iter()
        .flatten()
        .find_map(|id| models.iter().position(|model| model.id == id))
        .unwrap_or(0)
}

impl Drop for AccountLoginView {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(cancellation) = &self.cancellation {
            cancellation.cancel();
        }
    }
}

impl ModalView for AccountLoginView {
    fn kind(&self) -> ModalKind {
        ModalKind::AccountLogin
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.kind != KeyEventKind::Press {
            return ViewAction::None;
        }
        if binding(ShellBindingId::AccountLoginCancel).matches(&key)
            || key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL
        {
            return self.finish(AccountOperationOutcome::Cancelled);
        }
        if self.url.is_some() && binding(ShellBindingId::AccountLoginOpenBrowser).matches(&key) {
            return self.activate(0);
        }
        if self.url.is_some() && binding(ShellBindingId::AccountLoginCopyLink).matches(&key) {
            return self.activate(1);
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return ViewAction::None;
        }
        let count = if let Some(models) = &self.models {
            models.models.len() + 1
        } else if self.url.is_some() || self.models_unavailable {
            3
        } else {
            1
        };
        match key.code {
            KeyCode::Tab | KeyCode::Down | KeyCode::Right => {
                self.selected = (self.selected + 1) % count;
                ViewAction::Redraw
            }
            KeyCode::BackTab | KeyCode::Up | KeyCode::Left => {
                self.selected = (self.selected + count - 1) % count;
                ViewAction::Redraw
            }
            KeyCode::Enter => self.activate(if count == 1 && self.models.is_none() {
                2
            } else {
                self.selected
            }),
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            return ViewAction::None;
        }
        let selected = self.buttons.borrow().iter().find_map(|(index, rect)| {
            crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*rect)).then_some(*index)
        });
        selected.map_or(ViewAction::None, |selected| self.activate(selected))
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        centered_modal_area(area, 76, 18, 28, 8)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let popup = self.occupied_region(area);
        let title = if self.signing_out {
            MessageId::AccountLogoutTitle
        } else if self.connecting_models && self.url.is_none() {
            MessageId::AccountModelsTitle
        } else {
            MessageId::AccountLoginTitle
        };
        let (inner, _) = render_rounded_modal(
            area,
            popup,
            buf,
            SurfaceFrame::new(tr(self.locale, title))
                .padding(Padding::symmetric(1, u16::from(popup.height >= 13))),
        );
        let dismiss_id = if self.signing_out {
            MessageId::CtxInspActionClose
        } else {
            MessageId::PickerActionCancel
        };
        let mut hints = Vec::new();
        if self.models.is_some() || self.models_unavailable {
            hints.push(ActionHint::new(
                binding(ShellBindingId::AccountLoginNext).footer_chord,
                tr(self.locale, MessageId::PickerActionMove),
            ));
            hints.push(ActionHint::new(
                binding(ShellBindingId::AccountLoginSelect).footer_chord,
                tr(self.locale, MessageId::PickerActionApply),
            ));
        }
        hints.push(ActionHint::new(
            binding(ShellBindingId::AccountLoginCancel).footer_chord,
            tr(self.locale, dismiss_id),
        ));
        let content = render_modal_footer(inner, buf, &hints);
        let mut lines = Vec::new();
        if let Some(code) = &self.code {
            lines.push(Line::from(Span::styled(
                tr(self.locale, MessageId::AccountLoginCode).replace("{code}", code),
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD),
            )));
        }
        if let Some(url) = &self.url {
            lines.push(Line::from(url.clone()));
        }
        lines.push(Line::from(
            tr(
                self.locale,
                if self.signing_out {
                    MessageId::AccountLogoutStarting
                } else if self.url.is_some() {
                    MessageId::AccountLoginWaiting
                } else if self.models_unavailable && self.models_failed {
                    MessageId::AccountModelsLoadFailed
                } else if self.models_unavailable {
                    MessageId::AccountModelsUnavailable
                } else if self.connecting_models {
                    MessageId::AccountModelsLoading
                } else {
                    MessageId::AccountLoginStarting
                },
            )
            .into_owned(),
        ));
        if let Some(models) = &self.models {
            let billing = models
                .models
                .get(self.selected)
                .map(|model| {
                    tr(self.locale, MessageId::ProviderExternalBillingLine)
                        .replace("{owner}", &model.provider)
                })
                .unwrap_or_default();
            let paragraph = Paragraph::new(billing).wrap(Wrap { trim: false });
            let billing_height = (paragraph.line_count(content.width.max(1)) as u16)
                .min(content.height.saturating_sub(2));
            paragraph.render(
                Rect {
                    height: billing_height,
                    ..content
                },
                buf,
            );
            let content = Rect {
                y: content.y + billing_height,
                height: content.height.saturating_sub(billing_height),
                ..content
            };
            let mut buttons = self.buttons.borrow_mut();
            buttons.clear();
            let count = models.models.len() + 1;
            let visible = usize::from(content.height);
            let start = self.selected.saturating_sub(visible.saturating_sub(1));
            for (row, index) in (start..count).take(visible).enumerate() {
                let label = models
                    .models
                    .get(index)
                    .map(|model| {
                        let mut clean = String::new();
                        codewhale_sanitize::sanitize::strip_ansi_into(
                            &format!("{} · {}", model.label, model.provider),
                            &mut clean,
                        );
                        clean
                            .chars()
                            .filter(|character| !character.is_control())
                            .take(160)
                            .collect::<String>()
                    })
                    .unwrap_or_else(|| tr(self.locale, dismiss_id).into_owned());
                let rect = Rect::new(content.x, content.y + row as u16, content.width, 1);
                let is_selected = index == self.selected;
                let style = if is_selected {
                    codewhale_tui_kit::menu_style::selected_row_style()
                } else {
                    Style::default().fg(palette::TEXT_PRIMARY)
                };
                let pointer = codewhale_tui_kit::glyphs::selection_marker(is_selected);
                Paragraph::new(format!(" {pointer} {label}"))
                    .style(style)
                    .render(rect, buf);
                buttons.push((index, rect));
            }
            return;
        }
        let options: Vec<(usize, MessageId, Option<ShellBindingId>)> = if self.models_unavailable {
            vec![
                (0, MessageId::SetupActionRetry, None),
                (1, MessageId::ConnectionSetupLocal, None),
                (2, dismiss_id, Some(ShellBindingId::AccountLoginCancel)),
            ]
        } else if self.url.is_some() {
            vec![
                (
                    0,
                    MessageId::AccountLoginOpenBrowser,
                    Some(ShellBindingId::AccountLoginOpenBrowser),
                ),
                (
                    1,
                    MessageId::AccountLoginCopyLink,
                    Some(ShellBindingId::AccountLoginCopyLink),
                ),
                (2, dismiss_id, Some(ShellBindingId::AccountLoginCancel)),
            ]
        } else {
            vec![(2, dismiss_id, Some(ShellBindingId::AccountLoginCancel))]
        };
        let options_height = options.len().min(usize::from(content.height)) as u16;
        let text_area = Rect {
            height: content.height.saturating_sub(options_height),
            ..content
        };
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .render(text_area, buf);
        let mut buttons = self.buttons.borrow_mut();
        buttons.clear();
        let start = self
            .selected
            .saturating_sub(usize::from(options_height.saturating_sub(1)));
        for (row, (index, id, shortcut)) in options
            .iter()
            .skip(start)
            .take(usize::from(options_height))
            .enumerate()
        {
            let rect = Rect::new(
                content.x,
                content.bottom().saturating_sub(options_height) + row as u16,
                content.width,
                1,
            );
            let selected = *index == if options.len() == 1 { 2 } else { self.selected };
            let style = if selected {
                codewhale_tui_kit::menu_style::selected_row_style()
            } else {
                Style::default().fg(palette::TEXT_PRIMARY)
            };
            let pointer = codewhale_tui_kit::glyphs::selection_marker(selected);
            let chord = shortcut.map(|id| binding(id).footer_chord).unwrap_or("");
            let line = if chord.is_empty() {
                format!(" {pointer} {}", tr(self.locale, *id))
            } else {
                format!(" {pointer} {chord}  {}", tr(self.locale, *id))
            };
            Paragraph::new(line).style(style).render(rect, buf);
            buttons.push((*index, rect));
        }
    }

    fn tick(&mut self) -> ViewAction {
        let outcome = self.worker.as_ref().map(|worker| worker.try_recv());
        match outcome {
            Some(Ok(result)) => {
                self.worker = None;
                if self.cancelled.load(Ordering::Acquire) {
                    return self.finish(match result {
                        WorkerResult::Polled(_, AccountLoginPoll::Complete { .. })
                        | WorkerResult::SignedIn
                        | WorkerResult::SignedOut(true) => AccountOperationOutcome::Complete,
                        WorkerResult::SignedOut(false) => AccountOperationOutcome::LocalSignOut,
                        WorkerResult::Failed => AccountOperationOutcome::Failed,
                        _ => AccountOperationOutcome::Cancelled,
                    });
                }
                match result {
                    WorkerResult::Started(login) => {
                        self.cancellation = Some(login.cancellation());
                        self.url = Some(login.prompt().verification_uri_complete.clone());
                        self.code = Some(login.prompt().user_code.clone());
                        self.login = Some(login);
                        self.next_poll = Instant::now();
                        if std::env::var_os("SSH_CONNECTION").is_none()
                            && std::env::var_os("SSH_TTY").is_none()
                        {
                            self.open_browser();
                        }
                        return ViewAction::Redraw;
                    }
                    WorkerResult::Polled(login, AccountLoginPoll::Pending { retry_after }) => {
                        self.login = Some(login);
                        self.next_poll = Instant::now() + retry_after;
                    }
                    WorkerResult::Polled(_, AccountLoginPoll::Complete { .. })
                        if self.connecting_models =>
                    {
                        self.load_models();
                        return ViewAction::Redraw;
                    }
                    WorkerResult::Models(models) => {
                        self.models_unavailable =
                            models.models.is_empty() || models.credential.is_none();
                        if !self.models_unavailable {
                            self.selected = preferred_account_model_index(
                                &models.models,
                                self.preferred_model.as_deref(),
                                models.default_model.as_deref(),
                            );
                            self.models = Some(models);
                        }
                        return ViewAction::Redraw;
                    }
                    WorkerResult::ModelsFailed => {
                        self.models_unavailable = true;
                        self.models_failed = true;
                        return ViewAction::Redraw;
                    }
                    WorkerResult::Polled(_, AccountLoginPoll::Complete { .. })
                    | WorkerResult::SignedIn
                    | WorkerResult::SignedOut(true) => {
                        return self.finish(AccountOperationOutcome::Complete);
                    }
                    WorkerResult::SignedOut(false) => {
                        return self.finish(AccountOperationOutcome::LocalSignOut);
                    }
                    WorkerResult::Polled(_, AccountLoginPoll::Cancelled) => {
                        return self.finish(AccountOperationOutcome::Cancelled);
                    }
                    WorkerResult::Polled(_, AccountLoginPoll::Expired) => {
                        return self.finish(AccountOperationOutcome::Expired);
                    }
                    WorkerResult::Cancelled => {
                        return self.finish(AccountOperationOutcome::Cancelled);
                    }
                    WorkerResult::Failed => return self.finish(AccountOperationOutcome::Failed),
                    WorkerResult::SignInClosed => {
                        return self.finish(AccountOperationOutcome::SignInClosed);
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                return self.finish(AccountOperationOutcome::Failed);
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        if self.worker.is_none()
            && Instant::now() >= self.next_poll
            && let Some(mut login) = self.login.take()
        {
            let (sender, receiver) = mpsc::channel();
            self.worker = Some(receiver);
            tokio::task::spawn_blocking(move || {
                let result = match login.poll() {
                    Ok(result) => WorkerResult::Polled(login, result),
                    Err(_) => WorkerResult::Failed,
                };
                let _ = sender.send(result);
            });
        }
        ViewAction::None
    }
}

pub(crate) struct ConnectionSetupView {
    locale: Locale,
    selected: usize,
    buttons: RefCell<Vec<(usize, Rect)>>,
}

impl ConnectionSetupView {
    pub(crate) fn new(locale: Locale) -> Self {
        Self {
            locale,
            selected: usize::from(!ACCOUNT_SIGN_IN_ENABLED),
            buttons: RefCell::new(Vec::new()),
        }
    }

    fn choose(&self, selected: Option<usize>) -> ViewAction {
        ViewAction::EmitAndClose(ViewEvent::AccountConnectionChoice {
            account: selected.map(|selected| ACCOUNT_SIGN_IN_ENABLED && selected == 0),
        })
    }
}

impl ModalView for ConnectionSetupView {
    fn kind(&self) -> ModalKind {
        ModalKind::AccountLogin
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.kind != KeyEventKind::Press {
            return ViewAction::None;
        }
        if binding(ShellBindingId::AccountLoginCancel).matches(&key)
            || key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL
        {
            return self.choose(None);
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return ViewAction::None;
        }
        match key.code {
            KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab
                if ACCOUNT_SIGN_IN_ENABLED =>
            {
                self.selected = 1 - self.selected;
                ViewAction::Redraw
            }
            KeyCode::Enter => self.choose(Some(self.selected)),
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            return ViewAction::None;
        }
        let selected = self.buttons.borrow().iter().find_map(|(index, rect)| {
            crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*rect)).then_some(*index)
        });
        selected.map_or(ViewAction::None, |selected| self.choose(Some(selected)))
    }

    fn tick(&mut self) -> ViewAction {
        if ACCOUNT_SIGN_IN_ENABLED {
            ViewAction::None
        } else {
            self.choose(Some(1))
        }
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        centered_modal_area(area, 76, 13, 28, 8)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let popup = self.occupied_region(area);
        let (inner, _) = render_rounded_modal(
            area,
            popup,
            buf,
            SurfaceFrame::new(tr(self.locale, MessageId::ConnectionSetupTitle))
                .padding(Padding::symmetric(1, u16::from(popup.height >= 13))),
        );
        let content = render_modal_footer(
            inner,
            buf,
            &[
                ActionHint::new(
                    binding(ShellBindingId::AccountLoginNext).footer_chord,
                    tr(self.locale, MessageId::PickerActionMove),
                ),
                ActionHint::new(
                    binding(ShellBindingId::AccountLoginSelect).footer_chord,
                    tr(self.locale, MessageId::PickerActionApply),
                ),
                ActionHint::new(
                    binding(ShellBindingId::AccountLoginCancel).footer_chord,
                    tr(self.locale, MessageId::PickerActionCancel),
                ),
            ],
        );
        let mut buttons = self.buttons.borrow_mut();
        buttons.clear();
        let rows = [
            (
                MessageId::ConnectionSetupAccount,
                MessageId::ConnectionSetupAccountDetail,
            ),
            (
                MessageId::ConnectionSetupLocal,
                MessageId::ConnectionSetupLocalDetail,
            ),
        ];
        let visible = if ACCOUNT_SIGN_IN_ENABLED { 2 } else { 1 };
        let height = content.height / visible;
        for (index, (label, detail)) in rows.into_iter().enumerate() {
            if !ACCOUNT_SIGN_IN_ENABLED && index == 0 {
                continue;
            }
            let is_selected = self.selected == index;
            if height == 0 && !is_selected {
                continue;
            }
            let row = index - (2 - visible as usize);
            let rect = Rect::new(
                content.x,
                content.y + row as u16 * height,
                content.width,
                height.max(1).min(content.height),
            );
            let pointer = codewhale_tui_kit::glyphs::selection_marker(is_selected);
            let style = if is_selected {
                codewhale_tui_kit::menu_style::selected_row_style()
            } else {
                Style::default().fg(palette::TEXT_PRIMARY)
            };
            let detail_style = if is_selected {
                codewhale_tui_kit::menu_style::selected_row_bg_style().fg(palette::SELECTION_TEXT)
            } else {
                Style::default().fg(palette::TEXT_MUTED)
            };
            let mut lines = vec![Line::from(Span::styled(
                format!(" {pointer} {}", tr(self.locale, label)),
                Style::default().add_modifier(Modifier::BOLD),
            ))];
            let detail = format!("   {}", tr(self.locale, detail));
            if Paragraph::new(detail.as_str())
                .wrap(Wrap { trim: false })
                .line_count(rect.width.max(1))
                < usize::from(rect.height)
            {
                lines.push(Line::from(Span::styled(detail, detail_style)));
            }
            Paragraph::new(lines)
                .style(style)
                .wrap(Wrap { trim: false })
                .render(rect, buf);
            buttons.push((index, rect));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_refresh_prefers_an_available_intent_then_the_new_accounts_default() {
        let models =
            ["fallback", "wanted", "default"].map(|id| codewhale_account_cli::AccountModel {
                id: id.into(),
                label: id.into(),
                provider: "fixture".into(),
                model: id.into(),
                protocol: String::new(),
                billing_mode: String::new(),
                is_default: id == "default",
            });
        assert_eq!(
            preferred_account_model_index(&models, Some("wanted"), Some("default")),
            1
        );
        assert_eq!(
            preferred_account_model_index(&models, Some("old-account-only"), Some("default")),
            2
        );
        assert_eq!(preferred_account_model_index(&models, None, None), 0);
    }

    #[test]
    fn escape_waits_for_the_actual_account_worker_outcome() {
        for (result, expected) in [
            (WorkerResult::Cancelled, AccountOperationOutcome::Cancelled),
            (WorkerResult::SignedIn, AccountOperationOutcome::Complete),
            (WorkerResult::Failed, AccountOperationOutcome::Failed),
        ] {
            let (sender, receiver) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let mut view = AccountLoginView::waiting(
                None,
                false,
                false,
                Locale::En,
                receiver,
                cancelled.clone(),
            );
            assert!(matches!(
                view.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
                ViewAction::Redraw
            ));
            assert!(cancelled.load(Ordering::Acquire));
            assert!(matches!(view.tick(), ViewAction::None));
            assert!(sender.send(result).is_ok());
            assert!(
                matches!(view.tick(), ViewAction::EmitAndClose(ViewEvent::AccountOperationCompleted { signing_out: false, outcome }) if outcome == expected)
            );
        }
    }

    #[test]
    fn connection_setup_waits_for_an_explicit_account_or_local_choice() {
        const { assert!(ACCOUNT_SIGN_IN_ENABLED) };
        let mut view = ConnectionSetupView::new(Locale::En);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert!(matches!(view.tick(), ViewAction::None));
        assert!(matches!(
            view.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::AccountConnectionChoice {
                account: Some(true)
            })
        ));
        assert!(matches!(
            view.handle_key(key(KeyCode::Tab)),
            ViewAction::Redraw
        ));
        assert!(matches!(
            view.handle_key(key(KeyCode::Enter)),
            ViewAction::EmitAndClose(ViewEvent::AccountConnectionChoice {
                account: Some(false)
            })
        ));
        assert!(matches!(
            view.handle_key(key(KeyCode::Esc)),
            ViewAction::EmitAndClose(ViewEvent::AccountConnectionChoice { account: None })
        ));
    }

    #[test]
    fn connection_setup_shows_two_clickable_routes_on_compact_and_wide_terminals() {
        for (width, height) in [(40, 12), (60, 16), (80, 24), (140, 40)] {
            let mut view = ConnectionSetupView::new(Locale::En);
            let area = Rect::new(0, 0, width, height);
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            let rows = view.buttons.borrow().clone();
            assert_eq!(rows.len(), 2);
            for (index, rect) in rows {
                assert!(rect.height > 0 && rect.bottom() <= area.bottom());
                let line = (rect.left()..rect.right())
                    .map(|x| buf[(x, rect.top())].symbol())
                    .collect::<String>();
                let label = if index == 0 {
                    MessageId::ConnectionSetupAccount
                } else {
                    MessageId::ConnectionSetupLocal
                };
                assert!(
                    line.contains(tr(Locale::En, label).as_ref()),
                    "{width}×{height}: {line}"
                );
                let action = view.handle_mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: rect.x,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                });
                assert!(matches!(action, ViewAction::EmitAndClose(
                    ViewEvent::AccountConnectionChoice { account: Some(account) }
                ) if account == (index == 0)));
            }
        }
    }
}
