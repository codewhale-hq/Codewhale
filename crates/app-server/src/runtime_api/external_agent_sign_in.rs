use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use codewhale_engine::external_agents::acp::MAX_VALUE_BYTES;
use codewhale_engine::external_agents::sign_in::AgentSignInOffer;
use codewhale_engine::external_agents::valid_agent_id;
use codewhale_engine::fleet::agents::ExecutorUnavailable;

use super::{ApiError, RuntimeApiState};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SignInRequest {
    method_id: String,
}

#[derive(Debug, Serialize)]
pub(super) struct SignInResult {
    agent_id: String,
    status: &'static str,
}

pub(super) async fn get_external_agent_sign_in(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<AgentSignInOffer>, ApiError> {
    require_agent_id(&id)?;
    state
        .runtime_threads
        .external_agent_sign_in_offer(&id, None, false)
        .await
        .map(Json)
        .map_err(|error| sign_in_error(&error))
}

pub(super) async fn start_external_agent_sign_in(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    Json(request): Json<SignInRequest>,
) -> Result<Json<SignInResult>, ApiError> {
    require_agent_id(&id)?;
    let method = request.method_id;
    if method.is_empty() || method.len() > MAX_VALUE_BYTES || method.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "method_id must name a method from GET /v1/agents/external/{id}/sign-in",
        ));
    }
    state
        .runtime_threads
        .sign_in_external_agent(&id, None, &method, CancellationToken::new())
        .await
        .map_err(|error| sign_in_error(&error))?;
    Ok(Json(SignInResult {
        agent_id: id,
        status: "signed_in",
    }))
}

fn require_agent_id(id: &str) -> Result<(), ApiError> {
    if valid_agent_id(id) {
        return Ok(());
    }
    Err(ApiError::bad_request(
        "the agent id must name an agent from GET /v1/agents/external",
    ))
}

fn sign_in_error(error: &anyhow::Error) -> ApiError {
    external_agent_refusal(error).unwrap_or_else(|| ApiError::internal(error.to_string()))
}

pub(super) fn external_agent_refusal(err: &anyhow::Error) -> Option<ApiError> {
    let error = err.downcast_ref::<ExecutorUnavailable>()?;
    Some(ApiError {
        status: match error.code {
            ExecutorUnavailable::NEEDS_SIGN_IN
            | ExecutorUnavailable::SIGN_IN_RUNNING
            | ExecutorUnavailable::SIGN_IN_CANCELLED
            | ExecutorUnavailable::SIGN_IN_METHOD_NOT_OFFERED => StatusCode::CONFLICT,
            ExecutorUnavailable::SIGN_IN_TIMED_OUT => StatusCode::GATEWAY_TIMEOUT,
            _ => StatusCode::FAILED_DEPENDENCY,
        },
        message: error.message.clone(),
        code: Some(error.code),
    })
}
