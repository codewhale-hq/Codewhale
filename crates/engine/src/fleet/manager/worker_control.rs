use super::*;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FleetWorkerExpectation {
    pub run_id: Option<String>,
    pub task_id: Option<String>,
    pub attempt: Option<u32>,
}

impl FleetWorkerExpectation {
    fn holds_for(&self, task: &FleetTaskState) -> bool {
        self.run_id
            .as_deref()
            .is_none_or(|run_id| run_id == task.entry.run_id.0)
            && self
                .task_id
                .as_deref()
                .is_none_or(|task_id| task_id == task.entry.task_id)
            && self
                .attempt
                .is_none_or(|attempt| attempt == task.entry.attempts)
    }

    fn check(&self, worker_id: &str, task: &FleetTaskState) -> Result<()> {
        if self.holds_for(task) {
            return Ok(());
        }
        Err(FleetControlError::AssignmentChanged {
            worker_id: worker_id.to_string(),
        }
        .into())
    }
}

impl FleetManager {
    pub(super) fn recheck_selected_route(&self, task: &FleetTaskSpec) -> Result<()> {
        if !task
            .worker
            .as_ref()
            .is_some_and(|w| w.route_version.is_some())
        {
            return Ok(());
        }
        let health = self.route_health.lock().clone();
        if let Some(route) = worker_runtime::selected_route::check(
            &self.workspace,
            task,
            self.agent_roster().members(),
            self.route_config.as_ref(),
            &health,
        )? && let Some(config) = self.route_config.as_ref()
        {
            worker_runtime::require_worker_pool_for_resolved(config, &route, &health)?;
        }
        Ok(())
    }

    pub fn interrupt_worker(&self, worker_id: &str) -> Result<FleetWorkerInspection> {
        self.interrupt_worker_expecting(worker_id, &FleetWorkerExpectation::default())
    }

    pub fn interrupt_worker_expecting(
        &self,
        worker_id: &str,
        expected: &FleetWorkerExpectation,
    ) -> Result<FleetWorkerInspection> {
        let state = self.ledger.rebuild_state()?;
        let Some(task) = active_task_for_worker(&state, worker_id) else {
            let known = state.workers.contains_key(worker_id);
            let worker_id = worker_id.to_string();
            let error = if known {
                FleetControlError::NoActiveTask { worker_id }
            } else {
                FleetControlError::UnknownWorker { worker_id }
            };
            return Err(error.into());
        };
        expected.check(worker_id, task)?;
        if !self.ledger.interrupt_lease(task, worker_id, &timestamp())? {
            return Err(FleetControlError::LeaseChanged {
                worker_id: worker_id.to_string(),
            }
            .into());
        }
        self.refresh_run_status(&task.entry.run_id)?;
        self.inspect_worker(worker_id)
    }

    pub fn restart_worker(&self, worker_id: &str) -> Result<FleetRestartReport> {
        self.restart_worker_expecting(worker_id, &FleetWorkerExpectation::default())
    }

    pub fn restart_worker_expecting(
        &self,
        worker_id: &str,
        expected: &FleetWorkerExpectation,
    ) -> Result<FleetRestartReport> {
        Self::require_workspace_trust(&self.workspace)?;
        self.ensure_external_worker_credentials()?;
        let state = self.ledger.rebuild_state()?;
        let Some(task) = active_task_for_worker(&state, worker_id)
            .or_else(|| latest_task_for_worker(&state, worker_id))
        else {
            bail!("worker {worker_id} has no Fleet task to restart");
        };
        expected.check(worker_id, task)?;
        if let Some(spec) = task_spec_for_state(&state, task) {
            self.recheck_selected_route(&spec)?;
        }
        let run = state
            .runs
            .get(&task.entry.run_id.0)
            .ok_or_else(|| anyhow!("Fleet run {} does not exist", task.entry.run_id.0))?;
        let max_workers = run
            .max_workers
            .unwrap_or_else(|| run.worker_specs.len().max(1))
            .clamp(1, 128);
        let mut coordination_guard = match &self.sub_agent_manager {
            Some(manager) => {
                let Ok(guard) = manager.try_write() else {
                    return Err(FleetRestartConflict::Busy {
                        worker_id: worker_id.to_string(),
                    }
                    .into());
                };
                Some(guard)
            }
            None => None,
        };
        let now = timestamp();
        let latest_seq = state
            .latest_seq
            .get(&event_key(
                worker_id,
                &task.entry.run_id.0,
                &task.entry.task_id,
            ))
            .copied()
            .unwrap_or(0);
        let heartbeat_at = state
            .heartbeats
            .get(worker_id)
            .map(|heartbeat| heartbeat.timestamp.as_str());
        let restarted = self.ledger.restart_task_if_unchanged_with_callback(
            &task.entry.run_id,
            &task.entry.task_id,
            worker_id,
            task.status,
            task.entry.attempts,
            latest_seq,
            heartbeat_at,
            &now,
            None,
            task.entry.attempts,
            || {
                if let Some(guard) = coordination_guard.as_mut() {
                    let task_spec = run
                        .task_specs
                        .iter()
                        .find(|spec| spec.id == task.entry.task_id)
                        .ok_or_else(|| {
                            anyhow!("Fleet task {} does not exist", task.entry.task_id)
                        })?;
                    guard.with_store_transaction(|held| {
                        self.prepare_registered_restart_generation(
                            held, &state, task, task_spec, worker_id,
                        )
                    })?;
                }
                Ok(())
            },
        )?;
        if !restarted {
            return Err(FleetRestartConflict::Changed {
                worker_id: worker_id.to_string(),
            }
            .into());
        }
        self.ledger
            .update_run_status(&task.entry.run_id, FleetRunStatus::Running, &timestamp())?;
        Ok(FleetRestartReport {
            run_id: task.entry.run_id.clone(),
            max_workers,
            inspection: self.inspect_worker(worker_id)?,
        })
    }
}
