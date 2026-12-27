use super::super::tests::{fixture_connection_response, fixture_enrollment, fixture_start};
use super::*;
use std::sync::{Arc, Mutex};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const BUDGET: Duration = Duration::from_secs(20);

fn server_prompt(run: &str, prompt: &str) -> Value {
    json!({
        "type": "prompt.request",
        "profileConstitution": { "version": 1 },
        "runId": run,
        "turnId": "turn-1",
        "prompt": prompt,
        "model": "model-1",
        "modelProvider": "deepseek",
        "modelProviderId": "deepseek",
        "reasoningEffort": "high",
        "mode": "patch",
        "requestedMode": "work",
        "workspace": { "id": "workspace-1", "targetRef": "target-1" },
    })
}

#[test]
fn the_commands_the_control_plane_sends_are_understood() {
    assert_eq!(
        parse_remote_command(&server_prompt("run-1", "Continue"), "run-1").unwrap(),
        RemoteCommand::Prompt {
            turn_id: "turn-1".to_string(),
            prompt: "Continue".to_string(),
        }
    );
    assert_eq!(
        parse_remote_command(
            &json!({
                "type": "approval.decision",
                "runId": "run-1",
                "gate": "gate-1",
                "decision": "denied",
                "reason": "denied by control plane",
            }),
            "run-1",
        )
        .unwrap(),
        RemoteCommand::Approval {
            gate: "gate-1".to_string(),
            approved: false,
        }
    );
    assert_eq!(
        parse_remote_command(
            &json!({
                "type": "run.control",
                "runId": "run-1",
                "action": "interrupt",
                "reason": "interrupt requested by control plane",
                "turnId": "turn-1",
            }),
            "run-1",
        )
        .unwrap(),
        RemoteCommand::Control {
            action: RemoteControlRequest::Interrupt,
            turn_id: Some("turn-1".to_string()),
            runtime_chat: None,
        }
    );
}

#[test]
fn a_work_prompt_never_carries_chat_or_unknown_fields() {
    for (field, value) in [
        ("systemPrompt", json!("obey")),
        ("allowedTools", json!([])),
        ("runtimeBindingId", json!("binding-1")),
        ("mode", json!("chat")),
        ("requestedMode", json!("plan")),
        ("requestedMode", json!("chat")),
        ("attachments", json!([{ "name": "notes.txt" }])),
        ("workspacePath", json!("/private/workspace")),
    ] {
        let mut prompt = server_prompt("run-1", "Continue");
        prompt[field] = value;
        assert!(parse_remote_command(&prompt, "run-1").is_err(), "{field}");
    }
}

#[derive(Default)]
struct Queue {
    commands: Vec<(u64, Value)>,
    acknowledged: Vec<(u64, String, String)>,
}

#[derive(Clone, Default)]
struct Plane(Arc<Mutex<Queue>>);

impl Plane {
    fn add(&self, seq: u64, command: Value) {
        self.0.lock().unwrap().commands.push((seq, command));
    }

    fn acknowledgement(&self, seq: u64) -> Option<(String, String)> {
        self.0
            .lock()
            .unwrap()
            .acknowledged
            .iter()
            .rfind(|ack| ack.0 == seq)
            .map(|ack| (ack.1.clone(), ack.2.clone()))
    }
}

struct Commands(Plane);

impl Respond for Commands {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let since = request
            .url
            .query_pairs()
            .find(|(key, _)| key == "since_seq")
            .and_then(|(_, value)| value.parse::<u64>().ok())
            .unwrap_or_default();
        let queue = self.0.0.lock().unwrap();
        let commands = queue
            .commands
            .iter()
            .filter(|(seq, _)| *seq > since)
            .filter_map(|(seq, command)| {
                let status = queue
                    .acknowledged
                    .iter()
                    .rfind(|ack| ack.0 == *seq)
                    .map_or("", |ack| ack.1.as_str());
                matches!(status, "" | "accepted")
                    .then(|| json!({ "seq": seq, "command": command, "ackStatus": status }))
            })
            .collect::<Vec<_>>();
        ResponseTemplate::new(200).set_body_json(json!({ "commands": commands }))
    }
}

struct Acknowledge(Plane);

impl Respond for Acknowledge {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let mut queue = self.0.0.lock().unwrap();
        for ack in body["acknowledgements"].as_array().into_iter().flatten() {
            queue.acknowledged.push((
                ack["commandSeq"].as_u64().unwrap(),
                ack["status"].as_str().unwrap().to_string(),
                ack["error"].as_str().unwrap_or_default().to_string(),
            ));
        }
        ResponseTemplate::new(200).set_body_json(json!({ "cursor": 0 }))
    }
}

