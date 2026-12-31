use super::*;
use crate::model_inventory::{ExactRouteInventory, exact_route_inventory};
use codewhale_config::route::CapabilityState;

fn apply_inventory(
    runtime: &SubAgentRuntime,
    inventories: &mut std::collections::HashMap<String, Option<ExactRouteInventory>>,
    model: &crate::fleet::members::FleetModel,
    entry: &mut Value,
) {
    entry["inventory_eligible"] = json!(false);
    let Some(config) = runtime.api_config.as_deref() else {
        return;
    };
    let Ok(identity) = config.resolve_provider_pin_identity(&model.provider) else {
        return;
    };
    let Some(inventory) = inventories
        .entry(model.provider.clone())
        .or_insert_with(|| {
            let health = runtime.provider_health.lock().clone();
            exact_route_inventory(config, &identity, &health, &[]).ok()
        })
    else {
        return;
    };
    let Some(row) = inventory.models.iter().find(|row| row.model == model.model) else {
        return;
    };
    if !inventory.is_current(config, &identity) {
        return;
    }
    entry["inventory_evidence"] = json!(row.evidence);
    entry["inventory_readiness"] = json!(row.readiness.label());
    let route = &mut entry["route"];
    if route["provider"] != model.provider || route["model"] != model.model {
        return;
    }
    if let Some(supported) = row.tools_supported {
        route["native_tool_calls"] = json!(if supported {
            CapabilityState::Supported
        } else {
            CapabilityState::Unsupported
        });
        route["tool_support_source"] = json!(row.evidence);
    }
    if let Ok(resolved) = crate::route_runtime::resolve_runtime_route_for_identity(
        config,
        &identity,
        Some(&model.model),
    ) && resolved.candidate.wire_model_id().as_str() == model.model
    {
        let image = resolved.candidate.capabilities().image_input;
        if image != CapabilityState::Unknown {
            route["image_input"] = json!(image);
        }
        entry["inventory_eligible"] = json!(
            crate::worker_model_pool::eligible(row, inventory, false)
                && crate::worker_model_pool::can_bind_queue(config, &identity)
        );
    }
}

pub(super) async fn resolve(
    source: &SubAgentRuntime,
    input: &Value,
) -> Result<ToolResult, ToolError> {
    let (offset, limit) = lifecycle::page(input)?;
    let mut runtime = source.clone();
    refresh_spawn_route_sources(&mut runtime);
    let roster = spawn_roster(&runtime);
    let mut members = Vec::new();
    for role in FleetRole::all() {
        members.push(resolved_role_roster_entry(&runtime, &roster, &role).await);
    }
    let mut profiles = Vec::new();
    for member in roster
        .members()
        .iter()
        .filter(|member| member.origin != crate::fleet::roster::ProfileOrigin::BuiltIn)
        .skip(offset)
        .take(limit)
    {
        profiles.push(resolved_profile_roster_entry(&runtime, &roster, member).await);
    }
    let mut inventories = std::collections::HashMap::new();
    let mut model_rows = Vec::new();
    let selected_models = crate::fleet::members::fleet_models(&runtime.context.workspace);
    if let Ok(models) = &selected_models {
        for model in models.iter().skip(offset).take(limit) {
            let selector = format!("{}/{}", model.provider, model.model);
            let mut entry = resolved_spawn_roster_entry(
                &runtime,
                &roster,
                json!({"provider": model.provider, "model": model.model, "roles": model.roles,
                    "selector": {"model": selector}}),
                json!({"prompt": "Preview selected model.", "type": "general", "model": selector}),
                false,
            )
            .await;
            apply_inventory(&runtime, &mut inventories, model, &mut entry);
            model_rows.push(entry);
        }
    }
    let no_fleet_models = matches!(&selected_models, Ok(models) if models.is_empty());
    let model_total = selected_models.as_ref().map_or(0, Vec::len);
    let profile_total = roster
        .members()
        .iter()
        .filter(|member| member.origin != crate::fleet::roster::ProfileOrigin::BuiltIn)
        .count();
    let issue_total = roster.profile_load_issues().len();
    let next = offset.saturating_add(limit);
    let more = next < model_total.max(profile_total).max(issue_total);
    let payload = json!({
        "action": "roster",
        "count": members.len(),
        "total_count": members.len(),
        "truncated": more,
        "offset": offset,
        "next_offset": more.then_some(next),
        "model_count": model_rows.len(),
        "model_has_more": next < model_total,
        "profile_has_more": next < profile_total,
        "profile_load_issues_have_more": next < issue_total,
        "members": members,
        "models": model_rows,
        "model_total_count": model_total,
        "model_load_error": selected_models.err().map(|error| error.to_string()),
        "model_help": if no_fleet_models {
            "No Fleet is selected, so there are no model rows: an unpinned role accepts the session model or an exact provider/model this install can route with a credential present. A bare model uses the session provider. Selecting another credentialed provider can start paid work on that provider. Manual role and saved profile pins remain exact. Model ids in the session provider's own namespace, such as OpenRouter's deepseek/... ids, or any id on a custom endpoint, stay on the session provider."
        } else {
            "Choose an exact model selector with an unpinned type. The session model is allowed for unpinned roles. Model rows describe the selected route independently of role pins. Manual role and saved profile pins remain exact."
        },
        "cost_basis": "route cost_class uses current uncached text input/output rates; other token classes, tools and future usage may differ",
        "profiles": profiles,
        "profile_count": profiles.len(),
        "profile_total_count": profile_total,
        "profile_load_error": roster.load_error(),
        "profile_load_issues": roster.profile_load_issues().iter().skip(offset).take(limit).collect::<Vec<_>>(),
        "profile_load_issue_count": roster.profile_load_issues().len(),
        "selector_help": "Use type:<role> for its posture and configured role pin, or profile:<member_id> for a saved member with its instructions and exact route. Explicit profiles precede manual role pins, then unique saved role pins. model/model_strength choose only unpinned routes; thinking may override the saved tier.",
    });
    let mut result = ToolResult::json(&payload)
        .map_err(|error| ToolError::execution_failed(error.to_string()))?;
    result.metadata = Some(json!({
        "action": "roster",
        "count": payload["count"],
        "next_offset":payload["next_offset"],
        "truncated":more,
    }));
    Ok(result)
}
