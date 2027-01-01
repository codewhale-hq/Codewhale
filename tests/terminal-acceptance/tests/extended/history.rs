use crate::support::*;

fn saved_messages(sandbox: &Sandbox, id: &str) -> serde_json::Value {
    let path = sandbox.state().join("sessions").join(format!("{id}.json"));
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).expect("session")).expect("session JSON");
    value["messages"].clone()
}

fn long_history(sandbox: &Sandbox) -> String {
    let id = sandbox.exec_session("fixture:write first.txt");
    for turn in 0..12 {
        let prompt = if turn % 3 == 0 {
            format!("fixture:write file-{turn}.txt")
        } else {
            format!("fixture:answer turn-{turn}")
        };
        let output = sandbox.cli(&["exec", "--auto", "--resume", &id, &prompt]);
        assert_eq!(output.code, Some(0), "{}", output.dump());
    }
    id
}

#[test]
fn a_tool_history_survives_export_and_import() {
    let source = Sandbox::trusted();
    let id = long_history(&source);
    let archive = source.sealed.home().join("history.tar.xz");
    let archive = archive.to_str().expect("path");
    let output = source.cli(&["sessions", "export", &id, "-o", archive]);
    assert_eq!(output.code, Some(0), "{}", output.dump());
    let target = Sandbox::trusted();
    let output = target.cli(&["sessions", "import", archive]);
    assert_eq!(output.code, Some(0), "{}", output.dump());
    assert_eq!(saved_messages(&source, &id), saved_messages(&target, &id));
    let mut app = target.open_with((100, 28), &["--resume", &id]);
    app.expect_text("fixture answer turn-11");
}

#[test]
fn compaction_keeps_the_conversation_usable() {
    let sandbox = Sandbox::trusted();
    let id = long_history(&sandbox);
    let mut app = sandbox.open_with((100, 28), &["--resume", &id]);
    app.expect_text("fixture answer turn-11");
    let before = app.sandbox.provider.turns().len();
    app.submit("/compact");
    app.settle();
    app.submit("fixture:answer after-compaction");
    app.expect_within("a reply after compaction", LONG_WAIT, |frame| {
        frame.contains("fixture answer after-compaction")
    });
    assert!(app.sandbox.provider.turns().len() > before);
}

#[test]
fn a_fork_leaves_the_original_alone() {
    let sandbox = Sandbox::trusted();
    let id = sandbox.exec_session("fixture:answer original");
    let before = saved_messages(&sandbox, &id);
    let mut app = sandbox.open_with((100, 28), &["--resume", &id]);
    app.expect_text("fixture answer original");
    app.submit("/fork");
    app.settle();
    app.submit("fixture:answer branch");
    app.expect_text("fixture answer branch");
    app.quit();
    assert_eq!(app.sandbox.saved_sessions().len(), 2);
    assert_eq!(saved_messages(&app.sandbox, &id), before);
}
