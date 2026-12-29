use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use codewhale_config::{CliRuntimeOverrides, ResolvedRuntimeOptions};
use serde_json::{Value, json};

use super::computer::{SessionClient, check_binding, portable_model};
use super::region::ComputeRegion;
use super::*;

const START_LIMIT: Duration = Duration::from_secs(600);
const POLL_SECONDS: u64 = 5;
const RECONNECT_SECONDS: u64 = 2;
const MAX_RECONNECTS: u8 = 10;
pub const MAX_CLOUD_MESSAGE_CHARS: usize = 128_000;
const TITLE_CHARS: usize = 120;

const GATE_OPEN: u8 = 0;
const GATE_CANCELLED: u8 = 1;
const GATE_SENDING: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudConversation {
    New {
        model: CloudModelChoice,
        computer_name: Option<String>,
    },
    Existing {
        thread_id: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudModelChoice {
    pub provider: Option<ProviderKind>,
    pub model: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CloudStartRequest {
    pub pending_create: Option<PendingCloudCreate>,
    pub task: String,
    pub conversation: CloudConversation,
    pub agreed_region: Option<CloudRegionConsent>,
    pub agreed_key: Option<CloudKeyConsent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CloudComputerUse {
    Running,
    Start,
    Create,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudRegionConsent {
    pub region: ComputeRegion,
    pub covers: CloudComputerUse,
    pub computer_id: Option<String>,
}

impl CloudRegionConsent {
    fn allows(
        &self,
        region: ComputeRegion,
        needed: CloudComputerUse,
        computer: Option<&str>,
    ) -> bool {
        self.region == region && needed <= self.covers && self.computer_id.as_deref() == computer
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudKeyConsent {
    pub provider: String,
    pub computer_id: String,
    pub saved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudComputer {
    pub id: String,
    pub name: String,
    pub region: ComputeRegion,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudPower {
    #[default]
    Asleep,
    Starting,
    On,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudStartState {
    pub computer: Option<CloudComputer>,
    pub power: CloudPower,
    pub thread_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSkip {
    OtherRegion(ComputeRegion),
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudSkipped {
    pub name: String,
    pub reason: CloudSkip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudRegionQuestion {
    pub region: ComputeRegion,
    pub needed: CloudComputerUse,
    pub computer: Option<CloudComputer>,
    pub skipped: Option<CloudSkipped>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudKeyReach {
    EverySessionUntilComputerStops,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudKeyQuestion {
    pub provider: String,
    pub computer: CloudComputer,
    pub reach: CloudKeyReach,
    pub saved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudLostWork {
    pub computer: CloudComputer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudStartProgress {
    Checking,
    Creating,
    Starting,
    Connecting,
    ConnectingKey,
    Sending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudWait {
    Starting,
    OtherComputersRunning { limit: Option<u64> },
    Capacity,
    SavingEarlierWork,
    Reconnecting,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudRefusalReason {
    SignedOut,
    SignInLimited {
        enrolled: bool,
    },
    AccountChanged,
    NoPlan,
    PaymentPaused,
    NoHours,
    NotOpen,
    AccountOnHold,
    ComputerLimit {
        limit: Option<u64>,
    },
    Unreachable,
    RegionUnknown,
    ComputerUnavailable,
    ComputerOutdated,
    StartFailed,
    StartTimedOut,
    TaskEmpty,
    TaskTooLong {
        limit: usize,
    },
    KeyMissing {
        provider: String,
    },
    KeyChoice {
        provider: String,
        usable: Vec<String>,
    },
    KeysUnchecked,
    GoUnavailable,
    KeyNotPortable {
        provider: String,
    },
    KeyNotConnected {
        provider: String,
    },
    ConversationUnavailable,
    ConversationShared,
    Busy,
    SendRefused,
    SendUnconfirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingCloudCreate {
    account: String,
    region: ComputeRegion,
    name: Option<String>,
    key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudRefusal {
    pub pending_create: Option<PendingCloudCreate>,
    pub reason: CloudRefusalReason,
    pub task: String,
    pub computer: Option<CloudComputer>,
    pub power: CloudPower,
    pub thread_id: Option<String>,
    pub may_have_sent: bool,
    pub code: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudSent {
    pub thread_id: String,
    pub computer: CloudComputer,
    pub turn_id: Option<String>,
    pub route: CloudRoute,
    pub region_consent: Option<CloudRegionConsent>,
    pub key_consent: Option<CloudKeyConsent>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudStopped {
    pub task: String,
    pub computer: Option<CloudComputer>,
    pub power: CloudPower,
    pub thread_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudStartStep {
    Progress(CloudStartProgress),
    Wait { reason: CloudWait, after: Duration },
    AskRegion(CloudRegionQuestion),
    AskLostWork(CloudLostWork),
    AskKey(CloudKeyQuestion),
    Sent(CloudSent),
    Refused(CloudRefusal),
    Cancelled(CloudStopped),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudAnswer {
    AgreeRegion(ComputeRegion),
    ContinueWithoutLostWork,
    UseKey,
    Decline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudAnswerError {
    NothingAsked,
    DifferentQuestion,
    DifferentRegion,
}

#[derive(Clone, Debug)]
pub struct CloudStartCancel(Arc<AtomicU8>);

impl CloudStartCancel {
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(
                GATE_OPEN,
                GATE_CANCELLED,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .map_or_else(|gate| gate == GATE_CANCELLED, |_| true)
    }
}

pub struct CloudStart {
    account: AccountClient,
    flow: Flow,
}

impl std::fmt::Debug for CloudStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudStart")
            .field("phase", &self.flow.phase)
            .field("computer", &self.flow.computer)
            .field("thread", &self.flow.thread)
            .finish_non_exhaustive()
    }
}

impl CloudStart {
    pub fn new(
        account: AccountClient,
        config: &ConfigStore,
        secrets: &Secrets,
        request: CloudStartRequest,
    ) -> Self {
        Self {
            account,
            flow: Flow::new(config.clone(), secrets.clone(), request),
        }
    }

    pub fn advance(&mut self) -> CloudStartStep {
        self.flow.advance(&self.account.client())
    }

    pub fn answer(&mut self, answer: CloudAnswer) -> Result<(), CloudAnswerError> {
        self.flow.answer(answer)
    }

    pub fn cancel_handle(&self) -> CloudStartCancel {
        CloudStartCancel(self.flow.gate.clone())
    }

    pub fn task(&self) -> &str {
        &self.flow.task
    }

    pub fn state(&self) -> CloudStartState {
        self.flow.state()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Check,
    Place,
    Create,
    Settle,
    Start,
    Watch,
    Ready,
    AgreeKey,
    Converse,
    Connect,
    Key,
    Send,
    Finished,
}

impl Phase {
    fn progress(self) -> Option<CloudStartProgress> {
        match self {
            Self::Check => Some(CloudStartProgress::Checking),
            Self::Create => Some(CloudStartProgress::Creating),
            Self::Start => Some(CloudStartProgress::Starting),
            Self::Connect => Some(CloudStartProgress::Connecting),
            Self::Key => Some(CloudStartProgress::ConnectingKey),
            Self::Send => Some(CloudStartProgress::Sending),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudRoute {
    pub provider: String,
    pub model: String,
    pub provider_id: Option<String>,
}

#[derive(Debug)]
pub(super) struct Failure {
    status: u16,
    pub(super) code: String,
    details: Value,
}

impl Failure {
    pub(super) fn read(response: &CloudResponse) -> Self {
        let body: Value = serde_json::from_slice(&response.body).unwrap_or_default();
        let inner = &body["error"];
        let code = body["code"]
            .as_str()
            .or_else(|| inner["code"].as_str())
            .or_else(|| body["details"]["code"].as_str())
            .and_then(safe_error_code)
            .unwrap_or_default();
        let details = if body["details"].is_object() {
            body["details"].clone()
        } else {
            inner["details"].clone()
        };
        Self {
            status: response.status,
            code,
            details,
        }
    }

    fn limit(&self) -> Option<u64> {
        self.details["limit"].as_u64()
    }

    fn retry_after(&self, fallback: u64) -> u64 {
        self.details["retryAfterSeconds"]
            .as_u64()
            .unwrap_or(fallback)
            .clamp(POLL_SECONDS, 120)
    }

    fn asleep(&self) -> bool {
        matches!(
            self.code.as_str(),
            "session_computer_unavailable"
                | "session_computer_changed"
                | "session_computer_session_unavailable"
                | "computer_vm_preserving"
        )
    }

    fn start_under_way(&self) -> bool {
        matches!(
            self.code.as_str(),
            "computer_start_precondition"
                | "computer_vm_create_pending"
                | "computer_vm_start_pending"
                | "computer_vm_state_pending"
                | "computer_vm_usage_pending"
                | "computer_vm_authority_expired"
                | "computer_vm_start_superseded"
        ) || (self.code.starts_with("boat_computer_") && self.code.ends_with("_conflict"))
    }

    fn reason(&self) -> Option<CloudRefusalReason> {
        if self.status == 401 {
            return Some(CloudRefusalReason::SignedOut);
        }
        if self.code == "device_scope_denied" {
            return Some(CloudRefusalReason::SignInLimited { enrolled: true });
        }
        account_reason(&self.code, self.limit()).or(match self.status {
            402 => Some(CloudRefusalReason::NoPlan),
            429 => Some(CloudRefusalReason::Busy),
            _ => None,
        })
    }

    fn unconfirmed(self) -> Stop {
        Stop::Refused {
            reason: CloudRefusalReason::SendUnconfirmed,
            code: Some(self.code).filter(|code| !code.is_empty()),
        }
    }

    fn refuse(self, fallback: CloudRefusalReason) -> Stop {
        Stop::Refused {
            reason: self.reason().unwrap_or(fallback),
            code: Some(self.code).filter(|code| !code.is_empty()),
        }
    }
}

fn account_reason(code: &str, limit: Option<u64>) -> Option<CloudRefusalReason> {
    Some(match code {
        "computer_plan_required" => CloudRefusalReason::NoPlan,
        "plan_payment_past_due" => CloudRefusalReason::PaymentPaused,
        "allowance_exhausted" | "trial_exhausted" | "trial_below_window" => {
            CloudRefusalReason::NoHours
        }
        "computer_not_invited"
        | "computer_cohort_invalid"
        | "computer_runtime_unavailable"
        | "computer_vm_open_lane_misconfigured"
        | "computer_vm_trial_unavailable"
        | "computer_vm_unavailable"
        | "hosted_compute_coming_soon" => CloudRefusalReason::NotOpen,
        code if code.starts_with("founder_") => CloudRefusalReason::NotOpen,
        "managed_usage_frozen" => CloudRefusalReason::AccountOnHold,
        "computer_keep_limit_reached"
        | "computer_saved_limit"
        | "computer_vm_trial_limit"
        | "computer_vm_account_limit"
        | "cloud_vm_limit_reached" => CloudRefusalReason::ComputerLimit { limit },
        "computer_host_unavailable" => CloudRefusalReason::ComputerUnavailable,
        "session_computer_go_unavailable" => CloudRefusalReason::GoUnavailable,
        "session_computer_update_required" => CloudRefusalReason::ComputerOutdated,
        _ => return None,
    })
}

pub(super) fn definite(code: &str) -> bool {
    account_reason(code, None).is_some()
        || matches!(
            code,
            "computer_provider_unavailable"
                | "computer_saved_work_unreadable"
                | "computer_vm_capacity_unavailable"
                | "computer_vm_limits_unavailable"
                | "computer_vm_maintenance_unavailable"
                | "computer_vm_renewal_unavailable"
                | "session_computer_key_unconfirmed"
        )
}

enum Stop {
    Refused {
        reason: CloudRefusalReason,
        code: Option<String>,
    },
    Cancelled,
}

impl From<CloudRefusalReason> for Stop {
    fn from(reason: CloudRefusalReason) -> Self {
        Self::Refused { reason, code: None }
    }
}

enum CallError {
    Refused(Failure),
    Unknown(Option<String>),
    Stop(Stop),
}

impl From<CallError> for Stop {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Refused(failure) => failure.refuse(CloudRefusalReason::Unreachable),
            CallError::Unknown(code) => Self::Refused {
                reason: CloudRefusalReason::Unreachable,
                code,
            },
            CallError::Stop(stop) => stop,
        }
    }
}

struct Flow {
    task: String,
    overrides: CliRuntimeOverrides,
    computer_name: Option<String>,
    existing: bool,
    config: ConfigStore,
    secrets: Secrets,
    gate: Arc<AtomicU8>,
    phase: Phase,
    announce: Option<CloudStartProgress>,
    question: Option<CloudStartStep>,
    outcome: Option<CloudStartStep>,
    identity: Option<(String, String)>,
    region_consent: Option<CloudRegionConsent>,
    key_consent: Option<CloudKeyConsent>,
    target: Option<String>,
    computer: Option<CloudComputer>,
    power: CloudPower,
    thread: Option<String>,
    thread_provider: Option<String>,
    open_turn: Option<String>,
    runtime: Option<String>,
    route: Option<CloudRoute>,
    created: bool,
    woken: bool,
    disk_lost: bool,
    work_lost: Option<bool>,
    key_connected: bool,
    needs_key: bool,
    account_key: bool,
    other_key: bool,
    key_answered: bool,
    may_have_sent: bool,
    spent: Duration,
    reconnects: u8,
    waiting: CloudWait,
    unreachable: bool,
    pending_create: Option<PendingCloudCreate>,
    thread_key: String,
    send_key: String,
}

type Moved = Result<Option<CloudStartStep>, Stop>;

impl Flow {
    fn new(config: ConfigStore, secrets: Secrets, request: CloudStartRequest) -> Self {
        let stamp = dispatch_stamp(&request.task);
        let (overrides, computer_name, thread) = match request.conversation {
            CloudConversation::New {
                model,
                computer_name,
            } => (
                CliRuntimeOverrides {
                    provider: model.provider,
                    model: model.model,
                    ..Default::default()
                },
                computer_name.and_then(|name| validate_computer_name(&name).ok()),
                None,
            ),
            CloudConversation::Existing { thread_id } => {
                (CliRuntimeOverrides::default(), None, Some(thread_id))
            }
        };
        Self {
            task: request.task,
            overrides,
            computer_name,
            existing: thread.is_some(),
            config,
            secrets,
            gate: Arc::new(AtomicU8::new(GATE_OPEN)),
            phase: Phase::Check,
            announce: Phase::Check.progress(),
            question: None,
            outcome: None,
            identity: None,
            region_consent: request.agreed_region,
            key_consent: request.agreed_key,
            target: None,
            computer: None,
            power: CloudPower::Asleep,
            thread,
            thread_provider: None,
            open_turn: None,
            runtime: None,
            route: None,
            created: false,
            woken: false,
            disk_lost: false,
            work_lost: None,
            key_connected: false,
            needs_key: true,
            account_key: false,
            other_key: false,
            key_answered: false,
            may_have_sent: false,
            spent: Duration::ZERO,
            reconnects: 0,
            waiting: CloudWait::Starting,
            unreachable: false,
            pending_create: request.pending_create,
            thread_key: format!("cloud-thread-{stamp}"),
            send_key: format!("cloud-send-{stamp}"),
        }
    }

    fn advance<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> CloudStartStep {
        loop {
            if let Some(outcome) = &self.outcome {
                return outcome.clone();
            }
            if self.cancelled() {
                return self.stop();
            }
            if let Some(question) = &self.question {
                return question.clone();
            }
            if let Some(progress) = self.announce.take() {
                return CloudStartStep::Progress(progress);
            }
            match self.run(client) {
                Ok(Some(step)) => return step,
                Ok(None) => {}
                Err(Stop::Cancelled) => return self.stop(),
                Err(Stop::Refused { reason, code }) => return self.refuse(reason, code),
            }
        }
    }

    fn answer(&mut self, answer: CloudAnswer) -> Result<(), CloudAnswerError> {
        let question = self
            .question
            .as_ref()
            .ok_or(CloudAnswerError::NothingAsked)?;
        match (question, answer) {
            (_, CloudAnswer::Decline) => {
                if self.may_have_sent {
                    self.outcome = Some(CloudStartStep::Refused(
                        self.refusal(CloudRefusalReason::SendUnconfirmed, None),
                    ));
                } else {
                    self.gate.store(GATE_CANCELLED, Ordering::SeqCst);
                }
            }
            (CloudStartStep::AskRegion(asked), CloudAnswer::AgreeRegion(region)) => {
                if asked.region != region {
                    return Err(CloudAnswerError::DifferentRegion);
                }
                self.region_consent = Some(CloudRegionConsent {
                    region,
                    covers: asked.needed,
                    computer_id: asked.computer.as_ref().map(|computer| computer.id.clone()),
                });
            }
            (CloudStartStep::AskLostWork(_), CloudAnswer::ContinueWithoutLostWork) => {
                self.work_lost = Some(false);
            }
            (CloudStartStep::AskKey(asked), CloudAnswer::UseKey) => {
                self.key_consent = Some(CloudKeyConsent {
                    provider: asked.provider.clone(),
                    computer_id: asked.computer.id.clone(),
                    saved: asked.saved,
                });
                self.key_answered = true;
            }
            _ => return Err(CloudAnswerError::DifferentQuestion),
        }
        self.question = None;
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.gate.load(Ordering::SeqCst) == GATE_CANCELLED
    }

    fn state(&self) -> CloudStartState {
        CloudStartState {
            computer: self.computer.clone(),
            power: if self.phase == Phase::Start {
                CloudPower::Starting
            } else {
                self.power
            },
            thread_id: self.thread.clone(),
        }
    }

    fn stop(&mut self) -> CloudStartStep {
        self.phase = Phase::Finished;
        let step = CloudStartStep::Cancelled(CloudStopped {
            task: self.task.clone(),
            computer: self.computer.clone(),
            power: self.power,
            thread_id: self.thread.clone(),
        });
        self.outcome = Some(step.clone());
        step
    }

    fn refusal(&self, reason: CloudRefusalReason, code: Option<String>) -> CloudRefusal {
        CloudRefusal {
            pending_create: self.pending_create.clone(),
            reason,
            task: self.task.clone(),
            computer: self.computer.clone(),
            power: self.power,
            thread_id: self.thread.clone(),
            may_have_sent: self.may_have_sent,
            code: code.map(|code| display_error_code(&code)),
        }
    }

    fn refuse(&mut self, reason: CloudRefusalReason, code: Option<String>) -> CloudStartStep {
        self.go(Phase::Check);
        self.key_answered = false;
        self.region_consent
            .take_if(|consent| consent.covers != CloudComputerUse::Running);
        CloudStartStep::Refused(self.refusal(reason, code))
    }

    fn go(&mut self, phase: Phase) {
        self.phase = phase;
        self.announce = phase.progress();
    }

    fn ask(&mut self, question: CloudStartStep) -> Moved {
        self.question = Some(question);
        Ok(None)
    }

    fn wait(&mut self, reason: CloudWait, seconds: u64) -> Moved {
        self.waiting = reason;
        if self.spent >= START_LIMIT {
            return Err(match reason {
                _ if self.unreachable => CloudRefusalReason::Unreachable,
                CloudWait::OtherComputersRunning { limit } => {
                    CloudRefusalReason::ComputerLimit { limit }
                }
                _ => CloudRefusalReason::StartTimedOut,
            }
            .into());
        }
        let after = Duration::from_secs(seconds).min(START_LIMIT - self.spent);
        self.spent += after;
        Ok(Some(CloudStartStep::Wait { reason, after }))
    }

    fn run<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        match self.phase {
            Phase::Check => self.check(client),
            Phase::Place => self.place(client),
            Phase::Create => self.create(client),
            Phase::Settle => self.settle(client),
            Phase::Start => self.start(client),
            Phase::Watch => self.watch(client),
            Phase::Ready => self.ready(client),
            Phase::AgreeKey => self.agree_key(),
            Phase::Converse => self.converse(client),
            Phase::Connect => self.connect(client),
            Phase::Key => self.connect_key(client),
            Phase::Send => self.send(client),
            Phase::Finished => Ok(None),
        }
    }

    fn session<'a, 'b, T: CloudTransport>(
        &self,
        client: &'a CloudClient<'b, T>,
    ) -> Result<SessionClient<'a, 'b, T>, Stop> {
        let (account, session) = self.identity.clone().ok_or(CloudRefusalReason::SignedOut)?;
        Ok(SessionClient {
            client,
            account,
            session,
        })
    }

    fn call<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
        method: HttpMethod,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, CallError> {
        self.call_with_key(client, method, path, body, None)
    }

    fn call_with_key<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
        method: HttpMethod,
        path: &str,
        body: Option<&Value>,
        key: Option<&str>,
    ) -> Result<Value, CallError> {
        if self.cancelled() {
            return Err(CallError::Stop(Stop::Cancelled));
        }
        let session = self.session(client).map_err(CallError::Stop)?;
        let stopped = |_: anyhow::Error| CallError::Stop(session_problem(client));
        let snapshot = session.snapshot().map_err(stopped)?;
        let body = body
            .map(json_body)
            .transpose()
            .map_err(|_| CallError::Unknown(None))?;
        let (response, _) = client
            .execute_from_snapshot_with_key(method, path, body, snapshot, key, true)
            .map_err(|error| lost(client, &session, &error))?;
        session.snapshot().map_err(|_| CallError::Unknown(None))?;
        if (200..300).contains(&response.status) {
            return serde_json::from_slice::<Value>(&response.body)
                .ok()
                .filter(Value::is_object)
                .ok_or(CallError::Unknown(None));
        }
        let failure = Failure::read(&response);
        if outcome_unknown(&response_error(&response)) && !definite(&failure.code) {
            return Err(CallError::Unknown(
                Some(failure.code).filter(|code| !code.is_empty()),
            ));
        }
        Err(CallError::Refused(failure))
    }

    fn check<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        if self.task.trim().is_empty() {
            return Err(CloudRefusalReason::TaskEmpty.into());
        }
        if self.task.chars().count() > MAX_CLOUD_MESSAGE_CHARS {
            return Err(CloudRefusalReason::TaskTooLong {
                limit: MAX_CLOUD_MESSAGE_CHARS,
            }
            .into());
        }
        self.spent = Duration::ZERO;
        self.reconnects = 0;
        self.unreachable = false;
        if let Some(reason) = client.sign_in_refusal() {
            return Err(reason.into());
        }
        let mut user = client.me();
        for _ in 0..session_stream::MISSING_SIGN_IN_TRIES {
            let local = matches!(&user, Err(error)
                if error.downcast_ref::<CloudHttpError>().is_none()
                    && error.downcast_ref::<CloudTransportError>().is_none());
            if !local || !matches!(client.load_auth(), Ok(Some(_))) {
                break;
            }
            user = client.me();
        }
        let user = user.map_err(|error| match error.downcast_ref::<CloudHttpError>() {
            Some(http) if !outcome_unknown(&error) => Failure {
                status: http.status,
                code: http.code().unwrap_or_default().to_string(),
                details: Value::Null,
            }
            .refuse(CloudRefusalReason::Unreachable),
            None if error.downcast_ref::<CloudTransportError>().is_none() => {
                session_problem(client)
            }
            _ => CloudRefusalReason::Unreachable.into(),
        })?;
        let session = client
            .load_auth()
            .ok()
            .flatten()
            .and_then(|stored| stored.bundle.session)
            .map(|session| session.id)
            .filter(|id| !id.is_empty())
            .ok_or(CloudRefusalReason::SignedOut)?;
        if self
            .identity
            .as_ref()
            .is_some_and(|(account, _)| *account != user.id)
        {
            return Err(CloudRefusalReason::AccountChanged.into());
        }
        if self
            .pending_create
            .as_ref()
            .is_some_and(|pending| pending.account != user.id)
        {
            return Err(CloudRefusalReason::AccountChanged.into());
        }
        self.identity = Some((user.id, session));
        if self.existing {
            self.open_thread(client)?;
        } else if !self.key_connected {
            self.choose_key(client)?;
        }
        self.go(Phase::Place);
        Ok(None)
    }

    fn open_thread<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Result<(), Stop> {
        let id = self.thread_id()?;
        let unavailable = CloudRefusalReason::ConversationUnavailable;
        if validate_resource_id(&id, "Conversation").is_err() {
            return Err(unavailable.into());
        }
        let detail = match self.call(client, HttpMethod::Get, &format!("/v1/threads/{id}"), None) {
            Ok(detail) => detail,
            Err(CallError::Refused(failure)) => return Err(failure.refuse(unavailable)),
            Err(error) => return Err(error.into()),
        };
        let thread = &detail["thread"];
        let owner = self.identity.as_ref().map(|(account, _)| account.as_str());
        let computer = thread["computerId"].as_str().unwrap_or("");
        if thread["id"].as_str() != Some(&id)
            || thread["userId"].as_str() != owner
            || thread["archivedAt"]
                .as_str()
                .is_some_and(|at| !at.is_empty())
            || validate_resource_id(computer, "Computer").is_err()
        {
            return Err(unavailable.into());
        }
        if detail["membership"]["revision"].as_u64().unwrap_or(0) > 0 {
            return Err(CloudRefusalReason::ConversationShared.into());
        }
        self.target = Some(computer.to_string());
        self.thread_provider = thread["modelProvider"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        Ok(())
    }

    fn thread_id(&self) -> Result<String, Stop> {
        self.thread
            .clone()
            .ok_or_else(|| CloudRefusalReason::ConversationUnavailable.into())
    }

    fn placed(&self) -> Result<CloudComputer, Stop> {
        self.computer
            .clone()
            .ok_or_else(|| CloudRefusalReason::ComputerUnavailable.into())
    }

    fn owner(&self) -> &str {
        self.identity
            .as_ref()
            .map_or("", |(account, _)| account.as_str())
    }

    fn read_computer(&self, row: &Value) -> Result<CloudComputer, Stop> {
        let id = row["id"].as_str().unwrap_or("");
        if row["ownerId"].as_str() != Some(self.owner())
            || validate_resource_id(id, "Computer").is_err()
        {
            return Err(CloudRefusalReason::ComputerUnavailable.into());
        }
        let region = ComputeRegion::parse(row["computeRegion"].as_str())
            .ok_or(CloudRefusalReason::RegionUnknown)?;
        Ok(CloudComputer {
            id: id.to_string(),
            name: printable(row["name"].as_str().unwrap_or("")),
            region,
        })
    }

    fn default_environment<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
    ) -> Result<Option<String>, Stop> {
        match self.call(client, HttpMethod::Get, "/api/environments", None) {
            Ok(listing) => Ok(listing["defaultEnvironmentId"].as_str().map(str::to_owned)),
            Err(CallError::Stop(stop)) => Err(stop),
            Err(_) => Ok(None),
        }
    }

    fn pick<'v>(
        &self,
        rows: &'v [Value],
        offered: Option<ComputeRegion>,
        environment: Option<&str>,
    ) -> Option<&'v Value> {
        rows.iter()
            .filter_map(|row| {
                let computer = self.read_computer(row).ok()?;
                let rank = match row["status"].as_str()? {
                    "running" => 0,
                    "creating" => 1,
                    "suspended" | "failed" if Some(computer.region) == offered => 2,
                    _ => return None,
                };
                if rank == 2 && start_block(row) == Some("computer_host_unavailable") {
                    return None;
                }
                let elsewhere =
                    environment.is_none() || row["environment"]["id"].as_str() != environment;
                let updated = std::cmp::Reverse(row["updatedAt"].as_str().unwrap_or(""));
                Some(((rank, elsewhere, updated), row))
            })
            .min_by(|(first, _), (second, _)| first.cmp(second))
            .map(|(_, row)| row)
    }

    fn skipped(&self, rows: &[Value], offered: ComputeRegion) -> Option<CloudSkipped> {
        rows.iter()
            .filter(|row| matches!(row["status"].as_str(), Some("suspended" | "failed")))
            .filter_map(|row| {
                let computer = self.read_computer(row).ok()?;
                let reason = if computer.region != offered {
                    CloudSkip::OtherRegion(computer.region)
                } else {
                    CloudSkip::Unavailable
                };
                let skipped = CloudSkipped {
                    name: computer.name,
                    reason,
                };
                Some((row["updatedAt"].as_str().unwrap_or(""), skipped))
            })
            .max_by_key(|(updated, _)| *updated)
            .map(|(_, skipped)| skipped)
    }

    fn place<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let listing = self.call(client, HttpMethod::Get, "/api/computers", None)?;
        let rows = listing["computers"]
            .as_array()
            .map(Vec::as_slice)
            .ok_or(CloudRefusalReason::Unreachable)?;
        let offered = offer(&listing);
        let row = match &self.target {
            Some(id) => Some(
                rows.iter()
                    .find(|row| row["id"].as_str() == Some(id))
                    .ok_or(CloudRefusalReason::ComputerUnavailable)?,
            ),
            None => {
                let environment = self.default_environment(client)?;
                self.pick(rows, offered.as_ref().ok().copied(), environment.as_deref())
            }
        };
        let Some(row) = row else {
            let region = offered?;
            let skipped = self.skipped(rows, region);
            if self.permitted(region, CloudComputerUse::Create, None, skipped)? {
                self.go(Phase::Create);
            }
            return Ok(None);
        };
        let computer = self.read_computer(row)?;
        let status = row["status"].as_str().unwrap_or("");
        let queued = start_queued(row);
        self.power = power(row);
        let (needed, next) = match status {
            "running" => (CloudComputerUse::Running, Phase::Ready),
            "creating" => (CloudComputerUse::Running, Phase::Watch),
            "suspended" | "failed" if queued => (CloudComputerUse::Start, Phase::Watch),
            "suspended" | "failed" => {
                if let Some(reason) = start_block(row).and_then(|code| account_reason(code, None))
                    && !matches!(reason, CloudRefusalReason::ComputerLimit { .. })
                {
                    self.computer = Some(computer);
                    return Err(reason.into());
                }
                if offered? != computer.region {
                    self.computer = Some(computer);
                    return Err(CloudRefusalReason::ComputerUnavailable.into());
                }
                (CloudComputerUse::Start, Phase::Settle)
            }
            _ => return Err(CloudRefusalReason::ComputerUnavailable.into()),
        };
        if self.power != CloudPower::Asleep {
            self.computer = Some(computer.clone());
        }
        let mine = self.target.is_some() && needed == CloudComputerUse::Running;
        if !mine && !self.permitted(computer.region, needed, Some(&computer), None)? {
            return Ok(None);
        }
        if next == Phase::Settle || next == Phase::Watch && !self.key_answered {
            self.key_consent = None;
            self.key_answered = false;
        }
        if next != Phase::Ready {
            self.fell_asleep();
            self.disk_lost |= disk_lost(&row["usage"]);
        }
        self.target = Some(computer.id.clone());
        self.computer = Some(computer);
        self.go(next);
        Ok(None)
    }

    fn permitted(
        &mut self,
        region: ComputeRegion,
        needed: CloudComputerUse,
        computer: Option<&CloudComputer>,
        skipped: Option<CloudSkipped>,
    ) -> Result<bool, Stop> {
        let id = computer.map(|computer| computer.id.as_str());
        if self
            .region_consent
            .as_ref()
            .is_some_and(|consent| consent.allows(region, needed, id))
        {
            return Ok(true);
        }
        self.ask(CloudStartStep::AskRegion(CloudRegionQuestion {
            region,
            needed,
            computer: computer.cloned(),
            skipped,
        }))?;
        Ok(false)
    }

    fn agreed_region(&self) -> Result<ComputeRegion, Stop> {
        self.region_consent
            .as_ref()
            .map(|consent| consent.region)
            .ok_or_else(|| CloudRefusalReason::RegionUnknown.into())
    }

    fn fell_asleep(&mut self) {
        self.woken = true;
        self.work_lost = None;
        self.key_connected = false;
        self.runtime = None;
    }

    fn create<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let region = self.agreed_region()?;
        let (account, _) = self
            .identity
            .as_ref()
            .ok_or(CloudRefusalReason::SignedOut)?;
        let pending = self
            .pending_create
            .get_or_insert_with(|| PendingCloudCreate {
                account: account.clone(),
                region,
                name: self.computer_name.clone(),
                key: format!("cloud-computer-{}", dispatch_stamp(&self.task)),
            });
        if pending.region != region || pending.name != self.computer_name {
            return Err(CloudRefusalReason::RegionUnknown.into());
        }
        let mut body = json!({
            "computeRegionOptIn": region.id(),
            "operationKey": pending.key,
        });
        if let Some(name) = &self.computer_name {
            body["name"] = json!(name);
        }
        let reply = match self.call_again(client, "/api/computers", &body) {
            Ok(reply) => reply,
            Err(CallError::Refused(failure))
                if matches!(
                    failure.code.as_str(),
                    "computer_vm_region_opt_in_required" | "computer_vm_eu_opt_in_required"
                ) =>
            {
                self.pending_create = None;
                self.region_consent = None;
                self.go(Phase::Place);
                return Ok(None);
            }
            Err(CallError::Refused(failure)) => {
                return Err(failure.refuse(CloudRefusalReason::StartFailed));
            }
            Err(error) => return Err(error.into()),
        };
        let computer = self.read_computer(&reply["computer"])?;
        if computer.region != region {
            return Err(CloudRefusalReason::RegionUnknown.into());
        }
        self.pending_create = None;
        self.created = true;
        self.region_consent = Some(CloudRegionConsent {
            region,
            covers: CloudComputerUse::Start,
            computer_id: Some(computer.id.clone()),
        });
        self.power = power(&reply["computer"]);
        self.target = Some(computer.id.clone());
        self.computer = Some(computer);
        self.go(Phase::Settle);
        Ok(None)
    }

    fn call_again<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
        path: &str,
        body: &Value,
    ) -> Result<Value, CallError> {
        match self.call(client, HttpMethod::Post, path, Some(body)) {
            Err(CallError::Unknown(_)) => self.call(client, HttpMethod::Post, path, Some(body)),
            reply => reply,
        }
    }

    fn settle<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        if self.key_settled(client)? {
            self.go(Phase::Start);
        }
        Ok(None)
    }

    fn key_settled<T: CloudTransport>(
        &mut self,
        client: &CloudClient<'_, T>,
    ) -> Result<bool, Stop> {
        if !self.existing {
            return self.new_key_agreed();
        }
        let expected = self.route.clone().or_else(|| {
            Some(CloudRoute {
                provider: self.thread_provider.clone()?,
                model: String::new(),
                provider_id: None,
            })
        });
        let Some(route) = expected else {
            return Ok(true);
        };
        let Some(saved) = self.saved_providers(client)? else {
            return Ok(true);
        };
        let covered = saved
            .iter()
            .any(|id| cloud_keys::same_slot(id, &route.provider));
        if covered || !self.has_local_key(&route) {
            return Ok(true);
        }
        self.key_agreed(&route.provider, false)
    }

    fn has_local_key(&self, route: &CloudRoute) -> bool {
        ProviderKind::parse(&route.provider).is_some_and(|provider| {
            let local = self.local_route(&CliRuntimeOverrides {
                provider: Some(provider),
                model: Some(route.model.clone()).filter(|model| !model.is_empty()),
                ..Default::default()
            });
            local.api_key.is_some() && portable_model(&local, &self.config).is_ok()
        })
    }

    fn new_key_agreed(&mut self) -> Result<bool, Stop> {
        let provider = self.route()?.provider;
        if self.key_connected || self.account_key && !self.other_key {
            return Ok(true);
        }
        self.key_agreed(&provider, self.account_key)
    }

    fn start<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let computer = self.placed()?;
        let agreed = self.region_consent.as_ref().is_some_and(|consent| {
            consent.allows(computer.region, CloudComputerUse::Start, Some(&computer.id))
        });
        if !agreed {
            self.go(Phase::Place);
            return Ok(None);
        }
        let moved = self.post_start(client, &computer);
        if self.phase != Phase::Start
            && let Some(consent) = &mut self.region_consent
        {
            consent.covers = CloudComputerUse::Running;
        }
        moved
    }

    fn post_start<T: CloudTransport>(
        &mut self,
        client: &CloudClient<'_, T>,
        computer: &CloudComputer,
    ) -> Moved {
        self.fell_asleep();
        self.phase = Phase::Watch;
        let began = Instant::now();
        let reply = self.call(
            client,
            HttpMethod::Post,
            &format!("/api/computers/{}/start", computer.id),
            Some(&json!({ "computeRegionOptIn": computer.region.id() })),
        );
        self.spent += began.elapsed();
        self.power = match &reply {
            Err(CallError::Stop(Stop::Cancelled)) => self.power,
            Err(CallError::Refused(failure)) if !failure.start_under_way() => CloudPower::Asleep,
            _ => CloudPower::Starting,
        };
        match reply {
            Ok(reply) => {
                let started = self.read_computer(&reply["computer"])?;
                if started.id != computer.id || started.region != computer.region {
                    return Err(CloudRefusalReason::RegionUnknown.into());
                }
                if reply["queued"] == true {
                    let failure = Failure {
                        status: 202,
                        code: String::new(),
                        details: reply["details"].clone(),
                    };
                    return self.wait(
                        CloudWait::OtherComputersRunning {
                            limit: failure.limit(),
                        },
                        failure.retry_after(POLL_SECONDS),
                    );
                }
                if reply["computer"]["status"] == "running" && reply["started"] != false {
                    self.work_lost = Some(reply["workLost"] == true);
                    self.power = CloudPower::On;
                    self.go(Phase::Ready);
                    return Ok(None);
                }
                self.wait(CloudWait::Starting, POLL_SECONDS)
            }
            Err(CallError::Unknown(_)) => self.wait(CloudWait::Starting, POLL_SECONDS),
            Err(CallError::Refused(failure)) => {
                let seconds = failure.retry_after(60);
                match failure.code.as_str() {
                    _ if failure.start_under_way() => self.wait(CloudWait::Starting, POLL_SECONDS),
                    "computer_vm_preserving" => {
                        self.phase = Phase::Start;
                        self.wait(CloudWait::SavingEarlierWork, 10)
                    }
                    "computer_vm_capacity_unavailable" => {
                        self.phase = Phase::Start;
                        self.wait(CloudWait::Capacity, seconds)
                    }
                    "computer_vm_start_rate_limited" if failure.details["autoRetry"] == true => {
                        self.phase = Phase::Start;
                        self.wait(CloudWait::Capacity, seconds)
                    }
                    _ => Err(failure.refuse(CloudRefusalReason::StartFailed)),
                }
            }
            Err(error) => Err(error.into()),
        }
    }

    fn watch<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let computer = self.placed()?;
        let path = format!("/api/computers/{}", computer.id);
        let reply = match self.call(client, HttpMethod::Get, &path, None) {
            Ok(reply) => reply,
            Err(CallError::Unknown(_)) => {
                self.unreachable = true;
                return self.wait(self.waiting, POLL_SECONDS);
            }
            Err(error) => return Err(error.into()),
        };
        self.unreachable = false;
        let row = &reply["computer"];
        let current = self.read_computer(row)?;
        if current.id != computer.id || current.region != computer.region {
            return Err(CloudRefusalReason::ComputerUnavailable.into());
        }
        let queued = start_queued(row);
        self.power = power(row);
        match row["status"].as_str() {
            Some("running") => {
                self.go(Phase::Ready);
                Ok(None)
            }
            Some("creating") => self.wait(CloudWait::Starting, POLL_SECONDS),
            Some("suspended" | "failed") if queued => {
                let reason = match self.waiting {
                    CloudWait::OtherComputersRunning { .. } => self.waiting,
                    _ => CloudWait::OtherComputersRunning { limit: None },
                };
                self.wait(reason, POLL_SECONDS)
            }
            Some("suspended") => {
                self.go(Phase::Place);
                self.wait(CloudWait::Starting, POLL_SECONDS)
            }
            Some("failed") => {
                let code = row["usage"]["lastFailure"]["code"].as_str();
                Err(Stop::Refused {
                    reason: CloudRefusalReason::StartFailed,
                    code: code.and_then(safe_error_code),
                })
            }
            _ => Err(CloudRefusalReason::ComputerUnavailable.into()),
        }
    }

    fn ready<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let computer = self.placed()?;
        if self.woken && !self.created {
            let lost = match self.work_lost {
                Some(lost) => lost,
                None => {
                    let path = format!("/api/computers/{}/usage", computer.id);
                    let reply = self.call(client, HttpMethod::Get, &path, None)?;
                    let usage = if reply["usage"].is_object() {
                        &reply["usage"]
                    } else {
                        &reply
                    };
                    self.disk_lost || !usage["savedWork"]["lost"].is_null()
                }
            };
            self.work_lost = Some(lost);
            if lost {
                return self.ask(CloudStartStep::AskLostWork(CloudLostWork { computer }));
            }
        }
        self.woken = false;
        self.disk_lost = false;
        self.go(if self.thread.is_some() {
            Phase::Connect
        } else {
            Phase::AgreeKey
        });
        Ok(None)
    }

    fn saved_providers<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
    ) -> Result<Option<Vec<String>>, Stop> {
        match self.call(client, HttpMethod::Get, cloud_keys::PATH, None) {
            Ok(listing) => Ok(cloud_keys::usable_providers(listing, self.owner())),
            Err(CallError::Stop(stop)) => Err(stop),
            Err(_) => Ok(None),
        }
    }

    fn choose_key<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Result<(), Stop> {
        let listing = self.saved_providers(client)?;
        let checked = listing.is_some();
        let saved = listing.clone().unwrap_or_default();
        let missing = |stop: Stop| match stop {
            Stop::Refused {
                reason: CloudRefusalReason::KeyMissing { .. },
                ..
            } if !checked => CloudRefusalReason::KeysUnchecked.into(),
            stop => stop,
        };
        let has = |provider: &str| saved.iter().any(|id| cloud_keys::same_slot(id, provider));
        if let Some(route) = self.route.clone().filter(|_| self.thread.is_some()) {
            self.account_key = has(&route.provider);
            if !self.account_key {
                self.resolve_key(Some(&route)).map_err(missing)?;
            }
            return Ok(());
        }
        self.other_key = false;
        let local = self.local_route(&self.overrides);
        let (provider, model, account_key) =
            if self.runs_without_key(&local) && has(local.provider.as_str()) {
                (local.provider, local.model, true)
            } else {
                match self.resolve_key(None).map_err(missing) {
                    Ok(local) => (local.provider, local.model, false),
                    Err(stop) => {
                        let other = self.other_route(local.provider, listing.as_deref(), stop)?;
                        self.other_key = true;
                        other
                    }
                }
            };
        self.account_key = account_key;
        self.route = Some(CloudRoute {
            provider: provider.as_str().to_string(),
            model,
            provider_id: None,
        });
        Ok(())
    }

    fn other_route(
        &self,
        preferred: ProviderKind,
        saved: Option<&[String]>,
        stop: Stop,
    ) -> Result<(ProviderKind, String, bool), Stop> {
        let missing = matches!(
            stop,
            Stop::Refused {
                reason: CloudRefusalReason::KeyMissing { .. }
                    | CloudRefusalReason::KeyNotPortable { .. },
                ..
            }
        );
        if !missing || self.overrides.provider.is_some() || self.overrides.model.is_some() {
            return Err(stop);
        }
        let Some(saved) = saved else {
            return Err(CloudRefusalReason::KeysUnchecked.into());
        };
        let mut usable: Vec<_> = ProviderKind::all()
            .iter()
            .filter(|kind| **kind != preferred)
            .filter_map(|&kind| {
                let local = self.local_route(&CliRuntimeOverrides {
                    provider: Some(kind),
                    ..Default::default()
                });
                let in_account = self.runs_without_key(&local)
                    && saved
                        .iter()
                        .any(|id| cloud_keys::same_slot(id, kind.as_str()));
                let here = local.api_key.is_some() && portable_model(&local, &self.config).is_ok();
                (in_account || here).then_some((kind, local.model, in_account))
            })
            .collect();
        match usable.len() {
            0 => Err(stop),
            1 => usable.pop().ok_or(stop),
            _ => Err(CloudRefusalReason::KeyChoice {
                provider: preferred.as_str().to_string(),
                usable: usable
                    .iter()
                    .map(|(kind, ..)| kind.as_str().to_string())
                    .collect(),
            }
            .into()),
        }
    }

    fn local_route(&self, overrides: &CliRuntimeOverrides) -> ResolvedRuntimeOptions {
        self.config
            .config
            .resolve_runtime_options_with_secrets(overrides, &self.secrets)
    }

    fn runs_without_key(&self, local: &ResolvedRuntimeOptions) -> bool {
        let mut probe = local.clone();
        probe.api_key = Some("placeholder-model-key".to_string());
        portable_model(&probe, &self.config).is_ok()
            && local.base_url.trim_end_matches('/')
                == local
                    .provider
                    .provider()
                    .default_base_url()
                    .trim_end_matches('/')
    }

    fn resolve_key(&self, route: Option<&CloudRoute>) -> Result<ResolvedRuntimeOptions, Stop> {
        let overrides = match route {
            None => self.overrides.clone(),
            Some(route) => {
                let provider = ProviderKind::parse(&route.provider)
                    .filter(|_| {
                        route
                            .provider_id
                            .as_ref()
                            .is_none_or(|id| *id == route.provider)
                    })
                    .ok_or_else(|| CloudRefusalReason::KeyNotPortable {
                        provider: route.provider.clone(),
                    })?;
                CliRuntimeOverrides {
                    provider: Some(provider),
                    model: Some(route.model.clone()),
                    ..Default::default()
                }
            }
        };
        let local = self.local_route(&overrides);
        let provider = local.provider.as_str().to_string();
        if portable_model(&local, &self.config).is_ok() {
            return Ok(local);
        }
        let missing = local.api_key.is_none();
        let mut probe = local;
        probe.api_key = Some("placeholder-model-key".to_string());
        Err(if missing && portable_model(&probe, &self.config).is_ok() {
            CloudRefusalReason::KeyMissing { provider }
        } else {
            CloudRefusalReason::KeyNotPortable { provider }
        }
        .into())
    }

    fn unusable_key<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
        provider: &str,
        stop: Stop,
    ) -> Stop {
        if !matches!(
            stop,
            Stop::Refused {
                reason: CloudRefusalReason::KeyMissing { .. },
                ..
            }
        ) {
            return stop;
        }
        match self.saved_providers(client) {
            Ok(Some(saved)) if saved.iter().any(|id| cloud_keys::same_slot(id, provider)) => {
                CloudRefusalReason::KeyNotConnected {
                    provider: provider.to_string(),
                }
                .into()
            }
            Ok(Some(_)) => stop,
            Ok(None) => CloudRefusalReason::KeysUnchecked.into(),
            Err(failed) => failed,
        }
    }

    fn key_agreed(&mut self, provider: &str, saved: bool) -> Result<bool, Stop> {
        let computer = self.placed()?;
        if self.key_consent.as_ref().is_some_and(|consent| {
            consent.provider == provider
                && consent.computer_id == computer.id
                && consent.saved == saved
        }) {
            return Ok(true);
        }
        self.ask(CloudStartStep::AskKey(CloudKeyQuestion {
            provider: provider.to_string(),
            computer,
            reach: CloudKeyReach::EverySessionUntilComputerStops,
            saved,
        }))?;
        Ok(false)
    }

    fn agree_key(&mut self) -> Moved {
        if self.new_key_agreed()? {
            self.go(Phase::Converse);
        }
        Ok(None)
    }

    fn route(&self) -> Result<CloudRoute, Stop> {
        self.route
            .clone()
            .ok_or_else(|| CloudRefusalReason::ConversationUnavailable.into())
    }

    fn converse<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let computer = self.placed()?;
        let route = self.route()?;
        let body = json!({
            "title": self.task.chars().take(TITLE_CHARS).collect::<String>(),
            "agentId": "",
            "computerId": computer.id,
            "productMode": "chat",
            "mode": "chat",
            "billingMode": "byok_external",
            "requiresByok": true,
            "modelProvider": route.provider,
            "model": route.model,
            "operationKey": self.thread_key,
        });
        let reply = match self.call_again(client, "/v1/threads", &body) {
            Ok(reply) => reply,
            Err(CallError::Refused(failure)) if failure.asleep() => return self.reconnect(),
            Err(CallError::Refused(failure)) => {
                return Err(failure.refuse(CloudRefusalReason::ConversationUnavailable));
            }
            Err(error) => return Err(error.into()),
        };
        let thread = &reply["thread"];
        let id = thread["id"].as_str().unwrap_or("");
        if validate_resource_id(id, "Conversation").is_err()
            || thread["computerId"].as_str() != Some(&computer.id)
            || thread["userId"].as_str() != Some(self.owner())
        {
            return Err(CloudRefusalReason::ConversationUnavailable.into());
        }
        self.thread = Some(id.to_string());
        self.go(Phase::Connect);
        Ok(None)
    }

    fn reconnect(&mut self) -> Moved {
        self.reconnects += 1;
        if self.reconnects > MAX_RECONNECTS {
            return Err(CloudRefusalReason::StartTimedOut.into());
        }
        self.runtime = None;
        self.open_turn = None;
        self.key_connected = false;
        self.go(Phase::Place);
        self.wait(CloudWait::Reconnecting, RECONNECT_SECONDS)
    }

    fn operation<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
        kind: &str,
        input: Value,
    ) -> Result<Value, CallError> {
        self.operation_with_key(client, kind, input, None)
    }

    fn operation_with_key<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
        kind: &str,
        input: Value,
        key: Option<&str>,
    ) -> Result<Value, CallError> {
        let thread = self.thread_id().map_err(CallError::Stop)?;
        let computer = self.placed().map_err(CallError::Stop)?.id;
        let reply = self.call_with_key(
            client,
            HttpMethod::Post,
            &format!("/v1/threads/{thread}/computer"),
            Some(&json!({
                "computerId": computer,
                "operation": { "kind": kind, "request": input },
            })),
            key,
        )?;
        let runtime = check_binding(&reply, &thread, &computer).ok();
        if runtime.is_none() || runtime != self.runtime {
            return Err(CallError::Unknown(None));
        }
        Ok(reply)
    }

    fn connect<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let thread = self.thread_id()?;
        let computer = self.placed()?.id;
        let reply = match self.call_again(
            client,
            &format!("/v1/threads/{thread}/computer"),
            &json!({ "computerId": computer }),
        ) {
            Ok(reply) => reply,
            Err(CallError::Refused(failure)) if failure.asleep() => return self.reconnect(),
            Err(CallError::Refused(failure)) => {
                return Err(failure.refuse(CloudRefusalReason::ConversationUnavailable));
            }
            Err(error) => return Err(error.into()),
        };
        self.runtime = Some(
            check_binding(&reply, &thread, &computer)
                .map_err(|_| CloudRefusalReason::ConversationUnavailable)?,
        );
        if self.existing {
            match self.read_thread(client) {
                Ok(()) => {}
                Err(CallError::Refused(failure)) if failure.asleep() => return self.reconnect(),
                Err(CallError::Refused(failure)) => {
                    return Err(failure.refuse(CloudRefusalReason::ConversationUnavailable));
                }
                Err(error) => return Err(error.into()),
            }
        }
        self.needs_key = !self.key_connected;
        let earlier_yes = self.key_consent.is_some() && !self.key_answered;
        if (self.existing || self.account_key || earlier_yes) && self.needs_key {
            match self.inspect(client) {
                Ok(needs_key) => self.needs_key = needs_key,
                Err(CallError::Refused(failure)) if failure.asleep() => return self.reconnect(),
                Err(CallError::Refused(failure)) => {
                    return Err(failure.refuse(CloudRefusalReason::ConversationUnavailable));
                }
                Err(error) => return Err(error.into()),
            }
        }
        if self.needs_key {
            if earlier_yes {
                self.key_consent = None;
            }
            let route = self.route()?;
            if let Err(stop) = self.resolve_key(Some(&route)) {
                return Err(self.unusable_key(client, &route.provider, stop));
            }
            if !self.key_agreed(&route.provider, false)? {
                return Ok(None);
            }
            self.go(Phase::Key);
        } else {
            self.go(Phase::Send);
        }
        Ok(None)
    }

    fn read_thread<T: CloudTransport>(
        &mut self,
        client: &CloudClient<'_, T>,
    ) -> Result<(), CallError> {
        let detail = self.operation(client, "read", json!({}))?["result"].take();
        self.open_turn = open_turn(&detail);
        if self.route.is_none() {
            self.route = Some(last_route(&detail).ok_or(CallError::Stop(
                CloudRefusalReason::ConversationUnavailable.into(),
            ))?);
        }
        Ok(())
    }

    fn inspect<T: CloudTransport>(
        &mut self,
        client: &CloudClient<'_, T>,
    ) -> Result<bool, CallError> {
        let route = self.route().map_err(CallError::Stop)?;
        let reply = self.operation(client, "inspect", json!({ "resource": "providers" }))?;
        let provider = route.provider_id.as_deref().unwrap_or(&route.provider);
        let row = reply["result"]["providers"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["id"].as_str() == Some(provider));
        Ok(row.is_none_or(|row| {
            let state = row["credentialState"]
                .as_str()
                .or_else(|| row["credential_state"].as_str());
            !matches!(state, Some("configured" | "no_auth" | "local"))
                && row["accountCredentialAvailable"] != true
        }))
    }

    fn connect_key<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let route = self.route()?;
        let provider = route.provider.clone();
        let unconfirmed = || CloudRefusalReason::KeyNotConnected {
            provider: provider.clone(),
        };
        if !self.key_agreed(&provider, false)? {
            return Ok(None);
        }
        let local = self.resolve_key(Some(&route))?;
        let key = zeroize::Zeroizing::new(local.api_key.unwrap_or_default());
        let input = || json!({ "provider": provider, "key": key.as_str(), "expectedBaseUrl": local.base_url });
        let reply = match self.operation(client, "key", input()) {
            Err(CallError::Unknown(_)) => self.operation(client, "key", input()),
            reply => reply,
        };
        let result = match reply {
            Ok(reply) => reply["result"].clone(),
            Err(CallError::Refused(failure)) if failure.asleep() => return self.reconnect(),
            Err(CallError::Refused(failure)) => return Err(failure.refuse(unconfirmed())),
            Err(error) => return Err(error.into()),
        };
        if result["provider"].as_str() != Some(&provider)
            || result["scope"] != "session"
            || result["backend"] != "memory"
            || result["stored"] != false
        {
            return Err(unconfirmed().into());
        }
        self.key_connected = true;
        self.key_answered = false;
        self.go(Phase::Send);
        Ok(None)
    }

    fn send<T: CloudTransport>(&mut self, client: &CloudClient<'_, T>) -> Moved {
        let route = self.route()?;
        let input = json!({
            "prompt": self.task,
            "operation_key": self.send_key,
            "model": route.model,
            "model_provider": route.provider,
            "model_provider_id": route.provider_id,
        });
        if self
            .gate
            .compare_exchange(GATE_OPEN, GATE_SENDING, Ordering::SeqCst, Ordering::SeqCst)
            .is_err_and(|gate| gate == GATE_CANCELLED)
        {
            return Err(Stop::Cancelled);
        }
        if let Some(turn) = self.open_turn.take() {
            let follow_up = json!({ "turnId": turn, "prompt": self.task });
            let mut reply = self.steer(client, &follow_up);
            if matches!(reply, Err(CallError::Unknown(_))) {
                self.may_have_sent = true;
                reply = self.steer(client, &follow_up);
            }
            match reply {
                Ok(_) => return self.finish(Some(turn), route),
                Err(CallError::Refused(failure))
                    if !self.may_have_sent
                        && failure.code == "session_computer_request_invalid" => {}
                Err(CallError::Refused(failure))
                    if self.may_have_sent || failure.code == "session_computer_changed" =>
                {
                    self.may_have_sent = true;
                    return Err(failure.unconfirmed());
                }
                reply => return self.sent(reply, route),
            }
        }
        let mut reply = self.operation(client, "turn", input.clone());
        if matches!(reply, Err(CallError::Unknown(_))) {
            self.may_have_sent = true;
            reply = self.operation(client, "turn", input);
        }
        self.sent(reply, route)
    }

    fn steer<T: CloudTransport>(
        &self,
        client: &CloudClient<'_, T>,
        follow_up: &Value,
    ) -> Result<Value, CallError> {
        self.operation_with_key(client, "steer", follow_up.clone(), Some(&self.send_key))
    }

    fn finish(&mut self, turn_id: Option<String>, route: CloudRoute) -> Moved {
        let sent = CloudStartStep::Sent(CloudSent {
            thread_id: self.thread_id()?,
            computer: self.placed()?,
            turn_id,
            route,
            region_consent: self.region_consent.clone(),
            key_consent: self.key_consent.clone(),
        });
        self.phase = Phase::Finished;
        self.outcome = Some(sent.clone());
        Ok(Some(sent))
    }

    fn sent(&mut self, reply: Result<Value, CallError>, route: CloudRoute) -> Moved {
        match reply {
            Ok(reply) => {
                let turn = &reply["result"]["turn"];
                let turn_id = turn["id"].as_str().filter(|id| {
                    validate_turn_id(id).is_ok()
                        && turn["thread_id"].as_str() == self.runtime.as_deref()
                });
                let queued = matches!(
                    reply["queued"]["state"].as_str(),
                    Some("queued" | "starting" | "started" | "steered")
                );
                if turn_id.is_none() && !queued {
                    self.may_have_sent = true;
                    return Err(CloudRefusalReason::SendUnconfirmed.into());
                }
                self.finish(turn_id.map(str::to_owned), route)
            }
            Err(CallError::Refused(failure)) => {
                self.may_have_sent |= failure.code == "session_computer_changed";
                self.reopen();
                if failure.asleep() {
                    return self.reconnect();
                }
                Err(match failure.code.as_str() {
                    "session_computer_key_unconfirmed"
                    | "saved_model_key_missing"
                    | "saved_model_key_changed"
                    | "saved_model_key_ambiguous" => {
                        self.key_connected = false;
                        failure.refuse(CloudRefusalReason::KeyNotConnected {
                            provider: route.provider,
                        })
                    }
                    "session_computer_busy" => failure.refuse(CloudRefusalReason::Busy),
                    _ => failure.refuse(CloudRefusalReason::SendRefused),
                })
            }
            Err(CallError::Unknown(code)) => Err(Stop::Refused {
                reason: CloudRefusalReason::SendUnconfirmed,
                code,
            }),
            Err(CallError::Stop(stop)) => {
                self.reopen();
                Err(stop)
            }
        }
    }

    fn reopen(&self) {
        if !self.may_have_sent {
            self.gate.store(GATE_OPEN, Ordering::SeqCst);
        }
    }
}

impl<T: CloudTransport> CloudClient<'_, T> {
    pub(super) fn sign_in_refusal(&self) -> Option<CloudRefusalReason> {
        let Ok(snapshot) = self.account_store.snapshot() else {
            return Some(CloudRefusalReason::SignedOut);
        };
        let enrolled = snapshot.requires_device_enrollment();
        if !matches!(snapshot.load(), Ok(Some(_))) {
            return Some(if enrolled || device_start::enabled() {
                CloudRefusalReason::SignInLimited { enrolled }
            } else {
                CloudRefusalReason::SignedOut
            });
        }
        let limited = enrolled
            && !matches!(snapshot.device_access(), Ok(access) if access
                .as_ref()
                .is_none_or(|access| access.enrollment_id.is_none()));
        limited.then_some(CloudRefusalReason::SignInLimited { enrolled })
    }
}

fn session_problem<T: CloudTransport>(client: &CloudClient<'_, T>) -> Stop {
    match client.load_auth() {
        Ok(Some(_)) => CloudRefusalReason::AccountChanged.into(),
        _ => CloudRefusalReason::SignedOut.into(),
    }
}

fn lost<T: CloudTransport>(
    client: &CloudClient<'_, T>,
    session: &SessionClient<'_, '_, T>,
    error: &anyhow::Error,
) -> CallError {
    let http = error.downcast_ref::<CloudHttpError>();
    if http.is_none() && session.snapshot().is_err() {
        return CallError::Stop(session_problem(client));
    }
    CallError::Unknown(http.and_then(CloudHttpError::code).map(str::to_owned))
}

fn offer(listing: &Value) -> Result<ComputeRegion, CloudRefusalReason> {
    let offer = &listing["computeOffer"];
    if offer.is_null() {
        return Err(CloudRefusalReason::NotOpen);
    }
    if offer["available"] != true {
        let reason = offer["reason"].as_str().unwrap_or("");
        return Err(account_reason(reason, None).unwrap_or(CloudRefusalReason::NotOpen));
    }
    ComputeRegion::parse(offer["computeRegion"].as_str()).ok_or(CloudRefusalReason::RegionUnknown)
}

fn start_block(row: &Value) -> Option<&str> {
    let start = &row["actions"]["start"];
    (start["allowed"] == false)
        .then(|| start["reason"].as_str())
        .flatten()
}

fn start_queued(row: &Value) -> bool {
    row["startQueuedAt"]
        .as_str()
        .is_some_and(|at| !at.is_empty())
}

fn power(row: &Value) -> CloudPower {
    match row["status"].as_str() {
        Some("running") => CloudPower::On,
        Some("creating") => CloudPower::Starting,
        _ if start_queued(row) => CloudPower::Starting,
        _ => CloudPower::Asleep,
    }
}

fn disk_lost(usage: &Value) -> bool {
    usage["diskErased"] == true || usage["lastFailure"]["diskLost"] == true
}

fn open_turn(detail: &Value) -> Option<String> {
    let id = detail["thread"]["latest_turn_id"].as_str()?;
    detail["turns"]
        .as_array()?
        .iter()
        .find(|turn| turn["id"].as_str() == Some(id) && turn["status"] == "in_progress")
        .filter(|_| validate_turn_id(id).is_ok())
        .map(|_| id.to_owned())
}

fn last_route(detail: &Value) -> Option<CloudRoute> {
    let thread = &detail["thread"];
    let latest = thread["latest_turn_id"]
        .as_str()
        .filter(|id| !id.is_empty());
    let read = |row: &Value, provider: &str, model: &str, provider_id: &str| {
        let provider = row[provider].as_str()?;
        let model = row[model].as_str()?;
        validate_model_route(provider, model).ok()?;
        Some(CloudRoute {
            provider: provider.to_string(),
            model: model.to_string(),
            provider_id: row[provider_id]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
        })
    };
    match latest {
        None => read(thread, "model_provider", "model", "model_provider_id"),
        Some(id) => detail["turns"]
            .as_array()?
            .iter()
            .find(|turn| turn["id"].as_str() == Some(id) && turn["routing_settlement"] != true)
            .and_then(|turn| {
                read(
                    turn,
                    "effective_provider",
                    "effective_model",
                    "effective_provider_id",
                )
            })
            .or_else(|| read(thread, "model_provider", "model", "model_provider_id")),
    }
}

#[cfg(test)]
mod tests;
