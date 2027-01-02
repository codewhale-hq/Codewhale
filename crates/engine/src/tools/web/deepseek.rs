use std::time::Duration;

use codewhale_net::guard::PrivateTargets;
use codewhale_runtime::config::SearchProvider;
use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};

use super::adapter::{AdapterResult, read_bounded_response};
use super::fetch::{HARD_MAX_BYTES, network_authorized};
use super::guard::{validate_fetch_target, validate_network_policy};
use crate::tools::spec::{ToolContext, ToolError};

pub const SEARCH_ENDPOINT: &str = "https://api.deepseek.com/v1/tools/search";
const FETCH_ENDPOINT: &str = "https://api.deepseek.com/v1/tools/fetch";
const MAX_SEARCH_RESPONSE: usize = 1024 * 1024;

pub fn search_key(context: &ToolContext) -> Option<String> {
    context
        .search_api_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("DEEPSEEK_API_KEY")
                .ok()
                .map(|key| key.trim().to_string())
                .filter(|key| !key.is_empty())
        })
}

fn authorize(context: &ToolContext, tool: &str) -> Result<(), ToolError> {
    if !network_authorized(context)
        || context.search_provider != SearchProvider::DeepSeek
        || !context.third_party_search.admits(SearchProvider::DeepSeek)
    {
        return Err(ToolError::permission_denied(
            "DeepSeek web tools require network access, DeepSeek as the selected search provider and permission to use third-party search",
        ));
    }
    validate_network_policy("api.deepseek.com", context, tool)
}

async fn post(
    endpoint: &str,
    body: Value,
    timeout: Duration,
    limit: usize,
    context: &ToolContext,
) -> AdapterResult<Value> {
    let key = search_key(context).ok_or_else(|| {
        ToolError::invalid_input("DeepSeek web tools require a configured DeepSeek search key")
    })?;
    let client = crate::platform_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| ToolError::execution_failed("Could not initialize the DeepSeek web client"))?;
    let response = client
        .post(endpoint)
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .map_err(|_| ToolError::execution_failed("DeepSeek web request failed"))?;
    let status = response.status();
    if !status.is_success() {
        let reason = match status.as_u16() {
            402 => "insufficient account balance",
            404 => "no usable content",
            _ => "request failed",
        };
        return Err(ToolError::execution_failed(format!(
            "DeepSeek web {reason} (HTTP {})",
            status.as_u16()
        ))
        .into());
    }
    let text = read_bounded_response(response, context, limit).await?;
    serde_json::from_str(&text)
        .map_err(|_| ToolError::execution_failed("DeepSeek web returned invalid JSON").into())
}

fn search_body(query: &str, count: usize) -> Result<Value, ToolError> {
    if query.trim().is_empty() || query.chars().count() > 10_000 || !(1..=50).contains(&count) {
        return Err(ToolError::invalid_input(
            "DeepSeek standalone search requires a nonblank query of at most 10,000 characters and 1–50 results",
        ));
    }
    Ok(json!({"query": query, "count": count}))
}

pub(in crate::tools) async fn acquire_slot() {
    static LAST: tokio::sync::Mutex<Option<tokio::time::Instant>> =
        tokio::sync::Mutex::const_new(None);
    let mut last = LAST.lock().await;
    if let Some(time) = *last {
        tokio::time::sleep_until(time + Duration::from_millis(10)).await;
    }
    *last = Some(tokio::time::Instant::now());
}

pub async fn search(
    query: &str,
    count: usize,
    timeout: Duration,
    context: &ToolContext,
) -> AdapterResult<Value> {
    let body = search_body(query, count)?;
    authorize(context, "web_search")?;
    acquire_slot().await;
    let result = post(SEARCH_ENDPOINT, body, timeout, MAX_SEARCH_RESPONSE, context).await?;
    if !result["results"].is_array() {
        return Err(
            ToolError::execution_failed("DeepSeek web search omitted its result list").into(),
        );
    }
    Ok(result)
}

#[derive(Deserialize)]
pub struct Page {
    pub title: String,
    pub content: String,
}

fn public_url(raw: &str) -> Result<Url, ToolError> {
    let url =
        Url::parse(raw).map_err(|_| ToolError::invalid_input("Invalid DeepSeek fetch URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none_or(|host| {
            let host = host.trim_end_matches('.');
            (!host.contains('.') && !host.contains(':'))
                || host.ends_with(".local")
                || host.ends_with(".internal")
        })
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || raw.chars().any(char::is_control)
        || raw.chars().count() > 8192
        || url.as_str().len() > 8192
    {
        return Err(ToolError::invalid_input(
            "DeepSeek fetch accepts only public HTTP(S) URLs up to 8192 characters without credentials, queries or fragments",
        ));
    }
    Ok(url)
}

pub async fn fetch(raw: &str, timeout: Duration, context: &ToolContext) -> Result<Page, ToolError> {
    fetch_at(FETCH_ENDPOINT, raw, timeout, context).await
}

