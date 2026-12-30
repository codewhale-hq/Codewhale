//! A logo at the resolution of braille.
//!
//! Terminals that cannot draw a picture can still show a small logo well: a
//! cell is eight dots and two colors. A logo that stands on a solid plate
//! keeps its plate as the ground and has its mark dotted on top; any other
//! logo is dots on whatever is behind it. The colors are the logo's own.

use std::sync::OnceLock;

use ratatui::{buffer::Buffer, layout::Rect, style::Style};
use ratatui_core::style::Color;

use crate::{
    Role, Theme,
    color::{contrast_ratio, rgb_to_oklab},
    dots,
    hue::legible,
};

/// The sizes worth keeping: a card, the head of a page, and a large one.
const SIZES: [(u16, u16); 3] = [(6, 3), (8, 4), (12, 6)];

/// A logo's pixels, supplied by the host. This kit carries none: which logos
/// may be shown, and to whom, is for the product to decide.
#[derive(Debug)]
pub struct LogoArt {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
    drawn: [OnceLock<Vec<Tile>>; SIZES.len()],
}

/// One cell of a logo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Tile {
    bits: u8,
    ink: [u8; 3],
    plate: Option<[u8; 3]>,
}

/// One dot's worth of the picture: its cover, and its color.
#[derive(Clone, Copy, Debug)]
struct Sample {
    cover: f32,
    rgb: [f32; 3],
}

impl LogoArt {
    /// `rgba` is rows of 8-bit red, green, blue, alpha. `None` when it is not
    /// `width * height * 4` bytes, or empty.
    #[must_use]
    pub fn new(width: u16, height: u16, rgba: Vec<u8>) -> Option<Self> {
        let (width, height) = (usize::from(width), usize::from(height));
        (width > 0 && height > 0 && rgba.len() == width * height * 4).then(|| Self {
            width,
            height,
            rgba,
            drawn: Default::default(),
        })
    }

    /// The pixels and their size, for [`sixel`](crate::picture::sixel).
    #[must_use]
    pub fn pixels(&self) -> (&[u8], (u16, u16)) {
        (&self.rgba, (self.width as u16, self.height as u16))
    }

    /// Draw it in dots over `area`, which should be about twice as wide as it
    /// is tall. Reads from 6 by 3 cells up.
    pub fn paint_dots(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let made;
        let tiles = match SIZES
            .iter()
            .position(|size| *size == (area.width, area.height))
        {
            Some(i) => self.drawn[i].get_or_init(|| self.tiles(area.width, area.height)),
            None => {
                made = self.tiles(area.width, area.height);
                &made
            }
        };
        let visible = area.intersection(buf.area);
        let text = theme.token(Role::Foreground);
        for y in visible.top()..visible.bottom() {
            for x in visible.left()..visible.right() {
                let at =
                    usize::from(y - area.y) * usize::from(area.width) + usize::from(x - area.x);
                let tile = tiles[at];
                if let Some([r, g, b]) = tile.plate
                    && theme.paints_grounds()
                {
                    let cell = &mut buf[(x, y)];
                    cell.reset();
                    cell.set_bg(theme.nearest(Color::Rgb(r, g, b)));
                }
                if tile.bits == 0 {
                    continue;
                }
                let [r, g, b] = tile.ink;
                let mut ink = Color::Rgb(r, g, b);
                // A dark logo with no light version still has to be seen.
                let ground = match buf[(x, y)].bg {
                    Color::Reset => theme.token(Role::Background),
                    ground => ground,
                };
                if contrast_ratio(ink, ground).is_some_and(|ratio| ratio < 2.2) {
                    ink = legible(ink, ground, text, 2.2);
                }
                let style = if theme.caps().paints_tokens() {
                    Style::default().fg(theme.nearest(ink))
                } else {
                    Style::default()
                };
                dots::put(buf, x, y, tile.bits, style, theme.ascii());
            }
        }
    }

