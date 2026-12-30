use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use codewhale_account_cli::{
    CloudComputer, CloudKeyQuestion, CloudKeyReach, CloudRegionQuestion, CloudRoute, CloudSent,
    CloudSkipped, CloudStopped,
};
use codewhale_engine::core::engine::mock_engine_handle;
use codewhale_runtime::config::Config;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::tui::history::{ToolCell, ToolStatus};
use crate::tui::test_support::{test_app_with_options, test_tui_options};
use crate::tui::views::ViewEvent;

const THREAD: &str = "f6a4a0d2-6c0e-4b6e-9f52-0f6d5b8a1c11";

#[derive(Clone, Default)]
struct Script {
    updates: Arc<Mutex<VecDeque<CloudSessionUpdate>>>,
    calls: Arc<Mutex<Vec<&'static str>>>,
    acts: Arc<Mutex<Vec<(u64, CloudAction)>>>,
}

struct ScriptedSource(Script);

impl ThreadSource for ScriptedSource {
    fn next_update(&mut self) -> Option<CloudSessionUpdate> {
        self.0.updates.lock().unwrap().pop_front()
    }

    fn retry(&self) {
        self.0.calls.lock().unwrap().push("retry");
    }

    fn act(&self, id: u64, action: CloudAction) {
        self.0.acts.lock().unwrap().push((id, action));
    }
}

impl Drop for ScriptedSource {
    fn drop(&mut self) {
        self.0.calls.lock().unwrap().push("detached");
    }
}

impl Script {
    fn send(&self, app: &mut App, updates: impl IntoIterator<Item = CloudSessionUpdate>) {
        self.updates.lock().unwrap().extend(updates);
        while app
            .cloud_thread
            .as_ref()
            .is_some_and(|thread| thread.source.is_some())
            && !self.updates.lock().unwrap().is_empty()
        {
            drain(app);
        }
        drain(app);
    }

    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }

    fn acts(&self) -> Vec<CloudAction> {
        self.acts
            .lock()
            .unwrap()
            .iter()
            .map(|(_, action)| action.clone())
            .collect()
    }

    fn finish(&self, app: &mut App, outcome: CloudActionOutcome) {
        let id = self.acts.lock().unwrap().last().unwrap().0;
        self.send(app, [CloudSessionUpdate::Acted { id, outcome }]);
    }
}

struct Begun {
    request: CloudStartRequest,
    open: bool,
    updates: Sender<StartUpdate>,
    commands: Receiver<StartCommand>,
}

#[derive(Clone)]
struct Launcher {
    begun: Arc<Mutex<Vec<Begun>>>,
    sign_ins: Arc<Mutex<usize>>,
    can_cancel: Arc<Mutex<bool>>,
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            begun: Arc::default(),
            sign_ins: Arc::default(),
            can_cancel: Arc::new(Mutex::new(true)),
        }
    }
}

impl ThreadLauncher for Launcher {
    fn begin(&self, request: CloudStartRequest, open: bool) -> StartRun {
        let (updates, received) = channel();
        let (commands, sent) = channel();
        self.begun.lock().unwrap().push(Begun {
            request,
            open,
            updates,
            commands: sent,
        });
        let can_cancel = self.can_cancel.clone();
        StartRun {
            updates: received,
            commands,
            cancel: Box::new(move || *can_cancel.lock().unwrap()),
        }
    }

    fn sign_in(&self, _app: &mut App) -> bool {
        *self.sign_ins.lock().unwrap() += 1;
        true
    }
}

impl Launcher {
    fn count(&self) -> usize {
        self.begun.lock().unwrap().len()
    }

    fn request(&self) -> CloudStartRequest {
        self.begun.lock().unwrap().last().unwrap().request.clone()
    }

    fn step(&self, app: &mut App, step: CloudStartStep) {
        self.update(app, StartUpdate::Step(step));
    }

    fn update(&self, app: &mut App, update: StartUpdate) {
        let sent = self
            .begun
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .updates
            .send(update);
        assert!(sent.is_ok());
        drain(app);
    }

    fn command(&self) -> Option<StartCommand> {
        self.begun
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .commands
            .try_recv()
            .ok()
    }

    fn refuse(&self, app: &mut App, reason: CloudRefusalReason) {
        let task = self.request().task;
        self.step(
            app,
            CloudStartStep::Refused(CloudRefusal {
                reason,
                ..unreachable(task)
            }),
        );
    }
}

fn computer() -> CloudComputer {
    CloudComputer {
        id: "box-1".into(),
        name: "build-box".into(),
        region: CloudRegion::Us,
    }
}

fn sent() -> CloudStartStep {
    CloudStartStep::Sent(CloudSent {
        thread_id: THREAD.into(),
        computer: computer(),
        turn_id: Some("turn-1".into()),
        route: CloudRoute {
            provider: "opencode-go".into(),
            model: "glm-5".into(),
            provider_id: None,
        },
        region_consent: Some(CloudRegionConsent {
            region: CloudRegion::Us,
            covers: CloudComputerUse::Create,
            computer_id: Some("box-1".into()),
        }),
        key_consent: Some(CloudKeyConsent {
            provider: "opencode-go".into(),
            computer_id: "box-1".into(),
            saved: false,
        }),
    })
}

fn starting(task: Option<&str>) -> (App, Launcher, TempDir) {
    let temp = TempDir::new().unwrap();
    let mut app = test_app_with_options(test_tui_options(temp.path()));
    let launcher = Launcher::default();
    install(
        &mut app,
        CloudSessionInfo::default(),
        None,
        Box::new(launcher.clone()),
    );
    if let Some(task) = task {
        assert!(submit(&mut app, task));
    }
    (app, launcher, temp)
}

