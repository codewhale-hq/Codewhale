use std::io::{BufReader, Write};
use std::net::{TcpListener, TcpStream};

use codewhale_secrets::account::{AccountSession, AccountSessionStore};
use codewhale_secrets::{InMemoryKeyringStore, Secrets};

use super::*;

const THREAD: &str = "thread-1";

struct Seen {
    method: String,
    path: String,
    bearer: String,
    last_event_id: String,
    key: Option<String>,
    body: Value,
}

enum Reply {
    Json(u16, Value),
    Stream(String),
    Hold(String),
}

struct Service {
    origin: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    held: Arc<Mutex<Vec<TcpStream>>>,
}

impl Service {
    fn start(reply: impl Fn(&Seen, usize) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let held = Arc::new(Mutex::new(Vec::new()));
        let (requests, streams) = (seen.clone(), held.clone());
        let reply = Arc::new(reply);
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let (requests, streams, reply) = (requests.clone(), streams.clone(), reply.clone());
                std::thread::spawn(move || {
                    let _ = answer(socket, &requests, &streams, &*reply);
                });
            }
        });
        Self { origin, seen, held }
    }

    fn requests<T>(&self, read: impl Fn(&Seen) -> Option<T>) -> Vec<T> {
        self.seen.lock().unwrap().iter().filter_map(read).collect()
    }

    fn push(&self, text: &str) {
        for socket in self.held.lock().unwrap().iter_mut() {
            socket.write_all(text.as_bytes()).unwrap();
            socket.flush().unwrap();
        }
    }
}

