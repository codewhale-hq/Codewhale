use std::path::PathBuf;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use codewhale_engine::session_roles::{
    self, RoleRefusal, RoleScope, RoleWriteRefusal, SessionRoleEntry,
};

use super::{ApiError, RuntimeApiState};

#[derive(Debug, Serialize)]
pub(super) struct RolesResponse {
    workspace: PathBuf,
    roles: Vec<SessionRoleEntry>,
    warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveRoleRequest {
    text: String,
    /// `workspace` (default) writes the project role under the workspace's
    /// `.codewhale/roles`; `personal` writes `$CODEWHALE_HOME/roles`.
    #[serde(default)]
    scope: Option<RoleScope>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RoleScopeQuery {
    #[serde(default)]
    scope: Option<RoleScope>,
}

fn map_write_refusal(refusal: RoleWriteRefusal) -> ApiError {
    match refusal {
        RoleWriteRefusal::NotFound { .. } => ApiError::not_found(refusal.to_string()),
        other => ApiError::bad_request(other.to_string()),
    }
}

/// `GET /v1/roles` — the session roles the runtime's workspace and the
/// personal folders resolve.
pub(super) async fn list_roles(
    State(state): State<RuntimeApiState>,
) -> Result<Json<RolesResponse>, ApiError> {
    let workspace = state.workspace.clone();
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        let listing = session_roles::list(&workspace);
        Ok(Json(RolesResponse {
            workspace,
            roles: listing.roles,
            warnings: listing.warnings,
        }))
    })
    .await
    .map_err(|error| ApiError::internal(format!("list roles task failed: {error}")))?
}

/// `GET /v1/roles/{id}` — resolve one role by id.
pub(super) async fn get_role(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<SessionRoleEntry>, ApiError> {
    let workspace = state.workspace.clone();
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        match session_roles::resolve_entry(&id, &workspace) {
            Ok(entry) => Ok(Json(entry)),
            Err(RoleRefusal::UnknownRole { .. }) => Err(ApiError::not_found(format!(
                "role '{id}' is not defined in this workspace or $CODEWHALE_HOME"
            ))),
            Err(refusal) => Err(ApiError::bad_request(refusal.to_string())),
        }
    })
    .await
    .map_err(|error| ApiError::internal(format!("role lookup task failed: {error}")))?
}

/// `PUT /v1/roles/{id}` — create or replace the Markdown role file `<id>.md`.
/// A workspace role is written under `<workspace>/.codewhale/roles/`, a
/// personal one under `$CODEWHALE_HOME/roles/`; agent profiles are not
/// editable through this route.
pub(super) async fn save_role(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    Json(request): Json<SaveRoleRequest>,
) -> Result<Json<SessionRoleEntry>, ApiError> {
    let workspace = state.workspace.clone();
    let scope = request.scope.unwrap_or(RoleScope::Workspace);
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        session_roles::write_role(&workspace, scope, &id, &request.text)
            .map(Json)
            .map_err(map_write_refusal)
    })
    .await
    .map_err(|error| ApiError::internal(format!("save role task failed: {error}")))?
}

/// `DELETE /v1/roles/{id}?scope=workspace|personal` — remove the Markdown role
/// file `<id>.md` from that scope.
pub(super) async fn delete_role(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    Query(query): Query<RoleScopeQuery>,
) -> Result<StatusCode, ApiError> {
    let workspace = state.workspace.clone();
    let scope = query.scope.unwrap_or(RoleScope::Workspace);
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        session_roles::delete_role(&workspace, scope, &id).map_err(map_write_refusal)
    })
    .await
    .map_err(|error| ApiError::internal(format!("delete role task failed: {error}")))?
    .map(|()| StatusCode::NO_CONTENT)
}
