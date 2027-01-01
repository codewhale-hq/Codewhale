use super::*;

impl RuntimeThreadManager {
    // Unit fixtures without a runtime source use the ordinary default source.
    // Production callers must pass the source actually loaded by their host.
    #[cfg(test)]
    pub(in crate::runtime_threads) async fn update_thread(
        &self,
        id: &str,
        req: UpdateThreadRequest,
    ) -> Result<ThreadRecord> {
        self.update_thread_with_shell_policy(id, req, None, None)
            .await
    }

    pub async fn update_thread_with_shell_policy(
        &self,
        id: &str,
        req: UpdateThreadRequest,
        config_path: Option<&Path>,
        config_profile: Option<&str>,
    ) -> Result<ThreadRecord> {
        // Keep policy publication ordered with this authorization decision.
        let _config_admission = self.config_admission.read().await;
        self.update_thread_under_history_guard(id, req, config_path, config_profile)
            .await
    }

    pub async fn update_fleet_worker_thread_model(
        &self,
        id: &str,
        req: UpdateThreadRequest,
    ) -> Result<ThreadRecord> {
        let _config_admission = self.config_admission.read().await;
        self.update_thread_under_history_guard_inner(id, req, None, None, true)
            .await
    }

    pub async fn update_thread_under_history_guard(
        &self,
        id: &str,
        req: UpdateThreadRequest,
        config_path: Option<&Path>,
        config_profile: Option<&str>,
    ) -> Result<ThreadRecord> {
        self.update_thread_under_history_guard_inner(id, req, config_path, config_profile, false)
            .await
    }

