use super::*;

// Some resource servers announce a tenant-specific metadata location only
// on their 401 response to an MCP POST. Retain just the reusable path so a
// later load, refresh or revocation needs only the SDK's discovery GETs.
fn reusable_metadata_path<'a>(base: &Url, metadata: &'a Url) -> Option<&'a str> {
    let path = metadata.path();
    (base.origin() == metadata.origin()
        && metadata.username().is_empty()
        && metadata.password().is_none()
        && metadata.query().is_none()
        && metadata.fragment().is_none()
        && path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= 2048)
        .then_some(path)
}

pub(super) fn stored_metadata_challenge(url: &str, path: Option<&str>) -> Result<Option<String>> {
    let Some(path) = path else { return Ok(None) };
    let base = Url::parse(url)?;
    let location = base
        .join(path)
        .ok()
        .filter(|location| reusable_metadata_path(&base, location) == Some(path))
        .context("Invalid stored MCP resource metadata path")?;
    Ok(Some(format!(r#"Bearer resource_metadata="{location}""#)))
}

pub(super) async fn resolve_metadata(
    manager: &AuthorizationManager,
    url: &str,
    client: &McpHttpClient,
) -> Result<(
    rmcp::transport::auth::AuthorizationMetadataResolution,
    Option<String>,
)> {
    let challenge = login_challenge(url, client).await?;
    let resolution = manager
        .resolve_metadata_from_challenge(challenge.as_deref())
        .await?;
    let path = login_metadata_path(url, challenge.as_deref())?;
    Ok((resolution, path))
}

pub(super) async fn login_challenge(url: &str, client: &McpHttpClient) -> Result<Option<String>> {
    let request = super::super::headers::with_default_mcp_http_headers(
        client
            .post(url)
            .header("mcp-method", "server/discover")
            .header(
                "mcp-protocol-version",
                super::super::MCP_MODERN_PROTOCOL_VERSION,
            )
            .body(serde_json::to_vec(&serde_json::json!({
                "jsonrpc": "2.0", "id": "oauth-discovery", "method": "server/discover",
                "params": { "_meta": crate::extension_host::mcp::modern_metadata() }
            }))?),
        true,
    )
    .build()?;
    let response =
        match tokio::time::timeout(Duration::from_secs(2), client.execute(request, false)).await {
            Ok(Ok(response)) => response,
            Ok(Err(error))
                if !error.downcast_ref::<reqwest::Error>().is_some_and(|error| {
                    error.is_timeout() || error.is_request() || error.is_body()
                }) =>
            {
                return Err(error);
            }
            _ => return Ok(None),
        };
    let challenge = (response.status() == reqwest::StatusCode::UNAUTHORIZED)
        .then(|| {
            response
                .headers()
                .get_all(reqwest::header::WWW_AUTHENTICATE)
                .iter()
                .filter_map(|v| v.to_str().ok())
                .find_map(|v| {
                    if v.split_ascii_whitespace()
                        .next()
                        .is_some_and(|s| s.eq_ignore_ascii_case("bearer"))
                    {
                        Some(v.to_owned())
                    } else {
                        proof::dpop_challenge(v)
                    }
                })
        })
        .flatten();
    drop(response);
    Ok(challenge)
}

pub(super) fn login_metadata_path(url: &str, challenge: Option<&str>) -> Result<Option<String>> {
    let base = Url::parse(url)?;
    Ok(challenge
        .and_then(|value| {
            rmcp::transport::auth::WWWAuthenticateParams::parse(value, &base).resource_metadata_url
        })
        .and_then(|metadata| reusable_metadata_path(&base, &metadata).map(str::to_owned)))
}

pub(crate) fn scope_challenge(headers: &HeaderMap, url: &Url) -> Option<String> {
    let mut values = headers.get_all(reqwest::header::WWW_AUTHENTICATE).iter();
    let value = values.next()?.to_str().ok()?;
    let normalized = proof::dpop_challenge(value);
    let value = normalized.as_deref().unwrap_or(value);
    if values.next().is_some()
        || value.len() > 4096
        || !value
            .split_ascii_whitespace()
            .next()?
            .eq_ignore_ascii_case("Bearer")
    {
        return None;
    }
    let challenge = rmcp::transport::auth::WWWAuthenticateParams::parse(value, url);
    if !challenge.is_insufficient_scope() {
        return None;
    }
    let scope = challenge.scope?;
    if scope.len() > 512
        || !scope.split(' ').all(|s| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:-/".contains(&b))
        })
    {
        return None;
    }
    Some(format!(
        "MCP requires additional OAuth scopes [{scope}]. Review the requested scopes before signing in again. Use --scope to include existing and approved additional access."
    ))
}

pub async fn login_with_client_secret(
    name: &str,
    server: &McpServerConfig,
    explicit_scopes: Option<Vec<String>>,
    callback_port: Option<u16>,
    callback_url: Option<&str>,
    network_policy: Option<&NetworkPolicyDecider>,
    client_secret: &str,
) -> Result<()> {
    anyhow::ensure!(
        server.reviewed_plugin.is_none()
            && !server.runtime_added
            && server.oauth_client_id().is_some()
            && server.oauth.as_ref().is_some_and(|o| o.issuer.is_some())
            && !client_secret.is_empty()
            && !client_secret.contains(char::is_control),
        "A client secret requires a locally configured MCP client ID and issuer"
    );
    let auth_context = super::super::process_mcp_auth_context();
    let (url, scopes) = resolve_oauth_login(
        name,
        server,
        explicit_scopes,
        network_policy,
        Arc::clone(&auth_context),
    )
    .await?;
    let flow = OauthLoginFlow::new(
        name,
        &url,
        oauth_login_client(server, &url, network_policy, auth_context.as_ref())?,
        &scopes.scopes,
        server.oauth.as_ref(),
        server.oauth_resource.as_deref(),
        callback_port,
        callback_url,
        McpOAuthIntent::Login,
        None,
        Some(client_secret),
    )
    .await?;
    println!("{}", flow.auth_url);
    flow.finish_with_announce(OAuthLoginAnnounce::Tool {
        open_browser: false,
    })
    .await
}

pub(super) async fn start_authorization(
    server_url: &str,
    client: McpHttpClient,
    scopes: &[&str],
    callbacks: &CallbackUris,
    oauth: Option<&super::super::McpServerOAuthConfig>,
    oauth_resource: Option<&str>,
    client_secret: Option<&str>,
) -> Result<StartedAuthorization> {
    let http_client = Arc::new(RecordingOAuthHttpClient::new(client.clone()));
    let registered_issuer = client_secret
        .map(|_| {
            oauth
                .and_then(|o| o.issuer.as_deref())
                .context("Missing registered MCP issuer")
        })
        .transpose()?;
    let (mut manager, binding, discovery, metadata) = prepare_authorization_manager(
        server_url,
        &http_client,
        GrantSource::Login { registered_issuer },
    )
    .await?;
    if let Some(resource) = oauth_resource {
        anyhow::ensure!(
            resource == binding.resource,
            "Configured MCP OAuth resource differs from the discovered resource"
        );
    }
    let proof_key = if metadata
        .additional_fields
        .get("dpop_signing_alg_values_supported")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|list| list.iter().any(|v| v == "ES256"))
    {
        Some(proof::Proof::bind(
            &http_client.proof,
            &metadata.token_endpoint,
            None,
        )?)
    } else {
        None
    };
    let callback_states = InMemoryStateStore::new();
    manager.set_state_store(callback_states.clone());
    if let Some(issuer) = oauth.and_then(|oauth| oauth.issuer.as_deref()) {
        anyhow::ensure!(
            issuer == binding.issuer,
            "Configured MCP OAuth issuer does not match the discovered authorization server"
        );
    }
    if let Some(client_id) = oauth.and_then(|oauth| oauth.client_id.as_deref()) {
        anyhow::ensure!(
            !client_id.trim().is_empty(),
            "MCP OAuth client_id must not be empty"
        );
        anyhow::ensure!(
            oauth.and_then(|oauth| oauth.issuer.as_deref()).is_some(),
            "Pre-registered MCP OAuth clients require oauth.issuer matching the registration authority"
        );
    }
    if let Some(metadata_url) = oauth
        .and_then(|oauth| oauth.client_metadata_url.as_deref())
        .filter(|url| !url.trim().is_empty())
    {
        let url = Url::parse(metadata_url).context("invalid MCP OAuth client metadata URL")?;
        anyhow::ensure!(
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.path() != "/"
                && !url.path().is_empty()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none(),
            "MCP OAuth client metadata URL must be an HTTPS URL with a non-root path and no credentials or fragment"
        );
    }
    let choice = client_identity::choose_client(
        server_url,
        &binding.issuer,
        oauth,
        &discovery,
        &client,
        callbacks,
    )
    .await?;
    let mut attempt_scopes: Vec<String> = scopes.iter().map(|scope| (*scope).to_string()).collect();
    for retried in [false, true] {
        let mut request = AuthorizationRequest::new(choice.redirect_uri.as_str())
            .with_initial_scope_selection()
            .with_scopes(attempt_scopes.iter().map(String::as_str))
            .with_client_name("Codewhale")
            .with_application_type("native");
        if let Some(client_id) = oauth.and_then(|oauth| oauth.client_id.as_deref()) {
            request = request.with_preregistered_client(client_id);
            if let Some(secret) = client_secret {
                request = request.with_client_secret(secret);
            }
        }
        if let Some(metadata_url) = choice.metadata_url.as_deref() {
            request = request.with_client_metadata_url(metadata_url);
        }
        match AuthorizationSession::new(manager, request).await {
            Ok(session) => {
                return Ok(StartedAuthorization {
                    proof_key,
                    state: OAuthState::Session(session),
                    binding,
                    discovery,
                    callback_states,
                    redirect_uri: choice.redirect_uri,
                });
            }
            Err((returned, error)) => {
                manager = returned;
                if retried || attempt_scopes.is_empty() {
                    return Err(error.into());
                }
                let Some(narrowed) =
                    scopes_after_registration_rejection(&attempt_scopes, &error.to_string())
                else {
                    return Err(error.into());
                };
                tracing::warn!(target: "mcp::oauth", server_url,
                    dropped = attempt_scopes.len() - narrowed.len(),
                    "OAuth client registration rejected part of the requested scope list; retrying with the accepted scopes");
                attempt_scopes = narrowed;
            }
        }
    }
    unreachable!("registration retry loop returns on success or error")
}
