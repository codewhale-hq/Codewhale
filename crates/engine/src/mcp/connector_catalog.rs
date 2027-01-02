use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, NaiveDate, Utc};
use codewhale_mcp::config::McpServerConfig;
use codewhale_net::network_policy::{NetworkPolicy, NetworkPolicyDecider};
use codewhale_runtime::config::Config;
use codewhale_sanitize::sanitize::hidden_chars;
use codewhale_util::utils::write_atomic;
use reqwest::{StatusCode, Url, header};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::http_client::{McpHttpClient, explicit_local_target, explicit_loopback_target};
use crate::profile_constitution::runtime_account_api_base;

const BUNDLED: &str = include_str!("../../assets/connector-catalog.json");
const SCHEMA: u32 = 1;
const SERVICE_PATH: &str = "/api/connectors/catalog";
const CACHE_FILE: &str = "connectors.json";
const USER_AGENT: &str = concat!("CodeWhale/", env!("CARGO_PKG_VERSION"), " (+connectors)");
const MAX_DOCUMENT_BYTES: usize = 4 * 1024 * 1024;
const REFRESH_AFTER_SECS: i64 = 60 * 60;
const RETRY_AFTER: Duration = Duration::from_secs(5 * 60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REFRESH_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectorAuth {
    None,
    Oauth,
    Bearer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectorStatus {
    Qualified,
    NeedsSignIn,
    NeedsRead,
    Documented,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogTokenHeader {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogToken {
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<CatalogTokenHeader>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogConnection {
    pub id: String,
    pub name: String,
    pub url: String,
    pub auth: ConnectorAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<CatalogToken>,
    pub status: ConnectorStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
    pub category: String,
    pub summary: String,
    pub docs: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enabled_tools: Vec<String>,
    #[serde(default)]
    pub featured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenSetting {
    pub key: String,
    pub label: Option<String>,
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogAdd {
    Added(String),
    AlreadyPresent(String),
}

impl CatalogConnection {
    #[must_use]
    pub fn checked_on(&self) -> Option<NaiveDate> {
        self.checked_at
            .filter(|_| self.status == ConnectorStatus::Qualified)
            .map(|at| at.date_naive())
    }

    #[must_use]
    pub fn token_settings(&self) -> Vec<TokenSetting> {
        if self.auth != ConnectorAuth::Bearer {
            return Vec::new();
        }
        let headers = self
            .token
            .as_ref()
            .map_or(&[][..], |token| token.headers.as_slice());
        let is_bearer = |header: &CatalogTokenHeader| {
            header.name.eq_ignore_ascii_case("authorization")
                && header
                    .scheme
                    .as_deref()
                    .is_some_and(|scheme| scheme.eq_ignore_ascii_case("bearer"))
        };
        if headers.is_empty() || matches!(headers, [only] if is_bearer(only)) {
            return vec![TokenSetting {
                key: "bearer_token_env_var".to_owned(),
                label: None,
                prefix: None,
            }];
        }
        headers
            .iter()
            .map(|header| TokenSetting {
                key: format!("env_headers.{}", header.name),
                label: header.label.clone(),
                prefix: header.scheme.as_ref().map(|scheme| format!("{scheme} ")),
            })
            .collect()
    }

    pub fn server_config(&self) -> Result<McpServerConfig> {
        Ok(serde_json::from_value(serde_json::json!({
            "url": self.url,
            "enabled_tools": self.enabled_tools,
        }))?)
    }

    pub fn add_to(
        &self,
        config_path: &Path,
        name: Option<&str>,
        server: McpServerConfig,
    ) -> Result<CatalogAdd> {
        let target = name.unwrap_or(&self.id).to_owned();
        let is_this = |server: &McpServerConfig| {
            server.command.is_none()
                && server
                    .url
                    .as_deref()
                    .is_some_and(|url| same_address(url, &self.url))
        };
        super::mutate_config(config_path, None, |config| {
            let present = match config.servers.get(&target) {
                Some(server) if is_this(server) => Some(&target),
                Some(_) => bail!(
                    "MCP server '{target}' already exists with another address. To add {} beside it, choose a name: `codewhale mcp add <name> --from-catalog {}`",
                    self.name,
                    self.id
                ),
                None if name.is_none() => config
                    .servers
                    .iter()
                    .filter(|(_, server)| is_this(server))
                    .map(|(name, _)| name)
                    .min(),
                None => None,
            };
            if let Some(present) = present {
                return Ok(CatalogAdd::AlreadyPresent(present.clone()));
            }
            config.servers.insert(target.clone(), server);
            Ok(CatalogAdd::Added(target))
        })
        .map(|(outcome, _)| outcome)
    }

    fn validate(&self) -> Result<()> {
        ensure!(is_id(&self.id), "its id is not a lower-case name");
        for (field, value, limit) in [
            ("name", self.name.as_str(), 80),
            ("category", self.category.as_str(), 32),
            ("summary", self.summary.as_str(), 280),
            ("note", self.note.as_deref().unwrap_or("-"), 400),
        ] {
            ensure!(is_text(value, limit), "its {field} is not a short text");
        }
        for (field, value) in [("address", &self.url), ("docs", &self.docs)] {
            ensure!(
                is_address(value),
                "its {field} is not a plain public https address"
            );
        }
        ensure!(
            self.enabled_tools.len() <= 64 && self.enabled_tools.iter().all(|tool| is_tool(tool)),
            "it names an invalid tool"
        );
        if let Some(token) = &self.token {
            ensure!(
                self.auth == ConnectorAuth::Bearer,
                "it describes a token it does not take"
            );
            ensure!(
                is_address(&token.url),
                "its token address is not a plain public https address"
            );
            ensure!(token.headers.len() <= 4, "it names too many token headers");
            let mut seen = HashSet::new();
            for header in &token.headers {
                ensure!(
                    is_token_header_name(&header.name)
                        && seen.insert(header.name.to_ascii_lowercase()),
                    "it names an invalid token header"
                );
                if let Some(scheme) = &header.scheme {
                    ensure!(is_token_scheme(scheme), "it names an invalid token scheme");
                }
                if let Some(label) = &header.label {
                    ensure!(
                        is_text(label, 40),
                        "its token header label is not a short text"
                    );
                }
            }
            if token.headers.len() > 1 {
                ensure!(
                    token.headers.iter().all(|header| header.label.is_some()),
                    "it takes several tokens without labeling them"
                );
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSource {
    pub repository: String,
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectorCatalog {
    pub revision: String,
    pub source: CatalogSource,
    pub connections: Vec<CatalogConnection>,
    pub withheld: BTreeSet<String>,
}

impl ConnectorCatalog {
    #[must_use]
    pub fn connection(&self, id: &str) -> Option<&CatalogConnection> {
        self.connections
            .iter()
            .find(|connection| connection.id == id)
    }

    #[must_use]
    pub fn suggested(&self) -> Vec<&CatalogConnection> {
        let mut listed = self.search("");
        listed.retain(|connection| connection.featured);
        listed
    }

    #[must_use]
    pub fn search(&self, query: &str) -> Vec<&CatalogConnection> {
        let query = query.to_lowercase();
        let has_every_word = |text: &str| {
            let text = text.to_lowercase();
            query.split_whitespace().all(|word| text.contains(word))
        };
        let mut found: Vec<(bool, &CatalogConnection)> = self
            .connections
            .iter()
            .filter_map(|connection| {
                let name = format!("{} {}", connection.id, connection.name);
                let about = format!("{name} {} {}", connection.category, connection.summary);
                let named = has_every_word(&name);
                (named || has_every_word(&about)).then_some((named, connection))
            })
            .collect();
        found.sort_by_key(|(named, connection)| {
            let checked = connection.checked_on().is_some();
            (!named, !checked, !connection.featured)
        });
        found
            .into_iter()
            .map(|(_, connection)| connection)
            .collect()
    }

    fn parse(document: &RawValue) -> Result<Self> {
        #[derive(Deserialize)]
        struct Document<'a> {
            schema: u32,
            revision: String,
            source: CatalogSource,
            #[serde(borrow)]
            connections: Vec<&'a RawValue>,
            withheld: BTreeSet<String>,
        }
        let document: Document =
            serde_json::from_str(document.get()).context("it is not a connector catalog")?;
        ensure!(
            document.schema == SCHEMA,
            "it uses schema {}",
            document.schema
        );
        ensure!(
            document.revision.len() == 64
                && document
                    .revision
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "its revision is not a digest"
        );
        let mut seen = HashSet::new();
        let mut connections = Vec::with_capacity(document.connections.len());
        for raw in document.connections {
            let read = serde_json::from_str::<CatalogConnection>(raw.get())
                .map_err(anyhow::Error::from)
                .and_then(|connection| connection.validate().map(|()| connection));
            match read {
                Ok(connection) => {
                    if !document.withheld.contains(&connection.id)
                        && seen.insert(connection.id.clone())
                    {
                        connections.push(connection);
                    }
                }
                Err(error) => tracing::debug!(
                    target: "mcp",
                    error = %format!("{error:#}"),
                    "skipping an unusable connector catalog entry"
                ),
            }
        }
        ensure!(!connections.is_empty(), "it lists no usable connection");
        Ok(Self {
            revision: document.revision,
            source: document.source,
            connections,
            withheld: document.withheld,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogOrigin {
    Bundled,
    Service,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct SharedClient {
    id: String,
    url: String,
    issuer: String,
}

#[derive(Debug, Clone)]
pub struct HeldCatalog {
    pub catalog: ConnectorCatalog,
    pub confirmed_at: Option<DateTime<Utc>>,
    document: Box<RawValue>,
    shared_clients: Vec<SharedClient>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListedConnection {
    #[serde(flatten)]
    pub connection: CatalogConnection,
    pub configured: bool,
    pub servers: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogListing {
    pub schema: u32,
    pub revision: String,
    pub source: CatalogSource,
    pub origin: CatalogOrigin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed_at: Option<DateTime<Utc>>,
    pub connections: Vec<ListedConnection>,
    pub withheld: BTreeSet<String>,
}

impl HeldCatalog {
    #[must_use]
    pub fn listing<'a>(
        &self,
        servers: impl IntoIterator<Item = (&'a String, &'a McpServerConfig)>,
    ) -> CatalogListing {
        let configured: Vec<(Url, &String)> = servers
            .into_iter()
            .filter(|(_, server)| server.command.is_none())
            .filter_map(|(name, server)| Some((Url::parse(server.url.as_deref()?).ok()?, name)))
            .collect();
        let connections = self
            .catalog
            .connections
            .iter()
            .map(|connection| {
                let address = Url::parse(&connection.url).ok();
                let servers: BTreeSet<String> = configured
                    .iter()
                    .filter(|(url, _)| Some(url) == address.as_ref())
                    .map(|(_, name)| (*name).clone())
                    .collect();
                ListedConnection {
                    connection: connection.clone(),
                    configured: !servers.is_empty(),
                    servers,
                }
            })
            .collect();
        CatalogListing {
            schema: SCHEMA,
            revision: self.catalog.revision.clone(),
            source: self.catalog.source.clone(),
            origin: if self.confirmed_at.is_some() {
                CatalogOrigin::Service
            } else {
                CatalogOrigin::Bundled
            },
            confirmed_at: self.confirmed_at,
            connections,
            withheld: self.catalog.withheld.clone(),
        }
    }

    fn is_due(&self, now: DateTime<Utc>) -> bool {
        self.confirmed_at
            .is_none_or(|at| !(0..REFRESH_AFTER_SECS).contains(&(now - at).num_seconds()))
    }
}

static BUNDLED_COPY: LazyLock<HeldCatalog> = LazyLock::new(|| {
    let document: Box<RawValue> =
        serde_json::from_str(BUNDLED).expect("the bundled connector catalog is JSON");
    HeldCatalog {
        catalog: ConnectorCatalog::parse(&document)
            .expect("the bundled connector catalog is well formed"),
        confirmed_at: None,
        shared_clients: shipped_shared_clients(&document)
            .expect("the bundled connector catalog names who may use the shared client"),
        document,
    }
});

fn shipped_shared_clients(document: &RawValue) -> Result<Vec<SharedClient>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Shipped {
        shared_client: Vec<SharedClient>,
    }
    Ok(serde_json::from_str::<Shipped>(document.get())?.shared_client)
}

fn shipped_copy() -> &'static HeldCatalog {
    #[cfg(test)]
    if let Ok(fixture) = SHIPPED_FIXTURE.try_with(|fixture| *fixture) {
        return fixture;
    }
    &BUNDLED_COPY
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedCopy {
    service: String,
    confirmed_at: DateTime<Utc>,
    document: Box<RawValue>,
}

#[derive(Debug, Clone)]
struct Place {
    service: String,
    path: Option<PathBuf>,
    bundled: &'static HeldCatalog,
}

impl Place {
    fn current() -> Self {
        Self {
            service: runtime_account_api_base(),
            path: codewhale_runtime::catalog_cache::cache_path()
                .map(|path| path.with_file_name(CACHE_FILE)),
            bundled: shipped_copy(),
        }
    }

    fn read(&self) -> HeldCatalog {
        let saved = self.saved().unwrap_or_else(|error| {
            tracing::warn!(
                target: "mcp",
                error = %format!("{error:#}"),
                "ignoring the saved connector catalog"
            );
            None
        });
        newer_copy(self.bundled, saved)
    }

    fn saved(&self) -> Result<Option<HeldCatalog>> {
        let Some(path) = self.path.as_deref() else {
            return Ok(None);
        };
        let limit = MAX_DOCUMENT_BYTES as u64 + 4096;
        let Some(text) = super::read_bounded_mcp_config_file(path, limit)? else {
            return Ok(None);
        };
        let saved: SavedCopy =
            serde_json::from_str(&text).context("it is not a saved connector catalog")?;
        if saved.service != self.service {
            return Ok(None);
        }
        Ok(Some(HeldCatalog {
            catalog: ConnectorCatalog::parse(&saved.document)?,
            confirmed_at: Some(saved.confirmed_at),
            document: saved.document,
            shared_clients: Vec::new(),
        }))
    }

    async fn load(&self) -> HeldCatalog {
        let place = self.clone();
        tokio::task::spawn_blocking(move || place.read())
            .await
            .unwrap_or_else(|_| self.bundled.clone())
    }

    fn may_refresh(&self, config: &Config) -> bool {
        let reaches_out_of_a_test = cfg!(any(test, feature = "test-support"))
            && !Url::parse(&self.service).is_ok_and(|url| explicit_loopback_target(&url));
        !reaches_out_of_a_test
            && !crate::models_dev_live::automatic_checks_off(config.catalog_auto_refresh_enabled())
    }

    async fn refreshed(&self, config: &Config) -> HeldCatalog {
        let held = self.load().await;
        if !held.is_due(Utc::now()) || !self.may_refresh(config) {
            return held;
        }
        match self.refresh(network_policy(config).as_ref()).await {
            Ok(()) => self.load().await,
            Err(error) => {
                note_failed_refresh(&self.service, &error);
                held
            }
        }
    }

    fn spawn_refresh(&self, config: &Config, held: &HeldCatalog) -> bool {
        static LAST_FAILURE: tokio::sync::Mutex<Option<(String, Instant)>> =
            tokio::sync::Mutex::const_new(None);
        if !held.is_due(Utc::now()) || !self.may_refresh(config) {
            return false;
        }
        let Ok(mut last_failure) = LAST_FAILURE.try_lock() else {
            return true;
        };
        if last_failure
            .as_ref()
            .is_some_and(|(service, at)| *service == self.service && at.elapsed() < RETRY_AFTER)
        {
            return false;
        }
        let place = self.clone();
        let network = network_policy(config);
        tokio::spawn(async move {
            *last_failure = match place.refresh(network.as_ref()).await {
                Ok(()) => None,
                Err(error) => {
                    note_failed_refresh(&place.service, &error);
                    Some((place.service, Instant::now()))
                }
            };
        });
        true
    }

    async fn refresh(&self, network: Option<&NetworkPolicyDecider>) -> Result<()> {
        let path = self
            .path
            .clone()
            .context("there is no Codewhale home to keep it in")?;
        let held = self.load().await;
        let served = tokio::time::timeout(REFRESH_TIMEOUT, self.fetch(&held, network))
            .await
            .context("the service did not answer in time")??;
        let saved = serde_json::to_vec(&SavedCopy {
            service: self.service.clone(),
            confirmed_at: Utc::now(),
            document: served.unwrap_or(held.document),
        })?;
        tokio::task::spawn_blocking(move || -> Result<()> {
            if let Some(directory) = path.parent() {
                std::fs::create_dir_all(directory)?;
            }
            Ok(write_atomic(&path, &saved)?)
        })
        .await?
        .context("the new copy could not be saved")
    }

    async fn fetch(
        &self,
        held: &HeldCatalog,
        network: Option<&NetworkPolicyDecider>,
    ) -> Result<Option<Box<RawValue>>> {
        let url = format!("{}{SERVICE_PATH}", self.service);
        let client = McpHttpClient::new(
            &url,
            false,
            false,
            false,
            network,
            CONNECT_TIMEOUT,
            REFRESH_TIMEOUT,
        )?;
        let request = client
            .get(&url)
            .header(header::ACCEPT, "application/json")
            .header(header::USER_AGENT, USER_AGENT)
            .header(
                header::IF_NONE_MATCH,
                format!("\"{}\"", held.catalog.revision),
            )
            .build()?;
        let mut response = client.execute(request, false).await?;
        match response.status() {
            StatusCode::NOT_MODIFIED => return Ok(None),
            StatusCode::OK => {}
            status => bail!("the service answered HTTP {status}"),
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                body.len() + chunk.len() <= MAX_DOCUMENT_BYTES,
                "the answer is larger than {MAX_DOCUMENT_BYTES} bytes"
            );
            body.extend_from_slice(&chunk);
        }
        let document: Box<RawValue> =
            serde_json::from_slice(&body).context("the answer is not JSON")?;
        ConnectorCatalog::parse(&document).context("the answer is not usable")?;
        Ok(Some(document))
    }
}

fn newer_copy(bundled: &HeldCatalog, saved: Option<HeldCatalog>) -> HeldCatalog {
    let shipped = bundled.catalog.source.committed_at;
    let Some(mut held) = saved.filter(|saved| saved.confirmed_at > shipped) else {
        return bundled.clone();
    };
    for id in &bundled.catalog.withheld {
        let checked_since = held
            .catalog
            .connection(id)
            .is_some_and(|connection| connection.checked_at > shipped);
        if !checked_since {
            held.catalog
                .connections
                .retain(|connection| connection.id != *id);
            held.catalog.withheld.insert(id.clone());
        }
    }
    held
}

#[must_use]
pub fn held() -> HeldCatalog {
    Place::current().read()
}

pub async fn load() -> HeldCatalog {
    Place::current().load().await
}

pub(super) async fn allows_shared_client(url: &str, issuer: &str) -> bool {
    let place = Place::current();
    let Some(checked) = place
        .bundled
        .shared_clients
        .iter()
        .find(|checked| checked.url == url && checked.issuer == issuer)
    else {
        return false;
    };
    let listed = |catalog: &ConnectorCatalog| {
        catalog
            .connection(&checked.id)
            .is_some_and(|entry| entry.url == url && entry.auth == ConnectorAuth::Oauth)
    };
    listed(&place.bundled.catalog) && listed(&place.load().await.catalog)
}

pub async fn refreshed(config: &Config) -> HeldCatalog {
    Place::current().refreshed(config).await
}

pub fn spawn_refresh(config: &Config, held: &HeldCatalog) -> bool {
    Place::current().spawn_refresh(config, held)
}

fn note_failed_refresh(service: &str, error: &anyhow::Error) {
    tracing::info!(
        target: "mcp",
        service,
        error = %format!("{error:#}"),
        "keeping the connector catalog already held"
    );
}

fn network_policy(config: &Config) -> Option<NetworkPolicyDecider> {
    config
        .network
        .clone()
        .map(|network| NetworkPolicyDecider::with_default_audit(NetworkPolicy::from(network)))
}

fn same_address(left: &str, right: &str) -> bool {
    Url::parse(left).is_ok_and(|left| Url::parse(right).is_ok_and(|right| left == right))
}

fn is_id(value: &str) -> bool {
    (2..=64).contains(&value.len())
        && value.starts_with(|first: char| first.is_ascii_lowercase())
        && value
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

fn is_text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= limit
        && !value.chars().any(char::is_control)
        && hidden_chars(value).is_empty()
}

fn is_tool(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn is_token_header_name(value: &str) -> bool {
    const REFUSED: &[&str] = &[
        "host",
        "cookie",
        "set-cookie",
        "content-type",
        "content-length",
        "content-encoding",
        "accept",
        "accept-encoding",
        "user-agent",
        "connection",
        "keep-alive",
        "transfer-encoding",
        "te",
        "trailer",
        "upgrade",
        "expect",
        "origin",
        "referer",
        "forwarded",
        "via",
    ];
    const REFUSED_PREFIXES: &[&str] = &["mcp-", "proxy-", "sec-", "x-forwarded-", "cf-"];
    let valid_chars = (1..=64).contains(&value.len())
        && value.starts_with(|first: char| first.is_ascii_alphabetic())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if !valid_chars {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    !REFUSED.contains(&lower.as_str())
        && !REFUSED_PREFIXES
            .iter()
            .any(|prefix| lower.starts_with(prefix))
}

fn is_token_scheme(value: &str) -> bool {
    (1..=32).contains(&value.len())
        && value.starts_with(|first: char| first.is_ascii_alphabetic())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn is_address(value: &str) -> bool {
    is_text(value, 2048)
        && value.is_ascii()
        && !value.contains(char::is_whitespace)
        && Url::parse(value).is_ok_and(|url| {
            let is_public = url.scheme() == "https" && !explicit_local_target(&url);
            (is_public || (cfg!(test) && explicit_loopback_target(&url)))
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
        })
}

#[cfg(test)]
tokio::task_local! {
    pub(super) static SHIPPED_FIXTURE: &'static HeldCatalog;
}

#[cfg(test)]
pub(super) mod tests;
