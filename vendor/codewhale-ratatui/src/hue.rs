//! The small living colors.
//!
//! The sea is one hue, and that is what makes it calm. But people tell things
//! apart by color faster than by reading, so a few other hues are allowed on
//! small things that have to be told apart: a conversation's mark, the verb of
//! a tool, a helper, two letters standing in for a logo.
//!
//! A [`Hue`] never means good, bad or urgent. Those have roles
//! ([`Role::Live`], [`Role::Danger`], [`Role::Attention`]). A hue only says
//! *this one and that one are different*, and it is always beside a word.

use ratatui::style::{Color, Modifier, Style};

use crate::{
    Role, Theme,
    color::{ColorDepth, contrast_ratio, mix_oklab, relative_luminance, rgb},
    detect::Appearance,
};

/// One of seven, in an order that keeps neighbours apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Hue {
    #[default]
    Sky,
    Magenta,
    Gold,
    Seafoam,
    Violet,
    Orange,
    Pink,
}

impl Hue {
    pub const ALL: [Self; 7] = [
        Self::Sky,
        Self::Magenta,
        Self::Gold,
        Self::Seafoam,
        Self::Violet,
        Self::Orange,
        Self::Pink,
    ];

    /// The hue for the `n`th of a few things beside each other.
    #[must_use]
    pub const fn nth(n: usize) -> Self {
        Self::ALL[n % Self::ALL.len()]
    }

    /// The hue something keeps wherever it is named, worked out from a stable
    /// id: the same conversation is the same color everywhere, every time.
    #[must_use]
    pub fn of(id: &str) -> Self {
        let sum = id
            .bytes()
            .fold(7_u32, |sum, byte| (sum * 31 + u32::from(byte)) % 9_973);
        Self::nth(sum as usize)
    }

    const fn dye(self, light: bool) -> u32 {
        match (self, light) {
            (Self::Sky, false) => 0x86bfff,
            (Self::Magenta, false) => 0xee94d6,
            (Self::Gold, false) => 0xf1d08c,
            (Self::Seafoam, false) => 0x76dfca,
            (Self::Violet, false) => 0xbba9ff,
            (Self::Orange, false) => 0xffb387,
            (Self::Pink, false) => 0xffa4b8,
            (Self::Sky, true) => 0x1b56c6,
            (Self::Magenta, true) => 0x9e2b82,
            (Self::Gold, true) => 0x745000,
            (Self::Seafoam, true) => 0x09645c,
            (Self::Violet, true) => 0x5b43b8,
            (Self::Orange, true) => 0x8c4210,
            (Self::Pink, true) => 0xa23054,
        }
    }

    const fn named(self, light: bool) -> Color {
        match (self, light) {
            (Self::Sky, false) => Color::LightBlue,
            (Self::Magenta | Self::Pink, false) => Color::LightMagenta,
            (Self::Gold | Self::Orange, false) => Color::LightYellow,
            (Self::Seafoam, false) => Color::LightCyan,
            (Self::Violet, false) => Color::LightMagenta,
            (Self::Sky, true) => Color::Blue,
            (Self::Magenta | Self::Pink | Self::Violet, true) => Color::Magenta,
            (Self::Gold | Self::Orange, true) => Color::Yellow,
            (Self::Seafoam, true) => Color::Cyan,
        }
    }
}

impl Theme {
    /// `hue` as ink on this theme's page, moved toward its text until it can
    /// be read. Without color it is the theme's plain ink.
    #[must_use]
    pub fn hue(&self, hue: Hue) -> Style {
        let light = self.caps().appearance == Appearance::Light;
        if !self.caps().paints_tokens() {
            return match self.depth() {
                ColorDepth::Monochrome => Style::default(),
                _ => Style::default().fg(hue.named(light)),
            };
        }
        let ink = rgb(hue.dye(light));
        let page = self.token(Role::Background);
        let text = self.token(Role::Foreground);
        Style::default().fg(self.nearest(legible(ink, page, text, 4.6)))
    }

    /// `hue` for something that glows and is never read: more color in it than
    /// in the same hue as ink. `pale` moves it toward the theme's text. `None`
    /// where the terminal shows no hues.
    #[must_use]
    pub fn hue_glow(&self, hue: Hue, pale: f32) -> Option<Color> {
        if !self.caps().paints_tokens() {
            return None;
        }
        let light = self.caps().appearance == Appearance::Light;
        let glow = rgb(match (hue, light) {
            (Hue::Magenta | Hue::Pink, false) => 0xe465c4,
            (Hue::Violet, false) => 0xad88ff,
            _ => hue.dye(light),
        });
        Some(self.nearest(mix_oklab(glow, self.token(Role::Foreground), pale)))
    }

