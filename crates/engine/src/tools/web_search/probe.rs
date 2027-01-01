use codewhale_runtime::config::SearchProvider;

use super::{
    BAIDU_ENDPOINT, BAIDU_HTML_ENDPOINT, BING_ENDPOINT, BOCHA_ENDPOINT, DUCKDUCKGO_ENDPOINT,
    FIRECRAWL_ENDPOINT, METASO_ENDPOINT, SEARCHAPI_ENDPOINT, SERPLY_ENDPOINT, SOFYA_ENDPOINT,
    TAVILY_ENDPOINT, VOLCENGINE_RESPONSES_ENDPOINT, configured_search_base_url, serpapi,
    specstream, tinyfish,
};
use super::{BAIDU_HTML_HOST, BING_HOST, BackendId};
use crate::tools::web::deepseek::SEARCH_ENDPOINT as DEEPSEEK_ENDPOINT;

/// Credential-free endpoint selected for an explicit doctor reachability
/// probe. The ordinary search request builders remain the source of truth for
/// provider endpoints; doctor borrows those endpoints without constructing a
/// query or reading an API key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchProbeTarget {
    pub url: reqwest::Url,
    pub host: String,
}

/// Safe configuration failures for a search reachability probe.
///
/// These variants deliberately carry no configured URL: userinfo, paths, and
/// query strings may contain credentials and must never be echoed by doctor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchProbeTargetError {
    Missing,
    Unsupported,
    Invalid,
}

/// Resolve the configured provider's transport endpoint for doctor.
///
/// Built-in endpoints keep their known request path. User-configured
/// DuckDuckGo-compatible and SearXNG URLs are reduced to their HTTP(S)
/// authority so the probe cannot transmit userinfo, path/query credentials,
/// or a real search query.
pub fn search_probe_target(
    provider: SearchProvider,
    base_url: Option<&str>,
) -> Result<SearchProbeTarget, SearchProbeTargetError> {
    let configured_base_url = configured_search_base_url(base_url);
    if configured_base_url.is_some()
        && !matches!(
            provider,
            SearchProvider::DuckDuckGo | SearchProvider::Searxng
        )
    {
        return Err(SearchProbeTargetError::Unsupported);
    }

    let (raw, configured) = match provider {
        SearchProvider::Bing => (BING_ENDPOINT, false),
        SearchProvider::DuckDuckGo => (
            configured_base_url.unwrap_or(DUCKDUCKGO_ENDPOINT),
            configured_base_url.is_some(),
        ),
        SearchProvider::Firecrawl => (FIRECRAWL_ENDPOINT, false),
        SearchProvider::Tavily => (TAVILY_ENDPOINT, false),
        SearchProvider::Bocha => (BOCHA_ENDPOINT, false),
        SearchProvider::Metaso => (METASO_ENDPOINT, false),
        SearchProvider::Searxng => (
            configured_base_url.ok_or(SearchProbeTargetError::Missing)?,
            true,
        ),
        SearchProvider::Baidu => (BAIDU_ENDPOINT, false),
        SearchProvider::BaiduHtml => (BAIDU_HTML_ENDPOINT, false),
        SearchProvider::Volcengine => (VOLCENGINE_RESPONSES_ENDPOINT, false),
        SearchProvider::Sofya => (SOFYA_ENDPOINT, false),
        SearchProvider::Serply => (SERPLY_ENDPOINT, false),
        SearchProvider::DeepSeek => (DEEPSEEK_ENDPOINT, false),
        SearchProvider::SearchApi => (SEARCHAPI_ENDPOINT, false),
        SearchProvider::SpecStream => (specstream::ENDPOINT, false),
        SearchProvider::TinyFish => (tinyfish::ENDPOINT, false),
        SearchProvider::Exa => (super::exa::MCP, false),
        SearchProvider::ExaApi => (super::exa::API, false),
        SearchProvider::SerpApi => (serpapi::ENDPOINT, false),
    };

    let mut url = reqwest::Url::parse(raw).map_err(|_| SearchProbeTargetError::Invalid)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(SearchProbeTargetError::Invalid);
    }

    url.set_fragment(None);
    url.set_query(None);
    if configured {
        url.set_username("")
            .map_err(|_| SearchProbeTargetError::Invalid)?;
        url.set_password(None)
            .map_err(|_| SearchProbeTargetError::Invalid)?;
        url.set_path("/");
    }
    let host = url
        .host_str()
        .ok_or(SearchProbeTargetError::Invalid)?
        .to_string();

    Ok(SearchProbeTarget { url, host })
}

pub(super) const fn default_backend_host(backend: BackendId) -> Option<&'static str> {
    match backend {
        BackendId::ProviderNative => None,
        BackendId::Bing => Some(BING_HOST),
        BackendId::DuckDuckGo => Some("html.duckduckgo.com"),
        BackendId::Firecrawl => Some("api.firecrawl.dev"),
        BackendId::Tavily => Some("api.tavily.com"),
        BackendId::Bocha => Some("api.bochaai.com"),
        BackendId::Metaso => Some("metaso.cn"),
        BackendId::Searxng => None,
        BackendId::Baidu => Some("qianfan.baidubce.com"),
        BackendId::BaiduHtml => Some(BAIDU_HTML_HOST),
        BackendId::Volcengine => Some("ark.cn-beijing.volces.com"),
        BackendId::Sofya => Some("sofya.co"),
        BackendId::Serply => Some("api.serply.io"),
        BackendId::DeepSeek => Some("api.deepseek.com"),
        BackendId::SearchApi => Some("www.searchapi.io"),
        BackendId::SpecStream => Some("api.specstream.ai"),
        BackendId::TinyFish => Some("api.search.tinyfish.ai"),
        BackendId::Exa => Some("mcp.exa.ai"),
        BackendId::ExaApi => Some("api.exa.ai"),
        BackendId::SerpApi => Some(serpapi::HOST),
    }
}
