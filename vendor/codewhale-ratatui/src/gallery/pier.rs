//! One whole conversation, from the pier to the deep and back up.
//!
//! [`PierDemo`] is what a host does with [`Pier`]: it keeps the words, the
//! scroll and what is open, says what is true once a frame, and paints words.
//! Everything it says and does is made up. `examples/pier.rs` runs it with a
//! keyboard and a mouse.

use std::{borrow::Cow, time::Duration};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    text::{Line, Span},
    widgets::Widget,
};

use super::Entry;
use crate::{
    Bar, BarFact, BarOutcome, BarState, BarTab, DockIcon, DockIconKind, Glass, KeyHint, KeyHints,
    LightField, LiveLine, LogoShow, Look, MessageBox, MotionMode, Paint, Picture, Pier, PierFacts,
    PierState, PierView, Role, ScrollBack, Step, Theme, Wordmark, WorkKind, WorkLine, WorkTarget,
    WorkbarPanel, YourMessage, glyphs, light::unit, surfacing,
};

/// One thing it does: when, what the live line says, and what is left of it.
struct Act {
    until: f32,
    kind: WorkKind,
    live: &'static str,
    /// Verb, object and result. Without a verb it is only talk.
    step: (&'static str, &'static str, &'static [(&'static str, Role)]),
    /// What a closer look shows.
    lines: &'static [&'static str],
}

/// One turn: how long it is said to take, and what comes of it.
struct Turn {
    ask: &'static str,
    took: &'static str,
    acts: &'static [Act],
    says: &'static [(f32, &'static str)],
    done: f32,
    files: Option<(&'static str, &'static str, &'static str)>,
    /// How full the context is when it is over.
    context: f32,
}

