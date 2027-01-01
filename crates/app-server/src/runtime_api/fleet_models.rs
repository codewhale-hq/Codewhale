use super::*;
use codewhale_engine::fleet::store::selected_models;

pub(super) async fn read_worker_model_pool(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<Option<codewhale_engine::worker_model_pool::WorkerPoolView>>, ApiError> {
    let config = state.config.read().clone();
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        let identity = config
            .resolve_provider_pin_identity(&id)
            .map_err(ApiError::bad_request)?;
        codewhale_engine::worker_model_pool::read(&config, &identity)
            .map(Json)
            .map_err(|error| ApiError::internal(error.to_string()))
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
}

pub(super) async fn update_worker_model_pool(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    Json(request): Json<codewhale_engine::worker_model_pool::SetWorkerPool>,
) -> Result<Json<codewhale_engine::worker_model_pool::WorkerPoolView>, ApiError> {
    let _switch = state.provider_switches.lock().await;
    let config = state.config.read().clone();
    let health = state.runtime_threads.provider_readiness_snapshot();
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        let identity = config
            .resolve_provider_pin_identity(&id)
            .map_err(ApiError::bad_request)?;
        codewhale_engine::worker_model_pool::update(&config, &identity, request, &health)
            .map(Json)
            .map_err(|error| {
                use codewhale_engine::worker_model_pool::WorkerPoolConflict;
                let response = ApiError::conflict(error.to_string());
                match error.downcast_ref::<WorkerPoolConflict>() {
                    Some(WorkerPoolConflict::Revision) => {
                        response.with_code("worker_pool_revision_conflict")
                    }
                    Some(WorkerPoolConflict::Binding) => {
                        response.with_code("provider_binding_changed")
                    }
                    Some(WorkerPoolConflict::Inventory) => {
                        response.with_code("provider_inventory_changed")
                    }
                    None => response,
                }
            })
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
}

fn fleet_error(error: anyhow::Error) -> ApiError {
    use selected_models::ChangeError;
    let Some(kind) = error.downcast_ref::<ChangeError>() else {
        return ApiError::internal("Could not access the selected Fleet");
    };
    let code = match kind {
        ChangeError::NoSelection => "fleet_not_selected",
        ChangeError::Revision => "fleet_revision_conflict",
        ChangeError::Binding => "provider_binding_changed",
        ChangeError::Inventory => "provider_inventory_changed",
        ChangeError::Protected | ChangeError::Invalid => {
            return ApiError::bad_request(kind.to_string());
        }
    };
    ApiError::conflict(kind.to_string()).with_code(code)
}

async fn with_workspace<T: Send + 'static>(
    state: RuntimeApiState,
    operation: impl FnOnce(&RuntimeApiState) -> anyhow::Result<T> + Send + 'static,
) -> Result<Json<T>, ApiError> {
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        let validate = || {
            state
                .workspace_scope
                .validate_sync()
                .map_err(|_| ApiError::conflict("selected workspace identity changed"))
        };
        validate()?;
        let result = operation(&state);
        validate()?;
        result.map(Json).map_err(fleet_error)
    })
    .await
    .map_err(|_| ApiError::internal("Fleet model operation failed"))?
}

pub(super) async fn read(
    State(state): State<RuntimeApiState>,
) -> Result<Json<Option<selected_models::View>>, ApiError> {
    with_workspace(state, |state| selected_models::read(&state.workspace)).await
}

pub(super) async fn update(
    State(state): State<RuntimeApiState>,
    Json(change): Json<selected_models::Change>,
) -> Result<Json<selected_models::View>, ApiError> {
    let _switch = state.provider_switches.lock().await;
    let config = state.config.read().clone();
    let health = state.runtime_threads.provider_readiness_snapshot();
    with_workspace(state.clone(), move |state| {
        selected_models::update(&state.workspace, &config, &health, change)
    })
    .await
}
