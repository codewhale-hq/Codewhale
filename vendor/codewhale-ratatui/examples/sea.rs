//! The sea, live: drag the bar to any edge, click a name in a table, and see
//! provider logos the way this terminal can show them.
//!
//!   cargo run --example sea
//!   cargo run --example sea -- --logos DIR      # DIR/<provider id>.png, yours to supply
//!   cargo run --example sea -- --kitty          # this terminal draws kitty pictures
//!   cargo run --example sea -- --screen models --place left --panel 1 --draft "words"
//!   cargo run --example sea -- --print models 120x32 [top|left|right|bottom] [dark|light]
//!
//! The kit carries nobody's logo. With `--logos` the ones you have are drawn
//! in dots, and with `--kitty` as real pictures (Ghostty and kitty; not inside
//! tmux). Without them everyone gets letters.
//!
//! Mouse: drag the bar to another edge, or pull its near edge to size it. Click
//! tabs, facts, names and column heads.
//! Keys: 1-7 screens · b size of the bar · m move it, then arrows and Enter ·
//! arrows and Enter in tables · l logos · t theme · c how full the context is
//! · space hold still · q quit.

use std::{
    io::{self, Write as _},
    path::Path,
    time::{Duration, Instant},
};

use codewhale_ratatui::{
    BarOutcome, BarSize, BarState, BarTarget, DockIconKind, LogoArt, LogoShow, Look, PictureShelf,
    ShelfOutcome, TableOutcome, TableState, Theme, TuiPalette, WorkbarPlacement,
    color::ColorDepth,
    gallery::sea::{SeaDemo, SeaScene, connect_area},
    testing::{self, Profile},
};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Position, Rect},
};

/// Sizes the demonstration draws logos at.
const SIZES: [(u16, u16); 3] = [(2, 1), (6, 3), (8, 4)];

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| {
        args.iter()
            .position(|arg| arg == name)
            .and_then(|i| args.get(i + 1))
    };
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        println!(
            "usage: sea [--logos DIR] [--kitty] [--screen SCREEN] [--place PLACE] [--panel 1-9] [--draft WORDS]\n       sea --print SCREEN WxH [PLACE] [dark|light]"
        );
        return Ok(());
    }
    if let Some(i) = args.iter().position(|arg| arg == "--print") {
        return print(&args[i + 1..]);
    }
    let mut demo = SeaDemo::new(SeaScene::Conversation);
    if let Some(name) = value("--screen") {
        demo.scene = scene_named(name)?;
    }
    if let Some(place) = value("--place") {
        demo.bar = BarState::new(place_named(place)?, BarSize::Line);
    }
    if let Some(panel) = value("--panel").and_then(|n| n.parse::<usize>().ok()) {
        demo.toggle_panel(panel.saturating_sub(1));
    }
    if let Some(words) = value("--draft") {
        demo.draft.clone_from(words);
    }
    let mut shelf = PictureShelf::default();
    let kitty =
        args.iter().any(|arg| arg == "--kitty") && ColorDepth::detect() != ColorDepth::Monochrome;
    if let Some(dir) = value("--logos") {
        load_logos(Path::new(dir), &mut demo, kitty.then_some(&mut shelf))?;
        demo.show = if kitty {
            LogoShow::Pictures
        } else {
            LogoShow::Dots
        };
    } else if kitty {
        demo.show = LogoShow::Pictures;
    }
    enable_raw_mode()?;
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen, EnableMouseCapture)?;
    if let Some(pictures) = shelf.take() {
        out.write_all(pictures.as_bytes())?;
        out.flush()?;
    }
    let result = run(demo, &mut shelf, kitty);
    let _ = out.write_all(shelf.clear().as_bytes());
    let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen);
    let _ = disable_raw_mode();
    result
}

fn load_logos(
    dir: &Path,
    demo: &mut SeaDemo,
    mut shelf: Option<&mut PictureShelf>,
) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let id = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned);
        let (Some(id), Some("png")) = (id, path.extension().and_then(|e| e.to_str())) else {
            continue;
        };
        let png = std::fs::read(&path)?;
        let image = image::load_from_memory(&png)
            .map_err(io::Error::other)?
            .to_rgba8();
        let size = |n: u32| u16::try_from(n).unwrap_or(0);
        let (width, height) = (size(image.width()), size(image.height()));
        if let Some(shelf) = &mut shelf {
            for (cols, rows) in SIZES {
                let sent = shelf.id(&id, &png, cols, rows);
                demo.pictures.insert((id.clone(), cols, rows), sent);
            }
        }
        if let Some(art) = LogoArt::new(width, height, image.into_raw()) {
            demo.art.insert(id, art);
        }
    }
    Ok(())
}

fn bad(what: &str) -> io::Error {
    io::Error::other(format!("{what}; use --help"))
}

