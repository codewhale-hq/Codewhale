use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use codewhale_agent_contract::worker_profile::ToolScope;
use codewhale_protocol::fleet::{FleetHostSpec, FleetWorkerEventPayload};

use super::executor::{
    FleetExecutor, FleetExecutorAttempt, FleetPreparedTaskOutcome, FleetWorkerLaunchReceipt,
    FleetWorkerLaunchRequest, FleetWorkerLauncher, FleetWorkerReportedRoute,
    FleetWorkerTerminalEvent, exec_stream_final_answer_excerpt,
};
use super::host::{FleetHostError, FleetHostErrorKind, FleetHostResult};
use super::manager::FleetManager;
use super::task_spec::FleetWorkerFinalAnswer;
use crate::runtime_threads::manager::{
    CreateThreadRequest, SharedRuntimeThreadManager, StartTurnRequest,
};
use crate::runtime_threads::{RuntimeTurnStatus, TurnItemKind};
use crate::tools::spec::ToolShellAuthority;

struct NativeWorkerState {
    thread_id: String,
    turn_id: String,
    attempt: FleetExecutorAttempt,
    started_at: Instant,
    emitted_running: bool,
    terminal: bool,
    confirmed_stopped: bool,
    pending_terminal: Option<PendingNativeTerminal>,
}

enum PendingNativeTerminal {
    Observed(Box<FleetWorkerTerminalEvent>),
    Prepared(Box<FleetPreparedTaskOutcome>),
}

pub struct NativeFleetExecutor {
    workspace: PathBuf,
    runtime_threads: SharedRuntimeThreadManager,
    coordinator_thread_id: Option<String>,
    subprocess: FleetExecutor,
    workers: BTreeMap<String, NativeWorkerState>,
}

impl NativeFleetExecutor {
    pub fn new(
        workspace: impl AsRef<Path>,
        runtime_threads: SharedRuntimeThreadManager,
        coordinator_thread_id: Option<String>,
        subprocess: FleetExecutor,
    ) -> Self {
        Self {
            workspace: workspace.as_ref().to_path_buf(),
            runtime_threads,
            coordinator_thread_id,
            subprocess,
            workers: BTreeMap::new(),
        }
    }

