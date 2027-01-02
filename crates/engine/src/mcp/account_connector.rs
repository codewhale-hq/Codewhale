use std::sync::Arc;

use anyhow::{Context, Result};
use codewhale_mcp::config::McpServerConfig;
use codewhale_runtime::{
    credentials::{
        AuthContext,
        context::{McpAccountConnector, McpAccountEndpoint, McpAccountSource},
    },
    runtime_control::owner_work,
};
use reqwest::{Request, Response, StatusCode, header};

use super::http_client::McpHttpAuth;

mod binding;
#[cfg(test)]
pub(crate) use binding::fixture_context;
mod calls;
mod card;
mod failure;
mod grant;
mod listing;
mod overlay;
#[cfg(any(test, feature = "test-support"))]
pub mod stand_in;

pub use binding::{AccountConnector, auth_context, profile_context};
pub use calls::{
    AccountCall, AccountConnectionNeed, AccountConnectorTurns, AccountFollowUp, ConnectionNeed,
    OwnerDecision, is_account_tool,
};
pub(crate) use calls::{AccountTool, Circumstances, Verdict, admit, announce, rich_result};
pub(super) use calls::{call_metadata, listed, settle};
pub(crate) use card::is_always_grant;
pub use card::{AccountCard, always_grant, is_account_approval_key};
pub use failure::AccountConnectorError;
pub(super) use failure::explains;
pub use grant::{AccountGrantReceipt, AccountGrantRequest, AccountGrants};
pub use listing::{AccountConnectorsListing, AccountConnectorsState, listing};
pub(super) use overlay::{AccountOverlay, refuse_new_entry, refuse_removal};
pub use overlay::{effective_config, is_built_in_url, set_switch, switched_on};

pub const SERVER: &str = "codewhale-account";
const REFUSAL_BYTES: usize = 16 * 1024;
const CATALOG_MS: u64 = 10 * 60 * 1000;

