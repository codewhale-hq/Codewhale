use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use codewhale_app_server::runtime_api::{
    ExternalAgentDiscoveryRow, discover_external_agent, discover_external_agents,
};
use codewhale_engine::external_agents::acp::Choice;
use codewhale_engine::external_agents::sign_in::AgentSignInOffer;
use codewhale_engine::fleet::agents::{AGENTS, custom_agents};
use codewhale_engine::runtime_threads::manager::{
    CreateThreadExecutor, CreateThreadExecutorConfig, CreateThreadRequest,
    ExternalApprovalDecision, RuntimeThreadManager, RuntimeThreadManagerConfig, StartTurnRequest,
    UpdateThreadRequest, summarize_text,
};
use codewhale_engine::runtime_threads::{EXECUTOR_KIND_ACP, RuntimeEventRecord};
use codewhale_engine::session_secret_scrub::AGENT_STORE_DIR;
use codewhale_engine::task_manager::TaskManagerConfig;
use codewhale_localization::MessageId;
use codewhale_runtime::config::Config;
use codewhale_runtime::runtime_policy::approval_wire;

use crate::tui::app::{
    App, NativeTranscript, OnboardingState, QueuedMessage, SidebarRowAction, StatusToastLevel,
};
use crate::tui::approval::{ApprovalRequest, ApprovalView, ReviewDecision};
use crate::tui::context_menu::ContextMenuEntry;
use crate::tui::external_sign_in::{self, SignInState, TurnStartFailure};
use crate::tui::history::{
    ExecCell, ExecSource, GenericToolCell, HistoryCell, PatchSummaryCell, ToolCell, ToolStatus,
};
use crate::tui::ui::AppTerminal;
use crate::tui::views::{ContextMenuAction, ModalKind, ViewEvent};

const AGENT_TOOL_TEXT_BYTES: usize = 4 * 1024;

pub struct ExternalAgentSession {
    pub agent_id: String,
    pub agent_name: String,
    pub model: Option<String>,
    pub runtime: Arc<RuntimeThreadManager>,
    pub thread_id: String,
    pub active_turn_id: Option<String>,
    pub events_rx: tokio::sync::broadcast::Receiver<RuntimeEventRecord>,
    pub pending_approvals: HashSet<String>,
    pub turn_start_rx: Option<tokio::sync::oneshot::Receiver<Result<String, TurnStartFailure>>>,
    pub interrupt_pending: bool,
    pub sign_in: SignInState,
    pub transport: Option<String>,
    pub model_reply_rx: Option<tokio::sync::oneshot::Receiver<AgentModelReply>>,
    pub model_switch_pending: bool,
    pub(crate) native_transcript: Option<Box<NativeTranscript>>,
    model_list_draft: String,
    announced_titles: HashMap<String, String>,
}

pub enum AgentModelReply {
    Listed {
        current: Option<String>,
        offered: Vec<String>,
    },
    Switched(String),
    SignIn(Box<AgentSignInOffer>, String),
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalAgentLaunchOptions {
    pub model: Option<String>,
    pub thought_level: Option<String>,
    pub transport: Option<String>,
}

pub fn launch_model() -> Option<String> {
    std::env::var(codewhale_config::CLI_AGENT_MODEL_ENV)
        .ok()
        .map(|model| model.trim().to_string())
        .filter(|model| !model.is_empty())
}

pub fn validate_external_agent_transport(transport: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = transport.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let normalized = raw.to_ascii_lowercase();
    match normalized.as_str() {
        "acp" | "cli" => Ok(Some(normalized)),
        _ => bail!("Invalid --agent-transport `{raw}`: expected `acp` or `cli`."),
    }
}

pub fn resolve_external_agent_posture(
    permission_mode: Option<codewhale_engine::runtime_options::PermissionMode>,
    yolo_or_auto: bool,
    config: &Config,
) -> (&'static str, &'static str) {
    if permission_mode.is_none() && yolo_or_auto {
        return ("full-access", "yolo");
    }
    match permission_mode {
        Some(codewhale_engine::runtime_options::PermissionMode::Plan) => ("ask", "plan"),
        Some(codewhale_engine::runtime_options::PermissionMode::Ask) => ("ask", "agent"),
        Some(codewhale_engine::runtime_options::PermissionMode::AcceptEdits) => {
            ("accept-edits", "agent")
        }
        Some(codewhale_engine::runtime_options::PermissionMode::AutoReview) => ("auto", "agent"),
        Some(codewhale_engine::runtime_options::PermissionMode::FullAccess) => {
            ("full-access", "yolo")
        }
        None => {
            let approval = config
                .approval_policy
                .as_deref()
                .and_then(codewhale_execpolicy::ApprovalMode::from_config_value)
                .unwrap_or(codewhale_execpolicy::ApprovalMode::Suggest);
            let mode = if approval == codewhale_execpolicy::ApprovalMode::Bypass {
                "yolo"
            } else {
                "agent"
            };
            (approval_wire(approval), mode)
        }
    }
}

pub(crate) async fn shutdown(app: &mut App) {
    let Some(session) = app.external_agent.take() else {
        return;
    };
    let limit = std::time::Duration::from_secs(5);
    match tokio::time::timeout(limit, session.runtime.shutdown_and_wait()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(%error, "External agent shutdown remains incomplete");
        }
        Err(_) => {
            tracing::warn!("External agent shutdown timed out");
        }
    }
}

pub(crate) fn start_external_agent_discovery(app: &mut App) {
    if app.external_agents_rx.is_some() {
        return;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.external_agents_rx = Some(rx);
    tokio::spawn(async move {
        let agents = discover_external_agents().await;
        let _ = tx.send(agents);
    });
}

pub(crate) fn poll_external_agent_discovery(app: &mut App, config: &Config) -> bool {
    let Some(rx) = app.external_agents_rx.as_mut() else {
        return false;
    };
    match rx.try_recv() {
        Ok(agents) => {
            app.external_agents_rx = None;
            app.external_agents = agents;
            if app.view_stack.top_kind() == Some(ModalKind::ModelPicker)
                && let Some(mut boxed) = app.view_stack.pop()
            {
                if let Some(picker) = boxed
                    .as_any_mut()
                    .downcast_mut::<crate::tui::model_picker::ModelPickerView>()
                {
                    picker.re_resolve_from_app(app, config);
                }
                app.view_stack.push_boxed(boxed);
            }
            app.needs_redraw = true;
            true
        }
        Err(tokio::sync::oneshot::error::TryRecvError::Empty) => false,
        Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
            app.external_agents_rx = None;
            false
        }
    }
}

pub async fn create_external_agent_session(
    config: &Config,
    workspace: PathBuf,
    permission_posture: &str,
    mode: &str,
    agent_id: String,
    agent_name: Option<String>,
    plugin_registry: Arc<codewhale_plugins::PluginRegistry>,
) -> Result<ExternalAgentSession> {
    create_external_agent_session_with_options(
        config,
        workspace,
        permission_posture,
        mode,
        agent_id,
        agent_name,
        ExternalAgentLaunchOptions::default(),
        plugin_registry,
    )
    .await
}

fn agent_store_config(task_data_dir: PathBuf) -> RuntimeThreadManagerConfig {
    let host_data_dir =
        RuntimeThreadManagerConfig::for_session(task_data_dir.clone(), "host").data_dir;
    let mut manager_config = RuntimeThreadManagerConfig::from_task_data_dir(task_data_dir);
    if manager_config.data_dir == host_data_dir {
        manager_config.data_dir.push(AGENT_STORE_DIR);
    }
    manager_config
}

#[allow(clippy::too_many_arguments)]
pub async fn create_external_agent_session_with_options(
    config: &Config,
    workspace: PathBuf,
    permission_posture: &str,
    mode: &str,
    agent_id: String,
    agent_name: Option<String>,
    options: ExternalAgentLaunchOptions,
    plugin_registry: Arc<codewhale_plugins::PluginRegistry>,
) -> Result<ExternalAgentSession> {
    let task_config = TaskManagerConfig::from_runtime(config, workspace.clone(), None, None);
    let manager_config = agent_store_config(task_config.data_dir);
    let runtime = Arc::new(RuntimeThreadManager::open_with_plugin_registry(
        config.clone(),
        workspace.clone(),
        manager_config,
        plugin_registry,
    )?);
    open_agent_thread(
        runtime,
        workspace,
        permission_posture,
        mode,
        agent_id,
        agent_name,
        options,
    )
    .await
}

