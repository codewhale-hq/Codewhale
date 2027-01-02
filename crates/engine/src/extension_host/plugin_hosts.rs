use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures_util::StreamExt as _;

use super::tier::{HostCohort, HostTier};
use super::{
    Activation, DIRTY_RESTART_REASON, DesiredOwner, ExtensionHostManager, HostSlot, HostStatus,
    ManagerShared, NO_DESIRED_OWNERS_REASON, TierRuntime,
};

const MAX_CONCURRENT_STARTS: usize = 4;

impl ManagerShared {
    pub(super) fn cohort_runtime(&self, cohort: &HostCohort) -> Option<Arc<TierRuntime>> {
        if cohort.is_builtin() {
            return Some(Arc::clone(&self.builtin));
        }
        self.plugin_hosts
            .lock()
            .expect("plugin hosts lock")
            .get(cohort)
            .cloned()
    }

    pub(super) fn cohort_runtime_of(
        &self,
        cohort: Option<&HostCohort>,
    ) -> Option<Arc<TierRuntime>> {
        self.cohort_runtime(cohort?)
    }

    pub(super) fn get_or_create_cohort_runtime(&self, cohort: &HostCohort) -> Arc<TierRuntime> {
        if cohort.is_builtin() {
            return Arc::clone(&self.builtin);
        }
        Arc::clone(
            self.plugin_hosts
                .lock()
                .expect("plugin hosts lock")
                .entry(cohort.clone())
                .or_insert_with(|| Arc::new(TierRuntime::new())),
        )
    }

    pub(super) fn plugin_runtimes(&self) -> Vec<(HostCohort, Arc<TierRuntime>)> {
        self.plugin_hosts
            .lock()
            .expect("plugin hosts lock")
            .iter()
            .map(|(cohort, runtime)| (cohort.clone(), Arc::clone(runtime)))
            .collect()
    }

    pub(super) fn all_runtimes(&self) -> Vec<Arc<TierRuntime>> {
        std::iter::once(Arc::clone(&self.builtin))
            .chain(
                self.plugin_runtimes()
                    .into_iter()
                    .map(|(_, runtime)| runtime),
            )
            .collect()
    }

    pub(super) fn next_host_generation(&self, cohort: &HostCohort, runtime: &TierRuntime) -> u64 {
        let counter = if cohort.is_builtin() {
            &runtime.host_generation
        } else {
            &self.plugin_host_generation
        };
        counter.fetch_add(1, Ordering::SeqCst) + 1
    }

    async fn wait_for_retirement(&self, cohort: &HostCohort) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let settled = self.reconcile_settled.notified();
            tokio::pin!(settled);
            settled.as_mut().enable();
            let retiring = self.cohort_runtime(cohort).is_some_and(|runtime| {
                matches!(&*runtime.host.lock().expect("host lock"),
                    HostSlot::Ready(host) | HostSlot::Unresponsive(host)
                        if host.retirement_reason() == Some(NO_DESIRED_OWNERS_REASON))
            });
            if !retiring {
                return Ok(());
            }
            tokio::time::timeout_at(deadline, settled)
                .await
                .map_err(|_| format!("timed out waiting for plugin host {cohort} to exit"))?;
        }
    }

    pub(super) fn retire_undesired_hosts(&self, desired: impl Fn(&HostCohort) -> bool) {
        self.plugin_hosts
            .lock()
            .expect("plugin hosts lock")
            .retain(|cohort, runtime| {
                if desired(cohort) {
                    return true;
                }
                match &*runtime.host.lock().expect("host lock") {
                    HostSlot::Ready(host) | HostSlot::Unresponsive(host) => {
                        host.retire_without_owners();
                        true
                    }
                    HostSlot::Idle | HostSlot::Failed { .. } => false,
                    HostSlot::Starting | HostSlot::Restarting { .. } => true,
                }
            });
    }
}

impl ExtensionHostManager {
    pub(super) async fn activate_plugins(
        &self,
        wanted: BTreeMap<HostCohort, Vec<(String, DesiredOwner)>>,
        policy: bool,
    ) -> Result<(), String> {
        let results: Vec<Result<(), String>> = futures_util::stream::iter(
            wanted
                .into_iter()
                .filter(|(_, owners)| !owners.is_empty())
                .map(|(cohort, owners)| self.activate_plugin_host(cohort, owners, policy)),
        )
        .buffer_unordered(MAX_CONCURRENT_STARTS)
        .collect()
        .await;
        results.into_iter().collect()
    }

