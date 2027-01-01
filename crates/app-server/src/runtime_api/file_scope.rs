use axum::Json;
use axum::extract::{Path, State};
use codewhale_engine::file_scope::FileScope;
use codewhale_engine::runtime_threads::manager::file_scope::{FileScopeRefusal, ThreadFileScope};
use serde::Deserialize;

use super::{ApiError, RuntimeApiState, auth::RuntimeAuthCaller, authority, map_thread_err};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SelectFileScope {
    scope: FileScope,
    #[serde(default)]
    confirm_machine: bool,
}

pub(super) fn require_scope_route(requested: Option<bool>) -> Result<(), ApiError> {
    if requested == Some(true) {
        return Err(ApiError::forbidden(
            "Machine access needs owner confirmation. Use PUT /v1/threads/{id}/file-scope after choosing a trusted folder.",
        ).with_code("confirmation_required"));
    }
    Ok(())
}

fn file_scope_error(error: anyhow::Error) -> ApiError {
    match error.downcast::<FileScopeRefusal>() {
        Ok(refusal) => {
            let answer = if refusal == FileScopeRefusal::ExternalAgent {
                ApiError::conflict(refusal.to_string())
            } else {
                ApiError::forbidden(refusal.to_string())
            };
            answer.with_code(refusal.code())
        }
        Err(error) => map_thread_err(error),
    }
}

pub(super) async fn get_file_scope(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<ThreadFileScope>, ApiError> {
    state
        .runtime_threads
        .file_scope(&id)
        .await
        .map(Json)
        .map_err(file_scope_error)
}

pub(super) async fn put_file_scope(
    State(state): State<RuntimeApiState>,
    axum::Extension(caller): axum::Extension<RuntimeAuthCaller>,
    Path(id): Path<String>,
    Json(request): Json<SelectFileScope>,
) -> Result<Json<ThreadFileScope>, ApiError> {
    if request.scope == FileScope::Machine {
        if !authority::caller_authority(&state, caller).is_owner() {
            return Err(ApiError::forbidden(
                "only the owner, with the Runtime token, may let file tools reach the whole machine",
            )
            .with_code("owner_required"));
        }
        if !request.confirm_machine {
            return Err(ApiError::bad_request(
                "letting file tools reach the whole machine needs confirm_machine: true, sent after the person confirms",
            )
            .with_code("confirmation_required"));
        }
    }
    tokio::spawn(async move {
        state
            .runtime_threads
            .select_file_scope(
                &id,
                request.scope,
                state.config_path.as_deref(),
                state.config_profile.as_deref(),
            )
            .await
    })
    .await
    .map_err(|error| ApiError::internal(format!("file scope task failed: {error}")))?
    .map(Json)
    .map_err(file_scope_error)
}
