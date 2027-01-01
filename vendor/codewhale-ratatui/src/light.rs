//! Where the light is.
//!
//! A terminal cell can say three things: its ground, its ink and its glyph.
//! People take in the ground first, over the widest area and at the edge of
//! sight, long before they read a word. So the ground gets one job here: to
//! say **how much light reaches this cell**, from `0.0` (the deep) to `1.0`
//! (the surface). Everything that feels like depth comes from that number,
//! and nothing else is allowed to use it.
//!
//! A [`LightField`] is that number for every cell of a frame. It is made of a
//! few things a person can name:
//!
//! - where you are: under the water, which is where every screen is unless a
//!   [`Pier`](crate::Pier) says you are standing on one;
//! - how full the context is: the fuller it is, the less light gets down;
//! - the [`Surface`]: which edge the bar is on;
//! - [`Light`]s: places the light has come to because they need the person;
//! - [`dusk`](LightField::dusk): what sits behind an open panel.
//!
//! Light always comes from above, wherever the bar is.
//!
//! It holds no colors and paints nothing. [`Sea`](crate::Sea) turns levels
//! into water, and `Sea::pour` finishes a frame with them.

use ratatui::layout::Rect;

use crate::{
    WorkbarPlacement,
    sight::{Shine, Sight},
};

/// Which edge of the frame the bar is on, and how much of it the bar takes.
///
/// On top it is in the air and the brightest thing on the page. At a side it is
/// glass with the water behind it. At the bottom it is part of the ledge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Surface {
    /// No bar.
    #[default]
    Open,
    /// The bar is this many rows at the top.
    Above(u16),
    /// The bar is this many rows at the bottom.
    Below(u16),
    /// The bar is this many columns at the left.
    Left(u16),
    /// The bar is this many columns at the right.
    Right(u16),
}

impl Surface {
    /// The surface for a bar `thickness` cells deep at `placement`.
    #[must_use]
    pub const fn at(placement: WorkbarPlacement, thickness: u16) -> Self {
        if thickness == 0 {
            return Self::Open;
        }
        match placement {
            WorkbarPlacement::Top => Self::Above(thickness),
            WorkbarPlacement::Bottom => Self::Below(thickness),
            WorkbarPlacement::Left => Self::Left(thickness),
            WorkbarPlacement::Right => Self::Right(thickness),
            WorkbarPlacement::Off => Self::Open,
        }
    }

    /// The cells of `frame` the bar takes.
    #[must_use]
    pub fn bar(self, frame: Rect) -> Rect {
        match self {
            Self::Open => Rect { height: 0, ..frame },
            Self::Above(n) => Rect {
                height: n.min(frame.height),
                ..frame
            },
            Self::Below(n) => {
                let height = n.min(frame.height);
                Rect {
                    y: frame.bottom() - height,
                    height,
                    ..frame
                }
            }
            Self::Left(n) => Rect {
                width: n.min(frame.width),
                ..frame
            },
            Self::Right(n) => {
                let width = n.min(frame.width);
                Rect {
                    x: frame.right() - width,
                    width,
                    ..frame
                }
            }
        }
    }
}

/// How light falls across the thing it has come to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LightFall {
    /// A request: brightest along its top, sinking to plain glass.
    #[default]
    Down,
    /// A row: brightest at its name on the left, fading along it.
    Along,
    /// The same from the right: an edge of the screen at that side.
    Back,
    /// The same all over: a tab, a button under the pointer.
    Even,
}

/// Light that has come to one place because it needs the person.
///
/// This is brightness, not a color. People catch brightness at the edge of
/// sight and miss color there, so a request is found without being looked
/// for. While any light is shining the rest of the water dims a little, which
/// is most of the effect. Use one at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub area: Rect,
    /// How strong the light is at its brightest, `0.0..=1.0`.
    pub strength: f32,
    pub fall: LightFall,
    /// Whether the water around it brightens too.
    pub spills: bool,
}

impl Light {
    /// A request that needs an answer.
    #[must_use]
    pub const fn request(area: Rect) -> Self {
        Self {
            area,
            strength: 0.5,
            fall: LightFall::Down,
            spills: true,
        }
    }

    /// A row that needs the person, in a list of rows that don't.
    #[must_use]
    pub const fn row(area: Rect) -> Self {
        Self {
            area,
            strength: 0.72,
            fall: LightFall::Along,
            spills: false,
        }
    }

    /// Something under the pointer.
    #[must_use]
    pub const fn hover(area: Rect) -> Self {
        Self {
            area,
            strength: 0.16,
            fall: LightFall::Even,
            spills: false,
        }
    }

