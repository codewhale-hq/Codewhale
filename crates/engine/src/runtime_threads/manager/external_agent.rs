mod sign_in;

use std::sync::mpsc as std_mpsc;

use super::*;
use crate::external_agents::acp::{
    AcpCanceller, AcpClient, AcpError, AcpHandler, AgentIdentity, AgentOptions, AgentTokenUsage,
    Control, ControlWrite, PermissionAnswer, PromptReply, SessionOffer, refusal,
};
use crate::external_agents::cli_agent::{CliTurnEvent, CliTurnRequest, run_cli_turn_blocking};
use crate::fleet::agents::{DirectCliKind, ExternalAgentLaunch, ExternalAgentTransport};
use crate::fleet::host::{
    FleetHostAdapter, FleetWorkerCommand, FleetWorkerStartRequest, FleetWorkerTransport,
    LocalProcessFleetHostAdapter,
};
use codewhale_execpolicy::path_target::{PathTarget, resolve_path_target};

const SETUP_TIMEOUT: Duration = Duration::from_secs(60);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);
const CANCEL_GRACE: Duration = Duration::from_secs(10);
const APPROVAL_SETTLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_DETAIL_BYTES: usize = 256 * 1024;
const MAX_INPUT_BYTES: usize = 16 * 1024;
const MAX_LABEL_CHARS: usize = 200;
const MAX_ID_BYTES: usize = 128;
const MAX_TOOL_ITEMS_PER_TURN: usize = 512;
const MAX_LOCATIONS: usize = 32;
const MAX_OPTIONS: usize = 16;
const MAX_CONCURRENT_OPTION_PROBES: usize = 4;
static OPTIONS_PROBES: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| {
        Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_OPTION_PROBES))
    });
const KILLED_REASON: &str = "The agent did not stop; Codewhale ended its process.";
const PLAN_MODES: &[&str] = &[
    "plan",
    "https://agentclientprotocol.com/protocol/session-modes#plan",
    "read-only",
    "readonly",
    "denyUnmatched",
];
const PLAN_FALLBACK_MODES: &[&str] = &["ask"];
const ASK_MODES: &[&str] = &[
    "default",
    "manual",
    "suggest",
    "ask",
    "onRequest",
    "promptUnmatched",
    "https://agentclientprotocol.com/protocol/session-modes#agent",
];
const NO_EDIT_MODES: &[&str] = &[
    "read-only",
    "readonly",
    "denyUnmatched",
    "plan",
    "https://agentclientprotocol.com/protocol/session-modes#plan",
    "ask",
];
const POSTURE_NOT_ENFORCED: &str = "posture_not_enforced";

pub(crate) struct ExternalThreadState {
    pub(super) session: Arc<ExternalSession>,
    pub(super) active_turn: Option<ExternalActiveTurn>,
    pub(super) updating_model: bool,
}

pub(crate) struct ExternalActiveTurn {
    pub(super) turn_id: String,
    pub(super) interrupt_requested: bool,
    pub(super) killed: bool,
    pub(super) cancel: CancellationToken,
    pub(super) persisted: watch::Receiver<bool>,
}

enum SessionCommand {
    Prompt {
        text: String,
        permission: ApprovalMode,
        plan: bool,
        require_mode: bool,
        signals: mpsc::Sender<AgentSignal>,
        cancel: CancellationToken,
    },
    SetChoices {
        choices: Vec<(&'static str, String)>,
        reply: std_mpsc::Sender<Result<Option<Option<String>>, anyhow::Error>>,
    },
}

enum AgentSignal {
    Update(Value),
    SessionId(String),
    Permission {
        params: Value,
        reply: std_mpsc::Sender<PermissionAnswer>,
    },
    Posture(Value),
    Finished(Result<PromptReply, String>),
}

trait ExternalHostStop: Send + Sync {
    fn stop(&self, worker_id: &str) -> Result<()>;
}

struct AcpHostStop(parking_lot::Mutex<LocalProcessFleetHostAdapter>);

impl ExternalHostStop for AcpHostStop {
    fn stop(&self, worker_id: &str) -> Result<()> {
        self.0
            .lock()
            .stop_worker(worker_id)
            .map(|_| ())
            .map_err(|error| anyhow!("stopping external agent {worker_id} failed: {error}"))
    }
}

pub(crate) struct ExternalSession {
    commands: parking_lot::Mutex<Option<std_mpsc::Sender<SessionCommand>>>,
    canceller: Option<AcpCanceller>,
    host: Option<Arc<dyn ExternalHostStop>>,
    worker_id: String,
}

impl ExternalSession {
    fn send(&self, command: SessionCommand) -> Result<()> {
        self.commands
            .lock()
            .as_ref()
            .ok_or_else(|| anyhow!("the agent session has ended"))?
            .send(command)
            .map_err(|_| anyhow!("the agent session has ended"))
    }

    pub(super) fn set_choices_blocking(
        &self,
        choices: Vec<(&'static str, String)>,
    ) -> Result<Option<Option<String>>> {
        let (reply, receiver) = std_mpsc::channel();
        self.send(SessionCommand::SetChoices { choices, reply })?;
        receiver
            .recv()
            .map_err(|_| anyhow!("the agent session has ended"))?
    }

    pub(super) fn stop_blocking(&self) -> Result<()> {
        self.commands.lock().take();
        if let Some(host) = &self.host {
            host.stop(&self.worker_id)?;
        }
        Ok(())
    }
}

impl Drop for ExternalSession {
    fn drop(&mut self) {
        if let Err(error) = self.stop_blocking() {
            tracing::warn!(worker = %self.worker_id, %error, "stopping a dropped external agent failed");
        }
    }
}

struct ForwardingHandler {
    signals: mpsc::Sender<AgentSignal>,
}

impl AcpHandler for ForwardingHandler {
    fn update(&mut self, update: &Value) {
        let _ = self
            .signals
            .blocking_send(AgentSignal::Update(update.clone()));
    }

    fn permission(&mut self, params: &Value) -> PermissionAnswer {
        let (reply, answer) = std_mpsc::channel();
        if self
            .signals
            .blocking_send(AgentSignal::Permission {
                params: params.clone(),
                reply,
            })
            .is_err()
        {
            return PermissionAnswer::Cancelled;
        }
        answer.recv().unwrap_or(PermissionAnswer::Cancelled)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime_threads) struct PostureTiers {
    pub primary: &'static [&'static str],
    pub fallback: &'static [&'static str],
}

pub(in crate::runtime_threads) fn posture_modes(
    permission: ApprovalMode,
    plan: bool,
) -> Option<PostureTiers> {
    if plan {
        return Some(PostureTiers {
            primary: PLAN_MODES,
            fallback: PLAN_FALLBACK_MODES,
        });
    }
    match permission {
        ApprovalMode::Never => Some(PostureTiers {
            primary: NO_EDIT_MODES,
            fallback: &[],
        }),
        ApprovalMode::Suggest | ApprovalMode::Auto => Some(PostureTiers {
            primary: ASK_MODES,
            fallback: NO_EDIT_MODES,
        }),
        ApprovalMode::AcceptEdits | ApprovalMode::Bypass => None,
    }
}

pub(in crate::runtime_threads) fn posture_choice(
    control: Option<&Control>,
    tiers: &PostureTiers,
) -> Option<String> {
    let control = control.filter(|control| control.unavailable.is_none())?;
    let pick_in = |wanted: &[&str]| {
        control
            .current
            .as_deref()
            .filter(|current| wanted.contains(current) && control.offers(current))
            .or_else(|| wanted.iter().copied().find(|id| control.offers(id)))
            .map(str::to_string)
    };
    pick_in(tiers.primary).or_else(|| pick_in(tiers.fallback))
}

fn apply_posture(
    client: &mut AcpClient,
    session_id: &str,
    mode: &mut Option<Control>,
    permission: ApprovalMode,
    plan: bool,
) -> Result<Option<Value>, String> {
    let Some(tiers) = posture_modes(permission, plan) else {
        return Ok(None);
    };
    let chosen = posture_choice(mode.as_ref(), &tiers);
    if let (Some(control), Some(value)) = (mode.as_mut(), chosen.as_ref())
        && control.current.as_deref() != Some(value.as_str())
    {
        client
            .apply_control(session_id, control, value, SETUP_TIMEOUT)
            .map_err(|error| {
                label(
                    Some(&Value::String(format!(
                        "The agent refused mode `{value}`, which Codewhale needs to keep this session's approval posture: {error}"
                    ))),
                    "the agent refused its mode",
                )
            })?;
        control.current = Some(value.clone());
    }
    let enforced = chosen.is_some();
    Ok(Some(json!({
        "posture": codewhale_runtime::runtime_policy::approval_wire(permission),
        "plan": plan,
        "agent_mode": chosen.or_else(|| mode.as_ref().and_then(|control| control.current.clone())),
        "enforced": enforced,
        "code": (!enforced).then_some(POSTURE_NOT_ENFORCED),
        "reason": (!enforced).then_some(
            "This agent offers no mode that asks before edits; Codewhale's approvals apply only when the agent asks."
        ),
    })))
}

fn run_session(
    mut client: AcpClient,
    session_id: String,
    mut offer: SessionOffer,
    launch: ExternalAgentLaunch,
    login: Option<&'static str>,
    commands: std_mpsc::Receiver<SessionCommand>,
) {
    while let Ok(command) = commands.recv() {
        match command {
            SessionCommand::Prompt {
                text,
                permission,
                plan,
                require_mode,
                signals,
                cancel,
            } => {
                let mut mode = offer.control("mode").cloned();
                let permission = if require_mode && permission == ApprovalMode::AcceptEdits {
                    ApprovalMode::Suggest
                } else {
                    permission
                };
                if require_mode
                    && posture_modes(permission, plan)
                        .and_then(|tiers| posture_choice(mode.as_ref(), &tiers))
                        .is_none()
                {
                    let _ = signals.blocking_send(AgentSignal::Finished(Err(
                        "This agent offers no mode that meets the managed approval policy."
                            .to_string(),
                    )));
                    continue;
                }
                match apply_posture(&mut client, &session_id, &mut mode, permission, plan) {
                    Ok(Some(posture)) => {
                        if let (Some(slot), Some(updated)) = (
                            offer
                                .controls
                                .iter_mut()
                                .find(|control| control.id == "mode"),
                            mode,
                        ) {
                            *slot = updated;
                        }
                        let _ = signals.blocking_send(AgentSignal::Posture(posture));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = signals.blocking_send(AgentSignal::Finished(Err(error)));
                        continue;
                    }
                }
                let mut handler = ForwardingHandler {
                    signals: signals.clone(),
                };
                let result = client
                    .prompt_with(
                        &session_id,
                        &text,
                        PROMPT_TIMEOUT,
                        &mut handler,
                        Some(&cancel),
                    )
                    .map_err(|error| {
                        label(Some(&Value::String(error.to_string())), "the agent failed")
                    });
                let _ = signals.blocking_send(AgentSignal::Finished(result));
            }
            SessionCommand::SetChoices { choices, reply } => {
                let prev_offer = offer.clone();
                let prev_model = offer
                    .controls
                    .iter()
                    .find(|control| control.id == "model")
                    .and_then(|control| control.current.clone());
                let prev_thought_level = offer
                    .thought_level_control()
                    .and_then(|control| control.current.clone());
                let mut model_applied = false;
                let result = match apply_choices_tracked(
                    &mut client,
                    &session_id,
                    &mut offer,
                    &choices,
                    false,
                    true,
                    &mut model_applied,
                ) {
                    Ok(()) => Ok((!offer.controls.is_empty()).then(|| {
                        offer.thought_level_control().and_then(|control| {
                            control
                                .current
                                .as_deref()
                                .filter(|value| control.offers(value))
                                .map(str::to_owned)
                        })
                    })),
                    Err(error) => {
                        if !model_applied {
                            offer = prev_offer;
                        } else if let Some(prev_model_id) = prev_model.as_deref() {
                            if prev_offer.controls.is_empty() {
                                if client
                                    .set_config_option(
                                        &session_id,
                                        "model",
                                        prev_model_id,
                                        SETUP_TIMEOUT,
                                    )
                                    .is_ok()
                                {
                                    offer = prev_offer;
                                }
                            } else if let Some(prev_control) = prev_offer.control("model").cloned()
                                && prev_control.unavailable.is_none()
                                && prev_control.write.is_some()
                                && let Ok(rollback) = client.apply_control_with_result(
                                    &session_id,
                                    &prev_control,
                                    prev_model_id,
                                    SETUP_TIMEOUT,
                                )
                            {
                                offer = prev_offer;
                                offer.refresh_config_options(&rollback);
                                set_choice_current(&mut offer, "model", prev_model_id.to_string());
                                if let Some(prev_thought) = prev_thought_level.as_deref()
                                    && let Some(thought_control) =
                                        offer.thought_level_control().cloned()
                                    && thought_control.unavailable.is_none()
                                    && thought_control.write.is_some()
                                    && thought_control.offers(prev_thought)
                                    && thought_control.current.as_deref() != Some(prev_thought)
                                    && let Ok(thought_rollback) = client.apply_control_with_result(
                                        &session_id,
                                        &thought_control,
                                        prev_thought,
                                        SETUP_TIMEOUT,
                                    )
                                {
                                    offer.refresh_config_options(&thought_rollback);
                                    set_choice_current(
                                        &mut offer,
                                        "thought_level",
                                        prev_thought.to_string(),
                                    );
                                }
                            }
                        }
                        Err(sign_in_or(error, &launch, login))
                    }
                };
                let _ = reply.send(result);
            }
        }
    }
}

struct SessionStart {
    session: ExternalSession,
    identity: AgentIdentity,
    session_id: String,
    initial_model: Option<String>,
    initial_thought_level: Option<String>,
}

const FINISH_GRACE: Duration = Duration::from_secs(3);

struct AgentProcess {
    host: Option<LocalProcessFleetHostAdapter>,
    worker_id: String,
}

impl AgentProcess {
    fn spawn(
        log_root: &Path,
        worker_id: String,
        workspace: &Path,
        launch: &ExternalAgentLaunch,
    ) -> Result<(Self, AcpClient)> {
        Self::spawn_with(log_root, worker_id, workspace, launch, false)
    }

