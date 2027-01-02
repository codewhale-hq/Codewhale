use super::*;
use codewhale_runtime::config::{Config, SearchThirdParty};

pub(in crate::tools) fn safe_failure(error: &ToolError) -> &'static str {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("429") || text.contains("rate limit") {
        "rate limited (429). Retry later."
    } else if text.contains("401") {
        "rejected credentials (401). Check the search key."
    } else if text.contains("403") {
        "denied access (403). Check permissions."
    } else if text.contains("402") {
        "requires credit (402). Check billing."
    } else if text.contains("timeout") || text.contains("timed out") {
        "timed out. Retry later."
    } else if text.contains("malformed") {
        "returned malformed results. Retry later."
    } else if text.contains("tool failed") {
        "reported a tool failure. Retry later."
    } else if text.contains("10,000 characters") {
        "requires 1–10,000 characters."
    } else {
        "failed. Check /search-provider and retry."
    }
}

pub async fn test_provider(config: &Config, provider: SearchProvider) -> Result<usize, String> {
    if config.search.as_ref().and_then(|s| s.third_party) == Some(SearchThirdParty::Off)
        || config
            .live_search_third_party_resolution(config.loaded_config_path.as_deref())
            .value
            == SearchThirdParty::Off
    {
        return Err("Third-party search is off.".into());
    }
    let entry = config
        .search_setup_catalog()
        .into_iter()
        .find(|entry| entry.id == provider.as_str())
        .ok_or("Unknown search provider")?;
    if !entry.ready {
        return Err(entry.reason);
    }
    let mut context = ToolContext::new(std::path::PathBuf::new());
    if !crate::tools::web::fetch::network_authorized(&context) {
        return Err("Network access denied.".into());
    }
    context.network_policy = config.network.clone().map(|n| {
        NetworkPolicyDecider::with_default_audit(
            codewhale_net::network_policy::NetworkPolicy::from(n),
        )
    });
    context
        .third_party_search
        .set(crate::tools::web::consent::ThirdPartySearch::Allowed);
    context.search_provider = provider;
    context.search_base_url = config.search.as_ref().and_then(|s| s.base_url.clone());
    context.search_api_key = config
        .active_search_key()
        .filter(|_| provider == config.search_provider())
        .map(str::to_owned);
    preflight_search_provider(&context).map_err(|_| "Check the provider settings.")?;
    let query = SearchQuery::new("Codewhale documentation".to_owned(), 1, None, vec![], None);
    let timeout = Duration::from_millis(DEFAULT_SEARCH_TIMEOUT_MS);
    let request = async {
        if provider == SearchProvider::DuckDuckGo {
            run_scrape_search_with_endpoints(
                provider,
                &query,
                DEFAULT_SEARCH_TIMEOUT_MS,
                &context,
                ScrapeEndpoints {
                    allow_bing_fallback: Some(false),
                    ..ScrapeEndpoints::default()
                },
            )
            .await
        } else {
            run_backend_search(provider, &query, Instant::now() + timeout, &context).await
        }
    };
    let raw = tokio::time::timeout(timeout, request)
        .await
        .map_err(|_| "Search timed out. Retry later.")?
        .map_err(|e| safe_failure(&e.error))?;
    if raw.backend.as_str() != provider.as_str() || raw.results.is_empty() {
        return Err("No usable results from the selected provider.".into());
    }
    Ok(raw.results.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::query_param;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn a_provider_test_reports_only_the_chosen_provider_and_never_falls_back() {
        let _home = crate::test_support::SealedHome::new();
        for (response, expected) in [
            (
                ResponseTemplate::new(200).set_body_json(
                    json!({"results":[{"title":"Docs","url":"https://example.org/docs"}]}),
                ),
                Ok(1),
            ),
            (
                ResponseTemplate::new(401).set_body_string("private body"),
                Err("rejected credentials (401)"),
            ),
            (
                ResponseTemplate::new(429).set_body_string("private body"),
                Err("rate limited (429)"),
            ),
            (
                ResponseTemplate::new(200).set_body_json(json!({"results":[]})),
                Err("No usable results from the selected provider."),
            ),
        ] {
            let server = MockServer::start().await;
            Mock::given(query_param("q", "Codewhale documentation"))
                .respond_with(response)
                .expect(1)
                .mount(&server)
                .await;
            let config: Config = toml::from_str(&format!(
                "[search]\nprovider = \"searxng\"\nbase_url = \"{}\"\nthird_party = \"on\"",
                server.uri()
            ))
            .unwrap();
            let result = test_provider(&config, SearchProvider::Searxng).await;
            match expected {
                Ok(count) => assert_eq!(result, Ok(count)),
                Err(reason) => {
                    let error = result.unwrap_err();
                    assert!(error.contains(reason), "{reason}: {error}");
                    assert!(!error.contains("private body"), "{error}");
                }
            }
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }
    }
}
