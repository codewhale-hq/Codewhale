use super::*;
use codewhale_engine::mcp::oauth::{self, McpOAuthAccount, McpOAuthIntent};
use std::collections::HashMap;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

pub(super) struct McpAuthRegistry {
    slots: parking_lot::Mutex<HashMap<String, Arc<McpAuthSlot>>>,
}

impl Default for McpAuthRegistry {
    fn default() -> Self {
        Self {
            slots: parking_lot::Mutex::new(HashMap::new()),
        }
    }
}

impl McpAuthRegistry {
    fn slot(&self, name: &str) -> Arc<McpAuthSlot> {
        let mut slots = self.slots.lock();
        Arc::clone(slots.entry(name.to_string()).or_insert_with(|| {
            Arc::new(McpAuthSlot {
                op: AsyncMutex::new(()),
                state: parking_lot::Mutex::new(McpAuthState {
                    flow: None,
                    terminal: None,
                }),
            })
        }))
    }
}

struct McpAuthSlot {
    op: AsyncMutex<()>,
    state: parking_lot::Mutex<McpAuthState>,
}

struct McpAuthState {
    flow: Option<McpAuthFlow>,
    terminal: Option<McpAuthTerminal>,
}

struct McpAuthFlow {
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<()>,
    authorization_url: Arc<std::sync::Mutex<String>>,
    prompt: Arc<std::sync::Mutex<String>>,
    previous_grant_cleared: bool,
    outcome: Arc<std::sync::Mutex<Option<FlowOutcome>>>,
}

struct McpAuthTerminal {
    state: &'static str,
    error: Option<String>,
    account: Option<McpOAuthAccount>,
}

#[derive(Clone)]
enum FlowOutcome {
    Connected { account: Option<McpOAuthAccount> },
    Failed(String),
    Cancelled,
}

fn settle_slot(state: &mut McpAuthState) {
    let cleared = state
        .flow
        .as_ref()
        .is_some_and(|flow| flow.previous_grant_cleared);
    let ready = state
        .flow
        .as_ref()
        .and_then(|flow| flow.outcome.lock().ok().and_then(|mut cell| cell.take()));
    let Some(outcome) = ready else {
        return;
    };
    state.flow = None;
    state.terminal = Some(match outcome {
        FlowOutcome::Connected { account } => McpAuthTerminal {
            state: "connected",
            error: None,
            account,
        },
        FlowOutcome::Failed(error) => McpAuthTerminal {
            state: "failed",
            error: Some(error),
            account: None,
        },
        FlowOutcome::Cancelled => McpAuthTerminal {
            state: if cleared { "signed_out" } else { "idle" },
            error: None,
            account: None,
        },
    });
}

async fn stop_flow(flow: McpAuthFlow) {
    let McpAuthFlow {
        cancel, mut task, ..
    } = flow;
    cancel.cancel();
    if tokio::time::timeout(Duration::from_secs(30), &mut task)
        .await
        .is_err()
    {
        task.abort();
        let _ = task.await;
    }
}

async fn resolve_server_cfg(
    state: &RuntimeApiState,
    name: &str,
) -> Result<codewhale_mcp::config::McpServerConfig, ApiError> {
    let ((config, _), _) = mcp_management_snapshot(state.clone()).await?;
    let runtime_cfg = state
        .workspace_scope
        .dynamic_servers
        .read()
        .get(name)
        .cloned();
    config
        .servers
        .get(name)
        .or(runtime_cfg.as_ref())
        .cloned()
        .ok_or_else(|| ApiError::not_found(format!("MCP server '{name}' not found")))
}

async fn drop_pool_connection(state: &RuntimeApiState, name: &str) {
    let Ok(Some(handle)) = mcp_pool_handle(state, false).await else {
        return;
    };
    let mut pool = handle.lock().await;
    pool.drop_connection_for_auth_change(name);
}

async fn reconnect_after_login(state: &RuntimeApiState, name: &str) -> Result<(), anyhow::Error> {
    let handle = mcp_pool_handle(state, true)
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?
        .ok_or_else(|| anyhow::anyhow!("MCP pool unavailable"))?;
    let mut pool = handle.lock().await;
    pool.retry_connection(name).await?;
    Ok(())
}

