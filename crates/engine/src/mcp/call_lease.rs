use super::*;

#[derive(Debug, thiserror::Error)]
#[error("The connector sign-in changed. Try the call again.")]
pub(crate) struct McpSignInChanged;

impl McpLeasedCall {
    pub(super) fn bind(&mut self, binding: &McpCallBinding) -> Result<()> {
        let connection = &mut self.leased.connection;
        if binding
            .sign_in
            .is_some_and(|sign_in| connection.sign_in != Some(sign_in))
        {
            return Err(McpSignInChanged.into());
        }
        if let Some(call) = &binding.account {
            let McpLeasedAction::Tool { route, arguments } = &self.action else {
                return Err(account_connector::AccountConnectorError::unchecked().into());
            };
            call.check(connection.workspace_generation, &route.tool, arguments)?;
        }
        connection.account_call.clone_from(&binding.account);
        Ok(())
    }
}

pub(super) enum LeaseError {
    Busy(Arc<McpCallLane>),
    Changed,
    Retired,
}

impl LeaseError {
    pub(super) fn into_step(self, retry: Option<Box<McpToolRoute>>) -> Result<McpToolCallStep> {
        match self {
            Self::Busy(lane) => Ok(McpToolCallStep::Wait(McpCallQueue { lane, retry })),
            Self::Retired => {
                anyhow::bail!("MCP connection retired before dispatch; prepare a new call")
            }
            Self::Changed => {
                anyhow::bail!("MCP authorization changed while waiting; prepare a new call")
            }
        }
    }
}

impl McpConnection {
    pub(super) async fn lease_for_call(
        &mut self,
        turn: Option<McpCallTurn>,
    ) -> std::result::Result<LeasedConnection, LeaseError> {
        if turn.as_ref().is_some_and(|held| {
            held.lane.workspace_generation != self.workspace_generation
                || held.lane.sign_in != self.sign_in
        }) {
            return Err(LeaseError::Changed);
        }
        let lane = self.call_lane();
        let held = turn
            .filter(|turn| Arc::ptr_eq(&turn.lane, &lane))
            .map(|turn| turn.guard);
        let turn = match held {
            Some(turn) => turn,
            None => match Arc::clone(&lane.turn).try_lock_owned() {
                Ok(turn) => turn,
                Err(_) => return Err(LeaseError::Busy(lane)),
            },
        };
        let transport = Arc::clone(&lane.transport).lock_owned().await;
        if lane.broken.load(Ordering::SeqCst) || lane.interrupt.is_cancelled() {
            return Err(LeaseError::Retired);
        }
        let connection = McpConnection {
            workspace_generation: self.workspace_generation,
            account_call: None,
            sign_in: self.sign_in,
            auth_context: Arc::clone(&self.auth_context),
            name: self.name.clone(),
            transport: Box::new(LeasedTransport {
                transport,
                _turn: turn,
            }),
            tools: Vec::new(),
            prepared_input_schemas: Vec::new(),
            resources: Vec::new(),
            resource_templates: Vec::new(),
            prompts: Vec::new(),
            skills: Vec::new(),
            skills_extension: self.skills_extension,
            request_id: Arc::clone(&self.request_id),
            pending_reply: None,
            state: self.state,
            config: self.config.clone(),
            runtime_registration: self.runtime_registration.clone(),
            server_capabilities: self.server_capabilities,
            instructions: None,
            discovery_timeout: self.discovery_timeout,
            read_timeout_secs: self.read_timeout_secs,
            cancel_token: lane.interrupt.child_token(),
            authority_revocation_reason: Arc::clone(&self.authority_revocation_reason),
            authority_watch: None,
            catalog_generation: self.catalog_generation,
            connect_sequence: self.connect_sequence,
            catalog_revision: self.catalog_revision,
            catalog_fresh_until: None,
            catalog_stale: false,
            decision_key: self.decision_key,
            call_lane: None,
        };
        Ok(LeasedConnection { connection, lane })
    }
}

impl McpConnection {
    pub(super) async fn cancel_request(
        &mut self,
        id: String,
        reason: String,
        budget: Duration,
    ) -> bool {
        if self.state != ConnectionState::Ready || self.cancel_token.is_cancelled() {
            return false;
        }
        let notification = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": { "requestId": id, "reason": reason },
        });
        if matches!(
            tokio::time::timeout(budget, self.send_decided(notification, None, budget)).await,
            Ok(Ok(()))
        ) {
            true
        } else {
            self.state = ConnectionState::Disconnected;
            false
        }
    }
}

struct ActiveCallGuard(Option<LeasedConnection>);

