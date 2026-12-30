//! The sea: one navy ombré, poured over a finished frame.
//!
//! Screens are drawn flat, each plane in the color its theme gives it. Then
//! [`Sea::pour`] runs once, last, and gives every cell the water at its depth
//! (its [`LightField`] level). The page becomes water. Glass, which is any
//! plane drawn a step off the page, keeps exactly that step above the water
//! behind it, so the ombré shows *through* panels instead of stopping at
//! their edges. That is why depth reads as one body of water and not as a
//! gradient with boxes on top.
//!
//! Two rules keep it readable without any screen having to think about it:
//!
//! - **The light is fitted to the theme's words once**, when the sea is made.
//!   If a theme's quiet ink could not be read near the surface or in the deep,
//!   the whole sea is a little less light or a little less dark. No cell is
//!   skipped, so there are no patches around words.
//! - **Any other ink is checked where it lies.** Syntax colors and pasted
//!   text that could be read on the flat page, at 4.5:1, still can. Fainter ink,
//!   such as a separator or a word that is still coming in, is left alone.
//!
//! Only truecolor frames on a ground the theme owns get water. A terminal's
//! own background is left exactly as it is, and 256-color, 16-color and
//! colorless terminals keep flat planes with lit edges
//! ([`Glass`](crate::Glass)).

use ratatui::{
    buffer::{Buffer, Cell},
    layout::Rect,
    style::{Color, Modifier},
};

use crate::{
    Role, Theme, TuiPalette,
    color::{
        ColorDepth, blend, contrast_ratio, mix_oklab, oklab_to_rgb, relative_luminance,
        rgb_to_oklab,
    },
    detect::Appearance,
    light::{LightField, smooth, unit},
    plane::Plane,
    sight::Shine,
    space::mix,
};

/// One stop of an ombré: a color, and the level it is found at.
pub type SeaStop = (u32, f32);

/// The product's sea at night, from the deep to the light: the navy of Blue
/// Stage. Its planes are the steps between.
pub const DEEP_STOPS: [SeaStop; 9] = [
    (0x03060f, 0.0),
    (0x070c1d, 0.18),
    (0x0c1531, 0.34),
    (0x101c40, 0.46),
    (0x142352, 0.58),
    (0x1a2c63, 0.70),
    (0x26449a, 0.84),
    (0x4a78dc, 0.95),
    (0xc8defa, 1.0),
];
/// The light the page is at in it.
const DEEP_PAGE: f32 = 0.18;

/// The same sea by day: paper in the light, and bluer paper as you go down.
pub const SHALLOWS_STOPS: [SeaStop; 6] = [
    (0xc6d5ea, 0.0),
    (0xd4e0f0, 0.18),
    (0xe5edf8, 0.42),
    (0xf3f7fd, 0.70),
    (0xfbfdff, 0.90),
    (0xffffff, 1.0),
];
const SHALLOWS_PAGE: f32 = 0.70;

const LEVELS: usize = 256;

type Oklab = (f32, f32, f32);

/// One of the theme's planes: how light it is, and the darkest and the lightest
/// the water may make it before words on it would be hard to read.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sheet {
    color: Color,
    light: f32,
    least: f32,
    most: f32,
}

impl Sheet {
    fn new(color: Color) -> Self {
        let light = lab(color).0;
        Self {
            color,
            light,
            least: light,
            most: light,
        }
    }
}

/// A theme's water. Build it when the theme changes and keep it: making one
/// fits the light to the theme's inks, and pouring is then a lookup.
#[derive(Clone, Debug, PartialEq)]
pub struct Sea {
    /// The light the page is at: a plane there is exactly its own color.
    flat: f32,
    page: Oklab,
    water: Vec<Oklab>,
    /// The color of light on the water, and where it lands on a request.
    glow: Color,
    beam: Color,
    fill: Option<Color>,
    bar: Option<Color>,
    /// The theme's own planes, the page first.
    planes: Vec<Sheet>,
    /// How much of the light above the page, and of the dark below it, this
    /// theme's words allow.
    gain: f32,
    dark_gain: f32,
    beam_gain: f32,
    spill: f32,
    ascii: bool,
}

