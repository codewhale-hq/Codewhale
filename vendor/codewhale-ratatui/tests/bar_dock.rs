//! Bar icon dock, three-stage shedding, DockIcon modes, PNG encoding,
//! Kitty placeholder preservation, and BarTooltip anchoring.

use std::path::Path;

use codewhale_ratatui::{
    Bar, BarFact, BarSize, BarTab, BarTarget, DockIcon, DockIconKind, Hue, LightField, Logo,
    LogoShow, Paint, Picture, PictureShelf, Plane, Role, Sea, Surface, WorkbarPanel,
    WorkbarPlacement, paint_dusk, paint_link, picture::dock_icon_png, testing::Profile,
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
};

fn dark_sea_theme() -> codewhale_ratatui::Theme {
    Profile::DarkTrue.theme().sea()
}

#[test]
fn bottom_bar_tabs_start_without_brand_offset() {
    let theme = dark_sea_theme();
    let tabs = [BarTab::new("one", "First conversation")];
    let facts = [BarFact::new("model", "Model", "step-5").strong()];
    let frame = Rect::new(0, 0, 120, 32);

    let top_bar = Bar::new(&tabs, &facts)
        .place(WorkbarPlacement::Top)
        .size(BarSize::Line)
        .selected(Some(0));
    let top_layout = top_bar.layout(frame);
    let top_tab = top_bar
        .hitboxes(frame, &theme)
        .into_iter()
        .find(|h| h.target == BarTarget::Tab(0))
        .expect("top tab hitbox")
        .area;
    assert_eq!(top_tab.x, top_layout.brand.right() + 2);

    let bot_bar = Bar::new(&tabs, &facts)
        .place(WorkbarPlacement::Bottom)
        .size(BarSize::Line)
        .selected(Some(0));
    let bot_layout = bot_bar.layout(frame);
    let bot_tab = bot_bar
        .hitboxes(frame, &theme)
        .into_iter()
        .find(|h| h.target == BarTarget::Tab(0))
        .expect("bottom tab hitbox")
        .area;
    assert_eq!(bot_tab.x, bot_layout.line.x + 3);
    assert!(
        bot_tab.x < top_tab.x,
        "bottom tabs must not reserve room for the name on the left ({} vs {})",
        bot_tab.x,
        top_tab.x
    );
}

#[test]
fn disconnected_dock_uses_the_space_between_tabs_and_chevron() {
    let theme = dark_sea_theme();
    for (count, label) in [
        (6, "not connected"),
        (6, "deepseek-v4-flash"),
        (11, "deepseek-v4-flash"),
    ] {
        let tabs = vec![BarTab::new("one", "New session"); count];
        let facts = [
            BarFact::panel(WorkbarPanel::Tasks, ""),
            BarFact::panel(WorkbarPanel::Fleet, ""),
            BarFact::panel(WorkbarPanel::Terminal, ""),
            BarFact::panel(WorkbarPanel::Files, ""),
            BarFact::panel(WorkbarPanel::Context, ""),
            BarFact::panel(WorkbarPanel::Git, ""),
            BarFact::panel(WorkbarPanel::Cost, ""),
            BarFact::new("model", "Model", label)
                .logo(Logo::new("deepseek", "DeepSeek"))
                .strong()
                .keep(9),
        ];
        for width in [40, 59, 60, 61, 79, 80, 120] {
            let frame = Rect::new(4, 2, width, 24);
            let bar = Bar::new(&tabs, &facts).selected(Some(0));
            let mut buf = Buffer::empty(frame);
            bar.paint(frame, &mut buf, &theme);
            let text: String = buf.content().iter().map(|c| c.symbol()).collect();
            assert_eq!(text.matches(label).count(), 1, "{width}, {count}, {text}");
            let hits = bar.hitboxes(frame, &theme);
            let check = |target| {
                let mut found = hits.iter().filter(|h| h.target == target);
                let area = found
                    .next()
                    .unwrap_or_else(|| panic!("{width}: {target:?}"))
                    .area;
                assert!(found.next().is_none(), "{width}: duplicate {target:?}");
                for x in area.x..area.right() {
                    assert_eq!(
                        bar.target_at(frame, (x, area.y).into(), &theme),
                        Some(target)
                    );
                }
            };
            check(BarTarget::Tab(0));
            assert!(!hits.iter().any(|h| h.target == BarTarget::MoreTabs));
            check(BarTarget::Chevron);
            check(BarTarget::Fact(7));
            check(BarTarget::NewTab);
            if width >= 60 {
                for i in 0..7 {
                    check(BarTarget::Fact(i));
                }
            }
            if width == 120 {
                assert_eq!(text.matches("codewhale").count(), 1);
            }
        }
    }
}

