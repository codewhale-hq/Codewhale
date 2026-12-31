//! Private captured child configuration for the canonical Engine.
use super::*;
use crate::core::ops::TurnInputAuthorship;
use crate::tools::subagent::engine::ChildAuthority;
use anyhow::anyhow;

pub(super) struct ChildHostSetup {
    pub authority: Arc<ChildAuthority>,
    pub system_prompt: SystemPrompt,
    pub attachment: Option<crate::extension_host::HostAttachment>,
}
pub(super) struct ChildHostState {
    pub authority: Arc<ChildAuthority>,
    pub system_prompt: SystemPrompt,
    job: Option<Arc<crate::tools::subagent::engine::ChildJob>>,
    handle: Option<EngineHandle>,
    route_runtime: crate::tools::subagent::SubAgentRuntime,
    replacements_tried: usize,
    pin_fallback_used: bool,
    pending_route: Option<(
        crate::tools::subagent::SubAgentRuntime,
        ValidatedRuntimeRoute,
    )>,
    pub(super) request_stop_reason: Option<&'static str>,
    board_reminder: crate::tools::subagent::board::FleetPostReminder,
}
impl From<ChildHostSetup> for ChildHostState {
    fn from(setup: ChildHostSetup) -> Self {
        let route_runtime = setup.authority.runtime.clone();
        Self {
            route_runtime,
            replacements_tried: 0,
            pin_fallback_used: false,
            pending_route: None,
            request_stop_reason: None,
            board_reminder: Default::default(),
            authority: setup.authority,
            system_prompt: setup.system_prompt,
            job: None,
            handle: None,
        }
    }
}
impl ChildHostState {
    pub(super) fn record_executed_action(&self, tool_name: &str, tool_input: &Value) {
        let action = crate::core::authority::auto_review::AutoReviewChildAction::from_tool_call(
            tool_name, tool_input,
        );
        self.authority
            .executed_actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(action);
    }
}
impl Engine {
    pub(super) fn share_mcp_configuration(&self, context: &mut crate::tools::ToolContext) {
        let path = self.session.mcp_config_path.clone();
        context
            .runtime
            .mcp_read_scope
            .include(&path, &self.session.workspace);
        context.runtime.session_mcp_config_path = Some(path);
    }

    pub(super) fn limit_mcp_pool(&self, pool: McpPool) -> McpPool {
        let Some(child) = self.child_host.as_ref() else {
            return pool
                .with_disallowed_tools(self.config.disallowed_tools.clone().unwrap_or_default());
        };
        let runtime = &child.authority.runtime;
        let pool = pool.with_disallowed_tools(runtime.worker_profile.denied_tools.clone());
        pool.with_read_scope(runtime.context.runtime.mcp_read_scope.clone())
    }

    pub(super) fn new_tool_execution_id(&self) -> String {
        self.child_host.as_ref().map_or_else(
            || uuid::Uuid::new_v4().to_string(),
            |child| child.authority.new_execution_id(),
        )
    }

