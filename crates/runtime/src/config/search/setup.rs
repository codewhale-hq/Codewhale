use super::{SEARCH_PROVIDER_ANY, SearchProvider, SearchProviderOption, looks_like_tavily_key};
use crate::config::Config;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchSetupEntry {
    pub id: String,
    pub label: String,
    pub aliases: Vec<String>,
    pub capabilities: Vec<String>,
    pub access: String,
    pub ready: bool,
    pub reason: String,
    pub setup_url: Option<String>,
    pub source: String,
    pub editable: bool,
}

const KEYLESS_ORDER: [SearchProvider; 5] = [
    SearchProvider::Firecrawl,
    SearchProvider::DuckDuckGo,
    SearchProvider::Bing,
    SearchProvider::Exa,
    SearchProvider::BaiduHtml,
];

pub(super) const KEYED_PROVIDER_ORDER: [SearchProvider; 13] = [
    SearchProvider::ExaApi,
    SearchProvider::Tavily,
    SearchProvider::Bocha,
    SearchProvider::Metaso,
    SearchProvider::Baidu,
    SearchProvider::Volcengine,
    SearchProvider::Sofya,
    SearchProvider::Serply,
    SearchProvider::DeepSeek,
    SearchProvider::SearchApi,
    SearchProvider::SpecStream,
    SearchProvider::TinyFish,
    SearchProvider::SerpApi,
];

pub fn is_dedicated_search_key_env(name: &str) -> bool {
    KEYED_PROVIDER_ORDER
        .iter()
        .any(|provider| provider.dedicated_key_envs().contains(&name))
}

fn has_env(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.trim().is_empty())
}

impl SearchProvider {
    fn setup(self) -> (&'static [&'static str], Option<&'static str>) {
        match self {
            Self::Exa => (&["exa-mcp", "exa_mcp"], Some("https://exa.ai/mcp")),
            Self::ExaApi => (&["exa_api"], Some("https://dashboard.exa.ai/api-keys")),
            Self::DeepSeek => (
                &["deep-seek", "deepseek-search"],
                Some("https://platform.deepseek.com/api_keys"),
            ),
            Self::Tavily => (&[], Some("https://app.tavily.com")),
            Self::Firecrawl => (
                &["fire-crawl", "fire_crawl"],
                Some("https://www.firecrawl.dev"),
            ),
            Self::DuckDuckGo => (&["ddg", "duck-duck-go", "duck_duck_go"], None),
            Self::Bing => (&[], None),
            Self::Searxng => (
                &["searx", "searx-ng", "searx_ng"],
                Some("https://docs.searxng.org"),
            ),
            Self::BaiduHtml => (&["baidu-html", "baiduhtml"], None),
            Self::Baidu => (
                &[
                    "baidu-search",
                    "baidu_search",
                    "baidu-ai-search",
                    "baidu_ai_search",
                ],
                Some("https://qianfan.baidubce.com"),
            ),
            Self::Bocha => (&[], Some("https://bochaai.com")),
            Self::Metaso => (&[], Some("https://metaso.cn")),
            Self::Volcengine => (
                &["ark", "volc", "volcengine-ark"],
                Some("https://www.volcengine.com"),
            ),
            Self::Sofya => (&[], Some("https://sofya.co")),
            Self::Serply => (&[], Some("https://serply.io")),
            Self::SearchApi => (
                &["search-api", "search_api"],
                Some("https://www.searchapi.io"),
            ),
            Self::SpecStream => (
                &["spec-stream", "spec_stream"],
                Some("https://specstream.ai"),
            ),
            Self::TinyFish => (
                &["tinysearch", "tiny-fish", "tiny_fish"],
                Some("https://tinyfish.ai"),
            ),
            Self::SerpApi => (&["serp-api", "serp_api"], Some("https://serpapi.com")),
        }
    }
}