    #[must_use]
    pub const fn strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    /// How much of the beam lies on this cell, `0.0` outside the area.
    #[must_use]
    pub fn beam(&self, x: u16, y: u16) -> f32 {
        let a = self.area;
        if !a.contains((x, y).into()) {
            return 0.0;
        }
        let k = unit(self.strength);
        match self.fall {
            LightFall::Even => k,
            LightFall::Down => {
                let v = along(y - a.y, a.height);
                k * (1.0 - 0.94 * smooth(0.0, 0.8, v))
            }
            LightFall::Along | LightFall::Back => {
                let u = along(x - a.x, a.width);
                let u = if self.fall == LightFall::Back {
                    1.0 - u
                } else {
                    u
                };
                k * (1.0 - 0.86 * smooth(0.12, 0.72, u))
            }
        }
    }

    /// How lit the water is around it.
    fn spill(&self, x: u16, y: u16, peak: f32) -> f32 {
        let a = self.area;
        if !self.spills || a.is_empty() {
            return 0.0;
        }
        let ox = outside(x, a.x, a.right());
        let oy = outside(y, a.y, a.bottom());
        if ox > 26.0 || oy > 9.0 {
            return 0.0;
        }
        let near = (-(ox / 7.0).powi(2) - (oy / 2.2).powi(2)).exp();
        let sink = 1.0 - 0.52 * along(y.saturating_sub(a.y), a.height);
        let edge = if ox > 0.0 || oy > 0.0 { 0.72 } else { 1.0 };
        peak * sink * edge * near
    }
}

/// How much light reaches every cell of a frame. See the [module](self).
#[derive(Clone, Debug, PartialEq)]
pub struct LightField {
    frame: Rect,
    surface: Surface,
    sight: Sight,
    breath: f32,
    lights: Vec<Light>,
    dusk: Vec<Dusk>,
    dry: Vec<Rect>,
}

/// Light taken away from an area, except where the panel in front of it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dusk {
    area: Rect,
    panel: Rect,
    amount: f32,
}

impl LightField {
    #[must_use]
    pub fn new(frame: Rect, surface: Surface) -> Self {
        Self {
            frame,
            surface,
            sight: Sight::below(outside_bar(frame, surface), 0.0),
            breath: 0.0,
            lights: Vec::new(),
            dusk: Vec::new(),
            dry: Vec::new(),
        }
    }

    /// How full the context is, as the host measured it: how far down you
    /// are. Leave it out when there is no number. The water is then as light
    /// as it gets.
    #[must_use]
    pub fn context_percent(mut self, percent: u8) -> Self {
        self.sight.deep = f32::from(percent.min(100)) / 100.0;
        self
    }

    /// One slow swell of light when work finishes, `0.0..=1.0` at its height.
    #[must_use]
    pub fn breath(mut self, amount: f32) -> Self {
        self.breath = unit(amount);
        self
    }

    /// What there is to see from the pier.
    pub(crate) fn seen(mut self, sight: Sight) -> Self {
        self.sight = sight;
        self
    }

    /// Bring light to something. Areas are in the frame's coordinates.
    #[must_use]
    pub fn light(mut self, light: Light) -> Self {
        self.lights.push(light);
        self
    }

    /// Bring light to each of these.
    #[must_use]
    pub fn lights(mut self, lights: impl IntoIterator<Item = Light>) -> Self {
        self.lights.extend(lights);
        self
    }

    /// Take light away from `area`, `0.0..=1.0`.
    #[must_use]
    pub fn dusk(self, area: Rect, amount: f32) -> Self {
        self.behind(Rect::ZERO, area, amount)
    }

    /// Take light away from everything in `area` that is behind `panel`.
    #[must_use]
    pub fn behind(mut self, panel: Rect, area: Rect, amount: f32) -> Self {
        self.dusk.push(Dusk {
            area,
            panel,
            amount: unit(amount),
        });
        self
    }

    /// Keep `area` exactly as it was painted: a picture, a color swatch, a
    /// code to scan.
    #[must_use]
    pub fn dry(mut self, area: Rect) -> Self {
        self.dry.push(area);
        self
    }

    /// Whether this cell keeps its own color.
    #[must_use]
    pub fn is_dry(&self, x: u16, y: u16) -> bool {
        self.dry.iter().any(|area| area.contains((x, y).into()))
    }

    #[must_use]
    pub const fn frame(&self) -> Rect {
        self.frame
    }

    #[must_use]
    pub const fn surface(&self) -> Surface {
        self.surface
    }

    pub(crate) const fn sight(&self) -> &Sight {
        &self.sight
    }

