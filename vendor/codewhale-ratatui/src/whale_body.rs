//! The whale's body: a spine, and the logo's outline along it.
//!
//! Ported from the desktop (`codewhale-app/packages/ui/src/whale/mark.ts`), from
//! the same design file ([`whale_outline`](crate::whale_outline)). Curled up,
//! the outline is the logo, exactly. As the whale lets go its spine straightens
//! and the beat of its tail runs along it.
//!
//! [`Body`] is the whole whale at one moment, for one that is large enough to
//! have a shape. [`Bend`] moves the logo's own 1,059 lights the same way, for
//! the small one that turns into its work.

use std::sync::LazyLock;

use crate::{
    coat::{CoatInk, Skin, light_on, seed_at},
    light::{smooth, unit},
    space::{Point, mix},
    whale_dots::MARKS,
    whale_outline::{self as parts, BEAT, LOGO, LONG, Outline, STEPS},
};

/// Half the logo's width, in the outline's own units.
pub(crate) const HALF: f32 = 47.2;
/// The same on the logo's lattice.
const LATTICE_HALF: f32 = 24.0;

/// The spine at one moment: where each step of it is, and which way it goes.
#[derive(Clone, Debug)]
struct Walk {
    steps: Vec<[f32; 3]>,
    length: f32,
}

impl Walk {
    /// `loose` is `0.0` for the logo and `1.0` stretched out. `beat` is the
    /// tail, in degrees.
    fn new(loose: f32, beat: f32) -> Self {
        let beat = beat.to_radians() * loose.max(0.0);
        let mut x = mix(LOGO.anchor[0], LONG.anchor[0], loose);
        let mut y = mix(LOGO.anchor[1], LONG.anchor[1], loose);
        let mut heading = mix(LOGO.heading, LONG.heading, loose);
        let length = mix(LOGO.length, LONG.length, loose);
        let pace = length / STEPS as f32;
        let mut steps = Vec::with_capacity(STEPS + 1);
        steps.push([x, y, heading]);
        for ((curled, straight), beats) in LOGO.bend.iter().zip(&LONG.bend).zip(&BEAT) {
            let bend = mix(*curled, *straight, loose) + beat * beats;
            let next = heading + bend / STEPS as f32;
            let (sin, cos) = ((heading + next) / 2.0).sin_cos();
            x += cos * pace;
            y += sin * pace;
            heading = next;
            steps.push([x, y, heading]);
        }
        Self { steps, length }
    }

    /// The point this far along the spine and this far out from it.
    fn place(&self, along: f32, across: f32) -> [f32; 2] {
        let held = unit(along);
        let at = held * STEPS as f32;
        let i = (at as usize).min(STEPS - 1);
        let t = at - i as f32;
        let ([x0, y0, a0], [x1, y1, a1]) = (self.steps[i], self.steps[i + 1]);
        let (sin, cos) = mix(a0, a1, t).sin_cos();
        let over = (along - held) * self.length;
        [
            mix(x0, x1, t) + cos * over + sin * across,
            mix(y0, y1, t) + sin * over - cos * across,
        ]
    }

    /// Every edge of a part of the outline, as straight pieces.
    fn edges(&self, part: &Outline, loose: f32, mut edge: impl FnMut([f32; 2], [f32; 2])) {
        let mut points = part.points.iter().map(|p| {
            let [x, y] = self.place(mix(p[0], p[4], loose), mix(p[1], p[5], loose));
            [x + mix(p[2], p[6], loose), y + mix(p[3], p[7], loose)]
        });
        let (mut from, mut start) = ([0.0; 2], [0.0; 2]);
        for command in part.commands.bytes() {
            match command {
                b'M' => {
                    let Some(at) = points.next() else { return };
                    (from, start) = (at, at);
                }
                b'C' => {
                    let (Some(a), Some(b), Some(to)) =
                        (points.next(), points.next(), points.next())
                    else {
                        return;
                    };
                    let mut last = from;
                    for j in 1..=3 {
                        let t = j as f32 / 3.0;
                        let m = 1.0 - t;
                        let on = |v: usize| {
                            m * m * m * from[v]
                                + 3.0 * m * m * t * a[v]
                                + 3.0 * m * t * t * b[v]
                                + t * t * t * to[v]
                        };
                        let next = [on(0), on(1)];
                        edge(last, next);
                        last = next;
                    }
                    from = to;
                }
                _ => {
                    edge(from, start);
                    from = start;
                }
            }
        }
    }
}

