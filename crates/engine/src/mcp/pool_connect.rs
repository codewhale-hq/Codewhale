use super::*;

#[derive(Clone, Debug)]
pub(super) enum InFlightConnectState {
    Pending,
    Ready,
    Failed(String),
    Cancelled,
}

pub(super) struct McpConnectStep {
    pub(super) server_name: String,
    pub(super) retry: Option<Box<McpToolRoute>>,
    pub(super) stale_session_error: Option<anyhow::Error>,
}

struct ConnectFlightGuard {
    tx: Arc<tokio::sync::watch::Sender<InFlightConnectState>>,
    settled: bool,
}

impl Drop for ConnectFlightGuard {
    fn drop(&mut self) {
        if !self.settled {
            let _ = self.tx.send_replace(InFlightConnectState::Cancelled);
        }
    }
}

struct PendingUnlockedConnect {
    server_name: String,
    server_config: McpServerConfig,
    timeouts: McpTimeouts,
    network_policy: Option<NetworkPolicyDecider>,
    backend: McpBackend,
    auth_context: Arc<dyn AuthContext>,
    flight: ConnectFlightGuard,
}

enum ConnectPrep {
    Ready,
    Wait(tokio::sync::watch::Receiver<InFlightConnectState>, Duration),
    Start(Box<PendingUnlockedConnect>),
}

impl McpPool {
    pub(super) fn mark_connecting(
        &mut self,
        name: &str,
    ) -> Arc<tokio::sync::watch::Sender<InFlightConnectState>> {
        self.connecting.insert(name.to_string());
        if let Some(previous) = self.in_flight_connects.remove(name) {
            let _ = previous.send_replace(InFlightConnectState::Cancelled);
        }
        let (tx, _) = tokio::sync::watch::channel(InFlightConnectState::Pending);
        let tx = Arc::new(tx);
        self.in_flight_connects
            .insert(name.to_string(), Arc::clone(&tx));
        tx
    }

    pub(super) fn settle_connecting(&mut self, name: &str, state: InFlightConnectState) {
        self.connecting.remove(name);
        if let Some(tx) = self.in_flight_connects.remove(name) {
            let _ = tx.send_replace(state);
        }
    }

    pub(super) fn settle_connecting_matching(
        &mut self,
        name: &str,
        expected: &Arc<tokio::sync::watch::Sender<InFlightConnectState>>,
        state: InFlightConnectState,
    ) {
        if self
            .in_flight_connects
            .get(name)
            .is_some_and(|current| Arc::ptr_eq(current, expected))
        {
            self.connecting.remove(name);
            self.in_flight_connects.remove(name);
        }
        let _ = expected.send_replace(state);
    }

    pub(super) fn clear_all_connecting(&mut self) {
        self.connecting.clear();
        for (_, tx) in self.in_flight_connects.drain() {
            let _ = tx.send_replace(InFlightConnectState::Cancelled);
        }
    }

    pub(super) fn retain_connecting<F>(&mut self, mut keep: F)
    where
        F: FnMut(&str) -> bool,
    {
        let mut removed = Vec::new();
        self.connecting.retain(|name| {
            let kept = keep(name);
            if !kept {
                removed.push(name.clone());
            }
            kept
        });
        for name in removed {
            if let Some(tx) = self.in_flight_connects.remove(&name) {
                let _ = tx.send_replace(InFlightConnectState::Cancelled);
            }
        }
        let mut stale_senders = Vec::new();
        self.in_flight_connects.retain(|name, tx| {
            let kept = self.connecting.contains(name);
            if !kept {
                stale_senders.push(Arc::clone(tx));
            }
            kept
        });
        for tx in stale_senders {
            let _ = tx.send_replace(InFlightConnectState::Cancelled);
        }
    }

    pub(super) fn prune_abandoned_connecting(&mut self, name: &str) {
        let abandoned = self
            .in_flight_connects
            .get(name)
            .is_some_and(|tx| !matches!(*tx.borrow(), InFlightConnectState::Pending));
        if abandoned {
            self.in_flight_connects.remove(name);
            self.connecting.remove(name);
        }
    }

