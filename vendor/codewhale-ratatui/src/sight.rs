//! What you see from the pier, and what you see from under it.
//!
//! The first screen looks out over the water: sky, a horizon, and light on the
//! water in front of you. Send something and you go down with the whale. Then
//! the surface is over your head, and how dark it is says how full the context
//! is. [`Sight`] is where you are, and it answers one question for every place
//! on the screen: what light is there. That is how bright the water is, and how
//! much of the sun's own color lies on it ([`Shine`]).
//!
//! Places are in cells from the corner of the water, which is everything but
//! the bar. Rows can be a part of one: the surface is a line, not a row.

use ratatui::layout::Rect;

use crate::{
    light::{smooth, sunbeams, unit},
    space::{hash, mix},
};

/// Light of the sky by how near the horizon it is, and of the water in front
/// of the pier by how near the pier it is.
const SKY: [(f32, f32); 5] = [
    (0.0, 0.18),
    (0.38, 0.34),
    (0.72, 0.58),
    (0.9, 0.76),
    (1.0, 0.88),
];
const OUT: [(f32, f32); 4] = [(0.0, 0.85), (0.18, 0.73), (0.52, 0.58), (1.0, 0.34)];

/// The light at one place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Shine {
    /// How light the water or the sky itself is, `0.0..=1.0`.
    pub(crate) level: f32,
    /// How much of the color of light is on it. There is some by the sun, on the
    /// bright side of the surface and in a beam, and nowhere else.
    pub(crate) glow: f32,
}

