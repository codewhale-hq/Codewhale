//! The guidance preference and its receipts through the real terminal host.
//! Every process uses a sealed HOME; commands never submit a model request.

use std::time::Duration;

use super::qa_harness::{
    Frame,
    harness::{Harness, SealedWorkspace, make_sealed_workspace},
    keys,
};

const TIMEOUT: Duration = Duration::from_secs(10);

fn launch(workspace: &SealedWorkspace) -> Harness {
    let mut tui = Harness::builder(Harness::codewhale_binary())
        .cwd(workspace.workspace())
        .clear_env()
        .seal_home(workspace.home())
        .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
        .env("CODEWHALE_NO_UPDATE_CHECK", "1")
        .env("CODEWHALE_TELEMETRY", "0")
        .env("NO_ANIMATIONS", "1")
        .args([
            "--workspace",
            workspace.workspace().to_str().unwrap(),
            "--no-project-config",
            "--fresh",
        ])
        .size(32, 100)
        .spawn()
        .unwrap();
    tui.wait_for_composer(TIMEOUT).unwrap();
    tui
}

fn command(tui: &mut Harness, input: &str, expected: &str) {
    tui.paste(input).unwrap();
    tui.wait_for_text(input, TIMEOUT).unwrap();
    tui.send(keys::key::enter()).unwrap();
    tui.wait_for_text("Describe a task", TIMEOUT).unwrap();
    tui.wait_for_text(expected, TIMEOUT).unwrap();
}

fn clear_draft(tui: &mut Harness) {
    tui.paste("unsent draft").unwrap();
    tui.wait_for_text("unsent draft", TIMEOUT).unwrap();
    tui.send(keys::key::ctrl('u')).unwrap();
    tui.wait_for_text("Cleared", TIMEOUT).unwrap();
}

fn settings(workspace: &SealedWorkspace) -> toml::Value {
    let path = workspace.home().join(".codewhale/settings.toml");
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn tips_click_target(frame: &Frame) -> Option<(u16, u16)> {
    if frame.synchronized_output_pending() || !frame.contains("Search: tips") {
        return None;
    }
    frame
        .find_text("Contextual tips")
        .filter(|&(row, _)| frame.row(row).contains("Off"))
}

#[test]
fn contextual_tips_click_waits_for_the_filtered_row() {
    let mut frame = Frame::new(32, 100);
    frame.feed(b"\x1b[4;5HSearch: ti\x1b[19;5HContextual tips  Off");
    assert_eq!(tips_click_target(&frame), None);

    frame.feed(b"\x1b[?2026h\x1b[4;5HSearch: tips  (1/72)  Esc clear");
    assert!(frame.contains("Search: tips"));
    assert_eq!(frame.find_text("Contextual tips"), Some((18, 4)));
    assert_eq!(tips_click_target(&frame), None);

    frame.feed(b"\x1b[7;5HContextual tips  Off\x1b[19;1H\x1b[2K\x1b[?2026l");
    assert_eq!(tips_click_target(&frame), Some((6, 4)));
}

#[test]
fn contextual_tips_everyday_word_fills_the_command_without_running_it() {
    let workspace = make_sealed_workspace().unwrap();
    let mut tui = launch(&workspace);
    tui.paste("/revert").unwrap();
    tui.wait_for_text("▸ /undo", TIMEOUT).unwrap();
    tui.send(keys::key::enter()).unwrap();
    tui.wait_for(
        |frame| frame.contains("/undo") && !frame.contains("▸ /undo"),
        TIMEOUT,
    )
    .unwrap();
    tui.send(keys::key::enter()).unwrap();
    tui.wait_for_text("Describe a task", TIMEOUT).unwrap();
    tui.shutdown();
}

#[test]
fn contextual_tips_opt_out_survives_restart_and_retires_old_counts() {
    let workspace = make_sealed_workspace().unwrap();
    let path = workspace.home().join(".codewhale/settings.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "help_expand_groups = true\n\n[behavioral_tip_impressions]\ncleared_input_restore = 2\n",
    )
    .unwrap();
    let mut tui = launch(&workspace);
    command(
        &mut tui,
        "/config contextual_tips off --save",
        "contextual_tips = false",
    );
    let saved = settings(&workspace);
    assert_eq!(saved["contextual_tips"].as_bool(), Some(false));
    assert_eq!(saved["help_expand_groups"].as_bool(), Some(true));
    assert!(saved.get("behavioral_tip_impressions").is_none());
    clear_draft(&mut tui);
    tui.shutdown();

    let mut tui = launch(&workspace);
    command(
        &mut tui,
        "/config contextual_tips",
        "contextual_tips = false",
    );
    clear_draft(&mut tui);

    // The existing Settings row supports pointer activation as well as the
    // command route. One click selects; the second activates the same row.
    tui.send(keys::key::f2()).unwrap();
    tui.wait_for_text("Settings", TIMEOUT).unwrap();
    for ch in "tips".chars() {
        tui.send(ch.to_string()).unwrap();
    }
    let mut target = None;
    tui.wait_for(
        |frame| {
            target = tips_click_target(frame);
            target.is_some()
        },
        TIMEOUT,
    )
    .unwrap();
    let (row, col) = target.unwrap();
    tui.send(keys::mouse::click(row, col)).unwrap();
    tui.wait_for_idle(Duration::from_millis(150), TIMEOUT)
        .unwrap();
    assert_eq!(
        settings(&workspace)["contextual_tips"].as_bool(),
        Some(false)
    );
    tui.send(keys::mouse::click(row, col)).unwrap();
    tui.wait_for(
        |frame| {
            (0..frame.rows()).any(|row| {
                let text = frame.row(row);
                text.contains("Contextual tips") && text.contains("On")
            })
        },
        TIMEOUT,
    )
    .unwrap();
    assert_eq!(
        settings(&workspace)["contextual_tips"].as_bool(),
        Some(true)
    );
    for _ in 0..2 {
        tui.send(keys::key::esc()).unwrap();
        tui.wait_for_idle(Duration::from_millis(150), TIMEOUT)
            .unwrap();
    }
    clear_draft(&mut tui);
    tui.shutdown();
}

#[test]
fn contextual_tips_failed_save_is_visible_and_preserves_settings() {
    let workspace = make_sealed_workspace().unwrap();
    let mut tui = launch(&workspace);
    command(
        &mut tui,
        "/config contextual_tips",
        "contextual_tips = true",
    );
    let path = workspace.home().join(".codewhale/settings.toml");
    let malformed = "contextual_tips = [private_fixture_payload\n";
    std::fs::write(&path, malformed).unwrap();
    command(
        &mut tui,
        "/config contextual_tips off --save",
        "could not be saved",
    );
    assert!(!tui.frame().contains("private_fixture_payload"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), malformed);
    command(
        &mut tui,
        "/config contextual_tips",
        "contextual_tips = false",
    );
    clear_draft(&mut tui);
    assert_eq!(std::fs::read_to_string(path).unwrap(), malformed);
    tui.shutdown();
}
