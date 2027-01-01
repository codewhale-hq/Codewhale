//! Terminal-native underwater field for the Codewhale transcript.
//!
//! The field is atmosphere, never content: ordinary shell cells share its
//! water column while semantic surfaces such as selections, errors, and code
//! keep their own backgrounds. Painted truecolor themes share the kit's
//! light field. The underwater theme also supports ambient life.

mod launch;
mod visitors;

use std::time::Duration;

use codewhale_ratatui::{
    MotionMode, OceanColumn as NativeColumn, OceanPhase, OceanRamp as NativeRamp,
};
use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::tui::underwater::ShellPhase;
use codewhale_palette::UiTheme;

pub(crate) fn frame_theme(app: &crate::tui::app::App) -> codewhale_ratatui::Theme {
    kit_theme(
        app.ui_theme,
        app.viewport.ocean_caps,
        app.background_color_override.is_some(),
    )
}

pub(crate) fn modal_theme() -> codewhale_ratatui::Theme {
    kit_theme(
        crate::tui::views::active_modal_theme().unwrap_or(codewhale_palette::UI_THEME),
        crate::tui::views::active_modal_caps(),
        false,
    )
}

fn kit_theme(
    ui: UiTheme,
    caps: Option<codewhale_ratatui::Caps>,
    custom_ground: bool,
) -> codewhale_ratatui::Theme {
    use codewhale_ratatui::{Caps, Theme, TuiPalette};
    let mut caps = caps.unwrap_or_else(Caps::detect);
    caps.ascii |= crate::tui::color_compat::ascii_safe_enabled();
    if let Some(appearance) = codewhale_ratatui::detect::appearance_for_background(ui.surface_bg) {
        caps.appearance = appearance;
    }
    let palette = TuiPalette::ALL.into_iter().find(|p| p.name() == ui.name);
    let theme = Theme::new(caps);
    let theme = palette.map_or(theme, |p| theme.tui_palette(p));
    if !matches!(ui.surface_bg, Color::Rgb(..))
        || custom_ground
        || palette.is_none_or(|p| p == TuiPalette::Terminal)
    {
        theme.without_base_ground()
    } else {
        theme
    }
}

pub(crate) fn frame_look(
    theme: codewhale_ratatui::Theme,
) -> std::sync::Arc<codewhale_ratatui::Look> {
    use codewhale_ratatui::Look;
    use std::sync::Arc;
    thread_local! {
        static LOOK: std::cell::RefCell<Option<Arc<Look>>> = const {std::cell::RefCell::new(None)};
    }
    LOOK.with_borrow_mut(|cached| {
        if let Some(look) = cached
            && look.theme == theme
        {
            return Arc::clone(look);
        }
        let look = Arc::new(Look::new(theme));
        *cached = Some(Arc::clone(&look));
        look
    })
}

pub(crate) fn settle_grounds(
    app: &mut crate::tui::app::App,
    look: &codewhale_ratatui::Look,
    buf: &mut Buffer,
) {
    use codewhale_ratatui::Plane;
    let ui = app.ui_theme;
    let grounds = [
        (
            Plane::Yours,
            codewhale_palette::SURFACE_ELEVATED,
            ui.elevated_bg,
        ),
        (Plane::Quiet, codewhale_palette::SURFACE_PANEL, ui.panel_bg),
        (
            Plane::Picked,
            codewhale_palette::SELECTION_BG,
            ui.selection_bg,
        ),
    ];
    let plane = |ground: Color| {
        grounds
            .iter()
            .find(|(_, constant, own)| ground == *constant || ground == *own)
            .map(|(plane, ..)| *plane)
    };
    app.viewport.ocean_semantic_surfaces.retain(|area| {
        buf.cell((area.x, area.y))
            .is_some_and(|cell| plane(cell.bg).is_none() && cell.bg != ui.surface_bg)
    });
    // The transcript uses the host palette. The kit recognizes open water by
    // the actual page color, which differs even on the two named sea themes.
    let page = app.background_color_override.is_none().then(|| {
        look.theme
            .bg(codewhale_ratatui::Role::Background)
            .bg
            .unwrap_or(Color::Reset)
    });
    for cell in &mut buf.content {
        if cell.bg == ui.surface_bg {
            if let Some(page) = page {
                cell.bg = page;
            }
        } else if let Some(color) = plane(cell.bg).and_then(|plane| look.theme.plane_color(plane)) {
            cell.bg = color;
        }
    }
}

