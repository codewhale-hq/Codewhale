//! The pier, live: send something, and go down with the whale.
//!
//!   cargo run --release --example pier
//!   cargo run --release --example pier -- --kitty     # this terminal draws kitty pictures
//!   cargo run --release --example pier -- --tour      # it plays by itself
//!   cargo run --release --example pier -- --svg OUT 120x36 0.5,3,9,24     # the tour, as pictures
//!
//! Everything it says and does is made up. Type anything, or press Enter for
//! something to say.
//!
//! Mouse: click a line of work to open it, a step for a closer look, and scroll.
//! Keys: Enter send · arrows, PageUp, PageDown, Home and End scroll · Ctrl+O
//! what it did · Esc close · Ctrl+R make room · Ctrl+F fill the context · Ctrl+B
//! move the bar, then arrows and Enter · Ctrl+T theme · Ctrl+S hold still ·
//! Ctrl+N start again · Ctrl+Q quit.

use std::{
    io::{self, Write as _},
    path::Path,
    time::{Duration, Instant},
};

use codewhale_ratatui::{
    LogoShow, Look, PictureShelf, Theme, TuiPalette,
    color::ColorDepth,
    gallery::pier::PierDemo,
    testing::{self, Profile},
};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyModifiers, MouseButton,
        MouseEventKind,
    },
    execute,
    terminal::{
        BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen,
        disable_raw_mode, enable_raw_mode,
    },
};
use ratatui::{
    Terminal, backend::CrosstermBackend, buffer::Buffer, layout::Position, layout::Rect,
};

/// Something that happens in the tour, and when.
type Cue = (f32, fn(&mut PierDemo));

const TOUR: [Cue; 13] = [
    (4.6, |demo| demo.send()),
    (25.0, |demo| demo.toggle_last()),
    (27.4, |demo| demo.look_at(Some(3))),
    (31.0, |demo| demo.look_at(None)),
    (32.0, |demo| demo.toggle_last()),
    (33.0, |demo| demo.send()),
    (51.5, |demo| demo.send()),
    (87.0, |demo| demo.scroll(7)),
    (88.5, |demo| demo.scroll(9)),
    (92.0, |demo| demo.scroll(-9)),
    (93.0, |demo| demo.scroll(-9)),
    (94.0, |demo| demo.send()),
    (104.0, |demo| demo.restart()),
];
const TYPED: (f32, &str) = (1.4, "The parser test is flaky. Find out why and fix it.");

/// Plays the tour: types, and does each thing once when its time comes.
#[derive(Default)]
struct Tour {
    done: usize,
}

impl Tour {
    fn play(&mut self, demo: &mut PierDemo, at: f32) {
        if self.done == 0 {
            let typed = ((at - TYPED.0) * 24.0).max(0.0) as usize;
            demo.draft = TYPED.1.chars().take(typed).collect();
        }
        while let Some((_, act)) = TOUR.get(self.done).filter(|(when, _)| at >= *when) {
            act(demo);
            self.done += 1;
        }
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|arg| arg == name);
    if has("--help") || has("-h") {
        println!(
            "usage: pier [--kitty] [--tour] [--still] [--light]\n       pier --svg DIR 120x36 0.5,3,9,24 [--light]"
        );
        return Ok(());
    }
    if let Some(i) = args.iter().position(|arg| arg == "--svg") {
        return pictures(&args[i + 1..], has("--light"));
    }
    let mut demo = PierDemo::new();
    demo.still = has("--still");
    let kitty = has("--kitty") && ColorDepth::detect() != ColorDepth::Monochrome;
    if kitty {
        demo.show = LogoShow::Pictures;
    }
    enable_raw_mode()?;
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen, EnableMouseCapture)?;
    let mut shelf = PictureShelf::default();
    let result = run(demo, &mut shelf, kitty, has("--tour"), has("--light"));
    let _ = out.write_all(shelf.clear().as_bytes());
    let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen);
    let _ = disable_raw_mode();
    result
}

fn bad(what: &str) -> io::Error {
    io::Error::other(format!("{what}; use --help"))
}