const TURNS: [Turn; 4] = [
    Turn {
        ask: "The parser test is flaky. Find out why and fix it.",
        took: "Worked for 19s",
        done: 15.6,
        files: Some(("1 file changed", "+5", "−11")),
        context: 0.15,
        acts: &[
            Act {
                until: 3.6,
                kind: WorkKind::Thinking,
                live: "Thinking",
                step: ("Thought for 4s", "", &[]),
                lines: &[
                    "It fails about one run in five, so I should look for",
                    "shared state. A cache for the whole process would let",
                    "parallel tests overwrite each other.",
                ],
            },
            Act {
                until: 5.4,
                kind: WorkKind::Reading,
                live: "Reading cache.rs",
                step: (
                    "Read",
                    "crates/parser/src/cache.rs",
                    &[("13 lines", Role::Hint)],
                ),
                lines: &[
                    "static GLOBAL_CACHE: Lazy<Mutex<Cache>> =",
                    "    Lazy::new(Default::default);",
                ],
            },
            Act {
                until: 7.2,
                kind: WorkKind::Searching,
                live: "Looking through files",
                step: (
                    "Looked through files",
                    "GLOBAL_CACHE",
                    &[("2 matches", Role::Hint)],
                ),
                lines: &[
                    "crates/parser/src/cache.rs:4",
                    "crates/parser/src/lib.rs:31",
                ],
            },
            Act {
                until: 9.6,
                kind: WorkKind::Writing,
                live: "",
                step: ("", "", &[]),
                lines: &[],
            },
            Act {
                until: 11.6,
                kind: WorkKind::Editing,
                live: "Changing cache.rs",
                step: (
                    "Changed",
                    "crates/parser/src/cache.rs",
                    &[("+5", Role::Live), ("−11", Role::Danger)],
                ),
                lines: &[
                    "−static GLOBAL_CACHE: Lazy<Mutex<Cache>> =",
                    "−    Lazy::new(Default::default);",
                    "+thread_local! {",
                    "+    static CACHE: RefCell<Cache> = Default::default();",
                    "+}",
                ],
            },
            Act {
                until: 14.4,
                kind: WorkKind::Testing,
                live: "Running the parser tests",
                step: ("Ran the parser tests", "", &[("200 passed", Role::Hint)]),
                lines: &[
                    "$ cargo test -p parser -- --test-threads=8",
                    "",
                    "running 200 tests",
                    "test result: ok. 200 passed; 0 failed",
                ],
            },
        ],
        says: &[
            (
                7.3,
                "It's a race. The tokenizer cache is one static for the whole process, so \
                 parallel tests overwrite each other. I'll give each thread its own cache.",
            ),
            (
                14.4,
                "The race is fixed. Each thread now keeps its own cache.",
            ),
        ],
    },
    Turn {
        ask: "Now make the whole suite run in parallel.",
        took: "Worked for 4m 12s",
        done: 15.0,
        files: Some(("2 files changed", "+47", "−9")),
        context: 0.52,
        acts: &[
            Act {
                until: 2.6,
                kind: WorkKind::Thinking,
                live: "Thinking",
                step: ("Thought for 9s", "", &[]),
                lines: &[
                    "The suite runs one test at a time because twelve of",
                    "them share a folder. Give each its own and the rest",
                    "can run side by side.",
                ],
            },
            Act {
                until: 4.6,
                kind: WorkKind::Reading,
                live: "Reading pool.rs",
                step: (
                    "Read",
                    "crates/runner/src/pool.rs",
                    &[("88 lines", Role::Hint)],
                ),
                lines: &[
                    "pub fn run(tests: Vec<Test>) -> Report {",
                    "    tests.into_iter().map(Test::run).collect()",
                    "}",
                ],
            },
            Act {
                until: 6.6,
                kind: WorkKind::Searching,
                live: "Looking through files",
                step: (
                    "Looked through files",
                    "serial_test",
                    &[("14 matches", Role::Hint)],
                ),
                lines: &[
                    "crates/runner/tests/fixtures.rs:12",
                    "crates/runner/tests/fixtures.rs:31",
                    "and 12 more",
                ],
            },
            Act {
                until: 9.4,
                kind: WorkKind::Editing,
                live: "Changing pool.rs",
                step: (
                    "Changed",
                    "crates/runner/src/pool.rs",
                    &[("+41", Role::Live), ("−9", Role::Danger)],
                ),
                lines: &[
                    "−    tests.into_iter().map(Test::run).collect()",
                    "+    let pool = Pool::new(cores());",
                    "+    pool.map(tests, Test::run)",
                ],
            },
            Act {
                until: 13.6,
                kind: WorkKind::Testing,
                live: "Running the whole suite",
                step: ("Ran the whole suite", "", &[("1,204 passed", Role::Hint)]),
                lines: &[
                    "$ cargo nextest run",
                    "",
                    "Summary [38.2s] 1204 tests run: 1204 passed",
                ],
            },
        ],
        says: &[(
            13.6,
            "The suite runs in 38 seconds, down from 4 minutes. Twelve tests shared one \
             temporary folder, so I gave each its own.",
        )],
    },
    Turn {
        ask: "Great. Do the same for the docs build.",
        took: "Worked for 2m 40s",
        done: 12.6,
        files: Some(("1 file changed", "+58", "−71")),
        context: 0.9,
        acts: &[
            Act {
                until: 2.4,
                kind: WorkKind::Thinking,
                live: "Thinking",
                step: ("Thought for 6s", "", &[]),
                lines: &[
                    "Each page is rendered in turn, and the theme is read",
                    "again for every one. Read it once and share it.",
                ],
            },
            Act {
                until: 5.0,
                kind: WorkKind::Reading,
                live: "Reading build.rs",
                step: ("Read", "docs/build.rs", &[("210 lines", Role::Hint)]),
                lines: &[
                    "for page in pages {",
                    "    let theme = Theme::load(dir)?;",
                    "    render(page, &theme)?;",
                    "}",
                ],
            },
            Act {
                until: 8.0,
                kind: WorkKind::Editing,
                live: "Changing build.rs",
                step: (
                    "Changed",
                    "docs/build.rs",
                    &[("+58", Role::Live), ("−71", Role::Danger)],
                ),
                lines: &[
                    "−    let theme = Theme::load(dir)?;",
                    "+let theme = Theme::load(dir)?;",
                    "+pages.par_iter().try_for_each(|page| render(page, &theme))",
                ],
            },
            Act {
                until: 11.8,
                kind: WorkKind::Running,
                live: "Building the docs",
                step: ("Built the docs", "", &[("412 pages", Role::Hint)]),
                lines: &["$ cargo run -p docs", "", "wrote 412 pages in 11.3s"],
            },
        ],
        says: &[(11.8, "The docs build in 11 seconds, down from 52.")],
    },
    Turn {
        ask: "What did we change today?",
        took: "Worked for 3s",
        done: 4.4,
        files: None,
        context: 0.2,
        acts: &[Act {
            until: 2.2,
            kind: WorkKind::Remembering,
            live: "Looking back",
            step: ("Looked back over the conversation", "", &[]),
            lines: &["The parser cache, the test suite and the docs build."],
        }],
        says: &[(
            2.2,
            "The parser cache is per thread, the suite runs in parallel, and the docs build \
             in 11 seconds. This is made up, but every word you typed is still above.",
        )],
    },
];

/// What it says it kept when it makes room.
const KEPT: [&str; 5] = [
    "The parser cache is per thread now (cache.rs).",
    "The suite runs in parallel, 38 seconds (pool.rs).",
    "The docs build in 11 seconds (docs/build.rs).",
    "",
    "Nothing is left open, and every word is still above.",
];

const STARTERS: [(&str, &str); 4] = [
    ("Explain this project", "↑↓ move"),
    ("Find and fix a bug", ""),
    ("Run the tests", ""),
    ("What Codewhale can do", "F1"),
];