async fn open_agent_thread(
    runtime: Arc<RuntimeThreadManager>,
    workspace: PathBuf,
    permission_posture: &str,
    mode: &str,
    agent_id: String,
    agent_name: Option<String>,
    options: ExternalAgentLaunchOptions,
) -> Result<ExternalAgentSession> {
    let requested_transport = validate_external_agent_transport(options.transport.as_deref())?;
    let requested_model = options
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("auto"))
        .map(str::to_string);
    let requested_thought_level = options
        .thought_level
        .as_deref()
        .map(str::trim)
        .filter(|level| !level.is_empty())
        .map(str::to_string);
    let thread = runtime
        .create_thread(CreateThreadRequest {
            workspace: Some(workspace),
            permission_posture: Some(permission_posture.to_string()),
            mode: Some(mode.to_string()),
            executor: Some(CreateThreadExecutor {
                kind: EXECUTOR_KIND_ACP.to_string(),
                agent_id: agent_id.clone(),
                transport: requested_transport.clone(),
                thought_level: requested_thought_level.clone(),
                config: CreateThreadExecutorConfig {
                    model: requested_model.clone(),
                    thought_level: requested_thought_level,
                },
            }),
            ..Default::default()
        })
        .await?;
    let events_rx = runtime.subscribe_events();
    let resolved_transport = thread
        .executor
        .as_ref()
        .and_then(|record| record.transport.clone())
        .or(requested_transport);
    let resolved_name = thread
        .executor
        .as_ref()
        .and_then(|record| record.agent_name.clone())
        .or(agent_name)
        .unwrap_or_else(|| agent_id.clone());
    let resolved_model = thread
        .executor
        .as_ref()
        .and_then(|record| record.model.clone())
        .or(requested_model);
    Ok(ExternalAgentSession {
        agent_id,
        agent_name: resolved_name,
        model: resolved_model,
        runtime,
        thread_id: thread.id,
        active_turn_id: None,
        events_rx,
        pending_approvals: HashSet::new(),
        turn_start_rx: None,
        interrupt_pending: false,
        sign_in: SignInState::default(),
        transport: resolved_transport,
        model_reply_rx: None,
        model_switch_pending: false,
        native_transcript: None,
        model_list_draft: String::new(),
        announced_titles: HashMap::new(),
    })
}

pub(crate) async fn handle_view_event(
    terminal: &mut AppTerminal,
    app: &mut App,
    config: &Config,
    event: ViewEvent,
) {
    match event {
        ViewEvent::ExternalAgentSelected {
            agent_id,
            agent_name,
            new_session,
        } => {
            select_external_agent(app, config, agent_id, agent_name, new_session).await;
        }
        ViewEvent::AgentSignInChosen { id } => {
            external_sign_in::begin_sign_in(app, terminal, &id);
        }
        _ => {}
    }
}

async fn select_external_agent(
    app: &mut App,
    config: &Config,
    agent_id: String,
    agent_name: String,
    new_session: bool,
) {
    if switch_to_external_agent(app, config, agent_id, agent_name, new_session).await
        && app.view_stack.top_model_picker().is_some()
    {
        app.view_stack.pop();
    }
}

fn finish_agent_setup(app: &mut App) {
    crate::tui::onboarding::clear_offline_explore_on_route_activation(app);
    if app.onboarding == OnboardingState::Provider {
        app.onboarding_needs_api_key = false;
        app.onboarding_missing_key_recovery = false;
        crate::tui::onboarding::advance_onboarding_after_provider(app);
    }
}

impl ExternalAgentSession {
    fn unsettled(&self) -> bool {
        self.active_turn_id.is_some() || self.turn_start_rx.is_some() || self.model_switch_pending
    }
}

pub(crate) fn agent_busy_reason(app: &App) -> Option<String> {
    let session = app.external_agent.as_ref()?;
    (app.is_loading || app.dispatch_in_flight || session.unsettled())
        .then(|| app.tr(MessageId::ExternalAgentSwitchBusy).into_owned())
}

pub(crate) fn refuse_while_agent_busy(app: &mut App) -> bool {
    let Some(reason) = agent_busy_reason(app) else {
        return false;
    };
    app.push_status_toast(reason, StatusToastLevel::Warning, Some(6_000));
    true
}

pub(crate) fn leave_external_agent(app: &mut App, model: &str) {
    let Some(session) = app.external_agent.as_mut() else {
        return;
    };
    let native = session.native_transcript.take();
    clear_external_agent(app);
    NativeTranscript::restore(app, native);
    let mut content = app
        .tr(MessageId::ExternalAgentSessionSwitchedBack)
        .replace("{model}", model);
    if !app.api_messages.is_empty() {
        content.push(' ');
        content.push_str(&app.tr(MessageId::ExternalAgentSessionContext));
    }
    app.add_message(HistoryCell::System { content });
}

pub(crate) async fn switch_to_external_agent(
    app: &mut App,
    config: &Config,
    agent_id: String,
    agent_name: String,
    new_session: bool,
) -> bool {
    let current = app.external_agent.as_ref();
    let keep_session = !new_session && current.is_some_and(|session| session.agent_id == agent_id);
    let unsettled = current.is_some_and(ExternalAgentSession::unsettled);
    let open_runtime = current.map(|session| Arc::clone(&session.runtime));
    if app.is_loading
        || app.dispatch_in_flight
        || (unsettled && !keep_session)
        || (current.is_none() && app.session_transition_blocked())
    {
        let message = app.tr(MessageId::ExternalAgentSwitchBusy).into_owned();
        app.push_status_toast(message, StatusToastLevel::Warning, Some(6_000));
        return false;
    }
    if keep_session {
        finish_agent_setup(app);
        return true;
    }
    let posture = approval_wire(app.approval_mode).to_string();
    let mode = app.mode.as_setting().to_string();
    let opened = match open_runtime {
        Some(runtime) => {
            open_agent_thread(
                runtime,
                app.workspace.clone(),
                &posture,
                &mode,
                agent_id,
                Some(agent_name),
                ExternalAgentLaunchOptions::default(),
            )
            .await
        }
        None => {
            create_external_agent_session(
                config,
                app.workspace.clone(),
                &posture,
                &mode,
                agent_id,
                Some(agent_name),
                Arc::clone(&app.plugin_registry),
            )
            .await
        }
    };
    let mut session = match opened {
        Ok(session) => session,
        Err(error) => {
            app.push_status_toast(error.to_string(), StatusToastLevel::Error, Some(10_000));
            return false;
        }
    };
    let transcript = NativeTranscript::park(app);
    if let Some(mut previous) = app.external_agent.take() {
        session.native_transcript = previous.native_transcript.take();
        tokio::spawn(async move {
            let _ = previous
                .runtime
                .stop_external_agent(&previous.thread_id)
                .await;
        });
    } else {
        session.native_transcript = Some(transcript);
    }
    app.runtime_turn_status = None;
    app.runtime_turn_id = None;
    app.active_turn = None;
    app.dispatch_started_at = None;
    app.turn_started_at = None;
    app.turn_last_activity_at = None;
    app.suppress_stream_events_until_turn_complete = false;
    let notice = app
        .tr(MessageId::ExternalAgentSessionStarted)
        .replace("{agent}", &session.agent_name);
    app.external_agent = Some(session);
    finish_agent_setup(app);
    app.fleet_coordination_mode = false;
    app.fleet_board.clear();
    app.add_message(HistoryCell::System {
        content: notice.clone(),
    });
    app.show_event_notice(notice, StatusToastLevel::Info);
    app.needs_redraw = true;
    true
}

pub(crate) fn clear_external_agent(app: &mut App) {
    let Some(session) = app.external_agent.take() else {
        return;
    };
    let runtime = Arc::clone(&session.runtime);
    tokio::spawn(async move {
        let _ = runtime.shutdown_and_wait().await;
    });
}

pub(crate) fn open_model_picker_sources(app: &mut App) -> bool {
    start_external_agent_discovery(app);
    let Some(session) = app.external_agent.as_ref() else {
        return true;
    };
    let agent_name = session.agent_name.clone();
    match request_agent_models(app, None) {
        Ok(notice) => app.push_status_toast(notice, StatusToastLevel::Info, Some(900)),
        Err(content) => {
            app.add_message(HistoryCell::System { content });
            show_agent_model_list(app, &agent_name, None, &[]);
        }
    }
    false
}

pub(crate) fn unlisted_session_agent(app: &App) -> Option<ExternalAgentDiscoveryRow> {
    let session = app.external_agent.as_ref()?;
    let listed = app
        .external_agents
        .iter()
        .any(|agent| agent.id == session.agent_id);
    (!listed).then(|| ExternalAgentDiscoveryRow {
        id: session.agent_id.clone(),
        name: session.agent_name.clone(),
        state: "installed".to_string(),
        transport: session.transport.clone(),
        runnable: true,
        ..Default::default()
    })
}

pub(crate) fn open_codewhale_model_picker(app: &mut App, config: &Config) {
    start_external_agent_discovery(app);
    app.view_stack
        .push(crate::tui::model_picker::ModelPickerView::new(app, config));
}

