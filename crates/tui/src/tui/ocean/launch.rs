use std::{cell::RefCell, sync::LazyLock};

use codewhale_palette::{UiTheme, symbol_needs_text_contrast};
use codewhale_ratatui::{
    OceanRamp,
    color::{ColorDepth, contrast_ratio, mix_oklab, oklab_ramp, rgb},
    ocean::OceanPaintFacts,
    theme::LOGO_TOP,
};
use ratatui::{
    buffer::{Buffer, Cell},
    layout::Rect,
    style::{Color, Modifier},
};

static WATER: LazyLock<[Color; 256]> = LazyLock::new(|| {
    let shallows = mix_oklab(rgb(LOGO_TOP), rgb(0x159a9f), 0.74);
    let stops = [
        OceanRamp::DEEP,
        rgb(0x0a2c4a),
        rgb(0x0b546f),
        shallows,
        rgb(0xbbf3e8),
    ];
    std::array::from_fn(|index| oklab_ramp(&stops, index as f32 / 255.0))
});

const INDEXED_DITHER: [[u8; 8]; 8] = [
    [56, 13, 49, 25, 39, 7, 46, 19],
    [8, 41, 30, 2, 53, 18, 62, 28],
    [51, 17, 60, 34, 24, 42, 4, 36],
    [32, 1, 47, 9, 57, 12, 54, 23],
    [61, 37, 21, 43, 16, 29, 48, 10],
    [5, 27, 52, 6, 63, 35, 20, 44],
    [58, 33, 11, 40, 31, 0, 50, 15],
    [3, 45, 22, 59, 14, 55, 26, 38],
];

fn indexed_water(light: u8, threshold: u8) -> Color {
    let shade = u16::from(light) * 4;
    let dither = u16::from(threshold) * 4 + 2;
    Color::Indexed(233 + ((shade + dither) / 255) as u8)
}

fn illumination(x: f32, depth: f32) -> f32 {
    let transmission = 1.0 - depth;
    let crown = x + 0.57 * depth;
    let haze = (-2.6 * (crown - 0.82).powi(2)).exp();
    let surface = (-10.0 * depth).exp();
    let refracted = crown + 0.008 * (20.0 * crown + 3.0 * depth).sin();
    let shaft = |source: f32, aperture: f32| {
        let distance = (refracted - source) / (aperture + 0.032 * depth);
        (-distance * distance).exp()
    };
    let beams = 0.33 * shaft(0.81, 0.053)
        + 0.17 * shaft(0.736, 0.024)
        + 0.16 * shaft(0.94, 0.034)
        + 0.12 * shaft(0.59, 0.030)
        + 0.08 * shaft(0.38, 0.031);
    let cross_wave = (x * 33.0 - depth * 16.0 + 1.4 * (x * 12.0).sin()).sin();
    let swell = (depth * 83.0 + 2.5 * (x * 14.0 + depth * 9.0).sin()).sin();
    let ripple = (-4.0 * (cross_wave + 0.8 * swell).powi(2)).exp();
    let scattered = 0.045 + 0.32 * transmission + 0.15 * transmission * haze;
    scattered + (0.22 + 0.78 * transmission) * beams + surface * haze * (0.055 + 0.15 * ripple)
}

#[derive(Default)]
struct LightMap {
    width: usize,
    height: usize,
    levels: Vec<u8>,
}

