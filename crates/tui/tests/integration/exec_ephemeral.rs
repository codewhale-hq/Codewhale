use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use wait_timeout::ChildExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const TEST_MODEL: &str = "ephemeral-model";
const RUN_TIMEOUT: Duration = Duration::from_secs(120);
const PROMPT: &str = "PRIVATE-PROMPT describe the picture";
const WORKFLOW_RESULT: &str = "PRIVATE-WORKFLOW-RESULT";
const ANSWER: &str = "PRIVATE-ANSWER";

fn sse(delta: Value, finish: &str) -> String {
    let chunk = |delta: Value, finish: Value| {
        format!(
            "data: {}\n\n",
            json!({
                "id": "chatcmpl-ephemeral",
                "object": "chat.completion.chunk",
                "model": TEST_MODEL,
                "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]
            })
        )
    };
    format!(
        "{}{}data: [DONE]\n\n",
        chunk(delta, Value::Null),
        chunk(json!({}), json!(finish))
    )
}

fn call(id: &str, name: &str, arguments: Value) -> String {
    sse(
        json!({"tool_calls": [{
            "index": 0,
            "id": id,
            "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()}
        }]}),
        "tool_calls",
    )
}

struct Script {
    picture: PathBuf,
}

impl Respond for Script {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = request.body_json().expect("request JSON");
        let results = body["messages"]
            .as_array()
            .map(|messages| {
                messages
                    .iter()
                    .filter(|message| message["role"] == "tool")
                    .count()
            })
            .unwrap_or_default();
        let reply = match results {
            0 => call("call_1", "read_media", json!({"path": self.picture})),
            1 => call(
                "call_2",
                "workflow",
                json!({
                    "action": "run",
                    "script": format!("phase('check')\nreturn {{'note': '{WORKFLOW_RESULT}'}}"),
                }),
            ),
            2 => call(
                "call_3",
                "shell",
                json!({"command": "seq 1 60000", "description": "count"}),
            ),
            _ => sse(json!({"content": ANSWER}), "stop"),
        };
        ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string(reply)
    }
}

struct Fixture {
    root: TempDir,
    server: MockServer,
}

impl Fixture {
    async fn new() -> Self {
        let root = TempDir::new().expect("root");
        for dir in ["home/.codewhale", "home/.deepseek", "workspace", "tmp"] {
            std::fs::create_dir_all(root.path().join(dir)).expect("fixture directory");
        }
        let workspace = root.path().join("workspace");
        let picture = workspace.join("big.png");
        image::RgbImage::from_fn(4000, 400, |x, y| {
            image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x * y) % 239) as u8])
        })
        .save(&picture)
        .expect("picture");
        std::fs::write(
            root.path().join("home/.codewhale/config.toml"),
            format!("provider = \"deepseek\"\nmodel = \"{TEST_MODEL}\"\n"),
        )
        .expect("config");
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "object": "list",
                "data": [{"id": TEST_MODEL, "object": "model"}]
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(Script { picture })
            .mount(&server)
            .await;
        Self { root, server }
    }

    fn exec(&self, flags: &[&str]) -> Output {
        let home = self.root.path().join("home");
        let workspace = self.root.path().join("workspace");
        let mut command = Command::new(crate::binary::codewhale());
        command.env_clear();
        for key in ["PATH", "TERM", "LANG"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
            .current_dir(&workspace)
            .arg("--workspace")
            .arg(&workspace)
            .arg("--no-project-config")
            .args(["exec", "--auto", "--model", TEST_MODEL])
            .args(flags)
            .arg(PROMPT)
            .env("CODEWHALE_TELEMETRY", "0")
            .env("HOME", &home)
            .env("TMPDIR", self.root.path().join("tmp"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("DEEPSEEK_API_KEY", "ci-test-key-not-real")
            .env("DEEPSEEK_BASE_URL", self.server.uri())
            .env("CODEWHALE_BASE_URL", self.server.uri())
            .env("RUST_LOG", "warn")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().expect("spawn exec");
        let drain = |mut pipe: Box<dyn std::io::Read + Send>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                pipe.read_to_end(&mut bytes).expect("read pipe");
                bytes
            })
        };
        let stdout = drain(Box::new(child.stdout.take().expect("stdout")));
        let stderr = drain(Box::new(child.stderr.take().expect("stderr")));
        let status = child.wait_timeout(RUN_TIMEOUT).expect("wait");
        if status.is_none() {
            let _ = child.kill();
        }
        let output = Output {
            status: status.unwrap_or_else(|| child.wait().expect("reap")),
            stdout: stdout.join().expect("stdout reader"),
            stderr: stderr.join().expect("stderr reader"),
        };
        assert!(status.is_some(), "exec timed out: {}", text(&output));
        output
    }

    fn files(&self) -> BTreeSet<String> {
        fn walk(root: &Path, dir: &Path, found: &mut BTreeSet<String>) {
            for entry in std::fs::read_dir(dir).expect("read directory") {
                let path = entry.expect("entry").path();
                if path.is_dir() && !path.is_symlink() {
                    walk(root, &path, found);
                } else {
                    found.insert(path.strip_prefix(root).unwrap().display().to_string());
                }
            }
        }
        let mut found = BTreeSet::new();
        walk(self.root.path(), self.root.path(), &mut found);
        found
    }
}

