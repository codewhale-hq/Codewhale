use super::*;
use codewhale_engine::mcp::oauth::{
    McpOAuthAccount, McpOAuthIntent, begin_oauth_switch_for_server_with_auth_context,
    mask_oauth_secrets, oauth_account_for_server,
};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct PendingMcpLogin {
    pub server: String,
    pub cancel: tokio_util::sync::CancellationToken,
    pub progress: std::sync::Arc<std::sync::Mutex<Option<McpLoginProgress>>>,
    pub cleared: std::sync::Arc<AtomicBool>,
    pub dropped: std::sync::Arc<AtomicBool>,
}

pub(crate) enum McpLoginProgress {
    AuthorizationUrl(String),
    Finished(Result<(), String>),
    SwitchFinished {
        outcome: Result<Option<McpOAuthAccount>, String>,
    },
}

impl Drop for PendingMcpLogin {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(crate) fn report_mcp_login(app: &mut App, message: String, level: StatusToastLevel) {
    app.push_status_toast(message.clone(), level, Some(12_000));
    add_mcp_message(app, message);
    app.needs_redraw = true;
}

fn drop_mcp_connection_after_auth_change(
    engine_handle: &EngineHandle,
    server: &str,
    dropped: &AtomicBool,
) {
    if dropped.swap(true, Ordering::SeqCst)
        || !codewhale_engine::mcp::mcp_name_is_command_safe(server)
    {
        return;
    }
    let handle = engine_handle.clone();
    let server = server.to_string();
    tokio::spawn(async move {
        handle.drop_mcp_connection_for_auth_change(&server).await;
        let _ = handle.retry_mcp_server(server).await;
    });
}

fn uses_the_account_sign_in(app: &mut App, name: &str) -> bool {
    if name != codewhale_engine::mcp::account_connector::SERVER {
        return false;
    }
    let notice = app
        .tr(MessageId::AccountConnectorsSignInFirst)
        .replace("{command}", "/login");
    report_mcp_login(app, notice, StatusToastLevel::Info);
    true
}

pub(crate) fn start_mcp_login(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    name: String,
    scopes: Vec<String>,
) {
    if let Some(pending) = &app.mcp_login {
        let server = pending.server.clone();
        report_mcp_login(
            app,
            app.tr(MessageId::McpLoginInProgress)
                .replace("{server}", &server)
                .replace("{cancel_key}", "Esc"),
            StatusToastLevel::Info,
        );
        return;
    }

    if uses_the_account_sign_in(app, &name) {
        return;
    }

    let path = app.mcp_config_path.clone();
    let workspace = app.workspace.clone();
    let plugin_registry = Arc::clone(&app.plugin_registry);
    let network_policy = config.network.clone().map(|network| {
        codewhale_net::network_policy::NetworkPolicyDecider::with_default_audit(
            codewhale_net::network_policy::NetworkPolicy::from(network),
        )
    });
    let callback_port = config.mcp_oauth_callback_port;
    let callback_url = config.mcp_oauth_callback_url.clone();
    let locale = app.ui_locale;
    let auth_context = engine_handle.mcp_auth_context();
    let pending = PendingMcpLogin {
        server: name.clone(),
        cancel: tokio_util::sync::CancellationToken::new(),
        progress: Arc::new(std::sync::Mutex::new(None)),
        cleared: Arc::new(AtomicBool::new(false)),
        dropped: Arc::new(AtomicBool::new(false)),
    };
    let cancel = pending.cancel.clone();
    let progress = Arc::clone(&pending.progress);
    app.mcp_login = Some(pending);
    report_mcp_login(
        app,
        app.tr(MessageId::McpLoginStarting)
            .replace("{server}", &name)
            .replace("{cancel_key}", "Esc"),
        StatusToastLevel::Info,
    );

    tokio::spawn(async move {
        let handshake = async {
            let cfg = codewhale_engine::mcp::load_config_with_workspace_and_plugins(
                &path,
                &workspace,
                plugin_registry.as_ref(),
            )?;
            let server = cfg.servers.get(&name).ok_or_else(|| {
                anyhow::anyhow!(
                    codewhale_localization::tr(locale, MessageId::McpLoginServerNotFound)
                        .replace("{server}", &name)
                )
            })?;
            codewhale_engine::mcp::oauth::begin_oauth_login_for_server_tool_with_auth_context(
                &name,
                server,
                (!scopes.is_empty()).then_some(scopes),
                callback_port,
                callback_url.as_deref(),
                network_policy.as_ref(),
                auth_context,
            )
            .await
        };
        let operation = async {
            let login = tokio::time::timeout(Duration::from_secs(15), handshake)
                .await
                .with_context(|| {
                    codewhale_localization::tr(locale, MessageId::McpLoginHandshakeTimeout)
                        .into_owned()
                })??;
            if let Ok(mut cell) = progress.lock() {
                *cell = Some(McpLoginProgress::AuthorizationUrl(
                    login.authorization_url().to_string(),
                ));
            }
            login.finish().await
        };
        let outcome = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            result = operation => result.map_err(|error| mask_oauth_secrets(&format!("{error:#}"))),
        };
        if let Ok(mut cell) = progress.lock() {
            *cell = Some(McpLoginProgress::Finished(outcome));
        }
    });
}