/// Which way the whale is turned, in radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Turn {
    /// Head up.
    pub(crate) roll: f32,
    /// Round, away from the way the logo looks.
    pub(crate) yaw: f32,
    /// Toward you.
    pub(crate) lean: f32,
}

/// One light of the whale, where it falls on the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lamp {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) z: f32,
    pub(crate) ink: CoatInk,
    pub(crate) strength: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Part {
    #[default]
    Water,
    Back,
    Fin,
    Throat,
    Pleat,
    Eye,
}

/// Cells across and down the plate the body is drawn on.
const SIDE: usize = 160;
/// How far apart they are, and where the first one is, in the outline's units.
const PITCH: f32 = 1.05;
const LEFT: f32 = -84.0;
const TOP: f32 = -92.0;
/// How far in from its edge the body stops getting rounder.
const ROUND: f32 = 13.0;

/// The whale at one moment: which part of it is where, and how far in.
#[derive(Clone, Debug)]
pub(crate) struct Body {
    part: Vec<Part>,
    deep: Vec<f32>,
}

impl Body {
    pub(crate) fn new(loose: f32, beat: f32) -> Self {
        let walk = Walk::new(loose, beat);
        let mut body = Self {
            part: vec![Part::Water; SIDE * SIDE],
            deep: vec![0.0; SIDE * SIDE],
        };
        let mut rows = vec![Vec::new(); SIDE];
        // The fins are folded away in the logo.
        let out = loose > 0.12;
        for (outline, part, shown) in [
            (&parts::DORSAL, Part::Fin, out),
            (&parts::BODY, Part::Back, true),
            (&parts::FLUKES, Part::Back, true),
            (&parts::POUCH, Part::Throat, true),
            (&parts::PLEAT_1, Part::Pleat, true),
            (&parts::PLEAT_2, Part::Pleat, true),
            (&parts::FLIPPER, Part::Fin, out),
            (&parts::EYE, Part::Eye, true),
        ] {
            if shown {
                body.fill(&walk, outline, loose, part, &mut rows);
            }
        }
        body.measure();
        body
    }

