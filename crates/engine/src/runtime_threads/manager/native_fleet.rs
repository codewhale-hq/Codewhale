use super::*;
use crate::fleet::executor::{FleetExecutorAttempt, authority_envelope_for_worker};
use crate::fleet::ledger::{FleetLedger, FleetTaskLedgerStatus};
use crate::fleet::manager::{
    FleetManager, bind_fleet_launch_attempt, default_local_worker, resolve_task_cwd,
};
use crate::fleet::worker_runtime::{
    ResolvedFleetWorkerRuntime, apply_exec_hardening, fleet_task_to_worker_spec_with_profiles,
    resolve_fleet_worker_runtime,
};
use crate::tools::spec::{FleetToolAuthority, ToolShellAuthority};
use codewhale_agent_contract::worker_profile::ToolScope;
use codewhale_protocol::fleet::FleetWorkerStatus;

pub(super) struct NativeRoutePin {
    model: String,
    binding: String,
}

impl NativeRoutePin {
    pub(super) fn check(
        &self,
        config: &Config,
        identity: &ProviderIdentity,
        model: &str,
    ) -> Result<()> {
        let current = crate::worker_model_pool::queued_connection(config, identity, false)?;
        anyhow::ensure!(
            self.model == model && self.binding == current,
            "Fleet worker provider binding or model changed. Refresh the inventory and queue a new task"
        );
        Ok(())
    }
}

pub(super) struct NativeAssignment {
    pub(super) runtime: ResolvedFleetWorkerRuntime,
    pub(super) authority: FleetToolAuthority,
    attempt: FleetExecutorAttempt,
}

impl NativeAssignment {
    pub(super) fn allowed_tools(&self) -> Option<Vec<String>> {
        match &self.runtime.launch_spec.runtime_profile.tools {
            ToolScope::Inherit => None,
            ToolScope::Explicit(tools) => Some(tools.clone()),
        }
    }

    pub(super) fn validate_with_mode(
        &self,
        workspace: &Path,
        thread: &ThreadRecord,
        allow_completed: bool,
    ) -> Result<(String, Option<NativeRoutePin>)> {
        FleetManager::require_workspace_trust(workspace)?;
        let runtime = &self.runtime;
        let attempt = &self.attempt;
        anyhow::ensure!(
            thread.origin == Some(ThreadOrigin::FleetWorker)
                && !thread.archived
                && thread.run_id.as_ref() == Some(&runtime.run_id)
                && thread.id
                    == FleetManager::reserved_worker_thread_id(
                        workspace,
                        &attempt.run_id,
                        &runtime.worker_id
                    )
                && runtime.run_id == attempt.run_id.0
                && runtime.task_id == attempt.task_id
                && runtime.worker_id == runtime.authority.owner
                && runtime.is_local_native(),
            "Fleet worker does not match its assigned mission"
        );
        let ledger = FleetLedger::inspect_existing_state(workspace)?;
        anyhow::ensure!(
            ledger.workers.get(&runtime.worker_id) != Some(&FleetWorkerStatus::Retired),
            "Fleet worker is retired"
        );
        let run = ledger
            .runs
            .get(&runtime.run_id)
            .context("Fleet mission unavailable")?;
        let task = run
            .task_specs
            .iter()
            .find(|task| task.id == runtime.task_id)
            .context("Fleet assignment unavailable")?;
        let lease = ledger
            .tasks
            .values()
            .find(|state| {
                state.entry.run_id == attempt.run_id && state.entry.task_id == attempt.task_id
            })
            .context("Fleet assignment has no lease")?;
        let lease_valid = lease.status == FleetTaskLedgerStatus::Leased
            || (allow_completed && lease.status == FleetTaskLedgerStatus::Completed);
        anyhow::ensure!(
            lease_valid
                && lease.leased_to.as_deref() == Some(&runtime.worker_id)
                && lease.entry.attempts == attempt.attempt
                && run
                    .worker_specs
                    .iter()
                    .any(|worker| worker.id == runtime.worker_id && worker.host == runtime.host)
                && run
                    .coordinator_thread_id
                    .as_ref()
                    .is_none_or(|id| thread.parent_thread_id.as_ref() == Some(id)),
            "Fleet worker no longer holds this attempt"
        );
        let cwd = runtime.cwd.canonicalize()?;
        anyhow::ensure!(
            cwd.starts_with(workspace.canonicalize()?)
                && resolve_task_cwd(workspace, task)?.canonicalize()? == cwd
                && authority_envelope_for_worker(&runtime.launch_spec, task)? == runtime.authority
                && task
                    .budget
                    .as_ref()
                    .and_then(|b| b.max_tool_calls)
                    .filter(|limit| *limit > 0)
                    == runtime.max_tool_calls
                && task
                    .budget
                    .as_ref()
                    .and_then(|b| b.max_steps)
                    .filter(|limit| *limit > 0)
                    .is_none_or(|limit| runtime.max_turns.is_some_and(|max| max <= limit)),
            "Fleet worker scope or limits changed. Restart this assignment"
        );
        let pin = if let Some(worker) = task
            .worker
            .as_ref()
            .filter(|worker| worker.route_version.is_some())
        {
            anyhow::ensure!(
                worker.route_version == Some(1),
                "Unsupported Fleet worker route version"
            );
            Some(NativeRoutePin {
                model: worker.model.clone().context("Missing Fleet worker model")?,
                binding: task
                    .metadata
                    .get(crate::fleet::worker_runtime::selected_route::BINDING_KEY)
                    .and_then(serde_json::Value::as_str)
                    .context("Missing Fleet worker provider binding. Queue a new task")?
                    .to_string(),
            })
        } else {
            None
        };
        let name = task.name.trim();
        let title = if name.is_empty() {
            task.id.clone()
        } else {
            name.chars().take(120).collect()
        };
        Ok((title, pin))
    }