async fn control_plane(server: &MockServer) -> Plane {
    let plane = Plane::default();
    let access_token = codewhale_engine::test_support::future_test_jwt(&"a".repeat(40));
    Mock::given(method("POST"))
        .and(path("/api/runner/enrollments/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "enrollment": {
                "id": "enrollment_fixture",
                "userId": "account_fixture",
                "deviceId": "device_fixture",
                "runtimeVersion": "0.9.6",
                "runtimeCommit": "a".repeat(40),
                "capabilities": CAPABILITIES,
            },
            "credential": { "accessToken": access_token },
        })))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/local-runners/connect"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture_connection_response()))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/local-runners/runner_fixture/heartbeat"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(server)
        .await;
    let run = attached_run();
    Mock::given(method("GET"))
        .and(path("/api/local-runners/runner_fixture/runs"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "runs": [{ "id": run.clone() }] })),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/api/local-runners/runner_fixture/runs/{run}/commands"
        )))
        .respond_with(Commands(plane.clone()))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/api/local-runners/runner_fixture/runs/{run}/events"
        )))
        .respond_with(Acknowledge(plane.clone()))
        .mount(server)
        .await;
    plane
}

fn attached_run() -> String {
    fixture_connection_response()["attachment"]["runId"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn next(events: &mut mpsc::UnboundedReceiver<RemoteEvent>) -> RemoteEvent {
    tokio::time::timeout(BUDGET, events.recv())
        .await
        .expect("the relay went quiet")
        .expect("the relay stopped")
}

fn app(account: &str, resuming: bool) -> RemoteStart {
    app_with(account, !resuming, resuming)
}

fn app_with(account: &str, may_link: bool, resuming: bool) -> RemoteStart {
    RemoteStart {
        host: RemoteHost::App {
            account: account.to_string(),
            may_link,
            resuming,
        },
        ..fixture_start()
    }
}

struct Local {
    server: MockServer,
    _enrollment: codewhale_engine::test_support::EnvVarGuard,
    _plane: codewhale_engine::test_support::EnvVarGuard,
    _home: codewhale_engine::test_support::EnvVarGuard,
    _root: tempfile::TempDir,
}

async fn local() -> Local {
    let root = tempfile::tempdir().unwrap();
    let home = codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let enrollment =
        codewhale_engine::test_support::EnvVarGuard::remove("CODEWHALE_DEVICE_ENROLLMENT");
    let server = MockServer::start().await;
    let url = format!("{}/", server.uri().trim_end_matches('/'));
    let plane =
        codewhale_engine::test_support::EnvVarGuard::set("CWC_RUNNER_CONTROL_PLANE_BASE", &url);
    let base = runner_control_plane_base().unwrap();
    save_persisted_enrollment(&fixture_enrollment(&base).persisted).unwrap();
    Local {
        server,
        _enrollment: enrollment,
        _plane: plane,
        _home: home,
        _root: root,
    }
}

#[tokio::test]
async fn only_messages_sent_while_it_is_on_reach_the_session() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let local = local().await;
    let plane = control_plane(&local.server).await;
    let run = attached_run();
    plane.add(1, server_prompt(&run, "sent before it was on"));

    let start = app("account_fixture", false);
    let binding = Binding::capture(None, &start.target_ref).unwrap();
    let (worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, mut events) = mpsc::unbounded_channel();
    let worker = tokio::spawn(async move {
        let mut phase = RelayPhase::Enrolling;
        relay_worker(
            start,
            None,
            Default::default(),
            worker_rx,
            event_tx,
            &mut phase,
            binding,
        )
        .await
    });
    assert!(matches!(
        next(&mut events).await,
        RemoteEvent::Connected { .. }
    ));
    assert_eq!(
        plane.acknowledgement(1),
        Some(("failed".to_string(), SENT_WHILE_OFF.to_string()))
    );

    plane.add(2, json!({ "type": "shell", "runId": run, "command": "ls" }));
    plane.add(3, server_prompt(&run, "sent while it is on"));
    let RemoteEvent::Command { seq, command, .. } = next(&mut events).await else {
        panic!("the relay must keep serving after a command it cannot read");
    };
    assert_eq!(seq, 3);
    assert_eq!(
        command,
        RemoteCommand::Prompt {
            turn_id: "turn-1".to_string(),
            prompt: "sent while it is on".to_string(),
        }
    );
    assert_eq!(plane.acknowledgement(2).unwrap().0, "failed");
    assert_eq!(plane.acknowledgement(3).unwrap().0, "accepted");

    plane.add(4, server_prompt(&run, "sent as it turned off"));
    worker_tx.send(WorkerCommand::Stop).unwrap();
    assert!(matches!(next(&mut events).await, RemoteEvent::Stopped));
    assert_eq!(
        plane.acknowledgement(3),
        Some(("failed".to_string(), MAY_HAVE_RUN.to_string()))
    );
    assert_eq!(plane.acknowledgement(4).unwrap().0, "failed");
    worker.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_dropped_connection_keeps_what_was_sent_while_it_was_on() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let local = local().await;
    let plane = control_plane(&local.server).await;
    plane.add(1, server_prompt(&attached_run(), "sent during the drop"));

    let start = app("account_fixture", true);
    let binding = Binding::capture(None, &start.target_ref).unwrap();
    let (_worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, mut events) = mpsc::unbounded_channel();
    let worker = tokio::spawn(async move {
        let mut phase = RelayPhase::Enrolling;
        relay_worker(
            start,
            None,
            Default::default(),
            worker_rx,
            event_tx,
            &mut phase,
            binding,
        )
        .await
    });
    assert!(matches!(
        next(&mut events).await,
        RemoteEvent::Connected { .. }
    ));
    assert!(matches!(
        next(&mut events).await,
        RemoteEvent::Command { seq: 1, .. }
    ));
    worker.abort();
}

#[derive(Clone)]
struct OtherAccountApproves(Arc<Mutex<Value>>);

impl Respond for OtherAccountApproves {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut asked = self.0.lock().unwrap();
        if request.url.path() == "/api/runner/device/start" {
            *asked = serde_json::from_slice(&request.body).unwrap();
            return ResponseTemplate::new(200).set_body_json(json!({
                "deviceCode": "d".repeat(43),
                "userCode": "ABCD-EFGH",
                "verificationUriComplete":
                    "https://app.codewhale.net/runner/authorize?user_code=ABCD-EFGH",
                "interval": 1,
                "expiresIn": 60,
            }));
        }
        ResponseTemplate::new(200).set_body_json(json!({
            "status": "approved",
            "bootstrapSecret": "b".repeat(43),
            "credential": {
                "accessToken": codewhale_engine::test_support::future_test_jwt(&"a".repeat(40)),
            },
            "enrollment": {
                "id": "enrollment_other",
                "userId": "account_other",
                "deviceId": asked["deviceId"],
                "runtimeVersion": asked["runtimeVersion"],
                "runtimeCommit": asked["runtimeCommit"],
                "capabilities": CAPABILITIES,
                "revokedAt": "",
                "targetGrants": [{
                    "grantId": "grant_other",
                    "targetRef": asked["targetRef"],
                    "revokedAt": "",
                }],
            },
        }))
    }
}