#[test]
fn localized_open_panel_retains_the_reading_and_every_target_at_eighty_columns() {
    let theme = dark_sea_theme();
    let tabs = [BarTab::new("one", "Session")];
    let model = "deepseek/deepseek-v4.1-flash";
    let mut facts = [
        BarFact::panel(WorkbarPanel::Tasks, ""),
        BarFact::panel(WorkbarPanel::Fleet, "12"),
        BarFact::panel(WorkbarPanel::Terminal, "12"),
        BarFact::panel(WorkbarPanel::Files, ""),
        BarFact::panel(WorkbarPanel::Context, "100%"),
        BarFact::panel(WorkbarPanel::Git, ""),
        BarFact::panel(WorkbarPanel::Cost, ""),
        BarFact::panel(WorkbarPanel::Jobs, "1"),
        BarFact::panel(WorkbarPanel::Notes, "").rare(false),
        BarFact::new("model", "Model", model)
            .logo(Logo::new("openrouter", "OpenRouter"))
            .strong()
            .keep(9),
    ];
    facts[4].name = "コンテキスト".into();
    facts[2].name = "Trình dòng lệnh".into();
    for (open, reading, label) in [(4, "100%", "コ"), (2, "12", "Tr")] {
        for place in [WorkbarPlacement::Top, WorkbarPlacement::Bottom] {
            let frame = Rect::new(4, 2, 80, 24);
            let bar = Bar::new(&tabs, &facts)
                .place(place)
                .size(BarSize::Open)
                .selected(Some(0))
                .open_fact(Some(open))
                .whale(Picture::Kitty(42))
                .show(LogoShow::Pictures);
            let mut buf = Buffer::empty(frame);
            bar.paint(frame, &mut buf, &theme);
            let hits = bar.hitboxes(frame, &theme);
            for target in [BarTarget::Tab(0), BarTarget::Chevron]
                .into_iter()
                .chain((0..facts.len()).map(BarTarget::Fact))
            {
                let area = hits
                    .iter()
                    .find(|h| h.target == target)
                    .unwrap_or_else(|| panic!("{target:?} missing for {place:?} and {open}"))
                    .area;
                for x in area.x..area.right() {
                    assert_eq!(
                        bar.target_at(frame, (x, area.y).into(), &theme),
                        Some(target)
                    );
                }
                let text: String = (area.x..area.right())
                    .map(|x| buf[(x, area.y)].symbol())
                    .collect();
                if target == BarTarget::Fact(open) {
                    assert!(text.contains(label) && text.contains(reading), "{text}");
                } else if target == BarTarget::Fact(9) {
                    assert!(text.contains("dee") && text.contains('…'), "{text}");
                }
            }
        }
    }
}

