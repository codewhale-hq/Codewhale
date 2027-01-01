use super::*;
use ratatui::layout::Rect;
use std::path::PathBuf;

fn app(draft: &str, width: u16) -> App {
    let mut app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options(PathBuf::from(".")),
    );
    app.view_stack = crate::tui::views::ViewStack::new();
    app.composer_arrows_scroll = false;
    app.input = draft.to_string();
    app.cursor_position = draft.chars().count();
    app.viewport.last_composer_content = Some(Rect::new(0, 0, width, 6));
    app
}

fn press(app: &mut App, code: KeyCode) {
    assert!(handle_composer_history_arrow(
        app,
        KeyEvent::new(code, KeyModifiers::NONE),
        false,
        false
    ));
}

#[test]
fn a_short_row_does_not_forget_the_column() {
    let mut app = app("long first line\nab\nlong third line", 40);
    app.cursor_position = 9;
    press(&mut app, KeyCode::Down);
    assert_eq!(app.cursor_position, "long first line\nab".len());
    press(&mut app, KeyCode::Down);
    assert_eq!(app.cursor_position, "long first line\nab\nlong thir".len());
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.cursor_position, 9);

    press(&mut app, KeyCode::Down);
    app.move_cursor_left();
    press(&mut app, KeyCode::Down);
    assert_eq!(app.cursor_position, "long first line\nab\nl".len());
}

#[test]
fn a_word_wrapped_row_shorter_than_the_column_is_still_reached() {
    let draft = "one two threefourfive";
    let mut app = app(draft, 14);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.cursor_position, "one two".len());
    press(&mut app, KeyCode::Down);
    assert_eq!(app.cursor_position, draft.len());
}

#[test]
fn an_exact_width_word_leaves_the_caret_on_its_own_row() {
    let draft = "one two threefourfive";
    let mut app = app(draft, 13);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.cursor_position, "one two ".len());
    press(&mut app, KeyCode::Down);
    assert_eq!(app.cursor_position, draft.len());
}

#[test]
fn an_edit_or_horizontal_movement_replaces_the_remembered_column() {
    for edit in [false, true] {
        let mut app = app("long first line\nab\nlong third line", 40);
        app.cursor_position = 9;
        press(&mut app, KeyCode::Down);
        if edit {
            app.insert_char('x');
            app.delete_char();
        } else {
            app.move_cursor_left();
            app.move_cursor_right();
        }
        press(&mut app, KeyCode::Down);
        assert_eq!(app.cursor_position, "long first line\nab\nlo".len());
    }
}

#[test]
fn wide_graphemes_keep_their_cells_and_are_never_split() {
    let mut app = app("abcdef\n漢字👩‍👩‍👧x\nabcdef", 40);
    app.cursor_position = 5;
    press(&mut app, KeyCode::Down);
    assert_eq!(app.cursor_position, 7 + 2, "cell 5 is inside the family");
    press(&mut app, KeyCode::Down);
    assert_eq!(app.input.chars().count() - app.cursor_position, 1);
}

#[test]
fn a_resize_measures_the_column_again() {
    let mut app = app(&"a".repeat(30), 20);
    app.cursor_position = 18;
    press(&mut app, KeyCode::Down);
    assert_eq!(app.cursor_position, 30);
    app.viewport.last_composer_content = Some(Rect::new(0, 0, 12, 6));
    press(&mut app, KeyCode::Up);
    assert_eq!(app.cursor_position, 18);
}

#[test]
fn history_opens_only_past_the_edge_and_escape_returns_the_draft() {
    let mut app = app("alpha beta gamma", 12);
    app.input_history = vec!["older".into(), "newer".into()];
    press(&mut app, KeyCode::Up);
    assert_eq!(app.history_index, None);
    let kept = app.cursor_position;
    press(&mut app, KeyCode::Up);
    assert_eq!(app.input, "newer");
    assert_eq!(next_escape_action(&app, false), EscapeAction::LeaveHistory);
    app.leave_history();
    assert_eq!(app.input, "alpha beta gamma");
    assert_eq!(app.cursor_position, kept);
    assert_eq!(next_escape_action(&app, false), EscapeAction::ClearInput);
}

#[test]
fn line_keys_reach_the_draft_edge_on_the_second_press() {
    let mut app = app("one\ntwo\nthree", 40);
    app.cursor_position = 5;
    move_to_line_then_draft_edge(&mut app, false);
    assert_eq!(app.cursor_position, 4);
    move_to_line_then_draft_edge(&mut app, false);
    assert_eq!(app.cursor_position, 0);
    move_to_line_then_draft_edge(&mut app, true);
    assert_eq!(app.cursor_position, 3);
    move_to_line_then_draft_edge(&mut app, true);
    assert_eq!(app.cursor_position, 13);
}

#[test]
fn a_draft_hint_leaves_with_the_draft_and_undo_still_works() {
    let mut app = app("first message", 40);
    app.clear_input_with_receipt();
    let shown = |app: &App| {
        app.status_toasts
            .iter()
            .any(|notice| notice.text.contains("Ctrl+Z"))
    };
    app.tick_prediction();
    assert!(shown(&app));
    app.insert_paste_text("another");
    app.tick_prediction();
    assert!(!shown(&app));
    for _ in 0..7 {
        app.delete_char();
    }
    assert!(app.restore_last_cleared_input_if_empty());
    assert_eq!(app.input, "first message");
}
