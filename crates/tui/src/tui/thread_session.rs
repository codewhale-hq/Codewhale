use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use codewhale_account_cli::{
    CloudAction, CloudActionOutcome, CloudAnswer, CloudComputerUse, CloudConversation,
    CloudEventSource, CloudKeyConsent, CloudModelChoice, CloudPower, CloudRefusal,
    CloudRefusalReason, CloudRegion, CloudRegionConsent, CloudSession, CloudSessionEnd,
    CloudSessionInfo, CloudSessionUpdate, CloudSkip, CloudStartProgress, CloudStartRequest,
    CloudStartState, CloudStartStep, CloudWait, MAX_CLOUD_MESSAGE_CHARS, cloud_provider_label,
};
use codewhale_engine::tools::user_input::{
    UserInputOption, UserInputQuestion, UserInputRequest, UserInputResponse,
};
use codewhale_localization::MessageId;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

use crate::tui::account_login::AccountOperationOutcome;
use crate::tui::app::{App, OnboardingState, QueuedMessage, StatusToastLevel};
use crate::tui::approval::{ApprovalRequest, ApprovalView, ReviewDecision};
use crate::tui::history::HistoryCell;
use crate::tui::thread_events::{OpenRequest, ThreadView, tool_input};
use crate::tui::thread_start::{
    CloudLaunch, CloudLauncher, StartCommand, StartRun, StartUpdate, ThreadLauncher, unreachable,
};
use crate::tui::user_input::UserInputView;
use crate::tui::views::ModalKind;

const UPDATES_PER_DRAIN: usize = 500;
const CLOUD_COMMANDS: &[&str] = &[
    "copy", "exit", "help", "logout", "resume", "sessions", "theme",
];
const START_ID: &str = "cloud:start";
const APPROVAL_ID: &str = "cloud:approval:";
const INPUT_ID: &str = "cloud:input:";

pub(crate) trait ThreadSource: Send {
    fn next_update(&mut self) -> Option<CloudSessionUpdate>;
    fn retry(&self);
    fn act(&self, id: u64, action: CloudAction);
}

impl ThreadSource for CloudSession {
    fn next_update(&mut self) -> Option<CloudSessionUpdate> {
        self.try_next()
    }

    fn retry(&self) {
        CloudSession::retry(self);
    }

