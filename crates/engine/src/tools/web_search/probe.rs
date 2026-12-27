use codewhale_runtime::config::SearchProvider;

use super::{
    BAIDU_ENDPOINT, BAIDU_HTML_ENDPOINT, BING_ENDPOINT, BOCHA_ENDPOINT, DUCKDUCKGO_ENDPOINT,
    FIRECRAWL_ENDPOINT, METASO_ENDPOINT, SEARCHAPI_ENDPOINT, SERPLY_ENDPOINT, SOFYA_ENDPOINT,
    TAVILY_ENDPOINT, VOLCENGINE_RESPONSES_ENDPOINT, configured_search_base_url, olostep,
    specstream, tinyfish,
};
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
        SearchProvider::Olostep => (olostep::ENDPOINT, false),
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

#[cfg(test)]
mod tests {
    use codewhale_runtime::config::SearchProvider;

    use super::{SearchProbeTargetError, search_probe_target};

    #[test]
    fn doctor_search_probe_targets_cover_every_builtin_provider() {
        let cases = [
            (SearchProvider::Bing, "https://www.bing.com/search"),
            (
                SearchProvider::DuckDuckGo,
                "https://html.duckduckgo.com/html/",
            ),
            (
                SearchProvider::Firecrawl,
                "https://api.firecrawl.dev/v2/search",
            ),
            (SearchProvider::Tavily, "https://api.tavily.com/search"),
            (
                SearchProvider::Bocha,
                "https://api.bochaai.com/v1/web-search",
            ),
            (SearchProvider::Metaso, "https://metaso.cn/api/v1"),
            (
                SearchProvider::Baidu,
                "https://qianfan.baidubce.com/v2/ai_search/web_search",
            ),
            (SearchProvider::BaiduHtml, "https://www.baidu.com/s"),
            (
                SearchProvider::Volcengine,
                "https://ark.cn-beijing.volces.com/api/v3/responses",
            ),
            (SearchProvider::Sofya, "https://sofya.co/v1/search"),
            (SearchProvider::Serply, "https://api.serply.io/v1/search"),
            (
                SearchProvider::DeepSeek,
                "https://api.deepseek.com/v1/tools/search",
            ),
            (
                SearchProvider::SearchApi,
                "https://www.searchapi.io/api/v1/search",
            ),
            (
                SearchProvider::SpecStream,
                "https://api.specstream.ai/v1/web-search",
            ),
            (SearchProvider::TinyFish, "https://api.search.tinyfish.ai/"),
            (
                SearchProvider::Olostep,
                "https://api.olostep.com/v1/searches",
            ),
        ];

        for (provider, expected) in cases {
            let target = search_probe_target(provider, None).expect("built-in target");
            assert_eq!(target.url.as_str(), expected, "{provider:?}");
            assert_eq!(target.host, target.url.host_str().unwrap(), "{provider:?}");
        }
    }

    #[test]
    fn doctor_search_probe_strips_every_secret_capable_custom_url_component() {
        let target = search_probe_target(
            SearchProvider::Searxng,
            Some(
                "https://URL-USER:URL-PASSWORD@search.example:8443/private/URL-PATH?URL-QUERY=secret#URL-FRAGMENT",
            ),
        )
        .expect("credential-free target");

        assert_eq!(target.url.as_str(), "https://search.example:8443/");
        assert_eq!(target.host, "search.example");
    }

    #[test]
    fn doctor_search_probe_rejects_configuration_that_runtime_cannot_use() {
        assert_eq!(
            search_probe_target(SearchProvider::Searxng, None),
            Err(SearchProbeTargetError::Missing)
        );
        assert_eq!(
            search_probe_target(SearchProvider::Tavily, Some("https://ignored.example")),
            Err(SearchProbeTargetError::Unsupported)
        );
        assert_eq!(
            search_probe_target(SearchProvider::DuckDuckGo, Some("file:///tmp/search")),
            Err(SearchProbeTargetError::Invalid)
        );
    }
}
