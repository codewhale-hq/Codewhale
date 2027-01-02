//! The twenty shapes of work: the whale's own dots, becoming what it is doing.
//!
//! Adapted from the desktop's `packages/ui/src/whale/living.ts` at
//! `codewhale-app` `9d0eff0f5`, which runs the same math on a graphics card.
//! The whale lets go of its curl and the logo's 1,059 dots turn into a shape:
//! lines being read, a ring going out, two strands being rewritten. A person
//! learns them the way they learn a friend's gestures, so every one also has
//! its word, and the word is always shown beside it.
//!
//! It is a pure function of the host's clock: no state, no randomness, and
//! nothing is drawn that the host did not report.

use std::{
    f32::consts::{PI, TAU},
    time::Duration,
};

use ratatui::{buffer::Buffer, layout::Rect};

use crate::{
    Coat, CoatInk, MotionMode, Paint, Theme, WhalePose,
    coat::light_on,
    dots::Dots,
    light::{smooth, unit},
    space::{Point, fract, hash, mix},
    whale_body::{Bend, LATTICE},
};

/// What Codewhale is doing, as the host reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorkKind {
    Thinking,
    #[default]
    Working,
    Reading,
    /// Searching the code.
    Searching,
    /// Searching the web.
    Looking,
    Browsing,
    Editing,
    Testing,
    Running,
    /// Using the computer.
    Computer,
    Remembering,
    Planning,
    /// Using a connector.
    Connecting,
    /// Working with agents. `count` says how many.
    Delegating,
    /// Making room in the context.
    Compacting,
    Writing,
    Asking,
    Approving,
    Offline,
    Done,
}

impl WorkKind {
    pub const ALL: [Self; 20] = [
        Self::Thinking,
        Self::Working,
        Self::Reading,
        Self::Searching,
        Self::Looking,
        Self::Browsing,
        Self::Editing,
        Self::Testing,
        Self::Running,
        Self::Computer,
        Self::Remembering,
        Self::Planning,
        Self::Connecting,
        Self::Delegating,
        Self::Compacting,
        Self::Writing,
        Self::Asking,
        Self::Approving,
        Self::Offline,
        Self::Done,
    ];

    /// The words that go beside it, in English.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Thinking => "Thinking",
            Self::Working => "Working",
            Self::Reading => "Reading files",
            Self::Searching => "Searching the code",
            Self::Looking => "Searching the web",
            Self::Browsing => "Browsing",
            Self::Editing => "Editing files",
            Self::Testing => "Running tests",
            Self::Running => "Running a command",
            Self::Computer => "Using the computer",
            Self::Remembering => "Remembering",
            Self::Planning => "Making a plan",
            Self::Connecting => "Using a connector",
            Self::Delegating => "Working with agents",
            Self::Compacting => "Making room",
            Self::Writing => "Writing",
            Self::Asking => "Asking you",
            Self::Approving => "Waiting for your OK",
            Self::Offline => "Reconnecting",
            Self::Done => "Finished",
        }
    }
}

/// The whale at work, in as few as 8 by 4 cells.
///
/// Paint it at up to [`WorkShape::FPS`] frames a second while it runs; it
/// changes a few dozen cells a frame. On ASCII terminals, and where there is
/// no room, show [`WorkKind::words`] alone.
#[derive(Clone, Copy, Debug)]
pub struct WorkShape<'a> {
    coat: &'a Coat,
    kind: WorkKind,
    rests: bool,
    count: u16,
    elapsed: Duration,
    since: Option<Duration>,
    motion: MotionMode,
    strength: f32,
}

impl<'a> WorkShape<'a> {
    /// The most frames a second it is worth painting at.
    pub const FPS: u16 = 15;
    /// The least room it reads in.
    pub const SMALLEST: (u16, u16) = (8, 4);

    #[must_use]
    pub const fn new(coat: &'a Coat, kind: WorkKind) -> Self {
        Self {
            coat,
            kind,
            rests: false,
            count: 1,
            elapsed: Duration::ZERO,
            since: None,
            motion: MotionMode::Still,
            strength: 1.0,
        }
    }