fn answer(
    mut socket: TcpStream,
    requests: &Mutex<Vec<Seen>>,
    streams: &Mutex<Vec<TcpStream>>,
    reply: &(dyn Fn(&Seen, usize) -> Reply + Send + Sync),
) -> io::Result<()> {
    let mut reader = BufReader::new(socket.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let mut request = Seen {
        method: parts.next().unwrap_or_default().to_string(),
        path: parts.next().unwrap_or_default().to_string(),
        bearer: String::new(),
        last_event_id: String::new(),
        key: None,
        body: Value::Null,
    };
    let mut length = 0_usize;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let Some((name, value)) = header.trim_end().split_once(':') else {
            break;
        };
        let value = value.trim().to_string();
        match name.to_ascii_lowercase().as_str() {
            "authorization" => request.bearer = value.replace("Bearer ", ""),
            "idempotency-key" => request.key = Some(value),
            "last-event-id" => request.last_event_id = value,
            "content-length" => length = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    request.body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let key = request.path.split('?').next().unwrap().to_string();
    let mut all = requests.lock().unwrap();
    let earlier = all
        .iter()
        .filter(|seen| seen.path.split('?').next() == Some(key.as_str()))
        .count();
    let reply = reply(&request, earlier);
    all.push(request);
    drop(all);
    let (status, kind, body, hold) = match reply {
        Reply::Json(status, value) => (status, "application/json", value.to_string(), false),
        Reply::Stream(text) => (200, "text/event-stream", text, false),
        Reply::Hold(text) => (200, "text/event-stream", text, true),
    };
    write!(
        socket,
        "HTTP/1.1 {status} OK\r\ncontent-type: {kind}\r\nconnection: close\r\n"
    )?;
    if !hold {
        write!(socket, "content-length: {}\r\n", body.len())?;
    }
    write!(socket, "\r\n{body}")?;
    socket.flush()?;
    if hold {
        streams.lock().unwrap().push(socket);
    }
    Ok(())
}

fn bundle(user: &str, token: &str) -> AuthBundle {
    let later = (chrono::Utc::now() + chrono::Duration::hours(6)).to_rfc3339();
    AuthBundle {
        token_type: "Bearer".into(),
        access_token: token.into(),
        refresh_token: format!("refresh-{token}"),
        session: Some(AccountSession {
            id: "session-1".into(),
            expires_at: later.clone(),
            refresh_expires_at: later,
            ..AccountSession::default()
        }),
        user: Some(CloudUser {
            id: user.into(),
            ..CloudUser::default()
        }),
    }
}

fn client(
    service: &Service,
    signed_in: Option<AuthBundle>,
) -> (AccountClient, AccountSessionStore) {
    let base = validate_api_base(&service.origin).unwrap();
    let secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
    let store = AccountSessionStore::new(secrets, None, &base.display);
    if let Some(bundle) = signed_in {
        sign_in(&store, bundle);
    }
    let client = AccountClient {
        transport: ReqwestTransport::new(base.url).unwrap(),
        store: store.clone(),
        profile: "default".into(),
        api_base: base.display,
    };
    (client, store)
}

fn sign_in(store: &AccountSessionStore, bundle: AuthBundle) {
    let current = store.snapshot().unwrap();
    assert!(store.save_if_unchanged(&current, bundle).unwrap().is_some());
}

fn fast() -> Pace {
    let short = Duration::from_millis(20);
    Pace {
        idle: Duration::from_secs(5),
        retry_base: short,
        retry_cap: short,
        throttled: short,
        identity: short,
        busy_read: short,
        status: short,
    }
}

fn frame(cursor: u64, previous: u64, name: &str) -> String {
    let data = json!({
        "cursor": cursor, "previous_cursor": previous, "membership_revision": 0,
        "source": "engine",
        "event": { "seq": cursor * 10, "event": name, "turn_id": "turn-1", "payload": {} },
    });
    format!("id: {cursor}\nevent: envelope\ndata: {data}\n\n")
}

fn basics(request: &Seen, status: &str) -> Option<Reply> {
    let path = request.path.split('?').next().unwrap();
    Some(Reply::Json(
        200,
        match (request.method.as_str(), path) {
            ("GET", "/v1/threads/thread-1") => json!({
                "thread": { "id": THREAD, "userId": "user-1", "title": "Fix the build", "computerId": "box-1" },
                "membership": { "role": "owner", "revision": 0 },
            }),
            ("GET", "/v1/threads/thread-1/computer") => json!({
                "threadId": THREAD, "computerId": "box-1", "runtimeThreadId": "thr_1", "state": "bound",
            }),
            ("POST", "/v1/threads/thread-1/computer") => json!({
                "threadId": THREAD, "computerId": "box-1", "runtimeThreadId": "thr_1", "state": "bound",
                "result": {
                    "thread": { "workspace": "/work/shop" },
                    "pending_approvals": [{ "id": "approval-1", "tool_name": "exec_shell" }],
                    "pending_user_inputs": [],
                },
            }),
            ("GET", "/api/computers/box-1") => json!({
                "computer": { "id": "box-1", "ownerId": "user-1", "name": "build-box", "status": status },
            }),
            _ => return None,
        },
    ))
}

fn wait_for(
    session: &CloudSession,
    mut done: impl FnMut(&CloudSessionUpdate) -> bool,
) -> Vec<CloudSessionUpdate> {
    let until = Instant::now() + Duration::from_secs(10);
    let mut updates = Vec::new();
    while Instant::now() < until {
        match session.try_next() {
            Some(update) => {
                let found = done(&update);
                updates.push(update);
                if found {
                    return updates;
                }
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("the expected update never arrived: {updates:?}");
}

fn event_name(update: &CloudSessionUpdate) -> Option<&str> {
    match update {
        CloudSessionUpdate::Event { event, .. } => event["event"].as_str(),
        _ => None,
    }
}

fn is_event(name: &'static str) -> impl FnMut(&CloudSessionUpdate) -> bool {
    move |update| event_name(update) == Some(name)
}

#[test]
fn stored_history_arrives_first_then_the_live_read_adds_pending_requests() {
    let service = Service::start(|request, _| {
        basics(request, "running").unwrap_or_else(|| {
            Reply::Hold(format!(
                ": open\n\n{}{}",
                frame(3, 0, "turn.started"),
                frame(4, 3, "item.started")
            ))
        })
    });
    let (client, _) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    assert_eq!(
        session.info,
        CloudSessionInfo {
            thread_id: THREAD.into(),
            title: "Fix the build".into(),
            computer_id: Some("box-1".into()),
            computer: "build-box".into(),
            shared: false,
            asleep: false,
        }
    );
    let mut pending = false;
    let mut item = false;
    let updates = wait_for(&session, |update| {
        pending |= matches!(update, CloudSessionUpdate::Pending { .. });
        item |= event_name(update) == Some("item.started");
        pending && item
    });
    assert!(updates.contains(&CloudSessionUpdate::Pending {
        approvals: vec![json!({ "id": "approval-1", "tool_name": "exec_shell" })],
        inputs: Vec::new(),
        folder: Some("/work/shop".into()),
    }));
    let streams = service.requests(|seen| {
        seen.path
            .contains("/envelopes")
            .then(|| (seen.path.clone(), seen.last_event_id.clone()))
    });
    assert_eq!(
        streams,
        [(
            "/v1/threads/thread-1/envelopes?stream=1&since_seq=0".to_string(),
            "0".to_string()
        )]
    );
}

#[test]
fn a_dropped_connection_resumes_after_the_last_cursor_without_repeats() {
    let service = Service::start(|request, earlier| {
        basics(request, "running").unwrap_or_else(|| match earlier {
            0 => Reply::Stream(frame(1, 0, "a") + &frame(2, 1, "b")),
            _ => Reply::Hold(frame(2, 1, "b") + &frame(3, 2, "c")),
        })
    });
    let (client, _) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    let updates = wait_for(&session, is_event("c"));
    let events: Vec<_> = updates.iter().filter_map(event_name).collect();
    assert_eq!(events, ["a", "b", "c"]);
    assert!(updates.contains(&CloudSessionUpdate::Disconnected));
    assert!(!updates.contains(&CloudSessionUpdate::Reset));
    let cursors = service.requests(|seen| {
        seen.path
            .contains("/envelopes")
            .then(|| seen.last_event_id.clone())
    });
    assert_eq!(cursors, ["0", "2"]);
}

#[test]
fn a_cursor_gap_reloads_the_whole_history_once() {
    let service = Service::start(|request, earlier| {
        basics(request, "running").unwrap_or_else(|| match earlier {
            0 => Reply::Hold(frame(1, 0, "a") + &frame(4, 3, "d")),
            _ => Reply::Hold(
                frame(1, 0, "a") + &frame(2, 1, "b") + &frame(3, 2, "c") + &frame(4, 3, "d"),
            ),
        })
    });
    let (client, _) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    let updates = wait_for(&session, is_event("d"));
    let reset = updates
        .iter()
        .position(|update| *update == CloudSessionUpdate::Reset)
        .expect("a gap clears the partial history");
    let after: Vec<_> = updates[reset..].iter().filter_map(event_name).collect();
    assert_eq!(after, ["a", "b", "c", "d"]);
}

#[test]
fn an_expired_token_is_refreshed_and_the_stream_continues() {
    let service = Service::start(|request, _| {
        if let Some(reply) = basics(request, "running") {
            return reply;
        }
        if request.path.contains("/envelopes") {
            return if request.bearer == "token-2" {
                Reply::Hold(frame(1, 0, "a"))
            } else {
                Reply::Json(401, json!({ "error": { "code": "token_expired" } }))
            };
        }
        Reply::Json(
            200,
            serde_json::to_value(bundle("user-1", "token-2")).unwrap(),
        )
    });
    let (client, store) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    wait_for(&session, is_event("a"));
    let stored = store.snapshot().unwrap().load().unwrap().unwrap();
    assert_eq!(stored.bundle.access_token, "token-2");
}

#[test]
fn a_token_refreshed_elsewhere_is_not_a_sign_out() {
    let stored = Arc::new(std::sync::OnceLock::<AccountSessionStore>::new());
    let elsewhere = stored.clone();
    let service = Service::start(move |request, _| {
        if let Some(reply) = basics(request, "running") {
            return reply;
        }
        assert!(request.path.contains("/envelopes"), "{}", request.path);
        if request.bearer == "token-2" {
            return Reply::Hold(frame(1, 0, "a"));
        }
        let mut expired = bundle("user-1", "token-1");
        let session = expired.session.as_mut().unwrap();
        session.expires_at = "2020-01-01T00:00:00Z".into();
        session.refresh_expires_at = session.expires_at.clone();
        sign_in(elsewhere.get().unwrap(), expired);
        Reply::Json(401, json!({ "error": { "code": "token_expired" } }))
    });
    let (client, store) = client(&service, Some(bundle("user-1", "token-1")));
    assert!(stored.set(store.clone()).is_ok());
    let pace = Pace {
        retry_base: Duration::from_millis(500),
        retry_cap: Duration::from_millis(500),
        ..fast()
    };
    let session = client.open_cloud_session_paced(THREAD, pace).unwrap();
    let mut renewed = false;
    let updates = wait_for(&session, |update| {
        if *update == CloudSessionUpdate::Disconnected && !renewed {
            sign_in(&store, bundle("user-1", "token-2"));
            renewed = true;
        }
        is_event("a")(update) || matches!(update, CloudSessionUpdate::Ended(_))
    });
    assert!(renewed, "{updates:?}");
    assert_eq!(
        updates.last().and_then(event_name),
        Some("a"),
        "{updates:?}"
    );
}

#[test]
fn a_session_saved_again_by_another_command_still_opens() {
    let service = Service::start(|request, _| basics(request, "running").unwrap());
    let (client, store) = client(&service, Some(bundle("user-1", "token-1")));
    let mut tries = 0;
    let found = client.settled_account(|| {
        tries += 1;
        if tries == 1 {
            return Ok(None);
        }
        client.fresh_auth(None)
    });
    assert_eq!((found, tries), (Ok("user-1".into()), 2));

    let mut tries = 0;
    let found = client.settled_account(|| {
        tries += 1;
        Ok(None)
    });
    assert_eq!((found, tries), (Err(CloudSessionOpenError::SignedOut), 3));

    store.clear().unwrap();
    let mut tries = 0;
    let found = client.settled_account(|| {
        tries += 1;
        Ok(None)
    });
    assert_eq!((found, tries), (Err(CloudSessionOpenError::SignedOut), 1));
}

#[test]
fn a_second_refusal_after_the_refresh_ends_the_stream() {
    let service = Service::start(|request, _| {
        if let Some(reply) = basics(request, "running") {
            return reply;
        }
        if request.path.contains("/envelopes") {
            return Reply::Json(401, json!({}));
        }
        Reply::Json(
            200,
            serde_json::to_value(bundle("user-1", "token-2")).unwrap(),
        )
    });
    let (client, _) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    let ended = CloudSessionUpdate::Ended(CloudSessionEnd::SignedOut);
    wait_for(&session, |update| *update == ended);
}

#[test]
fn signing_out_or_changing_account_ends_an_open_stream() {
    for (next, end) in [
        (None, CloudSessionEnd::SignedOut),
        (
            Some(bundle("user-2", "token-9")),
            CloudSessionEnd::AccountChanged,
        ),
    ] {
        let service = Service::start(|request, _| {
            basics(request, "running").unwrap_or_else(|| Reply::Hold(frame(1, 0, "a")))
        });
        let (client, store) = client(&service, Some(bundle("user-1", "token-1")));
        let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
        wait_for(&session, is_event("a"));
        match next {
            Some(bundle) => sign_in(&store, bundle),
            None => {
                let current = store.snapshot().unwrap();
                store.clear_if_unchanged(&current).unwrap();
            }
        }
        wait_for(&session, |update| *update == CloudSessionUpdate::Ended(end));
        service.push(&frame(2, 1, "late"));
        std::thread::sleep(Duration::from_millis(100));
        assert!(session.try_next().is_none());
    }
}

#[test]
fn lost_access_ends_the_stream() {
    let service = Service::start(|request, _| {
        basics(request, "running").unwrap_or_else(|| {
            Reply::Hold("event: membership.changed\ndata: {\"reason\":\"removed\"}\n\n".into())
        })
    });
    let (client, _) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    let ended = CloudSessionUpdate::Ended(CloudSessionEnd::AccessLost);
    wait_for(&session, |update| *update == ended);
}

#[test]
fn a_stopped_computer_streams_stored_history_and_is_never_asked_to_read() {
    let service = Service::start(|request, _| {
        basics(request, "suspended").unwrap_or_else(|| Reply::Hold(frame(1, 0, "a")))
    });
    let (client, _) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    assert!(session.info.asleep);
    wait_for(&session, is_event("a"));
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        service
            .requests(|seen| (seen.method == "POST").then_some(()))
            .is_empty()
    );
}

#[test]
fn a_session_never_sends_anything_but_reads_and_closing_it_sends_nothing() {
    let service = Service::start(|request, _| {
        basics(request, "running").unwrap_or_else(|| Reply::Hold(frame(1, 0, "turn.started")))
    });
    let (client, _) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    wait_for(&session, is_event("turn.started"));
    let mut reads = 0;
    wait_for(&session, |update| {
        reads += usize::from(matches!(update, CloudSessionUpdate::Pending { .. }));
        reads == 3
    });
    drop(session);
    std::thread::sleep(Duration::from_millis(400));
    let after_close = service.seen.lock().unwrap().len();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(service.seen.lock().unwrap().len(), after_close);
    for (method, path, kind) in service.requests(|seen| {
        (seen.method != "GET").then(|| {
            (
                seen.method.clone(),
                seen.path.clone(),
                seen.body["operation"]["kind"].clone(),
            )
        })
    }) {
        assert_eq!(method, "POST");
        assert_eq!(path, "/v1/threads/thread-1/computer");
        assert_eq!(kind, "read");
    }
}

#[test]
fn opening_says_why_it_could_not() {
    let missing = Service::start(|_, _| Reply::Json(404, json!({})));
    let (signed_out, _) = client(&missing, None);
    assert_eq!(
        signed_out.open_cloud_session(THREAD).err(),
        Some(CloudSessionOpenError::SignedOut)
    );
    let (signed_in, _) = client(&missing, Some(bundle("user-1", "token-1")));
    assert_eq!(
        signed_in.open_cloud_session(THREAD).err(),
        Some(CloudSessionOpenError::NotFound)
    );
    let busy = Service::start(|_, _| Reply::Json(503, json!({})));
    let (offline, _) = client(&busy, Some(bundle("user-1", "token-1")));
    assert_eq!(
        offline.open_cloud_session(THREAD).err(),
        Some(CloudSessionOpenError::Unreachable)
    );
    let unbound = Service::start(|request, _| {
        if request.path == "/v1/threads/thread-1" {
            Reply::Json(
                200,
                json!({ "thread": { "id": THREAD, "userId": "user-1" } }),
            )
        } else {
            Reply::Json(200, json!({ "threadId": THREAD, "state": "unbound" }))
        }
    });
    let (plain, _) = client(&unbound, Some(bundle("user-1", "token-1")));
    assert_eq!(
        plain.open_cloud_session(THREAD).err(),
        Some(CloudSessionOpenError::NoComputer)
    );
}

#[test]
fn frames_split_across_reads_and_multi_line_data_are_whole() {
    let control = Control::default();
    let text = ": open\n\nid: 1\r\nevent: envelope\r\ndata: {\"a\":\r\ndata: 1}\r\n\r\ndata: cut";
    let mut reader = BufReader::with_capacity(3, text.as_bytes());
    let frame = next_frame(&mut reader, &control).unwrap().unwrap();
    assert_eq!(frame.event, "envelope");
    assert_eq!(frame.data, "{\"a\":\n1}");
    assert!(next_frame(&mut reader, &control).unwrap().is_none());
}

fn act(
    reply: impl Fn(&str, usize) -> Reply + Send + Sync + 'static,
    action: CloudAction,
) -> (CloudActionOutcome, Service) {
    let tries = std::sync::atomic::AtomicUsize::new(0);
    let service =
        Service::start(
            move |request, _| match request.body["operation"]["kind"].as_str() {
                Some(kind) if kind != "read" => reply(kind, tries.fetch_add(1, Ordering::SeqCst)),
                _ => basics(request, "running").unwrap_or_else(|| Reply::Hold(": open\n\n".into())),
            },
        );
    let (client, _) = client(&service, Some(bundle("user-1", "token-1")));
    let session = client.open_cloud_session_paced(THREAD, fast()).unwrap();
    session.act(7, action);
    let updates = wait_for(&session, |update| {
        matches!(update, CloudSessionUpdate::Acted { .. })
    });
    let Some(CloudSessionUpdate::Acted { id: 7, outcome }) = updates.last() else {
        panic!("no outcome: {updates:?}");
    };
    (outcome.clone(), service)
}

fn done() -> Reply {
    Reply::Json(
        200,
        json!({ "threadId": THREAD, "computerId": "box-1", "runtimeThreadId": "thr_1",
            "state": "bound", "result": {} }),
    )
}

fn sent(service: &Service) -> Vec<(Value, Option<String>)> {
    service.requests(|seen| {
        (seen.body["operation"].is_object() && seen.body["operation"]["kind"] != "read")
            .then(|| (seen.body.clone(), seen.key.clone()))
    })
}

#[test]
fn every_action_uses_the_account_threads_own_operation_and_computer() {
    let answers = json!([{ "id": "q1", "kind": "choice", "label": "Commit", "value": "Commit" }]);
    for (action, kind, request) in [
        (
            CloudAction::Steer {
                turn_id: "turn-1".into(),
                prompt: "Use tabs".into(),
            },
            "steer",
            json!({ "turnId": "turn-1", "prompt": "Use tabs" }),
        ),
        (
            CloudAction::Stop {
                turn_id: "turn-1".into(),
            },
            "stop",
            json!({ "turnId": "turn-1" }),
        ),
        (
            CloudAction::Approve {
                approval_id: "approval-1".into(),
                allow: true,
            },
            "approve",
            json!({ "id": "approval-1", "decision": "allow" }),
        ),
        (
            CloudAction::Approve {
                approval_id: "approval-1".into(),
                allow: false,
            },
            "approve",
            json!({ "id": "approval-1", "decision": "deny" }),
        ),
        (
            CloudAction::Answer {
                input_id: "input-1".into(),
                answers: answers.clone(),
            },
            "answer",
            json!({ "id": "input-1", "answers": answers }),
        ),
    ] {
        let (outcome, service) = act(|_, _| done(), action);
        assert_eq!(outcome, CloudActionOutcome::Done);
        let sent = sent(&service);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].0,
            json!({ "computerId": "box-1", "operation": { "kind": kind, "request": request } })
        );
        assert_eq!(sent[0].1.is_some(), kind == "steer");
    }
}

#[test]
fn an_unconfirmed_steer_is_repeated_once_with_the_same_key() {
    let steer = || CloudAction::Steer {
        turn_id: "turn-1".into(),
        prompt: "Use tabs".into(),
    };
    let lost = || Reply::Json(503, json!({ "code": "session_computer_unconfirmed" }));
    let (outcome, service) = act(
        move |_, tries| if tries == 0 { lost() } else { done() },
        steer(),
    );
    assert_eq!(outcome, CloudActionOutcome::Done);
    let keys = sent(&service);
    assert_eq!(keys.len(), 2);
    assert!(keys[0].1.is_some());
    assert_eq!(keys[0].1, keys[1].1);
    let (outcome, service) = act(move |_, _| lost(), steer());
    assert_eq!(outcome, CloudActionOutcome::Unconfirmed);
    assert_eq!(sent(&service).len(), 2);
}

#[test]
fn a_finished_turn_or_settled_request_is_told_apart_from_a_refusal() {
    let stop = || CloudAction::Stop {
        turn_id: "turn-1".into(),
    };
    let (outcome, _) = act(
        |_, _| Reply::Json(422, json!({ "code": "session_computer_request_invalid" })),
        stop(),
    );
    assert_eq!(outcome, CloudActionOutcome::NotPending);
    let (outcome, service) = act(
        |_, _| Reply::Json(409, json!({ "code": "session_computer_unavailable" })),
        stop(),
    );
    assert_eq!(
        outcome,
        CloudActionOutcome::Refused {
            code: "session_computer_unavailable".into()
        }
    );
    assert_eq!(sent(&service).len(), 1);
}

#[test]
fn an_action_that_worked_is_done_even_when_its_reply_was_lost() {
    for action in [
        CloudAction::Approve {
            approval_id: "approval-1".into(),
            allow: true,
        },
        CloudAction::Approve {
            approval_id: "approval-1".into(),
            allow: false,
        },
        CloudAction::Answer {
            input_id: "input-1".into(),
            answers: json!([]),
        },
        CloudAction::Stop {
            turn_id: "turn-1".into(),
        },
    ] {
        let (outcome, service) = act(
            |_, tries| {
                if tries == 0 {
                    Reply::Json(503, json!({ "code": "session_computer_unconfirmed" }))
                } else {
                    Reply::Json(422, json!({ "code": "session_computer_request_invalid" }))
                }
            },
            action.clone(),
        );
        assert_eq!(outcome, CloudActionOutcome::Done, "{action:?}");
        assert_eq!(sent(&service).len(), 2);
    }
}

#[test]
fn an_action_after_the_account_changes_is_never_sent() {
    let service = Service::start(|request, _| {
        basics(request, "running").unwrap_or_else(|| Reply::Hold(": open\n\n".into()))
    });
    let (client, store) = client(&service, Some(bundle("user-1", "token-1")));
    let slow = Pace {
        identity: Duration::from_secs(60),
        busy_read: Duration::from_secs(60),
        status: Duration::from_secs(60),
        ..fast()
    };
    let session = client.open_cloud_session_paced(THREAD, slow).unwrap();
    sign_in(&store, bundle("user-2", "token-2"));
    session.act(
        1,
        CloudAction::Stop {
            turn_id: "turn-1".into(),
        },
    );
    let updates = wait_for(&session, |update| {
        matches!(
            update,
            CloudSessionUpdate::Acted { .. } | CloudSessionUpdate::Ended(_)
        )
    });
    assert!(
        updates.iter().any(|update| *update
            == CloudSessionUpdate::Ended(CloudSessionEnd::AccountChanged)
            || *update
                == CloudSessionUpdate::Acted {
                    id: 1,
                    outcome: CloudActionOutcome::Refused {
                        code: "account_changed".into(),
                    },
                }),
        "{updates:?}"
    );
    assert!(sent(&service).is_empty());
}
