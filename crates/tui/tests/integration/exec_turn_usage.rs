//! End-to-end shape lock for the per-model-call `turn_usage` event on the
//! `codewhale exec --output-format stream-json` stream (#52 / FINISH-0.9.4).
//!
//! A `wiremock` OpenAI-compatible endpoint stands in for the provider. Two
//! cases pin the contract:
//!
//! - usage reported by the provider -> exactly one `turn_usage` event per
//!   model call, carrying the reported input/output/reasoning/cache fields,
//!   and the pre-existing event sequence (`content` … `metadata` → `done`)
//!   is unchanged for existing consumers;
//! - usage absent from the provider stream -> no `turn_usage` event at all
//!   (honest absence, never fabricated zeros-as-data).

#![cfg(unix)]

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use wait_timeout::ChildExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TEST_MODEL: &str = "turn-usage-model";
const RUN_TIMEOUT: Duration = Duration::from_secs(60);

fn sse_chunk(value: Value) -> String {
    format!(
        "data: {}\n\n",
        serde_json::to_string(&value).expect("SSE JSON")
    )
}

/// Final-answer SSE whose closing chunk reports usage with reasoning and
/// DeepSeek-style prompt-cache fields.
fn answer_sse_with_usage(answer: &str) -> String {
    [
        sse_chunk(json!({
            "id": "chatcmpl-usage",
            "object": "chat.completion.chunk",
            "model": TEST_MODEL,
            "choices": [{"index": 0, "delta": {"content": answer}, "finish_reason": null}]
        })),
        sse_chunk(json!({
            "id": "chatcmpl-usage",
            "object": "chat.completion.chunk",
            "model": TEST_MODEL,
            "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
            "usage": {
                "prompt_tokens": 20,
                "completion_tokens": 8,
                "total_tokens": 28,
                "completion_tokens_details": {"reasoning_tokens": 5},
                "prompt_cache_hit_tokens": 12,
                "prompt_cache_miss_tokens": 8
            }
        })),
        "data: [DONE]\n\n".to_string(),
    ]
    .join("")
}

/// Final-answer SSE whose provider never reports usage.
fn answer_sse_without_usage(answer: &str) -> String {
    [
        sse_chunk(json!({
            "id": "chatcmpl-no-usage",
            "object": "chat.completion.chunk",
            "model": TEST_MODEL,
            "choices": [{"index": 0, "delta": {"content": answer}, "finish_reason": null}]
        })),
        sse_chunk(json!({
            "id": "chatcmpl-no-usage",
            "object": "chat.completion.chunk",
            "model": TEST_MODEL,
            "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]
        })),
        "data: [DONE]\n\n".to_string(),
    ]
    .join("")
}

fn sse_response(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .insert_header("cache-control", "no-cache")
        .set_body_string(body)
}

fn json_response(value: Value) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "application/json")
        .set_body_json(value)
}

