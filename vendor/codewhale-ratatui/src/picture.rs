//! Real pictures, in terminals that can draw them.
//!
//! A terminal is handed a picture once and then draws it wherever it finds
//! certain cells, so a picture scrolls, clips and disappears with the text
//! around it. There are three ways to hand one over, and no terminal takes
//! all of them. The host finds out which one this terminal takes and does the
//! writing; everything here is a pure function from a picture to the bytes.
//!
//! - [`Kitty`](PictureProtocol::Kitty): Ghostty, kitty and others. The picture
//!   is sent once ([`kitty_send`]) and named by a number. Cells hold a
//!   placeholder character in a color that spells the number, so Ratatui
//!   treats them as ordinary text. This is the one to prefer.
//! - [`ITerm2`](PictureProtocol::ITerm2) and
//!   [`Sixel`](PictureProtocol::Sixel): the picture travels inside its own
//!   first cell ([`iterm2`], [`sixel`]) and is written again whenever that
//!   cell changes.
//!
//! Nothing here asks the terminal anything, and tmux and other multiplexers
//! need a passthrough these functions do not add: show dots or letters there.

use std::{collections::BTreeMap, fmt::Write as _, num::NonZeroU16};

use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::Rect,
    style::{Color, Style},
};

use crate::{DockIconKind, Hue, Role, Theme, color::resolvable_rgb, dock_icons::DOCK_ICONS};

/// How this terminal takes pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PictureProtocol {
    /// The kitty graphics protocol with Unicode placeholders.
    Kitty,
    /// `OSC 1337 ; File=`.
    ITerm2,
    /// DEC sixel graphics.
    Sixel,
}

/// The character kitty draws a picture on.
const PLACEHOLDER: char = '\u{10eeee}';

/// Combining marks that number a placeholder's row and column, in the order
/// of kitty's `rowcolumn-diacritics.txt`. Logos never need more.
const MARKS: [char; 40] = [
    '\u{0305}', '\u{030d}', '\u{030e}', '\u{0310}', '\u{0312}', '\u{033d}', '\u{033e}', '\u{033f}',
    '\u{0346}', '\u{034a}', '\u{034b}', '\u{034c}', '\u{0350}', '\u{0351}', '\u{0352}', '\u{0357}',
    '\u{035b}', '\u{0363}', '\u{0364}', '\u{0365}', '\u{0366}', '\u{0367}', '\u{0368}', '\u{0369}',
    '\u{036a}', '\u{036b}', '\u{036c}', '\u{036d}', '\u{036e}', '\u{036f}', '\u{0483}', '\u{0484}',
    '\u{0485}', '\u{0486}', '\u{0487}', '\u{0592}', '\u{0593}', '\u{0594}', '\u{0595}', '\u{0597}',
];

/// The most rows or columns a placeholder picture can have here.
pub const KITTY_LIMIT: u16 = MARKS.len() as u16;

/// Send a PNG once, under `id`, to be drawn on `cols` by `rows` placeholder
/// cells. The terminal keeps its shape and centers it. It answers nothing.
///
/// `id` is 24 bits and not zero: it is spelled in the cells' ink.
#[must_use]
pub fn kitty_send(id: u32, png: &[u8], cols: u16, rows: u16) -> String {
    let id = id & 0x00ff_ffff;
    let data = base64(png);
    let mut chunks = data.as_bytes().chunks(4096).peekable();
    let mut out = String::with_capacity(data.len() + 96);
    let mut first = true;
    while let Some(chunk) = chunks.next() {
        let more = u8::from(chunks.peek().is_some());
        // `q=2`: no answers, which would arrive as if they had been typed.
        if first {
            let _ = write!(
                out,
                "\x1b_Ga=T,U=1,f=100,t=d,i={id},c={cols},r={rows},q=2,m={more};"
            );
            first = false;
        } else {
            let _ = write!(out, "\x1b_Gq=2,m={more};");
        }
        out.push_str(&String::from_utf8_lossy(chunk));
        out.push_str("\x1b\\");
    }
    out
}

/// Let a picture go, and free it.
#[must_use]
pub fn kitty_forget(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", id & 0x00ff_ffff)
}

/// A PNG as one iTerm2 inline picture, `cols` by `rows` cells.
#[must_use]
pub fn iterm2(png: &[u8], cols: u16, rows: u16) -> String {
    format!(
        "\x1b]1337;File=inline=1;size={};width={cols};height={rows};preserveAspectRatio=1:{}\x07",
        png.len(),
        base64(png)
    )
}

