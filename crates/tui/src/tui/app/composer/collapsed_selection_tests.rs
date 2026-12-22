use super::*;
use crate::tui::test_support::test_tui_options;
use codewhale_runtime::config::Config;

fn app_with_collapsed_selection(text: &str) -> App {
    let mut app = App::new(test_tui_options("."), &Config::default());
    app.input = text.to_string();
    app.cursor_position = char_count(text);
    app.selection_anchor = Some(app.cursor_position);
    app
}

#[test]
fn typing_after_a_collapsed_selection_keeps_every_character() {
    let mut app = app_with_collapsed_selection("draft");
    app.insert_char('a');
    app.insert_char('b');
    assert_eq!(app.input, "draftab");
    assert!(app.selection_range().is_none());
}

#[test]
fn pasting_after_a_collapsed_selection_keeps_the_pasted_text() {
    let mut app = app_with_collapsed_selection("draft");
    app.insert_str(" pasted");
    app.insert_char('!');
    assert_eq!(app.input, "draft pasted!");
    assert!(app.selection_range().is_none());
}

#[test]
fn yanking_after_a_collapsed_selection_keeps_the_yanked_text() {
    let mut app = app_with_collapsed_selection("draft");
    app.kill_buffer = " yanked".to_string();
    assert!(app.yank());
    app.insert_char('!');
    assert_eq!(app.input, "draft yanked!");
    assert!(app.selection_range().is_none());
}

#[test]
fn extending_a_selection_that_cannot_move_selects_nothing() {
    let mut app = app_with_collapsed_selection("one\ntwo");
    app.clear_selection();
    app.extend_selection(App::move_cursor_line_end);
    assert!(app.selection_anchor.is_none());
    app.vim_move_up();
    app.insert_char('!');
    assert_eq!(app.input.replace('!', ""), "one\ntwo");
    app.extend_selection(App::move_cursor_left);
    assert!(app.selection_range().is_some());
    app.extend_selection(App::move_cursor_right);
    assert!(app.selection_range().is_none());
}
