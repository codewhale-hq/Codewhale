use super::super::tests::{fixture_enrollment, turn_complete_event};
use super::super::threads::{projected_turn_id, tests::manager_with_provider};
use super::*;
use codewhale_engine::core::engine::MockEngineHandle;
use codewhale_engine::core::events::Event;
use codewhale_engine::core::ops::Op;
use codewhale_engine::runtime_threads::manager::install_mock_engine;
use std::sync::Mutex;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const BUDGET: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Run {
    state: &'static str,
    hidden_from_listing: bool,
    listed: usize,
    commands: Vec<(u64, Value)>,
    acknowledged: Vec<(u64, String, String)>,
}

#[derive(Default)]
struct World {
    revoked: bool,
    unlisted: bool,
    older: bool,
    firewall: bool,
    runs_listed: usize,
    runs: BTreeMap<String, Run>,
    leases: Vec<Value>,
    attached: Vec<Value>,
    beats: Vec<Value>,
    envelopes: Vec<Value>,
    recovered: Vec<String>,
    outage: Option<u16>,
}

#[derive(Clone, Default)]
struct Plane(Arc<Mutex<World>>);

impl Plane {
    fn with<T>(&self, read: impl FnOnce(&mut World) -> T) -> T {
        read(&mut self.0.lock().unwrap())
    }

    fn prompt(&self, run: &str, seq: u64, folder: &str) {
        let command = json!({
            "type": "prompt.request",
            "profileConstitution": { "version": 1 },
            "runId": run,
            "turnId": format!("turn-{seq}"),
            "prompt": "Say hello",
            "model": "model-1",
            "modelProvider": "deepseek",
            "modelProviderId": "deepseek",
            "reasoningEffort": "high",
            "mode": "patch",
            "requestedMode": "work",
            "workspace": { "id": "workspace-1", "targetRef": folder },
        });
        self.with(|world| {
            world
                .runs
                .entry(run.to_string())
                .or_default()
                .commands
                .push((seq, command));
        });
    }

    fn acknowledgement(&self, run: &str, seq: u64) -> Option<(String, String)> {
        self.with(|world| {
            world
                .runs
                .get(run)?
                .acknowledged
                .iter()
                .rfind(|ack| ack.0 == seq)
                .map(|ack| (ack.1.clone(), ack.2.clone()))
        })
    }
}