fn show_agent_model_list(
    app: &mut App,
    agent_name: &str,
    current: Option<&str>,
    offered: &[String],
) {
    let kept = |label: &str| {
        ContextMenuEntry::new(label, "", ContextMenuAction::Dismiss)
            .with_glyph("●")
            .primary()
    };
    let mut entries: Vec<ContextMenuEntry> = offered
        .iter()
        .map(|model| {
            if current == Some(model.as_str()) {
                return kept(model);
            }
            let switch = SidebarRowAction::Command(format!("/model {model}"));
            ContextMenuEntry::new(model.as_str(), "", ContextMenuAction::Row(switch))
                .with_glyph("○")
        })
        .collect();
    if entries.is_empty() {
        entries.push(kept(agent_name));
    }
    let back = format!("Codewhale · {}", app.tr(MessageId::CmdProviderDescription));
    entries.push(
        ContextMenuEntry::new(back, "", ContextMenuAction::CodewhaleModelPicker)
            .with_glyph("↗")
            .section_start(),
    );
    let title = if offered.is_empty() {
        agent_name.to_string()
    } else {
        format!("{agent_name} · /model <name>")
    };
    crate::tui::mouse_ui::push_context_menu(app, entries, 1, u16::MAX, title);
}

pub(crate) fn route_identity(session: &ExternalAgentSession) -> (String, String) {
    match &session.model {
        Some(model) => (session.agent_name.clone(), model.clone()),
        None => ("ACP".to_string(), session.agent_name.clone()),
    }
}

async fn offered_agent_models(
    runtime: &RuntimeThreadManager,
    agent_id: &str,
    workspace: &Path,
    transport: Option<&str>,
) -> Result<(Option<String>, Vec<Choice>)> {
    let options = runtime
        .external_agent_options_for_model_with_transport(agent_id, workspace, None, transport)
        .await?;
    Ok(options
        .controls
        .into_iter()
        .find(|control| control.id == "model")
        .map(|control| (control.current, control.choices))
        .unwrap_or_default())
}

fn still_switching(agent_name: &str) -> String {
    format!("{agent_name} is still switching model. Try again in a moment.")
}

fn no_model_list(agent_name: &str, takes_names: bool) -> String {
    if takes_names {
        format!("{agent_name} does not list its models. Use /model <name>.")
    } else {
        format!(
            "{agent_name} does not list its models here. Relaunch with --model <name> to choose one."
        )
    }
}

pub(crate) fn request_agent_models(app: &mut App, name: Option<&str>) -> Result<String, String> {
    let locked = app
        .tr(MessageId::SettingLockedDuringTurn)
        .replace("{setting}", "/model");
    let workspace = app.workspace.clone();
    let draft = app.input.clone();
    let Some(session) = app.external_agent.as_mut() else {
        return Err(locked);
    };
    if session.sign_in.is_running() {
        return Err(external_sign_in::text(app, MessageId::AgentSignInBusy));
    }
    session.model_list_draft = draft;
    let name = name.map(|name| name.trim().to_string());
    if session.transport.as_deref() == Some("cli")
        && codewhale_engine::fleet::agents::find(&session.agent_id).is_none()
    {
        return Err(format!(
            "{} takes its model from its own settings, not from Codewhale.",
            session.agent_name
        ));
    }
    if name.is_some() {
        if session.active_turn_id.is_some() || session.turn_start_rx.is_some() {
            return Err(locked);
        }
        if session.model_switch_pending {
            return Err(still_switching(&session.agent_name));
        }
    } else if session.model_reply_rx.is_some() {
        return Ok(format!("{} …", session.agent_name));
    }
    let notice = match &name {
        Some(name) => format!("{} → {name} …", session.agent_name),
        None => format!("{} …", session.agent_name),
    };
    let runtime = Arc::clone(&session.runtime);
    let agent_id = session.agent_id.clone();
    let agent_name = session.agent_name.clone();
    let thread_id = session.thread_id.clone();
    let transport = session.transport.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    session.model_reply_rx = Some(rx);
    session.model_switch_pending = name.is_some();
    tokio::spawn(async move {
        let reply = async {
            let (current, choices) =
                offered_agent_models(&runtime, &agent_id, &workspace, transport.as_deref()).await?;
            let offered: Vec<String> = choices.iter().map(|choice| choice.value.clone()).collect();
            let takes_names = transport.as_deref() == Some("cli");
            let Some(name) = name else {
                return Ok::<_, anyhow::Error>(AgentModelReply::Listed { current, offered });
            };
            let found = choices
                .iter()
                .find(|choice| choice.value == name)
                .or_else(|| {
                    choices
                        .iter()
                        .find(|choice| choice.name.eq_ignore_ascii_case(&name))
                });
            let model = match found {
                Some(choice) => choice.value.clone(),
                None if choices.is_empty() && takes_names => name.clone(),
                None if choices.is_empty() => bail!("{}", no_model_list(&agent_name, false)),
                None => {
                    let offered = offered.into_iter().take(20).collect::<Vec<_>>().join(", ");
                    bail!("{agent_name} does not offer `{name}`. Choose one of: {offered}.");
                }
            };
            let request = UpdateThreadRequest {
                model: Some(model.clone()),
                ..Default::default()
            };
            runtime
                .update_thread_with_shell_policy(&thread_id, request, None, None)
                .await?;
            Ok(AgentModelReply::Switched(model))
        }
        .await;
        let reply = match reply {
            Ok(reply) => reply,
            Err(error) => {
                let offer = external_sign_in::sign_in_for_error(
                    &runtime,
                    &agent_id,
                    transport.as_deref(),
                    &error,
                )
                .await;
                match offer {
                    Some(offer) => AgentModelReply::SignIn(Box::new(offer), error.to_string()),
                    None => AgentModelReply::Failed(error.to_string()),
                }
            }
        };
        let _ = tx.send(reply);
    });
    Ok(notice)
}

fn poll_agent_model_reply(app: &mut App) -> bool {
    let Some(session) = app.external_agent.as_mut() else {
        return false;
    };
    let Some(rx) = session.model_reply_rx.as_mut() else {
        return false;
    };
    let reply = match rx.try_recv() {
        Ok(reply) => reply,
        Err(tokio::sync::oneshot::error::TryRecvError::Empty) => return false,
        Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
            session.model_reply_rx = None;
            session.model_switch_pending = false;
            return false;
        }
    };
    session.model_reply_rx = None;
    let listing = !std::mem::take(&mut session.model_switch_pending);
    let draft = std::mem::take(&mut session.model_list_draft);
    let selectable = app.view_stack.is_empty() && app.composer.input == draft;
    let agent = session.agent_name.clone();
    let content = match reply {
        AgentModelReply::Listed { current, offered } => {
            let current = session.model.clone().or(current);
            let takes_names = session.transport.as_deref() == Some("cli");
            if selectable {
                show_agent_model_list(app, &agent, current.as_deref(), &offered);
                if !offered.is_empty() {
                    return true;
                }
            }
            if offered.is_empty() {
                no_model_list(&agent, takes_names)
            } else {
                let rows: String = offered
                    .iter()
                    .map(|model| {
                        let mark = if current.as_ref() == Some(model) {
                            '●'
                        } else {
                            '○'
                        };
                        format!("\n{mark} {model}")
                    })
                    .collect();
                format!("{agent} · /model <name>{rows}")
            }
        }
        AgentModelReply::Switched(model) => {
            let new = format!("{agent} · {model}");
            let old = session
                .model
                .replace(model)
                .map_or_else(|| agent.clone(), |old| format!("{agent} · {old}"));
            app.tr(MessageId::ModelChanged)
                .replace("{new}", &new)
                .replace("{old}", &old)
        }
        AgentModelReply::SignIn(offer, error) => {
            if selectable && !app.is_loading {
                external_sign_in::offer_sign_in(app, *offer, None);
            }
            error
        }
        AgentModelReply::Failed(error) => {
            if listing && selectable {
                show_agent_model_list(app, &agent, None, &[]);
            }
            error
        }
    };
    app.add_message(HistoryCell::System { content });
    app.needs_redraw = true;
    true
}

pub(crate) fn dispatch_external_turn(app: &mut App, message: QueuedMessage) -> Result<()> {
    let Some(session) = app.external_agent.as_mut() else {
        bail!("no active external agent session");
    };
    if session.active_turn_id.is_some() || session.turn_start_rx.is_some() {
        bail!("an external agent turn is already running");
    }
    if session.model_switch_pending {
        bail!("{}", still_switching(&session.agent_name));
    }
    if session.sign_in.is_running() {
        bail!(external_sign_in::text(app, MessageId::AgentSignInBusy));
    }
    let prompt = message.display.clone();
    let runtime = Arc::clone(&session.runtime);
    let thread_id = session.thread_id.clone();
    let agent_id = session.agent_id.clone();
    let transport = session.transport.clone();
    let posture = approval_wire(app.approval_mode).to_string();
    let mode = app.mode.as_setting().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel();
    session.turn_start_rx = Some(rx);
    session.interrupt_pending = false;

    app.add_message(HistoryCell::User {
        content: message.display,
    });
    app.is_loading = true;
    app.streaming_message_index = None;
    app.needs_redraw = true;

    tokio::spawn(async move {
        let started = runtime
            .start_turn(
                &thread_id,
                StartTurnRequest {
                    prompt: prompt.clone(),
                    permission_posture: Some(posture),
                    mode: Some(mode),
                    ..Default::default()
                },
            )
            .await;
        let result = match started {
            Ok(turn) => Ok(turn.id),
            Err(error) => Err(external_sign_in::turn_start_failure(
                &runtime,
                &agent_id,
                transport.as_deref(),
                prompt,
                error,
            )
            .await),
        };
        let _ = tx.send(result);
    });
    Ok(())
}