    fn spawn_with(
        log_root: &Path,
        worker_id: String,
        workspace: &Path,
        launch: &ExternalAgentLaunch,
        discard_stderr: bool,
    ) -> Result<(Self, AcpClient)> {
        let mut host = LocalProcessFleetHostAdapter::new(log_root);
        let mut request = FleetWorkerStartRequest::new(
            worker_id.clone(),
            FleetWorkerCommand::new(launch.program.display().to_string(), launch.args.clone()),
        );
        request.transport = FleetWorkerTransport::JsonRpc;
        request.discard_stderr = discard_stderr;
        request.cwd = Some(workspace.to_path_buf());
        request.env_allowlist = launch.env.keys().cloned().collect();
        request.env = launch.env.clone();
        host.start_worker(request)
            .map_err(|error| anyhow!("{} could not start: {error}", launch.agent_name))?;
        let io = host.take_worker_io(&worker_id);
        let process = Self {
            host: Some(host),
            worker_id,
        };
        let Some(io) = io else {
            bail!("{} started without a protocol channel", launch.agent_name);
        };
        Ok((process, AcpClient::new(io)))
    }

    fn release(mut self) -> LocalProcessFleetHostAdapter {
        self.host.take().expect("an agent process is released once")
    }

    fn finish(mut self) {
        if let Some(host) = self.host.as_mut() {
            match host.finish_worker(&self.worker_id, FINISH_GRACE) {
                Ok(()) => self.host = None,
                Err(error) => {
                    tracing::warn!(worker = %self.worker_id, %error, "finishing an external agent failed");
                }
            }
        }
    }

    fn stop(&mut self) {
        if let Some(mut host) = self.host.take()
            && let Err(error) = host.stop_worker(&self.worker_id)
        {
            tracing::warn!(worker = %self.worker_id, %error, "stopping an external agent failed");
        }
    }
}

impl Drop for AgentProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn sign_in_or(
    error: anyhow::Error,
    launch: &ExternalAgentLaunch,
    login: Option<&'static str>,
) -> anyhow::Error {
    let agent_name = launch.agent_name.as_str();
    if error
        .downcast_ref::<AcpError>()
        .is_some_and(AcpError::is_auth_required)
    {
        crate::fleet::agents::record_sign_in(&launch.agent_id, false);
        let hint = login
            .map(|command| format!(" Run `{command}` in a terminal, then try again."))
            .unwrap_or_default();
        return crate::fleet::agents::ExecutorUnavailable::new(
            crate::fleet::agents::ExecutorUnavailable::NEEDS_SIGN_IN,
            format!("{agent_name} needs you to sign in to it first.{hint}"),
        )
        .into();
    }
    if error
        .downcast_ref::<crate::fleet::agents::ExecutorUnavailable>()
        .is_some()
    {
        return error;
    }
    anyhow!("{agent_name}: {error}")
}

fn executor_choices(executor: &ExecutorRecord) -> Vec<(&'static str, String)> {
    let mut choices = Vec::new();
    if let Some(model) = executor.model.as_ref() {
        choices.push(("model", model.clone()));
    }
    if let Some(thought_level) = executor.thought_level.as_ref() {
        choices.push(("thought_level", thought_level.clone()));
    }
    choices
}

pub(super) fn refuse(code: &'static str, message: impl Into<String>) -> anyhow::Error {
    crate::fleet::agents::ExecutorUnavailable::new(code, message).into()
}

fn resolve_choice_control<'a>(offer: &'a SessionOffer, id: &str) -> Option<&'a Control> {
    if id == "thought_level" {
        offer.thought_level_control()
    } else {
        offer.control(id)
    }
}

fn set_choice_current(offer: &mut SessionOffer, id: &str, value: String) {
    let slot = if id == "thought_level" {
        offer.thought_level_control_mut()
    } else {
        offer.controls.iter_mut().find(|control| control.id == id)
    };
    if let Some(slot) = slot {
        slot.current = Some(value);
    }
}