    fn fill(
        &mut self,
        walk: &Walk,
        outline: &Outline,
        loose: f32,
        part: Part,
        rows: &mut [Vec<f32>],
    ) {
        for row in rows.iter_mut() {
            row.clear();
        }
        walk.edges(outline, loose, |a, b| {
            let (low, high) = (a[1].min(b[1]), a[1].max(b[1]));
            let first = ((low - TOP) / PITCH - 0.5).ceil().max(0.0) as usize;
            for (j, row) in rows.iter_mut().enumerate().skip(first) {
                let y = TOP + (j as f32 + 0.5) * PITCH;
                if y >= high {
                    break;
                }
                if (a[1] <= y) != (b[1] <= y) {
                    row.push(a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
                }
            }
        });
        // What is drawn on the body stays inside it.
        let inside = matches!(part, Part::Throat | Part::Pleat | Part::Eye);
        for (j, row) in rows.iter_mut().enumerate() {
            row.sort_by(f32::total_cmp);
            for span in row.as_chunks::<2>().0 {
                let first = ((span[0] - LEFT) / PITCH - 0.5).ceil().max(0.0) as usize;
                for i in first..SIDE {
                    if LEFT + (i as f32 + 0.5) * PITCH > span[1] {
                        break;
                    }
                    let cell = &mut self.part[j * SIDE + i];
                    if !inside || *cell != Part::Water {
                        *cell = part;
                    }
                }
            }
        }
    }

    /// How far every cell of the body is from its edge.
    fn measure(&mut self) {
        for (deep, part) in self.deep.iter_mut().zip(&self.part) {
            *deep = if *part == Part::Water { 0.0 } else { ROUND };
        }
        const CORNER: f32 = 1.4 * PITCH;
        let deep = &mut self.deep;
        let mut near = |n: usize, from: usize, step: f32| {
            deep[n] = deep[n].min(deep[from] + step);
        };
        for j in 1..SIDE {
            for i in 1..SIDE - 1 {
                let n = j * SIDE + i;
                if self.part[n] == Part::Water {
                    continue;
                }
                near(n, n - 1, PITCH);
                near(n, n - SIDE, PITCH);
                near(n, n - SIDE - 1, CORNER);
                near(n, n - SIDE + 1, CORNER);
            }
        }
        for j in (0..SIDE - 1).rev() {
            for i in (1..SIDE - 1).rev() {
                let n = j * SIDE + i;
                if self.part[n] == Part::Water {
                    continue;
                }
                near(n, n + 1, PITCH);
                near(n, n + SIDE, PITCH);
                near(n, n + SIDE + 1, CORNER);
                near(n, n + SIDE - 1, CORNER);
            }
        }
    }

    /// How round the body is at a cell: `0.0` at its edge, `1.0` well inside.
    fn round(&self, n: usize) -> f32 {
        let rim = 1.0 - self.deep[n] / ROUND;
        (1.0 - rim * rim).max(0.0).sqrt().sqrt()
    }

    /// One light at cell `n`, which is at `(x, y)`: which way it faces, its ink,
    /// how strong it is and how round the body is there.
    fn light(
        &self,
        n: usize,
        (x, y): (f32, f32),
        side: f32,
        turn: Turn,
        t: f32,
    ) -> Option<(f32, CoatInk, f32, f32)> {
        let part = self.part[n];
        let skin = match part {
            Part::Water | Part::Eye => return None,
            Part::Back | Part::Fin => Skin::Back,
            Part::Throat => Skin::Throat,
            Part::Pleat => Skin::Pleat,
        };
        let round = self.round(n);
        let across = (self.deep[n - 1] - self.deep[n + 1]) / (2.0 * PITCH);
        let down = (self.deep[n - SIDE] - self.deep[n + SIDE]) / (2.0 * PITCH);
        let flat = 1.0 - round * 0.8;
        let facing = Point::new(across * flat, down * flat, side * (0.3 + round))
            .unit()
            .roll(-turn.roll)
            .yaw(turn.yaw)
            .tilt(turn.lean);
        let lit = unit(facing.dot(Point::new(-0.35, -0.6, 0.72)));
        let lattice = LATTICE_HALF / HALF;
        let (ink, strength) = light_on(skin, x * lattice, y * lattice, SEEDS[n], t);
        let ink = match part {
            Part::Fin => CoatInk::Deep,
            Part::Back if lit > 0.86 => CoatInk::Sky,
            _ => ink,
        };
        Some((facing.z, ink, strength * (0.6 + 0.4 * lit), round))
    }

    /// Every light of the whale with its middle at `(cx, cy)`. `size` is half
    /// the logo's width, in the same dots.
    pub(crate) fn draw(
        &self,
        (cx, cy): (f32, f32),
        size: f32,
        turn: Turn,
        t: f32,
        mut put: impl FnMut(Lamp),
    ) {
        let scale = size / HALF;
        if !(scale.is_finite() && scale > 0.0 && cx.is_finite() && cy.is_finite()) {
            return;
        }
        let place = |i: usize, j: usize| {
            (
                LEFT + (i as f32 + 0.5) * PITCH,
                TOP + (j as f32 + 0.5) * PITCH,
            )
        };
        if turn.yaw.abs() < 0.02 && turn.lean.abs() < 0.02 {
            // Side on: ask each dot of the page what is there, so none is missed.
            let (sin, cos) = turn.roll.sin_cos();
            let reach = (size * 1.9).ceil() as i32;
            let (bx, by) = (cx.round(), cy.round());
            for j in -reach..=reach {
                for i in -reach..=reach {
                    let (px, py) = (bx + i as f32, by + j as f32);
                    let (u, v) = ((px - cx) / scale, (py - cy) / scale);
                    let (x, y) = (u * cos - v * sin, u * sin + v * cos);
                    let (gx, gy) = ((x - LEFT) / PITCH, (y - TOP) / PITCH);
                    let inside = 1.0..(SIDE - 1) as f32;
                    if !(inside.contains(&gx) && inside.contains(&gy)) {
                        continue;
                    }
                    let n = gy as usize * SIDE + gx as usize;
                    if let Some((_, ink, strength, _)) = self.light(n, (x, y), 1.0, turn, t) {
                        put(Lamp {
                            x: px,
                            y: py,
                            z: 0.0,
                            ink,
                            strength,
                        });
                    }
                }
            }
            return;
        }
        let skip = if scale * PITCH < 0.42 { 2 } else { 1 };
        for j in (1..SIDE - 1).step_by(skip) {
            for i in (1..SIDE - 1).step_by(skip) {
                let n = j * SIDE + i;
                if self.part[n] == Part::Water {
                    continue;
                }
                let at = place(i, j);
                for side in [1.0, -1.0] {
                    let Some((face, ink, strength, round)) = self.light(n, at, side, turn, t)
                    else {
                        continue;
                    };
                    if face < -0.12 {
                        continue;
                    }
                    let p = Point::new(at.0 / HALF, at.1 / HALF, side * (0.04 + 0.3 * round))
                        .roll(-turn.roll)
                        .yaw(turn.yaw)
                        .tilt(turn.lean);
                    let near = 1.0 / (1.0 - 0.18 * p.z);
                    put(Lamp {
                        x: cx + p.x * size * near,
                        y: cy + p.y * size * near,
                        z: p.z,
                        ink,
                        strength: strength * smooth(-0.12, 0.2, face),
                    });
                }
            }
        }
    }
}

static SEEDS: LazyLock<Vec<f32>> = LazyLock::new(|| {
    (0..SIDE * SIDE)
        .map(|n| seed_at(n % SIDE, n / SIDE))
        .collect()
});

/// One light of the logo.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Light {
    /// Where it is on a lattice 48 across, centred.
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) skin: Skin,
    pub(crate) seed: f32,
    /// Where it is along the spine and across it.
    along: f32,
    across: f32,
}

