//! Press the advertised work-bar chord through a real terminal decoder,
//! including the fresh-session screen where the hint first appears.

use std::time::Duration;

use super::qa_harness::{
    Frame,
    harness::{Harness, make_sealed_workspace},
    keys,
};

const WAIT: Duration = Duration::from_secs(5);
const EMPTY_TASKS: &str = "Nothing planned yet";
const EMPTY_FLEET: &str = "No agents in this session.";

fn panel_column(frame: &Frame, panel: &str) -> Option<u16> {
    frame.find_text_in_row(0, panel).or_else(|| {
        let compact = match (frame.cols(), panel) {
            (40, "Fleet") => "Fle…",
            (40, "Tasks") => "Tas…",
            (40, "Terminal") => "Ter…",
            (40, "Files") => "Fil…",
            _ => return None,
        };
        frame.find_text_in_row(0, compact)
    })
}

fn wait_for_panel(tui: &mut Harness, panel: &str, body: &str) {
    tui.wait_for(
        |frame| panel_column(frame, panel).is_some() && frame.contains(body),
        WAIT,
    )
    .unwrap_or_else(|error| panic!("{panel} did not open: {error}\n{}", tui.diagnostics()));
}

#[test]
fn work_bar_opens_from_launch_with_legacy_and_enhanced_keys() {
    for (rows, cols) in [(12, 40), (16, 60), (24, 80), (32, 100), (40, 140)] {
        let workspace = make_sealed_workspace().expect("sealed workspace");
        std::fs::write(workspace.home().join(".codewhale/.onboarded"), "").unwrap();
        workspace.trust_workspace().unwrap();
        let mut tui = Harness::builder(Harness::codewhale_binary())
            .cwd(workspace.workspace())
            .clear_env()
            .seal_home(workspace.home())
            .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
            .env("CODEWHALE_NO_UPDATE_CHECK", "1")
            .env("NO_ANIMATIONS", "1")
            .env("RUST_LOG", "warn")
            .args([
                "--workspace",
                workspace.workspace().to_str().unwrap(),
                "--no-project-config",
                "--mouse-capture",
            ])
            .size(rows, cols)
            .spawn()
            .expect("start TUI");
        super::launch_card_pty::wait_for_home(&mut tui);
        tui.wait_for_idle(Duration::from_millis(250), WAIT).unwrap();

        super::launch_card_pty::capture(&mut tui, "workbar-closed");

        // Legacy Ctrl+] is one byte, decoded by crossterm as Ctrl+5.
        tui.send([0x1d]).unwrap();
        wait_for_panel(&mut tui, "Fleet", EMPTY_FLEET);

        super::launch_card_pty::capture(&mut tui, "workbar-fleet");

        // The enhanced backward chord must work on the same launch screen.
        tui.send(b"\x1b[9;6u").unwrap();
        wait_for_panel(&mut tui, "Tasks", EMPTY_TASKS);
        super::launch_card_pty::capture(&mut tui, "workbar-tasks");
        let tasks = panel_column(tui.frame(), "Tasks").expect("active Tasks fact");
        tui.send(keys::mouse::click(0, tasks)).unwrap();
        tui.wait_for(
            |frame| panel_column(frame, "Tasks").is_none() && !frame.contains(EMPTY_TASKS),
            WAIT,
        )
        .unwrap();

        tui.send(b"\x1b[93;5u").unwrap();
        wait_for_panel(&mut tui, "Fleet", EMPTY_FLEET);

        // Ordinary bracket/digit text still reaches the composer; the legacy
        // chord also works after typing has dismissed the launch card.
        tui.send("draft ]5").unwrap();
        tui.wait_for_text("draft ]5", WAIT).unwrap();
        tui.wait_for_idle(Duration::from_millis(250), WAIT).unwrap();
        tui.send([0x1d]).unwrap();
        wait_for_panel(&mut tui, "Terminal", "No live terminals.");
        super::launch_card_pty::capture(&mut tui, "workbar-terminal");
        tui.send([0x1d]).unwrap();
        wait_for_panel(&mut tui, "Files", "No files touched this session.");
        assert!(tui.frame().contains("draft ]5"));
        tui.send(keys::key::esc()).unwrap();
        tui.wait_for(
            |frame| panel_column(frame, "Files").is_none() && frame.contains("draft ]5"),
            WAIT,
        )
        .unwrap();
        tui.shutdown();
    }
}
