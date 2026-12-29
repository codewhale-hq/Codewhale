use super::threads::{
    AccountProbe, ComputerHost, ComputerRun, Session, ThreadRemoteApproval, ThreadRemoteControls,
    ThreadRemoteHost, ThreadRemoteReason, ThreadRemoteState, ThreadRemoteStatus, lapsed, probe,
};
use super::*;
use codewhale_engine::runtime_threads::RuntimeEventRecord;
use codewhale_engine::runtime_threads::manager::{CreateThreadRequest, SharedRuntimeThreadManager};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::{broadcast, watch};

pub(super) const TARGET_REF: &str = "codewhale-computer-v1";
const MAX_FOLDERS: usize = 32;
const NAME_MAX: usize = 80;
const TICK: Duration = Duration::from_secs(2);
const QUIET_AFTER: Duration = Duration::from_secs(120);
const QUIET_CHECK: Duration = Duration::from_secs(6);
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(60);
const RETRY_BUILD: Duration = Duration::from_secs(300);
const SLEEP_HOLD: Duration = Duration::from_secs(60);
const SAVE_WAIT: Duration = Duration::from_secs(2);
const CLAIM_WAIT: Duration = Duration::from_millis(500);
const STOP_WAIT: Duration = Duration::from_secs(30);
const OLDER_SERVICE: &str = "This Codewhale build needs a newer Codewhale service.";
pub(super) const NOT_OFFERED: &str = "This folder is no longer available from other devices.";
const FOLDER_GONE: &str = "This folder can't be opened on the computer.";
const NOT_STARTED: &str = "This session couldn't start on the computer.";
const CLOSED: &str = "Remote Control was turned off for this session on the computer.";
const SHARED_ALONE: &str = "This session already has its own Remote Control link on the computer.";
const SWITCHED_OFF: &str = "Remote Control was turned off on this computer.";
const NOT_READABLE: &str = "The Remote Control settings could not be read.";
const LEFT_RUNNING: &str = "local_session_unavailable";
const OPEN_TRIES: u32 = 6;
const DETACH_WAIT: Duration = Duration::from_secs(10);
const NO_PROMPT: &str = "This session has not started on the computer. Start a new one.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerFolder {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    enabled: bool,
    account: String,
    enrollment: String,
    name: String,
    folders: Vec<ComputerFolder>,
    locations: BTreeMap<String, PathBuf>,
    sessions: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComputerStatus {
    pub enabled: bool,
    #[serde(flatten)]
    pub remote: ThreadRemoteStatus,
    pub name: String,
    pub folders: Vec<ComputerFolder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enrollment_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ComputerChange {
    pub enabled: Option<bool>,
    pub name: Option<String>,
    pub folders: Option<Vec<PathBuf>>,
}

#[derive(Clone)]
pub struct ComputerRuntime {
    pub manager: SharedRuntimeThreadManager,
    pub controls: Arc<ThreadRemoteControls>,
    pub config_path: Option<PathBuf>,
    pub profile: Option<String>,
    pub account: AccountProbe,
    pub dir: PathBuf,
    pub runtime_commit: String,
}

#[derive(Default)]
struct Active {
    saved: Saved,
    revision: u64,
    halted: bool,
    closed: HashSet<String>,
    status: ThreadRemoteStatus,
    asleep: Option<SystemTime>,
    stop: Option<watch::Sender<bool>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Active {
    fn on(&self) -> bool {
        self.saved.enabled && !self.halted
    }

    fn mapped(&self) -> Vec<String> {
        self.saved.sessions.values().flatten().cloned().collect()
    }
}

#[derive(Default)]
pub struct ComputerRemote {
    active: parking_lot::Mutex<Active>,
    change: tokio::sync::Mutex<()>,
    saving: tokio::sync::Mutex<()>,
    wake: tokio::sync::Notify,
}

pub(super) fn runner_client() -> Result<Client, String> {
    codewhale_net::proxy::install_loopback_proxy(codewhale_release::tls::reqwest_client_builder())
        .https_only(!cfg!(debug_assertions))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "Remote control could not initialize secure networking.".to_string())
}

fn plain_name(raw: &str) -> String {
    let name = raw
        .chars()
        .map(|c| if matches!(c, '/' | '\\') { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect::<String>();
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_MAX)
        .collect::<String>()
        .trim()
        .to_string()
}

fn folder_name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| plain_name(&name.to_string_lossy()))
        .unwrap_or_default();
    if !name.is_empty() {
        return name;
    }
    match path.components().next() {
        Some(std::path::Component::Prefix(prefix)) => match prefix.kind() {
            std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => {
                format!("Drive {}", char::from(letter))
            }
            _ => "Folder".to_string(),
        },
        _ => "Folder".to_string(),
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| "The Remote Control settings could not be used.".to_string())?
}

fn read_saved(path: &Path) -> Result<Saved, String> {
    match std::fs::read(path) {
        Ok(raw) => Ok(serde_json::from_slice(&raw).unwrap_or_else(|_| {
            tracing::warn!("the Remote Control settings are damaged; treating them as off");
            Saved::default()
        })),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Saved::default()),
        Err(_) => Err(NOT_READABLE.to_string()),
    }
}

