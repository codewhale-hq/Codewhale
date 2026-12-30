use anyhow::Context as _;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use codewhale_engine::automation_manager::{
    AutomationMissedPolicy, AutomationMissedStatus, MissedRunDecision, resolve_missed_run_shared,
};

use super::auth::RuntimeAuthCaller;
use super::{
    ApiError, AutomationPreconditionQuery, RuntimeApiState, authority, automation_mutation,
    map_automation_err, require_destination_thread,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct MissedPolicyRequest {
    #[serde(default)]
    policy: Option<AutomationMissedPolicy>,
}

pub(super) async fn list_missed(
    State(state): State<RuntimeApiState>,
) -> Result<Json<Vec<AutomationMissedStatus>>, ApiError> {
    let manager = state.automations.lock().await;
    let missed = manager
        .list_missed()
        .map_err(|e| ApiError::internal(format!("Failed to list missed automations: {e}")))?;
    Ok(Json(missed))
}

pub(super) async fn get_missed(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<AutomationMissedStatus>, ApiError> {
    let manager = state.automations.lock().await;
    let status = manager.missed_status(&id).map_err(map_automation_err)?;
    Ok(Json(status))
}

pub(super) async fn set_missed_policy(
    State(state): State<RuntimeApiState>,
    Extension(caller): Extension<RuntimeAuthCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<MissedPolicyRequest>,
) -> Result<Response, ApiError> {
    automation_mutation(
        &state,
        &headers,
        &format!("PUT /v1/automations/{id}/missed/policy"),
        &req,
        StatusCode::OK,
        map_automation_err,
        async {
            let manager = state.automations.lock().await;
            authority::admit_saved(
                &manager,
                &id,
                &authority::caller_authority(&state, caller),
                "set the missed-run policy of an automation",
                None,
            )?;
            manager.set_missed_policy(&id, req.policy)
        },
    )
    .await
}

pub(super) async fn run_missed(
    State(state): State<RuntimeApiState>,
    Extension(caller): Extension<RuntimeAuthCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let authority = authority::caller_authority(&state, caller);
    answer(
        state,
        authority,
        id,
        headers,
        MissedRunDecision::RunNow,
        "run",
    )
    .await
}

pub(super) async fn skip_missed(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let authority = authority::CallerAuthority::owner(&state);
    answer(
        state,
        authority,
        id,
        headers,
        MissedRunDecision::Skip,
        "skip",
    )
    .await
}

pub(super) async fn adopt(
    State(state): State<RuntimeApiState>,
    Extension(caller): Extension<RuntimeAuthCaller>,
    Path(id): Path<String>,
    Query(query): Query<AutomationPreconditionQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let existing = state
        .automations
        .lock()
        .await
        .get_automation(&id)
        .map_err(map_automation_err)?;
    require_destination_thread(&state, existing.destination_thread_id.as_deref()).await?;
    automation_mutation(
        &state,
        &headers,
        &format!("POST /v1/automations/{id}/adopt"),
        &query.expected_revision,
        StatusCode::OK,
        map_automation_err,
        async {
            let manager = state.automations.clone().lock_owned().await;
            let id = id.clone();
            let expected = query.expected_revision;
            let authority = authority::caller_authority(&state, caller);
            tokio::task::spawn_blocking(move || {
                let expected = authority::admit_saved(
                    &manager,
                    &id,
                    &authority,
                    "adopt an automation",
                    expected,
                )?;
                let adopted = manager.adopt_automation_if(&id, expected)?;
                Ok(manager.record_view(adopted))
            })
            .await
            .context("automation adopt worker failed")?
        },
    )
    .await
}

/// #7916: explicitly settle one unfinished run from another runtime store as
/// failed with reason `owner lost`, after user confirmation. A run owned by
/// this live runtime is refused by the engine.
pub(super) async fn settle_run(
    State(state): State<RuntimeApiState>,
    Extension(caller): Extension<RuntimeAuthCaller>,
    Path((id, run_id)): Path<(String, String)>,
    Query(query): Query<AutomationPreconditionQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    automation_mutation(
        &state,
        &headers,
        &format!("POST /v1/automations/{id}/runs/{run_id}/settle"),
        &query.expected_revision,
        StatusCode::OK,
        map_automation_err,
        async {
            let manager = state.automations.clone().lock_owned().await;
            let authority = authority::caller_authority(&state, caller);
            let expected = query.expected_revision;
            tokio::task::spawn_blocking(move || {
                let expected = authority::admit_saved(
                    &manager,
                    &id,
                    &authority,
                    "settle a lost-owner automation run",
                    expected,
                )?;
                manager.settle_owner_lost_run(&id, &run_id, expected)
            })
            .await
            .context("automation settle worker failed")?
        },
    )
    .await
}

async fn answer(
    state: RuntimeApiState,
    authority: authority::CallerAuthority,
    id: String,
    headers: HeaderMap,
    decision: MissedRunDecision,
    action: &str,
) -> Result<Response, ApiError> {
    automation_mutation(
        &state,
        &headers,
        &format!("POST /v1/automations/{id}/missed/{action}"),
        &decision,
        StatusCode::OK,
        map_automation_err,
        async {
            let expected_revision = authority::admit_saved(
                &*state.automations.lock().await,
                &id,
                &authority,
                "run an automation",
                None,
            )?;
            resolve_missed_run_shared(
                &state.automations,
                &id,
                decision,
                expected_revision,
                &state.task_manager,
            )
            .await
        },
    )
    .await
}
