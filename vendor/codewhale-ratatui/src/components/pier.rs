//! The pier: where you are while Codewhale works.
//!
//! [`PierView`] says where things go, [`PierState`] keeps the motion and
//! [`Pier`] finishes a frame. How it looks is in `pier_scene.rs` and how the
//! whale moves is in `pier_swim.rs`.

use std::time::Duration;

use ratatui::{buffer::Buffer, layout::Rect};

use crate::{LightField, Look, MotionMode, WorkKind, light::unit, sight::Sight, space::mix};

#[path = "pier_scene.rs"]
mod scene;
#[path = "pier_swim.rs"]
mod swim;

/// Where things go on a screen of one size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PierView {
    /// All of the screen but the bar.
    pub area: Rect,
    /// The ledge at the bottom of it: what you type in.
    pub foot: Rect,
    /// Rows of conversation there are, where that is known.
    said: Option<u16>,
    deck_visible: bool,
}

impl PierView {
    /// Rows over the ledge from where the whale has a place of its own while
    /// it works. On a shorter screen the conversation needs them more.
    const ROOMY: u16 = 22;

    /// `foot` is how many rows what you type in needs.
    #[must_use]
    pub fn new(area: Rect, foot: u16) -> Self {
        let height = foot.min(area.height);
        Self {
            area,
            foot: Rect {
                y: area.bottom() - height,
                height,
                ..area
            },
            said: None,
            deck_visible: true,
        }
    }

    #[must_use]
    pub const fn open_water(mut self) -> Self {
        self.deck_visible = false;
        self
    }

    /// How many rows the conversation takes. On a short screen the whale then
    /// stays by its work for as long as there is room under the words.
    #[must_use]
    pub const fn said(mut self, rows: u16) -> Self {
        self.said = Some(rows);
        self
    }

    /// Rows over the ledge.
    fn over(&self) -> u16 {
        self.foot.y - self.area.y
    }

    /// Where the whale works, where there is room for it: over the start of
    /// what you type.
    #[must_use]
    pub fn seat(&self) -> Option<Rect> {
        const SIZE: (u16, u16) = (10, 4);
        // The surface, a row of air, the words, and a row between.
        let spare = self
            .said
            .is_some_and(|said| said.saturating_add(3 + SIZE.1) <= self.over());
        ((self.is_roomy() || spare) && self.area.width >= 60).then(|| Rect {
            x: self.area.x + 2,
            y: self.foot.y - SIZE.1,
            width: SIZE.0,
            height: SIZE.1,
        })
    }

    fn is_roomy(&self) -> bool {
        self.over() >= Self::ROOMY
    }

    /// The one row that says what is being done now: beside the whale, or right
    /// over what you type.
    #[must_use]
    pub fn live(&self) -> Rect {
        let (x, up) = match self.seat() {
            Some(seat) => (seat.right() + 2, 2),
            None => (self.area.x + 4.min(self.area.width), 1),
        };
        Rect {
            x,
            y: self.foot.y - up.min(self.over()),
            width: self.area.right().saturating_sub(x + 2),
            height: 1.min(self.over()),
        }
    }

    /// Where the conversation goes. The row under it is free, for a way back
    /// down when someone has scrolled up.
    #[must_use]
    pub fn talk(&self) -> Rect {
        let short = self.over() < 14;
        let top = if short { 1 } else { 2 };
        let y = (self.area.y + top).min(self.foot.y);
        let end = if self.is_roomy() {
            self.foot.y - 5
        } else {
            self.foot.y - (1 + u16::from(!short)).min(self.over())
        };
        Rect {
            y,
            height: end.saturating_sub(y),
            ..self.area
        }
    }

    /// Rows of the pier itself on the first screen, a plank each: what to start
    /// with, or what was left open.
    #[must_use]
    pub fn deck(&self) -> Rect {
        let rows = (self.over() / 6).clamp(2, 6).min(self.over());
        let side = (scene::DECK_SIDE * f32::from(self.area.width)) as u16 + 5;
        let side = side.min(self.area.width / 2);
        Rect {
            x: self.area.x + side,
            y: self.foot.y - rows,
            width: self.area.width - 2 * side,
            height: rows,
        }
    }

    /// Open sky on the first screen, beside the whale: the name and where you
    /// are.
    #[must_use]
    pub fn sky(&self) -> Rect {
        let far = self.far();
        let left = self.area.x + (f32::from(self.area.width) * 0.075) as u16;
        let top = self.area.y + (far * 0.27).round() as u16;
        // Half the whale at rest. When it stretches its tail goes behind this.
        let whale = self.whale(false) / 2.0;
        let right = self.area.x + (self.sun(false) - whale - 3.0).max(0.0) as u16;
        Rect {
            x: left,
            y: top,
            width: right.saturating_sub(left),
            height: (self.area.y + far as u16).saturating_sub(top),
        }
    }

