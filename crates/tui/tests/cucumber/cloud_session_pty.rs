use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use codewhale_engine::session_manager::{SessionManager, create_saved_session_with_id_and_mode};
use codewhale_models::{ContentBlock, Message};
use codewhale_secrets::account::{
    AccountAuthBundle, AccountSession, AccountSessionStore, AccountUser,
};
use codewhale_secrets::{FileKeyringStore, Secrets};
use serde_json::{Value, json};

use super::qa_harness::harness::{Harness, SealedWorkspace, make_sealed_workspace};

const WAIT: Duration = Duration::from_secs(20);
const THREAD: &str = "f6a4a0d2-6c0e-4b6e-9f52-0f6d5b8a1c11";
const BEFORE_THE_DROP: usize = 10;
const LOCAL_KEY: &str = "local-test-model-key-0001";
const START: [&str; 6] = [
    "--provider",
    "opencode-go",
    "--model",
    "deepseek-v4.1-flash",
    "--cloud",
    "Fix the login test",
];

#[derive(Clone, Default)]
struct Service {
    requests: Arc<Mutex<Vec<(String, String, Value)>>>,
    streams: Arc<Mutex<Vec<TcpStream>>>,
    rest: Arc<Mutex<bool>>,
    live: Option<Arc<Mutex<Live>>>,
}

#[derive(Default)]
struct Live {
    created: bool,
    connected_key: bool,
    working: bool,
    asleep: bool,
    turns: usize,
    envelopes: Vec<Value>,
}

impl Live {
    fn push(&mut self, event: &str, payload: Value) {
        let turn = format!("turn-{}", self.turns);
        let seq = self.envelopes.len() + 1;
        self.envelopes.push(json!({
            "source": "engine",
            "event": { "seq": seq, "turn_id": turn, "event": event, "payload": payload },
        }));
    }

    fn say(&mut self, kind: &str, text: &str) {
        let id = format!("item-{}", self.envelopes.len() + 1);
        let item = json!({
            "id": id, "turn_id": format!("turn-{}", self.turns), "kind": kind,
            "status": "completed", "summary": text, "detail": text,
        });
        self.push("item.completed", json!({ "item": item }));
    }

    fn act(&mut self, kind: &str, request: &Value) -> Value {
        match kind {
            "key" => {
                self.connected_key = true;
                json!({
                    "provider": request["provider"], "scope": "session", "backend": "memory",
                    "stored": false,
                })
            }
            "inspect" => json!({ "providers": [{
                "id": "opencode-go",
                "credentialState": if self.connected_key { "configured" } else { "missing" },
                "accountCredentialAvailable": false,
            }] }),
            "turn" => {
                self.turns += 1;
                self.working = self.turns == 1;
                let id = format!("turn-{}", self.turns);
                self.push(
                    "turn.started",
                    json!({ "turn": { "id": id, "status": "in_progress" } }),
                );
                self.say("user_message", request["prompt"].as_str().unwrap());
                if self.turns == 1 {
                    self.push(
                        "approval.required",
                        json!({
                            "id": "call-1", "approval_id": "approval-1", "tool_call_id": "call-1",
                            "tool_name": "exec_shell", "input": { "command": "npm test" },
                            "summary": "npm test", "description": "Run the test suite",
                        }),
                    );
                } else {
                    self.say("agent_message", "The second turn answered.");
                    self.push(
                        "turn.completed",
                        json!({ "turn": { "id": id, "status": "completed" } }),
                    );
                }
                json!({ "turn": { "id": id, "thread_id": "thr_1", "status": "queued" } })
            }
            "approve" => {
                self.push(
                    "approval.decided",
                    json!({ "approval_id": request["id"], "decision": request["decision"] }),
                );
                self.say("agent_message", "The login test passes now.");
                json!({})
            }
            "steer" => {
                self.say("user_message", request["prompt"].as_str().unwrap());
                self.push(
                    "user_input.required",
                    json!({ "id": "input-1", "request": { "questions": [{
                        "header": "Docs", "id": "docs", "question": "Which guide should change?",
                        "options": [
                            { "label": "Install", "description": "" },
                            { "label": "Quickstart", "description": "" },
                        ],
                        "allow_free_text": false, "multi_select": false,
                    }] } }),
                );
                json!({})
            }
            "answer" => {
                self.push(
                    "user_input.answered",
                    json!({ "id": "input-1", "input_id": "input-1" }),
                );
                self.say("agent_message", "Editing the install guide.");
                json!({})
            }
            "stop" => {
                self.working = false;
                let id = format!("turn-{}", self.turns);
                self.push(
                    "turn.completed",
                    json!({ "turn": { "id": id, "status": "interrupted" } }),
                );
                json!({})
            }
            "read" => json!({
                "thread": {
                    "id": "thr_1", "workspace": "/work/shop",
                    "latest_turn_id": if self.turns == 0 { json!("") } else { json!(format!("turn-{}", self.turns)) },
                    "model_provider": "opencode-go", "model": "deepseek-v4.1-flash",
                },
                "turns": (1..=self.turns).map(|turn| json!({
                    "id": format!("turn-{turn}"), "thread_id": "thr_1",
                    "effective_provider": "opencode-go", "effective_model": "deepseek-v4.1-flash",
                    "status": if self.working && turn == self.turns { "in_progress" } else { "completed" },
                })).collect::<Vec<_>>(),
                "pending_approvals": [], "pending_user_inputs": [],
            }),
            other => panic!("unexpected operation {other}"),
        }
    }

