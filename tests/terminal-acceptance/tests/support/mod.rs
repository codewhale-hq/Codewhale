#![allow(dead_code)]

pub mod completion;
pub mod provider;

use crate::qa_harness::harness::ci_scaled;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::qa_harness::harness::{Harness, SealedWorkspace, make_sealed_workspace_in_home};
use crate::qa_harness::{Frame, keys};
use provider::{MODEL, Provider};

pub const WAIT: Duration = Duration::from_secs(15);
pub const LONG_WAIT: Duration = Duration::from_secs(45);
pub const QUIET: Duration = Duration::from_millis(250);

pub struct Sandbox {
    pub sealed: SealedWorkspace,
    pub provider: Provider,
    pub animated: bool,
    pub terminal_colors: Option<&'static str>,
}

pub struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn all(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }

    pub fn dump(&self) -> String {
        format!(
            "exit={:?}\n--- stdout\n{}\n--- stderr\n{}",
            self.code,
            excerpt(&self.stdout),
            excerpt(&self.stderr)
        )
    }
}

impl Sandbox {
    pub fn new() -> Self {
        let sealed = make_sealed_workspace_in_home("project").expect("sealed workspace");
        let provider = Provider::start();
        let sandbox = Self {
            sealed,
            provider,
            animated: false,
            terminal_colors: None,
        };
        std::fs::write(sandbox.state().join(".onboarded"), "").expect("onboarded marker");
        sandbox.write_config("");
        sandbox
    }

    pub fn trusted() -> Self {
        let sandbox = Self::new();
        sandbox.sealed.trust_workspace().expect("trust workspace");
        sandbox
    }

    pub fn write_config(&self, extra: &str) {
        std::fs::write(
            self.state().join("config.toml"),
            format!(
                "provider = \"deepseek\"\n{extra}\n[providers.deepseek]\nbase_url = \"{}/v1\"\napi_key = \"loopback-only\"\nmodel = \"{MODEL}\"\nmodel_policy = \"pinned\"\n[notifications]\nmethod = \"off\"\ncompletion_sound = \"off\"\n",
                self.provider.origin()
            ),
        )
        .expect("write config");
    }

    pub fn write_settings(&self, settings: &str) {
        std::fs::write(self.state().join("settings.toml"), settings).expect("write settings");
    }

    pub fn state(&self) -> PathBuf {
        self.sealed.home().join(".codewhale")
    }

    pub fn workspace(&self) -> &Path {
        self.sealed.workspace()
    }

    fn environment(&self) -> Vec<(&'static str, String)> {
        vec![
            ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin".to_string()),
            ("SHELL", "/bin/sh".to_string()),
            ("TMPDIR", self.sealed.home().display().to_string()),
            ("LANG", "en_US.UTF-8".to_string()),
            ("CODEWHALE_SECRET_BACKEND", "file".to_string()),
            ("CODEWHALE_CLOUD_API_BASE", self.provider.origin()),
            ("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1".to_string()),
            ("CODEWHALE_NO_UPDATE_CHECK", "1".to_string()),
            ("CODEWHALE_TELEMETRY", "0".to_string()),
            ("DO_NOT_TRACK", "1".to_string()),
        ]
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let home = self.sealed.home();
        let mut command = Command::new(Harness::codewhale_binary());
        command
            .args(args)
            .current_dir(self.workspace())
            .env_clear()
            .envs(self.environment())
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_CACHE_HOME", home.join(".cache"));
        command
    }

    pub fn cli(&self, args: &[&str]) -> Output {
        self.cli_with_stdin(args, None)
    }

    pub fn cli_with_stdin(&self, args: &[&str], stdin: Option<&str>) -> Output {
        run(self.command(args), stdin, LONG_WAIT)
    }

    pub fn saved_sessions(&self) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(self.state().join("sessions"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .filter(|path| {
                std::fs::read(path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                    .is_some_and(|value| value["metadata"]["id"].is_string())
            })
            .collect();
        found.sort();
        found
    }

    pub fn only_session_id(&self) -> String {
        let saved = self.saved_sessions();
        assert_eq!(saved.len(), 1, "expected one saved session, got {saved:?}");
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&saved[0]).expect("read session"))
                .expect("session JSON");
        value["metadata"]["id"]
            .as_str()
            .expect("session id")
            .to_string()
    }

