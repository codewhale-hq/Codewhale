use super::solid_mark::SolidMark;
use super::{
    AmbientActivity, AmbientFrameStats, WhaleCameo, is_open_water, occupied_text_bounds, ocean,
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::Line,
};
use std::sync::LazyLock;

const WIDTH: u16 = 18;
const HEIGHT: u16 = 6;
pub(super) const DURATION_MS: u128 = 2_400;
struct CameoFrame {
    buffer: Buffer,
    marks: u32,
}

static SOLO: LazyLock<CameoFrame> = LazyLock::new(|| frame("other · drift"));
static POD: LazyLock<CameoFrame> = LazyLock::new(|| frame("agent · pod"));

fn frame(label: &str) -> CameoFrame {
    let mut buffer = Buffer::empty(Rect::new(0, 0, WIDTH, HEIGHT));
    let art = Rect::new(0, 0, WIDTH, HEIGHT - 1);
    if let Some(mark) = SolidMark::fitting(art.width, art.height) {
        mark.paint(art, &mut buffer, |_| Style::default());
    }
    let x = WIDTH.saturating_sub(label.chars().count() as u16) / 2;
    buffer.set_string(x, HEIGHT - 1, label, Style::default());
    let marks = buffer.content.iter().filter(|c| c.symbol() != " ").count() as u32;
    CameoFrame { buffer, marks }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    area: Rect,
    buf: &mut Buffer,
    ink: Color,
    lines: &[Line<'_>],
    presence: f32,
    whale: WhaleCameo,
    activity: AmbientActivity,
    stats: &mut AmbientFrameStats,
) {
    let Some(age) = whale.elapsed_ms.filter(|age| *age < DURATION_MS) else {
        return;
    };
    if presence <= 0.0 {
        return;
    }
    let transcript_has_text = lines
        .iter()
        .any(|line| occupied_text_bounds(line).is_some());
    let pod = activity == AmbientActivity::Subagents;
    let frame = if pod { &*POD } else { &*SOLO };
    let slots: &[i32] = if pod { &[-1, 0, 1] } else { &[0] };
    for (index, slot) in slots.iter().enumerate() {
        let age = age + index as u128 * 240;
        if age >= DURATION_MS {
            continue;
        }
        let progress = age as f64 / DURATION_MS as f64;
        let x = i32::from(whale.anchor_x) - i32::from(area.x) - i32::from(WIDTH / 2)
            + slot * i32::from(WIDTH)
            + (progress * 4.0).round() as i32;
        let y = i32::from(whale.anchor_y) - i32::from(area.y) - i32::from(HEIGHT / 2);
        stats.marks_built += frame.marks;
        // Do not clamp off-screen pod members into one overlapping creature.
        if x < 0
            || y < 0
            || x + i32::from(WIDTH) > i32::from(area.width)
            || y + i32::from(HEIGHT) > i32::from(area.height)
        {
            stats.marks_clipped += frame.marks;
            continue;
        }
        let (x, y) = (x as u16, y as u16);
        let marks = || {
            frame
                .buffer
                .content
                .iter()
                .enumerate()
                .filter(|(_, c)| c.symbol() != " ")
        };
        // Atomically withhold body and label, and keep the cameo out of the
        // transcript column entirely while any transcript text is on screen.
        if transcript_has_text
            || marks()
                .any(|(i, _)| !is_open_water(lines, x + i as u16 % WIDTH, y + i as u16 / WIDTH, 1))
        {
            stats.marks_skipped_text += frame.marks;
            continue;
        }
        let glow = (0.36 + 0.24 * (progress * std::f64::consts::PI).sin()) as f32;
        for (i, source) in marks() {
            let point = (area.x + x + i as u16 % WIDTH, area.y + y + i as u16 / WIDTH);
            let Some(cell) = buf.cell_mut(point) else {
                stats.marks_clipped += 1;
                continue;
            };
            // The existing theme owns all habitat ink. No category colour,
            // especially Failure red, is introduced into completion chrome.
            // Ambient ink is already calibrated against the ocean. Applying
            // the standalone canvas alpha again would dim it twice.
            let alpha = (glow * presence).clamp(0.0, 1.0);
            let fg = ocean::mix_colors(cell.bg, ink, alpha);
            cell.set_symbol(source.symbol()).set_fg(fg);
            stats.marks_painted += 1;
            stats.cells_written += 1;
        }
    }
}