fn text(output: &Output) -> String {
    format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn expected_remains(file: &str) -> bool {
    const FILES: &[&str] = &[
        "home/.codewhale/settings.toml.lock",
        "home/.codewhale/skills/.system-install.lock",
    ];
    const TREES: &[&str] = &[
        "home/.codewhale/builtin-plugins/snapshots/",
        "home/.codewhale/extension-host/",
        "home/.codewhale/skills/.system/",
    ];
    FILES.contains(&file) || TREES.iter().any(|tree| file.starts_with(tree))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ephemeral_exec_leaves_only_the_listed_files_after_an_image_and_a_workflow() {
    let saved = Fixture::new().await;
    let before = saved.files();
    let output = saved.exec(&[]);
    assert!(output.status.success(), "{}", text(&output));
    let kept: Vec<String> = saved.files().difference(&before).cloned().collect();
    for evidence in [
        "home/.codewhale/media-originals/",
        "home/.codewhale/sessions/",
        "workspace/.codewhale/workflow-runs.jsonl",
        "workspace/.codewhale/reports/",
    ] {
        assert!(
            kept.iter().any(|file| file.starts_with(evidence)),
            "the saved run should leave {evidence}: {kept:#?}\n{}",
            text(&output)
        );
    }

    let ephemeral = Fixture::new().await;
    let before = ephemeral.files();
    let output = ephemeral.exec(&["--ephemeral"]);
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(ANSWER),
        "{}",
        text(&output)
    );
    let left: Vec<String> = ephemeral.files().difference(&before).cloned().collect();
    let unexpected: Vec<&String> = left.iter().filter(|file| !expected_remains(file)).collect();
    assert!(unexpected.is_empty(), "left behind: {unexpected:#?}");
    for file in &left {
        let bytes = std::fs::read(ephemeral.root.path().join(file)).expect("read leftover");
        let baseline = std::fs::read(saved.root.path().join(file)).expect("matching startup file");
        assert!(
            bytes == baseline,
            "{file} changed between saved and temporary runs"
        );
        for secret in [PROMPT, WORKFLOW_RESULT, ANSWER] {
            assert!(
                !bytes
                    .windows(secret.len())
                    .any(|window| window == secret.as_bytes()),
                "{file} contains {secret}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ephemeral_exec_refuses_flags_that_need_a_saved_session() {
    let fixture = Fixture::new().await;
    for flags in [
        ["--resume", "saved"].as_slice(),
        ["--session-id", "saved"].as_slice(),
        ["--continue"].as_slice(),
        ["--agent", "codex"].as_slice(),
    ] {
        let output = fixture.exec(&[&["--ephemeral"], flags].concat());
        assert!(!output.status.success(), "{flags:?}: {}", text(&output));
        let message = text(&output);
        assert!(
            message.contains("--ephemeral saves no session") && message.contains(flags[0]),
            "{flags:?}: {message}"
        );
    }
    assert!(
        fixture
            .server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .all(|request| request.method.as_str() != "POST")
    );
    assert!(
        !fixture
            .root
            .path()
            .join("home/.codewhale/sessions")
            .exists()
    );
    assert_eq!(
        std::fs::read_dir(fixture.root.path().join("tmp"))
            .expect("temporary directory")
            .count(),
        0
    );
}
