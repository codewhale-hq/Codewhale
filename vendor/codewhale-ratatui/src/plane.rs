//! What things are made of: planes of glass, and light.
//!
//! A panel in a terminal is usually a box drawn around some words. A box adds
//! four lines the eye has to read before it gets to them. Here a panel is a
//! *plane*: a sheet of glass one small step lighter than the water behind it,
//! with a single lit edge where the light catches the top. The step says "in
//! front", the edge says "starts here", and there is nothing else to read.
//!
//! Each [`Plane`] has one job. A theme that already has good glass keeps it;
//! any other theme gets planes worked out from its page, its text color and
//! its own light, so every theme has the same five steps without anyone
//! picking them.

use ratatui::style::{Color, Style};

use crate::{
    Role, Theme, TuiGround, TuiPalette,
    color::{
        ColorDepth, contrast_ratio, ground_to_ansi256, mix_oklab, relative_luminance, rgb,
        rgb_to_ansi256, tint_keeping_luminance_oklab,
    },
    sea::carrying,
};

/// A sheet of glass, by what it is for. From nearest the water to nearest you.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plane {
    /// The bar, on whichever edge it sits.
    Bar,
    /// Something to look at and not touch: a step list, code, a fact sheet.
    Quiet,
    /// Your own words, and the box you type them in.
    Yours,
    /// What you opened: a sheet, a menu, a dialog.
    Raised,
    /// The row or tab you are on.
    Picked,
}

impl Plane {
    pub const ALL: [Self; 5] = [
        Self::Bar,
        Self::Quiet,
        Self::Yours,
        Self::Raised,
        Self::Picked,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Quiet => "quiet",
            Self::Yours => "yours",
            Self::Raised => "raised",
            Self::Picked => "picked",
        }
    }

    /// The role this plane is where a theme has no glass of its own.
    #[must_use]
    pub const fn role(self) -> Role {
        match self {
            Self::Bar => Role::Sidebar,
            Self::Quiet => Role::Surface,
            Self::Yours | Self::Raised => Role::Hover,
            Self::Picked => Role::Selected,
        }
    }

    const fn ground(self) -> TuiGround {
        match self {
            Self::Bar => TuiGround::Header,
            Self::Quiet => TuiGround::Panel,
            Self::Yours => TuiGround::Composer,
            Self::Raised => TuiGround::Elevated,
            Self::Picked => TuiGround::Selection,
        }
    }

    /// How far from the page toward the text this plane is.
    const fn step(self) -> f32 {
        match self {
            Self::Bar => 0.085,
            Self::Quiet => 0.06,
            Self::Yours => 0.12,
            Self::Raised => 0.13,
            Self::Picked => 0.19,
        }
    }
}

/// The line of light, from its deep start to its bright leading end.
const LINE_DARK: [(u32, f32); 5] = [
    (0x2458c4, 0.0),
    (0x4a94ef, 0.46),
    (0x7bcdf3, 0.76),
    (0x98eedb, 0.94),
    (0xe9fff8, 1.0),
];
const LINE_LIGHT: [(u32, f32); 5] = [
    (0x9dbdf0, 0.0),
    (0x4a86e2, 0.42),
    (0x1a68c9, 0.78),
    (0x0c8b8b, 0.95),
    (0x0a6c68, 1.0),
];

impl Theme {
    /// Paint a plane: its color as a ground, or nothing where this terminal
    /// shows no grounds. Glass then has only its lit edge.
    #[must_use]
    pub fn plane(&self, plane: Plane) -> Style {
        self.plane_color(plane)
            .map_or_else(Style::default, |color| Style::default().bg(color))
    }

    /// The color of `plane` here, or `None` where grounds do not paint.
    #[must_use]
    pub fn plane_color(&self, plane: Plane) -> Option<Color> {
        if !self.paints_grounds() {
            return None;
        }
        let page = self.token(Role::Background);
        let own = match self.native_palette() {
            Some(palette) => palette.ground(plane.ground()),
            None => self.token(plane.role()),
        };
        let authored = matches!(
            self.native_palette(),
            Some(TuiPalette::Deep | TuiPalette::Shallows)
        );
        let color = if authored || !matches!(page, Color::Rgb(..)) || self.is_a_step(own, page) {
            own
        } else {
            let soft = if relative_luminance(page).is_some_and(|l| l > 0.35) {
                0.62
            } else {
                1.0
            };
            let step = plane.step() * soft;
            self.with_its_light(mix_oklab(page, self.token(Role::Foreground), step))
        };
        Some(match (self.depth(), color) {
            (ColorDepth::Ansi256, Color::Rgb(r, g, b)) => {
                Color::Indexed(ground_to_ansi256(r, g, b))
            }
            (_, color) => color,
        })
    }