/// RGBA pixels as sixels, fitted into `cols` by `rows` cells of `cell` pixels
/// (width, height) with their shape kept. Clear pixels stay clear.
///
/// Sixel counts in pixels, so the host has to know the size of a cell:
/// `CSI 16 t`, or the window's pixel size divided by its cells.
#[must_use]
pub fn sixel(
    rgba: &[u8],
    size: (u16, u16),
    cols: u16,
    rows: u16,
    cell: (u16, u16),
) -> Option<String> {
    let (w, h) = (usize::from(size.0), usize::from(size.1));
    let (box_w, box_h) = (
        usize::from(cols) * usize::from(cell.0),
        usize::from(rows) * usize::from(cell.1),
    );
    if w == 0 || h == 0 || rgba.len() != w * h * 4 || box_w == 0 || box_h == 0 {
        return None;
    }
    if box_w > 2048 || box_h > 2048 {
        return None;
    }
    let scale = (box_w as f32 / w as f32).min(box_h as f32 / h as f32);
    let (fit_w, fit_h) = (w as f32 * scale, h as f32 * scale);
    let (left, top) = ((box_w as f32 - fit_w) / 2.0, (box_h as f32 - fit_h) / 2.0);
    // Six levels a channel: 216 colors, which a small flat logo never fills.
    let mut names: BTreeMap<[u8; 3], usize> = BTreeMap::new();
    let mut pixels: Vec<Option<usize>> = Vec::with_capacity(box_w * box_h);
    for y in 0..box_h {
        for x in 0..box_w {
            let (u, v) = (
                (x as f32 + 0.5 - left) / scale,
                (y as f32 + 0.5 - top) / scale,
            );
            // Growing takes the nearest pixel, so edges stay sharp.
            let reach = if scale < 1.0 { 1.0 / scale } else { 0.0 };
            let pixel = average(rgba, w, h, u, v, reach);
            pixels.push(pixel.map(|rgb| {
                let level = rgb.map(|c| (c * 5.0).round() as u8);
                let next = names.len();
                *names.entry(level).or_insert(next)
            }));
        }
    }
    let mut out = format!("\x1bP0;1;0q\"1;1;{box_w};{box_h}");
    for (level, name) in &names {
        let percent = level.map(|c| u16::from(c) * 20);
        let _ = write!(
            out,
            "#{name};2;{};{};{}",
            percent[0], percent[1], percent[2]
        );
    }
    for band in pixels.chunks(box_w * 6) {
        let used: std::collections::BTreeSet<usize> = band.iter().flatten().copied().collect();
        for name in used {
            let _ = write!(out, "#{name}");
            let mut run: Option<(u8, usize)> = None;
            for x in 0..box_w {
                let bits = (0..6)
                    .filter(|row| band.get(row * box_w + x) == Some(&Some(name)))
                    .fold(0_u8, |bits, row| bits | 1 << row);
                match &mut run {
                    Some((last, count)) if *last == bits => *count += 1,
                    _ => {
                        flush(&mut out, run.replace((bits, 1)));
                    }
                }
            }
            // Clear cells at the end of a line need not be sent.
            flush(&mut out, run.filter(|(bits, _)| *bits != 0));
            out.push('$');
        }
        out.push('-');
    }
    out.push_str("\x1b\\");
    Some(out)
}

fn flush(out: &mut String, run: Option<(u8, usize)>) {
    if let Some((bits, count)) = run {
        let glyph = char::from(bits + 63);
        if count > 3 {
            let _ = write!(out, "!{count}{glyph}");
        } else {
            out.extend(std::iter::repeat_n(glyph, count));
        }
    }
}

/// The mean color around a point, or `None` where it is mostly clear.
fn average(rgba: &[u8], w: usize, h: usize, u: f32, v: f32, reach: f32) -> Option<[f32; 3]> {
    if u < 0.0 || v < 0.0 || u >= w as f32 || v >= h as f32 {
        return None;
    }
    let half = reach / 2.0;
    let span = |at: f32, end: usize| {
        let from = (at - half).floor().max(0.0) as usize;
        let to = ((at + half).ceil().max(0.0) as usize).clamp(from + 1, end.max(from + 1));
        from..to.min(end)
    };
    let (mut sum, mut cover, mut count) = ([0.0_f32; 3], 0.0_f32, 0.0_f32);
    for y in span(v, h) {
        for x in span(u, w) {
            let at = (y * w + x) * 4;
            let alpha = f32::from(rgba[at + 3]) / 255.0;
            for (c, total) in sum.iter_mut().enumerate() {
                *total += f32::from(rgba[at + c]) / 255.0 * alpha;
            }
            cover += alpha;
            count += 1.0;
        }
    }
    (count > 0.0 && cover / count > 0.5).then(|| sum.map(|c| c / cover))
}