/// Something in the conversation, in the order it is read.
enum Said {
    You(String),
    Work(usize),
    It(&'static str, usize),
    Room(usize),
}

/// A turn that was asked for, or room that was made.
enum Asked {
    Turn {
        words: String,
        story: usize,
        /// When it began, in seconds.
        from: f32,
    },
    Room,
}

/// What is open for a closer look: a step of a turn, or what was kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Closer {
    Step(usize, usize),
    Kept,
}

/// What a pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Under {
    /// The line of work of the `n`th thing said, and which part of it.
    Work(usize, WorkTarget),
    Latest,
    Close,
}

/// A conversation on the pier.
pub struct PierDemo {
    pub pier: PierState,
    pub bar: BarState,
    pub draft: String,
    /// Hold still, as reduced motion does.
    pub still: bool,
    pub show: LogoShow,
    /// The logo as a picture, once it was handed to the terminal.
    pub whale: Option<u32>,
    /// How full the context is.
    pub context: f32,
    now: f32,
    asked: Vec<Asked>,
    /// When it began to make room.
    making: Option<f32>,
    open: Option<usize>,
    look: Option<Closer>,
    /// Rows scrolled back from the end.
    back: usize,
    scrolled: f32,
    hovered: Option<Under>,
    /// Where the lines of work were painted, for pointers.
    lines: Vec<(usize, Rect)>,
    latest: Option<Rect>,
    sheet: Option<Rect>,
    /// How full the context was at the rows shown, when that is not the end.
    reading: Option<f32>,
    /// Whether the terminal only shows plain characters.
    ascii: bool,
}

impl Default for PierDemo {
    fn default() -> Self {
        Self {
            pier: PierState::new(),
            bar: BarState::default(),
            draft: String::new(),
            still: false,
            show: LogoShow::Letters,
            whale: None,
            context: 0.02,
            now: 0.0,
            asked: Vec::new(),
            making: None,
            open: None,
            look: None,
            back: 0,
            scrolled: f32::NEG_INFINITY,
            hovered: None,
            lines: Vec::new(),
            latest: None,
            sheet: None,
            reading: None,
            ascii: false,
        }
    }
}

impl PierDemo {
    /// How long the whale takes to its seat before the first work begins.
    const DIVE: f32 = 2.6;
    /// Making room takes this long here.
    const ROOM: f32 = 6.4;

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn motion(&self) -> MotionMode {
        if self.still {
            MotionMode::Still
        } else {
            MotionMode::Full
        }
    }

    /// The turn that is going on or was last: its story, and how long ago it
    /// began.
    fn turn(&self) -> Option<(&'static Turn, f32)> {
        self.asked.iter().rev().find_map(|asked| match asked {
            Asked::Turn { story, from, .. } => Some((&TURNS[*story], self.now - from)),
            Asked::Room => None,
        })
    }

    /// Whether it is busy with a turn.
    #[must_use]
    pub fn working(&self) -> bool {
        self.turn().is_some_and(|(turn, at)| at < turn.done) || self.making.is_some()
    }

    fn act(&self) -> Option<(&'static Act, f32)> {
        let (turn, at) = self.turn()?;
        let i = turn.acts.iter().position(|act| at < act.until)?;
        let from = if i == 0 { 0.0 } else { turn.acts[i - 1].until };
        Some((&turn.acts[i], at - from))
    }

    fn work(&self) -> Option<WorkKind> {
        if self.making.is_some() {
            return Some(WorkKind::Compacting);
        }
        let (turn, at) = self.turn()?;
        match self.act() {
            Some((act, _)) => Some(act.kind),
            None if at < turn.done => Some(WorkKind::Writing),
            None if at < turn.done + 2.4 => Some(WorkKind::Done),
            None => None,
        }
    }

    /// Send what is typed, or the next thing to ask when nothing is.
    pub fn send(&mut self) {
        if self.working() {
            return;
        }
        let turns = self
            .asked
            .iter()
            .filter(|asked| matches!(asked, Asked::Turn { .. }))
            .count();
        let story = turns.min(TURNS.len() - 1);
        let mut words = std::mem::take(&mut self.draft);
        if words.trim().is_empty() {
            TURNS[story].ask.clone_into(&mut words);
        }
        let dive = if self.asked.is_empty() && !self.still {
            Self::DIVE
        } else {
            0.4
        };
        self.asked.push(Asked::Turn {
            words,
            story,
            from: self.now + dive,
        });
        (self.back, self.open, self.look) = (0, None, None);
    }

    /// Make room in the context now.
    pub fn make_room(&mut self) {
        if !self.asked.is_empty() && !self.working() {
            self.making = Some(self.now);
            (self.look, self.back) = (None, 0);
        }
    }

