use std::collections::BTreeSet;

use crate::qa_harness::{Frame, keys};
use crate::support::*;

fn answered(sandbox: Sandbox, size: (u16, u16)) -> App {
    let mut app = sandbox.open(size);
    app.submit("fixture:answer hello");
    app.expect_text("fixture answer hello");
    app.settle();
    app
}

fn click_plus(app: &mut App) {
    let target = new_tab_control(app.tui.frame());
    app.check(target.is_some(), "no + control in the top rows");
    app.click(target.expect("+ control"));
}

#[test]
fn plus_starts_an_empty_conversation() {
    let mut app = answered(Sandbox::trusted(), (100, 28));
    click_plus(&mut app);
    app.expect_gone("fixture answer hello");
    app.submit("fixture:answer fresh");
    app.expect_text("fixture answer fresh");
    let request = app
        .sandbox
        .provider
        .turns()
        .last()
        .expect("a turn")
        .to_string();
    assert!(
        !request.contains("fixture answer hello"),
        "the new conversation carried the old one"
    );
    assert_eq!(app.sandbox.saved_sessions().len(), 2);
}

fn words(frame: &Frame) -> BTreeSet<String> {
    frame
        .text()
        .split(|ch: char| !ch.is_alphabetic())
        .filter(|word| word.chars().count() > 3)
        .map(str::to_lowercase)
        .collect()
}

#[test]
fn plus_during_a_reply_acts_or_explains() {
    let mut app = Sandbox::trusted().open((100, 28));
    app.submit("fixture:gate");
    app.expect_text("fixture is waiting");
    app.settle();
    let mut before = words(app.tui.frame());
    before.extend(["writing", "thinking", "working"].map(str::to_string));
    click_plus(&mut app);
    app.expect("a new conversation or a reason it cannot start", |frame| {
        !frame.contains("fixture is waiting") || words(frame).difference(&before).count() >= 2
    });
    app.sandbox.provider.open_gate();
}

fn with_saved_chats() -> Sandbox {
    let sandbox = Sandbox::trusted();
    for (index, title) in ["Amber", "Birch", "Cedar", "Dune", "Ember"]
        .into_iter()
        .enumerate()
    {
        sandbox.write_session(
            index,
            &format!("{title} plan"),
            &[("user", "saved question"), ("assistant", title)],
        );
    }
    sandbox
}

#[test]
fn the_active_title_lists_the_other_conversations() {
    let mut app = answered(with_saved_chats(), (100, 28));
    assert!(
        overflow_control(app.tui.frame()).is_none(),
        "the horizontal workbar keeps no +N control"
    );
    let titles = ["Amber plan", "Birch plan", "Cedar plan"];
    assert!(titles.iter().any(|title| !app.shows(title)));
    let target = app
        .tui
        .frame()
        .find_text("fixture:answer")
        .expect("active conversation title");
    app.click(target);
    for title in titles {
        app.expect_text(title);
    }
    app.press(keys::key::esc());
    app.expect_text("fixture answer hello");
}

#[test]
fn the_context_meter_shows_how_much_is_used() {
    for size in [(100, 28), (60, 16), (40, 12)] {
        let mut app = answered(Sandbox::trusted(), size);
        app.expect(
            &format!("a context reading near 24% at {size:?}"),
            |frame| {
                percentages(frame)
                    .iter()
                    .any(|percent| (23..=26).contains(percent))
            },
        );
    }
}

#[test]
fn a_model_change_applies_to_the_next_message() {
    let mut app = answered(Sandbox::trusted(), (100, 28));
    app.submit(&format!("/model {}", provider::OTHER_MODEL));
    app.submit("fixture:answer switched");
    app.expect_text("fixture answer switched");
    let turns = app.sandbox.provider.turns();
    assert_eq!(
        turns.last().expect("a turn")["model"],
        provider::OTHER_MODEL
    );
}

#[test]
fn the_model_picker_opens_and_escape_keeps_the_draft() {
    let sandbox = Sandbox::trusted();
    sandbox.write_settings(&format!(
        "[[pinned_models]]\nprovider = \"deepseek\"\nmodel = \"{}\"\n",
        provider::OTHER_MODEL
    ));
    let mut app = answered(sandbox, (100, 28));
    app.type_slowly("keep my draft");
    app.expect_text("keep my draft");
    let model = app
        .tui
        .frame()
        .find_text(provider::MODEL)
        .expect("visible model control");
    app.click(model);
    app.expect("another available model in the picker", |frame| {
        frame.text().to_lowercase().contains("flash")
    });
    app.press(keys::key::esc());
    app.expect_text("keep my draft");
    app.type_slowly(" now");
    app.expect_text("keep my draft now");
}

#[test]
fn a_folder_change_applies_to_the_next_message() {
    let mut app = answered(Sandbox::trusted(), (100, 28));
    let other = app.sandbox.sealed.home().join("elsewhere");
    std::fs::create_dir_all(&other).expect("another folder");
    app.submit("/workspace ../elsewhere");
    app.expect_text("elsewhere");
    app.submit("fixture:write moved.txt");
    let deadline = std::time::Instant::now() + WAIT;
    while !other.join("moved.txt").exists() && std::time::Instant::now() < deadline {
        app.settle();
        if app.shows("moved.txt") && app.sandbox.provider.turns_with("moved.txt") == 1 {
            app.press("y");
        }
    }
    app.check(
        other.join("moved.txt").exists(),
        "the write did not land in the new folder",
    );
}

#[test]
fn the_folder_command_offers_folders_to_choose() {
    let sandbox = Sandbox::trusted();
    std::fs::create_dir_all(sandbox.workspace().join("packages-here")).expect("child folder");
    let mut app = sandbox.open((100, 28));
    app.type_slowly("/workspace");
    app.press(keys::key::enter());
    app.expect_text("packages-here");
}

#[test]
fn help_finds_the_folder_change() {
    let mut app = Sandbox::trusted().open((100, 28));
    app.press(keys::key::f1());
    app.expect_text("Type to filter");
    app.type_slowly("folder");
    app.expect("a folder command in the filtered help", |frame| {
        ["/workspace", "/cwd", "/cd", "/folder"]
            .iter()
            .any(|command| frame.contains(command))
    });
}
