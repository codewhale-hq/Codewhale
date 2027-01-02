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
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{buffer::Buffer, layout::Rect};

use crate::tui::shell_key_routing::{ShellBindingId, binding};
use crate::tui::views::setup_window::{SetupNotice, SetupRow, SetupText, SetupWindow, Tone};
use crate::tui::views::{ActionHint, ModalKind, ModalView, ViewAction, ViewEvent};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionChoice {
    Chatgpt,
    Grok,
    Providers,
    Agents,
    Account,
    Existing,
    Local,
    Offline,
}

static FIRST_CHOICES: [ConnectionChoice; 6] = [
    ConnectionChoice::Chatgpt,
    ConnectionChoice::Grok,
    ConnectionChoice::Providers,
    ConnectionChoice::Agents,
    ConnectionChoice::Local,
    ConnectionChoice::Account,
];

static CONNECTION_CHOICES: [ConnectionChoice; 3] = [
    ConnectionChoice::Account,
    ConnectionChoice::Existing,
    ConnectionChoice::Local,
];

fn connection_choices() -> &'static [ConnectionChoice] {
    &CONNECTION_CHOICES[usize::from(!ACCOUNT_SIGN_IN_ENABLED)..]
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
    notice: Option<SetupNotice>,
    buttons: RefCell<Vec<(Rect, usize)>>,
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
            notice: None,
            buttons: RefCell::new(Vec::new()),
            cancelled,
        }
    }

    pub(crate) fn show_setup_notice(&mut self, notice: Option<SetupNotice>) {
        self.notice = notice.filter(SetupNotice::is_problem);
    }

    fn status(&self) -> MessageId {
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
        }
    }

    fn dismiss_label(&self) -> MessageId {
        if self.signing_out {
            MessageId::CtxInspActionClose
        } else {
            MessageId::PickerActionCancel
        }
    }

    fn model_rows(&self, models: &AccountModels) -> Vec<SetupRow> {
        let mut rows = models
            .models
            .iter()
            .enumerate()
            .map(|(index, model)| {
                SetupRow::choice(index, plain_label(&model.label), index == self.selected)
                    .status(Tone::Muted, plain_label(&model.provider))
            })
            .collect::<Vec<_>>();
        rows.push(SetupRow::choice(
            models.models.len(),
            tr(self.locale, self.dismiss_label()),
            self.selected == models.models.len(),
        ));
        rows
    }

    fn option_rows(&self) -> Vec<SetupRow> {
        let dismiss = (
            2,
            self.dismiss_label(),
            Some(ShellBindingId::AccountLoginCancel),
        );
        let options = if self.models_unavailable {
            vec![
                (0, MessageId::SetupActionRetry, None),
                (1, MessageId::ConnectionSetupExisting, None),
                dismiss,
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
                dismiss,
            ]
        } else {
            vec![dismiss]
        };
        let selected = if options.len() == 1 { 2 } else { self.selected };
        options
            .into_iter()
            .map(|(index, label, shortcut)| {
                SetupRow::choice(index, tr(self.locale, label), index == selected)
                    .lead(shortcut.map_or("", |id| binding(id).footer_chord))
            })
            .collect()
    }

    fn window(&self) -> SetupWindow {
        let mut window = SetupWindow::new(tr(
            self.locale,
            if self.signing_out {
                MessageId::AccountLogoutTitle
            } else if self.connecting_models && self.url.is_none() {
                MessageId::AccountModelsTitle
            } else {
                MessageId::AccountLoginTitle
            },
        ));
        window.notice(self.notice.as_ref());
        if let Some(models) = &self.models {
            if let Some(model) = models.models.get(self.selected) {
                window.text(SetupText::new(
                    Tone::Muted,
                    tr(self.locale, MessageId::ProviderExternalBillingLine)
                        .replace("{owner}", &plain_label(&model.provider)),
                ));
                window.gap();
            }
            window.list(self.model_rows(models));
        } else {
            window.text(SetupText::new(
                if self.models_unavailable {
                    Tone::Warning
                } else {
                    Tone::Normal
                },
                tr(self.locale, self.status()),
            ));
            window.gap();
            if let Some(code) = &self.code {
                window.text(SetupText::new(
                    Tone::Normal,
                    tr(self.locale, MessageId::AccountLoginCode).replace("{code}", code),
                ));
            }
            if let Some(url) = &self.url {
                window.text(SetupText::new(Tone::Accent, url.as_str()));
                window.gap();
            }
            window.list(self.option_rows());
        }
        let mut actions = Vec::new();
        if self.models.is_some() || self.url.is_some() || self.models_unavailable {
            actions.push(ActionHint::new(
                binding(ShellBindingId::AccountLoginSelect).footer_chord,
                tr(self.locale, MessageId::PickerActionApply),
            ));
            actions.push(ActionHint::new(
                binding(ShellBindingId::AccountLoginNext).footer_chord,
                tr(self.locale, MessageId::PickerActionMove),
            ));
        }
        if self.models.is_some() {
            actions.push(ActionHint::new(
                binding(ShellBindingId::AccountLoginCancel).footer_chord,
                tr(self.locale, self.dismiss_label()),
            ));
        }
        window.actions(actions);
        window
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
                    choice: Some(ConnectionChoice::Existing),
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
                    pin_model: selected
                        != preferred_account_model_index(
                            &models.models,
                            self.preferred_model.as_deref(),
                            models.default_model.as_deref(),
                        ),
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

fn plain_label(text: &str) -> String {
    let mut clean = String::new();
    codewhale_sanitize::sanitize::strip_ansi_into(text, &mut clean);
    clean
        .chars()
        .filter(|character| !character.is_control())
        .take(160)
        .collect()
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
        let selected = self.buttons.borrow().iter().find_map(|(rect, index)| {
            crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*rect)).then_some(*index)
        });
        selected.map_or(ViewAction::None, |selected| self.activate(selected))
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        self.window().region(area)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        *self.buttons.borrow_mut() = self.window().render(area, buf).rows;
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
    first_connection: bool,
    notice: Option<SetupNotice>,
    message_held: bool,
    buttons: RefCell<Vec<(Rect, usize)>>,
}