    async fn update_thread_under_history_guard_inner(
        &self,
        id: &str,
        mut req: UpdateThreadRequest,
        config_path: Option<&Path>,
        config_profile: Option<&str>,
        enforce_worker_model_pool: bool,
    ) -> Result<ThreadRecord> {
        if req.archived.is_none()
            && req.allow_shell.is_none()
            && req.trust_mode.is_none()
            && req.auto_approve.is_none()
            && req.model.is_none()
            && req.thought_level.is_none()
            && req.mode.is_none()
            && req.permission_posture.is_none()
            && req.title.is_none()
            && req.system_prompt.is_none()
            && req.workspace.is_none()
            && req.model_provider.is_none()
            && req.model_provider_id.is_none()
            && req.route_selection.is_none()
            && req.agent_preset.is_none()
            && req.whale_id.is_none()
            && req.role.is_none()
            && req.role_text.is_none()
        {
            bail!("At least one thread field is required");
        }
        if let Some(id) = req.whale_id.as_deref() {
            anyhow::ensure!(
                crate::saved_whales::valid_id(id) || id == "default",
                "Invalid whale ID"
            );
        }
        let preset_selection = match req.agent_preset.as_deref() {
            Some(preset_id) => {
                if self
                    .store
                    .load_thread(id)
                    .is_ok_and(|thread| thread.executor.is_some())
                {
                    return Err(crate::conversation_modes::ModeRefusal::with_executor().into());
                }
                let plugin_creator_enabled = self
                    .read_config()
                    .features()
                    .enabled(codewhale_runtime::features::Feature::PluginCreator);
                Some(
                    crate::conversation_modes::select(
                        preset_id,
                        self.extension_host_options(),
                        plugin_creator_enabled,
                    )
                    .await?,
                )
            }
            None => None,
        };
        let initial_thread = if req.whale_id.is_some() {
            Some(self.store.load_thread(id)?)
        } else {
            self.store.load_thread(id).ok()
        };
        let whale_child_posture = match req.whale_id.clone().filter(|whale_id| {
            whale_id != "default"
                && initial_thread.as_ref().is_some_and(|thread| {
                    thread.whale_id.is_none()
                        && thread.executor.is_none()
                        && thread.parent_thread_id.is_none()
                })
        }) {
            Some(whale_id) => {
                let whale = codewhale_runtime::runtime_control::owner_work(move || {
                    crate::saved_whales::get(&whale_id)
                })
                .await
                .map_err(|error| {
                    if error.is::<crate::saved_whales::Missing>() {
                        anyhow!("Save the whale before choosing this conversation as its home")
                    } else {
                        error
                    }
                })?;
                anyhow::ensure!(
                    whale.settings.external_agent_transport.is_none(),
                    "This whale runs an ACP agent. Start its home from the whale instead of choosing an existing conversation."
                );
                if req.permission_posture.is_none() {
                    req.permission_posture = whale.settings.permission_posture.clone();
                }
                whale.settings.child_posture
            }
            None => None,
        };
        let has_executor = initial_thread
            .as_ref()
            .is_some_and(|thread| thread.executor.is_some());
        if (req.model_provider.is_some()
            || req.model_provider_id.is_some()
            || req.route_selection.is_some()
            || req.system_prompt.is_some()
            || req.role.is_some()
            || req.role_text.is_some()
            || req.workspace.is_some())
            && has_executor
        {
            return Err(external_agent::refuse(
                crate::external_agents::acp::refusal::UNSUPPORTED_CONTROL,
                "A session with another agent keeps its agent, provider and folder for its whole life; start a new session instead.",
            ));
        }
        let requested_role = session_role::for_update(id, &req, initial_thread.as_ref()).await?;
        if req.thought_level.is_some()
            && let Some(ref thread) = initial_thread
            && thread.executor.is_none()
        {
            require_thread_workspace(thread, req.expected_workspace.as_deref())?;
            return Err(external_agent::refuse(
                crate::external_agents::acp::refusal::UNSUPPORTED_CONTROL,
                "thought_level applies only to sessions run by an external agent.",
            ));
        }

        if let Some(model) = req.model.as_ref()
            && model.trim().is_empty()
        {
            bail!("model must not be empty");
        }
        if let Some(thought_level) = req.thought_level.as_ref()
            && thought_level.trim().is_empty()
        {
            bail!("thought_level must not be empty");
        }
        if let Some(mode) = req.mode.as_ref()
            && mode.trim().is_empty()
        {
            bail!("mode must not be empty");
        }
        if let Some(permission_posture) = req.permission_posture.as_ref()
            && permission_posture.trim().is_empty()
        {
            bail!("permission_posture must not be empty");
        }
        if let Some(workspace) = req.workspace.as_ref()
            && workspace.as_os_str().is_empty()
        {
            bail!("workspace must not be empty");
        }
        let (executor_model, executor_thought_level) = if has_executor {
            let updating_executor_choices = req.model.is_some() || req.thought_level.is_some();
            if let Some(ref thread) = initial_thread {
                if updating_executor_choices && let Some(ref environment) = thread.environment {
                    return Err(environment.refusal().into());
                }
                if updating_executor_choices && let Some(ref record) = thread.executor {
                    record.validate()?;
                }
                require_thread_workspace(thread, req.expected_workspace.as_deref())?;
                if req.mode.is_some()
                    || req.permission_posture.is_some()
                    || req.auto_approve.is_some()
                {
                    runtime_policy_with_overrides(
                        thread,
                        req.mode.as_deref(),
                        req.permission_posture.as_deref(),
                        req.auto_approve,
                    )?;
                }
            }
            let model = match req.model.as_deref().map(str::trim) {
                Some(value) => {
                    anyhow::ensure!(
                        value.len() <= 128 && !value.chars().any(char::is_control),
                        "executor config.model must be the agent's own option value"
                    );
                    Some(value.to_string())
                }
                None => None,
            };
            let thought_level = match req.thought_level.as_deref().map(str::trim) {
                Some(value) => {
                    anyhow::ensure!(
                        !value.is_empty()
                            && value.len() <= crate::external_agents::acp::MAX_VALUE_BYTES
                            && !value.chars().any(char::is_control),
                        "executor thought_level must be the agent's own option value"
                    );
                    Some(value.to_string())
                }
                None => None,
            };
            (model, thought_level)
        } else {
            (None, None)
        };

        // A provider switch resolves and preflights the target route before
        // anything is saved, exactly like the TUI's `/provider`: a provider
        // that cannot serve the next turn is refused, not recorded. History
        // stays with the thread; the next turn installs the new route.
        if req.route_selection.is_some() && req.model_provider.is_none() {
            bail!("route_selection requires model_provider and an exact model");
        }
        let (provider_switch, bare_model_validated) = {
            let config = self.read_config().clone();
            match requested_provider_identity(
                &config,
                req.model_provider.as_deref(),
                req.model_provider_id.as_deref(),
            )? {
                Some(identity) => {
                    if let Some(selection) = &req.route_selection {
                        let model = req
                            .model
                            .as_deref()
                            .ok_or_else(|| anyhow!("route_selection requires an exact model"))?;
                        crate::model_inventory::validate_inventory_selection(
                            &config, &identity, model, selection,
                        )
                        .await
                        .map_err(anyhow::Error::msg)?;
                    }
                    let current = self.get_thread(id).await?;
                    let requested_model = req.model.clone().or_else(|| {
                        (current.model.trim().eq_ignore_ascii_case("auto")
                            && !config.literal_auto_for(&identity)
                            && self
                                .provider_identity_for_thread(&config, &current)
                                .is_ok_and(|previous| !config.literal_auto_for(&previous)))
                        .then_some(current.model)
                    });
                    let route =
                        ready_provider_route(&config, &identity, requested_model.as_deref())
                            .await?;
                    if enforce_worker_model_pool {
                        let health = self.provider_readiness_handle().lock().clone();
                        crate::worker_model_pool::require_worker_with_health(
                            &config,
                            &identity,
                            &route.model,
                            &health,
                        )?;
                    }
                    let model = match requested_model {
                        Some(model) if model.trim().eq_ignore_ascii_case("auto") => model,
                        _ => route.model.clone(),
                    };
                    (
                        Some((
                            identity.persisted_kind().to_string(),
                            identity.persisted_id().map(str::to_string),
                            model,
                        )),
                        None,
                    )
                }
                None => {
                    if !has_executor && let Some(requested_model) = req.model.as_deref() {
                        let current_thread = self.get_thread(id).await?;
                        let identity =
                            self.provider_identity_for_thread(&config, &current_thread)?;
                        let route =
                            ready_provider_route(&config, &identity, Some(requested_model)).await?;
                        if enforce_worker_model_pool {
                            let health = self.provider_readiness_handle().lock().clone();
                            crate::worker_model_pool::require_worker_with_health(
                                &config,
                                &identity,
                                &route.model,
                                &health,
                            )?;
                        }
                        let model = if requested_model.trim().eq_ignore_ascii_case("auto") {
                            requested_model.to_string()
                        } else {
                            route.model.clone()
                        };
                        (None, Some(model))
                    } else {
                        (None, None)
                    }
                }
            }
        };

        // Source resolution reads config files. Do it off the Tokio worker,
        // then recheck the conversation identity before committing the grant.
        let shell_policy_workspace = if req.allow_shell == Some(true) || req.workspace.is_some() {
            let current = self.get_thread(id).await?;
            if req.allow_shell.unwrap_or(current.allow_shell) {
                let workspace = req.workspace.clone().unwrap_or(current.workspace);
                self.validate_shell_access_policy(&workspace, config_path, config_profile)
                    .await?;
                Some(workspace)
            } else {
                None
            }
        } else {
            None
        };
        #[cfg(any(test, feature = "test-support"))]
        if req.expected_workspace.is_some() {
            let hook = { self.update_admission_test_hook.lock().take() };
            if let Some(hook) = hook {
                let (resume, wait) = oneshot::channel();
                hook.send(resume)
                    .map_err(|_| anyhow!("update admission hook closed"))?;
                wait.await
                    .map_err(|_| anyhow!("update admission hook dropped resume"))?;
            }
        }
        if let Some(selection) = req.route_selection.clone() {
            let config = self.read_config().clone();
            let identity = requested_provider_identity(
                &config,
                req.model_provider.as_deref(),
                req.model_provider_id.as_deref(),
            )?
            .ok_or_else(|| anyhow!("route_selection requires an exact provider"))?;
            let model = req
                .model
                .clone()
                .ok_or_else(|| anyhow!("route_selection requires an exact model"))?;
            crate::model_inventory::validate_inventory_selection(
                &config, &identity, &model, &selection,
            )
            .await
            .map_err(anyhow::Error::msg)?;
        }
        if executor_model.is_some() || executor_thought_level.is_some() {
            let manager = self.clone();
            let thread_id = id.to_string();
            return tokio::spawn(async move {
                manager
                    .commit_thread_update(
                        &thread_id,
                        req,
                        preset_selection,
                        executor_model,
                        executor_thought_level,
                        provider_switch,
                        bare_model_validated,
                        shell_policy_workspace,
                        whale_child_posture,
                        requested_role,
                    )
                    .await
            })
            .await
            .context("external thread update task failed")?;
        }
        self.commit_thread_update(
            id,
            req,
            preset_selection,
            executor_model,
            executor_thought_level,
            provider_switch,
            bare_model_validated,
            shell_policy_workspace,
            whale_child_posture,
            requested_role,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn commit_thread_update(
        &self,
        id: &str,
        mut req: UpdateThreadRequest,
        preset_selection: Option<crate::conversation_modes::ModeSelection>,
        executor_model: Option<String>,
        executor_thought_level: Option<String>,
        provider_switch: Option<(String, Option<String>, String)>,
        bare_model_validated: Option<String>,
        shell_policy_workspace: Option<PathBuf>,
        whale_child_posture: Option<String>,
        requested_role: Option<Option<crate::session_roles::SessionRole>>,
    ) -> Result<ThreadRecord> {
        let configured_sandbox_mode = self.read_config().sandbox_mode.clone();
        let policy_limits = self.live_policy_limits().await;
        let chooses_access = req.permission_posture.is_some() || req.auto_approve.is_some();
        let mut executor_choices = Vec::new();
        if let Some(ref target_model) = executor_model {
            executor_choices.push(("model", target_model.clone()));
        }
        if let Some(ref target_thought) = executor_thought_level {
            executor_choices.push(("thought_level", target_thought.clone()));
        }
        let updating_executor = !executor_choices.is_empty();
        let executor_load_guard = if updating_executor {
            Some(self.engine_load.lock().await)
        } else {
            None
        };
        let (mut live_external, live_reconciled_thought) = if updating_executor {
            let guard = {
                let mut active = self.active.lock().await;
                if let Some(state) = active.external.get_mut(id) {
                    if state.active_turn.is_some() || state.updating_model {
                        bail!(
                            "thread '{id}' already has an active turn; finish it before changing models"
                        );
                    }
                    state.updating_model = true;
                    Some(ExternalModelUpdateGuard {
                        active: Arc::clone(&self.active),
                        thread_id: id.to_string(),
                        session: Arc::clone(&state.session),
                        armed: true,
                    })
                } else {
                    None
                }
            };
            if let Some(mut guard) = guard {
                let choices = executor_choices;
                let handle = Arc::clone(&guard.session);
                let applied =
                    tokio::task::spawn_blocking(move || handle.set_choices_blocking(choices))
                        .await
                        .context("external agent model update worker failed");
                match applied {
                    Ok(Ok(reconciled)) => (Some(guard), reconciled),
                    other => {
                        if let Some(state) = self.active.lock().await.external.get_mut(id)
                            && Arc::ptr_eq(&state.session, &guard.session)
                        {
                            state.updating_model = false;
                        }
                        guard.disarm();
                        other??;
                        unreachable!()
                    }
                }
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        let (
            thread,
            changes,
            evicted_engine,
            posture_engine,
            ended_grants,
            permission_receipt,
            model_receipt,
        ) = {
            // Take the active guard first so a workspace mutation can check
            // and evict the cached engine atomically with the durable update.
            // Using the same order as start/compact avoids lock inversion.
            let mut active = self.active.lock().await;
            let live_session = if let Some(ref mut guard) = live_external {
                if let Some(state) = active.external.get_mut(id)
                    && Arc::ptr_eq(&state.session, &guard.session)
                {
                    state.updating_model = false;
                }
                guard.disarm();
                Some(Arc::clone(&guard.session))
            } else {
                None
            };
            let _thread_mutation = self.store.thread_mutation.lock();
            let mut thread = self
                .store
                .load_thread(id)
                .with_context(|| format!("Thread not found: {id}"))?;
            require_thread_workspace(&thread, req.expected_workspace.as_deref())?;
            if req.expected_idle == Some(true)
                && (active
                    .engines
                    .get(id)
                    .and_then(|state| state.active_turn.as_ref())
                    .is_some()
                    || active
                        .external
                        .get(id)
                        .is_some_and(|state| state.active_turn.is_some() || state.updating_model))
            {
                bail!("thread '{id}' already has an active turn; finish it before this update");
            }
            if req.thought_level.is_some() && thread.executor.is_none() {
                return Err(external_agent::refuse(
                    crate::external_agents::acp::refusal::UNSUPPORTED_CONTROL,
                    "thought_level applies only to sessions run by an external agent.",
                ));
            }
            if updating_executor {
                if let Some(ref environment) = thread.environment {
                    return Err(environment.refusal().into());
                }
                thread
                    .executor
                    .as_ref()
                    .ok_or_else(|| anyhow!("thread '{id}' executor changed during update"))?
                    .validate()?;
                let session_matches = match live_session.as_ref() {
                    Some(live) => active.external.get(id).is_some_and(|state| {
                        state.active_turn.is_none()
                            && !state.updating_model
                            && Arc::ptr_eq(&state.session, live)
                    }),
                    None => !active.external.contains_key(id),
                };
                if !session_matches {
                    bail!(
                        "thread '{id}' already has an active turn; finish it before changing models"
                    );
                }
            }
            // Shell opt-in broadens only an idle conversation. Check while
            // holding the same active + record locks used by turn admission.
            if req.allow_shell == Some(true)
                && !thread.allow_shell
                && active
                    .engines
                    .get(id)
                    .and_then(|state| state.active_turn.as_ref())
                    .is_some()
            {
                bail!(
                    "thread '{id}' already has an active turn; finish it before enabling shell commands"
                );
            }
            if req.allow_shell.unwrap_or(thread.allow_shell)
                && (req.allow_shell.is_some() || req.workspace.is_some())
                && shell_policy_workspace.as_deref()
                    != Some(req.workspace.as_deref().unwrap_or(&thread.workspace))
            {
                bail!(
                    "thread permissions changed during update; refresh the conversation before trying again"
                );
            }
            let mut changes = serde_json::Map::new();
            if let Some(whale_id) = req.whale_id.as_deref()
                && thread.whale_id.as_deref() != Some(whale_id)
            {
                anyhow::ensure!(
                    thread.whale_id.is_none()
                        && thread.executor.is_none()
                        && thread.parent_thread_id.is_none(),
                    "whale_id can only be set once, on a root conversation"
                );
                thread.whale_id = Some(whale_id.to_string());
                thread.schema_version = thread
                    .schema_version
                    .max(super::required_thread_schema_version(&[], true));
                changes.insert("whale_id".to_string(), json!(whale_id));
            }
            let policy_patch = if req.mode.is_some()
                || req.permission_posture.is_some()
                || req.auto_approve.is_some()
            {
                Some(runtime_policy_with_overrides(
                    &thread,
                    req.mode.as_deref(),
                    req.permission_posture.as_deref(),
                    req.auto_approve,
                )?)
            } else {
                None
            };
            let previous_policy = saved_policy(&thread);
            let policy_patch = policy_patch.map(|policy| self.capped_turn(&thread, true, policy).0);
            if changes.contains_key("whale_id")
                && let Some(saved) = whale_child_posture.as_deref()
            {
                let parent = policy_patch
                    .as_ref()
                    .map_or(previous_policy.permission, |policy| policy.permission);
                let ceiling = RuntimePolicyProjection::from_request("agent", Some(saved), None)?;
                let child_posture = Some(
                    codewhale_runtime::runtime_policy::approval_wire(
                        ceiling.permission.capped_at(parent),
                    )
                    .to_string(),
                );
                if thread.child_posture != child_posture {
                    if active
                        .engines
                        .get(id)
                        .and_then(|state| state.active_turn.as_ref())
                        .is_some()
                    {
                        bail!(
                            "thread '{id}' already has an active turn; finish it before choosing it as a whale home"
                        );
                    }
                    thread.child_posture = child_posture.clone();
                    changes.insert("child_posture".to_string(), json!(child_posture));
                }
            }

            if let Some(archived) = req.archived
                && thread.archived != archived
            {
                thread.archived = archived;
                changes.insert("archived".to_string(), json!(archived));
            }
            if let Some(allow_shell) = req.allow_shell
                && thread.allow_shell != allow_shell
            {
                thread.allow_shell = allow_shell;
                changes.insert("allow_shell".to_string(), json!(allow_shell));
            }
            if chooses_access
                && policy_patch.is_some_and(|policy| policy.permission_wire() == "ask")
            {
                req.trust_mode = Some(false);
            }
            if let Some(trust_mode) = req.trust_mode
                && thread.trust_mode != trust_mode
            {
                thread.trust_mode = trust_mode;
                changes.insert("trust_mode".to_string(), json!(trust_mode));
            }
            if let Some(selection) = preset_selection.as_ref() {
                let current =
                    crate::conversation_modes::effective_id(thread.agent_preset.as_deref());
                if selection.id != current {
                    if thread.latest_turn_id.is_some()
                        || active
                            .engines
                            .get(id)
                            .and_then(|state| state.active_turn.as_ref())
                            .is_some()
                    {
                        return Err(crate::conversation_modes::ModeRefusal::locked().into());
                    }
                    selection.require_available()?;
                    thread.agent_preset = crate::conversation_modes::stored_form(&selection.id);
                    changes.insert("agent_preset".to_string(), json!(selection.id));
                }
            }
            let has_active_turn = active
                .engines
                .get(id)
                .and_then(|state| state.active_turn.as_ref())
                .is_some();
            let mut model_receipt: Option<(String, String)> = None;
            if updating_executor {
                let requested_model = match provider_switch {
                    Some((model_provider, model_provider_id, model)) => {
                        if thread.model_provider.as_deref() != Some(model_provider.as_str())
                            || thread.model_provider_id != model_provider_id
                        {
                            changes.insert("model_provider".to_string(), json!(model_provider));
                            changes
                                .insert("model_provider_id".to_string(), json!(model_provider_id));
                            thread.model_provider = Some(model_provider);
                            thread.model_provider_id = model_provider_id;
                        }
                        Some(model)
                    }
                    None => req.model,
                };
                if let Some(record) = thread.executor.as_mut() {
                    let mut record_changed = false;
                    let mut model_changed = false;
                    if let Some(target_model) = executor_model {
                        if record.model.as_deref() != Some(target_model.as_str()) {
                            record.model = Some(target_model.clone());
                            record_changed = true;
                            model_changed = true;
                        }
                        if thread.model != target_model {
                            let previous_model = thread.model.clone();
                            thread.model = target_model.clone();
                            changes.insert("model".to_string(), json!(target_model));
                            model_receipt = Some((previous_model, target_model));
                        }
                    }
                    if let Some(target_thought) = executor_thought_level {
                        if record.thought_level.as_deref() != Some(target_thought.as_str()) {
                            record.thought_level = Some(target_thought);
                            record_changed = true;
                        }
                    } else if let Some(reconciled) = live_reconciled_thought {
                        if record.thought_level != reconciled {
                            record.thought_level = reconciled;
                            record_changed = true;
                        }
                    } else if live_session.is_none()
                        && model_changed
                        && record.thought_level.is_some()
                    {
                        record.thought_level = None;
                        record_changed = true;
                    }
                    if record_changed {
                        changes.insert(
                            "executor".to_string(),
                            serde_json::to_value(&thread.executor)?,
                        );
                    }
                }
                let _ = requested_model;
            } else {
                let target_switch = match provider_switch {
                    Some((model_provider, model_provider_id, model)) => {
                        Some((Some(model_provider), model_provider_id, model))
                    }
                    None => bare_model_validated.map(|model| {
                        (
                            thread.model_provider.clone(),
                            thread.model_provider_id.clone(),
                            model,
                        )
                    }),
                };
                if let Some((target_provider, target_provider_id, target_model)) = target_switch {
                    let provider_differs = thread.model_provider != target_provider
                        || thread.model_provider_id != target_provider_id;
                    let model_differs = thread.model != target_model;
                    if has_active_turn {
                        if provider_differs || model_differs {
                            active.pending_model_switches.insert(
                                id.to_string(),
                                PendingModelSwitch {
                                    model_provider: target_provider,
                                    model_provider_id: target_provider_id,
                                    model: target_model,
                                    from_model: thread.model.clone(),
                                },
                            );
                        } else {
                            active.pending_model_switches.remove(id);
                        }
                    } else {
                        active.pending_model_switches.remove(id);
                        let previous_model = thread.model.clone();
                        if provider_differs {
                            if let Some(ref provider) = target_provider {
                                changes.insert("model_provider".to_string(), json!(provider));
                            }
                            changes
                                .insert("model_provider_id".to_string(), json!(target_provider_id));
                            thread.model_provider = target_provider;
                            thread.model_provider_id = target_provider_id;
                        }
                        if model_differs {
                            thread.model = target_model.clone();
                            changes.insert("model".to_string(), json!(target_model));
                        }
                        if provider_differs || model_differs {
                            model_receipt = Some((previous_model, thread.model.clone()));
                        }
                    }
                }
            }
            if thread.automatic_turns_ask && chooses_access {
                thread.automatic_turns_ask = false;
                changes.insert("automatic_turns_ask".to_string(), json!(false));
                active.remote_holds.remove(id);
            }
            if let Some(policy) = policy_patch {
                let mode = policy.mode_setting().to_string();
                let permission_posture = Some(policy.permission_wire().to_string());
                let auto_approve = policy.auto_approve();
                if thread.mode != mode {
                    thread.mode = mode.clone();
                    changes.insert("mode".to_string(), json!(mode));
                }
                if thread.permission_posture != permission_posture {
                    thread.permission_posture = permission_posture.clone();
                    changes.insert("permission_posture".to_string(), json!(permission_posture));
                }
                if thread.auto_approve != auto_approve {
                    thread.auto_approve = auto_approve;
                    changes.insert("auto_approve".to_string(), json!(auto_approve));
                }
            }
            if let Some(title) = req.title {
                // Empty string clears a previously-set title and reverts to derived.
                let new_title = if title.trim().is_empty() {
                    None
                } else {
                    Some(title)
                };
                if thread.title != new_title {
                    thread.title = new_title.clone();
                    changes.insert("title".to_string(), json!(new_title));
                }
            }
            if let Some(system_prompt) = req.system_prompt {
                let new_sys = if system_prompt.trim().is_empty() {
                    None
                } else {
                    Some(system_prompt)
                };
                if thread.system_prompt != new_sys {
                    thread.system_prompt = new_sys.clone();
                    changes.insert("system_prompt".to_string(), json!(new_sys));
                }
            }
            if let Some(requested) = requested_role {
                session_role::apply(&mut thread, requested, &mut changes)?;
            }
            if let Some(workspace) = req.workspace
                && thread.workspace != workspace
            {
                changes.insert("workspace".to_string(), json!(workspace));
                thread.workspace = workspace;
                if thread.trust_mode && req.trust_mode != Some(true) {
                    thread.trust_mode = false;
                    changes.insert("trust_mode".to_string(), json!(false));
                }
            }

            let rebuild_field = [
                "workspace",
                "system_prompt",
                "agent_preset",
                "child_posture",
                "session_role",
            ]
            .into_iter()
            .find(|field| changes.contains_key(*field));
            let rebuild_engine = rebuild_field.is_some();
            if let Some(field) = rebuild_field
                && active
                    .engines
                    .get(id)
                    .and_then(|state| state.active_turn.as_ref())
                    .is_some()
            {
                bail!("{field} cannot be changed while the thread has an active turn");
            }

            // A posture/mode edit must reach the live engine even while a
            // turn is running. EngineHandle publishes the authority snapshot
            // before queueing ChangeMode; the turn loop applies that pending
            // update before the next tool batch.
            let posture_changed = changes.contains_key("auto_approve")
                || changes.contains_key("permission_posture")
                || changes.contains_key("trust_mode")
                || changes.contains_key("allow_shell")
                || changes.contains_key("mode");

            self.cap_delegated_update(&mut thread, &mut changes);
            let evicted_engine = if changes.is_empty() {
                None
            } else {
                thread.updated_at = Utc::now();
                self.store.save_thread(&thread)?;
                if rebuild_engine {
                    active.lru.retain(|thread_id| thread_id != id);
                    active.engines.remove(id).map(|state| state.engine)
                } else {
                    None
                }
            };
            let posture_engine = if posture_changed && !rebuild_engine {
                active.engines.get(id).map(|state| state.engine.clone())
            } else {
                None
            };
            let permission_receipt = policy_patch.map(|policy| (previous_policy, policy));
            // Archiving ends the conversation's session grants: unarchiving
            // later starts from a clean slate and the next call prompts.
            let ended_grants = if changes.get("archived") == Some(&json!(true)) {
                self.take_approval_grants(id)
            } else {
                Vec::new()
            };
            (
                thread,
                changes,
                evicted_engine,
                posture_engine,
                ended_grants,
                permission_receipt,
                model_receipt,
            )
        };
        drop(executor_load_guard);

        for grant in ended_grants {
            self.emit_event(
                &thread.id,
                None,
                None,
                "approval.grant_revoked",
                json!({ "grant": grant }),
            )
            .await?;
        }

        if let Some(engine) = evicted_engine {
            self.auto_review_blocks.lock().remove(&thread.id);
            let _ = engine.send(Op::Shutdown).await;
        }

        // Keep the live engine session converged with the thread record.
        // Idle engines apply it immediately; a running turn applies it at
        // the next mid-turn drain (before the next tool batch).
        if let Some(engine) = posture_engine {
            let held = self.hold_live_policy(&thread, &policy_limits);
            let op = Op::ChangeMode {
                mode: held.policy.mode,
                allow_shell: held.allow_shell,
                trust_mode: held.trust_mode(
                    self.workspace_file_access(&thread, self.thread_trusts_workspace(&thread))
                        .await,
                ),
                auto_approve: held.policy.auto_approve(),
                approval_mode: held.policy.permission,
                configured_sandbox_mode: held.sandbox_mode(configured_sandbox_mode.clone()),
            };
            {
                let active = self.active.lock().await;
                let op = if !chooses_access && active.holds_to_ask(&thread.id) {
                    engine.publish_without_raising(op)
                } else {
                    op
                };
                let _ = engine.try_send(op);
            }
            self.auto_review_blocks
                .lock()
                .insert(thread.id.clone(), engine.list_auto_review_blocks());
        } else if changes.get("workspace").is_some() {
            self.auto_review_blocks.lock().remove(&thread.id);
        }

        let restored_home =
            thread.whale_id.is_some() && changes.get("archived") == Some(&json!(false));
        if !changes.is_empty() {
            self.emit_event(
                &thread.id,
                None,
                None,
                "thread.updated",
                json!({
                    "thread": thread.clone(),
                    "changes": Value::Object(changes),
                }),
            )
            .await?;
        }

        if let Some((from, to)) = permission_receipt {
            self.publish_permissions_changed(&thread, from, to).await?;
        }

        if let Some((from, to)) = model_receipt {
            self.publish_model_changed(&thread, &from, &to).await?;
        }

        if restored_home && let Err(error) = self.reconcile_restored_home(&thread).await {
            tracing::warn!(thread_id = %thread.id, "Restored home outcome reconciliation failed: {error:#}");
        }

        Ok(thread)
    }

    pub(super) async fn publish_model_changed(
        &self,
        thread: &ThreadRecord,
        from: &str,
        to: &str,
    ) -> Result<()> {
        let message = format!("Model changed: {from} -> {to}");
        if let Some(turn_id) = thread.latest_turn_id.as_deref() {
            let item = TurnItemRecord {
                schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
                id: runtime_record_id("item"),
                turn_id: turn_id.to_string(),
                kind: TurnItemKind::Status,
                status: TurnItemLifecycleStatus::Completed,
                summary: summarize_text(&message, SUMMARY_LIMIT),
                detail: Some(message),
                metadata: Some(json!({ "model_changed": { "from": from, "to": to } })),
                artifact_refs: Vec::new(),
                artifacts: Vec::new(),
                started_at: Some(Utc::now()),
                ended_at: Some(Utc::now()),
            };
            self.store.save_item(&item)?;
            self.attach_item_to_turn(turn_id, &item.id)?;
            self.emit_event(
                &thread.id,
                Some(turn_id),
                Some(&item.id),
                "item.completed",
                json!({ "item": item }),
            )
            .await?;
        }
        self.emit_event(
            &thread.id,
            None,
            None,
            "thread.model_changed",
            json!({ "from": from, "to": to, "source": "runtime_api" }),
        )
        .await?;
        Ok(())
    }

    async fn publish_permissions_changed(
        &self,
        thread: &ThreadRecord,
        from: RuntimePolicyProjection,
        to: RuntimePolicyProjection,
    ) -> Result<()> {
        let label = |locale, policy: RuntimePolicyProjection| {
            crate::core::authority::permission_label_for(locale, policy.mode, policy.permission)
                .into_owned()
        };
        let english_from = label(codewhale_localization::Locale::En, from);
        let english_to = label(codewhale_localization::Locale::En, to);
        if english_from == english_to {
            return Ok(());
        }
        let receipt_locale = runtime_receipt_locale().await;
        let localized_to = label(receipt_locale, to);
        let (from, to) = (english_from, english_to);
        let message = codewhale_localization::tr(
            receipt_locale,
            codewhale_localization::MessageId::PermissionsChangedReceipt,
        )
        .replace("{label}", &localized_to);
        if let Some(turn_id) = thread.latest_turn_id.as_deref() {
            let item = TurnItemRecord {
                schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
                id: runtime_record_id("item"),
                turn_id: turn_id.to_string(),
                kind: TurnItemKind::Status,
                status: TurnItemLifecycleStatus::Completed,
                summary: summarize_text(&message, SUMMARY_LIMIT),
                detail: Some(message),
                metadata: Some(json!({ "permissions_changed": { "from": from, "to": to } })),
                artifact_refs: Vec::new(),
                artifacts: Vec::new(),
                started_at: Some(Utc::now()),
                ended_at: Some(Utc::now()),
            };
            self.store.save_item(&item)?;
            self.attach_item_to_turn(turn_id, &item.id)?;
            self.emit_event(
                &thread.id,
                Some(turn_id),
                Some(&item.id),
                "item.completed",
                json!({ "item": item }),
            )
            .await?;
        }
        self.emit_event(
            &thread.id,
            None,
            None,
            "thread.permissions_changed",
            json!({ "from": from, "to": to, "source": "runtime_api" }),
        )
        .await?;
        Ok(())
    }
}
