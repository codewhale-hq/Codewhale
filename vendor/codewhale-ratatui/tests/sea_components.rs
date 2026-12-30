//! Unit and behavior tests for the sea components: Table, Crumbs, Shelf,
//! Logo, LogoRow, Glass, Tide, MessageBox and WhaleMark/Wordmark/Lockup/WorkShape.

use std::borrow::Cow;

use codewhale_ratatui::{
    Bar, BarTab, Coat, Crumbs, Glass, KeyHint, KeyHints, Lockup, Logo, LogoArt, LogoRow, LogoShow,
    MessageBox, Paint, Picture, PictureShelf, Plane, Role, Shelf, ShelfCard, ShelfGroup,
    ShelfOutcome, ShelfState, Table, TableCell, TableColumn, TableItem, TableOrder, TableOutcome,
    TableRow, TableState, TableTarget, Tide, TideLine, WhaleMark, Wordmark, WorkKind, WorkShape,
    logo_letters, testing::Profile, whale_rgba,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Modifier,
};

fn dark() -> codewhale_ratatui::Theme {
    Profile::DarkTrue.theme().sea()
}

fn ascii() -> codewhale_ratatui::Theme {
    Profile::Ascii.theme()
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn table_door_follows_sort_toggles_and_hints_respect_ascii() {
    let cols = [
        TableColumn::new("Provider", 14).sorts(TableOrder::Rising),
        TableColumn::new("Price", 8).right(),
    ];
    let rows = [
        TableRow::Item(TableItem::new(
            "step-5",
            vec![
                TableCell::new("OpenCode Go").leads("See OpenCode Go"),
                TableCell::new("$0.40"),
            ],
        )),
        TableRow::Item(TableItem::new(
            "deepseek-v4",
            vec![
                TableCell::new("DeepSeek").leads("See DeepSeek"),
                TableCell::new("$0.27"),
            ],
        )),
    ];
    let table = Table::new("Model", &cols, &rows);
    let area = Rect::new(0, 0, 60, 8);
    let mut state = TableState::default();

    // Moving down selects row 1, Right focuses the door column, Enter follows it.
    assert_eq!(
        state.handle_key(key(KeyCode::Down), &table, area),
        TableOutcome::Moved
    );
    assert_eq!(state.selected, 1);
    assert_eq!(
        state.handle_key(key(KeyCode::Right), &table, area),
        TableOutcome::Moved
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Enter), &table, area),
        TableOutcome::Followed { item: 1, column: 0 }
    );

    // Without door focused, Enter chooses the row.
    assert_eq!(
        state.handle_key(key(KeyCode::Left), &table, area),
        TableOutcome::Moved
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Enter), &table, area),
        TableOutcome::Chose(1)
    );

    // Clicking a sortable column header toggles sort.
    let head_target = (0..area.width)
        .find_map(|x| table.target_at(area, Position::new(x, 0), &state))
        .expect("sortable header target");
    assert_eq!(
        state.click(head_target, &table),
        TableOutcome::Sorted(Some((0, TableOrder::Rising)))
    );
    assert!(state.sorted.is_some());

    // Table::hints uses ASCII arrow under Profile::Ascii.
    let ascii_theme = ascii();
    let hints = KeyHints::new(table.hints(&state, 60, "Use", &ascii_theme));
    let mut hbuf = Buffer::empty(Rect::new(0, 0, 60, 1));
    hints.paint(Rect::new(0, 0, 60, 1), &mut hbuf, &ascii_theme);
    let rendered: String = hbuf.content().iter().map(|c| c.symbol()).collect();
    assert!(
        rendered.is_ascii(),
        "hints must be pure ASCII: {rendered:?}"
    );
}

#[test]
fn crumbs_hit_targets_and_ascii_separator() {
    let theme = dark();
    let steps = ["Models", "DeepSeek", "deepseek-v4"].map(Cow::Borrowed);
    let crumbs = Crumbs::new(&steps).hovered(Some(1));
    let area = Rect::new(0, 0, 48, 1);
    assert_eq!(crumbs.step_at(area, Position::new(1, 0), &theme), Some(0));
    assert_eq!(crumbs.step_at(area, Position::new(10, 0), &theme), Some(1));

    let ascii_theme = ascii();
    let mut buf = Buffer::empty(area);
    crumbs.paint(area, &mut buf, &ascii_theme);
    let text: String = buf.content().iter().map(|c| c.symbol()).collect();
    assert!(text.is_ascii(), "ASCII crumbs: {text:?}");
    assert!(text.contains('>'));
}