    /// Back to the pier, with nothing said.
    pub fn restart(&mut self) {
        let kept = std::mem::take(self);
        *self = Self {
            pier: kept.pier,
            bar: kept.bar,
            still: kept.still,
            show: kept.show,
            whale: kept.whale,
            now: kept.now,
            ..Self::default()
        };
    }

    /// Scroll back by this many rows, or down again.
    pub fn scroll(&mut self, rows: isize) {
        self.back = self.back.saturating_add_signed(rows);
        self.scrolled = self.now;
    }

    fn toggle(&mut self, i: usize) {
        let steps = |i: usize| self.steps(i).len();
        // What you clicked stays where it is: the page grows below it.
        let (closed, opened) = (self.open.map_or(0, steps), steps(i));
        if self.open == Some(i) {
            self.open = None;
            self.back = self.back.saturating_sub(closed);
        } else {
            self.open = Some(i);
            self.back = (self.back + opened).saturating_sub(closed);
        }
        self.look = None;
    }

    /// Open the work of the last turn, or close it again.
    pub fn toggle_last(&mut self) {
        let last = self
            .asked
            .iter()
            .rposition(|asked| matches!(asked, Asked::Turn { .. }));
        if let Some(last) = last {
            self.toggle(last);
        }
    }

    /// A closer look at a step of the open turn.
    pub fn look_at(&mut self, step: Option<usize>) {
        self.look = step.and_then(|step| Some(Closer::Step(self.open?, step)));
    }