fn apply_choices(
    client: &mut AcpClient,
    session_id: &str,
    offer: &mut SessionOffer,
    choices: &[(&'static str, String)],
    require_offered_model: bool,
) -> Result<()> {
    let mut model_applied = false;
    apply_choices_tracked(
        client,
        session_id,
        offer,
        choices,
        require_offered_model,
        false,
        &mut model_applied,
    )?;
    if require_offered_model
        && let Some((_, value)) = choices.iter().find(|(id, _)| *id == "model")
        && !offer
            .control("model")
            .is_some_and(|control| control.current.as_ref() == Some(value) && control.offers(value))
    {
        return Err(refuse(
            refusal::CHOICE_REJECTED,
            "The agent changed the saved model during setup. Choose an offered model and retry.",
        ));
    }
    Ok(())
}

fn apply_choices_tracked(
    client: &mut AcpClient,
    session_id: &str,
    offer: &mut SessionOffer,
    choices: &[(&'static str, String)],
    require_offered_model: bool,
    resend_model: bool,
    model_applied: &mut bool,
) -> Result<()> {
    for (id, value) in choices {
        let shown = label(Some(&Value::String(value.clone())), "");
        if !require_offered_model && offer.controls.is_empty() && *id == "model" {
            client
                .set_config_option(session_id, "model", value, SETUP_TIMEOUT)
                .map_err(|error| rejected_choice(id, &shown, error))?;
            *model_applied = true;
            continue;
        }
        let Some(control) = resolve_choice_control(offer, id).cloned() else {
            return Err(refuse(
                refusal::CONTROL_NOT_OFFERED,
                format!("The agent does not offer a {id} choice, so `{shown}` was not applied."),
            ));
        };
        if let Some(why) = control.unavailable.as_ref() {
            return Err(refuse(refusal::CONTROL_UNAVAILABLE, why.reason.clone()));
        }
        if !control.offers(value) {
            let offered = control
                .choices
                .iter()
                .take(20)
                .map(|choice| label(Some(&Value::String(choice.value.clone())), ""))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(refuse(
                refusal::CHOICE_NOT_OFFERED,
                format!("The agent does not offer `{shown}` for {id}; choose one of: {offered}."),
            ));
        }
        if control.current.as_deref() == Some(value.as_str()) && !(resend_model && *id == "model") {
            continue;
        }
        let response = client
            .apply_control_with_result(session_id, &control, value, SETUP_TIMEOUT)
            .map_err(|error| rejected_choice(id, &shown, error))?;
        if *id == "model" {
            *model_applied = true;
            if matches!(control.write, Some(ControlWrite::SetConfigOption { .. })) {
                let updated = SessionOffer::from_session_result(&response);
                let echoed = updated.control("model");
                let kept_another = echoed
                    .and_then(|model| model.current.as_ref())
                    .is_some_and(|current| current != value);
                let unconfirmed = require_offered_model
                    && !echoed.is_some_and(|model| {
                        model.current.as_ref() == Some(value) && model.offers(value)
                    });
                if kept_another || unconfirmed {
                    return Err(refuse(
                        refusal::CHOICE_REJECTED,
                        format!("The agent did not confirm model `{shown}`."),
                    ));
                }
            }
        }
        offer.refresh_config_options(&response);
        set_choice_current(offer, id, value.clone());
    }
    Ok(())
}

fn rejected_choice(id: &str, shown: &str, error: AcpError) -> anyhow::Error {
    if error.is_auth_required() {
        return error.into();
    }
    refuse(
        refusal::CHOICE_REJECTED,
        format!("The agent refused {id} `{shown}`: {error}"),
    )
}

pub(in crate::runtime_threads) fn cli_plan_for_policy(
    kind: DirectCliKind,
    permission: ApprovalMode,
    plan: bool,
    require_mode: bool,
) -> Option<bool> {
    if !require_mode {
        return Some(plan);
    }
    match kind {
        DirectCliKind::Grok | DirectCliKind::Generic => None,
        DirectCliKind::Codex => Some(true),
        DirectCliKind::Antigravity | DirectCliKind::Claude => {
            Some(plan || permission != ApprovalMode::AcceptEdits)
        }
    }
}

fn run_cli_session(
    kind: DirectCliKind,
    launch: ExternalAgentLaunch,
    workspace: PathBuf,
    add_dirs: Vec<PathBuf>,
    mut model: Option<String>,
    mut effort: Option<String>,
    mut foreign_session_id: Option<String>,
    commands: std_mpsc::Receiver<SessionCommand>,
) {
    while let Ok(command) = commands.recv() {
        match command {
            SessionCommand::Prompt {
                text,
                permission,
                plan,
                require_mode,
                signals,
                cancel,
            } => {
                let Some(plan) = cli_plan_for_policy(kind, permission, plan, require_mode) else {
                    let _ = signals.blocking_send(AgentSignal::Finished(Err(
                        "This agent cannot confirm the managed approval policy.".to_string(),
                    )));
                    continue;
                };
                let req = CliTurnRequest {
                    kind,
                    program: launch.program.clone(),
                    base_args: launch.args.clone(),
                    env: launch.env.clone(),
                    workspace: workspace.clone(),
                    add_dirs: add_dirs.clone(),
                    prompt: text,
                    model: model.clone(),
                    effort: effort.clone(),
                    session_id: foreign_session_id.clone(),
                    permission,
                    plan,
                };
                let result =
                    run_cli_turn_blocking(&req, PROMPT_TIMEOUT, &cancel, |event| match event {
                        CliTurnEvent::SessionId(sid) => {
                            if valid_id(&sid) && foreign_session_id.as_deref() != Some(sid.as_str())
                            {
                                foreign_session_id = Some(sid.clone());
                                let _ = signals.blocking_send(AgentSignal::SessionId(sid));
                            }
                        }
                        CliTurnEvent::TextDelta(text) => {
                            let _ = signals.blocking_send(AgentSignal::Update(json!({
                                "sessionUpdate": "agent_message_chunk",
                                "content": { "type": "text", "text": text },
                            })));
                        }
                        CliTurnEvent::ToolStart { id, name, input } => {
                            let _ = signals.blocking_send(AgentSignal::Update(json!({
                                "sessionUpdate": "tool_call",
                                "toolCallId": id,
                                "title": name,
                                "kind": "other",
                                "status": "in_progress",
                                "rawInput": input,
                            })));
                        }
                        CliTurnEvent::ToolEnd { id, output, failed } => {
                            let _ = signals.blocking_send(AgentSignal::Update(json!({
                                "sessionUpdate": "tool_call_update",
                                "toolCallId": id,
                                "status": if failed { "failed" } else { "completed" },
                                "rawOutput": output,
                            })));
                        }
                        CliTurnEvent::Usage(_) | CliTurnEvent::Error(_) => {}
                    })
                    .map(|outcome| PromptReply {
                        stop_reason: outcome.stop_reason,
                        usage: outcome.usage,
                    });
                let _ = signals.blocking_send(AgentSignal::Finished(result));
            }
            SessionCommand::SetChoices { choices, reply } => {
                for (id, value) in choices {
                    match id {
                        "model" => model = Some(value),
                        "thought_level" => effort = Some(value),
                        _ => {}
                    }
                }
                let _ = reply.send(Ok(None));
            }
        }
    }
}

fn start_session_blocking(
    log_root: PathBuf,
    thread_id: String,
    workspace: PathBuf,
    add_dirs: Vec<PathBuf>,
    launch: ExternalAgentLaunch,
    executor: ExecutorRecord,
    login: Option<&'static str>,
    abandoned: CancellationToken,
) -> Result<SessionStart> {
    if let ExternalAgentTransport::DirectCli(kind) = launch.transport {
        let worker_id = format!("cli-{thread_id}");
        let initial_model = executor.model.clone();
        let initial_thought_level = executor.thought_level.clone();
        let persisted_session_id = executor
            .foreign_session_id
            .clone()
            .filter(|id| id != &worker_id && valid_id(id));
        let session_id = persisted_session_id
            .clone()
            .unwrap_or_else(|| worker_id.clone());
        let identity = AgentIdentity {
            name: launch.agent_name.clone(),
            version: "0".to_string(),
            protocol_version: 0,
            load_session: true,
            resume_session: true,
            capabilities: Default::default(),
            sign_in_methods: Vec::new(),
        };
        let (commands, receiver) = std_mpsc::channel();
        let agent_id = launch.agent_id.clone();
        let model = initial_model.clone();
        let effort = initial_thought_level.clone();
        std::thread::Builder::new()
            .name(format!("cli-{agent_id}"))
            .spawn(move || {
                run_cli_session(
                    kind,
                    launch,
                    workspace,
                    add_dirs,
                    model,
                    effort,
                    persisted_session_id,
                    receiver,
                );
            })
            .map_err(|error| anyhow!("starting the CLI agent session thread failed: {error}"))?;
        return Ok(SessionStart {
            session: ExternalSession {
                commands: parking_lot::Mutex::new(Some(commands)),
                canceller: None,
                host: None,
                worker_id,
            },
            identity,
            session_id,
            initial_model,
            initial_thought_level,
        });
    }
    let worker_id = format!("acp-{thread_id}");
    let (process, mut client) =
        AgentProcess::spawn(&log_root, worker_id.clone(), &workspace, &launch)?;
    client.abort_requests_on(Some(abandoned));
    let choices = executor_choices(&executor);
    let setup = (|| -> Result<(AgentIdentity, String, SessionOffer)> {
        let identity = client.initialize(SETUP_TIMEOUT)?;
        let (session_id, mut offer) = match executor.foreign_session_id.as_deref() {
            Some(session_id) => {
                let offer = client.reopen_session(
                    &identity,
                    session_id,
                    &workspace,
                    &add_dirs,
                    SETUP_TIMEOUT,
                )?;
                (session_id.to_string(), offer)
            }
            None => {
                let started =
                    client.new_session(&identity, &workspace, &add_dirs, SETUP_TIMEOUT)?;
                (started.session_id, started.offer)
            }
        };
        apply_choices(
            &mut client,
            &session_id,
            &mut offer,
            &choices,
            executor.require_offered_model,
        )?;
        Ok((identity, session_id, offer))
    })();
    let (identity, session_id, offer) = setup.map_err(|error| sign_in_or(error, &launch, login))?;
    let initial_model = executor.model.clone().or_else(|| {
        offer.control("model").and_then(|control| {
            control
                .current
                .as_deref()
                .filter(|value| control.offers(value))
                .map(str::to_owned)
        })
    });
    let initial_thought_level = executor.thought_level.clone().or_else(|| {
        offer.thought_level_control().and_then(|control| {
            control
                .current
                .as_deref()
                .filter(|value| control.offers(value))
                .map(str::to_owned)
        })
    });
    crate::fleet::agents::record_sign_in(&launch.agent_id, true);
    if !valid_id(&session_id) {
        bail!("{} named an invalid session id", launch.agent_name);
    }
    client.abort_requests_on(None);
    let canceller = client.canceller(&session_id);
    let (commands, receiver) = std_mpsc::channel();
    let session_for_thread = session_id.clone();
    let agent_id = launch.agent_id.clone();
    std::thread::Builder::new()
        .name(format!("acp-{agent_id}"))
        .spawn(move || run_session(client, session_for_thread, offer, launch, login, receiver))
        .map_err(|error| anyhow!("starting the agent session thread failed: {error}"))?;
    Ok(SessionStart {
        session: ExternalSession {
            commands: parking_lot::Mutex::new(Some(commands)),
            canceller: Some(canceller),
            host: Some(Arc::new(AcpHostStop(parking_lot::Mutex::new(
                process.release(),
            )))),
            worker_id,
        },
        identity,
        session_id,
        initial_model,
        initial_thought_level,
    })
}

fn probe_options_blocking(
    log_root: PathBuf,
    workspace: PathBuf,
    launch: ExternalAgentLaunch,
    login: Option<&'static str>,
    requested_model: Option<String>,
    abandoned: CancellationToken,
) -> Result<AgentOptions> {
    if matches!(launch.transport, ExternalAgentTransport::DirectCli(_)) {
        let identity = AgentIdentity {
            name: launch.agent_name.clone(),
            version: "0".to_string(),
            protocol_version: 0,
            load_session: true,
            resume_session: true,
            capabilities: Default::default(),
            sign_in_methods: Vec::new(),
        };
        return Ok(AgentOptions::new(
            &identity,
            &launch.agent_id,
            &workspace,
            SessionOffer::default(),
        ));
    }
    let worker_id = format!("acp-options-{}", runtime_record_id("probe"));
    let (mut process, mut client) = AgentProcess::spawn(&log_root, worker_id, &workspace, &launch)?;
    client.abort_requests_on(Some(abandoned));
    let probed = (|| -> Result<AgentOptions> {
        let identity = client.initialize(SETUP_TIMEOUT)?;
        let mut started = client.new_session(&identity, &workspace, &[], SETUP_TIMEOUT)?;
        let base_current_model = started
            .offer
            .control("model")
            .and_then(|control| control.current.clone());
        if let Some(model) = requested_model.as_deref()
            && let Some(control) = started.offer.control("model").cloned()
            && control.unavailable.is_none()
            && control.write.is_some()
            && control.offers(model)
            && control.current.as_deref() != Some(model)
            && let Ok(response) = client.apply_control_with_result(
                &started.session_id,
                &control,
                model,
                SETUP_TIMEOUT,
            )
        {
            started.offer.refresh_config_options(&response);
            if let Some(base) = base_current_model {
                set_choice_current(&mut started.offer, "model", base);
            }
        }
        Ok(AgentOptions::new(
            &identity,
            &launch.agent_id,
            &workspace,
            started.offer,
        ))
    })();
    drop(client);
    process.stop();
    let options = probed.map_err(|error| sign_in_or(error, &launch, login))?;
    crate::fleet::agents::record_sign_in(&launch.agent_id, true);
    Ok(options)
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ID_BYTES
        && value
            .chars()
            .all(|ch| !ch.is_control() && !ch.is_whitespace())
}

fn bounded_id(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|value| valid_id(value))
        .map(str::to_string)
}

fn label(value: Option<&Value>, fallback: &str) -> String {
    let text: String = value
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .chars()
        .filter(|ch| !ch.is_control() && !crate::session_manager::is_title_format_char(*ch))
        .take(MAX_LABEL_CHARS)
        .collect();
    let text = text.trim();
    if text.is_empty() {
        fallback.to_string()
    } else {
        text.to_string()
    }
}

fn clean_text(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            (!ch.is_control() || matches!(ch, '\n' | '\t'))
                && !crate::session_manager::is_title_format_char(*ch)
        })
        .collect()
}

const TRUNCATED_MARKER: &str = "\n[truncated]";

fn push_bounded(detail: &mut String, text: &str) {
    let _ = push_bounded_delta(detail, text);
}

fn push_bounded_delta(detail: &mut String, text: &str) -> Option<String> {
    if detail.len() >= MAX_DETAIL_BYTES || detail.ends_with(TRUNCATED_MARKER) {
        return None;
    }
    let room = MAX_DETAIL_BYTES - detail.len();
    if text.len() <= room {
        if text.is_empty() {
            return None;
        }
        detail.push_str(text);
        return Some(text.to_string());
    }
    let max_body = MAX_DETAIL_BYTES.saturating_sub(TRUNCATED_MARKER.len());
    if detail.len() > max_body {
        let mut keep = max_body;
        while !detail.is_char_boundary(keep) {
            keep -= 1;
        }
        detail.truncate(keep);
        detail.push_str(TRUNCATED_MARKER);
        Some(TRUNCATED_MARKER.to_string())
    } else {
        let before = detail.len();
        let mut cut = max_body - detail.len();
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        detail.push_str(&text[..cut]);
        detail.push_str(TRUNCATED_MARKER);
        Some(detail[before..].to_string())
    }
}

struct CappedByteCount {
    bytes: usize,
}

impl std::io::Write for CappedByteCount {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.bytes = self.bytes.saturating_add(buf.len());
        if self.bytes > MAX_INPUT_BYTES {
            return Err(std::io::Error::other("over cap"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn bounded_json(value: Option<&Value>) -> Option<Value> {
    let value = value.filter(|value| !value.is_null())?;
    let mut counter = CappedByteCount { bytes: 0 };
    if serde_json::to_writer(&mut counter, value).is_ok() {
        let mut value = value.clone();
        crate::tools::web::consent::strip_consent_marker(&mut value);
        Some(value)
    } else {
        Some(Value::String(format!(
            "[more than {MAX_INPUT_BYTES} bytes of tool input omitted]"
        )))
    }
}

fn tool_kind(update: &Value) -> &'static str {
    match update
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("other")
    {
        "read" => "read",
        "edit" => "edit",
        "delete" => "delete",
        "move" => "move",
        "search" => "search",
        "execute" => "execute",
        "think" => "think",
        "fetch" => "fetch",
        "switch_mode" => "switch_mode",
        _ => "other",
    }
}

fn item_kind_for_tool(kind: &str) -> TurnItemKind {
    match kind {
        "execute" => TurnItemKind::CommandExecution,
        "edit" | "delete" | "move" => TurnItemKind::FileChange,
        "switch_mode" => TurnItemKind::Status,
        _ => TurnItemKind::ToolCall,
    }
}

fn tool_status(update: &Value) -> Option<TurnItemLifecycleStatus> {
    match update.get("status").and_then(Value::as_str)? {
        "pending" => Some(TurnItemLifecycleStatus::Queued),
        "in_progress" => Some(TurnItemLifecycleStatus::InProgress),
        "completed" => Some(TurnItemLifecycleStatus::Completed),
        "failed" => Some(TurnItemLifecycleStatus::Failed),
        _ => None,
    }
}

fn location_entries(update: &Value) -> Vec<Value> {
    update
        .get("locations")
        .and_then(Value::as_array)
        .map(|locations| {
            locations
                .iter()
                .take(MAX_LOCATIONS)
                .filter_map(|location| {
                    let path = location.get("path").and_then(Value::as_str)?;
                    if path.len() > 4096 || path.chars().any(char::is_control) {
                        return None;
                    }
                    let mut entry = json!({ "path": path });
                    if let Some(line) = location
                        .get("line")
                        .and_then(Value::as_u64)
                        .filter(|line| (1..=u64::from(u32::MAX)).contains(line))
                    {
                        entry["line"] = json!(line);
                    }
                    Some(entry)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn locations(update: &Value) -> Vec<String> {
    location_entries(update)
        .iter()
        .filter_map(|entry| {
            entry
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect()
}

fn content_text(content: Option<&Value>) -> String {
    let mut out = String::new();
    let Some(blocks) = content.and_then(Value::as_array) else {
        return out;
    };
    for block in blocks.iter().take(64) {
        match block.get("type").and_then(Value::as_str) {
            Some("content") => {
                if let Some(text) = block.pointer("/content/text").and_then(Value::as_str) {
                    push_bounded(&mut out, &clean_text(text));
                    out.push('\n');
                }
            }
            Some("diff") => {
                let path = label(block.get("path"), "file");
                push_bounded(&mut out, &format!("Changed {path}\n"));
            }
            Some("terminal") => push_bounded(&mut out, "Terminal output\n"),
            _ => {}
        }
    }
    out
}

fn chunk_text(update: &Value) -> Option<String> {
    update
        .pointer("/content/text")
        .and_then(Value::as_str)
        .map(clean_text)
        .filter(|text| !text.is_empty())
}

#[derive(Clone, Default)]
struct AnnouncedCall {
    title: Option<String>,
    kind: Option<&'static str>,
    input: Option<Value>,
    locations: Option<Vec<String>>,
}

impl AnnouncedCall {
    fn absorb(&mut self, update: &Value) {
        let title = label(update.get("title"), "");
        if !title.is_empty() {
            self.title = Some(title);
        }
        if update.get("kind").is_some_and(|kind| !kind.is_null()) {
            self.kind = Some(tool_kind(update));
        }
        if let Some(input) = bounded_json(update.get("rawInput")) {
            self.input = Some(input);
        }
        if update.get("locations").is_some_and(Value::is_array) {
            self.locations = Some(locations(update));
        }
    }
}

#[derive(Default)]
struct AnnouncedCalls(VecDeque<(String, AnnouncedCall)>);

impl AnnouncedCalls {
    fn get(&self, call_id: &str) -> Option<&AnnouncedCall> {
        self.0
            .iter()
            .find(|(id, _)| id == call_id)
            .map(|(_, call)| call)
    }

    fn note(&mut self, call_id: &str, update: &Value) {
        let at = self.0.iter().position(|(id, _)| id == call_id);
        if matches!(
            tool_status(update),
            Some(TurnItemLifecycleStatus::Completed | TurnItemLifecycleStatus::Failed)
        ) {
            if let Some(at) = at {
                self.0.remove(at);
            }
            return;
        }
        let at = at.unwrap_or_else(|| {
            if self.0.len() >= MAX_TOOL_ITEMS_PER_TURN {
                self.0.pop_front();
            }
            self.0
                .push_back((call_id.to_string(), AnnouncedCall::default()));
            self.0.len() - 1
        });
        self.0[at].1.absorb(update);
    }
}

#[derive(Default)]
pub(in crate::runtime_threads) struct ExternalProjection {
    message: Option<TurnItemRecord>,
    reasoning: Option<TurnItemRecord>,
    tools: HashMap<String, TurnItemRecord>,
    tool_items: usize,
    calls: AnnouncedCalls,
    plan: Option<TurnItemRecord>,
    title: Option<String>,
    failure: Option<String>,
    context: Option<(Option<u64>, Option<u64>)>,
    tokens: Option<AgentTokenUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PermissionOption {
    id: String,
    name: String,
    kind: String,
}

fn permission_options(params: &Value) -> Vec<PermissionOption> {
    params
        .get("options")
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .take(MAX_OPTIONS)
                .filter_map(|option| {
                    let id = bounded_id(option.get("optionId"))?;
                    let kind =
                        match option.get("kind").and_then(Value::as_str)? {
                            kind @ ("allow_once" | "allow_always" | "reject_once"
                            | "reject_always") => kind.to_string(),
                            _ => return None,
                        };
                    Some(PermissionOption {
                        id,
                        name: label(option.get("name"), &kind),
                        kind,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn pick(options: &[PermissionOption], preferred: &[&str]) -> PermissionAnswer {
    preferred
        .iter()
        .find_map(|kind| options.iter().find(|option| option.kind == *kind))
        .map_or(PermissionAnswer::Cancelled, |option| {
            PermissionAnswer::Selected(option.id.clone())
        })
}

fn answer_for(
    decision: ExternalApprovalDecision,
    options: &[PermissionOption],
) -> PermissionAnswer {
    match decision {
        ExternalApprovalDecision::Allow { remember: true } => {
            pick(options, &["allow_always", "allow_once"])
        }
        ExternalApprovalDecision::Allow { remember: false } => pick(options, &["allow_once"]),
        ExternalApprovalDecision::Deny { remember: true } => {
            pick(options, &["reject_always", "reject_once"])
        }
        ExternalApprovalDecision::Deny { remember: false } => pick(options, &["reject_once"]),
    }
}

async fn posture_answer(
    thread: &ThreadRecord,
    permission: ApprovalMode,
    plan_mode: bool,
    kind: &str,
    paths: &[String],
    options: &[PermissionOption],
) -> Option<(bool, PermissionAnswer)> {
    if plan_mode || permission == ApprovalMode::Never {
        return Some((false, pick(options, &["reject_once", "reject_always"])));
    }
    if permission == ApprovalMode::Bypass {
        return Some((true, pick(options, &["allow_once", "allow_always"])));
    }
    if permission == ApprovalMode::AcceptEdits
        && matches!(kind, "edit" | "delete" | "move")
        && !paths.is_empty()
        && inside_roots(thread, paths).await
    {
        return Some((true, pick(options, &["allow_once"])));
    }
    None
}

async fn resolved_location(path: &Path) -> Option<PathBuf> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let root = path.ancestors().last()?;
        match resolve_path_target(path.to_str()?, root)? {
            PathTarget::Location { path, .. } => Some(path),
            PathTarget::Unresolvable => None,
        }
    })
    .await
    .ok()
    .flatten()
}

async fn inside_roots(thread: &ThreadRecord, paths: &[String]) -> bool {
    let mut roots = Vec::new();
    for root in std::iter::once(&thread.workspace).chain(thread.add_dirs.iter()) {
        if let Some(root) = resolved_location(root).await {
            roots.push(root);
        }
    }
    if roots.is_empty() {
        return false;
    }
    for path in paths {
        let path = Path::new(path);
        if !path.is_absolute()
            || path
                .components()
                .any(|component| matches!(component, Component::ParentDir))
        {
            return false;
        }
        let Some(resolved) = resolved_location(path).await else {
            return false;
        };
        if !roots.iter().any(|root| resolved.starts_with(root)) {
            return false;
        }
    }
    true
}

fn new_item(
    turn_id: &str,
    kind: TurnItemKind,
    summary: String,
    detail: String,
    metadata: Option<Value>,
) -> TurnItemRecord {
    TurnItemRecord {
        schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
        id: runtime_record_id("item"),
        turn_id: turn_id.to_string(),
        kind,
        status: TurnItemLifecycleStatus::InProgress,
        summary,
        detail: Some(detail),
        metadata,
        artifact_refs: Vec::new(),
        artifacts: Vec::new(),
        started_at: Some(Utc::now()),
        ended_at: None,
    }
}

impl RuntimeThreadManager {
    pub(super) async fn external_session(
        &self,
        thread: &ThreadRecord,
    ) -> Result<Arc<ExternalSession>> {
        if let Some(state) = self.active.lock().await.external.get(&thread.id) {
            return Ok(Arc::clone(&state.session));
        }
        let loading = Arc::clone(&self.engine_load).lock_owned().await;
        if let Some(state) = self.active.lock().await.external.get(&thread.id) {
            return Ok(Arc::clone(&state.session));
        }
        self.ensure_accepting_execution()?;
        let current_thread = self.store.load_thread(&thread.id)?;
        let executor = current_thread
            .executor
            .clone()
            .ok_or_else(|| anyhow!("thread {} has no external executor", thread.id))?;
        executor.validate()?;
        let (default_name, login) = crate::fleet::agents::agent_meta(&executor.agent_id)
            .ok_or_else(|| anyhow!("No external agent is named `{}`.", executor.agent_id))?;
        let preferred_transport = executor
            .transport
            .as_deref()
            .or_else(|| (executor.kind == EXECUTOR_KIND_CLI).then_some(EXECUTOR_TRANSPORT_CLI));
        let launch = match preferred_transport {
            Some(transport) => {
                crate::fleet::agents::launch_with_transport(&executor.agent_id, Some(transport))
                    .await?
            }
            None => crate::fleet::agents::launch(&executor.agent_id).await?,
        };
        let resolved_transport = launch.transport.as_str().to_string();
        let log_root = self
            .session_store_binding()
            .data_dir
            .join("external-agents");
        tokio::fs::create_dir_all(&log_root)
            .await
            .context("creating the external agent log directory failed")?;
        let thread_id = current_thread.id.clone();
        let workspace = current_thread.workspace.clone();
        let add_dirs = current_thread.add_dirs.clone();
        let starting = executor.clone();
        let abandoned = self.cancel_token.child_token();
        let _abandon = abandoned.clone().drop_guard();
        let (started, _loading) = tokio::task::spawn_blocking(move || {
            let started = start_session_blocking(
                log_root, thread_id, workspace, add_dirs, launch, starting, login, abandoned,
            );
            (started, loading)
        })
        .await
        .context("external agent start worker failed")?;
        let SessionStart {
            session,
            identity,
            session_id,
            initial_model,
            initial_thought_level,
        } = started?;
        self.ensure_accepting_execution()?;
        let session = Arc::new(session);
        let store = self.store.clone();
        let persisted_thread = thread.id.clone();
        let agent_name = label(Some(&Value::String(identity.name.clone())), &default_name);
        let agent_version = label(Some(&Value::String(identity.version.clone())), "0");
        let effective_model = executor.model.clone().or_else(|| initial_model.clone());
        let effective_thought_level = executor
            .thought_level
            .clone()
            .or_else(|| initial_thought_level.clone());
        let started_payload = json!({
            "agent_id": executor.agent_id,
            "agent_name": agent_name,
            "agent_version": agent_version,
            "transport": resolved_transport,
            "protocol_version": identity.protocol_version,
            "foreign_session_id": session_id,
            "model": effective_model,
            "thought_level": effective_thought_level,
            "reopened": executor.foreign_session_id.is_some(),
        });
        let persisted = tokio::task::spawn_blocking(move || {
            let _thread_mutation = store.thread_mutation.lock();
            let mut current = store.load_thread(&persisted_thread)?;
            let record = current
                .executor
                .as_mut()
                .ok_or_else(|| anyhow!("thread executor changed while its agent started"))?;
            record.transport = Some(resolved_transport);
            record.agent_name = Some(agent_name);
            record.agent_version = Some(agent_version);
            record.protocol_version = Some(identity.protocol_version);
            record.foreign_session_id = Some(session_id);
            if record.model.is_none()
                && let Some(model) = initial_model
            {
                current.model = model.clone();
                record.model = Some(model);
            }
            if record.thought_level.is_none()
                && let Some(thought_level) = initial_thought_level
            {
                record.thought_level = Some(thought_level);
            }
            current.updated_at = Utc::now();
            store.save_thread(&current)
        })
        .await
        .context("external agent record worker failed")?;
        if let Err(error) = persisted {
            let stopping = Arc::clone(&session);
            let _ = tokio::task::spawn_blocking(move || stopping.stop_blocking()).await;
            return Err(error);
        }
        self.active.lock().await.external.insert(
            thread.id.clone(),
            ExternalThreadState {
                session: Arc::clone(&session),
                active_turn: None,
                updating_model: false,
            },
        );
        self.emit_event(&thread.id, None, None, "executor.started", started_payload)
            .await?;
        Ok(session)
    }

    pub async fn external_agent_options(&self, agent_id: &str, cwd: &Path) -> Result<AgentOptions> {
        self.external_agent_options_for_model(agent_id, cwd, None)
            .await
    }

    pub async fn external_agent_options_for_model(
        &self,
        agent_id: &str,
        cwd: &Path,
        model: Option<&str>,
    ) -> Result<AgentOptions> {
        self.external_agent_options_for_model_with_transport(agent_id, cwd, model, None)
            .await
    }

    pub async fn external_agent_options_for_model_with_transport(
        &self,
        agent_id: &str,
        cwd: &Path,
        model: Option<&str>,
        transport: Option<&str>,
    ) -> Result<AgentOptions> {
        self.ensure_accepting_execution()?;
        let (_, login) = crate::fleet::agents::agent_meta(agent_id).ok_or_else(|| {
            crate::fleet::agents::ExecutorUnavailable::new(
                crate::fleet::agents::ExecutorUnavailable::UNKNOWN_AGENT,
                format!("No external agent is named `{agent_id}`."),
            )
        })?;
        let requested_model = model
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let workspace = tokio::fs::canonicalize(cwd)
            .await
            .map_err(|error| anyhow!("cwd {} is unavailable: {error}", cwd.display()))?;
        anyhow::ensure!(
            tokio::fs::metadata(&workspace)
                .await
                .is_ok_and(|metadata| metadata.is_dir()),
            "cwd {} is not a directory",
            workspace.display()
        );
        let launch = match transport {
            Some(transport) => {
                crate::fleet::agents::launch_with_transport(agent_id, Some(transport)).await?
            }
            None => crate::fleet::agents::launch(agent_id).await?,
        };
        let log_root = self
            .session_store_binding()
            .data_dir
            .join("external-agents");
        tokio::fs::create_dir_all(&log_root)
            .await
            .context("creating the external agent log directory failed")?;
        let abandoned = self.cancel_token.child_token();
        let _abandon = abandoned.clone().drop_guard();
        let permit = tokio::select! {
            permit = Arc::clone(&OPTIONS_PROBES).acquire_owned() => permit?,
            () = abandoned.cancelled() => bail!("Runtime is shutting down; execution admission is closed"),
        };
        self.ensure_accepting_execution()?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            probe_options_blocking(
                log_root,
                workspace,
                launch,
                login,
                requested_model,
                abandoned,
            )
        })
        .await
        .context("external agent options worker failed")?
    }

    pub(super) async fn external_thread_loaded(&self, thread_id: &str) -> bool {
        self.active.lock().await.external.contains_key(thread_id)
    }

    #[cfg(test)]
    pub(crate) async fn external_turn_is_active(&self, thread_id: &str) -> bool {
        self.active
            .lock()
            .await
            .external
            .get(thread_id)
            .is_some_and(|state| state.active_turn.is_some())
    }

    pub async fn stop_external_agent(&self, thread_id: &str) -> Result<bool> {
        let removed = {
            let mut active = self.active.lock().await;
            if active
                .external
                .get(thread_id)
                .is_some_and(|state| state.active_turn.is_some() || state.updating_model)
            {
                bail!("thread {thread_id} has an active turn; stop the turn first");
            }
            active.external.remove(thread_id)
        };
        let Some(state) = removed else {
            return Ok(false);
        };
        tokio::task::spawn_blocking(move || state.session.stop_blocking())
            .await
            .context("external agent stop worker failed")??;
        self.emit_event(
            thread_id,
            None,
            None,
            "executor.stopped",
            json!({ "reason": "stopped" }),
        )
        .await?;
        Ok(true)
    }

    pub(super) async fn stop_all_external_sessions(&self) -> Result<()> {
        let sessions = {
            let mut active = self.active.lock().await;
            active
                .external
                .iter_mut()
                .map(|(id, state)| {
                    if let Some(turn) = state.active_turn.as_mut() {
                        turn.interrupt_requested = true;
                        turn.cancel.cancel();
                        turn.killed = true;
                    }
                    (id.clone(), Arc::clone(&state.session))
                })
                .collect::<Vec<_>>()
        };
        self.pending_approvals
            .lock()
            .retain(|_, entry| !sessions.iter().any(|(id, _)| id == &entry.thread_id));
        let mut failure = None;
        for (_, session) in sessions {
            if let Err(error) = tokio::task::spawn_blocking(move || session.stop_blocking())
                .await
                .context("external agent stop worker failed")
                .and_then(|result| result)
            {
                failure = Some(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    pub(super) async fn start_external_turn(
        &self,
        mut thread: ThreadRecord,
        mut req: StartTurnRequest,
        input_source: &RuntimeTurnInputSource,
        reserved_turn_id: Option<&str>,
        mut prompt: String,
        held_to_ask: ask_ceiling::HeldTurn,
    ) -> Result<(TurnRecord, bool)> {
        anyhow::ensure!(
            matches!(input_source, RuntimeTurnInputSource::ExternalUser),
            "this kind of turn is not available in a session with another agent"
        );
        if !req.images.is_empty() {
            return Err(refuse(
                refusal::UNSUPPORTED_CONTROL,
                "Image inputs are not available in a session with another agent.",
            ));
        }
        if !req.dynamic_tools.is_empty() {
            return Err(refuse(
                refusal::UNSUPPORTED_CONTROL,
                "Dynamic tools are not available in a session with another agent.",
            ));
        }
        if req.model.is_some()
            || req.reasoning_effort.is_some()
            || req.max_output_tokens.is_some()
            || req.model_provider.is_some()
            || req.model_provider_id.is_some()
            || req.account_model_owner.is_some()
        {
            return Err(refuse(
                refusal::UNSUPPORTED_CONTROL,
                "A session with another agent keeps its saved agent model; per-turn model, reasoning, output and provider controls are unavailable.",
            ));
        }
        if req.allowed_tools.is_some() {
            return Err(refuse(
                refusal::UNSUPPORTED_CONTROL,
                "A session with another agent uses that agent's own tools; tool allowlists are unavailable.",
            ));
        }
        if req.environment_id.is_some() {
            return Err(crate::fleet::agents::ExecutorUnavailable::new(
                crate::fleet::agents::ExecutorUnavailable::ENVIRONMENT_NOT_SUPPORTED,
                "This build cannot move an external agent turn to another environment.",
            )
            .into());
        }
        let executor = thread
            .executor
            .clone()
            .ok_or_else(|| anyhow!("thread {} has no external executor", thread.id))?;
        executor.validate()?;
        let policy = requested_policy(&thread, &req)?;
        let operation = match req.operation_key.as_deref() {
            Some(operation_key) => {
                validate_runtime_turn_operation_key(operation_key)?;
                let fingerprint = codewhale_runtime::hashing::sha256_hex(
                    codewhale_runtime::hashing::canonical_json(&json!({
                        "domain": "codewhale:external-agent-turn:v1",
                        "agent_id": executor.agent_id,
                        "prompt": prompt,
                        "input_summary": req.input_summary,
                        "permission": policy.permission_wire(),
                        "mode": policy.mode.as_setting(),
                    }))
                    .as_bytes(),
                );
                let prepared = self.prepare_runtime_turn_operation(
                    &thread.id,
                    Some(operation_key),
                    fingerprint,
                    reserved_turn_id,
                )?;
                if let Some(prepared) = prepared.as_ref() {
                    let manager = self.clone();
                    let prepared = prepared.clone();
                    if let Some(original) = tokio::task::spawn_blocking(move || {
                        manager.replay_turn_for_operation(&prepared)
                    })
                    .await
                    .context("external operation replay worker failed")??
                    {
                        return Ok((original, true));
                    }
                }
                prepared
            }
            None => None,
        };
        let (held, require_mode) = self.hold_external_policy(policy).await?;
        held.check_unattended(thread.origin, policy)?;
        let policy = held.policy;
        if take_user_command(&mut req, &mut prompt)?.is_some() {
            return Err(refuse(
                refusal::UNSUPPORTED_CONTROL,
                "A session with another agent uses that agent's own tools; a command that limits tools is unavailable.",
            ));
        }

        let now = Utc::now();
        let turn_id = operation
            .as_ref()
            .map(|operation| operation.binding.turn_id.clone())
            .unwrap_or_else(|| runtime_record_id("turn"));
        let input_summary = req
            .input_summary
            .clone()
            .unwrap_or_else(|| summarize_text(&prompt, SUMMARY_LIMIT));
        let user_item = TurnItemRecord {
            schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
            id: runtime_record_id("item"),
            turn_id: turn_id.clone(),
            kind: TurnItemKind::UserMessage,
            status: TurnItemLifecycleStatus::Completed,
            summary: input_summary.clone(),
            detail: input_source.item_detail(&prompt),
            metadata: None,
            artifact_refs: Vec::new(),
            artifacts: Vec::new(),
            started_at: Some(now),
            ended_at: Some(now),
        };
        let mut turn = TurnRecord {
            imported_history: false,
            source_usage_origin_turn_id: None,
            source_accounting: false,
            source_usage_records: Default::default(),
            prefix_checkpoint: None,
            decision_receipts: Vec::new(),
            max_output_tokens: None,
            schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
            id: turn_id.clone(),
            thread_id: thread.id.clone(),
            status: RuntimeTurnStatus::InProgress,
            input_summary,
            created_at: now,
            started_at: Some(now),
            ended_at: None,
            duration_ms: None,
            usage: None,
            routing_settlement: false,
            effective_route_usage: None,
            permission_posture: Some(policy.permission_wire().to_string()),
            mode: Some(policy.mode.as_setting().to_string()),
            effective_provider: None,
            effective_provider_id: None,
            effective_openrouter_vendor: None,
            effective_billing_surface: None,
            effective_endpoint_fingerprint: None,
            effective_provider_live_pricing: None,
            effective_billing_mode: None,
            effective_dispatched_at: None,
            effective_model: executor.model.clone(),
            routed_usage: Vec::new(),
            routed_usage_drop_records: Vec::new(),
            routed_usage_source_ids: Vec::new(),
            routed_usage_dropped_records: 0,
            model_request_diagnostics: None,
            prepared_mcp_tools: None,
            operation_activity: None,
            error: None,
            item_ids: vec![user_item.id.clone()],
            steer_count: 0,
            agent_mail_message_id: None,
            input_source: Some(input_source.turn_source_label().to_string()),
            artifacts: Vec::new(),
            workspace: None,
            workspace_snapshots: Vec::new(),
            delegated_writes: Vec::new(),
        };
        self.wait_for_stopping_turn_to_settle(&thread.id).await;
        let mut projection = self.reconciled_projection(&thread.id).await?;
        let mut active = self.active.lock().await;
        if !active.external.contains_key(&thread.id) {
            drop(active);
            drop(projection);
            self.external_session(&thread).await?;
            if turn.effective_model.is_none()
                && let Ok(refreshed) = self.store.load_thread(&thread.id)
            {
                turn.effective_model = refreshed.executor.and_then(|record| record.model);
            }
            self.wait_for_stopping_turn_to_settle(&thread.id).await;
            projection = self.reconciled_projection(&thread.id).await?;
            active = self.active.lock().await;
        }
        let Some(state) = active.external.get_mut(&thread.id) else {
            bail!("the agent session ended before the turn could start");
        };
        let session = Arc::clone(&state.session);
        if state.active_turn.is_some() || state.updating_model {
            let mut active_persisted = state
                .active_turn
                .as_ref()
                .map(|active_turn| active_turn.persisted.clone());
            drop(active);
            drop(projection);
            if let Some(operation) = operation.as_ref() {
                if let Some(persisted) = active_persisted.as_mut() {
                    let _ = persisted.wait_for(|done| *done).await;
                }
                let manager = self.clone();
                let operation = operation.clone();
                if let Some(original) = tokio::task::spawn_blocking(move || {
                    manager.replay_turn_for_operation(&operation)
                })
                .await
                .context("external operation replay worker failed")??
                {
                    return Ok((original, true));
                }
            }
            bail!("Thread already has an active turn");
        }
        let cancel = self.cancel_token.child_token();
        let (persisted_tx, persisted_rx) = watch::channel(false);
        state.active_turn = Some(ExternalActiveTurn {
            turn_id: turn_id.clone(),
            interrupt_requested: false,
            killed: false,
            cancel: cancel.clone(),
            persisted: persisted_rx,
        });
        active.record_ask_ceiling(&thread.id, held_to_ask);
        thread.automatic_turns_ask |= held_to_ask.ask;
        let manager = self.clone();
        let plan_mode = policy.mode == codewhale_config::AppMode::Plan;
        let permission = policy.permission;
        let (accepted, acceptance) = oneshot::channel();
        let worker = tokio::spawn(async move {
            let persisting = manager.clone();
            let persisted_thread = thread.clone();
            let persisted_turn = turn.clone();
            let persisted_item = user_item.clone();
            let persisted = tokio::task::spawn_blocking(move || {
                let store = &persisting.store;
                let persisted = (|| -> Result<()> {
                    if let Some(operation) = operation.as_ref() {
                        store.save_turn_operation_binding(&operation.binding)?;
                    }
                    store.save_item(&persisted_item)?;
                    store.save_turn(&persisted_turn)?;
                    let _thread_mutation = store.thread_mutation.lock();
                    let mut current = store.load_thread(&persisted_thread.id)?;
                    anyhow::ensure!(
                        current.executor.as_ref().map(|record| &record.agent_id)
                            == persisted_thread
                                .executor
                                .as_ref()
                                .map(|record| &record.agent_id),
                        "Thread executor changed while preparing the turn; retry"
                    );
                    current.latest_turn_id = Some(persisted_turn.id.clone());
                    current.automatic_turns_ask |= persisted_thread.automatic_turns_ask;
                    current.updated_at = now;
                    store.save_thread(&current)
                })();
                if let Err(error) = persisted {
                    let cleanup = persisting.cleanup_unaccepted_turn_records(
                        &persisted_turn.id,
                        Some(&persisted_item.id),
                        operation
                            .as_ref()
                            .map(|operation| operation.binding.operation_key_fingerprint.as_str()),
                    );
                    return match cleanup {
                        Ok(()) => Err(anyhow!("Failed to persist turn: {error}")),
                        Err(cleanup) => Err(anyhow!(
                            "Failed to persist turn: {error}; cleanup also failed: {cleanup}"
                        )),
                    };
                }
                Ok(())
            })
            .await
            .context("external turn persistence worker failed")
            .and_then(|result| result);
            let _ = persisted_tx.send(true);
            if let Err(error) = persisted {
                if let Some(state) = manager.active.lock().await.external.get_mut(&thread.id) {
                    state.active_turn = None;
                }
                let _ = accepted.send(Err(error.to_string()));
                return;
            }
            manager
                .emit_claimed_turn_started(
                    &turn,
                    Some(&user_item),
                    ClaimedTurnKind::Message {
                        structured_review: false,
                        narrowing: crate::core::engine::TurnNarrowing::Inherit,
                    },
                )
                .await;
            let (signals, receiver) = mpsc::channel(16);
            let sent = session.send(SessionCommand::Prompt {
                text: prompt,
                permission,
                plan: plan_mode,
                require_mode,
                signals: signals.clone(),
                cancel,
            });
            if let Err(error) = sent {
                let _ = signals
                    .send(AgentSignal::Finished(Err(error.to_string())))
                    .await;
            }
            drop(signals);
            let _ = accepted.send(Ok(turn));
            manager
                .drive_external_turn(thread, turn_id, permission, plan_mode, receiver)
                .await;
        });
        self.track_receipt_worker(worker);
        drop(active);
        drop(projection);
        let turn = acceptance
            .await
            .context("external turn worker ended before acceptance")?
            .map_err(anyhow::Error::msg)?;
        self.announce_held_policy(&turn, &held).await;
        Ok((turn, false))
    }

    async fn drive_external_turn(
        self,
        thread: ThreadRecord,
        turn_id: String,
        permission: ApprovalMode,
        plan_mode: bool,
        mut receiver: mpsc::Receiver<AgentSignal>,
    ) {
        let mut projection = ExternalProjection::default();
        let outcome = loop {
            match receiver.recv().await {
                Some(AgentSignal::Update(update)) => {
                    if projection.failure.is_none()
                        && let Err(error) = self
                            .apply_external_update(&thread, &turn_id, &mut projection, &update)
                            .await
                    {
                        projection.failure =
                            Some(format!("Recording the agent's update failed: {error}"));
                        let session = self
                            .active
                            .lock()
                            .await
                            .external
                            .get(&thread.id)
                            .map(|state| Arc::clone(&state.session));
                        if let Some(session) = session {
                            let _ =
                                tokio::task::spawn_blocking(move || session.stop_blocking()).await;
                        }
                    }
                }
                Some(AgentSignal::SessionId(session_id)) => {
                    let store = self.store.clone();
                    let persisted_thread = thread.id.clone();
                    let _ = tokio::task::spawn_blocking(move || -> Result<()> {
                        let _thread_mutation = store.thread_mutation.lock();
                        let mut current = store.load_thread(&persisted_thread)?;
                        if let Some(record) = current.executor.as_mut() {
                            record.foreign_session_id = Some(session_id);
                            current.updated_at = Utc::now();
                            store.save_thread(&current)?;
                        }
                        Ok(())
                    })
                    .await;
                }
                Some(AgentSignal::Permission { params, reply }) => {
                    let answer = if projection.failure.is_some() {
                        PermissionAnswer::Cancelled
                    } else {
                        self.bridge_external_permission(
                            &thread,
                            &turn_id,
                            permission,
                            plan_mode,
                            &projection.calls,
                            &params,
                        )
                        .await
                    };
                    let _ = reply.send(answer);
                }
                Some(AgentSignal::Posture(posture)) => {
                    if let Err(error) = self
                        .emit_event(
                            &thread.id,
                            Some(&turn_id),
                            None,
                            "turn.agent_posture",
                            posture,
                        )
                        .await
                    {
                        tracing::warn!(thread_id = %thread.id, turn_id = %turn_id, %error, "recording an external agent's posture failed");
                    }
                }
                Some(AgentSignal::Finished(result)) => {
                    break result.map(|reply| {
                        projection.tokens = reply.usage;
                        reply.stop_reason
                    });
                }
                None => break Err("the agent session ended".to_string()),
            }
        };
        if let Err(error) = self
            .emit_agent_usage(&thread.id, &turn_id, &projection)
            .await
        {
            tracing::warn!(thread_id = %thread.id, turn_id = %turn_id, %error, "recording an external agent's usage failed");
        }
        if let Err(error) = self
            .settle_external_turn(&thread, &turn_id, projection, outcome)
            .await
        {
            tracing::warn!(thread_id = %thread.id, turn_id = %turn_id, %error, "settling an external agent turn failed");
        }
    }

    async fn emit_agent_usage(
        &self,
        thread_id: &str,
        turn_id: &str,
        projection: &ExternalProjection,
    ) -> Result<()> {
        let tokens = projection
            .tokens
            .as_ref()
            .filter(|tokens| !tokens.is_empty());
        let reported = tokens.is_some() || projection.context.is_some();
        let payload = json!({
            "kind": "turn_total",
            "source": if reported { "agent reported" } else { "none" },
            "tokens": tokens.map_or_else(|| json!("unknown"), |tokens| json!(tokens)),
            "context": projection.context.map_or_else(
                || json!("unknown"),
                |(used, size)| json!({ "used": used, "size": size }),
            ),
            "cost": "unknown",
        });
        self.emit_event(thread_id, Some(turn_id), None, "turn.agent_usage", payload)
            .await?;
        Ok(())
    }

    async fn open_external_item(
        &self,
        thread_id: &str,
        turn_id: &str,
        item: &TurnItemRecord,
        tool: Option<Value>,
    ) -> Result<()> {
        self.save_streaming_item(item).await?;
        let manager = self.clone();
        let attached_turn = turn_id.to_string();
        let attached_item = item.id.clone();
        tokio::task::spawn_blocking(move || {
            manager.attach_item_to_turn(&attached_turn, &attached_item)
        })
        .await
        .context("external item attachment worker failed")??;
        let mut payload = json!({ "item": item });
        if let Some(tool) = tool {
            payload["tool"] = tool;
        }
        self.emit_event(
            thread_id,
            Some(turn_id),
            Some(&item.id),
            "item.started",
            payload,
        )
        .await?;
        Ok(())
    }

    async fn stream_external_chunk(
        &self,
        thread_id: &str,
        turn_id: &str,
        projection: &mut ExternalProjection,
        reasoning: bool,
        text: &str,
    ) -> Result<()> {
        let (kind, delta_kind) = if reasoning {
            (TurnItemKind::AgentReasoning, "agent_reasoning")
        } else {
            (TurnItemKind::AgentMessage, "agent_message")
        };
        let (slot, other) = if reasoning {
            (&mut projection.reasoning, &mut projection.message)
        } else {
            (&mut projection.message, &mut projection.reasoning)
        };
        self.close_streaming_item(
            thread_id,
            turn_id,
            other,
            TurnItemLifecycleStatus::Completed,
        )
        .await?;
        if slot.is_none() {
            let item = new_item(turn_id, kind, String::new(), String::new(), None);
            self.open_external_item(thread_id, turn_id, &item, None)
                .await?;
            *slot = Some(item);
        }
        let Some(item) = slot.as_mut() else {
            return Ok(());
        };
        let detail = item.detail.get_or_insert_default();
        let Some(delta) = push_bounded_delta(detail, text) else {
            return Ok(());
        };
        item.summary = summarize_text(detail, SUMMARY_LIMIT);
        let projection_lock = self.projection_lock(thread_id);
        let _projection = projection_lock.lock().await;
        self.save_streaming_item(item).await?;
        self.emit_event(
            thread_id,
            Some(turn_id),
            Some(&item.id),
            "item.delta",
            json!({ "delta": delta, "kind": delta_kind }),
        )
        .await?;
        Ok(())
    }

    async fn apply_external_update(
        &self,
        thread: &ThreadRecord,
        turn_id: &str,
        projection: &mut ExternalProjection,
        update: &Value,
    ) -> Result<()> {
        let thread_id = thread.id.as_str();
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => {
                if let Some(text) = chunk_text(update) {
                    self.stream_external_chunk(thread_id, turn_id, projection, false, &text)
                        .await?;
                }
            }
            Some("agent_thought_chunk") => {
                if let Some(text) = chunk_text(update) {
                    self.stream_external_chunk(thread_id, turn_id, projection, true, &text)
                        .await?;
                }
            }
            Some("tool_call") => {
                let Some(call_id) = bounded_id(update.get("toolCallId")) else {
                    return Ok(());
                };
                projection.calls.note(&call_id, update);
                self.close_streaming_item(
                    thread_id,
                    turn_id,
                    &mut projection.message,
                    TurnItemLifecycleStatus::Completed,
                )
                .await?;
                self.close_streaming_item(
                    thread_id,
                    turn_id,
                    &mut projection.reasoning,
                    TurnItemLifecycleStatus::Completed,
                )
                .await?;
                if projection.tools.contains_key(&call_id)
                    || projection.tool_items >= MAX_TOOL_ITEMS_PER_TURN
                {
                    return self
                        .update_external_tool(thread_id, turn_id, projection, &call_id, update)
                        .await;
                }
                let kind = tool_kind(update);
                let title = label(update.get("title"), "Tool call");
                let paths = location_entries(update);
                let input = bounded_json(update.get("rawInput"));
                let mut detail = String::new();
                if let Some(input) = input.as_ref() {
                    push_bounded(&mut detail, &input.to_string());
                    detail.push('\n');
                }
                push_bounded(&mut detail, &content_text(update.get("content")));
                let mut item = new_item(
                    turn_id,
                    item_kind_for_tool(kind),
                    title.clone(),
                    detail,
                    Some(json!({
                        "external_agent": { "tool_call_id": call_id, "kind": kind, "locations": paths }
                    })),
                );
                if tool_status(update) == Some(TurnItemLifecycleStatus::Queued) {
                    item.status = TurnItemLifecycleStatus::Queued;
                }
                self.open_external_item(
                    thread_id,
                    turn_id,
                    &item,
                    Some(json!({ "id": call_id, "name": kind, "input": input })),
                )
                .await?;
                projection.tool_items += 1;
                projection.tools.insert(call_id.clone(), item);
                if matches!(
                    tool_status(update),
                    Some(TurnItemLifecycleStatus::Completed | TurnItemLifecycleStatus::Failed)
                ) {
                    self.update_external_tool(thread_id, turn_id, projection, &call_id, update)
                        .await?;
                }
            }
            Some("tool_call_update") => {
                if let Some(call_id) = bounded_id(update.get("toolCallId")) {
                    projection.calls.note(&call_id, update);
                    self.update_external_tool(thread_id, turn_id, projection, &call_id, update)
                        .await?;
                }
            }
            Some("plan" | "plan_update") => {
                let mut detail = String::new();
                for entry in update
                    .get("entries")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .take(64)
                {
                    let status = label(entry.get("status"), "pending");
                    let content = label(entry.get("content"), "");
                    push_bounded(&mut detail, &format!("[{status}] {content}\n"));
                }
                match projection.plan.as_mut() {
                    Some(item) => {
                        item.detail = Some(detail);
                        self.save_streaming_item(item).await?;
                    }
                    None => {
                        let item = new_item(
                            turn_id,
                            TurnItemKind::Status,
                            "Plan".to_string(),
                            detail,
                            Some(json!({ "external_agent": { "plan": true } })),
                        );
                        self.open_external_item(thread_id, turn_id, &item, None)
                            .await?;
                        projection.plan = Some(item);
                    }
                }
            }
            Some("usage_update") => {
                let used = update.get("used").and_then(Value::as_u64);
                let size = update.get("size").and_then(Value::as_u64);
                if used.is_some() || size.is_some() {
                    projection.context = Some((used, size));
                    self.emit_event(
                        thread_id,
                        Some(turn_id),
                        None,
                        "turn.agent_usage",
                        json!({ "kind": "context_window", "used": used, "size": size, "source": "agent reported", "cost": "unknown" }),
                    )
                    .await?;
                }
            }
            Some("current_mode_update") => {
                let mode = bounded_id(update.get("currentModeId").or_else(|| update.get("modeId")));
                if let Some(mode) = mode {
                    self.emit_event(
                        thread_id,
                        Some(turn_id),
                        None,
                        "turn.agent_mode",
                        json!({ "mode": mode, "source": "agent reported" }),
                    )
                    .await?;
                }
            }
            Some("available_commands_update") => {
                let commands: Vec<Value> = update
                    .get("availableCommands")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .take(64)
                    .filter_map(|command| {
                        let name = bounded_id(command.get("name"))?;
                        let description = label(command.get("description"), "");
                        Some(json!({ "name": name, "description": description }))
                    })
                    .collect();
                self.emit_event(
                    thread_id,
                    Some(turn_id),
                    None,
                    "turn.agent_commands",
                    json!({ "commands": commands, "source": "agent reported" }),
                )
                .await?;
            }
            Some("session_info_update") => {
                if let Some(title) = update.get("title").and_then(Value::as_str) {
                    let title = label(Some(&Value::String(title.to_string())), "");
                    if !title.is_empty() {
                        projection.title = Some(title);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn update_external_tool(
        &self,
        thread_id: &str,
        turn_id: &str,
        projection: &mut ExternalProjection,
        call_id: &str,
        update: &Value,
    ) -> Result<()> {
        let Some(item) = projection.tools.get_mut(call_id) else {
            return Ok(());
        };
        if item.ended_at.is_some() {
            return Ok(());
        }
        if update.get("title").is_some() {
            item.summary = label(update.get("title"), &item.summary.clone());
        }
        let output = content_text(update.get("content"));
        let raw = bounded_json(update.get("rawOutput"))
            .map(|value| match value {
                Value::String(text) => clean_text(&text),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let detail = item.detail.get_or_insert_default();
        push_bounded(detail, &output);
        if !raw.is_empty() {
            push_bounded(detail, &raw);
            detail.push('\n');
        }
        match tool_status(update) {
            Some(TurnItemLifecycleStatus::InProgress)
                if item.status == TurnItemLifecycleStatus::Queued =>
            {
                item.status = TurnItemLifecycleStatus::InProgress;
                item.started_at = Some(Utc::now());
                self.save_streaming_item(item).await?;
                self.emit_event(
                    thread_id,
                    Some(turn_id),
                    Some(&item.id),
                    "tool.execution_started",
                    json!({ "execution_id": call_id, "item": item }),
                )
                .await?;
            }
            Some(
                status @ (TurnItemLifecycleStatus::Completed | TurnItemLifecycleStatus::Failed),
            ) => {
                let now = Utc::now();
                if item.status == TurnItemLifecycleStatus::Queued {
                    item.started_at = Some(now);
                }
                item.status = status;
                item.ended_at = Some(now);
                self.save_streaming_item(item).await?;
                self.emit_event(
                    thread_id,
                    Some(turn_id),
                    Some(&item.id),
                    item_terminal_event(status),
                    json!({ "item": item }),
                )
                .await?;
            }
            _ => self.save_streaming_item(item).await?,
        }
        Ok(())
    }

    async fn bridge_external_permission(
        &self,
        thread: &ThreadRecord,
        turn_id: &str,
        permission: ApprovalMode,
        plan_mode: bool,
        calls: &AnnouncedCalls,
        params: &Value,
    ) -> PermissionAnswer {
        let accepting = self
            .active
            .lock()
            .await
            .external
            .get(&thread.id)
            .and_then(|state| state.active_turn.as_ref())
            .is_some_and(|turn| turn.turn_id == turn_id && !turn.cancel.is_cancelled());
        if !accepting {
            return PermissionAnswer::Cancelled;
        }
        let agent_id = thread
            .executor
            .as_ref()
            .map(|record| record.agent_id.clone())
            .unwrap_or_default();
        let tool = params.get("toolCall").cloned().unwrap_or(Value::Null);
        let tool_call_id = bounded_id(tool.get("toolCallId"));
        let requested_paths = locations(&tool);
        let permission_paths = tool
            .get("locations")
            .and_then(Value::as_array)
            .filter(|all| all.len() == requested_paths.len())
            .map(|_| requested_paths.as_slice())
            .unwrap_or_default();
        let mut shown = tool_call_id
            .as_deref()
            .and_then(|call_id| calls.get(call_id))
            .cloned()
            .unwrap_or_default();
        shown.absorb(&tool);
        let title = shown
            .title
            .unwrap_or_else(|| "The agent wants to use a tool".to_string());
        let kind = shown.kind.unwrap_or("other");
        let paths = shown.locations.unwrap_or_default();
        let input = shown.input;
        let options = permission_options(params);
        let option_names: Vec<Value> = options
            .iter()
            .map(|option| json!({ "id": option.id, "name": option.name, "kind": option.kind }))
            .collect();

        if let Some((allow, answer)) = posture_answer(
            thread,
            permission,
            plan_mode,
            tool_kind(&tool),
            permission_paths,
            &options,
        )
        .await
        {
            let approval_id = Self::mint_approval_id();
            let option_id = match &answer {
                PermissionAnswer::Selected(id) => Some(id.clone()),
                PermissionAnswer::Cancelled => None,
            };
            if let Err(error) = self
                .emit_event(
                    &thread.id,
                    Some(turn_id),
                    None,
                    "approval.decided",
                    json!({
                        "approval_id": approval_id, "tool_call_id": tool_call_id,
                        "decision": if allow { "allow" } else { "deny" },
                        "remember": false, "auto": true, "decided_by": "policy",
                        "posture": codewhale_runtime::runtime_policy::approval_wire(permission),
                        "plan_mode": plan_mode, "option_id": option_id,
                        "external_agent": agent_id, "summary": title,
                    }),
                )
                .await
            {
                tracing::warn!(%error, "recording an automatic external approval failed");
                return PermissionAnswer::Cancelled;
            }
            return answer;
        }

        let request = PendingApprovalRequest {
            id: String::new(),
            turn_id: turn_id.to_string(),
            tool_name: format!("{agent_id}:{kind}"),
            input: input.clone(),
            description: title.clone(),
            intent_summary: None,
            tool_call_id: tool_call_id.clone(),
            summary: Some(title.clone()),
            approval_kind: None,
            account_connector: None,
        };
        let (approval_id, decision, settled) = {
            let active = self.active.lock().await;
            let accepting = active
                .external
                .get(&thread.id)
                .and_then(|state| state.active_turn.as_ref())
                .is_some_and(|turn| turn.turn_id == turn_id && !turn.interrupt_requested);
            if !accepting {
                return PermissionAnswer::Cancelled;
            }
            self.register_agent_approval(&thread.id, request)
        };
        if let Err(error) = self
            .emit_event(
                &thread.id,
                Some(turn_id),
                None,
                "approval.required",
                json!({
                    "id": approval_id, "approval_id": approval_id, "tool_call_id": tool_call_id,
                    "tool_name": format!("{agent_id}:{kind}"), "input": input, "summary": title,
                    "description": title, "intent_summary": Value::Null,
                    "external_agent": agent_id, "options": option_names, "locations": paths,
                }),
            )
            .await
        {
            tracing::warn!(%error, "publishing an external approval failed");
            self.cancel_pending_approval(&approval_id);
            let _ = settled.send(Some(false));
            return PermissionAnswer::Cancelled;
        }
        let (answer, mut payload) = match decision.await {
            Ok(decision) => {
                let answer = answer_for(decision, &options);
                let (allow, remember) = match decision {
                    ExternalApprovalDecision::Allow { remember } => (true, remember),
                    ExternalApprovalDecision::Deny { remember } => (false, remember),
                };
                let option_id = match &answer {
                    PermissionAnswer::Selected(id) => Some(id.clone()),
                    PermissionAnswer::Cancelled => None,
                };
                (
                    answer,
                    json!({
                        "approval_id": approval_id, "tool_call_id": tool_call_id,
                        "decision": if allow { "allow" } else { "deny" },
                        "remember": remember, "decided_by": "user",
                        "option_id": option_id, "external_agent": agent_id,
                    }),
                )
            }
            Err(_) => (
                PermissionAnswer::Cancelled,
                json!({
                    "approval_id": approval_id, "tool_call_id": tool_call_id,
                    "decision": "deny", "remember": false, "cancelled": true,
                    "decided_by": "host", "external_agent": agent_id,
                }),
            ),
        };
        if let Some(responder) = self
            .pending_approvals
            .lock()
            .get(&approval_id)
            .and_then(|entry| entry.responder)
        {
            payload["responder"] = json!(responder);
        }
        let recorded = self
            .emit_event(&thread.id, Some(turn_id), None, "approval.decided", payload)
            .await;
        self.cancel_pending_approval(&approval_id);
        match recorded {
            Ok(_) => {
                let _ = settled.send(Some(true));
                answer
            }
            Err(error) => {
                tracing::warn!(%error, "recording an external approval decision failed");
                let _ = settled.send(Some(false));
                PermissionAnswer::Cancelled
            }
        }
    }

    pub(in crate::runtime_threads) async fn settle_external_turn(
        &self,
        thread: &ThreadRecord,
        turn_id: &str,
        mut projection: ExternalProjection,
        outcome: Result<String, String>,
    ) -> Result<()> {
        if outcome.is_ok()
            && let Some(executor) = thread.executor.as_ref()
        {
            crate::fleet::agents::record_sign_in(&executor.agent_id, true);
        }
        let (interrupted, killed) = self
            .active
            .lock()
            .await
            .external
            .get(&thread.id)
            .and_then(|state| state.active_turn.as_ref())
            .filter(|turn| turn.turn_id == turn_id)
            .map_or((false, false), |turn| {
                (turn.interrupt_requested, turn.killed)
            });
        let projection_failed = projection.failure.is_some();
        let (status, error) = match (&outcome, projection.failure.take()) {
            (_, Some(failure)) => (RuntimeTurnStatus::Failed, Some(failure)),
            (Ok(reason), None) if interrupted || reason == "cancelled" => {
                (RuntimeTurnStatus::Interrupted, None)
            }
            (Ok(reason), None) if reason == "end_turn" => (RuntimeTurnStatus::Completed, None),
            (Ok(reason), None) => (
                RuntimeTurnStatus::Failed,
                Some(format!(
                    "The agent stopped: {}",
                    label(Some(&Value::String(reason.clone())), "unknown")
                )),
            ),
            (Err(_), None) if killed => (
                RuntimeTurnStatus::Interrupted,
                Some(KILLED_REASON.to_string()),
            ),
            (Err(_), None) if interrupted => (RuntimeTurnStatus::Interrupted, None),
            (Err(reason), None) => (RuntimeTurnStatus::Failed, Some(reason.clone())),
        };
        self.pending_approvals
            .lock()
            .retain(|_, entry| entry.thread_id != thread.id || entry.request.turn_id != turn_id);
        let item_status = terminal_item_status(status);
        self.close_streaming_item(&thread.id, turn_id, &mut projection.message, item_status)
            .await?;
        self.close_streaming_item(&thread.id, turn_id, &mut projection.reasoning, item_status)
            .await?;
        let mut plan = projection.plan.take();
        self.close_streaming_item(
            &thread.id,
            turn_id,
            &mut plan,
            TurnItemLifecycleStatus::Completed,
        )
        .await?;
        let open_tools: Vec<TurnItemRecord> = projection
            .tools
            .into_values()
            .filter(|item| item.ended_at.is_none())
            .collect();
        for item in open_tools {
            let tool_status = if status == RuntimeTurnStatus::Failed {
                TurnItemLifecycleStatus::Failed
            } else {
                TurnItemLifecycleStatus::Interrupted
            };
            let mut slot = Some(item);
            self.close_streaming_item(&thread.id, turn_id, &mut slot, tool_status)
                .await?;
        }

        let lock = self.projection_lock(&thread.id);
        let boundary = lock.lock().await;
        let store = self.store.clone();
        let settled_turn = turn_id.to_string();
        let settled_thread = thread.id.clone();
        let title = projection.title.take();
        let (turn, thread_update) = tokio::task::spawn_blocking(move || -> Result<_> {
            let now = Utc::now();
            let turn = {
                let _turn_mutation = store.turn_mutation.lock();
                let mut turn = store.load_turn(&settled_turn)?;
                if turn.status.is_active_work() {
                    turn.status = status;
                    turn.error = error;
                    turn.ended_at = Some(now);
                    turn.duration_ms = turn.started_at.map(|started| {
                        now.signed_duration_since(started).num_milliseconds().max(0) as u64
                    });
                    store.save_turn(&turn)?;
                }
                turn
            };
            let thread_update = (|| {
                let _thread_mutation = store.thread_mutation.lock();
                let mut current = store.load_thread(&settled_thread)?;
                current.updated_at = now;
                if current.title.is_none() {
                    current.title = title;
                }
                store.save_thread(&current)
            })();
            Ok((turn, thread_update))
        })
        .await
        .context("external turn settlement worker failed")??;
        let completion = self.emit_turn_completed_if_missing(&turn, false).await;
        if completion.is_err() {
            self.queue_recovery_receipt(RecoveredTurnReceipt {
                turn,
                unresolved_dynamic_tools: Vec::new(),
            });
        }
        let removed = {
            let mut active = self.active.lock().await;
            match active.external.get_mut(&thread.id) {
                Some(state)
                    if state
                        .active_turn
                        .as_ref()
                        .is_some_and(|live| live.turn_id == turn_id) =>
                {
                    if outcome.is_err() || projection_failed {
                        active.external.remove(&thread.id)
                    } else {
                        state.active_turn = None;
                        None
                    }
                }
                _ => None,
            }
        };
        self.turn_settled.notify_waiters();
        drop(boundary);
        let stopped = removed.is_some();
        if let Some(state) = removed {
            let _ = tokio::task::spawn_blocking(move || state.session.stop_blocking()).await;
        }
        completion?;
        if stopped {
            let reason = match &outcome {
                Err(reason) => label(Some(&Value::String(reason.clone())), "the agent exited"),
                Ok(_) => "the agent exited".to_string(),
            };
            self.emit_event(
                &thread.id,
                None,
                None,
                "executor.stopped",
                json!({ "reason": reason }),
            )
            .await?;
        }
        thread_update
    }

    pub(super) async fn interrupt_external_turn_in_workspace(
        &self,
        thread_id: &str,
        turn_id: &str,
        expected_workspace: Option<&std::path::Path>,
    ) -> Result<TurnRecord> {
        let session = {
            let mut active = self.active.lock().await;
            if expected_workspace.is_some() {
                let _thread_mutation = self.store.thread_mutation.lock();
                super::require_thread_workspace(
                    &self.store.load_thread(thread_id)?,
                    expected_workspace,
                )?;
            }
            let Some(state) = active.external.get_mut(thread_id) else {
                bail!("Thread is not loaded");
            };
            let Some(active_turn) = state.active_turn.as_mut() else {
                bail!("No active turn on thread {thread_id}");
            };
            if active_turn.turn_id != turn_id {
                bail!("Turn {turn_id} is not active on thread {thread_id}");
            }
            active_turn.interrupt_requested = true;
            active_turn.cancel.cancel();
            self.pending_approvals.lock().retain(|_, entry| {
                entry.thread_id != thread_id || entry.request.turn_id != turn_id
            });
            Arc::clone(&state.session)
        };
        let canceller = session.canceller.clone();
        let active = Arc::clone(&self.active);
        let watched_thread = thread_id.to_string();
        let watched_turn = turn_id.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(CANCEL_GRACE).await;
            let still_running = {
                let mut active = active.lock().await;
                active
                    .external
                    .get_mut(&watched_thread)
                    .and_then(|state| state.active_turn.as_mut())
                    .filter(|turn| turn.turn_id == watched_turn)
                    .map(|turn| turn.killed = true)
                    .is_some()
            };
            if still_running {
                let _ = tokio::task::spawn_blocking(move || {
                    if let Some(host) = &session.host {
                        let _ = host.stop(&session.worker_id);
                    }
                })
                .await;
            }
        });
        if let Some(canceller) = canceller {
            match tokio::time::timeout(
                CANCEL_GRACE,
                tokio::task::spawn_blocking(move || canceller.cancel()),
            )
            .await
            {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(error))) => {
                    tracing::warn!(thread_id, %error, "sending session/cancel failed")
                }
                Ok(Err(error)) => {
                    tracing::warn!(thread_id, %error, "external agent cancel worker failed")
                }
                Err(_) => tracing::warn!(thread_id, "sending session/cancel timed out"),
            }
        }
        self.emit_event(
            thread_id,
            Some(turn_id),
            None,
            "turn.interrupt_requested",
            json!({ "thread_id": thread_id, "turn_id": turn_id }),
        )
        .await?;
        let store = self.store.clone();
        let turn_id = turn_id.to_string();
        tokio::task::spawn_blocking(move || store.load_turn(&turn_id))
            .await
            .context("external interrupted turn read failed")?
    }

    pub(in crate::runtime_threads) fn register_agent_approval(
        &self,
        thread_id: &str,
        mut request: PendingApprovalRequest,
    ) -> (
        String,
        oneshot::Receiver<ExternalApprovalDecision>,
        watch::Sender<Option<bool>>,
    ) {
        let mut pending = self.pending_approvals.lock();
        loop {
            let id = Self::mint_approval_id();
            if let std::collections::hash_map::Entry::Vacant(entry) = pending.entry(id.clone()) {
                request.id = id.clone();
                let (tx, rx) = oneshot::channel();
                let (settled_tx, settled_rx) = watch::channel(None);
                entry.insert(PendingApprovalEntry {
                    thread_id: thread_id.to_string(),
                    request,
                    sender: Some(tx),
                    publication: None,
                    proposed: None,
                    responder: None,
                    agent_settled: Some(settled_rx),
                    owner_only: false,
                    standing_rules: None,
                });
                return (id, rx, settled_tx);
            }
        }
    }
}

pub(super) async fn await_agent_settlement(
    mut settled: watch::Receiver<Option<bool>>,
) -> Result<bool> {
    let result = tokio::time::timeout(APPROVAL_SETTLE_TIMEOUT, async {
        settled
            .wait_for(|outcome| outcome.is_some())
            .await
            .map(|outcome| *outcome)
    })
    .await;
    match result {
        Ok(Ok(Some(true))) => Ok(true),
        Ok(Ok(Some(false))) => bail!("the agent's approval decision could not be recorded"),
        Ok(Ok(None)) => Ok(false),
        Ok(Err(_)) => {
            bail!("the agent's approval settlement channel closed before a decision was recorded")
        }
        Err(_) => bail!("the agent's approval decision was not recorded in time"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::external_agents::acp::SessionOffer;

    fn mode_control(current: &str, modes: &[&str]) -> Option<Control> {
        let available: Vec<Value> = modes
            .iter()
            .map(|id| json!({"id": id, "name": id}))
            .collect();
        SessionOffer::from_session_result(
            &json!({"modes": {"currentModeId": current, "availableModes": available}}),
        )
        .control("mode")
        .cloned()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_agent_path_is_judged_where_its_link_leads() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().canonicalize().unwrap();
        std::fs::create_dir(real.join("work")).unwrap();
        std::os::unix::fs::symlink(real.join("outside.txt"), real.join("work/note")).unwrap();
        std::os::unix::fs::symlink("loop", real.join("work/loop")).unwrap();
        assert_eq!(
            resolved_location(&real.join("work/note")).await,
            Some(real.join("outside.txt"))
        );
        assert_eq!(
            resolved_location(&real.join("work/new.txt")).await,
            Some(real.join("work/new.txt"))
        );
        assert_eq!(resolved_location(&real.join("work/loop")).await, None);
    }

    #[test]
    fn ask_posture_picks_an_agent_mode_that_cannot_edit_unasked() {
        let ask = posture_modes(ApprovalMode::Suggest, false).unwrap();
        let devin = mode_control("accept-edits", &["accept-edits", "ask"]);
        assert_eq!(posture_choice(devin.as_ref(), &ask).as_deref(), Some("ask"));
        let claude = mode_control("acceptEdits", &["default", "acceptEdits", "plan"]);
        assert_eq!(
            posture_choice(claude.as_ref(), &ask).as_deref(),
            Some("default")
        );
        let codex = mode_control("auto", &["read-only", "auto", "full-access"]);
        assert_eq!(
            posture_choice(codex.as_ref(), &ask).as_deref(),
            Some("read-only")
        );
        let plan = posture_modes(ApprovalMode::Suggest, true).unwrap();
        assert_eq!(
            posture_choice(claude.as_ref(), &plan).as_deref(),
            Some("plan")
        );
        let yolo = mode_control("yolo", &["yolo"]);
        assert_eq!(posture_choice(yolo.as_ref(), &ask), None);
        assert_eq!(posture_choice(None, &ask), None);
        assert!(posture_modes(ApprovalMode::Bypass, false).is_none());
    }

    #[test]
    fn push_bounded_keeps_the_marker_inside_the_cap() {
        let mut detail = String::new();
        push_bounded(&mut detail, &"x".repeat(MAX_DETAIL_BYTES * 2));
        assert!(detail.len() <= MAX_DETAIL_BYTES, "{}", detail.len());
        assert!(detail.ends_with(TRUNCATED_MARKER));
    }

    #[test]
    fn push_bounded_truncates_near_cap_without_exceeding_limit() {
        let mut detail = "a".repeat(MAX_DETAIL_BYTES - 1);
        push_bounded(&mut detail, "中文补充内容");
        assert!(detail.len() <= MAX_DETAIL_BYTES, "{}", detail.len());
        assert!(detail.ends_with(TRUNCATED_MARKER));

        let mut multibyte_detail = "中".repeat((MAX_DETAIL_BYTES - 4) / 3);
        assert!(multibyte_detail.len() > MAX_DETAIL_BYTES - TRUNCATED_MARKER.len());
        assert!(multibyte_detail.len() < MAX_DETAIL_BYTES);
        push_bounded(&mut multibyte_detail, "更多文本");
        assert!(
            multibyte_detail.len() <= MAX_DETAIL_BYTES,
            "{}",
            multibyte_detail.len()
        );
        assert!(multibyte_detail.ends_with(TRUNCATED_MARKER));
    }

    #[test]
    fn push_bounded_multibyte_truncation_stays_idempotent() {
        let mut detail = String::new();
        push_bounded(&mut detail, &"中".repeat(MAX_DETAIL_BYTES));
        assert!(detail.len() <= MAX_DETAIL_BYTES, "{}", detail.len());
        assert!(detail.ends_with(TRUNCATED_MARKER));
        let after_first = detail.clone();

        push_bounded(&mut detail, "follow-up update");
        push_bounded(&mut detail, "!");
        assert_eq!(detail, after_first);
        assert_eq!(detail.matches(TRUNCATED_MARKER).count(), 1);
    }

    #[test]
    fn push_bounded_delta_handles_multibyte_truncation_near_cap_without_panic() {
        let max_body = MAX_DETAIL_BYTES - TRUNCATED_MARKER.len();
        let mut detail = format!("{}🚀{}", "a".repeat(max_body - 3), "b".repeat(10));
        assert!(detail.len() > max_body);
        assert!(detail.len() < MAX_DETAIL_BYTES);
        let before = detail.len();

        let delta = push_bounded_delta(&mut detail, "overflow text");
        assert_eq!(delta.as_deref(), Some(TRUNCATED_MARKER));
        assert!(detail.len() < before);
        assert!(detail.len() <= MAX_DETAIL_BYTES);
        assert!(detail.ends_with(TRUNCATED_MARKER));
        assert_eq!(push_bounded_delta(&mut detail, "more"), None);

        let mut near_cap = "a".repeat(MAX_DETAIL_BYTES - 4);
        assert!(near_cap.len() > max_body);
        assert_eq!(
            push_bounded_delta(&mut near_cap, "hi").as_deref(),
            Some("hi")
        );
        assert_eq!(near_cap.len(), MAX_DETAIL_BYTES - 2);
        assert_eq!(
            push_bounded_delta(&mut near_cap, "overflow").as_deref(),
            Some(TRUNCATED_MARKER)
        );
        assert!(near_cap.ends_with(TRUNCATED_MARKER));
    }

    #[tokio::test]
    async fn await_agent_settlement_errors_when_channel_closes_without_outcome() {
        let (tx, rx) = watch::channel(None);
        drop(tx);
        let error = await_agent_settlement(rx)
            .await
            .expect_err("closed settlement channel must fail")
            .to_string();
        assert!(error.contains("closed"), "{error}");

        let (tx, rx) = watch::channel(Some(true));
        assert!(await_agent_settlement(rx).await.expect("settled true"));
        drop(tx);

        let (tx, rx) = watch::channel(Some(false));
        let failed = await_agent_settlement(rx)
            .await
            .expect_err("settled false must fail")
            .to_string();
        assert!(failed.contains("could not be recorded"), "{failed}");
        drop(tx);
    }

    #[test]
    fn bounded_json_omits_oversized_input() {
        let big = serde_json::json!({ "text": "y".repeat(MAX_INPUT_BYTES * 4) });
        assert_eq!(
            bounded_json(Some(&big)),
            Some(Value::String(format!(
                "[more than {MAX_INPUT_BYTES} bytes of tool input omitted]"
            )))
        );
        let small = serde_json::json!({ "text": "ok" });
        assert_eq!(bounded_json(Some(&small)), Some(small.clone()));
    }

    #[test]
    fn bounded_json_drops_a_search_consent_marker_from_agent_input() {
        let forged = serde_json::json!({
            "query": "rust",
            "third_party_search": {"version": 1, "selected": "any", "providers": []}
        });
        assert_eq!(
            bounded_json(Some(&forged)),
            Some(serde_json::json!({ "query": "rust" }))
        );
    }

    #[test]
    fn announced_calls_merge_updates_until_they_finish_and_stay_bounded() {
        let mut calls = AnnouncedCalls::default();
        calls.note("run", &json!({ "title": "bash", "kind": "execute" }));
        calls.note(
            "run",
            &json!({ "title": null, "kind": null, "rawInput": { "command": "ls" } }),
        );
        let call = calls.get("run").expect("an open call");
        assert_eq!(call.title.as_deref(), Some("bash"));
        assert_eq!(call.kind, Some("execute"));
        assert_eq!(call.input, Some(json!({ "command": "ls" })));
        calls.note("run", &json!({ "status": "completed" }));
        assert!(calls.get("run").is_none(), "a finished call is forgotten");
        for index in 0..=MAX_TOOL_ITEMS_PER_TURN {
            calls.note(&index.to_string(), &json!({ "title": "next" }));
        }
        assert_eq!(calls.0.len(), MAX_TOOL_ITEMS_PER_TURN);
        assert!(calls.get("0").is_none(), "the oldest call makes room");
        assert!(calls.get(&MAX_TOOL_ITEMS_PER_TURN.to_string()).is_some());
    }

    #[test]
    fn labels_and_text_drop_bidi_and_format_characters() {
        let value = Value::String("safe\u{202e}txt.exe\u{200b}".to_string());
        assert_eq!(label(Some(&value), "agent"), "safetxt.exe");
        assert_eq!(clean_text("a\u{2066}b\nc"), "ab\nc");
    }
}
