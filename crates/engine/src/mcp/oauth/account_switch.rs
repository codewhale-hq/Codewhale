use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpOAuthRevocation {
    Revoked,
    SkippedNoGrant,
    SkippedUnsupported,
    SkippedEndpointNotAllowed,
    Failed(String),
}

pub struct McpOAuthSwitchBegin {
    pub login: McpOAuthToolLogin,
    pub prompt: &'static str,
    pub previous_grant_cleared: bool,
    pub previous_account: Option<McpOAuthAccount>,
    pub revocation: McpOAuthRevocation,
}

pub fn stored_oauth_account(server_name: &str, url: &str) -> Option<McpOAuthAccount> {
    load_oauth_tokens(server_name, url)
        .ok()
        .flatten()
        .and_then(|tokens| tokens.account)
}

pub struct McpOAuthSession {
    pub account: Option<McpOAuthAccount>,
}

pub fn stored_session_for_server(
    server_name: &str,
    server: &McpServerConfig,
) -> Option<McpOAuthSession> {
    let tokens = load_oauth_tokens_for_server(server_name, server)
        .ok()
        .flatten()?;
    Some(McpOAuthSession {
        account: tokens.account,
    })
}

pub fn oauth_account_for_server(
    server_name: &str,
    server: &McpServerConfig,
) -> Option<McpOAuthAccount> {
    stored_session_for_server(server_name, server)?.account
}

