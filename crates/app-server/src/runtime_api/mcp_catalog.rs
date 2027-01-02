use super::{ApiError, RuntimeApiState, mcp_management_snapshot};
use axum::{Json, extract::State};
use codewhale_engine::mcp::connector_catalog::{self, CatalogListing};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct McpCatalogResponse {
    #[serde(flatten)]
    listing: CatalogListing,
    refreshing: bool,
}

pub(super) async fn list_mcp_catalog(
    State(state): State<RuntimeApiState>,
) -> Result<Json<McpCatalogResponse>, ApiError> {
    let ((config, _), _) = mcp_management_snapshot(state.clone()).await?;
    let runtime_servers = state.workspace_scope.dynamic_servers.read().clone();
    let held = connector_catalog::load().await;
    let refreshing = connector_catalog::spawn_refresh(&state.config.read(), &held);
    Ok(Json(McpCatalogResponse {
        listing: held.listing(config.servers.iter().chain(runtime_servers.iter())),
        refreshing,
    }))
}
