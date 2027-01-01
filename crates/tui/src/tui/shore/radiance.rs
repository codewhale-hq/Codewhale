use std::time::{Duration, Instant};

use codewhale_ratatui::{
    CoatInk, Look, WorkKind,
    color::{contrast_ratio, mix_oklab},
};
use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::Rect,
    style::Color,
};

use crate::tui::{app::App, composer_chrome::Water};

#[derive(Default, Debug)]
pub(super) struct Radiance {
    draft: Option<(usize, usize)>,
    edited: Option<Instant>,
    pending: Option<Duration>,
}

impl Radiance {
    pub(super) fn observe(&mut self, app: &App, enabled: bool, now: Instant) {
        let draft = (app.input.len(), app.cursor_position);
        let previous = self.draft.replace(draft);
        if !enabled || draft.0 == 0 || app.selection_anchor.is_some() {
            self.edited = None;
        } else if previous.is_some_and(|(len, _)| len != draft.0) {
            self.edited = Some(now);
        }
    }

    fn strength(&self, now: Instant) -> f32 {
        let Some(edited) = self.edited else {
            return 0.0;
        };
        let t = (now.saturating_duration_since(edited).as_secs_f32() / 0.82).min(1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    pub(super) fn moving(&self) -> bool {
        self.strength(Instant::now()) > 0.0
    }

    pub(super) fn shape(
        &mut self,
        old: Option<WorkKind>,
        work: Option<WorkKind>,
        now: Duration,
        animate: bool,
    ) -> Option<WorkKind> {
        let immediate = |kind| {
            matches!(
                kind,
                None | Some(
                    WorkKind::Asking
                        | WorkKind::Approving
                        | WorkKind::Compacting
                        | WorkKind::Done
                        | WorkKind::Offline
                )
            )
        };
        if old == work || !animate || immediate(old) || immediate(work) {
            self.pending = None;
            return work;
        }
        let since = self.pending.get_or_insert(now);
        if now.saturating_sub(*since) < Duration::from_millis(180) {
            return old;
        }
        self.pending = None;
        work
    }
}

pub(crate) fn illuminate(
    app: &App,
    look: &Look,
    water: Water,
    cursor: Option<(u16, u16)>,
    buf: &mut Buffer,
) {
    if look.sea.is_none()
        || app.shore.pool != Some(water.pool)
        || app.shore.away
        || app.attention_hold_active()
        || !app.motion_policy().allows_decorative()
        || app.launch.visible
        || look.theme.ascii()
    {
        return;
    }
    let Some((x, y)) = cursor.filter(|&p| water.text.contains(p.into())) else {
        return;
    };
    let amount = app.shore.radiance.strength(Instant::now());
    if amount <= 0.0 {
        return;
    }
    let (Some(sky), Some(foam)) = (
        look.coat.ink(CoatInk::Sky).fg,
        look.coat.ink(CoatInk::Foam).fg,
    ) else {
        return;
    };
    let region = Rect::new(x.saturating_sub(22), y.saturating_sub(2), 45, 5)
        .intersection(water.pool)
        .intersection(buf.area);
    let base = buf[(x, y)].bg;
    if !matches!(base, Color::Rgb(..)) {
        return;
    }
    for at in region.positions() {
        if water.foot.is_some_and(|foot| at.y >= foot.y) {
            continue;
        }
        let cell = &mut buf[at];
        if cell.bg != base || cell.diff_option != CellDiffOption::None || !cell.modifier.is_empty()
        {
            continue;
        }
        let dx = f32::from(at.x) - f32::from(x);
        let dy = f32::from(at.y.abs_diff(y));
        let band = (-0.013 * (dx + 4.0).powi(2) - 0.63 * dy * dy).exp();
        let core = (-0.085 * dx * dx - 1.35 * dy * dy).exp();
        let bg = mix_oklab(
            mix_oklab(base, sky, amount * band * 0.115),
            foam,
            amount * core * 0.085,
        );
        if cell.symbol() == " " || contrast_ratio(cell.fg, bg).is_some_and(|ratio| ratio >= 4.5) {
            cell.set_bg(bg);
        }
    }
}
