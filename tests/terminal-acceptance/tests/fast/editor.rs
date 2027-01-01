use crate::qa_harness::keys;
use crate::support::*;

const FAMILY: &str = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}";
const WAVE: &str = "\u{1f44b}\u{1f3fd}";

fn ready(size: (u16, u16)) -> App {
    Sandbox::trusted().open(size)
}

fn submit_draft(app: &mut App, marker: &str) -> String {
    std::thread::sleep(std::time::Duration::from_millis(200));
    app.press(keys::key::enter());
    app.await_turn(marker)
}

#[test]
fn f1_opens_help_and_escape_keeps_the_draft() {
    let mut app = ready((100, 28));
    app.paste("a draft worth keeping");
    app.press(keys::key::f1());
    app.expect_text("Type to filter");
    app.press(keys::key::esc());
    app.expect_gone("Type to filter");
    app.expect_text("a draft worth keeping");
}

#[test]
fn help_and_enter_in_one_burst_opens_help() {
    let mut app = ready((100, 28));
    app.press("/help\r");
    app.expect_text("Type to filter");
}

#[test]
fn a_typed_slash_command_needs_one_enter() {
    let mut app = ready((100, 28));
    app.type_slowly("/help");
    app.press(keys::key::enter());
    app.expect_text("Type to filter");
}

#[test]
fn ctrl_u_clears_and_ctrl_z_restores() {
    let mut app = ready((100, 28));
    app.type_slowly("bring me back");
    app.expect_text("bring me back");
    app.press(keys::key::ctrl('u'));
    app.expect_gone("bring me back");
    app.press(keys::key::ctrl('z'));
    app.expect_text("bring me back");
}

#[test]
fn the_cleared_notice_leaves_when_a_new_draft_starts() {
    let mut app = ready((100, 28));
    app.type_slowly("first draft");
    app.press(keys::key::ctrl('u'));
    app.expect_text("Cleared");
    app.paste("something else entirely");
    app.type_slowly(" edited");
    app.expect_text("something else entirely edited");
    app.settle();
    let stale = app.shows("Cleared");
    app.check(!stale, "the Cleared notice outlived the cleared draft");
}

#[test]
fn a_multiline_paste_is_not_sent() {
    let mut app = ready((100, 28));
    app.paste("fixture:answer one\nsecond line\nthird line\n");
    app.expect_text("second line");
    app.expect_text("third line");
    std::thread::sleep(std::time::Duration::from_millis(700));
    app.settle();
    assert!(
        app.sandbox.provider.turns().is_empty(),
        "the paste was sent"
    );
    let sent = submit_draft(&mut app, "fixture:answer one");
    assert!(
        sent.contains("fixture:answer one\nsecond line\nthird line"),
        "{sent:?}"
    );
}

#[test]
fn a_fast_unbracketed_paste_is_not_sent_line_by_line() {
    let mut app = ready((100, 28));
    app.tui
        .paste_unbracketed("fixture:answer one\nsecond line\nthird line")
        .expect("raw paste");
    app.expect_text("third line");
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert!(
        app.sandbox.provider.turns().is_empty(),
        "the paste was sent"
    );
}

#[test]
fn backspace_removes_a_whole_family_emoji() {
    let mut app = ready((100, 28));
    app.paste(&format!("fixture:answer left{FAMILY}"));
    app.press(keys::key::backspace());
    app.type_slowly("right");
    let sent = submit_draft(&mut app, "fixture:answer");
    assert!(sent.contains("fixture:answer leftright"), "{sent:?}");
}

#[test]
fn backspace_removes_an_emoji_with_its_skin_tone() {
    let mut app = ready((100, 28));
    app.paste(&format!("fixture:answer left{WAVE}"));
    app.press(keys::key::backspace());
    app.type_slowly("right");
    let sent = submit_draft(&mut app, "fixture:answer");
    assert!(sent.contains("fixture:answer leftright"), "{sent:?}");
}