    /// Two letters on a small plate of their own color: what stands in for a
    /// picture. Bold, and brackets are the caller's to add where
    /// [`Theme::paints_grounds`] is false.
    #[must_use]
    pub fn hue_plate(&self, hue: Hue) -> Style {
        let ink = self.hue(hue).add_modifier(Modifier::BOLD);
        let Some(plate) = self.hue_plate_color(hue) else {
            return ink;
        };
        let (Some(dye), text) = (self.hue(hue).fg, self.token(Role::Foreground)) else {
            return ink;
        };
        let (Color::Rgb(..), Color::Rgb(..)) = (dye, plate) else {
            // Quantized: the plate and the ink were each rounded on their own.
            return self
                .fg(Role::Foreground)
                .bg(plate)
                .add_modifier(Modifier::BOLD);
        };
        Style::default()
            .fg(legible(mix_oklab(dye, text, 0.2), plate, text, 4.6))
            .bg(plate)
            .add_modifier(Modifier::BOLD)
    }

    /// The plate alone, for its cut corners.
    #[must_use]
    pub fn hue_plate_color(&self, hue: Hue) -> Option<Color> {
        if !self.paints_grounds() {
            return None;
        }
        let light = self.caps().appearance == Appearance::Light;
        let page = match self.token(Role::Background) {
            page @ Color::Rgb(..) => page,
            _ => rgb(if light { 0xf3f7fd } else { 0x0b1220 }),
        };
        let amount = if light { 0.16 } else { 0.26 };
        Some(self.nearest(mix_oklab(page, rgb(hue.dye(light)), amount)))
    }
}

impl Theme {
    /// The plate as ink, for its cut corners.
    #[must_use]
    pub fn hue_plate_ink(&self, hue: Hue) -> Style {
        self.hue_plate_color(hue)
            .map_or_else(Style::default, |plate| Style::default().fg(plate))
    }
}

/// `ink` moved toward `text` until it reads on `ground`.
pub(crate) fn legible(ink: Color, ground: Color, text: Color, floor: f32) -> Color {
    if relative_luminance(ground).is_none() {
        return ink;
    }
    (0..=20)
        .map(|i| mix_oklab(ink, text, i as f32 / 20.0))
        .find(|ink| contrast_ratio(*ink, ground).is_none_or(|ratio| ratio >= floor))
        .unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TuiPalette, testing::Profile};

    #[test]
    fn a_thing_keeps_its_hue_and_neighbours_differ() {
        assert_eq!(Hue::of("opencode-go"), Hue::of("opencode-go"));
        for n in 0..14 {
            assert_ne!(Hue::nth(n), Hue::nth(n + 1));
        }
    }

    #[test]
    fn hues_and_plates_can_be_read_in_every_theme() {
        for palette in TuiPalette::ALL {
            let theme = if palette.light() {
                Profile::LightTrue.theme()
            } else {
                Profile::DarkTrue.theme()
            }
            .tui_palette(palette);
            let page = theme.color(Role::Background).unwrap();
            for hue in Hue::ALL {
                if let Some(ratio) = contrast_ratio(theme.hue(hue).fg.unwrap(), page) {
                    assert!(ratio >= 4.5, "{} {hue:?} {ratio}", palette.name());
                }
                let plate = theme.hue_plate(hue);
                let ratio = contrast_ratio(plate.fg.unwrap(), plate.bg.unwrap());
                assert!(
                    ratio.is_none_or(|r| r >= 4.5),
                    "{} {hue:?} plate {ratio:?}",
                    palette.name()
                );
            }
        }
    }

    #[test]
    fn limited_terminals_get_what_they_can_show() {
        assert_eq!(
            Profile::NoColor.theme().hue(Hue::Gold),
            Style::default(),
            "no color is no color"
        );
        assert_eq!(
            Profile::Ansi16.theme().hue(Hue::Gold).fg,
            Some(Color::LightYellow)
        );
        for profile in [Profile::Dark256, Profile::Light256] {
            let style = profile.theme().hue(Hue::Violet);
            assert!(matches!(style.fg, Some(Color::Indexed(_))));
        }
    }
}