fn scene_named(name: &str) -> io::Result<SeaScene> {
    SeaScene::ALL
        .into_iter()
        .find(|scene| scene.name() == name)
        .ok_or_else(|| bad("unknown screen"))
}

fn place_named(name: &str) -> io::Result<WorkbarPlacement> {
    match name {
        "top" => Ok(WorkbarPlacement::Top),
        "left" => Ok(WorkbarPlacement::Left),
        "right" => Ok(WorkbarPlacement::Right),
        "bottom" => Ok(WorkbarPlacement::Bottom),
        _ => Err(bad("unknown place")),
    }
}

fn print(args: &[String]) -> io::Result<()> {
    let name = args.first().map_or("home", String::as_str);
    let scene = scene_named(name)?;
    let (width, height) = args
        .get(1)
        .map_or(Some((120, 32)), |size| {
            let (w, h) = size.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .ok_or_else(|| bad("a size looks like 120x32"))?;
    let place = place_named(args.get(2).map_or("top", String::as_str))?;
    let profile = if args.iter().any(|arg| arg == "light") {
        Profile::LightTrue
    } else {
        Profile::DarkTrue
    };
    let look = Look::new(profile.theme().sea());
    let mut demo = SeaDemo::new(scene);
    demo.bar = BarState::new(place, BarSize::Line);
    demo.elapsed = Duration::from_millis(3_200);
    let buf = testing::render(width, height, |area, buf| demo.paint(area, buf, &look));
    io::stdout().write_all(testing::ansi(&buf).as_bytes())
}

/// The kit's own two themes, then the app's others.
fn themes(base: Theme) -> Vec<Theme> {
    let mut all = vec![base.sea()];
    all.extend(
        TuiPalette::ALL
            .into_iter()
            .map(|palette| base.tui_palette(palette)),
    );
    all
}

fn sync_dock_pictures(demo: &mut SeaDemo, shelf: &mut PictureShelf, look: &Look) {
    let theme = &look.theme;
    if let Some(id) = shelf.whale(&look.coat, 2, 1) {
        demo.pictures.insert(("@whale".to_owned(), 2, 1), id);
    }
    let ctx_fill = f32::from(demo.percent) / 100.0;
    for (idx, kind) in DockIconKind::ALL.into_iter().enumerate() {
        let fill = (kind == DockIconKind::Context).then_some(ctx_fill);
        let quiet = matches!(
            kind,
            DockIconKind::Terminal | DockIconKind::Jobs | DockIconKind::Notes
        ) && demo.open_panel != Some(idx);
        if let Some(id) = shelf.dock_icon(kind, theme, Some(kind.default_hue()), quiet, fill, 2, 1)
        {
            demo.pictures
                .insert((format!("@dock:{}", kind.design_name()), 2, 1), id);
        }
    }
}

fn run(mut demo: SeaDemo, shelf: &mut PictureShelf, kitty: bool) -> io::Result<()> {
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let detected = Theme::detect();
    // A demonstration of the look has to show it even where nothing answered.
    let base = if detected.caps().paints_tokens()
        || detected.depth() == ColorDepth::Monochrome
        || detected.ascii()
    {
        detected
    } else {
        Profile::DarkTrue.theme()
    };
    let themes = themes(base);
    let mut theme = 0;
    let mut look = Look::new(themes[theme]);
    let started = Instant::now();
    loop {
        demo.elapsed = started.elapsed();
        if kitty && demo.show == LogoShow::Pictures {
            sync_dock_pictures(&mut demo, shelf, &look);
            if let Some(pictures) = shelf.take() {
                let backend = terminal.backend_mut();
                backend.write_all(pictures.as_bytes())?;
                backend.flush()?;
            }
        }
        let area: Rect = terminal
            .draw(|frame| {
                let area = frame.area();
                demo.paint(area, frame.buffer_mut(), &look);
            })?
            .area;
        let moving = !demo.still
            && matches!(
                demo.scene,
                SeaScene::Home | SeaScene::Conversation | SeaScene::Shapes
            );
        let wait = Duration::from_millis(if moving { 66 } else { 1_000 });
        if !event::poll(wait)? {
            continue;
        }
        // Drain what is waiting, so a fast drag is one redraw.
        loop {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if key.code == KeyCode::Char('q') {
                        return Ok(());
                    }
                    if key.code == KeyCode::Char('t') {
                        theme = (theme + 1) % themes.len();
                        look = Look::new(themes[theme]);
                    } else {
                        press_key(&mut demo, key, area);
                    }
                }
                Event::Mouse(mouse) => pointer(&mut demo, mouse, area, &look),
                _ => {}
            }
            if !event::poll(Duration::ZERO)? {
                break;
            }
        }
    }
}

fn open(demo: &mut SeaDemo, scene: SeaScene) {
    demo.scene = scene;
    demo.table = TableState::default();
}