fn press(app: &mut App, code: KeyCode) {
    if let Some(view) = app.view_stack.user_input_view() {
        view.settle_key_guard();
    }
    for event in app
        .view_stack
        .handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    {
        match event {
            ViewEvent::ApprovalDecision {
                tool_id, decision, ..
            } => assert!(decide(app, &tool_id, &decision)),
            ViewEvent::UserInputSubmitted { tool_id, response } => {
                assert!(answer(app, &tool_id, Some(&response)));
            }
            ViewEvent::UserInputCancelled { tool_id } => assert!(answer(app, &tool_id, None)),
            other => panic!("unexpected {other:?}"),
        }
    }
    drain(app);
}

fn choose(app: &mut App, label: &str) {
    let response = UserInputResponse {
        answers: vec![
            serde_json::from_value(json!({ "id": START_ID, "label": label, "value": label }))
                .unwrap(),
        ],
    };
    app.view_stack.pop();
    assert!(answer(app, START_ID, Some(&response)));
    drain(app);
}

fn info() -> CloudSessionInfo {
    CloudSessionInfo {
        thread_id: THREAD.into(),
        title: "Fix the build".into(),
        computer_id: Some("box-1".into()),
        computer: "build-box".into(),
        shared: false,
        asleep: false,
    }
}

fn watching(info: CloudSessionInfo) -> (App, Script, TempDir) {
    let (app, script, _, temp) = connected(info);
    (app, script, temp)
}

fn connected(info: CloudSessionInfo) -> (App, Script, Launcher, TempDir) {
    let temp = TempDir::new().unwrap();
    let mut app = test_app_with_options(test_tui_options(temp.path()));
    app.onboarding = OnboardingState::Provider;
    app.onboarding_needs_api_key = true;
    let script = Script::default();
    let launcher = Launcher::default();
    install(
        &mut app,
        info,
        Some(Box::new(ScriptedSource(script.clone()))),
        Box::new(launcher.clone()),
    );
    (app, script, launcher, temp)
}

fn recorded() -> Vec<CloudSessionUpdate> {
    include_str!("../../../tests/fixtures/cloud_session_envelopes.jsonl")
        .lines()
        .map(|line| {
            let mut line: Value = serde_json::from_str(line).unwrap();
            CloudSessionUpdate::Event {
                source: if line["source"] == "engine" {
                    CloudEventSource::Engine
                } else {
                    CloudEventSource::Platform
                },
                event: line["event"].take(),
            }
        })
        .collect()
}

fn engine(event: Value) -> CloudSessionUpdate {
    CloudSessionUpdate::Event {
        source: CloudEventSource::Engine,
        event,
    }
}

fn summary(app: &App) -> Vec<String> {
    app.history
        .iter()
        .map(|cell| match cell {
            HistoryCell::User { content } => format!("user: {content}"),
            HistoryCell::Assistant { content, streaming } => {
                format!("assistant({streaming}): {content}")
            }
            HistoryCell::Thinking {
                content, streaming, ..
            } => format!("thinking({streaming}): {content}"),
            HistoryCell::System { content } => format!("system: {content}"),
            HistoryCell::Error { message, .. } => format!("error: {message}"),
            HistoryCell::Tool(ToolCell::Exec(cell)) => format!(
                "exec({:?}): {} -> {}",
                cell.status,
                cell.command,
                cell.output.as_deref().unwrap_or("-")
            ),
            other => format!("{other:?}"),
        })
        .collect()
}

fn screen(app: &mut App) -> String {
    sized_screen(app, 120, 40)
}

fn sized_screen(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| {
            let _ = crate::tui::ui::frame::render(frame, app, &Config::default());
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

#[test]
fn recorded_envelopes_become_replies_tool_cells_cards_and_questions() {
    let (mut app, script, _temp) = watching(info());
    let events = recorded();
    script.send(&mut app, events[..10].to_vec());
    let live = summary(&app);
    assert_eq!(live[1], "user: Run the tests");
    assert_eq!(live[2], "thinking(false): The suite needs a shell.");
    assert_eq!(live[3], "exec(Running): npm test -> -");
    assert_eq!(
        live[4],
        "system: Permission needed · On build-box\nexec_shell: npm test\nRun the test suite"
    );
    assert_eq!(live.len(), 5, "{live:#?}");
    assert_eq!(
        app.effective_route_identity_display().1,
        "Cloud · build-box · Working"
    );

    script.send(&mut app, events[10..].to_vec());
    let done = summary(&app);
    assert_eq!(done[3], "exec(Success): npm test -> 12 passed");
    assert!(done[4].ends_with("\nAnswered elsewhere: allowed"));
    assert_eq!(
        done[5],
        "system: Question · On build-box\nCommit the change?\n  1. Commit: Create one commit\n  \
         2. Wait\nAnswered"
    );
    assert_eq!(done[6], "assistant(false): All 12 tests pass.");
    assert_eq!(done.len(), 7, "{done:#?}");
    assert_eq!(
        app.effective_route_identity_display().1,
        "Cloud · build-box"
    );
    assert!(!app.is_loading);
    let screen = screen(&mut app);
    for text in ["Cloud · build-box", "npm test", "All 12 tests pass."] {
        assert!(screen.contains(text), "{text} is missing:\n{screen}");
    }
    assert!(!screen.contains("hidden bookkeeping"));
}

#[test]
fn a_reset_replays_history_without_losing_or_repeating_messages() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded());
    let whole = summary(&app);
    script.send(
        &mut app,
        std::iter::once(CloudSessionUpdate::Reset).chain(recorded()),
    );
    assert_eq!(summary(&app), whole);
}

