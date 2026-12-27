//! Web-search provider configuration types.
//!
//! Self-contained `[search]` table types extracted verbatim from `config.rs`.
//! Re-exported from `crate::config` via `pub use search::*;` so existing
//! `crate::config::SearchProvider` (and sibling) paths resolve unchanged
//! (#3311).

use serde::{Deserialize, Serialize};

/// Search provider enumeration — selects the first backend `web_search` uses.
/// API-backed providers may visibly degrade through DuckDuckGo → Bing after
/// runtime failure or an empty result. Configuration and
/// network-policy errors fail closed without crossing providers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchProvider {
    /// Bing HTML scraping. No API key needed.
    Bing,
    /// DuckDuckGo HTML scraping with Bing fallback. No API key needed.
    #[serde(alias = "duckduckgo")]
    DuckDuckGo,
    /// Firecrawl Search API. Works keyless on Firecrawl Cloud with a bounded
    /// per-IP quota; `[search] api_key` or `FIRECRAWL_API_KEY` raises limits.
    #[default]
    Firecrawl,
    /// Tavily AI Search API (<https://tavily.com>). Requires api_key.
    Tavily,
    /// Bocha AI Search API (<https://bochaai.com>). Requires api_key.
    Bocha,
    /// Metaso AI Search API (<https://metaso.cn>). Requires `[search] api_key`
    /// or the `METASO_API_KEY` env var.
    #[serde(alias = "metaso")]
    Metaso,
    /// SearXNG JSON search API. Requires a trusted/self-hosted `base_url`.
    #[serde(alias = "searx", alias = "searx-ng", alias = "searx_ng")]
    Searxng,
    /// Baidu AI Search API (<https://qianfan.baidubce.com>). Requires api_key.
    #[serde(
        alias = "baidu-search",
        alias = "baidu_ai_search",
        alias = "baidu_search",
        alias = "baidu-ai-search"
    )]
    Baidu,
    #[serde(alias = "baidu-html", alias = "baiduhtml")]
    BaiduHtml,
    /// Volcengine Ark web_search via Responses API. Requires api_key.
    /// Free tier: 20K queries/month per API key. Falls back to
    /// `VOLCENGINE_API_KEY` / `VOLCENGINE_ARK_API_KEY` / `ARK_API_KEY`
    /// env vars when `[search] api_key` is not set.
    #[serde(
        alias = "volcengine",
        alias = "ark",
        alias = "volc",
        alias = "volcengine-ark",
        alias = "volcengine_ark",
        alias = "volc-ark"
    )]
    Volcengine,
    /// Sofya web search API (<https://sofya.co>). Requires api_key
    /// (`ay_live_...`). Returns full extracted page content rather than
    /// snippets; falls back to the `SOFYA_API_KEY` env var when
    /// `[search] api_key` is not set.
    Sofya,
    /// Serply Google search API (<https://serply.io>). Requires api_key;
    /// returns Google organic results with snippets. Falls back to the
    /// `SERPLY_API_KEY` env var when `[search] api_key` is not set.
    Serply,
    /// DeepSeek Search API (<https://api-docs.deepseek.com/guides/search>). Requires api_key.
    #[serde(rename = "deepseek", alias = "deep-seek", alias = "deepseek-search")]
    DeepSeek,
    /// SearchApi Google SERP API (<https://www.searchapi.io>). Requires api_key;
    /// returns Google organic results with snippets. Falls back to the
    /// `SEARCHAPI_API_KEY` env var when `[search] api_key` is not set.
    #[serde(rename = "searchapi", alias = "search-api", alias = "search_api")]
    SearchApi,
    /// SpecStream web search API (<https://specstream.ai/docs>). Requires
    /// api_key; returns ranked web sources with snippets. Falls back to the
    /// `SPECSTREAM_API_KEY` env var when `[search] api_key` is not set.
    #[serde(rename = "specstream", alias = "spec-stream", alias = "spec_stream")]
    SpecStream,
    /// TinySearch, TinyFish's web search API for agents
    /// (<https://docs.tinyfish.ai>). Requires api_key; returns ranked results
    /// with snippets. Falls back to the `TINYFISH_API_KEY` env var when
    /// `[search] api_key` is not set.
    #[serde(
        rename = "tinyfish",
        alias = "tiny-fish",
        alias = "tiny_fish",
        alias = "tinysearch"
    )]
    TinyFish,
    /// Olostep web search API (<https://docs.olostep.com/features/search>).
    /// Requires api_key; returns ranked links with titles and descriptions.
    /// Falls back to the `OLOSTEP_API_KEY` env var when `[search] api_key` is
    /// not set.
    #[serde(rename = "olostep")]
    Olostep,
}

