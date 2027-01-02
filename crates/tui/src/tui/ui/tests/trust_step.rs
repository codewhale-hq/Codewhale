use super::*;
use crate::tui::onboarding::trust_directory::TrustChoice;
use crate::tui::paste::{PasteSource, handle_paste};
use crate::tui::ui::trust_step::{handle_key, key_for_overlay, note_drawn};
use codewhale_localization::Locale;
use std::io;

struct TrustRun {
    app: App,
    config: Config,
    _workspace: TempDir,
    _config_path: ConfigPathEnvGuard,
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

impl TrustRun {
    fn new() -> Self {
        let config_path = ConfigPathEnvGuard::new();
        let workspace = TempDir::new().expect("workspace tempdir");
        let mut app = create_test_app();
        app.ui_locale = Locale::En;
        app.workspace = workspace.path().to_path_buf();
        app.onboarding = OnboardingState::TrustDirectory;
        app.onboarding_workspace_trust_gate = false;
        app.onboarding_missing_key_recovery = false;
        app.onboarding_had_trust_step = true;
        app.trust_mode = false;
        app.clear_setup_notice();
        Self {
            app,
            config: Config::default(),
            _workspace: workspace,
            _config_path: config_path,
        }
    }

    fn draw(&mut self) {
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("terminal");
        terminal
            .draw(|frame| {
                crate::tui::ui::render(frame, &mut self.app, &self.config);
            })
            .expect("draw");
        note_drawn(&mut self.app);
    }

    fn shown(&self) -> Instant {
        self.app.trust_question.shown_since.expect("drawn")
    }

    fn press_followed(&mut self, key: KeyEvent, at: Instant, more: bool) -> bool {
        match shell_binding_for_key(&self.app, &key) {
            Some(ShellBindingId::Help) => {
                toggle_help_view(&mut self.app);
                return false;
            }
            Some(ShellBindingId::Settings) => {
                toggle_settings_view(&mut self.app);
                return false;
            }
            _ => {}
        }
        match onboarding_key_route(self.app.onboarding, self.app.view_stack.top_kind(), &key) {
            OnboardingKeyRoute::Quit => true,
            OnboardingKeyRoute::Overlay => {
                assert!(key_for_overlay(&mut self.app, key, at).is_some());
                false
            }
            _ => handle_key(&mut self.app, &self.config, &key, at, || {
                io::Result::Ok(more)
            })
            .expect("handle key"),
        }
    }

    fn press(&mut self, code: KeyCode, at: Instant) -> bool {
        self.press_followed(key(code), at, false)
    }

    fn assert_unanswered(&self, context: &str) {
        assert_eq!(
            self.app.onboarding,
            OnboardingState::TrustDirectory,
            "{context}"
        );
        assert!(!self.app.trust_mode, "{context}");
        assert!(
            codewhale_runtime::config::needs_trust(&self.app.workspace),
            "{context}"
        );
    }