#[test]
fn a_long_transcript_keeps_past_and_live_replies_attached() {
    let (mut app, script, _temp) = watching(info());
    let reply = |event: &str, id: usize, status: &str, text: &str| {
        engine(json!({
            "event": event, "turn_id": "turn-1", "item_id": format!("item-{id}"),
            "payload": { "item": {
                "id": format!("item-{id}"), "kind": "agent_message", "status": status, "detail": text,
            } },
        }))
    };
    script.send(
        &mut app,
        (0..4_990).map(|id| reply("item.completed", id, "completed", "old")),
    );
    script.send(
        &mut app,
        [reply("item.started", 9_000, "in_progress", "start")],
    );
    script.send(
        &mut app,
        (5_000..5_030).map(|id| reply("item.completed", id, "completed", "new")),
    );
    script.send(
        &mut app,
        [reply("item.completed", 9_000, "completed", "finished")],
    );
    let cells = summary(&app);
    let count = |text: &str| cells.iter().filter(|cell| cell.ends_with(text)).count();
    assert_eq!(count(": old"), 4_990);
    assert_eq!(count(": finished"), 1);
    assert_eq!(count(": start"), 0);
    assert_eq!(count(": new"), 30);
}

#[test]
fn a_pending_read_adds_each_open_request_once_with_its_folder() {
    let (mut app, script, _temp) = watching(info());
    let pending = CloudSessionUpdate::Pending {
        approvals: vec![json!({
            "id": "approval-7", "turn_id": "turn-1", "tool_name": "exec_shell",
            "input": { "command": "make deploy" }, "description": "Deploy",
        })],
        inputs: Vec::new(),
        folder: Some("/work/shop".into()),
    };
    script.send(&mut app, [pending.clone(), pending.clone()]);
    let cards = summary(&app);
    assert_eq!(cards.len(), 2, "{cards:#?}");
    assert!(cards[1].ends_with("\nFolder: /work/shop"));
    script.send(
        &mut app,
        [
            engine(json!({
                "event": "approval.decided", "turn_id": "turn-1",
                "payload": { "approval_id": "approval-7", "decision": "deny", "timeout": true },
            })),
            pending,
        ],
    );
    let cards = summary(&app);
    assert_eq!(cards.len(), 2);
    assert!(cards[1].ends_with("\nThis request expired"));
}

#[test]
fn a_turn_that_ends_closes_its_cards_and_running_cells() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded()[..10].to_vec());
    script.send(
        &mut app,
        [engine(json!({
            "event": "turn.completed", "turn_id": "turn-1",
            "payload": { "turn": { "id": "turn-1", "status": "failed", "error": "The model stopped" } },
        }))],
    );
    let cells = summary(&app);
    assert_eq!(cells[3], "exec(Stopped): npm test -> -");
    assert!(cells[4].ends_with("\nThis request expired"));
    assert_eq!(cells[5], "error: The model stopped");
}

#[test]
fn a_stopped_computer_shows_stored_history_and_asleep() {
    let (mut app, script, _temp) = watching(CloudSessionInfo {
        asleep: true,
        ..info()
    });
    script.send(&mut app, recorded());
    assert_eq!(
        app.effective_route_identity_display().1,
        "Cloud · build-box · Asleep"
    );
    let cells = summary(&app);
    assert!(cells[0].contains("Send a message to start it."));
    assert!(cells.contains(&"assistant(false): All 12 tests pass.".to_string()));
    script.send(&mut app, [CloudSessionUpdate::Asleep(false)]);
    assert_eq!(
        app.effective_route_identity_display().1,
        "Cloud · build-box"
    );
}

#[test]
fn losing_the_connection_keeps_the_transcript_and_says_so() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded());
    let before = summary(&app);
    script.send(&mut app, [CloudSessionUpdate::Disconnected]);
    assert_eq!(summary(&app), before);
    assert_eq!(
        app.effective_route_identity_display().1,
        "Cloud · build-box · Reconnecting"
    );
    assert!(holds_input(&mut app, "/retry"));
    assert_eq!(script.calls(), ["retry"]);
    script.send(&mut app, [CloudSessionUpdate::Connected]);
    assert_eq!(
        app.effective_route_identity_display().1,
        "Cloud · build-box"
    );
}

#[test]
fn the_end_of_access_clears_the_screen_and_stays_closed() {
    for (end, text) in [
        (CloudSessionEnd::SignedOut, "You signed out"),
        (
            CloudSessionEnd::AccountChanged,
            "The signed-in account changed",
        ),
        (
            CloudSessionEnd::AccessLost,
            "You no longer have access to this conversation",
        ),
    ] {
        let (mut app, script, _temp) = watching(info());
        script.send(&mut app, recorded());
        script.send(
            &mut app,
            std::iter::once(CloudSessionUpdate::Ended(end)).chain(recorded()),
        );
        let cells = summary(&app);
        assert_eq!(cells.len(), 1, "{cells:#?}");
        assert!(cells[0].contains(text), "{cells:#?}");
        assert!(app.tool_details_by_cell.is_empty());
        assert_eq!(script.calls(), ["detached"]);
        assert!(app.cloud_thread.as_ref().unwrap().exit_line(&app).is_none());
        assert!(holds_input(&mut app, "hello"));
        let screen = screen(&mut app);
        assert!(!screen.contains("npm test"), "{screen}");
        assert!(!screen.contains("Fix the build"), "{screen}");
    }
}

#[test]
fn quitting_or_switching_only_detaches_and_names_the_way_back() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded()[..10].to_vec());
    script.send(&mut app, [CloudSessionUpdate::Connected]);
    assert_eq!(
        app.cloud_thread.as_ref().unwrap().exit_line(&app),
        Some(format!(
            "Still running in the cloud. Return with: codewhale resume {THREAD}"
        ))
    );
    app.set_current_session_id(Some("another-session".into()));
    assert!(app.cloud_thread.is_none());
    assert_eq!(script.calls(), ["detached"]);

    let (app, script, _temp) = watching(info());
    drop(app);
    assert_eq!(script.calls(), ["detached"]);
}