    pub fn new_child_admitted(
        mut config: EngineConfig,
        api_config: &Config,
        authority: Arc<ChildAuthority>,
        system_prompt: SystemPrompt,
        attachment: Option<crate::extension_host::HostAttachment>,
    ) -> Result<(Self, EngineHandle)> {
        anyhow::ensure!(
            config.workspace == authority.runtime.context.workspace,
            "child Engine workspace differs from its captured caller"
        );
        anyhow::ensure!(
            !authority.runtime.context.state_namespace.trim().is_empty(),
            "child Engine needs its captured root session namespace"
        );
        config.session_id = Some(authority.runtime.context.state_namespace.clone());
        config.plugin_registry = authority.runtime.context.plugin_registry.clone();
        config.runtime_services = authority.runtime.context.runtime.clone();
        config.mcp_auth_context =
            crate::mcp::McpAuthContext(Arc::clone(&authority.runtime.mcp_auth_context));
        config.todos = authority.runtime.todos.clone();
        config.max_spawn_depth = authority.runtime.max_spawn_depth;
        config.compaction =
            crate::tools::subagent::engine::bind_child_compaction_config(&authority.runtime);
        config.allow_shell = authority.runtime.allow_shell;
        config.trust_mode = authority.runtime.context.trust_mode;
        config.network_policy = authority.runtime.context.network_policy.clone();
        if let Some(skills_dir) = authority.runtime.context.skills_dir.as_ref() {
            config.skills_dir = skills_dir.clone();
        }
        config.skills_config = authority.runtime.context.skills_config.clone();
        config.features = authority.runtime.context.features.clone();
        config.snapshots_enabled = false;
        config.memory_enabled = false;
        config.terminal_chrome_enabled = false;
        config.advisor_config = crate::tools::subagent::AdvisorConfig::disabled();
        config.goal_objective = None;
        config.goal_status = GoalStatus::Paused;
        config.tools = api_config.tools.clone();
        config.mcp_config_path = config
            .runtime_services
            .session_mcp_config_path
            .clone()
            .unwrap_or_default();
        config.search_native = api_config.search_native().or_else(|| {
            let chosen = authority.runtime.context.third_party_search.chosen()?;
            chosen.native_off.then_some(false)
        });
        config.exec_policy_engine = api_config.exec_policy_engine.clone();
        let third_party_search = authority.runtime.context.third_party_search.for_child();
        let (mut engine, handle) = Self::new_admitted(
            config,
            api_config,
            Some(EngineHostSetup::Child(ChildHostSetup {
                authority,
                system_prompt,
                attachment,
            })),
        );
        engine.third_party_search = third_party_search;
        engine
            .child_host
            .as_mut()
            .expect("captured child setup")
            .handle = Some(handle.clone());
        // The actual caller supplied this frozen concrete client. Route
        // identity is still resolved and installed by the same Core seam.
        engine.model_client_injected = true;
        let posture = engine.runtime_authority_snapshot();
        engine.apply_runtime_mode_policy(&TurnAuthority::from_effective_fields(
            posture.mode,
            posture.allow_shell,
            posture.trust_mode,
            posture.auto_approve,
            posture.approval_mode,
        ));
        Ok((engine, handle))
    }
}

impl Engine {
    pub fn install_child_job(
        &mut self,
        job: Arc<crate::tools::subagent::engine::ChildJob>,
        seed: Vec<Message>,
    ) -> Result<()> {
        let state = self
            .child_host
            .as_mut()
            .ok_or_else(|| anyhow!("not a captured child Engine"))?;
        anyhow::ensure!(
            Arc::ptr_eq(&state.authority, &job.authority),
            "child job changed captured authority"
        );
        anyhow::ensure!(state.job.is_none(), "child assignment is already installed");
        let system = state.system_prompt.clone();
        state.job = Some(job);
        self.restore_session_history(seed, Some(system), true);
        if let Some(state) = self.child_host.as_ref() {
            Self::apply_child_parent_intent(&mut self.session, &state.authority.runtime);
        }
        Ok(())
    }

    pub fn child_turn_spec(
        &self,
        content: String,
        allowed_tools: Option<Vec<String>>,
    ) -> Result<TurnSpec> {
        let state = self
            .child_host
            .as_ref()
            .ok_or_else(|| anyhow!("not a captured child Engine"))?;
        state
            .authority
            .validate_context(&state.authority.context())?;
        let posture = self.runtime_authority_snapshot();
        Ok(TurnSpec {
            profile_constitution: None,
            content,
            images: Vec::new(),
            mode: posture.mode,
            route: Box::new(self.current_runtime_route().map_err(anyhow::Error::msg)?),
            compaction: Box::new(self.config.compaction.clone()),
            initial_routed_usage: Box::default(),
            goal_objective: None,
            goal_token_budget: None,
            goal_status: GoalStatus::Paused,
            reasoning_effort: state.route_runtime.reasoning_effort.clone(),
            reasoning_effort_auto: false,
            auto_model: false,
            allow_shell: state.authority.runtime.allow_shell && posture.allow_shell,
            trust_mode: state.authority.runtime.context.trust_mode,
            auto_approve: posture.auto_approve,
            approval_mode: posture.approval_mode,
            translation_enabled: false,
            allowed_tools,
            dynamic_tools: Vec::new(),
            hook_executor: self.config.hook_executor.clone(),
            verbosity: None,
            provenance: UserInputProvenance::Runtime,
            input_authorship: TurnInputAuthorship::NotPerson,
            submission_id: state
                .job
                .as_ref()
                .and_then(|job| job.take_initial_submission_id()),
            max_output_tokens: None,
        })
    }

