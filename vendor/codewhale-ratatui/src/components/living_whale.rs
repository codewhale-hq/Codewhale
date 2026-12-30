//! The whale, alive.
//!
//! It is the logo, and it is loose: at rest it is curled into the exact mark,
//! and when it swims it lets go, bends and beats its tail. [`WhalePose`] is how
//! it holds itself, in the few numbers a movement is made of. It never lets go
//! so far that it stops being the logo and becomes a thin fish.
//!
//! [`LivingWhale`] fits one into any area. [`Pier`](crate::Pier) swims one
//! across a whole screen.

use std::{
    f32::consts::{PI, TAU},
    time::Duration,
};

use ratatui::{buffer::Buffer, layout::Rect};

use crate::{
    Coat, MotionMode, Paint, Theme,
    coat::light_on,
    dots::{Dots, Lamps},
    light::unit,
    space::Point,
    whale_body::{Bend, Body, LATTICE, Turn, room},
};

/// How the whale holds itself. The default is the logo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WhalePose {
    pub(crate) loose: f32,
    pub(crate) tail: f32,
    pub(crate) turn: Turn,
}

impl WhalePose {
    /// The most it lets go. Further than this it would not be the logo.
    pub const LOOSEST: f32 = 0.6;

    /// The logo.
    #[must_use]
    pub const fn rest() -> Self {
        Self {
            loose: 0.0,
            tail: 0.0,
            turn: Turn {
                roll: 0.0,
                yaw: 0.0,
                lean: 0.0,
            },
        }
    }

    /// How far it has let go: `0.0` is the logo, [`LOOSEST`](Self::LOOSEST) a
    /// long stroke, and a little under zero it is wound up tight.
    #[must_use]
    pub const fn loose(mut self, amount: f32) -> Self {
        self.loose = if amount.is_nan() {
            0.0
        } else {
            amount.clamp(-0.1, Self::LOOSEST)
        };
        self
    }

    /// The beat of its tail in degrees, up and down. A curled whale has none.
    #[must_use]
    pub const fn tail(mut self, degrees: f32) -> Self {
        self.tail = if degrees.is_nan() {
            0.0
        } else {
            degrees.clamp(-60.0, 60.0)
        };
        self
    }

    /// Head up, in degrees.
    #[must_use]
    pub const fn head_up(mut self, degrees: f32) -> Self {
        self.turn.roll = degrees.to_radians();
        self
    }

    /// Turned round, in degrees: at 180 it looks the other way.
    #[must_use]
    pub const fn turned(mut self, degrees: f32) -> Self {
        self.turn.yaw = degrees.to_radians();
        self
    }

    /// Leaning toward you, in degrees.
    #[must_use]
    pub const fn leaning(mut self, degrees: f32) -> Self {
        self.turn.lean = degrees.to_radians();
        self
    }

    /// At rest, `seconds` in: it breathes, and every nine seconds it stretches,
    /// lifts its tail and winds back up into the logo.
    #[must_use]
    pub fn resting(seconds: f32) -> Self {
        const EVERY: f32 = 9.2;
        const FROM: f32 = 5.4;
        const TO: f32 = 7.8;
        let at = seconds.rem_euclid(EVERY);
        let stretch = (PI * unit((at - FROM) / (TO - FROM))).sin().powi(2);
        Self::rest()
            .loose(0.025 + 0.025 * (seconds * 0.9).sin() + 0.34 * stretch)
            .tail(46.0 * stretch * ((at - FROM) * 4.6).sin())
    }

    /// Swimming, `seconds` in, side on.
    #[must_use]
    pub fn swimming(seconds: f32) -> Self {
        let stroke = stroke(seconds);
        Self::rest().loose(0.46 + 0.08 * stroke).tail(48.0 * stroke)
    }

    pub(crate) fn body(&self) -> Body {
        Body::new(self.loose, self.tail)
    }
}

/// Its tail, as it swims: `-1.0..=1.0`, a little over one stroke a second.
pub(crate) fn stroke(seconds: f32) -> f32 {
    (TAU * 1.35 * seconds).sin()
}

/// The host's clock as seconds for a movement that never ends. Wrapped long
/// before `f32` would lose the slow terms.
pub(crate) fn seconds(elapsed: Duration) -> f32 {
    (elapsed.as_millis() % 3_600_000) as f32 / 1000.0
}

