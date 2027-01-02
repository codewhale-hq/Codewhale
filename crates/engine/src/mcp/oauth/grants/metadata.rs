use super::*;

#[derive(Deserialize)]
pub(super) struct Server {
    issuer: String,
    pub(super) token_endpoint: String,
    pub(super) revocation_endpoint: Option<String>,
    #[serde(flatten)]
    pub(super) additional_fields: HashMap<String, Value>,
}

#[derive(Deserialize)]
struct ProtectedResource {
    resource: String,
    authorization_servers: Vec<String>,
}

async fn document<T: serde::de::DeserializeOwned>(
    client: &McpHttpClient,
    candidates: &[String],
) -> Result<T> {
    for location in candidates {
        anyhow::ensure!(
            oauth_endpoint_allowed(location),
            "Invalid MCP metadata location"
        );
        let request = client
            .get(location)
            .header("accept", "application/json")
            .build()?;
        let response = client.execute(request, false).await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        anyhow::ensure!(
            response.status().is_success(),
            "MCP metadata unavailable (HTTP {})",
            response.status().as_u16()
        );
        return serde_json::from_slice(&requests::read_body(response).await?)
            .map_err(|_| anyhow!("Invalid MCP metadata document"));
    }
    bail!("MCP metadata not found")
}

fn locations(base: &Url, kind: &str) -> Vec<String> {
    let root = format!("{}/.well-known/{kind}", base.origin().ascii_serialization());
    let mut result = Vec::new();
    if base.path() != "/" {
        result.push(format!("{root}{}", base.path()));
    }
    if kind == "oauth-protected-resource" || result.is_empty() {
        result.push(root)
    }
    result
}

pub(super) async fn discover(client: &McpHttpClient, binding: &McpOAuthBinding) -> Result<Server> {
    let base = Url::parse(&binding.resource)?;
    let issuer = Url::parse(&binding.issuer)?;
    anyhow::ensure!(
        oauth_endpoint_allowed(&binding.resource)
            && oauth_endpoint_allowed(&binding.issuer)
            && issuer.query().is_none(),
        "Invalid MCP grant binding"
    );
    let candidates = if let Some(path) = binding.resource_metadata_path.as_deref() {
        authorization::stored_metadata_challenge(&binding.resource, Some(path))?;
        vec![base.join(path)?.to_string()]
    } else {
        locations(&base, "oauth-protected-resource")
    };
    let resource: ProtectedResource = document(client, &candidates).await?;
    anyhow::ensure!(
        resource.resource == binding.resource
            && resource.authorization_servers.contains(&binding.issuer),
        "MCP grant issuer or resource changed. Sign in again."
    );
    let mut candidates = locations(&issuer, "oauth-authorization-server");
    candidates.extend(locations(&issuer, "openid-configuration"));
    if issuer.path() != "/" {
        candidates.push(format!(
            "{}/.well-known/openid-configuration",
            binding.issuer.trim_end_matches('/')
        ));
    }
    let server: Server = document(client, &candidates).await?;
    anyhow::ensure!(
        server.issuer == binding.issuer,
        "MCP grant issuer does not match its metadata"
    );
    endpoint(&binding.issuer, &server.token_endpoint)?;
    Ok(server)
}
