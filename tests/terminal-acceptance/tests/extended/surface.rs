use std::collections::BTreeSet;

use crate::support::*;

#[test]
fn bash_completes_the_whole_command_tree() {
    let sandbox = Sandbox::new();
    completion::install_bash_script(&sandbox);
    let top = sandbox.cli(&["--help"]).stdout;
    let mut names: BTreeSet<String> = completion::advertised(&top).commands;
    if let Some((_, advanced)) = top.split_once("Advanced commands") {
        names.extend(
            advanced
                .lines()
                .skip(1)
                .flat_map(str::split_whitespace)
                .map(str::to_string),
        );
    }
    names.remove("help");
    let mut pending: Vec<Vec<String>> = names.into_iter().map(|name| vec![name]).collect();
    let mut absent = Vec::new();
    let mut visited = 0;
    while let Some(path) = pending.pop() {
        visited += 1;
        let words: Vec<&str> = path.iter().map(String::as_str).collect();
        let (surface, missing) = completion::missing(&sandbox, &words);
        absent.extend(missing);
        if path.len() < 4 {
            pending.extend(surface.commands.into_iter().map(|name| {
                let mut child = path.clone();
                child.push(name);
                child
            }));
        }
    }
    assert!(visited > 30, "only {visited} commands were found");
    assert!(
        absent.is_empty(),
        "{} of the entries under {visited} commands are not completed:\n{}",
        absent.len(),
        absent.join("\n")
    );
}

fn output_during(app: &mut App, seconds: u64) -> usize {
    app.tui.pump();
    let before = app.tui.transcript().len();
    std::thread::sleep(std::time::Duration::from_secs(seconds));
    app.tui.pump();
    app.tui.transcript().len() - before
}

#[test]
fn an_idle_window_without_focus_stays_quiet() {
    let mut sandbox = Sandbox::trusted();
    sandbox.animated = true;
    let mut app = sandbox.open((100, 28));
    app.submit("fixture:answer done");
    app.expect_text("fixture answer done");
    app.tui
        .send(crate::qa_harness::keys::focus::lost())
        .expect("focus lost");
    let settled = output_during(&mut app, 3);
    let written = output_during(&mut app, 4);
    println!("without focus: {settled} bytes in the first 3 s, {written} in the next 4 s");
    assert!(written < 10_000, "{written} bytes in 4 s without focus");
    app.tui
        .send(crate::qa_harness::keys::focus::gained())
        .expect("focus gained");
    app.type_slowly("awake");
    app.expect_text("awake");
}
