//! The pier: the dive, the depth, the way back up, and what must be true at
//! every moment of it. Above all: no word moves, goes dark or goes away.

use std::time::Duration;

use codewhale_ratatui::{
    LightField, Look, MessageBox, MotionMode, Paint, Pier, PierFacts, PierState, PierView, Plane,
    Role, Surface, Theme, TuiPalette, WorkKind,
    color::{contrast_ratio, relative_luminance},
    testing::Profile,
};
use ratatui::{buffer::Buffer, layout::Rect, style::Color};

const FRAME: Rect = Rect::new(0, 0, 120, 36);

fn look(profile: Profile) -> Look {
    Look::new(profile.theme().sea())
}

fn is_open(context: f32, work: Option<WorkKind>) -> PierFacts {
    PierFacts {
        open: true,
        context: Some(context),
        work,
        reading: None,
    }
}

/// A host that ticks as often as the pier asks it to.
struct Host {
    state: PierState,
    now: Duration,
    facts: PierFacts,
    motion: MotionMode,
}

impl Host {
    fn new(facts: PierFacts) -> Self {
        Self::moving(facts, MotionMode::Full)
    }

    fn moving(facts: PierFacts, motion: MotionMode) -> Self {
        let mut host = Self {
            state: PierState::new(),
            now: Duration::ZERO,
            facts,
            motion,
        };
        host.state.tick(host.now, facts, motion);
        host
    }

    fn run(&mut self, seconds: f32) -> &mut Self {
        let end = self.now + Duration::from_secs_f32(seconds);
        while self.now < end {
            self.now = (self.now + Duration::from_millis(33)).min(end);
            self.state.tick(self.now, self.facts, self.motion);
        }
        self
    }

    fn then(&mut self, facts: PierFacts) -> &mut Self {
        self.facts = facts;
        self.run(0.034)
    }

    fn view(&self, frame: Rect) -> PierView {
        PierView::new(
            Rect {
                y: 1,
                height: frame.height - 1,
                ..frame
            },
            6,
        )
    }

    /// A frame with nothing on it but what you type in.
    fn draw(&self, frame: Rect, look: &Look) -> Buffer {
        self.over(frame, look, |_, _| {}).1
    }

    /// A frame with words on it, before and after it was finished.
    fn over(
        &self,
        frame: Rect,
        look: &Look,
        words: impl FnOnce(&PierView, &mut Buffer),
    ) -> (Buffer, Buffer) {
        let view = self.view(frame);
        let mut buf = Buffer::empty(frame);
        look.begin(frame, &mut buf);
        MessageBox::new("")
            .hint("Reply")
            .mode("Accept Edits")
            .focused(true)
            .paint(view.foot, &mut buf, &look.theme);
        words(&view, &mut buf);
        let flat = buf.clone();
        let light = LightField::new(frame, Surface::Above(1));
        Pier::new(look, &self.state, view).finish(light, &mut buf);
        (flat, buf)
    }
}

fn row(buf: &Buffer, y: u16) -> String {
    (buf.area.left()..buf.area.right())
        .map(|x| buf[(x, y)].symbol())
        .collect()
}

fn dots(buf: &Buffer, area: Rect) -> usize {
    area.positions()
        .filter(|at| {
            matches!(
                buf[*at].symbol().chars().next(),
                Some('\u{2801}'..='\u{28ff}')
            )
        })
        .count()
}

/// Every moment worth looking at in the life of a conversation.
fn moments() -> Vec<(&'static str, Host)> {
    let mut out = Vec::new();
    let mut at = |name, host: Host| out.push((name, host));
    let send = |seconds| {
        let mut host = Host::new(PierFacts::default());
        host.run(2.0).then(is_open(0.04, Some(WorkKind::Thinking)));
        host.run(seconds);
        host
    };
    at("on the pier", Host::new(PierFacts::default()));
    for (name, seconds) in [
        ("winding up", 0.3),
        ("going over", 0.9),
        ("going in", 1.4),
        ("half way down", 1.8),
        ("nearly there", 2.4),
        ("at work", 6.0),
    ] {
        at(name, send(seconds));
    }
    for (name, context) in [("shallow", 0.1), ("deeper", 0.45), ("in the dark", 0.95)] {
        let mut host = Host::new(is_open(context, None));
        host.run(3.0);
        at(name, host);
    }
    let up = |seconds| {
        let mut host = Host::new(is_open(0.9, None));
        host.run(1.0).then(is_open(0.9, Some(WorkKind::Compacting)));
        host.run(seconds);
        host
    };
    for (name, seconds) in [("leaving", 1.2), ("coming up", 2.4), ("in the air", 5.0)] {
        at(name, up(seconds));
    }
    for (name, seconds) in [("breathing", 1.2), ("going back down", 4.0)] {
        let mut host = up(5.0);
        host.then(is_open(0.12, None)).run(seconds);
        at(name, host);
    }
    out
}

