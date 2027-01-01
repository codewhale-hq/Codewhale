use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use super::{
    AgentProfile, Config, FleetResolvedRoute, FleetTaskSpec, FleetTaskWorkerProfile,
    resolve_fleet_route_with_config, resolve_task_agent_profile, validate_selected_member_model,
};
use crate::fleet::{members::fleet_models, store::provider_ids_match};
use crate::provider_readiness::ProviderReadinessSnapshot;

pub(crate) const ONE_OFF_KEY: &str = "_codewhale.one_off_comparison.v1";
pub(crate) const BINDING_KEY: &str = "_codewhale.frozen_fleet_binding.v1";

pub(super) fn freeze(task: &mut FleetTaskSpec, config: Option<&Config>) -> Result<()> {
    let Some(worker) = task
        .worker
        .as_ref()
        .filter(|worker| worker.route_version == Some(1))
    else {
        return Ok(());
    };
    let config = config
        .context("Attach the current provider configuration to bind the selected Fleet route")?;
    let provider = worker
        .provider
        .as_deref()
        .context("Missing selected Fleet provider")?;
    let identity = config
        .resolve_provider_pin_identity(provider)
        .map_err(anyhow::Error::msg)?;
    let (binding, _) = crate::provider_catalog_live::inventory_scope(config, &identity)
        .map_err(anyhow::Error::msg)?;
    task.metadata
        .insert(BINDING_KEY.into(), serde_json::json!({"preview":binding}));
    Ok(())
}

pub(crate) fn bind_queue(tasks: &mut [FleetTaskSpec], config: Option<&Config>) -> Result<()> {
    for task in tasks {
        let Some(binding) = task.metadata.get_mut(BINDING_KEY) else {
            continue;
        };
        let provider = task
            .worker
            .as_ref()
            .and_then(|worker| worker.provider.as_deref())
            .context("Missing selected Fleet provider")?;
        let config = config.context("Missing provider configuration for the Fleet queue")?;
        let identity = config
            .resolve_provider_pin_identity(provider)
            .map_err(anyhow::Error::msg)?;
        let validate = || -> Result<()> {
            let (current, _) = crate::provider_catalog_live::inventory_scope(config, &identity)
                .map_err(anyhow::Error::msg)?;
            ensure!(
                binding["preview"].as_str() == Some(current.as_str()),
                "Fleet provider binding changed before queueing"
            );
            Ok(())
        };
        validate()?;
        let durable = crate::worker_model_pool::queued_connection(config, &identity, true)?;
        validate()?;
        *binding = durable.into();
    }
    Ok(())
}

pub(crate) fn matches(worker: &FleetTaskWorkerProfile, route: &FleetResolvedRoute) -> bool {
    worker.route_version == Some(1)
        && route.external_agent.is_none()
        && worker.provider.as_deref().is_some_and(|id| {
            route.provider_exact_id.as_deref().map_or_else(
                || provider_ids_match(id, &route.provider_id),
                |exact| id == exact,
            )
        })
        && worker.model.as_deref() == Some(route.wire_model_id.as_str())
}

pub(crate) fn check(
    workspace: &Path,
    task: &FleetTaskSpec,
    profiles: &[AgentProfile],
    config: Option<&Config>,
    health: &ProviderReadinessSnapshot,
) -> Result<Option<FleetResolvedRoute>> {
    if task.metadata.get(ONE_OFF_KEY).and_then(|v| v.as_bool()) == Some(true) {
        crate::fleet::manager::FleetManager::require_workspace_trust(workspace)?;
        ensure!(
            task.worker
                .as_ref()
                .is_some_and(|worker| worker.role.as_deref() == Some("read-only")
                    && worker.agent_profile.is_none())
                && !crate::fleet::store::resolve_selected_fleet(workspace)?
                    .is_some_and(|fleet| fleet.scope == crate::fleet::store::FleetScope::Workspace),
            "Review the current Fleet policy before a one-off comparison"
        );
    }
    let Some(worker) = task
        .worker
        .as_ref()
        .filter(|worker| worker.route_version.is_some())
    else {
        return Ok(None);
    };
    let (Some(1), Some(provider), Some(model)) = (
        worker.route_version,
        worker.provider.as_deref(),
        worker.model.as_deref(),
    ) else {
        bail!(
            "Fleet task {} requires route_version = 1 with provider and model",
            task.id
        );
    };
    let config = config
        .context("Attach the current provider configuration to check the selected Fleet route")?;
    if let Some(profile) = resolve_task_agent_profile(task, profiles)? {
        validate_selected_member_model(task, &profile)?;
    }
    if task.metadata.get(ONE_OFF_KEY).and_then(|v| v.as_bool()) != Some(true) {
        ensure!(
            fleet_models(workspace)?
                .iter()
                .any(|row| row.matches(provider, model)),
            "Fleet task {}: {provider}/{model} is not in the selected Fleet. Select a current route or add it to this Fleet.",
            task.id
        );
    }
    let identity = config
        .resolve_provider_pin_identity(provider)
        .map_err(anyhow::Error::msg)?;
    let route = resolve_fleet_route_with_config(task, profiles, None, Some(config))
        .with_context(|| format!("Fleet task {}: cannot resolve {provider}/{model}. Refresh the provider and select a current route.", task.id))?;
    ensure!(
        matches(worker, &route),
        "Fleet task {}: {provider}/{model} resolved to a different route. Select the exact provider and wire model.",
        task.id
    );
    let inventory = crate::model_inventory::exact_route_inventory(config, &identity, health, &[])
        .map_err(anyhow::Error::msg)?;
    let valid = match task.metadata.get(BINDING_KEY) {
        Some(serde_json::Value::String(saved)) => {
            crate::worker_model_pool::queued_connection(config, &identity, false)
                .is_ok_and(|current| &current == saved)
        }
        Some(preview) => preview["preview"].as_str() == Some(inventory.binding_id.as_str()),
        None => false,
    };
    ensure!(
        valid,
        "Fleet task {}: the provider binding for {provider}/{model} changed or was not recorded. Refresh the inventory and queue a new task for the current connection.",
        task.id
    );
    let row = inventory.models.iter().find(|row| row.model == model)
        .with_context(|| format!("Fleet task {}: {provider}/{model} is missing from the current inventory. Refresh the provider or choose another model.", task.id))?;
    match row.tools_supported {
        Some(true) => {}
        Some(false) => bail!(
            "Fleet task {}: {provider}/{model} does not support tools. Select a tool-capable chat model.",
            task.id
        ),
        None => bail!(
            "Fleet task {}: tool support for {provider}/{model} is unknown. Refresh the provider or select a known tool-capable model.",
            task.id
        ),
    }
    ensure!(
        crate::worker_model_pool::eligible(row, &inventory, false)
            && inventory.is_current(config, &identity),
        "Fleet task {}: {provider}/{model} lacks current chat or readiness evidence ({}). Check the connection and refresh the model inventory.",
        task.id,
        row.readiness.label()
    );
    ensure!(
        crate::worker_model_pool::can_bind_queue(config, &identity),
        "Fleet task {}: cannot verify {provider} across restarts. Choose a provider with a verifiable account or API key.",
        task.id
    );
    Ok(Some(route))
}
