use super::*;
use crate::tui::agent_view::model::AgentViewMarks;
use crate::tui::open_sessions::{OpenSessions, board_id};
use crate::tui::session_picker::open_rows::LiveCue;

fn id(index: usize) -> String {
    test_session(index, "").id
}

fn switcher(home: &Path, open: &[usize], current: Option<usize>) -> SessionPickerView {
    let sessions = (0..5)
        .map(|index| test_session(index, &format!("work {index}")))
        .collect();
    let mut view = picker_with(sessions, None);
    let mut store = OpenSessions::at(
        Some(home.join("open_sessions.json")),
        AgentViewMarks::default(),
    );
    for index in open {
        store.open(&id(*index));
    }
    view.open_rows.sessions = store;
    view.open_rows.pins_path = Some(home.join("pins.json"));
    view.with_current_session(current.map(id).as_deref())
}

fn press(view: &mut SessionPickerView, code: KeyCode) -> ViewAction {
    view.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn shift(view: &mut SessionPickerView, code: KeyCode) {
    view.handle_key(KeyEvent::new(code, KeyModifiers::SHIFT));
}

fn selected(view: &SessionPickerView) -> String {
    view.selected_session().expect("selected row").id.clone()
}

fn draw(view: &SessionPickerView, width: u16, height: u16) -> String {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    buffer_text(&buf, area)
}

fn mouse(view: &mut SessionPickerView, kind: MouseEventKind, index: usize) -> ViewAction {
    let row = view
        .last_row_hitboxes
        .borrow()
        .iter()
        .find_map(|(y, at)| (*at == index).then_some(*y))
        .expect("row on screen");
    view.handle_mouse(MouseEvent {
        kind,
        column: 4,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

#[test]
fn one_list_puts_open_sessions_first_and_f7_narrows_it() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[3, 1], None);

    let all = view.visible_session_ids();
    assert_eq!(all[..2], [id(3), id(1)]);
    assert_eq!(all.len(), 5);

    press(&mut view, KeyCode::F(7));
    assert_eq!(view.visible_session_ids(), [id(3), id(1)]);
    press(&mut view, KeyCode::F(7));
    assert_eq!(view.visible_session_ids(), all);
}

#[test]
fn the_switcher_starts_on_another_open_session_and_enter_opens_it() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[0, 2], Some(0));
    view.begin_switching();

    assert_eq!(view.visible_session_ids(), [id(0), id(2)]);
    assert_eq!(selected(&view), id(2));
    let action = press(&mut view, KeyCode::Enter);
    assert!(matches!(
        action,
        ViewAction::EmitAndClose(ViewEvent::SessionSelected { session_id, .. })
            if session_id == id(2)
    ));
    press(&mut view, KeyCode::Up);
    assert!(matches!(
        press(&mut view, KeyCode::Enter),
        ViewAction::Close
    ));
}

#[test]
fn the_switcher_lists_everything_when_nothing_else_is_open() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[], Some(0));
    view.begin_switching();

    assert_eq!(view.visible_session_ids().len(), 5);
    assert_ne!(selected(&view), id(0));
}

#[test]
fn open_sessions_from_other_workspaces_stay_reachable() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[0, 1], None);
    view.sessions[1].workspace = PathBuf::from("/tmp/elsewhere");
    view.workspace_scope = Some(view.sessions[0].workspace.clone());
    view.apply_sort_and_filter();
    assert!(!view.visible_session_ids().contains(&id(1)));

    press(&mut view, KeyCode::F(7));
    assert!(view.visible_session_ids().contains(&id(1)));
}

#[test]
fn expanding_the_switcher_keeps_open_sessions_in_other_folders_and_adds_closed_ones() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[0, 1], Some(0));
    view.workspace_scope = Some(view.sessions[0].workspace.clone());
    view.sessions[1].workspace = PathBuf::from("/tmp/elsewhere");
    view.sessions[2].workspace = view.sessions[1].workspace.clone();
    view.begin_switching();
    assert_eq!(selected(&view), id(1));
    assert!(!view.visible_session_ids().contains(&id(2)));

    press(&mut view, KeyCode::F(7));
    assert_eq!(selected(&view), id(1));
    assert!(view.visible_session_ids().contains(&id(2)));
    press(&mut view, KeyCode::Char('a'));
    assert!(!view.visible_session_ids().contains(&id(1)));
}

