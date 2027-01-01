//! Acceptance of the mounted composer.
use super::*;
use codewhale_runtime::config::Config;
use std::path::PathBuf;

fn app() -> App {
    let mut app = App::new(
        crate::tui::test_support::test_tui_options(PathBuf::from(".")),
        &Config::default(),
    );
    app.launch.visible = false;
    app.composer.vim_enabled = false;
    app.ui_locale = Locale::En;
    app.theme_id = palette::ThemeId::Underwater;
    app.ui_theme = palette::UNDERWATER_UI_THEME;
    app
}
#[test]
fn mounted_kit_menu_hitboxes_match_plan_and_stay_inside_the_composer() {
    for &locale in Locale::shipped() {
        for case in 0..8 {
            let mut app = app();
            app.ui_locale = locale;
            app.input = match case {
                0 => "",
                1 => "hello",
                2 => "a CJK 鲸鱼 draft with cafe\u{0301} and a long https://example.com/path",
                3 => "1\u{fe0f}\u{20e3} 👩\u{200d}💻\n\nlast row",
                4 => "select these words across rows",
                5 => "/test",
                6 => "@builder",
                _ => "",
            }
            .into();
            app.cursor_position = app.input.chars().count();
            if case == 4 {
                app.selection_anchor = Some(2);
            }
            if case == 7 {
                app.start_history_search();
            }
            let slash = if case == 5 {
                vec![
                    SlashMenuEntry {
                        name: "/test".into(),
                        description: "Run checks for this project".into(),
                        is_skill: false,
                        alias_hint: Some("jiancha".into()),
                    },
                    SlashMenuEntry {
                        name: "/review".into(),
                        description: "Review every changed source file".into(),
                        is_skill: true,
                        alias_hint: None,
                    },
                ]
            } else {
                Vec::new()
            };
            let mentions = if case == 6 {
                vec!["builder".into(), "reviewer 鲸鱼".into()]
            } else {
                Vec::new()
            };
            for density in [
                ComposerDensity::Compact,
                ComposerDensity::Comfortable,
                ComposerDensity::Spacious,
            ] {
                app.composer_density = density;
                for enclosed in [false, true] {
                    app.composer_border = enclosed;
                    for width in [20, 40, 80, 120] {
                        for height in [3, 5, 8, 12] {
                            let area = Rect::new(7, 5, width, height);
                            let canvas = Rect::new(2, 3, width + 12, height + 8);
                            let mut actual = Buffer::empty(canvas);
                            for cell in &mut actual.content {
                                cell.set_symbol("~")
                                    .set_style(Style::default().bg(Color::Rgb(11, 23, 37)));
                            }
                            let widget = ComposerWidget::new(&app, 12, &slash, &mentions);
                            let plan = widget.render_plan(area, &mut actual);
                            let line = u16::from(enclosed && height > 2);
                            let editor =
                                Rect::new(area.x + 2, area.y + line, width - 4, height - line - 1);
                            assert_eq!(plan.geometry.text, editor);
                            assert_eq!(plan.geometry.inner, editor);
                            assert!(plan.geometry.prompt_x.is_none());
                            assert_eq!(
                                plan.geometry.submit,
                                active_composer_submit_rect(&app, area)
                            );
                            if let Some(cursor) = plan.cursor {
                                assert!(editor.contains(cursor));
                            }
                            assert_eq!(actual[(area.x - 1, area.y)].symbol(), "~");
                            assert_eq!(actual[(area.right(), area.y)].symbol(), "~");
                            let boxes = app.viewport.last_slash_menu_hitboxes.borrow().clone();
                            assert_eq!(boxes, plan.menu_rects);
                            for (_, rect) in boxes {
                                assert_eq!(rect.intersection(plan.geometry.inner), rect);
                            }
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn mounted_home_composer_is_the_kit_message_box_across_terminal_tiers() {
    use codewhale_ratatui::{
        MessageBox, Plane,
        color::ColorDepth::{Ansi16, Ansi256, Monochrome, TrueColor},
    };
    use palette::ThemeId::{Deep, Shallows, Shoreline, Underwater};
    for (width, theme, depth, ascii) in [
        (106, Underwater, TrueColor, false),
        (106, Deep, TrueColor, false),
        (80, Shallows, TrueColor, false),
        (120, Underwater, Ansi256, false),
        (64, Underwater, Ansi16, false),
        (64, Underwater, TrueColor, true),
        (40, Underwater, Monochrome, false),
        (80, Shoreline, TrueColor, false),
    ] {
        for draft in ["", "draft"] {
            let mut app = app();
            app.theme_id = theme;
            app.ui_theme = theme.ui_theme();
            app.launch.visible = draft.is_empty();
            app.composer_border = true;
            app.input = draft.into();
            app.cursor_position = draft.len();
            app.viewport.ocean_caps = Some(codewhale_ratatui::Caps {
                depth,
                ascii,
                ..test_native_ocean_caps()
            });
            let palette = crate::tui::ocean::frame_theme(&app);
            for height in [3, 4, 5] {
                let widget = ComposerWidget::new(&app, height, &[], &[]);
                let area = Rect::new(2, 8, width, height);
                let mut actual = Buffer::empty(area);
                let plan = widget.render_plan(area, &mut actual);
                let mut expected = Buffer::empty(area);
                MessageBox::new("").draw(area, &mut expected, &palette);
                let text = Rect::new(area.x + 2, area.y + 1, width - 4, height - 2);
                let foot = Rect::new(text.x, area.bottom() - 1, text.width, 1);
                let row = text.y + (text.height - 1) / 2;
                assert_eq!(plan.geometry.text, text);
                assert_eq!(plan.geometry.inner, text);
                assert_eq!(plan.geometry.prompt_x, None);
                assert_eq!(plan.input_rows_budget, usize::from(text.height));
                assert_eq!(crate::tui::composer_chrome::foot(&app, area), Some(foot));
                let cursor = plan.cursor.expect("focused draft");
                assert_eq!((cursor.x, cursor.y), (text.x + draft.len() as u16, row));
                let submit = plan.geometry.submit;
                assert_eq!(submit.is_some(), !draft.is_empty());
                if let Some(rect) = submit {
                    assert_eq!(rect.intersection(foot), rect);
                    assert_eq!(rect.right(), foot.right());
                }
                plan.paint_editor(&mut expected);
                for at in area.positions().filter(|at| !foot.contains(*at)) {
                    assert_eq!(actual[at], expected[at], "{theme:?} {depth:?} {at:?}");
                }
                let edge = if palette.ascii() {
                    "-"
                } else if palette.plane_shows(Plane::Yours) {
                    "▄"
                } else {
                    "─"
                };
                for x in area.left()..area.right() {
                    assert_eq!(actual[(x, area.y)].symbol(), edge, "{theme:?} {depth:?}");
                }
                let ground = palette.plane_color(Plane::Yours).unwrap_or(Color::Reset);
                let words = if draft.is_empty() {
                    "Describe a task"
                } else {
                    draft
                };
                for (offset, ch) in words.chars().enumerate() {
                    let cell = &actual[(text.x + offset as u16, row)];
                    assert_eq!(cell.symbol(), ch.to_string());
                    assert_eq!(cell.fg, app.ui_theme.text_body);
                    assert_eq!(cell.bg, ground);
                }
            }
        }
    }
}

#[test]
fn mounted_kit_editor_preserves_custom_inks_and_message_box_ground() {
    let mut app = app();
    app.input = "select words".into();
    app.cursor_position = 6;
    app.selection_anchor = Some(0);
    app.composer_border = true;
    app.ui_theme.text_body = Color::Rgb(212, 225, 248);
    app.ui_theme.selection_bg = Color::Rgb(71, 82, 93);
    app.ui_theme.accent_primary = Color::Rgb(101, 112, 123);
    app.viewport.ocean_caps = Some(test_native_ocean_caps());
    let widget = ComposerWidget::new(&app, 9, &[], &[]);
    let area = Rect::new(7, 5, 80, 7);
    let mut buf = Buffer::empty(area);
    let plan = widget.render_plan(area, &mut buf);
    let inner = Rect::new(9, 6, 76, 5);
    assert_eq!(plan.geometry.text, inner);
    assert_eq!(plan.geometry.inner, inner);
    assert_eq!(plan.geometry.prompt_x, None);
    let cursor = plan.cursor.unwrap();
    assert_eq!((cursor.x, cursor.y), (inner.x + 6, inner.y + 2));
    for (offset, ch) in app.input.chars().enumerate() {
        let cell = &buf[(inner.x + offset as u16, cursor.y)];
        assert_eq!(cell.symbol(), ch.to_string());
        assert_eq!(cell.fg, app.ui_theme.text_body);
    }
    let submit = plan.geometry.submit.unwrap();
    assert_eq!(
        (submit.right(), submit.y),
        (inner.right(), area.bottom() - 1)
    );
    assert_eq!(
        buf[(submit.right() - 2, submit.y)].fg,
        app.ui_theme.accent_primary
    );
    let theme = crate::tui::ocean::frame_theme(&app);
    let ground = theme
        .plane_color(codewhale_ratatui::Plane::Yours)
        .unwrap_or(Color::Reset);
    for y in inner.y..area.bottom() {
        for x in area.x..area.right() {
            if y == submit.y && x >= submit.right() - 3 && x < submit.right() {
                continue;
            }
            let expected = if x >= inner.x && x < cursor.x && y == cursor.y {
                app.ui_theme.selection_bg
            } else {
                ground
            };
            assert_eq!(buf[(x, y)].bg, expected, "at {x},{y}");
        }
    }
}

#[test]
fn mounted_kit_shared_centered_padding_drives_source_pointer_projection() {
    let mut app = app();
    app.composer_border = true;
    app.input = "hello".into();
    app.cursor_position = 2;
    let widget = ComposerWidget::new(&app, 9, &[], &[]);
    let plan = widget.plan(Rect::new(7, 5, 40, 7));
    assert_eq!(plan.geometry.text, Rect::new(9, 6, 36, 5));
    assert_eq!(plan.top_padding, 2);
    let cursor = plan.cursor.unwrap();
    let index = codewhale_ratatui::native_composer_source_at(
        &app.input,
        usize::from(plan.geometry.text.width),
        usize::from(cursor.x - plan.geometry.text.x),
        usize::from(cursor.y - plan.geometry.text.y),
        plan.scroll_offset,
        plan.top_padding,
    );
    assert_eq!(
        index, app.cursor_position,
        "viewport must retain the painter's centered padding, not bottom padding"
    );
    app.input = "a\t\u{202e}中b".into();
    app.cursor_position = 4;
    let plan = ComposerWidget::new(&app, 9, &[], &[]).plan(Rect::new(7, 5, 40, 7));
    let cursor = plan.cursor.unwrap();
    assert_eq!(
        codewhale_ratatui::native_composer_source_at(
            &app.input,
            usize::from(plan.geometry.text.width),
            usize::from(cursor.x - plan.geometry.text.x),
            usize::from(cursor.y - plan.geometry.text.y),
            plan.scroll_offset,
            plan.top_padding
        ),
        4
    );
    assert_eq!(app.input, "a\t\u{202e}中b");
}
#[test]
fn the_picked_row_of_every_menu_is_lit_from_edge_to_edge() {
    let slash: Vec<_> = ["/mcp", "/mode"]
        .map(|name| SlashMenuEntry {
            name: name.into(),
            description: "Does one thing".into(),
            is_skill: false,
            alias_hint: None,
        })
        .into();
    let mentions = vec!["src/tide.rs".to_owned(), "src/moon.rs".to_owned()];
    for (draft, slash, mentions) in [
        ("/m", slash, Vec::new()),
        ("read @src", Vec::new(), mentions),
    ] {
        let mut app = app();
        app.viewport.ocean_caps = Some(codewhale_ratatui::Caps {
            depth: codewhale_ratatui::color::ColorDepth::TrueColor,
            ascii: false,
            appearance: codewhale_ratatui::detect::Appearance::Dark,
        });
        app.insert_str(draft);
        app.slash_menu_selected = 1;
        app.mention_menu_selected = 1;
        let area = Rect::new(0, 0, 80, 10);
        let mut buf = Buffer::empty(area);
        ComposerWidget::new(&app, 10, &slash, &mentions).render_plan(area, &mut buf);
        let row = |mark: &str| {
            (0..area.height)
                .find(|y| (0..80).any(|x| buf[(x, *y)].symbol() == mark))
                .expect("a picked row")
        };
        let picked = row("▸");
        let ground = |x, y| buf[(x, y)].bg;
        assert_ne!(ground(0, picked), ground(0, picked - 1), "{draft}");
        assert_ne!(ground(0, picked), ground(40, picked), "{draft}");
        assert_ne!(ground(40, picked), ground(79, picked), "{draft}");
        assert_eq!(ground(0, picked - 1), ground(79, picked - 1), "{draft}");
    }
}

#[test]
fn mounted_kit_resize_to_empty_withdraws_slash_targets() {
    let mut app = app();
    app.input = "/test".into();
    app.cursor_position = 5;
    let slash = vec![SlashMenuEntry {
        name: "/test".into(),
        description: "test project".into(),
        is_skill: false,
        alias_hint: None,
    }];
    let widget = ComposerWidget::new(&app, 9, &slash, &[]);
    let area = Rect::new(7, 5, 80, 9);
    let mut buf = Buffer::empty(area);
    widget.render(area, &mut buf);
    assert!(!app.viewport.last_slash_menu_hitboxes.borrow().is_empty());
    for zero in [Rect::new(7, 5, 0, 9), Rect::new(7, 5, 80, 0)] {
        widget.render(zero, &mut buf);
        assert!(app.viewport.last_slash_menu_hitboxes.borrow().is_empty());
        assert!(widget.cursor_pos(zero).is_none());
        assert!(active_composer_submit_rect(&app, zero).is_none());
    }
}
