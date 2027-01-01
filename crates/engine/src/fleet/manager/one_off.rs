use super::*;

impl FleetManager {
    pub fn comparison_models(
        config: &Config,
        identity: &codewhale_runtime::config::ProviderIdentity,
        health: &crate::provider_readiness::ProviderReadinessSnapshot,
    ) -> Result<BTreeSet<String>> {
        use crate::worker_model_pool::{self, WorkerPoolMode};
        let pool = worker_model_pool::read(config, identity)?;
        if pool
            .as_ref()
            .is_some_and(|p| p.needs_reselection || p.mode == WorkerPoolMode::None)
            || !worker_model_pool::can_bind_queue(config, identity)
        {
            return Ok(BTreeSet::new());
        }
        let inventory =
            crate::model_inventory::exact_route_inventory(config, identity, health, &[])
                .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            inventory.is_current(config, identity),
            "Refresh the model inventory"
        );
        Ok(inventory
            .models
            .iter()
            .filter(|row| {
                worker_model_pool::eligible(row, &inventory, false)
                    && pool.as_ref().is_none_or(|p| {
                        p.mode == WorkerPoolMode::All || p.models.contains(&row.model)
                    })
            })
            .map(|row| row.model.clone())
            .collect())
    }

    pub fn prepare_one_off_run(
        workspace: &Path,
        config: &Config,
        mut document: FleetTaskSpecDocument,
    ) -> Result<PreparedFleetDocument> {
        Self::require_workspace_trust(workspace)?;
        validate_run_placement(&document)?;
        anyhow::ensure!(
            !crate::fleet::store::resolve_selected_fleet(workspace)?
                .is_some_and(|fleet| fleet.scope == crate::fleet::store::FleetScope::Workspace),
            "The workspace selects a Fleet. Use its approved members."
        );
        anyhow::ensure!(
            document.workers.is_empty() && document.tasks.len() >= 2,
            "One-off comparisons require at least two local tasks"
        );
        let (pinned, _workspace) =
            codewhale_util::workspace_dir::open_pinned_workspace_directory(workspace)?;
        let canonical = pinned.join(".cw-worktrees");
        codewhale_util::files::reject_linked_path(&pinned, &canonical)?;
        let mut roots = BTreeSet::new();
        for task in &mut document.tasks {
            let Some(worker) = task.worker.as_mut() else {
                bail!("One-off comparisons require an explicit worker");
            };
            let pinned = (worker.provider.is_some() && worker.route_version == Some(1))
                || worker.external_agent.is_some();
            anyhow::ensure!(
                pinned
                    && worker.agent_profile.is_none()
                    && worker.role.is_none()
                    && worker.loadout.is_none()
                    && worker.model_class.is_none()
                    && task.metadata.is_empty()
                    && task.scorer.is_none()
                    && task
                        .retry_policy
                        .as_ref()
                        .is_some_and(|policy| policy.max_attempts == 1),
                "One-off comparisons require explicit single-attempt routes"
            );
            worker.role = Some("read-only".to_owned());
            let root = resolve_task_cwd(workspace, task)?;
            anyhow::ensure!(
                root.parent() == Some(canonical.as_path())
                    && root.join(".git").is_file()
                    && roots.insert(root),
                "Each worker needs a separate local checkout"
            );
        }
        let roster = crate::fleet::roster::FleetRoster::from_members(Vec::new());
        worker_runtime::freeze_fleet_task_members_for_config(
            &mut document.tasks,
            roster.members(),
            false,
            Some(config),
        )?;
        for task in &mut document.tasks {
            task.metadata.insert(
                worker_runtime::selected_route::ONE_OFF_KEY.into(),
                serde_json::Value::Bool(true),
            );
        }
        worker_runtime::validate_task_agent_profiles(&document.tasks, roster.members())?;
        let catalog_routes =
            worker_runtime::worker_inventory_for_tasks(&document.tasks, roster.members(), config)?;
        Ok(PreparedFleetDocument {
            workspace: workspace.to_path_buf(),
            document,
            roster,
            catalog_routes,
        })
    }
}
