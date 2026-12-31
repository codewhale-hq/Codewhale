use super::super::tests::{turn_complete_event, wired_controller};
use super::*;
use codewhale_engine::core::engine::{MockApprovalEvent, MockEngineHandle, mock_engine_handle};
use codewhale_engine::core::events::Event;
use codewhale_engine::core::ops::Op;
use codewhale_engine::runtime_threads::manager::{
    CreateThreadRequest, RuntimeThreadManager, RuntimeThreadManagerConfig,
};
use codewhale_execpolicy::ApprovalMode;
use codewhale_runtime::config::Config;

const RUN: &str = "run_fixture";
const LINK: &str = "https://app.codewhale.net/session?run=run_fixture";
const BUDGET: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Wire {
    acknowledgements: Vec<(u64, String, Option<String>)>,
    envelopes: Vec<Value>,
}

struct Rig {
    controls: Arc<ThreadRemoteControls>,
    session: Arc<Session>,
    thread_id: String,
    account: Arc<parking_lot::Mutex<Option<String>>>,
    engine: MockEngineHandle,
    events: mpsc::UnboundedSender<RemoteEvent>,
    wire: Arc<parking_lot::Mutex<Wire>>,
    relay: tokio::task::JoinHandle<()>,
    _journal: tempfile::TempDir,
    _root: tempfile::TempDir,
}

pub(in crate::remote_control) fn manager(root: &Path) -> SharedRuntimeThreadManager {
    manager_with_provider(root, "http://127.0.0.1:1/v1")
}

pub(in crate::remote_control) fn manager_with_provider(
    root: &Path,
    provider_url: &str,
) -> SharedRuntimeThreadManager {
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(root.join("sessions")).unwrap();
    let mut config = Config::default().with_legacy_root(
        Some("remote-control-test-key".to_string()),
        Some(provider_url.to_string()),
    );
    config.mcp_config_path = Some(root.join("mcp.json").to_string_lossy().to_string());
    Arc::new(
        RuntimeThreadManager::open(
            config,
            workspace,
            RuntimeThreadManagerConfig {
                mcp_auth_context: Default::default(),
                data_dir: root.join("runtime/runtime"),
                task_data_dir: root.join("runtime"),
                sessions_dir: Some(root.join("sessions")),
                max_active_threads: 4,
            },
        )
        .unwrap(),
    )
}

fn host(
    manager: &SharedRuntimeThreadManager,
    thread_id: &str,
    root: &Path,
    account: &Arc<parking_lot::Mutex<Option<String>>>,
) -> ThreadRemoteHost {
    let account = Arc::clone(account);
    ThreadRemoteHost {
        manager: Arc::clone(manager),
        thread_id: thread_id.to_string(),
        workspace: root.join("workspace"),
        profile: None,
        account: Arc::new(move || account.lock().clone()),
        journal_dir: root.join("journal"),
        runtime_commit: "a".repeat(40),
        computer: None,
    }
}