    pub(super) fn child_job(&self) -> Option<Arc<crate::tools::subagent::engine::ChildJob>> {
        self.child_host.as_ref().and_then(|state| state.job.clone())
    }
    pub(super) async fn remind_fleet_worker_to_post(&mut self, turn: &TurnContext) {
        let Some(job) = self.child_job() else {
            return;
        };
        let authority = &job.authority;
        let step = turn.steps_used();
        let finishing = turn
            .step_limit()
            .is_some_and(|limit| step.saturating_add(2) > limit);
        if finishing
            || !authority.agent_action_permitted("post_board")
            || !authority.is_tool_allowed("agent")
        {
            return;
        }
        let last_post_seq = authority
            .runtime
            .manager
            .read()
            .await
            .fleet_board_last_post_seq_while_live(&authority.owner_agent_id);
        let due = last_post_seq.is_some_and(|seq| {
            self.child_host
                .as_mut()
                .is_some_and(|state| state.board_reminder.due(step, seq))
        });
        if due {
            self.add_session_message(crate::runtime_handoff::harness_notice_runtime_message(
                crate::tools::subagent::board::POST_REMINDER,
            ))
            .await;
        }
    }
    pub(super) fn child_request_protocol(&self) -> Option<codewhale_config::provider::WireFormat> {
        self.child_host
            .as_ref()
            .map(|state| state.route_runtime.client.wire_format())
    }
    pub(super) async fn handle_child_send_message(
        &mut self,
        spec: TurnSpec,
    ) -> Result<Option<crate::tools::subagent::SubAgentResult>> {
        use crate::tools::subagent::SubAgentStatus;
        let job = self
            .child_job()
            .ok_or_else(|| anyhow!("child Engine has no admitted assignment"))?;
        self.child_host
            .as_mut()
            .expect("captured child")
            .request_stop_reason = None;
        let replay_content = spec.content.clone();
        let replay_scope = spec.allowed_tools.clone();
        let deadline = job.deadline;
        let admitted = self
            .admitted_turn_control
            .as_ref()
            .map(|control| control.cancel.clone());
        let timer = deadline.zip(admitted).map(|(deadline, cancel)| {
            let job = job.clone();
            turn_heartbeat::AbortOnDrop(tokio::spawn(async move {
                tokio::time::sleep_until(deadline.into()).await;
                job.stop_for_limit(codewhale_protocol::agent_run::AgentLimitKind::WallTime);
                cancel.cancel();
            }))
        });
        let outcome = Box::pin(self.handle_send_message(spec)).await;
        drop(timer);
        job.project(&self.session.messages, job.steps()).await?;
        if job.authority.runtime.cancel_token.is_cancelled() {
            return job
                .finish(
                    &self.session.messages,
                    job.steps(),
                    SubAgentStatus::Cancelled,
                    None,
                    None,
                )
                .await
                .map(Some);
        }
        let pending_route = self
            .child_host
            .as_mut()
            .and_then(|state| state.pending_route.take());
        if let Some((runtime, route)) = pending_route {
            // The old request failed before a response. A fresh admitted turn
            // reuses the exact original task on this same Engine/FIFO; it rebuilds
            // tools, Native prompt sections and Core dispatch receipts together.
            let client = runtime.client.clone();
            let compaction = crate::tools::subagent::engine::bind_child_compaction_config(&runtime);
            self.install_validated_runtime_route(route);
            self.model_client = Some(Arc::new(client));
            self.session.reasoning_effort = runtime.reasoning_effort.clone();
            self.session.reasoning_effort_auto = runtime.reasoning_effort_auto;
            self.config.compaction = compaction;
            job.installed_replacement(&runtime.model);
            self.child_host
                .as_mut()
                .expect("captured child")
                .route_runtime = runtime;
            let spec = self.child_turn_spec(replay_content, replay_scope)?;
            self.child_host
                .as_ref()
                .expect("captured child")
                .handle
                .as_ref()
                .expect("same Engine handle")
                .send(Op::SendMessage(spec))
                .await?;
            return Ok(None);
        }
        let (status, error) = match outcome {
            SendMessageOutcome::Finished { status, error } => (status, error),
            SendMessageOutcome::NotStarted { error } => (TurnOutcomeStatus::Failed, error),
        };
        if let Some(cause) = job.budget_reason() {
            let report = crate::tools::subagent::budget_handback::latest_worker_text(
                &self.session.messages,
                job.fork_context,
            )
            .map(|text| self.redact_tool_output_for_transcript(&text));
            return job
                .finish(
                    &self.session.messages,
                    job.steps(),
                    SubAgentStatus::BudgetExhausted,
                    report,
                    Some(&cause),
                )
                .await
                .map(Some);
        }
        let own_start = self
            .session
            .messages
            .iter()
            .rposition(|message| {
                message.role == codewhale_models::Role::System
                    && message.content.iter().any(|block| {
                        matches!(block, ContentBlock::Text { text, .. }
                            if text.starts_with(crate::tools::subagent::SUBAGENT_CONTEXT_OPEN))
                    })
            })
            .map_or(0, |index| index + 1);
        let text = self.session.messages[own_start..]
            .iter()
            .rev()
            .find(|message| {
                message.role == codewhale_models::Role::Assistant
                    || (matches!(
                        status,
                        TurnOutcomeStatus::Interrupted | TurnOutcomeStatus::Failed
                    ) && message.role == codewhale_models::Role::InterruptedAssistant)
            })
            .map(|message| {
                message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text, .. } if !text.trim().is_empty() => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|text| !text.trim().is_empty());
        let child_status = match (status, error.as_ref(), text.as_ref()) {
            (TurnOutcomeStatus::Completed, None, Some(_)) => SubAgentStatus::Completed,
            (TurnOutcomeStatus::Interrupted, _, _) => SubAgentStatus::Interrupted(
                error
                    .clone()
                    .unwrap_or_else(|| "Core child turn interrupted".into()),
            ),
            (TurnOutcomeStatus::Failed, _, _)
                if self
                    .child_host
                    .as_ref()
                    .and_then(|state| state.request_stop_reason)
                    == Some("request_outcome_unknown") =>
            {
                SubAgentStatus::Interrupted(error.clone().unwrap_or_else(|| {
                    "provider request outcome unknown; checkpoint preserved".into()
                }))
            }
            (TurnOutcomeStatus::Failed, Some(reason), _)
                if reason == super::dispatch::FLEET_NO_PROGRESS_STOP =>
            {
                // Core's terminal no-progress report stays Failed even after
                // earlier steps; checkpoint preservation cannot erase its cause.
                SubAgentStatus::Failed(reason.clone())
            }
            (TurnOutcomeStatus::Failed, _, _) if job.steps() > 1 => {
                SubAgentStatus::Interrupted(error.clone().unwrap_or_else(|| {
                    "child stopped after prior work; checkpoint preserved".into()
                }))
            }
            _ => SubAgentStatus::Failed(
                error
                    .clone()
                    .unwrap_or_else(|| "child stopped without a final summary".into()),
            ),
        };
        job.finish(
            &self.session.messages,
            job.steps(),
            child_status,
            text,
            self.child_host
                .as_ref()
                .and_then(|state| state.request_stop_reason)
                .or(error.as_deref()),
        )
        .await
        .map(Some)
    }