pub(crate) fn interrupt_external_turn(app: &mut App) -> bool {
    let Some(session) = app.external_agent.as_mut() else {
        return false;
    };
    if let Some(turn_id) = session.active_turn_id.clone() {
        let runtime = Arc::clone(&session.runtime);
        let thread_id = session.thread_id.clone();
        tokio::spawn(async move {
            let _ = runtime.interrupt_turn(&thread_id, &turn_id).await;
        });
        app.finalize_streaming_assistant_as_interrupted();
        app.needs_redraw = true;
        return true;
    }
    if session.turn_start_rx.is_some() {
        session.interrupt_pending = true;
        app.finalize_streaming_assistant_as_interrupted();
        app.needs_redraw = true;
        return true;
    }
    session.sign_in.cancel()
}

pub(crate) fn handle_external_approval_decision(
    app: &mut App,
    approval_id: &str,
    decision: &ReviewDecision,
) -> Option<bool> {
    let owned = app
        .external_agent
        .as_mut()
        .is_some_and(|session| session.pending_approvals.remove(approval_id));
    if !owned {
        return None;
    }
    let Some(session) = app.external_agent.as_ref() else {
        return Some(false);
    };
    let runtime = Arc::clone(&session.runtime);
    let external_decision = match decision {
        ReviewDecision::Approved => ExternalApprovalDecision::Allow { remember: false },
        ReviewDecision::ApprovedForSession => ExternalApprovalDecision::Allow { remember: true },
        ReviewDecision::Denied | ReviewDecision::Abort => {
            ExternalApprovalDecision::Deny { remember: false }
        }
    };
    let id = approval_id.to_string();
    tokio::spawn(async move {
        let _ = runtime
            .deliver_external_approval(&id, external_decision)
            .await;
    });
    if *decision == ReviewDecision::Abort {
        interrupt_external_turn(app);
    }
    Some(true)
}

pub(crate) fn drain_external_agent_events(
    app: &mut App,
    default_selection: codewhale_runtime::config::ApprovalDefaultSelection,
) -> bool {
    let mut changed = poll_agent_model_reply(app);
    changed |= external_sign_in::poll_sign_in(app);
    let Some(session) = app.external_agent.as_mut() else {
        return changed;
    };

    if let Some(rx) = session.turn_start_rx.as_mut() {
        match rx.try_recv() {
            Ok(Ok(turn_id)) => {
                session.turn_start_rx = None;
                session.active_turn_id = Some(turn_id.clone());
                if std::mem::take(&mut session.interrupt_pending) {
                    let runtime = Arc::clone(&session.runtime);
                    let thread_id = session.thread_id.clone();
                    tokio::spawn(async move {
                        let _ = runtime.interrupt_turn(&thread_id, &turn_id).await;
                    });
                }
                changed = true;
            }
            Ok(Err(failure)) => {
                session.turn_start_rx = None;
                session.active_turn_id = None;
                let interrupted = std::mem::take(&mut session.interrupt_pending);
                app.is_loading = false;
                app.add_message(HistoryCell::System {
                    content: failure.message.clone(),
                });
                app.push_status_toast(failure.message, StatusToastLevel::Error, Some(10_000));
                if let Some(offer) = failure.sign_in.filter(|_| !interrupted) {
                    external_sign_in::offer_sign_in(app, offer, Some(failure.prompt));
                }
                app.needs_redraw = true;
                return true;
            }
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {}
            Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                session.turn_start_rx = None;
                app.is_loading = false;
                changed = true;
            }
        }
    }

    let thread_id = session.thread_id.clone();
    let agent_name = session.agent_name.clone();
    let mut records = Vec::new();
    loop {
        match session.events_rx.try_recv() {
            Ok(record) => {
                if record.thread_id == thread_id {
                    records.push(record);
                }
            }
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
            Err(
                tokio::sync::broadcast::error::TryRecvError::Empty
                | tokio::sync::broadcast::error::TryRecvError::Closed,
            ) => break,
        }
    }

    for record in records {
        apply_external_event(app, &agent_name, record, default_selection);
        changed = true;
    }

    if changed {
        app.needs_redraw = true;
    }
    changed
}

fn append_assistant_delta(app: &mut App, delta: &str) {
    if delta.is_empty() {
        return;
    }
    if let Some(index) = app.streaming_message_index
        && let Some(HistoryCell::Assistant { content, .. }) = app.history.get_mut(index)
    {
        content.push_str(delta);
        app.bump_history_cell(index);
        return;
    }
    app.add_message(HistoryCell::Assistant {
        content: delta.to_string(),
        streaming: true,
    });
    app.streaming_message_index = app.history.len().checked_sub(1);
}

fn finish_streaming_assistant(app: &mut App) {
    if let Some(index) = app.streaming_message_index.take()
        && let Some(HistoryCell::Assistant { streaming, .. }) = app.history.get_mut(index)
    {
        *streaming = false;
        app.bump_history_cell(index);
    }
}

fn is_agent_action(kind: &str) -> bool {
    matches!(kind, "command_execution" | "file_change" | "tool_call")
}