impl Respond for Plane {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let parts = request
            .url
            .path()
            .trim_start_matches('/')
            .split('/')
            .collect::<Vec<_>>();
        self.with(|world| match parts.as_slice() {
            ["api", "local-runners", _, "runs", ..] if world.outage.is_some() => {
                ResponseTemplate::new(world.outage.unwrap())
            }
            ["api", "runner", "enrollments", "token"] if world.firewall => {
                ResponseTemplate::new(403).set_body_string("blocked")
            }
            ["api", "runner", "enrollments", "token"] if world.revoked => {
                ResponseTemplate::new(401)
                    .set_body_json(json!({ "code": "runner_device_inactive" }))
            }
            ["api", "runner", "enrollments", "token"] => {
                ResponseTemplate::new(200).set_body_json(json!({
                    "enrollment": {
                        "id": "enrollment_fixture",
                        "userId": "account_fixture",
                        "deviceId": "device_fixture",
                        "runtimeVersion": "0.9.6",
                        "runtimeCommit": "b".repeat(40),
                        "capabilities": CAPABILITIES,
                    },
                    "credential": {
                        "accessToken":
                            codewhale_engine::test_support::future_test_jwt(&"a".repeat(40)),
                    },
                }))
            }
            ["api", "local-runners", "connect"] if world.unlisted => ResponseTemplate::new(422)
                .set_body_json(json!({
                    "error": "RunnerError",
                    "code": "runner_runtime_identity_unsupported",
                    "message": "This Codewhale build is not accepted yet.",
                })),
            ["api", "local-runners", "connect"] => {
                let mut runner = json!({
                    "id": "runner_fixture",
                    "userId": "account_fixture",
                    "deviceId": body["deviceId"],
                    "targetRef": body["targetRef"],
                    "displayLabel": body["displayLabel"],
                    "runtimeVersion": body["runtimeVersion"],
                    "runtimeCommit": body["runtimeCommit"],
                    "capabilities": CAPABILITIES,
                    "controlPath": "outbound_relay",
                    "status": "active",
                    "active": true,
                });
                if !world.older && body.get("folders").is_some() {
                    runner["folders"] = body["folders"].clone();
                }
                let Some(run) = body["runId"].as_str().map(str::to_string) else {
                    world.leases.push(body);
                    return ResponseTemplate::new(200).set_body_json(json!({ "runner": runner }));
                };
                world.attached.push(body);
                ResponseTemplate::new(200).set_body_json(json!({
                    "runner": runner,
                    "attachment": {
                        "runId": run,
                        "workspaceId": "workspace_fixture",
                        "runtimeCursor": 0,
                        "snapshotPresent": false,
                        "runtimeChatRelayProtocol": RUNTIME_CHAT_RELAY_PROTOCOL,
                        "runtimeChatRelayChallenge": "a".repeat(32),
                    },
                }))
            }
            ["api", "local-runners", _, "heartbeat"] => {
                world.beats.push(body);
                ResponseTemplate::new(200).set_body_json(json!({}))
            }
            ["api", "local-runners", _, "runs"] => {
                world.runs_listed += 1;
                let runs = world
                    .runs
                    .iter()
                    .filter(|(_, run)| !run.hidden_from_listing)
                    .map(|(id, run)| {
                        let seq = run.commands.iter().map(|command| command.0).max();
                        json!({ "id": id, "commandSeq": seq.unwrap_or(0), "state": run.state })
                    })
                    .collect::<Vec<_>>();
                ResponseTemplate::new(200).set_body_json(json!({ "runs": runs }))
            }
            ["api", "local-runners", _, "runs", run, "commands"] => {
                let since = request
                    .url
                    .query_pairs()
                    .find(|(key, _)| key == "since_seq")
                    .and_then(|(_, value)| value.parse::<u64>().ok())
                    .unwrap_or_default();
                let run = world.runs.get_mut(*run).unwrap();
                run.listed += 1;
                let commands = run
                    .commands
                    .iter()
                    .filter(|(seq, _)| *seq > since)
                    .filter_map(|(seq, command)| {
                        let status = run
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
            ["api", "local-runners", _, "runs", run, "events"] => {
                let cursor = body["envelopes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|envelope| envelope["seq"].as_u64())
                    .max()
                    .unwrap_or(0);
                world
                    .envelopes
                    .extend(body["envelopes"].as_array().into_iter().flatten().cloned());
                let run = world.runs.get_mut(*run).unwrap();
                for ack in body["acknowledgements"].as_array().into_iter().flatten() {
                    run.acknowledged.push((
                        ack["commandSeq"].as_u64().unwrap(),
                        ack["status"].as_str().unwrap().to_string(),
                        ack["error"].as_str().unwrap_or_default().to_string(),
                    ));
                }
                ResponseTemplate::new(200).set_body_json(json!({ "cursor": cursor }))
            }
            ["api", "local-runners", _, "runs", run, "recovery"] => {
                world.recovered.push((*run).to_string());
                world.runs.get_mut(*run).unwrap().state = "blocked";
                ResponseTemplate::new(200).set_body_json(json!({ "recovered": true }))
            }
            _ => ResponseTemplate::new(404),
        })
    }
}

struct Rig {
    plane: Plane,
    remote: Arc<ComputerRemote>,
    runtime: ComputerRuntime,
    account: Arc<parking_lot::Mutex<Option<String>>>,
    root: tempfile::TempDir,
    _server: MockServer,
    _plane_base: codewhale_engine::test_support::EnvVarGuard,
    _home: codewhale_engine::test_support::EnvVarGuard,
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(BUDGET, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

impl Rig {
    async fn new() -> Self {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let root = tempfile::tempdir().unwrap();
        let home = codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let server = MockServer::start().await;
        let plane = Plane::default();
        for verb in ["GET", "POST"] {
            Mock::given(method(verb))
                .and(path_regex("^/api/"))
                .respond_with(plane.clone())
                .mount(&server)
                .await;
        }
        // Settle the initial turn before the reconnect tests install their mock
        // engine. A closed port triggers transport retries with variable backoff.
        Mock::given(method("POST"))
            .and(path_regex("^/v1/"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": {"message": "fixture request finished", "type": "invalid_request_error"}
            })))
            .mount(&server)
            .await;
        let url = format!("{}/", server.uri().trim_end_matches('/'));
        let plane_base =
            codewhale_engine::test_support::EnvVarGuard::set("CWC_RUNNER_CONTROL_PLANE_BASE", &url);
        let base = runner_control_plane_base().unwrap();
        let mut saved = fixture_enrollment(&base).persisted;
        saved.target_ref = TARGET_REF.to_string();
        runner_account::save_persisted_enrollment(&saved).unwrap();
        let account = Arc::new(parking_lot::Mutex::new(Some("account_fixture".to_string())));
        let probe = Arc::clone(&account);
        let runtime = ComputerRuntime {
            manager: manager_with_provider(root.path(), &format!("{url}v1")),
            controls: Arc::new(ThreadRemoteControls::default()),
            config_path: None,
            profile: None,
            account: Arc::new(move || probe.lock().clone()),
            dir: root.path().join("remote-control"),
            runtime_commit: "a".repeat(40),
        };
        Self {
            plane,
            remote: Arc::default(),
            runtime,
            account,
            root,
            _server: server,
            _plane_base: plane_base,
            _home: home,
        }
    }

    fn folder(&self, name: &str) -> PathBuf {
        let path = self.root.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    async fn change(&self, change: ComputerChange) -> Result<ComputerStatus, String> {
        self.remote.change(self.runtime.clone(), change).await
    }

    async fn on(&self, folders: Vec<PathBuf>) -> ComputerStatus {
        self.change(ComputerChange {
            enabled: Some(true),
            name: Some("Studio Mac".to_string()),
            folders: Some(folders),
        })
        .await
        .unwrap();
        self.until_on().await;
        self.remote.snapshot()
    }

    fn state(&self) -> ThreadRemoteState {
        self.remote.snapshot().remote.state
    }

    async fn until_on(&self) {
        until("the computer to be linked", || {
            self.state() == ThreadRemoteState::On
        })
        .await;
    }

    async fn acknowledged(&self, run: &str, seq: u64) -> (String, String) {
        until("an answer to the remote request", || {
            self.plane
                .acknowledgement(run, seq)
                .is_some_and(|(status, _)| status != "accepted")
        })
        .await;
        self.plane.acknowledgement(run, seq).unwrap()
    }

    async fn session(&self, run: &str, folder: &str) -> String {
        self.plane.prompt(run, 1, folder);
        assert_ne!(self.acknowledged(run, 1).await.0, "failed");
        until("the session to be mapped", || {
            !self.remote.active.lock().mapped().is_empty()
        })
        .await;
        self.remote.active.lock().saved.sessions[run]
            .clone()
            .unwrap()
    }

    async fn running_reply(&self, folder: &str) -> (String, MockEngineHandle, String) {
        let thread_id = self.session("run_one", folder).await;
        let manager = &self.runtime.manager;
        tokio::time::timeout(BUDGET, async {
            while manager.active_turn_id(&thread_id).await.is_some() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        let mut engine = install_mock_engine(manager, &thread_id).await;
        self.plane.prompt("run_one", 2, folder);
        tokio::time::timeout(BUDGET, async {
            while !matches!(engine.rx_op.recv().await, Some(Op::SendMessage(_))) {}
        })
        .await
        .unwrap();
        let turn_id = manager.active_turn_id(&thread_id).await.unwrap();
        (thread_id, engine, turn_id)
    }

    async fn lose_connection(&self, thread_id: &str) {
        self.plane.with(|world| world.outage = Some(404));
        until("the session to lose its connection", || {
            self.runtime.controls.status(thread_id).reason == Some(ThreadRemoteReason::Reconnecting)
        })
        .await;
    }

    async fn reconnect(&self, thread_id: &str) {
        self.plane.with(|world| world.outage = None);
        until("the session to attach again", || {
            self.plane.with(|world| world.attached.len()) == 2
                && self.runtime.controls.status(thread_id).state == ThreadRemoteState::On
        })
        .await;
    }

    async fn off(&self) {
        self.change(ComputerChange {
            enabled: Some(false),
            ..ComputerChange::default()
        })
        .await
        .unwrap();
        until("the link to stop", || !self.remote.running()).await;
    }
}

#[test]
fn names_never_carry_a_path() {
    assert_eq!(plain_name("  Studio\n Mac  "), "Studio Mac");
    assert_eq!(plain_name("C:\\Users\\sam"), "C: Users sam");
    assert_eq!(plain_name(&"a".repeat(200)).len(), NAME_MAX);
    assert_eq!(folder_name(Path::new("/work/private/notes")), "notes");
    assert_eq!(folder_name(Path::new("/")), "Folder");
    assert_eq!(folder_name(Path::new("/work/private/..")), "Folder");
}

#[test]
fn folders_keep_their_id_and_refuse_what_is_not_a_folder() {
    let root = tempfile::tempdir().unwrap();
    let one = root.path().join("one");
    std::fs::create_dir_all(&one).unwrap();
    let first = resolve_folders(&[], vec![one.clone(), one.join("."), one.clone()]).unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].name, "one");
    assert_eq!(resolve_folders(&first, vec![one.clone()]).unwrap(), first);
    std::fs::remove_dir(&one).unwrap();
    assert_eq!(resolve_folders(&first, vec![one.clone()]).unwrap(), first);
    assert!(resolve_folders(&[], vec![one]).is_err());
    let up = root.path().join("two");
    std::fs::create_dir_all(&up).unwrap();
    assert!(resolve_folders(&[], vec![up.join("..")]).is_err());
    assert!(resolve_folders(&[], vec![PathBuf::from("relative")]).is_err());
}

#[tokio::test]
async fn nothing_is_shared_until_the_owner_turns_it_on() {
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.remote.status(&rig.runtime.dir).await.unwrap();
    assert!(!status.enabled);
    assert_eq!(status.remote.state, ThreadRemoteState::Off);
    let resumed = rig.remote.resume(rig.runtime.clone()).await.unwrap();
    assert!(!resumed.enabled);
    assert!(!rig.remote.running());
    let unnamed = rig
        .change(ComputerChange {
            enabled: Some(true),
            ..ComputerChange::default()
        })
        .await;
    assert!(unnamed.is_err());
    assert!(rig.plane.with(|world| world.leases.is_empty()));
}

#[tokio::test]
async fn a_signed_out_computer_connects_nothing() {
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    *rig.account.lock() = None;
    let status = rig
        .change(ComputerChange {
            enabled: Some(true),
            name: Some("Studio Mac".to_string()),
            folders: None,
        })
        .await
        .unwrap();
    assert_eq!(status.remote.state, ThreadRemoteState::SignedOut);
    assert!(!status.enabled);
    assert!(rig.plane.with(|world| world.leases.is_empty()));
}

#[tokio::test]
async fn linking_sends_names_and_ids_but_no_paths() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.on(vec![rig.folder("notes")]).await;
    assert!(status.enabled);
    assert_eq!(status.enrollment_id.as_deref(), Some("enrollment_fixture"));
    let lease = rig.plane.with(|world| world.leases[0].clone());
    assert_eq!(lease["targetRef"], TARGET_REF);
    assert_eq!(lease["displayLabel"], "Studio Mac");
    assert_eq!(
        lease["folders"],
        json!([{ "id": status.folders[0].id, "name": "notes" }])
    );
    let root = rig.root.path().to_string_lossy().to_string();
    assert!(!lease.to_string().contains(&root));

    rig.change(ComputerChange {
        folders: Some(Vec::new()),
        ..ComputerChange::default()
    })
    .await
    .unwrap();
    until("the folder to be withdrawn", || {
        rig.plane
            .with(|world| world.leases.last().unwrap()["folders"] == json!([]))
    })
    .await;
    rig.off().await;
    assert_eq!(
        rig.plane
            .with(|world| world.beats.last().unwrap()["status"].clone()),
        "offline"
    );
}

#[tokio::test]
async fn an_older_service_never_shows_the_computer_as_on() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.plane.with(|world| world.older = true);
    rig.change(ComputerChange {
        enabled: Some(true),
        name: Some("Studio Mac".to_string()),
        folders: Some(vec![rig.folder("notes")]),
    })
    .await
    .unwrap();
    until("the older service to be noticed", || {
        rig.remote.active.lock().status.reason == Some(ThreadRemoteReason::BuildNotReady)
    })
    .await;
    assert_eq!(
        rig.remote.active.lock().status.state,
        ThreadRemoteState::Unavailable
    );
    rig.off().await;
}

#[tokio::test]
async fn a_remote_start_uses_the_shared_folder_and_normal_session_defaults() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let folder = rig.folder("notes");
    let status = rig.on(vec![folder.clone()]).await;
    rig.plane.prompt("run_one", 1, &status.folders[0].id);
    until("the session to attach", || {
        rig.plane.with(|world| !world.attached.is_empty())
    })
    .await;
    let attached = rig.plane.with(|world| world.attached[0].clone());
    assert_eq!(attached["runId"], "run_one");
    assert!(attached.get("sessionRef").is_none());
    assert_ne!(rig.acknowledged("run_one", 1).await.0, "failed");

    let thread_id = rig.remote.active.lock().saved.sessions["run_one"]
        .clone()
        .unwrap();
    let thread = rig.runtime.manager.get_thread(&thread_id).await.unwrap();
    assert_eq!(thread.workspace, folder);
    let local = rig
        .runtime
        .manager
        .create_thread_with_shell_policy(
            CreateThreadRequest {
                workspace: Some(folder.clone()),
                ..Default::default()
            },
            rig.runtime.config_path.as_deref(),
            rig.runtime.profile.as_deref(),
        )
        .await
        .unwrap();
    assert_eq!(thread.auto_approve, local.auto_approve);
    assert_eq!(thread.permission_posture, local.permission_posture);
    assert!(rig.remote.covers(&rig.runtime.dir, &thread_id).await);

    rig.remote
        .release(&rig.runtime.dir, &thread_id)
        .await
        .unwrap();
    rig.runtime.controls.disable(&thread_id).await;
    until("the session to detach", || {
        rig.runtime.controls.computer_threads().is_empty()
    })
    .await;
    rig.plane.prompt("run_one", 2, &status.folders[0].id);
    assert_eq!(
        rig.acknowledged("run_one", 2).await,
        ("failed".to_string(), CLOSED.to_string())
    );
    rig.off().await;
}

#[tokio::test]
async fn a_folder_that_is_not_shared_never_starts_a_session() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let gone = rig.folder("gone");
    let status = rig.on(vec![gone.clone()]).await;
    std::fs::remove_dir(&gone).unwrap();
    rig.plane.prompt("run_other", 1, "folder_unknown_fixture");
    rig.plane.prompt("run_gone", 1, &status.folders[0].id);
    assert_eq!(
        rig.acknowledged("run_other", 1).await,
        ("failed".to_string(), NOT_OFFERED.to_string())
    );
    assert_eq!(
        rig.acknowledged("run_gone", 1).await,
        ("failed".to_string(), FOLDER_GONE.to_string())
    );
    assert!(rig.plane.with(|world| world.attached.is_empty()));
    assert!(rig.remote.active.lock().saved.sessions.is_empty());
    rig.off().await;
}