    pub(super) fn clear_child_pending_route(&mut self) {
        if let Some(state) = self.child_host.as_mut() {
            state.pending_route = None;
        }
    }

    pub(super) async fn retract_child_unsent_message(
        &mut self,
        mark: crate::core::turn::UnansweredUserMessage,
    ) -> Result<bool> {
        if !self.can_retract_unanswered_user_message(&mark) {
            return Ok(false);
        }
        if let Some(job) = self.child_job() {
            let old = self.session.messages.to_vec();
            // Preserve durable dispatch/history evidence before changing the
            // live projection. The one actor owns both sides of this await.
            if let Err(error) = job.before_replace(&old, &old[..mark.index]).await {
                self.child_host
                    .as_mut()
                    .expect("captured child")
                    .pending_route = None;
                return Err(error);
            }
        }
        Ok(self.retract_unanswered_user_message(mark))
    }

    pub(super) async fn admit_child_first_request_replacement(
        &mut self,
        error: &anyhow::Error,
    ) -> Result<bool> {
        let Some(job) = self.child_job() else {
            return Ok(false);
        };
        if !job.can_replace_first_request() {
            return Ok(false);
        }
        let state = self.child_host.as_mut().expect("captured child");
        let Some((next, source, note)) =
            crate::tools::subagent::engine::approved_first_request_replacement(
                &job,
                &state.route_runtime,
                &mut state.replacements_tried,
                &mut state.pin_fallback_used,
                error,
            )?
        else {
            return Ok(false);
        };
        let api = next
            .api_config
            .as_deref()
            .ok_or_else(|| anyhow!("approved child replacement has no captured config"))?;
        let resolved = crate::route_runtime::resolve_runtime_route_for_identity(
            api,
            next.client.admitted_provider_identity(),
            Some(&next.model),
        )
        .map_err(anyhow::Error::msg)?;
        let mut route = resolved
            .validate_async()
            .await
            .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            next.client.admitted_provider_identity() == &route.identity
                && route.candidate.endpoint().base_url == next.client.base_url(),
            "approved child replacement client differs from its exact route"
        );
        route.client = next.client.clone();
        job.authority.validate_context(&job.authority.context())?;
        job.record_route_replacement(&state.route_runtime, &next, source, note.clone(), error)
            .await;
        state.pending_route = Some((next, route));
        let _ = self.send_event(Event::status(note)).await;
        Ok(true)
    }

    pub async fn run_child(self) -> Result<crate::tools::subagent::SubAgentResult> {
        self.run_owned().await.ok_or_else(|| {
            anyhow!("child Core actor stopped without a terminal assignment receipt")
        })?
    }
}

