use ratatui::layout::{Rect, Size};

use super::app::App;
use super::composer_chrome::water;
use super::ui::{MIN_CHAT_HEIGHT, MIN_COMPOSER_HEIGHT};
use super::widgets::{ComposerWidget, Renderable, SlashMenuEntry, composer_max_height};

const SMALL: u16 = 10;
const KEEPS_CHAT: u16 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rows {
    pub(crate) composer: u16,
    pub(crate) info: u16,
    pub(crate) chat: u16,
}

pub(crate) fn share(
    app: &mut App,
    window: Option<u16>,
    body: Size,
    footer: u16,
    info: u16,
    (commands, mentions): (&[SlashMenuEntry], &[String]),
) -> Rows {
    app.shore.cramped = false;
    let composer = body
        .height
        .saturating_sub(MIN_CHAT_HEIGHT + footer + info)
        .max(MIN_COMPOSER_HEIGHT)
        .min((body.height / 2).max(composer_max_height(app.composer_density)));
    let usual = Rows {
        composer,
        info,
        chat: 1,
    };
    if window.is_none_or(|height| height >= SMALL) || !app.view_stack.is_empty() {
        return usual;
    }
    let takes = |app: &App, most| {
        let height = ComposerWidget::new(app, most, commands, mentions).desired_height(body.width);
        let text = water(app, Rect::new(0, 0, body.width, height)).text;
        (height, text.height)
    };
    let (_, shown) = takes(app, composer);
    app.shore.cramped = true;
    let room = body.height.saturating_sub(footer);
    let (wanted, text) = takes(app, room);
    if text <= shown {
        app.shore.cramped = false;
        return usual;
    }
    let chat = u16::from(room >= KEEPS_CHAT);
    let composer = wanted.min(room - chat);
    Rows {
        composer,
        info: info.min(room - chat - composer),
        chat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_runtime::config::Config;
    use ratatui::{Terminal, backend::TestBackend};

    const DRAFT: &str = "draft-海🐳-1234567890-ABCDE-1234567890-end";

    fn app() -> App {
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options("."),
        );
        app.ui_locale = codewhale_localization::Locale::En;
        app.onboarding = crate::tui::app::OnboardingState::None;
        app.onboarding_needs_api_key = false;
        app
    }

    fn drawn(app: &mut App, width: u16, height: u16) -> (Vec<String>, Option<(u16, u16)>) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
        let mut cursor = None;
        terminal
            .draw(|frame| cursor = super::super::ui::render(frame, app, &Config::default()))
            .expect("draw");
        let buf = terminal.backend().buffer();
        let lines = (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect();
        (lines, cursor)
    }

    fn letters(lines: &[String]) -> String {
        lines
            .concat()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect()
    }

    #[test]
    fn a_small_window_gives_its_rows_to_the_draft_and_one_status_line() {
        let mut app = app();
        app.insert_str(DRAFT);
        let cursor = app.cursor_position;
        for launch in [true, false] {
            app.launch.visible = launch;
            for (width, height) in [(24, 7), (30, 8), (36, 9)] {
                let (lines, caret) = drawn(&mut app, width, height);
                let text = letters(&lines);
                assert!(
                    text.contains(DRAFT),
                    "{width}x{height}\n{}",
                    lines.join("\n")
                );
                assert!(text.contains("Askbeforeedits"), "{}", lines.join("\n"));
                assert!(caret.is_some());
            }
            let (lines, caret) = drawn(&mut app, 10, 4);
            assert!(letters(&lines).contains("-end"), "{lines:?}");
            assert!(lines[3].starts_with("Ask"), "{lines:?}");
            assert!(!lines[..3].concat().contains('▄'), "{lines:?}");
            assert_eq!(caret.map(|(_, y)| y), Some(2), "{lines:?}");
        }
        let (lines, _) = drawn(&mut app, 80, 24);
        assert!(letters(&lines).contains(DRAFT));
        assert_eq!(app.input, DRAFT);
        assert_eq!(app.cursor_position, cursor);
    }

    #[test]
    fn a_narrow_permission_label_marks_the_hidden_scope_and_expands_on_resize() {
        let mut app = app();
        app.sandbox_backend = None;
        app.launch.visible = false;
        app.insert_str(DRAFT);
        let (lines, _) = drawn(&mut app, 24, 7);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Ask before edits…") && line.contains('↵')),
            "{lines:?}"
        );
        let (lines, _) = drawn(&mut app, 100, 24);
        assert!(
            lines.concat().contains("files: workspace (unenforced)"),
            "{lines:?}"
        );
        assert_eq!(app.input, DRAFT);
    }

    #[test]
    fn a_short_draft_leaves_the_small_window_as_it_was() {
        let mut app = app();
        app.launch.visible = false;
        app.insert_str("hi");
        let (lines, _) = drawn(&mut app, 24, 7);
        assert!(!app.shore.cramped);
        assert!(lines.concat().contains("hi"), "{lines:?}");
        let (_, _) = drawn(&mut app, 80, 24);
        assert!(!app.shore.cramped);
    }
}
