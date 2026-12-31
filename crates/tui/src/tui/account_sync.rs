use std::cell::Cell;
use std::sync::{Arc, Mutex};

use codewhale_account_cli::settings_sync::{
    BackgroundSync, SyncNews, answer_question, apply_waiting, changes_are_waiting,
    check_in_background,
};
use codewhale_engine::account_settings::{ThisComputer, remember_saved_model};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_runtime::config::{Config, home_config_path};
use codewhale_runtime::settings::Settings;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Paragraph, Widget, Wrap};

use crate::tui::app::{App, OnboardingState, StatusToastLevel};
use crate::tui::views::rounded::render_rounded_modal;
use crate::tui::views::{ModalKind, ModalView, ViewAction, ViewEvent, centered_modal_area};

const NOTICE_MS: u64 = 12_000;
const TURN_OFF: &str = "codewhale account sync off";
const PULL: &str = "codewhale account pull";

#[derive(Default)]
struct Report {
    turned_on: bool,
    found: Option<BackgroundSync>,
}

type Mailbox = Arc<Mutex<Option<Report>>>;

#[derive(Default)]
enum Stage {
    #[default]
    NotStarted,
    Checking(Mailbox),
    Waiting(String),
    Asking(String),
    Done,
}

#[derive(Default)]
pub struct AccountSync {
    stage: Stage,
}

impl AccountSync {
    pub(crate) fn account_changed(&mut self) {
        self.stage = Stage::NotStarted;
    }
}

pub(crate) fn launch_config(cli: &crate::Cli) -> anyhow::Result<Config> {
    let profile = crate::effective_config_profile(cli);
    if let Err(error) =
        apply_before_a_new_conversation(cli, |computer| apply_waiting(profile.as_deref(), computer))
    {
        tracing::debug!(%error, "account settings were not applied at launch");
    }
    crate::load_config_from_cli(cli)
}

fn apply_before_a_new_conversation(
    cli: &crate::Cli,
    apply: impl FnOnce(&ThisComputer) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    let computer = ThisComputer::new(cli.config.as_deref())?;
    if !changes_are_waiting(&computer)? || reopens_a_conversation(cli) {
        return Ok(false);
    }
    apply(&computer)
}

fn reopens_a_conversation(cli: &crate::Cli) -> bool {
    if cli.resume.is_some() || cli.continue_session {
        return true;
    }
    if cli.fresh || cli.role.is_some() || !cli.prompt.is_empty() {
        return false;
    }
    let reopens = Settings::load_persisted_read_only().is_ok_and(|saved| saved.session_auto_resume);
    crate::resolve_auto_resume(&crate::resolve_workspace(cli), reopens)
        .0
        .is_some()
}

pub(crate) fn remember_pick<T>(saved: anyhow::Result<T>) -> anyhow::Result<T> {
    if saved.is_ok() {
        remember_saved_model(home_config_path().as_deref());
    }
    saved
}

fn nothing_else_is_asking(app: &App) -> bool {
    !app.redaction_gate
        && app.onboarding == OnboardingState::None
        && app.view_stack.is_empty()
        && app.pending_user_input_prompt.is_none()
}

fn good_moment_to_ask(app: &App) -> bool {
    nothing_else_is_asking(app)
        && !app.onboarding_needs_api_key
        && app.guidance.available()
        && app.turn_counter > 0
        && app.runtime_turn_status.as_deref() == Some("completed")
        && !app.is_loading
        && app.input.is_empty()
        && app.queued_messages.is_empty()
        && !app.turn_error_posted
}

pub(crate) fn tick(app: &mut App, config: &Config) {
    match std::mem::take(&mut app.account_sync.stage) {
        Stage::NotStarted if cfg!(test) => {}
        Stage::NotStarted if nothing_else_is_asking(app) => {
            start(app, config, |profile, computer| Report {
                turned_on: false,
                found: check_in_background(profile, computer).unwrap_or_default(),
            });
        }
        Stage::Checking(mailbox) => {
            let finished = Arc::strong_count(&mailbox) == 1;
            let report = mailbox.lock().ok().and_then(|mut slot| slot.take());
            match report {
                Some(report) => receive(app, report),
                None if finished => app.account_sync.stage = Stage::Done,
                None => app.account_sync.stage = Stage::Checking(mailbox),
            }
        }
        Stage::Waiting(account) if good_moment_to_ask(app) => {
            app.guidance.spend();
            app.view_stack.push(AccountSyncView::new(app.ui_locale));
            app.account_sync.stage = Stage::Asking(account);
            app.needs_redraw = true;
        }
        stage => app.account_sync.stage = stage,
    }
}

