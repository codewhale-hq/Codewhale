//! A provider's logo, as close as this terminal can get.
//!
//! People find a name in a list by its logo before they read it, so a logo is
//! worth having even in a terminal. There are three ways to show one, always
//! in the same number of cells, so nothing moves when a terminal can do more:
//!
//! 1. the owner's own picture ([`LogoShow::Pictures`]);
//! 2. the same picture in dots, on its own plate ([`LogoShow::Dots`]);
//! 3. two letters on a small plate in a color of their own
//!    ([`LogoShow::Letters`]).
//!
//! Letters are not a failure case. They are the right answer for every
//! provider whose logo may not be shown, in rows too short for dots, and in
//! terminals without color. This kit carries no logos: the host brings them,
//! and with them the answer to whether they may be shown.

use std::borrow::Cow;

use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};

use crate::{Hue, LogoArt, Paint, Picture, Role, Theme, text};

/// How this terminal shows logos, as the host found out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogoShow {
    #[default]
    Letters,
    /// Dots where there is room for them, letters in a row.
    Dots,
    /// The picture where the host has handed one over, otherwise as `Dots`.
    Pictures,
}

/// One provider's logo. Two by one cells in a row, 6 by 3 on a card, 8 by 4 at
/// the head of a page.
#[derive(Clone, Debug)]
pub struct Logo<'a> {
    id: Cow<'a, str>,
    letters: Cow<'a, str>,
    art: Option<&'a LogoArt>,
    picture: Option<Picture<'a>>,
    show: LogoShow,
}

impl<'a> Logo<'a> {
    /// `id` is stable and decides the letters' color. `name` gives the
    /// letters: OpenCode Go is OC, Hugging Face is HF, Anthropic is AN.
    #[must_use]
    pub fn new(id: impl Into<Cow<'a, str>>, name: &str) -> Self {
        Self {
            id: id.into(),
            letters: Cow::Owned(logo_letters(name)),
            art: None,
            picture: None,
            show: LogoShow::Letters,
        }
    }

    /// Other letters than the name's own.
    #[must_use]
    pub fn letters(mut self, letters: impl Into<Cow<'a, str>>) -> Self {
        self.letters = letters.into();
        self
    }

    /// The logo's pixels, for dots.
    #[must_use]
    pub const fn art(mut self, art: &'a LogoArt) -> Self {
        self.art = Some(art);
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
    pub fn show(&self, show: LogoShow) -> Self {
        Self {
            show,
            ..self.clone()
        }
    }

    fn paint_letters(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let hue = Hue::of(&self.id);
        let letters = text::display_safe(&self.letters);
        let letters = text::truncate(&letters, 2.min(usize::from(area.width)), theme.ascii());
        let ink = theme.hue_plate(hue);
        if area.height == 1 || area.width < 4 {
            let row = Rect {
                width: 2.min(area.width),
                height: 1,
                ..area
            };
            buf.set_style(row, ink);
            buf.set_string(row.x, row.y, letters, ink);
            return;
        }
        if !theme.paints_grounds() || theme.ascii() {
            // No plate to stand on: brackets hold the letters together.
            let y = area.y + (area.height - 1) / 2;
            let x = area.x + (area.width - 4) / 2;
            buf.set_string(x, y, format!("[{letters}]"), ink);
            return;
        }
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                let cell = &mut buf[(x, y)];
                cell.modifier = Modifier::empty();
                cell.set_symbol(" ").set_style(ink);
            }
        }
        if area.width >= 8 && area.height >= 4 && big(&letters, area, buf, theme, hue) {
            return;
        }
        let x = area.x + (area.width - 2) / 2;
        let y = area.y + (area.height - 1) / 2;
        buf.set_string(x, y, letters, ink);
    }
}

impl Paint for Logo<'_> {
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
            && area.width >= 6
            && area.height >= 3
            && let Some(art) = self.art
            && theme.caps().paints_tokens()
        {
            art.paint_dots(area, buf, theme);
            return;
        }
        self.paint_letters(area, buf, theme);
    }

    fn height(&self, width: u16, _theme: &Theme) -> u16 {
        (width / 2).max(1)
    }
}

/// Two letters for a name: its first two capitals when the first word has
/// them (OpenCode, DeepSeek), else the first letter of its first two words
/// (Hugging Face), else its first two letters (Anthropic).
#[must_use]
pub fn logo_letters(name: &str) -> String {
    let bare = name.split('(').next().unwrap_or_default();
    let words: Vec<&str> = bare
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '.' | '-' | '_'))
        .filter(|word| !word.is_empty())
        .collect();
    let Some(first) = words.first() else {
        return "?".to_owned();
    };
    let capitals: String = first.chars().filter(|c| c.is_uppercase()).take(2).collect();
    let letters: String = if capitals.chars().count() == 2 && first.starts_with(char::is_uppercase)
    {
        capitals
    } else if let Some(second) = words.get(1) {
        first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .collect()
    } else {
        first.chars().take(2).collect()
    };
    let letters = letters.to_uppercase();
    // A wide first letter already fills both cells.
    if text::width(&letters) > 2 {
        letters.chars().take(1).collect()
    } else {
        letters
    }
}

