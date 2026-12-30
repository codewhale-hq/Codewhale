//! What the whale is wearing.
//!
//! The desktop's seven inks, exactly: two blues along the back, a paler one
//! where light passes over it, ice and seafoam at the throat. Lavender and coral
//! are for the shapes it turns into. So it is the same whale in both places, and
//! none of its colors has to stand for anything.
//!
//! This is the only place a component gets many hues at once, and it stays
//! small: a mark, a shape at work, one whale in a great deal of water.

use ratatui::style::{Color, Style};

use crate::{
    Role, Theme,
    color::{ColorDepth, rgb, rgb_to_ansi256},
    detect::Appearance,
};

/// One of the whale's seven inks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CoatInk {
    /// The deeper blue of its back.
    #[default]
    Deep,
    Blue,
    /// Where a band of light passes over it.
    Sky,
    /// Near white: the brightest point of a shape.
    Ice,
    /// The seafoam of its throat.
    Foam,
    Lavender,
    /// The one warm dot: a broken line, something let go.
    Coral,
}

impl CoatInk {
    pub const ALL: [Self; 7] = [
        Self::Deep,
        Self::Blue,
        Self::Sky,
        Self::Ice,
        Self::Foam,
        Self::Lavender,
        Self::Coral,
    ];
}

const NIGHT: [u32; 7] = [
    0x4689ff, 0x79baff, 0x9bdfff, 0xe1fffc, 0x85f4da, 0xbcb0ff, 0xffb4a5,
];
const DAY: [u32; 7] = [
    0x174fc0, 0x2274d2, 0x3a97e0, 0x0f62ae, 0x0c8f7f, 0x7a5cd8, 0xc65040,
];

/// The coat, dyed for one theme. Build it when the theme changes and keep it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coat {
    /// `None` where the terminal shows no hues.
    inks: Option<[Color; 7]>,
    plain: Style,
}

impl Coat {
    #[must_use]
    pub fn new(theme: &Theme) -> Self {
        let dye = if theme.caps().appearance == Appearance::Light {
            DAY
        } else {
            NIGHT
        };
        let inks = theme.caps().paints_tokens().then(|| {
            dye.map(|hex| match (theme.depth(), rgb(hex)) {
                (ColorDepth::Ansi256, Color::Rgb(r, g, b)) => {
                    Color::Indexed(rgb_to_ansi256(r, g, b))
                }
                (_, ink) => ink,
            })
        });
        Self {
            inks,
            plain: theme.fg(Role::Accent),
        }
    }

    #[must_use]
    pub fn ink(&self, ink: CoatInk) -> Style {
        self.color(ink)
            .map_or(self.plain, |color| Style::default().fg(color))
    }

    pub(crate) fn color(&self, ink: CoatInk) -> Option<Color> {
        self.inks.map(|inks| inks[ink as usize])
    }

    /// The style where this terminal shows no hues.
    #[must_use]
    pub const fn plain(&self) -> Style {
        self.plain
    }
}

/// Where on the whale a dot is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Skin {
    Back,
    Throat,
    /// A fold of the throat.
    Pleat,
}

/// The ink of a dot of the whale and how strong it is, `t` seconds in: the
/// desktop's `living.ts`, at rest. `x` and `y` are on a lattice 48 across,
/// centred, and `seed` is the dot's own.
pub(crate) fn light_on(skin: Skin, x: f32, y: f32, seed: f32, t: f32) -> (CoatInk, f32) {
    let crest = (0.5 + 0.5 * (x * 0.114 + y * 0.084 - t * 0.89).cos()).powi(5);
    let ink = match skin {
        Skin::Pleat => CoatInk::Foam,
        Skin::Throat if seed < 0.62 => CoatInk::Ice,
        Skin::Throat => CoatInk::Foam,
        Skin::Back if crest > 0.81 && seed > 0.32 => CoatInk::Sky,
        Skin::Back if y < 1.0 || seed > 0.61 => CoatInk::Blue,
        Skin::Back => CoatInk::Deep,
    };
    (ink, 0.74 + 0.19 * seed + 0.07 * crest)
}

/// A dot's own number, by its place on the lattice.
pub(crate) fn seed_at(x: usize, y: usize) -> f32 {
    let n = (1.0 + x as f64 * 57.87 + y as f64 * 7.905).sin() * 43_758.545_3;
    (n - n.floor()) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{color::contrast_ratio, testing::Profile};

    #[test]
    fn it_wears_the_desktops_inks() {
        let coat = Coat::new(&Profile::DarkTrue.theme().sea());
        assert_eq!(coat.color(CoatInk::Deep), Some(rgb(0x4689ff)));
        assert_eq!(coat.color(CoatInk::Foam), Some(rgb(0x85f4da)));
    }

    #[test]
    fn light_passes_over_its_back_and_leaves_it_blue_again() {
        let inks = |t| {
            let mut seen = [0; 7];
            for y in 0..20 {
                for x in 0..20 {
                    let seed = seed_at(x, y);
                    let (ink, strength) =
                        light_on(Skin::Back, x as f32 - 10.0, y as f32 - 10.0, seed, t);
                    assert!((0.7..=1.0).contains(&strength));
                    seen[ink as usize] += 1;
                }
            }
            seen
        };
        let sky = CoatInk::Sky as usize;
        let band: Vec<_> = (0..70).map(|i| inks(i as f32 / 10.0)[sky]).collect();
        assert!(band.iter().any(|n| *n > 60), "a band crosses it: {band:?}");
        assert!(band.contains(&0), "and is gone again: {band:?}");
    }

    #[test]
    fn every_ink_can_be_seen_on_its_own_page() {
        for profile in [Profile::DarkTrue, Profile::LightTrue] {
            let theme = profile.theme().sea();
            let page = theme.color(Role::Background).unwrap();
            let coat = Coat::new(&theme);
            for ink in CoatInk::ALL {
                let color = coat.color(ink).unwrap();
                assert!(contrast_ratio(color, page).unwrap() >= 2.6, "{ink:?}");
            }
        }
    }

    #[test]
    fn without_hues_it_is_one_plain_ink() {
        for profile in [Profile::Ansi16, Profile::NoColor, Profile::Ascii] {
            let theme = profile.theme();
            let coat = Coat::new(&theme);
            assert_eq!(coat.ink(CoatInk::Foam), theme.fg(Role::Accent));
        }
    }
}
