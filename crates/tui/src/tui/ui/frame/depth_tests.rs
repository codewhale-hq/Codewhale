use std::path::PathBuf;
use std::time::Duration;

use codewhale_palette::{SELECTABLE_THEMES, ThemeId};
use codewhale_ratatui::{Caps, color::ColorDepth, detect::Appearance};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::Buffer,
    layout::{Position, Rect},
    style::Color,
};

use crate::tui::app::App;
use crate::tui::history::HistoryCell;
use crate::tui::work_surface::{RailPanel, WorkSurfacePlacement, select_dock_panel};
use codewhale_runtime::config::Config;

const DEPTHS: std::ops::RangeInclusive<u32> = 0..=100;

fn app(theme: ThemeId) -> App {
    let mut app = crate::tui::test_support::test_app_with_options(crate::tui::app::TuiOptions {
        model: "deepseek-v4-flash".to_string(),
        start_in_agent_mode: true,
        ..crate::tui::test_support::test_tui_options(PathBuf::from("."))
    });
    app.onboarding = crate::tui::app::OnboardingState::None;
    app.onboarding_needs_api_key = false;
    app.launch.visible = false;
    app.low_motion = true;
    app.system_prompt = None;
    app.ui_locale = codewhale_localization::Locale::En;
    app.theme_id = theme;
    app.ui_theme = theme.ui_theme();
    let light = matches!(
        app.ui_theme.mode,
        codewhale_palette::PaletteMode::Light | codewhale_palette::PaletteMode::SolarizedLight
    );
    app.viewport.ocean_caps = Some(Caps {
        depth: ColorDepth::TrueColor,
        ascii: false,
        appearance: if light {
            Appearance::Light
        } else {
            Appearance::Dark
        },
    });
    app.work_surface.placement = WorkSurfacePlacement::Top;
    for (asked, said) in [
        ("askedfirst", "answeredfirst"),
        ("askedlast", "answeredlast"),
    ] {
        app.add_message(HistoryCell::User {
            content: asked.into(),
        });
        app.add_message(HistoryCell::Assistant {
            content: said.into(),
            streaming: false,
        });
    }
    app
}

fn fill(app: &mut App, percent: u32) {
    let window = u64::from(app.effective_context_window());
    app.last_billed_input_tokens = Some((window * u64::from(percent) / 100) as u32);
    assert_eq!(
        u32::from(crate::tui::phase_strip::context_percent_from_app(app)),
        percent
    );
}

fn draw(app: &mut App, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let config = Config::default();
    terminal
        .draw(|frame| {
            super::render(frame, app, &config);
        })
        .unwrap();
    terminal.backend().buffer().clone()
}