    /// Handle a key. `false` when it is time to go.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return true;
        }
        if self.bar.handle_key(key) != BarOutcome::Ignored {
            return true;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c' | 'q') => return false,
                KeyCode::Char('r') => self.make_room(),
                KeyCode::Char('n') => self.restart(),
                KeyCode::Char('o') => self.toggle_last(),
                KeyCode::Char('s') => self.still = !self.still,
                KeyCode::Char('f') => self.context = (self.context + 0.15).min(1.0),
                _ => {}
            }
            return true;
        }
        match key.code {
            KeyCode::Enter => self.send(),
            KeyCode::Backspace => {
                self.draft.pop();
            }
            KeyCode::Char(c) => self.draft.push(c),
            KeyCode::Up => self.scroll(1),
            KeyCode::Down => self.scroll(-1),
            KeyCode::PageUp => self.scroll(12),
            KeyCode::PageDown => self.scroll(-12),
            KeyCode::Home => self.scroll(9_999),
            KeyCode::End => self.back = 0,
            KeyCode::Esc => {
                if self.look.take().is_none()
                    && let Some(open) = self.open
                {
                    self.toggle(open);
                }
            }
            _ => {}
        }
        true
    }

    fn under(&self, at: Position) -> Option<Under> {
        if let Some(sheet) = self.sheet.filter(|_| self.look.is_some()) {
            return sheet.contains(at).then_some(Under::Close);
        }
        if self.latest.is_some_and(|latest| latest.contains(at)) {
            return Some(Under::Latest);
        }
        self.lines.iter().find_map(|(i, area)| {
            let steps = self.steps(*i);
            let line = self.line(*i, &steps, false);
            line.target_at(*area, at)
                .map(|target| Under::Work(*i, target))
        })
    }

    pub fn hover(&mut self, at: Position) {
        self.hovered = self.under(at);
    }

    pub fn click(&mut self, at: Position) {
        match self.under(at) {
            Some(Under::Latest) => self.back = 0,
            Some(Under::Close) | None => self.look = None,
            Some(Under::Work(i, WorkTarget::Line)) => {
                if matches!(self.asked[i], Asked::Room) {
                    self.look = (self.look != Some(Closer::Kept)).then_some(Closer::Kept);
                } else {
                    self.toggle(i);
                }
            }
            Some(Under::Work(i, WorkTarget::Step(step))) => {
                let now = Closer::Step(i, step);
                self.look = (self.look != Some(now)).then_some(now);
            }
        }
    }

    /// Its own words, for a terminal that only shows plain characters.
    fn plain(&self, words: &'static str) -> Cow<'static, str> {
        if self.ascii {
            words.replace('−', "-").into()
        } else {
            words.into()
        }
    }

    /// The steps of a turn, as far as it has come.
    fn steps(&self, i: usize) -> Vec<Step<'static>> {
        let Some(Asked::Turn { story, from, .. }) = self.asked.get(i) else {
            return Vec::new();
        };
        TURNS[*story]
            .acts
            .iter()
            .filter(|act| !act.step.0.is_empty() && self.now - from >= act.until)
            .map(|act| {
                let (verb, object, result) = act.step;
                result
                    .iter()
                    .fold(Step::new(verb, object), |step, (words, role)| {
                        step.result(self.plain(words), *role)
                    })
            })
            .collect()
    }

    fn line<'a>(&self, i: usize, steps: &'a [Step<'a>], hover: bool) -> WorkLine<'a> {
        let hovered = match self.hovered {
            Some(Under::Work(on, target)) if hover && on == i => Some(target),
            _ => None,
        };
        let Some(Asked::Turn { story, from, .. }) = self.asked.get(i) else {
            return WorkLine::new("Made room").hovered(hovered);
        };
        let turn = &TURNS[*story];
        let mut line = if self.now - from < turn.done {
            let words = match steps.len() {
                1 => "1 step".to_owned(),
                n => format!("{n} steps"),
            };
            WorkLine::new(words)
        } else {
            let line = WorkLine::new(turn.took);
            turn.files.map_or(line.clone(), |(files, more, less)| {
                line.fact(files, Role::Muted)
                    .and(more, Role::Live)
                    .and(self.plain(less), Role::Danger)
            })
        };
        if self.open == Some(i) {
            line = line.open(steps);
        }
        let picked = match self.look {
            Some(Closer::Step(on, step)) if on == i => Some(step),
            _ => None,
        };
        line.hovered(hovered).picked(picked)
    }

    /// Everything said so far, with how far each has come in.
    fn said(&self) -> Vec<(Said, f32)> {
        let mut said = Vec::new();
        for (i, asked) in self.asked.iter().enumerate() {
            let Asked::Turn { words, story, from } = asked else {
                said.push((Said::Room(i), 1.0));
                continue;
            };
            let at = self.now - from;
            said.push((Said::You(words.clone()), 1.0));
            if !self.steps(i).is_empty() {
                said.push((Said::Work(i), 1.0));
            }
            for (when, words) in TURNS[*story].says {
                if at >= *when {
                    let shown = ((at - when) * 60.0) as usize;
                    let whole = words.chars().count();
                    let fresh = 1.0 - unit((shown as f32 - whole as f32) / 30.0);
                    said.push((Said::It(words, shown.min(whole)), fresh));
                }
            }
        }
        said
    }

    /// How full the context was where someone is reading.
    fn reading(&self, top: usize) -> Option<f32> {
        if self.back == 0 {
            return None;
        }
        let mut before = 0.02;
        for (i, area) in &self.lines {
            if let Some(Asked::Turn { story, .. }) = self.asked.get(*i) {
                let full = TURNS[*story].context;
                if usize::from(area.y) >= top {
                    return Some((before + full) / 2.0);
                }
                before = full;
            }
        }
        Some(before)
    }

    /// Move on to `elapsed`: once a frame, before it is painted.
    pub fn tick(&mut self, elapsed: Duration) {
        self.now = elapsed.as_secs_f32();
        self.go_on();
        let facts = PierFacts {
            open: !self.asked.is_empty(),
            context: Some(self.context),
            work: self.work(),
            reading: self.reading,
        };
        self.pier.tick(elapsed, facts, self.motion());
    }

    pub fn paint(&mut self, frame: Rect, buf: &mut Buffer, look: &Look) {
        let frame = frame.intersection(buf.area);
        if frame.is_empty() {
            return;
        }
        let theme = &look.theme;
        self.ascii = theme.ascii();
        look.begin(frame, buf);
        let layout = self.with_bar(theme, |bar| {
            bar.paint(frame, buf, theme);
            bar.layout(frame)
        });
        let home = self.asked.is_empty();
        let typing = MessageBox::new(self.draft.as_str())
            .hint(if home {
                "Describe a task"
            } else if self.working() {
                "Guide it while it works"
            } else {
                "Reply"
            })
            .focused(true)
            .mode("Accept Edits");
        let air = if frame.height >= 34 { 3 } else { 1 };
        let mut view = PierView::new(layout.room(), typing.height(frame.width, theme) + air);
        let keys = KeyHints::new(if home {
            vec![
                KeyHint::new("Enter", "send"),
                KeyHint::new("Ctrl+Q", "quit"),
            ]
        } else if self.working() {
            vec![KeyHint::new("Esc", "stop")]
        } else {
            Vec::new()
        });
        typing.keys(&keys).paint(view.foot, buf, theme);
        self.lines.clear();
        (self.latest, self.sheet) = (None, None);
        let mut light = LightField::new(frame, layout.surface());
        self.reading = None;
        if home {
            self.at_home(&view, buf, theme);
        } else {
            view = view.said(self.rows(&view, theme));
            self.reading = self.talk(&view, buf, theme);
            self.live(&view, buf, theme);
            if let Some(at) = self.closer(layout.room(), &view, buf, theme) {
                light = light.behind(at, layout.room(), 0.3);
            }
        }
        Pier::new(look, &self.pier, view).finish(light, buf);
    }

    /// What happens by itself: the context fills, and room is made in it.
    fn go_on(&mut self) {
        if let Some(from) = self.making {
            if self.now - from >= Self::ROOM {
                self.making = None;
                self.context = 0.12;
                self.asked.push(Asked::Room);
            }
            return;
        }
        let Some((turn, at)) = self.turn() else {
            return;
        };
        let since_room = self
            .asked
            .iter()
            .rev()
            .take_while(|asked| matches!(asked, Asked::Room))
            .count();
        if since_room > 0 || at < 0.0 {
            return;
        }
        let before = self
            .asked
            .iter()
            .rev()
            .nth(1)
            .map_or(0.02, |asked| match asked {
                Asked::Turn { story, .. } => TURNS[*story].context,
                Asked::Room => 0.12,
            });
        let full = before + (turn.context - before) * unit(at / turn.done);
        self.context = self.context.max(full);
        if self.context >= 0.88 && at > turn.done + 4.0 {
            self.make_room();
        }
    }

    fn with_bar<R>(&self, theme: &Theme, then: impl FnOnce(&Bar<'_>) -> R) -> R {
        let home = self.asked.is_empty();
        let title = match self.asked.first() {
            Some(Asked::Turn { words, .. }) => words.as_str(),
            _ => "Sessions",
        };
        let title = crate::text::truncate(title, 26, theme.ascii());
        let tabs = [BarTab::new("this", title)];
        let icon = |kind| DockIcon::new(kind).show(self.show);
        // A number is only here when it is news.
        let full = self.context >= 0.8;
        let percent = if full {
            format!("{:.0}%", self.context * 100.0)
        } else {
            String::new()
        };
        let context = icon(DockIconKind::Context).fill(self.context).quiet(!full);
        let mut facts = vec![
            BarFact::panel(WorkbarPanel::Tasks, "").icon(icon(DockIconKind::Tasks).quiet(true)),
            BarFact::panel(WorkbarPanel::Files, "").icon(icon(DockIconKind::Files).quiet(true)),
            BarFact::panel(WorkbarPanel::Context, percent)
                .role(Role::Attention)
                .icon(context),
            BarFact::panel(WorkbarPanel::Git, "").icon(icon(DockIconKind::Git).quiet(true)),
        ];
        facts.push(BarFact::new("model", "Model", "step-5").strong().keep(9));
        let mut bar = Bar::new(&tabs, &facts)
            .state(&self.bar)
            .selected((!home).then_some(0))
            .show(self.show);
        if let Some(whale) = self.whale {
            bar = bar.whale(Picture::Kitty(whale));
        }
        then(&bar)
    }

    fn at_home(&self, view: &PierView, buf: &mut Buffer, theme: &Theme) {
        let sky = view.sky();
        if sky.height > 2 {
            // The name in dots where they fit, and in words where they do not.
            let (_, height) =
                Wordmark::fits(sky.width, sky.height.saturating_sub(2)).unwrap_or((0, 1));
            let word = Rect { height, ..sky };
            Wordmark::new().paint(word, buf, theme);
            let (mut x, y) = (sky.x, word.bottom() + u16::from(height > 1));
            for (words, role) in [
                ("~/work/tidepool", Role::Foreground),
                ("main", Role::Live),
                (concat!("v", env!("CARGO_PKG_VERSION")), Role::Hint),
            ] {
                let room = usize::from(sky.right().saturating_sub(x));
                x = buf.set_stringn(x, y, words, room, theme.fg(role)).0 + 2;
            }
        }
        let deck = view.deck();
        for ((words, key), y) in STARTERS.iter().zip(deck.top()..deck.bottom()) {
            let first = y == deck.y;
            let mark = glyphs::pick("›", theme.ascii());
            let role = if first { Role::Accent } else { Role::Hint };
            let room = usize::from(deck.width.saturating_sub(2));
            buf.set_stringn(deck.x, y, mark, 1, theme.fg(role));
            buf.set_stringn(deck.x + 2, y, words, room, theme.fg(Role::Foreground));
            if !key.is_empty() && !theme.ascii() && room > words.len() + key.chars().count() + 2 {
                Line::from(Span::styled(*key, theme.fg(Role::Hint)))
                    .right_aligned()
                    .render(
                        Rect {
                            y,
                            height: 1,
                            ..deck
                        },
                        buf,
                    );
            }
        }
    }

    /// Where everything said goes on a page of its own, from the top.
    fn measured<'s>(
        &self,
        said: &'s [(Said, f32)],
        width: u16,
        theme: &Theme,
    ) -> Vec<(Rect, &'s (Said, f32))> {
        let indent = YourMessage::INDENT;
        let wide = width.saturating_sub(indent);
        let mut y = 0;
        said.iter()
            .map(|part| {
                let (x, width, height) = match &part.0 {
                    Said::You(words) => {
                        let you = YourMessage::new(words.as_str());
                        (0, width, you.height(width, theme))
                    }
                    Said::Work(i) => {
                        let steps = self.steps(*i);
                        (
                            indent,
                            wide,
                            self.line(*i, &steps, true).height(wide, theme),
                        )
                    }
                    Said::It(words, _) => {
                        let wide = wide.min(84);
                        (indent, wide, lines(words, wide).len() as u16)
                    }
                    Said::Room(_) => (indent, wide, 1),
                };
                let area = Rect::new(x, y, width, height);
                y += height + 1;
                (area, part)
            })
            .collect()
    }

    /// The column the conversation is in.
    fn column(talk: Rect) -> Rect {
        let edge = 2.min(talk.width / 8);
        Rect {
            x: talk.x + edge,
            width: talk.width.saturating_sub(2 * edge),
            ..talk
        }
    }

    /// Rows the conversation takes.
    fn rows(&self, view: &PierView, theme: &Theme) -> u16 {
        let said = self.said();
        let width = Self::column(view.talk()).width;
        self.measured(&said, width, theme)
            .last()
            .map_or(0, |(area, _)| area.bottom())
    }

    /// The whole conversation, painted on a page of its own and shown from
    /// where someone has scrolled to. Nothing is ever taken out of it.
    fn talk(&mut self, view: &PierView, buf: &mut Buffer, theme: &Theme) -> Option<f32> {
        let talk = view.talk();
        let column = Self::column(talk);
        if talk.is_empty() || column.width < 8 {
            return None;
        }
        let said = self.said();
        let parts = self.measured(&said, column.width, theme);
        let y = parts.last().map_or(0, |(area, _)| area.bottom());
        let rows = usize::from(y);
        let room = usize::from(talk.height);
        let last = rows.saturating_sub(room);
        self.back = self.back.min(last);
        let from = last - self.back;
        let mut page = Buffer::empty(Rect::new(0, 0, column.width, y.max(1)));
        page.set_style(page.area, theme.bg(Role::Background));
        let mut places = Vec::new();
        for (area, (said, fresh)) in parts {
            match said {
                Said::You(words) => {
                    YourMessage::new(words.as_str()).paint(area, &mut page, theme);
                }
                Said::Work(i) => {
                    let steps = self.steps(*i);
                    self.line(*i, &steps, true).paint(area, &mut page, theme);
                    places.push((*i, area));
                }
                Said::It(words, shown) => {
                    let ink = theme.fg(Role::Foreground);
                    let mut left = *shown;
                    for (line, y) in lines(words, area.width).into_iter().zip(area.y..) {
                        let count = line.chars().count();
                        let now: String = line.chars().take(left).collect();
                        let (end, _) = page.set_stringn(area.x, y, now, 999, ink);
                        if left <= count + 1 && !self.still {
                            let row = Rect {
                                y,
                                height: 1,
                                ..area
                            };
                            surfacing(row, end, *fresh, &mut page, theme);
                        }
                        left = left.saturating_sub(count + 1);
                    }
                }
                Said::Room(i) => {
                    self.line(*i, &[], true).paint(area, &mut page, theme);
                    places.push((*i, area));
                }
            }
        }
        // The first message rises from where it was typed to its place.
        let rises = f32::from(view.foot.y.saturating_sub(talk.y)) * (1.0 - self.pier.sent());
        let rises = rises.round() as u16;
        for row in 0..talk.height {
            let source = from + usize::from(row);
            let y = talk.y + row + rises;
            if source >= rows || y >= view.foot.y {
                break;
            }
            for x in 0..column.width {
                buf[(column.x + x, y)] = page[(x, source as u16)].clone();
            }
        }
        self.lines = places;
        let reading = self.reading(from + 4);
        self.lines = std::mem::take(&mut self.lines)
            .into_iter()
            .filter_map(|(i, area)| {
                let top = usize::from(area.y).checked_sub(from)? as u16;
                let end = (talk.y + top + area.height).min(talk.bottom());
                let y = talk.y + top;
                (y < end).then(|| {
                    let area = Rect {
                        x: column.x + area.x,
                        y,
                        width: area.width,
                        height: end - y,
                    };
                    (i, area)
                })
            })
            .collect();
        let back = ScrollBack::new(rows, from)
            .thumb(1.0 - unit((self.now - self.scrolled - 1.0) / 0.8))
            .hovered(self.hovered == Some(Under::Latest));
        let with_button = Rect {
            height: talk.height + 1,
            ..talk
        };
        back.paint(with_button, buf, theme);
        self.latest = back.latest(with_button);
        reading
    }

    fn live(&self, view: &PierView, buf: &mut Buffer, theme: &Theme) {
        let elapsed = Duration::from_secs_f32(self.now);
        let line = if let Some(from) = self.making {
            LiveLine::new("Making room").since(Duration::from_secs_f32(self.now - from))
        } else if let Some((act, since)) = self.act().filter(|(act, _)| !act.live.is_empty()) {
            if since < 0.0 {
                return;
            }
            LiveLine::new(act.live)
                .took(format!("{}s", since as u32 + 1))
                .since(Duration::from_secs_f32(since))
        } else {
            return;
        };
        line.clock(elapsed, self.motion())
            .paint(view.live(), buf, theme);
    }

    /// One more ledge, out from the wall: what a step did, or what was kept.
    fn closer(
        &mut self,
        room: Rect,
        view: &PierView,
        buf: &mut Buffer,
        theme: &Theme,
    ) -> Option<Rect> {
        let (title, lines): (String, &[&str]) = match self.look? {
            Closer::Kept => ("What it kept".to_owned(), &KEPT),
            Closer::Step(i, step) => {
                let Some(Asked::Turn { story, .. }) = self.asked.get(i) else {
                    return None;
                };
                let act = TURNS[*story]
                    .acts
                    .iter()
                    .filter(|act| !act.step.0.is_empty())
                    .nth(step)?;
                let (verb, object, _) = act.step;
                (format!("{verb}  {object}").trim_end().to_owned(), act.lines)
            }
        };
        let width = 64.min(room.width.saturating_sub(4));
        let height = (lines.len() as u16 + 4).min(view.foot.y.saturating_sub(room.y + 4));
        let area = Rect {
            x: room.right() - width,
            y: room.y + 4,
            width,
            height,
        };
        if height < 5 || width < 24 {
            return None;
        }
        let inner = Glass::opened()
            .shadow(false)
            .hangs(false)
            .title(title)
            .aside("Esc")
            .draw(area, buf, theme);
        for (line, y) in lines.iter().zip(inner.top()..inner.bottom()) {
            let role = match line.chars().next() {
                Some('+') => Role::Live,
                Some('−') => Role::Danger,
                Some('$') => Role::Foreground,
                _ => Role::Muted,
            };
            let line = self.plain(line);
            buf.set_stringn(inner.x, y, line, usize::from(inner.width), theme.fg(role));
        }
        self.sheet = Some(area);
        Some(area)
    }
}

