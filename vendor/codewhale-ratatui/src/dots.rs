//! A plane of braille dots, two wide and four tall to a cell, where every dot
//! can carry its own color. A terminal shows one ink per cell, so a cell takes
//! the light of its dots added together, the way the eye would.

use ratatui::{
    buffer::{Buffer, Cell},
    layout::Rect,
    style::{Color, Style},
};

use crate::{
    Theme,
    color::{ColorDepth, linear_to_srgb, mix_oklab, srgb_to_linear},
    glyphs,
};

/// The color of a light, or none for the caller's plain one.
pub(crate) type Ink = Option<Color>;

/// Bit of the braille glyph for each dot, by row then column.
const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

pub(crate) struct Dots {
    cols: u16,
    rows: u16,
    strength: f32,
    weight: Vec<f32>,
    light: Vec<[f32; 4]>,
}

impl Dots {
    pub(crate) fn new(cols: u16, rows: u16) -> Self {
        let cells = usize::from(cols) * usize::from(rows);
        Self {
            cols,
            rows,
            strength: 1.0,
            weight: vec![0.0; cells * 8],
            light: vec![[0.0; 4]; cells],
        }
    }

    /// Paint it with only this much of its light.
    pub(crate) const fn dimmed(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    /// Dots across and down.
    pub(crate) fn size(&self) -> (f32, f32) {
        (f32::from(self.cols) * 2.0, f32::from(self.rows) * 4.0)
    }

    /// Light one dot. Anything outside the plane is dropped.
    pub(crate) fn add(&mut self, x: f32, y: f32, ink: Ink, strength: f32) {
        let (w, h) = self.size();
        if !(x >= 0.0 && y >= 0.0 && x < w && y < h) {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        self.weight[y * usize::from(self.cols) * 2 + x] += strength;
        if let Some((r, g, b)) = ink.and_then(crate::color::resolvable_rgb) {
            let cell = &mut self.light[(y / 4) * usize::from(self.cols) + x / 2];
            cell[0] += srgb_to_linear(r) * strength;
            cell[1] += srgb_to_linear(g) * strength;
            cell[2] += srgb_to_linear(b) * strength;
            cell[3] += strength;
        }
    }

    /// The mean strength of the dots that are lit at all.
    pub(crate) fn mean(&self) -> f32 {
        let lit: Vec<f32> = self.weight.iter().copied().filter(|w| *w > 0.0).collect();
        if lit.is_empty() {
            0.0
        } else {
            lit.iter().sum::<f32>() / lit.len() as f32
        }
    }

    /// Paint every dot stronger than `threshold` at `area`'s corner. Cells
    /// with no dots are left alone, so what is behind shows through.
    pub(crate) fn paint(
        &self,
        area: Rect,
        buf: &mut Buffer,
        theme: &Theme,
        plain: Style,
        threshold: f32,
    ) {
        let visible = area.intersection(buf.area);
        for y in visible.top()..visible.bottom() {
            for x in visible.left()..visible.right() {
                let (col, row) = (usize::from(x - area.x), usize::from(y - area.y));
                if col >= usize::from(self.cols) || row >= usize::from(self.rows) {
                    continue;
                }
                let mut bits = 0;
                for (dy, pair) in BITS.iter().enumerate() {
                    for (dx, bit) in pair.iter().enumerate() {
                        let i = (row * 4 + dy) * usize::from(self.cols) * 2 + col * 2 + dx;
                        if self.weight[i] > threshold {
                            bits |= bit;
                        }
                    }
                }
                if bits == 0 {
                    continue;
                }
                let light = self.light[row * usize::from(self.cols) + col];
                let ink = if light[3] > 0.0 {
                    let channel = |i: usize| linear_to_srgb(light[i] / light[3]);
                    let ink = Color::Rgb(channel(0), channel(1), channel(2));
                    let ground = buf[(x, y)].bg;
                    Style::default().fg(
                        if self.strength < 1.0
                            && theme.depth() == ColorDepth::TrueColor
                            && matches!(ground, Color::Rgb(..))
                        {
                            mix_oklab(ground, ink, self.strength.max(0.0))
                        } else {
                            theme.nearest(ink)
                        },
                    )
                } else {
                    plain
                };
                put(buf, x, y, bits, ink, theme.ascii());
            }
        }
    }
}

/// Lights in the water: the nearest one wins each dot, a cell takes the ink most
/// of its light has, and a faint light is close to the color of the water.
///
/// Paint it on a finished frame. What it lies on is read from the frame, so the
/// same light is right at any depth.
pub(crate) struct Lamps {
    cols: u16,
    rows: u16,
    lit: Vec<Lit>,
    spans: Vec<(u16, u16)>,
}

#[derive(Clone, Copy)]
struct Lit {
    strength: f32,
    near: f32,
    ink: Color,
}

impl Lamps {
    const OUT: Lit = Lit {
        strength: 0.0,
        near: f32::NEG_INFINITY,
        ink: Color::Reset,
    };
    /// Terminals that cannot dim a color show a light from here up.
    const SHOWS: f32 = 0.3;

    pub(crate) fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            spans: vec![(cols, 0); usize::from(rows)],
            lit: vec![Self::OUT; usize::from(cols) * usize::from(rows) * 8],
        }
    }