    /// Nothing is being done. It is the whale, at rest: see
    /// [`WhalePose::resting`].
    #[must_use]
    pub const fn resting(coat: &'a Coat) -> Self {
        let mut shape = Self::new(coat, WorkKind::Done);
        shape.rests = true;
        shape
    }

    /// How many things it is doing at once: files being read, agents out.
    #[must_use]
    pub const fn count(mut self, count: u16) -> Self {
        self.count = count;
        self
    }

    #[must_use]
    pub const fn clock(mut self, elapsed: Duration, motion: MotionMode) -> Self {
        self.elapsed = elapsed;
        self.motion = motion;
        self
    }

    /// How much of its light there is, `0.0..=1.0`: less when it is only
    /// company.
    #[must_use]
    pub const fn strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    /// How long this has been the shape. For the first moments it is still
    /// the whale, before its dots become the work, and in a long piece of
    /// work the whale comes back now and then.
    #[must_use]
    pub const fn since(mut self, since: Duration) -> Self {
        self.since = Some(since);
        self
    }
}

impl Paint for WorkShape<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        if area.width < Self::SMALLEST.0 || area.height < Self::SMALLEST.1 {
            return;
        }
        let moving = self.motion.animates();
        let t = if moving {
            super::living_whale::seconds(self.elapsed)
        } else {
            1.8
        };
        let since = self
            .since
            .filter(|_| moving)
            .map_or(f32::INFINITY, |since| since.as_secs_f32());
        let mut dots = Dots::new(area.width, area.height).dimmed(self.strength);
        let (across, down) = dots.size();
        let scale = across.min(down * 1.07) * 0.47;
        let knot = Knot::at(t);
        let visit = Visit::new(self.kind, since, t);
        let rest = self.rests.then(|| {
            let pose = if moving {
                WhalePose::resting(t)
            } else {
                WhalePose::rest()
            };
            Bend::new(pose.loose, pose.tail)
        });
        let mut bends: [Option<Bend>; Visit::STEPS + 1] = std::array::from_fn(|_| None);
        let lights = &*LATTICE;
        for (i, light) in lights.iter().enumerate() {
            let mut dot = work(self.kind, i, lights.len(), t, self.count, &knot);
            let whale = visit.share(i as f32 / lights.len() as f32);
            if whale > 0.0 {
                // It uncurls as it turns into the work, and as it comes back.
                let turning = (PI * whale).sin();
                let loose = turning.max(visit.stretch);
                let at = (loose * Visit::STEPS as f32).round() as usize;
                let (x, y) = match &rest {
                    Some(rest) => rest.at(light),
                    None => bends[at].get_or_insert_with(|| visit.bend(at, t)).at(light),
                };
                let (ink, strength) = light_on(light.skin, light.x, light.y, light.seed, t);
                let stray = turning * (light.seed - 0.5) * 0.5;
                dot.at = Point {
                    x: mix(dot.at.x, x, whale) + stray,
                    y: mix(dot.at.y, y, whale) - 0.6 * stray,
                    z: mix(dot.at.z, 0.0, whale),
                };
                dot.strength = mix(dot.strength, strength, whale);
                if whale > 0.5 {
                    dot.ink = ink;
                }
            }
            if dot.strength < 0.06 {
                continue;
            }
            let depth = 1.0 / (1.0 - 0.2 * dot.at.z);
            dots.add(
                across / 2.0 + dot.at.x * scale * depth,
                down / 2.0 + dot.at.y * scale * depth * 0.935,
                self.coat.color(dot.ink),
                dot.strength,
            );
        }
        // A small shape keeps its holes by asking more of each dot.
        let share = if area.width < 9 { 0.62 } else { 0.34 };
        let threshold = (dots.mean() * share).max(0.28);
        dots.paint(area, buf, theme, self.coat.plain(), threshold);
    }

    fn height(&self, _width: u16, _theme: &Theme) -> u16 {
        Self::SMALLEST.1
    }
}

