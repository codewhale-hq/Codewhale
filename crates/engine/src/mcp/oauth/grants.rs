use super::*;
mod metadata;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

const JWT_BEARER: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";
const ID_JAG: &str = "urn:ietf:params:oauth:token-type:id-jag";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    issuer: String,
    resource: String,
    client_id: String,
    credentials: Credentials,
}

#[derive(Deserialize)]
#[serde(tag = "grant", rename_all = "snake_case", deny_unknown_fields)]
enum Credentials {
    ClientSecretBasic {
        client_secret: String,
    },
    PrivateKeyJwt {
        private_key_pem: String,
        key_id: Option<String>,
    },
    Workload {
        assertion: String,
    },
    Enterprise {
        client_secret: String,
        idp_issuer: String,
        idp_token_endpoint: String,
        idp_client_id: String,
        id_token: String,
    },
}

fn validate(value: &str) -> Result<()> {
    anyhow::ensure!(
        !value.trim().is_empty() && !value.contains(char::is_control),
        "Invalid MCP grant value"
    );
    Ok(())
}

fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn basic(id: &str, secret: &str) -> Result<HeaderValue> {
    validate(id)?;
    validate(secret)?;
    let pair = format!("{}:{}", encode(id), encode(secret));
    let mut value = HeaderValue::from_str(&format!("Basic {}", STANDARD.encode(pair)))?;
    value.set_sensitive(true);
    Ok(value)
}

fn endpoint(issuer: &str, endpoint: &str) -> Result<()> {
    anyhow::ensure!(
        oauth_endpoint_allowed(issuer)
            && oauth_endpoint_allowed(endpoint)
            && Url::parse(issuer)?.query().is_none()
            && Url::parse(issuer)?.origin() == Url::parse(endpoint)?.origin(),
        "MCP grant endpoint must belong to its configured issuer"
    );
    Ok(())
}

/// The only server-supplied codes repeated in an error. Anything else is
/// reported as `grant_refused`, so a server cannot put its own text there.
const REPORTED_REFUSALS: [&str; 10] = [
    "invalid_grant",
    "invalid_scope",
    "unauthorized_client",
    "invalid_client",
    "invalid_request",
    "unsupported_grant_type",
    "access_denied",
    "invalid_target",
    "temporarily_unavailable",
    "invalid_resource",
];

async fn exchange(
    client: &McpHttpClient,
    url: &str,
    form: &[(&str, &str)],
    auth: Option<HeaderValue>,
) -> Result<Value> {
    let mut request = client.post(url).form(form);
    if let Some(value) = auth {
        request = request.header(reqwest::header::AUTHORIZATION, value);
    }
    let request = request
        .build()
        .map_err(|_| anyhow!("Invalid MCP grant request"))?;
    let response = client
        .execute(request, false)
        .await
        .map_err(|_| anyhow!("MCP grant request could not be sent"))?;
    let status = response.status();
    let body = requests::read_body(response)
        .await
        .map_err(|_| anyhow!("MCP grant response could not be read"))?;
    let value = serde_json::from_slice::<Value>(&body)
        .map_err(|_| anyhow!("Invalid MCP grant response (HTTP {})", status.as_u16()))?;
    if !status.is_success() || value.get("error").is_some() {
        let code = value["error"]
            .as_str()
            .filter(|code| REPORTED_REFUSALS.contains(code))
            .unwrap_or("grant_refused");
        bail!("MCP OAuth grant refused ({code}, HTTP {})", status.as_u16());
    }
    Ok(value)
}

impl Login {
    fn validate_for(&self, server: &McpServerConfig) -> Result<()> {
        validate(&self.client_id)?;
        anyhow::ensure!(
            server.reviewed_plugin.is_none()
                && !server.runtime_added
                && server.command.is_none()
                && server.url.as_deref() == Some(&self.resource)
                && server
                    .oauth_resource
                    .as_ref()
                    .is_none_or(|r| r == &self.resource)
                && server.oauth_client_id() == Some(self.client_id.as_str())
                && server.oauth.as_ref().and_then(|o| o.issuer.as_ref()) == Some(&self.issuer)
                && !server_has_manual_authorization(server)
                && oauth_endpoint_allowed(&self.resource)
                && oauth_endpoint_allowed(&self.issuer),
            "MCP grant requires the matching locally configured URL, client ID and issuer"
        );
        Ok(())
    }