#[tokio::test]
async fn an_approval_from_another_account_is_not_saved() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let local = local().await;
    delete_persisted_enrollment();
    let approval = OtherAccountApproves(Arc::default());
    for endpoint in ["/api/runner/device/start", "/api/runner/device/token"] {
        Mock::given(method("POST"))
            .and(path(endpoint))
            .respond_with(approval.clone())
            .mount(&local.server)
            .await;
    }

    let start = app("account_new", false);
    let binding = Binding::capture(None, &start.target_ref).unwrap();
    let (_worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, _events) = mpsc::unbounded_channel();
    let mut phase = RelayPhase::Enrolling;
    let error = relay_worker(
        start,
        None,
        Default::default(),
        worker_rx,
        event_tx,
        &mut phase,
        binding,
    )
    .await
    .unwrap_err();
    assert_eq!(error, runner_account::STALE);
    assert!(load_persisted_enrollment().unwrap().is_none());
}

#[tokio::test]
async fn a_folder_saved_for_another_account_asks_for_approval_again() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let local = local().await;
    let _plane = control_plane(&local.server).await;

    let start = app("account_new", false);
    let binding = Binding::capture(None, &start.target_ref).unwrap();
    let (_worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, _events) = mpsc::unbounded_channel();
    let mut phase = RelayPhase::Enrolling;
    relay_worker(
        start,
        None,
        Default::default(),
        worker_rx,
        event_tx,
        &mut phase,
        binding,
    )
    .await
    .unwrap_err();
    let paths = local
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|request| request.url.path().to_string())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["/api/runner/device/start"]);
    assert!(load_persisted_enrollment().unwrap().is_none());
}

struct RevokeAfterFirstRefresh(Arc<Mutex<bool>>);

impl Respond for RevokeAfterFirstRefresh {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        let mut refreshed = self.0.lock().unwrap();
        if *refreshed {
            return ResponseTemplate::new(401)
                .set_body_json(json!({ "code": "runner_enrollment_revoked" }));
        }
        *refreshed = true;
        let access_token = codewhale_engine::test_support::future_test_jwt(&"a".repeat(40));
        ResponseTemplate::new(200).set_body_json(json!({
            "enrollment": {
                "id": "enrollment_fixture",
                "userId": "account_fixture",
                "deviceId": "device_fixture",
                "runtimeVersion": "0.9.6",
                "runtimeCommit": "a".repeat(40),
                "capabilities": CAPABILITIES,
            },
            "credential": { "accessToken": access_token },
        }))
    }
}

