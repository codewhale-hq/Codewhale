use std::{cell::RefCell, sync::LazyLock, time::Duration};

use codewhale_palette::{UiTheme, symbol_needs_text_contrast};
use codewhale_ratatui::{
    OceanRamp,
    color::{ColorDepth, contrast_ratio, mix_oklab, oklab_ramp, rgb},
    ocean::{OceanPaintFacts, ocean_volumetric_caustic},
    theme::LOGO_TOP,
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier},
};
use unicode_width::UnicodeWidthStr;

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

fn is_ascii_dash_rule(
    buf: &Buffer,
    area: Rect,
    y: u16,
    x: u16,
    facts: &OceanPaintFacts,
    ui: &UiTheme,
) -> bool {
    let is_ws = |col: u16| {
        let sym = buf[(col, y)].symbol();
        !sym.is_empty() && sym.chars().all(char::is_whitespace)
    };
    let is_dash = |col: u16| {
        let cell = &buf[(col, y)];
        cell.bg == facts.ground
            && !cell.modifier.contains(Modifier::REVERSED)
            && !facts
                .protected
                .iter()
                .any(|rect| rect.contains((col, y).into()))
            && cell.symbol() == "-"
    };
    if !is_dash(x) {
        return false;
    }
    let dash_fg = buf[(x, y)].fg;
    let mut left = x;
    while left > area.left() && is_dash(left - 1) && buf[(left - 1, y)].fg == dash_fg {
        left -= 1;
    }
    let mut right = x + 1;
    while right < area.right() && is_dash(right) && buf[(right, y)].fg == dash_fg {
        right += 1;
    }
    if right - left < 4 {
        return false;
    }
    let left_ok = left == area.left() || buf[(left - 1, y)].bg != facts.ground || is_ws(left - 1);
    let right_ok = right == area.right() || buf[(right, y)].bg != facts.ground || is_ws(right);
    if !left_ok || !right_ok {
        return false;
    }
    if dash_fg == ui.border {
        return true;
    }
    let trailing = (right..area.right()).all(|col| buf[(col, y)].bg != facts.ground || is_ws(col));
    if !trailing {
        return false;
    }
    let prev_fg = (area.left()..left)
        .rev()
        .find(|&col| buf[(col, y)].bg == facts.ground && !is_ws(col))
        .map(|col| buf[(col, y)].fg);
    let Some(prev_fg) = prev_fg else {
        return false;
    };
    if prev_fg == dash_fg {
        return false;
    }
    matches!(
        (
            codewhale_ratatui::color::relative_luminance(dash_fg),
            codewhale_ratatui::color::relative_luminance(prev_fg)
        ),
        (Some(dash_lum), Some(prev_lum)) if dash_lum < prev_lum
    )
}

#[derive(Clone, Copy)]
enum RowCellKind {
    Ineligible,
    OpenWater { level: u8, is_space: bool },
    WideTail { level: u8 },
    Text { level: u8, ink: Color, floor: f32 },
}

fn ink_contrast_floor(fg: Color, ui: &UiTheme) -> f32 {
    if fg == ui.text_dim || fg == ui.text_hint {
        3.0
    } else {
        4.5
    }
}

fn scaled_level(level: u8, tier: u8) -> u8 {
    ((u16::from(level) * u16::from(tier) + 127) / 255) as u8
}

fn brightest_readable_tier(readable: impl Fn(u8) -> bool) -> Option<u8> {
    if readable(255) {
        return Some(255);
    }
    if !readable(0) {
        return None;
    }
    let (mut dark, mut bright) = (0, 255);
    while bright - dark > 1 {
        let middle = dark + (bright - dark) / 2;
        if readable(middle) {
            dark = middle;
        } else {
            bright = middle;
        }
    }
    Some(dark)
}