#[test]
fn pin_and_reorder_keep_the_selected_session() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[0, 1, 2], None);
    assert!(view.select_session_id(&id(2)));

    shift(&mut view, KeyCode::Up);
    assert_eq!(view.visible_session_ids()[..3], [id(0), id(2), id(1)]);
    assert_eq!(selected(&view), id(2));

    assert!(view.select_session_id(&id(1)));
    press(&mut view, KeyCode::Char('p'));
    assert_eq!(view.visible_session_ids()[..3], [id(1), id(0), id(2)]);
    assert_eq!(selected(&view), id(1));

    press(&mut view, KeyCode::Char(']'));
    assert_eq!(
        view.visible_session_ids()[..3],
        [id(1), id(0), id(2)],
        "a pinned session stays above the others"
    );
    let pins = std::fs::read_to_string(home.path().join("pins.json")).expect("pins");
    assert!(pins.contains(&board_id(&id(1))));
}

#[test]
fn closing_emits_nothing_keeps_the_row_and_u_reopens_it_in_place() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[0, 1, 2], Some(1));
    view.open_rows.live = Some(LiveCue::Working);
    assert!(view.select_session_id(&id(1)));

    let action = press(&mut view, KeyCode::Char('o'));
    assert!(
        matches!(action, ViewAction::Redraw),
        "closing must not stop or delete anything"
    );
    assert!(!view.open_rows.sessions.is_open(&id(1)));
    assert_eq!(view.visible_session_ids().len(), 5);
    assert_eq!(selected(&view), id(1));
    assert!(draw(&view, 120, 30).contains("Working"));

    press(&mut view, KeyCode::Char('u'));
    assert_eq!(view.visible_session_ids()[..3], [id(0), id(1), id(2)]);
    assert_eq!(selected(&view), id(1));
}

#[test]
fn closing_the_last_open_row_returns_to_the_whole_list() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[3], None);
    press(&mut view, KeyCode::F(7));
    assert_eq!(view.visible_session_ids(), [id(3)]);

    press(&mut view, KeyCode::Char('o'));
    assert_eq!(view.visible_session_ids().len(), 5);
}

#[test]
fn rows_say_waiting_unread_and_open_in_words_at_compact_sizes() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[], None);
    let mut marks = AgentViewMarks::default();
    marks.mark_id_seen(
        &board_id(&id(1)),
        view.sessions[1].updated_at.timestamp() - 1,
    );
    view.open_rows.sessions = OpenSessions::at(Some(home.path().join("open.json")), marks);
    for index in [0, 1, 2] {
        view.open_rows.sessions.open(&id(index));
    }
    view.open_rows.live = Some(LiveCue::Waiting);
    let mut view = view.with_current_session(Some(&id(0)));

    for (width, height) in [(40, 12), (60, 16), (100, 32)] {
        let text = draw(&view, width, height);
        for word in ["Needs you", "Unread", "Open"] {
            assert!(text.contains(word), "{width}x{height} {word}: {text}");
        }
    }
    view.locale = Locale::De;
    assert!(draw(&view, 100, 32).contains("Ungelesen"));
}

#[test]
fn mouse_opens_closes_pins_and_drags_open_rows() {
    let home = tempfile::tempdir().expect("home");
    let mut view = switcher(home.path(), &[0, 1, 2], None);
    draw(&view, 100, 30);

    mouse(&mut view, MouseEventKind::Down(MouseButton::Left), 2);
    assert_eq!(selected(&view), id(2));
    let drag = mouse(&mut view, MouseEventKind::Drag(MouseButton::Left), 0);
    assert!(matches!(drag, ViewAction::Redraw));
    draw(&view, 100, 30);
    let release = mouse(&mut view, MouseEventKind::Up(MouseButton::Left), 0);
    assert!(matches!(release, ViewAction::None | ViewAction::Redraw));
    assert_eq!(view.visible_session_ids()[..3], [id(2), id(0), id(1)]);

    let close = mouse(&mut view, MouseEventKind::Down(MouseButton::Middle), 1);
    assert!(matches!(close, ViewAction::Redraw));
    assert!(!view.open_rows.sessions.is_open(&id(0)));
    draw(&view, 100, 30);
    let pin = mouse(&mut view, MouseEventKind::Down(MouseButton::Right), 1);
    assert!(matches!(pin, ViewAction::Redraw));
    assert_eq!(view.visible_session_ids()[0], id(1));

    draw(&view, 100, 30);
    mouse(&mut view, MouseEventKind::Down(MouseButton::Left), 0);
    let action = mouse(&mut view, MouseEventKind::Up(MouseButton::Left), 0);
    assert!(matches!(
        action,
        ViewAction::EmitAndClose(ViewEvent::SessionSelected { session_id, .. })
            if session_id == id(1)
    ));
}
