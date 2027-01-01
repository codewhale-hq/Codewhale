use crate::support::*;

const SMALL: [(u16, u16); 3] = [(24, 7), (30, 8), (36, 10)];

fn every_choice_is_visible(size: (u16, u16)) {
    let mut app = Sandbox::new().open(size);
    app.expect(
        "trust, continue without trust and quit all visible",
        |frame| {
            trust_choice(frame, '1').is_some_and(|row| row.contains("trust"))
                && trust_choice(frame, '2').is_some()
                && trust_choice(frame, '3').is_some_and(|row| row.contains("quit"))
        },
    );
}

#[test]
fn every_choice_is_visible_at_24x7() {
    every_choice_is_visible(SMALL[0]);
}

#[test]
fn every_choice_is_visible_at_30x8() {
    every_choice_is_visible(SMALL[1]);
}

#[test]
fn every_choice_is_visible_at_36x10() {
    every_choice_is_visible(SMALL[2]);
}

#[test]
fn every_choice_works_in_a_small_window() {
    for size in SMALL {
        let mut app = Sandbox::new().open(size);
        app.choose_trust("2");
        app.type_slowly("ready");
        app.expect_text("ready");

        app.quit();
        let App { sandbox, tui } = app;
        drop(tui);
        let saved =
            std::fs::read_to_string(sandbox.state().join("config.toml")).expect("read config");
        assert!(
            !saved.contains("trusted"),
            "continuing saved trust: {saved}"
        );
        let mut again = sandbox.open((80, 24));
        again.expect_text("Trust this folder");
        drop(again);

        let mut tui = Sandbox::new().open(size);
        tui.choose_trust("3");
        let code = tui.tui.wait_for_exit(WAIT);
        assert_eq!(code, Some(0), "Quit did not exit at {size:?}");
        let config =
            std::fs::read_to_string(tui.sandbox.state().join("config.toml")).expect("read config");
        assert!(
            !config.contains("trusted"),
            "quitting saved trust: {config}"
        );
    }
}

#[test]
fn trusting_a_folder_is_remembered() {
    let mut app = Sandbox::new().open((80, 24));
    app.expect_text("Trust this folder");
    app.choose_trust("1");
    app.quit();
    let App { sandbox, tui } = app;
    drop(tui);
    let mut again = sandbox.open((80, 24));
    again.expect("the composer without a trust question", |frame| {
        composer_row(frame).is_some() && !squash(&frame.text()).contains("Trustthis")
    });
}

#[test]
fn the_footer_under_the_question_has_no_artwork_in_its_text() {
    let mut app = Sandbox::new().open((60, 16));
    app.expect_text("Trust this folder");
    app.settle();
    let bleed = artwork_in_text(app.tui.frame());
    app.check(bleed.is_none(), &format!("artwork inside text: {bleed:?}"));
}