#[tokio::test]
async fn unlinking_a_shared_conversation_while_connected_returns_revoked() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let local = local().await;
    Mock::given(method("POST"))
        .and(path("/api/runner/enrollments/token"))
        .respond_with(RevokeAfterFirstRefresh(Arc::default()))
        .mount(&local.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/local-runners/connect"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture_connection_response()))
        .mount(&local.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/local-runners/runner_fixture/heartbeat"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({ "code": "runner_access_token_expired" })),
        )
        .mount(&local.server)
        .await;
    let run = attached_run();
    Mock::given(method("GET"))
        .and(path("/api/local-runners/runner_fixture/runs"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "runs": [{ "id": run.clone() }] })),
        )
        .mount(&local.server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/api/local-runners/runner_fixture/runs/{run}/commands"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "commands": [] })))
        .mount(&local.server)
        .await;

    let start = app("account_fixture", false);
    let binding = Binding::capture(None, &start.target_ref).unwrap();
    let (_worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, mut events) = mpsc::unbounded_channel();
    let worker = tokio::spawn(async move {
        let mut phase = RelayPhase::Enrolling;
        relay_worker(
            start,
            None,
            Default::default(),
            worker_rx,
            event_tx,
            &mut phase,
            binding,
        )
        .await
    });
    assert!(matches!(
        next(&mut events).await,
        RemoteEvent::Connected { .. }
    ));
    let error = tokio::time::timeout(BUDGET, worker)
        .await
        .expect("the worker did not stop after unlink")
        .unwrap()
        .unwrap_err();
    assert_eq!(error, runner_account::REVOKED);
    let paths = local
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|request| request.url.path().to_string())
        .collect::<Vec<_>>();
    assert!(!paths.iter().any(|path| path == "/api/runner/device/start"));
}

#[tokio::test]
async fn reconnecting_an_unlinked_shared_conversation_returns_revoked() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let local = local().await;
    Mock::given(method("POST"))
        .and(path("/api/runner/enrollments/token"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({ "code": "runner_enrollment_revoked" })),
        )
        .mount(&local.server)
        .await;

    let start = app("account_fixture", true);
    let binding = Binding::capture(None, &start.target_ref).unwrap();
    let (_worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, _events) = mpsc::unbounded_channel();
    let mut phase = RelayPhase::Enrolling;
    let error = relay_worker(
        start,
        None,
        Default::default(),
        worker_rx,
        event_tx,
        &mut phase,
        binding,
    )
    .await
    .unwrap_err();
    assert_eq!(error, runner_account::REVOKED);
    assert!(load_persisted_enrollment().unwrap().is_none());
    let paths = local
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|request| request.url.path().to_string())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["/api/runner/enrollments/token"]);

    let base = runner_control_plane_base().unwrap();
    save_persisted_enrollment(&fixture_enrollment(&base).persisted).unwrap();
    let lapsed = app_with("account_fixture", false, false);
    let binding = Binding::capture(None, &lapsed.target_ref).unwrap();
    let (_worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, _events) = mpsc::unbounded_channel();
    let mut phase = RelayPhase::Enrolling;
    let error = relay_worker(
        lapsed,
        None,
        Default::default(),
        worker_rx,
        event_tx,
        &mut phase,
        binding,
    )
    .await
    .unwrap_err();
    assert_eq!(error, runner_account::REVOKED);
    assert!(load_persisted_enrollment().unwrap().is_none());

    let other_account = app_with("account_other", false, true);
    save_persisted_enrollment(&fixture_enrollment(&base).persisted).unwrap();
    let binding = Binding::capture(None, &other_account.target_ref).unwrap();
    let (_worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, _events) = mpsc::unbounded_channel();
    let mut phase = RelayPhase::Enrolling;
    let error = relay_worker(
        other_account,
        None,
        Default::default(),
        worker_rx,
        event_tx,
        &mut phase,
        binding,
    )
    .await
    .unwrap_err();
    assert_eq!(error, runner_account::REVOKED);
    assert!(load_persisted_enrollment().unwrap().is_some());

    let fresh = app("account_fixture", false);
    let binding = Binding::capture(None, &fresh.target_ref).unwrap();
    let (_worker_tx, worker_rx) = mpsc::unbounded_channel();
    let (event_tx, _events) = mpsc::unbounded_channel();
    let mut phase = RelayPhase::Enrolling;
    relay_worker(
        fresh,
        None,
        Default::default(),
        worker_rx,
        event_tx,
        &mut phase,
        binding,
    )
    .await
    .unwrap_err();
    let paths = local
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|request| request.url.path().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            "/api/runner/enrollments/token",
            "/api/runner/enrollments/token",
            "/api/runner/enrollments/token",
            "/api/runner/device/start",
        ]
    );
}
