use std::{cell::RefCell, sync::LazyLock};

use codewhale_palette::{UiTheme, symbol_needs_text_contrast};
use codewhale_ratatui::{
    OceanRamp,
    color::{ColorDepth, contrast_ratio, mix_oklab, oklab_ramp, rgb, rgb_to_ansi256},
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

static INDEXED_WATER: LazyLock<[Color; 256]> = LazyLock::new(|| {
    WATER.map(|color| match color {
        Color::Rgb(r, g, b) => Color::Indexed(rgb_to_ansi256(r, g, b)),
        color => color,
    })
});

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

fn safe_ground(cell: &Cell, water: Color, depth: ColorDepth, ui: &UiTheme) -> bool {
    if !symbol_needs_text_contrast(cell.symbol()) {
        return true;
    }
    let ink = crate::tui::color_compat::project_ocean_ink(cell, water, depth, ui);
    let floor = if cell.fg == ui.border {
        1.0
    } else if cell.fg == ui.text_dim || cell.fg == ui.text_hint {
        3.0
    } else {
        4.5
    };
    contrast_ratio(ink, water).is_some_and(|ratio| ratio >= floor)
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
    let colors = if indexed { &*INDEXED_WATER } else { &*WATER };
    let grain = if indexed { 5 } else { 1 };
    const DITHER: [[i16; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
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
                let noise = (DITHER[local_y % 4][local_x % 4] * 2 - 15) * grain / 15;
                let index = (i16::from(light.levels[row + col]) + noise).clamp(0, 255) as usize;
                let water = colors[index];
                if safe_ground(cell, water, depth, ui) {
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
