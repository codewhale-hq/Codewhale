use std::time::Duration;

use super::loopback_model_host::{LoopbackHost, closed_loopback_base};
use super::qa_harness;
use qa_harness::harness::{Harness, SealedWorkspace, make_sealed_workspace};
use qa_harness::keys;

const WAIT: Duration = Duration::from_secs(20);
const QUESTION: &str = "How do you want to connect a model?";
const NOT_CONNECTED: &str = "not connected";
const TRUST: &str = "Trust and continue";
const MESSAGE: &str = "explain this folder";
const GOOD_KEY: &str = "first-run-good-key";
const WRONG_KEY: &str = "first-run-wrong-key";
const MODEL: &str = "first-run-model";
const ANSWER: &str = "first run answer received";
const OLLAMA_TAG: &str = "first-run-local:tag";

struct FirstRun {
    workspace: SealedWorkspace,
    tui: Harness,
}

impl FirstRun {
    fn start(config: &str, env: &[(&str, String)], (rows, cols): (u16, u16)) -> Self {
        let workspace = make_sealed_workspace().expect("sealed workspace");
        let config_path = workspace.home().join(".codewhale/config.toml");
        let mut settings = std::fs::read_to_string(&config_path).expect("read sealed config");
        settings.push_str(config);
        std::fs::write(&config_path, settings).expect("write config");
        let mut builder = Harness::builder(Harness::codewhale_binary())
            .cwd(workspace.workspace())
            .clear_env()
            .seal_home(workspace.home())
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("SHELL", "/bin/sh")
            .env("CODEWHALE_SECRET_BACKEND", "file")
            .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
            .env("CODEWHALE_NO_UPDATE_CHECK", "1")
            .env("CODEWHALE_CLOUD_API_BASE", closed_loopback_base())
            .env("NO_ANIMATIONS", "1")
            .args([
                "--workspace",
                workspace.workspace().to_str().expect("workspace UTF-8"),
                "--no-project-config",
                "--fresh",
            ])
            .size(rows, cols);
        for (name, value) in env {
            builder = builder.env(*name, value.clone());
        }
        let mut tui = builder.spawn().expect("start a first run");
        super::launch_card_pty::wait_for_home(&mut tui);
        Self { workspace, tui }
    }

    fn wait(&mut self, text: &str) {
        if let Err(error) = self.tui.wait_for_text(text, WAIT) {
            panic!("waiting for {text:?}: {error}\n{}", self.tui.diagnostics());
        }
    }

    fn press(&mut self, key: impl AsRef<[u8]>) {
        self.tui.send(key).expect("send key");
        self.tui
            .wait_for_idle(Duration::from_millis(200), WAIT)
            .expect("settle");
    }

    fn send_first_message(&mut self) {
        self.wait("Describe a task");
        self.tui.type_line(MESSAGE).expect("send first message");
        self.wait(QUESTION);
    }

    fn open_key_screen(&mut self, search: &str) {
        // Skip the two direct sign-ins to open Show more providers.
        self.press(keys::key::down());
        self.press(keys::key::down());
        self.press(keys::key::enter());
        self.wait("Choose your model provider");
        self.press(keys::key::text(&format!("/{search}")));
        self.wait(&format!("/ {search}"));
        self.press(keys::key::enter());
        self.wait("Step 1 of 2");
    }

    fn paste_key(&mut self, key: &str) {
        self.tui.paste(key).expect("paste key");
        self.tui
            .wait_for_idle(Duration::from_millis(200), WAIT)
            .expect("settle");
        self.press(keys::key::enter());
    }

    fn assert_not_shown(&mut self, text: &str) {
        assert!(
            !self.tui.frame().contains(text),
            "{text:?} is on screen: {}",
            self.tui.diagnostics()
        );
    }

    fn assert_fits(&mut self) {
        let frame = self.tui.frame();
        assert!(
            frame.max_row_width() <= usize::from(frame.cols()),
            "a row is wider than the window"
        );
    }

    fn saved_config(&self) -> String {
        std::fs::read_to_string(self.workspace.home().join(".codewhale/config.toml"))
            .unwrap_or_default()
    }
}

fn provider_at(id: &str, base_url: &str) -> String {
    format!("[providers.{id}]\nbase_url = \"{base_url}\"\n")
}