impl Sea {
    /// The sea for `theme`, or `None` where water would not be right: fewer
    /// than 24-bit colors, or a background the terminal owns.
    #[must_use]
    pub fn for_theme(theme: &Theme) -> Option<Self> {
        if theme.depth() != ColorDepth::TrueColor || !theme.paints_base_ground() {
            return None;
        }
        let page = theme.color(Role::Background)?;
        let accent = theme.color(Role::Accent)?;
        let dark = relative_luminance(page)? < 0.35;
        let (own, flat) = if dark {
            (&DEEP_STOPS[..], DEEP_PAGE)
        } else {
            (&SHALLOWS_STOPS[..], SHALLOWS_PAGE)
        };
        let stops = match theme.native_palette() {
            Some(TuiPalette::Deep | TuiPalette::Shallows) => stops(own),
            Some(TuiPalette::Underwater) => derived(page, theme.line(0.3).fg?, own, flat)?,
            _ => derived(page, accent, own, flat)?,
        };
        Self::from_stops(theme, page, flat, &stops)
    }

    /// A sea from your own stops, deepest first, for a theme whose page is
    /// `page` and is found at the level `flat`. Stops are `(color, level)` with
    /// levels rising from 0 to 1.
    #[must_use]
    pub fn from_stops(
        theme: &Theme,
        page: Color,
        flat: f32,
        stops: &[(Color, f32)],
    ) -> Option<Self> {
        let Color::Rgb(r, g, b) = page else {
            return None;
        };
        if stops.is_empty() || stops.iter().any(|(c, _)| !matches!(c, Color::Rgb(..))) {
            return None;
        }
        let water = (0..LEVELS)
            .map(|i| lab(ramp(stops, i as f32 / (LEVELS - 1) as f32)))
            .collect();
        let light = theme.caps().appearance == Appearance::Light;
        let mut planes = vec![Sheet::new(page)];
        for color in [Role::Sidebar, Role::Surface, Role::Hover, Role::Selected]
            .into_iter()
            .filter_map(|role| theme.color(role))
            .chain(
                Plane::ALL
                    .into_iter()
                    .filter_map(|plane| theme.plane_color(plane)),
            )
        {
            if matches!(color, Color::Rgb(..)) && planes.iter().all(|own| own.color != color) {
                planes.push(Sheet::new(color));
            }
        }
        let mut sea = Self {
            flat: unit(flat),
            page: rgb_to_oklab(r, g, b),
            water,
            // By day light is white. By night it is the palest blue there is.
            glow: if light {
                Color::Rgb(255, 255, 255)
            } else {
                theme.color(Role::Accent).unwrap_or(page)
            },
            beam: theme.beam_color().unwrap_or(page),
            fill: theme.color(Role::Primary),
            bar: theme.plane_color(Plane::Bar),
            planes,
            gain: 1.0,
            dark_gain: 1.0,
            beam_gain: 1.0,
            spill: if light { 0.95 } else { 0.66 },
            ascii: theme.ascii(),
        };
        sea.fit(theme);
        Some(sea)
    }

    /// The water itself at `level`.
    #[must_use]
    pub fn water(&self, level: f32) -> Color {
        let (l, a, b) = self.water[step(level)];
        color(l, a, b)
    }

    /// The light a plane is exactly its own color in: the page's.
    #[must_use]
    pub const fn flat(&self) -> f32 {
        self.flat
    }

    /// A plane seen through the water at `level`. In [flat](Self::flat) light
    /// it is exactly the plane; elsewhere it moves with the water and keeps
    /// its step above it.
    #[must_use]
    pub fn wet(&self, plane: Color, level: f32) -> Color {
        let step = step(level);
        if step == self::step(self.flat) {
            return plane;
        }
        if !matches!(plane, Color::Rgb(..)) {
            return plane;
        }
        let own = lab(plane);
        let k = self.follows(own.0);
        let water = self.water[step].0 - self.page.0;
        let (least, most) = self.room(own.0);
        let room = if water > 0.0 {
            most - own.0
        } else {
            own.0 - least
        };
        // It goes with the water, and slows down only where words on it would
        // soon be hard to read.
        let near = water.abs() * k / room.max(1e-4);
        let share = k / (1.0 + near.powi(6)).powf(1.0 / 6.0);
        self.moved(own, step, share)
    }