    async fn activate_plugin_host(
        &self,
        cohort: HostCohort,
        owners: Vec<(String, DesiredOwner)>,
        policy: bool,
    ) -> Result<(), String> {
        let shared = &self.shared;
        shared.wait_for_retirement(&cohort).await?;
        let host = match self.ensure_host(&cohort, policy).await {
            Ok(host) => host,
            Err(error) => {
                shared.diagnostic(format!(
                    "{}: failed to ensure host: {error}",
                    cohort.host_label()
                ));
                return Err(error);
            }
        };
        if let Some(runtime) = shared.cohort_runtime(&cohort) {
            let generation = runtime.host_generation.load(Ordering::SeqCst);
            let needs_fresh_module_cache = {
                let imported = runtime
                    .imported_entries
                    .lock()
                    .expect("imported entries lock");
                imported.0 == generation
                    && owners.iter().any(|(_, want)| {
                        want.entries.iter().any(|(path, sha256)| {
                            imported
                                .1
                                .get(path)
                                .is_some_and(|previous| previous != sha256)
                        })
                    })
            };
            if needs_fresh_module_cache {
                let mut supervision = runtime.supervision.lock().expect("supervision lock");
                supervision.planned_restart = Some(generation);
                if !host.terminate_if_idle(DIRTY_RESTART_REASON) {
                    supervision.planned_restart = None;
                    supervision.dirty_restart_pending = true;
                }
                return Ok(());
            }
        }
        for (plugin_id, want) in owners {
            if host.has_exited() {
                break;
            }
            let content_hash = want.authority.content_hash.clone();
            self.activate_owner(
                &host,
                Activation {
                    cohort: cohort.clone(),
                    owner_id: plugin_id,
                    name: want.plugin_name,
                    authority: Some(want.authority),
                    content_hash,
                    entries: want.entries,
                    host_services: want.host_services,
                },
            )
            .await;
        }
        Ok(())
    }

    /// Clear the crash budget and the failed receipts of `cohort`: one
    /// process, or every process of the class it names.
    pub fn retry_cohort(&self, cohort: &HostCohort) {
        let runtimes = if cohort.is_builtin() {
            vec![Arc::clone(&self.shared.builtin)]
        } else {
            self.shared
                .plugin_runtimes()
                .into_iter()
                .filter(|(candidate, _)| cohort.covers(candidate))
                .map(|(_, runtime)| runtime)
                .collect()
        };
        for runtime in runtimes {
            let mut slot = runtime.host.lock().expect("host lock");
            let mut supervision = runtime.supervision.lock().expect("supervision lock");
            supervision.crashes.clear();
            supervision.launch_failed = false;
            supervision.retry_ticket += 1;
            if matches!(
                &*slot,
                HostSlot::Failed { .. } | HostSlot::Restarting { .. }
            ) {
                *slot = HostSlot::Idle;
            }
        }
        self.shared
            .registry
            .lock()
            .expect("registry lock")
            .forget_inactive_for_cohort(cohort);
        self.shared.reconcile_settled.notify_waiters();
    }

    /// The state of `tier`'s host. The plugin tier has one process for each
    /// plugin; the first that is not simply running speaks for it.
    #[must_use]
    pub(super) fn tier_status(&self, tier: HostTier) -> HostStatus {
        if tier == HostTier::Builtin {
            return self.shared.builtin.host.lock().expect("host lock").status();
        }
        let mut running = None;
        for (_, runtime) in self.shared.plugin_runtimes() {
            match runtime.host.lock().expect("host lock").status() {
                HostStatus::Idle => {}
                ready @ HostStatus::Ready { .. } => {
                    running.get_or_insert(ready);
                }
                other => return other,
            }
        }
        running.unwrap_or(HostStatus::Idle)
    }

    /// How many times this manager has tried to start a host process, both
    /// tiers together.
    #[must_use]
    pub fn spawn_attempts(&self) -> u64 {
        self.tier_spawn_attempts(HostTier::Builtin) + self.tier_spawn_attempts(HostTier::Plugin)
    }

    /// How many times this manager has tried to start `tier`'s hosts.
    #[must_use]
    pub(crate) fn tier_spawn_attempts(&self, tier: HostTier) -> u64 {
        match tier {
            HostTier::Builtin => self.shared.builtin.spawn_attempts.load(Ordering::SeqCst),
            HostTier::Plugin => self.shared.plugin_spawn_attempts.load(Ordering::SeqCst),
        }
    }

