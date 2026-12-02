#![cfg(all(unix, feature = "long-running-tests"))]

use std::time::Duration;

use super::qa_harness;
use qa_harness::harness::{Harness, make_sealed_workspace};
use qa_harness::keys;

const STARTUP_WAIT: Duration = Duration::from_secs(15);
const SETTLE_WAIT: Duration = Duration::from_secs(5);

#[test]
fn offline_queue_late_unbracketed_submit_keeps_composer_and_commands_responsive() {
    for (rows, cols) in [(24, 80), (32, 100)] {
        for delay_ms in [150, 250, 400] {
            let workspace = make_sealed_workspace().expect("sealed workspace");
            std::fs::write(workspace.home().join(".codewhale/.onboarded"), "")
                .expect("onboarded marker");
            workspace.trust_workspace().expect("trust workspace");
            let mut tui = Harness::builder(Harness::codewhale_binary())
                .cwd(workspace.workspace())
                .clear_env()
                .seal_home(workspace.home())
                .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
                .env("CODEWHALE_NO_UPDATE_CHECK", "1")
                .env("NO_ANIMATIONS", "1")
                .args([
                    "--workspace",
                    workspace.workspace().to_str().expect("workspace UTF-8"),
                    "--no-project-config",
                    "--fresh",
                ])
                .size(rows, cols)
                .spawn()
                .expect("start offline TUI");

            wait_or_panic(&mut tui, "New session", STARTUP_WAIT, "launch card");
            super::launch_card_pty::explore_offline_from_composer(&mut tui);

            tui.send(keys::key::text("late queue draft"))
                .expect("raw prompt bytes");
            std::thread::sleep(Duration::from_millis(delay_ms));
            tui.send(keys::key::enter()).expect("late submit");
            wait_or_panic(
                &mut tui,
                "Queued #1",
                STARTUP_WAIT,
                &format!("offline queue receipt ({cols}x{rows}, {delay_ms}ms submit)"),
            );

            tui.send(keys::key::ctrl('u')).expect("clear queued draft");
            tui.send(keys::key::text("input is still live"))
                .expect("type after queued submit");
            wait_or_panic(
                &mut tui,
                "input is still live",
                SETTLE_WAIT,
                "composer liveness",
            );
            tui.send(keys::key::ctrl('u'))
                .expect("clear liveness probe");
            tui.wait_for(|frame| !frame.contains("input is still live"), SETTLE_WAIT)
                .expect("Ctrl+U still clears the composer");
            tui.send(keys::key::text("/queue drop 1"))
                .expect("type queue command");
            tui.wait_for_idle(Duration::from_millis(300), SETTLE_WAIT)
                .expect("queue command settles");
            tui.send(keys::key::enter()).expect("execute queue command");
            wait_or_panic(
                &mut tui,
                "Dropped queued message",
                SETTLE_WAIT,
                "command liveness",
            );
            assert!(
                !tui.frame().contains("engine session id diverged"),
                "{cols}x{rows}, {delay_ms}ms submit: {}",
                tui.diagnostics()
            );
            tui.shutdown();
        }
    }
}

fn wait_or_panic(tui: &mut Harness, needle: &str, timeout: Duration, label: &str) {
    if tui.wait_for_text(needle, timeout).is_err() {
        panic!("{label}: {needle:?} not visible\n{}", tui.diagnostics());
    }
}