    fn tiles(&self, cols: u16, rows: u16) -> Vec<Tile> {
        const BITS: [u8; 8] = [0x01, 0x08, 0x02, 0x10, 0x04, 0x20, 0x40, 0x80];
        let (w, h) = (usize::from(cols) * 2, usize::from(rows) * 4);
        let samples = self.samples(w, h);
        let plate = plate(&samples, w, h);
        let mut out = Vec::with_capacity(usize::from(cols) * usize::from(rows));
        for row in 0..usize::from(rows) {
            for col in 0..usize::from(cols) {
                let cell: [Sample; 8] =
                    std::array::from_fn(|i| samples[(row * 4 + i / 2) * w + col * 2 + i % 2]);
                let covered = cell.iter().filter(|s| s.cover > 0.5).count();
                // Nearly every cell of a plate is covered: its corners are not.
                let on_plate = plate.filter(|_| covered >= 7);
                let lit = |s: &Sample| match on_plate {
                    Some(plate) => s.cover > 0.5 && apart(s.rgb, plate) > 0.17,
                    None => s.cover > 0.5,
                };
                let dots: Vec<Sample> = cell.iter().filter(|s| lit(s)).copied().collect();
                let bits = cell
                    .iter()
                    .zip(BITS)
                    .filter(|(s, _)| lit(s))
                    .fold(0, |bits, (_, bit)| bits | bit);
                out.push(Tile {
                    bits,
                    ink: bytes(mean(&dots)),
                    plate: on_plate.map(bytes),
                });
            }
        }
        out
    }

    /// The picture averaged down to `w` by `h` dots, its shape kept.
    fn samples(&self, w: usize, h: usize) -> Vec<Sample> {
        let scale = (w as f32 / self.width as f32).min(h as f32 / self.height as f32);
        let left = (w as f32 - self.width as f32 * scale) / 2.0;
        let top = (h as f32 - self.height as f32 * scale) / 2.0;
        let span = |at: usize, shift: f32, end: usize| {
            let from = ((at as f32 - shift) / scale).max(0.0);
            let to = ((at as f32 + 1.0 - shift) / scale).max(0.0);
            let from = (from.floor() as usize).min(end);
            from..(to.ceil() as usize).min(end)
        };
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (mut rgb, mut cover, mut count) = ([0.0_f32; 3], 0.0_f32, 0.0_f32);
                for py in span(y, top, self.height) {
                    for px in span(x, left, self.width) {
                        let at = (py * self.width + px) * 4;
                        let alpha = f32::from(self.rgba[at + 3]) / 255.0;
                        for (c, total) in rgb.iter_mut().enumerate() {
                            *total += f32::from(self.rgba[at + c]) * alpha;
                        }
                        cover += alpha;
                        count += 1.0;
                    }
                }
                out.push(Sample {
                    cover: if count > 0.0 { cover / count } else { 0.0 },
                    rgb: rgb.map(|c| if cover > 0.0 { c / cover } else { 0.0 }),
                });
            }
        }
        out
    }
}

/// The color a logo stands on, when it fills most of its square: the usual
/// color just inside its edge.
fn plate(samples: &[Sample], w: usize, h: usize) -> Option<[f32; 3]> {
    let covered = samples.iter().filter(|s| s.cover > 0.6).count();
    if covered * 100 < samples.len() * 72 {
        return None;
    }
    let mut rim: Vec<[f32; 3]> = samples
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            let (x, y) = (i % w, i / w);
            s.cover > 0.9 && (x == 1 || y == 1 || x + 2 == w || y + 2 == h)
        })
        .map(|(_, s)| s.rgb)
        .collect();
    if rim.len() < 7 {
        return None;
    }
    let sum = |c: &[f32; 3]| c.iter().sum::<f32>();
    rim.sort_by(|a, b| sum(a).total_cmp(&sum(b)));
    let middle = &rim[rim.len() * 3 / 10..(rim.len() * 7).div_ceil(10)];
    let n = middle.len() as f32;
    Some(std::array::from_fn(|c| {
        middle.iter().map(|rgb| rgb[c]).sum::<f32>() / n
    }))
}

fn mean(samples: &[Sample]) -> [f32; 3] {
    let cover: f32 = samples.iter().map(|s| s.cover).sum();
    if cover <= 0.0 {
        return [0.0; 3];
    }
    std::array::from_fn(|c| samples.iter().map(|s| s.rgb[c] * s.cover).sum::<f32>() / cover)
}

fn bytes(rgb: [f32; 3]) -> [u8; 3] {
    rgb.map(|c| c.round().clamp(0.0, 255.0) as u8)
}

/// How different two colors look.
fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    let lab = |rgb| {
        let [r, g, b] = bytes(rgb);
        rgb_to_oklab(r, g, b)
    };
    let (a, b) = (lab(a), lab(b));
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt()
}