#[test]
fn three_stage_shedding_drops_plain_then_sheds_text_then_drops_icons() {
    let theme = dark_sea_theme();
    let tabs = [BarTab::new("one", "Session")];
    let facts = [
        BarFact::new("plain_low", "Branch", "feature-branch-name").keep(1),
        BarFact::panel(WorkbarPanel::Tasks, "12/20").keep(2),
        BarFact::panel(WorkbarPanel::Fleet, "4 running").keep(3),
        BarFact::panel(WorkbarPanel::Files, "18 files").keep(4),
        BarFact::panel(WorkbarPanel::Context, "62%").keep(6),
        BarFact::panel(WorkbarPanel::Cost, "$1.42").keep(7),
        BarFact::new("model", "Model", "step-5")
            .logo(Logo::new("opencode-go", "OpenCode Go"))
            .strong()
            .keep(9),
    ];

    let widths = |frame_w: u16| -> Vec<(usize, u16)> {
        let frame = Rect::new(0, 0, frame_w, 32);
        let bar = Bar::new(&tabs, &facts)
            .place(WorkbarPlacement::Top)
            .size(BarSize::Line)
            .selected(Some(0))
            .open_fact(Some(4));
        bar.hitboxes(frame, &theme)
            .into_iter()
            .filter_map(|h| match h.target {
                BarTarget::Fact(i) => Some((i, h.area.width)),
                _ => None,
            })
            .collect()
    };

    let wide = widths(180);
    assert!(
        wide.iter().any(|(i, _)| *i == 0),
        "plain fact fits when wide"
    );

    // Narrow enough that plain fact (0) drops while icon facts stay visible.
    let mid = widths(100);
    assert!(
        !mid.iter().any(|(i, _)| *i == 0),
        "stage 1: plain fact drops before icon facts shed"
    );
    assert!(
        mid.iter().any(|(i, w)| *i == 1 && *w == 2),
        "stage 2: low-keep icon fact sheds text to 2-cell icon before dropping: {mid:?}"
    );
    assert!(
        mid.iter().any(|(i, _)| *i == 4),
        "open fact survives stage 2"
    );
    assert!(
        mid.iter().any(|(i, _)| *i == 6),
        "strong high-keep model fact survives stage 2"
    );

    // Very narrow: stage 3 drops low-keep icons, open fact & strong model survive longest.
    assert_eq!(widths(60).len(), mid.len());
    let tight = widths(56);
    assert!(
        tight.len() < mid.len(),
        "stage 3 drops icons when strip is very narrow"
    );
    assert!(
        tight.iter().any(|(i, _)| *i == 4),
        "open fact is dropped last: {tight:?}"
    );
}