fn start(
    app: &mut App,
    config: &Config,
    work: impl FnOnce(Option<&str>, &ThisComputer) -> Report + Send + 'static,
) {
    let mailbox = Mailbox::default();
    let delivery = Arc::clone(&mailbox);
    let profile = config.account_profile.clone();
    let config_path = config.loaded_config_path.clone();
    let spawned = std::thread::Builder::new()
        .name("cw-account-settings".into())
        .spawn(move || {
            let report = ThisComputer::new(config_path.as_deref())
                .map(|computer| work(profile.as_deref(), &computer))
                .unwrap_or_default();
            if let Ok(mut slot) = delivery.lock() {
                *slot = Some(report);
            }
        });
    app.account_sync.stage = if spawned.is_ok() {
        Stage::Checking(mailbox)
    } else {
        Stage::Done
    };
}

fn receive(app: &mut App, report: Report) {
    app.account_sync.stage = Stage::Done;
    if report.turned_on {
        let notice = app
            .tr(MessageId::AccountSyncOn)
            .replace("{command}", TURN_OFF);
        app.push_status_toast(notice, StatusToastLevel::Success, Some(NOTICE_MS));
    }
    match report.found {
        Some(BackgroundSync::Ask { account }) => app.account_sync.stage = Stage::Waiting(account),
        Some(BackgroundSync::Done(news)) => tell(app, news),
        None => {}
    }
    app.needs_redraw = true;
}

fn tell(app: &mut App, news: SyncNews) {
    if news.waiting {
        let notice = app.tr(MessageId::AccountSyncNextLaunch).to_string();
        app.push_status_toast(notice, StatusToastLevel::Info, Some(NOTICE_MS));
    }
    if let Some(offered) = news.offered {
        let notice = app
            .tr(MessageId::AccountSyncOtherProvider)
            .replace("{command}", PULL)
            .replace("{provider}", &offered.provider)
            .replace("{model}", &offered.model);
        app.push_status_toast(notice, StatusToastLevel::Info, Some(NOTICE_MS));
    }
    if news.disagree {
        let notice = app
            .tr(MessageId::AccountSyncDiffers)
            .replace("{command}", PULL);
        app.push_status_toast(notice, StatusToastLevel::Info, Some(NOTICE_MS));
    }
}

pub(crate) fn answer(app: &mut App, config: &Config, yes: bool) {
    let Stage::Asking(account) = std::mem::take(&mut app.account_sync.stage) else {
        app.account_sync.stage = Stage::Done;
        return;
    };
    start(app, config, move |profile, computer| {
        let turned_on = answer_question(computer, &account, yes).unwrap_or_default();
        Report {
            turned_on,
            found: turned_on
                .then(|| check_in_background(profile, computer).unwrap_or_default())
                .flatten(),
        }
    });
    app.needs_redraw = true;
}

const YES: usize = 0;
const NOT_NOW: usize = 1;

struct AccountSyncView {
    locale: Locale,
    buttons: Cell<[Rect; 2]>,
    selected: usize,
}

impl AccountSyncView {
    fn new(locale: Locale) -> Self {
        Self {
            locale,
            buttons: Cell::new([Rect::default(); 2]),
            selected: NOT_NOW,
        }
    }

    fn choose(button: usize) -> ViewAction {
        ViewAction::EmitAndClose(ViewEvent::AccountSyncAnswered(button == YES))
    }
}