    /// A step with the theme's own light in it, as bright as it was: water, not
    /// slate. Codewhale's own theme takes the blue of the logo.
    fn with_its_light(&self, step: Color) -> Color {
        let hex = |color| match color {
            Color::Rgb(r, g, b) => Some(u32::from_be_bytes([0, r, g, b])),
            _ => None,
        };
        let light = if self.native_palette() == Some(TuiPalette::Underwater) {
            Some((LINE_DARK[0].0, 0.45))
        } else {
            hex(self.token(Role::Accent)).map(|accent| (accent, 0.3))
        };
        match (hex(step), light) {
            (Some(step), Some((light, much))) => {
                rgb(tint_keeping_luminance_oklab(step, light, much))
            }
            _ => step,
        }
    }

    /// A plane as ink, for its half cells and cut edges. Where the plane does
    /// not show, it is the theme's quiet line instead.
    #[must_use]
    pub fn plane_ink(&self, plane: Plane) -> Style {
        match self.plane_color(plane) {
            Some(color) if self.plane_shows(plane) => Style::default().fg(color),
            _ => self.fg(Role::Border),
        }
    }

    /// The page as ink: what shows through a cut in a plane.
    #[must_use]
    pub fn page_ink(&self) -> Style {
        match self.bg(Role::Background).bg {
            Some(color) => Style::default().fg(color),
            None => self.fg(Role::Border),
        }
    }

    /// `amount` of `plane` laid over whatever `ground` is here: how a
    /// selected row fades along its length. Terminals that cannot mix colors
    /// get the whole plane.
    #[must_use]
    pub fn plane_over(&self, ground: Color, plane: Plane, amount: f32) -> Style {
        let Some(color) = self.plane_color(plane) else {
            return Style::default();
        };
        let under = if ground == Color::Reset {
            self.bg(Role::Background).bg.unwrap_or(ground)
        } else {
            ground
        };
        if self.depth() == ColorDepth::TrueColor
            && matches!((under, color), (Color::Rgb(..), Color::Rgb(..)))
        {
            Style::default().bg(mix_oklab(under, color, crate::light::unit(amount)))
        } else {
            Style::default().bg(color)
        }
    }

    /// `ground` in the soft shadow of a pane in front of it, or `None` where
    /// this terminal cannot darken a color a little.
    #[must_use]
    pub fn shaded(&self, ground: Color) -> Option<Style> {
        let page = self.bg(Role::Background).bg?;
        let ground = if ground == Color::Reset { page } else { ground };
        if self.depth() != ColorDepth::TrueColor || !matches!(ground, Color::Rgb(..)) {
            return None;
        }
        // A shadow on paper is the color of the ink, not of soot.
        let light = relative_luminance(page).is_some_and(|l| l > 0.35);
        let (dark, amount) = if light {
            (self.color(Role::Foreground)?, 0.11)
        } else {
            (Color::Rgb(0, 0, 0), 0.4)
        };
        Some(Style::default().bg(mix_oklab(ground, dark, amount)))
    }

    /// `ink` moved `amount` of the way to `light`: light passing over a word.
    /// Unchanged where colors cannot be mixed.
    #[must_use]
    pub fn toward(&self, ink: Style, light: Color, amount: f32) -> Style {
        match (ink.fg, light) {
            (Some(from @ Color::Rgb(..)), Color::Rgb(..))
                if self.depth() == ColorDepth::TrueColor =>
            {
                ink.fg(mix_oklab(from, light, crate::light::unit(amount)))
            }
            _ => ink,
        }
    }

