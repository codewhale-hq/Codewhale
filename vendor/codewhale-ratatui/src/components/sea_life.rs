//! Who lives in the water, and how deep.
//!
//! Near the surface a school turns as one, a few fish keep to themselves, and
//! kelp stands on the ledge. Lower down jellyfish carry the pinks and violets,
//! and another whale passes a long way off. In the dark there are only little
//! lamps. So a person knows how full the context is without reading a number.
//!
//! It stays behind everything: it is faint, it fades out near words, and it is
//! never drawn on one. It owns no clock. Where it is comes from the host's time
//! alone.

use std::{f32::consts::TAU, time::Duration};

use ratatui::{buffer::Buffer, layout::Rect};

use crate::{
    Coat, CoatInk, Hue, MotionMode, Paint, Role, Theme, WhalePose,
    dots::{Ink, Lamps},
    light::{smooth, unit},
    sea::Words,
    space::{fract, hash},
    whale_body::{Bend, LATTICE},
};

type Shape = [(f32, f32)];

const FISH: [(f32, f32); 7] = [
    (2.0, 1.0),
    (3.0, 0.0),
    (4.0, 0.0),
    (5.0, 1.0),
    (6.0, 1.0),
    (3.0, 2.0),
    (4.0, 2.0),
];
const FISH_TAIL: [[(f32, f32); 3]; 4] = [
    [(0.0, 0.0), (0.0, 2.0), (1.0, 1.0)],
    [(0.0, 0.0), (1.0, 1.0), (1.0, 2.0)],
    [(1.0, 0.0), (0.0, 1.0), (1.0, 2.0)],
    [(1.0, 0.0), (1.0, 1.0), (0.0, 2.0)],
];
const MINNOW: [(f32, f32); 5] = [(2.0, 1.0), (3.0, 1.0), (4.0, 1.0), (3.0, 0.0), (3.0, 2.0)];
const MINNOW_TAIL: [[(f32, f32); 3]; 2] = [
    [(0.0, 0.0), (1.0, 1.0), (0.0, 2.0)],
    [(1.0, 0.0), (0.0, 1.0), (1.0, 2.0)],
];

/// The life of the water at one depth.
///
/// Paint it after the words and the [`Sea`](crate::Sea). [`Pier`](crate::Pier)
/// already does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeaLife {
    deep: f32,
    seconds: f32,
    presence: f32,
}

impl SeaLife {
    /// `deep` is how full the context is, `0.0..=1.0`.
    #[must_use]
    pub fn new(deep: f32) -> Self {
        Self {
            deep: unit(deep),
            seconds: 3.0,
            presence: 1.0,
        }
    }

    /// The host's clock. Reduced and still motion hold one composed moment.
    #[must_use]
    pub fn clock(self, elapsed: Duration, motion: MotionMode) -> Self {
        if motion.animates() {
            self.at(super::living_whale::seconds(elapsed))
        } else {
            self.at(3.0)
        }
    }

    pub(crate) const fn at(mut self, seconds: f32) -> Self {
        self.seconds = seconds;
        self
    }

    /// How much of it there is, `0.0..=1.0`, to bring it in and take it away.
    #[must_use]
    pub fn presence(mut self, presence: f32) -> Self {
        self.presence = unit(presence);
        self
    }

    pub(crate) fn paint_near(
        &self,
        area: Rect,
        buf: &mut Buffer,
        theme: &Theme,
        coat: &Coat,
        words: &Words,
    ) {
        if self.presence <= 0.02 || theme.ascii() || area.width < 24 || area.height < 8 {
            return;
        }
        let mut lamps = Lamps::new(area.width, area.height);
        self.swim(&mut lamps, theme, coat, area);
        lamps.paint(area, buf, theme, theme.fg(Role::Border), |x, y| {
            smooth(2.0, 9.0, words.distance(x, y))
        });
    }