    fn act(&self, id: u64, action: CloudAction) {
        CloudSession::act(self, id, action);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Connection {
    Opening,
    Live,
    Lost,
}

enum Act {
    Steer(String),
    Stop,
    Request(String),
}

struct Start {
    run: StartRun,
    task: String,
    line: Option<usize>,
    stage: MessageId,
    question: Option<CloudStartStep>,
    refused: bool,
    signing_in: bool,
    stopping: bool,
    pending_create: Option<codewhale_account_cli::PendingCloudCreate>,
}

pub(crate) struct CloudThread {
    info: CloudSessionInfo,
    source: Option<Box<dyn ThreadSource>>,
    connection: Connection,
    view: ThreadView,
    launcher: Box<dyn ThreadLauncher>,
    model: CloudModelChoice,
    start: Option<Start>,
    region: Option<CloudRegionConsent>,
    key: Option<CloudKeyConsent>,
    acts: HashMap<u64, Act>,
    last_act: u64,
    shown: Option<String>,
    placed: CloudStartState,
    ended: Option<CloudSessionEnd>,
}

impl CloudThread {
    pub(crate) fn draft_owner(&self) -> &str {
        if self.info.thread_id.is_empty() {
            self.placed.thread_id.as_deref().unwrap_or_default()
        } else {
            &self.info.thread_id
        }
    }

    pub(crate) fn title(&self) -> &str {
        &self.info.title
    }

    pub(crate) fn model(&self) -> Option<&str> {
        self.view
            .model
            .as_deref()
            .or(self.model.model.as_deref())
            .filter(|model| !model.trim().is_empty())
    }

    pub(crate) fn header(&self, app: &App) -> (String, String) {
        let state = if let Some(start) = self.starting() {
            Some(start.stage)
        } else if self.source.is_none() {
            None
        } else if self.connection == Connection::Lost {
            Some(MessageId::CloudStateReconnecting)
        } else if self.info.asleep {
            Some(MessageId::CloudStateAsleep)
        } else if self.view.working() {
            Some(MessageId::WhaleStateWorking)
        } else {
            None
        };
        let mut place = app.tr(MessageId::CloudPlace).into_owned();
        for part in [
            Some(self.info.computer.clone()).filter(|name| !name.is_empty()),
            state.map(|state| app.tr(state).into_owned()),
        ]
        .into_iter()
        .flatten()
        {
            place.push_str(" · ");
            place.push_str(&part);
        }
        (String::new(), place)
    }

    pub(crate) fn exit_line(&self, app: &App) -> Option<String> {
        if self.ended.is_some() {
            return None;
        }
        let known = Some(self.info.thread_id.as_str()).filter(|id| !id.is_empty());
        let id = known.or(self.placed.thread_id.as_deref());
        let message = if self.placed.power == CloudPower::Asleep && self.info.asleep {
            MessageId::CloudReturnAsleep
        } else if self.connection == Connection::Live && self.view.working() && !self.info.asleep {
            MessageId::CloudReturn
        } else {
            MessageId::CloudReturnIdle
        };
        let lines: Vec<String> = id
            .map(|id| app.tr(message).replace("{id}", id))
            .into_iter()
            .chain(power_line(app, &self.placed))
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    fn stops(&self) -> bool {
        self.source.is_some() && !self.info.shared && !self.info.asleep && self.view.working()
    }

    fn starting(&self) -> Option<&Start> {
        self.start.as_ref().filter(|start| !start.refused)
    }

    fn intro(&self, app: &App) -> String {
        let mut text = if self.info.thread_id.is_empty() {
            app.tr(MessageId::CloudStartIntro).into_owned()
        } else if self.info.shared {
            app.tr(MessageId::CloudShared).into_owned()
        } else {
            app.tr(MessageId::CloudRunning)
                .replace("{computer}", &self.info.computer)
                .replace("{id}", &self.info.thread_id)
        };
        if !self.info.title.is_empty() {
            text = format!("{}\n{text}", self.info.title);
        }
        if self.info.asleep && !self.info.shared {
            text = format!("{text}\n{}", app.tr(MessageId::CloudAsleep));
        }
        text
    }

    fn on_computer(&self, app: &App) -> String {
        app.tr(MessageId::CloudCardPlace)
            .replace("{computer}", &self.info.computer)
    }
}

fn power_line(app: &App, state: &CloudStartState) -> Option<String> {
    let computer = state.computer.as_ref()?;
    let message = match state.power {
        CloudPower::Asleep => return None,
        CloudPower::Starting => MessageId::CloudComputerStarting,
        CloudPower::On => MessageId::CloudComputerOn,
    };
    Some(
        app.tr(message)
            .replace("{computer}", &computer.name)
            .replace("{id}", &computer.id),
    )
}

fn settle(app: &App, thread: &mut CloudThread, mut text: String, state: CloudStartState) -> String {
    if state.computer.is_some() || state.thread_id.is_some() {
        thread.placed = state;
    }
    if let Some(line) = power_line(app, &thread.placed) {
        text = format!("{text}\n{line}");
    }
    text
}

pub(crate) fn is_starting(app: &App) -> bool {
    app.cloud_thread
        .as_ref()
        .is_some_and(|thread| thread.starting().is_some())
}

pub(crate) fn start_another(app: &mut App, keeps_draft: bool) -> bool {
    let Some(mut thread) = app.cloud_thread.take() else {
        return false;
    };
    if thread.starting().is_some() {
        let notice = app.tr(MessageId::CloudStillSending).into_owned();
        app.show_command_result(notice, StatusToastLevel::Warning);
    } else {
        let back = thread.exit_line(app);
        thread.source = None;
        thread.start = None;
        thread.region = None;
        thread.key = None;
        thread.ended = None;
        let shown = thread.shown.take();
        thread.acts.clear();
        thread.info = CloudSessionInfo::default();
        thread.placed = CloudStartState::default();
        thread.connection = Connection::Opening;
        thread.view = ThreadView::default();
        if let Some(shown) = shown {
            app.view_stack.remove_tool_decision_by_id(&shown);
            app.view_stack.remove_user_input_by_id(&shown);
        }
        restart(app, &mut thread);
        if let Some(content) = back {
            app.add_message(HistoryCell::System { content });
        }
        if !keeps_draft {
            app.clear_composer_draft();
        }
    }
    app.cloud_thread = Some(thread);
    app.needs_redraw = true;
    true
}

pub(crate) fn open(app: &mut App, launch: Option<CloudLaunch>) {
    let Some(launch) = launch else {
        return;
    };
    crate::tui::ui::ensure_runtime_session_id(app);
    let launcher = Box::new(CloudLauncher {
        profile: app.config_profile.clone(),
        config_path: app.config_path.clone(),
    });
    match launch {
        CloudLaunch::Session(session) => {
            install(app, session.info.clone(), Some(session), launcher);
        }
        CloudLaunch::Task { task, model } => {
            install(app, CloudSessionInfo::default(), None, launcher);
            if let Some(thread) = app.cloud_thread.as_mut() {
                thread.model = model;
            }
            if let Some(task) = task {
                submit(app, &task);
            }
        }
    }
}

pub(crate) fn install(
    app: &mut App,
    info: CloudSessionInfo,
    source: Option<Box<dyn ThreadSource>>,
    launcher: Box<dyn ThreadLauncher>,
) {
    app.launch.dismiss();
    app.onboarding = OnboardingState::None;
    app.onboarding_needs_api_key = false;
    app.onboarding_missing_key_recovery = false;
    app.fleet_coordination_mode = false;
    app.fleet_board.clear();
    let mut thread = CloudThread {
        view: ThreadView::default(),
        info,
        source,
        connection: Connection::Opening,
        launcher,
        model: CloudModelChoice::default(),
        start: None,
        region: None,
        key: None,
        acts: HashMap::new(),
        last_act: 0,
        shown: None,
        placed: CloudStartState::default(),
        ended: None,
    };
    restart(app, &mut thread);
    app.cloud_thread = Some(Box::new(thread));
}

fn restart(app: &mut App, thread: &mut CloudThread) {
    app.clear_history();
    app.tool_details_by_cell.clear();
    let content = thread.intro(app);
    app.add_message(HistoryCell::System { content });
    let folder = thread.view.folder.take();
    thread.view = ThreadView::new(thread.info.computer.clone());
    thread.view.folder = folder;
    thread.view.read_only = thread.info.shared;
    if let Some(start) = &mut thread.start {
        start.line = None;
    }
}

pub(crate) fn drain(app: &mut App) -> bool {
    let Some(mut thread) = app.cloud_thread.take() else {
        return false;
    };
    let mut changed = close_local_controls(app);
    changed |= drain_start(app, &mut thread);
    let mut caught_up = false;
    for _ in 0..UPDATES_PER_DRAIN {
        let Some(update) = thread
            .source
            .as_mut()
            .and_then(|source| source.next_update())
        else {
            caught_up = true;
            break;
        };
        changed = true;
        apply(app, &mut thread, update);
    }
    if caught_up {
        changed |= present(app, &mut thread);
        if thread.view.take_new_request() && thread.shown.is_none() {
            let place = thread.on_computer(app);
            let title = app.tr(MessageId::CloudCardPermission);
            let notice = format!("{title} · {place}");
            app.show_event_notice(notice, StatusToastLevel::Warning);
        }
    }
    app.needs_redraw |= changed;
    app.cloud_thread = Some(thread);
    changed
}

fn apply(app: &mut App, thread: &mut CloudThread, update: CloudSessionUpdate) {
    match update {
        CloudSessionUpdate::Connected => thread.connection = Connection::Live,
        CloudSessionUpdate::Disconnected => {
            if thread.connection != Connection::Lost {
                let notice = app.tr(MessageId::CloudUnreachable).into_owned();
                app.show_event_notice(notice, StatusToastLevel::Warning);
            }
            thread.connection = Connection::Lost;
        }
        CloudSessionUpdate::Reset => restart(app, thread),
        CloudSessionUpdate::Event { source, event } => match source {
            CloudEventSource::Engine => thread.view.apply_engine(app, &event),
            CloudEventSource::Platform => thread.view.apply_platform(app, &event),
        },
        CloudSessionUpdate::Pending {
            approvals,
            inputs,
            folder,
        } => thread.view.apply_pending(app, &approvals, &inputs, folder),
        CloudSessionUpdate::Asleep(asleep) => {
            thread.info.asleep = asleep;
            if asleep {
                thread.key = None;
                thread.view.stopping = false;
                let notice = app.tr(MessageId::CloudAsleep).into_owned();
                app.show_event_notice(notice, StatusToastLevel::Info);
            }
        }
        CloudSessionUpdate::Shared(shared) => {
            thread.info.shared = shared;
            thread.view.read_only = shared;
        }
        CloudSessionUpdate::Acted { id, outcome } => {
            if let Some(act) = thread.acts.remove(&id) {
                acted(app, thread, act, outcome);
            }
        }
        CloudSessionUpdate::Ended(end) => {
            let unsent: Vec<String> = thread
                .starting()
                .map(|start| start.task.clone())
                .into_iter()
                .chain(thread.acts.drain().filter_map(|(_, act)| match act {
                    Act::Steer(text) => Some(text),
                    _ => None,
                }))
                .collect();
            thread.source = None;
            thread.start = None;
            thread.region = None;
            thread.key = None;
            thread.info = CloudSessionInfo::default();
            thread.placed = CloudStartState::default();
            thread.view = ThreadView::default();
            thread.ended = Some(end);
            app.clear_history();
            app.tool_details_by_cell.clear();
            let content = app.tr(ended_text(end)).into_owned();
            app.add_message(HistoryCell::System { content });
            for text in unsent {
                restore(app, text);
            }
        }
    }
}

fn ended_text(end: CloudSessionEnd) -> MessageId {
    match end {
        CloudSessionEnd::SignedOut => MessageId::CloudEndedSignedOut,
        CloudSessionEnd::AccountChanged => MessageId::CloudEndedAccountChanged,
        CloudSessionEnd::AccessLost => MessageId::CloudEndedAccessLost,
    }
}

fn acted(app: &mut App, thread: &mut CloudThread, act: Act, outcome: CloudActionOutcome) {
    use CloudActionOutcome::{Done, NotPending, Refused, Unconfirmed};
    let asleep = outcome.asleep();
    if asleep {
        thread.info.asleep = true;
        thread.key = None;
        thread.view.stopping = false;
    }
    let notice = match (act, outcome) {
        (_, Done) => return,
        (Act::Steer(text), Refused { .. }) if asleep && thread.starting().is_none() => {
            begin(app, thread, text);
            return;
        }
        (Act::Stop, Refused { .. }) if asleep => return,
        (Act::Steer(text), NotPending) if thread.starting().is_none() => {
            begin(app, thread, text);
            return;
        }
        (Act::Steer(text), Unconfirmed) => {
            restore(app, text);
            MessageId::CloudSendUnconfirmed
        }
        (Act::Steer(text), Refused { .. } | NotPending) => {
            restore(app, text);
            MessageId::CloudSendRefused
        }
        (Act::Stop, NotPending) => {
            thread.view.stopping = false;
            return;
        }
        (Act::Stop, Refused { .. } | Unconfirmed) => {
            thread.view.stopping = false;
            MessageId::CloudStopFailed
        }
        (Act::Request(_), NotPending) => MessageId::CloudAnswerLate,
        (Act::Request(id), Refused { .. } | Unconfirmed) => {
            thread.view.unanswered(&id);
            MessageId::CloudAnswerFailed
        }
    };
    let notice = app.tr(notice).into_owned();
    app.show_event_notice(notice, StatusToastLevel::Warning);
}

fn act(thread: &mut CloudThread, action: CloudAction, what: Act) {
    if let Some(source) = &thread.source {
        thread.last_act += 1;
        thread.acts.insert(thread.last_act, what);
        source.act(thread.last_act, action);
    }
}

fn restore(app: &mut App, text: String) {
    app.restore_unsent_message(QueuedMessage::new(text, None));
}

fn say(app: &mut App, thread: &CloudThread, content: String) {
    let cell = HistoryCell::System { content };
    let line = thread.start.as_ref().and_then(|start| start.line);
    match line.and_then(|line| Some((line, app.history.get_mut(line)?))) {
        Some((line, shown)) => {
            *shown = cell;
            app.bump_history_cell(line);
        }
        None => app.add_message(cell),
    }
    app.needs_redraw = true;
}

fn begin(app: &mut App, thread: &mut CloudThread, task: String) {
    if let Some(start) = &mut thread.start
        && start.refused
        && !start.stopping
        && start.task == task
        && start.run.commands.send(StartCommand::Retry).is_ok()
    {
        start.refused = false;
        stage(app, thread, MessageId::CloudStartChecking);
        return;
    }
    let pending_create = thread.start.take().and_then(|start| start.pending_create);
    let conversation = if thread.info.thread_id.is_empty() {
        CloudConversation::New {
            model: thread.model.clone(),
            computer_name: None,
        }
    } else {
        CloudConversation::Existing {
            thread_id: thread.info.thread_id.clone(),
        }
    };
    let request = CloudStartRequest {
        pending_create,
        task: task.clone(),
        conversation,
        agreed_region: thread.region.clone(),
        agreed_key: thread.key.clone(),
    };
    let mut line = None;
    if thread.source.is_none() {
        restart(app, thread);
        if thread.info.thread_id.is_empty() {
            app.clear_history();
        }
        app.add_message(HistoryCell::User {
            content: task.clone(),
        });
        app.add_message(HistoryCell::System {
            content: String::new(),
        });
        line = app.history.len().checked_sub(1);
    }
    thread.start = Some(Start {
        run: thread.launcher.begin(request, thread.source.is_none()),
        task,
        line,
        stage: MessageId::CloudStartChecking,
        question: None,
        refused: false,
        signing_in: false,
        stopping: false,
        pending_create: None,
    });
    stage(app, thread, MessageId::CloudStartChecking);
}

fn stage(app: &mut App, thread: &mut CloudThread, stage: MessageId) {
    let Some(start) = &mut thread.start else {
        return;
    };
    start.stage = stage;
    if start.line.is_some() {
        let content = app.tr(stage).into_owned();
        say(app, thread, content);
    }
}

fn drain_start(app: &mut App, thread: &mut CloudThread) -> bool {
    let mut changed = false;
    while let Some(start) = &thread.start {
        match start.run.updates.try_recv() {
            Ok(update) => apply_start(app, thread, update),
            Err(TryRecvError::Disconnected) if !start.refused => {
                let refusal = unreachable(start.task.clone());
                refused(app, thread, refusal);
            }
            Err(_) => break,
        }
        changed = true;
    }
    changed
}

fn apply_start(app: &mut App, thread: &mut CloudThread, update: StartUpdate) {
    let step = match update {
        StartUpdate::Step(step) => step,
        StartUpdate::At(state) => {
            thread.placed = state;
            return;
        }
        StartUpdate::Opened(info, source) => {
            if thread.source.is_none() {
                thread.info = info;
                thread.source = Some(source);
                thread.connection = Connection::Opening;
                restart(app, thread);
            }
            if thread.starting().is_some() {
                thread.start = None;
            }
            return;
        }
        StartUpdate::NotOpened if thread.starting().is_none() => return,
        StartUpdate::NotOpened => {
            let text = app
                .tr(MessageId::CloudSentNotOpen)
                .replace("{id}", &thread.info.thread_id);
            say(app, thread, text);
            if thread.starting().is_some() {
                thread.start = None;
            }
            return;
        }
    };
    if let Some(start) = &thread.start
        && start.stopping
    {
        match step {
            CloudStartStep::Progress(_) | CloudStartStep::Wait { .. } => return,
            CloudStartStep::AskRegion(_)
            | CloudStartStep::AskLostWork(_)
            | CloudStartStep::AskKey(_) => {
                decline(start);
                return;
            }
            _ => {}
        }
    }
    match step {
        CloudStartStep::Progress(progress) => {
            let text = match progress {
                CloudStartProgress::Checking => MessageId::CloudStartChecking,
                CloudStartProgress::Creating => MessageId::CloudStartCreating,
                CloudStartProgress::Starting => MessageId::CloudStartStarting,
                CloudStartProgress::Connecting => MessageId::CloudStartConnecting,
                CloudStartProgress::ConnectingKey => MessageId::CloudStartKey,
                CloudStartProgress::Sending => MessageId::CloudStartSending,
            };
            stage(app, thread, text);
        }
        CloudStartStep::Wait { reason, .. } => {
            let text = match reason {
                CloudWait::Starting => MessageId::CloudStartStarting,
                CloudWait::OtherComputersRunning { .. } => MessageId::CloudWaitOthers,
                CloudWait::Capacity => MessageId::CloudWaitCapacity,
                CloudWait::SavingEarlierWork => MessageId::CloudWaitSaving,
                CloudWait::Reconnecting => MessageId::CloudStateReconnecting,
            };
            stage(app, thread, text);
        }
        CloudStartStep::AskRegion(_)
        | CloudStartStep::AskLostWork(_)
        | CloudStartStep::AskKey(_) => {
            if let Some(start) = &mut thread.start {
                start.question = Some(step);
            }
        }
        CloudStartStep::Sent(sent) => {
            thread.placed = CloudStartState::default();
            thread.info.asleep = false;
            thread.info.thread_id = sent.thread_id;
            thread.info.computer = sent.computer.name;
            thread.info.computer_id = Some(sent.computer.id);
            thread.region = sent.region_consent.map(|consent| CloudRegionConsent {
                covers: CloudComputerUse::Running,
                ..consent
            });
            thread.key = sent.key_consent;
            if thread.source.is_some() {
                thread.start = None;
            } else {
                stage(app, thread, MessageId::CloudStartConnecting);
            }
        }
        CloudStartStep::Refused(refusal) => refused(app, thread, refusal),
        CloudStartStep::Cancelled(stopped) => {
            if let Some(id) = &stopped.thread_id {
                thread.info.thread_id.clone_from(id);
            }
            let asleep = stopped
                .computer
                .as_ref()
                .filter(|_| stopped.power == CloudPower::Asleep)
                .map(|computer| format!("{} · {}", computer.name, app.tr(MessageId::CloudAsleep)));
            restore(app, stopped.task);
            let state = CloudStartState {
                computer: stopped.computer,
                power: stopped.power,
                thread_id: stopped.thread_id,
            };
            let text = app.tr(MessageId::CloudNotSent).into_owned();
            let mut text = settle(app, thread, text, state);
            if let Some(asleep) = asleep {
                text = format!("{text}\n{asleep}");
            }
            say(app, thread, text);
            thread.start = None;
        }
    }
}

fn refused(app: &mut App, thread: &mut CloudThread, refusal: CloudRefusal) {
    if let Some(id) = &refusal.thread_id {
        thread.info.thread_id = id.clone();
    }
    let Some(start) = &mut thread.start else {
        return;
    };
    start.refused = true;
    start.pending_create = refusal.pending_create;
    start.question = None;
    if refusal.reason == CloudRefusalReason::SignedOut && !start.stopping {
        if thread.launcher.sign_in(app) {
            start.signing_in = true;
            start.refused = false;
            stage(app, thread, MessageId::CloudSignIn);
            return;
        }
        let text = app.tr(MessageId::AccountSignInClosed).into_owned();
        restore(app, refusal.task);
        say(app, thread, text);
        return;
    }
    let mut text = refusal_text(app, &refusal.reason);
    if !refusal.may_have_sent {
        text = format!("{text}\n{}", app.tr(MessageId::CloudTaskKept));
    }
    restore(app, refusal.task);
    let state = CloudStartState {
        computer: refusal.computer,
        power: refusal.power,
        thread_id: refusal.thread_id,
    };
    let text = settle(app, thread, text, state);
    say(app, thread, text);
    if refusal.reason == CloudRefusalReason::AccountChanged && thread.source.is_none() {
        thread.start = None;
        thread.info = CloudSessionInfo::default();
        thread.region = None;
        thread.key = None;
        thread.placed = CloudStartState::default();
    }
}

fn refusal_text(app: &App, reason: &CloudRefusalReason) -> String {
    use CloudRefusalReason as Reason;
    let (message, provider) = match reason {
        Reason::SignedOut => (MessageId::CloudSignIn, None),
        Reason::SignInLimited { enrolled: true } => (MessageId::CloudSignInLimited, None),
        Reason::SignInLimited { enrolled: false } => (MessageId::CloudSignInLimitedSetting, None),
        Reason::AccountChanged => (MessageId::CloudAccountChanged, None),
        Reason::NoPlan => (MessageId::CloudNoPlan, None),
        Reason::PaymentPaused => (MessageId::CloudPaymentPaused, None),
        Reason::NoHours => (MessageId::CloudNoHours, None),
        Reason::NotOpen | Reason::AccountOnHold => (MessageId::CloudNotOffered, None),
        Reason::ComputerLimit { .. } => (MessageId::CloudComputerLimit, None),
        Reason::Unreachable => (MessageId::CloudNoAnswer, None),
        Reason::RegionUnknown
        | Reason::ComputerUnavailable
        | Reason::StartFailed
        | Reason::StartTimedOut => (MessageId::CloudStartFailed, None),
        Reason::TaskEmpty => (MessageId::CloudStartIntro, None),
        Reason::TaskTooLong { limit } => {
            return app
                .tr(MessageId::CloudTaskTooLong)
                .replace("{limit}", &limit.to_string());
        }
        Reason::ComputerOutdated => {
            return format!(
                "{} (session_computer_update_required)",
                app.tr(MessageId::CloudSendRefused)
            );
        }
        Reason::KeyChoice { provider, usable } => {
            let labels: Vec<&str> = usable.iter().map(|id| cloud_provider_label(id)).collect();
            return app
                .tr(MessageId::CloudKeyChoice)
                .replace("{provider}", cloud_provider_label(provider))
                .replace("{providers}", &labels.join(", "))
                .replace("{id}", usable.first().map_or("", String::as_str));
        }
        Reason::KeysUnchecked => (MessageId::CloudKeysUnchecked, None),
        Reason::GoUnavailable => (MessageId::CloudGoUnavailable, None),
        Reason::KeyMissing { provider } => (MessageId::CloudKeyMissing, Some(provider)),
        Reason::KeyNotPortable { provider } => (MessageId::CloudKeyNotPortable, Some(provider)),
        Reason::KeyNotConnected { provider } => (MessageId::CloudKeyNotConnected, Some(provider)),
        Reason::ConversationUnavailable => (MessageId::CloudConversationUnavailable, None),
        Reason::ConversationShared => (MessageId::CloudShared, None),
        Reason::Busy => (MessageId::CloudBusy, None),
        Reason::SendRefused => (MessageId::CloudSendRefused, None),
        Reason::SendUnconfirmed => (MessageId::CloudSendUnconfirmed, None),
    };
    let text = app.tr(message).into_owned();
    match provider {
        Some(id) => text
            .replace("{provider}", cloud_provider_label(id))
            .replace("{id}", id),
        None => text,
    }
}

pub(crate) fn waits_for_sign_in(app: &App) -> bool {
    app.cloud_thread
        .as_ref()
        .and_then(|thread| thread.start.as_ref())
        .is_some_and(|start| start.signing_in)
}

pub(crate) fn sign_in_finished(app: &mut App, outcome: AccountOperationOutcome) {
    let Some(mut thread) = app.cloud_thread.take() else {
        return;
    };
    if let Some(start) = &mut thread.start {
        start.signing_in = false;
        start.refused = true;
        let task = start.task.clone();
        if outcome == AccountOperationOutcome::Complete {
            begin(app, &mut thread, task);
        } else {
            let text = if outcome == AccountOperationOutcome::SignInClosed {
                app.tr(MessageId::AccountSignInClosed).into_owned()
            } else {
                format!(
                    "{}\n{}",
                    app.tr(MessageId::CloudSignIn),
                    app.tr(MessageId::CloudTaskKept)
                )
            };
            restore(app, task);
            say(app, &thread, text);
        }
    }
    app.cloud_thread = Some(thread);
    app.needs_redraw = true;
}

fn choice(app: &App, question: String, detail: Option<String>) -> UserInputRequest {
    let option = |label: MessageId| UserInputOption {
        label: app.tr(label).into_owned(),
        description: String::new(),
    };
    UserInputRequest {
        require_typed_answers: true,
        questions: vec![UserInputQuestion {
            header: app.tr(MessageId::CloudPlace).into_owned(),
            id: START_ID.to_string(),
            question,
            detail,
            intent: None,
            options: vec![
                option(MessageId::CloudContinue),
                option(MessageId::CloudCancel),
            ],
            allow_free_text: false,
            multi_select: false,
        }],
    }
}

fn start_question(app: &App, step: &CloudStartStep) -> Option<String> {
    let region = |region: CloudRegion| {
        app.tr(match region {
            CloudRegion::Us => MessageId::CloudRegionUs,
            CloudRegion::Eu => MessageId::CloudRegionEu,
        })
        .into_owned()
    };
    Some(match step {
        CloudStartStep::AskRegion(asked) => {
            let message = match asked.needed {
                CloudComputerUse::Running => MessageId::CloudAskRunning,
                CloudComputerUse::Start => MessageId::CloudAskStart,
                CloudComputerUse::Create => MessageId::CloudAskCreate,
            };
            let name = asked
                .computer
                .as_ref()
                .map_or("", |computer| &computer.name);
            let question = app
                .tr(message)
                .replace("{computer}", name)
                .replace("{region}", &region(asked.region));
            match &asked.skipped {
                None => question,
                Some(skipped) => {
                    let (message, place) = match skipped.reason {
                        CloudSkip::OtherRegion(place) => {
                            (MessageId::CloudSkippedRegion, region(place))
                        }
                        CloudSkip::Unavailable => {
                            (MessageId::CloudSkippedUnavailable, String::new())
                        }
                    };
                    let skipped = app
                        .tr(message)
                        .replace("{computer}", &skipped.name)
                        .replace("{region}", &place);
                    format!("{skipped} {question}")
                }
            }
        }
        CloudStartStep::AskLostWork(lost) => app
            .tr(MessageId::CloudAskLost)
            .replace("{computer}", &lost.computer.name),
        CloudStartStep::AskKey(asked) => app
            .tr(if asked.saved {
                MessageId::CloudAskSavedKey
            } else {
                MessageId::CloudAskKey
            })
            .replace("{provider}", cloud_provider_label(&asked.provider))
            .replace("{computer}", &asked.computer.name),
        _ => return None,
    })
}

fn still_wanted(thread: &CloudThread, shown: &str) -> bool {
    if shown == START_ID {
        return thread
            .starting()
            .is_some_and(|start| start.question.is_some());
    }
    shown
        .strip_prefix(APPROVAL_ID)
        .or_else(|| shown.strip_prefix(INPUT_ID))
        .is_some_and(|id| {
            !thread.info.shared && !thread.info.asleep && thread.view.wants_answer(id)
        })
}

fn present(app: &mut App, thread: &mut CloudThread) -> bool {
    let mut changed = false;
    if let Some(shown) = thread.shown.clone() {
        if app.view_stack.is_empty() {
            thread.shown = None;
        } else if !still_wanted(thread, &shown) {
            app.view_stack.remove_tool_decision_by_id(&shown);
            app.view_stack.remove_user_input_by_id(&shown);
            thread.shown = None;
            changed = true;
        }
    }
    if thread.shown.is_some() || !app.view_stack.is_empty() {
        return changed;
    }
    let question = thread
        .starting()
        .and_then(|start| start.question.as_ref())
        .and_then(|step| {
            let first =
                matches!(step, CloudStartStep::AskRegion(_)) && thread.info.thread_id.is_empty();
            let detail = first.then(|| app.tr(MessageId::CloudFilesStay).into_owned());
            Some((start_question(app, step)?, detail))
        });
    if let Some((question, detail)) = question {
        let request = choice(app, question, detail);
        let view = UserInputView::new(START_ID, request, app.ui_locale).guarded();
        app.view_stack.push(view);
        thread.shown = Some(START_ID.to_string());
        return true;
    }
    if thread.info.asleep {
        return changed;
    }
    match thread.view.next_request() {
        Some(OpenRequest::Permission { id, request }) => {
            let shown = format!("{APPROVAL_ID}{id}");
            let folder = PathBuf::from(thread.view.folder.as_deref().unwrap_or("/"));
            let text = |key: &str| request[key].as_str().unwrap_or_default();
            let mut card = ApprovalRequest::new_with_intent(
                &shown,
                text("tool_name"),
                text("description"),
                &tool_input(&request),
                &shown,
                request["intent_summary"].as_str(),
                &folder,
            )
            .answered_once_on(thread.on_computer(app));
            if let Some(summary) = request["summary"].as_str().filter(|text| !text.is_empty())
                && card.summary.is_empty()
            {
                card.summary = summary.to_string();
            }
            app.view_stack
                .push(ApprovalView::new_with_default_selection(
                    card,
                    app.ui_locale,
                    Default::default(),
                ));
            thread.shown = Some(shown);
            true
        }
        Some(OpenRequest::Question { id, mut request }) => {
            for question in request["request"]["questions"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .filter_map(Value::as_object_mut)
            {
                question.remove("intent");
            }
            let parsed = serde_json::from_value::<UserInputRequest>(request["request"].take())
                .ok()
                .filter(|request| !request.questions.is_empty());
            let Some(parsed) = parsed else {
                thread.view.replied(&id);
                let notice = app.tr(MessageId::CloudCardAnswerElsewhere).into_owned();
                app.show_event_notice(notice, StatusToastLevel::Warning);
                return true;
            };
            let shown = format!("{INPUT_ID}{id}");
            app.view_stack
                .push(UserInputView::new(&*shown, parsed, app.ui_locale).guarded());
            thread.shown = Some(shown);
            true
        }
        None => changed,
    }
}

pub(crate) fn decide(app: &mut App, tool_id: &str, decision: &ReviewDecision) -> bool {
    let Some(id) = tool_id.strip_prefix(APPROVAL_ID) else {
        return false;
    };
    if let Some(mut thread) = app.cloud_thread.take() {
        thread.shown = None;
        let allow = match decision {
            ReviewDecision::Approved => Some(true),
            ReviewDecision::Denied => Some(false),
            ReviewDecision::Abort | ReviewDecision::ApprovedForSession => None,
        };
        match allow {
            Some(allow) => {
                thread.view.decided(id, allow);
                let action = CloudAction::Approve {
                    approval_id: id.to_string(),
                    allow,
                };
                act(&mut thread, action, Act::Request(id.to_string()));
            }
            None if *decision == ReviewDecision::Abort => {
                stop_turn(app, &mut thread);
            }
            None => {}
        }
        app.cloud_thread = Some(thread);
    }
    app.needs_redraw = true;
    true
}

pub(crate) fn answer(app: &mut App, tool_id: &str, response: Option<&UserInputResponse>) -> bool {
    if tool_id != START_ID && !tool_id.starts_with(INPUT_ID) {
        return false;
    }
    let Some(mut thread) = app.cloud_thread.take() else {
        return true;
    };
    thread.shown = None;
    match (tool_id.strip_prefix(INPUT_ID), response) {
        (Some(id), Some(response)) => {
            thread.view.replied(id);
            let action = CloudAction::Answer {
                input_id: id.to_string(),
                answers: serde_json::to_value(&response.answers).unwrap_or(Value::Null),
            };
            act(&mut thread, action, Act::Request(id.to_string()));
        }
        (Some(_), None) => {
            stop_turn(app, &mut thread);
        }
        (None, response) => {
            let agreed = response.is_some_and(|response| {
                response
                    .answers
                    .first()
                    .is_some_and(|answer| answer.value == app.tr(MessageId::CloudContinue))
            });
            if let Some(start) = &mut thread.start
                && let Some(question) = start.question.take()
            {
                let answer = match question {
                    _ if !agreed => CloudAnswer::Decline,
                    CloudStartStep::AskRegion(asked) => CloudAnswer::AgreeRegion(asked.region),
                    CloudStartStep::AskLostWork(_) => CloudAnswer::ContinueWithoutLostWork,
                    CloudStartStep::AskKey(_) => CloudAnswer::UseKey,
                    _ => CloudAnswer::Decline,
                };
                let _ = start.run.commands.send(StartCommand::Answer(answer));
            }
        }
    }
    app.cloud_thread = Some(thread);
    app.needs_redraw = true;
    true
}

fn stop_turn(app: &mut App, thread: &mut CloudThread) -> bool {
    if thread.info.asleep {
        return false;
    }
    let Some(turn_id) = thread.view.turn().map(str::to_string) else {
        return false;
    };
    if !thread.view.stopping {
        thread.view.stopping = true;
        act(thread, CloudAction::Stop { turn_id }, Act::Stop);
        let notice = app.tr(MessageId::CloudStopping).into_owned();
        app.show_event_notice(notice, StatusToastLevel::Info);
    }
    true
}

pub(crate) fn can_stop(app: &App) -> bool {
    app.cloud_thread
        .as_ref()
        .is_some_and(|thread| thread.starting().is_some() || thread.stops())
}

pub(crate) fn stop(app: &mut App) -> bool {
    if !can_stop(app) {
        return false;
    }
    let Some(mut thread) = app.cloud_thread.take() else {
        return false;
    };
    match thread
        .starting()
        .map(|start| (start.signing_in, (start.run.cancel)()))
    {
        Some((false, true)) => stop_start(app, &mut thread),
        Some((true, true)) => {}
        Some((_, false)) => {
            let notice = app.tr(MessageId::CloudStillSending).into_owned();
            app.show_event_notice(notice, StatusToastLevel::Info);
        }
        None => {
            stop_turn(app, &mut thread);
        }
    }
    app.cloud_thread = Some(thread);
    app.needs_redraw = true;
    true
}

fn stop_start(app: &mut App, thread: &mut CloudThread) {
    if let Some(start) = &mut thread.start {
        start.stopping = true;
        if start.question.take().is_some() {
            decline(start);
        }
    }
    stage(app, thread, MessageId::CloudStopping);
    let notice = app.tr(MessageId::CloudStopping).into_owned();
    app.show_event_notice(notice, StatusToastLevel::Info);
}

fn decline(start: &Start) {
    let _ = start
        .run
        .commands
        .send(StartCommand::Answer(CloudAnswer::Decline));
}

pub(crate) fn takes_ctrl_c(app: &App, key: &KeyEvent) -> bool {
    key.code == KeyCode::Char('c')
        && key.modifiers == KeyModifiers::CONTROL
        && !app.view_stack.is_empty()
        && app
            .cloud_thread
            .as_ref()
            .is_some_and(|thread| thread.shown.is_some())
}

fn close_local_controls(app: &mut App) -> bool {
    if app.view_stack.top_kind() != Some(ModalKind::ModelPicker) {
        return false;
    }
    app.view_stack.pop();
    let notice = app.tr(MessageId::CloudCommandHeld).into_owned();
    app.show_command_result(notice, StatusToastLevel::Warning);
    true
}

fn message_refusal(thread: &CloudThread) -> Option<MessageId> {
    if let Some(end) = thread.ended {
        Some(ended_text(end))
    } else if thread.info.shared {
        Some(MessageId::CloudShared)
    } else if thread.starting().is_some() {
        Some(MessageId::CloudStillSending)
    } else {
        None
    }
}

pub(crate) fn dispatch_refusal(app: &App) -> Option<String> {
    app.cloud_thread.as_deref().map(|thread| {
        app.tr(message_refusal(thread).unwrap_or(MessageId::CloudCommandHeld))
            .into_owned()
    })
}

pub(crate) fn holds_input(app: &mut App, input: &str) -> bool {
    let Some(thread) = app.cloud_thread.take() else {
        return false;
    };
    let input = input.trim();
    if !app.command_line_claimed()
        && let Some(notice) = unsendable(app, input)
    {
        app.show_command_result(notice, StatusToastLevel::Warning);
        app.cloud_thread = Some(thread);
        return true;
    }
    let command = input
        .strip_prefix('/')
        .and_then(|rest| rest.split_whitespace().next())
        .map(str::to_ascii_lowercase);
    let refusal = match command.as_deref() {
        Some("retry") => {
            if let Some(source) = &thread.source {
                source.retry();
            }
            app.clear_composer_draft();
            app.cloud_thread = Some(thread);
            return true;
        }
        Some(command)
            if crate::commands::get_command_info(command)
                .is_some_and(|info| matches!(info.name, "new" | "clear")) =>
        {
            app.cloud_thread = Some(thread);
            return start_another(app, false);
        }
        Some(command)
            if crate::commands::get_command_info(command)
                .is_some_and(|info| CLOUD_COMMANDS.contains(&info.name)) =>
        {
            None
        }
        Some(_) => Some(message_refusal(&thread).unwrap_or(MessageId::CloudCommandHeld)),
        None if input.is_empty() => None,
        None if input.starts_with('!') => Some(MessageId::CloudCommandHeld),
        None => message_refusal(&thread),
    };
    if let Some(refusal) = refusal {
        let notice = app.tr(refusal).into_owned();
        app.show_command_result(notice, StatusToastLevel::Warning);
    }
    app.cloud_thread = Some(thread);
    refusal.is_some()
}

fn unsendable(app: &App, input: &str) -> Option<String> {
    let attached = codewhale_core::media_attachment_references(input)
        .into_iter()
        .next()
        .map(|reference| PathBuf::from(reference.path))
        .or_else(|| {
            codewhale_engine::image_attach::leading_dropped_image(input).map(|(path, _)| path)
        });
    if let Some(path) = attached {
        let name = path
            .file_name()
            .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy());
        return Some(app.tr(MessageId::CloudFlagUnused).replace("{flag}", &name));
    }
    (input.chars().count() > MAX_CLOUD_MESSAGE_CHARS).then(|| {
        app.tr(MessageId::CloudTaskTooLong)
            .replace("{limit}", &MAX_CLOUD_MESSAGE_CHARS.to_string())
    })
}

pub(crate) fn enter(app: &mut App, protect_paste: bool, now: Instant) -> bool {
    if app.cloud_thread.is_some() && app.hold_oversized_command() {
        return true;
    }
    let input = app.input.clone();
    if holds_input(app, &input) {
        return true;
    }
    if app.cloud_thread.is_none() || input.trim_start().starts_with('/') {
        return false;
    }
    if let Some(input) = app.handle_composer_enter(protect_paste, now) {
        submit(app, &input);
    }
    true
}

pub(crate) fn submit(app: &mut App, input: &str) -> bool {
    let input = input.trim();
    if input.starts_with('/') || message_blocked(app) {
        return false;
    }
    let Some(mut thread) = app.cloud_thread.take() else {
        return false;
    };
    let turn = thread.view.turn().map(str::to_string);
    let open = thread.source.is_some() && !thread.view.stopping && !thread.info.asleep;
    match turn.filter(|_| open) {
        _ if input.is_empty() => {}
        Some(turn_id) => {
            thread.start = None;
            let action = CloudAction::Steer {
                turn_id,
                prompt: input.to_string(),
            };
            act(&mut thread, action, Act::Steer(input.to_string()));
        }
        None => begin(app, &mut thread, input.to_string()),
    }
    app.cloud_thread = Some(thread);
    true
}

fn message_blocked(app: &App) -> bool {
    app.cloud_thread
        .as_ref()
        .is_none_or(|thread| message_refusal(thread).is_some())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod start_tests {
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};

    use codewhale_account_cli::{CloudComputer, CloudKeyQuestion, CloudKeyReach, CloudStopped};
    use tempfile::TempDir;

    use super::*;
    use crate::tui::test_support::{test_app_with_options, test_tui_options};

    type Begun = (
        CloudStartRequest,
        Sender<StartUpdate>,
        Receiver<StartCommand>,
    );

    #[derive(Clone, Default)]
    struct Launcher(Arc<Mutex<Vec<Begun>>>);

    impl ThreadLauncher for Launcher {
        fn begin(&self, request: CloudStartRequest, _open: bool) -> StartRun {
            let (updates, received) = channel();
            let (commands, answers) = channel();
            self.0.lock().unwrap().push((request, updates, answers));
            StartRun {
                updates: received,
                commands,
                cancel: Box::new(|| true),
            }
        }

        fn sign_in(&self, _app: &mut App) -> bool {
            false
        }
    }

    impl Launcher {
        fn count(&self) -> usize {
            self.0.lock().unwrap().len()
        }

        fn task(&self) -> String {
            self.0.lock().unwrap().last().unwrap().0.task.clone()
        }

        fn step(&self, app: &mut App, step: CloudStartStep) {
            let updates = self.0.lock().unwrap().last().unwrap().1.clone();
            updates.send(StartUpdate::Step(step)).unwrap();
            drain(app);
        }

        fn declined(&self) -> bool {
            matches!(
                self.0.lock().unwrap().last().unwrap().2.try_recv(),
                Ok(StartCommand::Answer(CloudAnswer::Decline))
            )
        }
    }

    fn cloud() -> (App, Launcher, TempDir) {
        let temp = TempDir::new().unwrap();
        let mut app = test_app_with_options(test_tui_options(temp.path()));
        let launcher = Launcher::default();
        install(
            &mut app,
            CloudSessionInfo::default(),
            None,
            Box::new(launcher.clone()),
        );
        (app, launcher, temp)
    }

    fn computer() -> CloudComputer {
        CloudComputer {
            id: "box-1".into(),
            name: "build-box".into(),
            region: CloudRegion::Us,
        }
    }

    fn key_question() -> CloudStartStep {
        CloudStartStep::AskKey(CloudKeyQuestion {
            provider: "deepseek".into(),
            computer: computer(),
            reach: CloudKeyReach::EverySessionUntilComputerStops,
            saved: false,
        })
    }

    fn last_cell(app: &App) -> String {
        match app.history.last() {
            Some(HistoryCell::System { content }) => content.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn last_notice(app: &App) -> &str {
        &app.status_toasts.back().unwrap().text
    }

    #[test]
    fn the_model_a_cloud_turn_runs_on_has_one_home() {
        use crate::tui::infoline::InfoSegmentId;
        let (mut app, _launcher, _temp) = cloud();
        app.onboarding_needs_api_key = false;
        let named = |app: &App| {
            crate::tui::ui::frame::info_segments(app, 160)
                .iter()
                .filter(|segment| segment.id == InfoSegmentId::Model)
                .count()
        };
        assert_eq!(app.cloud_thread.as_ref().unwrap().model(), None);
        assert_eq!(named(&app), 0);
        let mut thread = app.cloud_thread.take().unwrap();
        thread.view.apply_engine(
            &mut app,
            &serde_json::json!({
                "event": "turn.started",
                "turn_id": "t1",
                "payload": { "turn": { "effective_model": "glm-5.3" } },
            }),
        );
        app.cloud_thread = Some(thread);
        assert_eq!(app.cloud_thread.as_ref().unwrap().model(), Some("glm-5.3"));
        assert_eq!(named(&app), 1);
        app.launch.visible = false;
        app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::Top;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
        let config = codewhale_runtime::config::Config::default();
        terminal
            .draw(|frame| {
                crate::tui::ui::frame::render(frame, &mut app, &config);
            })
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert_eq!(screen.matches("glm-5.3").count(), 1, "{screen}");
        assert_eq!(named(&app), 0);
    }

    #[test]
    fn a_computer_that_sleeps_forgets_the_yes_to_use_the_key() {
        let (mut app, _launcher, _temp) = cloud();
        let mut thread = app.cloud_thread.take().unwrap();
        let consent = CloudKeyConsent {
            provider: "deepseek".into(),
            computer_id: "box-1".into(),
            saved: false,
        };

        thread.key = Some(consent.clone());
        apply(&mut app, &mut thread, CloudSessionUpdate::Asleep(true));
        assert_eq!(thread.key, None);

        thread.key = Some(consent);
        let outcome = CloudActionOutcome::Refused {
            code: "session_computer_unavailable".into(),
        };
        acted(&mut app, &mut thread, Act::Stop, outcome);
        assert_eq!(thread.key, None);
    }

    #[test]
    fn a_long_paste_goes_to_the_cloud_in_full_and_never_becomes_a_local_file() {
        let (mut app, launcher, temp) = cloud();
        let text = "x".repeat(40_000);
        app.insert_paste_text(&text);
        assert!(enter(&mut app, false, Instant::now()));
        assert_eq!(launcher.task(), text);
        assert!(!temp.path().join(".codewhale/pastes").exists());

        let (mut app, launcher, _temp) = cloud();
        let text = "x".repeat(MAX_CLOUD_MESSAGE_CHARS + 1);
        app.insert_paste_text(&text);
        assert!(enter(&mut app, false, Instant::now()));
        assert_eq!(launcher.count(), 0);
        assert_eq!(app.input, text);
        assert!(
            last_notice(&app).contains("128000"),
            "{}",
            last_notice(&app)
        );
    }

    #[test]
    fn an_attached_image_is_refused_instead_of_sending_its_local_path() {
        let (mut app, launcher, _temp) = cloud();
        let draft = "[Attached image: /tmp/shots/broken.png]\nWhat is wrong here?";
        app.input = draft.into();
        assert!(enter(&mut app, false, Instant::now()));
        assert_eq!(launcher.count(), 0);
        assert_eq!(app.input, draft);
        let notice = last_notice(&app);
        assert!(notice.starts_with("broken.png doesn't work"), "{notice}");
        assert!(!notice.contains("/tmp/"), "{notice}");
    }

    #[test]
    fn the_key_question_says_nothing_about_what_the_account_holds() {
        let (app, _launcher, _temp) = cloud();
        assert_eq!(
            start_question(&app, &key_question()).unwrap(),
            format!(
                "Send the {} key from this computer to build-box? Work there can use it until build-box stops.",
                cloud_provider_label("deepseek")
            )
        );
    }

    #[test]
    fn escape_during_a_start_says_so_at_once_and_a_cancel_names_the_sleeping_computer() {
        let (mut app, launcher, _temp) = cloud();
        assert!(submit(&mut app, "Run the tests"));
        assert!(stop(&mut app));
        assert_eq!(last_cell(&app), "Stopping…");
        let thread = app.cloud_thread.as_ref().unwrap();
        assert!(thread.header(&app).1.ends_with("Stopping…"));

        launcher.step(
            &mut app,
            CloudStartStep::Progress(CloudStartProgress::Starting),
        );
        assert_eq!(last_cell(&app), "Stopping…");
        launcher.step(&mut app, key_question());
        assert!(launcher.declined());
        assert!(app.view_stack.is_empty());

        launcher.step(
            &mut app,
            CloudStartStep::Cancelled(CloudStopped {
                task: "Run the tests".into(),
                computer: Some(computer()),
                power: CloudPower::Asleep,
                thread_id: None,
            }),
        );
        assert_eq!(
            last_cell(&app),
            "Cancelled. Nothing was sent.\nbuild-box · Asleep. Send a message to start it."
        );
        assert_eq!(app.input, "Run the tests");
    }

    #[test]
    fn escape_on_a_shown_question_answers_it_so_the_start_can_end() {
        let (mut app, launcher, _temp) = cloud();
        assert!(submit(&mut app, "Run the tests"));
        launcher.step(&mut app, key_question());
        assert!(!app.view_stack.is_empty());
        assert!(stop(&mut app));
        assert!(launcher.declined());
        drain(&mut app);
        assert!(app.view_stack.is_empty());
    }

    #[test]
    fn an_outdated_computer_is_not_answered_with_new() {
        let (app, _launcher, _temp) = cloud();
        let text = refusal_text(&app, &CloudRefusalReason::ComputerOutdated);
        assert!(text.contains("session_computer_update_required"), "{text}");
        assert!(!text.contains("/new"), "{text}");
    }
}