async fn fetch_at(
    endpoint: &str,
    raw: &str,
    timeout: Duration,
    context: &ToolContext,
) -> Result<Page, ToolError> {
    let url = public_url(raw)?;
    authorize(context, "fetch_url")?;
    validate_fetch_target(&url, context, "fetch_url", PrivateTargets::Refuse).await?;
    authorize(context, "fetch_url")?;
    let result = post(
        endpoint,
        json!({"url": url.as_str()}),
        timeout,
        HARD_MAX_BYTES,
        context,
    )
    .await?;
    let page: Page = serde_json::from_value(result)
        .map_err(|_| ToolError::execution_failed("DeepSeek fetch returned an invalid page"))?;
    if page.content.trim().is_empty() {
        return Err(ToolError::execution_failed(
            "DeepSeek fetch returned no usable content",
        ));
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::super::consent::{ChosenSearch, ThirdPartySearch, with_chosen_search};
    use super::*;
    use codewhale_net::network_policy::{Decision, NetworkPolicy, NetworkPolicyDecider};
    use wiremock::matchers::{body_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const TIMEOUT: Duration = Duration::from_secs(5);
    const SAMPLE: &str = "https://93.184.216.34/manual";

    fn context() -> ToolContext {
        let mut ctx = ToolContext::new(std::path::PathBuf::from("."));
        ctx.search_provider = SearchProvider::DeepSeek;
        ctx.search_api_key = Some("synthetic-search-key".into());
        ctx
    }

    #[test]
    fn standalone_query_boundaries_do_not_silently_rewrite_the_query() {
        let q = "海".repeat(128);
        assert_eq!(search_body(&q, 50).unwrap(), json!({"query":q,"count":50}));
        for length in [129, 10_000] {
            for count in [10, 11, 25, 50] {
                assert!(search_body(&"海".repeat(length), count).is_ok());
            }
        }
        assert!(search_body(&"海".repeat(10_001), 5).is_err());
        assert!(search_body("  ", 5).is_err());
        assert!(search_body("query", 0).is_err());
        assert!(search_body("query", 51).is_err());
    }

    #[test]
    fn provider_switch_does_not_forward_a_configured_key() {
        let ctx = context();
        ctx.third_party_search.pin(
            ChosenSearch {
                provider: SearchProvider::Tavily,
                native_off: true,
            },
            true,
        );
        assert!(authorize(&ctx, "fetch_url").is_err());
        let next = with_chosen_search(&ctx).unwrap();
        assert!(next.search_api_key.is_none());
        assert!(ctx.search_api_key.is_some());
    }

    #[tokio::test]
    async fn fetch_checks_target_provider_and_consent_before_any_request() {
        let server = MockServer::start().await;
        let endpoint = format!("{}/v1/tools/fetch", server.uri());
        for url in [
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://169.254.169.254/",
            "http://localhost/",
            "http://intranet/",
            "https://host.local/",
            "file:///home/user",
            "https://user:pw@example.org/",
            "https://example.org/?token=secret",
            "https://example.org/#secret",
            &format!("https://example.org/{}", "x".repeat(8192)),
        ] {
            assert!(fetch_at(&endpoint, url, TIMEOUT, &context()).await.is_err());
        }
        for allow in ["api.deepseek.com", "93.184.216.34"] {
            let policy = NetworkPolicy {
                default: Decision::Deny.into(),
                allow: vec![allow.to_string()],
                deny: vec![],
                proxy: vec![],
                proxy_fake_ip_cidrs: vec![],
                audit: false,
            };
            let ctx = context().with_network_policy(NetworkPolicyDecider::new(policy, None));
            assert!(matches!(
                fetch_at(&endpoint, SAMPLE, TIMEOUT, &ctx).await,
                Err(ToolError::PermissionDenied { .. })
            ));
        }
        let mut ctx = context();
        for decision in [ThirdPartySearch::Declined, ThirdPartySearch::Withheld] {
            ctx.third_party_search.set(decision);
            assert!(fetch_at(&endpoint, SAMPLE, TIMEOUT, &ctx).await.is_err());
        }
        ctx.third_party_search.set(ThirdPartySearch::Allowed);
        ctx.search_provider = SearchProvider::Bing;
        assert!(fetch_at(&endpoint, SAMPLE, TIMEOUT, &ctx).await.is_err());
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn standalone_fetch_and_search_post_only_the_requested_fields() {
        let server = MockServer::start().await;
        for (route, body, response) in [
            (
                "/v1/tools/fetch",
                json!({"url":SAMPLE}),
                json!({"title":"","content":"# Synthetic"}),
            ),
            (
                "/v1/tools/search",
                json!({"query":"test","count":2}),
                json!({"results":[]}),
            ),
        ] {
            Mock::given(method("POST"))
                .and(path(route))
                .and(header("authorization", "Bearer synthetic-search-key"))
                .and(body_json(body))
                .respond_with(ResponseTemplate::new(200).set_body_json(response))
                .expect(1)
                .mount(&server)
                .await;
        }
        let ctx = context();
        let page = fetch_at(
            &format!("{}/v1/tools/fetch", server.uri()),
            SAMPLE,
            TIMEOUT,
            &ctx,
        )
        .await
        .unwrap();
        assert!(page.title.is_empty());
        assert_eq!(page.content, "# Synthetic");
        let result = post(
            &format!("{}/v1/tools/search", server.uri()),
            search_body("test", 2).unwrap(),
            TIMEOUT,
            MAX_SEARCH_RESPONSE,
            &ctx,
        )
        .await
        .unwrap();
        assert_eq!(result, json!({"results":[]}));
    }

    #[tokio::test]
    async fn standalone_transport_refuses_redirects_overflow_and_error_echo() {
        let server = MockServer::start().await;
        let destination = format!("{}/unexpected", server.uri());
        for (route, response) in [
            (
                "redirect",
                ResponseTemplate::new(307).insert_header("location", destination.as_str()),
            ),
            (
                "overflow",
                ResponseTemplate::new(200).set_body_json(json!({"text":"over the limit"})),
            ),
            (
                "missing",
                ResponseTemplate::new(404).set_body_string("synthetic-search-key"),
            ),
        ] {
            Mock::given(path(format!("/{route}")))
                .respond_with(response)
                .expect(1)
                .mount(&server)
                .await;
            let error = post(
                &format!("{}/{route}", server.uri()),
                json!({}),
                TIMEOUT,
                8,
                &context(),
            )
            .await
            .unwrap_err();
            assert!(!error.to_string().contains("synthetic-search-key"));
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
    }
}