pub(super) fn is_loopback(url: &reqwest::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

pub(super) fn backend_for(name: &str, chosen: super::McpBackend) -> super::McpBackend {
    if name == SERVER {
        super::McpBackend::Rust
    } else {
        chosen
    }
}

pub(super) fn validate_definition(name: &str, server: &McpServerConfig) -> Result<()> {
    if name != SERVER {
        return Ok(());
    }
    let plain = server.url.is_some()
        && server.is_enabled()
        && !server.runtime_added
        && server.reviewed_plugin.is_none()
        && server.command.is_none()
        && server.cwd.is_none()
        && server.args.is_empty()
        && server.transport.is_none()
        && !server.allow_private_network
        && server.always_allow_tools.is_empty()
        && server.headers.is_empty()
        && server.env_headers.is_empty()
        && server.env.is_empty()
        && server.bearer_token_env_var.is_none()
        && server.oauth.is_none()
        && server.oauth_resource.is_none()
        && server.scopes.is_empty();
    if !plain {
        return Err(AccountConnectorError::misconfigured().into());
    }
    Ok(())
}

pub(crate) fn absent(context: &dyn AuthContext) -> AccountConnectorError {
    match context
        .mcp_account_connector()
        .and_then(|connector| connector.status().problem)
    {
        Some(problem) => AccountConnectorError::unavailable(&problem),
        None => AccountConnectorError::signed_out(),
    }
}

pub(super) async fn bind(context: &Arc<dyn AuthContext>, server: &McpServerConfig) -> Result<u64> {
    validate_definition(SERVER, server)?;
    let url = server.url.clone().unwrap_or_default();
    let context = Arc::clone(context);
    owner_work(move || {
        context
            .mcp_account_connector()
            .and_then(|connector| connector.bind(&url))
            .ok_or_else(|| absent(context.as_ref()).into())
    })
    .await
}

fn still_bound(context: &dyn AuthContext, generation: Option<u64>) -> bool {
    generation.is_some_and(|generation| {
        context
            .mcp_account_connector()
            .is_some_and(|connector| connector.current(generation))
    })
}

pub(super) async fn check(context: &Arc<dyn AuthContext>, generation: Option<u64>) -> Result<()> {
    let context = Arc::clone(context);
    owner_work(move || {
        if still_bound(context.as_ref(), generation) {
            Ok(())
        } else {
            Err(AccountConnectorError::changed().into())
        }
    })
    .await
}

pub(super) async fn check_reply(
    context: &Arc<dyn AuthContext>,
    generation: Option<u64>,
) -> Result<()> {
    check(context, generation)
        .await
        .map_err(|error| AccountConnectorError::after_sending(error).into())
}

pub(super) fn catalog_current(context: &dyn AuthContext, generation: Option<u64>) -> bool {
    match tokio::runtime::Handle::try_current().map(|runtime| runtime.runtime_flavor()) {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => {
            tokio::task::block_in_place(|| still_bound(context, generation))
        }
        _ => still_bound(context, generation),
    }
}

pub(super) fn catalog_ttl_ms(name: &str) -> Option<u64> {
    (name == SERVER).then_some(CATALOG_MS)
}

fn bound_target(auth: &McpHttpAuth) -> Result<(u64, McpAccountEndpoint)> {
    auth.auth_context
        .mcp_account_connector()
        .and_then(McpAccountConnector::bound)
        .filter(|(generation, _)| auth.workspace_generation == Some(*generation))
        .ok_or_else(|| AccountConnectorError::changed().into())
}

pub(super) fn validate_target(auth: &McpHttpAuth, request: &Request) -> Result<()> {
    let (_, endpoint) = bound_target(auth)?;
    let exact = request.url().as_str() == endpoint.url
        && request.method() == reqwest::Method::POST
        && request.headers().keys().all(|name| {
            matches!(
                name.as_str(),
                "accept"
                    | "content-type"
                    | "content-length"
                    | "mcp-session-id"
                    | "mcp-protocol-version"
                    | "mcp-method"
                    | "mcp-name"
            )
        });
    if !exact {
        return Err(AccountConnectorError::misconfigured().into());
    }
    Ok(())
}

async fn bearer(
    auth: &McpHttpAuth,
    rejected: Option<header::HeaderValue>,
) -> Result<header::HeaderValue> {
    let (generation, endpoint) = bound_target(auth)?;
    let context = Arc::clone(&auth.auth_context);
    owner_work(move || {
        context
            .mcp_account_connector()
            .context("account connector")?
            .authorization(generation, &endpoint.url, rejected.as_ref())
    })
    .await
}

fn calls_a_tool(request: &Request) -> bool {
    request
        .body()
        .and_then(reqwest::Body::as_bytes)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
        .is_none_or(|frame| frame["method"] == "tools/call")
}

pub(super) async fn dispatch<F>(
    auth: &McpHttpAuth,
    send: impl Fn(Request) -> F,
    request: Request,
    validate: &mut (dyn FnMut() -> Result<()> + Send),
) -> Result<Response>
where
    F: Future<Output = reqwest::Result<Response>>,
{
    validate_target(auth, &request)?;
    let (generation, endpoint) = bound_target(auth)?;
    let calls = calls_a_tool(&request);
    let once = calls && endpoint.source == McpAccountSource::Device;
    let note = |problem: Option<&str>| {
        if let Some(connector) = auth.auth_context.mcp_account_connector() {
            connector.observed(generation, problem);
        }
    };
    let fail = |error: AccountConnectorError| {
        note(Some(&error.to_string()));
        anyhow::Error::from(error)
    };
    let mut value = bearer(auth, None).await.inspect_err(|error| {
        note(Some(&error.to_string()));
        let passes = error
            .downcast_ref::<AccountConnectorError>()
            .is_some_and(AccountConnectorError::may_pass);
        if !passes && let Some(connector) = auth.auth_context.mcp_account_connector() {
            connector.revoke(generation);
        }
    })?;
    let mut renewed = false;
    loop {
        let mut attempt = request
            .try_clone()
            .context("MCP request body cannot be replayed")?;
        attempt
            .headers_mut()
            .insert(header::AUTHORIZATION, value.clone());
        validate()?;
        let response = send(attempt)
            .await
            .map_err(|error| fail(AccountConnectorError::from_transport(&error)))?;
        let status = response.status();
        if status.is_success() {
            check(&auth.auth_context, Some(generation))
                .await
                .and_then(|()| validate())
                .map_err(|error| {
                    if calls {
                        AccountConnectorError::after_sending(error).into()
                    } else {
                        error
                    }
                })?;
            note(None);
            return Ok(response);
        }
        let mut body = super::bounded_body_excerpt(response, REFUSAL_BYTES).await;
        if let Some(token) = value
            .to_str()
            .ok()
            .and_then(|value| value.strip_prefix("Bearer "))
        {
            body = body.replace(token, "[redacted]");
        }
        let mut refused = AccountConnectorError::from_http(status, &body);
        if calls && status.is_server_error() && !refused.was_turned_away(status) {
            refused = refused.unsettled();
        }
        if !matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(fail(refused));
        }
        let next = if once {
            Err(refused.clone().unsettled().into())
        } else if renewed {
            Err(refused.clone().into())
        } else {
            bearer(auth, Some(value)).await
        };
        match next {
            Ok(fresh) => {
                value = fresh;
                renewed = true;
            }
            Err(error) => {
                let error = fail(refused.explained_by(&error));
                if let Some(connector) = auth.auth_context.mcp_account_connector() {
                    connector.revoke(generation);
                }
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
mod tests;