/// When the whale itself is there: for the first moments of a piece of work,
/// now and then in a long one, and at the end.
#[derive(Clone, Copy, Debug)]
struct Visit {
    kind: WorkKind,
    since: f32,
    /// How far through a round of thinking, or of any other long work, it is.
    lap: f32,
    /// How far it has let go while it is here, `0.0..=1.0`.
    stretch: f32,
}

impl Visit {
    /// Steps between curled up and let go.
    const STEPS: usize = 20;

    fn new(kind: WorkKind, since: f32, t: f32) -> Self {
        let lap = match kind {
            // A little way in, so the first visit is short.
            WorkKind::Thinking => since / 6.8 + 0.12,
            _ => fract(t / 15.0 + 0.3),
        };
        let bump =
            |from: f32, to: f32, at: f32| (PI * unit((at - from) / (to - from))).sin().powi(2);
        let stretch = match kind {
            WorkKind::Done => bump(0.7, 2.0, since),
            WorkKind::Thinking if since.is_finite() => 0.7 * bump(-0.06, 0.24, fract(lap)),
            _ if since.is_finite() => 0.8 * bump(0.79, 0.97, lap),
            _ => 0.0,
        };
        Self {
            kind,
            since,
            lap,
            stretch,
        }
    }

    /// How much of the light `u` of the way along the whale belongs to it.
    fn share(&self, u: f32) -> f32 {
        if self.kind == WorkKind::Done {
            return 1.0;
        }
        if !self.since.is_finite() {
            return 0.0;
        }
        if self.kind == WorkKind::Thinking {
            let at = fract(self.lap) - 0.1 * u;
            return (1.0 - smooth(0.2, 0.28, at)).max(smooth(0.86, 0.94, at));
        }
        let comes_in = 1.0 - smooth(0.5, 0.8, self.since - 0.16 * fract(u * 3.0));
        let waits = matches!(
            self.kind,
            WorkKind::Asking | WorkKind::Approving | WorkKind::Offline
        );
        if waits {
            return comes_in;
        }
        let at = self.lap - 0.02 * fract(u * 7.0);
        comes_in.max(smooth(0.79, 0.81, at) * (1.0 - smooth(0.95, 0.97, at)))
    }

    fn bend(&self, step: usize, t: f32) -> Bend {
        let loose = step as f32 / Self::STEPS as f32;
        Bend::new(0.4 * loose, 50.0 * loose * (t * 7.0).sin())
    }
}

/// The slow turn the loop of thinking makes.
fn posed(p: Point, t: f32) -> Point {
    p.roll(t * 0.45)
        .yaw(0.6 * (t * 0.6).sin())
        .tilt(0.2 + 0.25 * (t * 0.47 + 1.0).sin())
}

#[derive(Clone, Copy, Debug)]
struct Dot {
    at: Point,
    ink: CoatInk,
    strength: f32,
}

/// The loop thinking winds along, sampled once a frame so its far strands can
/// be hidden behind its near ones.
struct Knot {
    beads: [Point; 40],
}

impl Knot {
    const TUBE: f32 = 0.21;

    fn at(t: f32) -> Self {
        let mut beads = [Point::new(0.0, 0.0, 0.0); 40];
        for (i, bead) in beads.iter_mut().enumerate() {
            *bead = posed(strand(i as f32 / 40.0 * TAU), t);
        }
        Self { beads }
    }

    fn clear(&self, p: Point) -> f32 {
        self.beads
            .iter()
            .filter(|bead| bead.z - p.z > Self::TUBE * 0.75)
            .map(|bead| {
                let away = (bead.x - p.x).hypot(bead.y - p.y);
                smooth(Self::TUBE * 1.02, Self::TUBE * 1.3, away)
            })
            .fold(1.0, f32::min)
    }
}

fn strand(a: f32) -> Point {
    Point::new(0.84 * a.sin(), 0.56 * (2.0 * a).sin(), 0.34 * a.cos())
}