impl SearchProvider {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "bing" => Some(Self::Bing),
            "duckduckgo" | "duck-duck-go" | "duck_duck_go" | "ddg" => Some(Self::DuckDuckGo),
            "firecrawl" | "fire-crawl" | "fire_crawl" => Some(Self::Firecrawl),
            "tavily" => Some(Self::Tavily),
            "bocha" => Some(Self::Bocha),
            "metaso" => Some(Self::Metaso),
            "searxng" | "searx" | "searx-ng" | "searx_ng" => Some(Self::Searxng),
            "baidu" | "baidu-search" | "baidu_search" | "baidu-ai-search" | "baidu_ai_search" => {
                Some(Self::Baidu)
            }
            "baidu_html" | "baidu-html" | "baiduhtml" => Some(Self::BaiduHtml),
            "volcengine" | "ark" | "volc" | "volcengine-ark" => Some(Self::Volcengine),
            "sofya" => Some(Self::Sofya),
            "serply" => Some(Self::Serply),
            "deepseek" | "deep-seek" | "deepseek-search" => Some(Self::DeepSeek),
            "searchapi" | "search-api" | "search_api" => Some(Self::SearchApi),
            "specstream" | "spec-stream" | "spec_stream" => Some(Self::SpecStream),
            "tinyfish" | "tiny-fish" | "tiny_fish" | "tinysearch" => Some(Self::TinyFish),
            "olostep" => Some(Self::Olostep),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bing => "bing",
            Self::DuckDuckGo => "duckduckgo",
            Self::Firecrawl => "firecrawl",
            Self::Tavily => "tavily",
            Self::Bocha => "bocha",
            Self::Metaso => "metaso",
            Self::Searxng => "searxng",
            Self::Baidu => "baidu",
            Self::BaiduHtml => "baidu_html",
            Self::Volcengine => "volcengine",
            Self::Sofya => "sofya",
            Self::Serply => "serply",
            Self::DeepSeek => "deepseek",
            Self::SearchApi => "searchapi",
            Self::SpecStream => "specstream",
            Self::TinyFish => "tinyfish",
            Self::Olostep => "olostep",
        }
    }

    #[must_use]
    pub fn names_hint() -> &'static str {
        "bing, duckduckgo, firecrawl, tavily, bocha, metaso, searxng, baidu, baidu_html, volcengine, sofya, serply, deepseek, searchapi, specstream, tinyfish, olostep"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchProviderSource {
    Default,
    Config,
    EnvOverride,
    /// Autodetected from a Tavily key signal: `TAVILY_API_KEY`, or a generic
    /// `[search] api_key` / `CODEWHALE_SEARCH_API_KEY` value in the `tvly-`
    /// family. Runtime-only — resolution never writes `[search] provider`.
    TavilyKey,
}

impl SearchProviderSource {
    /// One honest source token for doctor, `/config`, and the runtime GET
    /// route. `tavily key` names where the signal came from without claiming a
    /// disk pin or naming `TAVILY_API_KEY` when the winner was a `tvly-`
    /// generic key.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Config => "config",
            Self::EnvOverride => "env override",
            Self::TavilyKey => "tavily key",
        }
    }
}