#[test]
fn shelf_navigation_and_card_hit_testing() {
    let theme = dark();
    let groups = [ShelfGroup {
        label: Cow::Borrowed("Providers"),
        cards: vec![
            ShelfCard {
                logo: Logo::new("openrouter", "OpenRouter"),
                name: Cow::Borrowed("OpenRouter"),
                note: Cow::Borrowed("200 models"),
                action: Cow::Borrowed("API key"),
            },
            ShelfCard {
                logo: Logo::new("huggingface", "Hugging Face"),
                name: Cow::Borrowed("Hugging Face"),
                note: Cow::Borrowed("Hub"),
                action: Cow::Borrowed("Token"),
            },
            ShelfCard {
                logo: Logo::new("opencode-go", "OpenCode Go"),
                name: Cow::Borrowed("OpenCode Go"),
                note: Cow::Borrowed("Plan"),
                action: Cow::Borrowed("OAuth"),
            },
        ],
    }];
    let shelf = Shelf::new(&groups);
    let area = Rect::new(0, 0, 72, 14);
    let mut state = ShelfState::default();

    assert_eq!(
        state.handle_key(key(KeyCode::Right), &shelf, area),
        ShelfOutcome::Moved
    );
    assert_eq!(state.selected, 1);
    assert_eq!(
        state.handle_key(key(KeyCode::Enter), &shelf, area),
        ShelfOutcome::Chose(1)
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Esc), &shelf, area),
        ShelfOutcome::Cancelled
    );

    let mut buf = Buffer::empty(area);
    shelf.render(area, &mut buf, &mut state, &theme);
    assert!(shelf.card_at(area, Position::new(4, 3), &state).is_some());
}

#[test]
fn logo_letters_and_logo_row_overflow() {
    assert_eq!(logo_letters("OpenCode Go"), "OC");
    assert_eq!(logo_letters("Hugging Face"), "HF");
    assert_eq!(logo_letters("Anthropic"), "AN");
    assert_eq!(logo_letters("DeepSeek"), "DS");

    let theme = dark();
    let mut rgba = vec![0_u8; 8 * 8 * 4];
    for y in 1..7 {
        for x in 1..7 {
            if (x == 1 || x == 6 || y == 1 || y == 6) || (x == y) {
                let at = (y * 8 + x) * 4;
                rgba[at..at + 4].copy_from_slice(&[0x86, 0xbf, 0xff, 0xff]);
            }
        }
    }
    let art = LogoArt::new(8, 8, rgba).expect("8x8 art");
    let mut buf = Buffer::empty(Rect::new(0, 0, 6, 3));
    Logo::new("openrouter", "OpenRouter")
        .art(&art)
        .show(LogoShow::Dots)
        .paint(Rect::new(0, 0, 6, 3), &mut buf, &theme);
    assert!(
        buf.content().iter().any(|c| c
            .symbol()
            .chars()
            .any(|ch| ('\u{2801}'..='\u{28ff}').contains(&ch))),
        "6x3 LogoShow::Dots renders braille"
    );

    let logos = [
        Logo::new("a", "OpenRouter"),
        Logo::new("b", "Hugging Face"),
        Logo::new("c", "DeepSeek"),
        Logo::new("d", "Anthropic"),
    ];
    let row = LogoRow::new(&logos);
    let mut rbuf = Buffer::empty(Rect::new(0, 0, 10, 1));
    row.paint(Rect::new(0, 0, 10, 1), &mut rbuf, &theme);
    let rendered: String = rbuf.content().iter().map(|c| c.symbol()).collect();
    assert!(
        rendered.contains("+2"),
        "overflow count shown: {rendered:?}"
    );
}