    /// Rows from the top to where the pier starts.
    fn shore(&self) -> f32 {
        f32::from(self.deck().y - self.area.y)
    }

    /// The row of the horizon, and the one the whale floats in.
    fn far(&self) -> f32 {
        self.shore() * 0.475
    }

    fn afloat(&self) -> f32 {
        mix(self.far(), self.shore(), 0.508)
    }

    /// The column the whale comes up in: over the open water of the first
    /// screen, or beside a conversation.
    fn sun(&self, beside: bool) -> f32 {
        f32::from(self.area.width) * if beside { 0.842 } else { 0.683 }
    }

    /// Half the length of the whale at the surface, in dots.
    fn whale(&self, beside: bool) -> f32 {
        let tall = self.shore() * if beside { 1.04 } else { 1.333 };
        tall.min(f32::from(self.area.width) * 0.267).min(44.0)
    }
}

/// What is true right now, as the host knows it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PierFacts {
    /// A conversation is open. Without one you are on the pier.
    pub open: bool,
    /// How full the context is, `0.0..=1.0`. Nothing is known without it, and
    /// the water stays as it was.
    pub context: Option<f32>,
    /// What is being done, if anything is. [`WorkKind::Compacting`] is the
    /// whale coming up for air.
    pub work: Option<WorkKind>,
    /// How full the context was at the place someone has scrolled back to.
    /// `None` at the end of the conversation.
    pub reading: Option<f32>,
}