fn text(buf: &Buffer) -> String {
    buf.area
        .rows()
        .map(|row| {
            row.positions()
                .map(|at| buf[at].symbol())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

fn word<'a>(buf: &'a Buffer, word: &str) -> &'a [ratatui::buffer::Cell] {
    buf.content
        .chunks_exact(usize::from(buf.area.width))
        .flat_map(|row| row.windows(word.len()))
        .find(|cells| {
            word.bytes()
                .zip(cells.iter())
                .all(|(byte, cell)| cell.symbol().as_bytes() == [byte])
        })
        .unwrap_or_else(|| panic!("missing {word}\n{}", text(buf)))
}

#[test]
fn words_keep_full_contrast_at_every_depth_in_every_theme() {
    let mut weak = Vec::new();
    for &theme in SELECTABLE_THEMES {
        let mut app = app(theme);
        app.input = "typedwords".into();
        for depth in DEPTHS {
            fill(&mut app, depth);
            let buf = draw(&mut app, 100, 40);
            for said in [
                "askedfirst",
                "answeredfirst",
                "askedlast",
                "answeredlast",
                "typedwords",
            ] {
                for cell in word(&buf, said) {
                    let mut cell = cell.clone();
                    crate::tui::color_compat::adapt_cell_colors(
                        &mut cell,
                        codewhale_palette::ColorDepth::TrueColor,
                        app.ui_theme.mode,
                        app.theme_id,
                        &app.ui_theme,
                        None,
                    );
                    let ground = if cell.bg == Color::Reset {
                        app.ui_theme.surface_bg
                    } else {
                        cell.bg
                    };
                    let Some(contrast) = codewhale_palette::contrast_ratio(cell.fg, ground) else {
                        assert!(
                            cell.fg == Color::Reset || ground == Color::Reset,
                            "{theme:?} at {depth}%: {said} {cell:?}"
                        );
                        continue;
                    };
                    if contrast < codewhale_palette::AA_BODY_CONTRAST {
                        weak.push(format!(
                            "{theme:?} {depth}% {said} {contrast:.2} {:?} on {ground:?}",
                            cell.fg
                        ));
                        break;
                    }
                }
            }
        }
    }
    assert!(weak.is_empty(), "{}", weak.join("\n"));
}

#[test]
fn a_terminal_that_owns_its_ground_is_left_alone_at_every_depth() {
    let mut app = app(ThemeId::Terminal);
    app.work_surface.placement = WorkSurfacePlacement::Off;
    for depth in DEPTHS {
        fill(&mut app, depth);
        let buf = draw(&mut app, 100, 40);
        for said in ["askedfirst", "answeredlast"] {
            for cell in word(&buf, said) {
                assert!(
                    matches!(cell.bg, Color::Reset) || cell.bg == app.ui_theme.composer_bg,
                    "{depth}%: {cell:?}"
                );
            }
        }
    }
}

#[test]
fn deeper_water_never_takes_a_row_or_a_word_from_a_small_window() {
    for (width, height) in [(80, 24), (60, 16), (40, 12)] {
        for theme in [ThemeId::Deep, ThemeId::Shallows, ThemeId::Terminal] {
            let mut app = app(theme);
            let mut shallow = None;
            for depth in [0, 1, 40, 79, 80, 81, 99, 100, 10] {
                fill(&mut app, depth);
                draw(&mut app, width, height);
                let buf = draw(&mut app, width, height);
                let area = app.viewport.last_transcript_area.expect("a conversation");
                assert_eq!(
                    *shallow.get_or_insert(area),
                    area,
                    "{theme:?} {width}x{height} {depth}%"
                );
                word(&buf, "answeredlast");
            }
        }
    }
}

const SIZES: [(u16, u16); 17] = [
    (0, 0),
    (1, 1),
    (2, 2),
    (3, 8),
    (8, 3),
    (10, 4),
    (20, 5),
    (24, 6),
    (24, 80),
    (40, 9),
    (40, 12),
    (59, 23),
    (60, 16),
    (79, 24),
    (80, 7),
    (80, 24),
    (200, 10),
];

#[test]
fn no_window_is_too_small_to_draw_on_any_edge() {
    use crate::tui::history::{ExecCell, ExecSource, ToolCell, ToolStatus};
    for placement in [
        WorkSurfacePlacement::Top,
        WorkSurfacePlacement::Bottom,
        WorkSurfacePlacement::Left,
        WorkSurfacePlacement::Right,
        WorkSurfacePlacement::Off,
    ] {
        for launch in [false, true] {
            let mut app = app(ThemeId::Deep);
            app.low_motion = false;
            app.fancy_animations = true;
            app.work_surface.placement = placement;
            app.launch.visible = launch;
            fill(&mut app, 60);
            for (width, height) in SIZES {
                draw(&mut app, width, height);
            }
            if launch {
                continue;
            }
            app.is_loading = true;
            app.turn_started_at = Some(std::time::Instant::now());
            app.active_cell = Some(crate::tui::active_cell::ActiveCell::new());
            app.active_cell.as_mut().unwrap().push_tool(
                "run",
                HistoryCell::Tool(ToolCell::Exec(ExecCell {
                    command: "cargo check --workspace".into(),
                    status: ToolStatus::Running,
                    output: None,
                    live_output: None,
                    shell_task_id: None,
                    owner_agent_id: None,
                    owner_agent_name: None,
                    started_at: None,
                    duration_ms: None,
                    stale_elapsed_since_output_ms: None,
                    waiting: None,
                    source: ExecSource::Assistant,
                    description: None,
                    interaction: None,
                    output_summary: None,
                })),
            );
            for panel in RailPanel::ORDER {
                select_dock_panel(&mut app, panel);
                for (width, height) in SIZES {
                    draw(&mut app, width, height);
                }
            }
        }
    }
}

#[test]
fn the_vendored_bar_water_whale_and_table_stay_inside_any_room() {
    use codewhale_ratatui::{
        Bar, BarFact, BarSize, BarState, BarTab, LightField, LivingWhale, Logo, MotionMode, Paint,
        Pier, PierFacts, PierState, PierView, Table, TableCell, TableColumn, TableItem, TableRow,
        TableState, WhalePose, WorkKind, WorkbarPlacement,
    };
    let app = app(ThemeId::Deep);
    let theme = crate::tui::ocean::frame_theme(&app);
    let look = crate::tui::ocean::frame_look(theme);
    let tabs = [
        BarTab::new("a", "A conversation"),
        BarTab::new("b", "二つ目の会話"),
    ];
    let facts = [
        BarFact::new("files", "Files", "12"),
        BarFact::new("model", "Model", "deepseek-v4-pro")
            .strong()
            .logo(Logo::new("deepseek", "DeepSeek")),
    ];
    let columns = [
        TableColumn::new("Runs on", 16),
        TableColumn::new("Price", 10).right().needs(40),
    ];
    let rows: Vec<_> = (0..30)
        .map(|index| {
            TableRow::Item(
                TableItem::new(
                    format!("model-{index}-長い名前"),
                    vec![
                        TableCell::new("DeepSeek").leads("See DeepSeek"),
                        TableCell::new("$1.20"),
                    ],
                )
                .logo(Logo::new("deepseek", "DeepSeek")),
            )
        })
        .collect();
    let table = Table::new("Model", &columns, &rows);
    let coat = look.coat;
    for width in (0..=24).chain([39, 40, 59, 60, 79, 80, 120]) {
        for height in (0..=14).chain([21, 22, 23, 24, 40]) {
            let screen = Rect::new(0, 0, width + 3, height + 2);
            let area = Rect::new(2, 1, width, height);
            for place in [
                WorkbarPlacement::Top,
                WorkbarPlacement::Bottom,
                WorkbarPlacement::Left,
                WorkbarPlacement::Right,
            ] {
                for size in [BarSize::Line, BarSize::Open] {
                    let state = BarState::new(place, size);
                    let bar = Bar::new(&tabs, &facts).state(&state).open_fact(Some(0));
                    let layout = bar.layout(area);
                    for part in [layout.bar, layout.content] {
                        assert_eq!(part.intersection(area), part, "{place:?} {area:?}");
                    }
                    let mut buf = Buffer::empty(screen);
                    bar.paint(area, &mut buf, &theme);
                    for hit in bar.hitboxes(area, &theme) {
                        assert_eq!(hit.area.intersection(area), hit.area, "{place:?} {area:?}");
                    }
                    let _ = bar.tooltip(area, &theme);
                }
            }
            let mut buf = Buffer::empty(screen);
            let mut state = TableState::new(29);
            table.render(area, &mut buf, &mut state, &theme);
            for hit in table.hitboxes(area, &state) {
                assert_eq!(hit.area.intersection(area), hit.area, "{area:?}");
            }
            let _ = table.target_at(area, Position::new(2, 1), &state);
            for pose in [WhalePose::rest(), WhalePose::swimming(1.3)] {
                let mut buf = Buffer::empty(screen);
                LivingWhale::new(&coat)
                    .pose(pose)
                    .paint(area, &mut buf, &theme);
                let outside = screen.positions().filter(|at| !area.contains(*at));
                for at in outside {
                    assert_eq!(buf[at].symbol(), " ", "{area:?}");
                }
            }
            let mut pier = PierState::new();
            pier.tick(Duration::ZERO, PierFacts::default(), MotionMode::Full);
            for (ms, work) in [
                (100, None),
                (1_600, Some(WorkKind::Reading)),
                (3_500, Some(WorkKind::Compacting)),
                (5_200, Some(WorkKind::Compacting)),
                (7_000, Some(WorkKind::Compacting)),
                (7_900, None),
            ] {
                let facts = PierFacts {
                    open: ms > 100,
                    context: Some(ms as f32 / 8_000.0),
                    work,
                    reading: None,
                };
                pier.tick(Duration::from_millis(ms), facts, MotionMode::Full);
                let view = PierView::new(area, 5).said(2);
                for part in [view.foot, view.live(), view.talk(), view.deck(), view.sky()] {
                    assert_eq!(part.intersection(area), part, "{area:?}");
                }
                let mut buf = Buffer::empty(screen);
                look.begin(area, &mut buf);
                Pier::new(&look, &pier, view).finish(
                    LightField::new(area, codewhale_ratatui::Surface::Open),
                    &mut buf,
                );
            }
        }
    }
}

#[test]
fn depth_visitors_and_worker_whales_share_only_clear_water() {
    let mut app = app(ThemeId::Underwater);
    app.low_motion = false;
    app.fancy_animations = true;
    app.composer_border = true;
    for (percent, features) in [
        (4, ["⣯⣶", "⣷⣤"]),
        (31, ["⡯⠶", "⣇⣀"]),
        (62, ["⠶⣯", "⣭⣤"]),
        (91, ["⣴⠟", "⣿⡿"]),
    ] {
        fill(&mut app, percent);
        let frame = text(&draw(&mut app, 80, 24));
        assert!(
            features.iter().any(|part| frame.contains(*part)),
            "{percent}% {frame}"
        );
        assert!(frame.contains("answeredlast"));
    }
    app.agent_label_map.insert("agent_a".into(), "Orca".into());
    app.agent_progress
        .insert("agent_a".into(), "private worker payload".into());
    let frame = text(&draw(&mut app, 116, 48));
    assert!(frame.contains("Orca · "), "{frame}");
    assert!(!frame.contains("private worker payload"));
    app.low_motion = true;
    assert!(!text(&draw(&mut app, 116, 48)).contains("Orca · "));
}

#[test]
fn prompt_has_room_for_a_caret_and_light_without_moving_the_footer() {
    let mut app = app(ThemeId::Underwater);
    app.low_motion = false;
    app.fancy_animations = true;
    app.composer_border = true;
    app.composer_density = crate::tui::app::ComposerDensity::Comfortable;
    for (width, height, launch) in [(80, 24, true), (80, 24, false), (116, 48, false)] {
        app.launch.visible = launch;
        app.input.clear();
        app.cursor_position = 0;
        let before = draw(&mut app, width, height);
        let area = app.viewport.last_composer_area.unwrap();
        let layout = crate::tui::composer_chrome::water(&app, area);
        assert!(layout.text.y > layout.pool.y);
        assert!(layout.text.bottom() < layout.foot.unwrap().y);
        app.insert_str("hi 海");
        let after = draw(&mut app, width, height);
        assert_eq!(area, app.viewport.last_composer_area.unwrap());
        assert!(text(&after).contains("hi 海"));
        assert!(
            layout.text.positions().any(|p| before[p].bg != after[p].bg),
            "no light at {width}x{height}"
        );
        let look = crate::tui::ocean::frame_look(crate::tui::ocean::frame_theme(&app));
        let caret = (layout.text.x + 5, layout.text.bottom() - 1);
        let mut water = before.clone();
        for position in layout.pool.positions() {
            water[position].reset();
            water[position].set_bg(Color::Rgb(10, 30, 48));
        }
        let mut lit = water.clone();
        crate::tui::shore::illuminate(&app, &look, layout, Some(caret), &mut lit);
        assert_ne!(lit[caret].bg, water[caret].bg);
        for position in layout.foot.unwrap().positions() {
            assert_eq!(lit[position], water[position]);
        }
    }
}