/// The tour at some moments, played frame by frame as a terminal would.
fn pictures(args: &[String], light: bool) -> io::Result<()> {
    let [dir, size, moments, ..] = args else {
        return Err(bad("--svg needs a folder, a size and some moments"));
    };
    let (width, height) = size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .ok_or_else(|| bad("a size looks like 120x36"))?;
    let mut moments: Vec<f32> = moments.split(',').filter_map(|m| m.parse().ok()).collect();
    moments.sort_by(f32::total_cmp);
    std::fs::create_dir_all(dir)?;
    let profile = if light {
        Profile::LightTrue
    } else {
        Profile::DarkTrue
    };
    let look = Look::new(profile.theme().sea());
    let area = Rect::new(0, 0, width, height);
    let (mut demo, mut tour) = (PierDemo::new(), Tour::default());
    let mut buf = Buffer::empty(area);
    let mut frame = 0_u32;
    for moment in moments {
        loop {
            let at = frame as f32 / 30.0;
            tour.play(&mut demo, at);
            demo.tick(Duration::from_secs_f32(at));
            buf.reset();
            demo.paint(area, &mut buf, &look);
            frame += 1;
            if at >= moment {
                break;
            }
        }
        let name = format!("{moment:07.2}.svg");
        std::fs::write(Path::new(dir).join(name), testing::svg(&buf, &look.theme))?;
    }
    Ok(())
}

/// The kit's own theme, then the app's others.
fn themes(base: Theme) -> Vec<Theme> {
    let mut all = vec![base.sea()];
    all.extend(
        TuiPalette::ALL
            .into_iter()
            .map(|palette| base.tui_palette(palette)),
    );
    all
}

fn run(
    mut demo: PierDemo,
    shelf: &mut PictureShelf,
    kitty: bool,
    plays: bool,
    light: bool,
) -> io::Result<()> {
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let detected = Theme::detect();
    // A demonstration of the look has to show it even where nothing answered.
    let base = match (light, detected.caps().paints_tokens()) {
        _ if detected.depth() == ColorDepth::Monochrome || detected.ascii() => detected,
        (true, _) => Profile::LightTrue.theme(),
        (false, true) => detected,
        (false, false) => Profile::DarkTrue.theme(),
    };
    let themes = themes(base);
    let mut theme = 0;
    let mut look = Look::new(themes[theme]);
    let started = Instant::now();
    let mut tour = Tour::default();
    loop {
        let now = started.elapsed();
        if plays {
            tour.play(&mut demo, now.as_secs_f32());
        }
        demo.tick(now);
        if kitty {
            demo.whale = shelf.whale(&look.coat, 2, 1);
            if let Some(pictures) = shelf.take() {
                terminal.backend_mut().write_all(pictures.as_bytes())?;
            }
        }
        // A whole frame at once, so the water never tears.
        execute!(terminal.backend_mut(), BeginSynchronizedUpdate)?;
        terminal.draw(|frame| {
            let area = frame.area();
            demo.paint(area, frame.buffer_mut(), &look);
        })?;
        execute!(terminal.backend_mut(), EndSynchronizedUpdate)?;
        let spent = started.elapsed().saturating_sub(now);
        let next = if demo.working() || plays {
            Duration::from_millis(33)
        } else {
            demo.pier.next_frame().unwrap_or(Duration::from_secs(1))
        };
        if !event::poll(next.saturating_sub(spent))? {
            continue;
        }
        // Take everything that is waiting, so a fast scroll is one redraw.
        loop {
            match event::read()? {
                Event::Key(key)
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && key.code == KeyCode::Char('t') =>
                {
                    theme = (theme + 1) % themes.len();
                    look = Look::new(themes[theme]);
                }
                Event::Key(key)
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && key.code == KeyCode::Char('b') =>
                {
                    demo.bar.pick_up();
                }
                Event::Key(key) => {
                    if !demo.key(key) {
                        return Ok(());
                    }
                }
                Event::Mouse(mouse) => {
                    let at = Position::new(mouse.column, mouse.row);
                    match mouse.kind {
                        MouseEventKind::ScrollUp => demo.scroll(2),
                        MouseEventKind::ScrollDown => demo.scroll(-2),
                        MouseEventKind::Down(MouseButton::Left) => demo.click(at),
                        MouseEventKind::Moved => demo.hover(at),
                        _ => {}
                    }
                }
                Event::Paste(words) => demo.draft.push_str(&words),
                _ => {}
            }
            if !event::poll(Duration::ZERO)? {
                break;
            }
        }
    }
}