/// Tavily issues keys in the `tvly-` family; the Tavily error copy already
/// says so. Applied to **generic** keys only — a dedicated `TAVILY_API_KEY`
/// is honored as-is, however it is shaped.
#[must_use]
pub fn looks_like_tavily_key(value: &str) -> bool {
    value.trim().starts_with("tvly-")
}

/// `TAVILY_API_KEY`, read at request time. Deliberately never merged into
/// [`SearchConfig::api_key`]: that generic slot is shared by every provider,
/// so merging would hand a Tavily key to Firecrawl (or the reverse) the moment
/// the operator pins a different provider.
#[must_use]
pub fn tavily_env_key() -> Option<String> {
    std::env::var("TAVILY_API_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub(super) fn search_env_provider() -> Option<SearchProvider> {
    std::env::var("CODEWHALE_SEARCH_PROVIDER")
        .or_else(|_| std::env::var("DEEPSEEK_SEARCH_PROVIDER"))
        .ok()
        .and_then(|raw| SearchProvider::parse(&raw))
}

pub(super) fn search_env_key() -> Option<String> {
    std::env::var("CODEWHALE_SEARCH_API_KEY")
        .or_else(|_| std::env::var("DEEPSEEK_SEARCH_API_KEY"))
        .ok()
        .filter(|value| !value.trim().is_empty())
}

/// The key a Tavily request should send.
///
/// Dedicated env wins over the generic `[search] api_key` so resolution and
/// the request agree on one key: `[search] api_key` is shared, and a
/// Firecrawl `fc-` / sentinel generic value must never be POSTed to
/// `api.tavily.com`. The generic fallback is prefix-gated, which is what
/// stops `CODEWHALE_SEARCH_API_KEY=doctor-offline-search-sentinel` from
/// autodetecting Tavily.
#[must_use]
pub fn tavily_key_from(search_api_key: Option<&str>) -> Option<String> {
    if let Some(env_key) = tavily_env_key() {
        return Some(env_key);
    }
    search_api_key
        .map(str::trim)
        .filter(|value| !value.is_empty() && looks_like_tavily_key(value))
        .map(str::to_string)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchProviderResolution {
    pub provider: SearchProvider,
    pub source: SearchProviderSource,
}

/// Web search provider configuration (`[search]` table in config.toml).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct SearchConfig {
    /// Search provider. Default: keyless `firecrawl`.
    #[serde(default)]
    pub provider: Option<SearchProvider>,
    /// Optional search endpoint. With `duckduckgo`, this is a
    /// DuckDuckGo-compatible HTML endpoint. With `searxng`, this is the trusted
    /// SearXNG instance root or `/search` endpoint.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Optional for Firecrawl; required for Tavily, Bocha, Metaso, Baidu, Volcengine, Sofya, Serply, DeepSeek, SearchApi, SpecStream, TinyFish, or Olostep.
    /// Metaso also falls back to the `METASO_API_KEY` env var.
    /// Baidu also falls back to `BAIDU_SEARCH_API_KEY` env var.
    /// Serply also falls back to the `SERPLY_API_KEY` env var.
    /// SearchApi also falls back to the `SEARCHAPI_API_KEY` env var.
    /// SpecStream also falls back to the `SPECSTREAM_API_KEY` env var.
    /// TinyFish also falls back to the `TINYFISH_API_KEY` env var.
    /// Olostep also falls back to the `OLOSTEP_API_KEY` env var.
    /// Volcengine also falls back to `VOLCENGINE_API_KEY` / `VOLCENGINE_ARK_API_KEY` / `ARK_API_KEY` env vars.
    ///
    /// This slot is shared across providers. `TAVILY_API_KEY` is **not**
    /// merged into it — Tavily reads its dedicated env at request time
    /// ([`tavily_key_from`]) so pinning another provider never forwards a
    /// Tavily key, and a `tvly-` value here can autodetect Tavily without a
    /// disk write.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Whether the active route's provider-native search runs ahead of the
    /// search provider. Unset: native search leads only when no provider is
    /// configured, so a pinned provider always wins; see
    /// [`crate::config::Config::search_native`].
    #[serde(default)]
    pub native: Option<bool>,
    #[serde(default)]
    pub third_party: Option<SearchThirdParty>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchThirdParty {
    #[default]
    Ask,
    On,
    Off,
}

impl SearchThirdParty {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ask" => Some(Self::Ask),
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchThirdPartySource {
    Default,
    Config,
    Implied,
}

impl SearchThirdPartySource {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Config => "config",
            Self::Implied => "implied",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchThirdPartyResolution {
    pub value: SearchThirdParty,
    pub source: SearchThirdPartySource,
}

impl SearchThirdPartyResolution {
    #[must_use]
    pub fn with_persisted(
        persisted: Option<PersistedSearchChoice>,
        loaded: Option<SearchThirdParty>,
        implied: bool,
    ) -> Self {
        let explicit = match persisted {
            Some(choice) => choice.third_party,
            None => loaded,
        };
        Self::resolve(
            explicit,
            implied || persisted.is_some_and(|choice| choice.provider.is_some()),
        )
    }

    #[must_use]
    pub fn resolve(explicit: Option<SearchThirdParty>, implied: bool) -> Self {
        match explicit {
            Some(value) => Self {
                value,
                source: SearchThirdPartySource::Config,
            },
            None if implied => Self {
                value: SearchThirdParty::On,
                source: SearchThirdPartySource::Implied,
            },
            None => Self {
                value: SearchThirdParty::Ask,
                source: SearchThirdPartySource::Default,
            },
        }
    }
}

impl SearchProvider {
    #[must_use]
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Bing => "Bing",
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Firecrawl => "Firecrawl",
            Self::Tavily => "Tavily",
            Self::Bocha => "Bocha",
            Self::Metaso => "Metaso",
            Self::Searxng => "SearXNG",
            Self::Baidu => "Baidu",
            Self::BaiduHtml => "Baidu HTML",
            Self::Volcengine => "Volcengine",
            Self::Sofya => "Sofya",
            Self::Serply => "Serply",
            Self::DeepSeek => "DeepSeek",
            Self::SearchApi => "SearchApi",
            Self::SpecStream => "SpecStream",
            Self::TinyFish => "TinyFish",
            Self::Olostep => "Olostep",
        }
    }

    #[must_use]
    pub fn is_keyless(self) -> bool {
        matches!(
            self,
            Self::Bing | Self::DuckDuckGo | Self::BaiduHtml | Self::Firecrawl
        )
    }

    fn dedicated_key_envs(self) -> &'static [&'static str] {
        match self {
            Self::Tavily => &["TAVILY_API_KEY"],
            Self::Metaso => &["METASO_API_KEY"],
            Self::Baidu => &["BAIDU_SEARCH_API_KEY"],
            Self::Volcengine => &[
                "VOLCENGINE_API_KEY",
                "VOLCENGINE_ARK_API_KEY",
                "ARK_API_KEY",
            ],
            Self::Sofya => &["SOFYA_API_KEY"],
            Self::Serply => &["SERPLY_API_KEY"],
            Self::SearchApi => &["SEARCHAPI_API_KEY"],
            Self::SpecStream => &["SPECSTREAM_API_KEY"],
            Self::TinyFish => &["TINYFISH_API_KEY"],
            Self::Olostep => &["OLOSTEP_API_KEY"],
            Self::DeepSeek => &["DEEPSEEK_API_KEY"],
            _ => &[],
        }
    }
}

pub const SEARCH_PROVIDER_ANY: &str = "any";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchProviderOption {
    pub id: String,
    pub label: String,
    pub keyless: bool,
}

const KEYED_PROVIDER_ORDER: [SearchProvider; 12] = [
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
    SearchProvider::Olostep,
];

#[must_use]
pub fn is_dedicated_search_key_env(name: &str) -> bool {
    KEYED_PROVIDER_ORDER
        .iter()
        .any(|provider| provider.dedicated_key_envs().contains(&name))
}

#[must_use]
pub fn search_provider_options(
    resolved: SearchProvider,
    generic_key: Option<&str>,
) -> Vec<SearchProviderOption> {
    let has_env = |name: &str| {
        std::env::var(name)
            .ok()
            .is_some_and(|value| !value.trim().is_empty())
    };
    let generic_key = generic_key.map(str::trim).filter(|key| !key.is_empty());
    let mut options = vec![SearchProviderOption {
        id: SEARCH_PROVIDER_ANY.to_string(),
        label: "Any".to_string(),
        keyless: resolved.is_keyless(),
    }];
    for provider in [
        SearchProvider::Firecrawl,
        SearchProvider::DuckDuckGo,
        SearchProvider::Bing,
    ] {
        options.push(SearchProviderOption {
            id: provider.as_str().to_string(),
            label: provider.display_name().to_string(),
            keyless: true,
        });
    }
    for provider in KEYED_PROVIDER_ORDER {
        let keyed = provider
            .dedicated_key_envs()
            .iter()
            .any(|name| has_env(name))
            || (generic_key.is_some() && provider == resolved)
            || (provider == SearchProvider::Tavily
                && generic_key.is_some_and(looks_like_tavily_key));
        if keyed {
            options.push(SearchProviderOption {
                id: provider.as_str().to_string(),
                label: provider.display_name().to_string(),
                keyless: false,
            });
        }
    }
    options
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PersistedSearchChoice {
    pub third_party: Option<SearchThirdParty>,
    pub provider: Option<SearchProvider>,
}

pub(super) fn layer_search(
    base: Option<SearchConfig>,
    over: Option<SearchConfig>,
    base_outranks_document: bool,
) -> Option<SearchConfig> {
    let base_is_off = base_outranks_document
        && base.as_ref().and_then(|search| search.third_party) == Some(SearchThirdParty::Off);
    let mut search = over.or(base)?;
    if base_is_off {
        search.third_party = Some(SearchThirdParty::Off);
    }
    Some(search)
}

impl super::Config {
    #[must_use]
    pub fn third_party_search_is_locked_off(&self) -> bool {
        self.search_layer_outranks_document
            && self.search.as_ref().and_then(|search| search.third_party)
                == Some(SearchThirdParty::Off)
    }

    #[must_use]
    pub fn saved_search_provider_is_outranked(&self) -> bool {
        self.search_layer_outranks_document || search_env_provider().is_some()
    }

    #[must_use]
    pub fn applicable_search_choice(&self, saved: PersistedSearchChoice) -> PersistedSearchChoice {
        PersistedSearchChoice {
            provider: saved
                .provider
                .filter(|_| !self.saved_search_provider_is_outranked()),
            ..saved
        }
    }

    #[must_use]
    pub fn saved_search_choice(
        &self,
        config_path: Option<&std::path::Path>,
    ) -> Option<PersistedSearchChoice> {
        let path = crate::config_persistence::config_toml_path(config_path).ok()?;
        let saved = read_persisted_search_choice(&path).ok()?;
        Some(self.applicable_search_choice(saved))
    }

    #[must_use]
    pub fn live_search_provider_resolution(
        &self,
        config_path: Option<&std::path::Path>,
    ) -> SearchProviderResolution {
        self.saved_search_choice(config_path)
            .and_then(|saved| saved.provider)
            .map_or_else(
                || self.search_provider_resolution(),
                |provider| SearchProviderResolution {
                    provider,
                    source: SearchProviderSource::Config,
                },
            )
    }

    #[must_use]
    pub fn live_search_third_party_resolution(
        &self,
        config_path: Option<&std::path::Path>,
    ) -> SearchThirdPartyResolution {
        if self.third_party_search_is_locked_off() {
            return SearchThirdPartyResolution::resolve(Some(SearchThirdParty::Off), false);
        }
        SearchThirdPartyResolution::with_persisted(
            self.saved_search_choice(config_path),
            self.search.as_ref().and_then(|search| search.third_party),
            self.search_consent_implied(),
        )
    }
}

pub fn read_persisted_search_choice(
    path: &std::path::Path,
) -> std::io::Result<PersistedSearchChoice> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PersistedSearchChoice::default());
        }
        Err(error) => return Err(error),
    };
    let document: toml::Value = toml::from_str(&raw)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let search = document.get("search").and_then(toml::Value::as_table);
    let string_key = |key: &str| {
        search
            .and_then(|table| table.get(key))
            .and_then(toml::Value::as_str)
    };
    Ok(PersistedSearchChoice {
        third_party: string_key("third_party").and_then(SearchThirdParty::parse),
        provider: string_key("provider").and_then(SearchProvider::parse),
    })
}

