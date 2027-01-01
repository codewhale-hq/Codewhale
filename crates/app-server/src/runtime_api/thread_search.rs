use super::*;
use codewhale_engine::runtime_threads::manager::search::{SearchChange, SearchChangeError};
use codewhale_runtime::config::{SEARCH_PROVIDER_ANY, SearchProvider};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SelectRequest {
    provider: String,
}

#[derive(Serialize)]
pub(super) struct Selection {
    session_search_provider: Option<&'static str>,
}

async fn apply(
    state: &RuntimeApiState,
    id: &str,
    change: SearchChange,
) -> Result<Json<Selection>, ApiError> {
    let session_search_provider = state
        .runtime_threads
        .thread_search_provider(id, change)
        .await
        .map_err(|error| match error.downcast_ref::<SearchChangeError>() {
            Some(SearchChangeError::Controlled) => {
                ApiError::forbidden(error.to_string()).with_code("search_provider_controlled")
            }
            Some(SearchChangeError::Unsupported) => {
                ApiError::conflict(error.to_string()).with_code("search_provider_unsupported")
            }
            Some(SearchChangeError::Unavailable) => {
                ApiError::bad_request(error.to_string()).with_code("invalid_search_provider")
            }
            Some(SearchChangeError::Busy) => {
                ApiError::conflict(error.to_string()).with_code("thread_busy")
            }
            None => map_thread_err(error),
        })?;
    Ok(Json(Selection {
        session_search_provider,
    }))
}

pub(super) async fn read(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<Selection>, ApiError> {
    apply(&state, &id, SearchChange::Read).await
}

fn require_owner(state: &RuntimeApiState, caller: auth::RuntimeAuthCaller) -> Result<(), ApiError> {
    if !authority::caller_authority(state, caller).is_owner() {
        return Err(
            ApiError::forbidden("Only an owner may change the thread search provider.")
                .with_code("owner_required"),
        );
    }
    Ok(())
}

pub(super) async fn select(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    axum::Extension(caller): axum::Extension<auth::RuntimeAuthCaller>,
    Json(request): Json<SelectRequest>,
) -> Result<Json<Selection>, ApiError> {
    require_owner(&state, caller)?;
    let id_text = request.provider.trim().to_ascii_lowercase();
    let provider = if id_text == SEARCH_PROVIDER_ANY {
        None
    } else {
        Some(SearchProvider::parse(&id_text).ok_or_else(|| {
            ApiError::bad_request("Unknown search provider.").with_code("invalid_search_provider")
        })?)
    };
    apply(&state, &id, SearchChange::Select(provider)).await
}

pub(super) async fn reset(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    axum::Extension(caller): axum::Extension<auth::RuntimeAuthCaller>,
) -> Result<Json<Selection>, ApiError> {
    require_owner(&state, caller)?;
    let _change = state.provider_switches.lock().await;
    let config_path = state.config_path.clone();
    let config = state.config.read().clone();
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    let provider = tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        config
            .saved_search_choice(config_path.as_deref())
            .map_or_else(
                || config.search.as_ref().and_then(|s| s.provider),
                |choice| choice.provider,
            )
    })
    .await
    .map_err(|_| ApiError::internal("search config read task failed"))?;
    apply(&state, &id, SearchChange::Reset(provider)).await
}
