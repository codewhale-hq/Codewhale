use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use codewhale_config::PluginAuthority;

use super::protocol::{
    CoreRequest, PluginRouteDispatchParams, PluginRouteDispatchResult, PluginRouteHeaderWire,
};
use super::supervisor::HostCallError;

pub const MAX_PLUGIN_ROUTE_REQUEST_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_PLUGIN_ROUTE_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
pub const PLUGIN_ROUTE_DISPATCH_DEADLINE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRouteRequest {
    pub model: Option<String>,
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub session_id: Option<String>,
    pub workspace: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRouteResponse {
    stop: Option<(codewhale_config::OwnerRef, String, std::path::PathBuf, bool)>,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PluginRouteError {
    #[error("plugin host is unavailable: {0}")]
    HostUnavailable(String),
    #[error("plugin did not register a handler for this route")]
    NotFound,
    #[error("plugin route request body exceeds 4 MiB limit")]
    RequestTooLarge,
    #[error("plugin route response body exceeds 8 MiB limit")]
    ResponseTooLarge,
    #[error("plugin route timed out")]
    Timeout,
    #[error("plugin route execution failed: {0}")]
    ExecutionFailed(String),
}

pub async fn dispatch_plugin_route(
    authority: &PluginAuthority,
    request: PluginRouteRequest,
) -> Result<PluginRouteResponse, PluginRouteError> {
    if request.body.len() > MAX_PLUGIN_ROUTE_REQUEST_BYTES {
        return Err(PluginRouteError::RequestTooLarge);
    }
    let manager = super::manager();
    let (host, owner) = manager
        .shared
        .live_host_for_plugin_authority(authority)
        .await
        .map_err(PluginRouteError::HostUnavailable)?;
    let path = if request.path.starts_with('/') {
        request.path
    } else {
        format!("/{}", request.path)
    };
    let body_base64 = (!request.body.is_empty()).then(|| BASE64_STANDARD.encode(&request.body));
    let plugin_id = owner.plugin_id.clone();
    let teams = codewhale_plugins::builtin::is_bundled_agent_teams_id(
        authority.plugin_id.as_str(),
        &authority.plugin_name,
    );
    let team_active_members = request
        .session_id
        .as_deref()
        .filter(|_| teams && request.method == "GET" && path == "/plugins/dsh-agent-teams/state")
        .map(|id| {
            manager
                .shared
                .core_calls
                .running_team_members(&owner, &authority.workspace, id)
        })
        .unwrap_or_default();
    let stop = if request.method == "POST"
        && teams
        && (path == "/plugins/dsh-agent-teams/halt"
            || (path == "/plugins/dsh-agent-teams/plan"
                && serde_json::from_slice::<serde_json::Value>(&request.body)
                    .ok()
                    .is_some_and(|body| body["action"] == "discard")))
    {
        request
            .session_id
            .clone()
            .map(|id| (owner.clone(), id, path.ends_with("/halt")))
    } else {
        None
    };
    let params = PluginRouteDispatchParams {
        model: request.model,
        team_active_members,
        owner,
        method: request.method,
        path,
        session_id: request.session_id,
        workspace: request.workspace,
        query: request.query.filter(|q| !q.is_empty()),
        headers: request
            .headers
            .into_iter()
            .map(|(name, value)| PluginRouteHeaderWire { name, value })
            .collect(),
        body_base64,
        deadline_ms: PLUGIN_ROUTE_DISPATCH_DEADLINE.as_millis() as u64,
    };
    let value = host
        .call(CoreRequest::PluginRouteDispatch(params), Some(plugin_id))
        .await
        .map_err(|error| match error {
            HostCallError::Timeout { .. } => PluginRouteError::Timeout,
            HostCallError::Exited(reason) => PluginRouteError::HostUnavailable(reason),
            HostCallError::Rpc { message, .. } => PluginRouteError::ExecutionFailed(message),
            other => PluginRouteError::ExecutionFailed(other.to_string()),
        })?;
    let result: PluginRouteDispatchResult = serde_json::from_value(value)
        .map_err(|error| PluginRouteError::ExecutionFailed(format!("invalid response: {error}")))?;
    if !result.matched {
        return Err(PluginRouteError::NotFound);
    }
    if !(100..=599).contains(&result.status) {
        return Err(PluginRouteError::ExecutionFailed(format!(
            "invalid HTTP status code {}",
            result.status
        )));
    }
    let body = match result.body_base64 {
        Some(encoded) if !encoded.is_empty() => {
            if encoded.len() > (MAX_PLUGIN_ROUTE_RESPONSE_BYTES / 3 + 2) * 4 {
                return Err(PluginRouteError::ResponseTooLarge);
            }
            let decoded = BASE64_STANDARD.decode(&encoded).map_err(|error| {
                PluginRouteError::ExecutionFailed(format!("invalid base64 response body: {error}"))
            })?;
            if decoded.len() > MAX_PLUGIN_ROUTE_RESPONSE_BYTES {
                return Err(PluginRouteError::ResponseTooLarge);
            }
            decoded
        }
        _ => Vec::new(),
    };
    let headers = result
        .headers
        .into_iter()
        .map(|h| (h.name, h.value))
        .collect();
    Ok(PluginRouteResponse {
        stop: stop
            .filter(|_| (200..300).contains(&result.status))
            .map(|(owner, captain, retain)| (owner, captain, authority.workspace.clone(), retain)),
        status: result.status,
        headers,
        body,
    })
}

pub struct TeamStopHandle {
    owner: codewhale_config::OwnerRef,
    captain: String,
    workspace: std::path::PathBuf,
    retain: bool,
    snapshot: super::core_call::TeamStopSnapshot,
}

impl PluginRouteResponse {
    pub fn begin_team_stop(&mut self) -> Option<TeamStopHandle> {
        let (owner, captain, workspace, retain) = self.stop.take()?;
        let snapshot = super::manager()
            .shared
            .core_calls
            .begin_team_stop(&owner, &workspace, &captain, retain);
        Some(TeamStopHandle {
            owner,
            captain,
            workspace,
            retain,
            snapshot,
        })
    }

    pub async fn finish_team_stop(
        &mut self,
        handle: Option<TeamStopHandle>,
    ) -> Result<(), PluginRouteError> {
        if let Some(handle) = handle {
            super::manager()
                .shared
                .core_calls
                .finish_team_stop(
                    &handle.owner,
                    &handle.workspace,
                    &handle.captain,
                    handle.retain,
                    Some(handle.snapshot),
                )
                .await
                .map_err(PluginRouteError::ExecutionFailed)?;
        } else if let Some((owner, captain, workspace, retain)) = self.stop.take() {
            super::manager()
                .shared
                .core_calls
                .finish_team_stop(&owner, &workspace, &captain, retain, None)
                .await
                .map_err(PluginRouteError::ExecutionFailed)?;
        }
        Ok(())
    }
}
