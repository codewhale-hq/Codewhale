//! The logo and the wordmark, in dots.

use std::time::Duration;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

use crate::{
    Coat, CoatInk, MotionMode, Paint, Role, Theme,
    coat::{Skin, light_on, seed_at},
    color::{mix_oklab, oklab_ramp},
    dots::{self, Dots},
    text,
    whale_dots::{MARKS, WORD},
};

/// The C-curl whale: the logo, on its own lattice, one dot to a light.
///
/// It comes in six sizes, from 8 cells across to 40, each drawn by the design
/// source for that size and never scaled. [`WhaleMark::for_area`] picks the
/// largest that fits. Its inks are the [`Coat`]'s, with one band of light
/// passing over it; reduced and still motion hold one composed moment.
/// [`LivingWhale`](crate::LivingWhale) is the one that moves.
#[derive(Clone, Copy, Debug)]
pub struct WhaleMark<'a> {
    coat: &'a Coat,
    size: usize,
    elapsed: Duration,
    motion: MotionMode,
}

impl<'a> WhaleMark<'a> {
    /// The largest mark that fits `cols` by `rows` cells, or `None` below the
    /// smallest (8 by 4). A single row has no room for a whale in dots: show
    /// [`whale_rgba`] as a picture there, or the name.
    #[must_use]
    pub fn for_area(coat: &'a Coat, cols: u16, rows: u16) -> Option<Self> {
        let size = MARKS.iter().rposition(|(_, art)| {
            let (w, h) = cells(art);
            w <= cols && h <= rows
        })?;
        Some(Self {
            coat,
            size,
            elapsed: Duration::ZERO,
            motion: MotionMode::Still,
        })
    }

    /// The host's clock, and whether the light may move.
    #[must_use]
    pub const fn clock(mut self, elapsed: Duration, motion: MotionMode) -> Self {
        self.elapsed = elapsed;
        self.motion = motion;
        self
    }

    /// Cells it takes.
    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        cells(MARKS[self.size].1)
    }
}

/// The logo as pixels, for a terminal that draws pictures: width, height and
/// rows of red, green, blue, alpha. It is at rest, in the coat's own inks run
/// together, with clear room above and below so that two cells of one row keep
/// its shape. `None` where the theme shows no hues.
///
/// Hand it to a terminal with [`PictureShelf::whale`](crate::PictureShelf::whale).
#[must_use]
pub fn whale_rgba(coat: &Coat) -> Option<(u16, u16, Vec<u8>)> {
    const TALL: usize = 85;
    let inks = [CoatInk::Sky, CoatInk::Blue, CoatInk::Deep].map(|ink| coat.color(ink));
    let [Some(sky), Some(blue), Some(deep)] = inks else {
        return None;
    };
    let (ice, foam) = (coat.color(CoatInk::Ice)?, coat.color(CoatInk::Foam)?);
    let (across, art) = MARKS[MARKS.len() - 1];
    let wide = art.first()?.len();
    let above = TALL.saturating_sub(art.len()) / 2;
    let scale = 48.0 / f32::from(across);
    let mut rgba = vec![0_u8; wide * TALL * 4];
    for (y, row) in art.iter().enumerate() {
        for (x, mark) in row.bytes().enumerate() {
            let Some(skin) = skin(char::from(mark)) else {
                continue;
            };
            let (fx, fy) = (x as f32 * scale - 24.0, y as f32 * scale - 21.5);
            let down = fx * 0.011 + fy * 0.014;
            let ink = match skin {
                Skin::Back => oklab_ramp(&[sky, blue, deep], 0.5 + down),
                Skin::Throat => mix_oklab(ice, foam, 0.4 + down),
                Skin::Pleat => deep,
            };
            let (r, g, b) = crate::color::resolvable_rgb(ink)?;
            let at = ((y + above) * wide + x) * 4;
            rgba[at..at + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    Some((u16::try_from(wide).ok()?, TALL as u16, rgba))
}

fn skin(mark: char) -> Option<Skin> {
    match mark {
        'b' => Some(Skin::Back),
        't' => Some(Skin::Throat),
        'p' => Some(Skin::Pleat),
        _ => None,
    }
}

fn cells(rows: &[&str]) -> (u16, u16) {
    let across = rows.first().map_or(0, |row| row.len());
    let up = |n: usize, per: usize| u16::try_from(n.div_ceil(per)).unwrap_or(u16::MAX);
    (up(across, 2), up(rows.len(), 4))
}

impl Paint for WhaleMark<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let (across, rows) = MARKS[self.size];
        let seconds = if self.motion.animates() {
            (self.elapsed.as_millis() % 600_000) as f32 / 1000.0
        } else {
            1.8
        };
        // In the lattice the shapes of work are drawn on: 48 across, centred.
        let scale = 48.0 / f32::from(across);
        let dots = dots::from_rows(rows, |mark, x, y| {
            let seed = seed_at(x, y);
            let (x, y) = (x as f32 * scale - 24.0, y as f32 * scale - 21.5);
            let (ink, _) = light_on(skin(mark)?, x, y, seed, seconds);
            self.coat.color(ink)
        });
        dots.paint(area, buf, theme, self.coat.plain(), 0.4);
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        self.size().1
    }
}

/// "codewhale" in dots, three to six rows tall, to stand beside the mark.
///
/// It is the logo's own typeface. Where it does not fit, and where a terminal
/// cannot draw dots, it is the word itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wordmark {
    ink: Option<Role>,
}