fn brighten_home_labels(
    run: &mut [RowCellKind],
    cells: &mut [ratatui::buffer::Cell],
    depth: ColorDepth,
    ui: &UiTheme,
    water: impl Fn(usize, u8) -> Color,
) {
    if !run.iter().zip(cells.iter()).any(|(kind, cell)| {
        matches!(kind, RowCellKind::Text { .. })
            && (cell.fg == ui.text_body || cell.fg == ui.text_muted)
    }) {
        return;
    }
    let branch = cells.iter().any(|cell| {
        matches!(cell.symbol(), "·" | "/") && [ui.text_muted, ui.text_soft].contains(&cell.fg)
    });
    for source in [
        ui.text_body,
        ui.text_muted,
        ui.text_soft,
        ui.accent_secondary,
    ] {
        if source == ui.accent_secondary && !branch {
            continue;
        }
        let eligible = |cell: &ratatui::buffer::Cell| {
            cell.fg == source && (cell.modifier - Modifier::BOLD).is_empty()
        };
        let mut brightest = None;
        let mut peak = 0.0;
        for (offset, (kind, cell)) in run.iter().zip(cells.iter()).enumerate() {
            let RowCellKind::Text { level, ink, .. } = *kind else {
                continue;
            };
            if !eligible(cell) {
                continue;
            }
            let ground = water(offset, level);
            if contrast_ratio(ink, ground).is_some_and(|ratio| ratio >= 4.5) {
                continue;
            }
            if let Some(luma) = codewhale_ratatui::color::relative_luminance(ground)
                && luma > peak
            {
                brightest = Some(ground);
                peak = luma;
            }
        }
        let Some(ground) = brightest else { continue };
        let white = rgb(0xffffff);
        let tint = if contrast_ratio(white, ground).is_some_and(|ratio| ratio >= 4.5) {
            codewhale_palette::enforce_contrast(source, ground, 4.5)
        } else {
            white
        };
        for (kind, cell) in run.iter_mut().zip(cells.iter_mut()) {
            if let RowCellKind::Text { ink, .. } = kind
                && eligible(cell)
            {
                cell.set_fg(tint);
                *ink = crate::tui::color_compat::project_ocean_ink(cell, cell.bg, depth, ui);
            }
        }
    }
}

fn native_row_shift(column: super::OceanColumn, y: u16) -> [i16; 3] {
    let row = y.saturating_sub(column.viewport.y);
    let height = column.viewport.height;
    let ramp = column.ramp.native();
    let baseline = ramp.color_at_context_oklab(row, height, 0);
    let active = match column.phase {
        super::ShellPhase::Idle | super::ShellPhase::Typing => {
            ramp.color_at_context_oklab(row, height, column.context_percent)
        }
        super::ShellPhase::Working | super::ShellPhase::Verifying if !column.animated => ramp
            .color_at_phase_context_oklab(
                row,
                height,
                Duration::ZERO,
                super::native_phase(column.phase),
                column.context_percent,
            ),
        _ => column.color_at_y(y),
    };
    match (active, baseline) {
        (Color::Rgb(r, g, b), Color::Rgb(r0, g0, b0)) => [
            i16::from(r) - i16::from(r0),
            i16::from(g) - i16::from(g0),
            i16::from(b) - i16::from(b0),
        ],
        _ => [0; 3],
    }
}