#[tokio::test]
async fn messages_sent_before_it_was_on_never_run() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.plane.prompt("run_early", 1, "folder_unknown_fixture");
    rig.on(vec![rig.folder("notes")]).await;
    assert_eq!(
        rig.plane.acknowledgement("run_early", 1),
        Some(("failed".to_string(), commands::SENT_WHILE_OFF.to_string()))
    );
    rig.off().await;
}

#[tokio::test]
async fn unlinking_elsewhere_turns_it_off_here_and_stays_off() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.on(vec![rig.folder("notes")]).await;
    rig.off().await;
    rig.remote
        .update(&rig.runtime.dir, |saved| saved.enabled = true)
        .await
        .unwrap();
    rig.plane.with(|world| world.revoked = true);
    rig.remote.resume(rig.runtime.clone()).await.unwrap();
    until("the computer to notice it was unlinked", || {
        !rig.remote.running()
    })
    .await;
    let status = rig.remote.status(&rig.runtime.dir).await.unwrap();
    assert!(!status.enabled);
    assert!(status.enrollment_id.is_none());
    assert_eq!(status.remote.reason, Some(ThreadRemoteReason::Unlinked));
    assert_eq!(status.folders.len(), 1);
    let leases = rig.plane.with(|world| world.leases.len());
    rig.remote.resume(rig.runtime.clone()).await.unwrap();
    assert!(!rig.remote.running());
    assert_eq!(rig.plane.with(|world| world.leases.len()), leases);
}