#[test]
fn glass_bounds_clips_shadow_and_tide_renders_progress() {
    let theme = dark();
    let outer = Rect::new(0, 0, 24, 10);
    let pane = Rect::new(4, 2, 12, 5);
    let mut clipped = Buffer::empty(outer);
    Glass::opened().paint(pane, &mut clipped, &theme);
    assert_eq!(
        clipped[(pane.right(), pane.y + 1)].bg,
        Buffer::empty(outer)[(pane.right(), pane.y + 1)].bg
    );

    let mut with_bounds = Buffer::empty(outer);
    with_bounds.set_style(outer, theme.bg(Role::Background));
    let before = with_bounds.clone();
    Glass::opened()
        .bounds(outer)
        .paint(pane, &mut with_bounds, &theme);
    assert_ne!(
        with_bounds[(pane.right(), pane.y + 1)].bg,
        before[(pane.right(), pane.y + 1)].bg,
        "explicit bounds allows shadow outside pane"
    );

    let mut tbuf = Buffer::empty(Rect::new(0, 0, 40, 1));
    Tide::new(0.5)
        .line(TideLine::Under)
        .paint(Rect::new(0, 0, 40, 1), &mut tbuf, &theme);
    assert!(tbuf.content().iter().any(|c| c.symbol() != " "));
}

#[test]
fn whale_marks_and_work_shapes_draw_in_little_room_and_in_ascii() {
    let theme = dark();
    let ascii_theme = ascii();
    let coat = Coat::new(&theme);

    let mut lbuf = Buffer::empty(Rect::new(0, 0, 60, 9));
    Lockup::new(&coat).paint(Rect::new(0, 0, 60, 9), &mut lbuf, &theme);
    assert!(lbuf.content().iter().any(|c| c.symbol() != " "));

    let mut wbuf = Buffer::empty(Rect::new(0, 0, 60, 6));
    Wordmark::new().paint(Rect::new(0, 0, 60, 6), &mut wbuf, &ascii_theme);
    assert!(wbuf.content().iter().all(|c| c.symbol().is_ascii()));

    if let Some(mark) = WhaleMark::for_area(&coat, 12, 6) {
        let mut mbuf = Buffer::empty(Rect::new(0, 0, 12, 6));
        mark.paint(Rect::new(0, 0, 12, 6), &mut mbuf, &theme);
        assert!(mbuf.content().iter().any(|c| c.symbol() != " "));
    }

    for kind in WorkKind::ALL {
        let mut sbuf = Buffer::empty(Rect::new(0, 0, 12, 5));
        WorkShape::new(&coat, kind).paint(Rect::new(0, 0, 12, 5), &mut sbuf, &theme);
        assert!(sbuf.content().iter().any(|c| c.symbol() != " "));
    }
}

#[test]
fn message_box_has_a_cursor_only_where_typing_goes_and_keeps_the_end_in_view() {
    let theme = dark();
    let keys = KeyHints::new(vec![KeyHint::new("Enter", "send")]);
    let area = Rect::new(0, 0, 60, 5);
    let draw = |typing: &MessageBox<'_>, area: Rect, theme: &codewhale_ratatui::Theme| {
        let mut buf = Buffer::empty(area);
        typing.paint(area, &mut buf, theme);
        buf
    };
    let said = |buf: &Buffer| {
        buf.content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>()
    };
    let cursors = |buf: &Buffer| {
        buf.content()
            .iter()
            .filter(|c| c.modifier.contains(Modifier::REVERSED))
            .count()
    };
    let empty = MessageBox::new("")
        .hint("Describe a task")
        .mode("Asks before changes")
        .keys(&keys);
    assert_eq!(empty.height(60, &theme), 4);
    let resting = draw(&empty, area, &theme);
    assert_eq!(cursors(&resting), 0);
    let typing = draw(&empty.clone().focused(true), area, &theme);
    assert_eq!(cursors(&typing), 1);
    for words in ["Describe a task", "Asks before changes", "Enter send"] {
        assert!(said(&typing).contains(words), "{words}");
    }

    // It is a ledge: one lit edge, and one plane under it.
    let plate = theme.plane_color(Plane::Yours).unwrap();
    for x in 0..60 {
        assert_eq!(resting[(x, 0)].symbol(), "▄");
        assert_eq!(resting[(x, 0)].fg, plate);
        assert!((1..5).all(|y| resting[(x, y)].bg == plate));
    }
    // Given more rows, the air goes between the words and the keys.
    let roomy = draw(&empty, Rect::new(0, 0, 60, 8), &theme);
    let line = |buf: &Buffer, y: u16| (0..60).map(|x| buf[(x, y)].symbol()).collect::<String>();
    assert!(line(&roomy, 1).contains("Describe a task"));
    assert!(line(&roomy, 6).contains("Asks before changes"));

    let long = (1..=30).map(|n| format!("line {n}")).collect::<Vec<_>>();
    let long = MessageBox::new(long.join("\n")).focused(true);
    let tall = long.height(60, &theme);
    assert_eq!(tall, MessageBox::MOST + 1, "it stops growing");
    let buf = draw(&long, Rect::new(0, 0, 60, tall), &theme);
    assert!(said(&buf).contains("line 30"), "what you are typing shows");
    assert!(!said(&buf).contains("line 1 "));

    let buf = draw(&empty.focused(true), area, &ascii());
    assert!(buf.content().iter().all(|c| c.symbol().is_ascii()));
    for height in 0..5 {
        for width in 0..12 {
            draw(&long, Rect::new(0, 0, width, height), &theme);
        }
    }
}