    pub fn write_session(&self, index: usize, title: &str, messages: &[(&str, &str)]) -> String {
        let id = format!("11111111-2222-4333-8444-{index:012}");
        let directory = self.state().join("sessions");
        std::fs::create_dir_all(&directory).expect("sessions directory");
        let messages: Vec<_> = messages
            .iter()
            .map(|(role, text)| {
                serde_json::json!({"role": role, "content": [{"type": "text", "text": text}]})
            })
            .collect();
        let (day, second) = (1 + index / 86_400 % 28, index % 86_400);
        let updated = format!(
            "2026-09-{day:02}T{:02}:{:02}:{:02}Z",
            second / 3600,
            second / 60 % 60,
            second % 60
        );
        let session = serde_json::json!({
            "schema_version": 1,
            "metadata": {
                "id": id,
                "title": title,
                "created_at": "2026-09-01T00:00:00Z",
                "updated_at": updated,
                "message_count": messages.len(),
                "total_tokens": 0,
                "model": MODEL,
                "model_provider": "deepseek",
                "workspace": self.workspace()
            },
            "messages": messages,
            "system_prompt": null
        });
        std::fs::write(directory.join(format!("{id}.json")), session.to_string())
            .expect("write a saved session");
        id
    }

    pub fn copy_session(&self, source: &str, count: usize, title: &str) {
        let directory = self.state().join("sessions");
        let bytes = std::fs::read(directory.join(format!("{source}.json"))).expect("session");
        let original = String::from_utf8(bytes).expect("session text");
        for index in 0..count {
            let id = format!("22222222-2222-4333-8444-{index:012}");
            let mut copy: serde_json::Value =
                serde_json::from_str(&original.replace(source, &id)).expect("session JSON");
            copy["metadata"]["title"] = format!("{title} {index}").into();
            copy["metadata"]["publication_id"] =
                format!("33333333-2222-4333-8444-{index:012}").into();
            std::fs::write(directory.join(format!("{id}.json")), copy.to_string())
                .expect("write a session copy");
        }
    }

    pub fn exec_session(&self, prompt: &str) -> String {
        let before = self.saved_sessions();
        let output = self.cli(&["exec", "--auto", prompt]);
        assert_eq!(output.code, Some(0), "seed exec failed\n{}", output.dump());
        let new: Vec<_> = self
            .saved_sessions()
            .into_iter()
            .filter(|path| !before.contains(path))
            .collect();
        assert_eq!(new.len(), 1, "seed exec saved {new:?}\n{}", output.dump());
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&new[0]).expect("read session"))
                .expect("session JSON");
        value["metadata"]["id"]
            .as_str()
            .expect("session id")
            .to_string()
    }

    pub fn open(self, size: (u16, u16)) -> App {
        self.open_with(size, &["--fresh"])
    }

    pub fn open_with(self, (cols, rows): (u16, u16), args: &[&str]) -> App {
        let tui = self.spawn((cols, rows), args);
        let mut app = App { tui, sandbox: self };
        let wait = if args.contains(&"--resume") {
            LONG_WAIT
        } else {
            WAIT
        };
        app.expect_within("the first screen", wait, |frame| {
            composer_row(frame).is_some() || frame.any_visible_text()
        });
        app.settle();
        app
    }

    pub fn spawn(&self, (cols, rows): (u16, u16), args: &[&str]) -> Harness {
        let mut builder = Harness::builder(Harness::codewhale_binary())
            .cwd(self.workspace())
            .clear_env()
            .seal_home(self.sealed.home())
            .env("NO_ANIMATIONS", if self.animated { "0" } else { "1" })
            .args(["--no-project-config", "--mouse-capture"])
            .args(args.iter().copied())
            .size(rows, cols);
        if let Some(colors) = self.terminal_colors {
            builder = builder.env("COLORFGBG", colors);
        }
        for (name, value) in self.environment() {
            builder = builder.env(name, value);
        }
        builder.spawn().expect("start codewhale in a PTY")
    }
}