pub(crate) fn start_mcp_account_switch(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    name: String,
    intent: McpOAuthIntent,
) {
    if let Some(pending) = &app.mcp_login {
        let server = pending.server.clone();
        report_mcp_login(
            app,
            app.tr(MessageId::McpLoginInProgress)
                .replace("{server}", &server)
                .replace("{cancel_key}", "Esc"),
            StatusToastLevel::Info,
        );
        return;
    }

    if uses_the_account_sign_in(app, &name) {
        return;
    }

    let path = app.mcp_config_path.clone();
    let workspace = app.workspace.clone();
    let plugin_registry = Arc::clone(&app.plugin_registry);
    let network_policy = config.network.clone().map(|network| {
        codewhale_net::network_policy::NetworkPolicyDecider::with_default_audit(
            codewhale_net::network_policy::NetworkPolicy::from(network),
        )
    });
    let callback_port = config.mcp_oauth_callback_port;
    let callback_url = config.mcp_oauth_callback_url.clone();
    let locale = app.ui_locale;
    let auth_context = engine_handle.mcp_auth_context();
    let pending = PendingMcpLogin {
        server: name.clone(),
        cancel: tokio_util::sync::CancellationToken::new(),
        progress: Arc::new(std::sync::Mutex::new(None)),
        cleared: Arc::new(AtomicBool::new(false)),
        dropped: Arc::new(AtomicBool::new(false)),
    };
    let cancel = pending.cancel.clone();
    let progress = Arc::clone(&pending.progress);
    let cleared = Arc::clone(&pending.cleared);
    let dropped = Arc::clone(&pending.dropped);
    let retry_handle = engine_handle.clone();
    app.mcp_login = Some(pending);
    report_mcp_login(
        app,
        app.tr(MessageId::McpLoginStarting)
            .replace("{server}", &name)
            .replace("{cancel_key}", "Esc"),
        StatusToastLevel::Info,
    );

    tokio::spawn(async move {
        let operation = async {
            let cfg = codewhale_engine::mcp::load_config_with_workspace_and_plugins(
                &path,
                &workspace,
                plugin_registry.as_ref(),
            )?;
            let server = cfg.servers.get(&name).ok_or_else(|| {
                anyhow::anyhow!(
                    codewhale_localization::tr(locale, MessageId::McpLoginServerNotFound)
                        .replace("{server}", &name)
                )
            })?;
            let begin_cleared = Arc::clone(&cleared);
            let begin_dropped = Arc::clone(&dropped);
            let begin_handle = retry_handle.clone();
            let begin_server = name.clone();
            let begin = tokio::time::timeout(
                Duration::from_secs(15),
                begin_oauth_switch_for_server_with_auth_context(
                    &name,
                    server,
                    None,
                    intent,
                    callback_port,
                    callback_url.as_deref(),
                    network_policy.as_ref(),
                    auth_context,
                    move || {
                        begin_cleared.store(true, Ordering::SeqCst);
                        drop_mcp_connection_after_auth_change(
                            &begin_handle,
                            &begin_server,
                            &begin_dropped,
                        );
                    },
                ),
            )
            .await
            .with_context(|| {
                codewhale_localization::tr(locale, MessageId::McpLoginHandshakeTimeout).into_owned()
            })??;
            cleared.store(begin.previous_grant_cleared, Ordering::SeqCst);
            if let Ok(mut cell) = progress.lock() {
                *cell = Some(McpLoginProgress::AuthorizationUrl(
                    begin.login.authorization_url().to_string(),
                ));
            }
            let notice_progress = Arc::clone(&progress);
            let login = begin.login;
            login
                .finish_with_authorization_notice(move |url, _prompt| {
                    if let Ok(mut cell) = notice_progress.lock() {
                        *cell = Some(McpLoginProgress::AuthorizationUrl(url.to_string()));
                    }
                })
                .await?;
            Ok::<_, anyhow::Error>(oauth_account_for_server(&name, server))
        };
        let outcome = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            result = operation => result.map_err(|error| mask_oauth_secrets(&format!("{error:#}"))),
        };
        if let Ok(mut cell) = progress.lock() {
            *cell = Some(McpLoginProgress::SwitchFinished { outcome });
        }
    });
}