fn claim_string(claims: &serde_json::Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(value) = claims.get(*key).and_then(serde_json::Value::as_str) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn workspace_from_claims(claims: &serde_json::Value) -> Option<String> {
    for key in [
        "workspace",
        "workspace_name",
        "workspace_slug",
        "org_name",
        "organization_name",
        "organization",
        "org",
        "tenant",
    ] {
        let Some(value) = claims.get(key) else {
            continue;
        };
        if let Some(text) = value.as_str() {
            let text = text.trim();
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
        if value.is_object()
            && let Some(text) = claim_string(value, &["name", "slug", "display_name", "title"])
        {
            return Some(text);
        }
    }
    None
}

pub(super) fn account_from_claims(claims: &serde_json::Value) -> Option<McpOAuthAccount> {
    let label = claim_string(
        claims,
        &["email", "preferred_username", "upn", "name", "username"],
    )?;
    Some(McpOAuthAccount {
        label,
        workspace: workspace_from_claims(claims),
    })
}

fn decode_jwt_claims(token: &str) -> Option<serde_json::Value> {
    let payload = token.split('.').nth(1)?;
    if payload.len() > MAX_OAUTH_JWT_CLAIMS_BYTES {
        return None;
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .ok()?;
    if bytes.len() > MAX_OAUTH_JWT_CLAIMS_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

async fn userinfo_account(
    access_token: &str,
    endpoint: &str,
    client: &McpHttpClient,
) -> Option<McpOAuthAccount> {
    if !userinfo_endpoint_allowed(endpoint) {
        return None;
    }
    let request = client.get(endpoint).bearer_auth(access_token);
    let mut response = timeout(Duration::from_secs(5), client.send(request))
        .await
        .ok()?
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    loop {
        let chunk = timeout(Duration::from_secs(5), response.chunk())
            .await
            .ok()?
            .ok()?;
        let Some(chunk) = chunk else {
            break;
        };
        if chunk.len() > MAX_OAUTH_USERINFO_RESPONSE_BYTES - body.len() {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    let claims: serde_json::Value = serde_json::from_slice(&body).ok()?;
    account_from_claims(&claims)
}

pub(super) async fn resolve_account_identity(
    credentials: &OAuthTokenResponse,
    metadata: &McpOAuthDiscovery,
    client: &McpHttpClient,
) -> Option<McpOAuthAccount> {
    let account = if let Some(id_token) = credentials
        .extra_fields()
        .0
        .get("id_token")
        .and_then(serde_json::Value::as_str)
        && let Some(claims) = decode_jwt_claims(id_token)
        && let Some(account) = account_from_claims(&claims)
    {
        account
    } else {
        if !credentials
            .token_type()
            .as_ref()
            .eq_ignore_ascii_case("bearer")
        {
            return None;
        }
        let endpoint = metadata.userinfo_endpoint.as_deref()?;
        userinfo_account(credentials.access_token().secret(), endpoint, client).await?
    };
    let fields = [Some(account.label.as_str()), account.workspace.as_deref()];
    let secrets = [
        Some(credentials.access_token().secret()),
        credentials.refresh_token().map(|token| token.secret()),
    ];
    for secret in secrets
        .into_iter()
        .flatten()
        .filter(|secret| !secret.is_empty())
    {
        if fields
            .into_iter()
            .flatten()
            .any(|field| field.contains(secret.as_str()))
        {
            return None;
        }
    }
    Some(account)
}

pub async fn revoke_stored_grant_for_server_with_auth_context(
    name: &str,
    server: &McpServerConfig,
    network_policy: Option<&NetworkPolicyDecider>,
    auth_context: Arc<dyn AuthContext>,
) -> McpOAuthRevocation {
    if !server_supports_oauth_login(server) || !plugin::accepts(name, server) {
        return McpOAuthRevocation::SkippedUnsupported;
    }
    let Some(url) = server.url.as_deref() else {
        return McpOAuthRevocation::SkippedUnsupported;
    };
    let tokens = match load_oauth_tokens_for_server(name, server) {
        Ok(Some(tokens)) => tokens,
        Ok(None) => return McpOAuthRevocation::SkippedNoGrant,
        Err(_) => return McpOAuthRevocation::Failed("stored grant could not be read".to_string()),
    };
    let client = match oauth_login_client(server, url, network_policy, auth_context.as_ref()) {
        Ok(client) => client,
        Err(_) => return McpOAuthRevocation::Failed("revocation client unavailable".to_string()),
    };
    let Some(stored_binding) = tokens.binding.as_ref() else {
        return McpOAuthRevocation::SkippedEndpointNotAllowed;
    };
    let http_client = Arc::new(RecordingOAuthHttpClient::new(client.clone()));
    let endpoint = if tokens.service_grant {
        if grants::validate_pins(&tokens, server).is_err() {
            return McpOAuthRevocation::SkippedEndpointNotAllowed;
        }
        match timeout(
            Duration::from_secs(5),
            grants::revalidate(&client, stored_binding),
        )
        .await
        {
            Ok(Ok(endpoint)) => endpoint,
            _ => return McpOAuthRevocation::SkippedEndpointNotAllowed,
        }
    } else {
        let discovery = match timeout(
            Duration::from_secs(5),
            prepare_authorization_manager(url, &http_client, GrantSource::Stored(stored_binding)),
        )
        .await
        {
            Ok(Ok((_, binding, discovery, _))) if *stored_binding == binding => discovery,
            Ok(Ok(_)) => return McpOAuthRevocation::SkippedEndpointNotAllowed,
            _ => return McpOAuthRevocation::SkippedUnsupported,
        };
        discovery.revocation_endpoint
    };
    let Some(endpoint) = endpoint.as_deref() else {
        return McpOAuthRevocation::SkippedUnsupported;
    };
    if !revocation_endpoint_allowed(endpoint) {
        return McpOAuthRevocation::SkippedEndpointNotAllowed;
    }
    let (token, hint) = if let Some(refresh) = tokens.token_response.0.refresh_token()
        && !refresh.secret().trim().is_empty()
    {
        (refresh.secret().to_string(), "refresh_token")
    } else {
        let access = tokens.token_response.0.access_token().secret().trim();
        if access.is_empty() {
            return McpOAuthRevocation::SkippedNoGrant;
        }
        (access.to_string(), "access_token")
    };
    let form = [
        ("token", token.as_str()),
        ("token_type_hint", hint),
        ("client_id", tokens.client_id.as_str()),
    ];
    let Ok(request) = client.post(endpoint).form(&form).build() else {
        return McpOAuthRevocation::SkippedEndpointNotAllowed;
    };
    match timeout(Duration::from_secs(5), client.execute(request, false)).await {
        Ok(Ok(response)) if response.status().is_success() => McpOAuthRevocation::Revoked,
        Ok(Ok(response)) => McpOAuthRevocation::Failed(format!(
            "revocation endpoint returned HTTP {}",
            response.status().as_u16()
        )),
        Ok(Err(_)) => McpOAuthRevocation::Failed("revocation request failed".to_string()),
        Err(_) => McpOAuthRevocation::Failed("revocation request timed out".to_string()),
    }
}

pub async fn begin_oauth_switch_for_server_with_auth_context(
    name: &str,
    server: &McpServerConfig,
    explicit_scopes: Option<Vec<String>>,
    intent: McpOAuthIntent,
    callback_port: Option<u16>,
    callback_url: Option<&str>,
    network_policy: Option<&NetworkPolicyDecider>,
    auth_context: Arc<dyn AuthContext>,
    on_grant_cleared: impl FnOnce(),
) -> Result<McpOAuthSwitchBegin> {
    plugin::check_login(name, server)?;
    if server.url.is_none() {
        bail!("OAuth login is only supported for URL-based MCP servers");
    }
    if server_has_manual_authorization(server) {
        bail!("MCP server '{name}' already has bearer/static Authorization configured");
    }
    let mut previous_grant_cleared = false;
    let mut previous_account = None;
    let mut revocation = McpOAuthRevocation::SkippedNoGrant;
    if intent.forces_account_choice() {
        previous_account = oauth_account_for_server(name, server);
        revocation = revoke_stored_grant_for_server_with_auth_context(
            name,
            server,
            network_policy,
            Arc::clone(&auth_context),
        )
        .await;
        previous_grant_cleared = delete_oauth_tokens_for_server(name, server)?;
        if previous_grant_cleared {
            on_grant_cleared();
        }
    }
    let login = begin_oauth_login_for_server_tool_with_intent(
        name,
        server,
        explicit_scopes,
        callback_port,
        callback_url,
        network_policy,
        auth_context,
        intent,
    )
    .await?;
    let prompt = login.prompt();
    Ok(McpOAuthSwitchBegin {
        login,
        prompt,
        previous_grant_cleared,
        previous_account,
        revocation,
    })
}

pub async fn perform_oauth_switch_for_server(
    name: &str,
    server: &McpServerConfig,
    explicit_scopes: Option<Vec<String>>,
    intent: McpOAuthIntent,
    callback_port: Option<u16>,
    callback_url: Option<&str>,
    network_policy: Option<&NetworkPolicyDecider>,
) -> Result<()> {
    perform_oauth_switch_for_server_with_auth_context(
        name,
        server,
        explicit_scopes,
        intent,
        callback_port,
        callback_url,
        network_policy,
        super::super::process_mcp_auth_context(),
    )
    .await
}

pub async fn perform_oauth_switch_for_server_with_auth_context(
    name: &str,
    server: &McpServerConfig,
    explicit_scopes: Option<Vec<String>>,
    intent: McpOAuthIntent,
    callback_port: Option<u16>,
    callback_url: Option<&str>,
    network_policy: Option<&NetworkPolicyDecider>,
    auth_context: Arc<dyn AuthContext>,
) -> Result<()> {
    let url = server
        .url
        .as_deref()
        .ok_or_else(|| anyhow!("OAuth login is only supported for URL-based MCP servers"))?;
    if server_has_manual_authorization(server) {
        bail!("MCP server '{name}' already has bearer/static Authorization configured");
    }
    let (_, resolved_scopes) = resolve_oauth_login(
        name,
        server,
        explicit_scopes,
        network_policy,
        Arc::clone(&auth_context),
    )
    .await?;
    if intent.forces_account_choice() {
        let _ = revoke_stored_grant_for_server_with_auth_context(
            name,
            server,
            network_policy,
            Arc::clone(&auth_context),
        )
        .await;
        delete_oauth_tokens_for_server(name, server)?;
    }
    perform_oauth_login_with_intent(
        name,
        url,
        oauth_login_client(server, url, network_policy, auth_context.as_ref())?,
        &resolved_scopes.scopes,
        server.oauth.as_ref(),
        server.oauth_resource.as_deref(),
        callback_port,
        callback_url,
        intent,
        None,
    )
    .await
}

#[cfg(test)]
mod tests;