/// A picture that has been handed over, ready to be put in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture<'a> {
    /// Sent with [`kitty_send`] under this id, for this many cells.
    Kitty(u32),
    /// The bytes from [`iterm2`] or [`sixel`].
    Inline(&'a str),
}

impl Picture<'_> {
    /// Put it on `area`, which has to be the size it was made for. A picture
    /// that would hang over the edge of the buffer is not drawn, and `false`
    /// says so: show letters instead.
    pub fn place(&self, area: Rect, buf: &mut Buffer) -> bool {
        if area.is_empty() || area.intersection(buf.area) != area {
            return false;
        }
        match self {
            Self::Kitty(id) => {
                if area.width > KITTY_LIMIT || area.height > KITTY_LIMIT {
                    return false;
                }
                let [_, r, g, b] = id.to_be_bytes();
                let ink = Style::default().fg(Color::Rgb(r, g, b));
                let mut symbol = String::with_capacity(12);
                for row in 0..area.height {
                    for col in 0..area.width {
                        symbol.clear();
                        symbol.push(PLACEHOLDER);
                        symbol.push(MARKS[usize::from(row)]);
                        symbol.push(MARKS[usize::from(col)]);
                        let cell = &mut buf[(area.x + col, area.y + row)];
                        cell.modifier = ratatui::style::Modifier::empty();
                        cell.set_symbol(&symbol)
                            .set_style(ink)
                            .set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
                    }
                }
            }
            Self::Inline(bytes) => {
                for row in 0..area.height {
                    for col in 0..area.width {
                        let cell = &mut buf[(area.x + col, area.y + row)];
                        cell.modifier = ratatui::style::Modifier::empty();
                        if (row, col) == (0, 0) {
                            cell.set_symbol(bytes);
                            if let Some(width) = NonZeroU16::new(area.width) {
                                cell.set_diff_option(CellDiffOption::ForcedWidth(width));
                            }
                        } else {
                            cell.set_symbol(" ").set_diff_option(CellDiffOption::Skip);
                        }
                    }
                }
            }
        }
        true
    }
}

/// Pictures a kitty terminal has been given, so each is sent once.
///
/// Ask for a picture while drawing ([`PictureShelf::id`]). Before the frame
/// is shown, write [`PictureShelf::take`] to the terminal; on the way out,
/// write [`PictureShelf::clear`].
#[derive(Clone, Debug)]
pub struct PictureShelf {
    ids: BTreeMap<(String, u16, u16), u32>,
    next: u32,
    waiting: String,
}

impl Default for PictureShelf {
    fn default() -> Self {
        Self::new(0x00c0_de00)
    }
}

impl PictureShelf {
    /// Ids count up from `first`, so two programs in one terminal can keep
    /// out of each other's way.
    #[must_use]
    pub const fn new(first: u32) -> Self {
        Self {
            ids: BTreeMap::new(),
            next: first,
            waiting: String::new(),
        }
    }

    /// The id of `png` at this size, queued to be sent the first time. `name`
    /// says which picture it is; a light and a dark logo have two names.
    pub fn id(&mut self, name: &str, png: &[u8], cols: u16, rows: u16) -> u32 {
        let key = (name.to_owned(), cols, rows);
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        self.next = (self.next + 1) & 0x00ff_ffff;
        if self.next == 0 {
            self.next = 1;
        }
        self.waiting
            .push_str(&kitty_send(self.next, png, cols, rows));
        self.ids.insert(key, self.next);
        self.next
    }