    async fn redeem(
        &self,
        client: &McpHttpClient,
        metadata: &metadata::Server,
        scope: &str,
    ) -> Result<OAuthTokenResponse> {
        let url = &metadata.token_endpoint;
        endpoint(&self.issuer, url)?;
        let (grant, method) = match self.credentials {
            Credentials::ClientSecretBasic { .. } => ("client_credentials", "client_secret_basic"),
            Credentials::PrivateKeyJwt { .. } => ("client_credentials", "private_key_jwt"),
            Credentials::Workload { .. } => (JWT_BEARER, "none"),
            Credentials::Enterprise { .. } => (JWT_BEARER, "client_secret_basic"),
        };
        let supports = |key: &str, entry: &str| {
            metadata
                .additional_fields
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(|items| items.iter().any(|i| i == entry))
        };
        anyhow::ensure!(
            supports("grant_types_supported", grant)
                && (supports("token_endpoint_auth_methods_supported", method)
                    || (method == "client_secret_basic"
                        && !metadata
                            .additional_fields
                            .contains_key("token_endpoint_auth_methods_supported"))),
            "MCP authorization server did not advertise this grant and authentication method"
        );
        let mut form: Vec<(&str, &str)> = vec![("grant_type", grant), ("resource", &self.resource)];
        if !scope.is_empty() {
            form.push(("scope", scope));
        }
        let assertion;
        let auth = match &self.credentials {
            Credentials::ClientSecretBasic { client_secret } => {
                Some(basic(&self.client_id, client_secret)?)
            }
            Credentials::PrivateKeyJwt {
                private_key_pem,
                key_id,
            } => {
                anyhow::ensure!(
                    !metadata
                        .additional_fields
                        .contains_key("token_endpoint_auth_signing_alg_values_supported")
                        || supports("token_endpoint_auth_signing_alg_values_supported", "ES256"),
                    "MCP issuer does not accept ES256 client assertions"
                );
                assertion = proof::assertion(
                    private_key_pem,
                    &self.client_id,
                    &self.issuer,
                    key_id.as_deref(),
                )?;
                form.extend([
                    (
                        "client_assertion_type",
                        "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
                    ),
                    ("client_assertion", assertion.as_str()),
                    ("client_id", self.client_id.as_str()),
                ]);
                None
            }
            Credentials::Workload { assertion } => {
                validate(assertion)?;
                form.extend([
                    ("assertion", assertion.as_str()),
                    ("client_id", self.client_id.as_str()),
                ]);
                None
            }
            Credentials::Enterprise {
                client_secret,
                idp_issuer,
                idp_token_endpoint,
                idp_client_id,
                id_token,
            } => {
                endpoint(idp_issuer, idp_token_endpoint)?;
                let auth = basic(&self.client_id, client_secret)?;
                validate(idp_client_id)?;
                validate(id_token)?;
                let mut token_exchange: Vec<(&str, &str)> = vec![
                    (
                        "grant_type",
                        "urn:ietf:params:oauth:grant-type:token-exchange",
                    ),
                    ("client_id", idp_client_id),
                    ("subject_token", id_token),
                    (
                        "subject_token_type",
                        "urn:ietf:params:oauth:token-type:id_token",
                    ),
                    ("requested_token_type", ID_JAG),
                    ("resource", &self.resource),
                    ("audience", &self.issuer),
                ];
                if !scope.is_empty() {
                    token_exchange.push(("scope", scope));
                }
                let grant = exchange(client, idp_token_endpoint, &token_exchange, None).await?;
                anyhow::ensure!(
                    grant["issued_token_type"] == ID_JAG,
                    "Identity provider did not issue an ID-JAG"
                );
                assertion = grant["access_token"]
                    .as_str()
                    .context("Identity provider omitted the ID-JAG")?
                    .to_owned();
                validate(&assertion)?;
                form.push(("assertion", assertion.as_str()));
                Some(auth)
            }
        };
        let mut response = exchange(client, url, &form, auth).await?;
        response
            .as_object_mut()
            .context("Invalid MCP token response")?
            .retain(|key, _| {
                matches!(
                    key.as_str(),
                    "access_token" | "token_type" | "expires_in" | "scope"
                )
            });
        let credentials: OAuthTokenResponse =
            serde_json::from_value(response).map_err(|_| anyhow!("Invalid MCP token response"))?;
        validate(credentials.access_token().secret())?;
        proof::check_binding(&credentials, None)?;
        anyhow::ensure!(
            !credentials.expires_in().is_some_and(|d| d.is_zero()),
            "MCP grant already expired"
        );
        Ok(credentials)
    }
}