pub(super) fn paint(
    column: super::OceanColumn,
    area: Rect,
    buf: &mut Buffer,
    depth: ColorDepth,
    ui: &UiTheme,
    facts: &OceanPaintFacts<'_>,
) {
    let viewport = column.viewport;
    let area = area.intersection(viewport).intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let indexed = depth == ColorDepth::Ansi256;
    let transmission = 255 - u16::from(column.session_depth) * 3 / 4;
    let phase_strength = 255 - i16::from(column.session_depth) / 2;
    let shimmer = column.animated
        && column.presence > 0
        && matches!(
            column.phase,
            super::ShellPhase::Working | super::ShellPhase::Verifying
        )
        && viewport.width >= super::AMBIENT_MIN_WIDTH
        && viewport.height >= super::AMBIENT_MIN_HEIGHT;
    let clock = Duration::from_millis((column.elapsed_ms % 1_000_000) as u64);
    let band = (viewport.height / 2).clamp(4, 14);
    const DITHER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let mut row_cells = if column.session_depth == u8::MAX {
        Vec::new()
    } else {
        Vec::with_capacity(usize::from(area.width))
    };
    LIGHT.with_borrow_mut(|light| {
        light.fit(viewport);
        for y in area.top()..area.bottom() {
            let shift = native_row_shift(column, y)
                .map(|offset| (i32::from(offset) * i32::from(phase_strength) / 255) as i16);
            let index_shift = (shift[0] + 2 * shift[1] + shift[2]) / 2;
            let local_y = usize::from(y - viewport.y);
            let surface_row = local_y * light.height / usize::from(viewport.height);
            let submerged_rows =
                (light.height - 1 - surface_row) * usize::from(column.session_depth) / (255 * 3);
            let row = (surface_row + submerged_rows) * light.width;
            let shade_at = |local_x: usize, value: u8| {
                if indexed {
                    indexed_water(
                        (i16::from(value) + index_shift).clamp(0, 255) as u8,
                        INDEXED_DITHER[local_y % 8][local_x % 8],
                    )
                } else {
                    let noise = (i16::from(DITHER[local_y % 4][local_x % 4]) * 2 - 15) / 15;
                    let water = WATER[(i16::from(value) + noise).clamp(0, 255) as usize];
                    if let Color::Rgb(r, g, b) = water {
                        let adjust = |channel: u8, offset: i16| {
                            (i16::from(channel) + offset).clamp(0, 255) as u8
                        };
                        Color::Rgb(
                            adjust(r, shift[0]),
                            adjust(g, shift[1]),
                            adjust(b, shift[2]),
                        )
                    } else {
                        water
                    }
                }
            };
            if column.session_depth == u8::MAX {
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
                    let mut level = light.levels[row + col];
                    if shimmer && local_y < usize::from(band) {
                        let glint = ocean_volumetric_caustic(
                            clock,
                            x - viewport.x,
                            y - viewport.y,
                            viewport.width,
                            band,
                        );
                        level = level.saturating_add(
                            (glint * f32::from(column.presence) * 0.034).round() as u8,
                        );
                    }
                    level = ((u16::from(level) * transmission + 127) / 255) as u8;
                    cell.set_bg(shade_at(local_x, level));
                }
                continue;
            }

            row_cells.clear();
            let mut wide_tail = 0usize;
            for x in area.left()..area.right() {
                let cell = &buf[(x, y)];
                let sym = cell.symbol();
                let protected = cell.modifier.contains(Modifier::REVERSED)
                    || facts
                        .protected
                        .iter()
                        .any(|rect| rect.contains((x, y).into()));
                if wide_tail > 0
                    && !protected
                    && (cell.bg == facts.ground || cell.bg == Color::Reset)
                    && (sym == " " || sym.is_empty())
                {
                    wide_tail -= 1;
                    let local_x = usize::from(x - viewport.x);
                    let col = local_x * light.width / usize::from(viewport.width);
                    let level =
                        ((u16::from(light.levels[row + col]) * transmission + 127) / 255) as u8;
                    row_cells.push(RowCellKind::WideTail { level });
                    continue;
                }
                if cell.bg != facts.ground || protected {
                    wide_tail = 0;
                    row_cells.push(RowCellKind::Ineligible);
                    continue;
                }
                let local_x = usize::from(x - viewport.x);
                let col = local_x * light.width / usize::from(viewport.width);
                let level = ((u16::from(light.levels[row + col]) * transmission + 127) / 255) as u8;
                if cell.fg != ui.border
                    && symbol_needs_text_contrast(sym)
                    && !is_ascii_dash_rule(buf, area, y, x, facts, ui)
                {
                    wide_tail = sym.width().saturating_sub(1);
                    let ink = crate::tui::color_compat::project_ocean_ink(cell, cell.bg, depth, ui);
                    let floor = ink_contrast_floor(cell.fg, ui);
                    row_cells.push(RowCellKind::Text { level, ink, floor });
                } else {
                    wide_tail = 0;
                    row_cells.push(RowCellKind::OpenWater {
                        level,
                        is_space: !sym.is_empty() && sym.chars().all(char::is_whitespace),
                    });
                }
            }

            let len = row_cells.len();
            let mut idx = 0usize;
            while idx < len {
                match row_cells[idx] {
                    RowCellKind::Ineligible => {
                        idx += 1;
                    }
                    RowCellKind::OpenWater { level, is_space } => {
                        let x = area.left() + idx as u16;
                        let local_x = usize::from(x - viewport.x);
                        let shaded_level = if shimmer && local_y < usize::from(band) && is_space {
                            let col = local_x * light.width / usize::from(viewport.width);
                            let glint = ocean_volumetric_caustic(
                                clock,
                                x - viewport.x,
                                y - viewport.y,
                                viewport.width,
                                band,
                            );
                            let raw = light.levels[row + col].saturating_add(
                                (glint * f32::from(column.presence) * 0.034).round() as u8,
                            );
                            ((u16::from(raw) * transmission + 127) / 255) as u8
                        } else {
                            level
                        };
                        buf[(x, y)].set_bg(shade_at(local_x, shaded_level));
                        idx += 1;
                    }
                    RowCellKind::WideTail { level } => {
                        let x = area.left() + idx as u16;
                        let local_x = usize::from(x - viewport.x);
                        buf[(x, y)].set_bg(shade_at(local_x, level));
                        idx += 1;
                    }
                    RowCellKind::Text { .. } => {
                        let run_start = idx;
                        let mut run_end = idx;
                        let mut scan = idx + 1;
                        let mut pending_spaces = 0usize;
                        while scan < len {
                            match row_cells[scan] {
                                RowCellKind::Text { .. } => {
                                    run_end = scan;
                                    pending_spaces = 0;
                                    scan += 1;
                                }
                                RowCellKind::WideTail { .. } if pending_spaces == 0 => {
                                    run_end = scan;
                                    scan += 1;
                                }
                                RowCellKind::OpenWater { is_space: true, .. }
                                    if pending_spaces < 3 =>
                                {
                                    pending_spaces += 1;
                                    scan += 1;
                                }
                                _ => break,
                            }
                        }
                        let run = &mut row_cells[run_start..=run_end];
                        let local_start = usize::from(area.left() - viewport.x) + run_start;
                        if column.session_depth == 0 {
                            let first = buf.index_of(area.left() + run_start as u16, y);
                            brighten_home_labels(
                                run,
                                &mut buf.content[first..first + run.len()],
                                depth,
                                ui,
                                |offset, level| shade_at(local_start + offset, level),
                            );
                        }
                        let readable = |offset: usize, tier: u8| match run[offset] {
                            RowCellKind::Text { level, ink, floor } => {
                                let ground =
                                    shade_at(local_start + offset, scaled_level(level, tier));
                                contrast_ratio(ink, ground).is_some_and(|ratio| ratio >= floor)
                            }
                            _ => true,
                        };
                        let shared = brightest_readable_tier(|tier| {
                            (0..run.len()).all(|offset| readable(offset, tier))
                        });
                        for (offset, kind) in run.iter().enumerate() {
                            let level = match *kind {
                                RowCellKind::Text { level, .. }
                                | RowCellKind::WideTail { level }
                                | RowCellKind::OpenWater { level, .. } => level,
                                RowCellKind::Ineligible => continue,
                            };
                            if let Some(tier) = shared
                                .or_else(|| brightest_readable_tier(|tier| readable(offset, tier)))
                            {
                                let x = area.left() + (run_start + offset) as u16;
                                buf[(x, y)].set_bg(shade_at(
                                    local_start + offset,
                                    scaled_level(level, tier),
                                ));
                            }
                        }
                        idx = run_end + 1;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{buffer::Cell, style::Style};

    fn idle(area: Rect) -> super::super::OceanColumn {
        let ramp =
            super::super::OceanRamp::for_theme(&codewhale_palette::UNDERWATER_UI_THEME).unwrap();
        super::super::OceanColumn::new(
            ramp,
            area,
            0,
            None,
            super::super::ShellPhase::Idle,
            false,
            0,
            0,
        )
    }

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
    fn directional_painter_keeps_work_attention_failure_context_and_completion() {
        use super::super::ShellPhase::{Approval, Done, Failed, Idle, Working};
        let area = Rect::new(0, 0, 106, 39);
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256] {
            let caps = codewhale_ratatui::Caps {
                depth,
                ascii: false,
                appearance: codewhale_ratatui::detect::Appearance::Unknown,
            };
            let draw = |phase, clock, animate, context, completion| {
                let mut column = idle(area)
                    .with_directional_light(true)
                    .with_paint_caps(Some(caps));
                column.phase = phase;
                column.elapsed_ms = clock;
                column.animated = animate;
                column.presence = if animate { 1000 } else { 0 };
                column.context_percent = context;
                column.completion_elapsed_ms = completion;
                let mut buffer = Buffer::empty(area);
                buffer.set_style(area, Style::default().bg(ui.surface_bg));
                column.paint_matching_native(area, &mut buffer, ui.surface_bg, &ui, &[]);
                buffer
            };
            let home = draw(Idle, 0, false, 0, None);
            let work = draw(Working, 6_000, true, 0, None);
            let still_work = draw(Working, 0, false, 0, None);
            let approval = draw(Approval, 0, false, 0, None);
            let failed = draw(Failed, 0, false, 0, None);
            let at_depth = draw(Idle, 0, false, 90, None);
            let settle = draw(Done, 0, true, 0, Some(320));
            for field in [&work, &still_work, &approval, &failed, &at_depth, &settle] {
                assert_ne!(
                    field, &home,
                    "phase and context cues reach the painted grid at {depth:?}"
                );
            }
            assert_ne!(work, draw(Working, 9_000, true, 0, None));
            assert_ne!(approval, failed);
            assert_eq!(approval, draw(Approval, 9_000, false, 0, None));
            assert_eq!(failed, draw(Failed, 9_000, false, 0, None));
            assert_eq!(
                draw(Working, 0, false, 0, None),
                draw(Working, 9_000, false, 0, None)
            );
            assert_eq!(draw(Done, 0, false, 0, None), home);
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
            paint(idle(area), area, &mut text, depth, &ui, &facts);
            for x in 0..area.width {
                let cell = &text[(x, 1)];
                assert_eq!(project(cell), intended, "ink changed at x={x} on {depth:?}");
                assert!(contrast_ratio(intended, cell.bg).unwrap() >= 4.5);
            }
        }
    }

    #[test]
    fn settled_conversation_water_stays_continuous_under_prose_and_tool_output() {
        let area = Rect::new(2, 3, 120, 35);
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        let facts = OceanPaintFacts::new(ui.surface_bg);
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256] {
            let mut column = idle(area).with_session_depth(1.0);
            column.animated = true;
            column.presence = 1000;
            column.phase = super::super::ShellPhase::Working;
            column.elapsed_ms = 7_000;
            let mut open = Buffer::empty(area);
            open.set_style(area, Style::new().bg(ui.surface_bg));
            let mut text = open.clone();
            let inks = [ui.text_body, ui.text_muted, ui.text_hint, ui.warning];
            for y in area.top()..area.bottom() {
                for x in area.left()..area.right() {
                    text[(x, y)]
                        .set_char('x')
                        .set_fg(inks[usize::from(x) % inks.len()]);
                }
            }
            paint(column, area, &mut text, depth, &ui, &facts);
            paint(column, area, &mut open, depth, &ui, &facts);
            for (letter, water) in text.content.iter().zip(&open.content) {
                assert_eq!(letter.bg, water.bg);
                let ink =
                    crate::tui::color_compat::project_ocean_ink(letter, letter.bg, depth, &ui);
                let ratio = contrast_ratio(ink, letter.bg).unwrap();
                assert!(
                    ratio >= 4.5,
                    "{depth:?}: {ink:?} on {:?} is {ratio}",
                    letter.bg
                );
            }
            assert!(
                open.content
                    .iter()
                    .any(|cell| cell.bg != open.content[0].bg)
            );
            let mut surf = Buffer::empty(area);
            surf.set_style(area, Style::new().bg(ui.surface_bg));
            paint(idle(area), area, &mut surf, depth, &ui, &facts);
            let peak = |buf: &Buffer| {
                buf.content
                    .iter()
                    .filter_map(|cell| codewhale_ratatui::color::relative_luminance(cell.bg))
                    .fold(0.0_f32, f32::max)
            };
            assert!(peak(&open) < peak(&surf));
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
            paint(idle(area), area, &mut blank, depth, &ui, &facts);
            let water = blank[at].bg;
            assert_ne!(water, ui.surface_bg);
            logo[at].set_char('⠿').set_fg(water);
            paint(idle(area), area, &mut logo, depth, &ui, &facts);
            assert_eq!(logo[at].bg, water);
            assert_eq!(logo[at].symbol(), "⠿");
        }
    }

    #[test]
    fn home_header_runs_share_one_water_tier_across_muted_and_bright_spans() {
        let area = Rect::new(0, 0, 130, 36);
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        let facts = OceanPaintFacts::new(ui.surface_bg);
        let whale_start = 36u16;
        let whale_len = 18u16;
        let text_start = whale_start + whale_len + 2;
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256] {
            let mut open = Buffer::empty(area);
            open.set_style(area, Style::new().bg(ui.surface_bg));
            let mut home = open.clone();

            for y in [11u16, 12u16] {
                for dx in 0..whale_len {
                    home[(whale_start + dx, y)]
                        .set_char('⠿')
                        .set_fg(ui.accent_secondary);
                }
            }
            home.set_string(
                text_start,
                11,
                "codewhale",
                Style::new().fg(ui.text_body).bold(),
            );
            home.set_string(
                text_start + 9,
                11,
                "  v0.10.6 (a09cc877ef35)",
                Style::new().fg(ui.text_muted),
            );
            home.set_string(text_start, 12, "codewhale", Style::new().fg(ui.text_body));
            home.set_string(text_start + 9, 12, " · ", Style::new().fg(ui.text_muted));
            home.set_string(
                text_start + 12,
                12,
                "main",
                Style::new().fg(ui.accent_secondary),
            );

            let line1_end = text_start + 33;
            let line2_end = text_start + 16;
            paint(idle(area), area, &mut open, depth, &ui, &facts);
            paint(idle(area), area, &mut home, depth, &ui, &facts);

            for (y, end) in [(11u16, line1_end), (12u16, line2_end)] {
                for x in whale_start..text_start {
                    assert_eq!(home[(x, y)].bg, open[(x, y)].bg);
                }
                for x in end..area.width {
                    assert_eq!(home[(x, y)].bg, open[(x, y)].bg);
                }
                for x in text_start..end {
                    assert_eq!(
                        home[(x, y)].bg,
                        open[(x, y)].bg,
                        "row {y} x={x} broke the open water on {depth:?}"
                    );
                    let cell = &home[(x, y)];
                    if symbol_needs_text_contrast(cell.symbol()) {
                        let ink =
                            crate::tui::color_compat::project_ocean_ink(cell, cell.bg, depth, &ui);
                        assert!(contrast_ratio(ink, cell.bg).unwrap() >= 4.5);
                    }
                }
            }
            if depth == ColorDepth::TrueColor {
                let version = home[(text_start + 11, 11)].fg;
                assert_ne!(version, ui.text_muted);
                for x in text_start + 11..line1_end {
                    if home[(x, 11)].symbol() != " " {
                        assert_eq!(home[(x, 11)].fg, version);
                    }
                }
                assert_eq!(home[(text_start, 11)].fg, ui.text_body);
            }
        }
    }

    #[test]
    fn wide_char_tail_and_separate_runs_keep_boundaries_clean() {
        let area = Rect::new(0, 0, 130, 36);
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        let facts = OceanPaintFacts::new(ui.surface_bg);
        let y = 11u16;
        let mut open = Buffer::empty(area);
        open.set_style(area, Style::new().bg(ui.surface_bg));
        let mut buf = open.clone();
        buf.set_string(
            40,
            y,
            "~/work/Acme ----\u{00a0}auto",
            Style::new().fg(ui.text_body),
        );
        buf.set_string(62, y, " / ", Style::new().fg(ui.text_muted));
        buf.set_string(65, y, "目录", Style::new().fg(ui.accent_secondary));
        let protected = Rect::new(82, y, 2, 1);
        buf.set_string(80, y, "ab", Style::new().fg(ui.text_body));
        buf.set_string(82, y, "cd", Style::new().fg(ui.text_muted));
        buf.set_string(84, y, "ef", Style::new().fg(ui.text_muted));
        let faded_border = codewhale_tui_kit::mark::lerp_color(ui.border, ui.surface_bg, 0.25);
        buf.set_string(86, y, "  ----", Style::new().fg(faded_border));
        let facts_with_protected = OceanPaintFacts {
            protected: &[protected],
            ..facts
        };

        paint(
            idle(area),
            area,
            &mut open,
            ColorDepth::TrueColor,
            &ui,
            &facts,
        );
        paint(
            idle(area),
            area,
            &mut buf,
            ColorDepth::TrueColor,
            &ui,
            &facts_with_protected,
        );

        for x in 40..69 {
            assert_eq!(
                buf[(x, y)].bg,
                open[(x, y)].bg,
                "x={x} should preserve water across literal dashes and nbsp"
            );
        }
        assert_eq!(buf[(82, y)].bg, ui.surface_bg);
        assert_eq!(buf[(83, y)].bg, ui.surface_bg);
        assert_eq!(buf[(84, y)].bg, open[(84, y)].bg);
        for x in 86..92 {
            assert_eq!(
                buf[(x, y)].bg,
                open[(x, y)].bg,
                "faded ASCII rule x={x} should stay open water"
            );
        }

        let narrow = Rect::new(0, 0, 40, 24);
        let mut narrow_buf = Buffer::empty(narrow);
        narrow_buf.set_style(narrow, Style::new().bg(ui.surface_bg));
        narrow_buf.set_string(1, 2, "codewhale", Style::new().fg(ui.text_body).bold());
        narrow_buf.set_string(
            10,
            2,
            "  v0.10.6 (a09cc877ef35)",
            Style::new().fg(ui.text_muted),
        );
        paint(
            idle(narrow),
            narrow,
            &mut narrow_buf,
            ColorDepth::TrueColor,
            &ui,
            &facts,
        );
        for x in 1..34 {
            assert_ne!(
                narrow_buf[(x, 2)].bg,
                ui.surface_bg,
                "narrow bright shaft x={x} should stay on ocean water rather than surface_bg"
            );
            let cell = &narrow_buf[(x, 2)];
            if symbol_needs_text_contrast(cell.symbol()) {
                let ink = crate::tui::color_compat::project_ocean_ink(
                    cell,
                    cell.bg,
                    ColorDepth::TrueColor,
                    &ui,
                );
                assert!(contrast_ratio(ink, cell.bg).unwrap() >= 4.5);
            }
        }
    }
    #[test]
    fn letters_keep_readable_water_and_never_a_flat_box() {
        let area = Rect::new(0, 0, 130, 36);
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        let facts = OceanPaintFacts::new(ui.surface_bg);
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256] {
            let mut open = Buffer::empty(area);
            open.set_style(area, Style::new().bg(ui.surface_bg));
            let blank = open.clone();
            paint(idle(area), area, &mut open, depth, &ui, &facts);
            for ink in [ui.text_body, ui.text_soft, ui.text_muted] {
                let mut text = blank.clone();
                for cell in &mut text.content {
                    cell.set_char('x').set_fg(ink);
                }
                paint(idle(area), area, &mut text, depth, &ui, &facts);
                for (letters, water_row) in text.content.chunks(130).zip(open.content.chunks(130)) {
                    let all_readable = letters.iter().zip(water_row).all(|(letter, water)| {
                        let projected = crate::tui::color_compat::project_ocean_ink(
                            letter,
                            ui.surface_bg,
                            depth,
                            &ui,
                        );
                        contrast_ratio(projected, water.bg).unwrap() >= 4.5
                    });
                    for (letter, water) in letters.iter().zip(water_row) {
                        assert_ne!(letter.bg, ui.surface_bg, "{ink:?} on {depth:?}");
                        let mut original = letter.clone();
                        original.set_bg(ui.surface_bg);
                        let measured = crate::tui::color_compat::project_ocean_ink(
                            &original,
                            ui.surface_bg,
                            depth,
                            &ui,
                        );
                        assert!(
                            contrast_ratio(measured, letter.bg).unwrap() >= 4.5,
                            "{ink:?} on {:?} at {depth:?}",
                            letter.bg
                        );
                        if all_readable {
                            assert_eq!(letter.bg, water.bg, "{ink:?} at {depth:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn home_keeps_status_colors_and_leaves_wide_gaps_open() {
        let area = Rect::new(2, 3, 130, 36);
        let ui = codewhale_palette::UNDERWATER_UI_THEME;
        let facts = OceanPaintFacts::new(ui.surface_bg);
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256] {
            let mut open = Buffer::empty(area);
            open.set_style(area, Style::new().bg(ui.surface_bg));
            let mut home = open.clone();
            home.set_string(64, 5, "file", Style::new().fg(ui.text_body));
            home.set_string(72, 5, "warn", Style::new().fg(ui.warning));
            home.set_string(78, 5, "edit", Style::new().fg(ui.text_muted).underlined());
            home.set_string(84, 5, "main", Style::new().fg(ui.accent_secondary));
            paint(idle(area), area, &mut open, depth, &ui, &facts);
            paint(idle(area), area, &mut home, depth, &ui, &facts);
            for x in 68..72 {
                assert_eq!(home[(x, 5)].bg, open[(x, 5)].bg);
            }
            assert_eq!(home[(72, 5)].fg, ui.warning);
            assert_eq!(home[(78, 5)].fg, ui.text_muted);
            assert_eq!(home[(84, 5)].fg, ui.accent_secondary);
        }
    }
}