    /// `plane` moved the share `k` of the way the water moves.
    fn moved(&self, (l, a, b): Oklab, step: usize, k: f32) -> Color {
        let (wl, wa, wb) = self.water[step];
        let (pl, pa, pb) = self.page;
        color(l + (wl - pl) * k, a + (wa - pa) * k, b + (wb - pb) * k)
    }

    /// How much of the water's light a ground this light takes on. Things far
    /// from the page's own lightness move less, so a pale plate near the
    /// surface does not turn white.
    fn follows(&self, light: f32) -> f32 {
        unit(1.0 - (light - self.page.0).abs() * 2.1)
    }

    /// The darkest and the lightest a ground this light may get. Between two
    /// planes that is between theirs, so a light that fades out along a row
    /// passes their colors without a step.
    fn room(&self, light: f32) -> (f32, f32) {
        let nearest = |way: f32| {
            self.planes
                .iter()
                .map(|own| ((own.light - light) * way, own.least, own.most))
                .filter(|(off, ..)| *off >= 0.0)
                .reduce(|a, b| match a.0 - b.0 {
                    // Two as light as each other: what both of them allow.
                    off if off.abs() < 1e-3 => (a.0.min(b.0), a.1.max(b.1), a.2.min(b.2)),
                    off if off < 0.0 => a,
                    _ => b,
                })
        };
        match (nearest(-1.0), nearest(1.0)) {
            (Some(a), Some(b)) if a.0 + b.0 > 0.0 => {
                let t = a.0 / (a.0 + b.0);
                (mix(a.1, b.1, t), mix(a.2, b.2, t))
            }
            (Some((_, least, most)), _) | (None, Some((_, least, most))) => (least, most),
            (None, None) => (0.0, 1.0),
        }
    }

    /// The color of light where it lands. Words in the theme's ink can be
    /// read on it at full strength.
    #[must_use]
    pub const fn beam(&self) -> Color {
        self.beam
    }

    /// How much of the light near the surface this theme's words allow,
    /// `0.0..=1.0`.
    #[must_use]
    pub const fn gain(&self) -> f32 {
        self.gain
    }

