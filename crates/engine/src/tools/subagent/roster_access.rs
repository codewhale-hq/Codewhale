//! Read-only route access facts for operator-visible roster rows (#5915).
//!
//! A configured route is a fact from the Fleet file and session config. It is
//! not proof of live access: readiness is derived from the in-memory snapshot
//! only, never from a network probe during discovery.

use crate::cost_status::EffectiveRouteEnvelope;

use super::SubAgentRuntime;
use crate::provider_readiness::ResolvedProviderReadiness;

pub(super) struct RouteAccess {
    pub reachability: &'static str,
    pub readiness: Option<String>,
    pub verified_access: bool,
    pub note: String,
}

pub(super) fn route_access(
    runtime: &SubAgentRuntime,
    envelope: &EffectiveRouteEnvelope,
    matches_session_route: bool,
) -> RouteAccess {
    let snapshot = runtime.provider_health.lock().clone();
    let readiness = runtime.api_config.as_deref().and_then(|config| {
        let identity = config
            .resolve_provider_pin_identity(&envelope.provider_identity)
            .ok()?;
        Some(crate::provider_readiness::resolve_for_model(
            config,
            &identity,
            &envelope.model,
            &snapshot,
        ))
    });
    let verified_access = readiness
        .as_ref()
        .is_some_and(|state| *state == ResolvedProviderReadiness::Ready);
    let reachability = if matches_session_route {
        "configured"
    } else if verified_access {
        "verified_previously"
    } else if readiness.as_ref().is_some_and(|state| !state.can_attempt()) {
        "unavailable"
    } else {
        "configured_unprobed"
    };
    let note = if matches_session_route {
        "active session route; no new access probe".to_string()
    } else if verified_access {
        "a previous readiness check passed for this exact route and model; not probed during roster discovery".to_string()
    } else if let Some(state) = &readiness {
        format!(
            "configured route; readiness {}; not probed during roster discovery",
            state.label()
        )
    } else {
        "configured route from the selected Fleet; live access is not probed during roster discovery".to_string()
    };
    RouteAccess {
        reachability,
        readiness: readiness.map(|state| state.label().into_owned()),
        verified_access,
        note,
    }
}