pub fn run(mut command: Command, stdin: Option<&str>, limit: Duration) -> Output {
    let directory = tempfile::tempdir().expect("capture directory");
    let out = directory.path().join("out");
    let err = directory.path().join("err");
    command
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(std::fs::File::create(&out).expect("capture stdout"))
        .stderr(std::fs::File::create(&err).expect("capture stderr"));
    let mut child = command.process_group(0).spawn().expect("start command");
    if let Some(text) = stdin {
        let mut pipe = child.stdin.take().expect("stdin pipe");
        let _ = pipe.write_all(text.as_bytes());
    }
    let deadline = Instant::now() + ci_scaled(limit);
    let code = loop {
        crate::qa_harness::watchdog::progress("command");
        if let Some(status) = child.try_wait().expect("wait for command") {
            break status.code();
        }
        if Instant::now() >= deadline {
            let _ = Command::new("/bin/kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status();
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "{command:?} did not finish within {limit:?}\n{}\n{}",
                std::fs::read_to_string(&out).unwrap_or_default(),
                std::fs::read_to_string(&err).unwrap_or_default()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let read = |path: &Path| {
        String::from_utf8_lossy(&std::fs::read(path).expect("read capture")).into_owned()
    };
    Output {
        code,
        stdout: read(&out),
        stderr: read(&err),
    }
}

fn excerpt(text: &str) -> String {
    const EDGE: usize = 15;
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= EDGE * 2 {
        return text.to_string();
    }
    format!(
        "{}\n[{} lines omitted]\n{}",
        lines[..EDGE].join("\n"),
        lines.len() - EDGE * 2,
        lines[lines.len() - EDGE..].join("\n")
    )
}

pub fn composer_row(frame: &Frame) -> Option<u16> {
    (0..frame.rows())
        .rev()
        .find(|&row| frame.row(row).contains("Describe a task"))
}

pub fn is_artwork(ch: char) -> bool {
    ('\u{2580}'..='\u{259f}').contains(&ch)
}

pub fn artwork_in_text(frame: &Frame) -> Option<String> {
    let rows = frame.rows();
    (rows.saturating_sub(3)..rows)
        .map(|row| frame.row(row))
        .find(|row| {
            let cells: Vec<char> = row.chars().collect();
            cells.windows(2).any(|pair| {
                pair[0].is_alphanumeric() && is_artwork(pair[1])
                    || is_artwork(pair[0]) && pair[1].is_alphanumeric()
            })
        })
}

pub fn new_tab_control(frame: &Frame) -> Option<(u16, u16)> {
    plus_control(frame, |next| !next.is_ascii_digit())
}

pub fn overflow_control(frame: &Frame) -> Option<(u16, u16)> {
    plus_control(frame, |next| next.is_ascii_digit())
}

fn plus_control(frame: &Frame, accept: impl Fn(char) -> bool) -> Option<(u16, u16)> {
    (0..frame.rows().min(3)).find_map(|row| {
        let line = frame.row(row);
        line.match_indices('+').find_map(|(index, _)| {
            let next = line[index + 1..].chars().next().unwrap_or(' ');
            if !accept(next) {
                return None;
            }
            let col = unicode_width::UnicodeWidthStr::width(&line[..index]);
            Some((row, u16::try_from(col).ok()?))
        })
    })
}

pub fn trust_choice(frame: &Frame, number: char) -> Option<String> {
    (0..frame.rows())
        .map(|row| {
            frame
                .row(row)
                .trim_matches(|ch: char| !ch.is_alphanumeric())
                .to_lowercase()
        })
        .find(|row| {
            let mut chars = row.chars();
            chars.next() == Some(number)
                && chars.next().is_some_and(|next| " .)]".contains(next))
                && row
                    .chars()
                    .filter(|ch| ch.is_alphabetic())
                    .filter_map(unicode_width::UnicodeWidthChar::width)
                    .sum::<usize>()
                    >= 3
        })
}

pub fn percentages(frame: &Frame) -> Vec<u32> {
    let text = frame.text();
    text.match_indices('%')
        .filter_map(|(end, _)| {
            let head = &text[..end];
            let digits = head
                .trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '.')
                .len();
            head[digits..].split('.').next()?.parse().ok()
        })
        .collect()
}

pub fn squash(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

pub struct App {
    pub tui: Harness,
    pub sandbox: Sandbox,
}

impl App {
    pub fn expect(&mut self, what: &str, predicate: impl FnMut(&Frame) -> bool) {
        self.expect_within(what, WAIT, predicate);
    }

    pub fn expect_within(
        &mut self,
        what: &str,
        limit: Duration,
        predicate: impl FnMut(&Frame) -> bool,
    ) {
        if let Err(error) = self.tui.wait_for(predicate, limit) {
            let report = error.to_string();
            let saved = report
                .lines()
                .filter(|line| {
                    line.starts_with("failure artifact") || line.contains("observed_exit=")
                })
                .collect::<Vec<_>>()
                .join("\n");
            panic!(
                "expected {what} within {limit:?}\n{}{saved}",
                self.tui.debug_dump()
            );
        }
    }

    pub fn expect_text(&mut self, text: &str) {
        let needle = squash(text);
        self.expect(&format!("{text:?} on screen"), |frame| {
            squash(&frame.text()).contains(&needle)
        });
    }

    pub fn expect_gone(&mut self, text: &str) {
        let needle = squash(text);
        self.expect(&format!("{text:?} to leave the screen"), |frame| {
            !squash(&frame.text()).contains(&needle)
        });
    }

    pub fn check(&mut self, ok: bool, what: &str) {
        assert!(ok, "{what}\n{}", self.tui.debug_dump());
    }

    pub fn shows(&mut self, text: &str) -> bool {
        squash(&self.tui.frame().text()).contains(&squash(text))
    }

    pub fn settle(&mut self) {
        let _ = self.tui.wait_for_idle(QUIET, Duration::from_secs(3));
    }

    pub fn press(&mut self, bytes: impl AsRef<[u8]>) {
        self.tui.send(bytes).expect("send input");
        self.settle();
    }

    pub fn type_slowly(&mut self, text: &str) {
        for ch in text.chars() {
            self.tui.send(keys::key::ch(ch)).expect("type");
            std::thread::sleep(Duration::from_millis(35));
            self.tui.pump();
        }
        self.settle();
    }

    pub fn paste(&mut self, text: &str) {
        self.tui.paste(text).expect("paste");
        self.settle();
    }

    pub fn choose_trust(&mut self, key: &str) {
        self.expect("the trust question before a choice", |frame| {
            frame.text().to_lowercase().contains("trust")
        });
        std::thread::sleep(Duration::from_millis(650));
        self.press(key);
        if key == "3" {
            return;
        }
        self.expect("the trust question to close", |frame| {
            !squash(&frame.text()).contains("Trustthis") && trust_choice(frame, '1').is_none()
        });
        self.settle();
    }

    pub fn submit(&mut self, text: &str) {
        self.paste(text);
        std::thread::sleep(Duration::from_millis(150));
        self.press(keys::key::enter());
    }

    pub fn await_turn(&mut self, marker: &str) -> String {
        let deadline = Instant::now() + ci_scaled(WAIT);
        while self.sandbox.provider.turns_with(marker) == 0 {
            assert!(
                Instant::now() < deadline,
                "{marker:?} was never sent\n{}",
                self.tui.debug_dump()
            );
            self.tui.pump();
            std::thread::sleep(Duration::from_millis(40));
        }
        self.sandbox.provider.last_prompt()
    }

    pub fn resize(&mut self, (cols, rows): (u16, u16)) {
        self.tui.resize(rows, cols).expect("resize");
        self.settle();
    }

    pub fn click(&mut self, (row, col): (u16, u16)) {
        self.press(keys::mouse::click(row, col));
    }

    pub fn quit(&mut self) {
        self.press(keys::key::ctrl('u'));
        self.type_slowly("/quit");
        self.tui.send(keys::key::enter()).expect("run /quit");
        let code = self.tui.wait_for_exit(WAIT);
        assert_eq!(
            code,
            Some(0),
            "/quit did not exit cleanly\n{}",
            self.tui.debug_dump()
        );
    }
}