    /// Finish `buf` with water, inside the field's frame. Run it once, after
    /// every component has painted and before anything that must keep its
    /// own exact colors in front of it.
    ///
    /// Left exactly as they were: cells with no ground or a ground that is
    /// not RGB, reversed cells, the primary fill, and anything inside a
    /// [`LightField::dry`] area.
    pub fn pour(&self, field: &LightField, buf: &mut Buffer) {
        let area = field.frame().intersection(buf.area);
        if area.is_empty() {
            return;
        }
        let sight = field.sight();
        let page = self.planes[0].color;
        let words = sight.has_glow().then(|| Words::near(area, buf, Some(page)));
        // A conversation can be selected and copied, so while there is one on
        // the page the light is drawn in whole cells: no stray half blocks.
        let fine = !self.ascii && sight.under < 1.0;
        let mut wet = Memo::default();
        let mut inks = InkMemo::default();
        // The row above as it was drawn, before the water: what a half row
        // at the foot of a pane is the edge of.
        let mut above = vec![Color::Reset; usize::from(area.width)];
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                let below = (y + 1 < area.bottom()).then(|| buf[(x, y + 1)].bg);
                let cell = &mut buf[(x, y)];
                let plane = cell.bg;
                let over = std::mem::replace(&mut above[usize::from(x - area.x)], plane);
                let pane_edge = match cell.symbol() {
                    "▀" => cell.fg == over,
                    "▄" => Some(cell.fg) == below,
                    _ => false,
                } && matches!(cell.fg, Color::Rgb(..));
                if !matches!(plane, Color::Rgb(..))
                    || self.fill == Some(plane)
                    || cell.modifier.contains(Modifier::REVERSED)
                    || field.is_dry(x, y)
                {
                    continue;
                }
                let empty = cell.symbol() == " " || cell.symbol().is_empty();
                let beam = field.beam(x, y) * self.beam_gain;
                // Glow stays off words, and a ray keeps well away from them. The
                // gaps between words are one color with the words.
                let far = words.as_ref().map_or(99.0, |words| words.distance(x, y));
                let open =
                    empty && plane == page && beam <= 0.0 && far > 2.0 && !field.in_bar(x, y);
                let (near, ray) = if words.is_none() {
                    (0.0, 0.0)
                } else {
                    let clear = if open { smooth(2.0, 14.0, far) } else { 0.0 };
                    let ray = if clear > 0.0 { field.ray(x, y) } else { 0.0 };
                    (smooth(1.0, 6.0, far), clear * ray)
                };
                let (column, row) = sight.place(x, y);
                if open
                    && let Some(line) = sight.surface(column).map(|line| line - row)
                    && let share @ 1..8 = ((1.0 - line) * 8.0).round() as i32
                {
                    self.surface(field, cell, (x, y), (line, share as usize), near, &mut wet);
                    continue;
                }
                if open && fine {
                    let mut half = |lower| {
                        let mut shine = field.half(x, y, lower, self.spill);
                        shine.glow = shine.glow * near + ray;
                        self.lit(shine, plane, &mut wet)
                    };
                    let (upper, lower) = (half(false), half(true));
                    if upper != lower {
                        cell.set_symbol("▀").set_fg(upper).set_bg(lower);
                        continue;
                    }
                }
                let mut shine = field.shine(x, y, self.spill, self.flat);
                shine.glow = shine.glow * near + ray;
                let level = self.fitted(shine.level);
                let mut ground = self.lit(shine, plane, &mut wet);
                if beam > 0.0 {
                    ground = mix_oklab(ground, self.beam, beam);
                }
                if empty {
                    cell.set_bg(ground);
                    continue;
                }
                if is_art(cell.symbol()) {
                    // The edge of a plane is drawn in the plane's own color,
                    // so it has to get wet too or it would stand proud.
                    let own = self.planes.iter().any(|own| own.color == cell.fg);
                    if pane_edge || own && is_block(cell.symbol()) {
                        let mut glass = wet.get(self, cell.fg, level);
                        if matches!(cell.symbol(), "▀" | "▄") {
                            // The first or last half row of a pane: a beam
                            // lies on the glass and not on the water by it.
                            glass = mix_oklab(glass, self.beam, beam.max(0.0));
                            ground = wet.get(self, plane, level);
                        }
                        cell.set_fg(glass);
                    }
                    cell.set_bg(ground);
                    continue;
                }
                let ink = cell.fg;
                cell.set_bg(inks.readable(self, ink, plane, ground, level, beam));
            }
        }
    }

    /// The cell the surface passes through: water up to the line, air over it.
    /// `line` is how far down the cell it is, `share` how many eighths of the
    /// cell are water, and `near` how much glow the words around it leave.
    fn surface(
        &self,
        field: &LightField,
        cell: &mut Cell,
        (x, y): (u16, u16),
        (line, share): (f32, usize),
        near: f32,
        wet: &mut Memo,
    ) {
        const EIGHTHS: [&str; 7] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇"];
        let sight = field.sight();
        let (column, row) = sight.place(x, y);
        let mut at = |own: Shine| {
            let mut shine = field.shaded(own, x, y, self.spill);
            shine.glow *= near;
            self.lit(shine, self.planes[0].color, wet)
        };
        let air = at(sight.air(column + 0.5, row + line * 0.5));
        let water = at(sight.water(column + 0.5, row + line + 0.4));
        if self.ascii {
            cell.set_bg(if share > 3 { water } else { air });
        } else {
            cell.set_symbol(EIGHTHS[share - 1])
                .set_fg(water)
                .set_bg(air);
        }
    }

    /// A plane in this light.
    fn lit(&self, shine: Shine, plane: Color, wet: &mut Memo) -> Color {
        let ground = wet.get(self, plane, self.fitted(shine.level));
        // In steps too small to see, so that a cell which looks the same is the
        // same, and is not sent to the terminal again.
        let glow = (shine.glow * self.gain * 160.0).round() / 160.0;
        if glow > 0.0 {
            mix_oklab(ground, self.glow, glow)
        } else {
            ground
        }
    }

    /// `level`, brought as near the page's own light as this theme's words
    /// need it.
    fn fitted(&self, level: f32) -> f32 {
        let away = level - self.flat;
        self.flat
            + away
                * if away > 0.0 {
                    self.gain
                } else {
                    self.dark_gain
                }
    }

    /// Where the light is strongest every plane is as light as its words allow,
    /// and that is much the same for all of them. So the row you are on and what
    /// it lies on stop a little apart: the one with further to go stops early.
    fn keep_picked_apart(&mut self, theme: &Theme) {
        let find = |planes: &[Sheet], plane: Plane| {
            let color = theme.plane_color(plane)?;
            planes.iter().position(|own| own.color == color)
        };
        let Some(row) = find(&self.planes, Plane::Picked) else {
            return;
        };
        // What limits the row comes first, and then what the row limits.
        for under in [Plane::Bar, Plane::Raised].repeat(2) {
            let Some(under) = find(&self.planes, under).filter(|under| *under != row) else {
                continue;
            };
            let step = self.planes[row].light - self.planes[under].light;
            let apart = (step.abs() * 0.7).min(APART);
            let (low, high) = if step > 0.0 {
                (under, row)
            } else {
                (row, under)
            };
            self.planes[low].most = self.planes[low].most.min(self.planes[high].most - apart);
            self.planes[high].least = self.planes[high].least.max(self.planes[low].least + apart);
        }
    }

    /// Fit the light to the theme's words, so no cell has to be skipped.
    fn fit(&mut self, theme: &Theme) {
        let inks: Vec<Color> = [
            Role::Foreground,
            Role::Muted,
            Role::Hint,
            Role::Accent,
            Role::Live,
            Role::Attention,
            Role::Danger,
        ]
        .into_iter()
        .filter_map(|role| theme.color(role))
        .collect();
        let holds = |ground: Color, flat: Color| {
            inks.iter().all(|ink| {
                let floor = floor(*ink, flat);
                contrast_ratio(*ink, ground).is_none_or(|ratio| ratio + 0.02 >= floor)
            })
        };
        let (page, flat) = (self.planes[0].color, self.flat);
        self.gain = largest(|k| holds(self.water(mix(flat, 1.0, k)), page));
        self.dark_gain = largest(|k| holds(self.water(mix(flat, 0.0, k)), page));
        let ends = [0.0, 1.0].map(|level| step(self.fitted(level)));
        for i in 0..self.planes.len() {
            let plane = self.planes[i].color;
            let follows = self.follows(self.planes[i].light);
            // The page was fitted above, with the water itself.
            let [least, most] = ends.map(|end| {
                let at = |k: f32| self.moved(lab(plane), end, follows * k);
                lab(at(if i == 0 {
                    1.0
                } else {
                    largest(|k| holds(at(k), plane))
                }))
                .0
            });
            let own = &mut self.planes[i];
            (own.least, own.most) = (own.light.min(least), own.light.max(most));
        }
        self.keep_picked_apart(theme);
        self.beam_gain = largest(|k| {
            self.planes
                .iter()
                .all(|own| holds(mix_oklab(own.color, self.beam, k), own.color))
        });
    }
}