#[tokio::test]
async fn a_version_the_server_does_not_know_keeps_its_link() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.plane.with(|world| world.unlisted = true);
    rig.change(ComputerChange {
        enabled: Some(true),
        name: Some("Studio Mac".to_string()),
        folders: None,
    })
    .await
    .unwrap();
    until("the update notice", || {
        rig.remote.snapshot().remote.reason == Some(ThreadRemoteReason::BuildNotReady)
    })
    .await;
    assert!(rig.remote.snapshot().enabled);
    assert!(rig.remote.running());
    assert!(
        runner_account::load_persisted_enrollment()
            .unwrap()
            .is_some()
    );
    rig.plane.with(|world| world.unlisted = false);
    rig.remote.resume(rig.runtime.clone()).await.unwrap();
    rig.until_on().await;
    rig.off().await;
}

#[tokio::test]
async fn sleep_is_told_and_waking_reconnects() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.on(vec![rig.folder("notes")]).await;
    let leases = rig.plane.with(|world| world.leases.len());
    rig.remote.sleep();
    until("the asleep heartbeat", || {
        rig.plane.with(|world| {
            world
                .beats
                .iter()
                .any(|beat| beat["status"] == "offline" && beat["asleep"] == true)
        })
    })
    .await;
    rig.remote.resume(rig.runtime.clone()).await.unwrap();
    until("the computer to come back", || {
        rig.plane.with(|world| world.leases.len()) > leases
    })
    .await;
    rig.until_on().await;
    rig.off().await;
}

