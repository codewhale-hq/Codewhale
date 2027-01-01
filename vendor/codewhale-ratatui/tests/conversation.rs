//! A quiet conversation: what is said stays, what is done is one line, and
//! everything can be opened.

use std::time::Duration;

use codewhale_ratatui::{
    LiveLine, MotionMode, Paint, Role, ScrollBack, State, Step, Theme, WorkLine, WorkTarget,
    YourMessage, arrive, freshen, surfacing, testing::Profile,
};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
};

fn dark() -> Theme {
    Profile::DarkTrue.theme().sea()
}

fn draw(part: &dyn Paint, area: Rect, theme: &Theme) -> Buffer {
    let mut buf = Buffer::empty(area);
    buf.set_style(area, theme.bg(Role::Background));
    part.paint(area, &mut buf, theme);
    buf
}

fn row(buf: &Buffer, y: u16) -> String {
    (buf.area.left()..buf.area.right())
        .map(|x| buf[(x, y)].symbol())
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn steps() -> [Step<'static>; 4] {
    [
        Step::new("Thought for 4s", ""),
        Step::new("Read", "src/cache.rs").result("13 lines", Role::Hint),
        Step::new("Changed", "src/cache.rs")
            .result("+5", Role::Live)
            .result("−11", Role::Danger),
        Step::new("Ran the parser tests", "")
            .result("1 failed", Role::Danger)
            .state(State::Failed),
    ]
}

fn done() -> WorkLine<'static> {
    WorkLine::new("Worked for 24s")
        .fact("1 file changed", Role::Muted)
        .and("+5", Role::Live)
        .and("−11", Role::Danger)
        .fact("1 failed", Role::Danger)
}

#[test]
fn a_turns_work_is_one_line_until_it_is_opened() {
    let theme = dark();
    let area = Rect::new(0, 0, 80, 5);
    let line = done();
    assert_eq!(line.height(80, &theme), 1);
    let closed = draw(&line, area, &theme);
    assert_eq!(
        row(&closed, 0),
        "Worked for 24s · 1 file changed +5 −11 · 1 failed ›"
    );
    assert!((1..5).all(|y| row(&closed, y).is_empty()));

    let steps = steps();
    let line = done().open(&steps);
    assert_eq!(line.height(80, &theme), 5);
    let open = draw(&line, area, &theme);
    assert_eq!(
        row(&open, 0),
        "Worked for 24s · 1 file changed +5 −11 · 1 failed ▾"
    );
    assert_eq!(row(&open, 1), "  Thought for 4s");
    assert_eq!(row(&open, 2), "  Read  src/cache.rs  13 lines");
    assert_eq!(row(&open, 3), "  Changed  src/cache.rs  +5 −11");
    assert_eq!(row(&open, 4), "✕ Ran the parser tests  1 failed");
}

#[test]
fn a_pointer_finds_the_line_and_each_step_and_nothing_beside_them() {
    let area = Rect::new(4, 2, 70, 5);
    let steps = steps();
    let line = done().open(&steps);
    let at = |x, y| line.target_at(area, Position::new(x, y));
    assert_eq!(at(4, 2), Some(WorkTarget::Line));
    assert_eq!(at(54, 2), Some(WorkTarget::Line), "the mark is part of it");
    assert_eq!(at(60, 2), None);
    for step in 0..4 {
        assert_eq!(at(10, 3 + step), Some(WorkTarget::Step(usize::from(step))));
    }
    assert_eq!(at(10, 7), None);
    assert_eq!(at(3, 2), None);
    let closed = done();
    assert_eq!(closed.target_at(area, Position::new(10, 3)), None);
}

#[test]
fn what_a_pointer_is_on_and_what_is_open_stand_out() {
    let theme = dark();
    let area = Rect::new(0, 0, 80, 5);
    let steps = steps();
    let quiet = draw(&done().open(&steps), area, &theme);
    for line in [
        done().open(&steps).hovered(Some(WorkTarget::Step(1))),
        done().open(&steps).picked(Some(1)),
    ] {
        let lit = draw(&line, area, &theme);
        assert_eq!(lit[(2, 2)].fg, theme.color(Role::Foreground).unwrap());
        assert_ne!(lit[(2, 2)].bg, quiet[(2, 2)].bg);
        assert_eq!(lit[(2, 1)], quiet[(2, 1)], "and only that one");
    }
}

