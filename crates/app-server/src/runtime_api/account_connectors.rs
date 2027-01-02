use axum::extract::{Path, State};
use axum::routing::{delete, get};
use axum::{Json, Router};
use codewhale_engine::mcp::McpPool;
use codewhale_engine::mcp::account_connector::{
    AccountConnectionNeed, AccountConnectorsListing, AccountConnectorsState, AccountGrantRequest,
    SERVER, listing, switched_on,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ApiError, McpServerEntry, RuntimeApiState};

pub(super) const ORIGIN: &str = "account";

pub(super) fn routes() -> Router<RuntimeApiState> {
    Router::new()
        .route("/v1/account/connectors", get(read).put(lend))
        .route("/v1/account/connectors/{revision}", delete(take_back))
}

pub(super) async fn status(state: &RuntimeApiState) -> Result<AccountConnectorsListing, ApiError> {
    let context = state
        .runtime_threads
        .workspace_mcp_auth_context(&state.workspace);
    let config_path = state.config.read().mcp_config_path();
    codewhale_runtime::runtime_control::owner_work(move || {
        Ok(listing(context.as_ref(), switched_on(&config_path)))
    })
    .await
    .map_err(|_| ApiError::internal("The account's connectors could not be read"))
}

async fn read(
    State(state): State<RuntimeApiState>,
) -> Result<Json<AccountConnectorsListing>, ApiError> {
    status(&state).await.map(Json)
}

#[derive(Debug, Serialize)]
pub(super) struct AccountRow {
    #[serde(flatten)]
    listing: AccountConnectorsListing,
    needs: Vec<AccountConnectionNeed>,
}

pub(super) async fn describe(
    state: &RuntimeApiState,
    pool: Option<&McpPool>,
    servers: &mut Vec<McpServerEntry>,
) -> Result<(), ApiError> {
    let row = AccountRow {
        listing: status(state).await?,
        needs: pool
            .map(McpPool::account_connection_needs)
            .unwrap_or_default(),
    };
    if let Some(entry) = servers.iter_mut().find(|entry| entry.name == SERVER) {
        if entry.last_error.is_none() {
            entry.last_error.clone_from(&row.listing.reason);
        }
        entry.account = Some(row);
        return Ok(());
    }
    servers.push(McpServerEntry {
        name: SERVER.to_owned(),
        origin: ORIGIN,
        writable: false,
        auth_required: false,
        enabled: row.listing.state != AccountConnectorsState::Off,
        required: false,
        command: None,
        url: None,
        connected: false,
        has_connection_backoff: None,
        last_error: row.listing.reason.clone(),
        enabled_tools: Vec::new(),
        disabled_tools: Vec::new(),
        always_allow_tools: Vec::new(),
        oauth_supported: false,
        oauth_account: None,
        auth_state: None,
        account: Some(row),
    });
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LendRequest {
    url: String,
    token: String,
    expires_at: String,
    revision: String,
}

async fn lend(
    State(state): State<RuntimeApiState>,
    Json(request): Json<LendRequest>,
) -> Result<Json<Value>, ApiError> {
    let receipt = state
        .runtime_threads
        .account_grants()
        .put(AccountGrantRequest {
            url: request.url,
            token: request.token.into(),
            expires_at: request.expires_at,
            revision: request.revision,
        })
        .map_err(|error| {
            ApiError::bad_request(error.to_string()).with_code("invalid_account_connectors")
        })?;
    Ok(Json(json!({
        "revision": receipt.revision,
        "expires_at": receipt.expires_at,
        "backend": "memory",
        "stored": false,
    })))
}

async fn take_back(
    State(state): State<RuntimeApiState>,
    Path(revision): Path<String>,
) -> Json<Value> {
    let removed = state.runtime_threads.account_grants().remove(&revision);
    Json(json!({ "removed": removed, "revision": revision }))
}
