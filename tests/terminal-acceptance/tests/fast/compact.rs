use crate::support::*;

fn draft_rows_visible(size: (u16, u16), wanted: usize) {
    let mut app = Sandbox::trusted().open((100, 28));
    app.paste("one\ntwo\nthree");
    app.resize(size);
    let shown = |app: &mut App| {
        let text = app.tui.frame().text();
        ["one", "two", "three"]
            .iter()
            .filter(|word| text.contains(**word))
            .count()
    };
    let visible = shown(&mut app);
    app.check(
        visible >= wanted,
        &format!("{visible} of 3 short draft lines visible at {size:?}, expected {wanted}"),
    );
    app.type_slowly("X");
    app.expect_text("threeX");
    app.resize((100, 28));
    app.expect_text("one");
    app.expect_text("threeX");
}

#[test]
fn the_draft_stays_visible_at_24x7() {
    draft_rows_visible((24, 7), 3);
}

#[test]
fn the_draft_stays_visible_at_10x4() {
    draft_rows_visible((10, 4), 2);
}

#[test]
fn small_windows_keep_artwork_out_of_the_draft() {
    for size in [(24, 7), (10, 4), (36, 10)] {
        let mut app = Sandbox::trusted().open((100, 28));
        app.paste("one\ntwo\nthree");
        app.resize(size);
        let bleed = artwork_in_text(app.tui.frame());
        app.check(
            bleed.is_none(),
            &format!("artwork beside text at {size:?}: {bleed:?}"),
        );
    }
}

#[test]
fn a_message_can_be_sent_at_every_small_size() {
    for size in [(24, 7), (30, 8), (36, 10), (40, 12)] {
        let mut app = Sandbox::trusted().open(size);
        app.submit("fixture:answer tiny");
        app.expect_text("fixture answer tiny");
    }
}