    /// Words and their ground, faded: the ink toward its ground, and the
    /// ground toward the page. `None` where the terminal cannot mix them.
    #[must_use]
    pub fn faded(&self, ink: Color, ground: Color, amount: f32) -> Option<Style> {
        let page = self.bg(Role::Background).bg?;
        let ink = if ink == Color::Reset {
            self.color(Role::Foreground)?
        } else {
            ink
        };
        let under = if ground == Color::Reset { page } else { ground };
        if self.depth() != ColorDepth::TrueColor
            || !matches!(
                (ink, under, page),
                (Color::Rgb(..), Color::Rgb(..), Color::Rgb(..))
            )
        {
            return None;
        }
        let amount = crate::light::unit(amount);
        let sunk = mix_oklab(under, page, amount);
        Some(Style::default().fg(mix_oklab(ink, sunk, amount)).bg(sunk))
    }

    /// Whether `own` is already glass: off the page, toward the text, and not
    /// so far that it is a block of color.
    fn is_a_step(&self, own: Color, page: Color) -> bool {
        let (Some(own_l), Some(page_l), Some(text_l)) = (
            relative_luminance(own),
            relative_luminance(page),
            relative_luminance(self.token(Role::Foreground)),
        ) else {
            return false;
        };
        let toward_text = (own_l - page_l) * (text_l - page_l) > 0.0;
        toward_text && contrast_ratio(own, page).is_some_and(|ratio| (1.035..1.9).contains(&ratio))
    }

    /// Whether two planes look different here. At 256 colors neighbours can
    /// land on one color, and a component then needs its edge.
    #[must_use]
    pub fn plane_shows(&self, plane: Plane) -> bool {
        self.plane_color(plane)
            .is_some_and(|color| self.color(Role::Background) != Some(color))
    }

    /// Ink for a lit edge: the light catching the top of a pane. `sun` is how
    /// near this cell is to the light, `0.0..=1.0`. Falls back to the theme's
    /// quiet line.
    #[must_use]
    pub fn glint(&self, plane: Plane, sun: f32) -> Style {
        if self.depth() != ColorDepth::TrueColor || !self.paints_grounds() {
            return self.fg(Role::Border);
        }
        let (Some(ground), Some(accent)) = (self.plane_color(plane), self.color(Role::Accent))
        else {
            return self.fg(Role::Border);
        };
        if !matches!((ground, accent), (Color::Rgb(..), Color::Rgb(..))) {
            return self.fg(Role::Border);
        }
        let white = Color::Rgb(255, 255, 255);
        let light = relative_luminance(ground).is_some_and(|l| l > 0.35);
        Style::default().fg(if light {
            white
        } else {
            mix_oklab(
                ground,
                mix_oklab(accent, white, 0.55),
                crate::light::unit(sun),
            )
        })
    }

    /// Ink for the line of light: how full something is. `at` runs from `0.0`
    /// at its deep start to `1.0` at the bright leading end.
    #[must_use]
    pub fn line(&self, at: f32) -> Style {
        if self.depth() != ColorDepth::TrueColor || !self.paints_grounds() {
            return self.fg(Role::Accent);
        }
        let at = crate::light::unit(at);
        let line = match self.native_palette() {
            Some(TuiPalette::Deep | TuiPalette::Underwater) => &LINE_DARK,
            Some(TuiPalette::Shallows) => &LINE_LIGHT,
            // Another theme's line is its own accent coming up to its text.
            _ => {
                let (Some(accent), Some(text), Some(page)) = (
                    self.color(Role::Accent),
                    self.color(Role::Foreground),
                    self.color(Role::Background),
                ) else {
                    return self.fg(Role::Accent);
                };
                if !matches!(page, Color::Rgb(..)) {
                    return self.fg(Role::Accent);
                }
                let color = if at < 0.6 {
                    mix_oklab(page, accent, 0.55 + 0.45 * at / 0.6)
                } else {
                    mix_oklab(accent, text, 0.6 * (at - 0.6) / 0.4)
                };
                return Style::default().fg(color);
            }
        };
        let to = line
            .iter()
            .position(|(_, stop)| at <= *stop)
            .unwrap_or(4)
            .max(1);
        let ((from, a), (next, b)) = (line[to - 1], line[to]);
        Style::default().fg(mix_oklab(rgb(from), rgb(next), (at - a) / (b - a)))
    }