    pub(super) fn derive_from_ledger(
        workspace: &Path,
        thread: &ThreadRecord,
        cfg: &Config,
        health: &crate::provider_readiness::ProviderReadinessSnapshot,
        allow_completed: bool,
    ) -> Result<Arc<Self>> {
        FleetManager::require_workspace_trust(workspace)?;
        anyhow::ensure!(
            thread.origin == Some(ThreadOrigin::FleetWorker) && !thread.archived,
            "Fleet worker is retired or unavailable"
        );
        let run_id = thread
            .run_id
            .as_deref()
            .context("Fleet worker has no assigned mission")?;
        let ledger = FleetLedger::inspect_existing_state(workspace)?;
        let run = ledger
            .runs
            .get(run_id)
            .context("Fleet mission unavailable")?;
        let worker_spec = run
            .worker_specs
            .iter()
            .find(|worker| {
                FleetManager::reserved_worker_thread_id(workspace, &run.id, &worker.id) == thread.id
            })
            .cloned()
            .or_else(|| {
                ledger
                    .tasks
                    .values()
                    .filter(|state| state.entry.run_id == run.id)
                    .filter_map(|state| state.leased_to.as_deref())
                    .find(|worker_id| {
                        FleetManager::reserved_worker_thread_id(workspace, &run.id, worker_id)
                            == thread.id
                    })
                    .map(default_local_worker)
            })
            .context("Fleet worker does not match its assigned mission")?;
        anyhow::ensure!(
            ledger.workers.get(&worker_spec.id) != Some(&FleetWorkerStatus::Retired),
            "Fleet worker is retired"
        );
        let lease = thread
            .task_id
            .as_deref()
            .and_then(|task_id| {
                ledger.tasks.values().find(|state| {
                    state.entry.run_id == run.id
                        && state.entry.task_id == task_id
                        && state.leased_to.as_deref() == Some(worker_spec.id.as_str())
                })
            })
            .or_else(|| {
                ledger
                    .tasks
                    .values()
                    .filter(|state| {
                        state.entry.run_id == run.id
                            && state.leased_to.as_deref() == Some(worker_spec.id.as_str())
                    })
                    .max_by_key(|state| {
                        (
                            state.status == FleetTaskLedgerStatus::Leased,
                            state.lifecycle_seq,
                        )
                    })
            })
            .context("Fleet assignment has no lease")?;
        let task_spec = run
            .task_specs
            .iter()
            .find(|task| task.id == lease.entry.task_id)
            .context("Fleet assignment unavailable")?;
        let cwd = resolve_task_cwd(workspace, task_spec)?;
        let exec_config = cfg
            .fleet
            .as_ref()
            .map(|fleet| fleet.exec.clone())
            .unwrap_or_default();
        let fleet_config = cfg.fleet_config();
        let roster = crate::fleet::identity::load_effective_roster(&fleet_config, workspace, None);
        let run_model = if thread.model.trim().is_empty() {
            cfg.default_model()
        } else {
            thread.model.clone()
        };
        let launch_spec = bind_fleet_launch_attempt(
            apply_exec_hardening(
                fleet_task_to_worker_spec_with_profiles(
                    &worker_spec.id,
                    &run.id.0,
                    task_spec,
                    &worker_spec,
                    &run_model,
                    &cwd,
                    workspace,
                    roster.members(),
                    None,
                )?,
                &exec_config,
            ),
            lease.entry.attempts.max(1),
        );
        let runtime = resolve_fleet_worker_runtime(
            workspace,
            task_spec,
            &worker_spec,
            launch_spec,
            cwd,
            None,
            Some(run_model.as_str()),
            roster.members(),
            Some(cfg),
            health,
        )?;
        let assignment = Arc::new(Self {
            authority: FleetToolAuthority::new(runtime.authority.clone())
                .map_err(anyhow::Error::msg)?,
            runtime,
            attempt: FleetExecutorAttempt {
                run_id: run.id.clone(),
                task_id: task_spec.id.clone(),
                attempt: lease.entry.attempts,
            },
        });
        assignment.validate_with_mode(workspace, thread, allow_completed)?;
        Ok(assignment)
    }
}