#[test]
fn a_unicode_draft_survives_every_resize() {
    let mut app = ready((100, 28));
    let draft = format!("fixture:answer caf\u{e9} {FAMILY} \u{65e5}\u{672c}\u{8a9e} {WAVE} end");
    app.paste(&draft);
    for size in [
        (10, 4),
        (24, 7),
        (30, 8),
        (36, 10),
        (40, 12),
        (60, 16),
        (160, 45),
        (100, 28),
    ] {
        app.resize(size);
        assert_eq!(app.tui.wait_for_exit(std::time::Duration::ZERO), None);
    }
    let sent = submit_draft(&mut app, "fixture:answer");
    assert!(sent.contains(&draft), "{sent:?}");
}

#[test]
fn up_moves_through_a_multiline_draft() {
    let mut app = ready((100, 28));
    app.paste("one\ntwo\nthree");
    app.press(keys::key::up());
    app.type_slowly("X");
    app.expect_text("twoX");
    app.press(keys::key::up());
    app.type_slowly("Y");
    app.expect_text("oneY");
}

#[test]
fn down_returns_through_a_multiline_draft() {
    let mut app = ready((100, 28));
    app.paste("one\ntwo\nthree");
    for _ in 0..2 {
        app.press(keys::key::up());
    }
    app.press(keys::key::down());
    app.type_slowly("X");
    app.expect_text("twoX");
}

#[test]
fn up_moves_through_a_wrapped_line() {
    let mut app = ready((40, 16));
    app.paste("aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm");
    app.press(keys::key::up());
    app.type_slowly("X");
    let text = squash(&app.tui.frame().text());
    let tail = text.contains("mmmmX");
    app.check(
        text.contains('X') && !tail,
        "Up did not leave the last visual row",
    );
}

#[test]
fn a_draft_survives_focus_changes() {
    let mut app = ready((100, 28));
    app.paste("steady draft");
    app.press(keys::focus::lost());
    app.press(keys::focus::gained());
    app.type_slowly(" continued");
    app.expect_text("steady draft continued");
}

fn predicted_reply() -> App {
    let sandbox = Sandbox::new();
    sandbox.write_config("prompt_suggestion = true");
    sandbox.sealed.trust_workspace().expect("trust workspace");
    let mut app = sandbox.open((100, 28));
    app.submit("fixture:answer predict");
    app.expect_text("fixture answer predict");
    app.expect_text(provider::FOLLOW_UP);
    assert_eq!(app.sandbox.provider.suggestion_count(), 1);
    app
}

#[test]
fn follow_up_predictions_are_opt_in() {
    let mut app = ready((100, 28));
    app.submit("fixture:answer predict");
    app.expect_text("fixture answer predict");
    app.settle();
    app.submit("fixture:answer second");
    app.expect_text("fixture answer second");
    assert_eq!(app.sandbox.provider.suggestion_count(), 0);
    assert!(!app.shows(provider::FOLLOW_UP));
}

#[test]
fn tab_accepts_a_prediction_for_editing_without_sending_it() {
    let mut app = predicted_reply();
    app.press(keys::key::tab());
    app.type_slowly(" please");
    let edited = format!("{} please", provider::FOLLOW_UP);
    app.expect_text(&edited);
    assert_eq!(app.sandbox.provider.turns().len(), 1);
    let prompt = submit_draft(&mut app, "fixture:answer followup");
    assert!(prompt.contains(&edited), "{prompt:?}");
    assert_eq!(app.sandbox.provider.turns().len(), 2);
}

#[test]
fn escape_dismisses_a_prediction_without_sending_it() {
    let mut app = predicted_reply();
    app.press(keys::key::esc());
    app.expect_gone(provider::FOLLOW_UP);
    app.type_slowly("fixture:answer instead");
    let prompt = submit_draft(&mut app, "fixture:answer instead");
    assert!(!prompt.contains(provider::FOLLOW_UP));
    assert_eq!(app.sandbox.provider.turns().len(), 2);
}