/// `words` in lines of at most `width`.
fn lines(words: &str, width: u16) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in words.split(' ') {
        let line = lines.last_mut().expect("there is always one");
        if !line.is_empty()
            && crate::text::width(line) + 1 + crate::text::width(word) > usize::from(width)
        {
            lines.push(word.to_owned());
        } else {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    lines
}

/// The demonstration `seconds` in, with Enter pressed at each of `sends`.
#[must_use]
pub fn after(seconds: f32, sends: &[f32]) -> PierDemo {
    const STEP: f32 = 0.05;
    let mut demo = PierDemo::new();
    let mut sends = sends.iter().copied().peekable();
    for i in 0..=(seconds / STEP) as u32 {
        let at = i as f32 * STEP;
        if sends.next_if(|when| *when <= at).is_some() {
            demo.send();
        }
        demo.tick(Duration::from_secs_f32(at));
    }
    demo
}

fn show(mut demo: PierDemo, area: Rect, buf: &mut Buffer, theme: &Theme) {
    demo.paint(area, buf, &Look::new(*theme));
}

fn home(area: Rect, buf: &mut Buffer, theme: &Theme) {
    show(after(2.0, &[]), area, buf, theme);
}

fn dive(area: Rect, buf: &mut Buffer, theme: &Theme) {
    show(after(2.4, &[1.0]), area, buf, theme);
}

fn working(area: Rect, buf: &mut Buffer, theme: &Theme) {
    show(after(10.2, &[1.0]), area, buf, theme);
}

/// What a turn did, opened, with a closer look at one step.
fn open(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let mut demo = after(24.0, &[1.0]);
    demo.toggle_last();
    demo.look_at(Some(3));
    show(demo, area, buf, theme);
}

/// Nine tenths full.
fn deep(area: Rect, buf: &mut Buffer, theme: &Theme) {
    show(after(62.0, &[1.0, 24.0, 44.0]), area, buf, theme);
}

/// Room was made, and the whale is up for air.
fn breath(area: Rect, buf: &mut Buffer, theme: &Theme) {
    show(after(69.8, &[1.0, 24.0, 44.0]), area, buf, theme);
}

pub(crate) fn entries() -> Vec<Entry> {
    [
        ("pier-home", 120, 36, home as fn(Rect, &mut Buffer, &Theme)),
        ("pier-dive", 120, 36, dive),
        ("pier-working", 120, 36, working),
        ("pier-open", 120, 36, open),
        ("pier-deep", 120, 36, deep),
        ("pier-breath", 120, 36, breath),
        ("pier-small", 80, 24, working),
    ]
    .into_iter()
    .map(|(name, width, height, draw)| Entry {
        name,
        width,
        height,
        draw,
    })
    .collect()
}