#[test]
fn rare_panels_hide_when_empty_and_closed_but_appear_when_populated_or_open() {
    let theme = dark_sea_theme();
    let tabs = [BarTab::new("one", "Session")];
    let frame = Rect::new(0, 0, 140, 32);

    let empty_facts = [
        BarFact::panel(WorkbarPanel::Tasks, "2/3"),
        BarFact::panel(WorkbarPanel::Jobs, ""),
        BarFact::panel(WorkbarPanel::Notes, ""),
    ];
    let closed_bar = Bar::new(&tabs, &empty_facts).selected(Some(0));
    let hits: Vec<usize> = closed_bar
        .hitboxes(frame, &theme)
        .into_iter()
        .filter_map(|h| match h.target {
            BarTarget::Fact(i) => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(
        hits,
        vec![0],
        "empty rare Jobs/Notes stay hidden when closed"
    );

    let open_jobs = Bar::new(&tabs, &empty_facts)
        .selected(Some(0))
        .open_fact(Some(1));
    let hits: Vec<usize> = open_jobs
        .hitboxes(frame, &theme)
        .into_iter()
        .filter_map(|h| match h.target {
            BarTarget::Fact(i) => Some(i),
            _ => None,
        })
        .collect();
    assert!(hits.contains(&1), "rare Jobs appears when opened");

    let populated = [
        BarFact::panel(WorkbarPanel::Tasks, "2/3"),
        BarFact::panel(WorkbarPanel::Jobs, "1"),
        BarFact::panel(WorkbarPanel::Notes, "2"),
    ];
    let pop_bar = Bar::new(&tabs, &populated).selected(Some(0));
    let hits: Vec<usize> = pop_bar
        .hitboxes(frame, &theme)
        .into_iter()
        .filter_map(|h| match h.target {
            BarTarget::Fact(i) => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(hits, vec![0, 1, 2], "populated rare panels appear");
}

#[test]
fn quiet_empty_icon_is_muted_and_open_fact_paints_lit_pill() {
    let theme = dark_sea_theme();
    let tabs = [BarTab::new("one", "Session")];
    let facts = [
        BarFact::panel(WorkbarPanel::Terminal, ""),
        BarFact::panel(WorkbarPanel::Tasks, "2/3"),
    ];
    let frame = Rect::new(0, 0, 120, 32);
    let bar = Bar::new(&tabs, &facts).selected(Some(0)).open_fact(Some(1));
    let mut buf = Buffer::empty(frame);
    bar.paint(frame, &mut buf, &theme);

    let hits = bar.hitboxes(frame, &theme);
    let term_area = hits
        .iter()
        .find(|h| h.target == BarTarget::Fact(0))
        .expect("terminal hitbox")
        .area;
    assert_eq!(
        buf[(term_area.x, term_area.y)].fg,
        theme.color(Role::Muted).unwrap(),
        "empty closed dock icon renders in muted ink"
    );

    let tasks_area = hits
        .iter()
        .find(|h| h.target == BarTarget::Fact(1))
        .expect("tasks hitbox")
        .area;
    assert_eq!(buf[(tasks_area.x, tasks_area.y)].symbol(), "▐");
    assert_eq!(buf[(tasks_area.right() - 1, tasks_area.y)].symbol(), "▌");
    assert_eq!(
        buf[(tasks_area.x + 1, tasks_area.y)].bg,
        theme.plane_color(Plane::Picked).unwrap()
    );
}

#[test]
fn dock_icon_provenance_and_three_step_rendering_modes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let icons_dir = root.join("vendor/codewhale-design/icons");
    for kind in DockIconKind::ALL {
        let svg_path = icons_dir.join(format!("{}.svg", kind.design_name()));
        assert!(
            svg_path.exists(),
            "missing vendored icon {}",
            svg_path.display()
        );
        let svg = kind.svg("#86bfff", Some(0.5));
        assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"));
        assert!(svg.contains("stroke=\"#86bfff\""));
    }

    let theme = dark_sea_theme();
    let ascii = Profile::Ascii.theme();

    // Context text fallback changes across fill levels.
    let mut uni_glyphs = Vec::new();
    let mut asc_glyphs = Vec::new();
    for fill in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        DockIcon::new(DockIconKind::Context)
            .fill(fill)
            .show(LogoShow::Letters)
            .paint(Rect::new(0, 0, 2, 1), &mut buf, &theme);
        uni_glyphs.push(buf[(0, 0)].symbol().to_owned());

        let mut abuf = Buffer::empty(Rect::new(0, 0, 2, 1));
        DockIcon::new(DockIconKind::Context)
            .fill(fill)
            .show(LogoShow::Letters)
            .paint(Rect::new(0, 0, 2, 1), &mut abuf, &ascii);
        asc_glyphs.push(abuf[(0, 0)].symbol().to_owned());
    }
    assert_eq!(uni_glyphs, ["○", "◔", "◑", "◕", "●"]);
    assert_eq!(asc_glyphs, ["o", "c", "C", "O", "#"]);

    // Braille Dots mode at 4x2 adds fill dots as Context increases.
    let dot_bits = |fill: f32| -> u32 {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        DockIcon::new(DockIconKind::Context)
            .fill(fill)
            .show(LogoShow::Dots)
            .paint(Rect::new(0, 0, 4, 2), &mut buf, &theme);
        buf.content()
            .iter()
            .filter_map(|c| c.symbol().chars().next())
            .filter(|&ch| ('\u{2800}'..='\u{28ff}').contains(&ch))
            .map(|ch| (ch as u32 - 0x2800).count_ones())
            .sum()
    };
    assert!(dot_bits(0.9) > dot_bits(0.0), "context dots fill up");

    // Pictures mode places Kitty placeholder with exact 24-bit RGB ID.
    let mut pbuf = Buffer::empty(Rect::new(0, 0, 2, 1));
    DockIcon::new(DockIconKind::Tasks)
        .picture(Picture::Kitty(0x00ab_cdef))
        .show(LogoShow::Pictures)
        .paint(Rect::new(0, 0, 2, 1), &mut pbuf, &theme);
    assert!(pbuf[(0, 0)].symbol().starts_with('\u{10eeee}'));
    assert_eq!(pbuf[(0, 0)].fg, Color::Rgb(0xab, 0xcd, 0xef));
}

#[test]
fn dock_icon_png_decodes_cleanly_and_shelf_caches_keys() {
    let png_empty = dock_icon_png(DockIconKind::Context, [0x86, 0xbf, 0xff], Some(0.0));
    let png_full = dock_icon_png(DockIconKind::Context, [0x86, 0xbf, 0xff], Some(0.85));

    let img_empty = image::load_from_memory(&png_empty)
        .expect("valid PNG (empty)")
        .to_rgba8();
    let img_full = image::load_from_memory(&png_full)
        .expect("valid PNG (full)")
        .to_rgba8();
    assert_eq!(img_empty.dimensions(), (32, 32));
    assert_eq!(img_full.dimensions(), (32, 32));

    let lit_empty = img_empty.pixels().filter(|p| p[3] > 32).count();
    let lit_full = img_full.pixels().filter(|p| p[3] > 32).count();
    assert!(lit_empty > 40, "stroke has visible pixels: {lit_empty}");
    assert!(
        lit_full > lit_empty,
        "filled context tube has more lit pixels ({lit_full} vs {lit_empty})"
    );
    for px in img_full.pixels().filter(|p| p[3] > 0) {
        assert_eq!([px[0], px[1], px[2]], [0x86, 0xbf, 0xff]);
    }

    let theme = dark_sea_theme();
    let mut shelf = PictureShelf::new(0x0010_0000);
    let a = shelf
        .dock_icon(
            DockIconKind::Tasks,
            &theme,
            Some(Hue::Sky),
            false,
            None,
            2,
            1,
        )
        .expect("resolved RGB");
    let a2 = shelf
        .dock_icon(
            DockIconKind::Tasks,
            &theme,
            Some(Hue::Sky),
            false,
            None,
            2,
            1,
        )
        .expect("cached");
    assert_eq!(a, a2);
    let sent = shelf.take().expect("queued kitty_send");
    assert_eq!(sent.matches("a=T").count(), 1);
    assert_eq!(shelf.take(), None);
}

#[test]
fn kitty_placeholders_keep_image_id_under_sea_link_and_dusk() {
    let theme = dark_sea_theme();
    let sea = Sea::for_theme(&theme).expect("truecolor sea");
    let area = Rect::new(0, 0, 20, 4);
    let mut buf = Buffer::empty(area);
    buf.set_style(area, theme.plane(Plane::Bar));
    assert!(Picture::Kitty(0x0055_aa33).place(Rect::new(4, 1, 2, 1), &mut buf));

    paint_link(Rect::new(3, 1, 6, 1), &mut buf, &theme);
    paint_dusk(area, &mut buf, &theme, 0.5);
    sea.pour(&LightField::new(area, Surface::Above(1)), &mut buf);

    assert_eq!(buf[(4, 1)].fg, Color::Rgb(0x55, 0xaa, 0x33));
    assert_eq!(buf[(5, 1)].fg, Color::Rgb(0x55, 0xaa, 0x33));
    assert!(buf[(4, 1)].symbol().starts_with('\u{10eeee}'));
}

#[test]
fn bar_tooltip_anchors_inside_frame_on_all_four_edges_and_skips_open_fact() {
    let theme = dark_sea_theme();
    let tabs = [BarTab::new("one", "Session")];
    let facts = [
        BarFact::panel(WorkbarPanel::Tasks, "2/3")
            .summary("2 of 3 steps done")
            .shortcut("Alt+1"),
        BarFact::panel(WorkbarPanel::Context, "42%")
            .summary("Context 42% used")
            .shortcut("Alt+5"),
    ];
    let frame = Rect::new(0, 0, 120, 32);

    for (place, size) in [
        (WorkbarPlacement::Top, BarSize::Line),
        (WorkbarPlacement::Bottom, BarSize::Line),
        (WorkbarPlacement::Left, BarSize::Open),
        (WorkbarPlacement::Right, BarSize::Open),
    ] {
        let bar = Bar::new(&tabs, &facts)
            .place(place)
            .size(size)
            .selected(Some(0))
            .hovered(Some(BarTarget::Fact(1)));
        let (rect, tip) = bar
            .tooltip(frame, &theme)
            .expect("hovered dock fact yields tooltip");
        assert_eq!(rect.intersection(frame), rect, "{place:?}: inside frame");

        let mut buf = Buffer::empty(frame);
        tip.paint(rect, &mut buf, &theme);
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Context"), "{place:?}: title missing");
        assert!(text.contains("Alt+5"), "{place:?}: shortcut missing");

        // When that same fact is already open, no tooltip is shown.
        let open_bar = bar.open_fact(Some(1));
        assert!(open_bar.tooltip(frame, &theme).is_none());
    }
}

#[test]
fn column_dock_widens_for_open_fact_and_shows_marks_in_narrow_rail() {
    let theme = dark_sea_theme();
    let tabs = [BarTab::new("one", "Session")];
    let facts = [
        BarFact::panel(WorkbarPanel::Tasks, "2/3"),
        BarFact::panel(WorkbarPanel::Context, "42%"),
    ];
    let frame = Rect::new(0, 0, 120, 32);

    let closed_side = Bar::new(&tabs, &facts)
        .place(WorkbarPlacement::Left)
        .size(BarSize::Open)
        .side_width(28)
        .selected(Some(0));
    let open_side = closed_side.clone().open_fact(Some(0));
    assert!(
        open_side.layout(frame).bar.width >= 34,
        "wide column widens for open panel"
    );
    assert!(open_side.layout(frame).bar.width > closed_side.layout(frame).bar.width);

    let narrow = Bar::new(&tabs, &facts)
        .place(WorkbarPlacement::Left)
        .size(BarSize::Line)
        .selected(Some(0));
    let narrow_fact_hits: Vec<_> = narrow
        .hitboxes(frame, &theme)
        .into_iter()
        .filter(|h| matches!(h.target, BarTarget::Fact(_)))
        .collect();
    assert_eq!(
        narrow_fact_hits.len(),
        2,
        "narrow rail shows dock icon marks"
    );

    let mut buf = Buffer::empty(frame);
    open_side.paint(frame, &mut buf, &theme);
    let _ = Style::default();
}

#[test]
fn side_column_names_its_tools_and_never_shows_half_a_number() {
    let theme = dark_sea_theme();
    let tabs = [BarTab::new("one", "Session")];
    let facts = [
        BarFact::panel(WorkbarPanel::Tasks, "2/3"),
        BarFact::panel(WorkbarPanel::Git, "+1284").and("-460", Role::Danger),
        BarFact::panel(WorkbarPanel::Cost, "$123456789012345678901.67"),
    ];
    let frame = Rect::new(0, 0, 120, 32);
    for place in [WorkbarPlacement::Left, WorkbarPlacement::Right] {
        let bar = Bar::new(&tabs, &facts)
            .place(place)
            .size(BarSize::Line)
            .selected(Some(0));
        let mut buf = Buffer::empty(frame);
        bar.paint(frame, &mut buf, &theme);
        let edge = bar.layout(frame).bar;
        let rows: Vec<String> = bar
            .hitboxes(frame, &theme)
            .into_iter()
            .filter(|hit| matches!(hit.target, BarTarget::Fact(_)))
            .map(|hit| {
                assert_eq!(hit.area.intersection(edge), hit.area, "{place:?}");
                (hit.area.x..hit.area.right())
                    .map(|x| buf[(x, hit.area.y)].symbol())
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_owned()
            })
            .collect();
        let ends = ["Tasks 2/3", "Git +1284 -460", "\u{2026}"];
        for (row, end) in rows.iter().zip(ends) {
            assert!(row.ends_with(end), "{place:?}: {row}");
        }
    }
}

#[test]
fn a_compact_strip_keeps_the_steady_reading_and_the_title_as_it_narrows() {
    let theme = dark_sea_theme();
    let tabs = [
        BarTab::new("one", "Fix authentication refresh in the login service"),
        BarTab::new("two", "Review Fleet scheduling"),
    ];
    let facts = [
        BarFact::panel(WorkbarPanel::Tasks, ""),
        BarFact::panel(WorkbarPanel::Files, ""),
        BarFact::panel(WorkbarPanel::Context, "42%")
            .steady()
            .longer(vec![
                "Context 42% · 84k / 200k".into(),
                "42% · 84k / 200k".into(),
                "Context 42%".into(),
            ]),
        BarFact::new("model", "Model", "deepseek-v4.1-flash")
            .logo(Logo::new("deepseek", "DeepSeek"))
            .strong()
            .keep(9),
    ];
    for (width, reading) in [
        (40, "42%"),
        (60, "42%"),
        (80, "Context 42%"),
        (120, "Context 42% · 84k / 200k"),
    ] {
        let frame = Rect::new(0, 0, width, 24);
        let bar = Bar::new(&tabs, &facts)
            .selected(Some(0))
            .compact(true)
            .beyond(7);
        let layout = bar.layout(frame);
        assert_eq!((layout.bar.height, layout.content.y), (1, 1));
        assert_eq!(layout.room(), layout.content);
        assert!(layout.edge.is_empty());
        let mut buf = Buffer::empty(frame);
        bar.paint(frame, &mut buf, &theme);
        let row: String = (0..width).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(row.contains(reading), "{width}: {row}");
        assert!(row.contains("Fix a"), "{width}: {row}");
        let hits = bar.hitboxes(frame, &theme);
        for target in [
            BarTarget::Tab(0),
            BarTarget::NewTab,
            BarTarget::Fact(2),
            BarTarget::Fact(3),
            BarTarget::Chevron,
        ] {
            assert!(
                hits.iter().any(|hit| hit.target == target),
                "{width}: {target:?} {row}"
            );
        }
        assert!(
            !hits.iter().any(|hit| hit.target == BarTarget::MoreTabs),
            "{width}: unexpected MoreTabs in {row}"
        );
        let areas: Vec<_> = hits
            .iter()
            .filter(|hit| !matches!(hit.target, BarTarget::Grip | BarTarget::Edge))
            .collect();
        for (i, a) in areas.iter().enumerate() {
            for b in &areas[i + 1..] {
                assert!(!a.area.intersects(b.area), "{width}: {a:?} {b:?}");
            }
        }
        let open = bar.size(BarSize::Open).open_rows(4).layout(frame);
        assert_eq!(open.edge.y, open.bar.bottom());
    }
}

#[test]
fn compact_controls_stay_disjoint_with_wide_titles_and_many_saved_sessions() {
    let theme = dark_sea_theme();
    let tabs = [
        BarTab::new("active", "整理對話记录 🐋"),
        BarTab::new("short", "a"),
    ];
    let facts = [BarFact::panel(WorkbarPanel::Context, "~99%").steady()];
    let bar = Bar::new(&tabs, &facts)
        .compact(true)
        .selected(Some(0))
        .beyond(3_500);
    for width in 16..=120 {
        let frame = Rect::new(0, 0, width, 8);
        let mut buffer = Buffer::empty(frame);
        bar.paint(frame, &mut buffer, &theme);
        let hits = bar.hitboxes(frame, &theme);
        let controls: Vec<_> = hits
            .iter()
            .filter(|hit| hit.target != BarTarget::Grip)
            .collect();
        for (index, hit) in controls.iter().enumerate() {
            assert_eq!(hit.area.intersection(frame), hit.area, "{width}");
            for other in &controls[index + 1..] {
                assert!(
                    !hit.area.intersects(other.area),
                    "{width}: {hit:?} {other:?}"
                );
            }
        }
        assert!(controls.iter().any(|hit| hit.target == BarTarget::NewTab));
        assert!(!controls.iter().any(|hit| hit.target == BarTarget::MoreTabs));
        if width >= 32 {
            assert!(controls.iter().any(|hit| hit.target == BarTarget::Fact(0)));
        }
    }
}
