//! The dive, and the way back up.
//!
//! Down: it winds itself up tight, lets go and goes over head first with its
//! tail out last, swims to its seat with its tail beating, and winds back into
//! the logo there. Up: it uncurls, swims along under the words, and comes up to
//! breathe beside them.

use std::f32::consts::PI;

use super::{PierState, PierView, Place};
use crate::{
    WhalePose,
    components::living_whale::stroke,
    light::{smooth, unit},
    space::mix,
};

/// How far down it breaks the surface, and how far down on the way back up.
pub(super) const GOES_IN: f32 = 0.3;
pub(super) const COMES_OUT: f32 = 0.2;
/// How far down it is as good as in its seat.
pub(super) const SEATED: f32 = 0.8;
/// Half its length there, in dots.
pub(super) const SMALL: f32 = 7.5;

/// Where the whale is and how it holds itself, in dots from the corner of the
/// view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Swim {
    pub(super) x: f32,
    pub(super) y: f32,
    /// Half its length.
    pub(super) size: f32,
    pub(super) pose: WhalePose,
}

pub(super) fn ease(k: f32) -> f32 {
    let k = unit(k);
    k * k * (3.0 - 2.0 * k)
}

fn part(u: f32, from: f32, to: f32) -> f32 {
    unit((u - from) / (to - from))
}

fn curve(points: [(f32, f32); 4], k: f32) -> (f32, f32) {
    let m = 1.0 - k;
    let weight = [m * m * m, 3.0 * m * m * k, 3.0 * m * k * k, k * k * k];
    points
        .iter()
        .zip(weight)
        .fold((0.0, 0.0), |(x, y), (p, w)| (x + p.0 * w, y + p.1 * w))
}

impl PierView {
    /// The middle of the seat, in dots. Where there is none the whale swims off
    /// past the corner instead.
    fn seat_at(&self) -> (f32, f32) {
        match self.seat() {
            Some(seat) => (
                f32::from(seat.x - self.area.x) * 2.0 + f32::from(seat.width),
                f32::from(seat.y - self.area.y) * 4.0 + f32::from(seat.height) * 2.0,
            ),
            None => (-2.0 * SMALL, f32::from(self.over()) * 4.0 - 6.0),
        }
    }
}

/// At the surface with its head out.
fn afloat(state: &PierState, view: &PierView) -> (f32, f32, f32) {
    let t = state.flow;
    (
        view.sun(state.beside) * 2.0,
        view.afloat() * 4.0 - view.whale(state.beside) * 0.34 + 1.2 * (t * 0.8).sin(),
        75.0 + 1.6 * (t * 0.55).sin(),
    )
}

/// How much of a breath it is taking.
fn breathing(state: &PierState) -> f32 {
    if state.place != Place::Breath {
        return 0.0;
    }
    let k = part(state.since_began(), 0.5, 2.1);
    0.22 * (PI * unit(k * 1.4)).sin()
}

/// The whale at this moment, or `None` once it is in its seat.
pub(super) fn now(state: &PierState, view: &PierView) -> Option<Swim> {
    let u = state.dive();
    match state.place {
        Place::Pier | Place::Air | Place::Breath => {
            let (x, y, turn) = afloat(state, view);
            let breath = breathing(state);
            let rest = if !state.animates {
                WhalePose::rest()
            } else if state.beside {
                WhalePose::rest().loose(0.025 + 0.025 * (state.flow * 0.9).sin())
            } else {
                WhalePose::resting(state.flow)
            };
            Some(Swim {
                x,
                y,
                size: view.whale(state.beside),
                pose: rest
                    .loose(rest.loose + breath)
                    .tail(rest.tail - 60.0 * breath)
                    .head_up(turn),
            })
        }
        Place::Down if u < SEATED => Some(down(u, state, view)),
        Place::Up => Some(up(1.0 - u, state, view)),
        Place::Down | Place::Under => None,
    }
}