    pub(crate) fn add(&mut self, x: f32, y: f32, ink: Ink, strength: f32, near: f32) {
        let (x, y) = (x.round(), y.round());
        let (w, h) = (f32::from(self.cols) * 2.0, f32::from(self.rows) * 4.0);
        if !(x >= 0.0 && y >= 0.0 && x < w && y < h && strength > 0.0) {
            return;
        }
        let lit = &mut self.lit[y as usize * usize::from(self.cols) * 2 + x as usize];
        if near >= lit.near {
            let col = (x as usize / 2) as u16;
            let (left, right) = &mut self.spans[y as usize / 4];
            *left = (*left).min(col);
            *right = (*right).max(col + 1);
            *lit = Lit {
                strength,
                near,
                ink: ink.unwrap_or(Color::Reset),
            };
        }
    }

    /// Light up `area`. `through` says how much of the light gets to a cell,
    /// `0.0` for a cell that must be left alone. Words always are.
    pub(crate) fn paint(
        &self,
        area: Rect,
        buf: &mut Buffer,
        theme: &Theme,
        plain: Style,
        mut through: impl FnMut(u16, u16) -> f32,
    ) {
        let dims = theme.depth() == ColorDepth::TrueColor;
        let visible = area.intersection(buf.area);
        for y in visible.top()..visible.bottom() {
            let row = usize::from(y - area.y);
            let Some(&(left, right)) = self.spans.get(row) else {
                break;
            };
            let start = visible.left().max(area.x.saturating_add(left));
            let end = visible.right().min(area.x.saturating_add(right));
            for x in start..end {
                let col = usize::from(x - area.x);
                let (mut bits, mut count, mut sum) = (0, 0.0_f32, 0.0_f32);
                let mut inks = [(Color::Reset, 0.0_f32); 8];
                for (dy, pair) in BITS.iter().enumerate() {
                    for (dx, bit) in pair.iter().enumerate() {
                        let i = (row * 4 + dy) * usize::from(self.cols) * 2 + col * 2 + dx;
                        let lit = self.lit[i];
                        if lit.strength <= if dims { 0.05 } else { Self::SHOWS } {
                            continue;
                        }
                        bits |= bit;
                        count += 1.0;
                        sum += lit.strength;
                        if let Some(slot) = inks
                            .iter_mut()
                            .find(|(ink, weight)| *weight == 0.0 || *ink == lit.ink)
                        {
                            *slot = (lit.ink, slot.1 + lit.strength);
                        }
                    }
                }
                if bits == 0 {
                    continue;
                }
                let through = through(x, y);
                let Some(cell) = buf.cell_mut((x, y)) else {
                    continue;
                };
                if through <= 0.0 || !is_free(cell.symbol()) {
                    continue;
                }
                let (ink, _) = inks.into_iter().fold((Color::Reset, 0.0), |most, ink| {
                    if ink.1 > most.1 { ink } else { most }
                });
                let ground = ground_of(cell);
                let ink = match (ink, ground) {
                    (Color::Reset, _) => plain,
                    (Color::Rgb(..), Color::Rgb(..)) if dims => {
                        let share = (sum / count * through).min(1.0);
                        Style::default().fg(mix_oklab(ground, ink, share))
                    }
                    _ if sum / count * through < Self::SHOWS => continue,
                    (ink, _) => Style::default().fg(theme.nearest(ink)),
                };
                cell.set_bg(ground);
                put(buf, x, y, bits, ink, theme.ascii());
            }
        }
    }
}

/// The one color behind a cell of water. A cell can be drawn as two halves, or
/// as the surface with air over it: then it is the larger part.
fn ground_of(cell: &Cell) -> Color {
    match cell.symbol() {
        "▀" | "▄" => mix_oklab(cell.fg, cell.bg, 0.5),
        "▅" | "▆" | "▇" | "█" => cell.fg,
        _ => cell.bg,
    }
}

/// Whether a light may take a cell: one with nothing in it, or with water or
/// other lights.
fn is_free(symbol: &str) -> bool {
    symbol.is_empty()
        || symbol == " "
        || is_dots(symbol)
        || symbol
            .chars()
            .next()
            .is_some_and(|c| matches!(c, '\u{2580}'..='\u{2588}'))
}

/// Whether a cell is drawn in dots.
pub(crate) fn is_dots(symbol: &str) -> bool {
    symbol
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '\u{2801}'..='\u{28ff}'))
}

/// One braille cell, or its ASCII shade.
pub(crate) fn put(buf: &mut Buffer, x: u16, y: u16, bits: u8, ink: Style, ascii: bool) {
    let glyph = char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ');
    let Some(cell) = buf.cell_mut((x, y)) else {
        return;
    };
    if ascii {
        cell.set_symbol(glyphs::braille_ascii_fallback(glyph).unwrap_or(" "));
    } else {
        cell.set_char(glyph);
    }
    cell.set_style(ink);
}

/// Rows of cells (`.` is empty) as braille, by the caller's ink for each dot.
/// A cell takes the ink of its dots added together.
pub(crate) fn from_rows(
    rows: &[&str],
    mut ink: impl FnMut(char, usize, usize) -> Option<Color>,
) -> Dots {
    let across = rows.iter().map(|row| row.len()).max().unwrap_or(0);
    let cells = |dots: usize, per: usize| u16::try_from(dots.div_ceil(per)).unwrap_or(u16::MAX);
    let mut dots = Dots::new(cells(across, 2), cells(rows.len(), 4));
    for (y, row) in rows.iter().enumerate() {
        for (x, mark) in row.chars().enumerate() {
            if !matches!(mark, '.' | 'e' | ' ') {
                dots.add(x as f32, y as f32, ink(mark, x, y), 1.0);
            }
        }
    }
    dots
}