    fn swim(&self, lamps: &mut Lamps, theme: &Theme, coat: &Coat, area: Rect) {
        let (t, deep) = (self.seconds, self.deep);
        let wide = f32::from(area.width) * 2.0;
        // Rows as they are on the screen this was drawn for.
        let tall = f32::from(area.height) * 4.0 / 112.0;
        let many = |n: usize| ((n as f32 * (wide / 240.0).clamp(0.4, 1.6)).round() as usize).max(1);
        let sunny = self.presence * (1.0 - smooth(0.24, 0.42, deep));
        let dusk = self.presence * smooth(0.14, 0.32, deep);
        let night = self.presence * smooth(0.5, 0.74, deep);
        let ink = |ink| coat.color(ink);
        if sunny > 0.02 {
            // A school that turns as one.
            let from = wide + 40.0 - (t * 11.0 + 40.0).rem_euclid(wide + 120.0);
            let row = (42.0 + 9.0 * (t * 0.33).sin()) * tall;
            for i in 0..many(13) {
                let n = i as f32;
                let (a, b) = (hash(n * 3.1), hash(n * 7.7));
                let at = (
                    from + a * 58.0 + 2.0 * (t * 0.9 + n).sin(),
                    row + (b - 0.5) * 34.0 * tall + 3.0 * (t * 0.7 + a * 5.0).sin(),
                );
                let tail = &MINNOW_TAIL[(t * 3.0 + n) as usize % 2];
                let k = sunny * (0.4 + 0.24 * b);
                fish(lamps, [&MINNOW, tail], at, Some(4.0), ink(CoatInk::Sky), k);
            }
        }
        let alone = sunny.max(dusk * (1.0 - night));
        if alone > 0.02 {
            for i in 0..many(4) {
                let n = i as f32;
                let right = i % 2 == 1;
                let pace = 5.0 + 3.0 * hash(n + 4.0);
                let way = if right { 1.0 } else { -1.0 };
                let at = (
                    (way * t * pace + hash(n * 5.1) * wide).rem_euclid(wide + 30.0) - 15.0,
                    (22.0 + hash(n * 2.7) * 58.0) * tall + 2.4 * (t * 0.5 + n * 2.0).sin(),
                );
                let tail = &FISH_TAIL[(t * 2.2 + n) as usize % 4];
                let flip = (!right).then_some(6.0);
                fish(
                    lamps,
                    [&FISH, tail],
                    at,
                    flip,
                    ink(CoatInk::Blue),
                    alone * 0.42,
                );
            }
        }
        if night > 0.02 {
            // Little lamps, where no light comes down.
            for i in 0..many(5) {
                let n = i as f32;
                let right = i % 2 == 1;
                let way = if right { 1.0 } else { -1.0 };
                let at = (
                    (way * t * (2.2 + hash(n)) + hash(n * 8.3) * wide).rem_euclid(wide + 20.0)
                        - 10.0,
                    (18.0 + hash(n * 4.9) * 66.0) * tall,
                );
                let tail = &FISH_TAIL[(t * 1.4 + n) as usize % 4];
                let flip = (!right).then_some(6.0);
                fish(
                    lamps,
                    [&FISH, tail],
                    at,
                    flip,
                    theme.color(Role::Border),
                    night * 0.75,
                );
                let lamp = if i % 3 == 0 {
                    theme.color(Role::Attention)
                } else {
                    ink(CoatInk::Foam)
                };
                let k = night * (0.7 + 0.3 * (t * 1.7 + n * 2.0).sin());
                let x = at.0 + if right { 5.0 } else { 1.0 };
                lamps.add(x, at.1 + 3.0, lamp, k, 1.0);
            }
        }
        let guest = dusk * (1.0 - smooth(0.72, 0.86, deep));
        if guest > 0.02 {
            another_whale(lamps, coat, (wide, tall), t, guest);
        }
        if dusk > 0.02 {
            const HOMES: [f32; 4] = [0.854, 0.742, 0.925, 0.667];
            for (i, home) in HOMES.into_iter().enumerate() {
                let n = i as f32;
                let x = home * wide + 5.0 * (t * 0.21 + n * 2.0).sin();
                let y = 88.0 - (t * (1.5 + 0.4 * n) + n * 27.0).rem_euclid(84.0);
                let hue = if matches!(i, 0 | 3) {
                    Hue::Magenta
                } else {
                    Hue::Violet
                };
                let near = if i < 2 { 0.62 } else { 0.45 };
                let k = dusk * near * smooth(2.0, 16.0, y) * (1.0 - smooth(74.0, 88.0, y));
                jellyfish(lamps, (x, y * tall), t, theme, hue, k, n * 0.27);
            }
            // What drifts down.
            for i in 0..many(22) {
                let n = i as f32;
                let x = hash(n * 1.9) * wide + 3.0 * (t * 0.3 + n).sin();
                let y = (hash(n * 6.1) * 100.0 + t * (1.1 + hash(n))).rem_euclid(96.0) + 4.0;
                let k = dusk * (0.12 + 0.2 * hash(n * 2.2));
                lamps.add(x, y * tall, ink(CoatInk::Ice), k, 0.0);
            }
        }
        if sunny > 0.02 {
            // What rises.
            const FROM: [f32; 7] = [0.817, 0.883, 0.25, 0.625, 0.85, 0.733, 0.942];
            for (i, from) in FROM.into_iter().enumerate() {
                let n = i as f32;
                let up = fract(t * 0.07 * (1.0 + hash(n + 20.0)) + hash(n + 40.0));
                let x = from * wide + 2.0 * (t + n).sin();
                let y = (108.0 - up * 104.0) * tall;
                lamps.add(x, y, ink(CoatInk::Ice), sunny * 0.5 * (1.0 - up), 0.0);
            }
            kelp(
                lamps,
                theme,
                (wide, f32::from(area.height) * 4.0),
                t,
                sunny,
                tall,
            );
        }
    }
}