pub async fn login_with_grant(
    name: &str,
    server: &McpServerConfig,
    scopes: Option<Vec<String>>,
    policy: Option<&NetworkPolicyDecider>,
    input: &str,
) -> Result<()> {
    anyhow::ensure!(input.len() <= 65536, "MCP grant input too large");
    let login: Login =
        serde_json::from_str(input).map_err(|_| anyhow!("Invalid MCP grant JSON"))?;
    login.validate_for(server)?;
    plugin::check_login(name, server)?;
    let client = oauth_http_client(server, &login.resource, policy)?;
    let challenge = authorization::login_challenge(&login.resource, &client).await?;
    let binding = McpOAuthBinding {
        resource: login.resource.clone(),
        issuer: login.issuer.clone(),
        resource_metadata_path: authorization::login_metadata_path(
            &login.resource,
            challenge.as_deref(),
        )?,
    };
    let metadata = metadata::discover(&client, &binding).await?;
    let scopes = scopes.as_deref().unwrap_or(&server.scopes);
    anyhow::ensure!(
        scopes.iter().all(|s| !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_graphic() && !matches!(c, b'"' | b'\\'))),
        "Invalid MCP scope"
    );
    let credentials = login.redeem(&client, &metadata, &scopes.join(" ")).await?;
    save_oauth_tokens(&StoredMcpOAuthTokens {
        server_name: name.to_owned(),
        url: login.resource,
        client_id: login.client_id,
        binding: Some(binding),
        service_grant: true,
        proof_key: None,
        expires_at: compute_expires_at_millis(&credentials),
        token_response: WrappedOAuthTokenResponse(credentials),
        account: None,
        sign_in: uuid::Uuid::new_v4().as_u128() as u64,
    })
}

pub(super) async fn revalidate(
    client: &McpHttpClient,
    binding: &McpOAuthBinding,
) -> Result<Option<String>> {
    let server = metadata::discover(client, binding).await?;
    Ok(server
        .revocation_endpoint
        .filter(|url| endpoint(&binding.issuer, url).is_ok()))
}

pub(super) fn validate_pins(tokens: &StoredMcpOAuthTokens, server: &McpServerConfig) -> Result<()> {
    let issuer = server
        .oauth
        .as_ref()
        .and_then(|o| o.issuer.as_deref())
        .context("MCP service issuer no longer configured")?;
    anyhow::ensure!(
        server.reviewed_plugin.is_none()
            && !server.runtime_added
            && server.command.is_none()
            && !server_has_manual_authorization(server)
            && tokens.proof_key.is_none()
            && tokens.token_response.0.refresh_token().is_none()
            && server.oauth_client_id() == Some(tokens.client_id.as_str())
            && tokens
                .binding
                .as_ref()
                .is_some_and(|b| b.issuer == issuer && b.resource == tokens.url)
            && server.url.as_ref() == Some(&tokens.url)
            && server
                .oauth_resource
                .as_ref()
                .is_none_or(|r| r == &tokens.url),
        "MCP service registration changed. Sign in again."
    );
    proof::check_binding(&tokens.token_response.0, None)
}