pub(crate) fn trusted_endpoint(endpoint: Option<&str>) -> bool {
    let endpoint = endpoint.map(str::trim).filter(|s| !s.is_empty());
    endpoint
        .and_then(|s| reqwest::Url::parse(s).ok())
        .is_some_and(|url| {
            matches!(url.scheme(), "https" | "http")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

fn catalog(
    resolved: SearchProvider,
    key: Option<&str>,
    endpoint: Option<&str>,
    editable: bool,
) -> Vec<SearchSetupEntry> {
    let endpoint = endpoint.map(str::trim).filter(|s| !s.is_empty());
    let trusted = trusted_endpoint(endpoint);
    KEYLESS_ORDER
        .into_iter()
        .chain([SearchProvider::Searxng])
        .chain(KEYED_PROVIDER_ORDER)
        .map(|provider| {
            let (aliases, url) = provider.setup();
            let envs = provider.dedicated_key_envs();
            let env = envs.iter().any(|name| has_env(name))
                || (provider == SearchProvider::Firecrawl && has_env("FIRECRAWL_API_KEY"));
            let generic = key.is_some_and(|k| {
                !k.trim().is_empty()
                    && ((resolved == provider
                        && provider != SearchProvider::ExaApi
                        && (!looks_like_tavily_key(k) || provider == SearchProvider::Tavily))
                        || (provider == SearchProvider::Tavily && looks_like_tavily_key(k)))
            });
            let hosted = provider == SearchProvider::Searxng
                || (provider == SearchProvider::DuckDuckGo && endpoint.is_some());
            let keyed = !hosted
                && (!provider.is_keyless()
                    || (provider == SearchProvider::Firecrawl && (env || generic)));
            let blocked = endpoint.is_some() && !hosted;
            let ready = !blocked
                && if hosted {
                    trusted
                } else {
                    !keyed || env || generic
                };
            let source = if hosted {
                "endpoint"
            } else if keyed && env {
                "environment"
            } else if keyed && generic {
                "config"
            } else {
                "default"
            };
            let reason = if blocked {
                "Clear the configured [search] base_url before selecting a different service."
                    .to_owned()
            } else if hosted && !ready {
                "Set [search] base_url to your trusted HTTP(S) search endpoint.".to_owned()
            } else if !ready {
                envs.first().map_or_else(
                    || "Set a dedicated [search] api_key.".to_owned(),
                    |key| format!("Set {key}."),
                )
            } else if provider == SearchProvider::Exa {
                "Hosted MCP with a limited keyless quota. No paid upgrade.".to_owned()
            } else if keyed {
                "Credential configured. Provider charges may apply.".to_owned()
            } else {
                "No API key required.".to_owned()
            };
            let mut capabilities = vec!["web".to_owned()];
            if matches!(
                provider,
                SearchProvider::DeepSeek | SearchProvider::DuckDuckGo
            ) {
                capabilities.push("image".into());
            }
            if provider == SearchProvider::DeepSeek {
                capabilities.push("fetch".into());
            }
            SearchSetupEntry {
                id: provider.as_str().into(),
                label: provider.display_name().into(),
                aliases: aliases.iter().map(|s| s.to_string()).collect(),
                capabilities,
                access: if hosted {
                    "self-hosted"
                } else if keyed {
                    "keyed"
                } else {
                    "keyless"
                }
                .into(),
                ready,
                reason,
                setup_url: url.map(str::to_owned),
                source: source.into(),
                editable,
            }
        })
        .collect()
}

fn options(resolved: SearchProvider, rows: Vec<SearchSetupEntry>) -> Vec<SearchProviderOption> {
    let mut options = vec![SearchProviderOption {
        id: SEARCH_PROVIDER_ANY.into(),
        label: "Any".into(),
        keyless: rows
            .iter()
            .find(|row| row.id == resolved.as_str())
            .is_some_and(|row| row.access != "keyed"),
    }];
    options.extend(
        rows.into_iter()
            .filter(|row| row.ready)
            .map(|row| SearchProviderOption {
                id: row.id,
                label: row.label,
                keyless: row.access != "keyed",
            }),
    );
    options
}

pub fn search_provider_options(
    resolved: SearchProvider,
    generic_key: Option<&str>,
) -> Vec<SearchProviderOption> {
    options(resolved, catalog(resolved, generic_key, None, true))
}

impl Config {
    pub fn search_setup_catalog(&self) -> Vec<SearchSetupEntry> {
        catalog(
            self.search_provider(),
            self.active_search_key(),
            self.search.as_ref().and_then(|s| s.base_url.as_deref()),
            !self.saved_search_provider_is_outranked(),
        )
    }

    pub fn image_search_setup_catalog(&self) -> [SearchSetupEntry; 2] {
        let editable = !self.search_layer_outranks_document;
        let owned = self.active_search_key().filter(|key| {
            self.search_provider() == SearchProvider::DeepSeek && !key.trim().is_empty()
        });
        let source = if let Some(key) = owned {
            if super::search_env_key().as_deref() == Some(key) {
                "environment"
            } else {
                "config"
            }
        } else if has_env("DEEPSEEK_API_KEY") {
            "environment"
        } else {
            "missing"
        };
        let ready = source != "missing";
        [
            SearchSetupEntry {
                id: "duckduckgo_images".into(),
                label: "DuckDuckGo Images".into(),
                aliases: vec!["ddg".into()],
                capabilities: vec!["image".into()],
                access: "keyless".into(),
                ready: true,
                reason: "duckduckgo.com".into(),
                setup_url: None,
                source: "default".into(),
                editable,
            },
            SearchSetupEntry {
                id: "deepseek_search".into(),
                label: "DeepSeek Search (images)".into(),
                aliases: vec!["deep-seek".into(), "deepseek-search".into()],
                capabilities: vec!["image".into()],
                access: "keyed".into(),
                ready,
                reason: if ready {
                    "Credential configured. Provider charges apply."
                } else {
                    "Set DEEPSEEK_API_KEY."
                }
                .into(),
                setup_url: SearchProvider::DeepSeek.setup().1.map(str::to_owned),
                source: source.into(),
                editable,
            },
        ]
    }

    pub(in crate::config) fn ready_search_providers(&self) -> Vec<SearchProviderOption> {
        options(self.search_provider(), self.search_setup_catalog())
    }

    pub fn select_search_provider(&mut self, provider: Option<SearchProvider>) -> SearchProvider {
        let previous = self.search_key_owner();
        let search = self.search.get_or_insert_with(Default::default);
        search.provider = provider;
        if provider.is_some() {
            search
                .third_party
                .get_or_insert(super::SearchThirdParty::Ask);
        }
        if self.search_key_owner() != previous
            && let Some(search) = self.search.as_mut()
        {
            search.api_key = None;
        }
        self.search_provider()
    }

    pub fn read_image_provider(path: Option<&std::path::Path>) -> anyhow::Result<Option<String>> {
        let path = crate::config_persistence::config_toml_path(path)?;
        let store = codewhale_config::ConfigStore::load(Some(path))?;
        let Some(body) = store.original_body() else {
            return Ok(None);
        };
        let doc = toml::from_str::<toml::Value>(body)?;
        Ok(doc
            .get("search")
            .and_then(|s| s.get("image_provider"))
            .and_then(toml::Value::as_str)
            .map(str::to_owned))
    }

    pub fn live_image_search_provider(&self) -> Option<String> {
        if !self.search_layer_outranks_document
            && let Ok(provider) = Self::read_image_provider(self.loaded_config_path.as_deref())
            && (provider.is_some() || self.loaded_config_path.is_some())
        {
            return provider;
        }
        self.search.as_ref().and_then(|s| s.image_provider.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::with_search_consent_env;

    #[test]
    fn automatic_firecrawl_access_matches_the_resolved_row() {
        with_search_consent_env(&[("FIRECRAWL_API_KEY", "configured")], || {
            let options = Config::default().search_provider_options();
            assert!(!options[0].keyless);
            assert!(
                !options
                    .iter()
                    .find(|option| option.id == "firecrawl")
                    .unwrap()
                    .keyless
            );
        });
        with_search_consent_env(&[], || {
            assert!(
                !search_provider_options(SearchProvider::Firecrawl, Some("configured"))[0].keyless
            );
        });
    }

    #[test]
    fn image_setup_tracks_only_image_credentials_and_document_precedence() {
        with_search_consent_env(&[], || {
            let mut config = Config::default();
            let search = config.search.get_or_insert_with(Default::default);
            search.provider = Some(SearchProvider::Tavily);
            search.api_key = Some("other-key".into());
            let [public, paid] = config.image_search_setup_catalog();
            assert_eq!(public.access, "keyless");
            assert!(!paid.ready);
            config.search.as_mut().unwrap().provider = Some(SearchProvider::DeepSeek);
            let [_, paid] = config.image_search_setup_catalog();
            assert!(paid.ready);
            assert_eq!(paid.source, "config");
            config.search_layer_outranks_document = true;
            assert!(
                config
                    .image_search_setup_catalog()
                    .iter()
                    .all(|entry| !entry.editable)
            );
        });
    }

    #[test]
    fn setup_separates_a_missing_key_from_a_trusted_endpoint() {
        with_search_consent_env(&[], || {
            let mut config = Config::default();
            let catalog = config.search_setup_catalog();
            assert!(catalog.iter().any(|row| row.id == "exa" && row.ready));
            assert!(catalog.iter().any(|row| row.id == "exa-api"
                && !row.ready
                && row.reason.contains("EXA_API_KEY")));
            config.search.get_or_insert_with(Default::default).base_url =
                Some("https://search.example.org".into());
            assert!(
                config
                    .search_provider_options()
                    .iter()
                    .any(|p| p.id == "searxng")
            );
            assert!(
                !config
                    .search_provider_options()
                    .iter()
                    .any(|p| p.id == "exa")
            );
        });
    }
    #[test]
    fn search_provider_options_offer_any_keyless_then_present_keys() {
        let ids = |options: Vec<SearchProviderOption>| -> Vec<String> {
            options.into_iter().map(|option| option.id).collect()
        };
        with_search_consent_env(&[], || {
            let options = search_provider_options(SearchProvider::Firecrawl, None);
            assert_eq!(options[0].label, "Any");
            assert!(options[0].keyless);
            assert_eq!(
                ids(options),
                [
                    "any",
                    "firecrawl",
                    "duckduckgo",
                    "bing",
                    "exa",
                    "baidu_html"
                ]
            );
            assert_eq!(
                ids(search_provider_options(
                    SearchProvider::Metaso,
                    Some("mk-1")
                )),
                [
                    "any",
                    "firecrawl",
                    "duckduckgo",
                    "bing",
                    "exa",
                    "baidu_html",
                    "metaso"
                ]
            );
            assert_eq!(
                ids(search_provider_options(
                    SearchProvider::Firecrawl,
                    Some("tvly-abc")
                )),
                [
                    "any",
                    "firecrawl",
                    "duckduckgo",
                    "bing",
                    "exa",
                    "baidu_html",
                    "tavily"
                ]
            );
            assert!(!search_provider_options(SearchProvider::Metaso, Some("mk-1"))[0].keyless);
        });
        with_search_consent_env(&[("SERPLY_API_KEY", "s"), ("TAVILY_API_KEY", "t")], || {
            let options = search_provider_options(SearchProvider::Firecrawl, None);
            assert_eq!(
                ids(options.clone()),
                [
                    "any",
                    "firecrawl",
                    "duckduckgo",
                    "bing",
                    "exa",
                    "baidu_html",
                    "tavily",
                    "serply"
                ]
            );
            assert!(options.iter().skip(6).all(|option| !option.keyless));
        });
    }
}