/// One fish. `flip` is how wide it is when it swims to the left.
fn fish(
    lamps: &mut Lamps,
    parts: [&Shape; 2],
    (x, y): (f32, f32),
    flip: Option<f32>,
    ink: Ink,
    k: f32,
) {
    for (i, j) in parts.into_iter().flatten() {
        let i = flip.map_or(*i, |wide| wide - i);
        lamps.add(x + i, y + j, ink, k, 0.0);
    }
}

/// Another whale, a long way off, going one way and then the other.
fn another_whale(lamps: &mut Lamps, coat: &Coat, (wide, tall): (f32, f32), t: f32, k: f32) {
    const SIZE: f32 = 6.5;
    let way = t * 0.05 + 0.6;
    let (x, y) = (
        wide * 0.817 + 26.0 * way.sin(),
        56.0 * tall + 3.0 * (t * 0.4).sin(),
    );
    let pose = WhalePose::rest()
        .loose(0.4 + 0.06 * (t * 0.7).sin())
        .tail(30.0 * (t * 1.5).sin());
    let bend = Bend::new(pose.loose, pose.tail);
    let turned = (std::f32::consts::PI * smooth(-0.35, 0.35, -way.cos())).cos();
    for light in LATTICE.iter() {
        let (px, py) = bend.at(light);
        let ink = if matches!(light.skin, crate::coat::Skin::Back) {
            CoatInk::Blue
        } else {
            CoatInk::Ice
        };
        lamps.add(
            x + px * turned * SIZE,
            y + py * SIZE,
            coat.color(ink),
            k * 0.34,
            -1.0,
        );
    }
}

fn jellyfish(
    lamps: &mut Lamps,
    (x, y): (f32, f32),
    t: f32,
    theme: &Theme,
    hue: Hue,
    k: f32,
    seed: f32,
) {
    if k <= 0.02 {
        return;
    }
    let beat = fract(t / 3.6 + seed) * TAU;
    let shut = f32::from(u8::from((1.0 - beat.cos()) / 2.0 > 0.55));
    let glow = theme.hue_glow(hue, 0.0);
    let crown = theme.hue_glow(hue, 0.35);
    for (i, j) in [
        (2.0, 0.0),
        (3.0, 0.0),
        (4.0, 0.0),
        (5.0, 0.0),
        (1.0 + shut, 1.0),
        (6.0 - shut, 1.0),
    ] {
        lamps.add(x + i, y + j, crown, k, 0.5);
    }
    for i in 0..8 {
        let i = i as f32;
        if i >= shut && i < 8.0 - shut {
            lamps.add(x + i, y + 2.0, glow, k, 0.5);
        }
    }
    for j in 3..10 {
        let j = j as f32;
        let lag = (j - 2.0) * 0.45 + 0.75;
        let k = k * (1.0 - (j - 3.0) / 9.0);
        lamps.add(x + 2.0 + 0.9 * (beat - lag).sin(), y + j, glow, k, 0.5);
        lamps.add(
            x + 5.0 + 0.9 * (beat - lag - 0.8).sin(),
            y + j,
            glow,
            k,
            0.5,
        );
    }
}

/// Kelp on the ledge, as far down as light reaches.
fn kelp(lamps: &mut Lamps, theme: &Theme, (wide, floor): (f32, f32), t: f32, k: f32, tall: f32) {
    const STANDS: [(f32, f32, f32); 4] = [
        (0.804, 26.0, 0.2),
        (0.829, 36.0, 1.4),
        (0.858, 30.0, 2.6),
        (0.896, 20.0, 3.7),
    ];
    let leaf = theme.color(Role::Live);
    for (at, high, phase) in STANDS {
        let high = (high * tall.min(1.4)) as usize;
        for j in 0..high {
            let up = j as f32 / high.max(1) as f32;
            let sway = 5.0 * up * (t * 0.7 + phase - j as f32 * 0.13).sin();
            let (x, y) = (at * wide + sway, floor + 1.0 - j as f32);
            let k = k * (0.34 + 0.2 * up);
            lamps.add(x, y, leaf, k, 0.0);
            if j % 5 == 2 {
                let side = if j % 10 < 5 { 1.0 } else { -1.0 };
                lamps.add(x + side, y - 1.0, leaf, k * 0.9, 0.0);
                lamps.add(x + 2.0 * side, y - 2.0, leaf, k * 0.8, 0.0);
            }
        }
    }
}

impl Paint for SeaLife {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        let words = Words::near(area, buf, None);
        self.paint_near(area, buf, theme, &Coat::new(theme), &words);
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        20
    }
}
