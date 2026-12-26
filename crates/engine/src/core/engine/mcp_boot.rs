use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{Engine, spawn_supervised};
use crate::mcp::{BackgroundConnectSettlement, McpPool, McpSupervisorUpdate};

type ExplicitConnectJoin =
    Result<(String, Result<crate::mcp::McpConnection, anyhow::Error>), tokio::task::JoinError>;

/// In-flight connects a turn started because its explicit tool selection
/// named them (#6033). `names` tracks the still-unresolved servers so an
/// abort can clear their `connecting` marks in the pool; the catalog
/// generation pins the authority the batch was spawned under.
struct ExplicitMcpConnects {
    connects: tokio::task::JoinSet<(String, Result<crate::mcp::McpConnection, anyhow::Error>)>,
    names: HashSet<String>,
    catalog_generation: u64,
}

impl Engine {
    /// Start the connection supervisor once per pool. The task holds only a
    /// Weak between sweeps, but an in-flight handshake holds the pool. Keep
    /// its abort handle so a boundary stops that work and queued diagnoses.
    pub(super) async fn ensure_mcp_supervisor(&mut self) {
        if self.child_host.is_some() || self.mcp_supervisor_rx.is_some() {
            return;
        }
        let Some(pool) = self.mcp_pool.as_ref().cloned() else {
            return;
        };
        let (tx, rx) = mpsc::channel(16);
        self.mcp_supervisor_rx = Some(rx);
        pool.lock().await.set_supervisor_tx(Some(tx.downgrade()));
        let weak = Arc::downgrade(&pool);
        let task = spawn_supervised(
            "mcp-supervisor",
            std::panic::Location::caller(),
            McpPool::supervise_pool(weak, tx),
        );
        self.mcp_supervisor_task = Some(task.abort_handle());
    }

    /// Apply one supervisor sweep: deaths and failures refresh the engine's
    /// error map, recoveries clear it, parking writes the suspended notice.
    /// Emits a finished boot update exactly when something changed, so the
    /// Extensions rows flip with liveness instead of parking on stale-ready.
    pub(super) async fn apply_mcp_supervisor_update(&mut self, update: McpSupervisorUpdate) {
        if update.is_empty() {
            return;
        }
        let catalog_changed =
            !update.recovered.is_empty() || !update.died.is_empty() || !update.refreshed.is_empty();
        for (name, error) in update.died.into_iter().chain(update.failed) {
            self.mcp_connection_errors.insert(name, error);
        }
        for name in &update.recovered {
            self.mcp_connection_errors.remove(name);
        }
        for name in update.parked {
            self.mcp_connection_errors.insert(
                name.clone(),
                format!(
                    "Auto-reconnect suspended after repeated failures; `/mcp retry {name}` to try again."
                ),
            );
        }
        if catalog_changed {
            self.session.pending_prefix_change_reason = Some("mcp-session-boot".to_string());
        }
        let generation = self.next_mcp_event_generation();
        self.emit_mcp_session_boot(generation, !self.mcp_boot_in_flight)
            .await;
    }

    /// Explicit MCP tool selections need their schemas on the first request.
    /// Under lazy boot a selected server may never have been started, so this
    /// begins those connects itself — off the mailbox — and then waits on the
    /// boot pass and the explicit connects together under the one deadline.
    pub(super) async fn wait_for_explicit_mcp_boot(
        &mut self,
        allowed_tools: Option<&[String]>,
        skill_mcp_servers: &[String],
    ) {
        let requested = self.explicit_mcp_tool_names(allowed_tools);
        let Some(pool) = self.mcp_pool.as_ref() else {
            return;
        };
        let names = {
            let pool = pool.lock().await;
            let mut names = pool.explicitly_selected_server_names(&requested);
            if allowed_tools.is_none() && !skill_mcp_servers.is_empty() {
                let enabled = pool.enabled_server_names();
                names.extend(
                    skill_mcp_servers
                        .iter()
                        .filter(|name| enabled.contains(name))
                        .cloned(),
                );
                names.sort();
                names.dedup();
            }
            names
        };
        self.wait_for_named_mcp_boot_with_detach(&names, Self::MCP_BOOT_UI_WAIT, None, true)
            .await;
    }

    /// One bounded connection wait for explicit selection and actual discovery.
    /// The names are existing pool identities, never guessed tool suffixes.
    pub(super) async fn wait_for_named_mcp_boot(
        &mut self,
        names: &[String],
        wait: Duration,
        withdraw: Option<&CancellationToken>,
    ) {
        self.wait_for_named_mcp_boot_with_detach(names, wait, withdraw, false)
            .await;
    }