pub(crate) fn finish(
    app: &crate::tui::app::App,
    look: &codewhale_ratatui::Look,
    light: codewhale_ratatui::LightField,
    buf: &mut Buffer,
) {
    let conversation = app.view_stack.is_empty()
        && app.agent_focus.is_none()
        && app.onboarding == crate::tui::app::OnboardingState::None;
    in_true_inks(app, buf, |buf| {
        // A space inside a line is part of its text. In a short window
        // a post or plank can otherwise split a Home action in two.
        let mut spaces = Vec::new();
        let width = usize::from(buf.area.width).max(1);
        for (y, row) in buf.content.chunks(width).enumerate() {
            let has_ink = |c: &ratatui::buffer::Cell| {
                let symbol = c.symbol();
                symbol != " " && !symbol.trim().is_empty()
            };
            if let Some(first) = row.iter().position(has_ink)
                && let Some(last) = row.iter().rposition(has_ink)
            {
                spaces.extend(
                    (first..last)
                        .filter(|&x| row[x].symbol() == " ")
                        .map(|x| y * width + x),
                );
            }
        }
        let visitors = conversation
            .then(|| visitors::Scene::place(app, look, buf))
            .flatten();
        if let Some(view) = app.shore.view.filter(|_| conversation) {
            codewhale_ratatui::Pier::new(look, &app.shore.water, view.open_water())
                .finish(light, buf);
        } else {
            look.finish(&light, buf);
        }
        for index in spaces {
            buf.content[index].set_symbol(" ");
        }
        if let Some(scene) = visitors {
            scene.draw(look, buf);
        }
    });
}

pub(crate) fn in_true_inks(
    app: &crate::tui::app::App,
    buf: &mut Buffer,
    finish: impl FnOnce(&mut Buffer),
) {
    let (id, ui) = (app.theme_id, &app.ui_theme);
    let mut last = None;
    let mut inks = Vec::with_capacity(buf.content.len());
    for cell in &mut buf.content {
        let (source, ground) = (cell.fg, cell.bg);
        let ink = match last {
            Some((fg, bg, ink)) if fg == source && bg == ground => ink,
            _ => {
                let ink = codewhale_palette::adapt_fg_for_theme(source, id, ui);
                codewhale_palette::adapt_fg_for_palette_mode(ink, ground, ui.mode)
            }
        };
        last = Some((source, ground, ink));
        inks.push((source, ink));
        cell.fg = ink;
    }
    finish(buf);
    for (cell, (source, ink)) in buf.content.iter_mut().zip(inks) {
        if cell.fg == ink {
            cell.fg = source;
        }
    }
}

/// Minimum empty-water size that earns decorative ambient life when the
/// underwater theme is selected. Below this, content and controls own
/// every cell. Shared by the renderer and idle animation scheduler so redraws
/// are never scheduled for invisible life.
pub const AMBIENT_MIN_WIDTH: u16 = 40;
pub const AMBIENT_MIN_HEIGHT: u16 = 10;
pub const AMBIENT_IDLE_PRESENCE: f32 = 0.85;
pub const AMBIENT_LIFE_INTERVAL_MS: u64 = 250;

