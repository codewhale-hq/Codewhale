use codewhale_engine::runtime_threads::manager::{
    RuntimeTurnOperationLookupError, RuntimeTurnOperationReceipt,
};
use serde_json::Value;

use super::{ApiError, RuntimeApiState, git, workspace};

pub(super) fn take_expected(body: &mut Value) -> Result<Option<String>, ApiError> {
    let Some(body) = body.as_object_mut() else {
        return Ok(None);
    };
    let raw = match (
        body.remove("expected_revision"),
        body.remove("expectedRevision"),
    ) {
        (None, None) => return Ok(None),
        (Some(raw), None) | (None, Some(raw)) => raw,
        (Some(_), Some(_)) => {
            return Err(ApiError::bad_request("expected_revision was given twice"));
        }
    };
    raw.as_str()
        .map(|raw| raw.trim().to_ascii_lowercase())
        .filter(|raw| raw.len() == 64 && raw.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(Some)
        .ok_or_else(|| {
            ApiError::bad_request("expected_revision must be the revision read from GET /v1/git")
        })
}

pub(super) async fn require(
    state: &RuntimeApiState,
    thread_id: &str,
    operation_key: Option<&str>,
    expected: String,
) -> Result<(), ApiError> {
    if let Some(key) = operation_key
        && accepted_turn(state, thread_id.to_string(), key.to_string())
            .await?
            .is_some()
    {
        return Ok(());
    }
    let (_, workspace) = workspace::thread_workspace(state, thread_id).await?;
    let current = tokio::task::spawn_blocking(move || git::current_revision(&workspace))
        .await
        .map_err(|_| ApiError::internal("git status failed"))??;
    match current {
        Some(current) if current == expected => Ok(()),
        Some(_) => Err(ApiError::conflict(
            "The files in this session changed since they were read. Nothing was sent; read them again.",
        )
        .with_code("workspace_revision_changed")),
        None => Err(ApiError::conflict(
            "Codewhale cannot tell whether the files in this session changed. Nothing was sent.",
        )
        .with_code("workspace_revision_unavailable")),
    }
}

pub(super) async fn accepted_turn(
    state: &RuntimeApiState,
    thread_id: String,
    operation_key: String,
) -> Result<Option<RuntimeTurnOperationReceipt>, ApiError> {
    let manager = state.runtime_threads.clone();
    codewhale_runtime::runtime_control::owner_work(move || {
        Ok(manager.lookup_turn_operation_receipt(&thread_id, &operation_key))
    })
    .await
    .map_err(|_| ApiError::internal("Turn operation lookup unavailable"))?
    .map_err(lookup_error)
}

fn lookup_error(error: RuntimeTurnOperationLookupError) -> ApiError {
    let message = error.to_string();
    match error {
        RuntimeTurnOperationLookupError::InvalidRequest => ApiError::bad_request(message),
        RuntimeTurnOperationLookupError::Incomplete
        | RuntimeTurnOperationLookupError::RequestMismatch => ApiError::conflict(message),
        RuntimeTurnOperationLookupError::Unavailable => ApiError::internal(message),
    }
}