#[test]
fn local_commands_stay_off_and_the_draft_is_kept() {
    let (mut app, _script, _temp) = watching(info());
    for held in ["!ls", "/model", "/undo", "/diff", "/compact", "/unknown"] {
        app.input = held.into();
        assert!(holds_input(&mut app, held), "{held} must wait");
        assert_eq!(app.input, held);
    }
    for open in [
        "/help",
        "/exit",
        "/quit",
        "/resume abc",
        "/logout",
        "fix it",
        "",
    ] {
        assert!(!holds_input(&mut app, open), "{open} must pass");
    }
    assert!(
        dispatch_refusal(&app)
            .unwrap()
            .contains("isn't available in a cloud conversation")
    );
    app.cloud_thread.as_mut().unwrap().info.shared = true;
    assert!(holds_input(&mut app, "fix it"));
    assert!(
        dispatch_refusal(&app)
            .unwrap()
            .starts_with("This conversation is shared")
    );
}

#[tokio::test]
async fn a_message_never_reaches_the_local_engine() {
    let (mut app, _script, _temp) = watching(info());
    let mut engine = mock_engine_handle();
    crate::tui::ui::dispatch_user_message(
        &mut app,
        &Config::default(),
        &engine.handle,
        crate::tui::app::QueuedMessage::new("hello".into(), None),
    )
    .await
    .unwrap();
    assert!(engine.rx_op.try_recv().is_err());
    assert_eq!(app.input, "hello");
    assert!(!app.is_loading);
}

#[test]
fn opening_needs_no_local_model_or_key() {
    let (mut app, _script, _temp) = watching(info());
    assert_eq!(app.onboarding, OnboardingState::None);
    assert!(!app.onboarding_needs_api_key);
    assert!(!app.launch.visible);
    let screen = screen(&mut app);
    assert!(screen.contains("Cloud · build-box"), "{screen}");
    assert!(screen.contains("Fix the build"), "{screen}");
    assert!(!screen.contains("not connected"), "{screen}");
}

#[test]
fn a_running_tool_keeps_its_own_cell_kind() {
    let (mut app, script, _temp) = watching(info());
    script.send(
        &mut app,
        [engine(json!({
            "event": "item.started", "turn_id": "turn-1",
            "payload": {
                "item": { "id": "item-read", "kind": "tool_call", "status": "in_progress" },
                "tool": { "id": "call-9", "name": "read_file", "input": { "path": "src/main.rs" } },
            },
        }))],
    );
    let Some(HistoryCell::Tool(ToolCell::Exploring(cell))) = app.history.last() else {
        panic!("a file read is an exploring cell: {:?}", app.history.last());
    };
    assert_eq!(cell.entries[0].status, ToolStatus::Running);
}

#[test]
fn a_task_becomes_a_cloud_conversation_after_both_questions() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    let request = launcher.request();
    assert_eq!(request.task, "Run the tests");
    assert!(matches!(
        request.conversation,
        CloudConversation::New { .. }
    ));
    assert!(launcher.begun.lock().unwrap()[0].open);
    assert_eq!(
        app.effective_route_identity_display().1,
        "Cloud · Checking your account and cloud computers…"
    );
    assert!(app.cloud_thread.as_ref().unwrap().exit_line(&app).is_none());

    launcher.step(
        &mut app,
        CloudStartStep::AskRegion(CloudRegionQuestion {
            region: CloudRegion::Us,
            needed: CloudComputerUse::Create,
            computer: None,
            skipped: None,
        }),
    );
    let shown = screen(&mut app);
    assert!(
        shown.contains("Create a cloud computer in the United States?"),
        "{shown}"
    );
    choose(&mut app, "Continue");
    assert!(matches!(
        launcher.command(),
        Some(StartCommand::Answer(CloudAnswer::AgreeRegion(
            CloudRegion::Us
        )))
    ));

    launcher.step(
        &mut app,
        CloudStartStep::AskKey(CloudKeyQuestion {
            provider: "opencode-go".into(),
            computer: computer(),
            reach: CloudKeyReach::EverySessionUntilComputerStops,
            saved: false,
        }),
    );
    let shown = screen(&mut app);
    assert!(shown.contains("OpenCode Go"), "{shown}");
    let words = shown.replace('│', " ");
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("Work there can use it until build-box stops."),
        "{shown}"
    );
    choose(&mut app, "Continue");
    assert!(matches!(
        launcher.command(),
        Some(StartCommand::Answer(CloudAnswer::UseKey))
    ));

    launcher.step(&mut app, sent());
    assert!(
        app.cloud_thread
            .as_ref()
            .unwrap()
            .exit_line(&app)
            .unwrap()
            .ends_with(THREAD)
    );
    let script = Script::default();
    launcher.update(
        &mut app,
        StartUpdate::Opened(info(), Box::new(ScriptedSource(script.clone()))),
    );
    script.send(&mut app, recorded());
    let cells = summary(&app);
    assert_eq!(
        cells
            .iter()
            .filter(|cell| *cell == "user: Run the tests")
            .count(),
        1,
        "{cells:#?}"
    );
    assert!(cells[0].contains(&format!("codewhale resume {THREAD}")));

    assert!(submit(&mut app, "Now the docs"));
    let next = launcher.request();
    assert_eq!(launcher.count(), 2);
    assert!(!launcher.begun.lock().unwrap()[1].open);
    assert!(
        matches!(next.conversation, CloudConversation::Existing { thread_id } if thread_id == THREAD)
    );
    assert_eq!(
        next.agreed_region.unwrap().covers,
        CloudComputerUse::Running,
        "creating or starting a computer asks again"
    );
    assert!(next.agreed_key.is_some());
}