#[tokio::test]
async fn one_engine_keeps_the_link_for_all_of_them() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.on(vec![rig.folder("notes")]).await;
    let other: Arc<ComputerRemote> = Arc::default();
    let status = other.resume(rig.runtime.clone()).await.unwrap();
    assert!(status.enabled);
    assert_eq!(status.remote.reason, Some(ThreadRemoteReason::InUse));
    assert!(!other.running());

    other
        .change(
            rig.runtime.clone(),
            ComputerChange {
                enabled: Some(false),
                ..ComputerChange::default()
            },
        )
        .await
        .unwrap();
    until("the switch to reach the engine holding the link", || {
        !rig.remote.running()
    })
    .await;
}

#[tokio::test]
async fn another_account_never_inherits_the_link() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.on(vec![rig.folder("notes")]).await;
    *rig.account.lock() = Some("account_other".to_string());
    until("the link to stop for another account", || {
        !rig.remote.running()
    })
    .await;
    let status = rig.remote.resume(rig.runtime.clone()).await.unwrap();
    assert_eq!(
        status.remote.reason,
        Some(ThreadRemoteReason::AccountChanged)
    );
    assert!(!rig.remote.running());
}

#[tokio::test]
async fn turning_it_off_elsewhere_while_waiting_to_reconnect_keeps_it_off() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.plane.with(|world| world.unlisted = true);
    rig.change(ComputerChange {
        enabled: Some(true),
        name: Some("Studio Mac".to_string()),
        folders: None,
    })
    .await
    .unwrap();
    until("the update notice", || {
        rig.remote.snapshot().remote.reason == Some(ThreadRemoteReason::BuildNotReady)
    })
    .await;
    let other: Arc<ComputerRemote> = Arc::default();
    other
        .change(
            rig.runtime.clone(),
            ComputerChange {
                enabled: Some(false),
                ..ComputerChange::default()
            },
        )
        .await
        .unwrap();
    rig.plane.with(|world| world.unlisted = false);
    rig.remote.resume(rig.runtime.clone()).await.unwrap();
    until("the link to stop", || !rig.remote.running()).await;
    assert!(!rig.remote.status(&rig.runtime.dir).await.unwrap().enabled);
    assert!(rig.plane.with(|world| world.leases.is_empty()));
}