#[cfg(test)]
mod tests {
    use super::super::Config;
    use super::super::tests::with_search_consent_env;
    use super::{
        KEYED_PROVIDER_ORDER, SearchProvider, SearchThirdParty, is_dedicated_search_key_env,
        search_provider_options,
    };
    use crate::test_support::EnvVarGuard;

    #[test]
    fn a_saved_search_provider_applies_unless_a_higher_layer_sets_search() {
        with_search_consent_env(&[], || {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("config.toml");
            let managed = dir.path().join("managed.toml");
            std::fs::write(
                &path,
                "[search]\nprovider = \"bing\"\n[profiles.work.search]\nprovider = \"sofya\"\n[profiles.plain]\n",
            )
            .expect("write");
            std::fs::write(&managed, "[search]\nprovider = \"duckduckgo\"\n").expect("write");
            let resolve = |profile: Option<&str>| {
                let config = Config::load(Some(path.clone()), profile).expect("load");
                let live = config.live_search_provider_resolution(Some(&path));
                assert_eq!(live, config.search_provider_resolution(), "{profile:?}");
                (
                    live.provider,
                    config.saved_search_choice(Some(&path)).unwrap().provider,
                )
            };
            let saved = Some(SearchProvider::Bing);
            let unmanaged = EnvVarGuard::remove("CODEWHALE_MANAGED_CONFIG_PATH");
            assert_eq!(resolve(None), (SearchProvider::Bing, saved));
            assert_eq!(resolve(Some("plain")), (SearchProvider::Bing, saved));
            assert_eq!(resolve(Some("work")), (SearchProvider::Sofya, None));
            {
                let _env = EnvVarGuard::set("CODEWHALE_SEARCH_PROVIDER", "serply");
                assert_eq!(resolve(None), (SearchProvider::Serply, None));
            }
            drop(unmanaged);
            let _managed = EnvVarGuard::set("CODEWHALE_MANAGED_CONFIG_PATH", &managed);
            assert_eq!(resolve(None), (SearchProvider::DuckDuckGo, None));
        });
    }