    /// The first process of the class `cohort` names.
    #[cfg(test)]
    pub(super) fn class_runtime(&self, cohort: &HostCohort) -> Option<Arc<TierRuntime>> {
        self.shared
            .plugin_runtimes()
            .into_iter()
            .find(|(candidate, _)| cohort.covers(candidate))
            .map(|(_, runtime)| runtime)
    }

    /// The process of the one plugin a test loaded.
    #[cfg(any(test, feature = "test-support"))]
    pub fn only_plugin_host(&self) -> Option<Arc<super::supervisor::HostProcess>> {
        self.shared
            .plugin_runtimes()
            .into_iter()
            .find_map(|(cohort, _)| self.shared.ready_host(&cohort).ok())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn host_requests_started(&self) -> Option<u64> {
        self.only_plugin_host().map(|host| host.requests_started())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn host_pid(&self) -> Option<u32> {
        self.only_plugin_host().and_then(|host| host.pid)
    }
}

fn process_line(status: &HostStatus) -> String {
    match status {
        HostStatus::Ready {
            pid,
            runtime,
            runtime_version,
            sandbox,
            memory: _,
        } => format!(
            "running · pid {} · {runtime} {runtime_version} · {sandbox}",
            pid.map_or_else(|| "?".to_string(), |pid| pid.to_string()),
        ),
        other => other.to_string(),
    }
}

/// Human-readable host section for `/plugin`.
pub fn render_status(manager: &ExtensionHostManager) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("Plugin host (experimental): ");
    let status = manager.status();
    let _ = write!(out, "{}", process_line(&status));
    if let HostStatus::Failed { stderr_tail, .. } = &status {
        let tail = stderr_tail.trim();
        if !tail.is_empty() {
            let start = tail
                .char_indices()
                .rev()
                .nth(599)
                .map_or(0, |(index, _)| index);
            let _ = write!(out, "\n  stderr: {}", &tail[start..]);
        }
    }
    let processes = manager.shared.plugin_runtimes();
    if processes.len() > 1 || processes.iter().any(|(cohort, _)| cohort.is_agent()) {
        for (cohort, runtime) in &processes {
            let HostCohort::Owner { plugin_name, .. } = cohort else {
                continue;
            };
            let status = runtime.host.lock().expect("host lock").status();
            if status == HostStatus::Idle {
                continue;
            }
            let origin = cohort
                .agent_workspace()
                .map(|workspace| format!(" (installed by the agent in {workspace})"))
                .unwrap_or_default();
            let _ = write!(out, "\n  {plugin_name}{origin}: {}", process_line(&status));
        }
    }
    if let Some(summary) = manager.runtime_summary() {
        let _ = write!(out, "\n  runtime: {summary}");
        // How the running host's cap is enforced, as its handshake settled
        // it; with no host running there is nothing enforced to describe.
        if let HostStatus::Ready { memory, .. } = &status {
            let cap = manager.shared.options.supervision.memory_cap;
            let _ = write!(out, " · {}", memory.describe(cap));
        }
    }
    let _ = write!(
        out,
        "\n  spawn attempts: {} · engines attached: {}",
        manager.spawn_attempts(),
        manager.attached_engines()
    );
    match manager.tier_status(HostTier::Builtin) {
        HostStatus::Idle => {}
        other => {
            let _ = write!(out, "\n  built-in host (tier 0): {}", process_line(&other));
        }
    }
    let (tools, commands) = {
        let registry = manager.shared.registry.lock().expect("registry lock");
        let mut tools = registry.live_tools();
        tools.retain(|tool| tool.cohort.is_reviewed());
        let mut commands = registry.live_commands();
        commands.retain(|command| command.cohort.is_reviewed());
        (tools, commands)
    };
    for tool in tools {
        let _ = write!(
            out,
            "\n  tool {} (extension:{}; needs approval, which your approval mode or a session grant for this exact call of this plugin build may give)",
            tool.name, tool.plugin_name
        );
    }
    for command in commands {
        let _ = write!(
            out,
            "\n  command /{} (extension:{}; runs only when you invoke it)",
            command.name, command.plugin_name
        );
    }
    let diagnostics = manager.diagnostics();
    for diagnostic in diagnostics.iter().rev().take(5).rev() {
        let _ = write!(out, "\n  · {diagnostic}");
    }
    out
}