    fn reply(&mut self, method: &str, route: &str, body: &Value) -> Option<(u16, Value)> {
        let bound = |result: Option<Value>| {
            let mut reply = json!({
                "threadId": THREAD, "computerId": "box-1", "runtimeThreadId": "thr_1",
                "state": "bound",
            });
            if let Some(result) = result {
                reply["result"] = result;
            }
            reply
        };
        let status = if self.asleep { "suspended" } else { "running" };
        let start = json!({ "allowed": self.asleep });
        Some((
            200,
            match (method, route) {
                ("GET", "/api/me") => json!({ "user": { "id": "user-1" } }),
                ("GET", "/api/computers") => json!({
                    "computers": [{
                        "id": "box-1", "ownerId": "user-1", "name": "build-box",
                        "status": status, "computeRegion": "us", "actions": { "start": start },
                        "updatedAt": "2026-12-01T00:00:00.000Z",
                    }],
                    "computeOffer": { "available": true, "lane": "open", "computeRegion": "us" },
                }),
                ("GET", "/api/computers/box-1") => json!({ "computer": {
                    "id": "box-1", "ownerId": "user-1", "name": "build-box", "status": status,
                    "computeRegion": "us", "actions": { "start": start },
                } }),
                ("POST", "/api/computers/box-1/start") => {
                    self.asleep = false;
                    self.connected_key = false;
                    self.working = false;
                    let id = format!("turn-{}", self.turns);
                    self.push(
                        "turn.completed",
                        json!({ "turn": { "id": id, "status": "interrupted" } }),
                    );
                    json!({ "computer": {
                        "id": "box-1", "ownerId": "user-1", "name": "build-box",
                        "status": "running", "computeRegion": "us",
                    }, "started": true })
                }
                ("GET", "/api/computers/box-1/usage") => json!({}),
                ("GET", "/api/account/model-credentials") => json!({
                    "accountId": "user-1", "enabled": false, "supportedProviders": [],
                    "credentials": [],
                }),
                ("POST", "/v1/threads") => {
                    self.created = true;
                    return Some((
                        201,
                        json!({ "thread": { "id": THREAD, "userId": "user-1", "computerId": "box-1" } }),
                    ));
                }
                ("GET", route) if self.created && route == format!("/v1/threads/{THREAD}") => {
                    json!({
                        "thread": {
                            "id": THREAD, "userId": "user-1", "title": "Fix the login test",
                            "computerId": "box-1",
                        },
                        "membership": { "role": "owner", "revision": 0 },
                    })
                }
                (_, route) if self.created && route == format!("/v1/threads/{THREAD}/computer") => {
                    let operation = &body["operation"];
                    if self.asleep && !operation.is_null() {
                        return Some((
                            409,
                            json!({ "error": { "code": "session_computer_unavailable" } }),
                        ));
                    }
                    bound(
                        operation["kind"]
                            .as_str()
                            .map(|kind| self.act(kind, &operation["request"])),
                    )
                }
                _ => return None,
            },
        ))
    }
}