impl RuntimeThreadManager {
    pub(crate) async fn start_native_worker_turn(
        &self,
        thread_id: &str,
        request: StartTurnRequest,
        runtime: &ResolvedFleetWorkerRuntime,
        attempt: FleetExecutorAttempt,
    ) -> Result<TurnRecord> {
        if let Some(turn_id) = self.active_turn_id(thread_id).await {
            let bound = self
                .active
                .lock()
                .await
                .fleet_assignments
                .get(thread_id)
                .is_some_and(|current| current.attempt == attempt);
            let turn = self.load_turn_record(&turn_id)?;
            if bound && turn.thread_id == thread_id && turn.status.is_active_work() {
                return Ok(turn);
            }
        }
        let assignment = Arc::new(NativeAssignment {
            authority: FleetToolAuthority::new(runtime.authority.clone())
                .map_err(anyhow::Error::msg)?,
            runtime: runtime.clone(),
            attempt,
        });
        self.start_turn_with_narrowing_for_caller(
            thread_id,
            request,
            RuntimeTurnInputSource::ExternalUser,
            None,
            false,
            crate::core::engine::TurnNarrowing::Inherit,
            false,
            Some(assignment),
        )
        .await
        .map(|(turn, _)| turn)
    }

    pub async fn fleet_attempt_has_active_turn(
        &self,
        thread_id: &str,
        task_id: &str,
        attempt: u32,
    ) -> bool {
        let active = self.active.lock().await;
        active
            .engines
            .get(thread_id)
            .is_some_and(|state| state.active_turn.is_some())
            && active
                .fleet_assignments
                .get(thread_id)
                .is_some_and(|assignment| {
                    assignment.attempt.task_id == task_id && assignment.attempt.attempt == attempt
                })
    }

    pub(super) async fn derive_native_worker_for_source(
        &self,
        thread_id: &str,
        input_source: &RuntimeTurnInputSource,
    ) -> Result<Option<(Arc<NativeAssignment>, bool)>> {
        let allow_completed = match input_source {
            RuntimeTurnInputSource::ContinuedFromCheckpoint => false,
            RuntimeTurnInputSource::AgentMail { .. } => true,
            _ => return Ok(None),
        };
        let thread = self.get_thread(thread_id).await?;
        if thread.origin != Some(ThreadOrigin::FleetWorker) {
            return Ok(None);
        }
        let workspace = self.workspace.clone();
        let cfg = self.config.read().clone();
        let health = self.provider_health.lock().clone();
        let assignment = codewhale_runtime::runtime_control::owner_work(move || {
            NativeAssignment::derive_from_ledger(
                &workspace,
                &thread,
                &cfg,
                &health,
                allow_completed,
            )
        })
        .await?;
        Ok(Some((assignment, allow_completed)))
    }

