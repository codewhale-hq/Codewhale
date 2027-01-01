//! Workspace trust prompt for onboarding.
//!
//! One decision: trust the instructions and files in this folder, or
//! continue without trust. Trusting a workspace is a security boundary and
//! must never happen by reflex: 1 · 2 · 3 answer directly, and Enter answers
//! only after the arrow keys have highlighted a choice.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::tui::app::{App, StatusToastLevel};
use crate::tui::views::ActionHint;
use crate::tui::views::setup_window::{SetupNotice, SetupRow, SetupText, SetupWindow, Tone};
use codewhale_localization::MessageId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrustChoice {
    Trust,
    ContinueUntrusted,
    Quit,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TrustQuestion {
    pub(crate) highlight: Option<TrustChoice>,
    pub(crate) shown_since: Option<Instant>,
    pub(crate) last_text_at: Option<Instant>,
    pub(crate) details_page: usize,
    pub(crate) controls_visible: bool,
}

const CHOICES: [(TrustChoice, &str, MessageId, MessageId); 3] = [
    (
        TrustChoice::Trust,
        "1",
        MessageId::OnboardTrustActionTrust,
        MessageId::OnboardTrustShortTrust,
    ),
    (
        TrustChoice::ContinueUntrusted,
        "2",
        MessageId::OnboardTrustActionSkip,
        MessageId::OnboardTrustShortSkip,
    ),
    (
        TrustChoice::Quit,
        "3",
        MessageId::OnboardTrustActionQuit,
        MessageId::OnboardTrustShortQuit,
    ),
];

pub(crate) fn answer(app: &mut App, key: &KeyEvent) -> Option<TrustChoice> {
    if key.modifiers.is_empty() && matches!(key.code, KeyCode::PageDown | KeyCode::PageUp) {
        let page = &mut app.trust_question.details_page;
        *page = if key.code == KeyCode::PageDown {
            page.saturating_add(1)
        } else {
            page.saturating_sub(1)
        };
        app.needs_redraw = true;
        return None;
    }
    if let Some(choice) = choice_for_key(key.code, key.modifiers) {
        app.trust_question.details_page = 0;
        return Some(choice);
    }
    let plain = key.modifiers.is_empty();
    match key.code {
        KeyCode::Up | KeyCode::Down if plain => {
            app.trust_question.highlight = Some(next_highlight(
                app.trust_question.highlight,
                key.code == KeyCode::Down,
            ));
            app.needs_redraw = true;
            None
        }
        KeyCode::Enter => {
            app.trust_question.details_page = 0;
            let choice = app.trust_question.highlight.filter(|_| plain);
            if choice.is_none() {
                app.show_onboarding_notice(
                    app.tr(MessageId::OnboardTrustEnterHint).to_string(),
                    StatusToastLevel::Info,
                );
            }
            choice
        }
        _ => None,
    }
}

fn next_highlight(current: Option<TrustChoice>, down: bool) -> TrustChoice {
    let last = CHOICES.len() - 1;
    let at = current.and_then(|choice| CHOICES.iter().position(|(each, ..)| *each == choice));
    let next = match (at, down) {
        (None, true) => 0,
        (None, false) => last,
        (Some(at), true) => (at + 1) % CHOICES.len(),
        (Some(at), false) => at.checked_sub(1).unwrap_or(last),
    };
    CHOICES[next].0
}

pub(crate) fn choice_for_key(code: KeyCode, modifiers: KeyModifiers) -> Option<TrustChoice> {
    if !(modifiers - KeyModifiers::SHIFT).is_empty() {
        return None;
    }
    match code {
        KeyCode::Char('1') => Some(TrustChoice::Trust),
        KeyCode::Char('2') => Some(TrustChoice::ContinueUntrusted),
        KeyCode::Char('3') | KeyCode::Esc => Some(TrustChoice::Quit),
        _ => None,
    }
}

pub(crate) fn window(app: &App, notice: Option<&SetupNotice>) -> SetupWindow {
    let mut window = SetupWindow::new(app.tr(MessageId::OnboardTrustTitle))
        .short_title(app.tr(MessageId::OnboardTrustShortTitle))
        .aside(codewhale_util::utils::display_path(&app.workspace));
    window.text(SetupText::new(
        Tone::Normal,
        app.tr(MessageId::OnboardTrustEffectHint),
    ));
    window.gap();
    window.text(SetupText::new(Tone::Normal, app.tr(MessageId::OnboardTrustRiskHint)).cut_last());
    window.gap();
    window.notice(notice);
    window.list(
        CHOICES
            .iter()
            .enumerate()
            .map(|(index, (choice, key, label, short))| {
                SetupRow::choice(
                    index,
                    app.tr(*label),
                    app.trust_question.highlight == Some(*choice),
                )
                .lead(*key)
                .short(app.tr(*short))
            })
            .collect(),
    );
    let mut actions = Vec::with_capacity(2);
    if app.trust_question.highlight.is_some() {
        actions.push(ActionHint::new(
            "Enter",
            app.tr(MessageId::SetupActionContinue).to_string(),
        ));
    }
    actions.push(ActionHint::new(
        "1–3",
        app.tr(MessageId::ProviderExternalActionChoose).to_string(),
    ));
    window.actions(actions);
    window
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::TuiOptions;
    use codewhale_runtime::config::Config;
    use std::path::PathBuf;

    #[test]
    fn only_the_digits_and_esc_act_on_the_trust_screen() {
        for sentence in [
            "not yet",
            "no thank you",
            "nope, maybe later",
            "Let me look first. No thanks, n N y Y u U",
        ] {
            for ch in sentence.chars() {
                assert_eq!(
                    choice_for_key(KeyCode::Char(ch), KeyModifiers::NONE),
                    None,
                    "{ch:?} in {sentence:?}"
                );
            }
        }
        for modifier in [KeyModifiers::SUPER, KeyModifiers::META] {
            assert_eq!(choice_for_key(KeyCode::Char('1'), modifier), None);
        }
        for ch in ['y', 'Y'] {
            assert_eq!(
                choice_for_key(KeyCode::Char(ch), KeyModifiers::CONTROL),
                None
            );
            assert_eq!(choice_for_key(KeyCode::Char(ch), KeyModifiers::ALT), None);
        }
        assert_eq!(
            choice_for_key(KeyCode::Char('1'), KeyModifiers::NONE),
            Some(TrustChoice::Trust)
        );
        assert_eq!(
            choice_for_key(KeyCode::Char('2'), KeyModifiers::NONE),
            Some(TrustChoice::ContinueUntrusted)
        );
        assert_eq!(
            choice_for_key(KeyCode::Char('3'), KeyModifiers::NONE),
            Some(TrustChoice::Quit)
        );
        assert_eq!(
            choice_for_key(KeyCode::Esc, KeyModifiers::NONE),
            Some(TrustChoice::Quit)
        );
    }

    fn trust_app() -> App {
        let mut app = App::new(
            TuiOptions {
                model: "test-model".to_string(),
                ..crate::tui::test_support::test_tui_options(PathBuf::from("workspace-fixture"))
            },
            &Config::default(),
        );
        app.ui_locale = codewhale_localization::Locale::En;
        app.onboarding = crate::tui::app::OnboardingState::TrustDirectory;
        app
    }

    fn press(app: &mut App, code: KeyCode) -> Option<TrustChoice> {
        answer(app, &KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn enter_does_nothing_until_a_choice_is_highlighted() {
        let mut app = trust_app();
        app.clear_setup_notice();
        assert_eq!(app.trust_question.highlight, None);
        assert_eq!(press(&mut app, KeyCode::Enter), None);
        assert_eq!(app.trust_question.highlight, None);
        assert_eq!(
            app.setup_notice().map(|notice| notice.text.as_str()),
            Some(app.tr(MessageId::OnboardTrustEnterHint).as_ref())
        );

        for (code, choice) in [
            (KeyCode::Down, TrustChoice::Trust),
            (KeyCode::Down, TrustChoice::ContinueUntrusted),
            (KeyCode::Down, TrustChoice::Quit),
            (KeyCode::Down, TrustChoice::Trust),
            (KeyCode::Up, TrustChoice::Quit),
        ] {
            assert_eq!(press(&mut app, code), None);
            assert_eq!(app.trust_question.highlight, Some(choice));
            assert_eq!(press(&mut app, KeyCode::Enter), Some(choice));
        }

        for modifier in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            assert_eq!(
                answer(&mut app, &KeyEvent::new(KeyCode::Enter, modifier)),
                None
            );
        }
        assert_eq!(
            press(&mut app, KeyCode::Char('2')),
            Some(TrustChoice::ContinueUntrusted)
        );
    }

    #[test]
    fn the_first_up_press_highlights_the_last_choice() {
        let mut app = trust_app();
        assert_eq!(press(&mut app, KeyCode::Up), None);
        assert_eq!(app.trust_question.highlight, Some(TrustChoice::Quit));
    }
}

#[cfg(test)]
mod narrow_terminal_tests {
    use super::*;
    use crate::tui::app::{OnboardingState, TuiOptions};
    use codewhale_localization::{Locale, MessageId, tr};
    use codewhale_runtime::config::Config;
    use std::path::PathBuf;

    fn app_at(workspace: &str) -> App {
        let options = TuiOptions {
            model: "test-model".to_string(),
            ..crate::tui::test_support::test_tui_options(PathBuf::from(workspace))
        };
        let mut app = App::new(options, &Config::default());
        app.onboarding = OnboardingState::TrustDirectory;
        app
    }

    /// The trust screen asks for filesystem trust. Every locale's prose has to
    /// survive a small terminal intact: a question cut mid-word is not a
    /// question the reader can answer.
    #[test]
    fn every_locale_keeps_the_trust_prose_whole_at_forty_columns() {
        let mut app = app_at("/tmp/probe/ws");
        for locale in Locale::shipped().iter().copied() {
            app.ui_locale = locale;
            for (width, height) in [(40, 40), (60, 20), (80, 24), (120, 40)] {
                let shown = screen_at(&mut app, width, height);
                for id in [
                    MessageId::OnboardTrustTitle,
                    MessageId::OnboardTrustEffectHint,
                    MessageId::OnboardTrustRiskHint,
                ] {
                    assert!(
                        shown.contains(&compact(&tr(locale, id))),
                        "{locale:?} at {width}x{height}: {id:?} is cut\n{shown}",
                    );
                }
            }
        }
    }

    fn compact(text: &str) -> String {
        text.chars()
            .filter(|ch| !ch.is_whitespace() && !matches!(ch, '│' | '|' | '▌' | '>'))
            .collect()
    }

    fn screen_at(app: &mut App, width: u16, height: u16) -> String {
        use ratatui::buffer::CellWidth;
        use ratatui::{Terminal, backend::TestBackend, layout::Rect};

        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
        let drawn = terminal
            .draw(|frame| {
                crate::tui::ui::render(frame, app, &Config::default());
            })
            .expect("draw trust screen");
        let area = window(app, None).region(Rect::new(0, 0, width, height));
        let area = Rect::new(area.x, 0, area.width, height);
        let mut shown = String::new();
        for y in area.top()..area.bottom() {
            let mut x = area.left();
            while x < area.right() {
                let cell = &drawn.buffer[(x, y)];
                shown.push_str(cell.symbol());
                x += cell.cell_width().max(1);
            }
        }
        compact(&shown)
    }

    #[test]
    fn every_locale_shows_what_trust_does_and_the_answer_keys_at_forty_by_twenty_four() {
        let long = "/srv/example-drive/projects/clients/northwind/services/billing/ws";
        for workspace in ["/srv/probe/ws", long] {
            for &locale in Locale::shipped() {
                for notice in [
                    None,
                    Some(MessageId::OnboardTrustEnterHint),
                    Some(MessageId::OnboardOfflineNotice),
                ] {
                    let mut app = app_at(workspace);
                    app.ui_locale = locale;
                    app.clear_setup_notice();
                    if let Some(id) = notice {
                        app.show_onboarding_notice(
                            tr(locale, id).into_owned(),
                            StatusToastLevel::Info,
                        );
                    }
                    let shown = screen_at(&mut app, 40, 24);
                    for id in [
                        MessageId::OnboardTrustTitle,
                        MessageId::OnboardTrustEffectHint,
                        MessageId::OnboardTrustRiskHint,
                    ]
                    .into_iter()
                    .chain(notice)
                    {
                        assert!(
                            shown.contains(&compact(&tr(locale, id))),
                            "{locale:?} {workspace} {notice:?}: {id:?} is cut\n{shown}"
                        );
                    }
                    assert!(shown.contains("/ws"), "{locale:?} {workspace}: {shown}");
                    for (key, id) in [
                        ("1", MessageId::OnboardTrustActionTrust),
                        ("2", MessageId::OnboardTrustActionSkip),
                        ("3", MessageId::OnboardTrustActionQuit),
                    ] {
                        let action = compact(&format!("{key}{}", tr(locale, id)));
                        assert!(shown.contains(&action), "{locale:?} {action}: {shown}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_failure_notice_never_hides_what_trust_does() {
        for &locale in Locale::shipped() {
            let mut app = app_at("/srv/probe/ws");
            app.ui_locale = locale;
            app.show_onboarding_notice(
                format!("Failed to trust workspace: {}", "cannot write ".repeat(40)),
                StatusToastLevel::Error,
            );
            let shown = screen_at(&mut app, 40, 24);
            let effect = tr(locale, MessageId::OnboardTrustEffectHint);
            assert!(shown.contains(&compact(&effect)), "{locale:?}: {shown}");
            assert!(
                shown.contains("Failedtotrustworkspace"),
                "{locale:?}: {shown}"
            );
            assert!(shown.contains('…'), "{locale:?}: {shown}");
        }
    }

    #[test]
    fn every_locale_keeps_all_three_choices_on_the_smallest_screens() {
        let long = "cannot write ".repeat(40);
        for &locale in Locale::shipped() {
            let hint = tr(locale, MessageId::OnboardTrustEnterHint);
            for highlight in [None, Some(TrustChoice::Trust)] {
                for notice in [None, Some(&*hint), Some(long.as_str())] {
                    for (width, height) in [(40, 12), (60, 20), (80, 24)] {
                        let mut app = app_at("/srv/probe/ws");
                        app.ui_locale = locale;
                        app.clear_setup_notice();
                        app.trust_question.highlight = highlight;
                        if let Some(text) = notice {
                            app.show_onboarding_notice(text, StatusToastLevel::Error);
                        }
                        let shown = screen_at(&mut app, width, height);
                        let at = format!("{locale:?} {width}x{height} {highlight:?} {notice:?}");
                        for (key, id) in [
                            ("1", MessageId::OnboardTrustActionTrust),
                            ("2", MessageId::OnboardTrustActionSkip),
                            ("3", MessageId::OnboardTrustActionQuit),
                        ] {
                            let action = compact(&format!("{key}{}", tr(locale, id)));
                            assert!(shown.contains(&action), "{at}: {action}\n{shown}");
                        }
                        let risk = compact(&tr(locale, MessageId::OnboardTrustRiskHint));
                        let start: String = risk.chars().take(24).collect();
                        assert!(shown.contains(&start), "{at}: {start}\n{shown}");
                        if height == 12 && notice.is_some() {
                            assert!(shown.contains('…'), "{at}\n{shown}");
                        }
                        assert_eq!(
                            shown.contains(&compact(&format!(
                                "Enter {}",
                                tr(locale, MessageId::SetupActionContinue)
                            ))),
                            highlight.is_some(),
                            "{at}\n{shown}"
                        );
                    }
                }
            }
        }
    }

    fn lines_at(app: &mut App, width: u16, height: u16) -> Vec<String> {
        use ratatui::buffer::CellWidth;
        use ratatui::{Terminal, backend::TestBackend};

        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
        let drawn = terminal
            .draw(|frame| {
                crate::tui::ui::render(frame, app, &Config::default());
            })
            .expect("draw trust screen");
        (0..height)
            .map(|y| {
                let (mut x, mut line) = (0, String::new());
                while x < width {
                    let cell = &drawn.buffer[(x, y)];
                    line.push_str(cell.symbol());
                    x += cell.cell_width().max(1);
                }
                line
            })
            .collect()
    }

    #[test]
    fn every_locale_shows_three_whole_choices_in_a_tiny_window() {
        let long = "cannot write ".repeat(40);
        for &locale in Locale::shipped() {
            for (width, height) in [(24, 7), (30, 8), (36, 10), (24, 24), (40, 7)] {
                for (highlight, notice) in [
                    (None, None),
                    (Some(TrustChoice::Quit), None),
                    (None, Some(long.as_str())),
                ] {
                    let mut app = app_at("/srv/probe/ws");
                    app.ui_locale = locale;
                    app.clear_setup_notice();
                    app.trust_question.highlight = highlight;
                    if let Some(text) = notice {
                        app.show_onboarding_notice(text, StatusToastLevel::Error);
                    }
                    let lines = lines_at(&mut app, width, height);
                    let shown = compact(&lines.concat());
                    let at = format!("{locale:?} {width}x{height}\n{}", lines.join("\n"));
                    for (_, key, full, short) in CHOICES {
                        assert!(
                            [full, short]
                                .into_iter()
                                .any(|id| shown
                                    .contains(&compact(&format!("{key}{}", tr(locale, id))))),
                            "{key}: {at}"
                        );
                    }
                    assert_eq!(shown.contains("cannotwrite"), notice.is_some(), "{at}");
                    assert!(notice.is_some() || shown.contains("/ws"), "{at}");
                }
            }
        }
    }

    #[test]
    fn page_keys_read_the_explanation_without_choosing_trust() {
        let press = |app: &mut App, code| answer(app, &KeyEvent::new(code, KeyModifiers::NONE));
        let mut app = app_at("/srv/probe/ws");
        app.ui_locale = Locale::En;
        app.clear_setup_notice();
        let first = lines_at(&mut app, 24, 7);
        assert!(first.concat().contains("PgDn"), "{first:?}");
        let mut details = String::new();
        for _ in 0..32 {
            assert_eq!(press(&mut app, KeyCode::PageDown), None);
            let page = lines_at(&mut app, 24, 7);
            if app.trust_question.details_page == 0 {
                assert_eq!(page, first);
                break;
            }
            assert!(page[4].contains("1 Trust"), "{page:?}");
            assert!(page[5].contains("2 Don't trust"), "{page:?}");
            assert!(page[6].contains("3 Quit"), "{page:?}");
            details.push_str(&compact(&page[..3].concat()));
        }
        assert_eq!(app.trust_question.details_page, 0);
        assert_eq!(app.trust_question.highlight, None);
        for id in [
            MessageId::OnboardTrustEffectHint,
            MessageId::OnboardTrustRiskHint,
        ] {
            assert!(details.contains(&compact(&tr(Locale::En, id))), "{details}");
        }
        assert_eq!(press(&mut app, KeyCode::PageDown), None);
        assert_eq!(press(&mut app, KeyCode::PageUp), None);
        assert_eq!(lines_at(&mut app, 24, 7), first);
    }

    #[test]
    fn the_smallest_window_prioritizes_a_failed_write_and_keeps_the_choices() {
        let mut app = app_at("/srv/probe/ws");
        app.ui_locale = Locale::En;
        app.show_onboarding_notice("failed", StatusToastLevel::Error);
        let shown = lines_at(&mut app, 10, 4);
        assert!(shown[0].contains("failed"), "{shown:?}");
        assert!(shown[1].contains("1 Trust"), "{shown:?}");
        assert!(shown[2].contains("2 Don't"), "{shown:?}");
        assert!(shown[3].contains("3 Quit"), "{shown:?}");
        let narrow = lines_at(&mut app, 7, 3);
        for (index, choice) in ["1", "2", "3"].into_iter().enumerate() {
            assert!(narrow[index].contains(choice), "{narrow:?}");
        }
        assert!(!app.trust_question.controls_visible);
    }

    #[test]
    fn the_smallest_window_still_lists_every_choice() {
        let mut app = app_at("/srv/probe/ws");
        app.ui_locale = Locale::En;
        app.clear_setup_notice();
        assert_eq!(
            lines_at(&mut app, 10, 4),
            ["Trust…    ", " 1 Trust  ", " 2 Don't… ", " 3 Quit   "]
        );
        app.trust_question.highlight = Some(TrustChoice::ContinueUntrusted);
        let lines = lines_at(&mut app, 10, 4);
        assert!(!lines[2].starts_with(' '), "{lines:?}");
        assert!(lines[1].starts_with(' ') && lines[3].starts_with(' '));
    }
}