#[test]
fn a_no_cancels_and_puts_the_task_back() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    launcher.step(
        &mut app,
        CloudStartStep::AskRegion(CloudRegionQuestion {
            region: CloudRegion::Us,
            needed: CloudComputerUse::Start,
            computer: Some(computer()),
            skipped: None,
        }),
    );
    press(&mut app, KeyCode::Esc);
    assert!(matches!(
        launcher.command(),
        Some(StartCommand::Answer(CloudAnswer::Decline))
    ));
    launcher.step(
        &mut app,
        CloudStartStep::Cancelled(CloudStopped {
            task: "Run the tests".into(),
            computer: None,
            power: CloudPower::Asleep,
            thread_id: None,
        }),
    );
    assert_eq!(app.input, "Run the tests");
    assert!(
        summary(&app)
            .last()
            .unwrap()
            .ends_with("Cancelled. Nothing was sent.")
    );
    assert!(app.cloud_thread.as_ref().unwrap().exit_line(&app).is_none());
}

#[test]
fn a_key_typed_as_the_question_appears_does_not_answer_it() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    launcher.step(
        &mut app,
        CloudStartStep::AskRegion(CloudRegionQuestion {
            region: CloudRegion::Us,
            needed: CloudComputerUse::Create,
            computer: None,
            skipped: None,
        }),
    );
    let events = app
        .view_stack
        .handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    assert!(
        matches!(events[..], [ViewEvent::StatusToast { .. }]),
        "{events:?}"
    );
    assert!(launcher.command().is_none());
    assert!(!app.view_stack.is_empty());
}

#[test]
fn signing_in_starts_here_and_the_same_task_continues() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    launcher.refuse(&mut app, CloudRefusalReason::SignedOut);
    assert_eq!(*launcher.sign_ins.lock().unwrap(), 1);
    assert!(waits_for_sign_in(&app));
    assert!(app.input.is_empty());
    sign_in_finished(&mut app, AccountOperationOutcome::Complete);
    assert!(matches!(launcher.command(), Some(StartCommand::Retry)));
    assert_eq!(launcher.count(), 1, "the same start continues");
    assert!(!waits_for_sign_in(&app));

    launcher.refuse(&mut app, CloudRefusalReason::SignedOut);
    sign_in_finished(&mut app, AccountOperationOutcome::Cancelled);
    assert_eq!(app.input, "Run the tests");
    assert!(launcher.command().is_none());
}

#[test]
fn every_refusal_keeps_the_task_and_says_why_in_one_line() {
    use CloudRefusalReason as Reason;
    let provider = || "opencode-go".to_string();
    for (reason, text) in [
        (Reason::SignInLimited { enrolled: true }, "another profile"),
        (
            Reason::SignInLimited { enrolled: false },
            "CODEWHALE_DEVICE_ENROLLMENT",
        ),
        (Reason::NoPlan, "plan"),
        (Reason::NoHours, "no cloud hours left"),
        (Reason::ComputerLimit { limit: Some(1) }, "limit"),
        (
            Reason::KeyMissing {
                provider: provider(),
            },
            "codewhale auth set --provider opencode-go",
        ),
        (
            Reason::KeyNotPortable {
                provider: provider(),
            },
            "only works on this computer",
        ),
        (Reason::Unreachable, "Can't reach Codewhale"),
        (Reason::KeysUnchecked, "Couldn't check the keys saved"),
        (
            Reason::GoUnavailable,
            "OpenCode Go key can't use this model",
        ),
        (
            Reason::KeyChoice {
                provider: "deepseek".into(),
                usable: vec![provider(), "openrouter".into()],
            },
            "for example: codewhale --cloud --provider opencode-go",
        ),
    ] {
        let (mut app, launcher, _temp) = starting(Some("Run the tests"));
        launcher.refuse(&mut app, reason.clone());
        assert_eq!(app.input, "Run the tests", "{reason:?}");
        let last = summary(&app).pop().unwrap();
        assert!(last.contains(text), "{reason:?}: {last}");
        assert!(!last.contains('{'), "{last}");
        assert!(app.cloud_thread.as_ref().unwrap().exit_line(&app).is_none());
    }
}

#[test]
fn sending_the_same_text_again_retries_and_new_text_starts_over() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    assert!(holds_input(&mut app, "another"), "one send at a time");
    launcher.refuse(&mut app, CloudRefusalReason::Unreachable);
    assert!(!holds_input(&mut app, "Run the tests"));
    submit(&mut app, "Run the tests");
    assert!(matches!(launcher.command(), Some(StartCommand::Retry)));
    assert_eq!(launcher.count(), 1);
    launcher.refuse(&mut app, CloudRefusalReason::Unreachable);
    submit(&mut app, "Run the linter");
    assert_eq!(launcher.count(), 2);
    assert_eq!(launcher.request().task, "Run the linter");
    let users: Vec<_> = summary(&app)
        .into_iter()
        .filter(|cell| cell.starts_with("user:"))
        .collect();
    assert_eq!(users, ["user: Run the linter"]);
}

#[test]
fn a_permission_is_answered_here_once() {
    for (key, allow, text) in [
        (KeyCode::Char('y'), true, "\nAllowed"),
        (KeyCode::Char('n'), false, "\nDenied"),
    ] {
        let (mut app, script, _temp) = watching(info());
        script.send(&mut app, recorded()[..10].to_vec());
        let shown = screen(&mut app);
        for text in ["Allow once", "On build-box", "npm test"] {
            assert!(shown.contains(text), "{text} is missing:\n{shown}");
        }
        press(&mut app, key);
        assert!(app.view_stack.is_empty());
        assert_eq!(
            script.acts(),
            [CloudAction::Approve {
                approval_id: "approval-1".into(),
                allow,
            }]
        );
        script.finish(&mut app, CloudActionOutcome::Done);
        assert!(app.view_stack.is_empty());
        script.send(
            &mut app,
            [engine(json!({
                "event": "approval.decided", "turn_id": "turn-1",
                "payload": {
                    "approval_id": "approval-1", "decision": if allow { "allow" } else { "deny" },
                },
            }))],
        );
        assert!(summary(&app)[4].ends_with(text), "{:?}", summary(&app));
    }
}

