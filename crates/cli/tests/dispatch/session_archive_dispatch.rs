#![cfg(unix)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

const SESSION: &str = "aaaaaaaa-0000-4000-8000-000000000001";

struct Home {
    root: TempDir,
}

impl Home {
    fn new() -> Self {
        let root = TempDir::new().expect("home");
        std::fs::create_dir_all(root.path().join("workspace")).expect("workspace");
        std::fs::create_dir_all(root.path().join("state/sessions")).expect("sessions");
        Self { root }
    }

    fn sessions(&self) -> PathBuf {
        self.root.path().join("state/sessions")
    }

    fn workspace(&self) -> PathBuf {
        self.root.path().join("workspace")
    }

    fn save(&self, id: &str) {
        let at = "2026-12-01T00:00:00Z";
        let session = json!({
            "schema_version": 2,
            "metadata": {
                "id": id, "title": "Saved", "created_at": at, "updated_at": at,
                "message_count": 2, "total_tokens": 1, "model": "deepseek-chat",
                "workspace": self.workspace()
            },
            "messages": [
                { "role": "user", "content": [{ "type": "text", "text": "héllo 🐋" }] },
                { "role": "assistant", "content": [{ "type": "text", "text": "hi" }] }
            ],
            "system_prompt": null
        });
        std::fs::write(
            self.sessions().join(format!("{id}.json")),
            session.to_string(),
        )
        .expect("session");
    }

    fn run(&self, args: &[&str], stdin: &str) -> Output {
        let binary = std::env::var_os("CARGO_BIN_EXE_codewhale")
            .map(PathBuf::from)
            .or_else(|| option_env!("CARGO_BIN_EXE_codewhale").map(PathBuf::from))
            .expect("codewhale binary");
        let mut child = Command::new(binary)
            .env_clear()
            .env("HOME", self.root.path())
            .env("CODEWHALE_HOME", self.root.path().join("state"))
            .env("CODEWHALE_SECRET_BACKEND", "file")
            .env("CODEWHALE_NO_UPDATE_CHECK", "1")
            .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
            .env("CODEWHALE_TELEMETRY", "0")
            .env("LANG", "en_US.UTF-8")
            .env("NO_COLOR", "1")
            .current_dir(self.workspace())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run codewhale");
        let _ = child
            .stdin
            .take()
            .expect("stdin")
            .write_all(stdin.as_bytes());
        child.wait_with_output().expect("output")
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn json_output(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            stderr(output)
        )
    })
}

fn session_files(home: &Home) -> usize {
    std::fs::read_dir(home.sessions())
        .expect("sessions")
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .filter(|entry| {
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with("session_boot")
        })
        .count()
}

fn assert_input_error(receipt: &Value, output: &Output) {
    assert_eq!(receipt["termination_reason"], "input_error", "{receipt}");
    assert_eq!(receipt["error_category"], "invalid_input", "{receipt}");
    assert!(!output.status.success());
}

#[test]
fn correctable_exec_input_is_an_input_error_in_both_json_formats() {
    let home = Home::new();
    let write = |name: &str, bytes: &[u8]| {
        std::fs::write(home.workspace().join(name), bytes).expect("prompt file");
    };
    write("empty.txt", b" \n");
    write("binary.txt", &[0xff, 0xfe, 0x00]);
    let cases: &[&[&str]] = &[
        &["--prompt-file", "missing.txt"],
        &["--prompt-file", "."],
        &["--prompt-file", "empty.txt"],
        &["--prompt-file", "binary.txt"],
        &[],
        &["--no-such-option", "hello"],
        &["--max-turns", "0", "hello"],
        &["--json-schema", "{", "hello"],
        &["--add-dir", "missing-folder", "hello"],
        &["--resume", "no-such-session", "hello"],
        &["--resume", "../escape", "hello"],
    ];
    for case in cases {
        let args = [&["exec", "--json"], *case].concat();
        let output = home.run(&args, "");
        let receipt = json_output(&output);
        assert_input_error(&receipt, &output);
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["success"], false);
        assert!(!receipt["error"].as_str().expect("error").is_empty());

        let args = [&["exec", "--output-format", "stream-json"], *case].concat();
        let output = home.run(&args, "");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let events: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).expect("one JSON object per line"))
            .collect();
        let error = events.last().unwrap_or_else(|| {
            panic!("no event for {case:?}: {}", stderr(&output));
        });
        assert_eq!(error["type"], "error");
        assert_eq!(error["schema"], "codewhale.exec-stream");
        assert_input_error(error, &output);
    }
}

