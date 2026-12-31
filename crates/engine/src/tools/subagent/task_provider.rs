use codewhale_config::ProviderKind;

use super::{
    MemberProviderBind, ModelRoute, SpawnModelSelection, SpawnRequest, SpawnRouteSource,
    SubAgentRuntime, ToolError, normalize_bound_subagent_model, provider_pin_matches_session,
    try_bind_spawn_provider,
};

pub(super) fn bind_qualified_task_provider(
    runtime: &mut SubAgentRuntime,
    request: &SpawnRequest,
) -> Result<Option<SpawnModelSelection>, ToolError> {
    let Some(requested) = request
        .model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
    else {
        return Ok(None);
    };
    let Some((provider_id, model)) = requested.split_once('/') else {
        return Ok(None);
    };
    let provider_id = provider_id.trim();
    let model = model.trim();
    if provider_id.is_empty()
        || model.is_empty()
        || provider_pin_matches_session(runtime, provider_id)
        || session_owns_namespace(runtime, provider_id)
    {
        return Ok(None);
    }
    let Some(config) = runtime.api_config.as_deref() else {
        return Ok(None);
    };
    let Ok(identity) = config.resolve_provider_pin_identity(provider_id) else {
        return Ok(None);
    };
    if !crate::provider_readiness::provider_credential_status(config, &identity).present {
        return Err(ToolError::invalid_input(format!(
            "model '{requested}' names provider '{}', which has no credential in this install. Add one with `codewhale auth set --provider {}`, or use the session provider ({}). codewhale_info action=providers lists what is usable; selecting a credentialed provider can start paid work on it.",
            identity.key.as_str(),
            identity.key.as_str(),
            runtime.client.admitted_provider_identity().key.as_str()
        )));
    }
    match try_bind_spawn_provider(runtime, provider_id)? {
        MemberProviderBind::Bound => {}
        MemberProviderBind::Unavailable { reason, .. } => {
            return Err(ToolError::invalid_input(format!(
                "model '{requested}' names provider '{provider_id}', but this session cannot route to it: {reason}. codewhale_info action=providers lists what is usable."
            )));
        }
    }
    let model = normalize_bound_subagent_model(model, "model", &runtime.client)?;
    let wire = runtime
        .client
        .resolve_model_route(&model)
        .map_err(|error| ToolError::invalid_input(error.to_string()))?
        .wire_model_id()
        .as_str()
        .to_string();
    Ok(Some(SpawnModelSelection {
        model_route: ModelRoute::Fixed(wire),
        source: SpawnRouteSource::TaskModel,
    }))
}

fn session_owns_namespace(runtime: &SubAgentRuntime, namespace: &str) -> bool {
    let session = runtime.client.admitted_provider_identity();
    session.provider == ProviderKind::Custom
        || crate::provider_lake::all_catalog_models_for_provider_identity(
            session.provider,
            Some(session.key.as_str()),
        )
        .iter()
        .filter_map(|id| id.split_once('/'))
        .any(|(prefix, _)| prefix.eq_ignore_ascii_case(namespace))
}
