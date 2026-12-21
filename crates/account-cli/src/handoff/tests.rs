use std::process::Command;
use std::thread::{self, JoinHandle};

use clap::Parser;
use codewhale_secrets::account::AccountSessionStore;
use codewhale_secrets::{InMemoryKeyringStore, Secrets};
use reqwest::Url;
use tiny_http::{Response, Server, StatusCode};

use super::*;
use crate::{AuthBundle, CloudRequest, CloudResponse, ReqwestTransport};

#[derive(Parser)]
struct Cli {
    #[command(flatten)]
    handoff: HandoffArgs,
}

fn args(words: &[&str]) -> HandoffArgs {
    Cli::try_parse_from(std::iter::once("handoff").chain(words.iter().copied()))
        .unwrap()
        .handoff
}

fn git(dir: &Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    dir
}

fn committed_repo() -> tempfile::TempDir {
    let dir = repo();
    let path = dir.path();
    git(
        path,
        &["remote", "add", "origin", "git@github.com:acme/app.git"],
    );
    std::fs::write(path.join("tracked"), "base\n").unwrap();
    git(path, &["add", "tracked"]);
    git(
        path,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=tests@example.test",
            "commit",
            "-qm",
            "base",
        ],
    );
    std::fs::write(path.join("tracked"), "edited\n").unwrap();
    std::fs::write(path.join("untracked"), "do not send\n").unwrap();
    dir
}

struct Request {
    method: String,
    path: String,
    bearer: Option<String>,
    key: Option<String>,
    body: Value,
}

fn mock(responses: Vec<(u16, Value)>) -> (String, JoinHandle<Vec<Request>>) {
    let server = Server::http("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", server.server_addr());
    let worker = thread::spawn(move || {
        responses
            .into_iter()
            .map(|(status, body)| {
                let mut request = server
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
                    .expect("expected HTTP request");
                let header = |name: &'static str| {
                    request
                        .headers()
                        .iter()
                        .find(|header| header.field.equiv(name))
                        .map(|header| header.value.to_string())
                };
                let mut bytes = Vec::new();
                let captured = Request {
                    method: request.method().as_str().to_owned(),
                    path: request.url().to_owned(),
                    bearer: header("Authorization"),
                    key: header("Idempotency-Key"),
                    body: {
                        request.as_reader().read_to_end(&mut bytes).unwrap();
                        if bytes.is_empty() {
                            Value::Null
                        } else {
                            serde_json::from_slice(&bytes).unwrap()
                        }
                    },
                };
                request
                    .respond(
                        Response::from_string(body.to_string())
                            .with_status_code(StatusCode(status)),
                    )
                    .unwrap();
                captured
            })
            .collect()
    });
    (origin, worker)
}

fn transport(origin: &str) -> ReqwestTransport {
    ReqwestTransport::new(Url::parse(origin).unwrap()).unwrap()
}

fn bundle(token: &str) -> Value {
    json!({
        "tokenType": "Bearer",
        "accessToken": token,
        "refreshToken": "fixture-refresh",
        "user": { "id": "account-one" },
        "session": { "id": "session-one", "provider": "github" },
    })
}

fn client<'a>(http: &'a ReqwestTransport, origin: &'a str) -> CloudClient<'a, ReqwestTransport> {
    let secrets = Secrets::new(std::sync::Arc::new(InMemoryKeyringStore::new()));
    let client = CloudClient {
        transport: http,
        account_store: AccountSessionStore::new(secrets, Some("default"), origin),
    };
    let bundle: AuthBundle = serde_json::from_value(bundle("fixture-access")).unwrap();
    client
        .account_store
        .with_transaction(|transaction| transaction.replace(bundle))
        .unwrap();
    client
}

fn offer(region: &str) -> (u16, Value) {
    (
        200,
        json!({ "computers": [], "computeOffer": { "available": true, "computeRegion": region } }),
    )
}

fn placement(phase: &str, execution: Option<&str>) -> Value {
    json!({ "placement": { "id": "handoff-one", "execution": {
        "phase": phase, "threadId": execution, "turnId": execution.map(|_| "turn-one")
    } } })
}