    fn assert_workspace_trusted(&self) {
        assert_ne!(self.app.onboarding, OnboardingState::TrustDirectory);
        assert!(codewhale_runtime::config::is_workspace_trusted(
            &self.app.workspace
        ));
        assert!(!self.app.trust_mode);
        assert!(!self.app.agent_trust_baseline());
    }
}

const PAUSE: Duration = Duration::from_millis(700);

#[test]
fn a_view_over_the_trust_question_takes_every_key() {
    for opener in [KeyCode::F(1), KeyCode::F(2)] {
        for typed in [
            vec![KeyCode::Down, KeyCode::Enter],
            vec![KeyCode::Char('1')],
            vec![KeyCode::Char('2')],
            vec![KeyCode::Char('3')],
            vec![KeyCode::Esc],
        ] {
            let context = format!("{opener:?} {typed:?}");
            let mut run = TrustRun::new();
            run.draw();
            let mut at = run.shown() + PAUSE;
            assert!(!run.press(KeyCode::Down, at));
            at += PAUSE;
            assert!(!run.press(opener, at));
            assert!(!run.app.view_stack.is_empty(), "{context}");
            run.draw();
            for code in typed {
                at += PAUSE;
                assert!(!run.press(code, at), "{context}");
                run.assert_unanswered(&context);
            }
            let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
            assert!(run.press_followed(ctrl_c, at, false), "{context}");

            while !run.app.view_stack.is_empty() {
                run.app.view_stack.pop();
            }
            run.draw();
            assert_eq!(run.app.trust_question.highlight, None, "{context}");
            let at = run.shown() + PAUSE;
            assert!(!run.press(KeyCode::Enter, at));
            run.assert_unanswered(&context);
            assert!(!run.press(KeyCode::Char('1'), at + PAUSE));
            run.assert_workspace_trusted();
        }
    }
}

#[test]
fn any_view_over_the_trust_question_takes_the_key() {
    for kind in [
        ModalKind::Help,
        ModalKind::Config,
        ModalKind::Pager,
        ModalKind::ProviderPicker,
        ModalKind::Approval,
    ] {
        assert_eq!(
            onboarding_key_route(
                OnboardingState::TrustDirectory,
                Some(kind),
                &key(KeyCode::Char('1')),
            ),
            OnboardingKeyRoute::Overlay,
            "{kind:?}"
        );
    }
}

#[test]
fn a_key_that_closes_a_view_cannot_be_followed_by_a_blind_answer() {
    let mut run = TrustRun::new();
    run.draw();
    let at = run.shown() + PAUSE;
    assert!(!run.press(KeyCode::F(1), at));
    assert!(!run.press(KeyCode::Down, at + PAUSE));
    while !run.app.view_stack.is_empty() {
        run.app.view_stack.pop();
    }
    assert!(!run.press(KeyCode::Esc, at + PAUSE * 2));
    assert!(!run.press(KeyCode::Char('1'), at + PAUSE * 3));
    run.assert_unanswered("before the question is drawn again");
}

#[test]
fn keys_typed_before_the_question_was_drawn_do_not_answer_it() {
    for typed in [
        vec![KeyCode::Char('1')],
        vec![KeyCode::Down, KeyCode::Enter],
        vec![KeyCode::Esc],
    ] {
        let context = format!("{typed:?}");
        let mut run = TrustRun::new();
        for code in &typed {
            assert!(!run.press(*code, Instant::now()), "{context}");
        }
        run.assert_unanswered(&context);
        run.draw();
        let early = run
            .shown()
            .checked_sub(Duration::from_millis(1))
            .expect("earlier instant");
        for code in &typed {
            assert!(!run.press(*code, early), "{context}");
        }
        assert_eq!(run.app.trust_question.highlight, None, "{context}");
        run.assert_unanswered(&context);

        let at = run.shown() + PAUSE;
        assert!(!run.press(KeyCode::Down, at));
        assert_eq!(
            run.app.trust_question.highlight,
            Some(TrustChoice::Trust),
            "{context}"
        );
        assert!(!run.press(KeyCode::Enter, at + PAUSE));
        run.assert_workspace_trusted();
    }
}

#[test]
fn released_and_repeated_keys_do_not_answer_the_trust_question() {
    let mut run = TrustRun::new();
    run.draw();
    let mut at = run.shown() + PAUSE;
    assert!(!run.press(KeyCode::Down, at));
    for kind in [KeyEventKind::Release, KeyEventKind::Repeat] {
        for code in [KeyCode::Enter, KeyCode::Char('1'), KeyCode::Esc] {
            at += PAUSE;
            let event = KeyEvent::new_with_kind(code, KeyModifiers::NONE, kind);
            assert!(!run.press_followed(event, at, false));
            run.assert_unanswered(&format!("{kind:?} {code:?}"));
        }
    }
    assert!(run.press(KeyCode::Esc, at + PAUSE));
}

#[test]
fn a_key_held_since_the_previous_step_does_not_answer_the_trust_question() {
    for (first, gap) in [(20, 30), (400, 90), (550, 120)] {
        let mut run = TrustRun::new();
        run.draw();
        let mut at = run.shown() + Duration::from_millis(first);
        for _ in 0..40 {
            assert!(!run.press(KeyCode::Char('1'), at));
            run.assert_unanswered(&format!("repeats every {gap} ms"));
            at += Duration::from_millis(gap);
        }
        assert!(!run.press(KeyCode::Char('1'), at + PAUSE));
        run.assert_workspace_trusted();
    }
}

#[test]
fn a_bracketed_paste_on_the_trust_question_goes_nowhere() {
    let mut run = TrustRun::new();
    run.draw();
    for text in ["fixture-key-123", "1", "1\n", ""] {
        handle_paste(&mut run.app, PasteSource::Terminal(text));
    }
    handle_paste(&mut run.app, PasteSource::Shortcut);
    handle_paste(&mut run.app, PasteSource::ReleaseOnly);
    assert!(run.app.input.is_empty());
    assert!(run.app.pending_paste.is_none());
    assert_eq!(run.app.trust_question.highlight, None);
    run.assert_unanswered("bracketed paste");
}

#[test]
fn a_paste_that_arrives_as_keys_does_not_answer_the_trust_question() {
    for pasted in ["1fixture2key3\n", "fixture-key-123\n", "123", "2\n"] {
        let mut run = TrustRun::new();
        run.draw();
        let start = run.shown() + PAUSE;
        assert!(!run.press(KeyCode::Down, start));
        let mut at = start + PAUSE;
        let last = pasted.chars().count() - 1;
        for (index, ch) in pasted.chars().enumerate() {
            let code = if ch == '\n' {
                KeyCode::Enter
            } else {
                KeyCode::Char(ch)
            };
            assert!(
                !run.press_followed(key(code), at, index < last),
                "{pasted:?}"
            );
            run.assert_unanswered(pasted);
            at += Duration::from_millis(5);
        }
        assert!(run.app.input.is_empty(), "{pasted:?}");
        assert!(!run.press(KeyCode::Char('1'), at + PAUSE));
        run.assert_workspace_trusted();
    }
}

#[test]
fn text_right_behind_a_key_is_seen_and_kept() {
    let start = Instant::now();
    let until = start + Duration::from_millis(50);

    let (pump, _old, fresh) = restarted_pump_with_senders();
    let mut pending = VecDeque::new();
    fresh
        .send(key_message('b', start + Duration::from_millis(5)))
        .expect("send");
    assert!(text_follows(&pump, &mut pending, until).expect("read input"));
    assert_eq!(pending_key_chars(&pending), "b");

    let (pump, _old, fresh) = restarted_pump_with_senders();
    let mut pending = VecDeque::new();
    fresh
        .send(key_message('b', start + Duration::from_millis(80)))
        .expect("send");
    assert!(!text_follows(&pump, &mut pending, until).expect("read input"));
    assert_eq!(pending_key_chars(&pending), "b");
}

#[test]
fn a_plain_route_summary_gives_way_to_the_saved_default() {
    for locale in [Locale::En, Locale::ZhHans] {
        let _home = SettingsHomeGuard::new();
        let mut app = create_test_app();
        app.ui_locale = locale;
        app.onboarding = OnboardingState::Provider;
        app.set_provider_identity(ProviderKind::Ollama, ProviderKind::Ollama.as_str());
        app.set_model_selection("fixture-local:tag".to_string());
        app.show_route_receipt("Provider: ollama via localhost", StatusToastLevel::Info);

        complete_provider_picker_onboarding(&mut app, ProviderKind::Ollama);

        let expected = app
            .tr(MessageId::RouteSaveRememberedDefault)
            .replace("{route}", "Ollama · fixture-local:tag");
        let notice = app.setup_notice().expect("receipt");
        assert_eq!(notice.text, expected);
        assert_eq!(notice.level, StatusToastLevel::Success);
    }
}

#[test]
fn a_problem_from_the_provider_step_stays_on_the_trust_question() {
    for level in [StatusToastLevel::Warning, StatusToastLevel::Error] {
        let _home = SettingsHomeGuard::new();
        let mut app = create_test_app();
        app.onboarding = OnboardingState::Provider;
        app.set_provider_identity(ProviderKind::Ollama, ProviderKind::Ollama.as_str());
        app.set_model_selection("fixture-local:tag".to_string());
        app.show_route_receipt("Example problem.", level);

        complete_provider_picker_onboarding(&mut app, ProviderKind::Ollama);

        let notice = app.setup_notice().expect("receipt");
        assert_eq!(notice.text, "Example problem.");
        assert_eq!(notice.level, level);
    }
}

#[test]
fn trust_directory_completion_advances_to_ready() {
    let _guard = ConfigPathEnvGuard::new();
    let tmpdir = TempDir::new().expect("workspace tempdir");
    let mut app = create_test_app();
    app.workspace = tmpdir.path().to_path_buf();
    app.onboarding = OnboardingState::TrustDirectory;
    app.onboarding_workspace_trust_gate = false;
    app.onboarding_missing_key_recovery = false;
    app.onboarding_had_trust_step = true;
    app.trust_mode = false;
    let enter_hint = app.tr(MessageId::OnboardTrustEnterHint).into_owned();
    app.show_onboarding_notice(enter_hint.clone(), StatusToastLevel::Info);
    assert!(
        app.status_toasts
            .iter()
            .any(|toast| toast.text == enter_hint),
        "the invalid Enter hint should reproduce in the activity-toast queue"
    );

    complete_trust_directory_onboarding(&mut app, &Config::default())
        .expect("trust completion should succeed");

    assert!(!app.trust_mode);
    assert!(!app.agent_trust_baseline());
    assert!(codewhale_runtime::config::is_workspace_trusted(
        &app.workspace
    ));
    assert_eq!(app.onboarding, OnboardingState::Ready);
    assert!(app.runtime_services.hook_executor.is_some());
    assert!(app.setup_notice().is_none());
    assert!(
        app.status_toasts
            .iter()
            .all(|toast| toast.text != enter_hint),
        "successful trust must retire the invalid Enter hint before the composer"
    );
}

#[test]
fn trust_directory_continue_untrusted_advances_without_recording_trust() {
    let _guard = ConfigPathEnvGuard::new();
    let tmpdir = TempDir::new().expect("workspace tempdir");
    let mut app = create_test_app();
    app.workspace = tmpdir.path().to_path_buf();
    app.onboarding = OnboardingState::TrustDirectory;
    app.onboarding_workspace_trust_gate = false;
    app.onboarding_missing_key_recovery = false;
    app.onboarding_had_trust_step = true;
    app.trust_mode = false;

    continue_without_trusting_directory(&mut app);

    assert!(!app.trust_mode);
    assert_eq!(app.onboarding, OnboardingState::Ready);
    assert!(
        codewhale_runtime::config::needs_trust(&app.workspace),
        "declining trust must not write a trusted marker"
    );
    let notice = app
        .setup_notice()
        .map(|notice| notice.text.as_str())
        .expect("restricted-mode notice");
    assert!(
        notice.contains("without workspace trust") || notice.contains("restricted"),
        "unexpected notice: {notice}"
    );
}

#[test]
fn trust_completion_during_missing_key_recovery_advances_to_ready() {
    let _guard = ConfigPathEnvGuard::new();
    let tmpdir = TempDir::new().expect("workspace tempdir");
    let mut app = create_test_app();
    app.workspace = tmpdir.path().to_path_buf();
    app.onboarding = OnboardingState::TrustDirectory;
    app.onboarding_workspace_trust_gate = false;
    app.onboarding_missing_key_recovery = true;
    app.trust_mode = false;

    complete_trust_directory_onboarding(&mut app, &Config::default())
        .expect("trust completion should succeed");

    assert_eq!(app.onboarding, OnboardingState::Ready);
}