impl PierFacts {
    /// Whether it is waiting for the person.
    fn waits(&self) -> bool {
        matches!(self.work, Some(WorkKind::Asking | WorkKind::Approving))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Place {
    /// On the pier, before anything is sent.
    #[default]
    Pier,
    Down,
    Under,
    Up,
    /// At the surface, while room is being made.
    Air,
    /// A breath, before it goes back down.
    Breath,
}

/// The motion of the pier, kept from frame to frame.
///
/// Call [`tick`](Self::tick) once a frame with the host's clock and what is
/// true. Under reduced and still motion it goes straight to where the facts say
/// and asks for no frames.
#[derive(Clone, Debug, Default)]
pub struct PierState {
    now: Option<Duration>,
    animates: bool,
    facts: PierFacts,
    place: Place,
    /// When it got to `place`.
    began: Duration,
    /// It came up beside a conversation, so that is where it goes down from.
    beside: bool,
    /// When this kind of work began, and when the whale got to its seat.
    worked: Duration,
    seated: Duration,
    /// How full the context is, and how deep that has made it so far.
    known: f32,
    deep: f32,
    /// How rough the surface is: it lies flat while it waits for the person.
    swell: f32,
    /// The water's own clock in seconds.
    flow: f32,
    surface_pending: bool,
    /// When the whale last broke the surface.
    splash: Option<Duration>,
}

impl PierState {
    /// How long the whale takes to its seat, with the moment before it moves.
    pub const DOWN: Duration = Duration::from_millis(3_000);
    /// How long it takes to the surface.
    pub const UP: Duration = Duration::from_millis(3_000);
    /// How long it stays there once there is room.
    pub const BREATH: Duration = Duration::from_millis(2_600);
    /// The moment before the whale moves.
    const LEAD: f32 = 0.1;

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Move on to `now`.
    pub fn tick(&mut self, now: Duration, facts: PierFacts, motion: MotionMode) {
        let first = self.now.is_none();
        let step = self
            .now
            .map_or(0.0, |then| now.saturating_sub(then).as_secs_f32());
        self.now = Some(now);
        self.animates = motion.animates();
        if facts.work != self.facts.work || first {
            self.worked = now;
        }
        self.facts = facts;
        if let Some(context) = facts.context {
            self.known = unit(context);
        }
        if first || !self.animates {
            self.settle();
            return;
        }
        self.move_on(now);
        let ease = |from: f32, to: f32, rate: f32| {
            let next = to + (from - to) * (-step * rate).exp();
            if (next - to).abs() < 0.002 { to } else { next }
        };
        let goal = self.goal();
        // At the surface there is no depth to see, so it can be right at once.
        let at_the_surface = matches!(self.place, Place::Pier | Place::Air | Place::Breath);
        self.deep = if at_the_surface {
            goal
        } else {
            ease(self.deep, goal, 3.0)
        };
        self.swell = ease(self.swell, f32::from(u8::from(!facts.waits())), 3.0);
        // Wrapped long before `f32` would lose the slow terms.
        self.flow = (self.flow + step).rem_euclid(3_600.0);
    }

    /// Go from one place to the next. A movement always ends before another
    /// begins, whatever the facts say meanwhile.
    fn move_on(&mut self, now: Duration) {
        let age = now.saturating_sub(self.began);
        let making_room = self.facts.work == Some(WorkKind::Compacting);
        if making_room && matches!(self.place, Place::Pier | Place::Down | Place::Under) {
            self.surface_pending = true;
        }
        let next = match self.place {
            _ if !self.facts.open => Place::Pier,
            Place::Pier => Place::Down,
            Place::Down if age >= Self::DOWN => Place::Under,
            Place::Under if self.surface_pending => Place::Up,
            Place::Up if age >= Self::UP => Place::Air,
            Place::Air if !making_room => Place::Breath,
            Place::Breath if making_room => Place::Air,
            Place::Breath if age >= Self::BREATH => Place::Down,
            here => here,
        };
        if matches!(next, Place::Pier | Place::Up) {
            self.surface_pending = false;
        }
        if next != self.place {
            self.beside = match next {
                Place::Pier => false,
                Place::Up => true,
                _ => self.beside,
            };
            (self.place, self.began) = (next, now);
        }
        let seated = self.place == Place::Down && self.dive() >= swim::SEATED;
        if self.place != Place::Under && !seated {
            self.seated = now;
        }
        let breaks = match self.place {
            Place::Down => self.dive() >= swim::GOES_IN,
            Place::Up => self.dive() <= swim::COMES_OUT,
            _ => false,
        };
        let splashed = self
            .splash
            .is_some_and(|at| now.saturating_sub(at) < Self::UP && at >= self.began);
        if breaks && !splashed {
            self.splash = Some(now);
        }
    }

    /// Be where the facts say, at once: for a conversation that was already
    /// open, or one that is opened from a list.
    pub fn settle(&mut self) {
        let now = self.now.unwrap_or_default();
        self.place = if self.facts.open {
            Place::Under
        } else {
            Place::Pier
        };
        (self.began, self.seated) = (now, now);
        self.beside = false;
        self.deep = self.goal();
        self.swell = f32::from(u8::from(!self.facts.waits()));
        self.surface_pending =
            self.animates && self.facts.open && self.facts.work == Some(WorkKind::Compacting);
        self.splash = None;
        if !self.animates {
            self.flow = 3.0;
        }
    }

    /// How long until another frame would look different, or `None` while
    /// nothing moves.
    #[must_use]
    pub fn next_frame(&self) -> Option<Duration> {
        if !self.animates {
            return None;
        }
        let frame = if !self.is_settled() {
            33
        } else if self.facts.work.is_some() || self.place == Place::Air {
            66
        } else {
            125
        };
        Some(Duration::from_millis(frame))
    }

    /// Whether nothing is on its way anywhere.
    fn is_settled(&self) -> bool {
        matches!(self.place, Place::Pier | Place::Under | Place::Air)
            && self.deep.to_bits() == self.goal().to_bits()
            && self.age(self.splash) >= 2.2
    }

    /// Whether the first message, or one after a breath, is still on its way
    /// down with the whale.
    #[must_use]
    pub fn diving(&self) -> bool {
        self.place == Place::Down
    }

    /// How far a message has come from where it was typed to its place in the
    /// conversation, `0.0..=1.0`, for a host that moves the first one there.
    /// It is there half a second after it was sent, long before the whale is
    /// down.
    #[must_use]
    pub fn sent(&self) -> f32 {
        if self.place != Place::Down || self.beside {
            return 1.0;
        }
        let k = unit(self.since_began() / 0.5);
        1.0 - (1.0 - k).powi(3)
    }

    fn goal(&self) -> f32 {
        let known = self.known;
        self.facts
            .reading
            .filter(|_| self.place == Place::Under)
            .map_or(known, unit)
    }

    fn since(&self, at: Duration) -> f32 {
        self.now
            .unwrap_or_default()
            .saturating_sub(at)
            .as_secs_f32()
    }

    fn since_began(&self) -> f32 {
        self.since(self.began)
    }

    fn age(&self, at: Option<Duration>) -> f32 {
        at.map_or(f32::INFINITY, |at| self.since(at))
    }

    /// How far down the whale is: `0.0` at the surface, `1.0` in its seat.
    fn dive(&self) -> f32 {
        let at = self.since_began() - Self::LEAD;
        let down = Self::DOWN.as_secs_f32() - Self::LEAD;
        match self.place {
            Place::Pier | Place::Air | Place::Breath => 0.0,
            Place::Under => 1.0,
            Place::Down => unit(at / down),
            Place::Up => 1.0 - unit(self.since_began() / Self::UP.as_secs_f32()),
        }
    }

    /// How far under the water you are, which is a little behind the whale.
    fn under(&self) -> f32 {
        let (from, to) = if self.place == Place::Up {
            (0.08, 0.86)
        } else {
            (0.3, 0.74)
        };
        swim::ease(unit((self.dive() - from) / (to - from)))
    }

    /// How much of the pier is still under your feet.
    fn home(&self) -> f32 {
        match self.place {
            Place::Pier => 1.0,
            Place::Down if !self.beside => unit(1.0 - self.since_began() / 0.34),
            _ => 0.0,
        }
    }

    /// The surface over a column, in rows from the top of the view.
    fn surface(&self, view: &PierView, x: f32, under: f32) -> f32 {
        let level = mix(view.far(), Sight::OVERHEAD, under);
        let t = self.flow;
        let rough = mix(0.3, 0.95, under)
            * (1.0 - crate::light::smooth(0.18, 0.52, self.deep * under))
            * self.swell;
        let mut rise = rough
            * (1.7 * (x * 0.19 - t * 1.6).sin()
                + 1.1 * (x * 0.071 + t * 0.6).sin()
                + 0.4 * (x * 0.41 - t * 2.1).sin());
        let age = self.age(self.splash);
        if age < 2.2 {
            let ring = (x - view.sun(self.beside) - 10.0).abs() - 30.0 * age;
            rise += 6.0 * (-age / 0.6).exp() * (ring * 0.42).cos() * (-(ring / 8.0).powi(2)).exp();
        }
        level + rise / 8.0
    }

    fn sight(&self, view: &PierView) -> Sight {
        let under = self.under();
        Sight {
            area: view.area,
            under,
            deep: self.deep,
            far: view.far(),
            shore: view.shore(),
            floor: f32::from(view.over()),
            sun: view.sun(self.beside),
            flow: self.flow,
            line: (0..view.area.width)
                .map(|x| self.surface(view, f32::from(x), under))
                .collect(),
        }
    }
}

/// The last step of a frame: the water, and what is in it.
///
/// You stand on a pier, which is the box you type in, and look out over the
/// water. The whale waits with its head out. Send something and it dives, you
/// go down with it, and its lights become the work. The fuller the context, the
/// deeper and darker it is. When Codewhale makes room the whale comes up beside
/// your words to breathe, and the water starts clear again.
///
/// The host paints its words first, where a [`PierView`] says they go. This
/// pours the water under them and draws the rest behind them. It never moves,
/// covers or takes away a word, and it keeps clear of the gaps between them, so
/// a conversation can still be selected and copied.
///
/// ```no_run
/// use codewhale_ratatui::{Look, MessageBox, Paint, Pier, PierFacts, PierState, PierView};
/// # use codewhale_ratatui::{LightField, MotionMode, Surface, WorkKind};
/// # fn draw(frame: &mut ratatui::Frame, look: &Look, pier: &mut PierState, now: std::time::Duration) {
/// let facts = PierFacts {
///     open: true,
///     context: Some(0.34),
///     work: Some(WorkKind::Reading),
///     ..PierFacts::default()
/// };
/// pier.tick(now, facts, MotionMode::Full);
/// let area = frame.area();
/// let view = PierView::new(area, 5);
/// let buf = frame.buffer_mut();
/// look.begin(area, buf);
/// // The conversation goes in `view.talk()`, and one line about the work in `view.live()`.
/// MessageBox::new("").focused(true).paint(view.foot, buf, &look.theme);
/// Pier::new(look, pier, view).finish(LightField::new(area, Surface::Open), buf);
/// // Ask for the next frame after `pier.next_frame()`, or wait for something to happen.
/// # }
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Pier<'a> {
    look: &'a Look,
    state: &'a PierState,
    view: PierView,
}

impl<'a> Pier<'a> {
    #[must_use]
    pub const fn new(look: &'a Look, state: &'a PierState, view: PierView) -> Self {
        Self { look, state, view }
    }

    /// Finish `buf` in place of [`Look::finish`]. `light` says where the bar is
    /// and what needs the person; how deep the water is comes from the state.
    pub fn finish(&self, light: LightField, buf: &mut Buffer) {
        scene::finish(self.look, self.state, &self.view, light, buf);
    }
}
