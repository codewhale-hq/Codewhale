//! Dock panel icons from `codewhale-design/icons` (`SYSTEM.md` section 7).
//!
//! Each icon renders through the same three-step fallback as [`Logo`](crate::Logo):
//! 1. a real terminal picture ([`LogoShow::Pictures`]) when handed a [`Picture`];
//! 2. a 4×2 braille glyph ([`LogoShow::Dots`]) when there is room (`>= 4×2`);
//! 3. a 2-cell text fallback ([`LogoShow::Letters`]), or ASCII when needed.
//!
//! [`DockIconKind::Context`] also accepts a live `0.0..=1.0` fill level so the
//! icon fills up as the conversation's context budget fills.

use ratatui::{buffer::Buffer, layout::Rect, style::Style};

use crate::{
    Hue, LogoShow, Paint, Picture, Role, Theme, WorkbarPanel, dock_icons::DOCK_ICONS, dots::Dots,
    text,
};

/// One of the bar's dock icons.
///
/// The first nine correspond 1-to-1 with [`WorkbarPanel`]; [`Self::Model`] is
/// the sparkle fallback when a model has no provider logo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DockIconKind {
    Tasks,
    Fleet,
    Terminal,
    Files,
    Context,
    Git,
    Cost,
    Jobs,
    Notes,
    Model,
}

impl DockIconKind {
    /// The nine workbar panels in dock display order: the seven everyday tools
    /// first, followed by the two rare tools (`Jobs`, `Notes`) that stay hidden
    /// when empty and closed.
    pub const PANEL_ORDER: [Self; 9] = [
        Self::Tasks,
        Self::Fleet,
        Self::Terminal,
        Self::Files,
        Self::Context,
        Self::Git,
        Self::Cost,
        Self::Jobs,
        Self::Notes,
    ];

    /// All ten exported dock icons.
    pub const ALL: [Self; 10] = [
        Self::Tasks,
        Self::Fleet,
        Self::Terminal,
        Self::Files,
        Self::Context,
        Self::Git,
        Self::Cost,
        Self::Jobs,
        Self::Notes,
        Self::Model,
    ];

    #[must_use]
    pub const fn from_panel(panel: WorkbarPanel) -> Self {
        match panel {
            WorkbarPanel::Tasks => Self::Tasks,
            WorkbarPanel::Fleet => Self::Fleet,
            WorkbarPanel::Terminal => Self::Terminal,
            WorkbarPanel::Files => Self::Files,
            WorkbarPanel::Context => Self::Context,
            WorkbarPanel::Git => Self::Git,
            WorkbarPanel::Cost => Self::Cost,
            WorkbarPanel::Jobs => Self::Jobs,
            WorkbarPanel::Notes => Self::Notes,
        }
    }

    #[must_use]
    pub const fn panel(self) -> Option<WorkbarPanel> {
        match self {
            Self::Tasks => Some(WorkbarPanel::Tasks),
            Self::Fleet => Some(WorkbarPanel::Fleet),
            Self::Terminal => Some(WorkbarPanel::Terminal),
            Self::Files => Some(WorkbarPanel::Files),
            Self::Context => Some(WorkbarPanel::Context),
            Self::Git => Some(WorkbarPanel::Git),
            Self::Cost => Some(WorkbarPanel::Cost),
            Self::Jobs => Some(WorkbarPanel::Jobs),
            Self::Notes => Some(WorkbarPanel::Notes),
            Self::Model => None,
        }
    }

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Tasks => 0,
            Self::Fleet => 1,
            Self::Terminal => 2,
            Self::Files => 3,
            Self::Context => 4,
            Self::Git => 5,
            Self::Cost => 6,
            Self::Jobs => 7,
            Self::Notes => 8,
            Self::Model => 9,
        }
    }

    /// Stem of the canonical SVG in `codewhale-design/icons/<name>.svg`.
    #[must_use]
    pub const fn design_name(self) -> &'static str {
        DOCK_ICONS[self.index()].design_name
    }

    /// Human-readable label for this icon.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self.panel() {
            Some(panel) => panel.label(),
            None => "Model",
        }
    }

    /// Default small living hue for this icon when lit.
    #[must_use]
    pub const fn default_hue(self) -> Hue {
        match self {
            Self::Tasks | Self::Model => Hue::Sky,
            Self::Fleet => Hue::Pink,
            Self::Terminal | Self::Jobs => Hue::Seafoam,
            Self::Files | Self::Notes => Hue::Gold,
            Self::Context => Hue::Violet,
            Self::Git => Hue::Magenta,
            Self::Cost => Hue::Orange,
        }
    }

    /// Whether this panel is rare (`Jobs`, `Notes`) and stays hidden in the
    /// strip when empty and closed.
    #[must_use]
    pub const fn rare(self) -> bool {
        matches!(self, Self::Jobs | Self::Notes)
    }

    /// Complete SVG document for hosts that rasterize SVGs themselves.
    #[must_use]
    pub fn svg(self, color_hex: &str, fill: Option<f32>) -> String {
        let data = &DOCK_ICONS[self.index()];
        let mut inner = String::new();
        if self == Self::Context {
            let level = fill.unwrap_or(0.0).clamp(0.0, 1.0);
            let h = 15.6 * level;
            let y = 20.0 - h;
            if h > 0.4 {
                inner.push_str(
                    "<defs><clipPath id=\"cx\"><rect x=\"9.6\" y=\"4.1\" width=\"4.8\" height=\"15.8\" rx=\"2.4\"/></clipPath></defs>",
                );
                inner.push_str(&format!(
                    "<rect x=\"9\" y=\"{y:.2}\" width=\"6\" height=\"{h:.2}\" fill=\"{color_hex}\" fill-opacity=\"0.78\" stroke=\"none\" clip-path=\"url(#cx)\"/>"
                ));
            }
            // Strip the static wave in the source SVG so live fill owns the interior.
            let stripped = strip_context_wave(data.svg_inner);
            inner.push_str(&stripped);
        } else {
            inner.push_str(data.svg_inner);
        }
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"1.5 1.5 21 21\" fill=\"none\" stroke=\"{color_hex}\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{inner}</svg>"
        )
    }
}