#[test]
fn in_little_room_whole_facts_go_and_the_mark_stays() {
    let theme = dark();
    let at = |width| row(&draw(&done(), Rect::new(0, 0, width, 1), &theme), 0);
    assert_eq!(at(45), "Worked for 24s · 1 file changed +5 −11 ›");
    assert_eq!(at(30), "Worked for 24s ›");
    assert!(at(10).ends_with('›'), "{}", at(10));
    for width in 0..60 {
        let line = at(width);
        assert!(!line.contains("+5 ›"), "half a count at {width}: {line}");
    }
}

#[test]
fn your_words_are_marked_and_the_light_on_them_fades_out() {
    let theme = dark();
    let area = Rect::new(0, 0, 60, 3);
    let message = YourMessage::new("The parser test is flaky.\nFix it.").aside("10:42");
    assert_eq!(message.height(60, &theme), 2);
    let buf = draw(&message, area, &theme);
    assert!(row(&buf, 0).starts_with("▎ The parser test is flaky."));
    assert!(row(&buf, 0).ends_with("10:42"));
    assert!(row(&buf, 1).starts_with("▎ Fix it."));
    let page = theme.color(Role::Background).unwrap();
    assert_ne!(buf[(2, 0)].bg, page);
    assert_eq!(buf[(59, 0)].bg, page, "nothing marks where it ends");
    assert_eq!(row(&buf, 2), "");
}

#[test]
fn messages_and_open_steps_use_the_host_width() {
    let theme = dark();
    let area = Rect::new(5, 2, 132, 2);
    let text = "x".repeat(112);
    let message = YourMessage::new(&*text).aside("10:42");
    assert_eq!(message.height(area.width, &theme), 1);
    let line = row(&draw(&message, area, &theme), area.y);
    assert!(line.contains(&text) && line.ends_with("10:42"));
    let steps = [Step::new("Read", &*text)];
    let work = done().open(&steps);
    assert!(row(&draw(&work, area, &theme), area.y + 1).contains(&text));
    let narrow = Rect::new(0, 0, 12, 1);
    let message = YourMessage::new("important").aside("too long to fit");
    assert_eq!(message.height(narrow.width, &theme), 1);
    assert!(row(&draw(&message, narrow, &theme), 0).contains("important"));
}

#[test]
fn words_nobody_should_trust_cannot_reorder_a_line() {
    let theme = dark();
    let area = Rect::new(0, 0, 60, 2);
    let bad = "a\u{202e}b\u{1b}[31mc\nd";
    let steps = [Step::new(bad, bad).result(bad, Role::Live)];
    for part in [
        &WorkLine::new(bad).fact(bad, Role::Live).open(&steps) as &dyn Paint,
        &LiveLine::new(bad).took(bad),
        &YourMessage::new(bad).aside(bad),
    ] {
        let buf = draw(part, area, &theme);
        let all = row(&buf, 0) + &row(&buf, 1);
        assert!(!all.contains(['\u{202e}', '\u{1b}', '\n']), "{all:?}");
    }
}

#[test]
fn the_live_line_says_one_thing_and_how_long_it_took() {
    let theme = dark();
    let area = Rect::new(0, 0, 60, 1);
    let live = LiveLine::new("Running the parser tests").took("9s");
    let still = draw(&live, area, &theme);
    assert_eq!(row(&still, 0), "Running the parser tests  9s");
    let at = |ms| {
        let live = live
            .clone()
            .clock(Duration::from_millis(ms), MotionMode::Full);
        draw(&live, area, &theme)
    };
    assert_ne!(at(700), at(1_100), "light passes over it");
    assert_eq!(row(&at(700), 0), row(&still, 0));
    let held = live
        .clone()
        .clock(Duration::from_millis(700), MotionMode::Reduced);
    assert_eq!(draw(&held, area, &theme), still);

    let waits = LiveLine::new("Waiting for your answer").waits(true);
    let one = waits
        .clone()
        .clock(Duration::from_millis(700), MotionMode::Full);
    let two = waits
        .clone()
        .clock(Duration::from_millis(1_100), MotionMode::Full);
    assert_eq!(
        row(&draw(&one, area, &theme), 0),
        "◆ Waiting for your answer"
    );
    assert_eq!(
        draw(&one, area, &theme),
        draw(&two, area, &theme),
        "it waits still"
    );
}