    pub(super) fn is_server_connecting(&self, name: &str) -> bool {
        self.connecting.contains(name)
            && self
                .in_flight_connects
                .get(name)
                .is_none_or(|tx| matches!(*tx.borrow(), InFlightConnectState::Pending))
    }

    fn subscribe_in_flight_connect(
        &mut self,
        name: &str,
    ) -> tokio::sync::watch::Receiver<InFlightConnectState> {
        self.in_flight_connects
            .entry(name.to_string())
            .or_insert_with(|| {
                let (tx, _) = tokio::sync::watch::channel(InFlightConnectState::Pending);
                Arc::new(tx)
            })
            .subscribe()
    }

    pub(super) fn is_connection_ready_for_call(&mut self, server_name: &str) -> Result<bool> {
        if let Err(e) = self.refresh_config_if_changed() {
            tracing::warn!("MCP config reload check failed: {e:#}");
        }
        self.require_server(server_name)?;
        let plugin_source = self
            .connections
            .get(server_name)
            .and_then(|connection| connection.config().reviewed_plugin_source().cloned())
            .or_else(|| {
                self.config
                    .servers
                    .get(server_name)
                    .and_then(|config| config.reviewed_plugin_source().cloned())
            });
        if let Some(source) = plugin_source
            && let Err(error) = source.validate_before_use(server_name, "use")
        {
            self.drop_connection(server_name, "plugin authority revoked or changed");
            return Err(error);
        }
        Ok(self
            .connections
            .get(server_name)
            .is_some_and(McpConnection::is_transport_ready))
    }

