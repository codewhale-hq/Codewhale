//! The light, the water and the glass: what a frame looks like once the sea
//! has been poured over it, and what must never change.

use codewhale_ratatui::{
    Light, LightField, Plane, Role, Sea, Surface, Theme, TuiPalette,
    color::{contrast_ratio, relative_luminance},
    testing::Profile,
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

const FRAME: Rect = Rect::new(0, 0, 100, 30);
const SURFACES: [Surface; 5] = [
    Surface::Open,
    Surface::Above(1),
    Surface::Below(3),
    Surface::Left(28),
    Surface::Right(28),
];
const INKS: [Role; 7] = [
    Role::Foreground,
    Role::Muted,
    Role::Hint,
    Role::Accent,
    Role::Live,
    Role::Attention,
    Role::Danger,
];

fn painted(palette: TuiPalette) -> Theme {
    if palette.light() {
        Profile::LightTrue.theme().tui_palette(palette)
    } else {
        Profile::DarkTrue.theme().tui_palette(palette)
    }
}

/// Every reading ink, on the page and on every plane, all over the frame.
fn words(theme: &Theme) -> Buffer {
    let mut buf = Buffer::empty(FRAME);
    let mut grounds = vec![theme.bg(Role::Background)];
    grounds.extend(Plane::ALL.map(|plane| theme.plane(plane)));
    for y in FRAME.top()..FRAME.bottom() {
        let ground = grounds[usize::from(y) % grounds.len()];
        for (i, role) in INKS.into_iter().enumerate() {
            let x = i as u16 * 14;
            buf.set_style(Rect::new(x, y, 14.min(FRAME.width - x), 1), ground);
            buf.set_string(x, y, "words to read", theme.fg(role).patch(ground));
        }
    }
    buf
}

#[test]
fn every_word_can_still_be_read_in_every_theme_wherever_the_bar_is() {
    for palette in TuiPalette::ALL {
        let theme = painted(palette);
        let Some(sea) = Sea::for_theme(&theme) else {
            continue; // a background the terminal owns
        };
        let flat = words(&theme);
        for surface in SURFACES {
            for (full, light) in [
                (0, None),
                (90, None),
                (20, Some(Light::request(Rect::new(4, 6, 90, 8)))),
                (20, Some(Light::row(Rect::new(4, 6, 90, 2)))),
            ] {
                let mut buf = flat.clone();
                sea.pour(
                    &LightField::new(FRAME, surface)
                        .context_percent(full)
                        .lights(light),
                    &mut buf,
                );
                for y in FRAME.top()..FRAME.bottom() {
                    for x in FRAME.left()..FRAME.right() {
                        let (was, is) = (&flat[(x, y)], &buf[(x, y)]);
                        assert_eq!((was.symbol(), was.fg), (is.symbol(), is.fg));
                        if is.symbol() == " " {
                            continue;
                        }
                        let floor = contrast_ratio(was.fg, was.bg).unwrap().min(4.5);
                        let now = contrast_ratio(is.fg, is.bg).unwrap();
                        assert!(
                            now + 0.03 >= floor,
                            "{} {surface:?} {full}% at {x},{y}: {now:.2} < {floor:.2}",
                            palette.name()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_flat_page_is_exactly_the_page_and_glass_keeps_its_step() {
    for palette in [TuiPalette::Deep, TuiPalette::Shallows, TuiPalette::Dracula] {
        let theme = painted(palette);
        let sea = Sea::for_theme(&theme).unwrap();
        let page = theme.color(Role::Background).unwrap();
        assert_eq!(sea.wet(page, sea.flat()), page);
        for level in [0.05, 0.3, 0.5] {
            let water = relative_luminance(sea.wet(page, level)).unwrap();
            for plane in [Plane::Quiet, Plane::Yours, Plane::Raised, Plane::Picked] {
                let flat = theme.plane_color(plane).unwrap();
                let step = relative_luminance(flat).unwrap() - relative_luminance(page).unwrap();
                let wet = relative_luminance(sea.wet(flat, level)).unwrap() - water;
                assert!(
                    step * wet > 0.0,
                    "{} {plane:?} still stands off the water at {level}",
                    palette.name()
                );
            }
        }
    }
}

/// How light a color looks, from 0 to 1.
fn lightness(color: Color) -> f32 {
    let light = relative_luminance(color).expect("water is always a color");
    if light <= 0.008_856 {
        9.033 * light
    } else {
        1.16 * light.cbrt() - 0.16
    }
}

/// Near the surface every plane is about as light as its words allow, and deep
/// down about as dark. The row you are on still has to be seen on its panel,
/// and your own words on the water.
#[test]
fn the_row_you_are_on_and_your_own_words_stand_out_in_any_light() {
    let levels = || (0..=20).map(|i| i as f32 * 0.05);
    for palette in TuiPalette::ALL {
        let theme = painted(palette);
        let Some(sea) = Sea::for_theme(&theme) else {
            continue;
        };
        let [row, panel, bar] = [Plane::Picked, Plane::Raised, Plane::Bar]
            .map(|plane| theme.plane_color(plane).expect("a theme with a sea"));
        for under in [panel, bar] {
            let step = lightness(row) - lightness(under);
            for level in levels() {
                let wet = lightness(sea.wet(row, level)) - lightness(sea.wet(under, level));
                assert!(
                    wet * step.signum() >= (step.abs() * 0.4).min(0.03),
                    "{palette:?} at {level}: {wet} of {step}"
                );
            }
        }
    }
    for palette in [TuiPalette::Deep, TuiPalette::Shallows] {
        let theme = painted(palette);
        let sea = Sea::for_theme(&theme).unwrap();
        let page = theme.color(Role::Background).unwrap();
        let yours = theme.plane_over(page, Plane::Yours, 0.55).bg.unwrap();
        for level in levels().filter(|level| *level <= 0.6) {
            let wet = lightness(sea.wet(yours, level)) - lightness(sea.water(level));
            assert!(wet >= 0.014, "{palette:?} at {level}: {wet}");
        }
    }
}

/// A band of light fades out along its row and passes the colors of other planes
/// on the way. None of them may stand out as a darker or a lighter cell.
#[test]
fn a_plane_fades_into_the_page_without_a_step_in_any_light() {
    for palette in TuiPalette::ALL {
        let theme = painted(palette);
        let (Some(sea), Some(page)) = (Sea::for_theme(&theme), theme.bg(Role::Background).bg)
        else {
            continue;
        };
        for plane in Plane::ALL {
            for level in (0..=20).map(|i| i as f32 * 0.05) {
                let row: Vec<Color> = (0..=60)
                    .filter_map(|i| theme.plane_over(page, plane, i as f32 / 60.0).bg)
                    .map(|ground| sea.wet(ground, level))
                    .collect();
                for cells in row.windows(3) {
                    let [before, cell, after] = [0, 1, 2].map(|i| {
                        relative_luminance(cells[i]).expect("water is always a color") + 0.05
                    });
                    let (low, high) = (before.min(after), before.max(after));
                    assert!(
                        cell > low / 1.03 && cell < high * 1.03,
                        "{palette:?} {plane:?} at {level}: {cells:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn water_leaves_alone_what_is_not_its_own() {
    let theme = painted(TuiPalette::Deep);
    let sea = Sea::for_theme(&theme).unwrap();
    let mut buf = Buffer::empty(FRAME);
    buf.set_style(FRAME, theme.bg(Role::Background));
    buf[(2, 0)].set_style(Style::default().bg(Color::Reset));
    buf[(3, 0)].set_style(Style::default().bg(Color::Blue));
    buf[(4, 0)].set_style(theme.bg(Role::Primary));
    buf[(5, 0)].modifier.insert(Modifier::REVERSED);
    let before = buf.clone();
    let field = LightField::new(FRAME, Surface::Above(1)).dry(Rect::new(6, 0, 3, 1));
    sea.pour(&field, &mut buf);
    for x in 2..9 {
        assert_eq!(buf[(x, 0)], before[(x, 0)], "cell {x}");
    }
    assert_ne!(buf[(12, 0)], before[(12, 0)], "the bar is lit");
}

#[test]
fn only_truecolor_on_a_ground_the_theme_owns_gets_water() {
    for profile in [
        Profile::Dark256,
        Profile::Light256,
        Profile::Ansi16,
        Profile::UnknownGround,
        Profile::NoColor,
        Profile::Ascii,
    ] {
        assert_eq!(Sea::for_theme(&profile.theme().sea()), None, "{profile:?}");
    }
    let dark = Profile::DarkTrue.theme();
    assert_eq!(
        Sea::for_theme(&dark.tui_palette(TuiPalette::Terminal)),
        None
    );
    assert_eq!(Sea::for_theme(&dark.sea().without_base_ground()), None);
    assert!(Sea::for_theme(&dark.sea()).is_some());
}

#[test]
fn every_theme_has_a_sea_of_its_own_and_none_is_a_block_of_color() {
    for palette in TuiPalette::ALL {
        let theme = painted(palette);
        let Some(sea) = Sea::for_theme(&theme) else {
            continue;
        };
        let light = |level| relative_luminance(sea.water(level)).unwrap();
        let steps: Vec<f32> = (0..=10).map(|i| light(i as f32 / 10.0)).collect();
        assert!(
            steps.windows(2).all(|two| two[0] <= two[1]),
            "{} gets lighter toward the surface: {steps:?}",
            palette.name()
        );
    }
}

#[test]
fn a_request_is_the_brightest_thing_on_the_screen() {
    let theme = painted(TuiPalette::Deep);
    let sea = Sea::for_theme(&theme).unwrap();
    let ask = Rect::new(10, 14, 70, 6);
    let mut buf = Buffer::empty(FRAME);
    buf.set_style(FRAME, theme.bg(Role::Background));
    buf.set_style(ask, theme.plane(Plane::Yours));
    sea.pour(
        &LightField::new(FRAME, Surface::Above(1))
            .context_percent(20)
            .light(Light::request(ask)),
        &mut buf,
    );
    let lum = |x, y| relative_luminance(buf[(x, y)].bg).unwrap();
    let top = lum(40, 14);
    for y in FRAME.top()..FRAME.bottom() {
        for x in FRAME.left()..FRAME.right() {
            if !ask.contains((x, y).into()) {
                assert!(lum(x, y) < top, "{x},{y} outshines the request");
            }
        }
    }
    assert!(lum(40, 19) < top, "and it sinks to plain glass");
}

#[test]
fn a_plane_drawn_with_its_edge_glyph_gets_wet_with_it() {
    let theme = painted(TuiPalette::Deep);
    let sea = Sea::for_theme(&theme).unwrap();
    let page = theme.color(Role::Background).unwrap();
    let mut buf = Buffer::empty(FRAME);
    buf.set_style(FRAME, theme.plane(Plane::Bar));
    // A tab cut out of the bar: half a cell of page, drawn as ink.
    buf[(20, 0)].set_symbol("▐").set_fg(page);
    buf[(21, 0)].set_bg(page);
    sea.pour(&LightField::new(FRAME, Surface::Above(1)), &mut buf);
    assert_eq!(buf[(20, 0)].fg, buf[(21, 0)].bg, "the cut has no seam");
}

#[test]
fn it_stays_inside_the_buffer_and_the_frame() {
    let theme = painted(TuiPalette::Deep);
    let sea = Sea::for_theme(&theme).unwrap();
    let area = Rect::new(5, 5, 20, 6);
    let mut buf = Buffer::empty(area);
    buf.set_style(area, theme.bg(Role::Background));
    sea.pour(
        &LightField::new(Rect::new(0, 0, 200, 90), Surface::Left(8)),
        &mut buf,
    );
    let mut empty = Buffer::empty(Rect::ZERO);
    sea.pour(&LightField::new(FRAME, Surface::Open), &mut empty);
}