/// Ambient-life ink pair, independent of the Deepsea ramp and shaped by what
/// the agent is doing so the marks themselves carry the state at a glance:
/// reasoning dims toward the deep, tool work brightens like a faster current,
/// and a sub-agent pod swims in seafoam — the hue reserved for orchestration.
#[must_use]
pub fn ambient_inks_for_activity(
    theme: &UiTheme,
    activity: crate::tui::ambient_life::AmbientActivity,
) -> (Color, Color) {
    use crate::tui::ambient_life::AmbientActivity;
    let sky = match activity {
        AmbientActivity::Subagents => rgb(theme.accent_secondary).unwrap_or((79, 209, 197)),
        _ => rgb(theme.info).unwrap_or((106, 174, 242)),
    };
    // `mix(sky, base, t)`: larger `t` sits closer to the background — dimmer.
    let (toward_base_a, toward_base_b) = match activity {
        AmbientActivity::Reasoning => (0.58, 0.44),
        AmbientActivity::Reading => (0.50, 0.36),
        AmbientActivity::Tools => (0.30, 0.18),
        AmbientActivity::Subagents => (0.34, 0.22),
        AmbientActivity::Verifying | AmbientActivity::Baseline => (0.42, 0.28),
    };
    // Only the underwater theme owns a painted base column; everywhere else
    // the terminal's own ground (Color::Reset) is the base and the inks fall
    // back to the theme's info lane.
    let mix_base = rgb(theme.surface_bg)
        .or_else(|| OceanRamp::for_theme(theme).and_then(|ramp| rgb(ramp.middle)));
    match mix_base {
        Some(base) => (
            color(mix(sky, base, toward_base_a)),
            color(mix(sky, base, toward_base_b)),
        ),
        None => (theme.info, theme.info),
    }
}

/// Length of the completion breath (the column's settle flourish), ms.
pub const COMPLETION_BREATH_MS: u128 = NativeRamp::COMPLETION_BREATH.as_millis();

/// Extra ms after the breath during which ambient life eases out of view.
pub const SETTLE_MS: u128 = 600;
pub(crate) const COMPLETION_SETTLE_MS: u128 = COMPLETION_BREATH_MS + SETTLE_MS;

/// Ms over which animated life ramps in when a working phase begins.
pub const RAMP_MS: u128 = 450;