#[test]
fn start_quotes_without_edits_and_replays_the_same_approved_request_after_refresh() {
    let dir = committed_repo();
    let (origin, worker) = mock(vec![
        offer("eu"),
        (
            200,
            json!({ "cost": "computer_time", "requires_allocation": true }),
        ),
        (401, json!({ "code": "access_token_expired" })),
        (200, bundle("fixture-access-next")),
        (202, placement("accepted", None)),
    ]);
    let http = transport(&origin);
    let client = client(&http, &origin);
    let make_args = |flags: &[&str]| {
        let mut words = vec![
            "start",
            "local:1",
            "Fix the tests",
            "--environment",
            "env-one",
            "--provider",
            "deepseek",
            "--model",
            "deepseek-chat",
            "--operation-key",
            "key-one",
        ];
        words.extend_from_slice(flags);
        let HandoffCommand::Start(args) = args(&words).command else {
            unreachable!()
        };
        args
    };
    let mut account = HandoffAccount {
        client: &client,
        snapshot: client.account_store.snapshot().unwrap(),
        follow: false,
    };
    let rejected = start(&mut account, dir.path(), make_args(&[])).unwrap_err();
    assert!(rejected.to_string().contains("--confirm"));
    let rejected = start(&mut account, dir.path(), make_args(&["--confirm"])).unwrap_err();
    assert!(rejected.to_string().contains("--include-edits"));
    let receipt = start(
        &mut account,
        dir.path(),
        make_args(&["--confirm", "--include-edits", "--allow-allocation"]),
    )
    .unwrap();
    assert_eq!(receipt["placement"]["id"], "handoff-one");
    let mut requests = worker.join().unwrap();
    let read = requests.remove(0);
    assert_eq!(
        (read.method.as_str(), read.path.as_str()),
        ("GET", "/api/computers")
    );
    assert_eq!(
        (requests[0].method.as_str(), requests[0].path.as_str()),
        ("POST", "/api/placements/quote")
    );
    let revision = &requests[0].body["source"];
    assert_eq!(revision["repository"], "acme/app");
    assert_eq!(revision["branch"], "main");
    assert!(valid_sha40(revision["commit_sha"].as_str().unwrap()));
    assert!(requests[0].body.get("task").is_none() && requests[0].body.get("unsaved").is_none());
    assert_eq!(requests[2].path, "/api/auth/refresh");
    assert_eq!(requests[1].bearer.as_deref(), Some("Bearer fixture-access"));
    assert_eq!(
        requests[3].bearer.as_deref(),
        Some("Bearer fixture-access-next")
    );
    for i in [1, 3] {
        assert_eq!(requests[i].path, "/api/placements");
        assert_eq!(requests[i].key.as_deref(), Some("key-one"));
    }
    let body = &requests[3].body;
    assert_eq!(body, &requests[1].body);
    assert_eq!(
        body["to"],
        json!({"kind": "cloud", "environment_id": "env-one"})
    );
    assert_eq!(
        body["authorization"],
        json!({"eu_compute": true, "allocate": true})
    );
    assert_eq!(body["task"], "Fix the tests");
    let patch = body["unsaved"]["patch"].as_str().unwrap();
    assert!(patch.contains("+edited") && !patch.contains("do not send"));
    assert_eq!(body["unsaved"]["sha256"], sha256_hex(patch.as_bytes()));
}

#[test]
fn capture_keeps_patch_context_when_the_repository_configures_zero_context() {
    let dir = committed_repo();
    let path = dir.path();
    std::fs::write(path.join("tracked"), "before\nbase\nafter\n").unwrap();
    git(path, &["add", "tracked"]);
    git(
        path,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=tests@example.test",
            "commit",
            "-qm",
            "add surrounding lines",
        ],
    );
    std::fs::write(path.join("tracked"), "before\nedited\nafter\n").unwrap();
    git(path, &["config", "--local", "diff.context", "0"]);
    let patch = path.join("upload.patch");
    let no_context = git_text(path, &["diff", "HEAD", "--"]).unwrap();
    std::fs::write(&patch, no_context).unwrap();
    let baseline = git_output(path, &["apply", "--cached", "--check", "upload.patch"]).unwrap();
    assert!(!baseline.status.success());

    let source = WorkspaceSource::read(path, false).unwrap();
    std::fs::write(&patch, source.patch).unwrap();
    git(path, &["apply", "--cached", "--check", "upload.patch"]);
}