#[test]
fn table_gathered_by_maker_says_each_maker_once_and_still_leads_there() {
    let theme = dark();
    let columns = [
        TableColumn::new("Made by", 14),
        TableColumn::new("Context", 8).right(),
    ];
    let item = |name: &'static str, maker: &'static str| {
        TableRow::Item(TableItem::new(
            name,
            vec![
                TableCell::new(maker)
                    .logo(Logo::new(maker, maker))
                    .leads(format!("see {maker}")),
                TableCell::new("1M"),
            ],
        ))
    };
    let rows = [
        item("glm-5", "Zai"),
        item("flash", "DeepSeek"),
        item("pro", "DeepSeek"),
        item("max", "DeepSeek"),
    ];
    let table = Table::new("Model", &columns, &rows).by(0);
    let area = Rect::new(0, 0, 60, 5);
    let mut state = TableState::new(0);
    let mut buf = Buffer::empty(area);
    table.render(area, &mut buf, &mut state, &theme);
    let line = |buf: &Buffer, y: u16| (0..60).map(|x| buf[(x, y)].symbol()).collect::<String>();
    assert!(line(&buf, 0).find("Made by") < line(&buf, 0).find("Model"));
    assert!(line(&buf, 2).contains("DeepSeek"));
    assert!(!line(&buf, 3).contains("DeepSeek"));
    assert!(!line(&buf, 4).contains("DeepSeek"));

    // The row you are on always says whose it is, and is a way there.
    state.selected = 2;
    table.render(area, &mut buf, &mut state, &theme);
    assert!(line(&buf, 3).contains("DeepSeek"));
    let doors: Vec<_> = table
        .hitboxes(area, &state)
        .into_iter()
        .filter_map(|hit| match hit.target {
            TableTarget::Door { item, .. } => Some(item),
            _ => None,
        })
        .collect();
    assert_eq!(
        doors,
        [0, 1, 2],
        "a name that is not shown cannot be clicked"
    );
    let right = KeyEvent::from(KeyCode::Right);
    assert_eq!(state.handle_key(right, &table, area), TableOutcome::Moved);
    assert_eq!(
        state.handle_key(KeyEvent::from(KeyCode::Enter), &table, area),
        TableOutcome::Followed { item: 2, column: 0 }
    );
}

#[test]
fn the_logo_is_a_picture_where_pictures_show_and_a_word_where_they_do_not() {
    let coat = Coat::new(&dark());
    let (width, height, rgba) = whale_rgba(&coat).expect("hues");
    assert_eq!(rgba.len(), usize::from(width) * usize::from(height) * 4);
    let inks: std::collections::BTreeSet<_> = rgba
        .chunks(4)
        .filter(|p| p[3] > 0)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    assert!(inks.len() > 12, "it is never one color: {}", inks.len());
    let mut shelf = PictureShelf::default();
    let id = shelf.whale(&coat, 2, 1);
    assert!(id.is_some());
    assert_eq!(shelf.whale(&coat, 2, 1), id, "sent once");

    let tabs = [BarTab::new("one", "Session")];
    let name = |bar: &Bar<'_>, width: u16| {
        let frame = Rect::new(0, 0, width, 30);
        let mut buf = Buffer::empty(frame);
        bar.paint(frame, &mut buf, &dark());
        (0..width).map(|x| buf[(x, 0)].symbol()).collect::<String>()
    };
    let bar = Bar::new(&tabs, &[]);
    assert!(name(&bar, 120).contains("codewhale"));
    assert!(
        !name(&bar, 80).contains("codewhale"),
        "room goes to the tabs"
    );
    let bar = bar
        .show(LogoShow::Pictures)
        .whale(Picture::Kitty(id.unwrap()));
    assert!(name(&bar, 80).contains('\u{10eeee}'));
    assert!(!name(&bar, 120).contains("codewhale"));
}
