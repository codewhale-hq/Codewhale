use super::*;
use codewhale_engine::runtime_threads::manager::{
    ApprovalOwnerRequired, ApprovalResponder, ExternalApprovalBinding, ExternalApprovalDecision,
    SharedRuntimeThreadManager, StartTurnRequest, ThreadDetail,
};
use codewhale_engine::runtime_threads::{
    RuntimeEventRecord, RuntimeTurnStatus, TurnItemKind, TurnRecord,
};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{broadcast, watch};

const POLL: Duration = Duration::from_millis(200);
const AUTHORITY_POLL: Duration = Duration::from_secs(2);
const STOP_BUDGET: Duration = Duration::from_secs(20);
const PROMPT_WAIT: Duration = Duration::from_secs(20);
const RECONNECT_DELAY: Duration = Duration::from_secs(5);
const RECONNECT_ATTEMPTS: u32 = 24;
const IDLE_DETACH: Duration = Duration::from_secs(60);
const LEASE: Duration = Duration::from_secs(90);
pub(super) const ASLEEP: &str = "This computer was asleep or offline.";
const TURN_BUSY: &str = "A reply is already running; send this when it finishes.";
const TURNED_OFF: &str = "Remote Control was turned off on the computer.";
const COULD_NOT_APPLY: &str = "This couldn't be done on the computer. Check the session there.";
const HANDED_BACK: &str =
    "Remote Control was turned off on the computer. The reply continues there.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteHost {
    Terminal,
    App {
        account: String,
        may_link: bool,
        resuming: bool,
    },
    Computer(ComputerHost),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerHost {
    pub(super) account: String,
    pub(super) name: String,
    pub(super) run_id: Option<String>,
    pub(super) may_link: bool,
    pub(super) resuming: bool,
}

impl RemoteHost {
    pub(super) fn device_label(&self) -> &str {
        match self {
            Self::Terminal => "Codewhale terminal",
            Self::App { .. } => "Codewhale app",
            Self::Computer(computer) => &computer.name,
        }
    }

    pub(super) fn may_link(&self) -> bool {
        match self {
            Self::Terminal => true,
            Self::App { may_link, .. } => *may_link,
            Self::Computer(computer) => computer.may_link,
        }
    }

    pub(super) fn shares_computer(&self) -> bool {
        matches!(self, Self::Computer(_))
    }

    pub(super) fn refuses_waiting(&self) -> bool {
        match self {
            Self::Terminal => false,
            Self::App { resuming, .. } => !resuming,
            Self::Computer(computer) => !computer.resuming,
        }
    }

    pub(super) fn address_computer_run(&self, body: &mut Value) {
        if let Self::Computer(ComputerHost {
            run_id: Some(run_id),
            ..
        }) = self
            && let Some(fields) = body.as_object_mut()
        {
            fields.remove("sessionRef");
            fields.remove("gitRemote");
            fields.insert("runId".to_string(), json!(run_id));
        }
    }

    pub(super) fn accepts(&self, account_ref: &str) -> bool {
        match self {
            Self::Terminal => true,
            Self::App { account, .. } => account == account_ref,
            Self::Computer(computer) => computer.account == account_ref,
        }
    }
}