async fn start_mock_llm(answer_sse: String) -> MockServer {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(json_response(json!({
            "object": "list",
            "data": [{ "id": TEST_MODEL, "object": "model" }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(answer_sse))
        .mount(&server)
        .await;

    server
}

fn preserve_host_env(command: &mut Command) {
    command.env_clear().env("CODEWHALE_TELEMETRY", "0");
    for key in [
        "PATH",
        "PATHEXT",
        "SystemRoot",
        "SystemDrive",
        "WINDIR",
        "COMSPEC",
        "TEMP",
        "TMP",
        "TERM",
        "COLORTERM",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
}

fn run_exec_stream_json(server: &MockServer) -> Vec<Value> {
    let stdout = run_exec(
        server,
        &[
            "--auto",
            "--model",
            TEST_MODEL,
            "--output-format",
            "stream-json",
            "answer briefly",
        ],
    );
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|err| {
                panic!("stream-json line should parse: {err}\nline: {line}\nstdout:\n{stdout}")
            })
        })
        .collect()
}

/// Run `codewhale exec <exec_args>` against `server` and return stdout.
fn run_exec(server: &MockServer, exec_args: &[&str]) -> String {
    let (success, stdout, stderr) = run_exec_unchecked(server, exec_args);
    assert!(
        success,
        "codewhale exec failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    stdout
}

/// Run `codewhale exec <exec_args>` and return whether it exited
/// successfully, its stdout and its stderr.
fn run_exec_unchecked(server: &MockServer, exec_args: &[&str]) -> (bool, String, String) {
    run_exec_in_home(server, exec_args, |_| {})
}

/// [`run_exec_unchecked`] with a hook that prepares the isolated `$HOME`
/// before the run, e.g. to install an MCP config.
fn run_exec_in_home(
    server: &MockServer,
    exec_args: &[&str],
    prepare_home: impl FnOnce(&std::path::Path),
) -> (bool, String, String) {
    run_exec_with_stdin(server, exec_args, prepare_home, None)
}

/// [`run_exec_in_home`] that optionally pipes `stdin` into the child.
fn run_exec_with_stdin(
    server: &MockServer,
    exec_args: &[&str],
    prepare_home: impl FnOnce(&std::path::Path),
    stdin: Option<Vec<u8>>,
) -> (bool, String, String) {
    let workspace = TempDir::new().expect("workspace tempdir");
    let home = TempDir::new().expect("home tempdir");

    let mut command = Command::new(crate::binary::codewhale());
    preserve_host_env(&mut command);
    command
        .current_dir(workspace.path())
        .arg("--workspace")
        .arg(workspace.path())
        .arg("--no-project-config")
        .arg("exec")
        .args(exec_args)
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_DATA_HOME", home.path().join(".local").join("share"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env(
            "CODEWHALE_CONFIG_PATH",
            home.path().join(".codewhale").join("config.toml"),
        )
        .env(
            "DEEPSEEK_CONFIG_PATH",
            home.path().join(".deepseek").join("config.toml"),
        )
        .env("DEEPSEEK_API_KEY", "ci-test-key-not-real")
        .env("DEEPSEEK_BASE_URL", server.uri())
        .env("CODEWHALE_BASE_URL", server.uri())
        .env("DEEPSEEK_MODEL", TEST_MODEL)
        .env("CODEWHALE_MODEL", TEST_MODEL)
        .env("RUST_LOG", "warn")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    std::fs::create_dir_all(home.path().join(".codewhale")).expect("create codewhale config dir");
    std::fs::create_dir_all(home.path().join(".deepseek")).expect("create deepseek config dir");
    prepare_home(home.path());

    run_with_timeout(command, stdin)
}

fn run_with_timeout(mut command: Command, stdin: Option<Vec<u8>>) -> (bool, String, String) {
    if stdin.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().expect("spawn codewhale exec");
    let stdin_writer = stdin.map(|bytes| {
        let mut pipe = child.stdin.take().expect("stdin pipe");
        std::thread::spawn(move || {
            use std::io::Write;
            // The child may exit without reading; a broken pipe is fine.
            let _ = pipe.write_all(&bytes);
        })
    });
    let stdout_reader = read_pipe_in_background(child.stdout.take().expect("stdout pipe"));
    let stderr_reader = read_pipe_in_background(child.stderr.take().expect("stderr pipe"));

    let status = match child.wait_timeout(RUN_TIMEOUT).expect("wait for codewhale") {
        Some(status) => status,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            let stdout = join_pipe_reader(stdout_reader, "stdout");
            let stderr = join_pipe_reader(stderr_reader, "stderr");
            panic!(
                "codewhale exec timed out after {RUN_TIMEOUT:?}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&stderr)
            );
        }
    };

    if let Some(writer) = stdin_writer {
        writer.join().expect("stdin writer thread");
    }
    let stdout = join_pipe_reader(stdout_reader, "stdout");
    let stderr = join_pipe_reader(stderr_reader, "stderr");
    (
        status.success(),
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn go_exec_selects_and_resumes_its_exact_connection_across_processes() {
    let go = MockServer::start().await;
    let other = MockServer::start().await;
    let base = format!("{}/inference/go/v1", go.uri());
    let chat = format!("{}/inference/go/openai/v1", go.uri());
    Mock::given(method("GET")).and(path("/inference/go/v1/models"))
        .and(wiremock::matchers::header("authorization", "Bearer local-go-fixture"))
        .respond_with(json_response(json!({"data":[{"id":"step-5","type":"chat","api":{"chat-completions":{"base_url":chat}},"capabilities":{"tools":{"supported":true}}}]})))
        .mount(&go).await;
    Mock::given(method("POST"))
        .and(path("/inference/go/openai/v1/chat/completions"))
        .and(wiremock::matchers::body_partial_json(
            json!({"model":"step-5"}),
        ))
        .respond_with(sse_response(
            answer_sse_with_usage("tide").replace(TEST_MODEL, "step-5"),
        ))
        .mount(&go)
        .await;
    let home = TempDir::new().unwrap();
    let workspace = TempDir::new().unwrap();
    let config_dir = home.path().join(".codewhale");
    std::fs::create_dir(&config_dir).unwrap();
    let config_path = config_dir.join("config.toml");
    std::fs::write(&config_path, format!(
        "provider = \"opencode-go\"\n[providers.opencode_go]\napi_key_env = \"OPENCODE_GO_API_KEY\"\nbase_url = {base:?}\nmodel = \"deepseek-v4-pro\"\n[providers.duplicate]\nkind = \"openai-compatible\"\nbase_url = \"{}/v1\"\nmodel = \"step-5\"\nauth_mode = \"none\"\n", other.uri()
    )).unwrap();
    let run = |args: &[&str], key: &str| {
        let mut command = Command::new(crate::binary::codewhale());
        preserve_host_env(&mut command);
        command
            .current_dir(workspace.path())
            .arg("--workspace")
            .arg(workspace.path())
            .arg("--no-project-config")
            .args(args)
            .env("CODEWHALE_HOME", &config_dir)
            .env("CODEWHALE_CONFIG_PATH", &config_path)
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env("XDG_CACHE_HOME", home.path().join(".cache"))
            .env("XDG_DATA_HOME", home.path().join(".local/share"))
            .env("OPENCODE_GO_API_KEY", key)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        run_with_timeout(command, None)
    };
    let (ok, out, err) = run(
        &["models", "--update", "--provider", "opencode-go"],
        "local-go-fixture",
    );
    assert!(ok, "{out}\n{err}");
    let (ok, out, err) = run(
        &[
            "exec",
            "--model",
            "step-5",
            "--output-format",
            "stream-json",
            "report the tide",
        ],
        "local-go-fixture",
    );
    assert!(ok, "{out}\n{err}");
    let metadata = out
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|event| event["type"] == "metadata")
        .unwrap();
    assert_eq!(metadata["meta"]["provider"], "opencode-go");
    let saved = out
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|event| event["saved_session_id"].as_str().map(str::to_owned))
        .unwrap();
    let session = saved.as_str();
    let resume = [
        "exec",
        "--resume",
        session,
        "--output-format",
        "stream-json",
        "report the tide again",
    ];
    let (ok, out, err) = run(&resume, "local-go-fixture");
    assert!(ok, "{out}\n{err}");
    let requests = go.received_requests().await.unwrap();
    let sessions: Vec<_> = requests
        .iter()
        .filter(|r| r.method.as_str() == "POST")
        .map(|r| {
            r.headers
                .get("x-opencode-session")
                .unwrap()
                .to_str()
                .unwrap()
        })
        .collect();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0], sessions[1]);
    let (ok, out, err) = run(&resume, "rotated-go-fixture");
    assert!(!ok, "{out}\n{err}");
    assert_eq!(go.received_requests().await.unwrap().len(), requests.len());
    assert!(other.received_requests().await.unwrap().is_empty());
    let (ok, out, err) = run(
        &[
            "exec",
            "--provider",
            "opencode-go",
            "--model",
            "step-5",
            "--output-format",
            "stream-json",
            "report the tide explicitly",
        ],
        "local-go-fixture",
    );
    assert!(ok, "{out}\n{err}");
    assert_eq!(
        go.received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.method.as_str() == "POST")
            .count(),
        3
    );
    let task = workspace.path().join("mission.json");
    std::fs::write(
        &task,
        serde_json::to_vec(&json!({
            "name": "Go validation",
            "tasks": [{
                "id": "step-task",
                "name": "Review",
                "instructions": "Read the fixture",
                "worker": {"provider": "opencode-go", "model": "step-5"}
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let before = go.received_requests().await.unwrap().len();
    let (ok, out, err) = run(
        &[
            "--provider",
            "opencode-go",
            "--model",
            "step-5",
            "fleet",
            "run",
            task.to_str().unwrap(),
            "--check",
        ],
        "local-go-fixture",
    );
    assert!(ok, "{out}\n{err}");
    assert!(out.contains("Fleet spec ok"), "{out}");
    let after = go.received_requests().await.unwrap();
    assert_eq!(after.len(), before + 1);
    assert_eq!(after[before].method.as_str(), "GET");
    assert!(!workspace.path().join(".codewhale/fleet.jsonl").exists());
    assert!(other.received_requests().await.unwrap().is_empty());
}

fn read_pipe_in_background<R>(mut reader: R) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>>
where
    R: Read + Send + 'static,
{
    std::thread::spawn(move || {
        let mut output = Vec::new();
        reader.read_to_end(&mut output).map(|_| output)
    })
}

fn join_pipe_reader(
    handle: std::thread::JoinHandle<std::io::Result<Vec<u8>>>,
    stream_name: &str,
) -> Vec<u8> {
    handle
        .join()
        .unwrap_or_else(|_| panic!("{stream_name} reader thread panicked"))
        .unwrap_or_else(|err| panic!("failed to read {stream_name}: {err}"))
}

fn events_of_type<'a>(events: &'a [Value], event_type: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event.get("type").and_then(Value::as_str) == Some(event_type))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn turn_usage_event_is_emitted_with_reported_fields_and_stream_contract_holds() {
    let server = start_mock_llm(answer_sse_with_usage("done in one step")).await;
    let events = run_exec_stream_json(&server);

    // Every event carries the stream schema envelope.
    for event in &events {
        assert_eq!(event["schema"], "codewhale.exec-stream");
        assert_eq!(event["schema_version"], 1);
    }

    // Exactly one per-call usage receipt, numbered from 1.
    let usage_events = events_of_type(&events, "turn_usage");
    assert_eq!(
        usage_events.len(),
        1,
        "expected one turn_usage event: {events:#?}"
    );
    let usage = usage_events[0];
    assert_eq!(usage["turn"], 1);
    assert_eq!(usage["input_tokens"], 20);
    assert_eq!(usage["output_tokens"], 8);
    assert_eq!(usage["reasoning_tokens"], 5);
    assert_eq!(usage["prompt_cache_hit_tokens"], 12);
    assert_eq!(usage["prompt_cache_miss_tokens"], 8);
    assert!(
        usage["duration_ms"].as_u64().is_some(),
        "duration_ms must be a non-negative integer: {usage}"
    );
    // Fields the provider did not report are omitted, not zero-filled.
    let usage_object = usage.as_object().expect("turn_usage object");
    for absent in ["prompt_cache_write_tokens", "reasoning_replay_tokens"] {
        assert!(
            !usage_object.contains_key(absent),
            "{absent} must be omitted when unreported: {usage}"
        );
    }

    // The usage receipt lands after the model output it accounts for and
    // before the terminal receipts.
    let types: Vec<&str> = events
        .iter()
        .filter_map(|event| event.get("type").and_then(Value::as_str))
        .collect();
    let content_pos = types.iter().position(|t| *t == "content");
    let usage_pos = types.iter().position(|t| *t == "turn_usage");
    assert!(
        content_pos.is_some_and(|c| usage_pos.is_some_and(|u| c < u)),
        "turn_usage must follow the content it accounts for: {types:?}"
    );

    // Existing consumers' terminal contract is unchanged: `metadata`
    // immediately precedes exactly one trailing `done`.
    assert_eq!(types.last(), Some(&"done"), "stream must end with done");
    assert_eq!(
        types.get(types.len() - 2),
        Some(&"metadata"),
        "metadata must immediately precede done: {types:?}"
    );
    assert_eq!(
        events_of_type(&events, "done").len(),
        1,
        "exactly one done event"
    );
    let metadata = events_of_type(&events, "metadata");
    assert_eq!(metadata.len(), 1, "exactly one metadata event");
    // The terminal receipt still carries the cumulative usage.
    assert_eq!(metadata[0]["meta"]["input_tokens"], 20);
    assert_eq!(metadata[0]["meta"]["output_tokens"], 8);
    assert_eq!(metadata[0]["meta"]["reasoning_tokens"], 5);
    assert_eq!(metadata[0]["meta"]["usage_status"], "complete");
    assert_eq!(metadata[0]["meta"]["stop_reason"], "provider_no_tool_call");
}

#[tokio::test(flavor = "multi_thread")]
async fn turn_usage_event_is_skipped_when_provider_reports_no_usage() {
    let server = start_mock_llm(answer_sse_without_usage("quiet answer")).await;
    let events = run_exec_stream_json(&server);

    assert!(
        events_of_type(&events, "turn_usage").is_empty(),
        "no turn_usage event without provider-reported usage: {events:#?}"
    );

    // The rest of the stream contract still holds.
    let types: Vec<&str> = events
        .iter()
        .filter_map(|event| event.get("type").and_then(Value::as_str))
        .collect();
    assert!(types.contains(&"content"), "content missing: {types:?}");
    assert_eq!(types.last(), Some(&"done"), "stream must end with done");
    assert_eq!(types.get(types.len() - 2), Some(&"metadata"));

    let meta = &events_of_type(&events, "metadata")[0]["meta"];
    assert_eq!(meta["usage_status"], "unreported", "{meta}");
    for absent in ["input_tokens", "output_tokens"] {
        assert!(
            meta.get(absent).is_none(),
            "{absent} must be omitted when unreported: {meta}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_exec_json_receipt_reports_success_and_usage() {
    let server = start_mock_llm(answer_sse_with_usage("pong")).await;
    let json_stdout = run_exec(
        &server,
        &["--json", "--model", TEST_MODEL, "answer briefly"],
    );
    let receipt: Value = serde_json::from_str(&json_stdout)
        .unwrap_or_else(|err| panic!("--json receipt should parse: {err}\n{json_stdout}"));
    assert_eq!(receipt["mode"], "agent", "{receipt}");
    assert_eq!(receipt["success"], true, "{receipt}");
    assert_eq!(receipt["status"], "completed", "{receipt}");
    assert_eq!(receipt["usage"]["input_tokens"], 20, "{receipt}");
    assert_eq!(receipt["usage"]["output_tokens"], 8, "{receipt}");
    assert_eq!(receipt["usage_status"], "complete", "{receipt}");
    assert!(
        receipt["agents"].as_array().is_some_and(Vec::is_empty),
        "{receipt}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_writes_a_failed_receipt_when_it_fails_before_the_turn() {
    let server = start_mock_llm(answer_sse_with_usage("pong")).await;
    let missing = "/codewhale-exec-receipt-missing-add-dir";

    let (success, stdout, stderr) = run_exec_unchecked(
        &server,
        &["--json", "--add-dir", missing, "--model", TEST_MODEL, "hi"],
    );
    assert!(!success, "stdout:\n{stdout}\nstderr:\n{stderr}");
    let receipt: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|err| panic!("--json receipt should parse: {err}\n{stdout}\n{stderr}"));
    assert_eq!(receipt["success"], false, "{receipt}");
    assert_eq!(receipt["status"], "failed", "{receipt}");
    assert!(receipt["usage"].is_null(), "{receipt}");
    assert_eq!(receipt["usage_status"], "unreported", "{receipt}");
    assert!(
        receipt["error"]
            .as_str()
            .is_some_and(|error| error.contains("--add-dir")),
        "{receipt}"
    );

    let (success, stdout, stderr) = run_exec_unchecked(
        &server,
        &[
            "--output-format",
            "stream-json",
            "--add-dir",
            missing,
            "--model",
            TEST_MODEL,
            "hi",
        ],
    );
    assert!(!success, "stdout:\n{stdout}\nstderr:\n{stderr}");
    let event: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|err| panic!("one stream event should parse: {err}\n{stdout}"));
    assert_eq!(event["type"], "error", "{event}");
    assert_eq!(event["schema"], "codewhale.exec-stream", "{event}");
    assert!(chat_bodies(&server).await.is_empty(), "no model call");
}

/// #6510: plain `exec` bypassed the Engine — text mode sent no system prompt,
/// `--json` sent an inline "coding assistant" line — so the output format
/// changed the model's instructions and nothing was logged. Both now run one
/// Engine turn with the one base prompt and no tool catalog, and `--json`
/// keeps its documented one-shot receipt fields.
#[tokio::test(flavor = "multi_thread")]
async fn plain_exec_runs_one_engine_turn_under_one_prompt_authority() {
    let server = start_mock_llm(answer_sse_with_usage("pong")).await;

    let text = run_exec(
        &server,
        &["--no-tools", "--model", TEST_MODEL, "answer briefly"],
    );
    assert_eq!(text.trim(), "pong", "text mode prints the answer: {text}");

    let json_stdout = run_exec(
        &server,
        &[
            "--no-tools",
            "--json",
            "--model",
            TEST_MODEL,
            "answer briefly",
        ],
    );
    let receipt: Value = serde_json::from_str(&json_stdout)
        .unwrap_or_else(|err| panic!("--json receipt should parse: {err}\n{json_stdout}"));
    assert_eq!(receipt["mode"], "one-shot");
    assert_eq!(receipt["model"], TEST_MODEL);
    assert_eq!(receipt["success"], true);
    assert_eq!(receipt["output"], "pong");
    assert_eq!(receipt["usage"]["input_tokens"], 20);
    assert_eq!(receipt["usage"]["output_tokens"], 8);
    assert!(
        receipt["tools"].as_array().is_some_and(Vec::is_empty),
        "{receipt}"
    );

    let bodies = chat_bodies(&server).await;
    assert_eq!(bodies.len(), 2, "one model call per run: {bodies:#?}");
    for body in &bodies {
        let messages = body["messages"].to_string();
        assert!(
            messages.contains("You are Codewhale, an agent with real tools and a real workspace"),
            "both formats must carry the one base prompt: {messages}"
        );
        assert!(
            !messages.contains("You are a coding assistant. Give concise"),
            "the old --json-only instruction must be gone: {messages}"
        );
        assert!(
            body.get("tools")
                .is_none_or(|tools| tools.as_array().is_some_and(Vec::is_empty)),
            "--no-tools offers no tools: {body}"
        );
    }
}

/// Chat-completions bodies the mock received, in order.
async fn chat_bodies(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .expect("request recording")
        .into_iter()
        .filter(|request| request.url.path() == "/v1/chat/completions")
        .map(|request| serde_json::from_slice(&request.body).expect("request body JSON"))
        .collect()
}

/// #6510: a limit is not a tool grant. `--max-turns`, `--disallowed-tools`
/// and `--append-system-prompt` used to put plain exec on the full tool
/// catalog, so `exec --max-turns 1 "hi"` became a tool-using agent.
#[tokio::test(flavor = "multi_thread")]
async fn plain_exec_limits_do_not_grant_tools() {
    let server = start_mock_llm(answer_sse_with_usage("pong")).await;

    for flags in [
        &["--max-turns", "1"][..],
        &["--disallowed-tools", "exec_shell"],
        &["--append-system-prompt", "Be brief."],
    ] {
        let mut args = flags.to_vec();
        args.extend(["--no-tools", "--model", TEST_MODEL, "answer briefly"]);
        let text = run_exec(&server, &args);
        assert_eq!(text.trim(), "pong", "{flags:?}: {text}");
    }

    let bodies = chat_bodies(&server).await;
    assert_eq!(bodies.len(), 3, "one model call per run: {bodies:#?}");
    for body in &bodies {
        assert!(
            body.get("tools")
                .is_none_or(|tools| tools.as_array().is_some_and(Vec::is_empty)),
            "a limit flag must not offer tools: {body}"
        );
    }
}

/// #6510: plain exec now runs on the Engine, so an output-limit stop follows
/// the Engine's one policy: the partial answer is kept, the model is asked to
/// continue, and the run succeeds with the whole answer. The old direct call
/// printed the partial answer and failed.
#[tokio::test(flavor = "multi_thread")]
async fn plain_exec_continues_past_an_output_limit_stop() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(json_response(json!({
            "object": "list",
            "data": [{ "id": TEST_MODEL, "object": "model" }]
        })))
        .mount(&server)
        .await;
    let truncated = [
        sse_chunk(json!({
            "id": "chatcmpl-cut",
            "object": "chat.completion.chunk",
            "model": TEST_MODEL,
            "choices": [{"index": 0, "delta": {"content": "first half"}, "finish_reason": null}]
        })),
        sse_chunk(json!({
            "id": "chatcmpl-cut",
            "object": "chat.completion.chunk",
            "model": TEST_MODEL,
            "choices": [{"index": 0, "delta": {}, "finish_reason": "length"}]
        })),
        "data: [DONE]\n\n".to_string(),
    ]
    .join("");
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(truncated))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(answer_sse_without_usage(" second half")))
        .with_priority(2)
        .mount(&server)
        .await;

    let json_stdout = run_exec(
        &server,
        &[
            "--no-tools",
            "--json",
            "--model",
            TEST_MODEL,
            "answer briefly",
        ],
    );
    let receipt: Value = serde_json::from_str(&json_stdout)
        .unwrap_or_else(|err| panic!("--json receipt should parse: {err}\n{json_stdout}"));
    assert_eq!(receipt["mode"], "one-shot", "{receipt}");
    assert_eq!(receipt["success"], true, "{receipt}");
    let output = receipt["output"].as_str().unwrap_or_default();
    assert!(
        output.contains("first half") && output.contains("second half"),
        "{receipt}"
    );

    let bodies = chat_bodies(&server).await;
    assert_eq!(bodies.len(), 2, "one continuation request: {bodies:#?}");
    assert!(
        bodies[1]["messages"]
            .to_string()
            .contains("stopped generation at its output limit"),
        "the continuation names the truncation: {}",
        bodies[1]["messages"]
    );
}

/// #6510 review: a model that keeps stopping at its output limit must not be
/// re-asked until the turn wall clock. Plain exec caps its continuations at a
/// small default (8 model steps) unless `--max-turns` sets another, ends the
/// run as failed with the partial answer, and never injects the agent wrap-up
/// notices (soft landing, final report) into a one-shot answer.
#[tokio::test(flavor = "multi_thread")]
async fn plain_exec_bounds_output_limit_continuations() {
    let always_truncated = [
        sse_chunk(json!({
            "id": "chatcmpl-cut",
            "object": "chat.completion.chunk",
            "model": TEST_MODEL,
            "choices": [{"index": 0, "delta": {"content": "again"}, "finish_reason": null}]
        })),
        sse_chunk(json!({
            "id": "chatcmpl-cut",
            "object": "chat.completion.chunk",
            "model": TEST_MODEL,
            "choices": [{"index": 0, "delta": {}, "finish_reason": "length"}]
        })),
        "data: [DONE]\n\n".to_string(),
    ]
    .join("");

    for (flags, expected_requests) in [(&[][..], 8usize), (&["--max-turns", "2"][..], 2)] {
        let server = start_mock_llm(always_truncated.clone()).await;
        let mut args = flags.to_vec();
        args.extend([
            "--no-tools",
            "--json",
            "--model",
            TEST_MODEL,
            "answer briefly",
        ]);
        let (success, stdout, stderr) = run_exec_unchecked(&server, &args);
        assert!(
            !success,
            "{flags:?}: a capped run must not exit 0\n{stderr}"
        );
        let receipt: Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|err| panic!("--json receipt should parse: {err}\n{stdout}"));
        assert_eq!(receipt["mode"], "one-shot", "{receipt}");
        assert_eq!(receipt["success"], false, "{receipt}");
        assert!(
            receipt["output"]
                .as_str()
                .is_some_and(|output| output.contains("again")),
            "the partial answer is kept: {receipt}"
        );

        let bodies = chat_bodies(&server).await;
        assert_eq!(bodies.len(), expected_requests, "{flags:?}: {bodies:#?}");
        for body in &bodies {
            let messages = body["messages"].to_string();
            assert!(
                !messages.contains("Step budget soft landing")
                    && !messages.contains("Write your final report now"),
                "{flags:?}: no agent wrap-up notice in a one-shot answer: {messages}"
            );
        }
    }
}

/// SSE for a response that reports `finish_reason: stop` while its usage says
/// the whole requested output allowance was used (#6889). `completion_tokens`
/// echoes the ceiling the request carried, whichever key it used.
fn stop_at_ceiling_response(content: Option<&'static str>) -> impl wiremock::Respond {
    move |request: &wiremock::Request| {
        let body: Value = serde_json::from_slice(&request.body).expect("request body JSON");
        let ceiling = body
            .get("max_tokens")
            .or_else(|| body.get("max_completion_tokens"))
            .and_then(Value::as_u64)
            .expect("the request names an output ceiling");
        let delta = content.map_or_else(|| json!({}), |text| json!({ "content": text }));
        sse_response(
            [
                sse_chunk(json!({
                    "id": "chatcmpl-ceiling",
                    "object": "chat.completion.chunk",
                    "model": TEST_MODEL,
                    "choices": [{"index": 0, "delta": delta, "finish_reason": null}]
                })),
                sse_chunk(json!({
                    "id": "chatcmpl-ceiling",
                    "object": "chat.completion.chunk",
                    "model": TEST_MODEL,
                    "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                    "usage": {
                        "prompt_tokens": 20,
                        "completion_tokens": ceiling,
                        "total_tokens": ceiling + 20
                    }
                })),
                "data: [DONE]\n\n".to_string(),
            ]
            .join(""),
        )
    }
}