/// One whale, as large as its area allows.
#[derive(Clone, Copy, Debug)]
pub struct LivingWhale<'a> {
    coat: &'a Coat,
    pose: WhalePose,
    elapsed: Duration,
    motion: MotionMode,
}

impl<'a> LivingWhale<'a> {
    /// The least room it reads in.
    pub const SMALLEST: (u16, u16) = (8, 4);
    /// Half its width in dots, from where it is drawn instead of added up.
    const DRAWN: f32 = 13.0;

    #[must_use]
    pub const fn new(coat: &'a Coat) -> Self {
        Self {
            coat,
            pose: WhalePose::rest(),
            elapsed: Duration::ZERO,
            motion: MotionMode::Still,
        }
    }

    #[must_use]
    pub const fn pose(mut self, pose: WhalePose) -> Self {
        self.pose = pose;
        self
    }

    /// The host's clock, for the light that passes over it. Reduced and still
    /// motion hold one composed moment.
    #[must_use]
    pub const fn clock(mut self, elapsed: Duration, motion: MotionMode) -> Self {
        self.elapsed = elapsed;
        self.motion = motion;
        self
    }
}

/// A whale too small to have a shape of its own: the logo's lights, bent, and
/// added up in the dots they fall on.
pub(crate) fn small(
    dots: &mut Dots,
    coat: &Coat,
    pose: &WhalePose,
    at: (f32, f32),
    size: f32,
    t: f32,
) {
    let bend = Bend::new(pose.loose, pose.tail);
    let turn = pose.turn;
    for light in LATTICE.iter() {
        let (x, y) = bend.at(light);
        let p = Point::new(x, y, 0.0)
            .roll(-turn.roll)
            .yaw(turn.yaw)
            .tilt(turn.lean);
        let (ink, strength) = light_on(light.skin, light.x, light.y, light.seed, t);
        dots.add(
            at.0 + p.x * size,
            at.1 + p.y * size,
            coat.color(ink),
            strength,
        );
    }
}

impl Paint for LivingWhale<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        if area.width < Self::SMALLEST.0 || area.height < Self::SMALLEST.1 {
            return;
        }
        let t = if self.motion.animates() {
            seconds(self.elapsed)
        } else {
            1.8
        };
        let (across, down) = (f32::from(area.width) * 2.0, f32::from(area.height) * 4.0);
        let [left, top, width, height] = room(self.pose.loose);
        // Turned on the page it needs as much room as it is long.
        let (sin, cos) = self.pose.turn.roll.abs().sin_cos();
        let (wide, tall) = (
            width * cos.abs() + height * sin,
            width * sin + height * cos.abs(),
        );
        let size = (across / wide).min(down / tall) * 0.98;
        let middle = (left + width / 2.0, top + height / 2.0);
        let (sin, cos) = self.pose.turn.roll.sin_cos();
        let (mx, my) = (
            middle.0 * self.pose.turn.yaw.cos() * cos + middle.1 * sin,
            middle.1 * cos - middle.0 * sin,
        );
        let at = (across / 2.0 - mx * size, down / 2.0 - my * size);
        if size < Self::DRAWN {
            let mut dots = Dots::new(area.width, area.height);
            small(&mut dots, self.coat, &self.pose, at, size, t);
            let threshold = (dots.mean() * 0.5).max(0.28);
            dots.paint(area, buf, theme, self.coat.plain(), threshold);
            return;
        }
        let mut lamps = Lamps::new(area.width, area.height);
        let at = (at.0 - 0.5, at.1 - 0.5);
        self.pose.body().draw(at, size, self.pose.turn, t, |lamp| {
            let ink = self.coat.color(lamp.ink);
            lamps.add(lamp.x, lamp.y, ink, lamp.strength, lamp.z);
        });
        lamps.paint(area, buf, theme, self.coat.plain(), |_, _| 1.0);
    }

    fn height(&self, width: u16, _theme: &Theme) -> u16 {
        let [_, _, wide, tall] = room(self.pose.loose);
        ((f32::from(width) * 2.0 * tall / wide / 4.0).ceil() as u16).max(Self::SMALLEST.1)
    }
}