/// Smoothstep easing: 0 at t=0, 1 at t=1, zero velocity at both ends.
#[must_use]
pub fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Life presence (0..=1) as a pure function of the monotonic clocks. There is
/// deliberately NO per-frame mutable state here: the same inputs always yield
/// the same output, which keeps ambient-life renders deterministic.
///
/// Rules:
/// - A turn just ended (`completion_elapsed_ms` within the breath) holds full
///   presence so ambient life keeps swimming through the settle flourish.
/// - After the breath, presence eases out over [`SETTLE_MS`] so the water
///   settles instead of snapping from animated to frozen.
/// - Browsing history or the pristine empty state is user-driven: full
///   presence immediately.
/// - A Working/Verifying phase ramps in from `turn_elapsed_ms` over
///   [`RAMP_MS`], giving bursty fast streams a calm, bounded onset.
/// - Everything else is fully static.
#[must_use]
pub fn life_presence(
    completion_elapsed_ms: Option<u128>,
    turn_elapsed_ms: Option<u128>,
    animated: bool,
    browsing_history: bool,
    empty_state: bool,
) -> f32 {
    if let Some(elapsed) = completion_elapsed_ms {
        if elapsed < COMPLETION_BREATH_MS {
            return 1.0;
        }
        let t = (elapsed - COMPLETION_BREATH_MS) as f32 / SETTLE_MS as f32;
        return 1.0 - smoothstep(t);
    }
    if !animated {
        return 0.0;
    }
    if browsing_history || empty_state {
        return 1.0;
    }
    match turn_elapsed_ms {
        Some(elapsed) => smoothstep(elapsed as f32 / RAMP_MS as f32),
        None => 1.0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OceanRamp {
    pub surface: Color,
    pub middle: Color,
    pub deep: Color,
    pub ambient: Color,
    /// Tint for phases that are blocked on the user (Waiting / Approval).
    /// The whole water field warms toward this so "needs you" is legible
    /// from across the room, not only in the phase strip.
    pub attention: Color,
    /// Tint for the Failed outcome: a steady cast, not a pulse — it reports,
    /// it does not ask.
    pub failure: Color,
}

/// One continuous water column shared by every shell band in a frame.
///
/// Individual widgets still own their foreground and semantic surfaces, but
/// ordinary shell backgrounds sample this column with their absolute row.
/// That keeps the header, work strip, transcript, phase line, and composer
/// from each restarting the same miniature gradient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OceanColumn {
    ramp: OceanRamp,
    viewport: Rect,
    directional_light: bool,
    session_depth: u8,
    elapsed_ms: u128,
    completion_elapsed_ms: Option<u128>,
    phase: ShellPhase,
    animated: bool,
    /// Fixed-point (0..=1000) life presence; keeps `Eq` derivable.
    presence: u16,
    context_percent: u8,
    paint_caps: Option<codewhale_ratatui::Caps>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OceanRampCacheIdentity {
    ramp: OceanRamp,
    top: u16,
    height: u16,
    phase_tag: u8,
    animated: bool,
    completion_active: bool,
    presence: u16,
    context_percent: u8,
}

impl OceanRampCacheIdentity {
    fn fingerprint(self) -> u64 {
        const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
        const PRIME: u64 = 0x0000_0100_0000_01b3;

        [
            color_cache_code(self.ramp.surface),
            color_cache_code(self.ramp.middle),
            color_cache_code(self.ramp.deep),
            color_cache_code(self.ramp.ambient),
            color_cache_code(self.ramp.attention),
            color_cache_code(self.ramp.failure),
            u32::from(self.top),
            u32::from(self.height),
            u32::from(self.phase_tag),
            u32::from(self.animated),
            u32::from(self.completion_active),
            u32::from(self.presence),
            u32::from(self.context_percent),
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .fold(OFFSET_BASIS, |state, byte| {
            (state ^ u64::from(byte)).wrapping_mul(PRIME)
        })
    }
}

fn color_cache_code(value: Color) -> u32 {
    match value {
        Color::Reset => 0,
        Color::Black => 1,
        Color::Red => 2,
        Color::Green => 3,
        Color::Yellow => 4,
        Color::Blue => 5,
        Color::Magenta => 6,
        Color::Cyan => 7,
        Color::Gray => 8,
        Color::DarkGray => 9,
        Color::LightRed => 10,
        Color::LightGreen => 11,
        Color::LightYellow => 12,
        Color::LightBlue => 13,
        Color::LightMagenta => 14,
        Color::LightCyan => 15,
        Color::White => 16,
        Color::Indexed(index) => 0x0100_0000 | u32::from(index),
        Color::Rgb(red, green, blue) => 0x0200_0000 | u32::from_be_bytes([0, red, green, blue]),
    }
}

impl OceanColumn {
    // Eight args mirroring the eight column fields; a params struct would
    // only rename the call sites without removing a single decision.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        ramp: OceanRamp,
        viewport: Rect,
        elapsed_ms: u128,
        completion_elapsed_ms: Option<u128>,
        phase: ShellPhase,
        animated: bool,
        presence: u16,
        context_percent: u8,
    ) -> Self {
        Self {
            ramp,
            viewport,
            directional_light: false,
            session_depth: 0,
            elapsed_ms,
            completion_elapsed_ms,
            phase,
            animated,
            presence,
            context_percent: context_percent.min(100),
            paint_caps: None,
        }
    }

    pub(crate) fn still_room(
        viewport: Rect,
        ui: &UiTheme,
        caps: Option<codewhale_ratatui::Caps>,
    ) -> Option<Self> {
        let ramp = OceanRamp::for_theme(ui)?;
        Some(
            Self::new(ramp, viewport, 0, None, ShellPhase::Idle, false, 0, 0)
                .with_paint_caps(caps)
                .with_directional_light(*ui == codewhale_palette::UNDERWATER_UI_THEME),
        )
    }

    #[must_use]
    pub fn color_at_y(self, y: u16) -> Color {
        self.native()
            .color_at_y_with_ramp(y, self.viewport, self.ramp.native())
    }

    fn native(self) -> NativeColumn {
        // The host samples and gates these monotonic clocks once. The pure
        // kit path owns the complete phase/context/presence/settle kernel;
        // ColorCompatBackend remains the current terminal paint authority.
        let motion = if self.animated || self.presence > 0 {
            MotionMode::Full
        } else {
            MotionMode::Still
        };
        let mut column = NativeColumn::new(phase_duration(self.elapsed_ms), motion)
            .phase(native_phase(self.phase))
            .context_percent(self.context_percent)
            .presence(self.presence)
            .oklab_depth(true);
        if let Some(elapsed) = self.completion_elapsed_ms {
            column = column.completion_elapsed(completion_duration(elapsed));
        }
        column
    }

    fn completion_active(self) -> bool {
        self.phase == ShellPhase::Done
            && (self.animated || self.presence > 0)
            && self
                .completion_elapsed_ms
                .is_some_and(|elapsed| elapsed < COMPLETION_BREATH_MS)
    }

    /// Elapsed milliseconds of the completion breath, when active. Ambient
    /// life uses this to time the rare whale cameo on successful turns.
    #[must_use]
    pub fn completion_elapsed_ms(self) -> Option<u128> {
        self.completion_elapsed_ms
    }

    /// Compact phase discriminator for [`crate::tui::ambient_life::OceanRampCache`].
    #[must_use]
    pub fn phase_tag(self) -> u8 {
        match self.phase {
            ShellPhase::Idle => 0,
            ShellPhase::Typing => 1,
            ShellPhase::Working => 2,
            ShellPhase::Verifying => 3,
            ShellPhase::Waiting => 4,
            ShellPhase::Approval => 5,
            ShellPhase::Done => 6,
            ShellPhase::Failed => 7,
        }
    }

    fn ramp_cache_identity(self) -> OceanRampCacheIdentity {
        OceanRampCacheIdentity {
            ramp: self.ramp,
            top: self.viewport.y,
            height: self.viewport.height.max(1),
            phase_tag: self.phase_tag(),
            animated: self.animated,
            completion_active: self.completion_active(),
            presence: self.presence,
            context_percent: self.context_percent,
        }
    }

    /// Deterministic fingerprint of every column input owned by the ramp cache.
    /// Actual colors are encoded explicitly; this never depends on randomized
    /// hashing or debug formatting.
    #[must_use]
    pub fn ramp_fingerprint(self) -> u64 {
        self.ramp_cache_identity().fingerprint()
    }

    #[must_use]
    pub fn with_viewport(mut self, viewport: Rect) -> Self {
        self.viewport = viewport;
        self
    }

    #[must_use]
    pub(crate) fn with_directional_light(mut self, enabled: bool) -> Self {
        self.directional_light = enabled;
        self
    }

    pub(crate) fn with_session_depth(mut self, depth: f32) -> Self {
        self.session_depth = (smoothstep(depth) * 255.0).round() as u8;
        self
    }

    /// Borrowed backend facts for this render snapshot; no detector or store.
    #[must_use]
    pub fn with_paint_caps(mut self, caps: Option<codewhale_ratatui::Caps>) -> Self {
        self.paint_caps = caps;
        self
    }

    pub(crate) fn paint_theme(self, ground: Color) -> Option<codewhale_ratatui::Theme> {
        let mut caps = self.paint_caps?;
        // Equality-matched opaque ground is actual pane evidence. A terminal
        // Reset/named ink supplies no RGB evidence; an OS hint cannot fill it.
        caps.appearance = codewhale_ratatui::detect::appearance_for_background(ground)?;
        if caps.appearance != codewhale_ratatui::detect::Appearance::Dark {
            return None;
        }
        Some(
            codewhale_ratatui::Theme::new(caps)
                .ground(codewhale_ratatui::Ground::Ocean)
                .tui_palette(codewhale_ratatui::TuiPalette::Underwater),
        )
    }

    pub fn paint_matching_native(
        self,
        area: Rect,
        buf: &mut Buffer,
        background: Color,
        ui_theme: &UiTheme,
        protected: &[Rect],
    ) {
        let facts = codewhale_ratatui::ocean::OceanPaintFacts {
            protected,
            ..codewhale_ratatui::ocean::OceanPaintFacts::new(background)
        };
        self.paint_native(area, buf, ui_theme, &facts);
    }

    pub(crate) fn paint_native(
        self,
        area: Rect,
        buf: &mut Buffer,
        ui_theme: &UiTheme,
        facts: &codewhale_ratatui::ocean::OceanPaintFacts<'_>,
    ) {
        if ui_theme.name != codewhale_palette::UNDERWATER_UI_THEME.name {
            return;
        }
        let Some(theme) = self.paint_theme(facts.ground) else {
            return;
        };
        if self.directional_light && theme.caps().paints_tokens() {
            launch::paint(self, area, buf, theme.depth(), ui_theme, facts);
            return;
        }
        let inks = codewhale_ratatui::ocean::OceanContrastInks {
            border: Some(ui_theme.border),
            border_strong: Some(ui_theme.text_hint),
            dim: Some(ui_theme.text_dim),
        };
        let native = self
            .native()
            .ramp(self.ramp.native())
            .viewport(self.viewport)
            .contrast_inks(inks);
        native.apply_native(area, buf, &theme, facts, |cell, water| {
            crate::tui::color_compat::project_ocean_ink(cell, water, theme.depth(), ui_theme)
        });
        if self.animated
            && self.presence > 0
            && area.width >= AMBIENT_MIN_WIDTH
            && area.height >= AMBIENT_MIN_HEIGHT
        {
            let caustics = codewhale_ratatui::ocean::OceanCausticFacts {
                paint: *facts,
                elapsed: Duration::from_millis((self.elapsed_ms % 1_000_000) as u64),
                band_rows: (area.height / 2).clamp(4, 14),
            };
            native.apply_volumetric_caustics(area, buf, &theme, &caustics);
        }
    }

    // Existing pure fixture facade explicitly supplies a synthetic backend.
    // Runtime callers all use the live fact-bearing native facade above.
    #[cfg(test)]
    fn paint_matching(self, area: Rect, buf: &mut Buffer, background: Color) {
        let caps = crate::tui::color_compat::ColorCompatBackend::new(
            std::io::sink(),
            codewhale_palette::ColorDepth::TrueColor,
            codewhale_palette::PaletteMode::Dark,
        )
        .native_ocean_caps();
        self.with_paint_caps(Some(caps)).paint_matching_native(
            area,
            buf,
            background,
            &codewhale_palette::UNDERWATER_UI_THEME,
            &[],
        );
    }
}

impl OceanRamp {
    #[must_use]
    pub fn for_theme(theme: &UiTheme) -> Option<Self> {
        // The painted field exists only under the underwater theme; every
        // other theme leaves the terminal's ground alone. A user-supplied
        // `background_color` rewrites the underwater surfaces through
        // `with_background_color` and remains the source of truth there.
        if theme.name != codewhale_palette::UNDERWATER_UI_THEME.name {
            return None;
        }

        let default = *theme == codewhale_palette::UNDERWATER_UI_THEME;
        Some(Self {
            // The authored Codewhale water column: unmistakably blue all the
            // way to the floor. These restrained ocean shades sit between the
            // shell's ink surfaces and its ambient blue, so the field gains
            // depth without becoming a saturated blue panel.
            surface: if default {
                Color::Rgb(0x0b, 0x2c, 0x53)
            } else {
                NativeRamp::SURFACE
            },
            middle: if default {
                Color::Rgb(0x09, 0x22, 0x41)
            } else {
                NativeRamp::MIDDLE
            },
            deep: NativeRamp::DEEP,
            ambient: if default {
                Color::Rgb(0x2a, 0x5e, 0x91)
            } else {
                NativeRamp::AMBIENT
            },
            attention: theme.warning,
            failure: theme.error_fg,
        })
    }

    fn native(self) -> NativeRamp {
        NativeRamp::new(
            self.surface,
            self.middle,
            self.deep,
            self.ambient,
            self.attention,
            self.failure,
        )
    }

    #[cfg(test)]
    #[must_use]
    pub fn color_at_context(self, row: u16, height: u16, context_percent: u8) -> Color {
        self.native()
            .color_at_context_oklab(row, height, context_percent)
    }

    #[cfg(test)]
    #[must_use]
    pub fn color_at_phase_context(
        self,
        row: u16,
        height: u16,
        elapsed_ms: u128,
        phase: ShellPhase,
        context_percent: u8,
    ) -> Color {
        self.native().color_at_phase_context_oklab(
            row,
            height,
            phase_duration(elapsed_ms),
            native_phase(phase),
            context_percent,
        )
    }

    #[cfg(test)]
    #[must_use]
    pub fn color_at_completion_context(
        self,
        row: u16,
        height: u16,
        elapsed_ms: u128,
        context_percent: u8,
    ) -> Color {
        self.native().color_at_completion_context(
            row,
            height,
            completion_duration(elapsed_ms),
            context_percent,
        )
    }
}

fn native_phase(phase: ShellPhase) -> OceanPhase {
    match phase {
        ShellPhase::Idle => OceanPhase::Idle,
        ShellPhase::Typing => OceanPhase::Typing,
        ShellPhase::Working => OceanPhase::Working,
        ShellPhase::Verifying => OceanPhase::Verifying,
        ShellPhase::Waiting => OceanPhase::Waiting,
        ShellPhase::Approval => OceanPhase::Approval,
        ShellPhase::Done => OceanPhase::Done,
        ShellPhase::Failed => OceanPhase::Failed,
    }
}

fn phase_duration(elapsed_ms: u128) -> Duration {
    Duration::from_millis((elapsed_ms % 90_000) as u64)
}

fn completion_duration(elapsed_ms: u128) -> Duration {
    Duration::from_millis(elapsed_ms.min(COMPLETION_BREATH_MS) as u64)
}

#[must_use]
fn rgb(value: Color) -> Option<(u8, u8, u8)> {
    match value {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        _ => None,
    }
}

#[must_use]
fn color((r, g, b): (u8, u8, u8)) -> Color {
    Color::Rgb(r, g, b)
}

#[must_use]
pub fn mix_colors(from: Color, to: Color, amount: f32) -> Color {
    match (rgb(from), rgb(to)) {
        (Some(_), Some(_)) => codewhale_ratatui::color::mix_oklab(from, to, amount),
        _ => from,
    }
}

#[must_use]
fn mix(from: (u8, u8, u8), to: (u8, u8, u8), amount: f32) -> (u8, u8, u8) {
    let amount = amount.clamp(0.0, 1.0);
    let channel = |a: u8, b: u8| {
        (f32::from(a) + (f32::from(b) - f32::from(a)) * amount)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (
        channel(from.0, to.0),
        channel(from.1, to.1),
        channel(from.2, to.2),
    )
}

#[cfg(test)]
#[path = "ocean/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ocean/guarded_tests.rs"]
mod guarded_tests;

#[cfg(test)]
mod frame_tests {
    use super::*;
    use crate::tui::test_support::{test_app_with_options, test_tui_options};
    use codewhale_ratatui::{
        Bar, Caps, LightField, Picture, TuiPalette, color::ColorDepth, detect::Appearance,
    };

    #[test]
    fn frame_look_keeps_graphics_identity_and_honors_ground_ownership() {
        let mut app = test_app_with_options(test_tui_options("."));
        let frame = Rect::new(0, 0, 80, 24);
        app.ui_theme = codewhale_palette::ThemeId::Underwater.ui_theme();
        app.background_color_override = None;
        for depth in [
            ColorDepth::TrueColor,
            ColorDepth::Ansi256,
            ColorDepth::Ansi16,
            ColorDepth::Monochrome,
        ] {
            app.viewport.ocean_caps = Some(Caps {
                depth,
                ascii: false,
                appearance: Appearance::Dark,
            });
            let theme = frame_theme(&app);
            let look = frame_look(theme);
            assert_eq!(look.sea.is_some(), depth == ColorDepth::TrueColor);
            assert!(std::sync::Arc::ptr_eq(&look, &frame_look(theme)));
            let mut buf = Buffer::empty(frame);
            look.begin(frame, &mut buf);
            assert!(Picture::Kitty(1234567).place(Rect::new(3, 0, 2, 1), &mut buf));
            let old = buf.clone();
            let layout = Bar::new(&[], &[]).layout(frame);
            let field = LightField::new(frame, layout.surface())
                .context_percent(70)
                .behind(Rect::new(0, 15, 80, 9), frame, 0.4);
            look.finish(&field, &mut buf);
            for x in 3..5 {
                assert_eq!(buf[(x, 0)].symbol(), old[(x, 0)].symbol());
                assert_eq!(buf[(x, 0)].fg, old[(x, 0)].fg);
                assert_eq!(buf[(x, 0)].diff_option, old[(x, 0)].diff_option);
            }
            if depth != ColorDepth::TrueColor {
                assert_eq!(buf, old);
            } else {
                assert_ne!(buf, old);
            }
            assert!(frame_look(theme.without_base_ground()).sea.is_none());
            assert!(
                frame_look(theme.tui_palette(TuiPalette::Terminal))
                    .sea
                    .is_none()
            );
        }
    }
}
