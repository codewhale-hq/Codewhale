use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;

use super::{ApiError, RuntimeApiState, account, auth, map_thread_err};
use crate::remote_control::computer::{ComputerChange, ComputerRuntime, ComputerStatus};
use crate::remote_control::threads::{
    AccountProbe, ThreadRemoteHost, ThreadRemoteReason, ThreadRemoteState, ThreadRemoteStatus,
};

pub(super) fn routes(state: &RuntimeApiState) -> Router<RuntimeApiState> {
    Router::new()
        .route(
            "/v1/threads/{id}/remote-control",
            get(status).put(set_enabled),
        )
        .layer(DefaultBodyLimit::max(1024))
        .route(
            "/v1/remote-control/computer",
            get(computer_status).put(change_computer),
        )
        .route("/v1/remote-control/computer/resume", post(resume_computer))
        .route("/v1/remote-control/computer/sleep", post(sleep_computer))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            super::require_workspace_scope,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            super::require_runtime_token,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_host_token,
        ))
        .layer(middleware::from_fn(no_store))
}

async fn no_store(request: axum::extract::Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(untagged)]
enum SetRemoteControl {
    Sharing {
        enabled: bool,
    },
    Approvals {
        #[serde(rename = "remoteApprovals")]
        enabled: bool,
    },
}

#[derive(serde::Serialize)]
struct ThreadSettings {
    #[serde(flatten)]
    status: ThreadRemoteStatus,
    #[serde(rename = "remoteApprovals")]
    remote_approvals: bool,
}

async fn settings(id: &str, status: ThreadRemoteStatus) -> Result<Json<ThreadSettings>, ApiError> {
    let remote_approvals =
        crate::remote_control::threads::remote_approvals(&journal_dir()?, id).await;
    Ok(Json(ThreadSettings {
        status,
        remote_approvals,
    }))
}

async fn status(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
) -> Result<Json<ThreadSettings>, ApiError> {
    state
        .runtime_threads
        .get_thread(&id)
        .await
        .map_err(map_thread_err)?;
    settings(&id, thread_status(&state, &id).await?).await
}

async fn thread_status(state: &RuntimeApiState, id: &str) -> Result<ThreadRemoteStatus, ApiError> {
    let status = state.remote_control.status(id);
    let shared = !status.live() && state.remote_computer.covers(&journal_dir()?, id).await;
    Ok(if shared {
        ThreadRemoteStatus::of(ThreadRemoteState::On)
    } else {
        status
    })
}

fn journal_dir() -> Result<PathBuf, ApiError> {
    Ok(codewhale_config::codewhale_home()
        .map_err(|_| ApiError::internal("Codewhale home is unavailable"))?
        .join("remote-control"))
}

fn runtime_commit() -> String {
    option_env!("CODEWHALE_BUILD_COMMIT")
        .unwrap_or_default()
        .to_string()
}

fn computer_runtime(state: &RuntimeApiState) -> Result<ComputerRuntime, ApiError> {
    Ok(ComputerRuntime {
        manager: state.runtime_threads.clone(),
        controls: state.remote_control.clone(),
        config_path: state.config_path.clone(),
        profile: state.config_profile.clone(),
        account: account_probe(state),
        dir: journal_dir()?,
        runtime_commit: runtime_commit(),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeComputer {
    enabled: Option<bool>,
    name: Option<String>,
    folders: Option<Vec<PathBuf>>,
}

fn organization_managed(state: &RuntimeApiState) -> bool {
    state.config.read().organization_requirements_present()
}

fn organization_refusal() -> ThreadRemoteStatus {
    ThreadRemoteStatus::because(
        ThreadRemoteState::Unavailable,
        ThreadRemoteReason::OrganizationSettings,
    )
}

fn shown(managed: bool, mut status: ComputerStatus) -> Json<ComputerStatus> {
    if managed && !status.remote.live() {
        status.remote = organization_refusal();
    }
    Json(status)
}

async fn computer_status(
    State(state): State<RuntimeApiState>,
) -> Result<Json<ComputerStatus>, ApiError> {
    let managed = organization_managed(&state);
    state
        .remote_computer
        .status(&journal_dir()?)
        .await
        .map(|status| shown(managed, status))
        .map_err(ApiError::internal)
}

async fn change_computer(
    State(state): State<RuntimeApiState>,
    Json(request): Json<ChangeComputer>,
) -> Result<Json<ComputerStatus>, ApiError> {
    let managed = organization_managed(&state);
    let change = ComputerChange {
        enabled: request.enabled.filter(|enabled| !(managed && *enabled)),
        name: request.name,
        folders: request.folders,
    };
    state
        .remote_computer
        .change(computer_runtime(&state)?, change)
        .await
        .map(|status| shown(managed, status))
        .map_err(ApiError::bad_request)
}

async fn resume_computer(
    State(state): State<RuntimeApiState>,
) -> Result<Json<ComputerStatus>, ApiError> {
    if organization_managed(&state) {
        return computer_status(State(state)).await;
    }
    state
        .remote_computer
        .resume(computer_runtime(&state)?)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

async fn sleep_computer(
    State(state): State<RuntimeApiState>,
) -> Result<Json<ComputerStatus>, ApiError> {
    state.remote_computer.sleep();
    computer_status(State(state)).await
}

async fn set_enabled(
    State(state): State<RuntimeApiState>,
    Path(id): Path<String>,
    Json(request): Json<SetRemoteControl>,
) -> Result<Json<ThreadSettings>, ApiError> {
    let enabled = match request {
        SetRemoteControl::Approvals { enabled } => {
            state
                .runtime_threads
                .get_thread(&id)
                .await
                .map_err(map_thread_err)?;
            state
                .remote_control
                .set_remote_approvals(&journal_dir()?, &id, enabled)
                .await
                .map_err(|_| ApiError::internal("Could not save remote approvals"))?;
            return settings(&id, thread_status(&state, &id).await?).await;
        }
        SetRemoteControl::Sharing { enabled } => enabled,
    };
    if !enabled {
        state.remote_control.disable(&id).await;
        state
            .remote_computer
            .release(&journal_dir()?, &id)
            .await
            .map_err(ApiError::internal)?;
        return settings(&id, state.remote_control.disable(&id).await).await;
    }
    let thread = state
        .runtime_threads
        .get_thread(&id)
        .await
        .map_err(map_thread_err)?;
    if thread.archived {
        return Err(ApiError::conflict(
            "Restore this conversation before turning on Remote Control",
        ));
    }
    if organization_managed(&state) {
        return settings(&id, organization_refusal()).await;
    }
    let shared = thread_status(&state, &id).await?;
    if shared.live() {
        return settings(&id, shared).await;
    }
    let host = ThreadRemoteHost {
        manager: state.runtime_threads.clone(),
        thread_id: id.clone(),
        workspace: thread.workspace,
        profile: state.config_profile.clone(),
        account: account_probe(&state),
        journal_dir: journal_dir()?,
        runtime_commit: runtime_commit(),
        computer: None,
    };
    settings(&id, state.remote_control.enable(host).await).await
}

fn account_probe(state: &RuntimeApiState) -> AccountProbe {
    let state = state.clone();
    Arc::new(move || account::signed_in_account(&state))
}