#[test]
fn handoff_accepts_an_explicitly_unset_filter_attribute() {
    let dir = committed_repo();
    let path = dir.path();
    std::fs::write(path.join(".gitattributes"), "tracked -filter\n").unwrap();
    git(path, &["add", ".gitattributes"]);
    let source = WorkspaceSource::read(path, false).unwrap();
    assert!(source.patch.contains("+edited"));

    git(path, &["config", "filter.unset.clean", "unused"]);
    std::fs::write(path.join(".gitattributes"), "tracked filter=unset\n").unwrap();
    let error = WorkspaceSource::read(path, false).err().unwrap();
    assert!(error.to_string().contains("Git filter attributes"));
}

#[test]
#[cfg(unix)]
fn handoff_rejects_raw_contents_hidden_by_a_git_clean_filter() {
    let dir = committed_repo();
    let path = dir.path();
    git(
        path,
        &["config", "filter.fixture.clean", "sed 's/^smudged //'"],
    );
    git(
        path,
        &["config", "filter.fixture.smudge", "sed 's/^/smudged /'"],
    );
    std::fs::write(path.join(".gitattributes"), "tracked filter=fixture\n").unwrap();
    git(path, &["add", ".gitattributes"]);
    git(
        path,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=tests@example.test",
            "commit",
            "-qm",
            "configure the filter",
        ],
    );
    std::fs::write(path.join("tracked"), "smudged base\n").unwrap();
    let reviewed = Command::new("git")
        .current_dir(path)
        .args(["diff", "HEAD", "--"])
        .output()
        .unwrap();
    assert!(reviewed.status.success());
    assert!(reviewed.stdout.is_empty());
    let error = WorkspaceSource::read(path, false).err().unwrap();
    assert!(error.to_string().contains("Git filter attributes"));
}

#[test]
fn snapshot_uses_only_staged_text_and_never_allocates_without_approval() {
    let dir = repo();
    std::fs::write(dir.path().join("staged"), "staged text\n").unwrap();
    git(dir.path(), &["add", "staged"]);
    std::fs::write(dir.path().join("staged"), "working tree only\n").unwrap();
    std::fs::write(dir.path().join("ignored"), "untracked\n").unwrap();
    let source = WorkspaceSource::read(dir.path(), true).unwrap();
    assert_eq!(
        source.revision,
        json!({ "kind": "snapshot", "branch": "main" })
    );
    assert!(
        source.patch.contains("+staged text")
            && !source.patch.contains("working tree only")
            && !source.patch.contains("untracked")
    );

    let dir = committed_repo();
    let (origin, worker) = mock(vec![
        offer("eu"),
        (
            200,
            json!({ "cost": "computer_time", "requires_allocation": true }),
        ),
    ]);
    let http = transport(&origin);
    let client = client(&http, &origin);
    let mut account = HandoffAccount {
        client: &client,
        snapshot: client.account_store.snapshot().unwrap(),
        follow: false,
    };
    let HandoffCommand::Start(args) = args(&[
        "start",
        "local",
        "task",
        "--environment",
        "env-one",
        "--provider",
        "deepseek",
        "--model",
        "deepseek-chat",
        "--operation-key",
        "key",
        "--confirm",
        "--include-edits",
    ])
    .command
    else {
        unreachable!()
    };
    assert!(
        start(&mut account, dir.path(), args)
            .unwrap_err()
            .to_string()
            .contains("--allow-allocation")
    );
    assert_eq!(worker.join().unwrap()[1].path, "/api/placements/quote");
}

#[test]
fn start_refuses_a_us_offer_and_points_at_an_earlier_send() {
    let dir = committed_repo();
    let (origin, worker) = mock(vec![offer("us")]);
    let http = transport(&origin);
    let client = client(&http, &origin);
    let mut account = HandoffAccount {
        client: &client,
        snapshot: client.account_store.snapshot().unwrap(),
        follow: false,
    };
    let HandoffCommand::Start(args) = args(&[
        "start",
        "local",
        "task",
        "--environment",
        "env-one",
        "--provider",
        "deepseek",
        "--model",
        "deepseek-chat",
        "--operation-key",
        "key",
        "--confirm",
        "--include-edits",
        "--allow-allocation",
    ])
    .command
    else {
        unreachable!()
    };
    let refusal = start(&mut account, dir.path(), args)
        .unwrap_err()
        .to_string();
    assert_eq!(
        refusal,
        "Workspace handoff can only run in the EU or the UK, and this account's cloud computers now run in the United States, so this request was not sent. If you sent it before that change, check it with `codewhale account handoff status local`. For a new task, use `codewhale dispatch \"your task\"` on a running cloud computer."
    );
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
}