/// Test observer of Core's actual surface policy and activation cache. It has
/// no executor, permission policy or request producer of its own.
#[cfg(any(test, feature = "test-support"))]
pub struct ChildSurfaceProbe {
    pub(super) policy: ToolSurfacePolicy,
    pub(super) cache: crate::core::session::ToolActivationCache,
}
#[cfg(any(test, feature = "test-support"))]
impl ChildSurfaceProbe {
    pub fn new(catalog: Vec<codewhale_models::Tool>, warm: &[String]) -> Self {
        let policy = ToolSurfacePolicy::new(
            crate::tools::ToolRegistry::new(ToolContext::for_empty_registry()),
            Some(catalog),
            AppMode::Agent,
            &HashSet::new(),
            false,
            None,
            None,
            None,
            tool_catalog::ToolMode::Direct,
        );
        let mut probe = Self {
            policy,
            cache: Default::default(),
        };
        let activated = probe.cache.activate(&probe.policy.catalog, warm);
        probe.policy.active_names.extend(activated.admitted);
        probe
    }
    pub fn catalog(&self) -> &[codewhale_models::Tool] {
        &self.policy.catalog
    }
    pub fn catalog_mut(&mut self) -> &mut Vec<codewhale_models::Tool> {
        &mut self.policy.catalog
    }
    pub fn active_names(&self) -> &HashSet<String> {
        &self.policy.active_names
    }
    pub fn request_tools(
        &mut self,
        catalog: Vec<codewhale_models::Tool>,
        strict: bool,
    ) -> Vec<codewhale_models::Tool> {
        self.policy.catalog = catalog;
        self.cache.revalidate(&self.policy.catalog);
        self.policy.active_names = tool_catalog::initial_active_tools(&self.policy.catalog);
        self.policy
            .active_names
            .extend(self.cache.names().map(str::to_owned));
        tool_catalog::active_tools_for_request(
            &self.policy.catalog,
            &self.policy.active_names,
            strict,
        )
        .unwrap_or_default()
    }
    /// Pure cache admission probe; execution still runs Core's planner below.
    pub fn hydrate(&mut self, name: &str, input: &serde_json::Value) -> Result<Option<String>> {
        let activation = self
            .cache
            .activate(&self.policy.catalog, &[name.to_owned()]);
        tool_catalog::remove_evicted_cache_activations(
            &self.policy.catalog,
            &mut self.policy.active_names,
            activation.evicted,
        );
        self.policy
            .active_names
            .extend(activation.admitted.iter().cloned());
        anyhow::ensure!(
            activation.admitted.iter().any(|admitted| admitted == name),
            "tool was not admitted by Core's bounded activation cache"
        );
        let definition = self
            .policy
            .catalog
            .iter()
            .find(|tool| tool.name == name)
            .ok_or_else(|| anyhow!("tool left the Core catalog"))?;
        Ok(
            (!tool_catalog::deferred_first_call_matches_schema(definition, input)).then(|| {
                tool_catalog::deferred_tool_schema_hydration_result(definition, input).content
            }),
        )
    }
}
#[cfg(any(test, feature = "test-support"))]
pub struct ChildProbeCall {
    pub id: String,
    pub execution_id: String,
    pub name: String,
    pub input: serde_json::Value,
}

