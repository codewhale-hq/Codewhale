//! Visual craft studio: demonstrates OKLab perceptual light, volumetric ocean
//! caustics, sculpted specular frames, translucent buffer-blended drop shadows,
//! micro-beveled pills, eighth-cell segmented meters, translucent area-fill
//! Braille curves, and dual-harmonic luminous border shimmer.
//!
//! Run with: `cargo run --example craft`
//! Keys: `p` cycle profile, `m` cycle motion, `g` toggle pressure gradient,
//! `d` toggle floating dialog with translucent shadow, `q` / `Esc` quit.

use std::{
    io,
    time::{Duration, Instant},
};

use codewhale_ratatui::{
    DataSparkline, DataTrend, Depth, Dialog, DialogWidth, KeyHint, KeyHints, MeterSegment,
    MicroBadge, MotionMode, MotionPolicy, OceanColumn, OceanPhase, Paint, Panel, Role,
    SegmentedMeter, Theme,
    ocean::{OceanCausticFacts, OceanPaintFacts},
    paint_border_shimmer, paint_working_glow_oklab,
    testing::Profile,
};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    text::{Line, Span},
    widgets::Widget,
};

struct CraftDemoState {
    profile_index: usize,
    motion: MotionMode,
    pressure_gradient: bool,
    show_dialog: bool,
}

impl CraftDemoState {
    fn new() -> Self {
        Self {
            profile_index: 0,
            motion: MotionMode::Full,
            pressure_gradient: true,
            show_dialog: true,
        }
    }

    fn profile(&self) -> Profile {
        Profile::ALL[self.profile_index % Profile::ALL.len()]
    }