/// #6889: a provider can cut a response at the requested ceiling and still
/// report `finish_reason: stop`. Its own usage gives it away: the completion
/// tokens equal the ceiling. That response follows the same policy as a
/// `length` stop, so the partial answer is kept and the model is asked to
/// continue instead of the cut-off answer passing for a finished one.
#[tokio::test(flavor = "multi_thread")]
async fn plain_exec_continues_past_a_stop_that_used_the_whole_output_allowance() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(json_response(json!({
            "object": "list",
            "data": [{ "id": TEST_MODEL, "object": "model" }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(stop_at_ceiling_response(Some("first half")))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(answer_sse_without_usage(" second half")))
        .with_priority(2)
        .mount(&server)
        .await;

    let json_stdout = run_exec(
        &server,
        &[
            "--no-tools",
            "--json",
            "--model",
            TEST_MODEL,
            "answer briefly",
        ],
    );
    let receipt: Value = serde_json::from_str(&json_stdout)
        .unwrap_or_else(|err| panic!("--json receipt should parse: {err}\n{json_stdout}"));
    assert_eq!(receipt["success"], true, "{receipt}");
    let output = receipt["output"].as_str().unwrap_or_default();
    assert!(
        output.contains("first half") && output.contains("second half"),
        "{receipt}"
    );

    let bodies = chat_bodies(&server).await;
    assert_eq!(bodies.len(), 2, "one continuation request: {bodies:#?}");
    assert!(
        bodies[1]["messages"]
            .to_string()
            .contains("stopped generation at its output limit"),
        "the continuation names the truncation: {}",
        bodies[1]["messages"]
    );
}

/// #6889: when the allowance was spent before any answer was written, the
/// response is empty and still says `stop`. Asking again reproduces it, so
/// the run fails after that one request instead of re-requesting it.
#[tokio::test(flavor = "multi_thread")]
async fn plain_exec_does_not_re_request_an_empty_stop_at_the_output_ceiling() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(json_response(json!({
            "object": "list",
            "data": [{ "id": TEST_MODEL, "object": "model" }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(stop_at_ceiling_response(None))
        .mount(&server)
        .await;

    let (success, stdout, stderr) = run_exec_unchecked(
        &server,
        &[
            "--no-tools",
            "--json",
            "--model",
            TEST_MODEL,
            "answer briefly",
        ],
    );
    assert!(
        !success,
        "an answerless response must not exit 0\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let bodies = chat_bodies(&server).await;
    assert_eq!(
        bodies.len(),
        1,
        "a stop at the ceiling is not re-requested: {bodies:#?}"
    );
}

/// A stdio MCP server that reads `initialize`, closes its stdin, answers, and
/// stays alive: the client's next write (`notifications/initialized`) always
/// hits a pipe with no reader. That is the shape of the real failure, where a
/// plugin's MCP server whose `node` could not start made `exec --auto` die of
/// SIGPIPE (exit 141) before printing anything.
const STDIN_CLOSING_MCP_SERVER: &str = r#"IFS= read -r _line; exec 0<&-; printf '%s\n' '{"jsonrpc":"2.0","id":"1","result":{"protocolVersion":"2024-11-05","serverInfo":{"name":"stdin-closer","version":"1.0.0"},"capabilities":{"tools":{}}}}'; sleep 10"#;

#[tokio::test(flavor = "multi_thread")]
async fn exec_auto_survives_an_mcp_server_that_closes_its_stdin() {
    let server = start_mock_llm(answer_sse_without_usage("ok")).await;
    let (success, stdout, stderr) = run_exec_in_home(
        &server,
        &["--auto", "--model", TEST_MODEL, "Reply with exactly: ok"],
        |home| {
            let config = json!({
                "mcpServers": {
                    "stdin-closer": {
                        "command": "sh",
                        "args": ["-c", STDIN_CLOSING_MCP_SERVER],
                        // Connect at session start, as the Computer Use
                        // plugin's server does, instead of on first use.
                        "required": true
                    }
                }
            });
            let path = home.join(".codewhale").join("mcp.json");
            std::fs::write(&path, config.to_string()).expect("write mcp.json");
        },
    );
    assert!(
        success,
        "exec --auto must not die when an MCP peer closes its pipe\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(stdout.trim(), "ok", "stderr:\n{stderr}");
}

/// `exec --no-tools` offers no tools, yet DeepSeek can still answer with nothing
/// but a DSML tool call. The markup must never reach stdout, and the run must
/// fail once with the real reason instead of re-requesting the same call and
/// ending on "the provider response was incomplete".
#[tokio::test(flavor = "multi_thread")]
async fn one_shot_exec_strips_deepseek_dsml_and_points_at_auto() {
    let dsml = "<｜｜DSML｜｜ calls>\n<｜｜DSML｜｜ invoke name=\"read_file\">\n<｜｜DSML｜｜ parameter name=\"path\" string=\"true\">note.txt</｜｜DSML｜｜ parameter>\n</｜｜DSML｜｜ invoke>\n</｜｜DSML｜｜ calls>\n";
    let server = start_mock_llm(answer_sse_without_usage(dsml)).await;
    let (success, stdout, stderr) = run_exec_unchecked(
        &server,
        &[
            "--no-tools",
            "--model",
            TEST_MODEL,
            "Read note.txt and tell me its contents.",
        ],
    );
    assert!(
        !success,
        "a tool-call-only answer is not an answer\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !stdout.contains("DSML") && !stdout.contains("read_file"),
        "raw tool-call markup reached stdout: {stdout:?}"
    );
    assert!(
        stderr.contains("--auto") && stderr.contains("offers no tools"),
        "the user is told the task needs tools: {stderr}"
    );
    assert_eq!(
        chat_bodies(&server).await.len(),
        1,
        "a zero-tool text call must not be re-requested\nstderr:\n{stderr}"
    );
}

/// Last user message text of a chat-completions body, without the
/// `<turn_meta>` block the engine appends.
fn last_user_text(body: &Value) -> String {
    let text = body["messages"]
        .as_array()
        .expect("messages array")
        .iter()
        .rev()
        .filter(|message| message["role"] == "user")
        .map(|message| match &message["content"] {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .find(|text| !text.starts_with("<codewhale:runtime_event"))
        .expect("a user message");
    match text.split_once("\n<turn_meta>") {
        Some((prompt, _)) => prompt.to_string(),
        None => text,
    }
}

/// #6688: the prompt the model receives comes from `--prompt-file <PATH>` or
/// `--prompt-file -` (stdin), past argv's 128 KiB per-argument ceiling. A
/// positional `-` stays literal text, and piped stdin is appended to an argv
/// prompt.
#[tokio::test(flavor = "multi_thread")]
async fn exec_prompt_reaches_the_model_from_prompt_file_and_stdin() {
    let server = start_mock_llm(answer_sse_with_usage("pong")).await;
    let dir = TempDir::new().expect("prompt tempdir");
    let file_body = format!("FILE-PROMPT {}", "x".repeat(200 * 1024));
    let file = dir.path().join("prompt.txt");
    std::fs::write(&file, &file_body).expect("write prompt file");
    let file_arg = file.to_str().expect("utf-8 path");

    let (ok, stdout, stderr) = run_exec_with_stdin(
        &server,
        &["--model", TEST_MODEL, "--prompt-file", file_arg],
        |_| {},
        None,
    );
    assert!(
        ok,
        "--prompt-file <PATH>\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let (ok, stdout, stderr) = run_exec_with_stdin(
        &server,
        &["--model", TEST_MODEL, "--prompt-file", "-"],
        |_| {},
        Some(b"STDIN-PROMPT answer briefly".to_vec()),
    );
    assert!(ok, "--prompt-file -\nstdout:\n{stdout}\nstderr:\n{stderr}");
    let (ok, stdout, stderr) = run_exec_with_stdin(
        &server,
        &["--model", TEST_MODEL, "-"],
        |_| {},
        Some(b"STDIN-APPENDED".to_vec()),
    );
    assert!(ok, "positional -\nstdout:\n{stdout}\nstderr:\n{stderr}");

    let bodies = chat_bodies(&server).await;
    assert_eq!(bodies.len(), 3, "one model call per run");
    assert_eq!(last_user_text(&bodies[0]), file_body);
    assert_eq!(last_user_text(&bodies[1]), "STDIN-PROMPT answer briefly");
    assert_eq!(last_user_text(&bodies[2]), "-\n\nSTDIN-APPENDED");
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_json_schema_validates_plain_and_fenced_replies_without_changing_prefix() {
    let schema = r#"{"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}"#;
    let plain_server = start_mock_llm(answer_sse_with_usage(r#"{"ok":true}"#)).await;
    let (ok, stdout, stderr) = run_exec_unchecked(
        &plain_server,
        &["--no-tools", "--model", TEST_MODEL, "return json"],
    );
    assert!(ok, "baseline failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    let baseline_body = chat_bodies(&plain_server)
        .await
        .pop()
        .expect("baseline request");

    let (ok, stdout, stderr) = run_exec_unchecked(
        &plain_server,
        &[
            "--no-tools",
            "--model",
            TEST_MODEL,
            "--json-schema",
            schema,
            "return json",
        ],
    );
    assert!(
        ok,
        "text schema failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let parsed: Value = serde_json::from_str(stdout.trim()).expect("validated json stdout");
    assert_eq!(parsed, json!({"ok": true}));

    let schema_bodies = chat_bodies(&plain_server).await;
    let schema_body = schema_bodies.last().expect("schema request");
    assert_eq!(schema_body["messages"][0], baseline_body["messages"][0]);
    assert_eq!(schema_body["tools"], baseline_body["tools"]);

    let fenced_server = start_mock_llm(answer_sse_with_usage("```json\n{\"ok\":false}\n```")).await;
    let (ok, stdout, stderr) = run_exec_unchecked(
        &fenced_server,
        &[
            "--no-tools",
            "--model",
            TEST_MODEL,
            "--json-schema",
            schema,
            "--output-format",
            "stream-json",
            "return json",
        ],
    );
    assert!(
        ok,
        "stream-json fenced failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let meta = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).expect("stream-json line"))
        .find(|v| v["type"] == "metadata")
        .expect("metadata event");
    assert_eq!(meta["meta"]["structured_output"], json!({"ok": false}));

    let schema_dir = TempDir::new().expect("schema tempdir");
    let schema_file = schema_dir.path().join("schema.json");
    std::fs::write(&schema_file, schema).expect("write schema file");
    let at_file = format!("@{}", schema_file.display());
    let (ok, stdout, stderr) = run_exec_unchecked(
        &plain_server,
        &[
            "--no-tools",
            "--model",
            TEST_MODEL,
            "--json-schema",
            &at_file,
            "return json",
        ],
    );
    assert!(
        ok,
        "@file schema failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let parsed: Value = serde_json::from_str(stdout.trim()).expect("validated @file json stdout");
    assert_eq!(parsed, json!({"ok": true}));
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_json_schema_fails_closed_on_invalid_json_or_schema_violation_and_before_call() {
    let schema =
        r#"{"type":"object","properties":{"count":{"type":"integer"}},"required":["count"]}"#;

    let bad_schema_server = start_mock_llm(answer_sse_with_usage("{}")).await;
    let (ok, _, stderr) = run_exec_unchecked(
        &bad_schema_server,
        &[
            "--no-tools",
            "--model",
            TEST_MODEL,
            "--json-schema",
            r#"{"type":"not-a-type"}"#,
            "return json",
        ],
    );
    assert!(!ok, "invalid schema must fail");
    assert!(stderr.contains("invalid schema"), "{stderr}");
    assert!(
        chat_bodies(&bad_schema_server).await.is_empty(),
        "invalid schema must fail before any provider call"
    );

    let (ok, _, stderr) = run_exec_unchecked(
        &bad_schema_server,
        &[
            "--no-tools",
            "--model",
            TEST_MODEL,
            "--json-schema",
            "@",
            "return json",
        ],
    );
    assert!(!ok, "bare @ must fail");
    assert!(stderr.contains("requires a file path"), "{stderr}");

    let (ok, _, stderr) = run_exec_unchecked(
        &bad_schema_server,
        &["--agent", "claude", "--json-schema", schema, "return json"],
    );
    assert!(!ok, "--agent with --json-schema must fail");
    assert!(stderr.contains("--json-schema"), "{stderr}");

    let non_json_server = start_mock_llm(answer_sse_with_usage("not valid json at all")).await;
    let (ok, stdout, _) = run_exec_unchecked(
        &non_json_server,
        &[
            "--no-tools",
            "--model",
            TEST_MODEL,
            "--json-schema",
            schema,
            "--output-format",
            "stream-json",
            "return json",
        ],
    );
    assert!(!ok, "non-JSON reply must exit 1");
    let meta = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).expect("stream-json line"))
        .find(|v| v["type"] == "metadata")
        .expect("metadata event");
    assert_eq!(meta["meta"]["status"], "failed");
    assert_eq!(meta["meta"]["termination_reason"], "unresolved");
    assert!(
        meta["meta"]["error"]
            .as_str()
            .unwrap_or("")
            .contains("not valid JSON"),
        "{meta}"
    );

    let violation_server = start_mock_llm(answer_sse_with_usage(r#"{"count":"two"}"#)).await;
    let (ok, stdout, _) = run_exec_unchecked(
        &violation_server,
        &[
            "--no-tools",
            "--model",
            TEST_MODEL,
            "--json-schema",
            schema,
            "--json",
            "return json",
        ],
    );
    assert!(!ok, "schema violation must exit 1");
    let summary: Value = serde_json::from_str(&stdout).expect("summary json");
    assert_eq!(summary["status"], "failed");
    assert_eq!(summary["termination_reason"], "unresolved");
    assert!(
        summary["error"]
            .as_str()
            .unwrap_or("")
            .contains("schema validation"),
        "{summary}"
    );
    assert!(summary.get("structured_output").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn go_doctor_probe_reads_the_account_listing_before_its_live_check() {
    let go = MockServer::start().await;
    let base = format!("{}/inference/go/v1", go.uri());
    let chat = format!("{}/inference/go/openai/v1", go.uri());
    Mock::given(method("GET")).and(path("/inference/go/v1/models"))
        .and(wiremock::matchers::header("authorization", "Bearer local-go-fixture"))
        .respond_with(json_response(json!({"data":[{"id":"step-5","type":"chat","api":{"chat-completions":{"base_url":chat}},"capabilities":{"tools":{"supported":true}}}]})))
        .mount(&go).await;
    Mock::given(method("GET"))
        .and(path("/inference/go/v1/models"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&go)
        .await;
    Mock::given(method("POST"))
        .and(path("/inference/go/openai/v1/chat/completions"))
        .and(wiremock::matchers::header(
            "authorization",
            "Bearer local-go-fixture",
        ))
        .and(wiremock::matchers::body_partial_json(
            json!({"model":"step-5"}),
        ))
        .respond_with(json_response(json!({
            "id": "probe",
            "object": "chat.completion",
            "model": "step-5",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "hi"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        })))
        .mount(&go)
        .await;
    let home = TempDir::new().unwrap();
    let workspace = TempDir::new().unwrap();
    let config_dir = home.path().join(".codewhale");
    std::fs::create_dir(&config_dir).unwrap();
    let config_path = config_dir.join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "provider = \"opencode-go\"\n[providers.opencode_go]\napi_key_env = \"OPENCODE_GO_API_KEY\"\nbase_url = {base:?}\nmodel = \"step-5\"\n"
        ),
    )
    .unwrap();
    let doctor = |key: &str| {
        let mut command = Command::new(crate::binary::codewhale());
        preserve_host_env(&mut command);
        command
            .current_dir(workspace.path())
            .arg("--workspace")
            .arg(workspace.path())
            .arg("--no-project-config")
            .args(["doctor", "--probe-local", "--probe-api"])
            .env("CODEWHALE_HOME", &config_dir)
            .env("CODEWHALE_CONFIG_PATH", &config_path)
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env("XDG_CACHE_HOME", home.path().join(".cache"))
            .env("XDG_DATA_HOME", home.path().join(".local/share"))
            .env("OPENCODE_GO_API_KEY", key)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        run_with_timeout(command, None)
    };
    let posts = |requests: &[wiremock::Request]| {
        requests
            .iter()
            .filter(|request| request.method.as_str() == "POST")
            .count()
    };

    let (_, out, err) = doctor("local-go-fixture");
    assert!(
        out.contains("Ready: the live opencode-go API check passed."),
        "{out}\n{err}"
    );
    let requests = go.received_requests().await.unwrap();
    assert_eq!(requests[0].method.as_str(), "GET", "{requests:?}");
    assert_eq!(posts(&requests), 1);

    let (_, out, err) = doctor("rotated-go-fixture");
    assert!(
        out.contains(
            "Not ready: the opencode-go account model listing refused the key (unauthorized)"
        ),
        "{out}\n{err}"
    );
    assert!(!out.contains("API connection failed"), "{out}");
    assert_eq!(posts(&go.received_requests().await.unwrap()), 1);
}