#[test]
fn a_permission_never_offers_or_saves_a_lasting_rule() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded()[..10].to_vec());
    for key in ['a', 'm', 'g'] {
        press(&mut app, KeyCode::Char(key));
        assert!(script.acts().is_empty(), "{key}");
    }
    let shown = screen(&mut app);
    for text in ["Always", "session", "every time"] {
        assert!(!shown.contains(text), "{text}:\n{shown}");
    }
}

#[test]
fn an_answer_that_fails_is_asked_again_and_a_late_one_is_not() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded()[..10].to_vec());
    press(&mut app, KeyCode::Char('y'));
    script.finish(&mut app, CloudActionOutcome::Unconfirmed);
    assert!(!app.view_stack.is_empty());
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(script.acts().len(), 2);
    script.finish(&mut app, CloudActionOutcome::NotPending);
    assert!(app.view_stack.is_empty());
}

#[test]
fn a_permission_answered_elsewhere_closes_here() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded()[..10].to_vec());
    assert!(!app.view_stack.is_empty());
    script.send(&mut app, recorded()[10..12].to_vec());
    assert!(app.view_stack.is_empty());
    assert!(script.acts().is_empty());
    assert!(summary(&app)[4].ends_with("\nAnswered elsewhere: allowed"));
}

#[test]
fn a_question_is_answered_here_and_escape_stops_the_turn() {
    for escape in [false, true] {
        let (mut app, script, _temp) = watching(info());
        script.send(&mut app, recorded()[..12].to_vec());
        script.send(&mut app, recorded()[12..14].to_vec());
        let shown = screen(&mut app);
        assert!(shown.contains("Commit the change?"), "{shown}");
        if escape {
            press(&mut app, KeyCode::Esc);
            assert_eq!(
                script.acts(),
                [CloudAction::Stop {
                    turn_id: "turn-1".into()
                }]
            );
            continue;
        }
        press(&mut app, KeyCode::Char('1'));
        let acts = script.acts();
        let [CloudAction::Answer { input_id, answers }] = &acts[..] else {
            panic!("{acts:?}");
        };
        assert_eq!(input_id, "input-1");
        assert_eq!(answers[0]["id"], "next");
        assert_eq!(answers[0]["value"], "Commit");
        script.finish(&mut app, CloudActionOutcome::Done);
        script.send(&mut app, recorded()[14..15].to_vec());
        assert!(summary(&app)[5].ends_with("\nAnswered"));
    }
}

#[test]
fn a_message_joins_a_running_turn_and_falls_back_to_a_new_one() {
    let (mut app, script, launcher, _temp) = connected(info());
    script.send(&mut app, recorded()[..9].to_vec());
    assert!(!holds_input(&mut app, "Use Node 22"));
    submit(&mut app, "Use Node 22");
    assert_eq!(
        script.acts(),
        [CloudAction::Steer {
            turn_id: "turn-1".into(),
            prompt: "Use Node 22".into(),
        }]
    );
    assert_eq!(launcher.count(), 0);
    script.finish(&mut app, CloudActionOutcome::NotPending);
    assert_eq!(launcher.request().task, "Use Node 22");
    assert!(app.input.is_empty());

    let (mut app, script, launcher, _temp) = connected(info());
    script.send(&mut app, recorded()[..9].to_vec());
    submit(&mut app, "Use Node 22");
    script.finish(&mut app, CloudActionOutcome::Unconfirmed);
    assert_eq!(app.input, "Use Node 22");
    assert_eq!(
        launcher.count(),
        0,
        "an unconfirmed message is never resent"
    );
}

#[test]
fn escape_stops_the_turn_once_and_can_be_tried_again() {
    let (mut app, script, _temp) = watching(info());
    assert!(!can_stop(&app));
    script.send(&mut app, recorded()[..9].to_vec());
    assert!(can_stop(&app));
    assert!(stop(&mut app));
    assert!(stop(&mut app));
    assert_eq!(script.acts().len(), 1);
    script.finish(&mut app, CloudActionOutcome::Unconfirmed);
    assert!(stop(&mut app));
    assert_eq!(script.acts().len(), 2);
    script.send(
        &mut app,
        [engine(json!({
            "event": "turn.completed", "turn_id": "turn-1",
            "payload": { "turn": { "id": "turn-1", "status": "interrupted" } },
        }))],
    );
    assert!(!can_stop(&app));
}

#[test]
fn escape_during_a_start_cancels_it_unless_the_task_is_already_going_out() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    *launcher.can_cancel.lock().unwrap() = false;
    assert!(stop(&mut app));
    assert!(can_stop(&app));
    launcher.step(&mut app, sent());
    assert!(app.cloud_thread.as_ref().unwrap().exit_line(&app).is_some());
}

#[test]
fn a_shared_conversation_is_only_read_here() {
    let (mut app, script, _temp) = watching(CloudSessionInfo {
        shared: true,
        ..info()
    });
    script.send(&mut app, recorded()[..10].to_vec());
    assert!(app.view_stack.is_empty());
    assert!(!can_stop(&app));
    assert!(holds_input(&mut app, "hello"));
    assert!(!submit(&mut app, "hello"));
    assert!(script.acts().is_empty());
    assert!(summary(&app)[4].ends_with("\nAnswer on desktop or the web."));
}

