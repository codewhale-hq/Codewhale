//! What there is to see from the pier, painted behind the words.

use std::time::Duration;

use ratatui::{
    buffer::{Buffer, Cell},
    layout::Rect,
    style::{Color, Modifier, Style},
};

use super::{PierState, PierView, Place, swim};
use crate::{
    CoatInk, LightField, Look, MotionMode, Paint, Plane, Role, SeaLife, WorkShape,
    color::{ColorDepth, mix_oklab},
    dots::Lamps,
    light::{smooth, unit},
    sea::Words,
    sight::{Sight, rough},
    space::{hash, mix},
};

const EIGHTHS: [&str; 7] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇"];
/// How far in from each side the far end of the pier starts, of the width.
pub(super) const DECK_SIDE: f32 = 22.0 / 120.0;

pub(super) fn finish(
    look: &Look,
    state: &PierState,
    view: &PierView,
    light: LightField,
    buf: &mut Buffer,
) {
    let theme = &look.theme;
    let area = view.area.intersection(buf.area);
    if area != view.area || area.width < 8 || area.height < 4 {
        look.finish(&light, buf);
        return;
    }
    let page = theme.bg(Role::Background).bg;
    let open = Open::read(area, buf, page);
    let words = Words::near(area, buf, page);
    // What you type on is not water. Its first row is the edge of it.
    let boards = Rect {
        y: view.foot.y + 1,
        height: view.foot.height.saturating_sub(1),
        ..view.foot
    };
    let light = light.seen(state.sight(view)).dry(boards);
    look.finish(&light, buf);
    let scene = Scene {
        look,
        state,
        view,
        light: &light,
        sight: light.sight(),
        open,
        words: &words,
        stage: Stage::of(look),
        wide: f32::from(area.width) / 120.0,
    };
    if look.sea.is_none() {
        scene.plain_surface(buf);
    }
    scene.glints(buf);
    if view.deck_visible {
        scene.deck(buf);
    }
    scene.ledge(buf);
    let water = Rect {
        height: view.over(),
        ..area
    };
    let lives = smooth(0.7, 1.0, scene.sight.under);
    if look.sea.is_some() {
        SeaLife::new(state.deep)
            .at(state.flow)
            .presence(lives)
            .paint_near(water, buf, theme, &look.coat, &words);
    }
    scene.whale(buf);
}

/// Which cells of the frame the host left open, before any of this was drawn.
struct Open {
    area: Rect,
    cells: Vec<Cells>,
}

#[derive(Clone, Copy, Default)]
struct Cells {
    /// On the page's own ground, whatever is written there.
    page: bool,
    /// And nothing is.
    empty: bool,
}

impl Open {
    fn read(area: Rect, buf: &Buffer, page: Option<Color>) -> Self {
        let cells = area
            .positions()
            .map(|at| {
                let cell = &buf[at];
                let page = !cell.modifier.contains(Modifier::REVERSED)
                    && (Style::reset().bg == Some(cell.bg) || page == Some(cell.bg));
                Cells {
                    page,
                    empty: page && cell.symbol().trim().is_empty(),
                }
            })
            .collect();
        Self { area, cells }
    }

    fn at(&self, x: u16, y: u16) -> Cells {
        if !self.area.contains((x, y).into()) {
            return Cells::default();
        }
        let row = usize::from(y - self.area.y) * usize::from(self.area.width);
        self.cells[row + usize::from(x - self.area.x)]
    }
}

/// The colors of the pier: this theme's own planes, from the box you type in to
/// the light on its edge.
#[derive(Clone, Copy)]
struct Stage {
    plate: Color,
    panel: Color,
    page: Color,
    light: Color,
    line: Color,
    /// Whether colors can be mixed here. Where they cannot, a thing is one
    /// color or the other.
    mixes: bool,
}