fn press_key(demo: &mut SeaDemo, key: KeyEvent, area: Rect) {
    if demo.bar.handle_key(key) != BarOutcome::Ignored {
        return;
    }
    if key.modifiers.contains(KeyModifiers::ALT)
        && let KeyCode::Char(c @ '1'..='9') = key.code
    {
        demo.toggle_panel(usize::from(c as u8 - b'1'));
        return;
    }
    if key.code == KeyCode::Esc && demo.open_panel.is_some() {
        demo.open_panel = None;
        demo.bar.size = BarSize::Line;
        return;
    }
    if let KeyCode::Char(c @ '1'..='7') = key.code {
        open(demo, SeaScene::ALL[usize::from(c as u8 - b'1')]);
        return;
    }
    match key.code {
        KeyCode::Char('b') => {
            demo.bar.step();
        }
        KeyCode::Char('m') => {
            demo.bar.pick_up();
        }
        KeyCode::Char('c') => demo.percent = (demo.percent + 13) % 101,
        KeyCode::Char(' ') => demo.still = !demo.still,
        KeyCode::Char('l') => {
            demo.show = match demo.show {
                LogoShow::Letters => LogoShow::Dots,
                LogoShow::Dots => LogoShow::Pictures,
                LogoShow::Pictures => LogoShow::Letters,
            };
        }
        _ => in_screen(demo, key, area),
    }
}

fn in_screen(demo: &mut SeaDemo, key: KeyEvent, area: Rect) {
    let mut state = demo.table;
    let outcome = match demo.scene {
        SeaScene::Models => demo.with_models(|table| state.handle_key(key, table, area)),
        SeaScene::Provider => demo.with_provider(false, |table| state.handle_key(key, table, area)),
        SeaScene::Connect => {
            let mut shelf = demo.shelf;
            let outcome = demo.with_shelf(|s| shelf.handle_key(key, s, connect_area(area)));
            demo.shelf = shelf;
            if matches!(outcome, ShelfOutcome::Chose(_) | ShelfOutcome::Cancelled) {
                open(demo, SeaScene::Models);
            }
            return;
        }
        _ => return,
    };
    demo.table = state;
    demo.follow(outcome);
}

fn pointer(demo: &mut SeaDemo, mouse: MouseEvent, area: Rect, look: &Look) {
    let at = Position::new(mouse.column, mouse.row);
    let theme = &look.theme;
    let mut bar = demo.bar;
    let outcome = match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            demo.with_bar(look, |b| bar.press(b, area, at, theme))
        }
        MouseEventKind::Drag(MouseButton::Left) => bar.drag(area, at),
        MouseEventKind::Up(MouseButton::Left) => bar.release(),
        MouseEventKind::Moved => demo.with_bar(look, |b| bar.hover(b, area, at, theme)),
        _ => BarOutcome::Ignored,
    };
    demo.bar = bar;
    match outcome {
        BarOutcome::Pressed(BarTarget::Fact(i)) => {
            if demo.is_model_fact(i) {
                open(demo, SeaScene::Models);
            } else {
                demo.toggle_panel(i);
            }
        }
        BarOutcome::Pressed(BarTarget::NewTab) => open(demo, SeaScene::Home),
        BarOutcome::Pressed(BarTarget::Tab(_)) => open(demo, SeaScene::Conversation),
        BarOutcome::Ignored => in_table(demo, mouse, at, area, look),
        _ => {}
    }
}

/// The table's own cells, worked out the way the screen lays them out.
fn in_table(demo: &mut SeaDemo, mouse: MouseEvent, at: Position, area: Rect, look: &Look) {
    let layout = demo.with_bar(look, |bar| bar.layout(area));
    let mut state = demo.table;
    let (cells, models) = match demo.scene {
        SeaScene::Models => (demo.table_area(&layout), true),
        SeaScene::Provider => (demo.table_area(&layout), false),
        SeaScene::Connect => {
            let cells = connect_area(layout.content);
            let mut shelf = demo.shelf;
            let hit = demo.with_shelf(|s| s.card_at(cells, at, &shelf));
            shelf.hovered = hit;
            if let (MouseEventKind::Down(_), Some(card)) = (mouse.kind, hit) {
                shelf.selected = card;
            }
            demo.shelf = shelf;
            return;
        }
        _ => return,
    };
    let mut handle = |table: &codewhale_ratatui::Table<'_>| {
        let target = table.target_at(cells, at, &state);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                target.map_or(TableOutcome::Ignored, |target| state.click(target, table))
            }
            _ => state.hover(target),
        }
    };
    let outcome = if models {
        demo.with_models(&mut handle)
    } else {
        demo.with_provider(look.theme.ascii(), &mut handle)
    };
    demo.table = state;
    demo.follow(outcome);
}