#[test]
fn status_resume_stop_and_preferences_use_desktop_placement_routes() {
    let (origin, worker) = mock(vec![
        (200, placement("accepted", None)),
        (200, json!({ "placement": null })),
        (200, placement("accepted", None)),
        (200, placement("moved", Some("execution-one"))),
        (
            200,
            json!({ "result": { "turns": [{ "id": "turn-one", "status": "completed" }], "items": [{ "detail": "Done" }] } }),
        ),
        (200, placement("moved", Some("execution-one"))),
        (202, placement("stopping", Some("execution-one"))),
        (200, json!({ "saved": true })),
    ]);
    let http = transport(&origin);
    let client = client(&http, &origin);
    let mut out = Vec::new();
    let mut intervals = Vec::new();
    for words in [
        &["list", "local:1", "local:2"][..],
        &["resume", "local:1"],
        &["stop", "local:1"],
        &["preferences", "move-to-project", "acme/app"],
    ] {
        run(args(words), &client, &mut out, &mut |duration| {
            intervals.push(duration)
        })
        .unwrap();
    }
    let out = String::from_utf8(out).unwrap();
    let output: Vec<Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(intervals, [LOG_INTERVAL]);
    assert_eq!(output[1]["placement"], Value::Null);
    assert_eq!(output[3]["result"]["items"][0]["detail"], "Done");
    assert_eq!(output[4]["placement"]["execution"]["phase"], "stopping");
    let requests = worker.join().unwrap();
    assert_eq!(requests[0].path, "/api/placements?thread_id=local:1");
    assert_eq!(requests[1].path, "/api/placements?thread_id=local:2");
    assert_eq!(requests[4].path, "/v1/threads/execution-one/computer");
    assert_eq!(requests[6].path, "/api/placements");
    assert_eq!(
        requests[6].body,
        json!({ "thread_id": "local:1", "handoff_id": "handoff-one", "to": { "kind": "this-mac" } })
    );
    assert_eq!(requests[7].path, "/api/placements/preferences");
    assert_eq!(
        requests[7].body,
        json!({ "scope": "project", "project": "acme/app", "channel": null, "move_to_project": true })
    );
}

#[test]
fn logs_follow_adopts_tokens_rotated_by_another_client_between_polls() {
    let (origin, worker) = mock(vec![
        (200, placement("accepted", None)),
        (200, placement("home", None)),
    ]);
    let http = transport(&origin);
    let client = client(&http, &origin);
    let mut out = Vec::new();
    run(
        args(&["logs", "local:1", "--follow"]),
        &client,
        &mut out,
        &mut |_| {
            let mut renewed = bundle("fixture-access-next");
            renewed["refreshToken"] = json!("fixture-refresh-next");
            client
                .account_store
                .with_transaction(|transaction| {
                    transaction.replace(serde_json::from_value(renewed).unwrap())
                })
                .unwrap();
        },
    )
    .unwrap();
    let requests = worker.join().unwrap();
    assert_eq!(requests[0].bearer.as_deref(), Some("Bearer fixture-access"));
    assert_eq!(
        requests[1].bearer.as_deref(),
        Some("Bearer fixture-access-next")
    );
}

#[test]
fn resume_retries_with_tokens_rotated_while_a_poll_is_in_flight() {
    struct RotatingTransport<'a> {
        http: &'a ReqwestTransport,
        store: AccountSessionStore,
    }

    impl CloudTransport for RotatingTransport<'_> {
        fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
            let response = self.http.execute(request)?;
            if response.status == 401 {
                let mut renewed = bundle("fixture-access-next");
                renewed["refreshToken"] = json!("fixture-refresh-next");
                self.store.with_transaction(|transaction| {
                    transaction.replace(serde_json::from_value(renewed).unwrap())
                })?;
            }
            Ok(response)
        }
    }

    let (origin, worker) = mock(vec![
        (401, json!({ "code": "access_token_expired" })),
        (200, placement("home", None)),
    ]);
    let http = transport(&origin);
    let account_store = client(&http, &origin).account_store;
    let transport = RotatingTransport {
        http: &http,
        store: account_store.clone(),
    };
    let client = CloudClient {
        transport: &transport,
        account_store,
    };
    let mut out = Vec::new();
    run(args(&["resume", "local:1"]), &client, &mut out, &mut |_| {
        panic!("resume should stop at the terminal placement")
    })
    .unwrap();
    let requests = worker.join().unwrap();
    assert_eq!(requests[0].path, "/api/placements?thread_id=local:1");
    assert_eq!(requests[0].bearer.as_deref(), Some("Bearer fixture-access"));
    assert_eq!(requests[1].path, requests[0].path);
    assert_eq!(
        requests[1].bearer.as_deref(),
        Some("Bearer fixture-access-next")
    );
}