/// The logo's 1,059 lights, from left to right.
pub(crate) static LATTICE: LazyLock<Vec<Light>> = LazyLock::new(|| {
    let rows = MARKS
        .iter()
        .find(|(across, _)| *across == 48)
        .map_or(&[][..], |(_, rows)| *rows);
    let rest = Walk::new(0.0, 0.0);
    let mut lights = Vec::new();
    for (row, marks) in rows.iter().enumerate() {
        for (column, mark) in marks.bytes().enumerate() {
            let skin = match mark {
                b'b' => Skin::Back,
                b't' => Skin::Throat,
                b'p' => Skin::Pleat,
                _ => continue,
            };
            let x = column as f32 + 0.5 - marks.len() as f32 / 2.0;
            let y = row as f32 + 0.5 - rows.len() as f32 / 2.0;
            let (px, py) = (x * HALF / LATTICE_HALF, y * HALF / LATTICE_HALF);
            let near = |step: &[f32; 3]| (px - step[0]).hypot(py - step[1]);
            let (i, step) = rest
                .steps
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| near(a).total_cmp(&near(b)))
                .unwrap_or((0, &[0.0; 3]));
            let (sin, cos) = step[2].sin_cos();
            let (dx, dy) = (px - step[0], py - step[1]);
            lights.push(Light {
                x,
                y,
                skin,
                seed: seed_at(column, row),
                along: i as f32 / STEPS as f32 + (dx * cos + dy * sin) / rest.length,
                across: dx * sin - dy * cos,
            });
        }
    }
    lights.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    lights
});

/// The logo's lights, moved along a bent spine.
#[derive(Clone, Debug)]
pub(crate) struct Bend(Walk);

impl Bend {
    pub(crate) fn new(loose: f32, beat: f32) -> Self {
        Self(Walk::new(loose, beat))
    }

    /// Where a light is now, in halves of the logo's width from its middle.
    pub(crate) fn at(&self, light: &Light) -> (f32, f32) {
        let [x, y] = self.0.place(light.along, light.across);
        (x / HALF, y / HALF)
    }
}

