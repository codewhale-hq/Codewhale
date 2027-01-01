use std::time::Duration;

use crate::qa_harness::keys;
use crate::support::*;

const SIZES: [(u16, u16); 11] = [
    (10, 4),
    (24, 7),
    (30, 8),
    (36, 10),
    (40, 12),
    (40, 24),
    (60, 16),
    (80, 24),
    (100, 28),
    (116, 34),
    (200, 55),
];

const LOCALES: [&str; 15] = [
    "en", "ca", "de", "es-419", "fr", "hi", "id", "ja", "ko", "pt-BR", "ru", "uk", "vi", "zh-Hans",
    "zh-Hant",
];

fn report(problems: &[String]) {
    assert!(
        problems.is_empty(),
        "{} problems\n{}",
        problems.len(),
        problems.join("\n")
    );
}

fn inspect(app: &mut App, label: &str, problems: &mut Vec<String>) {
    app.settle();
    if app.tui.wait_for_exit(Duration::ZERO).is_some() {
        problems.push(format!("{label}: codewhale exited"));
        return;
    }
    if let Some(row) = artwork_in_text(app.tui.frame()) {
        problems.push(format!("{label}: artwork inside text {row:?}"));
    }
}

#[test]
fn every_size_starts_answers_and_quits() {
    let mut problems = Vec::new();
    for size in SIZES {
        let mut app = Sandbox::trusted().open(size);
        inspect(&mut app, &format!("{size:?} first screen"), &mut problems);
        app.type_slowly("draft");
        if !app.shows("draft") {
            problems.push(format!("{size:?}: a short draft is not visible"));
        }
        app.press(keys::key::ctrl('u'));
        app.submit("fixture:short");
        app.await_turn("fixture:short");
        app.expect_text("ZX9");
        inspect(&mut app, &format!("{size:?} after a reply"), &mut problems);
        app.quit();
    }
    report(&problems);
}

#[test]
fn every_size_shows_the_trust_question_without_artwork() {
    let mut problems = Vec::new();
    for size in SIZES {
        let mut app = Sandbox::new().open(size);
        inspect(&mut app, &format!("{size:?} trust question"), &mut problems);
        app.expect("the trust question", |frame| {
            frame.text().to_lowercase().contains("trust")
        });
        app.choose_trust("2");
    }
    report(&problems);
}

#[test]
fn every_size_opens_and_closes_help() {
    let mut problems = Vec::new();
    for size in SIZES {
        let mut app = Sandbox::trusted().open(size);
        app.paste("kept");
        app.press(keys::key::f1());
        inspect(&mut app, &format!("{size:?} help"), &mut problems);
        app.resize((100, 28));
        app.expect_text("Type to filter");
        app.resize(size);
        app.press(keys::key::esc());
        app.expect_gone("Type to filter");
        app.type_slowly("X");
        if !app.shows("keptX") {
            problems.push(format!("{size:?}: the draft was lost behind Help"));
        }
    }
    report(&problems);
}

#[test]
fn every_language_answers_wide_and_narrow() {
    let mut problems = Vec::new();
    for locale in LOCALES {
        let sandbox = Sandbox::trusted();
        sandbox.write_settings(&format!("locale = \"{locale}\"\n"));
        let mut app = sandbox.open((100, 28));
        let english = app.shows("Describe a task");
        if english != (locale == "en") {
            problems.push(format!(
                "{locale}: the composer hint has the wrong language"
            ));
        }
        for size in [(100, 28), (40, 12), (24, 7)] {
            app.resize(size);
            inspect(&mut app, &format!("{locale} {size:?}"), &mut problems);
        }
        app.resize((60, 16));
        app.submit("fixture:answer ok");
        app.expect_text("fixture answer ok");
        inspect(&mut app, &format!("{locale} reply"), &mut problems);
        app.quit();
    }
    report(&problems);
}

#[test]
fn every_language_shows_three_trust_choices() {
    let mut problems = Vec::new();
    for locale in LOCALES {
        for size in [(24, 7), (30, 8), (36, 10), (60, 16)] {
            let sandbox = Sandbox::new();
            sandbox.write_settings(&format!("locale = \"{locale}\"\n"));
            let mut app = sandbox.open(size);
            let frame = app.tui.frame();
            let shown = ['1', '2', '3']
                .into_iter()
                .filter(|number| trust_choice(frame, *number).is_some())
                .count();
            if shown != 3 {
                problems.push(format!("{locale} {size:?}: {shown} of 3 choices visible"));
            }
        }
    }
    report(&problems);
}

fn luminance(color: crate::qa_harness::Color) -> Option<f64> {
    let crate::qa_harness::Color::Rgb(r, g, b) = color else {
        return None;
    };
    let channel = |value: u8| {
        let value = f64::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    Some(0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b))
}

#[test]
fn light_and_dark_themes_keep_the_draft_and_reply_readable() {
    let mut problems = Vec::new();
    for theme in ["shoreline", "light", "dark", "grayscale"] {
        use crate::qa_harness::Color;
        let mut sandbox = Sandbox::trusted();
        let (default_fg, default_bg) = if theme == "light" {
            sandbox.terminal_colors = Some("0;15");
            (Color::Rgb(0, 0, 0), Color::Rgb(255, 255, 255))
        } else {
            sandbox.terminal_colors = Some("15;0");
            (Color::Rgb(255, 255, 255), Color::Rgb(0, 0, 0))
        };
        sandbox.write_settings(&format!("theme = \"{theme}\"\n"));
        let mut app = sandbox.open((100, 28));
        app.submit("fixture:answer readable");
        app.expect_text("fixture answer readable");
        app.paste("unsent words");
        app.expect_text("unsent words");
        for text in ["fixture answer readable", "unsent words"] {
            let frame = app.tui.frame();
            let Some((row, col)) = frame.find_text(text) else {
                problems.push(format!("{theme}: {text:?} is not on one row"));
                continue;
            };
            let Some((fg, bg)) = frame.colors_at(row, col) else {
                problems.push(format!("{theme}: no colors at {text:?}"));
                continue;
            };
            let fg = if fg == Color::Default { default_fg } else { fg };
            let bg = if bg == Color::Default { default_bg } else { bg };
            if let (Some(fg), Some(bg)) = (luminance(fg), luminance(bg)) {
                let ratio = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
                if ratio < 4.5 {
                    problems.push(format!("{theme}: {text:?} contrast {ratio:.1}"));
                }
            } else {
                problems.push(format!("{theme}: cannot measure contrast at {text:?}"));
            }
        }
    }
    report(&problems);
}