impl Shine {
    fn mix(self, other: Self, k: f32) -> Self {
        Self {
            level: mix(self.level, other.level, k),
            glow: mix(self.glow, other.glow, k),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sight {
    pub(crate) area: Rect,
    /// `0.0` on the pier, looking out. `1.0` under the water.
    pub(crate) under: f32,
    /// `0.0` just below the surface, `1.0` as deep as it goes.
    pub(crate) deep: f32,
    /// The row of the horizon when you are on the pier.
    pub(crate) far: f32,
    /// The row where the pier starts, and the one where the ledge you type on
    /// does.
    pub(crate) shore: f32,
    pub(crate) floor: f32,
    /// The column the light comes from.
    pub(crate) sun: f32,
    /// The water's own clock, in seconds.
    pub(crate) flow: f32,
    /// The surface, by column.
    pub(crate) line: Vec<f32>,
}

impl Sight {
    /// Under the water with nothing else to see: the light in any screen that
    /// is not the pier.
    pub(crate) fn below(area: Rect, deep: f32) -> Self {
        let rows = f32::from(area.height);
        Self {
            area,
            under: 1.0,
            deep: unit(deep),
            far: 0.0,
            shore: rows,
            floor: rows,
            sun: f32::from(area.width) * 0.7,
            flow: 0.0,
            line: Vec::new(),
        }
    }

    /// Columns and rows from the corner of the water.
    pub(crate) fn place(&self, x: u16, y: u16) -> (f32, f32) {
        (
            f32::from(x.saturating_sub(self.area.x)),
            f32::from(y.saturating_sub(self.area.y)),
        )
    }

    /// The row the horizon is on now: it rises over you as you go down.
    pub(crate) fn horizon(&self) -> f32 {
        mix(self.far, Self::OVERHEAD, self.under)
    }

    /// Where the surface is when it is over your head.
    pub(crate) const OVERHEAD: f32 = 0.45;

    /// The surface over a column, where there is one to see.
    pub(crate) fn surface(&self, x: f32) -> Option<f32> {
        self.line.get(x.max(0.0) as usize).copied()
    }

    /// Everything is this many times as wide as on a screen of 120 columns.
    fn wide(&self) -> f32 {
        f32::from(self.area.width.max(1)) / 120.0
    }

    /// The light at a place.
    pub(crate) fn at(&self, x: f32, y: f32) -> Shine {
        match self.surface(x) {
            Some(line) if y < line => self.air(x, y),
            _ => self.water(x, y),
        }
    }

    /// The light over the surface: the sky, or the bright side of the water
    /// seen from below.
    pub(crate) fn air(&self, x: f32, y: f32) -> Shine {
        let gleam = |x: f32| {
            let shows = 1.0 - smooth(0.22, 0.55, self.deep);
            Shine {
                level: self.overhead(),
                glow: 0.36 * shows * (0.75 + 0.25 * (x * 0.09 + self.flow * 0.4).sin()),
            }
        };
        let near = smooth(0.6, 0.97, self.under);
        if near >= 1.0 {
            return gleam(x);
        }
        let k = unit(1.0 - (self.horizon() - y) / self.far.max(1.0));
        let sun = (-((x - self.sun) / (30.0 * self.wide())).powi(2)).exp() * k.powi(3);
        let sky = Shine {
            level: along(&SKY, k),
            glow: 0.3 * sun,
        };
        sky.mix(gleam(x), near)
    }

    /// The air right over your head, which is also what the bar is in.
    fn overhead(&self) -> f32 {
        mix(0.58, mix(0.74, 0.34, unit(self.deep * 1.2)), self.under)
    }

    /// The light on the bar when it is on top. Its own color is lit a little
    /// less than the air, and in the deep it is just its own color.
    pub(crate) fn bar(&self) -> f32 {
        mix(0.46, mix(0.66, 0.18, unit(self.deep * 1.2)), self.under)
    }

    pub(crate) fn water(&self, x: f32, y: f32) -> Shine {
        let here = |y| Shine {
            level: self.sunk(y),
            glow: 0.0,
        };
        let shine = if self.under <= 0.0 {
            self.in_front(x, y)
        } else if self.under >= 1.0 {
            here(y)
        } else {
            let k = smooth(0.1, 0.9, self.under);
            self.in_front(x, y).mix(here(y), k)
        };
        let shows = smooth(0.55, 1.0, self.under) * smooth(2.5, 11.0, y);
        let wide = f32::from(self.area.width);
        if shows > 0.0
            && !self.line.is_empty()
            && (x < self.wall(y, false) || x > wide - self.wall(y, true))
        {
            return shine.mix(
                Shine {
                    level: 0.1,
                    glow: 0.0,
                },
                shows * mix(0.3, 0.5, self.deep),
            );
        }
        shine
    }

    /// The water in front of the pier, seen from above.
    fn in_front(&self, x: f32, y: f32) -> Shine {
        let from = self.horizon();
        let k = unit((y - from) / (self.shore - from).max(1.0));
        let wide = (14.0 + 22.0 * k) * self.wide();
        let sun = (-((x - self.sun) / wide).powi(2)).exp() * (1.0 - k).powf(1.5);
        Shine {
            level: along(&OUT, k),
            glow: 0.2 * sun,
        }
    }

    /// The water around you: darker with every row, and darker the deeper you
    /// are.
    fn sunk(&self, y: f32) -> f32 {
        let top = mix(1.0, 0.17, self.deep.powf(0.7));
        let bottom = mix(0.42, 0.0, self.deep.powf(0.6));
        mix(top, bottom, unit(y / (self.floor - 1.0).max(1.0)).powf(0.8))
    }

    /// How far a rock wall reaches in from a side. The walls pass by as you go
    /// down.
    fn wall(&self, y: f32, right: bool) -> f32 {
        let at = y + self.deep * 130.0;
        let (seed, least, most) = if right {
            (44.0, 9.0, 11.0)
        } else {
            (3.0, 4.0, 5.0)
        };
        let reach = least + most * rough(at / 9.0, seed) + 3.0 * rough(at / 3.4, seed + 9.0);
        reach * self.wide()
    }

    /// Light coming down through the surface fades with depth.
    pub(crate) fn ray(&self, x: f32, y: f32) -> f32 {
        let k = self.under.powi(2) * (1.0 - self.deep).powi(3);
        if k == 0.0 || self.line.is_empty() || y < 1.0 || y > self.shore - 2.0 {
            return 0.0;
        }
        let sinks = 1.0 - smooth(0.3 * self.shore, self.shore - 2.0, y);
        let across = (x + 0.5) / f32::from(self.area.width.max(1));
        0.5 * k * sinks * sunbeams(across, y / (self.floor + 2.0), self.flow * 0.4)
    }

    /// Whether there is any glow here to keep off the words.
    pub(crate) fn has_glow(&self) -> bool {
        !self.line.is_empty() && (self.under < 1.0 || self.deep < 1.0)
    }
}

/// Uneven ground: the same every time for the same place.
pub(crate) fn rough(at: f32, seed: f32) -> f32 {
    let i = at.floor();
    let from = hash(i * 7.3 + seed);
    let to = hash((i + 1.0) * 7.3 + seed);
    mix(from, to, smooth(0.3, 1.0, at - i))
}

fn along(stops: &[(f32, f32)], at: f32) -> f32 {
    let at = unit(at);
    for pair in stops.windows(2) {
        let ((a, from), (b, to)) = (pair[0], pair[1]);
        if at <= b {
            return mix(from, to, (at - a) / (b - a));
        }
    }
    stops.last().map_or(0.0, |(_, level)| *level)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sight(under: f32, deep: f32) -> Sight {
        Sight {
            area: Rect::new(0, 1, 120, 35),
            under,
            deep,
            far: 11.4,
            shore: 24.0,
            floor: 28.0,
            sun: 82.0,
            flow: 0.0,
            line: vec![mix(11.4, Sight::OVERHEAD, under); 120],
        }
    }

    #[test]
    fn from_the_pier_the_horizon_is_the_brightest_line() {
        let look = sight(0.0, 0.0);
        let row = |y: f32| look.at(40.0, y).level;
        assert!(row(11.0) > row(4.0) && row(4.0) > row(0.0), "the sky");
        assert!(row(12.0) > row(18.0) && row(18.0) > row(23.0), "the water");
        assert!(
            look.at(82.0, 11.0).glow > look.at(20.0, 11.0).glow,
            "by the whale"
        );
    }

    #[test]
    fn under_the_water_it_gets_darker_with_every_row_and_with_every_word() {
        for deep in [0.0, 0.3, 0.7, 1.0] {
            let look = sight(1.0, deep);
            let rows: Vec<f32> = (1..28).map(|y| look.at(60.0, y as f32).level).collect();
            assert!(rows.windows(2).all(|w| w[0] >= w[1]), "{deep}: {rows:?}");
        }
        for y in [2.0, 12.0, 26.0] {
            let depths: Vec<f32> = (0..=10)
                .map(|d| sight(1.0, d as f32 / 10.0).at(60.0, y).level)
                .collect();
            assert!(
                depths.windows(2).all(|w| w[0] > w[1]),
                "row {y}: {depths:?}"
            );
        }
    }

    #[test]
    fn rays_fade_as_context_fills() {
        let rays = |look: &Sight| (0..120).map(|x| look.ray(x as f32, 5.0)).sum::<f32>();
        assert_eq!(rays(&sight(0.0, 0.05)), 0.0, "not from the pier");
        let light = [0.0, 0.3, 0.6, 1.0].map(|deep| rays(&sight(1.0, deep)));
        assert!(light.windows(2).all(|pair| pair[0] > pair[1]));
    }

    #[test]
    fn it_is_a_number_anywhere_on_any_screen() {
        for area in [Rect::ZERO, Rect::new(0, 0, 1, 1), Rect::new(3, 2, 300, 90)] {
            for deep in [0.0, 1.0, f32::NAN, 7.0] {
                let look = Sight::below(area, deep);
                for (x, y) in [(0.0, 0.0), (299.0, 89.0)] {
                    assert!(
                        (0.0..=1.0).contains(&look.at(x, y).level),
                        "{area:?} {deep}"
                    );
                }
            }
        }
    }
}