impl ConnectionSetupView {
    pub(crate) fn new(locale: Locale) -> Self {
        Self {
            locale,
            selected: 0,
            first_connection: false,
            notice: None,
            message_held: false,
            buttons: RefCell::new(Vec::new()),
        }
    }

    pub(crate) fn show_setup_notice(&mut self, notice: Option<SetupNotice>, held: bool) {
        let saved = tr(self.locale, MessageId::ConnectionMessageHeld);
        self.message_held = held || notice.as_ref().is_some_and(|notice| notice.text == saved);
        self.notice = notice.filter(|notice| notice.text != saved);
    }

    #[must_use]
    pub(crate) fn for_first_connection(mut self, first_connection: bool) -> Self {
        self.first_connection = first_connection;
        self
    }

    fn choices(&self) -> &'static [ConnectionChoice] {
        if self.first_connection {
            &FIRST_CHOICES[..FIRST_CHOICES.len() - usize::from(!ACCOUNT_SIGN_IN_ENABLED)]
        } else {
            connection_choices()
        }
    }

    fn choose(&self, choice: Option<ConnectionChoice>) -> ViewAction {
        ViewAction::EmitAndClose(ViewEvent::AccountConnectionChoice { choice })
    }

    fn window(&self) -> SetupWindow {
        let mut window = SetupWindow::new(tr(self.locale, MessageId::ConnectionSetupQuestion));
        window.notice(self.notice.as_ref());
        if self.message_held {
            window.text(SetupText::new(
                Tone::Normal,
                tr(self.locale, MessageId::ConnectionMessageHeld),
            ));
            window.gap();
        }
        let mut rows = Vec::new();
        for (index, choice) in self.choices().iter().enumerate() {
            let (name, detail) = match choice {
                ConnectionChoice::Chatgpt | ConnectionChoice::Grok => {
                    let provider = if *choice == ConnectionChoice::Chatgpt {
                        "ChatGPT / Codex"
                    } else {
                        "xAI / Grok"
                    };
                    rows.push(SetupRow::choice(
                        index,
                        tr(self.locale, MessageId::AgentSignInTitle).replace("{agent}", provider),
                        self.selected == index,
                    ));
                    continue;
                }
                ConnectionChoice::Providers => (
                    MessageId::ProviderShowEvery,
                    MessageId::ConnectionSetupExistingDetail,
                ),
                ConnectionChoice::Agents => (
                    MessageId::ConnectionSetupAgents,
                    MessageId::ConnectionSetupAgentsDetail,
                ),
                ConnectionChoice::Account => (
                    MessageId::ConnectionSetupAccount,
                    MessageId::ConnectionSetupAccountDetail,
                ),
                ConnectionChoice::Existing => (
                    MessageId::ConnectionSetupExisting,
                    MessageId::ConnectionSetupExistingDetail,
                ),
                ConnectionChoice::Local => (
                    MessageId::ConnectionSetupLocal,
                    MessageId::ConnectionSetupLocalDetail,
                ),
                ConnectionChoice::Offline => continue,
            };
            if !self.first_connection && !rows.is_empty() {
                rows.push(SetupRow::blank());
            }
            rows.push(
                SetupRow::choice(index, tr(self.locale, name), self.selected == index)
                    .detail(tr(self.locale, detail)),
            );
        }
        window.list(rows);
        let mut actions = vec![
            ActionHint::new(
                binding(ShellBindingId::AccountLoginSelect).footer_chord,
                tr(self.locale, MessageId::SetupActionContinue),
            ),
            ActionHint::new("↑↓", tr(self.locale, MessageId::PickerActionMove)),
        ];
        if self.first_connection {
            actions.push(ActionHint::new(
                "Ctrl+O",
                tr(self.locale, MessageId::OnboardProviderOffline),
            ));
        }
        actions.push(ActionHint::new(
            binding(ShellBindingId::AccountLoginCancel).footer_chord,
            tr(self.locale, MessageId::SetupActionBack),
        ));
        window.actions(actions);
        window
    }

    fn choose_row(&self, index: usize) -> ViewAction {
        self.choices()
            .get(index)
            .map_or(ViewAction::None, |choice| self.choose(Some(*choice)))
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
        if self.first_connection && crate::tui::ui::is_explore_offline_shortcut(&key) {
            return self.choose(Some(ConnectionChoice::Offline));
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return ViewAction::None;
        }
        match key.code {
            KeyCode::Up | KeyCode::BackTab => {
                let rows = self.choices().len();
                self.selected = (self.selected + rows - 1) % rows;
                ViewAction::Redraw
            }
            KeyCode::Down | KeyCode::Tab => {
                self.selected = (self.selected + 1) % self.choices().len();
                ViewAction::Redraw
            }
            KeyCode::Enter => self.choose_row(self.selected),
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            return ViewAction::None;
        }
        let selected = self.buttons.borrow().iter().find_map(|(rect, index)| {
            crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*rect)).then_some(*index)
        });
        selected.map_or(ViewAction::None, |selected| self.choose_row(selected))
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        self.window().region(area)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        *self.buttons.borrow_mut() = self.window().render(area, buf).rows;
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
    fn the_sign_in_window_shows_its_link_and_answers_the_mouse_at_every_size() {
        let (_sender, receiver) = mpsc::channel();
        let mut view = AccountLoginView::waiting(
            None,
            false,
            true,
            Locale::En,
            receiver,
            Arc::new(AtomicBool::new(false)),
        );
        view.url = Some("https://example.com/sign-in".to_string());
        view.code = Some("ABCD-1234".to_string());
        for (width, height) in [(120, 36), (80, 24), (60, 20)] {
            let area = Rect::new(0, 0, width, height);
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            let shown = buf
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            for expected in ["https://example.com/sign-in", "Code: ABCD-1234"] {
                assert!(shown.contains(expected), "{width}x{height}: {shown}");
            }
            let rows = view.buttons.borrow().clone();
            assert_eq!(
                rows.iter().map(|(_, index)| *index).collect::<Vec<_>>(),
                [0, 1, 2]
            );
        }
    }

    fn chosen(action: ViewAction) -> Option<ConnectionChoice> {
        match action {
            ViewAction::EmitAndClose(ViewEvent::AccountConnectionChoice { choice }) => choice,
            _ => panic!("the question must answer with a connection choice"),
        }
    }

    #[test]
    fn connection_setup_waits_for_one_of_three_explicit_choices() {
        const { assert!(ACCOUNT_SIGN_IN_ENABLED) };
        let mut view = ConnectionSetupView::new(Locale::En);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert!(matches!(view.tick(), ViewAction::None));
        for expected in [
            ConnectionChoice::Account,
            ConnectionChoice::Existing,
            ConnectionChoice::Local,
            ConnectionChoice::Account,
        ] {
            assert_eq!(chosen(view.handle_key(key(KeyCode::Enter))), Some(expected));
            assert!(matches!(
                view.handle_key(key(KeyCode::Tab)),
                ViewAction::Redraw
            ));
        }
        view.handle_key(key(KeyCode::Up));
        view.handle_key(key(KeyCode::Up));
        assert_eq!(
            chosen(view.handle_key(key(KeyCode::Enter))),
            Some(ConnectionChoice::Local)
        );
        assert_eq!(chosen(view.handle_key(key(KeyCode::Esc))), None);
    }

    #[test]
    fn exploring_offline_is_offered_only_when_no_model_is_connected() {
        let area = Rect::new(0, 0, 100, 30);
        let ctrl_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
        for offered in [false, true] {
            let mut view = ConnectionSetupView::new(Locale::En).for_first_connection(offered);
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            let screen = buf
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert_eq!(screen.contains("Ctrl+O"), offered, "{screen}");
            let action = view.handle_key(ctrl_o);
            if offered {
                assert_eq!(chosen(action), Some(ConnectionChoice::Offline));
            } else {
                assert!(matches!(action, ViewAction::None));
            }
        }
    }

    #[test]
    fn first_connection_leads_with_sign_in_and_keeps_agents_separate() {
        for (width, height) in [(40, 12), (60, 16), (80, 24), (116, 48), (140, 40)] {
            for locale in [Locale::En, Locale::De, Locale::ZhHans] {
                let mut view = ConnectionSetupView::new(locale).for_first_connection(true);
                let area = Rect::new(0, 0, width, height);
                let mut buf = Buffer::empty(area);
                view.render(area, &mut buf);
                let rows = view.buttons.borrow().clone();
                let screen = buf
                    .content
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>();
                assert!(rows.len() >= 4, "{width}x{height} {locale:?}: {screen}");
                let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
                for (index, label) in [
                    "ChatGPT / Codex",
                    "xAI / Grok",
                    tr(locale, MessageId::ProviderShowEvery).as_ref(),
                    tr(locale, MessageId::ConnectionSetupAgents).as_ref(),
                ]
                .into_iter()
                .enumerate()
                {
                    let (rect, id) = rows[index];
                    assert_eq!(id, index);
                    let contents = rect
                        .positions()
                        .map(|pos| buf[pos].symbol())
                        .collect::<String>();
                    let words = |text: &str| text.split_whitespace().collect::<String>();
                    assert!(
                        words(&contents).contains(&words(label)),
                        "{width}x{height} {locale:?}: {screen}"
                    );
                    let click = MouseEvent {
                        kind: MouseEventKind::Down(MouseButton::Left),
                        column: rect.x,
                        row: rect.y,
                        modifiers: KeyModifiers::NONE,
                    };
                    assert_eq!(chosen(view.handle_mouse(click)), Some(FIRST_CHOICES[index]));
                    assert_eq!(
                        chosen(view.handle_key(key(KeyCode::Enter))),
                        Some(FIRST_CHOICES[index])
                    );
                    view.handle_key(key(KeyCode::Down));
                }
                assert_eq!(
                    chosen(view.handle_key(key(KeyCode::Enter))),
                    Some(ConnectionChoice::Local)
                );
                view.handle_key(key(KeyCode::Down));
                assert_eq!(
                    chosen(view.handle_key(key(KeyCode::Enter))),
                    Some(ConnectionChoice::Account)
                );
            }
        }
    }

    #[test]
    fn connection_setup_shows_every_choice_on_compact_and_wide_terminals() {
        for (width, height) in [(40, 12), (60, 16), (80, 24), (140, 40)] {
            let mut view = ConnectionSetupView::new(Locale::En);
            let area = Rect::new(0, 0, width, height);
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            let rows = view.buttons.borrow().clone();
            assert_eq!(rows.len(), 3);
            for (rect, index) in rows {
                assert!(rect.height > 0 && rect.bottom() <= area.bottom());
                let line = (rect.left()..rect.right())
                    .map(|x| buf[(x, rect.top())].symbol())
                    .collect::<String>();
                let (label, choice) = [
                    ("Sign in to Codewhale", ConnectionChoice::Account),
                    ("Use an account or API key", ConnectionChoice::Existing),
                    ("Use a model on this computer", ConnectionChoice::Local),
                ][index];
                assert!(line.contains(label), "{width}×{height}: {line}");
                let action = view.handle_mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: rect.x,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                });
                assert_eq!(chosen(action), Some(choice));
            }
        }
    }

    #[test]
    fn connection_setup_shows_each_whole_label_in_a_small_terminal() {
        for locale in [Locale::En, Locale::De] {
            let view = ConnectionSetupView::new(locale);
            let area = Rect::new(0, 0, 40, 12);
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            let rows = view.buttons.borrow().clone();
            assert_eq!(rows.len(), connection_choices().len());
            for (rect, index) in rows {
                let shown = (rect.top()..rect.bottom())
                    .flat_map(|y| (rect.left()..rect.right()).map(move |x| (x, y)))
                    .map(|position| buf[position].symbol())
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join("");
                let label = tr(
                    locale,
                    [
                        MessageId::ConnectionSetupAccount,
                        MessageId::ConnectionSetupExisting,
                        MessageId::ConnectionSetupLocal,
                    ][index],
                )
                .split_whitespace()
                .collect::<Vec<_>>()
                .join("");
                assert!(shown.contains(&label), "{locale:?}: {shown}");
            }
        }
    }
}
