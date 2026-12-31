#![allow(clippy::print_stdout)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use codewhale_palette::ThemeId;
use codewhale_ratatui::{
    Caps, Coat, LightField, LivingWhale, MotionMode, Paint, PierFacts, PierState, PierView,
    Surface, WhalePose, WorkKind, color::ColorDepth, detect::Appearance,
};
use ratatui::{buffer::Buffer, layout::Rect};

use crate::tui::{
    app::OnboardingState,
    frame_rate_limiter::MIN_FRAME_INTERVAL,
    ocean::{finish, frame_look, frame_theme},
    test_support::{test_app_with_options, test_tui_options},
};

fn report(phase: &str, area: Rect, samples: &mut [Duration]) {
    samples.sort_unstable();
    let n = samples.len();
    let over = samples
        .iter()
        .filter(|&&time| time > MIN_FRAME_INTERVAL)
        .count();
    println!(
        "{phase} {}x{} samples={n} median_us={} p95_us={} worst_us={} over_budget={over} budget_ns={}",
        area.width,
        area.height,
        samples[(n - 1) / 2].as_micros(),
        samples[(n * 95).div_ceil(100) - 1].as_micros(),
        samples[n - 1].as_micros(),
        MIN_FRAME_INTERVAL.as_nanos(),
    );
}

#[test]
#[ignore = "opt-in terminal logo snapshot and frame measurements"]
fn resting_logo_and_pier_frame_budget() {
    let mut app = test_app_with_options(test_tui_options("."));
    app.onboarding = OnboardingState::None;
    app.theme_id = ThemeId::Underwater;
    app.ui_theme = app.theme_id.ui_theme();
    app.background_color_override = None;
    app.viewport.ocean_caps = Some(Caps {
        depth: ColorDepth::TrueColor,
        ascii: false,
        appearance: Appearance::Dark,
    });
    assert!(app.view_stack.is_empty() && app.agent_focus.is_none());
    let theme = frame_theme(&app);
    let look = frame_look(theme);
    let coat = Coat::new(&theme);
    let logo = Rect::new(0, 0, 40, 20);
    let mut rest = Buffer::empty(logo);
    LivingWhale::new(&coat)
        .pose(WhalePose::rest())
        .paint(logo, &mut rest, &theme);
    assert!(
        rest.content
            .iter()
            .any(|cell| !cell.symbol().trim().is_empty())
    );
    println!(
        "LivingWhale rest 40x20 Underwater truecolor debug_assertions={}",
        cfg!(debug_assertions)
    );
    for row in rest.content.chunks(usize::from(logo.width)) {
        println!(
            "{}",
            row.iter().map(|cell| cell.symbol()).collect::<String>()
        );
    }
    let mut buf = Buffer::empty(logo);
    for (label, motion) in [
        ("logo-rest", MotionMode::Reduced),
        ("logo-swim", MotionMode::Full),
    ] {
        let mut samples = Vec::new();
        for frame in 0..108 {
            let elapsed = Duration::from_millis(frame * 33);
            let pose = if motion == MotionMode::Full {
                WhalePose::swimming(elapsed.as_secs_f32())
            } else {
                WhalePose::rest()
            };
            buf.reset();
            let start = Instant::now();
            LivingWhale::new(&coat)
                .pose(pose)
                .clock(elapsed, motion)
                .paint(logo, black_box(&mut buf), &theme);
            let time = start.elapsed();
            if frame >= 8 {
                samples.push(time);
            }
            if motion == MotionMode::Reduced {
                assert_eq!(buf, rest);
            }
        }
        if motion == MotionMode::Full {
            assert_ne!(buf, rest);
        }
        report(label, logo, &mut samples);
    }

    for (width, height) in [(80, 24), (120, 36)] {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        app.shore.water = PierState::new();
        app.shore.view = Some(PierView::new(area, 6));
        let mut now = Duration::ZERO;
        let step = Duration::from_millis(50);
        for (phase, open, work, length) in [
            ("warmup", false, None, Duration::from_millis(400)),
            ("pier-rest", false, None, Duration::from_secs(3)),
            ("pier-dive", true, Some(WorkKind::Reading), PierState::DOWN),
            ("seated", true, Some(WorkKind::Reading), step),
            ("pier-rise", true, Some(WorkKind::Compacting), PierState::UP),
            ("air", true, Some(WorkKind::Compacting), step),
            ("pier-breath", true, None, PierState::BREATH),
        ] {
            let facts = PierFacts {
                open,
                context: Some(0.2),
                work,
                reading: None,
            };
            let mut samples = Vec::new();
            for _ in 0..length.as_millis().div_ceil(step.as_millis()) {
                buf.reset();
                look.begin(area, &mut buf);
                let start = Instant::now();
                app.shore.water.tick(now, facts, MotionMode::Full);
                finish(
                    &app,
                    &look,
                    LightField::new(area, Surface::Open),
                    black_box(&mut buf),
                );
                samples.push(start.elapsed());
                now += step;
            }
            if phase == "pier-dive" {
                assert!(app.shore.water.diving());
            }
            if phase.starts_with("pier-") {
                report(phase, area, &mut samples);
            }
        }
    }
}