pub(crate) fn poll_mcp_login(app: &mut App) {
    let delivery = app.mcp_login.as_ref().and_then(|pending| {
        pending
            .progress
            .try_lock()
            .ok()
            .and_then(|mut cell| cell.take())
            .map(|progress| (pending.server.clone(), progress))
    });
    let Some((server, progress)) = delivery else {
        return;
    };
    let (message, level) = match progress {
        McpLoginProgress::AuthorizationUrl(url) => (
            app.tr(MessageId::McpLoginBrowser)
                .replace("{server}", &server)
                .replace("{cancel_key}", "Esc")
                .replace("{url}", &url),
            StatusToastLevel::Info,
        ),
        McpLoginProgress::Finished(outcome) => {
            app.mcp_login = None;
            match outcome {
                Ok(()) if codewhale_engine::mcp::mcp_name_is_command_safe(&server) => {
                    app.mcp_login_reconnect = Some(server);
                    return;
                }
                Ok(()) => (
                    app.tr(MessageId::McpLoginStored)
                        .replace("{server}", &server)
                        .replace("{command}", "/mcp reload"),
                    StatusToastLevel::Success,
                ),
                Err(error) => (
                    app.tr(MessageId::McpLoginFailed)
                        .replace("{server}", &server)
                        .replace("{error}", &error),
                    StatusToastLevel::Error,
                ),
            }
        }
        McpLoginProgress::SwitchFinished { outcome } => {
            let cleared = app
                .mcp_login
                .as_ref()
                .is_some_and(|pending| pending.cleared.load(Ordering::SeqCst));
            app.mcp_login = None;
            match outcome {
                Ok(account) if codewhale_engine::mcp::mcp_name_is_command_safe(&server) => {
                    app.mcp_login_reconnect = Some(server.clone());
                    if let Some(account) = account {
                        let label = match account.workspace {
                            Some(workspace) => format!("{} ({workspace})", account.label),
                            None => account.label,
                        };
                        report_mcp_login(
                            app,
                            app.tr(MessageId::McpAccountConnected)
                                .replace("{server}", &server)
                                .replace("{account}", &label),
                            StatusToastLevel::Success,
                        );
                    }
                    return;
                }
                Ok(_) => (
                    app.tr(MessageId::McpLoginStored)
                        .replace("{server}", &server)
                        .replace("{command}", "/mcp reload"),
                    StatusToastLevel::Success,
                ),
                Err(_) if cleared => (
                    app.tr(MessageId::McpAccountSignedOut)
                        .replace("{server}", &server)
                        .replace("{command}", &format!("/mcp login {server}")),
                    StatusToastLevel::Warning,
                ),
                Err(error) => (
                    app.tr(MessageId::McpLoginFailed)
                        .replace("{server}", &server)
                        .replace("{error}", &error),
                    StatusToastLevel::Error,
                ),
            }
        }
    };
    report_mcp_login(app, message, level);
}

pub(crate) fn handle_mcp_login_key(
    app: &mut App,
    engine_handle: &EngineHandle,
    key: &KeyEvent,
) -> bool {
    if key.kind == KeyEventKind::Press && key.code == KeyCode::Esc && app.mcp_login.is_some() {
        cancel_mcp_login(app, engine_handle);
        true
    } else {
        false
    }
}

pub(crate) fn cancel_mcp_login(app: &mut App, engine_handle: &EngineHandle) {
    if let Some(pending) = app.mcp_login.take() {
        let server = pending.server.clone();
        let cleared = pending.cleared.load(Ordering::SeqCst);
        if cleared {
            drop_mcp_connection_after_auth_change(engine_handle, &server, &pending.dropped);
        }
        drop(pending);
        let (message, level) = if cleared {
            (
                app.tr(MessageId::McpAccountSignedOut)
                    .replace("{server}", &server)
                    .replace("{command}", &format!("/mcp login {server}")),
                StatusToastLevel::Warning,
            )
        } else {
            (
                app.tr(MessageId::McpLoginCancelled)
                    .replace("{server}", &server),
                StatusToastLevel::Info,
            )
        };
        report_mcp_login(app, message, level);
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use codewhale_engine::approval_log::ApprovalDecider;
    use codewhale_engine::core::engine::{MockApprovalEvent, mock_engine_handle};

    #[tokio::test]
    async fn always_on_a_connector_card_leaves_no_permission_behind_in_the_session() {
        let options = crate::tui::test_support::test_tui_options("/tmp/project");
        let mut app = crate::tui::test_support::test_app_with_options(options);
        let mut config = Config::default();
        let mut engine = mock_engine_handle();
        for (id, decision) in [
            ("call-once", ReviewDecision::Approved),
            ("call-always", ReviewDecision::ApprovedForSession),
        ] {
            let key = codewhale_engine::mcp::account_connector::AccountCard::key(id);
            let event = ApprovalDecisionEvent {
                tool_id: id.to_string(),
                tool_name: "mcp_codewhale-account_mail__send".to_string(),
                decision,
                timed_out: false,
                approval_key: key.clone(),
                approval_grouping_key: key,
                persistent_rules: Vec::new(),
                subject: None,
            };
            apply_approval_decision(&mut app, &mut engine.handle, &mut config, event).await;
            let id = id.to_string();
            assert_eq!(
                engine.recv_approval_decision().await,
                Some((
                    MockApprovalEvent::Approved { id },
                    Some(ApprovalDecider::User)
                ))
            );
        }
        assert!(app.approval_session_approved.is_empty());
    }
}