#[test]
fn resume_rejects_a_replacement_session_for_the_same_account() {
    let (origin, worker) = mock(vec![(200, placement("accepted", None))]);
    let http = transport(&origin);
    let client = client(&http, &origin);
    let mut out = Vec::new();
    let error = run(args(&["resume", "local:1"]), &client, &mut out, &mut |_| {
        let mut replacement = bundle("fixture-access-next");
        replacement["session"]["id"] = json!("session-two");
        client
            .account_store
            .with_transaction(|transaction| {
                transaction.replace(serde_json::from_value(replacement).unwrap())
            })
            .unwrap();
    })
    .unwrap_err();
    assert!(error.to_string().contains("The signed-in account changed"));
    worker.join().unwrap();
}

#[test]
fn resume_reads_the_original_running_binding_when_history_has_not_been_retained() {
    let mut moved = placement("moved", Some("execution-one"));
    moved["placement"]["execution"]["cloudTimeRunning"] = json!(true);
    moved["placement"]["execution"]["computerId"] = json!("computer-one");
    let binding = json!({
        "state": "bound", "threadId": "execution-one", "computerId": "computer-one",
        "runtimeThreadId": "runtime-one"
    });
    let mut completed = binding.clone();
    completed["result"] = json!({
        "thread": { "id": "runtime-one" },
        "turns": [{ "id": "turn-one", "thread_id": "runtime-one", "status": "completed" }],
        "items": [{ "detail": "Done from the computer" }]
    });
    let (origin, worker) = mock(vec![(200, moved), (200, binding), (200, completed)]);
    let http = transport(&origin);
    let client = client(&http, &origin);
    let mut out = Vec::new();
    run(args(&["resume", "local:1"]), &client, &mut out, &mut |_| {
        panic!("resume must stop polling a completed task")
    })
    .unwrap();
    let output: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(
        output["result"]["items"][0]["detail"],
        "Done from the computer"
    );
    let requests = worker.join().unwrap();
    assert_eq!(requests[1].method, "GET");
    assert_eq!(requests[2].method, "POST");
    assert_eq!(requests[2].path, requests[1].path);
    assert_eq!(
        requests[2].body,
        json!({ "operation": { "kind": "read", "request": {} } })
    );
}

#[test]
fn export_checks_the_local_revision_and_patch_digest_without_applying_or_overwriting() {
    let dir = committed_repo();
    let source = WorkspaceSource::read(dir.path(), false).unwrap();
    let patch = "cloud patch\n";
    let base = &source.revision["commit_sha"];
    let valid = json!({ "patch": patch, "baseSha": base, "sha256": sha256_hex(patch.as_bytes()) });
    let invalid = json!({ "patch": patch, "baseSha": base, "sha256": "wrong" });
    let (origin, worker) = mock(vec![
        (200, placement("moved", Some("execution-one"))),
        (200, invalid),
        (200, placement("moved", Some("execution-one"))),
        (200, valid.clone()),
        (200, placement("moved", Some("execution-one"))),
        (200, valid),
    ]);
    let http = transport(&origin);
    let client = client(&http, &origin);
    let mut account = HandoffAccount {
        client: &client,
        snapshot: client.account_store.snapshot().unwrap(),
        follow: false,
    };
    let output = dir.path().join("cloud.patch");
    assert!(export(&mut account, dir.path(), "local", &output).is_err());
    assert!(!output.exists());
    export(&mut account, dir.path(), "local", &output).unwrap();
    assert_eq!(std::fs::read_to_string(&output).unwrap(), patch);
    assert!(
        export(&mut account, dir.path(), "local", &output)
            .unwrap_err()
            .to_string()
            .contains("without overwriting")
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("tracked")).unwrap(),
        "edited\n"
    );
    let requests = worker.join().unwrap();
    for i in [1, 3, 5] {
        assert_eq!(requests[i].path, "/api/placements/export");
        assert_eq!(
            requests[i].body,
            json!({ "thread_id": "local", "expected_base": base, "expected_edits": source.digest() })
        );
    }
}