pub(super) fn lapsed(since: SystemTime) -> bool {
    since.elapsed().is_ok_and(|gap| gap > LEASE)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadRemoteState {
    #[default]
    Off,
    Connecting,
    On,
    Stopping,
    Unavailable,
    SignedOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadRemoteReason {
    ApprovalNeeded,
    Reconnecting,
    FolderInUse,
    BuildNotReady,
    AccountChanged,
    ApprovalExpired,
    ConnectionFailed,
    Unlinked,
    InUse,
    OrganizationSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThreadRemoteApproval {
    pub url: String,
    pub code: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct ThreadRemoteStatus {
    pub state: ThreadRemoteState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<ThreadRemoteReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<ThreadRemoteApproval>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

impl ThreadRemoteStatus {
    pub(crate) fn of(state: ThreadRemoteState) -> Self {
        Self {
            state,
            ..Self::default()
        }
    }

    pub(crate) fn because(state: ThreadRemoteState, reason: ThreadRemoteReason) -> Self {
        Self {
            reason: Some(reason),
            ..Self::of(state)
        }
    }

    pub(super) fn failed(error: &str) -> Self {
        let error = codewhale_config::persistence::redact_secrets(error);
        let reason = if error.contains("cli_session_runner_busy") {
            ThreadRemoteReason::FolderInUse
        } else if error == runner_account::REVOKED {
            ThreadRemoteReason::Unlinked
        } else if error.contains("Codewhale build")
            || error.contains("runner_runtime_identity_unavailable")
            || error.contains("runner_runtime_identity")
            || error.contains("enrollable identity")
        {
            ThreadRemoteReason::BuildNotReady
        } else if error.contains("authorization expired")
            || error.contains("authorization was rejected")
        {
            ThreadRemoteReason::ApprovalExpired
        } else if error == runner_account::STALE {
            ThreadRemoteReason::AccountChanged
        } else {
            ThreadRemoteReason::ConnectionFailed
        };
        Self {
            message: Some(error),
            ..Self::because(ThreadRemoteState::Unavailable, reason)
        }
    }

    pub(crate) fn live(&self) -> bool {
        matches!(
            self.state,
            ThreadRemoteState::Connecting | ThreadRemoteState::On | ThreadRemoteState::Stopping
        )
    }
}

pub type AccountProbe = Arc<dyn Fn() -> Option<String> + Send + Sync>;

#[derive(Clone)]
pub struct ThreadRemoteHost {
    pub manager: SharedRuntimeThreadManager,
    pub thread_id: String,
    pub workspace: PathBuf,
    pub profile: Option<String>,
    pub account: AccountProbe,
    pub journal_dir: PathBuf,
    pub runtime_commit: String,
    pub computer: Option<ComputerRun>,
}

#[derive(Debug, Clone)]
pub struct ComputerRun {
    pub(super) run_id: String,
    pub(super) name: String,
}

pub(super) struct Session {
    target: String,
    pub(super) attached: AtomicBool,
    pub(super) interrupt: AtomicBool,
    status: parking_lot::Mutex<ThreadRemoteStatus>,
    accepting: AtomicBool,
    refresh_approvals: AtomicBool,
    applying: tokio::sync::Mutex<()>,
    stop: watch::Sender<bool>,
}

impl Session {
    fn set(&self, status: ThreadRemoteStatus) {
        *self.status.lock() = status;
    }

    pub(super) fn status(&self) -> ThreadRemoteStatus {
        self.status.lock().clone()
    }
}

struct EndOnDrop(Arc<Session>);

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        self.0.accepting.store(false, Ordering::SeqCst);
        let mut status = self.0.status.lock();
        if status.live() {
            *status = ThreadRemoteStatus::because(
                ThreadRemoteState::Unavailable,
                ThreadRemoteReason::ConnectionFailed,
            );
        }
    }
}

#[derive(Default)]
pub struct ThreadRemoteControls {
    sessions: parking_lot::Mutex<HashMap<String, Arc<Session>>>,
}

fn approval_block(dir: &Path, id: &str) -> PathBuf {
    dir.join("disabled-approvals")
        .join(bytes_to_hex(&Sha256::digest(id.as_bytes())))
}

pub(crate) async fn remote_approvals(dir: &Path, id: &str) -> bool {
    matches!(tokio::fs::symlink_metadata(approval_block(dir, id)).await, Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

impl ThreadRemoteControls {
    pub(crate) async fn set_remote_approvals(
        &self,
        dir: &Path,
        id: &str,
        enabled: bool,
    ) -> std::io::Result<()> {
        let session = self.session(id);
        let _guard = match &session {
            Some(session) => Some(session.applying.lock().await),
            None => None,
        };
        let path = approval_block(dir, id);
        let changed = enabled != remote_approvals(dir, id).await;
        if enabled {
            match tokio::fs::remove_dir(path).await {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        } else {
            tokio::fs::create_dir_all(path).await
        }?;
        if changed && let Some(active) = &session {
            active.refresh_approvals.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    pub fn status(&self, thread_id: &str) -> ThreadRemoteStatus {
        self.sessions
            .lock()
            .get(thread_id)
            .map(|session| session.status())
            .unwrap_or_default()
    }

    pub async fn enable(&self, host: ThreadRemoteHost) -> ThreadRemoteStatus {
        let Some(account) = probe(&host.account).await else {
            return ThreadRemoteStatus::of(ThreadRemoteState::SignedOut);
        };
        let target = if host.computer.is_some() {
            computer::TARGET_REF.to_string()
        } else {
            target_ref(&host.workspace)
        };
        let (stop, stopped) = watch::channel(false);
        let session = {
            let mut sessions = self.sessions.lock();
            if let Some(current) = sessions.get(&host.thread_id)
                && current.status().live()
            {
                return current.status();
            }
            if host.computer.is_none()
                && sessions
                    .values()
                    .any(|other| other.target == target && other.status().live())
            {
                return ThreadRemoteStatus::because(
                    ThreadRemoteState::Unavailable,
                    ThreadRemoteReason::FolderInUse,
                );
            }
            let session = Arc::new(Session {
                target: target.clone(),
                status: parking_lot::Mutex::new(ThreadRemoteStatus::of(
                    ThreadRemoteState::Connecting,
                )),
                attached: AtomicBool::new(false),
                interrupt: AtomicBool::new(false),
                accepting: AtomicBool::new(true),
                refresh_approvals: AtomicBool::new(false),
                applying: tokio::sync::Mutex::new(()),
                stop,
            });
            sessions.insert(host.thread_id.clone(), Arc::clone(&session));
            session
        };
        let status = session.status();
        let ended = EndOnDrop(Arc::clone(&session));
        tokio::spawn(async move {
            let _ended = ended;
            Relay::new(host, session, account).run(stopped).await;
        });
        status
    }

    pub(super) fn session(&self, thread_id: &str) -> Option<Arc<Session>> {
        self.sessions.lock().get(thread_id).cloned()
    }

    pub(super) fn computer_threads(&self) -> Vec<String> {
        self.sessions
            .lock()
            .iter()
            .filter(|(_, session)| {
                session.target == computer::TARGET_REF && session.status().live()
            })
            .map(|(thread, _)| thread.clone())
            .collect()
    }

    pub async fn disable(&self, thread_id: &str) -> ThreadRemoteStatus {
        let session = self.sessions.lock().get(thread_id).cloned();
        let Some(session) = session else {
            return ThreadRemoteStatus::default();
        };
        session.accepting.store(false, Ordering::SeqCst);
        drop(session.applying.lock().await);
        {
            let mut status = session.status.lock();
            if status.live() {
                *status = ThreadRemoteStatus::of(ThreadRemoteState::Stopping);
            } else {
                *status = ThreadRemoteStatus::default();
            }
        }
        let _ = session.stop.send(true);
        session.status()
    }
}

pub(super) async fn probe(account: &AccountProbe) -> Option<String> {
    let account = Arc::clone(account);
    tokio::task::spawn_blocking(move || account())
        .await
        .ok()
        .flatten()
}

pub(super) fn projected_turn_id(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"local-runtime:turn\0");
    hasher.update(raw.as_bytes());
    format!("local_turn_{}", &bytes_to_hex(&hasher.finalize())[..24])
}

fn transcript(detail: &ThreadDetail) -> Vec<Message> {
    detail
        .items
        .iter()
        .filter_map(|item| {
            let role = match item.kind {
                TurnItemKind::UserMessage => codewhale_models::Role::User,
                TurnItemKind::AgentMessage => codewhale_models::Role::Assistant,
                _ => return None,
            };
            let text = item.detail.as_deref().unwrap_or(&item.summary);
            Some(Message {
                role,
                content: vec![ContentBlock::Text {
                    text: text.to_string(),
                    cache_control: None,
                }],
            })
        })
        .collect()
}

struct QueuedCommand {
    run_id: String,
    seq: u64,
    command: RemoteCommand,
    received: Instant,
}

struct Relay {
    host: ThreadRemoteHost,
    session: Arc<Session>,
    account: String,
    controller: RemoteControlController,
    queue: VecDeque<QueuedCommand>,
    approval_turns: HashMap<String, String>,
    current_turn: Option<String>,
    carried: Option<String>,
    unsent_end: Option<(String, &'static str, Value)>,
    remote_dispatch: bool,
    last_seq: u64,
    snapshot_seq: u64,
    attached_once: bool,
    reconnect_at: Option<Instant>,
    reconnects: u32,
    contact: SystemTime,
    stale: bool,
    busy_at: Instant,
    idle: bool,
}

impl Relay {
    fn new(host: ThreadRemoteHost, session: Arc<Session>, account: String) -> Self {
        Self {
            host,
            session,
            account,
            controller: RemoteControlController::default(),
            queue: VecDeque::new(),
            approval_turns: HashMap::new(),
            current_turn: None,
            carried: None,
            unsent_end: None,
            remote_dispatch: false,
            last_seq: 0,
            snapshot_seq: 0,
            attached_once: false,
            reconnect_at: None,
            reconnects: 0,
            contact: SystemTime::now(),
            stale: false,
            busy_at: Instant::now(),
            idle: false,
        }
    }

    async fn run(mut self, mut stopped: watch::Receiver<bool>) {
        let mut events = self.host.manager.subscribe_events();
        let end = match self.connect().await {
            Ok(()) => self.serve(&mut events, &mut stopped).await,
            Err(error) => ThreadRemoteStatus::failed(&error),
        };
        self.finish(end).await;
    }

    async fn finish(&mut self, end: ThreadRemoteStatus) {
        self.session.accepting.store(false, Ordering::SeqCst);
        {
            let mut status = self.session.status.lock();
            if status.live() {
                *status = ThreadRemoteStatus::of(ThreadRemoteState::Stopping);
            }
        }
        if self.session.interrupt.load(Ordering::SeqCst)
            && let Err(error) = self
                .host
                .manager
                .stop_remote_work(&self.host.thread_id)
                .await
        {
            tracing::warn!(
                "could not stop remote work: {}",
                codewhale_config::persistence::redact_secrets(&error.to_string())
            );
        }
        self.shutdown().await;
        self.session.set(end);
    }

    async fn connect(&mut self) -> Result<(), String> {
        let workspace = self.host.workspace.clone();
        let git_remote = tokio::task::spawn_blocking(move || {
            codewhale_engine::git_status::observed_git_repo(&workspace)
        })
        .await
        .ok()
        .flatten();
        let folder = self
            .host
            .workspace
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Codewhale session")
            .to_string();
        let account = self.account.clone();
        let (workspace_label, host) = match &self.host.computer {
            Some(computer) => (
                computer.name.clone(),
                RemoteHost::Computer(ComputerHost {
                    account,
                    name: computer.name.clone(),
                    run_id: Some(computer.run_id.clone()),
                    may_link: false,
                    resuming: !self.stale,
                }),
            ),
            None => (
                folder,
                RemoteHost::App {
                    account,
                    may_link: !self.attached_once,
                    resuming: self.attached_once && !self.stale,
                },
            ),
        };
        let start = RemoteStart {
            workspace_label,
            target_ref: self.session.target.clone(),
            session_id: self.host.thread_id.clone(),
            runtime_version: env!("CARGO_PKG_VERSION").to_string(),
            runtime_commit: self.host.runtime_commit.clone(),
            journal_dir: Some(self.host.journal_dir.clone()),
            git_remote,
            host,
        };
        self.controller
            .start_for_profile_async(start, self.host.profile.as_deref())
            .await
    }

    async fn serve(
        &mut self,
        events: &mut broadcast::Receiver<RuntimeEventRecord>,
        stopped: &mut watch::Receiver<bool>,
    ) -> ThreadRemoteStatus {
        let mut poll = tokio::time::interval(POLL);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut authority = tokio::time::interval(AUTHORITY_POLL);
        authority.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            if *stopped.borrow() {
                return ThreadRemoteStatus::default();
            }
            tokio::select! {
                _ = stopped.changed() => return ThreadRemoteStatus::default(),
                _ = poll.tick() => {
                    if let Some(end) = self.pump().await {
                        return end;
                    }
                }
                _ = authority.tick() => {
                    if let Some(end) = self.lost_authority().await {
                        return end;
                    }
                }
                event = events.recv() => match event {
                    Ok(record) => {
                        if record.thread_id == self.host.thread_id {
                            self.observe(record).await;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        match self
                            .host
                            .manager
                            .events_since_async(&self.host.thread_id, Some(self.last_seq))
                            .await
                        {
                            Ok(missed) => {
                                for record in missed {
                                    self.observe(record).await;
                                }
                            }
                            Err(error) => return ThreadRemoteStatus::failed(&error.to_string()),
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        return ThreadRemoteStatus::default();
                    }
                },
            }
        }
    }

    async fn lost_authority(&self) -> Option<ThreadRemoteStatus> {
        match probe(&self.host.account).await {
            None => return Some(ThreadRemoteStatus::of(ThreadRemoteState::SignedOut)),
            Some(account) if account != self.account => {
                return Some(ThreadRemoteStatus::because(
                    ThreadRemoteState::Unavailable,
                    ThreadRemoteReason::AccountChanged,
                ));
            }
            Some(_) => {}
        }
        if !self.still_shared(false).await {
            return Some(ThreadRemoteStatus::default());
        }
        match self.host.manager.get_thread(&self.host.thread_id).await {
            Ok(thread) if !thread.archived && thread.workspace == self.host.workspace => None,
            _ => Some(ThreadRemoteStatus::default()),
        }
    }

    async fn still_shared(&self, unmoved: bool) -> bool {
        self.host.computer.is_none()
            || computer::shares(
                &self.host.journal_dir,
                &self.host.thread_id,
                &self.host.workspace,
                unmoved,
            )
            .await
    }

    fn outward(&self, error: String) -> String {
        if self.host.computer.is_none() {
            return error;
        }
        tracing::warn!(
            "a remote request failed: {}",
            codewhale_config::persistence::redact_secrets(&error)
        );
        COULD_NOT_APPLY.to_string()
    }

    async fn pump(&mut self) -> Option<ThreadRemoteStatus> {
        if self.session.refresh_approvals.swap(false, Ordering::SeqCst)
            && !self.approval_turns.is_empty()
        {
            let Ok(detail) = self
                .host
                .manager
                .get_thread_detail(&self.host.thread_id)
                .await
            else {
                self.session.refresh_approvals.store(true, Ordering::SeqCst);
                return None;
            };
            for approval in detail.pending_approvals {
                if self.approval_turns.get(&approval.id) == Some(&approval.turn_id) {
                    self.share_approval(
                        &approval.id,
                        &approval.turn_id,
                        &approval.tool_name,
                        approval.shared_description(),
                    )
                    .await;
                }
            }
        }
        self.stale |= lapsed(self.contact);
        if self.controller.status() == Status::Connected {
            self.contact = SystemTime::now();
        }
        while let Some(event) = self
            .controller
            .try_next_event_for_profile_async(self.host.profile.as_deref())
            .await
        {
            if let Some(end) = self.receive(event).await {
                return Some(end);
            }
        }
        if self.reconnect_at.is_none() && self.controller.status() == Status::Failed {
            let error = self.controller.status_detail.clone();
            if let Some(end) = self.retry(&error) {
                return Some(end);
            }
        }
        if self.reconnect_at.is_some_and(|at| Instant::now() >= at) {
            self.reconnect_at = None;
            if self.controller.active_run.is_some() {
                let unsent = self.controller.deferred_classic_terminal.take();
                self.carried = self
                    .current_turn
                    .clone()
                    .or(unsent.map(|ending| ending.turn_id));
            }
            self.controller = RemoteControlController::default();
            self.controller.carried_turn.clone_from(&self.carried);
            if let Err(error) = self.connect().await
                && let Some(end) = self.retry(&error)
            {
                return Some(end);
            }
        }
        if self.current_turn.is_some() || !self.queue.is_empty() || !self.attached_once {
            self.busy_at = Instant::now();
        }
        if self.host.computer.is_some()
            && self.busy_at.elapsed() > IDLE_DETACH
            && !self.controller.has_unacknowledged_integrity_events()
        {
            self.idle = true;
            return Some(ThreadRemoteStatus::default());
        }
        self.apply_commands().await
    }

    fn retry(&mut self, error: &str) -> Option<ThreadRemoteStatus> {
        let failed = ThreadRemoteStatus::failed(error);
        let retryable = matches!(
            failed.reason,
            Some(ThreadRemoteReason::ConnectionFailed | ThreadRemoteReason::FolderInUse)
        );
        if failed.reason == Some(ThreadRemoteReason::Unlinked) {
            self.session.interrupt.store(true, Ordering::SeqCst);
        }
        if !self.attached_once || !retryable || self.reconnects >= RECONNECT_ATTEMPTS {
            return Some(failed);
        }
        self.reconnects += 1;
        self.queue.clear();
        self.approval_turns.clear();
        self.reconnect_at = Some(Instant::now() + RECONNECT_DELAY);
        self.show(ThreadRemoteStatus::because(
            ThreadRemoteState::Connecting,
            ThreadRemoteReason::Reconnecting,
        ));
        None
    }

    fn show(&self, next: ThreadRemoteStatus) {
        let mut status = self.session.status.lock();
        if self.session.accepting.load(Ordering::SeqCst) {
            *status = next;
        }
    }

    async fn receive(&mut self, event: RemoteEvent) -> Option<ThreadRemoteStatus> {
        match event {
            RemoteEvent::Authorize { url, code } => {
                self.show(ThreadRemoteStatus {
                    approval: Some(ThreadRemoteApproval { url, code }),
                    ..ThreadRemoteStatus::because(
                        ThreadRemoteState::Connecting,
                        ThreadRemoteReason::ApprovalNeeded,
                    )
                });
            }
            RemoteEvent::Connected {
                account_ref,
                attachment,
                links,
                ..
            } => {
                if account_ref != self.account {
                    return Some(ThreadRemoteStatus::because(
                        ThreadRemoteState::Unavailable,
                        ThreadRemoteReason::AccountChanged,
                    ));
                }
                if let Err(error) = self.attach(&attachment.run_id).await {
                    return Some(ThreadRemoteStatus::failed(&error));
                }
                self.attached_once = true;
                self.stale = false;
                self.busy_at = Instant::now();
                self.session.attached.store(true, Ordering::SeqCst);
                self.reconnects = 0;
                self.show(ThreadRemoteStatus {
                    link: links.run_url,
                    ..ThreadRemoteStatus::of(ThreadRemoteState::On)
                });
            }
            RemoteEvent::Attachment { account_ref, .. } => {
                if account_ref != self.account {
                    return Some(ThreadRemoteStatus::because(
                        ThreadRemoteState::Unavailable,
                        ThreadRemoteReason::AccountChanged,
                    ));
                }
            }
            RemoteEvent::Command {
                run_id,
                seq,
                command,
            } => self.queue.push_back(QueuedCommand {
                run_id,
                seq,
                command,
                received: Instant::now(),
            }),
            RemoteEvent::FailedPreLease(error) | RemoteEvent::Failed(error) => {
                if let Some(end) = self.lost_authority().await {
                    return Some(end);
                }
                return self.retry(&error);
            }
            RemoteEvent::Stopped => {
                if self.host.computer.is_some() {
                    self.session.interrupt.store(true, Ordering::SeqCst);
                }
                return Some(ThreadRemoteStatus::default());
            }
            RemoteEvent::Notice(_)
            | RemoteEvent::RuntimeCursor { .. }
            | RemoteEvent::RuntimeChatProjection(_)
            | RemoteEvent::RuntimeChatHostReleased
            | RemoteEvent::OwnershipRestored { .. } => {}
        }
        None
    }

    async fn attach(&mut self, run_id: &str) -> Result<(), String> {
        let detail = self.upload_transcript(run_id).await?;
        self.finish_attach(run_id, detail).await
    }

    async fn finish_attach(
        &mut self,
        run_id: &str,
        mut detail: ThreadDetail,
    ) -> Result<(), String> {
        self.last_seq = self.last_seq.max(detail.latest_seq);
        let active = self.host.manager.active_turn_id(&self.host.thread_id).await;
        let ended_since_snapshot = self.carried.as_deref().is_some_and(|carried| {
            active.as_deref() != Some(carried) && ended_turn(&detail.turns, carried).is_none()
        });
        if ended_since_snapshot {
            detail = self.upload_transcript(run_id).await?;
        }
        let ended = self
            .unsent_end
            .take()
            .or_else(|| ended_turn(&detail.turns, self.carried.as_deref()?));
        if let Some((turn_id, status, usage)) = ended
            && self
                .controller
                .attach_current_local_turn_async(Some(&turn_id))
                .await
        {
            self.controller
                .run_on_owner(move |controller| {
                    if let Some(active) = controller.active_run.clone() {
                        controller.complete_active_run(&active, status, usage);
                    }
                })
                .await;
        }
        let carried = self.carried.take();
        self.current_turn.clone_from(&active);
        if let Some(turn_id) = active
            && self
                .controller
                .attach_current_local_turn_async(Some(&turn_id))
                .await
        {
            if self.host.computer.is_some() && carried.as_deref() != Some(turn_id.as_str()) {
                let started = turn_id.clone();
                self.controller
                    .run_on_owner(move |controller| controller.project_turn_started(&started, ""))
                    .await;
            }
            for approval in detail
                .pending_approvals
                .iter()
                .filter(|approval| approval.turn_id == turn_id)
            {
                self.share_approval(
                    &approval.id,
                    &turn_id,
                    &approval.tool_name,
                    approval.shared_description(),
                )
                .await;
            }
        }
        Ok(())
    }

    async fn upload_transcript(&mut self, run_id: &str) -> Result<ThreadDetail, String> {
        let detail = self
            .host
            .manager
            .get_thread_detail(&self.host.thread_id)
            .await
            .map_err(|error| error.to_string())?;
        let run_id = run_id.to_string();
        let messages = transcript(&detail);
        self.controller
            .run_on_owner(move |controller| controller.upload_resync_snapshot(&run_id, &messages))
            .await;
        self.snapshot_seq = detail.latest_seq;
        Ok(detail)
    }

    async fn share_approval(
        &mut self,
        approval_id: &str,
        turn_id: &str,
        tool: &str,
        (description, whole): (String, bool),
    ) {
        if !self.controller.can_share_approval_with_web() {
            return;
        }
        self.approval_turns
            .insert(approval_id.to_string(), turn_id.to_string());
        let (approval_id, tool) = (approval_id.to_string(), tool.to_string());
        let enabled = whole && remote_approvals(&self.host.journal_dir, &self.host.thread_id).await;
        self.controller
            .run_on_owner(move |controller| {
                controller.withdraw_pending_approval(&approval_id);
                let gate = projected_approval_id(&uuid::Uuid::new_v4().to_string());
                controller.share_pending_approval(&approval_id, &tool, &description, enabled, gate);
            })
            .await;
    }

    async fn observe(&mut self, record: RuntimeEventRecord) {
        if record.seq <= self.last_seq {
            return;
        }
        self.last_seq = record.seq;
        let turn_id = record.turn_id.clone().unwrap_or_default();
        let current = !turn_id.is_empty() && self.current_turn.as_deref() == Some(turn_id.as_str());
        match record.event.as_str() {
            "turn.started" if !turn_id.is_empty() => {
                self.current_turn = Some(turn_id.clone());
                if !self.controller.has_active_run() {
                    self.remote_dispatch = false;
                    self.controller
                        .attach_current_local_turn_async(Some(&turn_id))
                        .await;
                }
                let model = record.payload["turn"]["effective_model"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.controller
                    .run_on_owner(move |controller| {
                        controller.project_turn_started(&turn_id, &model)
                    })
                    .await;
            }
            "item.started" if current => {
                let item = &record.payload["item"];
                if item["kind"] == "user_message" {
                    if !self.remote_dispatch
                        && let Some(active) = self.controller.active_run.clone()
                    {
                        let _ = self.upload_transcript(&active.run_id).await;
                    }
                } else if let Some(tool) = record.payload["tool"]["name"].as_str() {
                    let payload = json!({
                        "tool": { "id": item["id"], "name": tool, "input": {} }
                    });
                    self.project("item.started", payload).await;
                }
            }
            "item.delta" if current && record.seq > self.snapshot_seq => {
                if record.payload["kind"] == "agent_message"
                    && let Some(delta) = record.payload["delta"].as_str().map(str::to_string)
                {
                    self.controller
                        .run_on_owner(move |controller| {
                            if let Some(active) = controller.active_run.clone() {
                                controller.upload_delta(&active.run_id, &active.turn_id, &delta);
                            }
                        })
                        .await;
                }
            }
            "item.completed" | "item.failed" | "item.interrupted" | "item.canceled" if current => {
                let item = &record.payload["item"];
                if matches!(
                    item["kind"].as_str(),
                    Some("tool_call" | "file_change" | "command_execution")
                ) {
                    let (event, status) = if record.event == "item.completed" {
                        ("item.completed", "completed")
                    } else {
                        ("item.failed", "failed")
                    };
                    let payload = json!({
                        "item": {
                            "id": item["id"],
                            "kind": "tool_call",
                            "status": status,
                            "summary": "",
                            "detail": "",
                        }
                    });
                    self.project(event, payload).await;
                }
            }
            "approval.required" if current => {
                if let Some(id) = record.payload["approval_id"].as_str() {
                    let description = record.payload["description"].as_str().unwrap_or_default();
                    let mut said = (description.to_string(), true);
                    if record.payload["account_connector"].is_object() {
                        said =
                            AccountCard::shared_description(&record.payload["input"], description);
                    }
                    self.share_approval(
                        id,
                        &turn_id,
                        record.payload["tool_name"].as_str().unwrap_or_default(),
                        said,
                    )
                    .await;
                }
            }
            "approval.decided" | "approval.timeout" => {
                if let Some(id) = record.payload["approval_id"].as_str().map(str::to_string) {
                    self.approval_turns.remove(&id);
                    let decision = record.payload["decision"].as_str().map(str::to_string);
                    let unanswered = record.payload["timeout"] == true
                        || record.payload["cancelled"] == true
                        || decision.is_none();
                    self.controller
                        .run_on_owner(move |controller| {
                            if unanswered {
                                controller.withdraw_pending_approval(&id);
                            } else {
                                controller.resolve_pending_approval(
                                    &id,
                                    decision.as_deref() == Some("allow"),
                                );
                            }
                        })
                        .await;
                }
            }
            "turn.completed" if current => {
                self.current_turn = None;
                self.remote_dispatch = false;
                self.approval_turns.clear();
                let turn = &record.payload["turn"];
                let status = match turn["status"].as_str() {
                    Some("completed") => "completed",
                    Some("interrupted" | "canceled") => "interrupted",
                    _ => "failed",
                };
                let usage = turn["usage"].clone();
                if self.controller.active_run.is_none()
                    && self.carried.as_deref() == Some(turn_id.as_str())
                {
                    self.unsent_end = Some((turn_id, status, usage));
                    return;
                }
                self.controller
                    .run_on_owner(move |controller| {
                        controller.withdraw_all_approvals();
                        if let Some(active) = controller.active_run.clone() {
                            controller.complete_active_run(&active, status, usage);
                        }
                    })
                    .await;
                if let Some(run_id) = self.controller.take_pending_resync() {
                    let _ = self.upload_transcript(&run_id).await;
                }
            }
            _ => {}
        }
    }

    async fn project(&mut self, event: &'static str, payload: Value) {
        self.controller
            .run_on_owner(move |controller| {
                if let Some(active) = controller.active_run.clone() {
                    controller.upload_envelope(
                        &active.run_id,
                        event,
                        Some(&active.turn_id),
                        payload,
                    );
                }
            })
            .await;
    }

    async fn apply_commands(&mut self) -> Option<ThreadRemoteStatus> {
        while let Some(next) = self.queue.front() {
            if matches!(next.command, RemoteCommand::Prompt { .. })
                && (self.controller.has_unacknowledged_integrity_events()
                    || (self.current_turn.is_none() && self.controller.has_active_run()))
                && next.received.elapsed() < PROMPT_WAIT
            {
                return None;
            }
            let queued = self.queue.pop_front()?;
            let session = Arc::clone(&self.session);
            let _applying = session.applying.lock().await;
            if !session.accepting.load(Ordering::SeqCst) {
                self.refuse(&queued, TURNED_OFF);
                continue;
            }
            if let Some(end) = self.lost_authority().await {
                self.refuse(&queued, TURNED_OFF);
                return Some(end);
            }
            match self
                .controller
                .claim_command(&queued.run_id, queued.seq, &queued.command)
            {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    self.refuse(&queued, &error);
                    continue;
                }
            }
            match self.apply(&queued).await {
                Ok(()) => self.controller.acknowledge(
                    &queued.run_id,
                    queued.seq,
                    &queued.command,
                    "applied",
                    None,
                ),
                Err(error) => self.refuse(&queued, &error),
            }
        }
        None
    }

    fn turn_away(&self, queued: &QueuedCommand) {
        if !self.idle {
            self.refuse(queued, TURNED_OFF);
        }
    }

    fn refuse(&self, queued: &QueuedCommand, error: &str) {
        self.controller.acknowledge(
            &queued.run_id,
            queued.seq,
            &queued.command,
            "failed",
            Some(codewhale_config::persistence::redact_secrets(error)),
        );
    }

    async fn apply(&mut self, queued: &QueuedCommand) -> Result<(), String> {
        match &queued.command {
            RemoteCommand::Prompt { turn_id, prompt } => {
                self.start_turn(queued, turn_id, prompt).await
            }
            RemoteCommand::Approval { gate, approved } => self.decide(gate, *approved).await,
            RemoteCommand::Control {
                turn_id,
                runtime_chat: None,
                ..
            } => self.interrupt(&queued.run_id, turn_id.as_deref()).await,
            RemoteCommand::Control { .. } | RemoteCommand::RuntimeChatPrompt(_) => {
                Err("This conversation only accepts its own messages.".to_string())
            }
        }
    }

    async fn start_turn(
        &mut self,
        queued: &QueuedCommand,
        turn_id: &str,
        prompt: &str,
    ) -> Result<(), String> {
        let manager = Arc::clone(&self.host.manager);
        let thread = manager
            .get_thread(&self.host.thread_id)
            .await
            .map_err(|error| self.outward(error.to_string()))?;
        if !self.still_shared(true).await {
            return Err(computer::NOT_OFFERED.to_string());
        }
        if self.current_turn.is_some() || manager.active_turn_id(&thread.id).await.is_some() {
            return Err(TURN_BUSY.to_string());
        }
        self.controller
            .activate_prompt_async(&queued.run_id, turn_id)
            .await?;
        self.remote_dispatch = true;
        let request = StartTurnRequest {
            prompt: prompt.to_string(),
            operation_key: Some(format!("remote-control:{}:{}", queued.run_id, queued.seq)),
            expected_workspace: Some(self.host.workspace.clone()),
            shared_control: true,
            ..StartTurnRequest::default()
        };
        match manager.start_turn(&thread.id, request).await {
            Ok(turn) => {
                self.current_turn = Some(turn.id);
                Ok(())
            }
            Err(error) => {
                let error = self.outward(error.to_string());
                self.remote_dispatch = false;
                self.controller.fail_active_dispatch_async(&error).await;
                Err(error)
            }
        }
    }

    async fn decide(&mut self, gate: &str, approved: bool) -> Result<(), String> {
        if self.session.refresh_approvals.load(Ordering::SeqCst) {
            return Err("This approval request has changed.".to_string());
        }
        if approved && !remote_approvals(&self.host.journal_dir, &self.host.thread_id).await {
            return Err("Remote approvals are off for this conversation.".to_string());
        }
        let gone = || "This approval is no longer pending.".to_string();
        let approval_id = self
            .controller
            .pending_approval_tool_id(gate)
            .ok_or_else(gone)?;
        let binding = ExternalApprovalBinding {
            thread_id: self.host.thread_id.clone(),
            turn_id: self
                .approval_turns
                .get(&approval_id)
                .cloned()
                .ok_or_else(gone)?,
            tool_call_id: None,
        };
        let decision = if approved {
            ExternalApprovalDecision::Allow { remember: false }
        } else {
            ExternalApprovalDecision::Deny { remember: false }
        };
        match self
            .host
            .manager
            .deliver_approval_from_workspace(
                &approval_id,
                Some(&binding),
                decision,
                Some(ApprovalResponder::LinkedDevice),
                Some(&self.host.workspace),
            )
            .await
        {
            Ok(true) => {
                self.controller.settle_pending_approval(
                    &approval_id,
                    if approved { "approved" } else { "denied" },
                    "remote",
                );
                self.approval_turns.remove(&approval_id);
                Ok(())
            }
            Ok(false) => Err(gone()),
            Err(error) if error.is::<ApprovalOwnerRequired>() => {
                Err("This action requires the session owner.".to_string())
            }
            Err(error) => Err(self.outward(error.to_string())),
        }
    }

    async fn interrupt(&mut self, run_id: &str, requested: Option<&str>) -> Result<(), String> {
        let ended = || "This reply has already ended.".to_string();
        let current = self.current_turn.clone().ok_or_else(ended)?;
        let matches = requested.is_some_and(|turn_id| {
            self.controller.active_turn_matches(run_id, turn_id)
                || projected_turn_id(&current) == turn_id
        });
        if !matches {
            return Err(ended());
        }
        self.host
            .manager
            .interrupt_turn(&self.host.thread_id, &current)
            .await
            .map(|_| ())
            .map_err(|error| self.outward(error.to_string()))
    }

    async fn shutdown(&mut self) {
        while let Some(queued) = self.queue.pop_front() {
            self.turn_away(&queued);
        }
        if self.controller.status() == Status::Connected {
            self.controller
                .run_on_owner(RemoteControlController::hand_back_active_run)
                .await;
            let deadline = Instant::now() + STOP_BUDGET;
            while Instant::now() < deadline {
                if self.controller.status() == Status::Connected
                    && self.controller.stop_refusal().is_none()
                {
                    self.controller.stop_async().await;
                }
                while let Some(event) = self
                    .controller
                    .try_next_event_for_profile_async(self.host.profile.as_deref())
                    .await
                {
                    if let RemoteEvent::Command {
                        run_id,
                        seq,
                        command,
                    } = event
                    {
                        let queued = QueuedCommand {
                            run_id,
                            seq,
                            command,
                            received: Instant::now(),
                        };
                        self.turn_away(&queued);
                    }
                }
                if matches!(self.controller.status(), Status::Off | Status::Failed) {
                    break;
                }
                tokio::time::sleep(POLL).await;
            }
        }
        self.controller
            .run_on_owner(RemoteControlController::stop_worker)
            .await;
    }
}

fn ended_turn(turns: &[TurnRecord], turn_id: &str) -> Option<(String, &'static str, Value)> {
    let turn = turns.iter().find(|turn| turn.id == turn_id)?;
    let status = match turn.status {
        RuntimeTurnStatus::Completed => "completed",
        RuntimeTurnStatus::Interrupted | RuntimeTurnStatus::Canceled => "interrupted",
        RuntimeTurnStatus::Failed => "failed",
        RuntimeTurnStatus::Queued | RuntimeTurnStatus::InProgress => return None,
    };
    Some((turn.id.clone(), status, json!(turn.usage)))
}

impl RemoteControlController {
    pub(super) fn blocks_attach(&self, turn_id: Option<&str>) -> bool {
        let carried_reply = turn_id.is_some()
            && self.carried_turn.as_deref() == turn_id
            && self.active_run.is_none()
            && self.pending_local_turn_run.is_none();
        self.has_left_conversation() || (self.has_active_run() && !carried_reply)
    }

    pub(super) fn activate_local_turn(
        &mut self,
        run_id: &str,
        turn_id: &str,
    ) -> Result<(), String> {
        let keeps_lease = self.carried_turn.as_deref() == Some(turn_id)
            && self
                .journal
                .as_ref()
                .and_then(RuntimeEventJournal::classic_lease)
                .is_some_and(|lease| lease.run_id == run_id);
        if !keeps_lease {
            return self.activate_prompt(run_id, turn_id);
        }
        self.active_run = Some(ActiveRelayRun {
            run_id: run_id.to_string(),
            turn_id: turn_id.to_string(),
        });
        Ok(())
    }

    fn project_turn_started(&mut self, turn_id: &str, model: &str) {
        let Some(active) = self.active_run.clone() else {
            return;
        };
        self.active_run = Some(ActiveRelayRun {
            run_id: active.run_id.clone(),
            turn_id: turn_id.to_string(),
        });
        self.upload_envelope(
            &active.run_id,
            "turn.started",
            Some(turn_id),
            json!({ "turn": { "model": model, "mode": "" } }),
        );
    }

    fn withdraw_all_approvals(&mut self) {
        let approvals = self
            .pending_approvals
            .values()
            .map(|approval| approval.tool_id.clone())
            .collect::<Vec<_>>();
        for approval in approvals {
            self.withdraw_pending_approval(&approval);
        }
    }

    fn hand_back_active_run(&mut self) {
        self.withdraw_all_approvals();
        let Some(active) = self.active_run.clone() else {
            return;
        };
        self.upload_envelope(
            &active.run_id,
            "item.completed",
            Some(&active.turn_id),
            json!({
                "item": {
                    "id": projected_error_item_id(&active.run_id, &active.turn_id, "remote_control_off"),
                    "kind": "status",
                    "status": "completed",
                    "summary": HANDED_BACK,
                    "detail": HANDED_BACK,
                }
            }),
        );
        self.complete_active_run(&active, "interrupted", json!({}));
    }
}

#[cfg(test)]
#[path = "threads_tests.rs"]
pub(super) mod tests;