/// `u` of the way down.
pub(super) fn down(u: f32, state: &PierState, view: &PierView) -> Swim {
    let seconds = PierState::DOWN.as_secs_f32();
    let (hx, hy, turn) = afloat(state, view);
    let big = view.whale(state.beside);
    let wind = ease(part(u, 0.0, 0.13));
    let arc = part(u, 0.13, 0.42);
    let reach = if state.beside { 2.0 } else { big * 0.9 };
    if u < 0.42 {
        let line = view.afloat() * 4.0;
        return Swim {
            x: hx + reach * arc,
            y: mix(hy - 5.0 * wind, line + big * 0.7, arc * arc)
                - big * 0.62 * (PI * arc).sin() * (1.0 - arc),
            size: big,
            pose: WhalePose::rest()
                .loose(mix(-0.08 * wind, 0.6, ease(part(arc, 0.05, 0.8))))
                .tail(44.0 * (PI * 1.5 * arc).sin())
                .head_up(mix(turn + 10.0 * wind, -66.0, ease(arc))),
        };
    }
    let go = part(u, 0.42, SEATED);
    let k = 1.0 - (1.0 - go).powi(2);
    // You are going down as well, so the surface has risen by now.
    let risen = ease(part(0.42, 0.3, 0.74));
    let level = mix(view.far(), crate::sight::Sight::OVERHEAD, risen);
    let line = level + (view.afloat() - view.far()) * (1.0 - risen);
    let from = (hx + reach, line * 4.0 + big * 0.7);
    let seat = view.seat_at();
    let (wide, tall) = (
        f32::from(view.area.width) * 2.0,
        f32::from(view.over()) * 4.0,
    );
    let (x, y) = if state.beside {
        // Under the words, not through them.
        let low = tall + 8.0;
        curve([from, (from.0 - 12.0, low), (wide * 0.5, low), seat], k)
    } else {
        let past = (from.0 + 1.06 * big, from.1 + 0.44 * big);
        curve([from, past, (wide * 0.49, tall * 0.48), seat], k)
    };
    let home = ease(part(go, 0.7, 1.0));
    let beat = stroke((u - 0.42) * seconds);
    let swims = mix(0.6, 0.46 + 0.08 * beat, smooth(0.0, 0.3, go)) * (1.0 - home);
    Swim {
        x,
        y,
        size: mix(big, SMALL, ease(go * 1.06)),
        pose: WhalePose::rest()
            .loose(swims - 0.05 * (PI * part(go, 0.86, 1.0)).sin())
            .tail(48.0 * beat * (1.0 - home))
            .head_up(mix(-66.0, 0.0, smooth(0.0, 0.55, go)))
            .turned(180.0 * (smooth(0.02, 0.46, go) - smooth(0.78, 1.0, go)))
            .leaning(17.0 * (PI * go).sin()),
    }
}

/// `v` of the way up.
fn up(v: f32, state: &PierState, view: &PierView) -> Swim {
    let (hx, hy, turn) = afloat(state, view);
    let big = view.whale(state.beside);
    let seat = view.seat_at();
    let (wide, tall) = (
        f32::from(view.area.width) * 2.0,
        f32::from(view.over()) * 4.0,
    );
    let path = [
        seat,
        (wide * 0.29, tall + 6.0),
        (hx + 6.0, tall + 8.0),
        (hx, hy),
    ];
    let (x, y) = curve(path, ease(v));
    let loose = smooth(0.0, 0.2, v) * (1.0 - smooth(0.76, 0.98, v));
    Swim {
        x,
        y: y - 11.0 * (PI * part(v, 0.76, 1.0)).sin(),
        size: mix(SMALL, big, smooth(0.3, 0.95, v)),
        pose: WhalePose::rest()
            .loose(0.52 * loose - 0.06 * (PI * part(v, 0.9, 1.0)).sin())
            .tail(46.0 * stroke(v * PierState::UP.as_secs_f32()) * loose)
            .head_up(mix(0.0, turn, smooth(0.3, 0.82, v))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MotionMode, PierFacts};
    use ratatui::layout::Rect;
    use std::time::Duration;

    #[test]
    fn the_still_whale_keeps_the_logo_outline_at_the_surface() {
        let view = PierView::new(Rect::new(0, 0, 80, 24), 6);
        let mut state = PierState::new();
        for motion in [MotionMode::Reduced, MotionMode::Still] {
            for second in [0, 3, 7] {
                state.tick(Duration::from_secs(second), PierFacts::default(), motion);
                let (_, _, turn) = afloat(&state, &view);
                assert_eq!(
                    now(&state, &view).unwrap().pose,
                    WhalePose::rest().head_up(turn)
                );
            }
        }
    }
}