    pub(super) async fn bind_native_worker(
        &self,
        thread_id: &str,
        assignment: Arc<NativeAssignment>,
        allow_completed: bool,
    ) -> Result<()> {
        let workspace = self.workspace.clone();
        let thread = self.get_thread(thread_id).await?;
        let checked = assignment.clone();
        let (title, _) = codewhale_runtime::runtime_control::owner_work(move || {
            checked.validate_with_mode(&workspace, &thread, allow_completed)
        })
        .await?;
        self.await_settled_turn_release(thread_id).await;
        let _load = self.engine_load.lock().await;
        let previous = {
            let mut active = self.active.lock().await;
            anyhow::ensure!(
                !active
                    .engines
                    .get(thread_id)
                    .is_some_and(|state| state.active_turn.is_some()),
                "Fleet worker is still busy"
            );
            let _mutation = self.store.thread_mutation.lock();
            let mut thread = self.store.load_thread(thread_id)?;
            let runtime = &assignment.runtime;
            anyhow::ensure!(
                thread.origin == Some(ThreadOrigin::FleetWorker)
                    && thread.run_id.as_ref() == Some(&runtime.run_id)
                    && !thread.archived,
                "Fleet worker changed during admission"
            );
            thread.task_id = Some(runtime.task_id.clone());
            thread.title = Some(title);
            thread.allowed_tools = assignment.allowed_tools();
            thread.disallowed_tools = runtime.launch_spec.runtime_profile.denied_tools.clone();
            thread.allow_shell = runtime.authority.shell != ToolShellAuthority::None;
            if thread.workspace != runtime.cwd {
                thread.workspace = runtime.cwd.clone();
                active.shell_managers.remove(thread_id);
            }
            self.store.save_thread(&thread)?;
            active
                .fleet_assignments
                .insert(thread_id.to_string(), assignment);
            active.lru.retain(|id| id != thread_id);
            active.engines.remove(thread_id).map(|state| state.engine)
        };
        if let Some(previous) = previous {
            let _ = previous.send(Op::Shutdown).await;
        }
        Ok(())
    }

    pub(super) async fn native_assignment(
        &self,
        thread: &ThreadRecord,
    ) -> Result<Option<Arc<NativeAssignment>>> {
        if thread.origin != Some(ThreadOrigin::FleetWorker) {
            return Ok(None);
        }
        let assignment = self
            .active
            .lock()
            .await
            .fleet_assignments
            .get(&thread.id)
            .cloned()
            .context("Restart this Fleet assignment to confirm its current permissions")?;
        anyhow::ensure!(
            thread.task_id.as_ref() == Some(&assignment.runtime.task_id)
                && thread.workspace == assignment.runtime.cwd,
            "Fleet worker folder or assignment changed"
        );
        Ok(Some(assignment))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_dispatch_requires_the_queued_provider_binding_and_wire_model() {
        let _home = crate::test_support::SealedHome::new();
        let _catalog = crate::provider_lake::lock_live_snapshot();
        let mut config: Config = toml::from_str(
            r#"
            provider = "primary"
            [providers.primary]
            kind = "openai-compatible"
            base_url = "http://127.0.0.1:18111/v1"
            api_key = "fixture-key"
            [providers.secondary]
            kind = "openai-compatible"
            base_url = "http://127.0.0.1:18111/v1"
            api_key = "fixture-key"
        "#,
        )
        .unwrap();
        let primary = config.resolve_provider_pin_identity("primary").unwrap();
        let secondary = config.resolve_provider_pin_identity("secondary").unwrap();
        let binding =
            crate::worker_model_pool::queued_connection(&config, &secondary, true).unwrap();
        let pin = NativeRoutePin {
            model: "same-model".into(),
            binding,
        };
        pin.check(&config, &secondary, "same-model").unwrap();
        assert!(pin.check(&config, &primary, "same-model").is_err());
        assert!(pin.check(&config, &secondary, "other-model").is_err());
        config.provider_config_for_mut(&secondary).unwrap().base_url =
            Some("http://127.0.0.1:18112/v1".into());
        assert!(pin.check(&config, &secondary, "same-model").is_err());
    }
}
