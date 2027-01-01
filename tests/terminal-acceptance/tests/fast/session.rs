use crate::qa_harness::keys;
use crate::support::*;

#[test]
fn quit_exits_cleanly_and_restores_the_terminal() {
    let mut app = Sandbox::trusted().open((100, 28));
    app.quit();
    let modes = app.tui.terminal_modes();
    let leaked = modes.leaked_modes();
    assert!(leaked.is_empty(), "left on: {leaked:?}");
}

#[test]
fn a_session_with_no_message_is_not_saved() {
    let mut app = Sandbox::trusted().open((100, 28));
    app.press(keys::key::f1());
    app.press(keys::key::esc());
    app.type_slowly("never sent");
    app.press(keys::key::ctrl('u'));
    app.quit();
    let saved = app.sandbox.saved_sessions();
    assert!(saved.is_empty(), "saved {saved:?}");
}

fn answered() -> (App, String) {
    let mut app = Sandbox::trusted().open((100, 28));
    app.submit("fixture:answer remembered");
    app.expect_text("fixture answer remembered");
    app.settle();
    let id = app.sandbox.only_session_id();
    (app, id)
}

#[test]
fn a_long_first_message_gets_a_short_title() {
    let mut app = Sandbox::trusted().open((100, 28));
    app.submit(
        "please look at the login page because the session cookie is refreshed too late and people \
         are signed out while they type, then fixture:answer titled",
    );
    app.expect_text("fixture answer titled");
    app.quit();
    let path = &app.sandbox.saved_sessions()[0];
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).expect("session")).expect("session JSON");
    let title = saved["metadata"]["title"].as_str().unwrap_or_default();
    assert!(
        (1..=8).contains(&title.split_whitespace().count()) && title.chars().count() <= 60,
        "the saved title is {title:?}"
    );
}

#[test]
fn resume_restores_the_same_session() {
    let (mut app, id) = answered();
    app.quit();
    let App { sandbox, tui } = app;
    drop(tui);
    let mut again = sandbox.open_with((100, 28), &["--resume", &id]);
    again.expect_text("fixture answer remembered");
    again.submit("fixture:answer later");
    again.expect_text("fixture answer later");
    again.quit();
    assert_eq!(again.sandbox.only_session_id(), id);
}

#[test]
fn a_killed_session_can_be_continued() {
    let (app, id) = answered();
    let App { sandbox, tui } = app;
    let pid = i32::try_from(tui.pid().expect("child pid")).expect("pid");
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    drop(tui);
    let mut again = sandbox.open_with((100, 28), &["--continue"]);
    again.expect_text("fixture answer remembered");
    assert_eq!(again.sandbox.only_session_id(), id);
}

#[test]
fn escape_stops_a_reply_and_the_next_message_works() {
    let mut app = Sandbox::trusted().open((100, 28));
    app.submit("fixture:gate");
    app.expect_text("fixture is waiting");
    app.press(keys::key::esc());
    app.expect("the reply to stop", |frame| {
        !squash(&frame.text()).contains("Writing")
    });
    app.press(keys::key::ctrl('u'));
    app.submit("fixture:answer after");
    app.expect_text("fixture answer after");
}

#[test]
fn a_reply_survives_resizing_and_losing_focus() {
    let mut app = Sandbox::trusted().open((100, 28));
    app.submit("fixture:resize 150");
    app.expect_text("streamed line 5 of 150");
    for (index, size) in [(40, 12), (24, 7), (140, 40), (60, 16), (100, 28)]
        .into_iter()
        .enumerate()
    {
        app.tui
            .send(if index % 2 == 0 {
                keys::focus::lost()
            } else {
                keys::focus::gained()
            })
            .expect("focus event");
        app.tui
            .resize(size.1, size.0)
            .expect("resize during a reply");
        app.tui.pump();
    }
    app.sandbox.provider.open_gate();
    app.expect_within("the last streamed line", LONG_WAIT, |frame| {
        frame.contains("streamed line 150 of 150")
    });
    app.type_slowly("still here");
    app.expect_text("still here");
}

#[test]
fn two_writers_cannot_claim_the_same_folder() {
    let mut app = Sandbox::trusted().open_with((100, 28), &["--fresh", "--full-access"]);
    app.submit("fixture:conflict");
    app.expect_within("the parent turn to finish", LONG_WAIT, |frame| {
        frame.contains("fixture answer")
    });
    let results: std::collections::BTreeSet<_> =
        app.sandbox.provider.tool_results().into_iter().collect();
    let refused = results
        .iter()
        .filter(|text| text.contains("shared/nested") && text.contains("shared"))
        .filter(|text| {
            ["overlap", "conflict", "claim"]
                .iter()
                .any(|word| text.to_lowercase().contains(word))
        })
        .count();
    app.sandbox.provider.open_gate();
    assert_eq!(refused, 1, "{results:#?}");
}