    pub(super) async fn wait_for_named_mcp_boot_with_detach(
        &mut self,
        names: &[String],
        wait: Duration,
        withdraw: Option<&CancellationToken>,
        detach_on_timeout: bool,
    ) {
        if names.is_empty() {
            return;
        }
        // A turn must start even when a selected server never answers. An
        // unreachable or un-authenticated MCP server is an ordinary state, not
        // an exceptional one, so waiting without a deadline here turned one bad
        // row in the config into an unresponsive session. Past the deadline the
        // turn proceeds with the tools that are ready; the connects keep
        // running, and the missing server's tools become available on a later
        // turn.
        let deadline = tokio::time::Instant::now() + wait;
        let mut explicit = self.start_named_mcp_connects(names).await;
        let started_explicit = !explicit.names.is_empty();
        if started_explicit {
            // The connects are in flight now — surfaces should show the
            // selected servers as connecting, not configured.
            let generation = self.next_mcp_event_generation();
            self.emit_mcp_session_boot(generation, false).await;
        }
        while self.mcp_boot_in_flight || !explicit.connects.is_empty() {
            if tokio::time::Instant::now() >= deadline {
                tracing::info!(
                    waited_secs = wait.as_secs(),
                    "starting the turn before every selected MCP server is ready"
                );
                break;
            }
            self.drain_mcp_boot_updates().await;
            let Some(pool) = self.mcp_pool.as_ref() else {
                break;
            };
            let needs_schema = {
                let pool = pool.lock().await;
                let connecting = Self::mcp_connecting_names(&pool, &self.mcp_connection_errors);
                !explicit.connects.is_empty()
                    || connecting.iter().any(|server| {
                        names.contains(server) && !pool.is_background_connecting(server)
                    })
            };
            if !needs_schema {
                break;
            }
            // The deadline has to cover this await too: a server that accepts
            // the connection and then goes quiet sends no progress update at
            // all, so checking only at the top of the loop would still park the
            // turn here indefinitely.
            let joined = tokio::select! {
                _ = self.cancel_token.cancelled() => break,
                () = async {
                    match withdraw {
                        Some(token) => token.cancelled().await,
                        None => std::future::pending().await,
                    }
                } => break,
                () = tokio::time::sleep_until(deadline) => break,
                update = async {
                    match self.mcp_boot_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    match update {
                        Some(update) => self.apply_mcp_boot_update(update).await,
                        // The boot channel closing means the pass ended without a
                        // Finished update; explicit connects may still be running.
                        None => {
                            if let Some(generation) = self.mcp_boot_generation {
                                self.finish_mcp_boot_generation(generation);
                            }
                        }
                    }
                    continue;
                }
                joined = explicit.connects.join_next(), if !explicit.connects.is_empty() => joined,
            };
            if let Some(joined) = joined {
                self.store_explicit_connect_result(&mut explicit, joined)
                    .await;
            }
        }
        let mut detached = false;
        if detach_on_timeout
            && tokio::time::Instant::now() >= deadline
            && !self.cancel_token.is_cancelled()
            && !withdraw.is_some_and(CancellationToken::is_cancelled)
            && !explicit.connects.is_empty()
            && self.mcp_pool.is_some()
        {
            self.detach_explicit_mcp_connects(explicit, withdraw).await;
            detached = true;
        } else if !explicit.connects.is_empty() {
            // Close out the in-flight marks: a deadline-aborted server must
            // stop reading "connecting" on the next paint.
            explicit.connects.abort_all();
            if let Some(pool) = self.mcp_pool.as_ref() {
                pool.lock().await.cancel_connecting(&explicit.names);
            }
        }
        if started_explicit {
            let generation = self.next_mcp_event_generation();
            self.emit_mcp_session_boot(generation, !self.mcp_boot_in_flight && !detached)
                .await;
        }
    }

