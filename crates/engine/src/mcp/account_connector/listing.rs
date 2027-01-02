use codewhale_runtime::credentials::AuthContext;
use codewhale_runtime::credentials::context::McpAccountSource;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountConnectorsState {
    Ready,
    SignedOut,
    Off,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountConnectorsListing {
    pub state: AccountConnectorsState,
    pub source: Option<McpAccountSource>,
    pub revision: Option<String>,
    pub expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[must_use]
pub fn listing(context: &dyn AuthContext, switched_on: bool) -> AccountConnectorsListing {
    let status = context
        .mcp_account_connector()
        .map(|connector| connector.status())
        .unwrap_or_default();
    let state = if !switched_on {
        AccountConnectorsState::Off
    } else if status.problem.is_some() {
        AccountConnectorsState::Unavailable
    } else if status.endpoint.is_some() {
        AccountConnectorsState::Ready
    } else {
        AccountConnectorsState::SignedOut
    };
    AccountConnectorsListing {
        state,
        source: status.endpoint.map(|endpoint| endpoint.source),
        revision: status.revision,
        expires_at: status.expires_at,
        reason: status
            .problem
            .filter(|_| state == AccountConnectorsState::Unavailable),
    }
}