#[test]
fn resume_and_fork_without_a_terminal_name_the_command_that_was_run() {
    let home = Home::new();
    home.save(SESSION);
    for (args, example) in [
        (&["resume", SESSION][..], "codewhale exec --resume"),
        (&["resume", "aaaaaaaa"][..], "codewhale exec --resume"),
        (&["resume", "--last"][..], "codewhale exec --continue"),
        (&["fork", SESSION][..], "| codewhale fork"),
        (&["fork", "aaaaaaaa"][..], "| codewhale fork"),
        (&["fork", "--last"][..], "| codewhale fork"),
    ] {
        let output = home.run(args, "");
        let text = stderr(&output);
        assert!(!output.status.success());
        assert!(
            text.contains(&format!(
                "codewhale {} needs an interactive terminal",
                args[0]
            )),
            "{args:?}: {text}"
        );
        assert!(text.contains(example), "{args:?}: {text}");
        assert!(!text.contains("exec prompt from stdin"), "{args:?}: {text}");
        assert_eq!(session_files(&home), 1, "{args:?} must not leave a copy");
    }
    home.save("aaaaaaaa-0000-4000-8000-000000000002");
    for command in ["resume", "fork"] {
        for selector in [
            "no-such-session",
            "aaaaaaaa",
            "../missing",
            "aaaaaaaa-0000-4000-8000-000000000003",
        ] {
            let output = home.run(&[command, selector], "");
            let text = stderr(&output);
            assert!(!output.status.success());
            assert!(text.contains("could not load session"), "{command}: {text}");
            assert!(!text.contains("interactive terminal"), "{text}");
            assert_eq!(session_files(&home), 2);
        }
    }
}

#[test]
fn an_exported_session_imports_into_another_home() {
    let source = Home::new();
    let target = Home::new();
    source.save(SESSION);
    let archive = source.root.path().join("backup.tar.xz");
    let archive = archive.to_str().expect("path");
    let output = source.run(&["sessions", "export", "aaaaaaaa", "-o", archive], "");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(text.contains("Data files: 2 + manifest."), "{text}");
    assert!(text.contains("codewhale sessions import"), "{text}");

    let import = |extra: &[&str]| {
        let args = [&["sessions", "import", archive, "--json"], extra].concat();
        target.run(&args, "")
    };
    let restored = json_output(&import(&[]));
    assert_eq!(restored["status"], "restored");
    assert_eq!(restored["session_id"], SESSION);
    assert_eq!(restored["messages"], 2);
    assert_eq!(json_output(&import(&[]))["status"], "already_exists");
    assert_eq!(json_output(&import(&["--copy"]))["status"], "copied");
    assert_eq!(session_files(&target), 2);

    let path = target.sessions().join(format!("{SESSION}.json"));
    edit_title(&path);
    let before = std::fs::read(&path).expect("session");
    let refused = import(&[]);
    let failure = json_output(&refused);
    assert!(!refused.status.success());
    assert_eq!(failure["error_code"], "session_exists");
    assert_eq!(failure["error_category"], "invalid_input");
    assert_eq!(std::fs::read(&path).expect("session"), before);
}

fn edit_title(path: &Path) {
    let mut session: Value =
        serde_json::from_slice(&std::fs::read(path).expect("session")).expect("session JSON");
    session["metadata"]["title"] = "Changed here".into();
    std::fs::write(path, session.to_string()).expect("session");
}
