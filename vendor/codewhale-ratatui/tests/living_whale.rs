//! The whale: the logo at rest, loose when it moves, and never a thin fish.

use std::time::Duration;

use codewhale_ratatui::{
    Coat, LivingWhale, MotionMode, Paint, Theme, WhalePose, WorkKind, WorkShape, testing::Profile,
};
use ratatui::{buffer::Buffer, layout::Rect};

fn dark() -> Theme {
    Profile::DarkTrue.theme().sea()
}

fn draw(pose: WhalePose, area: Rect, theme: &Theme) -> Buffer {
    let coat = Coat::new(theme);
    let mut buf = Buffer::empty(area);
    LivingWhale::new(&coat)
        .pose(pose)
        .paint(area, &mut buf, theme);
    buf
}

/// Dots of it, and the box they are in, in dots.
fn shape(buf: &Buffer) -> (usize, (u16, u16)) {
    const BITS: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
    let (mut count, mut from, mut to) = (0, (u16::MAX, u16::MAX), (0, 0));
    for at in buf.area.positions() {
        let bits = buf[at].symbol().chars().next().map_or(0, u32::from);
        let Some(bits) = bits.checked_sub(0x2800).filter(|bits| *bits < 256) else {
            continue;
        };
        for (dy, pair) in BITS.iter().enumerate() {
            for (dx, bit) in pair.iter().enumerate() {
                if bits & bit != 0 {
                    let (x, y) = (at.x * 2 + dx as u16, at.y * 4 + dy as u16);
                    count += 1;
                    from = (from.0.min(x), from.1.min(y));
                    to = (to.0.max(x), to.1.max(y));
                }
            }
        }
    }
    (
        count,
        (
            to.0.saturating_sub(from.0) + 1,
            to.1.saturating_sub(from.1) + 1,
        ),
    )
}

#[test]
fn equivalent_head_angles_keep_the_same_scale_and_direction() {
    let theme = dark();
    for (w, h) in [(12, 6), (40, 20)] {
        let area = Rect::new(0, 0, w, h);
        for angle in [-135.0, -90.0, -45.0] {
            let pose = WhalePose::swimming(0.2);
            let reference = draw(pose.head_up(angle), area, &theme);
            let wrapped = draw(pose.head_up(angle + 360.0), area, &theme);
            let mut painted = 0;
            let mut different = 0;
            for at in area.positions() {
                let symbol = reference[at].symbol();
                painted += usize::from(symbol != " ");
                different += usize::from(symbol != wrapped[at].symbol());
            }
            // Equivalent rotations can round to opposite sides of a dot.
            assert!(
                painted > 0 && different <= painted / 20 + 1,
                "{w}x{h} at {angle}: {different} changed cells of {painted}"
            );
        }
    }
}

#[test]
fn it_never_lets_go_so_far_that_it_is_a_thin_fish() {
    let area = Rect::new(0, 0, 48, 20);
    for asked in [0.6, 0.9, 1.0, 40.0, f32::INFINITY] {
        for tail in [-90.0, 0.0, 90.0] {
            let pose = WhalePose::rest().loose(asked).tail(tail);
            assert_eq!(pose.tail(tail), WhalePose::rest().loose(0.6).tail(tail));
            let (_, (wide, tall)) = shape(&draw(pose, area, &dark()));
            assert!(tall * 5 >= wide * 2, "{asked} {tail}: {wide} by {tall}");
        }
    }
    assert_eq!(WhalePose::rest().loose(f32::NAN), WhalePose::rest());
}

#[test]
fn it_is_as_big_at_rest_as_when_it_stretches() {
    let area = Rect::new(0, 0, 40, 20);
    let (rest, _) = shape(&draw(WhalePose::rest(), area, &dark()));
    for tenth in 0..92 {
        let pose = WhalePose::resting(tenth as f32 / 10.0);
        let (now, _) = shape(&draw(pose, area, &dark()));
        let share = now as f32 / rest as f32;
        assert!((0.8..1.25).contains(&share), "{tenth}: {share}");
    }
}