#[test]
fn losing_the_account_closes_open_requests_and_returns_unsent_text() {
    let (mut app, script, launcher, _temp) = connected(info());
    script.send(&mut app, recorded()[..10].to_vec());
    assert!(!app.view_stack.is_empty());
    script.send(
        &mut app,
        [CloudSessionUpdate::Ended(CloudSessionEnd::AccountChanged)],
    );
    assert!(app.view_stack.is_empty());
    assert!(!submit(&mut app, "hello"));
    assert_eq!(launcher.count(), 0);
    assert!(script.acts().is_empty());

    let (mut app, script, _launcher, _temp) = connected(info());
    submit(&mut app, "Run it again");
    script.send(
        &mut app,
        [CloudSessionUpdate::Ended(CloudSessionEnd::SignedOut)],
    );
    assert_eq!(app.input, "Run it again");
}

#[test]
fn a_cloud_launch_without_a_task_waits_for_one() {
    let (mut app, launcher, _temp) = starting(None);
    assert!(summary(&app)[0].contains("Type a task"));
    assert_eq!(launcher.count(), 0);
    submit(&mut app, "Run the tests");
    assert_eq!(launcher.count(), 1);
}

fn working(app: &mut App, script: &Script) {
    script.send(app, recorded()[..9].to_vec());
    script.send(app, [CloudSessionUpdate::Connected]);
    assert!(can_stop(app));
}

#[test]
fn a_message_to_a_computer_that_fell_asleep_with_an_open_task_starts_it_again() {
    for known in [true, false] {
        let (mut app, script, launcher, _temp) = connected(info());
        working(&mut app, &script);
        if known {
            script.send(&mut app, [CloudSessionUpdate::Asleep(true)]);
        }
        submit(&mut app, "Use Node 22");
        if !known {
            script.finish(
                &mut app,
                CloudActionOutcome::Refused {
                    code: "session_computer_unavailable".into(),
                },
            );
        }
        assert_eq!(script.acts().len(), usize::from(!known));
        assert_eq!(launcher.count(), 1);
        let request = launcher.request();
        assert_eq!(request.task, "Use Node 22");
        assert!(matches!(
            request.conversation,
            CloudConversation::Existing { thread_id } if thread_id == THREAD
        ));
        assert!(app.input.is_empty());
    }
}

#[test]
fn escape_while_asleep_never_sends_a_stop() {
    let (mut app, script, launcher, _temp) = connected(info());
    working(&mut app, &script);
    script.send(&mut app, [CloudSessionUpdate::Asleep(true)]);
    assert!(!can_stop(&app));
    assert!(!stop(&mut app));
    assert!(script.acts().is_empty());
    submit(&mut app, "Use Node 22");
    assert!(can_stop(&app), "a start can still be cancelled");
    assert!(stop(&mut app));
    assert!(script.acts().is_empty());
    assert_eq!(launcher.count(), 1);

    let (mut app, script, _temp) = watching(info());
    working(&mut app, &script);
    assert!(stop(&mut app));
    script.finish(
        &mut app,
        CloudActionOutcome::Refused {
            code: "session_computer_unavailable".into(),
        },
    );
    assert!(!can_stop(&app));
}

#[test]
fn a_sleeping_computer_shows_no_request_to_answer() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded()[..10].to_vec());
    assert!(!app.view_stack.is_empty());
    script.send(&mut app, [CloudSessionUpdate::Asleep(true)]);
    assert!(app.view_stack.is_empty());
}

#[test]
fn a_cancel_after_a_start_says_the_computer_is_on_and_how_to_put_it_to_sleep() {
    for (power, text) in [
        (
            CloudPower::On,
            "build-box is on and using your cloud hours.",
        ),
        (
            CloudPower::Starting,
            "build-box is starting and will use your cloud hours.",
        ),
    ] {
        let (mut app, launcher, _temp) = starting(Some("Run the tests"));
        launcher.step(
            &mut app,
            CloudStartStep::Cancelled(CloudStopped {
                task: "Run the tests".into(),
                computer: Some(computer()),
                power,
                thread_id: None,
            }),
        );
        let last = summary(&app).pop().unwrap();
        for text in [
            "Nothing was sent.",
            text,
            "codewhale account computers pause box-1",
        ] {
            assert!(last.contains(text), "{text}: {last}");
        }
        let exit = app.cloud_thread.as_ref().unwrap().exit_line(&app).unwrap();
        assert!(exit.contains(text), "{exit}");
    }
}

#[test]
fn a_refusal_after_a_start_says_the_computer_is_on() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    launcher.step(
        &mut app,
        CloudStartStep::Refused(CloudRefusal {
            reason: CloudRefusalReason::Busy,
            computer: Some(computer()),
            power: CloudPower::On,
            ..unreachable("Run the tests".into())
        }),
    );
    let last = summary(&app).pop().unwrap();
    assert!(
        last.contains("codewhale account computers pause box-1"),
        "{last}"
    );
}

#[test]
fn quitting_while_starting_or_sending_names_the_computer_and_the_way_back() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    let state = |power, thread_id| {
        StartUpdate::At(CloudStartState {
            computer: Some(computer()),
            power,
            thread_id,
        })
    };
    let exit = |app: &App| app.cloud_thread.as_ref().unwrap().exit_line(app);
    launcher.update(&mut app, state(CloudPower::Asleep, None));
    assert_eq!(exit(&app), None);
    launcher.update(&mut app, state(CloudPower::Starting, None));
    let line = exit(&app).unwrap();
    assert!(line.starts_with("build-box is starting"), "{line}");
    assert!(!line.contains("codewhale resume"), "{line}");
    launcher.update(&mut app, state(CloudPower::On, Some(THREAD.into())));
    launcher.step(
        &mut app,
        CloudStartStep::Progress(CloudStartProgress::Sending),
    );
    let line = exit(&app).unwrap();
    assert!(
        line.contains(&format!("codewhale resume {THREAD}")),
        "{line}"
    );
    assert!(line.contains("build-box is on"), "{line}");
}