    fn launch_native_worker(
        &mut self,
        request: FleetWorkerLaunchRequest<'_>,
    ) -> FleetHostResult<FleetWorkerLaunchReceipt> {
        let handle = tokio::runtime::Handle::try_current().map_err(|err| FleetHostError {
            kind: FleetHostErrorKind::Configuration,
            message: format!("native Fleet executor requires an active Tokio runtime: {err}"),
        })?;
        let thread_id = FleetManager::reserved_worker_thread_id(
            &self.workspace,
            &request.attempt.run_id,
            request.worker_id,
        );
        let runtime = request.runtime;
        let model = (!runtime.route.model.is_empty()
            && !runtime.route.model.eq_ignore_ascii_case("auto"))
        .then(|| runtime.route.model.clone());
        let allow_shell = runtime.authority.shell != ToolShellAuthority::None;
        let allowed_tools = match &runtime.launch_spec.runtime_profile.tools {
            ToolScope::Inherit => None,
            ToolScope::Explicit(tools) => Some(tools.clone()),
        };
        let disallowed_tools = runtime.launch_spec.runtime_profile.denied_tools.clone();
        let coordinator_thread_id = self.coordinator_thread_id.clone();
        let runtime_threads = self.runtime_threads.clone();
        let cwd = request.cwd.unwrap_or_else(|| runtime.cwd.clone());
        let task_id = runtime.task_id.clone();
        let run_id = request.attempt.run_id.0.clone();
        let provider = runtime.route.provider.clone();
        let reasoning_effort = runtime.route.reasoning_effort.clone();
        let objective = runtime.launch_spec.objective.clone();

        let turn = handle
            .block_on(async move {
                let existing = runtime_threads.load_thread_record(&thread_id).ok();
                let needs_create = match existing {
                    Some(thread) => thread.archived,
                    None => true,
                };
                if needs_create {
                    runtime_threads
                        .create_thread_with_reserved_id(
                            CreateThreadRequest {
                                operation_key: Some(format!("fleet-worker-{thread_id}")),
                                workspace: Some(cwd),
                                mode: Some("agent".to_string()),
                                allow_shell: Some(allow_shell),
                                auto_approve: Some(true),
                                parent_thread_id: coordinator_thread_id,
                                parent_edge_kind: Some(
                                    crate::runtime_threads::ThreadEdgeKind::Coordinates,
                                ),
                                run_id: Some(run_id),
                                origin: Some(crate::runtime_threads::ThreadOrigin::FleetWorker),
                                task_id: Some(task_id.clone()),
                                model: model.clone(),
                                model_provider: provider.clone(),
                                reasoning_effort: reasoning_effort.clone(),
                                allowed_tools: allowed_tools.clone(),
                                disallowed_tools,
                                ..Default::default()
                            },
                            None,
                            None,
                            Some(thread_id.clone()),
                        )
                        .await?;
                }
                runtime_threads
                    .start_turn(
                        &thread_id,
                        StartTurnRequest {
                            prompt: objective,
                            input_summary: Some(task_id),
                            model,
                            model_provider: provider,
                            reasoning_effort,
                            mode: Some("agent".to_string()),
                            allow_shell: Some(allow_shell),
                            auto_approve: Some(true),
                            allowed_tools,
                            ..Default::default()
                        },
                    )
                    .await
            })
            .map_err(|err| FleetHostError {
                kind: FleetHostErrorKind::Retryable,
                message: format!("native Fleet worker thread launch failed: {err:#}"),
            })?;

        let launched_thread_id = turn.thread_id.clone();
        self.workers.insert(
            request.worker_id.to_string(),
            NativeWorkerState {
                thread_id: launched_thread_id.clone(),
                turn_id: turn.id,
                attempt: request.attempt,
                started_at: Instant::now(),
                emitted_running: false,
                terminal: false,
                confirmed_stopped: false,
                pending_terminal: None,
            },
        );
        Ok(FleetWorkerLaunchReceipt {
            log_path: None,
            transport_receipt: None,
            thread_id: Some(launched_thread_id),
        })
    }

    pub fn revive_worker_state(
        &mut self,
        worker_id: &str,
        thread_id: String,
        turn_id: String,
        attempt: FleetExecutorAttempt,
    ) {
        self.workers.insert(
            worker_id.to_string(),
            NativeWorkerState {
                thread_id,
                turn_id,
                attempt,
                started_at: Instant::now(),
                emitted_running: false,
                terminal: false,
                confirmed_stopped: false,
                pending_terminal: None,
            },
        );
    }