impl Stage {
    fn of(look: &Look) -> Option<Self> {
        let theme = &look.theme;
        if theme.ascii() || !theme.plane_shows(Plane::Yours) {
            return None;
        }
        Some(Self {
            plate: theme.plane_color(Plane::Yours)?,
            panel: theme.plane_color(Plane::Quiet)?,
            page: theme.bg(Role::Background).bg?,
            light: theme.color(Role::Accent)?,
            line: theme.color(Role::Border)?,
            mixes: look.sea.is_some() && theme.depth() == ColorDepth::TrueColor,
        })
    }

    fn mix(&self, a: Color, b: Color, k: f32) -> Color {
        if self.mixes {
            mix_oklab(a, b, unit(k))
        } else if k < 0.5 {
            a
        } else {
            b
        }
    }
}

struct Scene<'a> {
    look: &'a Look,
    state: &'a PierState,
    view: &'a PierView,
    light: &'a LightField,
    sight: &'a Sight,
    open: Open,
    words: &'a Words,
    stage: Option<Stage>,
    /// How many times as wide this is as the screen it was drawn for.
    wide: f32,
}

impl Scene<'_> {
    /// Cells by column and row from the corner of the view.
    fn cell<'b>(&self, buf: &'b mut Buffer, x: i32, y: i32) -> Option<&'b mut Cell> {
        let area = self.view.area;
        let (x, y) = (u16::try_from(x).ok()?, u16::try_from(y).ok()?);
        (x < area.width && y < area.height).then(|| &mut buf[(area.x + x, area.y + y)])
    }

    fn open_at(&self, x: i32, y: i32) -> Cells {
        let area = self.view.area;
        match (u16::try_from(x), u16::try_from(y)) {
            (Ok(x), Ok(y)) => self
                .open
                .at(area.x.saturating_add(x), area.y.saturating_add(y)),
            _ => Cells::default(),
        }
    }

    /// How much of something in the water shows at a cell. None of it does on a
    /// word, right beside one, or in the gap between two.
    fn through(&self, x: u16, y: u16) -> f32 {
        if self.open.at(x, y).empty && self.words.distance(x, y) >= 2.0 {
            self.light.daylight(x, y)
        } else {
            0.0
        }
    }

    /// The surface, where a terminal cannot show depth: the edge of the bar runs
    /// while you are under it, and from the pier it is one quiet line that the
    /// whale is in.
    fn plain_surface(&self, buf: &mut Buffer) {
        let theme = &self.look.theme;
        let under = self.sight.under >= 0.5;
        let row = if under {
            0
        } else {
            self.view.afloat().floor() as i32
        };
        let bar = theme.plane(Plane::Bar);
        let page = theme.color(Role::Background);
        let shows = under && theme.plane_shows(Plane::Bar) && !theme.ascii();
        for x in 0..i32::from(self.view.area.width) {
            if !self.open_at(x, row).empty {
                continue;
            }
            let line = self.sight.surface(x as f32).unwrap_or(0.0);
            let up = 1.0 - (line - self.sight.horizon() + 0.45);
            let Some(cell) = self.cell(buf, x, row) else {
                continue;
            };
            match (shows, page) {
                (true, Some(page)) => {
                    let eighths = ((up * 8.0).round() as usize).clamp(1, 7);
                    cell.set_symbol(EIGHTHS[eighths - 1])
                        .set_style(bar)
                        .set_fg(page);
                }
                _ => {
                    cell.set_symbol(if theme.ascii() { "-" } else { "─" })
                        .set_style(theme.fg(Role::Border));
                }
            }
        }
    }

    /// A path of light on the water toward you, and very little else.
    fn glints(&self, buf: &mut Buffer) {
        let shown = 1.0 - self.sight.under;
        let (Some(stage), true) = (self.stage.filter(|stage| stage.mixes), shown > 0.15) else {
            return;
        };
        let (from, shore) = (self.sight.horizon(), self.sight.shore);
        let t = self.state.flow;
        for y in from.ceil() as i32 + 1..shore as i32 - 1 {
            let row = y as f32;
            let near = unit((row - from) / (shore - from).max(1.0));
            let count = if near < 0.35 { 7 } else { 4 };
            for i in 0..count {
                let n = i as f32;
                let on_the_path = i < count - 1;
                let glint = 0.5 + 0.5 * (t * 0.8 + n * 1.9 + row * 1.3).sin();
                if glint < 0.36 {
                    continue;
                }
                let long = mix(2.0, 6.0, near) * (0.6 + 0.7 * hash(n + row * 5.3));
                let start = if on_the_path {
                    let spread = mix(24.0, 54.0, near) * self.wide;
                    self.sight.sun + 2.0 + (hash(n * 9.1 + row) - 0.5) * spread
                } else {
                    hash(n * 5.9 + row * 2.3) * 62.0 * self.wide
                };
                let k = shown * glint * if on_the_path { 0.3 } else { 0.16 };
                for x in start.round() as i32..(start + long).round() as i32 {
                    let area = self.view.area;
                    let inside = (0..i32::from(area.width)).contains(&x);
                    if !inside || self.through(area.x + x as u16, area.y + y as u16) <= 0.0 {
                        continue;
                    }
                    if let Some(cell) = self.cell(buf, x, y) {
                        let ground = halves(cell);
                        let ink = stage.mix(ground, stage.light, k);
                        cell.set_symbol("⠤").set_fg(ink).set_bg(ground);
                    }
                }
            }
        }
    }

    /// One plank of ground under whatever is written there.
    fn plank(&self, buf: &mut Buffer, x: i32, y: i32, color: Color) {
        let open = self.open_at(x, y);
        if !open.page {
            return;
        }
        if let Some(cell) = self.cell(buf, x, y) {
            if open.empty {
                cell.set_symbol(" ");
            }
            cell.set_bg(color);
        }
    }

    /// A glyph of the pier, where nothing is written.
    fn piece(&self, buf: &mut Buffer, x: i32, y: i32, glyph: &str, ink: Color) {
        if self.open_at(x, y).empty
            && let Some(cell) = self.cell(buf, x, y)
        {
            let ground = halves(cell);
            cell.set_symbol(glyph).set_fg(ink).set_bg(ground);
        }
    }

    /// The pier under your feet on the first screen: planks that widen toward
    /// you, and a post at each far corner. It sinks away when you go down.
    fn deck(&self, buf: &mut Buffer) {
        let home = self.state.home();
        let (Some(stage), true) = (self.stage, home > 0.0) else {
            return;
        };
        let edge = i32::from(self.view.over());
        let deck = self.view.deck();
        let count = i32::from(deck.height);
        let top = edge - count + ((1.0 - swim::ease(home)) * (count as f32 + 1.0)).round() as i32;
        let width = i32::from(self.view.area.width);
        let far = DECK_SIDE * width as f32;
        let side = |i: i32| mix(far, 1.0, i as f32 / count.max(1) as f32);
        if top > edge {
            return;
        }
        let lit = stage.mix(stage.plate, stage.light, 0.36);
        for x in far.round() as i32..width - far.round() as i32 {
            self.piece(buf, x, top - 1, "▄", lit);
        }
        for i in 0..count {
            let y = top + i;
            if y >= edge {
                break;
            }
            let (from, to) = (side(i), side(i + 1));
            let near = 0.25 + 0.66 * i as f32 / (count - 1).max(1) as f32;
            let board = stage.mix(stage.panel, stage.plate, near);
            let start = from.ceil() as i32;
            for x in start..width - start {
                self.plank(buf, x, y, board);
            }
            // The side of the pier runs toward you, an eighth at a time.
            for x in to.floor() as i32..start {
                let share = (x as f32 + 0.5 - to) / (from - to).max(0.01);
                let eighths = (share * 8.0).round() as usize;
                for x in [x, width - 1 - x] {
                    match eighths {
                        0 => {}
                        8.. => self.plank(buf, x, y, board),
                        _ => self.piece(buf, x, y, EIGHTHS[eighths - 1], board),
                    }
                }
            }
        }
        let tall = (edge - top + 2).clamp(0, 3);
        for x in [far.round() as i32 - 2, width - far.round() as i32] {
            self.post(buf, &stage, (x, top - 3), 2, tall);
        }
    }

    /// A post of the pier, lit from one side.
    fn post(&self, buf: &mut Buffer, stage: &Stage, (x, y): (i32, i32), wide: i32, tall: i32) {
        for i in 0..wide {
            let dark = if i == wide - 1 {
                1.0
            } else {
                i as f32 / wide as f32
            };
            let cap = stage.mix(stage.light, stage.line, 0.15 + dark * 0.7);
            let side = stage.mix(stage.line, stage.panel, dark * 0.75);
            self.piece(buf, x + i, y, "▄", cap);
            for j in 1..=tall {
                let open = self.open_at(x + i, y + j).empty;
                if let Some(cell) = self.cell(buf, x + i, y + j)
                    // It stands in front of the edge of what you type on.
                    && (open || cell.symbol() == "▄")
                {
                    cell.set_symbol(" ").set_bg(side);
                }
            }
        }
    }

    /// What the ledge is made of now: boards on the pier, rock below.
    fn ground(&self, stage: &Stage) -> Color {
        if !stage.mixes {
            return stage.plate;
        }
        let deep = self.state.deep;
        let water = self.water(self.sight.floor - 1.0);
        let rock = stage.mix(stage.panel, stage.page, deep * 0.75);
        let rock = stage.mix(rock, water, 0.15);
        stage.mix(stage.plate, rock, smooth(0.35, 0.9, self.sight.under))
    }

    /// The color of the water on a row, away from anything else.
    fn water(&self, row: f32) -> Color {
        let page = self.stage.map(|stage| stage.page).unwrap_or_default();
        self.look.sea.as_ref().map_or(page, |sea| {
            let middle = f32::from(self.view.area.width) / 2.0;
            sea.wet(page, self.sight.water(middle, row).level)
        })
    }

    /// The edge of what you type on. It is the lit edge of a board on the pier,
    /// and rough rock below, higher where it meets the walls.
    fn ledge(&self, buf: &mut Buffer) {
        let Some(stage) = self.stage else {
            return;
        };
        let (edge, foot) = (i32::from(self.view.over()), self.view.foot);
        let ground = self.ground(&stage);
        let deep = self.state.deep;
        // What you type on, a little darker with every row.
        for y in foot.y.saturating_add(1)..foot.bottom() {
            for x in foot.left()..foot.right() {
                let shade = 0.05 * f32::from(y - foot.y);
                let dusk = 0.8 * (1.0 - self.light.daylight(x, y));
                let cell = &mut buf[(x, y)];
                if cell.bg == stage.plate && !cell.modifier.contains(Modifier::REVERSED) {
                    cell.set_bg(if stage.mixes {
                        stage.mix(ground, stage.page, shade + dusk)
                    } else {
                        ground
                    });
                }
            }
        }
        if foot.is_empty() {
            return;
        }
        let rocky = if stage.mixes {
            smooth(0.42, 0.85, self.sight.under)
        } else {
            0.0
        };
        let lit = stage.mix(ground, stage.light, 0.09 * (1.0 - 0.6 * deep));
        let board = stage.mix(
            ground,
            stage.light,
            if self.view.deck_visible { 0.5 } else { 0.16 },
        );
        let most = f32::from(self.view.over()) * 0.9;
        for x in 0..i32::from(self.view.area.width) {
            let Some(cell) = self.cell(buf, x, edge) else {
                continue;
            };
            // The host's own edge is drawn over. Words on it are not.
            let own = cell.symbol() == "▄";
            if !own && !self.open_at(x, edge).empty {
                continue;
            }
            if rocky <= 0.0 {
                let ink = if stage.mixes { board } else { stage.plate };
                cell.set_symbol("▄").set_fg(ink);
                continue;
            }
            let ground = halves(cell);
            let high = mix(4.0, self.crag(x as f32), rocky).min(most).round() as i32;
            let mut left = high.max(1);
            let mut y = edge;
            while left > 0 {
                let far = 0.14 * (edge - y) as f32;
                let face = stage.mix(lit, self.water(y as f32), far);
                let free = y == edge || self.open_at(x, y).empty;
                if free && let Some(cell) = self.cell(buf, x, y) {
                    if left >= 8 {
                        cell.set_symbol(" ").set_bg(face);
                    } else {
                        let behind = if y == edge { ground } else { halves(cell) };
                        cell.set_symbol(EIGHTHS[left as usize - 1])
                            .set_fg(face)
                            .set_bg(behind);
                    }
                }
                left -= 8;
                y -= 1;
            }
        }
        // The posts at the near corners, unless words need the room.
        let pier = 1.0 - smooth(0.12, 0.5, self.sight.under);
        let room = !self.state.beside || self.view.is_roomy();
        if self.view.deck_visible && pier > 0.02 && stage.mixes && edge > 8 && room {
            let down = ((1.0 - pier) * 6.0).round() as i32;
            for x in [2, i32::from(self.view.area.width) - 5] {
                if edge - 3 + down < edge {
                    self.post(buf, &stage, (x, edge - 3 + down), 3, 3 - down);
                }
            }
        }
    }

    /// How high the rock is at a column, in eighths of a row.
    fn crag(&self, x: f32) -> f32 {
        let x = x / self.wide.max(0.1);
        let wall = ((x - 86.0) / 34.0).max(0.0);
        let low = rough(x / 9.0, 5.0);
        let corner = ((6.0 - x) / 6.0).max(0.0);
        2.4 + 3.2 * low
            + 0.9 * rough(x / 3.3, 23.0)
            + 12.0 * wall * wall * (0.8 + 0.5 * low)
            + 5.0 * corner
    }

    fn whale(&self, buf: &mut Buffer) {
        let (state, view) = (self.state, self.view);
        let theme = &self.look.theme;
        if theme.ascii() {
            return;
        }
        let home = state.home() > 0.02;
        let water = Rect {
            // The pier is in front of it.
            height: if home {
                view.deck().y.saturating_sub(view.area.y + 1)
            } else {
                view.over()
            },
            ..view.area
        };
        let Some(swim) = swim::now(state, view) else {
            self.seated(buf);
            return;
        };
        let mut lamps = Lamps::new(water.width, water.height);
        let coat = &self.look.coat;
        let (t, sight) = (state.flow, self.sight);
        let see = smooth(0.15, 0.7, sight.under);
        let level = sight.horizon() + (view.afloat() - view.far()) * (1.0 - sight.under);
        // Above the water it is as bright as it is. Below, it is seen through it.
        let turn = swim.pose.turn;
        swim.pose
            .body()
            .draw((swim.x, swim.y), swim.size, turn, t, |lamp| {
                let row = lamp.y / 4.0;
                let line = sight.surface(lamp.x / 2.0).unwrap_or(sight.horizon());
                let wave = (line - sight.horizon()) * 0.8;
                let (mut x, mut strength) = (lamp.x, lamp.strength);
                if row >= level + wave {
                    if self.look.sea.is_none() && see < 0.5 {
                        // It cannot be seen through this water at all.
                        return;
                    }
                    let dip = unit((row - level) / 6.0);
                    x += (1.0 - see) * 1.1 * (lamp.y * 0.5 + t * 1.3).sin();
                    strength *= mix(0.46 * (1.0 - 0.55 * dip), 1.0, see);
                }
                lamps.add(x, lamp.y, coat.color(lamp.ink), strength, lamp.z);
            });
        self.stirred_up(&mut lamps, level);
        lamps.paint(water, buf, theme, coat.plain(), |x, y| self.through(x, y));
    }

    /// Bubbles it leaves behind, the splash where it goes in, and its breath.
    fn stirred_up(&self, lamps: &mut Lamps, level: f32) {
        let (state, view) = (self.state, self.view);
        let coat = &self.look.coat;
        let ice = coat.color(CoatInk::Ice);
        let sun = view.sun(state.beside) * 2.0;
        let big = view.whale(state.beside);
        let u = state.dive();
        if state.place == Place::Down && u > 0.44 {
            let seconds = PierState::DOWN.as_secs_f32();
            for i in 0..26 {
                let n = i as f32;
                let at = 0.44 + n / 26.0 * 0.36;
                let age = (u - at) * seconds;
                if !(0.0..=0.95).contains(&age) {
                    continue;
                }
                let from = swim::down(at, state, view);
                lamps.add(
                    from.x + (hash(n * 2.3) - 0.5) * from.size * 1.1 + 1.5 * (age * 9.0 + n).sin(),
                    from.y - from.size * 0.4 - age * 26.0 + (hash(n) - 0.5) * 8.0,
                    ice,
                    0.8 * (1.0 - age / 0.95),
                    2.0,
                );
            }
        }
        let age = state.age(state.splash);
        if state.place == Place::Down && age < 1.0 {
            for i in 0..40 {
                let n = i as f32;
                let up = (30.0 + 34.0 * hash(n + 2.0)) * age - 74.0 * age * age;
                if up <= 0.0 {
                    continue;
                }
                let out = (hash(n * 3.1) - 0.5) * 60.0 * (0.25 + age);
                let ink = coat.color(if i % 3 == 0 {
                    CoatInk::Ice
                } else {
                    CoatInk::Sky
                });
                let x = sun + big * 0.75 + out;
                lamps.add(x, level * 4.0 - up, ink, 0.9 * (1.0 - age), 3.0);
            }
        }
        if state.place == Place::Breath {
            let b = (state.since_began() - 0.5) / 1.6;
            if b > 0.0 && b < 1.0 {
                let (x, y) = (sun + big * 0.19, level * 4.0 - big * 1.34);
                let out = 1.0 - (1.0 - unit(b * 1.6)).powi(3);
                for i in 0..80 {
                    let n = i as f32;
                    let r = hash(n * 1.3);
                    let high = r * 24.0 * out;
                    let side = (hash(n * 2.7) - 0.5) * (2.0 + high * 0.55);
                    let k = (1.0 - b) * (0.85 - 0.4 * r);
                    lamps.add(x + side, y - high + 9.0 * b * b * r, ice, k, 3.0);
                }
            }
        }
    }

    /// The whale where it works, in the shape of its work, or at rest.
    fn seated(&self, buf: &mut Buffer) {
        let (state, theme) = (self.state, &self.look.theme);
        let Some(seat) = self.view.seat() else {
            return;
        };
        if seat.positions().any(|at| !self.open.at(at.x, at.y).empty) {
            return;
        }
        let motion = if state.animates {
            MotionMode::Full
        } else {
            MotionMode::Still
        };
        let coat = &self.look.coat;
        let shape = match state.facts.work {
            Some(kind) => {
                let since = state.since(state.worked.max(state.seated));
                WorkShape::new(coat, kind).since(Duration::from_secs_f32(since))
            }
            None => WorkShape::resting(coat),
        };
        let company = if state.facts.work.is_some() {
            1.0
        } else {
            0.78
        };
        let day = self
            .light
            .daylight(seat.x + seat.width / 2, seat.y + seat.height / 2);
        let shape = shape
            .strength(company * day)
            .clock(Duration::from_secs_f32(state.flow), motion);
        shape.paint(seat, buf, theme);
    }
}

/// The one color of a cell that may be drawn as two halves.
fn halves(cell: &Cell) -> Color {
    if cell.symbol() == "▀" {
        mix_oklab(cell.fg, cell.bg, 0.5)
    } else {
        cell.bg
    }
}