    /// How lit this cell is, before any beam lying on it. `spill` is how
    /// bright the water gets around a request, and `flat` the light a plane
    /// keeps its own color in.
    #[must_use]
    pub fn level(&self, x: u16, y: u16, spill: f32, flat: f32) -> f32 {
        self.shine(x, y, spill, flat).level
    }

    pub(crate) fn shine(&self, x: u16, y: u16, spill: f32, flat: f32) -> Shine {
        let own = if self.in_bar(x, y) {
            self.on_the_bar(x, y, flat)
        } else {
            let (column, row) = self.sight.place(x, y);
            self.sight.at(column + 0.5, row + 0.5)
        };
        self.shaded(own, x, y, spill)
    }

    /// The same for the upper or lower half of a cell. Halves make the light
    /// twice as fine as the text.
    pub(crate) fn half(&self, x: u16, y: u16, lower: bool, spill: f32) -> Shine {
        let (column, row) = self.sight.place(x, y);
        let row = row + if lower { 0.75 } else { 0.25 };
        self.shaded(self.sight.at(column + 0.5, row), x, y, spill)
    }

    /// `own` light, with what the rest of the frame does to it.
    pub(crate) fn shaded(&self, own: Shine, x: u16, y: u16, spill: f32) -> Shine {
        let calm = if self.lights.iter().any(|l| l.spills) {
            0.76
        } else {
            1.0
        };
        let level = (own.level + 0.08 * self.breath) * calm;
        let day = self.daylight(x, y);
        Shine {
            level: self
                .lights
                .iter()
                .map(|light| light.spill(x, y, spill))
                .fold(level, f32::max)
                * day,
            glow: own.glow * calm * day,
        }
    }

    /// The light on the bar: the air over your head when it is on top, the
    /// water behind it at a side, and the ledge at the bottom.
    fn on_the_bar(&self, x: u16, y: u16, flat: f32) -> Shine {
        let bar = self.surface.bar(self.frame);
        let level = match self.surface {
            Surface::Below(_) => flat * (1.0 - 0.5 * self.sight.deep),
            Surface::Left(_) | Surface::Right(_) => {
                let (_, row) = self.sight.place(x, y);
                self.sight.at(self.sight.sun * 0.4, row + 0.5).level
            }
            _ => {
                let down = f32::from(y - bar.y) / f32::from(bar.height.max(1));
                self.sight.bar() * (1.0 - 0.45 * down)
            }
        };
        Shine { level, glow: 0.0 }
    }

    /// How much of a beam lies on this cell: the strongest one.
    #[must_use]
    pub fn beam(&self, x: u16, y: u16) -> f32 {
        let beam = self
            .lights
            .iter()
            .map(|light| light.beam(x, y))
            .fold(0.0, f32::max);
        beam * self.daylight(x, y)
    }

    /// Light coming down through the surface, over what is there already.
    #[must_use]
    pub(crate) fn ray(&self, x: u16, y: u16) -> f32 {
        if self.in_bar(x, y) || !self.sight.area.contains((x, y).into()) {
            return 0.0;
        }
        let (column, row) = self.sight.place(x, y);
        self.sight.ray(column, row + 0.5) * self.daylight(x, y)
    }

    /// Whether the bar covers this cell.
    #[must_use]
    pub fn in_bar(&self, x: u16, y: u16) -> bool {
        self.surface.bar(self.frame).contains((x, y).into())
    }

    /// How much of the light is left behind an open panel.
    pub(crate) fn daylight(&self, x: u16, y: u16) -> f32 {
        self.dusk
            .iter()
            .filter(|dusk| dusk.area.contains((x, y).into()))
            .filter(|dusk| !dusk.panel.contains((x, y).into()))
            .fold(1.0, |k, dusk| k * (1.0 - dusk.amount))
    }
}

/// The frame without the bar.
pub(crate) fn outside_bar(frame: Rect, surface: Surface) -> Rect {
    let bar = surface.bar(frame);
    match surface {
        Surface::Open => frame,
        Surface::Above(_) => Rect {
            y: bar.bottom(),
            height: frame.height - bar.height,
            ..frame
        },
        Surface::Below(_) => Rect {
            height: frame.height - bar.height,
            ..frame
        },
        Surface::Left(_) => Rect {
            x: bar.right(),
            width: frame.width - bar.width,
            ..frame
        },
        Surface::Right(_) => Rect {
            width: frame.width - bar.width,
            ..frame
        },
    }
}