/// As far as the row you are on has to be from the plane under it, in lightness,
/// to be seen at a glance.
const APART: f32 = 0.035;

/// The largest of a few even steps down from 1 for which `ok` holds.
fn largest(mut ok: impl FnMut(f32) -> bool) -> f32 {
    (0..=20)
        .map(|i| 1.0 - i as f32 / 20.0)
        .find(|k| ok(*k))
        .unwrap_or(0.0)
}

/// The contrast `ink` has to keep: what it had on the flat plane, up to 4.5.
fn floor(ink: Color, flat: Color) -> f32 {
    contrast_ratio(ink, flat).map_or(1.0, |ratio| ratio.min(4.5))
}

fn step(level: f32) -> usize {
    (unit(level) * (LEVELS - 1) as f32).round() as usize
}

fn lab(c: Color) -> Oklab {
    match c {
        Color::Rgb(r, g, b) => rgb_to_oklab(r, g, b),
        _ => (0.0, 0.0, 0.0),
    }
}

fn color(l: f32, a: f32, b: f32) -> Color {
    let (r, g, b) = oklab_to_rgb(l, a, b);
    Color::Rgb(r, g, b)
}

fn stops(table: &[SeaStop]) -> Vec<(Color, f32)> {
    table
        .iter()
        .map(|(hex, at)| (crate::color::rgb(*hex), *at))
        .collect()
}

