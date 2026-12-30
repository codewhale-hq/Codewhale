use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use codewhale_config::ProviderKind;
use codewhale_config::catalog::CatalogOffering;
use codewhale_config::pricing::{Currency, OfferingPricing};
use codewhale_runtime::config::{Config, ProviderIdentity, provider_is_configured};
use serde::Serialize;

use crate::models_dev_live::{self, ModelsDevFreshness, ModelsDevProvenance};
use crate::provider_lake;
use crate::provider_readiness::{ProviderReadinessSnapshot, RouteReadinessScope};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub configured: bool,
    pub credential_present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_source: Option<String>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub credential_env: &'static [&'static str],
    pub usable: bool,
    pub models: usize,
}

struct ProviderEntry {
    identity: ProviderIdentity,
    catalog_id: String,
    info: ProviderInfo,
}

pub struct InstallCatalog {
    providers: Vec<ProviderEntry>,
    offerings: Vec<Arc<CatalogOffering>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelPrice {
    pub currency: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_per_million: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_per_million: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_per_million: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct ModelFacts {
    pub price: Option<ModelPrice>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub tool_support: Option<bool>,
}

impl ModelFacts {
    #[must_use]
    pub fn from_offering(offering: &CatalogOffering) -> Self {
        let limit = offering.limit.as_ref();
        Self {
            price: OfferingPricing::from_catalog_offering(offering).and_then(|price| {
                (price.input_per_million.is_some() || price.output_per_million.is_some()).then(
                    || ModelPrice {
                        currency: match price.currency {
                            Currency::Usd => "USD".to_string(),
                            Currency::Cny => "CNY".to_string(),
                            Currency::Other(code) => code,
                        },
                        input_per_million: price.input_per_million,
                        output_per_million: price.output_per_million,
                        cache_read_per_million: price.cache_read_per_million,
                    },
                )
            }),
            context_window: limit.and_then(|limit| limit.context),
            max_output_tokens: limit.and_then(|limit| limit.output),
            tool_support: offering.tool_call,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub facts: ModelFacts,
    pub routable: bool,
    pub route_status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServingProvider {
    pub id: String,
    pub matches: usize,
    pub usable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelSearch {
    pub total: usize,
    pub offset: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    pub served_by: Vec<ServingProvider>,
    pub models: Vec<ModelInfo>,
}

struct Candidate {
    provider: String,
    model: String,
    offering: Option<Arc<CatalogOffering>>,
    owner: Option<usize>,
}

impl InstallCatalog {
    #[must_use]
    pub fn load(config: &Config) -> Self {
        let offerings = provider_lake::merged_offerings();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for row in &offerings {
            *counts.entry(row.provider.as_str()).or_default() += 1;
        }
        let active = config.active_provider_identity().ok();
        let providers = config
            .provider_identities()
            .into_iter()
            .map(|identity| {
                let catalog_id = provider_lake::catalog_id_for_identity(&identity);
                let models = counts.get(catalog_id.as_str()).copied().unwrap_or(0);
                let info = provider_info(config, &identity, active.as_ref(), models);
                ProviderEntry {
                    identity,
                    catalog_id,
                    info,
                }
            })
            .collect();
        Self {
            providers,
            offerings,
        }
    }

    pub fn providers(&self) -> impl Iterator<Item = &ProviderInfo> {
        self.providers.iter().map(|entry| &entry.info)
    }

    #[must_use]
    pub fn usable_provider_ids(&self) -> Vec<&str> {
        self.providers()
            .filter(|info| info.usable)
            .map(|info| info.id.as_str())
            .collect()
    }

    #[must_use]
    pub fn model_count(&self) -> usize {
        self.offerings.len()
    }

    #[must_use]
    pub fn catalog_provider_count(&self) -> usize {
        self.offerings
            .iter()
            .map(|row| row.provider.as_str())
            .collect::<BTreeSet<_>>()
            .len()
    }

    #[must_use]
    pub fn route_status(&self, config: &Config, provider: &str, model: &str) -> (bool, String) {
        let owner = config
            .resolve_provider_pin_identity(provider)
            .ok()
            .and_then(|identity| {
                self.providers
                    .iter()
                    .find(|entry| entry.identity.key == identity.key)
            });
        entry_route_status(config, owner, model, &mut HashMap::new())
    }

    #[must_use]
    pub fn search(
        &self,
        config: &Config,
        query: &str,
        provider: Option<&str>,
        offset: usize,
        limit: Option<usize>,
    ) -> ModelSearch {
        let provider = provider.map(str::trim).filter(|value| !value.is_empty());
        let mut candidates = self.candidates(config);
        if let Some(provider) = provider {
            let parsed = ProviderKind::parse(provider)
                .map(|kind| provider_lake::catalog_id_for_kind(kind).to_string());
            candidates.retain(|row| {
                row.provider.eq_ignore_ascii_case(provider)
                    || parsed.as_deref() == Some(row.provider.as_str())
                    || row.owner.is_some_and(|index| {
                        self.providers[index].info.id.eq_ignore_ascii_case(provider)
                    })
            });
        }
        let mut hits = self.matching(&candidates, &whitespace_terms(query));
        if hits.is_empty() {
            hits = self.matching(&candidates, &alphanumeric_terms(query));
        }
        let wanted = query.trim().to_lowercase();
        hits.sort_by_cached_key(|row| {
            let id = self.row_id(row);
            (
                !self.owner_usable(row),
                !(id.eq_ignore_ascii_case(&wanted) || row.model.eq_ignore_ascii_case(&wanted)),
                row.model.len(),
                id,
            )
        });
        let mut served: BTreeMap<&str, ServingProvider> = BTreeMap::new();
        for row in &hits {
            let id = self.provider_label(row);
            served
                .entry(id)
                .or_insert_with(|| ServingProvider {
                    id: id.to_string(),
                    matches: 0,
                    usable: self.owner_usable(row),
                })
                .matches += 1;
        }
        let mut served_by: Vec<_> = served.into_values().collect();
        served_by.sort_by_key(|provider| !provider.usable);

        let total = hits.len();
        let mut scopes = HashMap::new();
        let models: Vec<_> = hits
            .into_iter()
            .skip(offset)
            .take(limit.unwrap_or(usize::MAX))
            .map(|row| {
                let owner = row.owner.map(|index| &self.providers[index]);
                let (routable, route_status) =
                    entry_route_status(config, owner, &row.model, &mut scopes);
                ModelInfo {
                    id: self.row_id(row),
                    provider: self.provider_label(row).to_string(),
                    model: row.model.clone(),
                    name: row.offering.as_ref().and_then(|row| row.name.clone()),
                    facts: row
                        .offering
                        .as_deref()
                        .map(ModelFacts::from_offering)
                        .unwrap_or_default(),
                    routable,
                    route_status,
                }
            })
            .collect();
        let end = offset.saturating_add(models.len());
        ModelSearch {
            total,
            offset,
            next_offset: (end < total && !models.is_empty()).then_some(end),
            served_by,
            models,
        }
    }

    fn candidates(&self, config: &Config) -> Vec<Candidate> {
        let mut owners: HashMap<&str, usize> = HashMap::new();
        for (index, entry) in self.providers.iter().enumerate() {
            let rank = |index: usize| {
                let entry = &self.providers[index];
                (entry.info.usable, entry.info.id == entry.catalog_id)
            };
            owners
                .entry(entry.catalog_id.as_str())
                .and_modify(|current| {
                    if rank(index) > rank(*current) {
                        *current = index;
                    }
                })
                .or_insert(index);
        }
        let mut rows: Vec<_> = self
            .offerings
            .iter()
            .map(|offering| Candidate {
                provider: offering.provider.clone(),
                model: offering.wire_model_id.clone(),
                owner: owners.get(offering.provider.as_str()).copied(),
                offering: Some(Arc::clone(offering)),
            })
            .collect();
        let mut seen: BTreeSet<(String, String)> = rows
            .iter()
            .map(|row| (row.provider.clone(), row.model.clone()))
            .collect();
        for (index, entry) in self.providers.iter().enumerate() {
            if !entry.info.usable {
                continue;
            }
            let base_url = config.base_url_for_route(&entry.identity);
            for model in provider_lake::models_for_provider(config, &entry.identity) {
                if !seen.insert((entry.catalog_id.clone(), model.clone())) {
                    continue;
                }
                let offering = provider_lake::configured_catalog_offering_for_route(
                    config,
                    entry.identity.provider,
                    entry.identity.key.as_str(),
                    &base_url,
                    &model,
                );
                rows.push(Candidate {
                    provider: entry.catalog_id.clone(),
                    model,
                    offering: offering.map(Arc::new),
                    owner: Some(index),
                });
            }
        }
        rows
    }

    fn matching<'a>(&self, rows: &'a [Candidate], terms: &[String]) -> Vec<&'a Candidate> {
        rows.iter()
            .filter(|row| {
                let mut text = self.row_id(row);
                if let Some(offering) = &row.offering {
                    for part in [&offering.name, &offering.family].into_iter().flatten() {
                        text.push(' ');
                        text.push_str(part);
                    }
                }
                let text = text.to_lowercase();
                terms.iter().all(|term| text.contains(term.as_str()))
            })
            .collect()
    }

    fn owner_usable(&self, row: &Candidate) -> bool {
        row.owner
            .is_some_and(|index| self.providers[index].info.usable)
    }

    fn provider_label<'a>(&'a self, row: &'a Candidate) -> &'a str {
        row.owner.map_or(row.provider.as_str(), |index| {
            &self.providers[index].info.id
        })
    }

    fn row_id(&self, row: &Candidate) -> String {
        format!("{}/{}", self.provider_label(row), row.model)
    }
}

fn whitespace_terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

fn alphanumeric_terms(query: &str) -> Vec<String> {
    query
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn provider_info(
    config: &Config,
    identity: &ProviderIdentity,
    active: Option<&ProviderIdentity>,
    models: usize,
) -> ProviderInfo {
    let credential = crate::provider_readiness::provider_credential_status(config, identity);
    let credential_present = credential.present;
    let configured = provider_is_configured(
        identity.provider,
        active == Some(identity),
        credential_present,
        config.provider_config_for(identity),
        identity.provider == ProviderKind::Custom,
    );
    let provider = identity.provider.provider();
    ProviderInfo {
        id: identity.key.as_str().to_string(),
        name: if identity.provider == ProviderKind::Custom {
            identity.key.as_str().to_string()
        } else {
            provider.display_name().to_string()
        },
        active: active == Some(identity),
        configured,
        credential_present,
        credential_source: credential.source_label(),
        credential_env: if credential_present {
            &[]
        } else {
            provider.env_vars()
        },
        usable: configured && credential_present,
        models,
    }
}

fn entry_route_status<'a>(
    config: &Config,
    owner: Option<&'a ProviderEntry>,
    model: &str,
    scopes: &mut HashMap<&'a str, RouteReadinessScope>,
) -> (bool, String) {
    let Some(owner) = owner else {
        return (
            false,
            "not a provider this install connects to; add it as a custom provider first"
                .to_string(),
        );
    };
    if !owner.info.credential_present {
        return (false, "provider has no credential".to_string());
    }
    if !owner.info.configured {
        return (false, "provider is not configured".to_string());
    }
    let readiness = scopes
        .entry(owner.info.id.as_str())
        .or_insert_with(|| RouteReadinessScope::for_route(config, &owner.identity))
        .resolve(config, model, &ProviderReadinessSnapshot::default());
    (readiness.can_attempt(), readiness.label().into_owned())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelListInfo {
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub freshness: ModelsDevFreshness,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
}

#[must_use]
pub fn model_list_info() -> ModelListInfo {
    let status = models_dev_live::status();
    let (source, fetched_at) = match status.provenance {
        ModelsDevProvenance::Bundled => (
            "bundled",
            status
                .fetched_at
                .or_else(codewhale_config::catalog::reviewed::bundled_source_fetched_at),
        ),
        ModelsDevProvenance::Live => ("live", status.fetched_at),
        ModelsDevProvenance::Cache => ("cached", status.fetched_at),
        ModelsDevProvenance::File => ("file", status.fetched_at),
    };
    ModelListInfo {
        source,
        host: url::Url::parse(&status.source_label)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string)),
        freshness: status.freshness,
        fetched_at: fetched_at
            .and_then(|secs| chrono::DateTime::from_timestamp(i64::try_from(secs).ok()?, 0))
            .map(|time| time.to_rfc3339()),
    }
}

pub async fn ensure_model_list(config: &Config) {
    let bundled = || models_dev_live::status().provenance == ModelsDevProvenance::Bundled;
    if !bundled() {
        return;
    }
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = crate::test_support::env_scope_ticket();
    let loaded = tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = crate::test_support::join_env_scope(env_ticket);
        models_dev_live::maybe_load_persisted_cache();
    })
    .await;
    if let Err(error) = loaded {
        tracing::warn!(%error, "saved model list did not load");
    }
    let auto_refresh = config.catalog_auto_refresh_enabled();
    if bundled()
        && !models_dev_live::background_fetch_disabled(auto_refresh)
        && let Err(error) = models_dev_live::refresh_if_enabled(false, auto_refresh).await
    {
        tracing::debug!(%error, "model list refresh failed; using the bundled list");
    }
}

pub const DOCS_INDEX_URL: &str = "https://codewhale.net/llms.txt";
const MAX_DOC_HITS: usize = 5;

struct DocTopic {
    slug: &'static str,
    title: &'static str,
    keywords: &'static str,
    url: &'static str,
    source: &'static str,
}

const DOC_TOPICS: &[DocTopic] = &[
    DocTopic {
        slug: "first-time",
        title: "Use Codewhale for the first time",
        keywords: "start setup onboarding install guide",
        url: "https://codewhale.net/en/docs/first-time",
        source: "docs/GUIDE.md",
    },
    DocTopic {
        slug: "install",
        title: "Install Codewhale",
        keywords: "download binary cargo npm update upgrade",
        url: "https://codewhale.net/en/install",
        source: "docs/INSTALL.md",
    },
    DocTopic {
        slug: "auth",
        title: "Connect a provider",
        keywords: "providers credentials api key login auth sign in",
        url: "https://codewhale.net/en/docs/auth",
        source: "docs/PROVIDERS.md",
    },
    DocTopic {
        slug: "providers",
        title: "Choose a model",
        keywords: "providers models pricing limits catalog search route",
        url: "https://codewhale.net/en/models",
        source: "docs/MODELS_AND_PROVIDERS.md",
    },
    DocTopic {
        slug: "configuration",
        title: "Change settings",
        keywords: "config settings toml environment configuration",
        url: "https://codewhale.net/en/docs/configuration",
        source: "docs/CONFIGURATION.md",
    },
    DocTopic {
        slug: "modes",
        title: "Set modes and approvals",
        keywords: "modes plan work approvals permissions posture",
        url: "https://codewhale.net/en/docs/modes",
        source: "docs/MODES.md",
    },
    DocTopic {
        slug: "review",
        title: "Review what changed",
        keywords: "review receipts diff changes auto review",
        url: "https://codewhale.net/en/docs/review",
        source: "docs/RECEIPTS.md",
    },
    DocTopic {
        slug: "tools",
        title: "Tools",
        keywords: "tools surface catalog execute_tools codewhale_info",
        url: "https://codewhale.net/en/docs/tools",
        source: "docs/TOOL_SURFACE.md",
    },
    DocTopic {
        slug: "work",
        title: "Track progress",
        keywords: "tasks goals todo work progress",
        url: "https://codewhale.net/en/docs/work",
        source: "docs/TOOL_SURFACE.md",
    },
    DocTopic {
        slug: "subagents",
        title: "Run agents in parallel",
        keywords: "agent subagents delegation child spawn model",
        url: "https://codewhale.net/en/docs/subagents",
        source: "docs/SUBAGENTS.md",
    },
    DocTopic {
        slug: "fleet",
        title: "Run a workflow",
        keywords: "fleet workflows members profiles roles roster",
        url: "https://codewhale.net/en/docs/fleet",
        source: "docs/FLEET.md",
    },
    DocTopic {
        slug: "sandbox",
        title: "Limit what commands can touch",
        keywords: "sandbox permissions authorization security",
        url: "https://codewhale.net/en/docs/sandbox",
        source: "docs/SANDBOX.md",
    },
    DocTopic {
        slug: "trust",
        title: "See what leaves your machine",
        keywords: "trust telemetry privacy data network",
        url: "https://codewhale.net/en/docs/trust",
        source: "docs/TELEMETRY.md",
    },
    DocTopic {
        slug: "mcp",
        title: "Connect tools with MCP",
        keywords: "mcp server client serve stdio tools servers",
        url: "https://codewhale.net/en/docs/mcp",
        source: "docs/MCP.md",
    },
    DocTopic {
        slug: "hooks",
        title: "Run commands on events",
        keywords: "hooks events commands automation",
        url: "https://codewhale.net/en/docs/hooks",
        source: "docs/HOOKS.md",
    },
    DocTopic {
        slug: "skills",
        title: "Add skills",
        keywords: "skills skill help bundled plugin catalog",
        url: "https://codewhale.net/en/docs/skills",
        source: "docs/SKILLS.md",
    },
    DocTopic {
        slug: "plugins",
        title: "Add plugins",
        keywords: "plugins bundles extensions marketplace",
        url: "https://codewhale.net/en/plugins",
        source: "docs/PLUGINS.md",
    },
    DocTopic {
        slug: "runtime-api",
        title: "Automate with the Runtime API",
        keywords: "runtime api http server routes automation",
        url: "https://codewhale.net/en/docs/runtime-api",
        source: "docs/RUNTIME_API.md",
    },
    DocTopic {
        slug: "web",
        title: "Open the browser client",
        keywords: "web browser client local ui",
        url: "https://codewhale.net/en/docs/web",
        source: "docs/WEB.md",
    },
    DocTopic {
        slug: "memory",
        title: "Keep preferences in memory",
        keywords: "memory notes preferences remember",
        url: "https://codewhale.net/docs-markdown/memory.md",
        source: "docs/MEMORY.md",
    },
    DocTopic {
        slug: "troubleshooting",
        title: "Fix a problem",
        keywords: "troubleshooting problem error doctor install",
        url: "https://codewhale.net/en/docs/troubleshooting",
        source: "docs/INSTALL.md",
    },
    DocTopic {
        slug: "workflow-tutorial",
        title: "Fleet and Workflow tutorial",
        keywords: "workflow tutorial fleet task specification launch recovery",
        url: "https://codewhale.net/en/docs/workflow-tutorial",
        source: "docs/FLEET_WORKFLOW_TUTORIAL.md",
    },
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DocLink {
    pub title: String,
    pub url: String,
    pub source: String,
}

#[must_use]
pub fn search_docs(query: &str) -> Vec<DocLink> {
    let terms = alphanumeric_terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<_> = DOC_TOPICS
        .iter()
        .filter_map(|topic| {
            let slug = topic.slug.to_lowercase();
            let title = topic.title.to_lowercase();
            let keywords = topic.keywords.to_lowercase();
            let mut matched = 0;
            let mut weight = 0;
            for term in &terms {
                let score = 8 * usize::from(slug.contains(term))
                    + 6 * usize::from(title.contains(term))
                    + 3 * usize::from(keywords.contains(term));
                matched += usize::from(score > 0);
                weight += score;
            }
            (matched > 0).then_some((matched, weight, topic))
        })
        .collect();
    hits.sort_by_key(|(matched, weight, topic)| {
        (
            std::cmp::Reverse(*matched),
            std::cmp::Reverse(*weight),
            topic.slug,
        )
    });
    hits.into_iter()
        .take(MAX_DOC_HITS)
        .map(|(_, _, topic)| DocLink {
            title: topic.title.to_string(),
            url: topic.url.to_string(),
            source: topic.source.to_string(),
        })
        .collect()
}

#[cfg(test)]
#[path = "install_info/tests.rs"]
mod tests;