fn remember_announced_title(app: &mut App, item: &serde_json::Value) {
    let text = |key: &str| {
        item.get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    if let Some(session) = app.external_agent.as_mut()
        && is_agent_action(text("kind"))
        && !text("summary").is_empty()
    {
        session
            .announced_titles
            .insert(text("id").to_string(), text("summary").to_string());
    }
}

fn agent_tool_cell(
    item: &serde_json::Value,
    announced_title: Option<&str>,
    agent_name: &str,
    workspace: &Path,
) -> Option<HistoryCell> {
    let text = |key: &str| {
        item.get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    let kind = text("kind");
    if !is_agent_action(kind) {
        return None;
    }
    let detail = text("detail");
    let (input, output) = detail
        .split_once('\n')
        .and_then(|(first, rest)| {
            let input = serde_json::from_str::<serde_json::Value>(first).ok()?;
            input.is_object().then_some((input, rest))
        })
        .unwrap_or((serde_json::Value::Null, detail));
    let bounded = |text: &str| {
        codewhale_util::utils::truncate_with_ellipsis(text.trim(), AGENT_TOOL_TEXT_BYTES, "…")
    };
    let output = Some(bounded(output)).filter(|output| !output.is_empty());
    let status = match text("status") {
        "completed" => ToolStatus::Success,
        "failed" => ToolStatus::Failed,
        _ => ToolStatus::Stopped,
    };
    let agent_kind = item
        .pointer("/metadata/external_agent/kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("other");
    let summary = text("summary");
    let rebuilt_from_detail = summarize_text(detail, summary.chars().count()) == summary;
    let title = match announced_title.filter(|_| rebuilt_from_detail) {
        Some(title) => title,
        None if summary.starts_with('{') => agent_kind,
        None => summary,
    };
    let path = item
        .pointer("/metadata/external_agent/locations/0/path")
        .and_then(serde_json::Value::as_str)
        .map(|path| codewhale_util::utils::workspace_relative(path, workspace));
    let cell = match (kind, path) {
        ("command_execution", _) => ToolCell::Exec(ExecCell {
            command: match input.get("command").or_else(|| input.get("cmd")) {
                Some(serde_json::Value::String(command)) => bounded(
                    &crate::tui::approval::command_with_args(&input)
                        .unwrap_or_else(|| command.clone()),
                ),
                Some(serde_json::Value::Array(parts)) => bounded(
                    &parts
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                _ => title.to_string(),
            },
            description: None,
            status,
            output,
            live_output: None,
            shell_task_id: None,
            owner_agent_id: None,
            owner_agent_name: None,
            started_at: None,
            duration_ms: None,
            stale_elapsed_since_output_ms: None,
            waiting: None,
            source: ExecSource::Assistant,
            interaction: None,
            output_summary: None,
        }),
        ("file_change", Some(path)) => ToolCell::PatchSummary(PatchSummaryCell {
            path,
            summary: title.to_string(),
            status,
            error: output.filter(|_| status == ToolStatus::Failed),
            receipt: None,
        }),
        _ => ToolCell::Generic(GenericToolCell {
            name: match agent_kind {
                "read" => "read_file",
                "search" => "grep_files",
                "fetch" => "fetch_url",
                "edit" | "delete" | "move" => "edit_file",
                _ => agent_name,
            }
            .to_string(),
            status,
            input_summary: Some(title.to_string()),
            output,
            prompts: None,
            spillover_path: None,
            output_summary: None,
            is_diff: false,
        }),
    };
    Some(HistoryCell::Tool(cell))
}

fn apply_external_event(
    app: &mut App,
    agent_name: &str,
    record: RuntimeEventRecord,
    default_selection: codewhale_runtime::config::ApprovalDefaultSelection,
) {
    match record.event.as_str() {
        "executor.started" => {
            if let Some(model) = record.payload.get("model").and_then(|value| value.as_str())
                && let Some(session) = app.external_agent.as_mut()
            {
                session.model = Some(model.to_string());
            }
        }
        "turn.started" => {
            if let Some(turn_id) = record.turn_id
                && let Some(session) = app.external_agent.as_mut()
            {
                session.active_turn_id = Some(turn_id);
            }
            app.is_loading = true;
        }
        "item.delta" => {
            let kind = record
                .payload
                .get("kind")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let delta = record
                .payload
                .get("delta")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            if kind == "agent_message" {
                append_assistant_delta(app, delta);
            } else if kind == "agent_reasoning" && !delta.is_empty() {
                app.replace_progress_notice(
                    crate::tui::app::StatusToastKind::ExternalAgent,
                    app.tr(MessageId::ExternalAgentThinkingStatus)
                        .replace("{agent}", agent_name),
                );
            }
        }
        "item.started" => {
            if let Some(item) = record.payload.get("item") {
                remember_announced_title(app, item);
                let kind = item
                    .get("kind")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                let summary = item
                    .get("summary")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                if is_agent_action(kind) && !summary.is_empty() {
                    app.replace_progress_notice(
                        crate::tui::app::StatusToastKind::ExternalAgent,
                        format!("{agent_name}: {summary}"),
                    );
                }
            }
        }
        "tool.execution_started" => {
            if let Some(item) = record.payload.get("item") {
                remember_announced_title(app, item);
            }
        }
        "item.completed" | "item.failed" | "item.interrupted" | "item.canceled" => {
            if let Some(item) = record.payload.get("item") {
                let kind = item
                    .get("kind")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                if record.event == "item.completed" && kind == "agent_message" {
                    if app.streaming_message_index.is_some() {
                        finish_streaming_assistant(app);
                    } else {
                        let text = item
                            .get("detail")
                            .and_then(|value| value.as_str())
                            .or_else(|| item.get("summary").and_then(|value| value.as_str()))
                            .unwrap_or_default();
                        if !text.is_empty() {
                            app.add_message(HistoryCell::Assistant {
                                content: text.to_string(),
                                streaming: false,
                            });
                        }
                    }
                } else {
                    let announced = app.external_agent.as_mut().and_then(|session| {
                        let id = item.get("id").and_then(|value| value.as_str())?;
                        session.announced_titles.remove(id)
                    });
                    if let Some(cell) =
                        agent_tool_cell(item, announced.as_deref(), agent_name, &app.workspace)
                    {
                        app.add_message(cell);
                    }
                }
            }
        }
        "approval.required" => {
            let approval_id = record
                .payload
                .get("approval_id")
                .or_else(|| record.payload.get("id"))
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            if approval_id.is_empty() {
                return;
            }
            let tool_name = record
                .payload
                .get("tool_name")
                .and_then(|value| value.as_str())
                .unwrap_or("external_tool");
            let fallback_desc = app.tr(MessageId::ExternalAgentToolCallFallback);
            let description = record
                .payload
                .get("description")
                .or_else(|| record.payload.get("summary"))
                .and_then(|value| value.as_str())
                .unwrap_or(fallback_desc.as_ref());
            let params = record
                .payload
                .get("input")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let mut request = ApprovalRequest::new_with_intent(
                approval_id,
                tool_name,
                description,
                &params,
                approval_id,
                None,
                &app.workspace,
            );
            request.lead_with_agent_title(description);
            if let Some(session) = app.external_agent.as_mut() {
                session.pending_approvals.insert(approval_id.to_string());
            }
            app.view_stack
                .push(ApprovalView::new_with_default_selection(
                    request,
                    app.ui_locale,
                    default_selection,
                ));
        }
        "turn.completed" => {
            let status = record
                .payload
                .pointer("/turn/status")
                .and_then(|value| value.as_str())
                .unwrap_or("completed");
            let had_pending_approvals = app.external_agent.as_mut().is_some_and(|session| {
                session.active_turn_id = None;
                session.interrupt_pending = false;
                session.announced_titles.clear();
                let had = !session.pending_approvals.is_empty();
                session.pending_approvals.clear();
                had
            });
            if had_pending_approvals && app.view_stack.top_kind() == Some(ModalKind::Approval) {
                let _ = app.view_stack.pop();
            }
            app.is_loading = false;
            app.retire_progress_notice(crate::tui::app::StatusToastKind::ExternalAgent);
            match status {
                "failed" => {
                    finish_streaming_assistant(app);
                    let fallback = app.tr(MessageId::ExternalAgentTurnFailedFallback);
                    let error = record
                        .payload
                        .pointer("/turn/error")
                        .and_then(|value| value.as_str())
                        .or_else(|| record.payload.get("error").and_then(|value| value.as_str()))
                        .unwrap_or(fallback.as_ref());
                    let detail = format!("{agent_name}: {error}");
                    app.add_message(HistoryCell::System {
                        content: detail.clone(),
                    });
                    app.push_status_toast(detail, StatusToastLevel::Error, Some(10_000));
                }
                "interrupted" => {
                    app.finalize_streaming_assistant_as_interrupted();
                    app.show_event_notice(
                        app.tr(MessageId::ExternalAgentTurnInterruptedStatus)
                            .replace("{agent}", agent_name),
                        StatusToastLevel::Warning,
                    );
                }
                _ => {
                    finish_streaming_assistant(app);
                }
            }
        }
        _ => {}
    }
}

pub fn format_agent_not_runnable_error(row: &ExternalAgentDiscoveryRow) -> String {
    let mut parts = Vec::new();
    if let Some(reason) = row
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(reason.to_string());
    } else {
        parts.push(format!("{} is not ready to run via ACP.", row.name));
    }
    if row.needs_update
        && let Some(upgrade) = row
            .upgrade
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && !parts.iter().any(|p| p.contains(upgrade))
    {
        parts.push(format!("Update with `{upgrade}`."));
    } else if row.state == "not_installed"
        && !row.website.trim().is_empty()
        && !parts.iter().any(|p| p.contains(row.website.trim()))
    {
        parts.push(format!("See {}.", row.website.trim()));
    } else if row.state == "installed"
        && !row.needs_update
        && row.reason_code.as_deref() != Some("adapter_missing")
        && let Some(login) = row
            .login
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && !parts.iter().any(|p| p.contains(login))
    {
        parts.push(format!("Sign in with `{login}`."));
    }
    format!(
        "External agent `{}` ({}) cannot run: {}",
        row.id,
        row.name,
        parts.join(" ")
    )
}

pub fn format_unknown_agent_error(agent_id: &str) -> String {
    let mut known: Vec<String> = AGENTS.iter().map(|agent| agent.id.to_string()).collect();
    for custom in custom_agents() {
        known.push(custom.id);
    }
    format!(
        "Unknown external agent `{agent_id}`. Recognized agent ids: {}.",
        known.join(", ")
    )
}

pub async fn validate_external_agent_for_cli(agent_id: &str) -> Result<ExternalAgentDiscoveryRow> {
    let trimmed = agent_id.trim();
    if trimmed.is_empty() {
        bail!("--agent requires a non-empty agent id");
    }
    let Some(row) = discover_external_agent(trimmed).await else {
        return Err(anyhow!(format_unknown_agent_error(trimmed)));
    };
    if !row.runnable {
        return Err(anyhow!(format_agent_not_runnable_error(&row)));
    }
    Ok(row)
}

#[cfg(unix)]
#[cfg(test)]
mod leave_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_plan_posture_outranks_config_yolo_flag() {
        let config = Config::default();
        assert_eq!(
            resolve_external_agent_posture(
                Some(codewhale_engine::runtime_options::PermissionMode::Plan),
                true,
                &config,
            ),
            ("ask", "plan")
        );
        assert_eq!(
            resolve_external_agent_posture(None, true, &config),
            ("full-access", "yolo")
        );
    }

    #[test]
    fn format_agent_not_runnable_error_includes_reason_and_login() {
        let row = ExternalAgentDiscoveryRow {
            id: "antigravity".to_string(),
            name: "Antigravity".to_string(),
            state: "installed".to_string(),
            version: Some("1.0.0".to_string()),
            acp: Some("unreachable".to_string()),
            transport: None,
            transports: Vec::new(),
            website: "https://antigravity.google/docs/cli/acp/".to_string(),
            min_version: Some("1.5.0".to_string()),
            upgrade: Some("agy update".to_string()),
            login: Some("agy acp --login".to_string()),
            adapter: None,
            adapter_installed: false,
            needs_update: true,
            runnable: false,
            custom: false,
            reason_code: Some("below_min_version".to_string()),
            reason: Some(
                "Version 1.0.0 is installed; Codewhale needs 1.5.0 or newer to drive it."
                    .to_string(),
            ),
        };
        let message = format_agent_not_runnable_error(&row);
        assert!(message.contains("antigravity"));
        assert!(message.contains("Antigravity"));
        assert!(message.contains("1.5.0"));
        assert!(message.contains("agy update"));
        assert!(!message.contains("agy acp --login"));
    }

    #[test]
    fn resolve_external_agent_posture_preserves_permission_modes() {
        use codewhale_engine::runtime_options::PermissionMode;
        let config = Config::default();
        assert_eq!(
            resolve_external_agent_posture(Some(PermissionMode::Plan), false, &config),
            ("ask", "plan")
        );
        assert_eq!(
            resolve_external_agent_posture(Some(PermissionMode::AcceptEdits), false, &config),
            ("accept-edits", "agent")
        );
        assert_eq!(
            resolve_external_agent_posture(Some(PermissionMode::AutoReview), false, &config),
            ("auto", "agent")
        );
        assert_eq!(
            resolve_external_agent_posture(Some(PermissionMode::Ask), false, &config),
            ("ask", "agent")
        );
        assert_eq!(
            resolve_external_agent_posture(Some(PermissionMode::FullAccess), false, &config),
            ("full-access", "yolo")
        );
        assert_eq!(
            resolve_external_agent_posture(None, true, &config),
            ("full-access", "yolo")
        );
    }

    #[test]
    fn apply_external_event_handles_failed_and_interrupted_turn_completed_and_pops_approval() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config::default();
        let options = crate::tui::app::TuiOptions {
            model: "deepseek-chat".to_string(),
            workspace: temp.path().to_path_buf(),
            config_path: None,
            config_profile: None,
            allow_shell: false,
            use_mouse_capture: false,
            use_bracketed_paste: false,
            max_subagents: 1,
            skills_dir: temp.path().join("skills"),
            memory_path: temp.path().join("memory"),
            mcp_config_path: temp.path().join("mcp.json"),
            use_memory: false,
            start_in_agent_mode: false,
            skip_onboarding: true,
            yolo: false,
            resume_session_id: None,
            initial_input: None,
            startup_notice: None,
        };
        let mut app = App::new(options, &config);
        app.is_loading = true;
        apply_external_event(
            &mut app,
            "OpenCode",
            RuntimeEventRecord {
                schema_version: 1,
                seq: 1,
                timestamp: chrono::Utc::now(),
                thread_id: "thr_1".to_string(),
                turn_id: Some("turn_1".to_string()),
                item_id: None,
                event: "turn.completed".to_string(),
                payload: serde_json::json!({
                    "turn": {
                        "id": "turn_1",
                        "status": "failed",
                        "error": "auth expired"
                    }
                }),
            },
            Default::default(),
        );
        assert!(!app.is_loading);
        assert!(app.history.iter().any(|cell| matches!(
            cell,
            HistoryCell::System { content } if content.contains("OpenCode: auth expired")
        )));

        app.is_loading = true;
        apply_external_event(
            &mut app,
            "OpenCode",
            RuntimeEventRecord {
                schema_version: 1,
                seq: 2,
                timestamp: chrono::Utc::now(),
                thread_id: "thr_1".to_string(),
                turn_id: Some("turn_2".to_string()),
                item_id: None,
                event: "turn.completed".to_string(),
                payload: serde_json::json!({
                    "turn": {
                        "id": "turn_2",
                        "status": "interrupted"
                    }
                }),
            },
            Default::default(),
        );
        assert!(!app.is_loading);
        assert!(
            app.visible_notice_text()
                .as_deref()
                .is_some_and(|msg| msg.contains("OpenCode"))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn liveness_watchdog_and_startup_interrupt_respect_external_agent_session() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("tempdir");
        let script_path = temp.path().join("fake-acp-2.sh");
        std::fs::write(&script_path, "#!/bin/sh\nexit 0\n").expect("write script");
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let custom_json = serde_json::json!([{
            "id": "test-acp-liveness",
            "name": "Test ACP Liveness",
            "binary": script_path.display().to_string(),
            "args": []
        }])
        .to_string();
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _runtime_dir_guard = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_RUNTIME_DIR",
            temp.path().join("runtime"),
        );
        let _env_guard = codewhale_engine::test_support::EnvVarGuard::set(
            codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
            custom_json,
        );
        let config = Config::default();
        let mut session = create_external_agent_session(
            &config,
            temp.path().to_path_buf(),
            "ask",
            "agent",
            "test-acp-liveness".to_string(),
            Some("Test ACP Liveness".to_string()),
            Arc::new(codewhale_plugins::PluginRegistry::default()),
        )
        .await
        .expect("ACP thread created");
        let runtime = Arc::clone(&session.runtime);
        let (_tx, rx) = tokio::sync::oneshot::channel::<Result<String, TurnStartFailure>>();
        session.turn_start_rx = Some(rx);

        let options = crate::tui::app::TuiOptions {
            model: "deepseek-chat".to_string(),
            workspace: temp.path().to_path_buf(),
            config_path: None,
            config_profile: None,
            allow_shell: false,
            use_mouse_capture: false,
            use_bracketed_paste: false,
            max_subagents: 1,
            skills_dir: temp.path().join("skills"),
            memory_path: temp.path().join("memory"),
            mcp_config_path: temp.path().join("mcp.json"),
            use_memory: false,
            start_in_agent_mode: false,
            skip_onboarding: true,
            yolo: false,
            resume_session_id: None,
            initial_input: None,
            startup_notice: None,
        };
        let mut app = App::new(options, &config);
        app.runtime_turn_status = Some("completed".to_string());
        app.is_loading = true;
        app.external_agent = Some(session);

        assert!(!crate::tui::ui::reconcile_turn_liveness(
            &mut app,
            std::time::Instant::now(),
            false,
        ));
        assert!(app.is_loading);

        assert!(interrupt_external_turn(&mut app));
        assert!(app.external_agent.as_ref().unwrap().interrupt_pending);

        app.launch.visible = false;
        app.history.clear();
        app.onboarding_needs_api_key = true;
        app.setup_opened_from_home = true;
        crate::tui::ui::return_home_after_setup(&mut app);
        assert!(!app.launch.visible);

        let _ = runtime.shutdown_and_wait().await;
    }

    #[test]
    fn format_unknown_agent_error_lists_recognized_agents() {
        let message = format_unknown_agent_error("no-such-agent");
        assert!(message.contains("no-such-agent"));
        assert!(message.contains("antigravity"));
        assert!(message.contains("opencode"));
        assert!(message.contains("copilot"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn create_external_agent_session_wires_acp_executor_and_footer_display() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("tempdir");
        let script_path = temp.path().join("fake-acp.sh");
        std::fs::write(&script_path, "#!/bin/sh\nexit 0\n").expect("write script");
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");

        let custom_json = serde_json::json!([{
            "id": "test-acp-agent",
            "name": "Test ACP Agent",
            "binary": script_path.display().to_string(),
            "args": []
        }])
        .to_string();
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _runtime_dir_guard = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_RUNTIME_DIR",
            temp.path().join("runtime"),
        );
        let _env_guard = codewhale_engine::test_support::EnvVarGuard::set(
            codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
            custom_json,
        );

        let config = Config::default();
        let session = create_external_agent_session(
            &config,
            temp.path().to_path_buf(),
            "ask",
            "agent",
            "test-acp-agent".to_string(),
            Some("Test ACP Agent".to_string()),
            Arc::new(codewhale_plugins::PluginRegistry::default()),
        )
        .await
        .expect("ACP thread should be created");

        assert_eq!(session.agent_id, "test-acp-agent");
        assert_eq!(session.agent_name, "Test ACP Agent");

        let thread = session
            .runtime
            .get_thread(&session.thread_id)
            .await
            .expect("thread record exists");
        let executor = thread.executor.expect("thread has ACP executor");
        assert_eq!(executor.kind, EXECUTOR_KIND_ACP);
        assert_eq!(executor.agent_id, "test-acp-agent");

        let mut options = crate::tui::app::TuiOptions {
            model: "deepseek-chat".to_string(),
            workspace: temp.path().to_path_buf(),
            config_path: None,
            config_profile: None,
            allow_shell: false,
            use_mouse_capture: false,
            use_bracketed_paste: false,
            max_subagents: 1,
            skills_dir: temp.path().join("skills"),
            memory_path: temp.path().join("memory"),
            mcp_config_path: temp.path().join("mcp.json"),
            use_memory: false,
            start_in_agent_mode: false,
            skip_onboarding: true,
            yolo: false,
            resume_session_id: None,
            initial_input: None,
            startup_notice: None,
        };
        options.workspace = temp.path().to_path_buf();
        let mut app = App::new(options, &config);
        let runtime = Arc::clone(&session.runtime);
        app.external_agent = Some(session);

        assert_eq!(app.model_display_label(), "Test ACP Agent");
        assert_eq!(
            app.effective_route_identity_display(),
            ("ACP".to_string(), "Test ACP Agent".to_string())
        );
        assert_eq!(app.provable_reasoning_effort_label(), None);

        let thread_id = app
            .external_agent
            .as_ref()
            .map(|session| session.thread_id.clone())
            .expect("session");
        let started = serde_json::from_value::<RuntimeEventRecord>(serde_json::json!({
            "seq": 1,
            "timestamp": "2026-12-23T00:00:00Z",
            "thread_id": thread_id,
            "event": "executor.started",
            "payload": { "model": "model-b" },
        }))
        .expect("event record");
        apply_external_event(&mut app, "Test ACP Agent", started, Default::default());
        assert_eq!(
            app.effective_route_identity_display(),
            ("Test ACP Agent".to_string(), "model-b".to_string())
        );

        let _ = runtime.shutdown_and_wait().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_custom_command_line_agent_keeps_its_own_model() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("tempdir");
        let script_path = temp.path().join("fake-cli.sh");
        std::fs::write(&script_path, "#!/bin/sh\nexit 0\n").expect("write script");
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let custom_json = serde_json::json!([{
            "id": "test-cli-agent",
            "name": "Test CLI Agent",
            "binary": script_path.display().to_string(),
            "args": [],
            "transport": "cli"
        }])
        .to_string();
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _runtime_dir_guard = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_RUNTIME_DIR",
            temp.path().join("runtime"),
        );
        let _env_guard = codewhale_engine::test_support::EnvVarGuard::set(
            codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
            custom_json,
        );

        let config = Config::default();
        let session = create_external_agent_session(
            &config,
            temp.path().to_path_buf(),
            "ask",
            "agent",
            "test-cli-agent".to_string(),
            Some("Test CLI Agent".to_string()),
            Arc::new(codewhale_plugins::PluginRegistry::default()),
        )
        .await
        .expect("CLI thread should be created");
        assert_eq!(session.transport.as_deref(), Some("cli"));

        let options = crate::tui::test_support::test_tui_options(temp.path());
        let mut app = App::new(options, &config);
        let runtime = Arc::clone(&session.runtime);
        app.external_agent = Some(session);

        for name in [Some("model-b"), None] {
            let error = request_agent_models(&mut app, name).expect_err("refused");
            assert!(error.contains("its own settings"), "{error}");
        }
        assert_eq!(app.external_agent.as_ref().unwrap().model, None);

        let _ = runtime.shutdown_and_wait().await;
    }

    #[cfg(unix)]
    pub(super) fn fake_acp_agent(dir: &Path) -> String {
        use std::os::unix::fs::PermissionsExt;

        let script_path = dir.join("fake-agent.sh");
        std::fs::write(&script_path, "#!/bin/sh\nexit 0\n").expect("write script");
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        serde_json::json!([{
            "id": "fake-agent",
            "name": "Fake Agent",
            "binary": script_path.display().to_string(),
            "args": []
        }])
        .to_string()
    }

    #[cfg(unix)]
    pub(super) async fn fake_agent_session(
        config: &Config,
        workspace: &Path,
    ) -> ExternalAgentSession {
        create_external_agent_session(
            config,
            workspace.to_path_buf(),
            "ask",
            "agent",
            "fake-agent".to_string(),
            Some("Fake Agent".to_string()),
            Arc::new(codewhale_plugins::PluginRegistry::default()),
        )
        .await
        .expect("agent session")
    }

    #[test]
    fn an_agent_store_keeps_its_directory_without_a_runtime_override() {
        let temp = tempfile::tempdir().expect("tempdir");
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _home = codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let _primary = codewhale_engine::test_support::EnvVarGuard::remove("CODEWHALE_RUNTIME_DIR");
        let _legacy = codewhale_engine::test_support::EnvVarGuard::remove("DEEPSEEK_RUNTIME_DIR");
        let tasks = temp.path().join("tasks");

        assert_eq!(
            agent_store_config(tasks.clone()).data_dir,
            tasks.join("runtime")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_agent_session_leaves_the_runtime_override_to_the_host_store() {
        let temp = tempfile::tempdir().expect("tempdir");
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _runtime_dir_guard = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_RUNTIME_DIR",
            temp.path().join("runtime"),
        );
        let _env_guard = codewhale_engine::test_support::EnvVarGuard::set(
            codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
            fake_acp_agent(temp.path()),
        );
        let config = Config::default();
        let session = fake_agent_session(&config, temp.path()).await;

        let host = RuntimeThreadManager::open(
            config.clone(),
            temp.path().to_path_buf(),
            RuntimeThreadManagerConfig::for_session(temp.path().join("tasks"), "host"),
        )
        .expect("the host store opens while the agent session holds its own");
        assert_eq!(
            agent_store_config(temp.path().join("tasks")).data_dir,
            temp.path().join("runtime").join(AGENT_STORE_DIR)
        );

        let _ = host.shutdown_and_wait().await;
        let _ = session.runtime.shutdown_and_wait().await;
    }

    #[cfg(unix)]
    fn runtime_event(event: &str, payload: serde_json::Value) -> RuntimeEventRecord {
        serde_json::from_value(serde_json::json!({
            "seq": 1,
            "timestamp": "2026-12-23T00:00:00Z",
            "thread_id": "thr_1",
            "event": event,
            "payload": payload,
        }))
        .expect("event record")
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn esc_ctrl_c_and_stop_words_reach_the_agent_and_leave_no_blocker() {
        let temp = tempfile::tempdir().expect("tempdir");
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _home = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_HOME",
            temp.path().join("home"),
        );
        let _runtime_dir_guard = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_RUNTIME_DIR",
            temp.path().join("runtime"),
        );
        let _env_guard = codewhale_engine::test_support::EnvVarGuard::set(
            codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
            fake_acp_agent(temp.path()),
        );
        let config = Config::default();
        let session = fake_agent_session(&config, temp.path()).await;
        let runtime = Arc::clone(&session.runtime);
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(temp.path()),
        );
        app.external_agent = Some(session);
        let engine = codewhale_engine::core::engine::mock_engine_handle();
        let mut text = String::new();
        let mut clock = codewhale_tui_kit::streaming::StreamDisplayClock::default();

        for stop in ["Esc", "Ctrl+C", "stop word"] {
            let (_start, rx) = tokio::sync::oneshot::channel();
            app.external_agent
                .as_mut()
                .expect("agent session")
                .turn_start_rx = Some(rx);
            app.is_loading = true;
            match stop {
                "Esc" => {
                    crate::tui::ui::escape_cancel_request(
                        &mut app,
                        &engine.handle,
                        &mut text,
                        &mut clock,
                    );
                }
                "Ctrl+C" => {
                    crate::tui::ui::ctrl_c_cancel_turn(
                        &mut app,
                        &engine.handle,
                        &mut text,
                        &mut clock,
                    );
                }
                _ => {
                    crate::tui::ui::attempt_steer_with_queue_fallback(
                        &mut app,
                        &config,
                        &engine.handle,
                        QueuedMessage::new("stop".to_string(), None),
                        crate::tui::ui::DispatchRecovery::Immediate,
                    );
                }
            }
            let session = app.external_agent.as_mut().expect("agent session");
            assert!(std::mem::take(&mut session.interrupt_pending), "{stop}");
            assert!(!app.session_transition_blockers().is_empty(), "{stop}");
            app.external_agent
                .as_mut()
                .expect("agent session")
                .turn_start_rx = None;

            apply_external_event(
                &mut app,
                "Fake Agent",
                runtime_event(
                    "turn.completed",
                    serde_json::json!({ "turn": { "status": "interrupted" } }),
                ),
                Default::default(),
            );
            assert_eq!(
                app.session_transition_blockers(),
                Vec::<String>::new(),
                "{stop}"
            );
        }
        assert!(!engine.cancel_token.is_cancelled());

        let _ = runtime.shutdown_and_wait().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_interrupted_action_keeps_the_title_it_announced() {
        let temp = tempfile::tempdir().expect("tempdir");
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _runtime_dir_guard = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_RUNTIME_DIR",
            temp.path().join("runtime"),
        );
        let _env_guard = codewhale_engine::test_support::EnvVarGuard::set(
            codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
            fake_acp_agent(temp.path()),
        );
        let config = Config::default();
        let session = fake_agent_session(&config, temp.path()).await;
        let runtime = Arc::clone(&session.runtime);
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(temp.path()),
        );
        app.external_agent = Some(session);

        let before = app.history.len();
        for (event, id, status, summary, detail) in [
            (
                "item.started",
                "item_1",
                "in_progress",
                "Run cargo test",
                "",
            ),
            ("item.started", "item_2", "in_progress", "Run lint", ""),
            ("item.interrupted", "item_1", "interrupted", "", ""),
            ("item.failed", "item_2", "failed", "Run clippy", "1 error\n"),
        ] {
            let item = serde_json::json!({
                "id": id,
                "kind": "command_execution",
                "status": status,
                "summary": summary,
                "detail": detail,
            });
            apply_external_event(
                &mut app,
                "Fake Agent",
                runtime_event(event, serde_json::json!({ "item": item })),
                Default::default(),
            );
        }

        assert!(matches!(
            &app.history[before..],
            [
                HistoryCell::Tool(ToolCell::Exec(stopped)),
                HistoryCell::Tool(ToolCell::Exec(failed)),
            ] if stopped.command == "Run cargo test"
                && stopped.status == ToolStatus::Stopped
                && failed.command == "Run clippy"
                && failed.status == ToolStatus::Failed
        ));

        let _ = runtime.shutdown_and_wait().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn switching_agents_keeps_the_open_store_and_the_old_agent_on_failure() {
        let temp = tempfile::tempdir().expect("tempdir");
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _runtime_dir_guard = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_RUNTIME_DIR",
            temp.path().join("runtime"),
        );
        let mut agents: Vec<serde_json::Value> =
            serde_json::from_str(&fake_acp_agent(temp.path())).expect("agent list");
        let mut second = agents[0].clone();
        second["id"] = "second-agent".into();
        second["name"] = "Second Agent".into();
        agents.push(second);
        let _env_guard = codewhale_engine::test_support::EnvVarGuard::set(
            codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
            serde_json::Value::Array(agents).to_string(),
        );
        let config = Config::default();
        let session = fake_agent_session(&config, temp.path()).await;
        let runtime = Arc::clone(&session.runtime);
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(temp.path()),
        );
        app.external_agent = Some(session);
        let agent = |app: &App| {
            app.external_agent
                .as_ref()
                .expect("agent session")
                .agent_id
                .clone()
        };
        let switch = async |app: &mut App, id: &str| {
            Box::pin(switch_to_external_agent(
                app,
                &config,
                id.to_string(),
                id.to_string(),
                false,
            ))
            .await
        };

        app.onboarding = OnboardingState::Provider;
        app.onboarding_needs_api_key = true;
        app.trust_mode = false;
        assert!(!switch(&mut app, "no-such-agent").await);
        assert_eq!(app.onboarding, OnboardingState::Provider);
        assert_eq!(agent(&app), "fake-agent");

        app.external_agent.as_mut().unwrap().active_turn_id = Some("turn_1".to_string());
        assert!(!switch(&mut app, "second-agent").await);
        assert_eq!(agent(&app), "fake-agent");
        app.external_agent.as_mut().unwrap().active_turn_id = None;

        assert_eq!(app.onboarding, OnboardingState::Provider);
        assert!(switch(&mut app, "second-agent").await);
        assert_eq!(app.onboarding, OnboardingState::TrustDirectory);
        assert!(!app.onboarding_needs_api_key);
        assert_eq!(agent(&app), "second-agent");
        assert!(Arc::ptr_eq(
            &app.external_agent.as_ref().unwrap().runtime,
            &runtime
        ));

        let _ = runtime.shutdown_and_wait().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bare_model_offers_the_agents_models_and_keeps_the_agent_on_enter() {
        use crate::tui::views::ViewEvent;
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let temp = tempfile::tempdir().expect("tempdir");
        let _env_lock = codewhale_engine::test_support::lock_test_env();
        let _runtime_dir_guard = codewhale_engine::test_support::EnvVarGuard::set(
            "CODEWHALE_RUNTIME_DIR",
            temp.path().join("runtime"),
        );
        let _env_guard = codewhale_engine::test_support::EnvVarGuard::set(
            codewhale_engine::fleet::agents::CUSTOM_AGENTS_ENV,
            fake_acp_agent(temp.path()),
        );
        let config = Config::default();
        let session = fake_agent_session(&config, temp.path()).await;
        let runtime = Arc::clone(&session.runtime);
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(temp.path()),
        );
        app.external_agent = Some(session);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let list_models = |app: &mut App| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let reply = AgentModelReply::Listed {
                current: Some("model-a".to_string()),
                offered: vec!["model-a".to_string(), "model-b".to_string()],
            };
            assert!(tx.send(reply).is_ok());
            app.external_agent
                .as_mut()
                .expect("agent session")
                .model_reply_rx = Some(rx);
            assert!(drain_external_agent_events(app, Default::default()));
            assert_eq!(app.view_stack.top_kind(), Some(ModalKind::ContextMenu));
        };

        list_models(&mut app);
        assert!(matches!(
            app.view_stack.handle_key(key(KeyCode::Enter)).as_slice(),
            [ViewEvent::ContextMenuSelected {
                action: ContextMenuAction::Dismiss
            }]
        ));

        list_models(&mut app);
        assert!(app.view_stack.handle_key(key(KeyCode::Down)).is_empty());
        assert!(matches!(
            app.view_stack.handle_key(key(KeyCode::Enter)).as_slice(),
            [ViewEvent::ContextMenuSelected {
                action: ContextMenuAction::Row(SidebarRowAction::Command(command))
            }] if command == "/model model-b"
        ));

        list_models(&mut app);
        assert!(matches!(
            app.view_stack
                .handle_key(key(KeyCode::Char('3')))
                .as_slice(),
            [ViewEvent::ContextMenuSelected {
                action: ContextMenuAction::CodewhaleModelPicker
            }]
        ));

        let (tx, rx) = tokio::sync::oneshot::channel();
        assert!(
            tx.send(AgentModelReply::Failed("no list".to_string()))
                .is_ok()
        );
        app.external_agent
            .as_mut()
            .expect("agent session")
            .model_reply_rx = Some(rx);
        assert!(drain_external_agent_events(&mut app, Default::default()));
        assert!(matches!(
            app.view_stack
                .handle_key(key(KeyCode::Char('2')))
                .as_slice(),
            [ViewEvent::ContextMenuSelected {
                action: ContextMenuAction::CodewhaleModelPicker
            }]
        ));

        app.model_picker_memory = Some(crate::tui::app::ModelPickerMemory {
            catalog_view: false,
            view: Some("coding".to_string()),
            selected_row_id: None,
        });
        let picker = crate::tui::model_picker::ModelPickerView::new(&app, &config);
        app.view_stack.push(picker);
        assert!(matches!(
            app.view_stack.handle_key(key(KeyCode::Enter)).as_slice(),
            [ViewEvent::ExternalAgentSelected { agent_id, .. }] if agent_id == "fake-agent"
        ));

        let _ = runtime.shutdown_and_wait().await;
    }

    #[test]
    fn finished_agent_actions_are_kept_in_the_transcript() {
        let temp = tempfile::tempdir().expect("tempdir");
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(temp.path()),
        );
        let before = app.history.len();
        let path = app.workspace.join("notes.txt");
        let items = [
            (
                "item.completed",
                serde_json::json!({
                    "kind": "command_execution",
                    "status": "completed",
                    "summary": "Run ls",
                    "detail": "{\"command\":\"ls\",\"args\":[\"-la\"]}\ntotal 0\n",
                }),
            ),
            (
                "item.completed",
                serde_json::json!({
                    "kind": "file_change",
                    "status": "completed",
                    "summary": "Write notes.txt",
                    "detail": "Changed notes.txt\n",
                    "metadata": {
                        "external_agent": { "kind": "edit", "locations": [{ "path": path }] }
                    },
                }),
            ),
            (
                "item.failed",
                serde_json::json!({
                    "kind": "tool_call",
                    "status": "failed",
                    "summary": "Read missing.txt",
                    "detail": "No such file\n",
                    "metadata": { "external_agent": { "kind": "read" } },
                }),
            ),
        ];
        for (seq, (event, item)) in items.into_iter().enumerate() {
            let record = serde_json::from_value::<RuntimeEventRecord>(serde_json::json!({
                "seq": seq,
                "timestamp": "2026-12-23T00:00:00Z",
                "thread_id": "thr_1",
                "event": event,
                "payload": { "item": item },
            }))
            .expect("event record");
            apply_external_event(&mut app, "Fake Agent", record, Default::default());
        }

        assert!(matches!(
            &app.history[before..],
            [
                HistoryCell::Tool(ToolCell::Exec(command)),
                HistoryCell::Tool(ToolCell::PatchSummary(change)),
                HistoryCell::Tool(ToolCell::Generic(read)),
            ] if command.command == "ls -la"
                && command.status == ToolStatus::Success
                && change.path == "notes.txt"
                && read.name == "read_file"
                && read.status == ToolStatus::Failed
        ));
    }
}
