//! Color depth, quantization and contrast.
//!
//! Extracted from the Codewhale engine's `crates/palette` (`adapt.rs` and
//! `contrast.rs` at `Hmbown/CodeWhale` `58b1dd3dd`; depth detection last
//! changed in `c6416b203`, "Honor NO_COLOR with colorless terminal output").
//! The engine's legacy-constant remapping is not carried over: components
//! here name roles, and [`crate::theme::Theme`] resolves a role for the
//! terminal's depth when it paints.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::theme::{Role, Theme};

/// How many colors the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorDepth {
    /// `NO_COLOR` is set: the terminal owns foreground and background. Bold,
    /// dim, underline and every glyph still render.
    Monochrome,
    /// 16 named colors, remapped by the user's terminal profile.
    Ansi16,
    /// The fixed xterm 256-color cube and gray ramp.
    Ansi256,
    /// 24-bit color.
    TrueColor,
}

impl ColorDepth {
    /// Detect the active terminal's depth from the environment.
    #[must_use]
    pub fn detect() -> Self {
        Self::detect_with(|key| std::env::var_os(key))
    }

    /// Decide depth from an injected environment reader, so every branch is
    /// testable without touching the process environment.
    ///
    /// Order: `NO_COLOR` (present and non-empty, per no-color.org) wins, then
    /// `COLORTERM`, Windows Terminal, known truecolor `TERM_PROGRAM`s, and
    /// finally `TERM`. An unknown `TERM` gets 256 colors, not 24-bit: older
    /// remote terminals render truecolor backgrounds as bright blocks.
    #[must_use]
    pub fn detect_with(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Self {
        if let Some(no_color) = get("NO_COLOR")
            && !no_color.is_empty()
        {
            return Self::Monochrome;
        }
        if let Some(ct) = get("COLORTERM") {
            let ct = ct.to_string_lossy().to_ascii_lowercase();
            if ct.contains("truecolor") || ct.contains("24bit") {
                return Self::TrueColor;
            }
        }
        if get("WT_SESSION").is_some() {
            return Self::TrueColor;
        }
        if let Some(term_program) = get("TERM_PROGRAM") {
            let term_program = term_program.to_string_lossy().to_ascii_lowercase();
            if ["iterm", "wezterm", "vscode", "warp"]
                .iter()
                .any(|name| term_program.contains(name))
            {
                return Self::TrueColor;
            }
        }
        let term = get("TERM")
            .map(|t| t.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if term.contains("truecolor") || term.contains("24bit") {
            Self::TrueColor
        } else if term.contains("256") {
            Self::Ansi256
        } else if term.is_empty() || term == "dumb" {
            Self::Ansi16
        } else {
            Self::Ansi256
        }
    }
}

/// A 24-bit color from a `0xRRGGBB` token value.
#[must_use]
pub const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// `ink` lifted out of `water` by `amount`, when both are RGB. `None` means
/// the pair has no meaningful blend and the caller keeps its role colour.
#[must_use]
pub fn glow_over(ink: Color, water: Color, amount: f32) -> Option<Color> {
    matches!((ink, water), (Color::Rgb(..), Color::Rgb(..))).then(|| blend(ink, water, amount))
}

/// Mix two RGB colors at `alpha` (0.0 = `bg`, 1.0 = `fg`). A non-RGB input
/// returns `fg`: a named color has no meaningful blend.
#[must_use]
pub fn blend(fg: Color, bg: Color, alpha: f32) -> Color {
    let alpha = alpha.clamp(0.0, 1.0);
    match (fg, bg) {
        (Color::Rgb(fr, fg_, fb), Color::Rgb(br, bg_, bb)) => {
            let mix = |a: u8, b: u8| -> u8 {
                let a = f32::from(a);
                let b = f32::from(b);
                (b + (a - b) * alpha).round().clamp(0.0, 255.0) as u8
            };
            Color::Rgb(mix(fr, br), mix(fg_, bg_), mix(fb, bb))
        }
        _ => fg,
    }
}

/// Map an RGB triple to the nearest xterm 256-color index. Uses only the
/// stable 6x6x6 cube and gray ramp (16..=255), never the user-remapped 0..=15.
#[must_use]
pub fn rgb_to_ansi256(r: u8, g: u8, b: u8) -> u8 {
    const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

    fn nearest_cube_level(channel: u8) -> usize {
        CUBE_LEVELS
            .iter()
            .enumerate()
            .min_by_key(|(_, level)| channel.abs_diff(**level))
            .map_or(0, |(idx, _)| idx)
    }

    fn dist_sq(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
        let dr = i32::from(a.0) - i32::from(b.0);
        let dg = i32::from(a.1) - i32::from(b.1);
        let db = i32::from(a.2) - i32::from(b.2);
        (dr * dr + dg * dg + db * db) as u32
    }

    let ri = nearest_cube_level(r);
    let gi = nearest_cube_level(g);
    let bi = nearest_cube_level(b);
    let cube_rgb = (CUBE_LEVELS[ri], CUBE_LEVELS[gi], CUBE_LEVELS[bi]);
    let cube_index = 16 + (36 * ri) as u8 + (6 * gi) as u8 + bi as u8;

    let avg = ((u16::from(r) + u16::from(g) + u16::from(b)) / 3) as u8;
    let gray_i = if avg <= 8 {
        0
    } else if avg >= 238 {
        23
    } else {
        ((u16::from(avg) - 8 + 5) / 10).min(23) as u8
    };
    let gray = 8 + 10 * gray_i;
    let gray_index = 232 + gray_i;

    if dist_sq((r, g, b), (gray, gray, gray)) < dist_sq((r, g, b), cube_rgb) {
        gray_index
    } else {
        cube_index
    }
}

/// The same for a ground: something to put words on, never something to look
/// at. The 256 colors have no quiet navy, and the nearest one is a bold blue. A
/// grey that is as light says what a ground is for, so where the nearest color
/// is much stronger or lighter than what was asked for, it is that grey.
#[must_use]
pub fn ground_to_ansi256(r: u8, g: u8, b: u8) -> u8 {
    let near = rgb_to_ansi256(r, g, b);
    let asked = Color::Rgb(r, g, b);
    let Some((nr, ng, nb)) = indexed_rgb(near) else {
        return near;
    };
    let strength = |r, g, b| {
        let (_, a, b) = rgb_to_oklab(r, g, b);
        a.hypot(b)
    };
    let (Some(is), Some(was)) = (
        relative_luminance(Color::Rgb(nr, ng, nb)),
        relative_luminance(asked),
    ) else {
        return near;
    };
    let bold = strength(nr, ng, nb) > 1.4 * strength(r, g, b).max(0.02) || is > 1.6 * was + 0.01;
    if !bold {
        return near;
    }
    (232..=255)
        .min_by(|a, b| {
            let off = |index| {
                indexed_rgb(index)
                    .and_then(|(r, g, b)| relative_luminance(Color::Rgb(r, g, b)))
                    .map_or(f32::MAX, |light| (light.sqrt() - was.sqrt()).abs())
            };
            off(*a).total_cmp(&off(*b))
        })
        .unwrap_or(near)
}

/// The RGB an xterm 256-color index renders as. Only 16..=255 are fixed by
/// the specification; 0..=15 belong to the user's profile.
#[must_use]
pub fn indexed_rgb(index: u8) -> Option<(u8, u8, u8)> {
    const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        0..=15 => None,
        16..=231 => {
            let i = index - 16;
            Some((
                CUBE_LEVELS[usize::from(i / 36)],
                CUBE_LEVELS[usize::from((i / 6) % 6)],
                CUBE_LEVELS[usize::from(i % 6)],
            ))
        }
        232..=255 => {
            let v = 8 + 10 * (index - 232);
            Some((v, v, v))
        }
    }
}

#[must_use]
pub(crate) const fn is_truecolor(color: Color) -> bool {
    matches!(color, Color::Rgb(..))
}

/// The RGB a color is *known* to render as, or `None` when the terminal owns
/// the decision (`Reset`, named colors, indices 0..=15).
#[must_use]
pub fn resolvable_rgb(color: Color) -> Option<(u8, u8, u8)> {
    match color {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        Color::Indexed(index) => indexed_rgb(index),
        _ => None,
    }
}

/// WCAG 2.x relative luminance in `0.0..=1.0`, or `None` for a color whose
/// RGB the terminal decides.
#[must_use]
pub fn relative_luminance(color: Color) -> Option<f32> {
    let (r, g, b) = resolvable_rgb(color)?;
    fn channel(value: u8) -> f32 {
        let c = f32::from(value) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    Some(0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b))
}

/// WCAG contrast ratio in `1.0..=21.0`, or `None` if either side is
/// terminal-defined.
#[must_use]
pub fn contrast_ratio(fg: Color, bg: Color) -> Option<f32> {
    let a = relative_luminance(fg)?;
    let b = relative_luminance(bg)?;
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    Some((hi + 0.05) / (lo + 0.05))
}

pub(crate) fn prepared_ink(
    pigment: [u8; 3],
    alpha: f32,
    background: Color,
    theme: &Theme,
) -> Style {
    if !theme.paints_grounds() {
        return theme.fg(Role::Accent);
    }
    let ground = resolvable_rgb(background)
        .map(|(r, g, b)| Color::Rgb(r, g, b))
        .unwrap_or_else(|| theme.token(Role::Background));
    let base = blend(
        Color::Rgb(pigment[0], pigment[1], pigment[2]),
        ground,
        alpha,
    );
    let quantize = |color| match (theme.depth(), color) {
        (ColorDepth::Ansi256, Color::Rgb(r, g, b)) => Color::Indexed(rgb_to_ansi256(r, g, b)),
        (_, color) => color,
    };
    let mut result = quantize(base);
    for step in 1..=8 {
        if contrast_ratio(result, ground).is_none_or(|ratio| ratio >= 3.0) {
            break;
        }
        result = quantize(blend(theme.token(Role::Accent), base, step as f32 / 8.0));
    }
    Style::default().fg(result)
}

/// `hex` moved `amount` of the way toward `toward`, then rescaled so its
/// WCAG relative luminance stays `hex`'s. Contrast depends only on
/// luminance, so every contrast pair audited for `hex` holds for the result
/// (within rounding, which the audits check). Colors are `0xRRGGBB`.
#[must_use]
pub fn tint_keeping_luminance(hex: u32, toward: u32, amount: f64) -> u32 {
    fn split(v: u32) -> [f64; 3] {
        [(v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff].map(|c| f64::from(c) / 255.0)
    }
    fn lin(c: f64) -> f64 {
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    fn unlin(v: f64) -> u32 {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round().clamp(0.0, 255.0) as u32
    }
    let lum = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let amount = amount.clamp(0.0, 1.0);
    let from = split(hex);
    let to = split(toward);
    let mixed: [f64; 3] = std::array::from_fn(|i| {
        let a = (from[i] * 255.0).round();
        let b = (to[i] * 255.0).round();
        lin((a + (b - a) * amount).round() / 255.0)
    });
    let want = lum(from.map(lin));
    let have = lum(mixed);
    let k = if have > 0.0 { want / have } else { 1.0 };
    let [r, g, b] = mixed.map(|c| unlin(c * k));
    (r << 16) | (g << 8) | b
}

pub(crate) fn srgb_to_linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn linear_to_srgb(value: f32) -> u8 {
    let v = value.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

pub(crate) fn rgb_to_oklab(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let r = srgb_to_linear(r);
    let g = srgb_to_linear(g);
    let b = srgb_to_linear(b);
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_993 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    (
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

pub(crate) fn oklab_to_rgb(l_in: f32, a_in: f32, b_in: f32) -> (u8, u8, u8) {
    let l_ = l_in + 0.396_337_78 * a_in + 0.215_803_76 * b_in;
    let m_ = l_in - 0.105_561_346 * a_in - 0.063_854_17 * b_in;
    let s_ = l_in - 0.089_484_18 * a_in - 1.291_485_5 * b_in;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s;
    let b = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;
    (linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b))
}

/// Perceptually uniform OKLab interpolation between `from` (`t = 0.0`) and
/// `to` (`t = 1.0`).
///
/// Endpoints return the exact input color without rounding drift. When either
/// side is non-RGB, falls back to the nearer input.
#[must_use]
pub fn mix_oklab(from: Color, to: Color, t: f32) -> Color {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }
    match (from, to) {
        (Color::Rgb(r0, g0, b0), Color::Rgb(r1, g1, b1)) => {
            let (l0, a0, b0_) = rgb_to_oklab(r0, g0, b0);
            let (l1, a1, b1_) = rgb_to_oklab(r1, g1, b1);
            let (r, g, b) = oklab_to_rgb(
                l0 + (l1 - l0) * t,
                a0 + (a1 - a0) * t,
                b0_ + (b1_ - b0_) * t,
            );
            Color::Rgb(r, g, b)
        }
        _ if t >= 0.5 => to,
        _ => from,
    }
}

/// Sample a multi-stop perceptual OKLab color ramp at `t` in `0.0..=1.0`.
///
/// Returns [`Color::Reset`] for an empty slice and `stops[0]` for a single
/// stop.
#[must_use]
pub fn oklab_ramp(stops: &[Color], t: f32) -> Color {
    match stops {
        [] => Color::Reset,
        [only] => *only,
        _ => {
            let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
            if t <= 0.0 {
                return stops[0];
            }
            if t >= 1.0 {
                return stops[stops.len() - 1];
            }
            let scaled = t * (stops.len() - 1) as f32;
            let idx = (scaled.floor() as usize).min(stops.len() - 2);
            let local = scaled - idx as f32;
            mix_oklab(stops[idx], stops[idx + 1], local)
        }
    }
}

/// Optical specular highlight lift in OKLab.
///
/// Moves `base` toward `light` while giving perceptual lightness a crisp
/// specular boost so edges and active frontiers stay luminous instead of
/// washing out. Non-RGB inputs return `base`.
#[must_use]
pub fn specular_lift(base: Color, light: Color, amount: f32) -> Color {
    let amount = if amount.is_nan() {
        0.0
    } else {
        amount.clamp(0.0, 1.0)
    };
    if amount <= 0.0 {
        return base;
    }
    match (base, light) {
        (Color::Rgb(r0, g0, b0), Color::Rgb(r1, g1, b1)) => {
            let (l0, a0, b0_) = rgb_to_oklab(r0, g0, b0);
            let (l1, a1, b1_) = rgb_to_oklab(r1, g1, b1);
            let target_l = l1.max((l0 + 0.14).min(0.98));
            let l = (l0 + (target_l - l0) * amount).clamp(0.0, 1.0);
            let chroma_t = (amount * 0.85).clamp(0.0, 1.0);
            let a = a0 + (a1 - a0) * chroma_t;
            let b = b0_ + (b1_ - b0_) * chroma_t;
            let (r, g, b) = oklab_to_rgb(l, a, b);
            Color::Rgb(r, g, b)
        }
        _ => base,
    }
}

/// Optical depth shadow in OKLab.
///
/// Reduces perceptual lightness by `amount` (`0.0..=1.0`) while preserving
/// hue angle and gently compressing chroma near deep shadow so cast shadows
/// remain jewel-toned rather than muddy gray. Non-RGB inputs return `base`.
#[must_use]
pub fn depth_shade(base: Color, amount: f32) -> Color {
    let amount = if amount.is_nan() {
        0.0
    } else {
        amount.clamp(0.0, 1.0)
    };
    if amount <= 0.0 {
        return base;
    }
    match base {
        Color::Rgb(r0, g0, b0) => {
            let (l0, a0, b0_) = rgb_to_oklab(r0, g0, b0);
            let l = (l0 * (1.0 - amount * 0.62)).clamp(0.0, 1.0);
            let chroma_keep = 1.0 - amount * 0.25;
            let (r, g, b) = oklab_to_rgb(l, a0 * chroma_keep, b0_ * chroma_keep);
            Color::Rgb(r, g, b)
        }
        _ => base,
    }
}

/// Darken a truecolor underlying cell ground for translucent drop-shadow
/// compositing; returns `None` when `under` is not RGB so terminal-owned
/// grounds remain untouched.
#[must_use]
pub fn shadow_blend(under: Color, strength: f32) -> Option<Color> {
    is_truecolor(under).then(|| depth_shade(under, strength))
}

/// Contrast-guarded OKLab blend from `from` toward `to` against `ground`.
///
/// Keeps the WCAG contrast ratio against `ground` at or above
/// `min(original_contrast, floor)` by easing `amount` down if needed.
#[must_use]
pub fn contrast_safe_oklab_mix(
    from: Color,
    to: Color,
    ground: Color,
    amount: f32,
    floor: f32,
) -> Color {
    let amount = if amount.is_nan() {
        0.0
    } else {
        amount.clamp(0.0, 1.0)
    };
    if amount <= 0.0 || !is_truecolor(from) || !is_truecolor(to) {
        return from;
    }
    let Some(before) = contrast_ratio(from, ground) else {
        return from;
    };
    let required = before.min(floor);
    let mut step_amount = amount;
    for _ in 0..10 {
        let candidate = mix_oklab(from, to, step_amount);
        if contrast_ratio(candidate, ground).is_some_and(|after| after + 1e-4 >= required) {
            return candidate;
        }
        step_amount *= 0.6;
    }
    from
}

/// `hex` moved `amount` of the way toward `toward` in perceptual OKLab, then
/// rescaled so its WCAG relative luminance stays `hex`'s.
#[must_use]
pub fn tint_keeping_luminance_oklab(hex: u32, toward: u32, amount: f64) -> u32 {
    let amount = amount.clamp(0.0, 1.0);
    let Color::Rgb(mr, mg, mb) = mix_oklab(rgb(hex), rgb(toward), amount as f32) else {
        return hex;
    };
    let mixed_hex = (u32::from(mr) << 16) | (u32::from(mg) << 8) | u32::from(mb);
    tint_keeping_luminance(hex, mixed_hex, 1.0)
}

/// Compute a contrast-guarded OKLab tonal chip `(chip_bg, chip_fg)` for
/// micro-beveled truecolor pills, returning `None` for non-RGB inputs.
#[must_use]
pub fn bevel_chip_colors(
    accent: Color,
    surface: Color,
    fg_fallback: Color,
    light_appearance: bool,
) -> Option<(Color, Color)> {
    if !is_truecolor(accent) || !is_truecolor(surface) {
        return None;
    }
    let bg_mix = if light_appearance { 0.14 } else { 0.22 };
    let chip_bg = mix_oklab(surface, accent, bg_mix);
    let mut chip_fg = if light_appearance {
        depth_shade(accent, 0.22)
    } else {
        specular_lift(accent, fg_fallback, 0.28)
    };
    if contrast_ratio(chip_fg, chip_bg).is_none_or(|ratio| ratio < 4.5) {
        chip_fg = contrast_safe_oklab_mix(fg_fallback, accent, chip_bg, 0.35, 4.5);
    }
    if contrast_ratio(chip_fg, chip_bg).is_none_or(|ratio| ratio < 4.5) {
        chip_fg = fg_fallback;
    }
    Some((chip_bg, chip_fg))
}

fn is_box_border_symbol(symbol: &str) -> bool {
    matches!(
        symbol,
        "╭" | "╮" | "╰" | "╯" | "─" | "│" | "┌" | "┐" | "└" | "┘" | "+" | "-" | "|"
    )
}

/// Apply an overhead specular rim gradient to an already-painted box border.
///
/// Modulates only box-drawing border cells along the perimeter of `area`,
/// leaving titles, metadata spans and interior content untouched. Cleanly
/// no-ops when `border` or `highlight` is not truecolor RGB.
pub fn paint_sculpted_border_colors(
    area: Rect,
    buf: &mut Buffer,
    border: Color,
    highlight: Color,
    bg: Color,
    _ascii: bool,
) {
    let clipped = area.intersection(buf.area);
    if clipped.width < 3 || clipped.height < 3 || !is_truecolor(border) || !is_truecolor(highlight)
    {
        return;
    }
    let light_ground = relative_luminance(bg).is_some_and(|lum| lum >= 0.5);
    let max_x = area.width.saturating_sub(1).max(1);
    let max_y = area.height.saturating_sub(1).max(1);

    let top_y = area.y;
    if top_y >= clipped.top() && top_y < clipped.bottom() {
        for x in clipped.left()..clipped.right() {
            let cell = &mut buf[(x, top_y)];
            if cell.modifier.contains(Modifier::REVERSED) || !is_box_border_symbol(cell.symbol()) {
                continue;
            }
            let u = f32::from(x.saturating_sub(area.x)) / f32::from(max_x);
            let dist = ((u - 0.38).abs() / 0.62).clamp(0.0, 1.0);
            let wave = 0.5 * (1.0 + (std::f32::consts::PI * dist).cos());
            let lift = 0.22 + 0.44 * wave * wave;
            let rim = if light_ground {
                mix_oklab(border, highlight, lift * 0.72)
            } else {
                specular_lift(border, highlight, lift)
            };
            cell.set_fg(rim);
        }
    }

    for y in clipped.top().max(area.y.saturating_add(1))
        ..clipped.bottom().min(area.bottom().saturating_sub(1))
    {
        let v = f32::from(y.saturating_sub(area.y)) / f32::from(max_y);
        let side_color = if v < 0.48 {
            let t = 1.0 - v / 0.48;
            let lift = t * t * 0.28;
            if light_ground {
                mix_oklab(border, highlight, lift * 0.65)
            } else {
                specular_lift(border, highlight, lift)
            }
        } else if v > 0.72 {
            let shade = ((v - 0.72) / 0.28) * 0.14;
            if light_ground {
                depth_shade(border, shade * 0.65)
            } else {
                depth_shade(border, shade)
            }
        } else {
            border
        };
        for x in [area.x, area.right().saturating_sub(1)] {
            if x >= clipped.left() && x < clipped.right() {
                let cell = &mut buf[(x, y)];
                if !cell.modifier.contains(Modifier::REVERSED)
                    && is_box_border_symbol(cell.symbol())
                {
                    cell.set_fg(side_color);
                }
            }
        }
    }

    let bottom_y = area.bottom().saturating_sub(1);
    if bottom_y > top_y && bottom_y >= clipped.top() && bottom_y < clipped.bottom() {
        let bottom_color = depth_shade(border, if light_ground { 0.08 } else { 0.16 });
        for x in clipped.left()..clipped.right() {
            let cell = &mut buf[(x, bottom_y)];
            if !cell.modifier.contains(Modifier::REVERSED) && is_box_border_symbol(cell.symbol()) {
                cell.set_fg(bottom_color);
            }
        }
    }
}

/// Cast a soft, translucent, buffer-blended drop shadow around `popup_area`
/// within `bounds`.
///
/// Reads each underlying cell's actual RGB background from `buf` and shades it
/// in OKLab, using half-block glyphs (`▄`/`▀`) on blank cells for half-cell
/// vertical offset and feathering into a two-column outer penumbra. Cleanly
/// no-ops on non-truecolor profiles, narrow bounds, reversed cells, or
/// terminal-owned (`Reset` / named) backgrounds.
pub fn paint_translucent_shadow(
    popup_area: Rect,
    bounds: Rect,
    buf: &mut Buffer,
    depth: ColorDepth,
    ascii: bool,
) {
    if depth != ColorDepth::TrueColor {
        return;
    }
    let bounds = bounds.intersection(buf.area);
    if bounds.width < 20 || bounds.height < 8 || popup_area.width < 4 || popup_area.height < 3 {
        return;
    }

    let darken_cell = |buf: &mut Buffer, x: u16, y: u16, bg_strength: f32, fg_strength: f32| {
        if !bounds.contains((x, y).into()) {
            return;
        }
        let cell = &mut buf[(x, y)];
        if cell.modifier.contains(Modifier::REVERSED) {
            return;
        }
        let Some(shaded_bg) = shadow_blend(cell.bg, bg_strength) else {
            return;
        };
        cell.set_bg(shaded_bg);
        if is_truecolor(cell.fg) {
            cell.set_fg(depth_shade(cell.fg, fg_strength));
        }
    };

    let bottom_y = popup_area.bottom();
    let words_below = bottom_y < bounds.bottom()
        && (bounds.left()..bounds.right()).any(|x| {
            buf[(x, bottom_y)]
                .symbol()
                .chars()
                .any(char::is_alphanumeric)
        });

    let half_block_shadow = |buf: &mut Buffer, x: u16, y: u16, glyph: &str, strength: f32| {
        if !bounds.contains((x, y).into()) {
            return;
        }
        let cell = &mut buf[(x, y)];
        if cell.modifier.contains(Modifier::REVERSED) {
            return;
        }
        let Some(shaded) = shadow_blend(cell.bg, strength) else {
            return;
        };
        let is_blank = cell.symbol() == " " || cell.symbol().is_empty();
        if !ascii && is_blank && !(words_below && y == bottom_y) {
            cell.set_symbol(glyph).set_fg(shaded);
        } else {
            cell.set_bg(shaded);
            if is_truecolor(cell.fg) {
                cell.set_fg(depth_shade(cell.fg, strength * 0.85));
            }
        }
    };

    let right_x = popup_area.right();
    if right_x < bounds.right() {
        half_block_shadow(buf, right_x, popup_area.y, "▄", 0.44);
        for y in popup_area.y.saturating_add(1)..popup_area.bottom() {
            darken_cell(buf, right_x, y, 0.48, 0.40);
        }
    }

    let penumbra_x = right_x.saturating_add(1);
    if penumbra_x < bounds.right() {
        half_block_shadow(buf, penumbra_x, popup_area.y, "▄", 0.18);
        for y in popup_area.y.saturating_add(1)..popup_area.bottom() {
            darken_cell(buf, penumbra_x, y, 0.20, 0.18);
        }
    }

    if bottom_y < bounds.bottom() {
        for x in popup_area.x.saturating_add(1)..popup_area.right() {
            half_block_shadow(buf, x, bottom_y, "▀", 0.48);
        }
        if right_x < bounds.right() {
            half_block_shadow(buf, right_x, bottom_y, "▀", 0.36);
        }
        if penumbra_x < bounds.right() {
            half_block_shadow(buf, penumbra_x, bottom_y, "▀", 0.16);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsString;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), OsString::from(*v)))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn no_color_wins_over_every_other_signal() {
        let get = env(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]);
        assert_eq!(ColorDepth::detect_with(get), ColorDepth::Monochrome);
        // An empty NO_COLOR is not a request (no-color.org).
        let get = env(&[("NO_COLOR", ""), ("COLORTERM", "truecolor")]);
        assert_eq!(ColorDepth::detect_with(get), ColorDepth::TrueColor);
    }

    #[test]
    fn term_fallbacks_are_conservative() {
        assert_eq!(
            ColorDepth::detect_with(env(&[("TERM", "xterm-256color")])),
            ColorDepth::Ansi256
        );
        assert_eq!(ColorDepth::detect_with(env(&[])), ColorDepth::Ansi16);
        assert_eq!(
            ColorDepth::detect_with(env(&[("TERM", "dumb")])),
            ColorDepth::Ansi16
        );
        assert_eq!(
            ColorDepth::detect_with(env(&[("TERM", "screen")])),
            ColorDepth::Ansi256
        );
        assert_eq!(
            ColorDepth::detect_with(env(&[("TERM_PROGRAM", "WezTerm")])),
            ColorDepth::TrueColor
        );
    }

    #[test]
    fn ansi256_round_trips_through_the_fixed_cube() {
        for index in 16..=255u8 {
            let (r, g, b) = indexed_rgb(index).unwrap();
            let back = rgb_to_ansi256(r, g, b);
            assert_eq!(indexed_rgb(back), Some((r, g, b)), "index {index}");
        }
        assert_eq!(indexed_rgb(7), None);
    }

    #[test]
    fn contrast_matches_wcag_extremes() {
        let ratio = contrast_ratio(rgb(0xffffff), rgb(0x000000)).unwrap();
        assert!((ratio - 21.0).abs() < 0.01);
        assert_eq!(contrast_ratio(Color::Reset, rgb(0)), None);
    }

    #[test]
    fn a_shadow_shades_a_line_of_words_without_drawing_between_them() {
        use ratatui::style::Style;
        let area = Rect::new(0, 0, 40, 12);
        let popup = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        buf.set_style(area, Style::default().bg(rgb(0x04162a)).fg(rgb(0xc0c8d0)));
        paint_translucent_shadow(popup, area, &mut buf, ColorDepth::TrueColor, false);
        assert_eq!(buf[(5, 10)].symbol(), "▀");

        let mut buf = Buffer::empty(area);
        buf.set_style(area, Style::default().bg(rgb(0x04162a)).fg(rgb(0xc0c8d0)));
        buf.set_string(2, 10, "Ask before edits", Style::default());
        paint_translucent_shadow(popup, area, &mut buf, ColorDepth::TrueColor, false);
        let row: String = (0..40).map(|x| buf[(x, 10)].symbol()).collect();
        assert_eq!(row.trim_end(), "  Ask before edits");
        assert_eq!(buf[(4, 10)].bg, buf[(5, 10)].bg);
        let contrast = contrast_ratio(buf[(2, 10)].fg, buf[(2, 10)].bg).unwrap();
        assert!(contrast >= 4.5, "{contrast}");
    }
}