fn ramp(stops: &[(Color, f32)], level: f32) -> Color {
    let Some(at) = stops.iter().position(|(_, stop)| level <= *stop) else {
        return stops[stops.len() - 1].0;
    };
    if at == 0 {
        return stops[0].0;
    }
    let ((from, a), (to, b)) = (stops[at - 1], stops[at]);
    mix_oklab(from, to, (level - a) / (b - a).max(f32::EPSILON))
}

/// Any theme's own sea: the product's, as light and as strong at every level,
/// in the theme's own hue. The page is exactly the page.
fn derived(page: Color, accent: Color, own: &[SeaStop], flat: f32) -> Option<Vec<(Color, f32)>> {
    let (Color::Rgb(..), Color::Rgb(..)) = (page, accent) else {
        return None;
    };
    let own = stops(own);
    let (pl, pa, pb) = lab(page);
    let (l0, a0, b0) = lab(ramp(&own, flat));
    let (_, a, b) = lab(accent);
    // A grey accent has no hue to give, and its water has none either.
    let strong = a.hypot(b);
    let (ha, hb) = if strong > 0.02 {
        (a / strong, b / strong)
    } else {
        (0.0, 0.0)
    };
    Some(
        own.into_iter()
            .map(|(stop, level)| {
                let (l, a, b) = lab(stop);
                let more = 0.9 * (a.hypot(b) - a0.hypot(b0));
                let l = (pl + l - l0).clamp(0.0, 1.0);
                (color(l, pa + ha * more, pb + hb * more), level)
            })
            .collect(),
    )
}

/// Marks and pictures made of cells: braille, block elements, box-drawing
/// lines, and kitty graphics placeholders. They are not words, so light may
/// pass behind them and no text floor applies.
fn is_art(symbol: &str) -> bool {
    symbol.chars().next().is_some_and(|c| {
        matches!(
            c,
            '\u{2800}'..='\u{28ff}'
                | '\u{2500}'..='\u{259f}'
                | '\u{1fb00}'..='\u{1fbff}'
                | '\u{10eeee}'
        )
    })
}

fn is_block(symbol: &str) -> bool {
    symbol
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '\u{2580}'..='\u{259f}'))
}

/// `wet` is three cube roots and three powers. A row of water is one color,
/// so remembering a few answers makes a frame a handful of them.
#[derive(Default)]
struct Memo {
    slots: Vec<Option<(Color, usize, Color)>>,
}

impl Memo {
    const SLOTS: usize = 1_024;

    fn get(&mut self, sea: &Sea, plane: Color, level: f32) -> Color {
        let Color::Rgb(r, g, b) = plane else {
            return plane;
        };
        let at = step(level);
        if self.slots.is_empty() {
            self.slots = vec![None; Self::SLOTS];
        }
        let key = usize::from(r) * 31 + usize::from(g) * 17 + usize::from(b) * 7 + at * 13;
        let slot = &mut self.slots[key % Self::SLOTS];
        if let Some((p, s, out)) = slot
            && *p == plane
            && *s == at
        {
            return *out;
        }
        let out = sea.wet(plane, level);
        *slot = Some((plane, at, out));
        out
    }
}

/// The last ink that was checked, and what became of the ground under it.
#[derive(Default)]
struct InkMemo {
    last: Option<(Color, Color, Color, Color)>,
}