#[derive(Debug, Deserialize)]
pub(super) struct McpAuthRequest {
    command: String,
    #[serde(default)]
    intent: Option<McpOAuthIntent>,
}

pub(super) async fn mcp_server_auth(
    State(state): State<RuntimeApiState>,
    Path(name): Path<String>,
    Json(request): Json<McpAuthRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match request.command.trim().to_ascii_lowercase().as_str() {
        "start" => {
            start_auth_flow(
                state,
                name,
                request.intent.unwrap_or(McpOAuthIntent::Reconnect),
            )
            .await
        }
        "status" => Ok(Json(status_response(&state, &name).await?)),
        "cancel" => Ok(Json(cancel_response(&state, &name).await?)),
        _ => Err(ApiError::bad_request(
            "auth command must be one of start, status or cancel",
        )),
    }
}

async fn start_auth_flow(
    state: RuntimeApiState,
    name: String,
    intent: McpOAuthIntent,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = resolve_server_cfg(&state, &name).await?;
    if !cfg.is_enabled() {
        return Err(ApiError::bad_request(format!(
            "MCP server '{name}' is disabled"
        )));
    }
    if !oauth::server_supports_oauth_login(&cfg) {
        return Err(ApiError::bad_request(format!(
            "OAuth is not supported for MCP server '{name}'"
        )));
    }
    let slot = state.mcp_auth.slot(&name);
    let operation = slot.op.lock().await;
    let old = slot.state.lock().flow.take();
    if let Some(old) = old {
        stop_flow(old).await;
    }
    slot.state.lock().terminal = None;
    let (callback_port, callback_url, network_policy) = {
        let config = state.config.read();
        (
            config.mcp_oauth_callback_port,
            config.mcp_oauth_callback_url.clone(),
            config.network.clone().map(|network| {
                codewhale_net::network_policy::NetworkPolicyDecider::with_default_audit(
                    codewhale_net::network_policy::NetworkPolicy::from(network),
                )
            }),
        )
    };
    let auth_context = state
        .runtime_threads
        .workspace_mcp_auth_context(&state.workspace);
    let begin_result = match tokio::time::timeout(
        Duration::from_secs(15),
        oauth::begin_oauth_switch_for_server_with_auth_context(
            &name,
            &cfg,
            None,
            intent,
            callback_port,
            callback_url.as_deref(),
            network_policy.as_ref(),
            auth_context,
            || {},
        ),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!(
            "MCP sign-in timed out while preparing the authorization flow"
        )),
    };
    let begin = match begin_result {
        Ok(begin) => begin,
        Err(error) => {
            let cleared = intent.forces_account_choice()
                && oauth::stored_session_for_server(&name, &cfg).is_none();
            if cleared {
                slot.state.lock().terminal = Some(McpAuthTerminal {
                    state: "signed_out",
                    error: None,
                    account: None,
                });
            }
            drop(operation);
            if cleared {
                drop_pool_connection(&state, &name).await;
            }
            let message = truncate_text(
                &oauth::mask_oauth_secrets(&codewhale_engine::mcp::format_mcp_error_for_display(
                    &error,
                )),
                2048,
            );
            let refused = ApiError::bad_request(message);
            return Err(if error.is::<oauth::McpSignInServiceUnchecked>() {
                refused.with_code("mcp_sign_in_service_unchecked")
            } else {
                refused
            });
        }
    };
    tracing::debug!(
        target: "mcp::oauth",
        server = %name,
        intent = ?intent,
        cleared = begin.previous_grant_cleared,
        revocation = ?begin.revocation,
        "MCP account sign-in started"
    );
    let drop_old_connection = begin.previous_grant_cleared;
    let authorization_url = Arc::new(std::sync::Mutex::new(
        begin.login.authorization_url().to_string(),
    ));
    let prompt = Arc::new(std::sync::Mutex::new(begin.prompt.to_string()));
    let outcome = Arc::new(std::sync::Mutex::new(None));
    let cancel = CancellationToken::new();
    let task_state = state.clone();
    let task_name = name.clone();

    let task_url = Arc::clone(&authorization_url);
    let task_prompt = Arc::clone(&prompt);
    let task_outcome = Arc::clone(&outcome);
    let task_cancel = cancel.clone();
    let login = begin.login;
    let previous_grant_cleared = begin.previous_grant_cleared;
    let task = tokio::spawn(async move {
        let notice_url = Arc::clone(&task_url);
        let notice_prompt = Arc::clone(&task_prompt);
        let login_future = login.finish_with_authorization_notice(move |url, prompt| {
            if let Ok(mut cell) = notice_url.lock() {
                *cell = url.to_string();
            }
            if let Ok(mut cell) = notice_prompt.lock() {
                *cell = prompt.to_string();
            }
        });
        let login_result = tokio::select! {
            biased;
            () = task_cancel.cancelled() => Err(anyhow::anyhow!("OAuth login was cancelled")),
            result = login_future => result,
        };
        let outcome_value = match login_result {
            Ok(()) => match reconnect_after_login(&task_state, &task_name).await {
                Ok(()) => FlowOutcome::Connected {
                    account: oauth::oauth_account_for_server(&task_name, &cfg),
                },
                Err(error) => FlowOutcome::Failed(truncate_text(
                    &oauth::mask_oauth_secrets(
                        &codewhale_engine::mcp::format_mcp_error_for_display(&error),
                    ),
                    2048,
                )),
            },
            Err(_) if task_cancel.is_cancelled() => FlowOutcome::Cancelled,
            Err(error) => FlowOutcome::Failed(truncate_text(
                &oauth::mask_oauth_secrets(&codewhale_engine::mcp::format_mcp_error_for_display(
                    &error,
                )),
                2048,
            )),
        };
        if let Ok(mut cell) = task_outcome.lock() {
            *cell = Some(outcome_value);
        }
    });
    let authorization_url_value = authorization_url
        .lock()
        .map(|url| url.clone())
        .unwrap_or_default();
    let prompt_value = prompt
        .lock()
        .map(|prompt| prompt.clone())
        .unwrap_or_default();
    slot.state.lock().flow = Some(McpAuthFlow {
        cancel,
        task,
        authorization_url,
        prompt,
        previous_grant_cleared,
        outcome,
    });
    drop(operation);
    if drop_old_connection {
        drop_pool_connection(&state, &name).await;
    }
    Ok(Json(serde_json::json!({
        "state": "awaiting_browser",
        "authorization_url": authorization_url_value,
        "prompt": prompt_value,
        "previous_grant_cleared": previous_grant_cleared,
    })))
}