/// Sunbeams coming down through the surface: the desktop's `ocean/light.ts`.
/// `u` runs across the water and `d` down it, both `0.0..=1.0`.
#[must_use]
pub fn sunbeams(u: f32, d: f32, seconds: f32) -> f32 {
    let t = seconds;
    let through = 1.0 - d;
    let crown = u + 0.57 * d;
    let haze = (-2.6 * (crown - 0.82).powi(2)).exp();
    let q = crown + 0.008 * (20.0 * crown + 3.0 * d + t * 0.35).sin();
    let one = |at: f32, wide: f32| {
        let k = (q - at - 0.007 * (t * 0.21 + at * 40.0).sin()) / (wide + 0.032 * d);
        (-k * k).exp()
    };
    let beams = 0.36 * one(0.81, 0.053)
        + 0.17 * one(0.736, 0.024)
        + 0.16 * one(0.94, 0.034)
        + 0.12 * one(0.59, 0.03)
        + 0.07 * one(0.38, 0.031);
    let cross = (u * 33.0 - d * 16.0 + 1.4 * (u * 12.0).sin() + t * 0.5).sin();
    let swell = (d * 83.0 + 2.5 * (u * 14.0 + d * 9.0).sin()).sin();
    let ripple = (-4.0 * (cross + 0.8 * swell).powi(2)).exp();
    let level = 0.12 * through * haze
        + (0.16 + 0.84 * through) * beams
        + (-10.0 * d).exp() * haze * (0.05 + 0.16 * ripple);
    unit(level)
}

/// `t` held to `0.0..=1.0`; not-a-number is `0.0`.
pub(crate) fn unit(t: f32) -> f32 {
    if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) }
}

pub(crate) fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = unit((x - from) / (to - from));
    t * t * (3.0 - 2.0 * t)
}

fn along(at: u16, len: u16) -> f32 {
    (f32::from(at) / f32::from(len.saturating_sub(1).max(1))).min(1.0)
}

fn outside(at: u16, from: u16, to: u16) -> f32 {
    if at < from {
        f32::from(from - at)
    } else if at >= to {
        f32::from(at - to) + 1.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Rect = Rect::new(0, 0, 120, 36);
    const FLAT: f32 = 0.18;

    fn level(field: &LightField, x: u16, y: u16) -> f32 {
        field.level(x, y, 0.6, FLAT)
    }

    #[test]
    fn light_comes_from_above_wherever_the_bar_is() {
        for surface in [
            Surface::Open,
            Surface::Above(1),
            Surface::Left(30),
            Surface::Right(30),
            Surface::Below(4),
        ] {
            let field = LightField::new(FRAME, surface).context_percent(20);
            let rows: Vec<f32> = (1..32).map(|y| level(&field, 60, y)).collect();
            assert!(
                rows.windows(2).all(|two| two[0] >= two[1]),
                "{surface:?} {rows:?}"
            );
        }
    }

    #[test]
    fn a_fuller_context_lets_less_light_down() {
        for surface in [Surface::Open, Surface::Above(1), Surface::Left(30)] {
            let at = |percent| {
                level(
                    &LightField::new(FRAME, surface).context_percent(percent),
                    60,
                    14,
                )
            };
            assert!(at(0) > at(50) && at(50) > at(100), "{surface:?}");
        }
    }

    #[test]
    fn a_request_is_the_brightest_place_and_everything_else_dims() {
        let ask = Rect::new(20, 20, 60, 6);
        let calm = LightField::new(FRAME, Surface::Above(1)).context_percent(60);
        let lit = calm.clone().light(Light::request(ask));
        assert!(level(&lit, 5, 5) < level(&calm, 5, 5));
        assert!(lit.beam(40, 20) > lit.beam(40, 25), "it sinks");
        assert_eq!(lit.beam(40, 19), 0.0);
        assert!(
            level(&lit, 40, 19) > level(&calm, 40, 19),
            "it spills into the water around it"
        );
        let row = Light::row(ask);
        assert!(row.beam(20, 21) > row.beam(79, 21), "a row fades along");
    }

    #[test]
    fn a_tiny_or_empty_frame_is_still_a_number() {
        for frame in [Rect::new(0, 0, 0, 0), Rect::new(3, 2, 1, 1)] {
            for surface in [
                Surface::Open,
                Surface::Above(4),
                Surface::Below(4),
                Surface::Left(9),
                Surface::Right(9),
            ] {
                let field = LightField::new(frame, surface)
                    .context_percent(200)
                    .breath(3.0)
                    .light(Light::request(frame));
                assert!(level(&field, 3, 2).is_finite(), "{frame:?} {surface:?}");
                assert!(field.beam(3, 2).is_finite());
            }
        }
    }
}
