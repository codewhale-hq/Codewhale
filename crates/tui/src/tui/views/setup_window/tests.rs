use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};
use codewhale_ratatui::Caps;

fn caps(depth: ColorDepth, mode: palette::PaletteMode) -> Caps {
    Caps {
        depth,
        ..crate::tui::color_compat::ColorCompatBackend::new(
            std::io::sink(),
            palette::ColorDepth::TrueColor,
            mode,
        )
        .native_ocean_caps()
    }
}

fn sample(refused: bool) -> SetupWindow {
    let mut window = SetupWindow::new("Example API key").aside("Step 1 of 2");
    window.field(SetupField {
        mark: String::new(),
        typed: String::new(),
        resting: "Paste your key here".to_string(),
        resting_tone: Tone::Muted,
        aside: String::new(),
        refused,
    });
    if refused {
        window.text(SetupText::problem("Example did not accept this key."));
    }
    window.gap();
    window.list(vec![
        SetupRow::choice(0, "First answer", false).status(Tone::Muted, "add a key"),
        SetupRow::choice(1, "Second answer", true).status(Tone::Muted, "sign in"),
    ]);
    window.actions(vec![
        ActionHint::new("Enter", "continue"),
        ActionHint::new("Esc", "back"),
    ]);
    window
}

fn painted(
    window: &SetupWindow,
    theme: palette::UiTheme,
    depth: ColorDepth,
    width: u16,
    height: u16,
) -> (Buffer, SetupHits) {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    buf.set_style(
        area,
        Style::default().fg(theme.text_body).bg(theme.surface_bg),
    );
    let _theme = ModalThemeScope::with_ocean(Some(theme), None, Some(caps(depth, theme.mode)));
    let hits = window.render(area, &mut buf);
    (buf, hits)
}

fn row_text(buf: &Buffer, rect: Rect) -> String {
    (rect.left()..rect.right())
        .map(|x| buf[(x, rect.y)].symbol())
        .collect()
}