impl LightMap {
    fn fit(&mut self, viewport: Rect) {
        let width = usize::from(viewport.width.min(512));
        let height = usize::from(viewport.height.min(256));
        if (width, height) == (self.width, self.height) {
            return;
        }
        self.width = width;
        self.height = height;
        self.levels.clear();
        self.levels.reserve(width * height);
        let dx = 0.25 / width as f32;
        let dy = 0.25 / height as f32;
        for y in 0..height {
            let depth = (y as f32 + 0.5) / height as f32;
            for x in 0..width {
                let u = (x as f32 + 0.5) / width as f32;
                let light = (illumination(u - dx, depth - dy)
                    + illumination(u + dx, depth - dy)
                    + illumination(u - dx, depth + dy)
                    + illumination(u + dx, depth + dy))
                    * 0.25;
                self.levels
                    .push((light * 255.0).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
}

thread_local! {
    static LIGHT: RefCell<LightMap> = RefCell::default();
}

fn water_for_ink(
    cell: &Cell,
    level: u8,
    shade: impl Fn(u8) -> Color,
    depth: ColorDepth,
    ui: &UiTheme,
) -> Option<Color> {
    let water = shade(level);
    if !symbol_needs_text_contrast(cell.symbol()) {
        return Some(water);
    }
    let ink = crate::tui::color_compat::project_ocean_ink(cell, cell.bg, depth, ui);
    let floor = if cell.fg == ui.border {
        1.0
    } else if cell.fg == ui.text_dim || cell.fg == ui.text_hint {
        3.0
    } else {
        4.5
    };
    [water, shade(level - level / 4), shade(level / 2)]
        .into_iter()
        .find(|ground| contrast_ratio(ink, *ground).is_some_and(|ratio| ratio >= floor))
}

pub(super) fn paint(
    viewport: Rect,
    area: Rect,
    buf: &mut Buffer,
    depth: ColorDepth,
    ui: &UiTheme,
    facts: &OceanPaintFacts<'_>,
) {
    let area = area.intersection(viewport).intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let indexed = depth == ColorDepth::Ansi256;
    const DITHER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    LIGHT.with_borrow_mut(|light| {
        light.fit(viewport);
        for y in area.top()..area.bottom() {
            let local_y = usize::from(y - viewport.y);
            let row = local_y * light.height / usize::from(viewport.height) * light.width;
            for x in area.left()..area.right() {
                let cell = &mut buf[(x, y)];
                if cell.bg != facts.ground
                    || cell.modifier.contains(Modifier::REVERSED)
                    || facts
                        .protected
                        .iter()
                        .any(|rect| rect.contains((x, y).into()))
                {
                    continue;
                }
                let local_x = usize::from(x - viewport.x);
                let col = local_x * light.width / usize::from(viewport.width);
                let level = light.levels[row + col];
                let shade = |value| {
                    if indexed {
                        indexed_water(value, INDEXED_DITHER[local_y % 8][local_x % 8])
                    } else {
                        let noise = (i16::from(DITHER[local_y % 4][local_x % 4]) * 2 - 15) / 15;
                        WATER[(i16::from(value) + noise).clamp(0, 255) as usize]
                    }
                };
                if let Some(water) = water_for_ink(cell, level, shade, depth, ui) {
                    cell.set_bg(water);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Style;

    #[test]
    fn indexed_water_dithers_between_neighboring_dark_grays() {
        for level in 0..=255 {
            let shades = (0..64)
                .map(|threshold| {
                    let Color::Indexed(shade) = indexed_water(level, threshold) else {
                        unreachable!()
                    };
                    shade
                })
                .collect::<Vec<_>>();
            assert!(shades.iter().all(|shade| (233..=237).contains(shade)));
            assert!(shades[63] - shades[0] <= 1);
        }
        assert_eq!(indexed_water(0, 63), Color::Indexed(233));
        assert_eq!(indexed_water(255, 0), Color::Indexed(237));
        assert_ne!(indexed_water(100, 0), indexed_water(100, 63));
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        let mut text = Cell::default();
        text.set_char('A');
        for ink in [ui.text_body, ui.text_hint, ui.text_dim] {
            text.set_fg(ink);
            for shade in 233..=237 {
                let water = Color::Indexed(shade);
                let projected = crate::tui::color_compat::project_ocean_ink(
                    &text,
                    water,
                    ColorDepth::Ansi256,
                    &ui,
                );
                assert!(
                    codewhale_ratatui::color::relative_luminance(projected).unwrap()
                        > codewhale_ratatui::color::relative_luminance(water).unwrap()
                );
                assert!(contrast_ratio(projected, water).unwrap() >= 3.0);
            }
        }
    }

    #[test]
    fn a_bright_shaft_preserves_prose_ink_across_the_whole_line() {
        let area = Rect::new(0, 0, 106, 39);
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        let facts = OceanPaintFacts::new(ui.surface_bg);
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256] {
            let mut text = Buffer::empty(area);
            text.set_style(area, Style::new().bg(ui.surface_bg));
            for x in 0..area.width {
                text[(x, 1)]
                    .set_char('A')
                    .set_fg(codewhale_palette::TEXT_SOFT);
            }
            let project = |cell: &Cell| {
                crate::tui::color_compat::project_ocean_ink(cell, cell.bg, depth, &ui)
            };
            let intended = project(&text[(0, 1)]);
            paint(area, area, &mut text, depth, &ui, &facts);
            for x in 0..area.width {
                let cell = &text[(x, 1)];
                assert_eq!(project(cell), intended, "ink changed at x={x} on {depth:?}");
                assert!(contrast_ratio(intended, cell.bg).unwrap() >= 4.5);
            }
        }
    }

    #[test]
    fn braille_uses_the_open_water_background_at_both_color_depths() {
        let area = Rect::new(0, 0, 110, 43);
        let at = (86, 1);
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        let facts = OceanPaintFacts::new(ui.surface_bg);
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256] {
            let mut blank = Buffer::empty(area);
            blank.set_style(area, Style::new().bg(ui.surface_bg));
            let mut logo = blank.clone();
            paint(area, area, &mut blank, depth, &ui, &facts);
            let water = blank[at].bg;
            assert_ne!(water, ui.surface_bg);
            logo[at].set_char('⠿').set_fg(water);
            paint(area, area, &mut logo, depth, &ui, &facts);
            assert_eq!(logo[at].bg, water);
            assert_eq!(logo[at].symbol(), "⠿");
        }
    }
}