pub(super) async fn stored_header(runtime: &McpOAuthRuntime) -> Result<Option<String>> {
    let inner = &runtime.inner;
    let name = inner.server_name.clone();
    let url = inner.url.clone();
    let current = tokio::task::spawn_blocking(move || load_oauth_tokens(&name, &url))
        .await??
        .context("MCP service grant removed. Sign in again with --grant-stdin.")?;
    let held = inner.last_tokens.lock().await;
    anyhow::ensure!(
        held.as_ref() == Some(&current) && oauth_tokens_are_usable(&current),
        "MCP service grant expired or changed. Sign in again with --grant-stdin."
    );
    Ok(Some(format!(
        "Bearer {}",
        current.token_response.0.access_token().secret()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn service_and_workload_require_matching_registration_and_advertised_grants() -> Result<()>
    {
        let issuer = MockServer::start().await;
        let other = MockServer::start().await;
        let base = issuer.uri();
        let url = format!("{base}/mcp");
        let server: McpServerConfig = serde_json::from_value(json!({
            "url": url, "oauth": {"issuer": base, "client_id": "books"}
        }))?;
        let client = oauth_http_client(&server, &url, None)?;
        let metadata: metadata::Server = serde_json::from_value(json!({
            "issuer": base, "token_endpoint": format!("{base}/token"),
            "grant_types_supported": ["client_credentials", JWT_BEARER],
            "token_endpoint_auth_methods_supported": ["client_secret_basic", "none"]
        }))?;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "fixture", "token_type": "Bearer", "expires_in": 120,
                "refresh_token": "unused"
            })))
            .expect(2)
            .mount(&issuer)
            .await;
        for credentials in [
            json!({"grant":"client_secret_basic", "client_secret":"fixture"}),
            json!({"grant":"workload", "assertion":"fixture-workload"}),
        ] {
            let mut login: Login = serde_json::from_value(json!({
                "issuer": base, "resource": url, "client_id": "books", "credentials": credentials
            }))?;
            login.validate_for(&server)?;
            let mut changed = server.clone();
            changed.runtime_added = true;
            assert!(login.validate_for(&changed).is_err());
            login.client_id.push('2');
            assert!(login.validate_for(&server).is_err());
            login.client_id.pop();
            login.issuer.push('/');
            assert!(login.validate_for(&server).is_err());
            login.issuer.pop();
            login.resource.push('/');
            assert!(login.validate_for(&server).is_err());
            login.resource.pop();
            let mut denied: metadata::Server = serde_json::from_value(json!({
                "issuer": base, "token_endpoint": metadata.token_endpoint
            }))?;
            assert!(login.redeem(&client, &denied, "").await.is_err());
            denied
                .additional_fields
                .clone_from(&metadata.additional_fields);
            denied.token_endpoint = format!("{}/token", other.uri());
            assert!(login.redeem(&client, &denied, "").await.is_err());
            let issued = login.redeem(&client, &metadata, "books.read").await?;
            assert_eq!(issued.expires_in(), Some(Duration::from_secs(120)));
            assert!(issued.refresh_token().is_none());
        }
        assert!(
            other
                .received_requests()
                .await
                .context("other issuer")?
                .is_empty()
        );
        let requests = issuer
            .received_requests()
            .await
            .context("recorded grants")?;
        assert_eq!(requests.len(), 2);
        for (index, request) in requests.iter().enumerate() {
            let params: HashMap<_, _> = url::form_urlencoded::parse(&request.body).collect();
            assert_eq!(params["resource"], url);
            assert_eq!(params["scope"], "books.read");
            assert_eq!(request.headers.contains_key("authorization"), index == 0);
            if index == 0 {
                assert_eq!(params["grant_type"], "client_credentials");
                assert!(!params.contains_key("client_secret"));
            } else {
                assert_eq!(params["grant_type"], JWT_BEARER);
                assert_eq!(params["client_id"], "books");
                assert_eq!(params["assertion"], "fixture-workload");
            }
        }
        Ok(())
    }
}