async fn status_response(
    state: &RuntimeApiState,
    name: &str,
) -> Result<serde_json::Value, ApiError> {
    let cfg = resolve_server_cfg(state, name).await?;
    let slot = state.mcp_auth.slot(name);
    let mut guard = slot.state.lock();
    settle_slot(&mut guard);
    if let Some(flow) = guard.flow.as_ref() {
        let authorization_url = flow
            .authorization_url
            .lock()
            .map(|url| url.clone())
            .unwrap_or_default();
        let prompt = flow
            .prompt
            .lock()
            .map(|prompt| prompt.clone())
            .unwrap_or_default();
        return Ok(serde_json::json!({
            "state": "awaiting_browser",
            "authorization_url": authorization_url,
            "prompt": prompt,
        }));
    }
    let session = oauth::stored_session_for_server(name, &cfg);
    if let Some(session) = &session {
        return Ok(serde_json::json!({
            "state": "connected",
            "account": session.account,
        }));
    }
    if let Some(terminal) = guard.terminal.as_ref() {
        if let Some(error) = terminal.error.as_ref() {
            return Ok(serde_json::json!({
                "state": "failed",
                "error": error,
            }));
        }
        if terminal.state == "signed_out" {
            return Ok(serde_json::json!({ "state": "signed_out" }));
        }
    }
    Ok(serde_json::json!({ "state": "idle" }))
}