fn session(target: &str, stop: watch::Sender<bool>) -> Arc<Session> {
    Arc::new(Session {
        target: target.to_string(),
        status: parking_lot::Mutex::new(ThreadRemoteStatus::of(ThreadRemoteState::Connecting)),
        attached: AtomicBool::new(false),
        interrupt: AtomicBool::new(false),
        accepting: AtomicBool::new(true),
        refresh_approvals: AtomicBool::new(false),
        applying: tokio::sync::Mutex::new(()),
        stop,
    })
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

fn connected(account: &str) -> RemoteEvent {
    RemoteEvent::Connected {
        account_ref: account.to_string(),
        runner_id: "runner_fixture".to_string(),
        target_ref: "target_fixture".to_string(),
        attachment: RemoteAttachment {
            run_id: RUN.to_string(),
            workspace_id: "workspace_fixture".to_string(),
            runtime_cursor: 0,
            snapshot_present: false,
            runtime_chat_relay_protocol: String::new(),
            runtime_chat_relay_challenge: String::new(),
        },
        links: RemoteLinks {
            run_url: Some(LINK.to_string()),
            computer_url: None,
        },
    }
}

struct Reconnected {
    relay: Relay,
    sent: mpsc::UnboundedReceiver<WorkerCommand>,
    engine: MockEngineHandle,
    turn_id: String,
    _journal: tempfile::TempDir,
    _root: tempfile::TempDir,
}

impl Reconnected {
    async fn mid_reply() -> Self {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let root = tempfile::tempdir().unwrap();
        let manager = manager(root.path());
        let thread = manager
            .create_thread(CreateThreadRequest::default())
            .await
            .unwrap();
        let engine = mock_engine_handle();
        manager
            .install_test_engine(&thread.id, engine.handle.clone())
            .await
            .unwrap();
        let turn = manager
            .start_turn(
                &thread.id,
                StartTurnRequest {
                    prompt: "check the parser".to_string(),
                    ..StartTurnRequest::default()
                },
            )
            .await
            .unwrap();
        let account = Arc::new(parking_lot::Mutex::new(Some("user_owner".to_string())));
        let mut host = host(&manager, &thread.id, root.path(), &account);
        host.workspace = thread.workspace.clone();
        let (mut controller, sent, events, journal) = wired_controller();
        events.send(connected("user_owner")).unwrap();
        controller.try_next_event().unwrap();
        controller.activate_prompt(RUN, "turn_web_1").unwrap();
        controller.active_run = None;
        controller.carried_turn = Some(turn.id.clone());
        let (stop, _) = watch::channel(false);
        let session = session("target_fixture", stop);
        let mut relay = Relay::new(host, session, "user_owner".to_string());
        relay.controller = controller;
        relay.carried = Some(turn.id.clone());
        Self {
            relay,
            sent,
            engine,
            turn_id: turn.id,
            _journal: journal,
            _root: root,
        }
    }

    async fn end_reply(&self) {
        for event in [
            Event::MessageStarted { index: 0 },
            Event::MessageDelta {
                index: 0,
                content: "all done".to_string(),
            },
            Event::MessageComplete { index: 0 },
            turn_complete_event(),
        ] {
            self.engine.tx_event.send(event).await.unwrap();
        }
        let host = &self.relay.host;
        tokio::time::timeout(BUDGET, async {
            while host.manager.active_turn_id(&host.thread_id).await.is_some() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the reply never ended");
    }

    fn assert_finished(&mut self) -> Vec<Value> {
        let mut envelopes = Vec::new();
        while let Ok(command) = self.sent.try_recv() {
            if let WorkerCommand::Upload {
                envelopes: batch, ..
            } = command
            {
                envelopes.extend(batch);
            }
        }
        let ended = envelopes
            .iter()
            .filter(|envelope| envelope["event"] == "turn.completed")
            .collect::<Vec<_>>();
        assert_eq!(ended.len(), 1, "{envelopes:?}");
        assert_eq!(ended[0]["turn_id"], self.turn_id.as_str());
        assert_eq!(ended[0]["payload"]["turn"]["status"], "completed");
        assert!(!self.relay.controller.has_active_run());
        envelopes
    }
}

impl Rig {
    async fn start(auto_approve: bool) -> Self {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let root = tempfile::tempdir().unwrap();
        let manager = manager(root.path());
        let thread = manager
            .create_thread(CreateThreadRequest {
                auto_approve: Some(auto_approve),
                ..Default::default()
            })
            .await
            .unwrap();
        let engine = mock_engine_handle();
        manager
            .install_test_engine(&thread.id, engine.handle.clone())
            .await
            .unwrap();
        let account = Arc::new(parking_lot::Mutex::new(Some("user_owner".to_string())));
        let mut host = host(&manager, &thread.id, root.path(), &account);
        host.workspace = thread.workspace.clone();

        let (controller, mut worker_rx, events, journal) = wired_controller();
        let wire = Arc::new(parking_lot::Mutex::new(Wire::default()));
        let (record, server) = (Arc::clone(&wire), events.clone());
        tokio::spawn(async move {
            while let Some(command) = worker_rx.recv().await {
                match command {
                    WorkerCommand::Upload {
                        run_id,
                        acknowledgements,
                        envelopes,
                    } => {
                        let cursor = envelopes.iter().filter_map(runtime_envelope_seq).max();
                        {
                            let mut wire = record.lock();
                            wire.acknowledgements.extend(
                                acknowledgements
                                    .into_iter()
                                    .map(|ack| (ack.command_seq, ack.status, ack.error)),
                            );
                            wire.envelopes.extend(envelopes);
                        }
                        if let Some(cursor) = cursor {
                            let _ = server.send(RemoteEvent::RuntimeCursor { run_id, cursor });
                        }
                    }
                    WorkerCommand::Stop => {
                        let _ = server.send(RemoteEvent::Stopped);
                    }
                    _ => {}
                }
            }
        });

        let controls = Arc::new(ThreadRemoteControls::default());
        let (stop, mut stopped) = watch::channel(false);
        let session = session("target_fixture", stop);
        controls
            .sessions
            .lock()
            .insert(thread.id.clone(), Arc::clone(&session));
        let mut relay = Relay::new(host, Arc::clone(&session), "user_owner".to_string());
        relay.controller = controller;
        let relay = tokio::spawn(async move {
            let mut events = relay.host.manager.subscribe_events();
            let end = relay.serve(&mut events, &mut stopped).await;
            relay.finish(end).await;
        });
        Self {
            controls,
            session,
            thread_id: thread.id,
            account,
            engine,
            events,
            wire,
            relay,
            _journal: journal,
            _root: root,
        }
    }

    fn status(&self) -> ThreadRemoteStatus {
        self.controls.status(&self.thread_id)
    }

    fn connect_as(&self, account: &str) {
        self.events.send(connected(account)).unwrap();
    }

    async fn on(auto_approve: bool) -> Self {
        let rig = Self::start(auto_approve).await;
        rig.connect_as("user_owner");
        until("remote control to turn on", || {
            rig.status().state == ThreadRemoteState::On
        })
        .await;
        rig
    }

    fn send(&self, seq: u64, command: RemoteCommand) {
        self.events
            .send(RemoteEvent::Command {
                run_id: RUN.to_string(),
                seq,
                command,
            })
            .unwrap();
    }

    fn prompt(&self, seq: u64, prompt: &str) {
        self.send(
            seq,
            RemoteCommand::Prompt {
                turn_id: format!("turn_web_{seq}"),
                prompt: prompt.to_string(),
            },
        );
    }

    async fn acknowledged(&self, seq: u64) -> (String, Option<String>) {
        until("a command acknowledgement", || {
            self.wire
                .lock()
                .acknowledgements
                .iter()
                .any(|ack| ack.0 == seq)
        })
        .await;
        let wire = self.wire.lock();
        let ack = wire
            .acknowledgements
            .iter()
            .find(|ack| ack.0 == seq)
            .unwrap();
        (ack.1.clone(), ack.2.clone())
    }

    async fn uploaded(&self, event: &str) -> Value {
        until(event, || {
            self.wire
                .lock()
                .envelopes
                .iter()
                .any(|envelope| envelope["event"] == event)
        })
        .await;
        self.wire
            .lock()
            .envelopes
            .iter()
            .find(|envelope| envelope["event"] == event)
            .cloned()
            .unwrap()
    }

    async fn next_op(&mut self) -> Op {
        tokio::time::timeout(BUDGET, self.engine.rx_op.recv())
            .await
            .expect("the engine never received the remote message")
            .expect("engine op channel closed")
    }
}

#[tokio::test]
async fn a_session_is_off_until_it_is_turned_on() {
    let controls = ThreadRemoteControls::default();
    assert_eq!(controls.status("thr_new"), ThreadRemoteStatus::default());
    assert_eq!(controls.status("thr_new").state, ThreadRemoteState::Off);
    assert_eq!(
        controls.disable("thr_new").await.state,
        ThreadRemoteState::Off
    );
}

#[tokio::test]
async fn turning_on_signed_out_connects_nothing() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let root = tempfile::tempdir().unwrap();
    let manager = manager(root.path());
    let controls = ThreadRemoteControls::default();
    let account = Arc::new(parking_lot::Mutex::new(None));
    let status = controls
        .enable(host(&manager, "thr_a", root.path(), &account))
        .await;
    assert_eq!(status.state, ThreadRemoteState::SignedOut);
    assert!(controls.sessions.lock().is_empty());
}

#[tokio::test]
async fn a_second_session_in_the_same_folder_is_refused_while_the_first_is_on() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let root = tempfile::tempdir().unwrap();
    let manager = manager(root.path());
    let controls = ThreadRemoteControls::default();
    let account = Arc::new(parking_lot::Mutex::new(Some("user_owner".to_string())));
    let (stop, _stopped) = watch::channel(false);
    let first = session(&target_ref(&root.path().join("workspace")), stop);
    first.set(ThreadRemoteStatus::of(ThreadRemoteState::On));
    controls.sessions.lock().insert("thr_a".to_string(), first);

    let again = controls
        .enable(host(&manager, "thr_a", root.path(), &account))
        .await;
    assert_eq!(again.state, ThreadRemoteState::On);

    let second = controls
        .enable(host(&manager, "thr_b", root.path(), &account))
        .await;
    assert_eq!(second.state, ThreadRemoteState::Unavailable);
    assert_eq!(second.reason, Some(ThreadRemoteReason::FolderInUse));
    assert_eq!(controls.status("thr_b").state, ThreadRemoteState::Off);
}

#[test]
fn failures_say_why_and_leave_the_switch_off() {
    for (error, reason) in [
        (
            "Runner refused: cli_session_runner_busy",
            ThreadRemoteReason::FolderInUse,
        ),
        (
            "runner_runtime_identity_unavailable",
            ThreadRemoteReason::BuildNotReady,
        ),
        (
            "Remote-control authorization expired; run /rc again.",
            ThreadRemoteReason::ApprovalExpired,
        ),
        (runner_account::REVOKED, ThreadRemoteReason::Unlinked),
        (runner_account::STALE, ThreadRemoteReason::AccountChanged),
        ("connection reset", ThreadRemoteReason::ConnectionFailed),
    ] {
        let status = ThreadRemoteStatus::failed(error);
        assert_eq!(status.state, ThreadRemoteState::Unavailable, "{error}");
        assert_eq!(status.reason, Some(reason), "{error}");
        assert!(!status.live(), "{error}");
    }
}

#[tokio::test]
async fn the_browser_approval_is_shown_while_connecting() {
    let rig = Rig::start(false).await;
    rig.events
        .send(RemoteEvent::Authorize {
            url: "https://app.codewhale.net/runner/authorize?user_code=ABCD-EFGH".to_string(),
            code: "ABCD-EFGH".to_string(),
        })
        .unwrap();
    until("the approval code", || rig.status().approval.is_some()).await;
    let status = rig.status();
    assert_eq!(status.state, ThreadRemoteState::Connecting);
    assert_eq!(status.reason, Some(ThreadRemoteReason::ApprovalNeeded));
    assert_eq!(status.approval.unwrap().code, "ABCD-EFGH");
    rig.relay.abort();
}

#[tokio::test]
async fn an_approval_by_another_account_never_turns_it_on() {
    let rig = Rig::start(false).await;
    rig.connect_as("user_someone_else");
    until("the refusal", || {
        rig.status().state == ThreadRemoteState::Unavailable
    })
    .await;
    assert_eq!(
        rig.status().reason,
        Some(ThreadRemoteReason::AccountChanged)
    );
    assert!(rig.wire.lock().envelopes.is_empty());
}

#[tokio::test]
async fn a_remote_message_runs_in_the_session_with_its_full_access() {
    let mut rig = Rig::on(true).await;
    assert_eq!(rig.status().link.as_deref(), Some(LINK));
    rig.prompt(1, "check the parser");
    let Op::SendMessage(turn) = rig.next_op().await else {
        panic!("the remote message must start a normal turn");
    };
    assert_eq!(turn.content, "check the parser");
    assert_eq!(turn.approval_mode, ApprovalMode::Bypass);
    assert!(turn.auto_approve);
    assert_eq!(rig.acknowledged(1).await.0, "applied");
    rig.uploaded("turn.started").await;

    rig.prompt(2, "and the lexer");
    let (status, error) = rig.acknowledged(2).await;
    assert_eq!(status, "failed");
    assert_eq!(error.as_deref(), Some(TURN_BUSY));
    rig.relay.abort();
}

#[tokio::test]
async fn another_device_can_allow_once_or_deny_the_shown_approval() {
    for approved in [true, false] {
        answer_approval(approved).await;
    }
}

async fn answer_approval(approved: bool) {
    let mut rig = Rig::on(false).await;
    rig.prompt(1, "edit the file");
    let Op::SendMessage(_) = rig.next_op().await else {
        panic!("the remote message must start a normal turn");
    };
    rig.uploaded("turn.started").await;
    rig.engine
        .tx_event
        .send(Event::ApprovalRequired {
            publication: None,
            id: "call_edit".into(),
            tool_name: "write".into(),
            description: "Write notes.md".into(),
            input: json!({"path": "notes.md", "content": "private"}),
            approval_key: "key".into(),
            approval_grouping_key: "group".into(),
            intent_summary: None,
            approval_force_prompt: false,
        })
        .await
        .unwrap();
    let shared = rig.uploaded("approval.required").await;
    assert!(!shared.to_string().contains("private"));
    let mut gate = shared["payload"]["id"].as_str().unwrap().to_string();
    assert_eq!(shared["payload"]["remote_approvals"], true);
    let mut seq = 2;
    if !approved {
        rig.controls
            .set_remote_approvals(&rig._root.path().join("journal"), &rig.thread_id, false)
            .await
            .unwrap();
        rig.send(
            seq,
            RemoteCommand::Approval {
                gate: gate.clone(),
                approved: true,
            },
        );
        assert_eq!(rig.acknowledged(seq).await.0, "failed");
        until("the linked device sees the changed setting", || {
            rig.wire.lock().envelopes.iter().any(|event| {
                event["event"] == "approval.required"
                    && event["payload"]["remote_approvals"] == false
            })
        })
        .await;
        let updated = rig
            .wire
            .lock()
            .envelopes
            .iter()
            .rev()
            .find(|event| event["event"] == "approval.required")
            .unwrap()["payload"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_ne!(updated, gate);
        gate = updated;
        seq += 1;
        rig.send(
            seq,
            RemoteCommand::Approval {
                gate: gate.clone(),
                approved: true,
            },
        );
        assert_eq!(rig.acknowledged(seq).await.0, "failed");
        seq += 1;
    }
    rig.send(
        seq,
        RemoteCommand::Approval {
            gate: gate.clone(),
            approved,
        },
    );
    let decision = tokio::time::timeout(BUDGET, rig.engine.recv_approval_event())
        .await
        .unwrap();
    assert_eq!(
        decision,
        Some(if approved {
            MockApprovalEvent::Approved {
                id: "call_edit".into(),
            }
        } else {
            MockApprovalEvent::Denied {
                id: "call_edit".into(),
            }
        })
    );
    assert_eq!(rig.acknowledged(seq).await.0, "applied");

    rig.send(
        seq + 1,
        RemoteCommand::Approval {
            gate,
            approved: false,
        },
    );
    assert_eq!(rig.acknowledged(seq + 1).await.0, "failed");
    rig.relay.abort();
}

#[tokio::test]
async fn turning_off_mid_reply_cuts_the_other_device_and_leaves_the_reply_running() {
    let mut rig = Rig::on(false).await;
    rig.prompt(1, "long task");
    let Op::SendMessage(_) = rig.next_op().await else {
        panic!("the remote message must start a normal turn");
    };
    rig.uploaded("turn.started").await;

    let status = rig.controls.disable(&rig.thread_id).await;
    assert_eq!(status.state, ThreadRemoteState::Stopping);
    assert!(!rig.session.accepting.load(Ordering::SeqCst));
    rig.prompt(2, "one more thing");
    until("remote control to turn off", || {
        rig.status() == ThreadRemoteStatus::default()
    })
    .await;

    let ended = rig.uploaded("turn.completed").await;
    assert_eq!(ended["payload"]["turn"]["status"], "interrupted");
    assert!(!rig.engine.cancel_token.is_cancelled());
    assert!(
        rig.engine.rx_op.try_recv().is_err(),
        "a message sent after turning off must never reach the engine"
    );
    assert!(
        rig.wire
            .lock()
            .acknowledgements
            .iter()
            .all(|ack| ack.0 != 2 || ack.1 == "failed")
    );
}

#[tokio::test]
async fn unlinking_mid_reply_stops_the_reply() {
    let mut rig = Rig::on(false).await;
    rig.prompt(1, "long task");
    let Op::SendMessage(_) = rig.next_op().await else {
        panic!("the remote message must start a normal turn");
    };
    rig.uploaded("turn.started").await;
    rig.session.interrupt.store(true, Ordering::SeqCst);
    rig.controls.disable(&rig.thread_id).await;
    until("the remote reply to stop", || {
        rig.engine.cancel_token.is_cancelled()
    })
    .await;
}

#[tokio::test]
async fn a_revoked_relay_marks_a_shared_conversation_unlinked_and_stops_the_reply() {
    let mut rig = Rig::on(false).await;
    rig.prompt(1, "long task");
    let Op::SendMessage(_) = rig.next_op().await else {
        panic!("the remote message must start a normal turn");
    };
    rig.uploaded("turn.started").await;
    rig.events
        .send(RemoteEvent::Failed(runner_account::REVOKED.to_string()))
        .unwrap();
    until("the shared conversation to mark itself unlinked", || {
        rig.status().state == ThreadRemoteState::Unavailable
    })
    .await;
    assert_eq!(rig.status().reason, Some(ThreadRemoteReason::Unlinked));
    assert!(rig.engine.cancel_token.is_cancelled());
}

#[tokio::test]
async fn turning_off_after_the_reply_ends_waits_for_the_server_to_have_it() {
    let mut rig = Rig::on(false).await;
    rig.prompt(1, "short task");
    let Op::SendMessage(_) = rig.next_op().await else {
        panic!("the remote message must start a normal turn");
    };
    rig.uploaded("turn.started").await;
    for event in [
        Event::MessageStarted { index: 0 },
        Event::MessageDelta {
            index: 0,
            content: "done".to_string(),
        },
        Event::MessageComplete { index: 0 },
        turn_complete_event(),
    ] {
        rig.engine.tx_event.send(event).await.unwrap();
    }
    let ended = rig.uploaded("turn.completed").await;
    assert_eq!(ended["payload"]["turn"]["status"], "completed", "{ended}");
    rig.controls.disable(&rig.thread_id).await;
    until("remote control to turn off", || {
        rig.status() == ThreadRemoteStatus::default()
    })
    .await;
}

#[test]
fn a_reconnected_controller_takes_back_only_the_reply_it_carried() {
    let (mut controller, _sent, events, _journal) = wired_controller();
    events.send(connected("user_owner")).unwrap();
    controller.try_next_event().unwrap();
    controller.activate_prompt(RUN, "turn_web_1").unwrap();
    controller.active_run = None;
    assert!(!controller.attach_current_local_turn(Some("turn_carried")));
    controller.carried_turn = Some("turn_carried".to_string());
    assert!(!controller.attach_current_local_turn(Some("turn_other")));
    assert!(controller.attach_current_local_turn(Some("turn_carried")));
    assert!(controller.can_share_approval_with_web());
    assert!(controller.active_turn_matches(RUN, "turn_carried"));
    assert!(
        controller.active_turn_matches(RUN, "turn_web_1"),
        "a stop sent for the other device's message must still find its reply"
    );
}

#[tokio::test]
async fn a_carried_reply_that_ended_unseen_is_finished_on_attaching_again() {
    let mut reconnected = Reconnected::mid_reply().await;
    reconnected.end_reply().await;
    reconnected.relay.attach(RUN).await.unwrap();
    reconnected.assert_finished();
}

#[tokio::test]
async fn a_carried_reply_that_ends_after_the_snapshot_is_still_finished() {
    let mut reconnected = Reconnected::mid_reply().await;
    let snapshot = reconnected.relay.upload_transcript(RUN).await.unwrap();
    reconnected.end_reply().await;
    reconnected
        .relay
        .finish_attach(RUN, snapshot)
        .await
        .unwrap();
    let sent = reconnected.assert_finished();
    let latest = sent
        .iter()
        .rfind(|envelope| envelope["event"] == "session.snapshot")
        .unwrap();
    assert!(latest.to_string().contains("all done"), "{latest}");
}

#[tokio::test]
async fn a_failure_the_relay_never_announced_reconnects_and_carries_the_unsent_ending() {
    let mut reconnected = Reconnected::mid_reply().await;
    let relay = &mut reconnected.relay;
    relay.attached_once = true;
    relay.carried = None;
    let journal = relay.controller.journal.as_ref().unwrap().path.clone();
    inject_journal_persist_failures(&journal, 2);
    relay
        .controller
        .upload_envelope(RUN, "session.snapshot", None, json!({ "messages": [] }));
    assert_eq!(relay.controller.status(), Status::Failed);

    assert!(relay.pump().await.is_none());
    let shown = relay.session.status.lock().clone();
    assert_eq!(shown.state, ThreadRemoteState::Connecting);
    assert_eq!(shown.reason, Some(ThreadRemoteReason::Reconnecting));
    assert!(relay.reconnect_at.is_some());

    relay.controller.active_run = Some(ActiveRelayRun {
        run_id: RUN.to_string(),
        turn_id: reconnected.turn_id.clone(),
    });
    relay.controller.deferred_classic_terminal = Some(DeferredClassicTerminal {
        run_id: RUN.to_string(),
        turn_id: reconnected.turn_id.clone(),
        pending_envelopes: Vec::new(),
    });
    std::fs::write(&relay.host.journal_dir, "not a folder").unwrap();
    relay.reconnect_at = Some(Instant::now());
    assert!(relay.pump().await.is_none());
    assert_eq!(
        relay.carried.as_deref(),
        Some(reconnected.turn_id.as_str()),
        "the next connection must still report how the turn ended"
    );
}

#[tokio::test]
async fn signing_out_or_switching_account_turns_it_off() {
    let rig = Rig::on(false).await;
    *rig.account.lock() = None;
    until("sign-out to turn it off", || {
        rig.status().state == ThreadRemoteState::SignedOut
    })
    .await;

    let mut rig = Rig::on(false).await;
    *rig.account.lock() = Some("user_someone_else".to_string());
    rig.prompt(1, "still me?");
    until("the account switch to turn it off", || {
        rig.status().state == ThreadRemoteState::Unavailable
    })
    .await;
    assert_eq!(
        rig.status().reason,
        Some(ThreadRemoteReason::AccountChanged)
    );
    while let Ok(op) = rig.engine.rx_op.try_recv() {
        assert!(matches!(op, Op::Shutdown), "{op:?}");
    }
}

#[tokio::test]
async fn the_linked_device_answers_an_owner_only_request_once() {
    let mut fixture = Reconnected::mid_reply().await;
    let relay = &mut fixture.relay;
    let manager = Arc::clone(&relay.host.manager);
    let thread_id = relay.host.thread_id.clone();
    let share = |relay: &mut Relay, gate: &str| {
        let (approval_id, answer) =
            manager.register_owner_only_pending_approval_for_thread_for_test(&thread_id, gate);
        relay
            .approval_turns
            .insert(approval_id.clone(), "test-turn".to_string());
        relay.controller.share_pending_approval(
            &approval_id,
            "exec_shell",
            "Run a command",
            true,
            gate.to_string(),
        );
        answer
    };

    let mut allowed = share(relay, "gate_allow");
    relay.decide("gate_allow", true).await.unwrap();
    assert_eq!(
        allowed.try_recv().unwrap(),
        ExternalApprovalDecision::Allow { remember: false }
    );
    assert!(relay.decide("gate_allow", false).await.is_err());

    ThreadRemoteControls::default()
        .set_remote_approvals(&relay.host.journal_dir, &relay.host.thread_id, false)
        .await
        .unwrap();
    let mut denied = share(relay, "gate_deny");
    assert!(relay.decide("gate_deny", true).await.is_err());
    assert!(denied.try_recv().is_err());
    relay.decide("gate_deny", false).await.unwrap();
    assert_eq!(
        denied.try_recv().unwrap(),
        ExternalApprovalDecision::Deny { remember: false }
    );
}