/// The room it needs, in halves of the logo's width from its middle: left, top,
/// width and height. It is the same for the logo and for one that breathes and
/// stretches, so it does not change size as it moves, and more for a long
/// stroke.
pub(crate) fn room(loose: f32) -> [f32; 4] {
    const RESTS: [f32; 4] = [-53.6, -69.9, 106.1, 115.6];
    const SWIMS: [f32; 4] = [-78.8, -69.9, 133.4, 97.2];
    let k = unit((loose - 0.4) / 0.2);
    std::array::from_fn(|i| mix(RESTS[i], SWIMS[i], k) / HALF)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cells of the plate the whale covers.
    fn covered(body: &Body) -> usize {
        body.part
            .iter()
            .filter(|part| **part != Part::Water)
            .count()
    }

    #[test]
    fn the_logo_has_one_thousand_and_fifty_nine_lights_and_they_are_where_they_were() {
        assert_eq!(LATTICE.len(), 1_059);
        let rest = Bend::new(0.0, 0.0);
        for light in LATTICE.iter() {
            let (x, y) = rest.at(light);
            let far = (x - light.x / LATTICE_HALF).hypot(y - light.y / LATTICE_HALF);
            assert!(far < 0.004, "{far} from its place: {light:?}");
        }
    }

    #[test]
    fn curled_up_it_is_the_logo() {
        // Each dot of the largest logo the design files draw, asked of the body.
        let (across, rows) = MARKS[MARKS.len() - 1];
        let body = Body::new(0.0, 0.0);
        let mut lit = std::collections::HashSet::new();
        let half = f32::from(across) / 2.0;
        body.draw(
            (half - 0.5, rows.len() as f32 / 2.0 - 0.5),
            half,
            Turn::default(),
            0.0,
            |lamp| {
                lit.insert((lamp.x as i32, lamp.y as i32));
            },
        );
        let (mut same, mut all) = (0, 0);
        for (y, row) in rows.iter().enumerate() {
            for (x, mark) in row.bytes().enumerate() {
                let logo = !matches!(mark, b'.' | b'e');
                all += 1;
                same += usize::from(logo == lit.contains(&(x as i32, y as i32)));
            }
        }
        let alike = same as f32 / all as f32;
        assert!(alike > 0.95, "{:.1} % of its dots agree", alike * 100.0);
    }

    #[test]
    fn letting_go_keeps_it_as_big_as_it_was() {
        let logo = covered(&Body::new(0.0, 0.0)) as f32;
        for loose in [-0.08, 0.1, 0.3, 0.45, 0.6] {
            for beat in [-48.0, 0.0, 48.0] {
                let now = covered(&Body::new(loose, beat)) as f32;
                assert!(
                    (0.7..1.3).contains(&(now / logo)),
                    "{loose} {beat}: {:.2} of the logo",
                    now / logo
                );
            }
        }
    }

    #[test]
    fn it_stays_in_the_room_it_asks_for() {
        for loose in [-0.08, 0.0, 0.2, 0.3, 0.4, 0.5, 0.6] {
            let [left, top, wide, tall] = room(loose).map(|v| v * HALF);
            for beat in [-48.0, -24.0, 0.0, 24.0, 48.0] {
                let body = Body::new(loose, beat);
                for (n, part) in body.part.iter().enumerate() {
                    let x = LEFT + (n % SIDE) as f32 * PITCH - left;
                    let y = TOP + (n / SIDE) as f32 * PITCH - top;
                    let inside = (-PITCH..wide).contains(&x) && (-PITCH..tall).contains(&y);
                    assert!(
                        inside || *part == Part::Water,
                        "{loose} {beat}: {part:?} at {x:.1}, {y:.1}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_size_or_a_place_that_is_no_number_draws_nothing() {
        let body = Body::new(0.0, 0.0);
        for (at, size) in [
            ((0.0, 0.0), 0.0),
            ((0.0, 0.0), f32::NAN),
            ((f32::NAN, 0.0), 8.0),
        ] {
            body.draw(at, size, Turn::default(), 0.0, |lamp| panic!("{lamp:?}"));
        }
    }
}