#[tokio::test]
async fn removing_a_folder_ends_its_sessions_before_it_answers() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.on(vec![rig.folder("notes")]).await;
    let thread_id = rig.session("run_one", &status.folders[0].id).await;
    rig.change(ComputerChange {
        folders: Some(Vec::new()),
        ..ComputerChange::default()
    })
    .await
    .unwrap();
    assert_ne!(
        rig.runtime.controls.status(&thread_id).state,
        ThreadRemoteState::On
    );
    rig.plane.prompt("run_one", 2, &status.folders[0].id);
    assert_eq!(rig.acknowledged("run_one", 2).await.0, "failed");
    rig.off().await;
}

#[tokio::test]
async fn it_turns_off_even_when_its_settings_are_damaged_or_locked() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.on(vec![rig.folder("notes")]).await;
    std::fs::write(rig.runtime.dir.join("computer.json"), b"{").unwrap();
    rig.off().await;
    assert!(!rig.remote.snapshot().enabled);

    let status = rig.on(vec![rig.folder("notes")]).await;
    let thread_id = rig.session("run_one", &status.folders[0].id).await;
    let lock = rig.runtime.dir.join("computer.json.lock");
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();
    let refused = rig
        .change(ComputerChange {
            enabled: Some(false),
            ..ComputerChange::default()
        })
        .await;
    assert!(refused.is_err());
    assert_ne!(
        rig.runtime.controls.status(&thread_id).state,
        ThreadRemoteState::On
    );
    until("the link to stop", || !rig.remote.running()).await;
    let resumed = rig.remote.resume(rig.runtime.clone()).await.unwrap();
    assert!(!resumed.enabled);
    assert!(!rig.remote.running());
}

#[tokio::test]
async fn a_run_left_going_that_cannot_reopen_is_settled_once() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.on(vec![rig.folder("notes")]).await;
    rig.plane.prompt("run_lost", 1, &status.folders[0].id);
    rig.plane.with(|world| {
        let run = world.runs.get_mut("run_lost").unwrap();
        run.state = "running";
        run.acknowledged
            .push((1, "applied".to_string(), String::new()));
    });
    until("the run to be settled", || {
        rig.plane.with(|world| world.recovered == ["run_lost"])
    })
    .await;
    let listed = rig.plane.with(|world| world.runs["run_lost"].listed);
    tokio::time::sleep(TICK * 3).await;
    assert_eq!(
        rig.plane.with(|world| world.runs["run_lost"].listed),
        listed
    );
    assert_eq!(rig.plane.with(|world| world.recovered.len()), 1);
    rig.off().await;
}

#[tokio::test]
async fn a_short_outage_keeps_the_session_attached() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.on(vec![rig.folder("notes")]).await;
    rig.session("run_one", &status.folders[0].id).await;
    rig.plane.with(|world| world.outage = Some(503));
    tokio::time::sleep(Duration::from_secs(4)).await;
    rig.plane.with(|world| world.outage = None);
    rig.plane.prompt("run_one", 2, &status.folders[0].id);
    rig.acknowledged("run_one", 2).await;
    assert_eq!(rig.plane.with(|world| world.attached.len()), 1);
    rig.off().await;
}