    /// The color of light where it lands on something, or `None` where light
    /// is not drawn: use [`Theme::asks`] there.
    #[must_use]
    pub fn beam_color(&self) -> Option<Color> {
        if self.depth() != ColorDepth::TrueColor || !self.paints_grounds() {
            return None;
        }
        let page = self.color(Role::Background)?;
        let accent = self.color(Role::Accent)?;
        let text = self.color(Role::Foreground)?;
        if !matches!(
            (page, accent, text),
            (Color::Rgb(..), Color::Rgb(..), Color::Rgb(..))
        ) {
            return None;
        }
        if relative_luminance(page)? > 0.35 {
            return Some(mix_oklab(page, accent, 0.30));
        }
        let fill = match self.native_palette() {
            Some(TuiPalette::Deep) => self.color(Role::Primary)?,
            _ => accent,
        };
        Some(carrying(fill, text, 4.6))
    }

    /// The heading of something that needs the person, on terminals where
    /// light cannot land on it: plain inverse video, which no terminal lacks.
    #[must_use]
    pub fn asks(&self) -> Style {
        let bold = self
            .fg(Role::Foreground)
            .add_modifier(ratatui::style::Modifier::BOLD);
        if self.beam_color().is_some() {
            bold
        } else {
            bold.add_modifier(ratatui::style::Modifier::REVERSED)
        }
    }

    /// `color` as this terminal can show it.
    pub(crate) fn nearest(&self, color: Color) -> Color {
        match (self.depth(), color) {
            (ColorDepth::Ansi256, Color::Rgb(r, g, b)) => Color::Indexed(rgb_to_ansi256(r, g, b)),
            (_, color) => color,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Profile;

    #[test]
    fn every_theme_has_the_same_five_steps_toward_its_text() {
        for palette in TuiPalette::ALL {
            for profile in [Profile::DarkTrue, Profile::LightTrue] {
                let theme = profile.theme().tui_palette(palette);
                let page = theme.color(Role::Background).unwrap();
                let Some(page_l) = relative_luminance(page) else {
                    continue; // a page the terminal owns
                };
                let text_l = relative_luminance(theme.color(Role::Foreground).unwrap()).unwrap();
                for plane in Plane::ALL {
                    let color = theme.plane_color(plane).unwrap();
                    let step = relative_luminance(color).unwrap() - page_l;
                    let white_paper = palette == TuiPalette::Shallows;
                    assert!(
                        step * (text_l - page_l) > 0.0 || white_paper,
                        "{} {plane:?} steps toward the text",
                        palette.name()
                    );
                    assert!(
                        contrast_ratio(color, page).unwrap() < 2.0,
                        "{} {plane:?} is glass, not a block",
                        palette.name()
                    );
                }
            }
        }
    }

    #[test]
    fn worked_out_planes_are_the_themes_own_water_and_not_slate() {
        for (palette, reddest) in [(TuiPalette::Underwater, false), (TuiPalette::Dracula, true)] {
            let theme = Profile::DarkTrue.theme().tui_palette(palette);
            let Some(Color::Rgb(r, g, b)) = theme.plane_color(Plane::Bar) else {
                panic!("{} has a bar", palette.name());
            };
            assert!(b > g + 20, "{} is blue or violet", palette.name());
            assert_eq!(r > g, reddest, "{}", palette.name());
        }
    }

    #[test]
    fn words_can_be_read_on_the_beam_and_every_other_terminal_gets_inverse_video() {
        for palette in TuiPalette::ALL {
            let theme = Profile::DarkTrue.theme().tui_palette(palette);
            if let Some(beam) = theme.beam_color() {
                let ink = theme.color(Role::Foreground).unwrap();
                assert!(
                    contrast_ratio(ink, beam).unwrap() >= 4.5,
                    "{}",
                    palette.name()
                );
            }
        }
        for profile in [
            Profile::Dark256,
            Profile::Ansi16,
            Profile::NoColor,
            Profile::Ascii,
        ] {
            let theme = profile.theme();
            assert_eq!(theme.beam_color(), None);
            assert!(
                theme
                    .asks()
                    .add_modifier
                    .contains(ratatui::style::Modifier::REVERSED),
                "{}",
                profile.name()
            );
        }
    }
}