const INKS: [Role; 7] = [
    Role::Foreground,
    Role::Muted,
    Role::Hint,
    Role::Accent,
    Role::Live,
    Role::Attention,
    Role::Danger,
];

/// Words in every ink, on the page and on a pane, over the whole conversation.
fn conversation(view: &PierView, buf: &mut Buffer, theme: &Theme) {
    let talk = view.talk();
    for y in talk.top()..talk.bottom() {
        let pane = y % 5 == 0;
        if pane {
            buf.set_style(
                Rect {
                    y,
                    height: 1,
                    ..talk
                },
                theme.plane(Plane::Yours),
            );
        }
        for (i, role) in INKS.into_iter().enumerate() {
            let x = talk.x + 4 + i as u16 * 14;
            if x + 13 < talk.right() {
                buf.set_string(x, y, "words to read", theme.fg(role));
            }
        }
    }
    let live = view.live();
    buf.set_string(live.x, live.y, "Reading files", theme.fg(Role::Muted));
}

#[test]
fn no_word_moves_goes_dark_or_goes_away_at_any_moment_in_any_theme() {
    let moments = moments();
    for palette in TuiPalette::ALL {
        let profile = if palette.light() {
            Profile::LightTrue
        } else {
            Profile::DarkTrue
        };
        let look = Look::new(profile.theme().tui_palette(palette));
        for (name, host) in &moments {
            for frame in [FRAME, Rect::new(0, 0, 80, 24)] {
                let (flat, done) = host.over(frame, &look, |view, buf| {
                    conversation(view, buf, &look.theme)
                });
                for at in frame.positions() {
                    let (was, is) = (&flat[at], &done[at]);
                    let word = was.symbol().chars().any(char::is_alphanumeric);
                    if !word {
                        continue;
                    }
                    let place = format!("{} {name} {frame:?} at {at:?}", palette.name());
                    assert_eq!((was.symbol(), was.fg), (is.symbol(), is.fg), "{place}");
                    let ink = match was.fg {
                        Color::Reset => continue,
                        ink => ink,
                    };
                    let (Some(before), Some(now)) =
                        (contrast_ratio(ink, was.bg), contrast_ratio(ink, is.bg))
                    else {
                        continue;
                    };
                    assert!(
                        now + 0.05 >= before.min(4.5),
                        "{place}: {now:.2} was {before:.2}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_whale_waits_with_its_head_out_and_dives_when_something_is_sent() {
    let look = look(Profile::DarkTrue);
    let mut host = Host::new(PierFacts::default());
    host.run(2.0);
    let view = host.view(FRAME);
    let seat = view.seat().expect("room for a seat");
    let home = host.draw(FRAME, &look);
    let water = Rect {
        height: 24,
        ..view.area
    };
    assert!(dots(&home, water) > 200, "the whale is out there");
    assert_eq!(dots(&home, seat), 0, "and not in its seat");
    assert!(!host.state.diving());

    host.then(is_open(0.04, Some(WorkKind::Thinking)));
    assert!(host.state.diving());
    host.run(1.0);
    assert_eq!(
        host.state.sent(),
        1.0,
        "the words are there long before it is"
    );
    assert_ne!(host.draw(FRAME, &look), home);
    host.run(2.4);
    assert!(!host.state.diving());
    let down = host.draw(FRAME, &look);
    assert!(dots(&down, seat) > 12, "now it is by its work");
}

#[test]
fn the_resting_and_working_whale_leave_the_seat_to_the_words() {
    let look = look(Profile::DarkTrue);
    for work in [None, Some(WorkKind::Thinking)] {
        let mut host = Host::new(is_open(0.2, work));
        host.run(3.0);
        let seat = host.view(FRAME).seat().unwrap();
        assert!(dots(&host.draw(FRAME, &look), seat) > 0);
        let (flat, done) = host.over(FRAME, &look, |_, buf| {
            for y in seat.top()..seat.bottom() {
                buf.set_string(
                    0,
                    y,
                    "I am still typing here",
                    look.theme.fg(Role::Foreground),
                );
            }
        });
        for at in seat.positions() {
            assert_eq!(flat[at].symbol(), done[at].symbol(), "{work:?} at {at:?}");
            assert_eq!(flat[at].fg, done[at].fg, "{work:?} at {at:?}");
        }
    }
}

#[test]
fn it_turns_into_what_it_is_doing() {
    let look = look(Profile::DarkTrue);
    let shape = |work| {
        let mut host = Host::new(is_open(0.2, work));
        host.run(3.0);
        let seat = host.view(FRAME).seat().unwrap();
        let buf = host.draw(FRAME, &look);
        seat.positions()
            .map(|at| buf[at].symbol())
            .collect::<String>()
    };
    let rest = shape(None);
    let mut seen = std::collections::BTreeSet::from([rest]);
    for kind in [
        WorkKind::Thinking,
        WorkKind::Reading,
        WorkKind::Editing,
        WorkKind::Testing,
        WorkKind::Asking,
    ] {
        assert!(
            seen.insert(shape(Some(kind))),
            "{kind:?} looks like another"
        );
    }
}

#[test]
fn it_comes_up_beside_the_words_when_room_is_made_and_goes_back_down() {
    let look = look(Profile::DarkTrue);
    let mut host = Host::new(is_open(0.9, None));
    host.run(2.0);
    let view = host.view(FRAME);
    let beside = Rect::new(80, 8, 40, 14);
    let before = dots(&host.draw(FRAME, &look), beside);
    host.then(is_open(0.9, Some(WorkKind::Compacting))).run(6.0);
    let up = host.draw(FRAME, &look);
    assert!(dots(&up, beside) > before + 80, "it is up there now");
    assert_eq!(dots(&up, view.seat().unwrap()), 0);
    // However long it takes, it waits.
    host.run(20.0);
    assert!(dots(&host.draw(FRAME, &look), beside) > before + 80);
    host.then(is_open(0.1, None)).run(6.4);
    let back = host.draw(FRAME, &look);
    assert!(
        dots(&back, view.seat().unwrap()) > 12,
        "and back to its seat"
    );
    assert!(!host.state.diving());
}

#[test]
fn even_a_single_frame_of_compaction_brings_the_whale_up() {
    let look = look(Profile::DarkTrue);
    for mut host in [
        Host::new(PierFacts::default()),
        Host::new(is_open(0.9, None)),
    ] {
        host.then(is_open(0.9, None));
        let beside = Rect::new(80, 8, 40, 14);
        host.then(is_open(0.9, Some(WorkKind::Compacting)));
        host.then(is_open(0.3, None));
        let mut rose = false;
        for _ in 0..8 {
            host.run(1.0);
            rose |= dots(&host.draw(FRAME, &look), beside) > 80 && !host.state.diving();
        }
        assert!(rose);
    }
}

#[test]
fn a_conversation_that_was_already_open_begins_under_the_water() {
    let look = look(Profile::DarkTrue);
    let host = Host::new(is_open(0.4, None));
    assert!(!host.state.diving());
    let seat = host.view(FRAME).seat().unwrap();
    assert!(dots(&host.draw(FRAME, &look), seat) > 12);
    let mut other = Host::new(PierFacts::default());
    other.run(1.0).then(is_open(0.4, None));
    assert!(other.state.diving());
    other.state.settle();
    assert!(
        !other.state.diving(),
        "and so can one that is picked from a list"
    );
}

/// How light the open water is, on average.
fn light(host: &Host, look: &Look) -> f32 {
    let view = host.view(FRAME);
    let buf = host.draw(FRAME, look);
    let cells: Vec<f32> = view
        .talk()
        .positions()
        .filter_map(|at| relative_luminance(buf[at].bg))
        .collect();
    cells.iter().sum::<f32>() / cells.len() as f32
}

#[test]
fn the_fuller_it_is_the_darker_the_water() {
    for profile in [Profile::DarkTrue, Profile::LightTrue] {
        let look = look(profile);
        let at = |context| {
            let mut host = Host::new(is_open(context, None));
            host.run(1.0);
            light(&host, &look)
        };
        let depths: Vec<f32> = (0..=10).map(|tenth| at(tenth as f32 / 10.0)).collect();
        assert!(
            depths.windows(2).all(|two| two[0] > two[1]),
            "{profile:?} {depths:?}"
        );
    }
}

#[test]
fn scrolled_back_the_water_shows_how_full_it_was_there() {
    let look = look(Profile::DarkTrue);
    let mut host = Host::new(is_open(0.9, None));
    host.run(1.0);
    let end = light(&host, &look);
    host.then(PierFacts {
        reading: Some(0.1),
        ..is_open(0.9, None)
    });
    host.run(3.0);
    let back = light(&host, &look);
    let mut then = Host::new(is_open(0.1, None));
    then.run(4.0);
    assert!(back > end * 2.0, "{back} was {end}");
    assert!((back - light(&then, &look)).abs() < 0.002);
    host.then(is_open(0.9, None)).run(3.0);
    assert!((light(&host, &look) - end).abs() < 0.001, "and back again");
}

#[test]
fn it_says_nothing_about_a_context_nobody_knows() {
    let unknown = PierFacts {
        context: None,
        ..is_open(0.0, None)
    };
    let look = look(Profile::DarkTrue);
    let mut host = Host::new(is_open(0.6, None));
    host.run(1.0);
    let known = light(&host, &look);
    host.then(unknown).run(3.0);
    assert!(
        (light(&host, &look) - known).abs() < 0.001,
        "it stays as it was"
    );
}

#[test]
fn reduced_motion_goes_straight_there_and_holds_still() {
    let look = look(Profile::DarkTrue);
    for motion in [MotionMode::Reduced, MotionMode::Still] {
        let mut host = Host::moving(PierFacts::default(), motion);
        host.run(1.0).then(is_open(0.3, Some(WorkKind::Reading)));
        assert!(!host.state.diving());
        assert_eq!(host.state.sent(), 1.0);
        for facts in [
            is_open(0.3, Some(WorkKind::Reading)),
            is_open(0.9, Some(WorkKind::Compacting)),
            is_open(0.1, None),
        ] {
            host.then(facts);
            let first = host.draw(FRAME, &look);
            assert_eq!(host.state.next_frame(), None);
            host.run(7.0);
            assert_eq!(host.draw(FRAME, &look), first, "{motion:?} {facts:?}");
            let seat = host.view(FRAME).seat().unwrap();
            assert!(dots(&first, seat) > 12, "the whale stays by its work");
        }
    }
}

#[test]
fn full_motion_tracks_the_host_clock_even_after_a_long_pause() {
    let mut host = Host::new(is_open(0.9, None));
    host.now = Duration::from_secs(300);
    host.state.tick(host.now, host.facts, host.motion);
    let slow = host.state.next_frame().expect("water moves");
    host.then(is_open(0.2, Some(WorkKind::Reading)));
    assert!(host.state.next_frame().unwrap() < slow, "quicker at work");
    host.now += Duration::from_secs(10);
    host.state.tick(host.now, host.facts, host.motion);
    let look = look(Profile::DarkTrue);
    let known = Host::new(is_open(0.2, host.facts.work));
    assert!((light(&host, &look) - light(&known, &look)).abs() < 0.001);
}

#[test]
fn a_conversation_can_be_copied_without_stray_glyphs() {
    let look = look(Profile::DarkTrue);
    for (name, host) in moments() {
        let (_, buf) = host.over(FRAME, &look, |view, buf| {
            let talk = view.talk();
            let ink = look.theme.fg(Role::Foreground);
            for y in (talk.top()..talk.bottom()).step_by(2) {
                buf.set_string(4, y, "one two  three", ink);
            }
        });
        let talk = host.view(FRAME).talk();
        for y in (talk.top()..talk.bottom()).step_by(2) {
            let line: String = row(&buf, y).chars().skip(2).take(18).collect();
            assert_eq!(line, "  one two  three  ", "{name} on row {y}");
        }
        // And once it is under the water there are none anywhere near.
        if ["at work", "shallow", "deeper", "in the dark"].contains(&name) {
            for y in talk.top()..talk.bottom() {
                assert!(!row(&buf, y).contains('▀'), "{name} {}", row(&buf, y));
            }
        }
    }
}

#[test]
fn every_part_has_its_own_place_on_a_screen_of_any_size() {
    for width in [1, 10, 24, 59, 60, 80, 100, 120, 200, 320] {
        for height in [1, 5, 8, 14, 20, 24, 30, 36, 60, 100] {
            for foot in [0, 3, 5, 7] {
                for said in [None, Some(3), Some(500)] {
                    let area = Rect::new(3, 2, width, height);
                    let view = PierView::new(area, foot);
                    let view = said.map_or(view, |rows| view.said(rows));
                    let place = format!("{area:?} foot {foot} said {said:?}");
                    let (talk, live, deck, sky) =
                        (view.talk(), view.live(), view.deck(), view.sky());
                    for part in [view.foot, talk, live, deck, sky] {
                        assert_eq!(area.union(part), area, "{place}: {part:?}");
                    }
                    assert!(talk.intersection(view.foot).is_empty(), "{place}");
                    assert!(deck.intersection(view.foot).is_empty(), "{place}");
                    assert!(sky.intersection(deck).is_empty(), "{place}");
                    assert!(live.intersection(view.foot).is_empty(), "{place}");
                    let Some(seat) = view.seat() else { continue };
                    assert_eq!(area.union(seat), area, "{place}");
                    assert!(seat.intersection(live).is_empty(), "{place}");
                    assert!(seat.intersection(view.foot).is_empty(), "{place}");
                    let words = Rect {
                        height: talk.height.min(said.unwrap_or(u16::MAX)),
                        ..talk
                    };
                    assert!(words.intersection(seat).is_empty(), "{place}");
                    assert!(words.intersection(live).is_empty(), "{place}");
                }
            }
        }
    }
}

#[test]
fn on_a_short_screen_the_whale_stays_for_as_long_as_there_is_room() {
    let view = PierView::new(Rect::new(0, 1, 80, 23), 5);
    assert_eq!(view.seat(), None, "the words might need it");
    assert!(view.said(4).seat().is_some());
    assert!(view.said(11).seat().is_some());
    assert_eq!(view.said(12).seat(), None);
    assert_eq!(view.said(4).talk(), view.said(40).talk(), "no word moves");
    let tall = PierView::new(Rect::new(0, 1, 120, 35), 7);
    assert!(
        tall.said(500).seat().is_some(),
        "on a tall one it never leaves"
    );
}

#[test]
fn every_terminal_and_every_size_gets_what_it_can_show() {
    let moments = moments();
    for profile in Profile::ALL {
        let look = look(profile);
        for (name, host) in &moments {
            for (width, height) in [(1, 3), (9, 6), (24, 10), (40, 16), (80, 24), (120, 36)] {
                let frame = Rect::new(0, 0, width, height);
                let buf = host.draw(frame, &look);
                for at in frame.positions() {
                    let cell = &buf[at];
                    if look.theme.ascii() {
                        assert!(cell.symbol().is_ascii(), "{profile:?} {name} {cell:?}");
                    }
                    if profile == Profile::NoColor {
                        assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset), "{name}");
                    }
                }
            }
        }
    }
}

#[test]
fn it_leaves_what_the_host_drew_alone() {
    let look = look(Profile::DarkTrue);
    let pane = Rect::new(70, 6, 46, 14);
    for (name, host) in moments() {
        let (flat, done) = host.over(FRAME, &look, |_, buf| {
            buf.set_style(pane, look.theme.plane(Plane::Raised));
            buf.set_string(90, 3, "╭──╮⣿⣿", look.theme.fg(Role::Foreground));
        });
        for at in pane.positions() {
            assert_eq!(flat[at].symbol(), done[at].symbol(), "{name} at {at:?}");
        }
        for x in 90..96 {
            assert_eq!(flat[(x, 3)].symbol(), done[(x, 3)].symbol(), "{name}");
            assert_eq!(flat[(x, 3)].fg, done[(x, 3)].fg, "{name}");
        }
    }
}
