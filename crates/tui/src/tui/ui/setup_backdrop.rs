use super::frame::render_shell;
use super::*;
use crate::tui::app::StatusToast;
use crate::tui::onboarding::trust_directory;
use crate::tui::views::ModalThemeScope;
use crate::tui::views::setup_window::{SetupNotice, Tone};

pub(crate) fn render(f: &mut Frame, app: &mut App, config: &Config) -> Option<(u16, u16)> {
    let asks_for_trust = app.onboarding == OnboardingState::TrustDirectory;
    if !asks_for_trust && (app.redaction_gate || !app.view_stack.shows_setup_window()) {
        return render_shell(f, app, config);
    }
    app.prune_expired_status_toasts(Instant::now());
    let message_held = message_waits_for_connection(app, config);
    let notice = window_notice(app);
    if asks_for_trust {
        render_trust(f, app, config, notice);
        return None;
    }
    app.view_stack.hand_setup_notice(notice, message_held);
    render_behind(f, app, config)
}

pub(crate) fn trust_question_has_the_screen(app: &App) -> bool {
    app.onboarding == OnboardingState::TrustDirectory && app.view_stack.is_empty()
}

fn render_trust(f: &mut Frame, app: &mut App, config: &Config, notice: Option<SetupNotice>) {
    let views = std::mem::take(&mut app.view_stack);
    render_behind(f, app, config);
    app.view_stack = views;
    let area = f.area();
    let ocean =
        crate::tui::ocean::OceanColumn::still_room(area, &app.ui_theme, app.viewport.ocean_caps);
    let _theme = ModalThemeScope::with_ocean(Some(app.ui_theme), ocean, app.viewport.ocean_caps);
    let question = trust_directory::window(app, notice.as_ref());
    let hits =
        question.render_with_details(area, f.buffer_mut(), &mut app.trust_question.details_page);
    app.trust_question.controls_visible = area.width >= 8 && hits.rows.len() == 3;
    if !app.view_stack.is_empty() {
        app.view_stack
            .set_focus_texture(app.focus_texture, app.ui_theme);
        app.view_stack.set_locale(app.ui_locale);
        app.view_stack.render(area, f.buffer_mut());
    }
}

fn render_behind(f: &mut Frame, app: &mut App, config: &Config) -> Option<(u16, u16)> {
    let onboarding = app.onboarding;
    let in_setup = onboarding != OnboardingState::None;
    let reveal = app.launch.mark_reveal_started_at;
    let notices = take_setup_notices(app);
    if in_setup {
        app.launch.mark_reveal_started_at =
            Instant::now().checked_sub(codewhale_ratatui::whale_motion::arrival::DURATION);
        if !app.redaction_gate {
            app.onboarding = OnboardingState::None;
        }
    }
    let cursor = render_shell(f, app, config);
    if in_setup {
        app.onboarding = onboarding;
        app.launch.mark_reveal_started_at = reveal;
    }
    for (index, notice) in notices {
        let index = index.min(app.status_toasts.len());
        app.status_toasts.insert(index, notice);
    }
    cursor.filter(|_| !in_setup)
}

fn take_setup_notices(app: &mut App) -> Vec<(usize, StatusToast)> {
    let (setup, others): (Vec<_>, Vec<_>) = std::mem::take(&mut app.status_toasts)
        .into_iter()
        .enumerate()
        .partition(|(_, notice)| notice.is_setup_notice());
    app.status_toasts = others.into_iter().map(|(_, notice)| notice).collect();
    setup
}

fn message_waits_for_connection(app: &App, config: &Config) -> bool {
    let input = app.input.trim();
    app.onboarding == OnboardingState::Provider
        && !input.is_empty()
        && !looks_like_slash_command_input(input)
        && matches!(shell_command_from_bang_input(input), Ok(None))
        && !should_intercept_memory_quick_add(config, input)
}