    #[test]
    fn baidu_html_search_provider_aliases_parse_and_round_trip() {
        for value in ["baidu_html", "baidu-html", "baiduhtml", "Baidu_Html"] {
            assert_eq!(
                SearchProvider::parse(value),
                Some(SearchProvider::BaiduHtml),
                "{value}"
            );
        }
        assert_eq!(SearchProvider::BaiduHtml.as_str(), "baidu_html");
        assert!(SearchProvider::BaiduHtml.is_keyless());
        let json = serde_json::to_string(&SearchProvider::BaiduHtml).expect("serialize");
        assert_eq!(json, "\"baidu_html\"");
        let decoded: SearchProvider = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded, SearchProvider::BaiduHtml);
    }

    #[test]
    fn third_party_search_off_in_any_layer_holds() {
        with_search_consent_env(&[], || {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("config.toml");
            let managed = dir.path().join("managed.toml");
            let _managed = EnvVarGuard::set("CODEWHALE_MANAGED_CONFIG_PATH", &managed);
            let off = "third_party = \"off\"";
            let on = "third_party = \"on\"";
            let pin = "provider = \"bing\"";
            for (user, profile, overlay, expected) in [
                ("", "", off, SearchThirdParty::Off),
                (on, "", off, SearchThirdParty::Off),
                (pin, "", off, SearchThirdParty::Off),
                (on, on, off, SearchThirdParty::Off),
                (off, "", on, SearchThirdParty::Off),
                (off, "", pin, SearchThirdParty::Off),
                (on, off, "", SearchThirdParty::Off),
                (on, off, pin, SearchThirdParty::Off),
                (on, off, on, SearchThirdParty::Off),
                (on, pin, "", SearchThirdParty::On),
                (on, "", pin, SearchThirdParty::On),
            ] {
                let table = |name: &str, body: &str| {
                    if body.is_empty() {
                        String::new()
                    } else {
                        format!("[{name}]\n{body}\n")
                    }
                };
                std::fs::write(
                    &path,
                    format!(
                        "{}[profiles.work]\n{}",
                        table("search", user),
                        table("profiles.work.search", profile)
                    ),
                )
                .expect("write config");
                std::fs::write(&managed, table("search", overlay)).expect("write managed");
                let config = Config::load(Some(path.clone()), Some("work")).expect("load");
                assert_eq!(
                    config.live_search_third_party_resolution(Some(&path)).value,
                    expected,
                    "user={user:?} profile={profile:?} managed={overlay:?}"
                );
            }
        });
    }

    #[test]
    fn explicit_specstream_search_provider_is_preserved() {
        let config: Config = toml::from_str(
            r#"
            [search]
            provider = "specstream"
            "#,
        )
        .expect("specstream search config");

        assert_eq!(
            config.search.and_then(|search| search.provider),
            Some(SearchProvider::SpecStream)
        );
    }

    #[test]
    fn specstream_search_provider_parses_aliases_and_round_trips() {
        for value in ["specstream", "SpecStream", "spec-stream", "spec_stream"] {
            assert_eq!(
                SearchProvider::parse(value),
                Some(SearchProvider::SpecStream),
                "{value}"
            );
        }
        assert_eq!(SearchProvider::SpecStream.as_str(), "specstream");
        let json = serde_json::to_string(&SearchProvider::SpecStream).expect("serialize");
        assert_eq!(json, "\"specstream\"");
        assert_eq!(
            serde_json::from_str::<SearchProvider>(&json).expect("deserialize"),
            SearchProvider::SpecStream
        );
    }

    #[test]
    fn specstream_is_a_keyed_choice_and_never_the_default() {
        assert_eq!(SearchProvider::default(), SearchProvider::Firecrawl);
        assert!(KEYED_PROVIDER_ORDER.contains(&SearchProvider::SpecStream));
        assert!(!SearchProvider::SpecStream.is_keyless());
        assert!(is_dedicated_search_key_env("SPECSTREAM_API_KEY"));
        assert!(!is_dedicated_search_key_env("AWS_SECRET_ACCESS_KEY"));
        let options = search_provider_options(SearchProvider::SpecStream, Some("ss-1"));
        let last = options.last().expect("the configured provider is offered");
        assert_eq!(
            (last.id.as_str(), last.label.as_str(), last.keyless),
            ("specstream", "SpecStream", false)
        );
        assert!(!options[0].keyless);
    }

    #[test]
    fn a_specstream_key_alone_does_not_select_specstream() {
        with_search_consent_env(&[], || {
            let _key = EnvVarGuard::set("SPECSTREAM_API_KEY", "synthetic-specstream-key");
            assert_eq!(
                Config::default().search_provider_resolution().provider,
                SearchProvider::Firecrawl
            );
        });
    }

    #[test]
    fn tinyfish_search_provider_parses_aliases_and_round_trips() {
        for value in [
            "tinyfish",
            "TinyFish",
            "tiny-fish",
            "tiny_fish",
            "tinysearch",
        ] {
            assert_eq!(
                SearchProvider::parse(value),
                Some(SearchProvider::TinyFish),
                "{value}"
            );
        }
        assert_eq!(SearchProvider::TinyFish.as_str(), "tinyfish");
        let json = serde_json::to_string(&SearchProvider::TinyFish).expect("serialize");
        assert_eq!(json, "\"tinyfish\"");
        let config: Config = toml::from_str(
            r#"
            [search]
            provider = "tinysearch"
            "#,
        )
        .expect("tinyfish search config");
        assert_eq!(
            config.search.and_then(|search| search.provider),
            Some(SearchProvider::TinyFish)
        );
    }

    #[test]
    fn tinyfish_follows_the_older_keyed_choices_and_is_never_the_default() {
        assert_eq!(
            KEYED_PROVIDER_ORDER[KEYED_PROVIDER_ORDER.len() - 2],
            SearchProvider::TinyFish
        );
        assert!(!SearchProvider::TinyFish.is_keyless());
        assert!(is_dedicated_search_key_env("TINYFISH_API_KEY"));
        let options = search_provider_options(SearchProvider::TinyFish, Some("tf-1"));
        let last = options.last().expect("the configured provider is offered");
        assert_eq!(
            (last.id.as_str(), last.label.as_str(), last.keyless),
            ("tinyfish", "TinyFish", false)
        );
    }

    #[test]
    fn a_tinyfish_key_alone_does_not_select_tinyfish() {
        with_search_consent_env(&[], || {
            let _key = EnvVarGuard::set("TINYFISH_API_KEY", "synthetic-tinyfish-key");
            assert_eq!(
                Config::default().search_provider_resolution().provider,
                SearchProvider::Firecrawl
            );
        });
    }

    #[test]
    fn explicit_olostep_search_provider_is_preserved() {
        let config: Config = toml::from_str(
            r#"
            [search]
            provider = "olostep"
            "#,
        )
        .expect("olostep search config");

        assert_eq!(
            config.search.and_then(|search| search.provider),
            Some(SearchProvider::Olostep)
        );
    }

    #[test]
    fn olostep_search_provider_parses_and_round_trips() {
        for value in ["olostep", "Olostep", " OLOSTEP "] {
            assert_eq!(
                SearchProvider::parse(value),
                Some(SearchProvider::Olostep),
                "{value}"
            );
        }
        assert_eq!(SearchProvider::Olostep.as_str(), "olostep");
        let json = serde_json::to_string(&SearchProvider::Olostep).expect("serialize");
        assert_eq!(json, "\"olostep\"");
        assert_eq!(
            serde_json::from_str::<SearchProvider>(&json).expect("deserialize"),
            SearchProvider::Olostep
        );
    }

    #[test]
    fn olostep_is_the_last_keyed_choice_and_never_the_default() {
        assert_eq!(SearchProvider::default(), SearchProvider::Firecrawl);
        assert_eq!(KEYED_PROVIDER_ORDER.last(), Some(&SearchProvider::Olostep));
        assert!(!SearchProvider::Olostep.is_keyless());
        assert!(is_dedicated_search_key_env("OLOSTEP_API_KEY"));
        let options = search_provider_options(SearchProvider::Olostep, Some("ol-1"));
        let last = options.last().expect("the configured provider is offered");
        assert_eq!(
            (last.id.as_str(), last.label.as_str(), last.keyless),
            ("olostep", "Olostep", false)
        );
        assert!(!options[0].keyless);
    }
}