    fn build_terminal_event(&self, state: &NativeWorkerState) -> Option<FleetWorkerTerminalEvent> {
        let turn = self.runtime_threads.load_turn_record(&state.turn_id).ok()?;
        if turn.status.is_active_work() {
            return None;
        }
        let thread = self
            .runtime_threads
            .load_thread_record(&state.thread_id)
            .ok();
        let answer_text = turn
            .item_ids
            .iter()
            .filter_map(|item_id| self.runtime_threads.load_item_record(item_id).ok())
            .filter(|item| item.kind == TurnItemKind::AgentMessage)
            .filter_map(|item| {
                let text = item.detail.unwrap_or(item.summary);
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let final_answer = (!answer_text.is_empty()).then(|| FleetWorkerFinalAnswer {
            excerpt: exec_stream_final_answer_excerpt(&answer_text),
            chars: answer_text.chars().count(),
        });
        let reported_route = turn
            .effective_model
            .clone()
            .map(|model| FleetWorkerReportedRoute {
                provider: turn
                    .effective_provider
                    .clone()
                    .or_else(|| thread.as_ref().and_then(|t| t.model_provider.clone()))
                    .unwrap_or_else(|| "native".to_string()),
                provider_exact_id: turn
                    .effective_provider_id
                    .clone()
                    .or_else(|| thread.as_ref().and_then(|t| t.model_provider_id.clone())),
                model,
            });
        let payload = match turn.status {
            RuntimeTurnStatus::Completed => FleetWorkerEventPayload::Completed {
                exit_code: Some(0),
                summary: final_answer.as_ref().map(|answer| answer.excerpt.clone()),
            },
            RuntimeTurnStatus::Interrupted | RuntimeTurnStatus::Canceled => {
                FleetWorkerEventPayload::Interrupted { signal: None }
            }
            RuntimeTurnStatus::Failed => FleetWorkerEventPayload::Failed {
                reason: turn
                    .error
                    .clone()
                    .unwrap_or_else(|| "native worker turn failed".to_string()),
                recoverable: false,
            },
            RuntimeTurnStatus::Queued | RuntimeTurnStatus::InProgress => return None,
        };
        Some(FleetWorkerTerminalEvent {
            payload,
            exit_code: Some(if matches!(turn.status, RuntimeTurnStatus::Completed) {
                0
            } else {
                1
            }),
            tail_payloads: Vec::new(),
            reported_route,
            final_answer,
            saved_session_id: thread.and_then(|t| t.session_id),
            requires_reported_route: false,
        })
    }
}

impl FleetWorkerLauncher for NativeFleetExecutor {
    fn is_tracking(&self, worker_id: &str) -> bool {
        self.workers.contains_key(worker_id) || self.subprocess.is_tracking(worker_id)
    }

    fn worker_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.workers.keys().cloned().collect();
        for id in self.subprocess.worker_ids() {
            if !self.workers.contains_key(&id) {
                ids.push(id);
            }
        }
        ids
    }

    fn tracked_attempt(&self, worker_id: &str) -> Option<FleetExecutorAttempt> {
        self.workers
            .get(worker_id)
            .map(|state| state.attempt.clone())
            .or_else(|| self.subprocess.tracked_attempt(worker_id))
    }

    fn confirmed_stopped_attempts(&self) -> BTreeMap<String, FleetExecutorAttempt> {
        let mut stopped = self.subprocess.confirmed_stopped_attempts();
        for (id, state) in &self.workers {
            if state.confirmed_stopped {
                stopped.insert(id.clone(), state.attempt.clone());
            }
        }
        stopped
    }

    fn is_confirmed_stopped(&self, worker_id: &str) -> bool {
        self.workers
            .get(worker_id)
            .is_some_and(|state| state.confirmed_stopped)
            || self.subprocess.is_confirmed_stopped(worker_id)
    }

    fn prepared_terminal_outcome(&self, worker_id: &str) -> Option<FleetPreparedTaskOutcome> {
        if let Some(state) = self.workers.get(worker_id) {
            return match state.pending_terminal.as_ref()? {
                PendingNativeTerminal::Prepared(outcome) => Some(outcome.as_ref().clone()),
                PendingNativeTerminal::Observed(_) => None,
            };
        }
        self.subprocess.prepared_terminal_outcome(worker_id)
    }

    fn retain_prepared_terminal_outcome(
        &mut self,
        worker_id: &str,
        outcome: FleetPreparedTaskOutcome,
    ) -> Result<()> {
        if let Some(state) = self.workers.get_mut(worker_id) {
            anyhow::ensure!(
                state.confirmed_stopped,
                "Fleet native worker is not confirmed stopped"
            );
            anyhow::ensure!(
                outcome.receipt.run_id == state.attempt.run_id
                    && outcome.receipt.task_id == state.attempt.task_id
                    && outcome.receipt.attempt == Some(state.attempt.attempt)
                    && outcome.receipt.worker_id == worker_id,
                "Fleet terminal candidate does not match its tracked attempt"
            );
            state.pending_terminal = Some(PendingNativeTerminal::Prepared(Box::new(outcome)));
            return Ok(());
        }
        self.subprocess
            .retain_prepared_terminal_outcome(worker_id, outcome)
    }

    fn poll_terminal_for_commit(&mut self, worker_id: &str) -> Option<FleetWorkerTerminalEvent> {
        if let Some(state) = self.workers.get(worker_id) {
            if let Some(pending) = state.pending_terminal.as_ref() {
                return match pending {
                    PendingNativeTerminal::Observed(event) => Some(event.as_ref().clone()),
                    PendingNativeTerminal::Prepared(_) => None,
                };
            }
            let event = self.build_terminal_event(state)?;
            if let Some(state) = self.workers.get_mut(worker_id) {
                state.terminal = true;
                state.confirmed_stopped = true;
                state.pending_terminal =
                    Some(PendingNativeTerminal::Observed(Box::new(event.clone())));
            }
            return Some(event);
        }
        self.subprocess.poll_terminal_for_commit(worker_id)
    }

    fn worker_running_for(&self, worker_id: &str) -> Option<Duration> {
        if let Some(state) = self.workers.get(worker_id) {
            return (!state.terminal).then(|| state.started_at.elapsed());
        }
        self.subprocess.worker_running_for(worker_id)
    }

    fn drain_events(&mut self, worker_id: &str) -> Vec<FleetWorkerEventPayload> {
        if let Some(state) = self.workers.get_mut(worker_id) {
            if !state.emitted_running {
                state.emitted_running = true;
                return vec![FleetWorkerEventPayload::Running];
            }
            return Vec::new();
        }
        self.subprocess.drain_events(worker_id)
    }

    fn stop_worker(&mut self, worker_id: &str) -> Result<()> {
        if let Some(state) = self.workers.get_mut(worker_id) {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let runtime_threads = self.runtime_threads.clone();
                let thread_id = state.thread_id.clone();
                let turn_id = state.turn_id.clone();
                let _ = handle.block_on(async move {
                    runtime_threads.interrupt_turn(&thread_id, &turn_id).await
                });
            }
            state.confirmed_stopped = true;
            return Ok(());
        }
        self.subprocess.stop_worker(worker_id)
    }