#[test]
fn at_rest_it_breathes_and_comes_back_to_the_logo() {
    let area = Rect::new(0, 0, 40, 20);
    let at = |seconds| draw(WhalePose::resting(seconds), area, &dark());
    assert_ne!(at(6.6), at(0.0), "it stretches");
    let logo = draw(WhalePose::rest(), area, &dark());
    let (same, all) = logo
        .content()
        .iter()
        .zip(at(0.0).content())
        .fold((0, 0), |(same, all), (a, b)| {
            (same + usize::from(a.symbol() == b.symbol()), all + 1)
        });
    assert!(
        same * 100 > all * 85,
        "{same} of {all} cells are the logo's"
    );
}

#[test]
fn it_fits_in_any_room_and_says_nothing_where_it_cannot() {
    let coat = Coat::new(&dark());
    for width in [0, 7, 8, 11, 20, 61] {
        for height in [0, 3, 4, 9, 25] {
            for pose in [
                WhalePose::rest(),
                WhalePose::swimming(0.2).head_up(-66.0),
                WhalePose::swimming(0.5).turned(120.0).leaning(17.0),
            ] {
                let area = Rect::new(2, 1, width, height);
                let mut buf = Buffer::empty(Rect::new(0, 0, 66, 28));
                LivingWhale::new(&coat)
                    .pose(pose)
                    .paint(area, &mut buf, &dark());
                let drawn = buf
                    .area
                    .positions()
                    .filter(|at| buf[*at].symbol() != " ")
                    .inspect(|at| assert!(area.contains(*at), "{area:?} at {at:?}"))
                    .count();
                assert_eq!(drawn > 0, width >= 8 && height >= 4, "{area:?}");
            }
        }
    }
}

#[test]
fn light_passes_over_it_only_where_things_may_move() {
    let theme = dark();
    let coat = Coat::new(&theme);
    let area = Rect::new(0, 0, 30, 14);
    let at = |ms, motion| {
        let mut buf = Buffer::empty(area);
        LivingWhale::new(&coat)
            .clock(Duration::from_millis(ms), motion)
            .paint(area, &mut buf, &theme);
        buf
    };
    assert_ne!(at(0, MotionMode::Full), at(2_000, MotionMode::Full));
    for motion in [MotionMode::Reduced, MotionMode::Still] {
        assert_eq!(at(0, motion), at(2_000, motion));
    }
}

#[test]
fn a_shape_at_rest_is_the_whale_and_one_at_work_begins_as_it() {
    let theme = dark();
    let coat = Coat::new(&theme);
    let area = Rect::new(0, 0, 10, 4);
    let draw = |shape: WorkShape<'_>| {
        let mut buf = Buffer::empty(area);
        shape.paint(area, &mut buf, &theme);
        buf
    };
    let rest = draw(WorkShape::resting(&coat));
    let settled = draw(WorkShape::new(&coat, WorkKind::Done));
    assert_eq!(rest, settled);
    for mode in [MotionMode::Reduced, MotionMode::Still] {
        assert_eq!(
            draw(WorkShape::resting(&coat).clock(Duration::from_secs(6), mode)),
            settled
        );
    }
    let (dots, _) = shape(&rest);
    assert!(dots > 60, "{dots}");
    let since = |ms| {
        let reads = WorkShape::new(&coat, WorkKind::Reading)
            .since(Duration::from_millis(ms))
            .clock(Duration::from_millis(ms), MotionMode::Full);
        draw(reads)
    };
    let alike = |a: &Buffer, b: &Buffer| {
        a.content()
            .iter()
            .zip(b.content())
            .filter(|(a, b)| a.symbol() == b.symbol())
            .count()
    };
    let begins = draw(
        WorkShape::new(&coat, WorkKind::Done)
            .since(Duration::ZERO)
            .clock(Duration::ZERO, MotionMode::Full),
    );
    assert!(alike(&since(0), &begins) > alike(&since(2_000), &begins));
}