impl Drop for ActiveCallGuard {
    fn drop(&mut self) {
        let Some(mut leased) = self.0.take() else {
            return;
        };
        leased.lane.broken.store(true, Ordering::SeqCst);
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        runtime.spawn(async move {
            let notified = if let Some(id) = leased.connection.pending_reply.take() {
                leased
                    .connection
                    .cancel_request(
                        id,
                        "Caller cancelled the request".into(),
                        Duration::from_millis(150),
                    )
                    .await
            } else {
                false
            };
            let slot = Arc::clone(&leased.lane.transport);
            drop(leased);
            let mut transport = {
                let mut slot = slot.lock().await;
                std::mem::replace(&mut *slot, Box::new(DetachedTransport))
            };
            if notified {
                let _ = tokio::time::timeout(Duration::from_millis(75), transport.recv()).await;
            }
            let _ = tokio::time::timeout(Duration::from_secs(3), transport.shutdown()).await;
        });
    }
}

impl McpLeasedCall {
    pub(super) async fn run(
        self,
        decision: Option<&crate::core::engine::HumanDecision>,
        cancel: Option<&tokio_util::sync::CancellationToken>,
    ) -> McpToolCallOutcome {
        let Self {
            leased,
            action,
            timeout,
            final_attempt,
        } = self;
        let lane = Arc::clone(&leased.lane);
        let target = match &action {
            McpLeasedAction::Tool { route, .. } => McpCallTarget::Tool(Box::new((**route).clone())),
            McpLeasedAction::ReadResource {
                server_name,
                skill_file,
                ..
            } => McpCallTarget::Helper {
                server_name: server_name.clone(),
                skill_file: skill_file.clone(),
            },
            McpLeasedAction::GetPrompt { server_name, .. } => McpCallTarget::Helper {
                server_name: server_name.clone(),
                skill_file: None,
            },
        };
        let perform = async move {
            let mut active = ActiveCallGuard(Some(leased));
            let leased = active.0.as_mut().expect("newly acquired MCP call lease");
            let result = match action {
                McpLeasedAction::Tool { route, arguments } => {
                    let connection = &mut leased.connection;
                    let result = connection
                        .call_tool_decided(&route.tool.name, arguments, timeout, decision)
                        .await;
                    if !final_attempt
                        && let Err(error) = &result
                        && mcp_call_error_retires_connection(error)
                    {
                        leased.lane.broken.store(true, Ordering::SeqCst);
                    }
                    result
                }
                McpLeasedAction::ReadResource { uri, .. } => {
                    leased.connection.read_resource(&uri, timeout).await
                }
                McpLeasedAction::GetPrompt {
                    prompt_name,
                    arguments,
                    ..
                } => {
                    leased
                        .connection
                        .get_prompt(&prompt_name, arguments, timeout)
                        .await
                }
            };
            active.0 = None;
            result
        };
        let result = if let Some(cancel) = cancel {
            tokio::select! {
                biased;
                () = cancel.cancelled() => Err(anyhow::anyhow!("MCP call was cancelled")),
                result = perform => result,
            }
        } else {
            perform.await
        };
        McpToolCallOutcome {
            result,
            lane,
            target,
            final_attempt,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Grant(u64);

    impl AuthContext for Grant {
        fn env(&self, _: &str) -> Option<String> {
            None
        }

        fn mcp_bearer_generation(&self, _: &str, _: &str, _: &str) -> Option<u64> {
            Some(self.0)
        }
    }

    #[tokio::test]
    async fn workspace_mcp_retries_and_waiting_calls_cannot_change_accounts() -> Result<()> {
        let mut pool = McpPool::new(McpConfig::default());
        let install = |pool: &mut McpPool, generation| {
            pool.insert_test_connection("service", &["lookup"], None);
            let conn = pool.connections.get_mut("service").unwrap();
            conn.config = serde_json::from_value(serde_json::json!({
                "url":"https://fixture.example/mcp",
                "bearer_token_env_var":"TOKEN"
            }))
            .unwrap();
            conn.auth_context = Arc::new(Grant(generation));
            conn.workspace_generation = Some(generation);
        };
        install(&mut pool, 1);
        let route = pool.capture_tool_route("service".into(), "lookup".into())?;
        let old = pool.connections.get_mut("service").unwrap();
        let timeouts = pool.config.timeouts;
        assert!(route.permits(old, timeouts));
        let lane = old.call_lane();
        let (turn, _) = McpCallQueue {
            lane: Arc::clone(&lane),
            retry: None,
        }
        .wait()
        .await;
        install(&mut pool, 2);
        let new = pool.connections.get_mut("service").unwrap();
        assert!(new.catalog_authorized());
        assert!(!route.permits(new, timeouts));
        assert!(matches!(
            new.lease_for_call(Some(turn)).await,
            Err(LeaseError::Changed)
        ));
        let failure = McpToolCallOutcome {
            result: Err(anyhow::anyhow!("HTTP 401 Unauthorized")),
            lane,
            target: McpCallTarget::Tool(Box::new(route)),
            final_attempt: false,
        };
        let error = pool
            .finish_tool_call(failure)
            .await
            .err()
            .expect("retired lane");
        assert_eq!(error.to_string(), stale_workspace_reply().to_string());
        assert!(pool.connections["service"].is_ready());
        assert!(!pool.server_needs_auth("service"));
        Ok(())
    }
}