/// Capitals and digits, three dots by five, a bit to a dot.
const FONT: [(char, u16); 36] = [
    ('A', 0b010_101_111_101_101),
    ('B', 0b110_101_110_101_110),
    ('C', 0b011_100_100_100_011),
    ('D', 0b110_101_101_101_110),
    ('E', 0b111_100_110_100_111),
    ('F', 0b111_100_110_100_100),
    ('G', 0b011_100_101_101_011),
    ('H', 0b101_101_111_101_101),
    ('I', 0b111_010_010_010_111),
    ('J', 0b001_001_001_101_010),
    ('K', 0b101_101_110_101_101),
    ('L', 0b100_100_100_100_111),
    ('M', 0b101_111_111_101_101),
    ('N', 0b110_101_101_101_101),
    ('O', 0b010_101_101_101_010),
    ('P', 0b110_101_110_100_100),
    ('Q', 0b010_101_101_110_011),
    ('R', 0b110_101_110_101_101),
    ('S', 0b011_100_010_001_110),
    ('T', 0b111_010_010_010_010),
    ('U', 0b101_101_101_101_111),
    ('V', 0b101_101_101_101_010),
    ('W', 0b101_101_111_111_101),
    ('X', 0b101_101_010_101_101),
    ('Y', 0b101_101_010_010_010),
    ('Z', 0b111_001_010_100_111),
    ('0', 0b111_101_101_101_111),
    ('1', 0b010_110_010_010_111),
    ('2', 0b111_001_111_100_111),
    ('3', 0b111_001_111_001_111),
    ('4', 0b101_101_111_001_001),
    ('5', 0b111_100_111_001_111),
    ('6', 0b111_100_111_101_111),
    ('7', 0b111_001_001_001_001),
    ('8', 0b111_101_111_101_111),
    ('9', 0b111_101_111_001_111),
];

/// Two large letters in quarter blocks, centred on the plate. `false` when a
/// letter is not in the font, and the plain text should be used.
fn big(letters: &str, area: Rect, buf: &mut Buffer, theme: &Theme, hue: Hue) -> bool {
    const QUARTERS: [&str; 16] = [
        " ", "▘", "▝", "▀", "▖", "▌", "▞", "▛", "▗", "▚", "▐", "▜", "▄", "▙", "▟", "█",
    ];
    let shapes: Option<Vec<u16>> = letters
        .chars()
        .map(|c| FONT.iter().find(|(l, _)| *l == c).map(|(_, bits)| *bits))
        .collect();
    let Some(shapes) = shapes.filter(|shapes| shapes.len() == 2) else {
        return false;
    };
    // Each dot of a letter is one cell wide and half a cell tall, which is
    // square. Quarter blocks let the pair sit half a cell off the grid.
    let (w, h) = (usize::from(area.width) * 2, usize::from(area.height) * 2);
    let (left, top) = ((w - 14) / 2, (h - 5) / 2);
    let on = |x: usize, y: usize| {
        let (Some(x), Some(y)) = (x.checked_sub(left), y.checked_sub(top)) else {
            return false;
        };
        let (letter, x) = (x / 8, x % 8 / 2);
        letter < 2 && x < 3 && y < 5 && shapes[letter] >> (14 - y * 3 - x) & 1 == 1
    };
    let ink = theme.hue_plate(hue).remove_modifier(Modifier::BOLD);
    for row in 0..usize::from(area.height) {
        for col in 0..usize::from(area.width) {
            let quarters = usize::from(on(col * 2, row * 2))
                | usize::from(on(col * 2 + 1, row * 2)) << 1
                | usize::from(on(col * 2, row * 2 + 1)) << 2
                | usize::from(on(col * 2 + 1, row * 2 + 1)) << 3;
            if quarters != 0 {
                buf[(area.x + col as u16, area.y + row as u16)]
                    .set_symbol(QUARTERS[quarters])
                    .set_style(ink);
            }
        }
    }
    true
}

/// Up to `room` cells of logos side by side, and how many more there are:
/// everyone who runs a model, at a glance.
#[derive(Clone, Debug)]
pub struct LogoRow<'a> {
    logos: &'a [Logo<'a>],
    show: LogoShow,
}

impl<'a> LogoRow<'a> {
    const STEP: u16 = 3;

    #[must_use]
    pub const fn new(logos: &'a [Logo<'a>]) -> Self {
        Self {
            logos,
            show: LogoShow::Letters,
        }
    }

    #[must_use]
    pub const fn show(mut self, show: LogoShow) -> Self {
        self.show = show;
        self
    }

    /// Each logo that shows and its cells, for the pointer.
    #[must_use]
    pub fn places(&self, area: Rect) -> Vec<(usize, Rect)> {
        let fit = usize::from((area.width + 1) / Self::STEP);
        let shown = if self.logos.len() > fit {
            // Leave room to say how many are missing.
            usize::from(area.width.saturating_sub(4) / Self::STEP)
        } else {
            self.logos.len()
        };
        (0..shown)
            .map(|i| {
                let x = area.x + i as u16 * Self::STEP;
                (i, Rect::new(x, area.y, 2, area.height.min(1)))
            })
            .collect()
    }
}

impl Paint for LogoRow<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let places = self.places(area);
        for (i, place) in &places {
            self.logos[*i].show(self.show).paint(*place, buf, theme);
        }
        let more = self.logos.len() - places.len();
        if more > 0 {
            let x = area.x + places.len() as u16 * Self::STEP;
            let room = usize::from(area.right().saturating_sub(x));
            buf.set_stringn(x, area.y, format!("+{more}"), room, theme.fg(Role::Muted));
        }
    }
}