    fn draw(&self, area: Rect, buf: &mut Buffer, elapsed: Duration) {
        let theme: Theme = self.profile().theme();
        buf.set_style(area, theme.bg(Role::Background));

        let ocean = OceanColumn::new(elapsed, self.motion)
            .phase(OceanPhase::Working)
            .oklab_depth(true)
            .viewport(area);
        ocean.apply(area, buf, &theme);

        if let Some(base_bg) = theme.color(Role::Background) {
            let caustics = OceanCausticFacts {
                paint: OceanPaintFacts::new(base_bg),
                elapsed,
                band_rows: (area.height / 2).clamp(6, 16),
            };
            ocean.apply_volumetric_caustics(area, buf, &theme, &caustics);
        }

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .margin(1)
            .constraints([
                Constraint::Length(3),
                Constraint::Length(4),
                Constraint::Min(9),
                Constraint::Length(3),
            ])
            .split(area);

        let header = Panel::new(Depth::Overlay)
            .title("Codewhale Ratatui 0.2.2 · Optical Craft Studio")
            .aside(format!("{} · {:?}", self.profile().name(), self.motion))
            .focused(true)
            .specular(true);
        let header_body = header.draw(chunks[0], buf, &theme);
        if !header_body.is_empty() {
            let mut spans = Vec::new();
            spans.extend(
                MicroBadge::new("OKLab")
                    .role(Role::Accent)
                    .dot(true)
                    .spans(&theme),
            );
            spans.push(Span::raw(" "));
            spans.extend(MicroBadge::new("Caustics").role(Role::Live).spans(&theme));
            spans.push(Span::raw(" "));
            spans.extend(
                MicroBadge::new("Specular")
                    .role(Role::Attention)
                    .spans(&theme),
            );
            Line::from(spans).render(header_body, buf);
        }
        if let (Some(base), Some(accent), Some(fg)) = (
            theme.color(Role::BorderStrong),
            theme.color(Role::Accent),
            theme.color(Role::Foreground),
        ) {
            let policy = MotionPolicy::new(self.motion, &theme);
            paint_border_shimmer(buf, chunks[0], elapsed, policy, base, accent, fg);
        }

        let meter_panel = Panel::new(Depth::Overlay)
            .title("Context Window")
            .aside("auto-compact at 80%")
            .specular(true);
        let meter_body = meter_panel.draw(chunks[1], buf, &theme);
        let segments = [
            MeterSegment::new("System", 24_000.0, Role::Accent),
            MeterSegment::new("History", 78_000.0, Role::Live),
            MeterSegment::new("Tools", 34_000.0, Role::Attention),
            MeterSegment::new("Diffs", 16_000.0, Role::Subagent),
        ];
        SegmentedMeter::new(&segments, 200_000.0)
            .label("Budget")
            .threshold(0.80)
            .pressure_gradient(self.pressure_gradient)
            .show_legend(true)
            .summary("152k / 200k (76%)")
            .paint(meter_body, buf, &theme);

        let chart_panel = Panel::new(Depth::Overlay)
            .title("Streaming Throughput")
            .aside("OKLab area-fill")
            .specular(true);
        let chart_body = chart_panel.draw(chunks[2], buf, &theme);
        let values: Vec<f64> = (0..64)
            .map(|i| {
                let x = f64::from(i) / 6.0;
                52.0 + 28.0 * x.sin() + 14.0 * (x * 2.1).cos() + f64::from(i % 5) * 2.0
            })
            .collect();
        if chart_body.height >= 2 {
            let trend_area = Rect {
                height: chart_body.height.saturating_sub(1),
                ..chart_body
            };
            DataTrend::new("Tokens/s", &values)
                .unit("tok/s")
                .rows(trend_area.height)
                .area_fill(true)
                .paint(trend_area, buf, &theme);
            let spark_area = Rect {
                y: chart_body.bottom().saturating_sub(1),
                height: 1,
                ..chart_body
            };
            DataSparkline::new("Burst", &values[32..])
                .unit("tok/s")
                .area_fill(true)
                .paint(spark_area, buf, &theme);
        }

        let footer_area = chunks[3];
        let working_label = "Synthesizing optical light pass…";
        Line::from(Span::styled(working_label, theme.fg(Role::Live))).render(
            Rect::new(
                footer_area.x + 1,
                footer_area.y,
                footer_area.width.saturating_sub(2),
                1,
            ),
            buf,
        );
        if let (Some(highlight), Some(bg)) =
            (theme.color(Role::Foreground), theme.color(Role::Background))
        {
            paint_working_glow_oklab(
                buf,
                Rect::new(
                    footer_area.x + 1,
                    footer_area.y,
                    footer_area.width.saturating_sub(2),
                    1,
                ),
                working_label,
                elapsed,
                MotionPolicy::new(self.motion, &theme),
                highlight,
                bg,
            );
        }

        let hints = KeyHints::new(vec![
            KeyHint::new("p", "profile"),
            KeyHint::new("m", "motion"),
            KeyHint::new("g", "gradient"),
            KeyHint::new("d", "dialog"),
            KeyHint::new("q", "quit"),
        ]);
        hints.paint(
            Rect::new(
                footer_area.x + 1,
                footer_area.y.saturating_add(1),
                footer_area.width.saturating_sub(2),
                1,
            ),
            buf,
            &theme,
        );

        if self.show_dialog {
            let dialog_hints = KeyHints::new(vec![
                KeyHint::new("d", "hide modal"),
                KeyHint::new("p", "next profile"),
            ]);
            let body = Dialog::new()
                .title("Elevated Floating Modal")
                .width(DialogWidth::Narrow)
                .body_rows(2)
                .hints(&dialog_hints)
                .specular(true)
                .shadow(true)
                .draw(area, buf, &theme);
            if body.height >= 2 {
                Line::from(Span::styled(
                    "Translucent OKLab shadow blends real ocean & chart",
                    theme.fg(Role::Foreground),
                ))
                .render(Rect { height: 1, ..body }, buf);
                Line::from(Span::styled(
                    "cells underneath with half-block vertical offsets.",
                    theme.fg(Role::Muted),
                ))
                .render(
                    Rect {
                        y: body.y + 1,
                        height: 1,
                        ..body
                    },
                    buf,
                );
            }
        }
    }
}

fn main() -> io::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let started = Instant::now();
    let mut state = CraftDemoState::new();
    let result = loop {
        let elapsed = started.elapsed();
        terminal.draw(|frame| {
            state.draw(frame.area(), frame.buffer_mut(), elapsed);
        })?;
        if event::poll(Duration::from_millis(40))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => break Ok(()),
                KeyCode::Char('p') => {
                    state.profile_index = (state.profile_index + 1) % Profile::ALL.len();
                }
                KeyCode::Char('m') => {
                    state.motion = match state.motion {
                        MotionMode::Full => MotionMode::Reduced,
                        MotionMode::Reduced => MotionMode::Still,
                        MotionMode::Still => MotionMode::Full,
                    };
                }
                KeyCode::Char('g') => state.pressure_gradient = !state.pressure_gradient,
                KeyCode::Char('d') => state.show_dialog = !state.show_dialog,
                _ => {}
            }
        }
    };

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
}