#[test]
fn a_new_live_line_comes_in_and_is_then_only_words() {
    let theme = dark();
    let area = Rect::new(0, 0, 40, 1);
    let at = |ms| {
        let live = LiveLine::new("Reading files")
            .since(Duration::from_millis(ms))
            .clock(Duration::from_millis(2_500), MotionMode::Full);
        draw(&live, area, &theme)
    };
    let muted = theme.color(Role::Muted).unwrap();
    assert_ne!(at(20)[(8, 0)].fg, muted);
    assert_eq!(at(400)[(8, 0)].fg, muted);
}

#[test]
fn there_is_a_way_back_down_only_when_there_is_something_below() {
    let theme = dark();
    // Ten rows of conversation, and one for the button.
    let page = Rect::new(0, 0, 60, 11);
    let paint = |back: ScrollBack<'_>| {
        let mut buf = Buffer::empty(page);
        buf.set_style(page, theme.bg(Role::Background));
        back.paint(page, &mut buf, &theme);
        buf
    };
    assert_eq!(ScrollBack::new(40, 30).latest(page), None, "at the end");
    assert_eq!(ScrollBack::new(8, 0).latest(page), None, "all of it shows");
    let back = ScrollBack::new(40, 12);
    let button = back.latest(page).unwrap();
    assert_eq!(button.y, 10);
    let buf = paint(back);
    assert!(row(&buf, 10).ends_with("↓ Latest"));
    let thumb = |buf: &Buffer| {
        (0..10)
            .filter(|y| buf[(59, *y)].symbol() == "▐")
            .collect::<Vec<_>>()
    };
    assert!(thumb(&buf).is_empty(), "only while someone scrolls");
    let top = thumb(&paint(ScrollBack::new(40, 0).thumb(1.0)));
    let end = thumb(&paint(ScrollBack::new(40, 30).thumb(1.0)));
    assert_eq!((top[0], *end.last().unwrap()), (0, 9));
    assert_eq!(top.len(), end.len());
}

#[test]
fn everything_draws_in_any_terminal_and_in_any_room() {
    let steps = [Step::new("Ran the tests", "").state(State::Failed)];
    let line = WorkLine::new("Worked for 24s")
        .fact("1 failed", Role::Danger)
        .open(&steps)
        .hovered(Some(WorkTarget::Line));
    let live = LiveLine::new("Reading files")
        .took("4s")
        .waits(true)
        .clock(Duration::from_secs(1), MotionMode::Full);
    let you = YourMessage::new("one two three four five six").aside("now");
    let back = ScrollBack::new(90, 4).thumb(1.0);
    for profile in Profile::ALL {
        let theme = profile.theme().sea();
        for width in [0, 1, 2, 3, 7, 14, 40] {
            for height in 0..5 {
                let area = Rect::new(3, 2, width, height);
                for part in [&line as &dyn Paint, &live, &you, &back] {
                    let page = Rect::new(0, 0, 50, 9);
                    let mut buf = Buffer::empty(page);
                    part.paint(area, &mut buf, &theme);
                    for at in page.positions() {
                        let cell = &buf[at];
                        assert!(
                            area.contains(at) || cell.symbol() == " ",
                            "{profile:?} {area:?} drew at {at:?}"
                        );
                        assert!(!theme.ascii() || cell.symbol().is_ascii(), "{cell:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn words_come_up_out_of_the_water_and_end_as_they_were() {
    let theme = dark();
    let area = Rect::new(0, 0, 30, 1);
    let mut plain = Buffer::empty(area);
    plain.set_style(area, theme.bg(Role::Background));
    plain.set_string(0, 0, "The cache is keyed by path.", theme.fg(Role::Muted));
    let mut done = plain.clone();
    arrive(area, 1.0, &mut done, &theme);
    surfacing(area, 27, 0.0, &mut done, &theme);
    freshen(area, 0.0, &mut done, &theme);
    assert_eq!(done, plain);
    let mut tail = plain.clone();
    surfacing(area, 27, 1.0, &mut tail, &theme);
    assert_eq!(tail[(0, 0)], plain[(0, 0)], "what was there stays");
    assert_ne!(tail[(26, 0)].fg, plain[(26, 0)].fg);
    let mut new = plain.clone();
    freshen(area, 1.0, &mut new, &theme);
    assert_eq!(new[(0, 0)].fg, theme.color(Role::Foreground).unwrap());
}
