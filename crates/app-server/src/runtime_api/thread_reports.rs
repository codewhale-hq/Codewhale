use axum::Json;
use axum::extract::{Path, State};
use codewhale_engine::runtime_threads::manager::child_outcome::ChildOutcomeListing;
use codewhale_engine::runtime_threads::{
    ThreadPullRequestRef, ThreadPullRequestState, ThreadRecord,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiError, RuntimeApiState, map_thread_err};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ThreadPullRequestBody {
    url: String,
    #[serde(default)]
    detach: bool,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default)]
    state: Option<ThreadPullRequestState>,
    #[serde(default)]
    head_sha: Option<String>,
}

pub(super) async fn put_thread_pull_request(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    Json(body): Json<ThreadPullRequestBody>,
) -> Result<Json<ThreadRecord>, ApiError> {
    let pull_request = ThreadPullRequestRef::from_github_url(
        &body.url,
        body.repository.as_deref(),
        body.number,
        body.state.unwrap_or(ThreadPullRequestState::Open),
        body.head_sha.as_deref(),
    )
    .map_err(|error| ApiError::bad_request(error.to_string()))?;
    let thread = state
        .runtime_threads
        .change_thread_pull_request(&id, pull_request, body.detach)
        .await
        .map_err(map_thread_err)?
        .ok_or_else(|| {
            ApiError::conflict("The linked PR changed. Read the thread again before detaching.")
        })?;
    Ok(Json(thread))
}

pub(super) async fn list_child_outcomes(
    State(state): State<RuntimeApiState>,
) -> Result<Json<ChildOutcomeListing>, ApiError> {
    state
        .runtime_threads
        .list_child_outcomes()
        .await
        .map(Json)
        .map_err(map_thread_err)
}

pub(super) async fn close_child_outcome(
    State(state): State<RuntimeApiState>,
    Path((id, item_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let item = state
        .runtime_threads
        .close_child_outcome(&id, &item_id)
        .await
        .map_err(map_thread_err)?;
    Ok(Json(json!({ "item": item })))
}