impl InkMemo {
    fn readable(
        &mut self,
        sea: &Sea,
        ink: Color,
        plane: Color,
        ground: Color,
        level: f32,
        beam: f32,
    ) -> Color {
        if let Some((i, p, g, out)) = self.last
            && i == ink
            && p == plane
            && g == ground
        {
            return out;
        }
        // Ink this faint on the flat page is a separator, or a word on its way in.
        // The theme's own quiet inks were fitted already. Let the water pass
        // behind it: a dark patch there would be all anyone saw.
        let faint = if beam > 0.0 { 1.5 } else { 4.5 };
        if contrast_ratio(ink, plane).is_some_and(|ratio| ratio < faint) {
            return ground;
        }
        let need = floor(ink, plane);
        let reads = |g: Color| contrast_ratio(ink, g).is_none_or(|ratio| ratio + 0.02 >= need);
        let mut out = ground;
        if !reads(out) {
            // Ease back toward the flat plane, which this ink could be read
            // on, and stop at the first step where it can be again.
            out = (1..=4)
                .map(|i| {
                    let k = 1.0 - i as f32 / 4.0;
                    let eased = sea.wet(plane, sea.flat + (level - sea.flat) * k);
                    if beam > 0.0 {
                        mix_oklab(eased, sea.beam, beam * k)
                    } else {
                        eased
                    }
                })
                .find(|g| reads(*g))
                .unwrap_or(plane);
        }
        self.last = Some((ink, plane, ground, out));
        out
    }
}

/// How far each cell is from the nearest word, so light is faint behind one
/// and comes up gently around it. A row counts for three columns.
pub(crate) struct Words {
    area: Rect,
    near: Vec<u8>,
}

impl Words {
    const FAR: u8 = 60;

    /// Before the water is poured `page` is the color of an empty page, and
    /// anything at all on it counts: words, marks and panes. In a finished
    /// frame there is no such color, and only words do.
    pub(crate) fn near(area: Rect, buf: &Buffer, page: Option<Color>) -> Self {
        let (w, h) = (usize::from(area.width), usize::from(area.height));
        let mut near = vec![Self::FAR; w * h];
        for (i, slot) in near.iter_mut().enumerate() {
            let (x, y) = ((i % w) as u16, (i / w) as u16);
            let cell = &buf[(area.x + x, area.y + y)];
            let symbol = cell.symbol();
            let blank = symbol == " " || symbol.is_empty();
            let taken = match page {
                Some(page) => !blank || cell.bg != page && cell.bg != Color::Reset,
                None => !blank && !is_art(symbol),
            };
            if taken {
                *slot = 0;
            }
        }
        let mut relax = |to: usize, from: usize, cost: u8| {
            near[to] = near[to].min(near[from].saturating_add(cost).min(Self::FAR));
        };
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if x > 0 {
                    relax(i, i - 1, 1);
                }
                if y > 0 {
                    relax(i, i - w, 3);
                }
            }
        }
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let i = y * w + x;
                if x + 1 < w {
                    relax(i, i + 1, 1);
                }
                if y + 1 < h {
                    relax(i, i + w, 3);
                }
            }
        }
        Self { area, near }
    }

    pub(crate) fn distance(&self, x: u16, y: u16) -> f32 {
        let i = usize::from(y - self.area.y) * usize::from(self.area.width)
            + usize::from(x - self.area.x);
        f32::from(self.near[i])
    }
}

/// A fill that can carry `ink`: `fill`, moved toward black or white until the
/// ink reads on it.
pub(crate) fn carrying(fill: Color, ink: Color, floor: f32) -> Color {
    let Some(luminance) = relative_luminance(ink) else {
        return fill;
    };
    let away = if luminance > 0.4 {
        Color::Rgb(0, 0, 0)
    } else {
        Color::Rgb(255, 255, 255)
    };
    let mut out = fill;
    for _ in 0..40 {
        if contrast_ratio(ink, out).is_none_or(|ratio| ratio >= floor) {
            break;
        }
        out = blend(away, out, 0.05);
    }
    out
}