/// One dot of a kind of work: `living.ts` `work()`.
#[allow(clippy::too_many_lines)]
fn work(kind: WorkKind, i: usize, n: usize, t: f32, count: u16, knot: &Knot) -> Dot {
    let k = if kind == WorkKind::Delegating {
        1
    } else {
        usize::from(count.clamp(1, 9))
    };
    let (lobe, qi, m) = (i % k, i / k, (n / k).max(1));
    let q = qi as f32;
    let u = (q / m as f32).min(0.99999);
    let band = (u * 3.0).floor();
    let f = fract(u * 3.0);
    let lane = band - 1.0;
    let gap = 0.05;
    let scatter = fract(q * 0.618_034);
    let (h1, spin) = (hash(q + 3.0), hash(q + 7.0) * TAU);
    let ball = (1.0 - 2.0 * h1).acos();
    let o = Point::new(ball.sin() * spin.cos(), ball.cos(), ball.sin() * spin.sin());
    let third = |a: CoatInk, b: CoatInk, c: CoatInk| {
        if band < 0.5 {
            a
        } else if band < 1.5 {
            b
        } else {
            c
        }
    };
    // Every `parts`th dot of a shape made of `parts` strands, and how far
    // along its strand it is.
    let part = |parts: usize| {
        (
            qi % parts,
            (qi / parts) as f32 / ((m / parts).max(1)) as f32,
        )
    };
    let mut ink = third(CoatInk::Blue, CoatInk::Sky, CoatInk::Foam);
    let (mut glow, mut fade) = (0.0_f32, 1.0_f32);
    let mut solid = None;
    let mut p = match kind {
        WorkKind::Thinking => {
            let angle = (q + 0.5) / m as f32 * TAU;
            let (s, c) = (scatter * TAU).sin_cos();
            let (at, ahead) = (strand(angle), strand(angle + 0.02));
            let go = Point::new(ahead.x - at.x, ahead.y - at.y, ahead.z - at.z).unit();
            let side = go.cross(Point::new(0.21, 0.34, 0.92)).unit();
            let up = go.cross(side);
            let out = Point::new(
                c * side.x + s * up.x,
                c * side.y + s * up.y,
                c * side.z + s * up.z,
            );
            let normal = posed(out, t);
            let p = posed(
                Point::new(
                    at.x + Knot::TUBE * out.x,
                    at.y + Knot::TUBE * out.y,
                    at.z + Knot::TUBE * out.z,
                ),
                t,
            );
            let lit = unit(normal.dot(Point::new(-0.4, -0.7, 0.6).unit()));
            let glide = 0.5 + 0.5 * (angle - t * 1.5).cos();
            ink = if glide * lit > 0.62 && lit <= 0.84 {
                CoatInk::Foam
            } else if lit > 0.84 {
                CoatInk::Ice
            } else if lit > 0.52 {
                CoatInk::Sky
            } else if lit > 0.14 {
                CoatInk::Blue
            } else {
                CoatInk::Deep
            };
            solid = Some(knot.clear(p) * smooth(0.0, 0.22, normal.z) * (0.8 + 0.2 * lit));
            p
        }
        WorkKind::Reading => {
            let (row, s) = part(4);
            let (r, x) = (row as f32, s * 2.0 - 1.0);
            let away = r + s - (fract(t * 0.17) * 4.8 - 0.3);
            glow = (-away * away * 6.0).exp();
            ink = [CoatInk::Blue, CoatInk::Sky, CoatInk::Sky, CoatInk::Foam][row];
            let wave = (x * 5.2 + r * 1.3 - t * 1.1).sin();
            Point::new(
                0.95 * x,
                -0.6 + 0.4 * r + (0.09 + 0.05 * glow) * wave,
                0.3 * (x * 2.6 + r - t * 0.6).cos(),
            )
            .tilt(-0.3)
        }
        WorkKind::Searching => {
            let p = if scatter < 0.06 {
                glow = 1.0;
                o.times(0.1)
            } else {
                let (ring, s) = part(4);
                let age = fract(ring as f32 / 4.0 + t * 0.24);
                let (sin, cos) = (s * TAU).sin_cos();
                let r = 0.1 + 0.88 * age;
                fade = smooth(0.0, 0.12, age) * (1.0 - age).powf(0.7);
                glow = 1.0 - smooth(0.0, 0.4, age);
                ink = if age < 0.55 {
                    CoatInk::Sky
                } else {
                    CoatInk::Foam
                };
                Point::new(r * cos, r * sin, 0.16 * (age * PI).sin())
            };
            p.tilt(0.95).yaw(0.2 * (t * 0.27).sin())
        }
        WorkKind::Looking => {
            let p = if scatter < 0.56 {
                let y = ((h1 * 5.0).floor() - 2.0) * 0.36;
                let r = (1.0 - y * y).max(0.0).sqrt();
                fade = 0.5;
                Point::new(r * spin.cos(), y, r * spin.sin())
            } else {
                let y = 0.84 * (t * 0.9).sin() + 0.045 * (h1 - 0.5);
                let r = (1.0 - y * y).max(0.0).sqrt() * 1.05;
                glow = 1.0;
                Point::new(r * spin.cos(), y * 1.05, r * spin.sin())
            };
            let p = p.times(0.86).tilt(0.36).roll(0.3);
            ink = CoatInk::Blue;
            fade *= smooth(-0.5, 0.3, p.z);
            p
        }
        WorkKind::Browsing => {
            let (hoop, s) = part(4);
            let angle = s * TAU;
            let (sin, cos) = angle.sin_cos();
            let p = if hoop < 3 {
                Point::new(cos, sin, 0.0).yaw(hoop as f32 * PI / 3.0 + t * 0.45)
            } else {
                glow = (-4.0 * fract((t * 0.9 - angle) / TAU)).exp();
                Point::new(cos, 0.0, sin).yaw(t * 0.45)
            };
            ink = [CoatInk::Blue, CoatInk::Sky, CoatInk::Sky, CoatInk::Foam][hoop];
            p.times(0.9).tilt(0.42).roll(0.3)
        }
        WorkKind::Editing => {
            let (side, s) = part(2);
            let at = fract(t * 0.2) * 1.3 - 0.15;
            let done = smooth(-0.03, 0.03, at - s);
            let away = (s - at) * 9.0;
            let angle = s * TAU * 1.35 + t * 0.55 + side as f32 * PI;
            if side == 1 {
                glow = (-away * away).exp();
                fade = mix(0.1, 1.0, done);
                ink = CoatInk::Foam;
            } else {
                fade = mix(0.9, 0.12, done);
                ink = CoatInk::Coral;
            }
            Point::new(
                1.84 * s - 0.92 + 0.035 * (o.x - 0.2),
                0.5 * angle.cos() + 0.035 * (o.y - 0.2),
                0.5 * angle.sin() + 0.035 * (o.z - 0.2),
            )
            .tilt(0.2)
            .roll(-0.32)
        }
        WorkKind::Writing => {
            let behind = fract(fract(t * 0.24) - f);
            let angle = f * TAU * 4.0;
            glow = (-13.0 * behind).exp();
            fade = 0.16 + 0.84 * (-1.5 * behind).exp();
            Point::new(
                1.62 * f - 0.81 - 0.2 * angle.sin(),
                0.4 * angle.cos() * (0.75 + 0.25 * (f * 9.0).sin()) + lane * gap * 0.8,
                0.22 * angle.sin(),
            )
            .yaw(0.24 * (t * 0.29).sin())
            .tilt(-0.2)
            .roll(-0.12)
        }
        WorkKind::Testing => {
            let bead = fract(t * 0.26) * 2.7 - 1.35;
            let p = if scatter < 0.2 {
                let r = 0.17 + 0.02 * (t * 5.0).sin();
                glow = 1.0;
                fade = 1.0 - smooth(1.0, 1.3, bead.abs());
                Point::new(bead + r * o.x, 0.06 * (t * 2.6).sin() + r * o.y, r * o.z)
            } else {
                let at = lane * 0.62;
                let away = (bead - at) * 4.2;
                let angle = f * TAU;
                glow = (-away * away).exp();
                fade = 0.72;
                let r = 0.62 + 0.08 * glow;
                Point::new(
                    at + 0.05 * (h1 - 0.5) + 0.05 * (angle * 2.0 + t * 1.4).sin(),
                    r * angle.cos(),
                    r * angle.sin(),
                )
            };
            p.yaw(0.72 + 0.12 * (t * 0.3).sin()).tilt(-0.22)
        }
        WorkKind::Running => {
            let age = fract(band / 3.0 + t * 0.36);
            let y = f * 2.0 - 1.0;
            fade = smooth(0.0, 0.12, age) * (1.0 - age * age);
            glow = 1.0 - smooth(0.02, 0.3, age);
            ink = if age < 0.35 {
                CoatInk::Sky
            } else if age < 0.7 {
                CoatInk::Blue
            } else {
                CoatInk::Foam
            };
            Point::new(
                0.62 - 1.2 * age - 0.5 * y * y * (0.5 + age),
                0.86 * y * (0.35 + 0.65 * age),
                0.16 * (y * 3.0).cos() - 0.4 * age,
            )
            .yaw(-0.3 + 0.12 * (t * 0.37).sin())
        }
        WorkKind::Computer => {
            let beat = t * 0.42;
            let (step, now) = (beat.floor(), fract(beat));
            let go = smooth(0.0, 0.5, now);
            let since = (now - 0.5) * 2.0;
            let place = |shift: f32, wide: f32| {
                mix(hash(step + shift) - 0.5, hash(step + shift + 1.0) - 0.5, go) * wide
            };
            let (cx, cy) = (place(0.0, 1.2), place(31.0, 0.7));
            let p = if scatter < 0.62 {
                let (sin, cos) = (u * TAU).sin_cos();
                let square = |v: f32| v.signum() * v.abs().powf(0.34);
                let inset = 1.0 - gap * 0.9 * (h1 * 2.0).floor();
                ink = if h1 < 0.5 {
                    CoatInk::Blue
                } else {
                    CoatInk::Sky
                };
                fade = 0.75;
                Point::new(square(cos) * 0.94 * inset, square(sin) * 0.64 * inset, 0.0)
            } else if scatter < 0.78 {
                glow = 1.0;
                Point::new(cx + 0.1 * o.x, cy + 0.1 * o.y, 0.16 + 0.1 * o.z)
            } else {
                let ring = since.max(0.0) * 0.4;
                ink = CoatInk::Foam;
                fade = if since > 0.0 { 1.0 - since } else { 0.0 };
                Point::new(cx + ring * spin.cos(), cy + ring * spin.sin(), 0.08)
            };
            p.yaw(0.38 * (t * 0.4).sin()).tilt(0.2)
        }
        WorkKind::Remembering => {
            let angle = f * TAU * 2.4 - t * 0.18;
            let away = (f - (1.0 - fract(t * 0.26))) * 7.0;
            let r = 0.1 * 9.4_f32.powf(f) * (1.0 + lane * gap);
            glow = (-away * away).exp();
            Point::new(r * angle.cos(), r * angle.sin(), 0.5 * (1.0 - f) - 0.25)
                .yaw(0.4 * (t * 0.31).sin())
                .tilt(0.5)
        }
        WorkKind::Planning => {
            const HEIGHT: [f32; 4] = [0.46, -0.12, 0.2, -0.52];
            let step = qi % 4;
            let lead = (t * 0.8).rem_euclid(5.0) - 0.5;
            let stone = |i: usize| {
                Point::new(
                    -0.78 + 0.52 * i as f32,
                    HEIGHT[i],
                    0.2 * (i as f32 * 2.1).sin(),
                )
            };
            let (at, to) = (stone(step), stone((step + 1).min(3)));
            let p = if scatter < 0.66 {
                let away = (step as f32 - lead) * 1.7;
                glow = (-away * away).exp();
                ink = if step < 2 {
                    CoatInk::Blue
                } else {
                    CoatInk::Sky
                };
                fade = 0.85;
                let r = 0.15 + 0.05 * glow;
                Point::new(at.x + r * o.x, at.y + r * o.y, at.z + r * o.z)
            } else {
                ink = CoatInk::Foam;
                fade = 0.5;
                Point::new(
                    mix(at.x, to.x, h1),
                    mix(at.y, to.y, h1),
                    mix(at.z, to.z, h1),
                )
            };
            p.yaw(0.34 * (t * 0.33).sin())
        }
        WorkKind::Connecting => {
            let (side, s) = part(2);
            let angle = s * TAU;
            let head = fract(t * 0.3) * 2.0;
            let r = 0.56 * (1.0 + gap * (h1 - 0.5) * 1.6);
            let run = fract((head * TAU - angle) / TAU);
            glow = if (side == 0) == (head < 1.0) {
                (-5.0 * run).exp()
            } else {
                0.0
            };
            let p = if side == 0 {
                ink = CoatInk::Blue;
                Point::new(r * angle.cos() - 0.34, r * angle.sin(), 0.0)
            } else {
                ink = CoatInk::Foam;
                Point::new(0.34 - r * angle.cos(), 0.0, r * angle.sin())
            };
            p.yaw(0.5 + 0.2 * (t * 0.33).sin()).tilt(0.55).roll(-0.2)
        }
        WorkKind::Delegating => {
            let helpers = usize::from(count.clamp(1, 5));
            let share = fract(i as f32 * 0.618_034);
            if share < 0.34 {
                ink = CoatInk::Blue;
                glow = 0.5 * smooth(0.2, 1.0, o.z);
                o.times(0.27)
            } else {
                let p = if share < 0.52 {
                    ink = CoatInk::Sky;
                    fade = 0.45;
                    Point::new(0.82 * spin.cos(), 0.82 * spin.sin(), 0.0)
                } else {
                    let angle = TAU * (i % helpers) as f32 / helpers as f32 + t * 0.5;
                    ink = CoatInk::Foam;
                    glow = 0.5 * smooth(0.5, 1.0, o.z);
                    Point::new(
                        0.82 * angle.cos() + 0.17 * o.x,
                        0.82 * angle.sin() + 0.17 * o.y,
                        0.17 * o.z,
                    )
                };
                p.tilt(1.05).roll(0.24)
            }
        }
        WorkKind::Compacting => {
            let squeeze = smooth(0.1, 0.9, 0.5 - 0.5 * (t * 1.05).cos());
            let angle = u * TAU * 5.0 + t * 0.3;
            let r = mix(0.46, 0.74, squeeze);
            glow = 0.5 * squeeze;
            ink = third(CoatInk::Blue, CoatInk::Sky, CoatInk::Foam);
            Point::new(
                r * angle.cos(),
                (u * 2.0 - 1.0) * mix(0.92, 0.2, squeeze),
                r * angle.sin(),
            )
            .tilt(0.4)
            .roll(0.18)
        }
        WorkKind::Asking => {
            let p = if scatter < 0.14 {
                glow = 1.0;
                Point::new(0.13 * o.x, 0.78 + 0.13 * o.y, 0.13 * o.z)
            } else {
                let (e, s) = (f / 0.76, (f - 0.76) / 0.24);
                let r = 0.46 * (1.0 + lane * gap * 1.6);
                let hook = |a: f32| (r * a.cos(), r * a.sin() - 0.4);
                let (x, y) = if e < 1.0 {
                    hook(PI * (1.0 + 1.3 * e))
                } else {
                    let ((ex, ey), lx) = (hook(PI * 2.3), lane * gap * 0.7);
                    let x = mix(mix(ex, lx, s), lx, s);
                    (x, mix(mix(ey, 0.1, s), mix(0.1, 0.46, s), s))
                };
                Point::new(x, y, 0.34 * (f * PI).cos())
            };
            p.yaw(-0.3 + 0.22 * (t * 0.5).sin())
        }
        WorkKind::Approving => {
            let p = if scatter < 0.24 {
                glow = 1.0;
                let bob = 0.03 * (t * 1.3).sin();
                Point::new(0.12 + 0.21 * o.x, bob + 0.21 * o.y, 0.21 * o.z)
            } else {
                let (half, x) = part(2);
                let side = if half == 0 { -1.0 } else { 1.0 };
                let rib = (h1 * 3.0).floor() / 2.0;
                ink = if half == 0 {
                    CoatInk::Blue
                } else {
                    CoatInk::Foam
                };
                fade = 1.0 - 0.35 * rib;
                let bow = (PI * x.powf(0.8)).sin().max(0.0).powf(0.7);
                let p = Point::new(1.7 * x, side * (0.5 - 0.22 * rib) * bow, 0.4 * rib - 0.2)
                    .roll(side * (0.36 + 0.05 * (t * 0.9).sin()));
                Point { x: p.x - 0.86, ..p }
            };
            p.yaw(0.3 * (t * 0.4).sin()).tilt(0.1).roll(-0.16)
        }
        WorkKind::Offline => {
            let (half, s) = part(2);
            let side = if half == 0 { -1.0 } else { 1.0 };
            glow = smooth(0.88, 1.0, s) * (0.5 + 0.5 * (t * 1.6).sin());
            ink = if half == 0 {
                CoatInk::Blue
            } else {
                CoatInk::Lavender
            };
            fade = 0.85;
            let slack = (s * 4.4 + side * 0.7 + t * 0.5).sin() * (1.0 - 0.4 * s);
            Point::new(
                side * (0.92 - 0.66 * s),
                0.26 * slack + ((h1 * 3.0).floor() - 1.0) * gap,
                0.3 * (s * 3.0).cos(),
            )
        }
        WorkKind::Working | WorkKind::Done => {
            let out = f.powf(0.7);
            let angle = band * TAU / 3.0 + out * 3.9 - t * 0.85;
            let r = 0.12 + 0.84 * out;
            let crest = 1.0 - fract(f + t * 0.4);
            glow = (-22.0 * crest * crest).exp();
            fade = smooth(0.0, 0.1, f) * (1.0 - 0.55 * f);
            let lift = 0.34 * (1.0 - out).powi(2) - 0.1 + 0.05 * (angle * 2.0 + t).sin();
            Point::new(r * angle.cos(), r * angle.sin(), lift)
                .tilt(0.72)
                .roll(0.2)
        }
    };
    let strength = solid.unwrap_or_else(|| {
        let near = unit(0.55 + 0.62 * p.z);
        if glow > 0.55 {
            ink = CoatInk::Ice;
        }
        fade * mix(mix(0.34, 0.96, near), 1.0, unit(glow))
    });
    if k > 1 {
        let around = TAU * lobe as f32 / k as f32 + t * 0.2;
        let d = 1.0 + 0.5 * (k as f32 - 1.0);
        p = Point::new(
            p.x / d + 0.5 * around.cos(),
            p.y / d + 0.35 * around.sin(),
            p.z / d + 0.225 * around.sin(),
        )
        .times(0.84);
    }
    Dot {
        at: p,
        ink,
        strength,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_begins_as_the_whale_and_becomes_the_work() {
        for kind in WorkKind::ALL {
            let share = |since| {
                let visit = Visit::new(kind, since, since);
                (0..10).map(|i| visit.share(i as f32 / 10.0)).sum::<f32>() / 10.0
            };
            assert!(share(0.1) > 0.99, "{kind:?} comes in as the whale");
            let later = share(3.0);
            if kind == WorkKind::Done {
                assert_eq!(later, 1.0, "and at the end it stays");
            } else {
                assert!(later < 0.01, "{kind:?} is the work by then: {later}");
            }
        }
    }

    #[test]
    fn every_dot_of_every_shape_is_a_real_place_at_every_hour() {
        for t in [0.0, 1.8, 61.0, 3_599.9] {
            let knot = Knot::at(t);
            for kind in WorkKind::ALL {
                for count in [0, 1, 4, 200] {
                    for i in (0..LATTICE.len()).step_by(7) {
                        let dot = work(kind, i, LATTICE.len(), t, count, &knot);
                        let p = dot.at;
                        assert!(
                            [p.x, p.y, p.z, dot.strength].iter().all(|n| n.is_finite())
                                && p.dot(p) < 6.0,
                            "{kind:?} x{count} at {t}: {p:?}"
                        );
                    }
                }
            }
        }
    }
}