    async fn detach_explicit_mcp_connects(
        &mut self,
        mut explicit: ExplicitMcpConnects,
        withdraw: Option<&CancellationToken>,
    ) {
        let Some(pool) = self.mcp_pool.as_ref() else {
            explicit.connects.abort_all();
            return;
        };
        let weak = Arc::downgrade(pool);
        let withdraw = withdraw.cloned();
        let mut pool = pool.lock().await;
        while pool.background_connects.try_join_next().is_some() {}
        let (token, pool_cancel, supervisor_tx) =
            pool.register_background_connects(&explicit.names);
        pool.background_connects.spawn(async move {
            loop {
                let joined = tokio::select! {
                    biased;
                    _ = pool_cancel.cancelled() => break,
                    () = async {
                        match withdraw.as_ref() {
                            Some(token) => token.cancelled().await,
                            None => std::future::pending().await,
                        }
                    } => break,
                    joined = explicit.connects.join_next() => joined,
                };
                let Some(joined) = joined else {
                    break;
                };
                let (name, result) = match joined {
                    Ok(item) => item,
                    Err(error) => {
                        tracing::warn!(%error, "detached MCP connect task failed");
                        continue;
                    }
                };
                let Some(pool) = weak.upgrade() else {
                    break;
                };
                let settlement = {
                    let mut guard = pool.lock().await;
                    if pool_cancel.is_cancelled()
                        || withdraw
                            .as_ref()
                            .is_some_and(CancellationToken::is_cancelled)
                    {
                        break;
                    }
                    guard.settle_background_connect(
                        token,
                        explicit.catalog_generation,
                        name.clone(),
                        result,
                    )
                };
                if matches!(
                    settlement,
                    BackgroundConnectSettlement::Update(_)
                        | BackgroundConnectSettlement::Superseded
                ) {
                    explicit.names.remove(&name);
                }
                let (update, stop) = match settlement {
                    BackgroundConnectSettlement::Update(update) => (Some(update), false),
                    BackgroundConnectSettlement::Superseded => (None, false),
                    BackgroundConnectSettlement::Stale => (None, true),
                    BackgroundConnectSettlement::ConfigReloadError(error) => (
                        Some(McpSupervisorUpdate {
                            failed: vec![("configuration".to_string(), error)],
                            ..Default::default()
                        }),
                        true,
                    ),
                };
                if let Some(update) = update
                    && let Some(tx) = supervisor_tx
                        .as_ref()
                        .and_then(tokio::sync::mpsc::WeakSender::upgrade)
                {
                    tokio::select! {
                        biased;
                        _ = pool_cancel.cancelled() => break,
                        () = async {
                            match withdraw.as_ref() {
                                Some(token) => token.cancelled().await,
                                None => std::future::pending().await,
                            }
                        } => break,
                        _ = tx.send(update) => {}
                    }
                }
                if stop {
                    break;
                }
            }
            explicit.connects.abort_all();
            if let Some(pool) = weak.upgrade() {
                pool.lock()
                    .await
                    .finish_background_connects(token, &explicit.names);
            }
        });
    }

    /// Start connects for servers an explicit tool selection covers but the
    /// boot pass left lazy (#6033). Selection is intent: cooldowns do not
    /// apply, but enabled/allowed/plugin authority checks do.
    async fn start_named_mcp_connects(&mut self, names: &[String]) -> ExplicitMcpConnects {
        let mut state = ExplicitMcpConnects {
            connects: tokio::task::JoinSet::new(),
            names: HashSet::new(),
            catalog_generation: 0,
        };
        let Some(pool) = self.mcp_pool.as_ref() else {
            return state;
        };
        let (pending, errors, timeouts, network_policy, generation, backend, auth_context) = {
            let mut pool = pool.lock().await;
            let (pending, errors) = pool.take_pending_connects_for(names);
            (
                pending,
                errors,
                pool.connect_timeouts(),
                pool.cloned_network_policy(),
                pool.current_catalog_generation(),
                pool.backend(),
                pool.auth_context(),
            )
        };
        for (name, error) in errors {
            self.mcp_connection_errors
                .insert(name, crate::mcp::format_mcp_error_for_display(&error));
        }
        for (name, _) in &pending {
            self.mcp_connection_errors.remove(name.as_str());
        }
        state.catalog_generation = generation;
        state.names = pending.iter().map(|(name, _)| name.clone()).collect();
        state.connects = McpPool::spawn_pending_connects_with_auth_context(
            pending,
            timeouts,
            network_policy,
            generation,
            backend,
            auth_context,
        );
        state
    }

    /// Store one resolved explicit connect under the same authority
    /// discipline as the boot pass: a config reload mid-handshake invalidates
    /// the rest of the batch instead of letting old-authority results land.
    async fn store_explicit_connect_result(
        &mut self,
        explicit: &mut ExplicitMcpConnects,
        joined: ExplicitConnectJoin,
    ) {
        let (name, result) =
            joined.unwrap_or_else(|error| ("connection task".to_string(), Err(error.into())));
        explicit.names.remove(&name);
        let Some(pool) = self.mcp_pool.as_ref() else {
            return;
        };
        {
            let mut pool = pool.lock().await;
            let reload = pool.reload_if_config_changed().await;
            if reload.is_err() || pool.current_catalog_generation() != explicit.catalog_generation {
                explicit.connects.abort_all();
                explicit.names.insert(name);
                pool.cancel_connecting(&explicit.names);
                explicit.names.clear();
                if let Err(error) = reload {
                    self.mcp_connection_errors.insert(
                        "configuration".to_string(),
                        crate::mcp::format_mcp_error_for_display(&error),
                    );
                }
                return;
            }
            let result =
                result.and_then(|connection| pool.store_ready_connection(name.clone(), connection));
            match result {
                Ok(()) => {
                    self.mcp_connection_errors.remove(&name);
                }
                Err(error) => {
                    pool.note_connect_failure(&name, &error);
                    self.mcp_connection_errors
                        .insert(name, crate::mcp::format_mcp_error_for_display(&error));
                }
            }
        }
        self.session.pending_prefix_change_reason = Some("mcp-session-boot".to_string());
        let generation = self.next_mcp_event_generation();
        self.emit_mcp_session_boot(
            generation,
            !self.mcp_boot_in_flight && explicit.connects.is_empty(),
        )
        .await;
    }
}