fn strip_context_wave(inner: &str) -> String {
    if let Some(start) = inner.find("M9.4 13.2c")
        && let Some(rel) = inner[start + 1..].find('M')
    {
        let mut out = String::with_capacity(inner.len());
        out.push_str(&inner[..start]);
        out.push_str("M9 3");
        out.push_str(&inner[start + 1 + rel..]);
        return out;
    }
    inner.to_owned()
}

/// A painted dock icon.
#[derive(Clone, Debug, PartialEq)]
pub struct DockIcon<'a> {
    kind: DockIconKind,
    hue: Option<Hue>,
    role: Option<Role>,
    quiet: bool,
    fill: Option<f32>,
    picture: Option<Picture<'a>>,
    show: LogoShow,
}

impl<'a> DockIcon<'a> {
    #[must_use]
    pub const fn new(kind: DockIconKind) -> Self {
        Self {
            kind,
            hue: Some(kind.default_hue()),
            role: None,
            quiet: false,
            fill: None,
            picture: None,
            show: LogoShow::Letters,
        }
    }

    #[must_use]
    pub const fn kind(&self) -> DockIconKind {
        self.kind
    }

    #[must_use]
    pub const fn hue(mut self, hue: Hue) -> Self {
        self.hue = Some(hue);
        self
    }

    /// The ink of what it has to say, where that means something: amber for a
    /// context that is nearly full.
    #[must_use]
    pub const fn role(mut self, role: Role) -> Self {
        self.role = Some(role);
        self
    }

    /// Paint in muted ink instead of a living hue (used when a tool is empty
    /// and closed).
    #[must_use]
    pub const fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    /// Live `0.0..=1.0` fill level, used by [`DockIconKind::Context`].
    #[must_use]
    pub const fn fill(mut self, fill: f32) -> Self {
        self.fill = Some(fill);
        self
    }

    /// The picture, already handed to the terminal at the size it is about to
    /// be painted.
    #[must_use]
    pub const fn picture(mut self, picture: Picture<'a>) -> Self {
        self.picture = Some(picture);
        self
    }

    #[must_use]
    pub const fn show(mut self, show: LogoShow) -> Self {
        self.show = show;
        self
    }

    #[must_use]
    pub const fn is_quiet(&self) -> bool {
        self.quiet
    }

    #[must_use]
    pub const fn fill_level(&self) -> Option<f32> {
        self.fill
    }

    #[must_use]
    pub const fn chosen_hue(&self) -> Option<Hue> {
        self.hue
    }

    fn style(&self, theme: &Theme) -> Style {
        if self.quiet {
            theme.fg(Role::Muted)
        } else if let Some(role) = self.role {
            theme.fg(role)
        } else if let Some(hue) = self.hue {
            theme.hue(hue)
        } else {
            theme.fg(Role::Foreground)
        }
    }

    fn text_fallback(&self, ascii: bool) -> &'static str {
        if self.kind == DockIconKind::Context
            && let Some(fill) = self.fill
        {
            let level = fill.clamp(0.0, 1.0);
            let idx = (level * 4.0).round() as usize;
            const UNICODE: [&str; 5] = ["○ ", "◔ ", "◑ ", "◕ ", "● "];
            const ASCII: [&str; 5] = ["o ", "c ", "C ", "O ", "# "];
            return if ascii { ASCII[idx] } else { UNICODE[idx] };
        }
        let data = &DOCK_ICONS[self.kind.index()];
        if ascii { data.ascii } else { data.text }
    }

    fn paint_dots(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let data = &DOCK_ICONS[self.kind.index()];
        let mut dots = Dots::new(4, 2);
        let fill_rows = if self.kind == DockIconKind::Context {
            let level = self.fill.unwrap_or(0.0).clamp(0.0, 1.0);
            (level * 5.0).round() as usize
        } else {
            0
        };
        for (y, &row_bits) in data.dots.iter().enumerate() {
            for x in 0..8 {
                let mut lit = (row_bits >> (7 - x)) & 1 == 1;
                if self.kind == DockIconKind::Context
                    && fill_rows > 0
                    && (3..=4).contains(&x)
                    && (1..=5).contains(&y)
                    && y >= 6usize.saturating_sub(fill_rows)
                {
                    lit = true;
                }
                if lit {
                    dots.add(x as f32, y as f32, None, 1.0);
                }
            }
        }
        dots.paint(area, buf, theme, self.style(theme), 0.5);
    }
}

impl Paint for DockIcon<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        if self.show == LogoShow::Pictures
            && let Some(picture) = &self.picture
            && picture.place(area, buf)
        {
            return;
        }
        if self.show != LogoShow::Letters
            && area.width >= 4
            && area.height >= 2
            && !theme.ascii()
            && theme.caps().paints_tokens()
        {
            self.paint_dots(area, buf, theme);
            return;
        }
        let glyph = self.text_fallback(theme.ascii());
        let clipped = text::truncate(glyph, usize::from(area.width), theme.ascii());
        buf.set_string(area.x, area.y, clipped, self.style(theme));
    }
}