fn text(buf: &Buffer) -> String {
    buf.area
        .rows()
        .map(|row| row_text(buf, row))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_window_is_centred_and_only_as_tall_as_its_contents() {
    let area = Rect::new(0, 0, 120, 40);
    let mut window = sample(false);
    let region = window.region(area);
    assert_eq!(region.width, WINDOW_WIDTH);
    assert_eq!(region.x, (120 - WINDOW_WIDTH) / 2);
    assert_eq!(region.y, (40 - region.height) / 2);
    assert_eq!(region.height, 11);

    window.text(SetupText::new(Tone::Normal, "One more line."));
    assert_eq!(window.region(area).height, region.height + 1);
}

#[test]
fn nothing_is_cut_on_small_terminals() {
    for (width, height) in [(120, 40), (80, 24), (60, 20), (40, 12)] {
        let (buf, hits) = painted(
            &sample(true),
            palette::UNDERWATER_UI_THEME,
            ColorDepth::TrueColor,
            width,
            height,
        );
        let shown = text(&buf);
        for expected in [
            "Example API key",
            "Step 1 of 2",
            "Paste your key here",
            "did not accept this key.",
            "First answer",
            "Second answer",
            "add a key",
            "sign in",
            "Enter continue",
            "Esc back",
        ] {
            assert!(
                shown.contains(expected),
                "{width}x{height}: {expected}\n{shown}"
            );
        }
        assert_eq!(hits.rows.len(), 2, "{width}x{height}");
    }
}

#[test]
fn a_long_list_scrolls_inside_the_window_and_keeps_the_selection() {
    let mut window = SetupWindow::new("Pick one");
    window.list(
        (0..60)
            .map(|index| SetupRow::choice(index, format!("Answer {index}"), index == 45))
            .collect(),
    );
    window.actions(vec![ActionHint::new("Enter", "continue")]);
    for (width, height) in [(120, 40), (80, 24), (60, 20)] {
        let area = Rect::new(0, 0, width, height);
        let (buf, hits) = painted(
            &window,
            palette::UNDERWATER_UI_THEME,
            ColorDepth::TrueColor,
            width,
            height,
        );
        assert!(hits.rows.iter().any(|(_, id)| *id == 45));
        assert!(
            hits.rows
                .iter()
                .all(|(rect, _)| area.intersection(*rect) == *rect)
        );
        assert!(text(&buf).contains("Enter continue"), "{width}x{height}");
    }
}

#[test]
fn a_refused_field_is_underlined_in_the_error_colour() {
    let _lock = lock_test_env();
    let _ascii = EnvVarGuard::remove("CODEWHALE_ASCII_SAFE");
    let theme = palette::UNDERWATER_UI_THEME;
    let underline = |refused| {
        let (buf, _) = painted(&sample(refused), theme, ColorDepth::TrueColor, 100, 30);
        let position = buf
            .area
            .positions()
            .find(|position| buf[*position].symbol() == "▔")
            .expect("underline");
        buf[position].fg
    };
    let _theme = ModalThemeScope::with_ocean(
        Some(theme),
        None,
        Some(caps(ColorDepth::TrueColor, theme.mode)),
    );
    let look = Look::current();
    assert_eq!(underline(true), look.error);
    assert_eq!(underline(false), look.accent);
    assert_ne!(look.error, look.accent);
}

#[test]
fn the_selected_row_shows_with_and_without_colour() {
    let _lock = lock_test_env();
    let _ascii = EnvVarGuard::remove("CODEWHALE_ASCII_SAFE");
    let selected = |depth| {
        let (buf, hits) = painted(&sample(false), palette::UNDERWATER_UI_THEME, depth, 100, 30);
        let (rect, _) = hits.rows[1];
        let (other, _) = hits.rows[0];
        (
            buf[(rect.x, rect.y)].clone(),
            buf[(rect.x + 2, rect.y)].clone(),
            buf[(other.x, other.y)].clone(),
        )
    };

    let (bar, name, other) = selected(ColorDepth::TrueColor);
    assert_eq!(bar.symbol(), "▌");
    assert_ne!(name.bg, other.bg);
    assert_eq!(other.symbol(), " ");

    for depth in [ColorDepth::Ansi16, ColorDepth::Monochrome] {
        let (mark, name, other) = selected(depth);
        assert_eq!(
            mark.symbol(),
            codewhale_tui_kit::glyphs::selection_marker(true)
        );
        assert!(name.modifier.contains(Modifier::BOLD));
        assert_eq!(other.symbol(), " ");
    }
}

#[test]
fn ascii_safe_mode_uses_the_marker_and_a_plain_underline() {
    let _lock = lock_test_env();
    let _ascii = EnvVarGuard::set("CODEWHALE_ASCII_SAFE", "1");
    let (buf, hits) = painted(
        &sample(false),
        palette::UNDERWATER_UI_THEME,
        ColorDepth::TrueColor,
        100,
        30,
    );
    let (rect, _) = hits.rows[1];
    assert_eq!(
        buf[(rect.x, rect.y)].symbol(),
        codewhale_tui_kit::glyphs::selection_marker(true)
    );
    let shown = text(&buf);
    assert!(!shown.contains('▔'), "{shown}");
    assert!(shown.contains("-----"), "{shown}");
}

#[test]
fn light_themes_never_show_dark_cells_around_the_window() {
    for theme in [
        palette::LIGHT_UI_THEME,
        palette::SHORELINE_LIGHT_UI_THEME,
        palette::SOLARIZED_LIGHT_UI_THEME,
    ] {
        let id = palette::ThemeId::from_name(theme.name).expect("known theme");
        let (buf, _) = painted(&sample(true), theme, ColorDepth::TrueColor, 100, 30);
        for position in buf.area.positions() {
            if buf[position].bg == theme.surface_bg {
                continue;
            }
            let shown = palette::adapt_bg_for_palette_mode(
                palette::adapt_bg_for_theme(buf[position].bg, id, &theme),
                theme.mode,
            );
            let light = ink::relative_luminance(shown);
            assert!(
                light.is_some_and(|light| light > 0.3),
                "{} at {position:?}: {shown:?}",
                theme.name
            );
        }
    }
}

#[test]
fn text_keeps_a_readable_contrast_in_every_theme() {
    for theme in [
        palette::UI_THEME,
        palette::UNDERWATER_UI_THEME,
        palette::LIGHT_UI_THEME,
        palette::SHORELINE_LIGHT_UI_THEME,
        palette::GRAYSCALE_UI_THEME,
        palette::DRACULA_UI_THEME,
        palette::MATRIX_UI_THEME,
    ] {
        let _theme = ModalThemeScope::with_ocean(
            Some(theme),
            None,
            Some(caps(ColorDepth::TrueColor, theme.mode)),
        );
        let look = Look::current();
        for tone in [
            Tone::Normal,
            Tone::Muted,
            Tone::Accent,
            Tone::Error,
            Tone::Warning,
            Tone::Success,
        ] {
            for ground in [look.ground, look.selection, look.field] {
                let ink_color = look.on(tone, ground).fg.expect("text colour");
                let (text, back) = (
                    ink::relative_luminance(ink_color).expect("text"),
                    ink::relative_luminance(ground).expect("ground"),
                );
                let ratio = (text.max(back) + 0.05) / (text.min(back) + 0.05);
                assert!(ratio >= 4.45, "{} {tone:?}: {ratio}", theme.name);
            }
        }
    }
}

#[test]
fn a_long_path_keeps_its_end_when_it_is_shortened() {
    let path = "/srv/example/projects/billing";
    assert_eq!(aside_lines(path, 40, 0), [path]);
    assert_eq!(aside_lines(path, 13, 2), ["…ects/billing"]);
    assert_eq!(
        aside_lines(path, 16, 0),
        ["/srv/example/", "projects/billing"]
    );
}

#[test]
fn a_long_notice_ends_with_an_ellipsis_when_room_is_short() {
    let notice = SetupNotice {
        tone: Tone::Error,
        text: "cannot write ".repeat(60),
    };
    let mut window = sample(false);
    window.notice(Some(&notice));
    let (buf, hits) = painted(
        &window,
        palette::UNDERWATER_UI_THEME,
        ColorDepth::TrueColor,
        60,
        16,
    );
    assert!(text(&buf).contains('…'), "{}", text(&buf));
    assert_eq!(hits.rows.len(), 2);
}

#[test]
fn a_short_name_leaves_the_rest_of_the_row_to_its_status() {
    let status = "$0.30 in / $1.20 out per 1M (default)";
    let row = SetupRow::choice(0, "short-model", false).status(Tone::Muted, status);
    assert_eq!(row.status_text(58), status);
    let row = SetupRow::choice(0, "a-model-name-that-fills-most-of-the-row", false)
        .status(Tone::Muted, status);
    assert!(row.status_text(58).width() <= 29);
}

#[test]
fn short_room_cuts_the_notice_then_the_text_and_never_the_choices() {
    let notice = SetupNotice {
        tone: Tone::Error,
        text: "Notice words. ".repeat(20),
    };
    let mut window = SetupWindow::new("Pick one");
    window.text(SetupText::new(Tone::Normal, "Plain words. ".repeat(12)));
    window.text(SetupText::new(Tone::Normal, "Final words. ".repeat(6)).cut_last());
    window.notice(Some(&notice));
    window.list(
        (0..3)
            .map(|index| SetupRow::choice(index, format!("Answer {index}"), index == 0))
            .collect(),
    );
    window.actions(vec![ActionHint::new("Enter", "continue")]);
    for (height, plain, last) in [(16, true, true), (11, false, true), (7, false, false)] {
        let (buf, hits) = painted(
            &window,
            palette::UNDERWATER_UI_THEME,
            ColorDepth::TrueColor,
            40,
            height,
        );
        let shown = text(&buf);
        assert_eq!(hits.rows.len(), 3, "{height}\n{shown}");
        assert!(shown.contains("Answer 2"), "{height}\n{shown}");
        assert!(shown.contains("Enter continue"), "{height}\n{shown}");
        assert_eq!(shown.contains("Plain words."), plain, "{height}\n{shown}");
        assert_eq!(shown.contains("Final words."), last, "{height}\n{shown}");
        assert_eq!(shown.contains('…'), height > 7, "{height}\n{shown}");
    }
}

#[test]
fn a_list_keeps_the_selected_row_and_its_headings_inside_the_room_it_has() {
    let rows: Vec<_> = (0..32)
        .map(|index| TableRow {
            heading: Some(format!("family-{index}")),
            ..TableRow::new(format!("model-{index}"))
        })
        .collect();
    for height in 1..12 {
        for selected in 0..rows.len() {
            let (start, end) = browse::table_window(selected, &rows, height);
            assert!(
                start <= selected && selected < end,
                "{start}..{end} omits {selected} at height {height}"
            );
            let lines = (end - start) * (1 + usize::from(height > 1));
            assert!(lines <= height || end - start == 1, "{lines} at {height}");
        }
    }
}

#[test]
fn words_in_a_cell_use_the_empty_columns_beside_it() {
    let table = Table::new(vec![
        TableRow {
            cells: vec!["Not installed".to_string(), String::new(), String::new()],
            ..TableRow::new("Kimi Code")
        },
        TableRow {
            cells: vec!["Moonshot".to_string(), "262K".to_string(), String::new()],
            ..TableRow::new("a-model-with-quite-a-long-identifier-from-2026")
        },
    ]);
    let mut window = SetupWindow::browse("Models".to_string());
    window.table(SetupTable {
        table: std::rc::Rc::new(table),
        selected: 0,
        hovered: None,
        resting: false,
        headers: Vec::new(),
        hold: None,
        empty: Vec::new(),
    });
    let area = Rect::new(0, 0, 50, 12);
    let mut buffer = Buffer::empty(area);
    window.render(area, &mut buffer);
    let screen: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
    assert!(screen.contains("Not installed"), "{screen}");
    assert!(screen.contains("262K"), "{screen}");
}
