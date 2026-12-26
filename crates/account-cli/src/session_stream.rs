use std::io::BufRead;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;

pub(super) const MISSING_SIGN_IN_TRIES: u32 = 2;
const UPDATE_BUFFER: usize = 1024;
const MAX_FRAME_BYTES: u64 = 17 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Pace {
    idle: Duration,
    retry_base: Duration,
    retry_cap: Duration,
    throttled: Duration,
    identity: Duration,
    busy_read: Duration,
    status: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(45),
            retry_base: Duration::from_millis(500),
            retry_cap: Duration::from_secs(60),
            throttled: Duration::from_secs(60),
            identity: Duration::from_secs(5),
            busy_read: Duration::from_secs(5),
            status: Duration::from_secs(30),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudSessionInfo {
    pub thread_id: String,
    pub title: String,
    pub computer_id: Option<String>,
    pub computer: String,
    pub shared: bool,
    pub asleep: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSessionOpenError {
    SignedOut,
    SignInLimited { enrolled: bool },
    NotFound,
    NoComputer,
    Unreachable,
}

impl std::fmt::Display for CloudSessionOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SignedOut => "not signed in to Codewhale",
            Self::SignInLimited { .. } => "this sign-in cannot use cloud computers",
            Self::NotFound => "no cloud session with this ID in the signed-in account",
            Self::NoComputer => "this conversation has no cloud computer",
            Self::Unreachable => "could not reach the Codewhale service",
        })
    }
}

