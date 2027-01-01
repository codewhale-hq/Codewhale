use std::time::{Duration, Instant};

use crate::qa_harness::keys;
use crate::support::*;

const SESSIONS: usize = 3_500;

#[test]
fn quitting_is_prompt_with_thousands_of_sessions() {
    let sandbox = Sandbox::trusted();
    for index in 0..SESSIONS {
        sandbox.write_session(
            index,
            &format!("Saved plan {index}"),
            &[("user", "question"), ("assistant", "answer")],
        );
    }
    let mut app = sandbox.open((100, 28));
    app.quit();
}

#[test]
fn thousands_of_sessions_stay_usable() {
    let mut seed = Sandbox::trusted().open((100, 28));
    seed.submit("fixture:answer seed");
    seed.expect_text("fixture answer seed");
    seed.quit();
    let App { sandbox, tui } = seed;
    drop(tui);
    let id = sandbox.only_session_id();
    sandbox.copy_session(&id, SESSIONS, "Saved plan");
    let first = Instant::now();
    let list = sandbox.cli(&["sessions", "list", "--limit", "5"]);
    println!("first list: {:?}", first.elapsed());
    assert_eq!(list.code, Some(0), "{}", list.dump());
    assert!(list.stdout.contains("Saved plan"), "{}", list.dump());

    let second = Instant::now();
    let search = sandbox.cli(&["sessions", "list", "--search", "Saved plan 1234"]);
    println!("search: {:?}", second.elapsed());
    assert!(
        search.stdout.contains("Saved plan 1234"),
        "{}",
        search.dump()
    );

    let start = Instant::now();
    let mut app = sandbox.open((100, 28));
    app.type_slowly("awake");
    app.expect_text("awake");
    println!("first typed draft: {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_secs(12), "slow start");
    app.press(keys::key::ctrl('u'));
    app.submit("/sessions");
    app.expect_text("Saved plan");
    app.press(keys::key::esc());
    app.submit("fixture:answer prompt");
    app.expect_text("fixture answer prompt");
    assert_eq!(app.sandbox.saved_sessions().len(), SESSIONS + 2);
}

#[test]
fn a_long_conversation_types_and_scrolls_promptly() {
    let sandbox = Sandbox::trusted();
    let texts: Vec<String> = (0..2_000)
        .map(|index| format!("message {index} with **bold**, `code` and a list\n\n- one\n- two"))
        .collect();
    let messages: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            (
                if index % 2 == 0 { "user" } else { "assistant" },
                text.as_str(),
            )
        })
        .collect();
    let id = sandbox.write_session(0, "Long conversation", &messages);
    let mut app = sandbox.open_with((116, 34), &["--resume", &id]);
    app.expect_within("the newest message", LONG_WAIT, |frame| {
        frame.contains("message 1999")
    });
    let start = Instant::now();
    app.type_slowly("typing stays quick");
    app.expect_text("typing stays quick");
    println!("typing 18 characters: {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_secs(5), "typing is slow");
    app.press(keys::key::page_up());
    app.expect("an older message after Page Up", |frame| {
        !frame.contains("message 1999")
    });
    app.press(keys::key::ctrl('u'));
    app.submit("fixture:answer final");
    app.expect_within("the reply", LONG_WAIT, |frame| {
        frame.contains("fixture answer final")
    });
}

#[test]
fn a_large_paste_arrives_whole_and_is_sent_once() {
    let mut app = Sandbox::trusted().open((100, 28));
    let code: String = (0..1_500)
        .map(|line| format!("    let value_{line} = {line};\n"))
        .collect();
    let paste = format!("fixture:answer big\n```rust\n{code}```");
    app.paste(&paste);
    std::thread::sleep(Duration::from_millis(500));
    app.settle();
    assert!(
        app.sandbox.provider.turns().is_empty(),
        "the paste was sent"
    );
    app.press(keys::key::enter());
    app.expect_within("the reply", LONG_WAIT, |frame| {
        frame.contains("fixture answer big")
    });
    let request = app.sandbox.provider.last_prompt();
    assert_eq!(app.sandbox.provider.turns_with("fixture:answer big"), 1);
    if !request.contains(&paste) {
        let dir = app.sandbox.workspace().join(".codewhale/pastes");
        let files: Vec<_> = std::fs::read_dir(dir)
            .expect("paste directory")
            .map(|f| f.expect("paste entry").path())
            .collect();
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert!(request.contains(file.file_name().unwrap().to_str().unwrap()));
        assert_eq!(
            std::fs::read_to_string(file).expect("read full paste"),
            paste
        );
    }
}