#[tokio::test]
async fn a_reply_survives_a_lost_connection_and_can_still_be_stopped() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.on(vec![rig.folder("notes")]).await;
    let (thread_id, engine, turn_id) = rig.running_reply(&status.folders[0].id).await;
    let ended = || {
        rig.plane.with(|world| {
            world
                .envelopes
                .iter()
                .filter(|envelope| envelope["event"] == "turn.completed")
                .count()
        })
    };
    let before = ended();
    rig.lose_connection(&thread_id).await;
    rig.reconnect(&thread_id).await;
    assert_eq!(ended(), before);
    rig.plane.with(|world| {
        world.runs.get_mut("run_one").unwrap().commands.push((
            3,
            json!({
                "type": "run.control",
                "runId": "run_one",
                "action": "interrupt",
                "turnId": projected_turn_id(&turn_id),
            }),
        ));
    });
    until("the reply to stop", || engine.cancel_token.is_cancelled()).await;
    rig.off().await;
}

#[tokio::test]
async fn a_reply_that_ends_while_disconnected_is_finished_after_reconnecting() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.on(vec![rig.folder("notes")]).await;
    let (thread_id, engine, _) = rig.running_reply(&status.folders[0].id).await;
    let ended = || {
        rig.plane.with(|world| {
            world
                .envelopes
                .iter()
                .filter(|envelope| envelope["event"] == "turn.completed")
                .count()
        })
    };
    let before = ended();
    rig.lose_connection(&thread_id).await;
    for event in [
        Event::MessageStarted { index: 0 },
        Event::MessageComplete { index: 0 },
        turn_complete_event(),
    ] {
        engine.tx_event.send(event).await.unwrap();
    }
    let manager = &rig.runtime.manager;
    tokio::time::timeout(BUDGET, async {
        while manager.active_turn_id(&thread_id).await.is_some() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    rig.plane.with(|world| world.outage = None);
    until("the finished reply to reach the service", || {
        ended() > before
    })
    .await;
    rig.off().await;
}

#[tokio::test]
async fn a_remote_reply_keeps_updating_other_devices_after_reconnecting() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.on(vec![rig.folder("notes")]).await;
    let (thread_id, engine, turn_id) = rig.running_reply(&status.folders[0].id).await;
    rig.lose_connection(&thread_id).await;
    rig.reconnect(&thread_id).await;
    for event in [
        Event::MessageStarted { index: 0 },
        Event::MessageDelta {
            index: 0,
            content: "after the reconnect".to_string(),
        },
        Event::MessageComplete { index: 0 },
        turn_complete_event(),
    ] {
        engine.tx_event.send(event).await.unwrap();
    }
    let reached = |event: &str| {
        rig.plane.with(|world| {
            world
                .envelopes
                .iter()
                .find(|envelope| {
                    envelope["event"] == event && envelope["turn_id"] == turn_id.as_str()
                })
                .cloned()
        })
    };
    until("the later text to reach the service", || {
        reached("item.delta")
            .is_some_and(|delta| delta["payload"]["delta"] == "after the reconnect")
    })
    .await;
    until("the end of the reply to reach the service", || {
        reached("turn.completed").is_some()
    })
    .await;
    assert_eq!(
        reached("turn.completed").unwrap()["payload"]["turn"]["status"],
        "completed"
    );
    rig.off().await;
}

#[tokio::test]
async fn a_session_the_owner_closed_never_comes_back() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let status = rig.on(vec![rig.folder("notes")]).await;
    let folder = status.folders[0].id.clone();
    let thread_id = rig.session("run_one", &folder).await;
    rig.remote
        .release(&rig.runtime.dir, &thread_id)
        .await
        .unwrap();
    rig.runtime.controls.disable(&thread_id).await;
    let beats = rig.plane.with(|world| {
        world.runs.get_mut("run_one").unwrap().hidden_from_listing = true;
        world.runs_listed
    });
    until("the run to be left out of a listing", || {
        rig.plane.with(|world| world.runs_listed) > beats + 1
    })
    .await;
    rig.plane
        .with(|world| world.runs.get_mut("run_one").unwrap().hidden_from_listing = false);
    rig.plane.prompt("run_one", 9, &folder);
    let (answer, reason) = rig.acknowledged("run_one", 9).await;
    assert_eq!((answer.as_str(), reason.as_str()), ("failed", CLOSED));
    assert!(rig.remote.active.lock().mapped().is_empty());
    rig.off().await;
}

#[tokio::test]
async fn an_old_run_under_a_new_link_never_reaches_the_old_session() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let folder = rig.folder("notes");
    let old = rig
        .runtime
        .manager
        .create_thread(CreateThreadRequest {
            workspace: Some(folder.clone()),
            operation_key: Some("remote-computer:account_other:enrollment_other:run_one".into()),
            permission_posture: Some("ask".into()),
            ..CreateThreadRequest::default()
        })
        .await
        .unwrap();
    let status = rig.on(vec![folder]).await;
    let new = rig.session("run_one", &status.folders[0].id).await;
    assert_ne!(new, old.id);
    rig.off().await;
}