#[test]
fn only_a_working_conversation_is_called_still_running() {
    let (mut app, script, _temp) = watching(info());
    let exit = |app: &App| app.cloud_thread.as_ref().unwrap().exit_line(app).unwrap();
    working(&mut app, &script);
    assert!(exit(&app).starts_with("Still running in the cloud."));
    script.send(&mut app, [CloudSessionUpdate::Disconnected]);
    assert!(!exit(&app).contains("Still running"));
    script.send(&mut app, [CloudSessionUpdate::Connected]);
    script.send(&mut app, recorded()[9..].to_vec());
    assert!(exit(&app).starts_with("This conversation is saved in the cloud."));
    script.send(&mut app, [CloudSessionUpdate::Asleep(true)]);
    assert!(exit(&app).starts_with("Asleep in the cloud."));
}

#[test]
fn new_starts_another_cloud_conversation_and_never_a_local_one() {
    for command in ["/new", "/new creator", "/clear"] {
        let (mut app, script, launcher, _temp) = connected(info());
        script.send(&mut app, recorded());
        app.input = command.into();
        assert!(holds_input(&mut app, command), "{command}");
        assert!(app.input.is_empty());
        assert_eq!(script.calls(), ["detached"]);
        let shown = summary(&app);
        assert!(shown[0].contains("Type a task"), "{shown:?}");
        assert!(shown[1].contains(THREAD), "{shown:?}");
        assert!(
            !app.effective_route_identity_display()
                .1
                .contains("build-box")
        );
        assert!(submit(&mut app, "Run the linter"));
        let request = launcher.request();
        assert!(matches!(
            request.conversation,
            CloudConversation::New { .. }
        ));
        assert_eq!(request.agreed_region, None);
        assert_eq!(request.agreed_key, None);
    }
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    assert!(holds_input(&mut app, "/new"));
    assert!(is_starting(&app), "a send in progress is not dropped");
    assert_eq!(launcher.count(), 1);
}

#[test]
fn the_old_computer_leaves_the_header_when_the_account_goes() {
    for end in [CloudSessionEnd::SignedOut, CloudSessionEnd::AccountChanged] {
        let (mut app, script, _temp) = watching(info());
        script.send(&mut app, [CloudSessionUpdate::Ended(end)]);
        assert_eq!(app.effective_route_identity_display().1, "Cloud");
        assert!(!screen(&mut app).contains("build-box"));
    }
}

#[test]
fn a_cloud_question_typed_over_is_not_answered() {
    let (mut app, script, _temp) = watching(info());
    script.send(&mut app, recorded()[..14].to_vec());
    let events = app
        .view_stack
        .handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    assert!(
        matches!(events[..], [ViewEvent::StatusToast { .. }]),
        "{events:?}"
    );
    assert!(script.acts().is_empty());
}

#[test]
fn the_key_question_shows_cancel_on_a_small_terminal() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    launcher.step(
        &mut app,
        CloudStartStep::AskKey(CloudKeyQuestion {
            provider: "opencode-go".into(),
            computer: computer(),
            reach: CloudKeyReach::EverySessionUntilComputerStops,
            saved: false,
        }),
    );
    let shown = sized_screen(&mut app, 40, 20);
    for text in ["Continue", "Cancel"] {
        assert!(shown.contains(text), "{text}:\n{shown}");
    }
}

#[test]
fn a_new_computer_is_offered_after_naming_the_skipped_one_and_what_stays_here() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    launcher.step(
        &mut app,
        CloudStartStep::AskRegion(CloudRegionQuestion {
            region: CloudRegion::Us,
            needed: CloudComputerUse::Create,
            computer: None,
            skipped: Some(CloudSkipped {
                name: "old-box".into(),
                reason: CloudSkip::OtherRegion(CloudRegion::Eu),
            }),
        }),
    );
    let shown = screen(&mut app);
    let shown = shown.replace('│', " ");
    let words = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    for text in [
        "old-box can't be used right now because its region is the EU or the UK.",
        "Create a cloud computer in the United States?",
        "Files on this computer aren't sent.",
    ] {
        assert!(words.contains(text), "{text}:\n{shown}");
    }
}

#[test]
fn a_saved_key_from_another_provider_is_named_in_its_question() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    launcher.step(
        &mut app,
        CloudStartStep::AskKey(CloudKeyQuestion {
            provider: "opencode-go".into(),
            computer: computer(),
            reach: CloudKeyReach::EverySessionUntilComputerStops,
            saved: true,
        }),
    );
    let shown = screen(&mut app);
    assert!(
        shown.contains("Use the OpenCode Go key saved in your account"),
        "{shown}"
    );
}

#[test]
fn local_permissions_stay_out_of_a_cloud_footer() {
    let (mut app, _script, _temp) = watching(info());
    let shown = screen(&mut app);
    let footer = shown.trim_end().lines().last().unwrap();
    assert!(footer.contains("Cloud"), "{footer}");
    let local = crate::tui::underwater::dial_chip(&app).0;
    assert!(!footer.contains(local.as_ref()), "{footer}");
    assert!(!footer.to_lowercase().contains("tab"), "{footer}");
}

#[test]
fn an_unconfirmed_send_stays_uncertain_when_reopening_fails() {
    let (mut app, launcher, _temp) = starting(Some("Run the tests"));
    launcher.step(
        &mut app,
        CloudStartStep::Refused(CloudRefusal {
            reason: CloudRefusalReason::SendUnconfirmed,
            thread_id: Some(THREAD.into()),
            may_have_sent: true,
            ..unreachable("Run the tests".into())
        }),
    );
    launcher.update(&mut app, StartUpdate::NotOpened);
    let last = summary(&app).pop().unwrap();
    assert!(last.contains("may have been sent"), "{last}");
    assert!(!last.contains("Your message was sent"), "{last}");
    assert_eq!(app.input, "Run the tests");
}