impl Service {
    fn start(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let service = self.clone();
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let service = service.clone();
                std::thread::spawn(move || {
                    let _ = service.answer(socket);
                });
            }
        });
        origin
    }

    fn answer(&self, mut socket: TcpStream) -> std::io::Result<()> {
        let mut reader = BufReader::new(socket.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let mut parts = line.split_whitespace().map(str::to_string);
        let method = parts.next().unwrap_or_default();
        let path = parts.next().unwrap_or_default();
        let (mut length, mut after) = (0, 0);
        loop {
            let mut header = String::new();
            reader.read_line(&mut header)?;
            let Some((name, value)) = header.trim_end().split_once(':') else {
                break;
            };
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "last-event-id" => after = value.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
        self.requests
            .lock()
            .unwrap()
            .push((method.clone(), path.clone(), body.clone()));
        let route = path.split('?').next().unwrap_or_default();
        if let Some(live) = &self.live {
            return self.answer_live(live, socket, (&method, route, after), &body);
        }
        if route == format!("/v1/threads/{THREAD}/envelopes") {
            write!(
                socket,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n: open\n\n{}",
                self.envelopes(after)
            )?;
            socket.flush()?;
            self.streams.lock().unwrap().push(socket);
            return Ok(());
        }
        let reply = match (method.as_str(), route) {
            ("GET", "/api/computers/box-1") => Some(json!({
                "computer": { "id": "box-1", "ownerId": "user-1", "name": "build-box", "status": "running" },
            })),
            ("GET", route) if route == format!("/v1/threads/{THREAD}") => Some(json!({
                "thread": { "id": THREAD, "userId": "user-1", "title": "Fix the build", "computerId": "box-1" },
                "membership": { "role": "owner", "revision": 0 },
            })),
            ("GET", route) if route == format!("/v1/threads/{THREAD}/computer") => Some(json!({
                "threadId": THREAD, "computerId": "box-1", "runtimeThreadId": "thr_1", "state": "bound",
            })),
            ("POST", route) if route == format!("/v1/threads/{THREAD}/computer") => Some(json!({
                "threadId": THREAD, "computerId": "box-1", "runtimeThreadId": "thr_1", "state": "bound",
                "result": {
                    "thread": { "workspace": "/work/shop" },
                    "pending_approvals": [],
                    "pending_user_inputs": [],
                },
            })),
            _ => None,
        };
        let status = if reply.is_some() { 200 } else { 404 };
        let body = reply.unwrap_or_else(|| json!({})).to_string();
        write!(
            socket,
            "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    fn answer_live(
        &self,
        live: &Mutex<Live>,
        mut socket: TcpStream,
        (method, route, mut after): (&str, &str, usize),
        body: &Value,
    ) -> std::io::Result<()> {
        if route.ends_with("/envelopes") {
            write!(
                socket,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n: open\n\n"
            )?;
            loop {
                let ready = live.lock().unwrap().envelopes[after..].to_vec();
                for mut envelope in ready {
                    envelope["previous_cursor"] = json!(after);
                    after += 1;
                    envelope["cursor"] = json!(after);
                    envelope["membership_revision"] = json!(0);
                    write!(socket, "id: {after}\nevent: envelope\ndata: {envelope}\n\n")?;
                }
                write!(socket, ": here\n\n")?;
                socket.flush()?;
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let (status, reply) = live
            .lock()
            .unwrap()
            .reply(method, route, body)
            .unwrap_or((404, json!({})));
        let body = reply.to_string();
        write!(
            socket,
            "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    fn operations(&self, kind: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, _, body)| body["operation"]["kind"] == kind)
            .map(|(_, _, body)| body["operation"]["request"].clone())
            .collect()
    }

    fn posts(&self, route: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, path, _)| method == "POST" && path == route)
            .map(|(_, _, body)| body.clone())
            .collect()
    }

    fn envelopes(&self, after: usize) -> String {
        let until = if *self.rest.lock().unwrap() {
            usize::MAX
        } else {
            BEFORE_THE_DROP
        };
        include_str!("../fixtures/cloud_session_envelopes.jsonl")
            .lines()
            .take(until)
            .enumerate()
            .skip(after)
            .map(|(index, line)| {
                let mut envelope: Value = serde_json::from_str(line).unwrap();
                envelope["cursor"] = json!(index + 1);
                envelope["previous_cursor"] = json!(index);
                envelope["membership_revision"] = json!(0);
                format!("id: {}\nevent: envelope\ndata: {envelope}\n\n", index + 1)
            })
            .collect()
    }

    fn drop_connections(&self) {
        for stream in self.streams.lock().unwrap().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn assert_only_watched(&self) {
        for (method, path, body) in self.requests.lock().unwrap().iter() {
            if method == "GET" {
                continue;
            }
            assert_eq!(method, "POST");
            assert_eq!(path, &format!("/v1/threads/{THREAD}/computer"));
            assert_eq!(body["operation"]["kind"], "read", "{path}: {body}");
        }
    }
}

fn home(origin: &str) -> SealedWorkspace {
    let workspace = make_sealed_workspace().expect("sealed workspace");
    sign_in(&workspace, origin);
    workspace
}

fn sign_in(workspace: &SealedWorkspace, origin: &str) {
    let secrets = workspace.home().join(".codewhale/secrets/secrets.json");
    std::fs::create_dir_all(secrets.parent().unwrap()).unwrap();
    let store = AccountSessionStore::new(
        Secrets::new(Arc::new(FileKeyringStore::new(secrets))),
        None,
        origin,
    );
    let later = (chrono::Utc::now() + chrono::Duration::hours(6)).to_rfc3339();
    let empty = store.snapshot().unwrap();
    store
        .save_if_unchanged(
            &empty,
            AccountAuthBundle {
                token_type: "Bearer".into(),
                access_token: "test-access".into(),
                refresh_token: "test-refresh".into(),
                session: Some(AccountSession {
                    id: "session-1".into(),
                    expires_at: later.clone(),
                    refresh_expires_at: later,
                    ..AccountSession::default()
                }),
                user: Some(AccountUser {
                    id: "user-1".into(),
                    ..AccountUser::default()
                }),
            },
        )
        .unwrap()
        .expect("signed in");
}

fn resume(workspace: &SealedWorkspace, origin: &str, id: &str) -> Harness {
    launch(workspace, origin, &["resume", id])
}

fn launch(workspace: &SealedWorkspace, origin: &str, args: &[&str]) -> Harness {
    Harness::builder(Harness::codewhale_binary())
        .cwd(workspace.workspace())
        .clear_env()
        .seal_home(workspace.home())
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("CODEWHALE_SECRET_BACKEND", "file")
        .env("CODEWHALE_CLOUD_API_BASE", origin)
        .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
        .env("CODEWHALE_NO_UPDATE_CHECK", "1")
        .env("CODEWHALE_DISABLE_LOCAL_OLLAMA_PROBE", "1")
        .env("NO_ANIMATIONS", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("DEEPSEEK_API_KEY", LOCAL_KEY)
        .env("OPENCODE_GO_API_KEY", LOCAL_KEY)
        .args(args.iter().copied())
        .size(40, 110)
        .spawn()
        .expect("start codewhale")
}

#[test]
fn resume_shows_a_cloud_session_and_catches_up_after_a_lost_connection() {
    let service = Service::default();
    let origin = service.start();
    let workspace = home(&origin);
    let mut tui = resume(&workspace, &origin, THREAD);
    for text in ["Cloud · build-box", "Run the tests", "Allow once"] {
        tui.wait_for_text(text, WAIT)
            .unwrap_or_else(|error| panic!("{error}\n{}", tui.diagnostics()));
    }
    println!("--- before the drop\n{}", tui.frame().text());

    *service.rest.lock().unwrap() = true;
    service.drop_connections();
    for text in ["All 12 tests pass.", "Answered elsewhere: allowed"] {
        tui.wait_for_text(text, WAIT)
            .unwrap_or_else(|error| panic!("{error}\n{}", tui.diagnostics()));
    }
    let frame = tui.frame().text();
    println!("--- after the drop\n{frame}");
    assert_eq!(frame.matches("Run the tests").count(), 1, "{frame}");

    tui.type_line("/exit").unwrap();
    let code = tui.wait_for_exit(WAIT);
    let output = String::from_utf8_lossy(&tui.transcript()).into_owned();
    assert_eq!(code, Some(0), "{}", tui.diagnostics());
    assert!(
        output.contains("This conversation is saved in the cloud. Return with: codewhale resume"),
        "{output}"
    );
    service.assert_only_watched();
    let saved = std::fs::read_dir(workspace.home().join(".codewhale/sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .count();
    assert_eq!(saved, 0, "a cloud conversation is not saved as a local one");
}

#[test]
fn closing_the_terminal_sends_nothing_to_the_cloud() {
    let service = Service::default();
    let origin = service.start();
    let workspace = home(&origin);
    let mut tui = resume(&workspace, &origin, THREAD);
    tui.wait_for_text("Permission needed", WAIT)
        .unwrap_or_else(|error| panic!("{error}\n{}", tui.diagnostics()));
    drop(tui);
    std::thread::sleep(Duration::from_millis(500));
    service.assert_only_watched();
}

#[test]
fn an_unknown_id_says_where_codewhale_looked() {
    let service = Service::default();
    let origin = service.start();
    let workspace = home(&origin);
    let id = "00000000-0000-4000-8000-000000000000";
    let mut tui = resume(&workspace, &origin, id);
    let code = tui.wait_for_exit(WAIT);
    let output = String::from_utf8_lossy(&tui.transcript()).into_owned();
    assert_ne!(code, Some(0), "{output}");
    assert!(
        output.contains(&format!(
            "No session matches {id} on this computer or in your Codewhale account."
        )),
        "{output}"
    );
}

#[test]
fn a_session_saved_on_this_computer_opens_locally() {
    let service = Service::default();
    let origin = service.start();
    let workspace = home(&origin);
    workspace.trust_workspace().unwrap();
    std::fs::write(workspace.home().join(".codewhale/.onboarded"), "").unwrap();
    let saved = create_saved_session_with_id_and_mode(
        THREAD.to_string(),
        &[Message {
            role: codewhale_models::Role::User,
            content: vec![ContentBlock::Text {
                text: "A question from this computer".to_string(),
                cache_control: None,
            }],
        }],
        "deepseek-v4-pro",
        workspace.workspace(),
        0,
        None,
        None,
    );
    SessionManager::new(workspace.home().join(".codewhale/sessions"))
        .unwrap()
        .save_session(&saved)
        .unwrap();
    let mut tui = resume(&workspace, &origin, THREAD);
    tui.wait_for_text("A question from this computer", WAIT)
        .unwrap_or_else(|error| panic!("{error}\n{}", tui.diagnostics()));
    assert!(!tui.frame().text().contains("Cloud · build-box"));
    assert!(
        !service
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|(_, path, _)| path.contains(THREAD))
    );
}

fn see(tui: &mut Harness, text: &str) {
    tui.wait_for_text(text, WAIT)
        .unwrap_or_else(|error| panic!("{error}\n{}", tui.diagnostics()));
}

fn press(tui: &mut Harness, keys: impl AsRef<[u8]>) {
    std::thread::sleep(Duration::from_millis(1_200));
    tui.pump();
    tui.send(keys).unwrap();
}

fn leave(tui: &mut Harness) -> String {
    use super::qa_harness::keys::key;
    press(tui, key::ctrl_c());
    std::thread::sleep(Duration::from_millis(400));
    tui.send(key::ctrl_c()).unwrap();
    let code = tui.wait_for_exit(WAIT);
    let output = String::from_utf8_lossy(&tui.transcript()).into_owned();
    assert_eq!(code, Some(0), "{}", tui.diagnostics());
    output
}

fn answer_the_start_questions(tui: &mut Harness) {
    see(tui, "Use build-box in the United States?");
    println!("--- region question\n{}", tui.frame().text());
    press(tui, "1");
    see(tui, " key from this computer");
    println!("--- key question\n{}", tui.frame().text());
    press(tui, "1");
}

#[test]
fn a_cloud_task_runs_from_the_first_message_to_reopening() {
    use super::qa_harness::keys::key;
    let service = Service {
        live: Some(Arc::default()),
        ..Service::default()
    };
    let origin = service.start();
    let workspace = home(&origin);
    let mut tui = launch(&workspace, &origin, &START);
    answer_the_start_questions(&mut tui);

    see(&mut tui, "Allow once");
    see(&mut tui, "npm test");
    println!("--- permission\n{}", tui.frame().text());
    press(&mut tui, "y");
    see(&mut tui, "The login test passes now.");

    tui.type_line("Also update the docs").unwrap();
    see(&mut tui, "Which guide should change?");
    println!("--- question\n{}", tui.frame().text());
    press(&mut tui, "1");
    see(&mut tui, "Editing the install guide.");
    println!("--- working\n{}", tui.frame().text());

    press(&mut tui, key::esc());
    tui.wait_for(|frame| !frame.text().contains("· Working"), WAIT)
        .unwrap_or_else(|error| panic!("{error}\n{}", tui.diagnostics()));
    println!("--- stopped\n{}", tui.frame().text());
    let output = leave(&mut tui);
    assert!(
        output.contains(&format!("Return with: codewhale resume {THREAD}")),
        "{output}"
    );
    assert!(!output.contains(LOCAL_KEY));

    let created = service.posts("/v1/threads");
    assert_eq!(created.len(), 1);
    assert_eq!(created[0]["title"], "Fix the login test");
    assert_eq!(created[0]["computerId"], "box-1");
    assert_eq!(created[0]["agentId"], "");
    assert_eq!(created[0]["productMode"], "chat");
    assert_eq!(created[0]["mode"], "chat");
    assert!(service.posts("/api/computers").is_empty());
    assert_eq!(service.operations("turn").len(), 1);
    let keys = service.operations("key");
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["provider"], "opencode-go");
    assert_eq!(keys[0]["expectedBaseUrl"], "https://opencode.ai/zen/go/v1");
    let first = &service.operations("turn")[0];
    assert_eq!(first["model_provider"], "opencode-go");
    assert_eq!(first["model"], "deepseek-v4.1-flash");
    assert_eq!(
        service.operations("approve"),
        [json!({ "id": "approval-1", "decision": "allow" })]
    );
    assert_eq!(
        service.operations("steer"),
        [json!({ "turnId": "turn-1", "prompt": "Also update the docs" })]
    );
    let answers = service.operations("answer");
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["id"], "input-1");
    assert_eq!(answers[0]["answers"][0]["value"], "Install");
    assert_eq!(service.operations("stop"), [json!({ "turnId": "turn-1" })]);

    let mut tui = resume(&workspace, &origin, THREAD);
    see(&mut tui, "Editing the install guide.");
    let frame = tui.frame().text();
    println!("--- reopened\n{frame}");
    for text in [
        "The login test passes now.",
        "Also update the docs",
        "Editing the install guide.",
        "Allowed",
    ] {
        assert_eq!(frame.matches(text).count(), 1, "{text}\n{frame}");
    }
    tui.type_line("What changed?").unwrap();
    see(&mut tui, "The second turn answered.");
    println!("--- second turn\n{}", tui.frame().text());
    leave(&mut tui);
    let turns = service.operations("turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["prompt"], "What changed?");
    assert_eq!(service.posts("/v1/threads").len(), 1);
    assert_eq!(service.operations("key").len(), 1);
}

#[test]
fn a_signed_out_cloud_task_starts_the_browser_sign_in_and_is_kept() {
    let service = Service {
        live: Some(Arc::default()),
        ..Service::default()
    };
    let origin = service.start();
    let workspace = make_sealed_workspace().expect("sealed workspace");
    let mut tui = launch(&workspace, &origin, &START);
    see(&mut tui, "Sign in to Codewhale to start this in the cloud.");
    see(&mut tui, "Your message is back in the input box.");
    println!("--- signed out\n{}", tui.frame().text());
    assert_eq!(service.posts("/api/cli/device/start").len(), 1);
    assert!(service.posts("/v1/threads").is_empty());

    sign_in(&workspace, &origin);
    press(&mut tui, super::qa_harness::keys::key::enter());
    answer_the_start_questions(&mut tui);
    see(&mut tui, "Allow once");
    assert_eq!(
        service.operations("turn")[0]["prompt"],
        "Fix the login test"
    );
    leave(&mut tui);
}

#[test]
fn a_message_after_reopening_starts_a_sleeping_computer_and_keeps_the_conversation() {
    use super::qa_harness::keys::key;
    let live = Arc::<Mutex<Live>>::default();
    let service = Service {
        live: Some(live.clone()),
        ..Service::default()
    };
    let origin = service.start();
    let workspace = home(&origin);
    let mut tui = launch(&workspace, &origin, &START);
    answer_the_start_questions(&mut tui);
    see(&mut tui, "Allow once");
    let output = leave(&mut tui);
    assert!(output.contains("Still running in the cloud."), "{output}");

    live.lock().unwrap().asleep = true;
    let mut tui = resume(&workspace, &origin, THREAD);
    see(&mut tui, "Asleep. Send a message to start it.");
    println!("--- asleep\n{}", tui.frame().text());
    press(&mut tui, key::esc());
    tui.type_line("What changed?").unwrap();
    see(&mut tui, "Start build-box in the United States?");
    println!("--- start question\n{}", tui.frame().text());
    assert!(service.posts("/api/computers/box-1/start").is_empty());
    press(&mut tui, "1");
    see(&mut tui, " key from this computer");
    press(&mut tui, "1");
    see(&mut tui, "The second turn answered.");
    println!("--- awake again\n{}", tui.frame().text());
    leave(&mut tui);
    assert_eq!(service.posts("/api/computers/box-1/start").len(), 1);
    assert_eq!(service.posts("/v1/threads").len(), 1);
    assert_eq!(service.operations("turn").len(), 2);
    assert!(service.operations("steer").is_empty());
    assert!(service.operations("stop").is_empty());
}

#[test]
fn a_flag_the_cloud_cannot_honour_is_refused_before_any_request() {
    let service = Service::default();
    let origin = service.start();
    let workspace = home(&origin);
    for args in [
        ["--sandbox-mode", "read-only", "--cloud", "Fix it"],
        ["--api-key", "unused-test-value", "resume", THREAD],
    ] {
        let mut tui = launch(&workspace, &origin, &args);
        let code = tui.wait_for_exit(WAIT);
        let output = String::from_utf8_lossy(&tui.transcript()).into_owned();
        assert_ne!(code, Some(0), "{output}");
        let line = format!("{} doesn't work with a cloud conversation.", args[0]);
        assert!(output.contains(&line), "{output}");
        assert!(!output.contains("unused-test-value"), "{output}");
    }
    assert!(service.requests.lock().unwrap().is_empty());
}