    fn forget_worker(&mut self, worker_id: &str) {
        if self.workers.remove(worker_id).is_some() {
            return;
        }
        self.subprocess.forget_worker(worker_id);
    }

    fn refresh_tailnet_inventory(&mut self) {
        self.subprocess.refresh_tailnet_inventory();
    }

    fn launch_worker(
        &mut self,
        request: FleetWorkerLaunchRequest<'_>,
    ) -> FleetHostResult<FleetWorkerLaunchReceipt> {
        if request.runtime.is_local_native() && matches!(request.host, FleetHostSpec::Local) {
            return self.launch_native_worker(request);
        }
        self.subprocess.launch_worker(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::worker_runtime::resolve_fleet_worker_runtime;
    use crate::llm_client::mock::{MockLlmClient, canned};
    use crate::runtime_threads::manager::{RuntimeThreadManager, RuntimeThreadManagerConfig};
    use codewhale_config::FleetExecConfig;
    use codewhale_protocol::fleet::{
        FleetHostSpec, FleetRunId, FleetTaskSpec, FleetTaskWorkerProfile, FleetWorkerSpec,
    };
    use codewhale_runtime::config::Config;
    use std::sync::Arc;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_executor_launches_local_worker_on_runtime_thread_with_parent() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let workspace = tmp.path().join("workspace");
        std::fs::create_dir_all(&workspace)?;
        let mut config = Config::default().with_legacy_root(
            Some("test-key".to_string()),
            Some("http://127.0.0.1:1/v1".to_string()),
        );
        config.set_feature("mcp", false)?;
        let plugins = Arc::new(codewhale_plugins::PluginRegistry::empty(&workspace));
        let runtime_threads = Arc::new(RuntimeThreadManager::open_owner_host(
            config,
            workspace.clone(),
            RuntimeThreadManagerConfig::from_task_data_dir(tmp.path().join("threads")),
            plugins,
            None,
            None,
        )?);
        let sub_agent_manager =
            crate::tools::subagent::new_exclusive_runtime_subagent_manager(workspace.clone(), 4)?;
        runtime_threads
            .attach_subagent_manager(sub_agent_manager)
            .await?;
        let mock = Arc::new(MockLlmClient::new(vec![canned::simple_text_turn(
            "native worker output",
        )]));
        runtime_threads.set_test_model_client(mock.clone());

        let coord = runtime_threads
            .create_thread(CreateThreadRequest {
                workspace: Some(workspace.clone()),
                mode: Some("agent".to_string()),
                ..Default::default()
            })
            .await?;

        let task_spec = FleetTaskSpec {
            id: "task-native".to_string(),
            name: "Native Task".to_string(),
            description: None,
            objective: Some("Inspect workspace".to_string()),
            instructions: "Inspect workspace".to_string(),
            worker: Some(FleetTaskWorkerProfile {
                role: Some("reviewer".to_string()),
                ..Default::default()
            }),
            workspace: None,
            input_files: Vec::new(),
            context: Vec::new(),
            budget: None,
            tags: Vec::new(),
            expected_artifacts: Vec::new(),
            scorer: None,
            retry_policy: None,
            alert_policy: None,
            timeout_seconds: None,
            metadata: BTreeMap::new(),
        };
        let worker_spec = FleetWorkerSpec {
            environment: None,
            id: "w-native".to_string(),
            name: "Native Worker".to_string(),
            host: FleetHostSpec::Local,
            trust_level: None,
            labels: BTreeMap::new(),
            capabilities: Vec::new(),
            max_concurrent_tasks: Some(1),
        };
        let launch_spec = crate::fleet::worker_runtime::fleet_task_to_worker_spec_with_profiles(
            "w-native",
            "run-native",
            &task_spec,
            &worker_spec,
            "auto",
            &workspace,
            &workspace,
            &[],
            None,
        )?;
        let runtime = resolve_fleet_worker_runtime(
            &task_spec,
            &worker_spec,
            launch_spec,
            workspace.clone(),
            None,
            None,
            &[],
            None,
            &Default::default(),
        )?;
        let command = crate::fleet::executor::build_worker_exec_command_for_runtime(
            "codewhale",
            &runtime,
            &FleetExecConfig::default(),
        );
        let subprocess = FleetExecutor::new(&workspace);
        let mut executor = NativeFleetExecutor::new(
            &workspace,
            runtime_threads.clone(),
            Some(coord.id.clone()),
            subprocess,
        );
        let (mut executor, receipt) = tokio::task::spawn_blocking(move || {
            let receipt = executor.launch_worker(FleetWorkerLaunchRequest {
                worker_id: "w-native",
                host: &FleetHostSpec::Local,
                runtime: &runtime,
                command,
                cwd: Some(workspace),
                attempt: FleetExecutorAttempt {
                    run_id: FleetRunId::from("run-native"),
                    task_id: "task-native".to_string(),
                    attempt: 1,
                },
            })?;
            Ok::<_, crate::fleet::host::FleetHostError>((executor, receipt))
        })
        .await?
        .map_err(|err| anyhow::anyhow!(err.message))?;
        let worker_thread_id = receipt.thread_id.expect("native worker thread_id");
        let worker_thread = runtime_threads.get_thread(&worker_thread_id).await?;
        assert_eq!(
            worker_thread.parent_thread_id.as_deref(),
            Some(coord.id.as_str())
        );
        assert_eq!(worker_thread.task_id.as_deref(), Some("task-native"));

        let events = executor.drain_events("w-native");
        assert!(matches!(
            events.as_slice(),
            [FleetWorkerEventPayload::Running]
        ));

        let mut terminal = None;
        for _ in 0..200 {
            if let Some(ev) = executor.poll_terminal_for_commit("w-native") {
                terminal = Some(ev);
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let terminal = terminal.unwrap_or_else(|| {
            let turn_id = executor
                .workers
                .get("w-native")
                .map(|w| w.turn_id.clone())
                .unwrap_or_default();
            let turn = runtime_threads.load_turn_record(&turn_id);
            let events = runtime_threads.events_since(&worker_thread_id, None);
            panic!(
                "native worker must reach terminal state (mock_calls={}, turn={turn:?}, events={events:?})",
                mock.call_count()
            );
        });
        assert!(matches!(
            terminal.payload,
            FleetWorkerEventPayload::Completed {
                exit_code: Some(0),
                ..
            }
        ));
        assert_eq!(
            terminal
                .final_answer
                .as_ref()
                .map(|answer| answer.excerpt.as_str()),
            Some("native worker output")
        );
        Ok(())
    }

    #[tokio::test]
    async fn revive_native_worker_restores_live_ledger_and_rejects_retired() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let workspace = tmp.path().join("workspace");
        std::fs::create_dir_all(&workspace)?;
        let config = Config::default().with_legacy_root(
            Some("test-key".to_string()),
            Some("http://127.0.0.1:1/v1".to_string()),
        );
        let manager = FleetManager::open(&workspace)?.with_route_config(config);
        let doc = crate::fleet::task_spec::FleetTaskSpecDocument {
            name: Some("Revive Unit".to_string()),
            labels: BTreeMap::new(),
            security_policy: None,
            workers: vec![FleetWorkerSpec {
                environment: None,
                id: "w-1".to_string(),
                name: "Worker 1".to_string(),
                host: FleetHostSpec::Local,
                trust_level: None,
                labels: BTreeMap::new(),
                capabilities: Vec::new(),
                max_concurrent_tasks: Some(1),
            }],
            tasks: vec![FleetTaskSpec {
                id: "task-1".to_string(),
                name: "Task 1".to_string(),
                description: None,
                objective: Some("Inspect".to_string()),
                instructions: "Inspect".to_string(),
                worker: None,
                workspace: None,
                input_files: Vec::new(),
                context: Vec::new(),
                budget: None,
                tags: Vec::new(),
                expected_artifacts: Vec::new(),
                scorer: None,
                retry_policy: None,
                alert_policy: None,
                timeout_seconds: None,
                metadata: BTreeMap::new(),
            }],
            usage_ceiling: None,
        };
        let created = manager.create_queued_run(doc, 1)?;
        let run_id = created.run_id.clone();
        let ledger = crate::fleet::ledger::FleetLedger::open(&workspace)?;
        ledger.lease_task(&run_id, "task-1", "w-1", "2026-12-04T00:00:01Z", None)?;
        manager.interrupt_worker("w-1")?;
        let cancelled_state = manager.rebuild_state()?;
        let key = format!("{}:task-1", run_id.0);
        assert_eq!(
            cancelled_state.tasks[&key].status,
            crate::fleet::ledger::FleetTaskLedgerStatus::Cancelled
        );

        let revived = manager.revive_native_worker("w-1")?;
        assert_eq!(revived.worker_id, "w-1");
        assert_eq!(
            revived.status,
            codewhale_protocol::fleet::FleetWorkerStatus::Busy
        );
        let restored_state = manager.rebuild_state()?;
        assert_eq!(
            restored_state.tasks[&key].status,
            crate::fleet::ledger::FleetTaskLedgerStatus::Leased
        );
        assert_eq!(restored_state.tasks[&key].leased_to.as_deref(), Some("w-1"));
        Ok(())
    }
}