fn window_notice(app: &App) -> Option<SetupNotice> {
    let latest = app.setup_notice().map(|notice| SetupNotice {
        tone: match notice.level {
            StatusToastLevel::Error => Tone::Error,
            StatusToastLevel::Warning => Tone::Warning,
            _ => Tone::Normal,
        },
        text: notice.text.clone(),
    });
    if latest.as_ref().is_some_and(SetupNotice::is_problem) {
        return latest;
    }
    let refused = app
        .onboarding_key_rejected
        .as_ref()
        .filter(|_| app.onboarding == OnboardingState::Provider)
        .map(|text| SetupNotice {
            tone: Tone::Error,
            text: text.clone(),
        });
    refused.or(latest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::provider_picker::ProviderPickerView;
    use crate::tui::shell_key_routing::ShellBindingId;
    use crate::tui::ui::event_loop::shell_binding_for_key;
    use crate::tui::views::setup_window::WINDOW_WIDTH;
    use codewhale_config::ProviderKind;
    use codewhale_localization::Locale;

    const SIZES: [(u16, u16); 3] = [(120, 36), (80, 24), (60, 20)];

    fn first_run() -> App {
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(PathBuf::from(".")),
            &Config::default(),
        );
        app.ui_locale = Locale::En;
        app.onboarding = OnboardingState::Provider;
        app.onboarding_needs_api_key = true;
        app.launch.visible = true;
        app
    }

    fn drawn(app: &mut App, (width, height): (u16, u16)) -> ratatui::buffer::Buffer {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(width, height)).expect("terminal");
        terminal
            .draw(|frame| {
                render(frame, app, &Config::default());
            })
            .expect("draw");
        terminal.backend().buffer().clone()
    }

    fn words(buf: &ratatui::buffer::Buffer) -> String {
        let width = WINDOW_WIDTH.min(buf.area.width);
        let left = (buf.area.width - width) / 2;
        buf.area
            .positions()
            .filter(|position| (left..left + width).contains(&position.x))
            .map(|position| buf[position].symbol())
            .collect::<String>()
            .split(|ch: char| ch.is_whitespace() || matches!(ch, '│' | '▌' | '▐'))
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_typed_message_is_said_to_be_saved_once_inside_the_first_window() {
        for size in SIZES {
            let mut app = first_run();
            app.input = "explain this folder".to_string();
            let held = app.tr(MessageId::ConnectionMessageHeld).into_owned();
            app.show_onboarding_notice(held.clone(), StatusToastLevel::Info);
            open_connection_question(&mut app);
            let shown = words(&drawn(&mut app, size));
            assert_eq!(
                shown.matches("Your message is saved.").count(),
                1,
                "{shown}"
            );
            assert!(
                shown.contains("How do you want to connect a model?"),
                "{shown}"
            );

            app.clear_setup_notice();
            app.onboarding_key_rejected = Some("That key did not work.".to_string());
            let shown = words(&drawn(&mut app, size));
            assert_eq!(
                shown.matches("Your message is saved.").count(),
                1,
                "{shown}"
            );
            assert_eq!(
                shown.matches("That key did not work.").count(),
                1,
                "{shown}"
            );

            app.input.clear();
            let shown = words(&drawn(&mut app, size));
            assert!(!shown.contains("Your message is saved."), "{shown}");
        }
    }

    #[test]
    fn drawing_the_first_screen_behind_changes_no_setup_state() {
        let mut app = first_run();
        app.show_onboarding_notice("Example notice.", StatusToastLevel::Warning);
        app.push_status_toast("Example receipt.", StatusToastLevel::Info, None);
        let order = |app: &App| {
            app.status_toasts
                .iter()
                .map(|notice| notice.text.clone())
                .collect::<Vec<_>>()
        };
        let before = order(&app);
        let reveal = app.launch.mark_reveal_started_at;
        open_connection_question(&mut app);
        let buf = drawn(&mut app, (120, 36));
        assert_eq!(app.onboarding, OnboardingState::Provider);
        assert_eq!(app.launch.mark_reveal_started_at, reveal);
        assert_eq!(order(&app), before);
        assert!(
            buf.area
                .positions()
                .any(|position| position.x < 20 && buf[position].symbol() != " "),
            "the first screen stays visible beside the window"
        );
        assert_eq!(words(&buf).matches("Example notice.").count(), 1);
    }

    #[test]
    fn a_refused_key_is_explained_once() {
        let config = Config::default();
        for size in SIZES {
            let mut app = first_run();
            let plain = app
                .tr(MessageId::ProviderKeyRejected)
                .replace("{provider}", "OpenRouter");
            let picker = ProviderPickerView::new_for_key_entry_with_error(
                ProviderKind::Deepseek,
                &config.test_identity_for_kind(ProviderKind::Openrouter),
                &config,
                None,
                format!("{plain} (openrouter.ai)"),
            )
            .expect("the provider has a row");
            app.view_stack.push(picker);
            app.show_route_receipt(plain, StatusToastLevel::Error);
            let shown = words(&drawn(&mut app, size));
            assert_eq!(
                shown.matches("did not accept this key").count(),
                1,
                "{shown}"
            );

            app.view_stack
                .handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
            let shown = words(&drawn(&mut app, size));
            assert!(!shown.contains("did not accept this key"), "{shown}");
        }
    }

    #[test]
    fn f1_belongs_to_the_key_page_only_while_it_has_more_to_show() {
        let config = Config::default();
        let help = KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE);
        let mut app = first_run();
        app.view_stack.push(ProviderPickerView::new_for_onboarding(
            ProviderKind::Deepseek,
            None,
            &config,
            None,
        ));
        assert!(!app.view_stack.key_page_has_more_help());
        let on_the_list = shell_binding_for_key(&app, &help);

        app.view_stack.pop();
        let picker = ProviderPickerView::new_for_key_entry_with_error(
            ProviderKind::Deepseek,
            &config.test_identity_for_kind(ProviderKind::Novita),
            &config,
            None,
            "Example reason.".to_string(),
        )
        .expect("the provider has a row");
        app.view_stack.push(picker);
        assert!(app.view_stack.key_page_has_more_help());
        assert_eq!(shell_binding_for_key(&app, &help), None);
        assert_eq!(on_the_list, Some(ShellBindingId::Help));
    }

    #[test]
    fn the_trust_question_draws_over_the_first_screen_and_owns_the_pointer() {
        for size in SIZES {
            let mut app = first_run();
            app.onboarding = OnboardingState::TrustDirectory;
            let shown = words(&drawn(&mut app, size));
            for expected in [
                "Trust this folder?",
                "tools can also reach files outside it.",
                "Hooks and MCP servers still need your approval.",
                "1 Trust and continue",
                "2 Continue without trusting",
                "3 Quit Codewhale",
            ] {
                assert!(shown.contains(expected), "{size:?} {expected}: {shown}");
            }
            assert!(!shown.contains("Enter continue"), "{shown}");
            assert!(trust_question_has_the_screen(&app));
            assert_eq!(app.onboarding, OnboardingState::TrustDirectory);
        }
    }
}