async fn cancel_response(
    state: &RuntimeApiState,
    name: &str,
) -> Result<serde_json::Value, ApiError> {
    let cfg = resolve_server_cfg(state, name).await?;
    let slot = state.mcp_auth.slot(name);
    let _operation = slot.op.lock().await;
    let flow = slot.state.lock().flow.take();
    let previous_grant_cleared = flow
        .as_ref()
        .is_some_and(|flow| flow.previous_grant_cleared);
    if let Some(flow) = flow {
        stop_flow(flow).await;
    }
    let mut guard = slot.state.lock();
    settle_slot(&mut guard);
    let session = oauth::stored_session_for_server(name, &cfg);
    let had_grant = session.is_some() || previous_grant_cleared;
    let (state_name, account) = if let Some(session) = session {
        ("connected", session.account)
    } else if previous_grant_cleared
        || guard
            .terminal
            .as_ref()
            .is_some_and(|terminal| terminal.state == "signed_out")
    {
        ("signed_out", None)
    } else {
        ("idle", None)
    };
    guard.terminal = Some(McpAuthTerminal {
        state: state_name,
        error: None,
        account,
    });
    Ok(serde_json::json!({
        "state": state_name,
        "had_grant": had_grant,
    }))
}

pub(super) async fn logout_mcp_server(
    State(state): State<RuntimeApiState>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = resolve_server_cfg(&state, &name).await?;
    let slot = state.mcp_auth.slot(&name);
    let _operation = slot.op.lock().await;
    let flow = slot.state.lock().flow.take();
    if let Some(flow) = flow {
        stop_flow(flow).await;
    }
    let had_grant = if cfg.url.is_none()
        || (cfg.reviewed_plugin.is_some() && !oauth::server_supports_oauth_login(&cfg))
    {
        false
    } else {
        oauth::delete_oauth_tokens_for_server(&name, &cfg).map_err(|error| {
            ApiError::internal(truncate_text(
                &codewhale_engine::mcp::format_mcp_error_for_display(&error),
                2048,
            ))
        })?
    };
    slot.state.lock().terminal = Some(McpAuthTerminal {
        state: "signed_out",
        error: None,
        account: None,
    });
    drop(_operation);
    drop_pool_connection(&state, &name).await;
    Ok(Json(serde_json::json!({
        "signed_out": true,
        "had_grant": had_grant,
    })))
}

pub(super) struct McpOAuthDisplay {
    pub supported: bool,
    pub account: Option<McpOAuthAccount>,
    pub auth_state: Option<&'static str>,
}

pub(super) async fn oauth_display_for(
    state: &RuntimeApiState,
    name: &str,
    cfg: &codewhale_mcp::config::McpServerConfig,
) -> McpOAuthDisplay {
    let supported = oauth::server_supports_oauth_login(cfg);
    let slot = state.mcp_auth.slot(name);
    let mut guard = slot.state.lock();
    settle_slot(&mut guard);
    if guard.flow.is_some() {
        return McpOAuthDisplay {
            supported,
            account: None,
            auth_state: Some("awaiting_browser"),
        };
    }
    let session = oauth::stored_session_for_server(name, cfg);
    if let Some(session) = &session {
        return McpOAuthDisplay {
            supported,
            account: session.account.clone(),
            auth_state: Some("connected"),
        };
    }
    let terminal = guard.terminal.as_ref();
    let auth_state = match terminal.map(|terminal| terminal.state) {
        Some("failed") => Some("failed"),
        Some("signed_out") => Some("signed_out"),
        _ => None,
    };
    McpOAuthDisplay {
        supported,
        account: terminal
            .filter(|_| cfg.reviewed_plugin.is_none())
            .and_then(|terminal| terminal.account.clone()),
        auth_state,
    }
}

pub(super) async fn apply_detail(
    state: &RuntimeApiState,
    name: &str,
    cfg: &codewhale_mcp::config::McpServerConfig,
    detail: &mut McpServerDetail,
) {
    let display = oauth_display_for(state, name, cfg).await;
    detail.oauth_supported = display.supported;
    detail.oauth_account = display.account;
    detail.auth_state = display.auth_state.map(str::to_owned);
}

pub(super) async fn apply_entry(
    state: &RuntimeApiState,
    name: &str,
    cfg: &codewhale_mcp::config::McpServerConfig,
    entry: &mut McpServerEntry,
) {
    let display = oauth_display_for(state, name, cfg).await;
    entry.oauth_supported = display.supported;
    entry.oauth_account = display.account;
    entry.auth_state = display.auth_state.map(str::to_owned);
}