fn open_lock(path: &Path) -> Result<File, String> {
    let failed = |_| "Remote Control could not be started.".to_string();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(failed)
}

fn hold(file: &File, wait: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + wait;
    loop {
        let held = codewhale_util::lock::try_lock_file_exclusive(file)
            .map_err(|_| "Remote Control could not be started.".to_string())?;
        if held || Instant::now() >= deadline {
            return Ok(held);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

async fn claim(dir: &Path, wait: Duration) -> Result<Option<File>, String> {
    let path = dir.join("computer.lock");
    blocking(move || {
        let file = open_lock(&path)?;
        Ok(hold(&file, wait)?.then_some(file))
    })
    .await
}

fn resolve_folders(
    current: &[ComputerFolder],
    paths: Vec<PathBuf>,
) -> Result<Vec<ComputerFolder>, String> {
    let mut folders: Vec<ComputerFolder> = Vec::new();
    for path in paths {
        let path = path.components().collect::<PathBuf>();
        let known = current.iter().any(|folder| folder.path == path);
        let climbs = path
            .components()
            .any(|part| part == std::path::Component::ParentDir);
        if !known && (climbs || !(path.is_absolute() && path.is_dir())) {
            return Err(format!("{} is not a folder.", path.display()));
        }
        let location = std::fs::canonicalize(&path).ok();
        if folders.iter().any(|folder| {
            folder.path == path
                || (location.is_some() && std::fs::canonicalize(&folder.path).ok() == location)
        }) {
            continue;
        }
        folders.push(
            current
                .iter()
                .find(|folder| folder.path == path)
                .cloned()
                .unwrap_or_else(|| ComputerFolder {
                    id: format!("folder_{}", uuid::Uuid::new_v4().simple()),
                    name: folder_name(&path),
                    path,
                }),
        );
    }
    if folders.len() > MAX_FOLDERS {
        return Err(format!("Choose at most {MAX_FOLDERS} folders."));
    }
    Ok(folders)
}

fn locate(
    folders: &[ComputerFolder],
    known: &BTreeMap<String, PathBuf>,
) -> BTreeMap<String, PathBuf> {
    folders
        .iter()
        .filter_map(|folder| {
            let location = known
                .get(&folder.id)
                .cloned()
                .or_else(|| std::fs::canonicalize(&folder.path).ok())?;
            Some((folder.id.clone(), location))
        })
        .collect()
}

fn unmoved(saved: &Saved, folder: &ComputerFolder) -> bool {
    folder.path.is_dir()
        && saved.locations.get(&folder.id) == std::fs::canonicalize(&folder.path).ok().as_ref()
}

pub(super) async fn shares(dir: &Path, thread_id: &str, workspace: &Path, exact: bool) -> bool {
    let (path, thread_id, workspace) = (
        dir.join("computer.json"),
        thread_id.to_string(),
        workspace.to_path_buf(),
    );
    blocking(move || {
        let saved = read_saved(&path)?;
        let mapped = saved
            .sessions
            .values()
            .any(|thread| thread.as_deref() == Some(thread_id.as_str()));
        let folder = saved.folders.iter().find(|folder| folder.path == workspace);
        Ok(saved.enabled
            && mapped
            && folder.is_some_and(|folder| !exact || unmoved(&saved, folder)))
    })
    .await
    .unwrap_or(false)
}

impl ComputerRemote {
    async fn load(&self, dir: &Path) -> Result<(), String> {
        let revision = self.active.lock().revision;
        let path = dir.join("computer.json");
        let saved = blocking(move || read_saved(&path)).await?;
        let mut active = self.active.lock();
        if active.revision == revision {
            active.saved = saved;
        }
        Ok(())
    }

    async fn update(
        &self,
        dir: &Path,
        change: impl FnOnce(&mut Saved) + Send + 'static,
    ) -> Result<(), String> {
        let _saving = self.saving.lock().await;
        let dir = dir.to_path_buf();
        let saved = blocking(move || {
            let guard = open_lock(&dir.join("computer.json.lock"))?;
            if !hold(&guard, SAVE_WAIT)? {
                return Err("The Remote Control settings are busy. Try again.".to_string());
            }
            let path = dir.join("computer.json");
            let previous = read_saved(&path)?;
            let mut next = previous.clone();
            change(&mut next);
            if next != previous {
                codewhale_config::persistence::atomic_write_json(&path, &next)
                    .map_err(|_| "The Remote Control settings could not be saved.".to_string())?;
            }
            Ok(next)
        })
        .await?;
        let mut active = self.active.lock();
        active.revision += 1;
        active.saved = saved;
        Ok(())
    }

    fn snapshot(&self) -> ComputerStatus {
        let active = self.active.lock();
        ComputerStatus {
            enabled: active.on(),
            remote: active.status.clone(),
            name: active.saved.name.clone(),
            folders: active.saved.folders.clone(),
            enrollment_id: Some(active.saved.enrollment.clone()).filter(|id| !id.is_empty()),
        }
    }

    fn running(&self) -> bool {
        self.active
            .lock()
            .task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
    }

    fn on(&self) -> bool {
        self.active.lock().on()
    }

    async fn halt(&self, runtime: &ComputerRuntime) {
        self.active.lock().halted = true;
        self.stop();
        for thread_id in runtime.controls.computer_threads() {
            runtime.controls.disable(&thread_id).await;
        }
    }

    fn show(&self, status: ThreadRemoteStatus) {
        self.active.lock().status = status;
    }

    pub async fn status(&self, dir: &Path) -> Result<ComputerStatus, String> {
        self.load(dir).await?;
        Ok(self.snapshot())
    }

    pub async fn change(
        self: &Arc<Self>,
        runtime: ComputerRuntime,
        change: ComputerChange,
    ) -> Result<ComputerStatus, String> {
        let off = change.enabled == Some(false);
        if off {
            self.halt(&runtime).await;
        }
        let _change = self.change.lock().await;
        if off {
            self.halt(&runtime).await;
            self.update(&runtime.dir, |saved| saved.enabled = false)
                .await?;
            self.active.lock().halted = false;
        }
        self.load(&runtime.dir).await?;
        let name = change.name.as_deref().map(plain_name);
        if name.as_deref() == Some("") {
            return Err("Give this computer a name.".to_string());
        }
        let folders = match change.folders {
            Some(paths) => {
                let current = self.active.lock().saved.folders.clone();
                Some(blocking(move || resolve_folders(&current, paths)).await?)
            }
            None => None,
        };
        self.update(&runtime.dir, move |saved| {
            if let Some(name) = name {
                saved.name = name;
            }
            if let Some(folders) = folders {
                saved.locations = locate(&folders, &saved.locations);
                saved.folders = folders;
            }
        })
        .await?;
        self.withdraw(&runtime).await;
        self.wake.notify_one();
        if change.enabled == Some(true) {
            self.start(runtime, true).await?;
        }
        Ok(self.snapshot())
    }

    pub async fn resume(
        self: &Arc<Self>,
        runtime: ComputerRuntime,
    ) -> Result<ComputerStatus, String> {
        let _change = self.change.lock().await;
        self.load(&runtime.dir).await?;
        self.active.lock().asleep = None;
        self.wake.notify_one();
        self.settle().await;
        if self.on() && !self.running() {
            self.start(runtime, false).await?;
        }
        Ok(self.snapshot())
    }

    pub fn sleep(&self) {
        self.active.lock().asleep = Some(SystemTime::now());
        self.wake.notify_one();
    }

    pub async fn covers(&self, dir: &Path, thread_id: &str) -> bool {
        if self.load(dir).await.is_err() {
            return false;
        }
        let state = {
            let active = self.active.lock();
            let mapped = active.on()
                && !active.closed.contains(thread_id)
                && active
                    .saved
                    .sessions
                    .values()
                    .any(|thread| thread.as_deref() == Some(thread_id));
            if !mapped {
                return false;
            }
            active.status.state
        };
        if self.running() {
            state == ThreadRemoteState::On
        } else {
            matches!(claim(dir, Duration::ZERO).await, Ok(None))
        }
    }

    pub async fn release(&self, dir: &Path, thread_id: &str) -> Result<(), String> {
        self.active.lock().closed.insert(thread_id.to_string());
        let (path, thread) = (dir.join("computer.json"), thread_id.to_string());
        let mapped = blocking(move || {
            Ok(read_saved(&path)?
                .sessions
                .values()
                .any(|mapped| mapped.as_deref() == Some(thread.as_str())))
        })
        .await?;
        if mapped {
            let thread = thread_id.to_string();
            self.update(dir, move |saved| {
                for mapped in saved.sessions.values_mut() {
                    if mapped.as_deref() == Some(thread.as_str()) {
                        *mapped = None;
                    }
                }
            })
            .await?;
        }
        self.active.lock().closed.remove(thread_id);
        Ok(())
    }

    async fn withdraw(&self, runtime: &ComputerRuntime) {
        for thread_id in runtime.controls.computer_threads() {
            let shared = {
                let active = self.active.lock();
                active.on() && active.mapped().contains(&thread_id)
            };
            let offered = shared
                && match runtime.manager.get_thread(&thread_id).await {
                    Ok(thread) => self.offers(&thread.workspace),
                    Err(_) => false,
                };
            if !offered {
                runtime.controls.disable(&thread_id).await;
            }
        }
    }

    fn offer(&self) -> (String, Vec<ComputerFolder>) {
        let active = self.active.lock();
        (active.saved.name.clone(), active.saved.folders.clone())
    }

    fn offers(&self, workspace: &Path) -> bool {
        self.active
            .lock()
            .saved
            .folders
            .iter()
            .any(|folder| folder.path == workspace)
    }

    async fn start(
        self: &Arc<Self>,
        runtime: ComputerRuntime,
        may_link: bool,
    ) -> Result<(), String> {
        self.settle().await;
        let Some(account) = probe(&runtime.account).await else {
            self.show(ThreadRemoteStatus::of(ThreadRemoteState::SignedOut));
            return Ok(());
        };
        if self.active.lock().saved.name.is_empty() {
            return Err("Give this computer a name.".to_string());
        }
        if may_link {
            let owner = account.clone();
            self.update(&runtime.dir, move |saved| {
                saved.enabled = true;
                if saved.account != owner {
                    saved.enrollment.clear();
                    saved.sessions.clear();
                    saved.account = owner;
                }
            })
            .await?;
            self.active.lock().halted = false;
        }
        if self.running() {
            return Ok(());
        }
        let (owner, linked) = {
            let active = self.active.lock();
            (
                active.saved.account.clone(),
                !active.saved.enrollment.is_empty(),
            )
        };
        if owner != account {
            self.show(ThreadRemoteStatus::because(
                ThreadRemoteState::Unavailable,
                ThreadRemoteReason::AccountChanged,
            ));
            return Ok(());
        }
        let lock = claim(&runtime.dir, CLAIM_WAIT).await?;
        let Some(lock) = lock else {
            self.show(ThreadRemoteStatus::because(
                ThreadRemoteState::Unavailable,
                ThreadRemoteReason::InUse,
            ));
            return Ok(());
        };
        if !may_link && !linked {
            self.update(&runtime.dir, |saved| {
                if saved.enrollment.is_empty() {
                    saved.enabled = false;
                }
            })
            .await?;
            self.show(ThreadRemoteStatus::because(
                ThreadRemoteState::Unavailable,
                ThreadRemoteReason::ApprovalExpired,
            ));
            return Ok(());
        }
        let (stop, stopped) = watch::channel(false);
        self.show(ThreadRemoteStatus::of(ThreadRemoteState::Connecting));
        let supervisor = Supervisor {
            remote: Arc::clone(self),
            runtime,
            account,
            may_link,
            seen: HashMap::new(),
            attaching: HashMap::new(),
            failures: HashMap::new(),
            contact: None,
            busy_at: Instant::now(),
        };
        let task = tokio::spawn(async move {
            let _lock = lock;
            supervisor.run(stopped).await;
        });
        let mut active = self.active.lock();
        active.asleep = None;
        active.stop = Some(stop);
        active.task = Some(task);
        Ok(())
    }

    fn stop(&self) {
        let running = self.running();
        let mut active = self.active.lock();
        active.status = if running {
            ThreadRemoteStatus::of(ThreadRemoteState::Stopping)
        } else {
            ThreadRemoteStatus::default()
        };
        if let Some(stop) = active.stop.take() {
            let _ = stop.send(true);
        }
    }

    async fn settle(&self) {
        let task = {
            let mut active = self.active.lock();
            if active.stop.is_some() {
                return;
            }
            active.task.take()
        };
        if let Some(mut task) = task
            && tokio::time::timeout(STOP_WAIT, &mut task).await.is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }
}

struct Link {
    client: Client,
    enrollment: LiveEnrollment,
    runner_id: String,
    announced: (String, Vec<ComputerFolder>),
}

enum End {
    Stopped,
    Finished(ThreadRemoteStatus),
    Lost(String),
}

struct Listed {
    id: String,
    seq: u64,
    idle: bool,
}

struct Supervisor {
    remote: Arc<ComputerRemote>,
    runtime: ComputerRuntime,
    account: String,
    may_link: bool,
    seen: HashMap<String, u64>,
    attaching: HashMap<String, (u64, Arc<Session>)>,
    failures: HashMap<String, (u32, Instant)>,
    contact: Option<SystemTime>,
    busy_at: Instant,
}

impl Supervisor {
    async fn run(mut self, mut stopped: watch::Receiver<bool>) {
        let mut delay = RETRY_FIRST;
        let end = loop {
            let connected = tokio::select! {
                _ = stopped.changed() => break ThreadRemoteStatus::default(),
                connected = self.connect() => connected,
            };
            let error = match connected {
                Ok(mut link) => {
                    delay = RETRY_FIRST;
                    match self.serve(&mut link, &mut stopped).await {
                        End::Stopped => {
                            self.leave(&mut link).await;
                            break ThreadRemoteStatus::default();
                        }
                        End::Finished(status) => {
                            self.remote.active.lock().stop = None;
                            self.leave(&mut link).await;
                            break status;
                        }
                        End::Lost(error) => error,
                    }
                }
                Err(error) => error,
            };
            if error == SWITCHED_OFF {
                break ThreadRemoteStatus::default();
            }
            let failed = ThreadRemoteStatus::failed(&error);
            let wait = match failed.reason {
                Some(ThreadRemoteReason::BuildNotReady)
                    if !self.may_link || !self.remote.active.lock().saved.enrollment.is_empty() =>
                {
                    self.may_link = false;
                    self.remote.show(failed);
                    RETRY_BUILD
                }
                Some(ThreadRemoteReason::ConnectionFailed) if !self.may_link => {
                    self.remote.show(ThreadRemoteStatus::because(
                        ThreadRemoteState::Connecting,
                        ThreadRemoteReason::Reconnecting,
                    ));
                    let wait = delay;
                    delay = (delay * 2).min(RETRY_MAX);
                    wait
                }
                _ => break failed,
            };
            tokio::select! {
                _ = stopped.changed() => break ThreadRemoteStatus::default(),
                () = self.remote.wake.notified() => {}
                () = tokio::time::sleep(wait) => {}
            }
            if self.remote.load(&self.runtime.dir).await.is_ok() && !self.remote.on() {
                break ThreadRemoteStatus::default();
            }
            if let Some(status) = self.lost_authority().await {
                break status;
            }
        };
        self.remote.active.lock().stop = None;
        self.finish(end).await;
    }

    async fn finish(self, end: ThreadRemoteStatus) {
        let unlinked = end.reason == Some(ThreadRemoteReason::Unlinked);
        let never_linked = end != ThreadRemoteStatus::default()
            && self.remote.active.lock().saved.enrollment.is_empty();
        for thread_id in self.runtime.controls.computer_threads() {
            if unlinked && let Some(session) = self.runtime.controls.session(&thread_id) {
                session.interrupt.store(true, Ordering::SeqCst);
            }
            self.runtime.controls.disable(&thread_id).await;
        }
        if unlinked {
            let mapped = self.remote.active.lock().mapped();
            for thread_id in mapped {
                if let Err(error) = self.runtime.manager.stop_remote_work(&thread_id).await {
                    tracing::warn!(
                        "could not stop remote work: {}",
                        codewhale_config::persistence::redact_secrets(&error.to_string())
                    );
                }
            }
        }
        if unlinked || never_linked {
            let saved = self
                .remote
                .update(&self.runtime.dir, |saved| {
                    saved.enabled = false;
                    saved.enrollment.clear();
                    saved.sessions.clear();
                })
                .await;
            if saved.is_err() {
                self.remote.active.lock().halted = true;
            }
        }
        self.remote.show(end);
    }

    async fn lost_authority(&self) -> Option<ThreadRemoteStatus> {
        match probe(&self.runtime.account).await {
            None => Some(ThreadRemoteStatus::of(ThreadRemoteState::SignedOut)),
            Some(account) if account != self.account => Some(ThreadRemoteStatus::because(
                ThreadRemoteState::Unavailable,
                ThreadRemoteReason::AccountChanged,
            )),
            Some(_) => None,
        }
    }

    fn host(&self) -> RemoteStart {
        let name = self.remote.active.lock().saved.name.clone();
        RemoteStart {
            workspace_label: name.clone(),
            target_ref: TARGET_REF.to_string(),
            session_id: TARGET_REF.to_string(),
            runtime_version: env!("CARGO_PKG_VERSION").to_string(),
            runtime_commit: self.runtime.runtime_commit.clone(),
            journal_dir: None,
            git_remote: None,
            host: RemoteHost::Computer(ComputerHost {
                account: self.account.clone(),
                name,
                run_id: None,
                may_link: self.may_link,
                resuming: true,
            }),
        }
    }

    async fn connect(&mut self) -> Result<Link, String> {
        let base = runner_control_plane_base()?;
        let client = runner_client()?;
        let start = self.host();
        if !valid_runtime_version(&start.runtime_version)
            || !valid_runtime_commit(&start.runtime_commit)
        {
            return Err("This build does not have an enrollable identity.".to_string());
        }
        let profile = self.runtime.profile.clone();
        let binding = blocking(move || Binding::capture(profile.as_deref(), TARGET_REF)).await?;
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();
        let enrollment = {
            let opening = runner_account::open(&client, &base, &start, &event_tx, &binding);
            tokio::pin!(opening);
            loop {
                tokio::select! {
                    opened = &mut opening => break opened?,
                    Some(event) = event_rx.recv() => {
                        if let RemoteEvent::Authorize { url, code } = event {
                            self.remote.show(ThreadRemoteStatus {
                                approval: Some(ThreadRemoteApproval { url, code }),
                                ..ThreadRemoteStatus::because(
                                    ThreadRemoteState::Connecting,
                                    ThreadRemoteReason::ApprovalNeeded,
                                )
                            });
                        }
                    }
                }
            }
        };
        if enrollment.persisted.account_ref != self.account {
            return Err(runner_account::STALE.to_string());
        }
        let account = self.account.clone();
        let id = enrollment.persisted.runner_enrollment_id.clone();
        self.remote
            .update(&self.runtime.dir, move |saved| {
                if !saved.enabled {
                    return;
                }
                if saved.account != account || saved.enrollment != id {
                    saved.sessions.clear();
                }
                saved.account = account;
                saved.enrollment = id;
            })
            .await?;
        if !self.remote.on() {
            return Err(SWITCHED_OFF.to_string());
        }
        self.may_link = false;
        let mut link = Link {
            client,
            enrollment,
            runner_id: String::new(),
            announced: Default::default(),
        };
        self.announce(&mut link).await?;
        if self.contact.is_none_or(lapsed) {
            for run in computer_runs(&link).await? {
                self.refuse(&link, &run, commands::SENT_WHILE_OFF).await?;
                if !run.idle {
                    self.seen.remove(&run.id);
                }
            }
        }
        self.contact = Some(SystemTime::now());
        self.remote
            .show(ThreadRemoteStatus::of(ThreadRemoteState::On));
        Ok(link)
    }

    async fn announce(&self, link: &mut Link) -> Result<(), String> {
        let start = self.host();
        let announced = self.remote.offer();
        let folders = announced
            .1
            .iter()
            .map(|folder| json!({ "id": folder.id, "name": folder.name }))
            .collect::<Vec<_>>();
        let value = runner_request(
            &link.client,
            &link.enrollment,
            Method::POST,
            &["api", "local-runners", "connect"],
            &[],
            Some(json!({
                "deviceId": link.enrollment.persisted.device_id,
                "targetRef": TARGET_REF,
                "displayLabel": start.workspace_label,
                "runtimeVersion": start.runtime_version,
                "runtimeCommit": start.runtime_commit,
                "capabilities": CAPABILITIES,
                "status": "active",
                "folders": folders,
            })),
        )
        .await?;
        let (runner, runner_id) =
            parse_runner_lease(value.get("runner"), &link.enrollment, &start)?;
        if !runner.get("folders").is_some_and(Value::is_array) {
            return Err(OLDER_SERVICE.to_string());
        }
        link.runner_id = runner_id;
        link.announced = announced;
        Ok(())
    }

    async fn serve(&mut self, link: &mut Link, stopped: &mut watch::Receiver<bool>) -> End {
        let mut events = self.runtime.manager.subscribe_events();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_beat = SystemTime::now();
        let mut last_check = None::<Instant>;
        loop {
            if *stopped.borrow() {
                return End::Stopped;
            }
            let started = tokio::select! {
                _ = stopped.changed() => return End::Stopped,
                () = self.remote.wake.notified() => {
                    last_check = None;
                    None
                }
                _ = tick.tick() => None,
                event = events.recv() => match event {
                    Ok(event) if event.event == "turn.started" => Some(event),
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return End::Stopped,
                },
            };
            if let Some(status) = self.lost_authority().await {
                return End::Finished(status);
            }
            if let Some(event) = started {
                self.follow(&event).await;
                continue;
            }
            if let Err(error) = self.remote.load(&self.runtime.dir).await {
                return End::Lost(error);
            }
            if !self.remote.on() {
                return End::Stopped;
            }
            if self.contact.is_none_or(lapsed) {
                return End::Lost(threads::ASLEEP.to_string());
            }
            if let Some(end) = self.sleep(link, stopped).await {
                return end;
            }
            if !self.runtime.controls.computer_threads().is_empty() {
                self.busy_at = Instant::now();
            }
            if self.busy_at.elapsed() > QUIET_AFTER
                && last_check.is_some_and(|at| at.elapsed() < QUIET_CHECK)
            {
                continue;
            }
            last_check = Some(Instant::now());
            match self.sync(link, &mut last_beat).await {
                Err(error) if error == "runner_access_token_expired" => {
                    match refresh_enrollment(
                        &link.client,
                        link.enrollment.persisted.clone(),
                        link.enrollment.binding.as_ref(),
                    )
                    .await
                    {
                        Ok(enrollment) => link.enrollment = enrollment,
                        Err(error) => return End::Lost(error),
                    }
                    if let Err(error) = self.sync(link, &mut last_beat).await {
                        return End::Lost(error);
                    }
                }
                Err(error) => return End::Lost(error),
                Ok(()) => {}
            }
        }
    }

    async fn sleep(&mut self, link: &Link, stopped: &mut watch::Receiver<bool>) -> Option<End> {
        let asleep = self.remote.active.lock().asleep?;
        let _ = beat(link, &self.host(), "offline", true).await;
        loop {
            if self.remote.active.lock().asleep.is_none()
                || asleep.elapsed().is_ok_and(|gap| gap > SLEEP_HOLD)
            {
                break;
            }
            tokio::select! {
                _ = stopped.changed() => return Some(End::Stopped),
                () = self.remote.wake.notified() => {}
                () = tokio::time::sleep(TICK) => {}
            }
        }
        self.remote.active.lock().asleep = None;
        Some(End::Lost(threads::ASLEEP.to_string()))
    }

    async fn sync(&mut self, link: &mut Link, last_beat: &mut SystemTime) -> Result<(), String> {
        if enrollment_needs_refresh(&link.enrollment) {
            link.enrollment = refresh_enrollment(
                &link.client,
                link.enrollment.persisted.clone(),
                link.enrollment.binding.as_ref(),
            )
            .await?;
        }
        self.remote.withdraw(&self.runtime).await;
        if link.announced != self.remote.offer() {
            self.announce(link).await?;
            *last_beat = SystemTime::now();
        }
        if last_beat.elapsed().unwrap_or(HEARTBEAT_INTERVAL) >= HEARTBEAT_INTERVAL {
            beat(link, &self.host(), "active", false).await?;
            *last_beat = SystemTime::now();
        }
        let runs = computer_runs(link).await?;
        self.contact = Some(SystemTime::now());
        self.forget_ended(&runs).await?;
        self.settle_attaching();
        for run in runs {
            let waiting = self
                .failures
                .get(&run.id)
                .is_some_and(|(_, at)| Instant::now() < *at);
            if run.seq <= self.seen.get(&run.id).copied().unwrap_or(0)
                || self.attaching.contains_key(&run.id)
                || waiting
            {
                continue;
            }
            if self
                .failures
                .get(&run.id)
                .is_some_and(|(tries, _)| *tries >= OPEN_TRIES)
            {
                self.failures.remove(&run.id);
                self.give_up(link, &run, NOT_STARTED).await?;
            } else {
                self.open(link, &run).await?;
            }
        }
        Ok(())
    }

    async fn forget_ended(&mut self, runs: &[Listed]) -> Result<(), String> {
        let open = |run: &String| runs.iter().any(|listed| listed.id == *run);
        self.seen.retain(|run, _| open(run));
        self.failures.retain(|run, _| open(run));
        let stale = self
            .remote
            .active
            .lock()
            .saved
            .sessions
            .iter()
            .any(|(run, thread)| thread.is_some() && !open(run));
        if !stale {
            return Ok(());
        }
        let runs = runs
            .iter()
            .map(|listed| listed.id.clone())
            .collect::<Vec<_>>();
        self.remote
            .update(&self.runtime.dir, move |saved| {
                saved
                    .sessions
                    .retain(|run, thread| thread.is_none() || runs.contains(run));
            })
            .await
    }

    fn settle_attaching(&mut self) {
        let mut attached = Vec::new();
        let mut failed = Vec::new();
        self.attaching.retain(|run, (seq, session)| {
            if session.attached.load(Ordering::SeqCst) {
                attached.push((run.clone(), *seq));
                return false;
            }
            let live = session.status().live();
            if !live {
                failed.push(run.clone());
            }
            live
        });
        for (run, _) in &attached {
            self.failures.remove(run);
        }
        self.seen.extend(attached);
        for run in failed {
            let entry = self.failures.entry(run).or_insert((0, Instant::now()));
            let delay = (RETRY_FIRST * 2_u32.pow(entry.0.min(4))).min(RETRY_MAX);
            *entry = (entry.0 + 1, Instant::now() + delay);
        }
    }

    async fn refuse(&mut self, link: &Link, run: &Listed, reason: &str) -> Result<(), String> {
        let last = refuse_run(
            &link.client,
            &link.enrollment,
            &link.runner_id,
            &run.id,
            reason,
        )
        .await?;
        self.seen.insert(run.id.clone(), last.max(run.seq));
        Ok(())
    }

    async fn give_up(&mut self, link: &Link, run: &Listed, reason: &str) -> Result<(), String> {
        self.refuse(link, run, reason).await?;
        match recover_run(
            &link.client,
            &link.enrollment,
            &link.runner_id,
            &run.id,
            LEFT_RUNNING,
        )
        .await
        {
            Err(error) if error == "runner_access_token_expired" || commands::transient(&error) => {
                self.seen.remove(&run.id);
                Err(error)
            }
            _ => Ok(()),
        }
    }

    async fn open(&mut self, link: &Link, run: &Listed) -> Result<(), String> {
        let mapped = self
            .remote
            .active
            .lock()
            .saved
            .sessions
            .get(&run.id)
            .cloned();
        let thread_id = match mapped {
            Some(Some(thread_id)) => thread_id,
            Some(None) => return self.give_up(link, run, CLOSED).await,
            None => match self.create(link, &run.id).await? {
                Ok(thread_id) => thread_id,
                Err(reason) => return self.give_up(link, run, &reason).await,
            },
        };
        if self.runtime.controls.status(&thread_id).live() {
            let ours = self
                .runtime
                .controls
                .computer_threads()
                .contains(&thread_id);
            return if ours {
                Ok(())
            } else {
                self.give_up(link, run, SHARED_ALONE).await
            };
        }
        match self.attach(&run.id, &thread_id).await {
            Ok(session) => {
                self.attaching.insert(run.id.clone(), (run.seq, session));
                Ok(())
            }
            Err(reason) => self.give_up(link, run, &reason).await,
        }
    }

    async fn create(
        &mut self,
        link: &Link,
        run_id: &str,
    ) -> Result<Result<String, String>, String> {
        let listed =
            list_commands(&link.client, &link.enrollment, &link.runner_id, run_id, 0).await?;
        let folder_id = listed
            .iter()
            .filter(|listed| listed.ack_status.is_empty())
            .find_map(|listed| {
                (listed.command["type"] == "prompt.request")
                    .then(|| listed.command["workspace"]["targetRef"].as_str())
                    .flatten()
            });
        let Some(folder_id) = folder_id else {
            return Ok(Err(NO_PROMPT.to_string()));
        };
        let saved = self.remote.active.lock().saved.clone();
        let folder = saved
            .folders
            .iter()
            .find(|folder| folder.id == folder_id)
            .cloned();
        let Some(folder) = folder else {
            return Ok(Err(NOT_OFFERED.to_string()));
        };
        let expected = folder.path.clone();
        let sharing = saved.clone();
        if !blocking(move || Ok(unmoved(&sharing, &folder))).await? {
            return Ok(Err(FOLDER_GONE.to_string()));
        }
        let request = CreateThreadRequest {
            workspace: Some(expected),
            operation_key: Some(computer_thread_key(
                &saved.account,
                &saved.enrollment,
                run_id,
            )),
            ..CreateThreadRequest::default()
        };
        let thread = match self
            .runtime
            .manager
            .create_thread_with_shell_policy(
                request,
                self.runtime.config_path.as_deref(),
                self.runtime.profile.as_deref(),
            )
            .await
        {
            Ok(thread) => thread,
            Err(error) => {
                tracing::warn!(
                    "could not start a remote session: {}",
                    codewhale_config::persistence::redact_secrets(&error.to_string())
                );
                return Ok(Err(NOT_STARTED.to_string()));
            }
        };
        if thread.latest_turn_id.is_some() {
            return Ok(Err(CLOSED.to_string()));
        }
        let (run, thread_id) = (run_id.to_string(), thread.id.clone());
        self.remote
            .update(&self.runtime.dir, move |saved| {
                saved.sessions.insert(run, Some(thread_id));
            })
            .await?;
        Ok(Ok(thread.id))
    }

    async fn attach(&self, run_id: &str, thread_id: &str) -> Result<Arc<Session>, String> {
        let thread = self
            .runtime
            .manager
            .get_thread(thread_id)
            .await
            .map_err(|_| CLOSED.to_string())?;
        let open = |remote: &ComputerRemote| {
            let active = remote.active.lock();
            active.on() && !active.closed.contains(thread_id)
        };
        if thread.archived || !open(&self.remote) {
            return Err(CLOSED.to_string());
        }
        if !self.remote.offers(&thread.workspace) {
            return Err(NOT_OFFERED.to_string());
        }
        let name = self.remote.active.lock().saved.name.clone();
        self.runtime
            .controls
            .enable(ThreadRemoteHost {
                manager: self.runtime.manager.clone(),
                thread_id: thread_id.to_string(),
                workspace: thread.workspace,
                profile: self.runtime.profile.clone(),
                account: self.runtime.account.clone(),
                journal_dir: self.runtime.dir.clone(),
                runtime_commit: self.runtime.runtime_commit.clone(),
                computer: Some(ComputerRun {
                    run_id: run_id.to_string(),
                    name,
                }),
            })
            .await;
        if !open(&self.remote) {
            self.runtime.controls.disable(thread_id).await;
            return Err(CLOSED.to_string());
        }
        self.runtime
            .controls
            .session(thread_id)
            .ok_or_else(|| CLOSED.to_string())
    }

    async fn follow(&mut self, event: &RuntimeEventRecord) {
        let run_id = {
            let active = self.remote.active.lock();
            active
                .saved
                .sessions
                .iter()
                .find(|(_, thread)| thread.as_deref() == Some(event.thread_id.as_str()))
                .map(|(run, _)| run.clone())
        };
        if let Some(run_id) = run_id
            && !self.runtime.controls.status(&event.thread_id).live()
        {
            let _ = self.attach(&run_id, &event.thread_id).await;
        }
    }

    async fn leave(&mut self, link: &mut Link) {
        for thread_id in self.runtime.controls.computer_threads() {
            self.runtime.controls.disable(&thread_id).await;
        }
        let deadline = Instant::now() + DETACH_WAIT;
        while !self.runtime.controls.computer_threads().is_empty() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let start = self.host();
        let leaving = async {
            for run in computer_runs(link).await? {
                if run.idle {
                    self.refuse(link, &run, commands::SENT_WHILE_OFF).await?;
                } else {
                    self.give_up(link, &run, commands::SENT_WHILE_OFF).await?;
                }
            }
            Ok::<_, String>(())
        };
        let _ = tokio::time::timeout(commands::REFUSE_ON_STOP, leaving).await;
        let _ = beat(link, &start, "offline", false).await;
    }
}

async fn beat(link: &Link, start: &RemoteStart, status: &str, asleep: bool) -> Result<(), String> {
    runner_request(
        &link.client,
        &link.enrollment,
        Method::POST,
        &["api", "local-runners", &link.runner_id, "heartbeat"],
        &[],
        Some(json!({
            "runtimeVersion": start.runtime_version,
            "runtimeCommit": start.runtime_commit,
            "capabilities": CAPABILITIES,
            "status": status,
            "asleep": asleep,
        })),
    )
    .await
    .map(|_| ())
}

async fn computer_runs(link: &Link) -> Result<Vec<Listed>, String> {
    let value = runner_request(
        &link.client,
        &link.enrollment,
        Method::GET,
        &["api", "local-runners", &link.runner_id, "runs"],
        &[],
        None,
    )
    .await?;
    let invalid = || "Codewhale returned an invalid runner run list.".to_string();
    value["runs"]
        .as_array()
        .filter(|runs| runs.len() <= MAX_RUNS)
        .ok_or_else(invalid)?
        .iter()
        .map(|run| {
            let id = run["id"].as_str().filter(|id| valid_opaque_ref(id));
            let seq = run["commandSeq"]
                .as_u64()
                .filter(|seq| *seq <= JS_MAX_SAFE_INTEGER);
            id.zip(seq)
                .map(|(id, seq)| Listed {
                    id: id.to_string(),
                    seq,
                    idle: matches!(run["state"].as_str(), Some("awaiting_input" | "blocked")),
                })
                .ok_or_else(invalid)
        })
        .collect()
}

const COMPUTER_THREAD_KEY_PLAIN_BYTES: usize = 128;

fn computer_thread_key(account: &str, enrollment: &str, run_id: &str) -> String {
    let key = format!("remote-computer:{account}:{enrollment}:{run_id}");
    if key.len() <= COMPUTER_THREAD_KEY_PLAIN_BYTES {
        return key;
    }
    let identity = format!(
        "{}:{account}{}:{enrollment}{}:{run_id}",
        account.len(),
        enrollment.len(),
        run_id.len()
    );
    let digest = bytes_to_hex(&Sha256::digest(identity.as_bytes()));
    format!("remote-computer:{digest}")
}

#[cfg(test)]
#[path = "computer_tests.rs"]
mod tests;