    /// The id of a canonical dock icon tinted to the theme's ink for `hue`
    /// (or muted when `quiet`), queued to be sent the first time.
    ///
    /// Returns `None` if the theme cannot resolve an RGB ink color.
    #[allow(clippy::too_many_arguments)]
    pub fn dock_icon(
        &mut self,
        kind: DockIconKind,
        theme: &Theme,
        hue: Option<Hue>,
        quiet: bool,
        fill: Option<f32>,
        cols: u16,
        rows: u16,
    ) -> Option<u32> {
        let style = if quiet {
            theme.fg(Role::Muted)
        } else if let Some(hue) = hue {
            theme.hue(hue)
        } else {
            theme.fg(Role::Foreground)
        };
        let (r, g, b) = style.fg.and_then(resolvable_rgb)?;
        let q_fill = if kind == DockIconKind::Context {
            (fill.unwrap_or(0.0).clamp(0.0, 1.0) * 12.0).round() as u8
        } else {
            0
        };
        let key = format!(
            "@dock:{}:{r:02x}{g:02x}{b:02x}:{q_fill}",
            kind.design_name()
        );
        let cache_key = (key.clone(), cols, rows);
        if let Some(id) = self.ids.get(&cache_key) {
            return Some(*id);
        }
        let png = dock_icon_png(kind, [r, g, b], fill);
        Some(self.id(&key, &png, cols, rows))
    }

    /// The id of the logo in this theme's colors, queued to be sent the first
    /// time. Two cells by one is its shape. `None` where the theme has no hues.
    pub fn whale(&mut self, coat: &crate::Coat, cols: u16, rows: u16) -> Option<u32> {
        let (width, height, rgba) = crate::whale_rgba(coat)?;
        // The coat is what tells one theme's whale from another's.
        let key = format!("@whale:{:08x}", adler32(&rgba));
        if let Some(id) = self.ids.get(&(key.clone(), cols, rows)) {
            return Some(*id);
        }
        Some(self.id(&key, &encode_png(width, height, &rgba), cols, rows))
    }

    /// What to write before the next frame, if anything.
    #[must_use]
    pub fn take(&mut self) -> Option<String> {
        (!self.waiting.is_empty()).then(|| std::mem::take(&mut self.waiting))
    }

    /// Let every picture go. Also call it when the terminal was reset, so the
    /// pictures are sent again.
    #[must_use]
    pub fn clear(&mut self) -> String {
        self.waiting.clear();
        std::mem::take(&mut self.ids)
            .into_values()
            .map(kitty_forget)
            .collect()
    }
}

/// Rasterize a canonical dock icon as 32×32 RGBA pixels tinted to `rgb`.
///
/// For [`DockIconKind::Context`], `fill` (`0.0..=1.0`) paints a live liquid
/// column inside the test tube behind the icon stroke.
#[must_use]
pub fn dock_icon_rgba(kind: DockIconKind, rgb: [u8; 3], fill: Option<f32>) -> (u16, u16, Vec<u8>) {
    const SIZE: usize = 32;
    let mask = DOCK_ICONS[kind.index()].mask32;
    let mut rgba = vec![0_u8; SIZE * SIZE * 4];
    let level = if kind == DockIconKind::Context {
        fill.unwrap_or(0.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fill_top = 20.0 - 15.6 * level;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = y * SIZE + x;
            let byte = mask[idx / 2];
            let nibble = if idx.is_multiple_of(2) {
                byte >> 4
            } else {
                byte & 0x0f
            };
            let stroke_a = f32::from(nibble) / 15.0;

            let mut fill_a = 0.0_f32;
            if kind == DockIconKind::Context && level > 0.02 {
                // Map 32x32 pixel center into viewBox="1.5 1.5 21 21".
                let vx = 1.5 + (x as f32 + 0.5) * (21.0 / SIZE as f32);
                let vy = 1.5 + (y as f32 + 0.5) * (21.0 / SIZE as f32);
                // Rounded rect x in 9.6..14.4, y in 4.1..19.9, rx = 2.4.
                let cx = 12.0_f32;
                let rx = 2.4_f32;
                let top_c = 4.1 + rx;
                let bot_c = 19.9 - rx;
                let dy = if vy < top_c {
                    top_c - vy
                } else if vy > bot_c {
                    vy - bot_c
                } else {
                    0.0
                };
                let dx = (vx - cx).abs();
                let dist = (dx * dx + dy * dy).sqrt() - rx;
                let in_tube = (0.5 - dist * 1.6).clamp(0.0, 1.0);
                let below_top = ((vy - fill_top) * 2.0 + 0.5).clamp(0.0, 1.0);
                fill_a = in_tube * below_top * 0.78;
            }

            let out_a = (stroke_a + fill_a * (1.0 - stroke_a)).clamp(0.0, 1.0);
            let alpha = (out_a * 255.0).round() as u8;
            if alpha > 0 {
                let at = idx * 4;
                rgba[at] = rgb[0];
                rgba[at + 1] = rgb[1];
                rgba[at + 2] = rgb[2];
                rgba[at + 3] = alpha;
            }
        }
    }
    (SIZE as u16, SIZE as u16, rgba)
}