impl Wordmark {
    #[must_use]
    pub const fn new() -> Self {
        Self { ink: None }
    }

    /// Another ink than the text's own.
    #[must_use]
    pub const fn role(mut self, role: Role) -> Self {
        self.ink = Some(role);
        self
    }

    /// The size, in cells, of the largest wordmark that fits, or `None` when
    /// only the word will.
    #[must_use]
    pub fn fits(cols: u16, rows: u16) -> Option<(u16, u16)> {
        WORD.iter()
            .rev()
            .map(|(_, art)| cells(art))
            .find(|(w, h)| *w <= cols && *h <= rows)
    }

    fn style(self, theme: &Theme) -> Style {
        theme.fg(self.ink.unwrap_or(Role::Foreground))
    }
}

impl Paint for Wordmark {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let style = self.style(theme);
        let art = WORD.iter().rev().find(|(_, art)| {
            let (w, h) = cells(art);
            w <= area.width && h <= area.height
        });
        let (Some((_, rows)), false) = (art, theme.ascii()) else {
            let word = text::truncate("codewhale", usize::from(area.width), theme.ascii());
            buf.set_stringn(
                area.x,
                area.y,
                word,
                usize::from(area.width),
                style.add_modifier(Modifier::BOLD),
            );
            return;
        };
        let dots: Dots = dots::from_rows(rows, |_, _, _| None);
        dots.paint(area, buf, theme, style, 0.4);
    }

    fn height(&self, width: u16, theme: &Theme) -> u16 {
        if theme.ascii() {
            return 1;
        }
        Self::fits(width, u16::MAX).map_or(1, |(_, rows)| rows)
    }
}

/// The logo and the wordmark side by side, as large as the room allows, for a
/// page that is about Codewhale. Returns nothing it could not draw.
#[derive(Clone, Copy, Debug)]
pub struct Lockup<'a> {
    coat: &'a Coat,
    elapsed: Duration,
    motion: MotionMode,
}

impl<'a> Lockup<'a> {
    const GAP: u16 = 3;

    #[must_use]
    pub const fn new(coat: &'a Coat) -> Self {
        Self {
            coat,
            elapsed: Duration::ZERO,
            motion: MotionMode::Still,
        }
    }

    #[must_use]
    pub const fn clock(mut self, elapsed: Duration, motion: MotionMode) -> Self {
        self.elapsed = elapsed;
        self.motion = motion;
        self
    }

    /// The rectangles of the mark and the word, centred in `area`. Either is
    /// `None` when it does not fit.
    #[must_use]
    pub fn areas(&self, area: Rect) -> (Option<Rect>, Option<Rect>) {
        let place = |x: u16, y: u16, (width, height): (u16, u16)| Rect {
            x,
            y,
            width,
            height,
        };
        // The pair reads as one thing, so the largest mark that still leaves
        // room for a word beats a larger mark on its own. The word stops
        // growing at six rows, and so does the mark beside it.
        for rows in (4..=area.height.min(12)).rev() {
            let Some(mark) = WhaleMark::for_area(self.coat, area.width, rows) else {
                break;
            };
            let (mw, mh) = mark.size();
            let room = area.width.saturating_sub(mw + Self::GAP);
            // The word stands about half as tall as the mark.
            let tall = (mh / 2 + 1).max(3);
            let Some((ww, wh)) = Wordmark::fits(room, tall) else {
                continue;
            };
            let x = area.x + (area.width - mw - Self::GAP - ww) / 2;
            let y = area.y + (area.height - mh) / 2;
            let word = y + (f32::from(mh - wh) * 0.56).round() as u16;
            return (
                Some(place(x, y, (mw, mh))),
                Some(place(x + mw + Self::GAP, word, (ww, wh))),
            );
        }
        let mark = WhaleMark::for_area(self.coat, area.width, area.height).map(|mark| {
            let (w, h) = mark.size();
            place(
                area.x + (area.width - w) / 2,
                area.y + (area.height - h) / 2,
                (w, h),
            )
        });
        (mark, None)
    }
}

impl Paint for Lockup<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        match self.areas(area) {
            (Some(mark), word) => {
                if let Some(art) = WhaleMark::for_area(self.coat, mark.width, mark.height) {
                    art.clock(self.elapsed, self.motion).paint(mark, buf, theme);
                }
                if let Some(word) = word {
                    Wordmark::new().paint(word, buf, theme);
                }
            }
            (None, _) => Wordmark::new().paint(area, buf, theme),
        }
    }

    fn height(&self, width: u16, _theme: &Theme) -> u16 {
        self.areas(Rect::new(0, 0, width, 22))
            .0
            .map_or(1, |mark| mark.height)
    }
}