#[tokio::test]
async fn a_blocked_request_is_not_an_unlink() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    rig.on(vec![rig.folder("notes")]).await;
    rig.off().await;
    rig.plane.with(|world| world.firewall = true);
    let status = rig
        .change(ComputerChange {
            enabled: Some(true),
            ..ComputerChange::default()
        })
        .await
        .unwrap();
    assert!(status.enabled);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let status = rig.remote.snapshot();
    assert_ne!(status.remote.reason, Some(ThreadRemoteReason::Unlinked));
    assert_eq!(status.enrollment_id.as_deref(), Some("enrollment_fixture"));
    rig.off().await;
}

#[tokio::test]
async fn a_remote_start_does_not_trust_the_folder() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let folder = rig.folder("notes");
    let status = rig.on(vec![folder.clone()]).await;
    rig.session("run_one", &status.folders[0].id).await;
    assert!(!codewhale_runtime::config::is_workspace_trusted(&folder));
    rig.off().await;
}

#[tokio::test]
async fn a_remote_start_keeps_the_shell_rule_of_the_loaded_settings() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let mut rig = Rig::new().await;
    let settings = rig.root.path().join("other.toml");
    std::fs::write(
        &settings,
        "profile = \"quiet\"\n[profiles.quiet]\nallow_shell = false\n",
    )
    .unwrap();
    rig.runtime.config_path = Some(settings);
    rig.runtime.profile = Some("quiet".to_string());
    let status = rig.on(vec![rig.folder("notes")]).await;
    let thread_id = rig.session("run_one", &status.folders[0].id).await;
    let thread = rig.runtime.manager.get_thread(&thread_id).await.unwrap();
    assert!(!thread.allow_shell);
    rig.off().await;
}

#[test]
fn computer_thread_keys_keep_short_identities_and_bound_long_ones() {
    use codewhale_engine::runtime_threads::MAX_RUNTIME_TURN_OPERATION_KEY_BYTES;

    let limit = COMPUTER_THREAD_KEY_PLAIN_BYTES;
    assert!(limit <= MAX_RUNTIME_TURN_OPERATION_KEY_BYTES);
    let enrollment = "enrollment_11111111-2222-3333-4444-555555555555";
    let run = "22222222-3333-4444-5555-666666666666";
    let rest = format!("remote-computer::{enrollment}:{run}");
    let longest_plain = "a".repeat(limit - rest.len());
    assert_eq!(
        computer_thread_key(&longest_plain, enrollment, run),
        format!("remote-computer:{longest_plain}:{enrollment}:{run}")
    );
    let account = "user_11111111222233334444555555555555";
    assert_eq!(
        format!("remote-computer:{account}:{enrollment}:{run}").len(),
        138
    );
    let key = computer_thread_key(account, enrollment, run);
    assert_eq!(
        key,
        "remote-computer:4c7f5d6221290f02911074c59b6a3f99b78657846c9af42b75539af8a0f91508"
    );
    assert_ne!(
        key,
        computer_thread_key(&format!("{account}x"), enrollment, run)
    );
    assert_ne!(
        key,
        computer_thread_key(account, &format!("{enrollment}x"), run)
    );
    assert_ne!(
        key,
        computer_thread_key(account, enrollment, &format!("{run}x"))
    );
    assert_ne!(
        computer_thread_key("a\0b", "c", &"r".repeat(120)),
        computer_thread_key("a", "b\0c", &"r".repeat(120))
    );
    assert_ne!(
        computer_thread_key("1", "2:x", &"r".repeat(120)),
        computer_thread_key("12:x", "", &"r".repeat(120))
    );
}

#[tokio::test]
async fn a_remote_start_with_a_long_identity_reuses_the_reserved_thread() {
    if !cfg!(debug_assertions) {
        return;
    }
    let _env = codewhale_engine::test_support::lock_test_env();
    let rig = Rig::new().await;
    let folder = rig.folder("notes");
    let status = rig.on(vec![folder.clone()]).await;
    let run = "r".repeat(100);
    let key = computer_thread_key("account_fixture", "enrollment_fixture", &run);
    let reserved = rig
        .runtime
        .manager
        .create_thread(CreateThreadRequest {
            workspace: Some(folder),
            operation_key: Some(key),
            ..CreateThreadRequest::default()
        })
        .await
        .unwrap();
    let resumed = rig.session(&run, &status.folders[0].id).await;
    assert_eq!(resumed, reserved.id);
    rig.off().await;
}
