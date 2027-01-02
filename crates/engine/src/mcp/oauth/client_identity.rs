use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::Url;
use reqwest::header::{ACCEPT, HeaderMap};
use serde::Deserialize;

use super::super::{McpServerOAuthConfig, connector_catalog};
use super::{McpHttpClient, McpOAuthDiscovery, explicit_loopback_oauth_host};

pub(super) const HOSTED_CLIENT_METADATA_URL: &str = "https://codewhale.net/oauth/mcp-client.json";
const DOCUMENT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_DOCUMENT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CallbackUris {
    pub(super) shared: String,
    pub(super) per_server: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ClientChoice {
    pub(super) metadata_url: Option<String>,
    pub(super) redirect_uri: String,
}

#[derive(Debug, Deserialize)]
struct ClientDocument {
    client_id: String,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

#[derive(Debug)]
pub(super) struct UncheckedService;

impl std::fmt::Display for UncheckedService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "Codewhale has not checked this service for sign-in. It registers no client and does not promise to name itself in its response, so a response from another service could pass as its own",
        )
    }
}

impl std::error::Error for UncheckedService {}

pub(super) async fn choose_client(
    server_url: &str,
    issuer: &str,
    oauth: Option<&McpServerOAuthConfig>,
    discovery: &McpOAuthDiscovery,
    client: &McpHttpClient,
    callbacks: &CallbackUris,
) -> Result<ClientChoice, UncheckedService> {
    let setting = oauth
        .and_then(|oauth| oauth.client_metadata_url.as_deref())
        .map(str::trim);
    let configured = setting.filter(|url| !url.is_empty() && *url != HOSTED_CLIENT_METADATA_URL);
    let unshared = ClientChoice {
        metadata_url: configured.map(str::to_owned),
        redirect_uri: callbacks.per_server.clone(),
    };
    let preregistered = oauth.is_some_and(|oauth| oauth.client_id.is_some());
    if preregistered || setting == Some("") || !discovery.client_id_metadata_documents {
        return Ok(unshared);
    }
    if !discovery.issuer_in_response {
        if discovery.dynamic_registration {
            return Ok(unshared);
        }
        if !connector_catalog::allows_shared_client(server_url, issuer).await {
            return configured.map(|_| unshared).ok_or(UncheckedService);
        }
    }
    let url = configured.unwrap_or(HOSTED_CLIENT_METADATA_URL);
    let reason = match read_document(client, url).await {
        Ok(document) if lists_callback(&document.redirect_uris, &callbacks.shared) => {
            return Ok(ClientChoice {
                metadata_url: Some(url.to_owned()),
                redirect_uri: callbacks.shared.clone(),
            });
        }
        Ok(_) => "it does not list this callback address".to_owned(),
        Err(error) => format!("{error:#}"),
    };
    tracing::warn!(target: "mcp::oauth", document = url, reason,
        "OAuth client document is not usable for this sign-in");
    Ok(unshared)
}

pub(super) fn refused_client_hint(
    authorization_url: &str,
    discovery: &McpOAuthDiscovery,
) -> &'static str {
    let hosted = Url::parse(authorization_url).is_ok_and(|url| {
        url.query_pairs()
            .any(|(name, value)| name == "client_id" && value == HOSTED_CLIENT_METADATA_URL)
    });
    if hosted && discovery.dynamic_registration {
        " If the service's page said it does not recognize this client, set `oauth.client_metadata_url` to an empty string for this server and sign in again; Codewhale then registers a client there."
    } else {
        ""
    }
}

async fn read_document(client: &McpHttpClient, url: &str) -> Result<ClientDocument> {
    #[cfg(test)]
    if let Ok(fixture) = DOCUMENT_FIXTURE.try_with(Clone::clone) {
        return parse_document(
            url,
            fixture
                .context("fixture document is not served")?
                .as_bytes(),
        );
    }
    let client = client.clone().with_default_headers(HeaderMap::new());
    let mut request = client.get(url).header(ACCEPT, "application/json").build()?;
    *request.timeout_mut() = Some(DOCUMENT_TIMEOUT);
    let mut response = client.execute(request, false).await?;
    anyhow::ensure!(
        response.status() == reqwest::StatusCode::OK,
        "HTTP {}",
        response.status()
    );
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            body.len() + chunk.len() <= MAX_DOCUMENT_BYTES,
            "it is larger than {MAX_DOCUMENT_BYTES} bytes"
        );
        body.extend_from_slice(&chunk);
    }
    parse_document(url, &body)
}

fn parse_document(url: &str, body: &[u8]) -> Result<ClientDocument> {
    let document: ClientDocument =
        serde_json::from_slice(body).context("it is not a client metadata document")?;
    anyhow::ensure!(
        document.client_id == url,
        "its client_id does not match its own address"
    );
    Ok(document)
}

fn lists_callback(listed: &[String], callback: &str) -> bool {
    let Ok(wanted) = Url::parse(callback) else {
        return false;
    };
    listed.iter().any(|entry| {
        entry == callback
            || Url::parse(entry).is_ok_and(|entry| {
                explicit_loopback_oauth_host(&entry)
                    && entry.scheme() == wanted.scheme()
                    && entry.host_str() == wanted.host_str()
                    && entry.path() == wanted.path()
                    && entry.query() == wanted.query()
                    && (entry.port().is_none() || entry.port() == wanted.port())
            })
    })
}

#[cfg(test)]
tokio::task_local! {
    pub(super) static DOCUMENT_FIXTURE: Option<String>;
}

#[cfg(test)]
mod tests;