    fn prepare_unlocked_connect(
        &mut self,
        server_name: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<ConnectPrep> {
        if cancel.is_cancelled() {
            anyhow::bail!("MCP connection '{server_name}' was cancelled");
        }
        if self.is_connection_ready_for_call(server_name)? {
            return Ok(ConnectPrep::Ready);
        }
        let server_config = self
            .config
            .servers
            .get(server_name)
            .cloned()
            .or_else(|| self.dynamic_servers.read().get(server_name).cloned())
            .ok_or_else(|| anyhow::anyhow!("Failed to find MCP server: {server_name}"))?;
        if !server_config.is_enabled() {
            anyhow::bail!("Failed to connect MCP server '{server_name}': server is disabled");
        }
        self.prune_abandoned_connecting(server_name);
        if self.is_server_connecting(server_name) {
            return Ok(ConnectPrep::Wait(
                self.subscribe_in_flight_connect(server_name),
                Duration::from_secs(server_config.effective_connect_timeout(&self.config.timeouts)),
            ));
        }
        let tx = self.mark_connecting(server_name);
        Ok(ConnectPrep::Start(Box::new(PendingUnlockedConnect {
            server_name: server_name.to_string(),
            server_config,
            timeouts: self.config.timeouts,
            network_policy: self.network_policy.clone(),
            backend: self.backend,
            auth_context: Arc::clone(&self.auth_context),
            flight: ConnectFlightGuard { tx, settled: false },
        })))
    }

    pub(super) fn lazy_connect_candidate_for_tool(
        &mut self,
        prefixed_name: &str,
    ) -> Result<Option<String>> {
        let Some(rest) = prefixed_name.strip_prefix("mcp_") else {
            return Ok(None);
        };
        let mut candidates = {
            let dynamic = self.dynamic_servers.read();
            self.config
                .servers
                .iter()
                .filter_map(|(name, config)| {
                    (config.is_enabled()
                        && self.server_allowed(name)
                        && rest
                            .strip_prefix(name)
                            .is_some_and(|suffix| suffix.starts_with('_')))
                    .then_some(name.clone())
                })
                .chain(dynamic.iter().filter_map(|(name, config)| {
                    (config.is_enabled()
                        && self.server_allowed(name)
                        && rest
                            .strip_prefix(name)
                            .is_some_and(|suffix| suffix.starts_with('_')))
                    .then_some(name.clone())
                }))
                .collect::<Vec<_>>()
        };
        candidates.sort();
        candidates.dedup();
        for server in candidates {
            if !self.is_connection_ready_for_call(&server)? {
                return Ok(Some(server));
            }
        }
        Ok(None)
    }

    pub(super) fn finish_authenticate_tool_after_connect(
        &mut self,
        server_name: &str,
        outcome: AuthenticateToolOutcome,
        connect_result: Result<()>,
    ) -> Result<serde_json::Value> {
        self.require_server(server_name)?;
        let rules = self.disallowed_tools.clone();
        let connected = connect_result.and_then(|()| {
            self.connections
                .get(server_name)
                .filter(|conn| conn.is_transport_ready())
                .ok_or_else(|| anyhow::anyhow!("MCP connection disappeared for {server_name}"))
        });
        match connected {
            Ok(conn) => {
                let tools: Vec<String> = conn
                    .tools()
                    .iter()
                    .filter(|tool| {
                        conn.config().is_tool_enabled(&tool.name) && tool.is_model_visible()
                    })
                    .map(|tool| Self::mcp_model_tool_name(server_name, &tool.name))
                    .filter(|name| {
                        !codewhale_execpolicy::tool_rules::tool_matches_any_rule(&rules, name)
                    })
                    .collect();
                let (status, detail) = match &outcome {
                    AuthenticateToolOutcome::Authenticated { .. } => (
                        "authenticated",
                        "authenticated successfully and is now connected",
                    ),
                    AuthenticateToolOutcome::AlreadyAuthorized => (
                        "already_authorized",
                        "already had valid OAuth credentials and is now connected",
                    ),
                };
                let mut result = serde_json::json!({
                    "status": status,
                    "server": server_name,
                    "tools": tools,
                    "message": format!(
                        "MCP server '{server_name}' {detail}. Its real MCP tools (listed in 'tools') replaced the synthetic authenticate tool and are callable from the next model request in this session."
                    ),
                });
                if let AuthenticateToolOutcome::Authenticated { authorization_url } = outcome {
                    result["authorization_url"] = serde_json::Value::String(authorization_url);
                }
                Ok(result)
            }
            Err(error) => Err(error).with_context(|| {
                format!("MCP server '{server_name}' completed OAuth login but the reconnect failed")
            }),
        }
    }
}

pub async fn connect_server_unlocked(
    pool: &tokio::sync::Mutex<McpPool>,
    server_name: &str,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<()> {
    let mut waits = 0;
    loop {
        let prep = pool
            .lock()
            .await
            .prepare_unlocked_connect(server_name, cancel)?;
        match prep {
            ConnectPrep::Ready => return Ok(()),
            ConnectPrep::Start(pending) => return pending.run(pool, cancel, None).await,
            ConnectPrep::Wait(mut rx, timeout) => {
                anyhow::ensure!(
                    waits < 2,
                    "MCP connection '{server_name}' was replaced while waiting; retry"
                );
                waits += 1;
                let state = tokio::select! {
                    biased;
                    () = cancel.cancelled() => anyhow::bail!("MCP connection '{server_name}' was cancelled"),
                    result = rx.wait_for(|state| !matches!(state, InFlightConnectState::Pending)) => {
                        result.map(|state| state.clone()).unwrap_or(InFlightConnectState::Cancelled)
                    },
                    () = tokio::time::sleep(timeout) => InFlightConnectState::Pending,
                };
                match state {
                    InFlightConnectState::Ready => {
                        let mut guard = pool.lock().await;
                        anyhow::ensure!(
                            guard.is_connection_ready_for_call(server_name)?,
                            "MCP server '{server_name}' disconnected after connecting"
                        );
                        return Ok(());
                    }
                    InFlightConnectState::Failed(message) => anyhow::bail!("{message}"),
                    InFlightConnectState::Cancelled => {}
                    InFlightConnectState::Pending => {
                        let mut guard = pool.lock().await;
                        if guard
                            .in_flight_connects
                            .get(server_name)
                            .is_some_and(|current| {
                                rx.same_channel(&current.subscribe())
                                    && matches!(*current.borrow(), InFlightConnectState::Pending)
                            })
                        {
                            guard.abort_background_connect_for(server_name);
                            guard.settle_connecting(server_name, InFlightConnectState::Cancelled);
                        }
                    }
                }
            }
        }
    }
}

impl PendingUnlockedConnect {
    async fn run(
        self,
        pool: &tokio::sync::Mutex<McpPool>,
        cancel: &tokio_util::sync::CancellationToken,
        held: Option<oauth::StoredMcpOAuthTokens>,
    ) -> Result<()> {
        let Self {
            server_name,
            server_config,
            timeouts,
            network_policy,
            backend,
            auth_context,
            mut flight,
        } = self;
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(anyhow::anyhow!("MCP connection '{server_name}' was cancelled")),
            result = McpConnection::connect_with_backend_and_auth_context(
                server_name.clone(), server_config.clone(), &timeouts,
                network_policy.as_ref(), backend, auth_context,
            ) => result,
        };
        let mut guard = pool.lock().await;
        guard.sync_runtime_servers();
        if !guard
            .in_flight_connects
            .get(&server_name)
            .is_some_and(|current| Arc::ptr_eq(current, &flight.tx))
        {
            return match result {
                Err(error) if account_connector::explains(&error) => Err(error),
                _ => Err(anyhow::anyhow!(
                    "MCP connection '{server_name}' was superseded"
                )),
            };
        }
        if cancel.is_cancelled() {
            guard.settle_connecting_matching(
                &server_name,
                &flight.tx,
                InFlightConnectState::Cancelled,
            );
            flight.settled = true;
            anyhow::bail!("MCP connection '{server_name}' was cancelled");
        }
        let current = guard.server_config(&server_name);
        anyhow::ensure!(
            current.is_some_and(|config| config.runtime_added == server_config.runtime_added
                && mcp_configured_server_identity(guard.config.timeouts, &server_name, &config)
                    == mcp_configured_server_identity(timeouts, &server_name, &server_config)),
            "MCP configuration changed while connecting {server_name}; retry against the current config"
        );
        if let Err(error) = &result
            && oauth::error_looks_auth_required(error)
            && let Some(held) = held
            && let Err(delete_err) =
                oauth::delete_oauth_tokens_if_held(&held.server_name, &held.url, &held)
        {
            tracing::warn!(target: "mcp", server = %server_name, error = %delete_err, "could not remove rejected stored OAuth token");
        }
        let result = result.and_then(|mut connection| {
            connection.catalog_generation = guard.current_catalog_generation();
            guard.store_ready_connection(server_name.clone(), connection)
        });
        if let Err(error) = &result {
            guard.settle_connecting_matching(
                &server_name,
                &flight.tx,
                InFlightConnectState::Failed(format_mcp_error_for_display(error)),
            );
            guard.note_connect_failure(&server_name, error);
        }
        flight.settled = true;
        result
    }
}

pub(super) async fn reconnect_after_login(
    pool: &tokio::sync::Mutex<McpPool>,
    server_name: &str,
    outcome: &AuthenticateToolOutcome,
) -> Result<()> {
    let cancel = tokio_util::sync::CancellationToken::new();
    let pending = {
        let mut guard = pool.lock().await;
        guard.drop_connection_for_auth_change(server_name);
        let ConnectPrep::Start(pending) = guard.prepare_unlocked_connect(server_name, &cancel)?
        else {
            anyhow::bail!("MCP login did not start a fresh connection for '{server_name}'");
        };
        pending
    };
    let held = if matches!(outcome, AuthenticateToolOutcome::AlreadyAuthorized)
        && oauth::server_supports_oauth_login(&pending.server_config)
    {
        oauth::load_oauth_tokens_for_server(server_name, &pending.server_config)?
    } else {
        None
    };
    pending.run(pool, &cancel, held).await
}

pub async fn authenticate_tool_via_pool(
    pool: &tokio::sync::Mutex<McpPool>,
    server_name: &str,
    on_authorization_url: impl FnOnce(&str),
) -> Result<serde_json::Value> {
    let start = pool
        .lock()
        .await
        .begin_authenticate_tool(server_name)
        .await?;
    let outcome = match start {
        AuthenticateToolStart::AlreadyAuthorized => AuthenticateToolOutcome::AlreadyAuthorized,
        AuthenticateToolStart::Login(login) => {
            let authorization_url = login.authorization_url().to_string();
            on_authorization_url(&authorization_url);
            login.finish().await?;
            AuthenticateToolOutcome::Authenticated { authorization_url }
        }
    };
    let connect_result = reconnect_after_login(pool, server_name, &outcome).await;
    pool.lock()
        .await
        .finish_authenticate_tool_after_connect(server_name, outcome, connect_result)
}

pub async fn call_tool_unlocked<A>(
    pool: &tokio::sync::Mutex<McpPool>,
    name: &str,
    input: serde_json::Value,
    rules: &[String],
    decision: Option<&crate::core::engine::HumanDecision>,
    admit: A,
) -> Result<serde_json::Value>
where
    A: FnMut(&mut McpPool) -> Result<()> + Send,
{
    let cancel = tokio_util::sync::CancellationToken::new();
    let binding = McpCallBinding::default();
    call_tool_unlocked_with_cancel(pool, name, input, rules, decision, binding, &cancel, admit)
        .await
}

#[allow(clippy::too_many_arguments)]
pub async fn call_tool_unlocked_with_cancel<A>(
    pool: &tokio::sync::Mutex<McpPool>,
    name: &str,
    input: serde_json::Value,
    rules: &[String],
    decision: Option<&crate::core::engine::HumanDecision>,
    binding: McpCallBinding,
    cancel: &tokio_util::sync::CancellationToken,
    mut admit: A,
) -> Result<serde_json::Value>
where
    A: FnMut(&mut McpPool) -> Result<()> + Send,
{
    let mut connected = false;
    let mut turn: Option<McpCallTurn> = None;
    let mut retry: Option<Box<McpToolRoute>> = None;
    let mut next: Option<McpToolCallStep> = None;
    loop {
        let step = match next.take() {
            Some(step) => step,
            None => {
                if cancel.is_cancelled() {
                    anyhow::bail!("MCP call '{name}' was cancelled");
                }
                let mut guard = pool.lock().await;
                admit(&mut guard)?;
                if turn.is_none() && retry.is_none() {
                    McpPool::authorize_call(&guard.disallowed_tools, name, &input)?;
                    McpPool::authorize_call(rules, name, &input)?;
                    if decision.is_some_and(|decision| !decision.authorizes(name, &input)) {
                        anyhow::bail!("Human approval does not authorize this exact MCP call");
                    }
                    if let Some(server) = guard.authenticate_tool_target(name) {
                        drop(guard);
                        let mut result = authenticate_tool_via_pool(pool, &server, |_| {}).await?;
                        McpPool::filter_authenticate_result(&mut result, rules);
                        return Ok(result);
                    }
                }
                if account_connector::is_account_tool(name) {
                    guard.recheck_account().await?;
                }
                let step = guard
                    .begin_tool_call(name, &input, rules, decision, turn.take(), retry.take())
                    .await?;
                drop(guard);
                step
            }
        };
        let mut call = match step {
            McpToolCallStep::Done(result) => return Ok(result),
            McpToolCallStep::Wait(queue) => {
                let (held, route) = tokio::select! {
                    biased;
                    () = cancel.cancelled() => anyhow::bail!("MCP call '{name}' was cancelled"),
                    waited = queue.wait() => waited,
                };
                turn = Some(held);
                retry = route;
                continue;
            }
            McpToolCallStep::Connect(connect) => {
                anyhow::ensure!(
                    !connected,
                    "MCP server '{}' disconnected after connecting",
                    connect.server_name
                );
                connected = true;
                let McpConnectStep {
                    server_name,
                    retry: connect_retry,
                    stale_session_error,
                } = *connect;
                if let Err(reconnect_err) =
                    connect_server_unlocked(pool, &server_name, cancel).await
                {
                    if let Some(orig_err) = stale_session_error {
                        let error =
                            anyhow::anyhow!("{orig_err:#}; reconnect failed: {reconnect_err:#}");
                        let mut guard = pool.lock().await;
                        return Err(guard.note_live_call_failure(&server_name, error));
                    }
                    if connect_retry.is_some() {
                        let mut guard = pool.lock().await;
                        return Err(guard.note_live_call_failure(&server_name, reconnect_err));
                    }
                    let guard = pool.lock().await;
                    if guard.has_app_only_tool_named(name) {
                        anyhow::bail!("MCP tool '{name}' is restricted to app UI visibility");
                    }
                    if guard.error_needs_oauth_login(&server_name, &reconnect_err)
                        && guard.needs_auth_server_for_tool_name(name).as_deref()
                            == Some(server_name.as_str())
                    {
                        return Err(reconnect_err.context(guard.auth_required_hint(&server_name)));
                    }
                    return Err(reconnect_err);
                }
                retry = connect_retry;
                continue;
            }
            McpToolCallStep::Revalidate(pending) => {
                let (meta, outcome) = pending.run().await;
                let mut guard = pool.lock().await;
                let _ = guard.apply_catalog_revalidation(meta, outcome)?;
                continue;
            }
            McpToolCallStep::Call(call) => call,
        };
        connected = false;
        call.bind(&binding)?;
        let outcome = call.run(decision, Some(cancel)).await;
        if cancel.is_cancelled() {
            return Err(anyhow::anyhow!("MCP call '{name}' was cancelled"));
        }
        if let Ok(result) = outcome.result {
            if let McpCallTarget::Helper {
                skill_file: Some(file),
                ..
            } = outcome.target
            {
                verify_mcp_skill_file(&file, &result)?;
            }
            return Ok(result);
        }
        let step = {
            let mut guard = pool.lock().await;
            guard.finish_tool_call(outcome).await?
        };
        next = Some(step);
    }
}

pub async fn read_ui_resource_unlocked(
    pool: &tokio::sync::Mutex<McpPool>,
    server_name: &str,
    uri: &str,
) -> Result<McpUiResourceResult> {
    if !is_valid_ui_resource_uri(uri) {
        return Err(McpAppError::invalid_input(
            "Invalid MCP UI resource URI: must use ui:// scheme",
        ));
    }
    let cancel = tokio_util::sync::CancellationToken::new();
    let mut connected = false;
    let mut turn: Option<McpCallTurn> = None;
    loop {
        let step = {
            let mut guard = pool.lock().await;
            guard
                .begin_ui_resource_read(server_name, uri, turn.take())
                .await?
        };
        match step {
            McpToolCallStep::Done(value) => return extract_ui_resource_result(uri, value),
            McpToolCallStep::Wait(queue) => {
                turn = Some(queue.wait().await.0);
            }
            McpToolCallStep::Connect(connect) => {
                anyhow::ensure!(
                    !connected,
                    "MCP server '{}' disconnected after connecting",
                    connect.server_name
                );
                connected = true;
                connect_server_unlocked(pool, &connect.server_name, &cancel).await?;
            }
            McpToolCallStep::Revalidate(pending) => {
                let server = pending.meta.server_name.clone();
                let (meta, outcome) = pending.run().await;
                let mut guard = pool.lock().await;
                if let Err(error) = guard.apply_catalog_revalidation(meta, outcome) {
                    return Err(McpAppError::upstream(format!(
                        "Failed to refresh MCP catalog for server '{server}': {error}"
                    )));
                }
            }
            McpToolCallStep::Call(call) => {
                let outcome = call.run(None, None).await;
                match outcome.result {
                    Ok(value) => return extract_ui_resource_result(uri, value),
                    Err(err) => {
                        let mut guard = pool.lock().await;
                        if !guard.call_grant_is_current(server_name, &outcome.lane) {
                            return Err(stale_workspace_reply());
                        }
                        return Err(guard.note_live_call_failure(server_name, err));
                    }
                }
            }
        }
    }
}

pub async fn call_app_tool_unlocked(
    pool: &tokio::sync::Mutex<McpPool>,
    server_name: &str,
    tool_name: &str,
    arguments: serde_json::Value,
) -> Result<serde_json::Value> {
    if tool_name.is_empty() || tool_name.len() > 256 || server_name == account_connector::SERVER {
        return Err(McpAppError::invalid_input("Invalid MCP app tool name"));
    }
    let input = match arguments {
        serde_json::Value::Null => serde_json::json!({}),
        serde_json::Value::Object(map) => serde_json::Value::Object(map),
        _ => {
            return Err(McpAppError::invalid_input(
                "MCP app tool arguments must be a JSON object",
            ));
        }
    };
    let cancel = tokio_util::sync::CancellationToken::new();
    let mut connected = false;
    let mut turn: Option<McpCallTurn> = None;
    let mut retry: Option<Box<McpToolRoute>> = None;
    let mut next: Option<McpToolCallStep> = None;
    loop {
        let step = match next.take() {
            Some(step) => step,
            None => {
                let mut guard = pool.lock().await;
                let step = guard
                    .begin_app_tool_call(server_name, tool_name, &input, turn.take(), retry.take())
                    .await?;
                drop(guard);
                step
            }
        };
        let call = match step {
            McpToolCallStep::Done(result) => return Ok(result),
            McpToolCallStep::Wait(queue) => {
                let (held, route) = queue.wait().await;
                turn = Some(held);
                retry = route;
                continue;
            }
            McpToolCallStep::Connect(connect) => {
                anyhow::ensure!(
                    !connected,
                    "MCP server '{}' disconnected after connecting",
                    connect.server_name
                );
                connected = true;
                let McpConnectStep {
                    server_name: connect_server,
                    retry: connect_retry,
                    stale_session_error,
                } = *connect;
                if let Err(reconnect_err) =
                    connect_server_unlocked(pool, &connect_server, &cancel).await
                {
                    if let Some(orig_err) = stale_session_error {
                        let error =
                            anyhow::anyhow!("{orig_err:#}; reconnect failed: {reconnect_err:#}");
                        let mut guard = pool.lock().await;
                        return Err(guard.note_live_call_failure(&connect_server, error));
                    }
                    if connect_retry.is_some() {
                        let mut guard = pool.lock().await;
                        return Err(guard.note_live_call_failure(&connect_server, reconnect_err));
                    }
                    return Err(reconnect_err);
                }
                retry = connect_retry;
                continue;
            }
            McpToolCallStep::Revalidate(pending) => {
                let server = pending.meta.server_name.clone();
                let (meta, outcome) = pending.run().await;
                let mut guard = pool.lock().await;
                if let Err(error) = guard.apply_catalog_revalidation(meta, outcome) {
                    return Err(McpAppError::upstream(format!(
                        "Failed to refresh MCP catalog for server '{server}': {error}"
                    )));
                }
                continue;
            }
            McpToolCallStep::Call(call) => call,
        };
        connected = false;
        let outcome = call.run(None, None).await;
        if let Ok(result) = outcome.result {
            return Ok(result);
        }
        let retry_step = {
            let mut guard = pool.lock().await;
            let retry_step = guard.finish_tool_call(outcome).await?;
            if matches!(
                &retry_step,
                McpToolCallStep::Call(_) | McpToolCallStep::Wait(_)
            ) {
                let has_ui_app = guard.connections.get(server_name).is_some_and(|conn| {
                    conn.catalog_authorized()
                        && (conn
                            .resources()
                            .iter()
                            .any(|r| is_valid_ui_resource_uri(&r.uri))
                            || conn.tools().iter().any(|t| t.ui_resource_uri().is_some()))
                });
                if !has_ui_app {
                    return Err(McpAppError::forbidden(format!(
                        "MCP server '{server_name}' does not advertise an MCP App UI"
                    )));
                }
            }
            retry_step
        };
        next = Some(retry_step);
    }
}