#[test]
fn a_new_profile_keeps_the_message_and_returns_to_the_first_screen() {
    let mut run = FirstRun::start("", &[], (32, 100));
    run.wait(NOT_CONNECTED);
    run.assert_not_shown("deepseek");
    run.send_first_message();
    for choice in [
        "Sign in to Codewhale",
        "Sign in to ChatGPT / Codex",
        "Sign in to xAI / Grok",
        "Show more providers",
        "Other agents",
        "Use a model on this computer",
    ] {
        run.wait(choice);
    }

    run.press(keys::key::esc());
    run.wait(MESSAGE);
    assert!(
        super::launch_card_pty::home_is_painted(&run.tui.frame().text()),
        "{}",
        run.tui.diagnostics()
    );
    run.assert_not_shown(QUESTION);
    run.tui.shutdown();
}

#[test]
fn a_running_ollama_is_never_used_on_its_own() {
    let ollama = LoopbackHost::ollama(OLLAMA_TAG);
    let mut run = FirstRun::start("", &[("OLLAMA_BASE_URL", ollama.base_v1())], (32, 100));
    run.wait(NOT_CONNECTED);
    run.send_first_message();
    run.press(keys::key::esc());
    run.wait(MESSAGE);
    std::thread::sleep(Duration::from_secs(2));
    run.wait(NOT_CONNECTED);
    run.assert_not_shown(OLLAMA_TAG);
    assert_eq!(ollama.requests(), Vec::<String>::new());
    run.tui.shutdown();
}

#[test]
fn a_wrong_key_is_explained_and_a_second_paste_connects() {
    for (id, name) in [("openrouter", "OpenRouter"), ("novita", "Novita")] {
        let host = LoopbackHost::keyed(GOOD_KEY, MODEL, ANSWER);
        let mut run = FirstRun::start(&provider_at(id, &host.base_v1()), &[], (32, 100));
        run.send_first_message();
        run.open_key_screen(name);

        run.paste_key(WRONG_KEY);
        run.wait("did not accept this key");
        run.wait("Step 1 of 2");
        run.assert_not_shown(WRONG_KEY);
        assert!(!run.saved_config().contains(WRONG_KEY));

        run.paste_key(GOOD_KEY);
        run.wait("Step 2 of 2");
        run.wait(MODEL);
        run.press(keys::key::enter());
        run.wait(TRUST);
        run.assert_not_shown(GOOD_KEY);
        std::thread::sleep(Duration::from_millis(700));
        run.press(keys::key::text("1"));
        super::launch_card_pty::wait_for_home(&mut run.tui);
        run.wait(MESSAGE);
        run.assert_not_shown(TRUST);
        run.assert_not_shown(GOOD_KEY);
        run.assert_not_shown("Endpoint:");
        run.press(keys::key::enter());
        run.wait(ANSWER);
        assert!(
            host.saw("POST ", "/chat/completions"),
            "{:?}",
            host.requests()
        );
        run.tui.shutdown();
    }
}

#[test]
fn a_first_run_without_a_network_says_so_and_stays_usable() {
    let config = provider_at("novita", &closed_loopback_base());
    let mut run = FirstRun::start(&config, &[], (32, 100));
    run.send_first_message();
    run.open_key_screen("Novita");
    run.paste_key(GOOD_KEY);
    run.wait("Could not reach the provider");
    run.wait("Step 1 of 2");
    run.assert_not_shown(GOOD_KEY);

    for _ in 0..4 {
        let frame = run.tui.frame();
        if super::launch_card_pty::home_is_painted(&frame.text())
            && ![QUESTION, "Choose your model provider", "Step 1 of 2"]
                .iter()
                .any(|setup| frame.contains(setup))
        {
            break;
        }
        run.press(keys::key::esc());
    }
    run.wait(MESSAGE);
    run.press(keys::key::text(" please"));
    run.wait(&format!("{MESSAGE} please"));
    run.tui.shutdown();
}

#[test]
fn a_first_run_fits_a_small_window() {
    for (rows, cols) in [(12, 40), (16, 60), (24, 80)] {
        let mut run = FirstRun::start("", &[], (rows, cols));
        run.assert_fits();
        run.tui.type_line(MESSAGE).expect("send first message");
        run.wait("ChatGPT");
        run.wait("Grok");
        run.assert_fits();
        run.tui.shutdown();
    }

    let mut run = FirstRun::start("", &[], (32, 100));
    run.send_first_message();
    run.tui.resize(12, 40).expect("shrink the window");
    run.tui
        .wait_for_idle(Duration::from_millis(300), WAIT)
        .expect("settle after shrinking");
    run.wait("ChatGPT");
    run.wait("Grok");
    run.assert_fits();
    run.press(keys::key::esc());
    run.wait(MESSAGE);
    run.tui.shutdown();
}