#[cfg(any(test, feature = "test-support"))]
impl Engine {
    /// Direct tests use the real admitted Core planner/executor and approval
    /// inbox. The loop below only observes/relays those Core events.
    pub async fn probe_child_call(
        authority: Arc<ChildAuthority>,
        registry: crate::tools::ToolRegistry,
        surface: &mut ChildSurfaceProbe,
        call: ChildProbeCall,
    ) -> Result<crate::tools::spec::RichToolResult> {
        let runtime = authority.runtime.clone();
        let owner = authority.owner_agent_id.clone();
        let api = runtime
            .api_config
            .as_deref()
            .ok_or_else(|| anyhow!("fixture needs its explicit captured Config"))?;
        let (mut engine, handle) = Self::new_child_admitted(
            EngineConfig {
                workspace: runtime.context.workspace.clone(),
                model: runtime.model.clone(),
                max_steps: 1,
                auto_review_policy: runtime.auto_review_policy.as_ref().clone(),
                ..Default::default()
            },
            api,
            authority,
            SystemPrompt::Text("Core child batch probe".into()),
            None,
        )?;
        surface.policy.registry = registry;
        let mut events = handle.rx_event.write().await;
        let mut approvals = futures_util::stream::FuturesUnordered::new();
        let mut withdrawn_approvals = std::collections::HashSet::new();
        let mut approval_deliveries = futures_util::stream::FuturesUnordered::<
            std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>>,
        >::new();
        use futures_util::StreamExt;
        let answer = {
            let execute = engine.probe_child_tool_batch(surface, call);
            tokio::pin!(execute);
            loop {
                tokio::select! {
                    biased;
                    result = &mut execute => break result,
                    () = runtime.cancel_token.cancelled(), if !handle.is_cancelled() => handle.cancel(),
                    Some((id, decision)) = approvals.next(), if !approvals.is_empty() => {
                        if crate::tools::subagent::engine::settled_by_withdrawal(&mut withdrawn_approvals, &id, &decision) {
                            continue;
                        }
                        if runtime.cancel_token.is_cancelled() || handle.is_cancelled() {
                            handle.cancel();
                        } else {
                            let handle = handle.clone();
                            approval_deliveries.push(Box::pin(async move {
                                match decision {
                                    Ok(reply) => handle.accept_child_approval(id, reply).await,
                                    Err(error) => {
                                        tracing::warn!(
                                            %error,
                                            %id,
                                            "child approval decision failed; denying as unavailable"
                                        );
                                        handle.deny_tool_call_unavailable(id).await
                                    }
                                }
                            }));
                        }
                    }
                    Some(delivered) = approval_deliveries.next(), if !approval_deliveries.is_empty() => {
                        if let Err(error) = delivered {
                            tracing::warn!(%error, "child approval did not match a durable Core decision");
                        }
                    },
                    event = events.recv() => {
                        let Some(event) = event else { break Err(anyhow!("Core probe event stream closed")) };
                        match &event {
                            Event::ApprovalRequired { id, tool_name, description, publication, .. } => {
                                let (_, receiver) = runtime.manager.write().await.register_child_approval(&owner, id, tool_name, description, publication.clone())?;
                                let key = id.clone(); approvals.push(async move { (key, receiver.await) });
                                if let Some(tx) = runtime.event_tx.as_ref().filter(|_| runtime.parent_can_prompt) {
                                    let sent = tokio::select! {
                                        biased;
                                        () = runtime.cancel_token.cancelled() => false,
                                        result = tx.send(event.clone()) => result.is_ok(),
                                    };
                                    if !sent {
                                        runtime.manager.write().await.cancel_child_approval(id);
                                        {
                                            let handle = handle.clone();
                                            let id = id.clone();
                                            approval_deliveries.push(Box::pin(async move { handle.deny_tool_call_unavailable(id).await }));
                                        }
                                    }
                                } else {
                                    runtime.manager.write().await.cancel_child_approval(id);
                                    {
                                            let handle = handle.clone();
                                            let id = id.clone();
                                            approval_deliveries.push(Box::pin(async move { handle.deny_tool_call_unavailable(id).await }));
                                        }
                                }
                            }
                            Event::ApprovalWithdrawn { id } => {
                                withdrawn_approvals.insert(id.clone());
                                runtime.manager.write().await.cancel_child_approval(id);
                                if let Some(tx) = &runtime.event_tx {
                                    tokio::select! {
                                        biased;
                                        () = runtime.cancel_token.cancelled() => { let _ = tx.try_send(event.clone()); },
                                        _ = tx.send(event.clone()) => {},
                                    }
                                }
                            }
                            Event::ToolGateDecision { .. } => {
                                crate::tools::subagent::engine::forward_child_gate_observation(
                                    &runtime,
                                    &owner,
                                    event,
                                    &handle.captured_turn_cancel(),
                                    runtime.context.turn_deadline,
                                ).await;
                            }
                            _ => {}
                        }
                    }
                }
            }
        };
        while let Some(delivered) = approval_deliveries.next().await {
            if let Err(error) = delivered {
                tracing::warn!(%error, "child approval did not match a durable Core decision");
            }
        }
        // The canonical batch may settle immediately after enqueueing its
        // last receipt. Observe those exact queued decisions before handback.
        while let Ok(event) = events.try_recv() {
            if let Event::ApprovalWithdrawn { id } = &event {
                runtime.manager.write().await.cancel_child_approval(id);
                if let Some(tx) = &runtime.event_tx {
                    let _ = tx.try_send(event);
                }
            } else if matches!(event, Event::ToolGateDecision { .. }) {
                crate::tools::subagent::engine::forward_child_gate_observation(
                    &runtime,
                    &owner,
                    event,
                    &handle.captured_turn_cancel(),
                    runtime.context.turn_deadline,
                )
                .await;
            }
        }
        let pending = runtime
            .manager
            .read()
            .await
            .pending_requests_for_agent(&owner);
        for pending in pending {
            runtime
                .manager
                .write()
                .await
                .cancel_child_approval(&pending.approval_id);
            if let Some(tx) = &runtime.event_tx {
                let _ = tx.try_send(Event::ApprovalWithdrawn {
                    id: pending.approval_id,
                });
            }
        }
        answer
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Engine {
    pub fn probe_child_catalog(
        authority: &ChildAuthority,
        registry: &crate::tools::ToolRegistry,
    ) -> Vec<codewhale_models::Tool> {
        let mut always_load = HashSet::new();
        if let Some(scope) = authority.grant.scope.as_deref() {
            tool_catalog::extend_always_load_from_exact_rules(&mut always_load, scope);
        }
        let catalog = tool_catalog::build_model_tool_catalog(
            authority.tools_for_model(registry, &authority.agent_type),
            Vec::new(),
            AppMode::Agent,
            &always_load,
        );
        let mut copied = crate::tools::ToolRegistry::new(ToolContext::for_empty_registry());
        copied.register_all(registry.all());
        let mut policy = ToolSurfacePolicy::new(
            copied,
            Some(catalog),
            AppMode::Agent,
            &always_load,
            false,
            None,
            None,
            None,
            tool_catalog::ToolMode::CodeMode,
        );
        Self::narrow_child_surface(authority, &mut policy);
        policy.catalog
    }
}
impl Engine {
    pub(super) fn child_tool_scope_error(&self, surface: &ToolSurfacePolicy) -> Option<String> {
        let child = self.child_host.as_ref()?;
        let requested = self.config.allowed_tools.as_deref().or(child
            .authority
            .grant
            .scope
            .as_deref())?;
        if requested.is_empty()
            || tool_catalog::mode_visible_catalog(&surface.catalog, surface.mode)
                .iter()
                .any(|tool| tool_catalog::tool_allowed(Some(requested), &tool.name))
        {
            return None;
        }
        let names = requested
            .iter()
            .take(8)
            .map(|name| name.chars().take(96).collect::<String>())
            .collect::<Vec<_>>();
        Some(format!(
            "Sub-agent would start with no tools. None of the requested tools {names:?} are available for role {} in this session. Check tool names, role permissions and connected servers, or explicitly request an empty tool list for a tool-free task.",
            child.authority.agent_type.as_str(),
        ))
    }

    pub(super) fn narrow_child_surface(
        authority: &ChildAuthority,
        surface: &mut ToolSurfacePolicy,
    ) {
        let discoverable = match authority.grant.scope.as_deref() {
            None => true,
            Some(scope) => scope
                .iter()
                .any(|rule| tool_catalog::is_wildcard_tool_rule(rule)),
        };
        let code_mode = authority
            .validate(
                &surface.registry,
                tool_catalog::EXECUTE_TOOLS_TOOL_NAME,
                &serde_json::json!({}),
            )
            .is_ok();
        let restore_tool_search =
            discoverable && surface.allows_tool(codewhale_tools::names::TOOL_SEARCH_NAME);
        let had_cache_control = surface
            .catalog
            .iter()
            .any(|tool| tool.cache_control.is_some());
        let admitted_mcp: HashSet<_> = authority
            .tools_for_model(&surface.registry, &authority.agent_type)
            .into_iter()
            .filter(|tool| crate::mcp::McpPool::is_mcp_tool(&tool.name))
            .map(|tool| tool.name)
            .collect();
        surface.catalog.retain(|tool| {
            (surface.registry.contains(&tool.name)
                && (!crate::mcp::McpPool::is_mcp_tool(&tool.name)
                    || admitted_mcp.contains(&tool.name)))
                || (discoverable && codewhale_tools::names::is_tool_search_tool(&tool.name))
                || (code_mode && tool.name == tool_catalog::EXECUTE_TOOLS_TOOL_NAME)
        });
        tool_catalog::settle_discovery_surface(
            &mut surface.catalog,
            restore_tool_search,
            had_cache_control,
        );
        surface
            .active_names
            .retain(|name| surface.catalog.iter().any(|tool| &tool.name == name));
        if surface
            .catalog
            .iter()
            .any(|tool| tool.name == codewhale_tools::names::TOOL_SEARCH_NAME)
        {
            surface
                .active_names
                .insert(codewhale_tools::names::TOOL_SEARCH_NAME.to_string());
        }
        surface.active = tool_catalog::active_tools_for_request(
            &surface.catalog,
            &surface.active_names,
            surface.strict_tool_mode,
        );
    }
}
impl Engine {
    pub(super) fn effective_approval_timeout(&self) -> Option<std::time::Duration> {
        let configured = self.api_config.approval_timeout();
        if self.child_host.is_none() {
            return configured;
        }
        let limit = crate::tools::subagent::engine::CHILD_APPROVAL_TIMEOUT;
        Some(configured.map_or(limit, |configured| configured.min(limit)))
    }
}