impl std::error::Error for CloudSessionOpenError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSessionEnd {
    SignedOut,
    AccountChanged,
    AccessLost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudEventSource {
    Engine,
    Platform,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CloudSessionUpdate {
    Connected,
    Disconnected,
    Reset,
    Event {
        source: CloudEventSource,
        event: Value,
    },
    Pending {
        approvals: Vec<Value>,
        inputs: Vec<Value>,
        folder: Option<String>,
    },
    Asleep(bool),
    Shared(bool),
    Acted {
        id: u64,
        outcome: CloudActionOutcome,
    },
    Ended(CloudSessionEnd),
}

#[derive(Clone, Debug, PartialEq)]
pub enum CloudAction {
    Steer { turn_id: String, prompt: String },
    Stop { turn_id: String },
    Approve { approval_id: String, allow: bool },
    Answer { input_id: String, answers: Value },
}

impl CloudAction {
    fn operation(&self) -> Value {
        let (kind, request) = match self {
            Self::Steer { turn_id, prompt } => {
                ("steer", json!({ "turnId": turn_id, "prompt": prompt }))
            }
            Self::Stop { turn_id } => ("stop", json!({ "turnId": turn_id })),
            Self::Approve { approval_id, allow } => (
                "approve",
                json!({ "id": approval_id, "decision": if *allow { "allow" } else { "deny" } }),
            ),
            Self::Answer { input_id, answers } => {
                ("answer", json!({ "id": input_id, "answers": answers }))
            }
        };
        json!({ "kind": kind, "request": request })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudActionOutcome {
    Done,
    NotPending,
    Refused { code: String },
    Unconfirmed,
}

impl CloudActionOutcome {
    pub fn asleep(&self) -> bool {
        matches!(self, Self::Refused { code } if code == "session_computer_unavailable")
    }
}

#[derive(Default)]
struct Control {
    cancelled: AtomicBool,
    busy: AtomicBool,
    read_now: AtomicBool,
    membership_revision: AtomicU64,
    retry: Mutex<bool>,
    wake: Condvar,
}

impl Control {
    fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.wake.notify_all();
    }

    fn wait(&self, limit: Duration) {
        let until = Instant::now() + limit;
        let mut retry = self.retry.lock().unwrap_or_else(PoisonError::into_inner);
        while !self.stopped() && !*retry {
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return;
            };
            retry = self
                .wake
                .wait_timeout(retry, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *retry = false;
    }

    fn pause(&self, limit: Duration) {
        let until = Instant::now() + limit;
        while !self.stopped() && !self.read_now.load(Ordering::Acquire) {
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return;
            };
            std::thread::sleep(left.min(Duration::from_millis(250)));
        }
    }
}

pub struct CloudSession {
    pub info: CloudSessionInfo,
    updates: Receiver<CloudSessionUpdate>,
    control: Arc<Control>,
    actor: Actor,
}

impl CloudSession {
    pub fn act(&self, id: u64, action: CloudAction) {
        let actor = self.actor.clone();
        let run = move || {
            let outcome = actor.perform(&action);
            actor.control.read_now.store(true, Ordering::Release);
            if !actor.control.stopped() {
                let _ = actor.sender.send(CloudSessionUpdate::Acted { id, outcome });
            }
        };
        let started = std::thread::Builder::new()
            .name("cw-cloud-act".into())
            .spawn(run);
        if started.is_err() {
            let _ = self.actor.sender.try_send(CloudSessionUpdate::Acted {
                id,
                outcome: CloudActionOutcome::Refused {
                    code: "local_thread_unavailable".into(),
                },
            });
        }
    }

    pub fn try_next(&self) -> Option<CloudSessionUpdate> {
        self.updates.try_recv().ok()
    }

    pub fn retry(&self) {
        *self
            .control
            .retry
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        self.control.wake.notify_all();
    }
}

impl Drop for CloudSession {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

pub fn is_cloud_session_id(value: &str) -> bool {
    validate_resource_id(value, "Conversation").is_ok_and(|id| id == value)
}

impl AccountClient {
    pub fn open_cloud_session(
        &self,
        thread_id: &str,
    ) -> std::result::Result<CloudSession, CloudSessionOpenError> {
        self.open_cloud_session_paced(thread_id, Pace::default())
    }

    fn open_cloud_session_paced(
        &self,
        thread_id: &str,
        pace: Pace,
    ) -> std::result::Result<CloudSession, CloudSessionOpenError> {
        if !is_cloud_session_id(thread_id) {
            return Err(CloudSessionOpenError::NotFound);
        }
        let reader = Reader {
            account: self.signed_in_account()?,
            client: self.clone(),
        };
        let thread = reader.get(&format!("/v1/threads/{thread_id}"))?;
        let record = &thread["thread"];
        if record["id"].as_str() != Some(thread_id) {
            return Err(CloudSessionOpenError::NotFound);
        }
        let revision = thread["membership"]["revision"].as_u64().unwrap_or(0);
        let owned = record["userId"].as_str() == Some(&reader.account);
        let binding = reader.get(&format!("/v1/threads/{thread_id}/computer"))?;
        let computer_id = binding["computerId"]
            .as_str()
            .or_else(|| record["computerId"].as_str())
            .filter(|id| validate_resource_id(id, "Computer").is_ok())
            .map(str::to_string);
        if computer_id.is_none() && !matches!(binding["state"].as_str(), Some("bound" | "pending"))
        {
            return Err(CloudSessionOpenError::NoComputer);
        }
        let computer = match computer_id.as_deref().filter(|_| owned) {
            Some(id) => reader.computer(id)?,
            None => None,
        };
        let label = computer
            .as_ref()
            .and_then(|computer| computer["name"].as_str())
            .or_else(|| record["environment"]["name"].as_str())
            .or(computer_id.as_deref())
            .map(printable)
            .unwrap_or_default();
        let info = CloudSessionInfo {
            thread_id: thread_id.to_string(),
            title: record["title"].as_str().map(printable).unwrap_or_default(),
            computer_id: computer_id.filter(|_| owned),
            computer: label,
            shared: revision > 0,
            asleep: computer.as_ref().is_some_and(is_asleep),
        };
        let stream = StreamConnection::new(&self.api_base, pace.idle)
            .map_err(|_| CloudSessionOpenError::Unreachable)?;
        let (sender, updates) = sync_channel(UPDATE_BUFFER);
        let control = Arc::new(Control::default());
        control
            .membership_revision
            .store(revision, Ordering::Release);
        let follow = Follower {
            reader: reader.clone(),
            stream,
            thread_id: thread_id.to_string(),
            sender: sender.clone(),
            control: control.clone(),
            pace,
        };
        let watch = Watcher {
            reader,
            info: info.clone(),
            sender,
            control: control.clone(),
            pace,
        };
        let session = CloudSession {
            actor: Actor {
                reader: follow.reader.clone(),
                info: info.clone(),
                sender: follow.sender.clone(),
                control: control.clone(),
            },
            info,
            updates,
            control,
        };
        std::thread::Builder::new()
            .name("cw-cloud-stream".into())
            .spawn(move || follow.run())
            .map_err(|_| CloudSessionOpenError::Unreachable)?;
        std::thread::Builder::new()
            .name("cw-cloud-watch".into())
            .spawn(move || watch.run())
            .map_err(|_| CloudSessionOpenError::Unreachable)?;
        Ok(session)
    }

    fn signed_in_account(&self) -> std::result::Result<String, CloudSessionOpenError> {
        if let Some(CloudRefusalReason::SignInLimited { enrolled }) =
            self.client().sign_in_refusal()
        {
            return Err(CloudSessionOpenError::SignInLimited { enrolled });
        }
        self.settled_account(|| self.fresh_auth(None))
    }

    fn settled_account(
        &self,
        mut lease: impl FnMut() -> Result<Option<AccountAuthLease>>,
    ) -> std::result::Result<String, CloudSessionOpenError> {
        let mut found = lease();
        for _ in 0..MISSING_SIGN_IN_TRIES {
            let stored = self
                .snapshot()
                .is_ok_and(|now| matches!(now.load(), Ok(Some(_))));
            if !matches!(found, Ok(None)) || !stored {
                break;
            }
            found = lease();
        }
        match found {
            Ok(Some(lease)) => lease
                .bundle
                .user
                .map(|user| user.id)
                .filter(|id| !id.is_empty())
                .ok_or(CloudSessionOpenError::SignedOut),
            Ok(None) => Err(CloudSessionOpenError::SignedOut),
            Err(_) => Err(CloudSessionOpenError::Unreachable),
        }
    }
}

fn is_asleep(computer: &Value) -> bool {
    !matches!(
        computer["status"].as_str(),
        Some("running" | "creating") | None
    )
}

#[derive(Clone)]
struct Reader {
    client: AccountClient,
    account: String,
}

impl Reader {
    fn ended(&self) -> Option<CloudSessionEnd> {
        let snapshot = self.client.snapshot().ok()?;
        let stored = snapshot.load().ok()?;
        match stored.and_then(|stored| stored.bundle.user) {
            Some(user) if user.id == self.account => None,
            Some(_) => Some(CloudSessionEnd::AccountChanged),
            None => Some(CloudSessionEnd::SignedOut),
        }
    }

    fn get(&self, path: &str) -> std::result::Result<Value, CloudSessionOpenError> {
        self.request(HttpMethod::Get, path, None)
    }

    fn request(
        &self,
        method: HttpMethod,
        path: &str,
        body: Option<&Value>,
    ) -> std::result::Result<Value, CloudSessionOpenError> {
        let failed = || match self.ended() {
            Some(_) => CloudSessionOpenError::SignedOut,
            None => CloudSessionOpenError::Unreachable,
        };
        let body = body.map(json_body).transpose().map_err(|_| failed())?;
        let snapshot = self.client.snapshot().map_err(|_| failed())?;
        let (response, _) = self
            .client
            .client()
            .execute_from_snapshot(method, path, body, snapshot)
            .map_err(|_| failed())?;
        if self.ended().is_some() {
            return Err(CloudSessionOpenError::SignedOut);
        }
        match response.status {
            200..=202 => parse_json_body(&response.body).map_err(|_| failed()),
            400 | 403 | 404 | 410 | 422 => Err(CloudSessionOpenError::NotFound),
            _ => Err(CloudSessionOpenError::Unreachable),
        }
    }

    fn computer(&self, id: &str) -> std::result::Result<Option<Value>, CloudSessionOpenError> {
        match self.get(&format!("/api/computers/{id}")) {
            Ok(mut reply) => {
                let computer = reply["computer"].take();
                Ok((computer["id"].as_str() == Some(id)
                    && computer["ownerId"].as_str() == Some(&self.account))
                .then_some(computer))
            }
            Err(CloudSessionOpenError::SignedOut) => Err(CloudSessionOpenError::SignedOut),
            Err(CloudSessionOpenError::Unreachable) => Err(CloudSessionOpenError::Unreachable),
            Err(_) => Ok(None),
        }
    }
}

#[derive(Clone)]
struct Actor {
    reader: Reader,
    info: CloudSessionInfo,
    sender: SyncSender<CloudSessionUpdate>,
    control: Arc<Control>,
}

impl Actor {
    fn perform(&self, action: &CloudAction) -> CloudActionOutcome {
        let key = match action {
            CloudAction::Steer { prompt, .. } => {
                Some(format!("cloud-steer-{}", dispatch_stamp(prompt)))
            }
            _ => None,
        };
        let first = self.attempt(action, key.as_deref());
        if first != CloudActionOutcome::Unconfirmed || self.control.stopped() {
            return first;
        }
        match self.attempt(action, key.as_deref()) {
            CloudActionOutcome::Done => CloudActionOutcome::Done,
            CloudActionOutcome::NotPending if key.is_none() => CloudActionOutcome::Done,
            _ => CloudActionOutcome::Unconfirmed,
        }
    }

    fn attempt(&self, action: &CloudAction, key: Option<&str>) -> CloudActionOutcome {
        let refused = |code: &str| CloudActionOutcome::Refused { code: code.into() };
        if self.reader.ended().is_some() {
            return refused("account_changed");
        }
        let mut body = json!({ "operation": action.operation() });
        if let Some(id) = &self.info.computer_id {
            body["computerId"] = json!(id);
        }
        let revision = self.control.membership_revision.load(Ordering::Acquire);
        if revision > 0 {
            body["membershipRevision"] = json!(revision);
        }
        let (Ok(body), Ok(snapshot)) = (json_body(&body), self.reader.client.snapshot()) else {
            return refused("local_request_unavailable");
        };
        let owned = snapshot.load().ok().flatten().is_some_and(|stored| {
            stored.bundle.user.map(|user| user.id).as_deref() == Some(&self.reader.account)
        });
        if !owned {
            return refused("account_changed");
        }
        let path = format!("/v1/threads/{}/computer", self.info.thread_id);
        let Ok((response, _)) = self.reader.client.client().execute_from_snapshot_with_key(
            HttpMethod::Post,
            &path,
            Some(body),
            snapshot,
            key,
            false,
        ) else {
            return CloudActionOutcome::Unconfirmed;
        };
        if (200..300).contains(&response.status) {
            return match serde_json::from_slice::<Value>(&response.body) {
                Ok(reply) if reply["threadId"].as_str() == Some(&self.info.thread_id) => {
                    CloudActionOutcome::Done
                }
                _ => CloudActionOutcome::Unconfirmed,
            };
        }
        let failure = cloud_start::Failure::read(&response);
        if failure.code == "session_computer_request_invalid" {
            return CloudActionOutcome::NotPending;
        }
        if outcome_unknown(&response_error(&response)) && !cloud_start::definite(&failure.code) {
            return CloudActionOutcome::Unconfirmed;
        }
        CloudActionOutcome::Refused { code: failure.code }
    }
}

struct StreamConnection {
    base: Url,
    client: reqwest::blocking::Client,
}

impl StreamConnection {
    fn new(api_base: &str, idle: Duration) -> Result<Self> {
        let client = codewhale_release::platform_blocking_http_client_builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(idle)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("codewhale/", env!("CARGO_PKG_VERSION")))
            .build()
            .context("failed to initialize the cloud session stream")?;
        Ok(Self {
            base: validate_api_base(api_base)?.url,
            client,
        })
    }

    fn open(
        &self,
        thread_id: &str,
        cursor: u64,
        token: &str,
    ) -> Result<reqwest::blocking::Response> {
        let url = self.base.join(&format!(
            "v1/threads/{thread_id}/envelopes?stream=1&since_seq={cursor}"
        ))?;
        Ok(self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .header("Last-Event-ID", cursor.to_string())
            .bearer_auth(token)
            .send()?)
    }
}

#[derive(Default)]
struct Frame {
    event: String,
    data: String,
}

fn next_frame(reader: &mut impl BufRead, control: &Control) -> io::Result<Option<Frame>> {
    let mut frame = Frame::default();
    let mut left = MAX_FRAME_BYTES;
    loop {
        if control.stopped() {
            return Ok(None);
        }
        let mut line = Vec::new();
        let read = reader.by_ref().take(left).read_until(b'\n', &mut line)? as u64;
        if read == 0 {
            return if left == 0 {
                Err(io::Error::other("cloud session event is too large"))
            } else {
                Ok(None)
            };
        }
        left -= read;
        if line.last() != Some(&b'\n') {
            return if left == 0 {
                Err(io::Error::other("cloud session event is too large"))
            } else {
                Ok(None)
            };
        }
        while matches!(line.last(), Some(b'\n' | b'\r')) {
            line.pop();
        }
        if line.is_empty() {
            if !frame.data.is_empty() {
                return Ok(Some(frame));
            }
            frame = Frame::default();
            left = MAX_FRAME_BYTES;
            continue;
        }
        let line = String::from_utf8(line)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let (field, value) = line.split_once(':').unwrap_or((&line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => frame.event = value.to_string(),
            "data" => {
                if !frame.data.is_empty() {
                    frame.data.push('\n');
                }
                frame.data.push_str(value);
            }
            _ => {}
        }
    }
}

enum Outcome {
    Stop,
    Dropped,
    Refused,
    Gap,
    Throttled,
    End(CloudSessionEnd),
}

struct Follower {
    reader: Reader,
    stream: StreamConnection,
    thread_id: String,
    sender: SyncSender<CloudSessionUpdate>,
    control: Arc<Control>,
    pace: Pace,
}

impl Follower {
    fn send(&self, update: CloudSessionUpdate) -> bool {
        !self.control.stopped() && self.sender.send(update).is_ok()
    }

    fn run(self) {
        let mut cursor = 0_u64;
        let mut attempts = 0_u32;
        let mut furthest = 0_u64;
        let mut rejected: Option<String> = None;
        let mut missing = 0_u32;
        loop {
            if self.control.stopped() {
                return;
            }
            let lease = match self.reader.client.fresh_auth(rejected.as_deref()) {
                Ok(Some(lease)) => lease,
                Ok(None) => match self.reader.ended() {
                    Some(end) => return self.end(end),
                    None if missing == MISSING_SIGN_IN_TRIES => {
                        return self.end(CloudSessionEnd::SignedOut);
                    }
                    None => {
                        missing += 1;
                        if !self.send(CloudSessionUpdate::Disconnected) {
                            return;
                        }
                        self.back_off(&mut attempts);
                        continue;
                    }
                },
                Err(_) => {
                    if !self.send(CloudSessionUpdate::Disconnected) {
                        return;
                    }
                    self.back_off(&mut attempts);
                    continue;
                }
            };
            if lease.bundle.user.as_ref().map(|user| &user.id) != Some(&self.reader.account) {
                return self.end(CloudSessionEnd::AccountChanged);
            }
            missing = 0;
            let token = lease.bundle.access_token.clone();
            let before = cursor;
            let outcome = self.connection(&token, &mut cursor);
            if cursor > furthest {
                furthest = cursor;
                attempts = 0;
            }
            if cursor > before {
                rejected = None;
            }
            match outcome {
                Outcome::Stop => return,
                Outcome::End(end) => return self.end(end),
                Outcome::Refused => {
                    if rejected.is_some() {
                        return self.end(CloudSessionEnd::SignedOut);
                    }
                    rejected = Some(token);
                }
                Outcome::Gap => {
                    rejected = None;
                    cursor = 0;
                    self.control.busy.store(false, Ordering::Release);
                    if !self.send(CloudSessionUpdate::Reset) {
                        return;
                    }
                    self.back_off(&mut attempts);
                }
                Outcome::Dropped => {
                    rejected = None;
                    if !self.send(CloudSessionUpdate::Disconnected) {
                        return;
                    }
                    self.back_off(&mut attempts);
                }
                Outcome::Throttled => {
                    rejected = None;
                    if !self.send(CloudSessionUpdate::Disconnected) {
                        return;
                    }
                    self.control.wait(self.pace.throttled);
                }
            }
        }
    }

    fn end(&self, end: CloudSessionEnd) {
        self.send(CloudSessionUpdate::Ended(end));
        self.control.cancel();
    }

    fn back_off(&self, attempts: &mut u32) {
        let full = self
            .pace
            .retry_base
            .saturating_mul(1 << (*attempts).min(10))
            .min(self.pace.retry_cap);
        *attempts = attempts.saturating_add(1);
        let spread = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |now| now.subsec_nanos() % 1000);
        self.control
            .wait(full / 2 + (full / 2).mul_f64(f64::from(spread) / 1000.0));
    }

    fn connection(&self, token: &str, cursor: &mut u64) -> Outcome {
        let Ok(response) = self.stream.open(&self.thread_id, *cursor, token) else {
            return Outcome::Dropped;
        };
        match response.status().as_u16() {
            200 => {}
            401 => return Outcome::Refused,
            403 | 404 | 410 => return Outcome::End(CloudSessionEnd::AccessLost),
            400 if *cursor > 0 => return Outcome::Gap,
            429 => return Outcome::Throttled,
            _ => return Outcome::Dropped,
        }
        if !self.send(CloudSessionUpdate::Connected) {
            return Outcome::Stop;
        }
        let mut reader = io::BufReader::new(response);
        loop {
            let frame = match next_frame(&mut reader, &self.control) {
                Ok(Some(frame)) => frame,
                _ if self.control.stopped() => return Outcome::Stop,
                _ => return Outcome::Dropped,
            };
            let Ok(data) = serde_json::from_str::<Value>(&frame.data) else {
                return Outcome::Dropped;
            };
            match frame.event.as_str() {
                "envelope" => {
                    if let Some(outcome) = self.envelope(data, cursor) {
                        return outcome;
                    }
                }
                "session.revoked" => return Outcome::Refused,
                "membership.changed" => {
                    return if data["reason"] == "role_changed" {
                        Outcome::Dropped
                    } else {
                        Outcome::End(CloudSessionEnd::AccessLost)
                    };
                }
                "stream.end" => return Outcome::Dropped,
                _ => {}
            }
        }
    }

    fn envelope(&self, mut data: Value, cursor: &mut u64) -> Option<Outcome> {
        let (Some(next), Some(previous)) =
            (data["cursor"].as_u64(), data["previous_cursor"].as_u64())
        else {
            return Some(Outcome::Dropped);
        };
        if next <= *cursor {
            return None;
        }
        if previous != *cursor {
            return Some(Outcome::Gap);
        }
        if let Some(revision) = data["membership_revision"].as_u64() {
            let before = self
                .control
                .membership_revision
                .swap(revision, Ordering::AcqRel);
            if (before > 0) != (revision > 0)
                && !self.send(CloudSessionUpdate::Shared(revision > 0))
            {
                return Some(Outcome::Stop);
            }
        }
        let source = if data["source"] == "engine" {
            CloudEventSource::Engine
        } else {
            CloudEventSource::Platform
        };
        let event = data["event"].take();
        if source == CloudEventSource::Engine {
            match event["event"].as_str() {
                Some("turn.started") => self.control.busy.store(true, Ordering::Release),
                Some("turn.completed") => self.control.busy.store(false, Ordering::Release),
                _ => {}
            }
        }
        *cursor = next;
        (!self.send(CloudSessionUpdate::Event { source, event })).then_some(Outcome::Stop)
    }
}

struct Watcher {
    reader: Reader,
    info: CloudSessionInfo,
    sender: SyncSender<CloudSessionUpdate>,
    control: Arc<Control>,
    pace: Pace,
}

impl Watcher {
    fn send(&self, update: CloudSessionUpdate) -> bool {
        !self.control.stopped() && self.sender.send(update).is_ok()
    }

    fn run(self) {
        let tick = self
            .pace
            .identity
            .min(self.pace.busy_read)
            .min(self.pace.status);
        let mut asleep = self.info.asleep;
        let mut identity_at = Instant::now();
        let mut status_at = Instant::now() + self.pace.status;
        let mut read_at = Some(Instant::now());
        while !self.control.stopped() {
            let now = Instant::now();
            if now >= identity_at {
                identity_at = now + self.pace.identity;
                if let Some(end) = self.reader.ended() {
                    self.send(CloudSessionUpdate::Ended(end));
                    self.control.cancel();
                    return;
                }
            }
            if now >= status_at {
                status_at = now + self.pace.status;
                if let Some(id) = self.info.computer_id.as_deref()
                    && let Ok(Some(computer)) = self.reader.computer(id)
                {
                    let next = is_asleep(&computer);
                    if next != asleep {
                        asleep = next;
                        if !next {
                            read_at = Some(now);
                        }
                        if !self.send(CloudSessionUpdate::Asleep(asleep)) {
                            return;
                        }
                    }
                }
            }
            if self.control.busy.load(Ordering::Acquire) && read_at.is_none() {
                read_at = Some(now + self.pace.busy_read);
            }
            if self.control.read_now.swap(false, Ordering::AcqRel) {
                read_at = Some(now);
            }
            if !asleep && read_at.is_some_and(|at| now >= at) {
                read_at = None;
                if let Some(update) = self.read()
                    && !self.send(update)
                {
                    return;
                }
            }
            self.control.pause(tick);
        }
    }

    fn read(&self) -> Option<CloudSessionUpdate> {
        let mut body = json!({ "operation": { "kind": "read", "request": {} } });
        if let Some(id) = &self.info.computer_id {
            body["computerId"] = json!(id);
        }
        let revision = self.control.membership_revision.load(Ordering::Acquire);
        if revision > 0 {
            body["membershipRevision"] = json!(revision);
        }
        let mut reply = self
            .reader
            .request(
                HttpMethod::Post,
                &format!("/v1/threads/{}/computer", self.info.thread_id),
                Some(&body),
            )
            .ok()?;
        if reply["threadId"].as_str() != Some(&self.info.thread_id) {
            return None;
        }
        let mut take = |field: &str| match reply["result"][field].take() {
            Value::Array(rows) => rows,
            _ => Vec::new(),
        };
        let approvals = take("pending_approvals");
        let inputs = take("pending_user_inputs");
        Some(CloudSessionUpdate::Pending {
            approvals,
            inputs,
            folder: reply["result"]["thread"]["workspace"]
                .as_str()
                .map(printable)
                .filter(|folder| !folder.is_empty()),
        })
    }
}

#[cfg(test)]
mod tests;