/// Encode a canonical dock icon as an RGBA PNG tinted to `rgb`.
#[must_use]
pub fn dock_icon_png(kind: DockIconKind, rgb: [u8; 3], fill: Option<f32>) -> Vec<u8> {
    let (w, h, rgba) = dock_icon_rgba(kind, rgb, fill);
    encode_png(w, h, &rgba)
}

/// Minimal valid RGBA PNG encoder (zlib stored blocks, zero dependencies).
pub(crate) fn encode_png(width: u16, height: u16, rgba: &[u8]) -> Vec<u8> {
    let w = usize::from(width);
    let h = usize::from(height);
    assert_eq!(rgba.len(), w * h * 4, "RGBA buffer length mismatch");

    let mut raw = Vec::with_capacity(h * (1 + w * 4));
    for row in 0..h {
        raw.push(0); // filter type None
        let start = row * w * 4;
        raw.extend_from_slice(&rgba[start..start + w * 4]);
    }

    // Wrap raw scanlines in a zlib stream of uncompressed (stored) deflate blocks.
    let mut zlib = Vec::with_capacity(raw.len() + 32);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut offset = 0;
    while offset < raw.len() {
        let len = (raw.len() - offset).min(65_535);
        let final_block = u8::from(offset + len == raw.len());
        zlib.push(final_block);
        let len16 = len as u16;
        let nlen16 = !len16;
        zlib.extend_from_slice(&len16.to_le_bytes());
        zlib.extend_from_slice(&nlen16.to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + len]);
        offset += len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = [0_u8; 13];
    ihdr[0..4].copy_from_slice(&u32::from(width).to_be_bytes());
    ihdr[4..8].copy_from_slice(&u32::from(height).to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    push_png_chunk(&mut out, *b"IHDR", &ihdr);
    push_png_chunk(&mut out, *b"IDAT", &zlib);
    push_png_chunk(&mut out, *b"IEND", &[]);
    out
}

fn push_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc = 0xffff_ffff_u32;
    for &byte in kind.iter().chain(data.iter()) {
        crc = crc32_step(crc, byte);
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

fn crc32_step(mut crc: u32, byte: u8) -> u32 {
    crc ^= u32::from(byte);
    for _ in 0..8 {
        if crc & 1 != 0 {
            crc = (crc >> 1) ^ 0xedb8_8320;
        } else {
            crc >>= 1;
        }
    }
    crc
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let (mut a, mut b) = (1_u32, 0_u32);
    for &byte in data {
        a = (a + u32::from(byte)) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

/// Standard base64 with padding: every kitty chunk but the last is a multiple
/// of four, which 4096 is.
fn base64(bytes: &[u8]) -> String {
    const GLYPHS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .chain(std::iter::repeat(&0))
            .take(3)
            .fold(0_u32, |n, byte| n << 8 | u32::from(*byte));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(GLYPHS[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_the_standard_one() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
        assert_eq!(base64(&[0xff, 0xef, 0xbe]), "/+++");
    }

    #[test]
    fn a_picture_is_sent_in_chunks_the_protocol_allows() {
        let sent = kitty_send(0x12_3456, &[7; 9_000], 4, 2);
        let parts: Vec<&str> = sent.split_terminator("\x1b\\").collect();
        assert_eq!(parts.len(), 3);
        assert!(parts[0].starts_with("\x1b_Ga=T,U=1,f=100,t=d,i=1193046,c=4,r=2,q=2,m=1;"));
        assert!(parts[1].starts_with("\x1b_Gq=2,m=1;"));
        assert!(parts[2].starts_with("\x1b_Gq=2,m=0;"));
        for part in &parts[..2] {
            let data = part.split_once(';').unwrap().1;
            assert_eq!(data.len(), 4096);
        }
        assert_eq!(kitty_forget(7), "\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
    }

    #[test]
    fn placeholders_spell_the_id_and_number_every_cell() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 3));
        assert!(Picture::Kitty(0x12_3456).place(Rect::new(1, 1, 2, 2), &mut buf));
        assert_eq!(buf[(1, 1)].symbol(), "\u{10eeee}\u{305}\u{305}");
        assert_eq!(buf[(2, 2)].symbol(), "\u{10eeee}\u{30d}\u{30d}");
        assert_eq!(buf[(2, 2)].fg, Color::Rgb(0x12, 0x34, 0x56));
        assert_eq!(buf[(0, 1)].symbol(), " ");
        let whole = Rect::new(4, 1, 4, 2);
        assert!(
            !Picture::Kitty(1).place(whole, &mut buf),
            "never cut in half"
        );
    }

    #[test]
    fn an_inline_picture_travels_in_its_first_cell() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 2));
        let bytes = iterm2(b"foo", 2, 1);
        assert!(bytes.ends_with(":Zm9v\x07") && bytes.contains("width=2;height=1;"));
        assert!(Picture::Inline(&bytes).place(Rect::new(1, 0, 2, 1), &mut buf));
        let before = Buffer::empty(buf.area);
        let changed = before.diff(&buf);
        assert_eq!(changed.len(), 1, "the cells under it are left alone");
        assert_eq!((changed[0].0, changed[0].1), (1, 0));
    }

    #[test]
    fn a_shelf_sends_each_picture_once_and_lets_them_all_go() {
        let mut shelf = PictureShelf::new(0);
        let a = shelf.id("deepseek", b"png", 2, 1);
        assert_eq!(shelf.id("deepseek", b"png", 2, 1), a);
        let b = shelf.id("deepseek", b"png", 8, 4);
        assert_ne!(a, b, "another size is another picture");
        let sent = shelf.take().unwrap();
        assert_eq!(sent.matches("a=T").count(), 2);
        assert_eq!(shelf.take(), None);
        assert_eq!(shelf.clear().matches("d=I").count(), 2);
        assert_ne!(shelf.id("deepseek", b"png", 2, 1), a, "and can start again");
    }

    /// Read sixels back into pixels: the only way to know they are right.
    fn read(sixels: &str) -> (usize, usize, Vec<Option<usize>>) {
        let body = sixels
            .strip_prefix("\x1bP0;1;0q\"1;1;")
            .and_then(|s| s.strip_suffix("\x1b\\"))
            .unwrap();
        let bytes = body.as_bytes();
        let mut i = 0;
        let number = |i: &mut usize| {
            let from = *i;
            while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
                *i += 1;
            }
            body[from..*i].parse::<usize>().unwrap()
        };
        let w = number(&mut i);
        i += 1;
        let h = number(&mut i);
        let mut pixels = vec![None; w * h];
        let (mut x, mut band, mut ink) = (0, 0, 0);
        while i < bytes.len() {
            match bytes[i] {
                b'#' => {
                    i += 1;
                    ink = number(&mut i);
                    if bytes.get(i) == Some(&b';') {
                        while matches!(bytes.get(i), Some(b';' | b'0'..=b'9')) {
                            i += 1;
                        }
                    }
                }
                b'$' => {
                    x = 0;
                    i += 1;
                }
                b'-' => {
                    x = 0;
                    band += 1;
                    i += 1;
                }
                other => {
                    let count = if other == b'!' {
                        i += 1;
                        number(&mut i)
                    } else {
                        1
                    };
                    let bits = bytes[i] - 63;
                    i += 1;
                    for _ in 0..count {
                        for row in 0..6 {
                            if bits & 1 << row != 0 {
                                pixels[(band * 6 + row) * w + x] = Some(ink);
                            }
                        }
                        x += 1;
                    }
                }
            }
        }
        (w, h, pixels)
    }

    #[test]
    fn sixels_read_back_as_the_picture_they_came_from() {
        // Two halves of a square, red and clear, in a box twice as wide.
        let mut rgba = Vec::new();
        for _ in 0..8 {
            for x in 0..8 {
                rgba.extend(if x < 4 { [255, 0, 0, 255] } else { [0; 4] });
            }
        }
        let sent = sixel(&rgba, (8, 8), 4, 1, (8, 16)).unwrap();
        let (w, h, pixels) = read(&sent);
        assert_eq!((w, h), (32, 16));
        let at = |x: usize, y: usize| pixels[y * w + x];
        assert_eq!(at(4, 8), None, "centered, with room on both sides");
        assert!(at(9, 8).is_some() && at(15, 15).is_some());
        assert_eq!(at(17, 8), None, "clear stays clear");
        assert!(sent.contains(";2;100;0;0"));
        assert_eq!(sixel(&rgba, (9, 8), 4, 1, (8, 16)), None);
    }
}