impl ModalView for AccountSyncView {
    fn kind(&self) -> ModalKind {
        ModalKind::AccountSync
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.kind != KeyEventKind::Press {
            return ViewAction::None;
        }
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => Self::choose(self.selected),
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                self.selected = 1 - self.selected;
                ViewAction::None
            }
            KeyCode::Esc => Self::choose(NOT_NOW),
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        let target = self
            .buttons
            .get()
            .iter()
            .position(|rect| crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(*rect)));
        match (mouse.kind, target) {
            (MouseEventKind::Down(MouseButton::Left), Some(button)) => Self::choose(button),
            _ => ViewAction::None,
        }
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        centered_modal_area(area, 64, 10, 32, 7)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let inner = render_rounded_modal(
            area,
            self.occupied_region(area),
            buf,
            tr(self.locale, MessageId::AccountSyncTitle),
            None,
            true,
        );
        Paragraph::new(tr(self.locale, MessageId::AccountSyncBody))
            .style(Style::default().fg(palette::TEXT_SOFT))
            .wrap(Wrap { trim: true })
            .render(
                Rect::new(
                    inner.x,
                    inner.y,
                    inner.width,
                    inner.height.saturating_sub(1),
                ),
                buf,
            );
        let width = inner.width.saturating_sub(1) / 2;
        let height = u16::from(inner.height > 0);
        let y = inner.bottom().saturating_sub(1);
        let buttons = [
            Rect::new(inner.x, y, width, height),
            Rect::new(inner.x + width + 1, y, width, height),
        ];
        self.buttons.set(buttons);
        for (index, id) in [MessageId::AccountSyncYes, MessageId::AccountSyncNotNow]
            .into_iter()
            .enumerate()
        {
            let style = if self.selected == index {
                codewhale_tui_kit::menu_style::selected_row_style()
            } else {
                Style::default()
                    .bg(palette::SURFACE_ELEVATED)
                    .fg(palette::TEXT_PRIMARY)
            };
            Paragraph::new(tr(self.locale, id))
                .centered()
                .style(style)
                .render(buttons[index], buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::guidance::Guidance;
    use crossterm::event::KeyModifiers;

    fn app() -> App {
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(std::path::PathBuf::from(".")),
        );
        app.view_stack = crate::tui::views::ViewStack::new();
        app.guidance = Guidance::new(true);
        app.onboarding = OnboardingState::None;
        app.onboarding_needs_api_key = false;
        app.turn_error_posted = false;
        app.status_toasts.clear();
        app
    }

    fn with_history(app: &mut App) {
        app.api_messages = codewhale_runtime::prompt_zones::AppendLog::from_messages(vec![
            codewhale_models::Message {
                role: codewhale_models::Role::User,
                content: Vec::new(),
            },
        ]);
    }

    fn after_first_request(app: &mut App) {
        with_history(app);
        app.turn_counter = 1;
        app.runtime_turn_status = Some("completed".into());
    }

    fn waiting(app: &mut App) {
        receive(
            app,
            Report {
                turned_on: false,
                found: Some(BackgroundSync::Ask {
                    account: "account-hash".into(),
                }),
            },
        );
    }

    fn asked(app: &App) -> bool {
        app.view_stack.top_kind() == Some(ModalKind::AccountSync)
    }

    fn press(view: &mut AccountSyncView, code: KeyCode) -> ViewAction {
        view.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn the_question_waits_for_a_quiet_moment_and_is_asked_once() {
        let config = Config::default();
        let mut app = app();
        waiting(&mut app);
        tick(&mut app, &config);
        assert!(!asked(&app), "never on the first screen");

        after_first_request(&mut app);
        for state in [
            OnboardingState::Provider,
            OnboardingState::TrustDirectory,
            OnboardingState::Welcome,
        ] {
            app.onboarding = state;
            tick(&mut app, &config);
            assert!(!asked(&app), "never during {state:?}");
        }
        app.onboarding = OnboardingState::None;

        app.is_loading = true;
        tick(&mut app, &config);
        assert!(!asked(&app), "never while a request runs");
        app.is_loading = false;

        app.input = "half a sentence".into();
        tick(&mut app, &config);
        assert!(!asked(&app), "never over something being typed");
        app.input.clear();

        tick(&mut app, &config);
        assert!(asked(&app));
        app.view_stack.pop();
        tick(&mut app, &config);
        assert!(!asked(&app), "one question, once");
    }

    #[test]
    fn a_reopened_conversation_is_not_a_finished_request() {
        let config = Config::default();
        let mut app = app();
        waiting(&mut app);
        with_history(&mut app);
        tick(&mut app, &config);
        assert!(!asked(&app), "never on the first screen of a saved session");

        app.turn_counter = 1;
        for status in ["in_progress", "failed", "interrupted"] {
            app.runtime_turn_status = Some(status.into());
            tick(&mut app, &config);
            assert!(!asked(&app), "never after {status}");
        }
        app.runtime_turn_status = Some("completed".into());
        tick(&mut app, &config);
        assert!(asked(&app));
    }

    #[test]
    fn the_question_never_covers_a_redaction_check() {
        let config = Config::default();
        let mut app = app();
        after_first_request(&mut app);
        waiting(&mut app);
        app.redaction_gate = true;
        tick(&mut app, &config);
        assert!(!asked(&app));
        app.redaction_gate = false;
        tick(&mut app, &config);
        assert!(asked(&app));
    }

    #[test]
    fn waiting_changes_stay_away_from_a_reopened_conversation() {
        use clap::Parser as _;
        use codewhale_engine::session_manager::{
            SessionManager, create_saved_session_with_id_and_mode,
        };

        let home = crate::test_support::SealedHome::new();
        let workspace = tempfile::tempdir().unwrap();
        let launch = |words: &[&str]| {
            let mut argv = vec![
                "codewhale",
                "--workspace",
                workspace.path().to_str().unwrap(),
            ];
            argv.extend(words);
            reopens_a_conversation(&crate::Cli::try_parse_from(argv).unwrap())
        };
        assert!(launch(&["--resume", "abc"]));
        assert!(launch(&["--continue"]));
        assert!(!launch(&[]));

        std::fs::write(
            home.codewhale_home().join("settings.toml"),
            "session_auto_resume = true\n",
        )
        .unwrap();
        assert!(!launch(&[]), "nothing to reopen yet");
        let message = codewhale_models::Message {
            role: codewhale_models::Role::User,
            content: vec![codewhale_models::ContentBlock::Text {
                text: "hello".into(),
                cache_control: None,
            }],
        };
        SessionManager::default_location()
            .unwrap()
            .save_session(&create_saved_session_with_id_and_mode(
                "earlier".into(),
                &[message],
                "deepseek-flash",
                workspace.path(),
                12,
                None,
                Some("agent"),
            ))
            .unwrap();
        assert!(launch(&[]));
        assert!(!launch(&["--fresh"]));
        assert!(!launch(&["--prompt", "do this"]));
    }

    #[test]
    fn a_launch_applies_waiting_changes_only_before_a_new_conversation() {
        use clap::Parser as _;

        let home = crate::test_support::SealedHome::new();
        let workspace = tempfile::tempdir().unwrap();
        let applied = |words: &[&str]| {
            let mut argv = vec![
                "codewhale",
                "--workspace",
                workspace.path().to_str().unwrap(),
            ];
            argv.extend(words);
            let mut called = false;
            apply_before_a_new_conversation(&crate::Cli::try_parse_from(argv).unwrap(), |_| {
                called = true;
                Ok(true)
            })
            .unwrap();
            called
        };
        assert!(!applied(&[]), "nothing is waiting");
        std::fs::write(
            home.codewhale_home().join("settings.sync.json"),
            r#"{"version":1,"consent":"on","waiting":{"before":{},"after":{"language":"fr"}}}"#,
        )
        .unwrap();
        assert!(applied(&[]));
        assert!(!applied(&["--resume", "abc"]));
        assert!(!applied(&["--continue"]));
    }

    #[test]
    fn the_question_shares_the_one_hint_allowance() {
        let mut app = app();
        after_first_request(&mut app);
        waiting(&mut app);
        app.guidance.spend();
        tick(&mut app, &Config::default());
        assert!(!asked(&app));
    }

    #[test]
    fn nothing_found_means_nothing_shown() {
        let mut app = app();
        after_first_request(&mut app);
        receive(&mut app, Report::default());
        tick(&mut app, &Config::default());
        assert!(!asked(&app));
        assert!(app.status_toasts.is_empty());
    }

    #[test]
    fn a_provider_change_is_only_mentioned() {
        let mut app = app();
        receive(
            &mut app,
            Report {
                turned_on: false,
                found: Some(BackgroundSync::Done(SyncNews {
                    waiting: false,
                    offered: Some(codewhale_account_cli::settings_sync::SyncedModel {
                        provider: "zai".into(),
                        model: "GLM-5.2".into(),
                    }),
                    disagree: false,
                })),
            },
        );
        let notice = &app.status_toasts.back().expect("one notice").text;
        assert!(notice.contains("GLM-5.2") && notice.contains("zai") && notice.contains(PULL));
    }

    #[test]
    fn stray_keys_never_turn_sync_on() {
        let mut view = AccountSyncView::new(Locale::En);
        for code in [KeyCode::Char('y'), KeyCode::Char('n'), KeyCode::Char(' ')] {
            assert!(matches!(press(&mut view, code), ViewAction::None));
        }
        assert!(matches!(
            press(&mut view, KeyCode::Enter),
            ViewAction::EmitAndClose(ViewEvent::AccountSyncAnswered(false))
        ));
        assert!(matches!(
            press(&mut view, KeyCode::Esc),
            ViewAction::EmitAndClose(ViewEvent::AccountSyncAnswered(false))
        ));
        press(&mut view, KeyCode::Tab);
        assert!(matches!(
            press(&mut view, KeyCode::Enter),
            ViewAction::EmitAndClose(ViewEvent::AccountSyncAnswered(true))
        ));
    }

    #[test]
    fn the_whole_question_fits_in_every_language() {
        for locale in Locale::shipped() {
            let view = AccountSyncView::new(*locale);
            let area = Rect::new(0, 0, 80, 24);
            let inner_width = view.occupied_region(area).width.saturating_sub(4);
            let lines = Paragraph::new(tr(*locale, MessageId::AccountSyncBody))
                .wrap(Wrap { trim: true })
                .line_count(inner_width);
            assert!(lines <= 6, "{}: {lines} lines", locale.tag());
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            let button = view.buttons.get()[YES];
            for id in [MessageId::AccountSyncYes, MessageId::AccountSyncNotNow] {
                let width = unicode_width::UnicodeWidthStr::width(tr(*locale, id).as_ref());
                assert!(width <= usize::from(button.width), "{}", locale.tag());
            }
        }
    }
}
