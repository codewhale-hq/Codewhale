use std::time::Duration;

use serde_json::{Value, json};

use super::{QueryFilters, WebSearchEntry, first_non_empty_string, host_provider, host_request};
use crate::tools::spec::{ToolContext, ToolError};
use crate::tools::web::adapter::{AdapterResult, read_bounded_response};

pub const HOST: &str = "api.olostep.com";
pub const ENDPOINT: &str = "https://api.olostep.com/v1/searches";
pub const NOT_CONFIGURED: &str = "Olostep search is not configured: it requires an API key. Set `[search] api_key` in config.toml or the OLOSTEP_API_KEY env var.";
const MAX_RESPONSE: usize = 1024 * 1024;
const SNIPPET_MAX_CHARS: usize = 1_000;

pub fn search_key(context: &ToolContext) -> Option<String> {
    let key = |value: &str| Some(value.trim().to_string()).filter(|key| !key.is_empty());
    context.search_api_key.as_deref().and_then(key).or_else(|| {
        std::env::var("OLOSTEP_API_KEY")
            .ok()
            .as_deref()
            .and_then(key)
    })
}

fn endpoint() -> String {
    #[cfg(test)]
    if let Some(endpoint) = test_endpoint::current() {
        return endpoint;
    }
    ENDPOINT.to_string()
}

pub(super) async fn search(
    query: &str,
    max_results: usize,
    timeout_ms: u64,
    context: &ToolContext,
) -> AdapterResult<Vec<WebSearchEntry>> {
    let key = search_key(context).ok_or_else(|| ToolError::invalid_input(NOT_CONFIGURED))?;
    let client = crate::platform_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .map_err(|error| {
            ToolError::execution_failed(format!("Failed to build HTTP client: {error}"))
        })?;
    let payload = match host_request(
        "olostep",
        query,
        QueryFilters::default(),
        max_results,
        context,
        timeout_ms,
    )
    .await?
    {
        Some(plan) => plan.payload,
        None => payload(query, max_results),
    };
    let response = client
        .post(endpoint())
        .bearer_auth(&key)
        .header("Accept", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|error| {
            ToolError::execution_failed(format!("Olostep search request failed: {error}"))
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(ToolError::execution_failed(format!(
            "Olostep search failed: HTTP {}",
            status.as_u16()
        ))
        .into());
    }
    let body = read_bounded_response(response, context, MAX_RESPONSE).await?;
    let parsed: Value = serde_json::from_str(&body).map_err(|error| {
        ToolError::execution_failed(format!("Failed to parse Olostep response: {error}"))
    })?;
    let hosted = host_provider(
        "olostep",
        &parsed,
        max_results,
        Some(key.as_str()),
        context,
        timeout_ms,
    )
    .await?;
    Ok(hosted.unwrap_or_else(|| parse_results(&parsed, max_results)))
}

fn payload(query: &str, max_results: usize) -> Value {
    json!({
        "query": query,
        "limit": max_results,
        "zero_data_retention": true,
    })
}

pub(super) fn sends(payload: &Value) -> bool {
    payload.as_object().is_some_and(|fields| {
        fields.len() == 3 && fields.get("zero_data_retention") == Some(&Value::Bool(true))
    })
}

pub(super) fn parse_results(parsed: &Value, max_results: usize) -> Vec<WebSearchEntry> {
    parsed
        .pointer("/result/links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let title = first_non_empty_string(item, &["title"])?;
            let url = first_non_empty_string(item, &["url"])?;
            Some(WebSearchEntry {
                title,
                url,
                snippet: first_non_empty_string(item, &["description"])
                    .map(|value| value.chars().take(SNIPPET_MAX_CHARS).collect()),
            })
        })
        .take(max_results)
        .collect()
}

#[cfg(test)]
pub(crate) mod test_endpoint {
    use std::sync::{Mutex, PoisonError};

    static CURRENT: Mutex<Option<String>> = Mutex::new(None);

    pub(super) fn current() -> Option<String> {
        CURRENT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) struct Override;

    impl Override {
        pub(crate) fn set(endpoint: String) -> Self {
            *CURRENT.lock().unwrap_or_else(PoisonError::into_inner) = Some(endpoint);
            Self
        }
    }

    impl Drop for Override {
        fn drop(&mut self) {
            *CURRENT.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use crate::tools::spec::ToolSpec;
    use crate::tools::web::consent::{DECLINED_MESSAGE, ThirdPartySearch, WITHHELD_MESSAGE};
    use crate::tools::web_search::WebSearchTool;
    use codewhale_net::network_policy::{DecisionToml, NetworkPolicy, NetworkPolicyDecider};
    use codewhale_runtime::config::SearchProvider;
    use wiremock::matchers::{body_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const KEY: &str = "synthetic-olostep-key";

    fn context(root: &std::path::Path) -> ToolContext {
        let mut context = ToolContext::new(root.to_path_buf());
        context.search_provider = SearchProvider::Olostep;
        context.search_api_key = Some(KEY.to_string());
        context
    }

    #[test]
    fn payload_carries_the_query_count_and_zero_data_retention() {
        assert_eq!(
            payload("rust tui & ratatui", 7),
            json!({"query": "rust tui & ratatui", "limit": 7, "zero_data_retention": true})
        );
    }

    #[test]
    fn host_payload_must_keep_zero_data_retention() {
        assert!(sends(&payload("q", 5)));
        assert!(!sends(&json!({"query": "q", "limit": 5})));
        assert!(!sends(
            &json!({"query": "q", "limit": 5, "zero_data_retention": false})
        ));
        assert!(!sends(&json!({
            "query": "q",
            "limit": 5,
            "zero_data_retention": true,
            "include_domains": ["example.com"]
        })));
    }

    #[test]
    fn reads_result_links_and_caps_long_descriptions() {
        let long = "word ".repeat(400);
        let body = json!({
            "id": "search_test",
            "object": "search",
            "credits_consumed": 15,
            "result": {
                "json_hosted_url": "https://example.com/hosted.json",
                "links": [
                    {
                        "url": " https://ratatui.rs/ ",
                        "title": " Ratatui ",
                        "description": " Cook up terminal user interfaces in Rust. "
                    },
                    {
                        "url": "https://example.com/long",
                        "title": "Long",
                        "description": long
                    },
                    {
                        "title": "Missing url",
                        "description": "dropped because there is no url"
                    },
                    "not an object",
                    {
                        "url": "https://example.com/bare",
                        "title": "Bare",
                        "description": null
                    },
                    {
                        "url": "https://example.com/fourth",
                        "title": "Fourth",
                        "description": "beyond max_results"
                    }
                ]
            }
        });

        let results = parse_results(&body, 3);

        assert_eq!(results.len(), 3);
        assert_eq!(results[0].title, "Ratatui");
        assert_eq!(results[0].url, "https://ratatui.rs/");
        assert_eq!(
            results[0].snippet.as_deref(),
            Some("Cook up terminal user interfaces in Rust.")
        );
        assert_eq!(
            results[1]
                .snippet
                .as_deref()
                .map(|value| value.chars().count()),
            Some(SNIPPET_MAX_CHARS)
        );
        assert_eq!(results[2].url, "https://example.com/bare");
        assert_eq!(results[2].snippet, None);

        assert!(parse_results(&json!({"result": {"links": []}}), 5).is_empty());
        assert!(parse_results(&json!({"links": [{"url": "u", "title": "t"}]}), 5).is_empty());
        assert!(parse_results(&json!({"result": null}), 5).is_empty());
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn missing_key_fails_closed_with_a_named_error() {
        let _lock = lock_test_env();
        let _key = EnvVarGuard::remove("OLOSTEP_API_KEY");
        let dir = tempfile::tempdir().expect("tempdir");
        let mut context = context(dir.path());
        context.search_api_key = None;

        let error = search("anything", 5, 1_000, &context)
            .await
            .expect_err("a missing key is an error");
        assert!(matches!(error.error, ToolError::InvalidInput { .. }));

        let error = WebSearchTool
            .execute(json!({"query": "anything"}), &context)
            .await
            .expect_err("a missing key does not fall through to another provider");
        assert!(error.to_string().contains(NOT_CONFIGURED), "{error}");
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn declined_search_sends_nothing_and_an_allowed_one_reaches_the_service() {
        let _lock = lock_test_env();
        let server = MockServer::start().await;
        let _endpoint = test_endpoint::Override::set(format!("{}/v1/searches", server.uri()));
        Mock::given(method("POST"))
            .and(path("/v1/searches"))
            .and(header("authorization", format!("Bearer {KEY}").as_str()))
            .and(body_json(json!({"query": "whale song", "limit": 5, "zero_data_retention": true})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {"links": [
                {"title": "Whale song", "url": "https://example.com/whales", "description": "Low notes."}
            ]}})))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path());
        let input = json!({"query": "whale song"});

        for (decision, message) in [
            (ThirdPartySearch::Declined, DECLINED_MESSAGE),
            (ThirdPartySearch::Withheld, WITHHELD_MESSAGE),
        ] {
            context.third_party_search.set(decision);
            let refused = WebSearchTool
                .execute(input.clone(), &context)
                .await
                .expect("a refusal is an ordinary result");
            assert_eq!(refused.content, message);
        }
        assert!(
            server
                .received_requests()
                .await
                .expect("recorded requests")
                .is_empty()
        );

        context.third_party_search.set(ThirdPartySearch::Allowed);
        let found = WebSearchTool
            .execute(input, &context)
            .await
            .expect("an allowed search succeeds");
        assert!(
            found.content.contains("https://example.com/whales"),
            "{}",
            found.content
        );
        assert_eq!(
            server
                .received_requests()
                .await
                .expect("recorded requests")
                .len(),
            1
        );
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn http_errors_fall_back_whatever_the_body_holds() {
        let _lock = lock_test_env();
        let server = MockServer::start().await;
        for (route, response) in [
            (
                "redirect",
                ResponseTemplate::new(307)
                    .insert_header("location", format!("{}/elsewhere", server.uri()).as_str()),
            ),
            (
                "unauthorized",
                ResponseTemplate::new(401).set_body_json(json!({
                    "object": "error",
                    "code": "invalid_api_key",
                    "status": 401,
                    "detail": KEY
                })),
            ),
            (
                "exhausted",
                ResponseTemplate::new(402).set_body_json(json!({
                    "object": "error",
                    "code": "credits_exhausted",
                    "status": 402
                })),
            ),
            (
                "oversized",
                ResponseTemplate::new(502).set_body_string("x".repeat(MAX_RESPONSE + 1)),
            ),
        ] {
            Mock::given(path(format!("/{route}")))
                .respond_with(response)
                .mount(&server)
                .await;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path()).with_network_policy(NetworkPolicyDecider::new(
            NetworkPolicy {
                default: DecisionToml::Deny,
                allow: vec!["api.olostep.com".to_string()],
                audit: false,
                ..NetworkPolicy::default()
            },
            None,
        ));

        for (route, status) in [
            ("redirect", "HTTP 307"),
            ("unauthorized", "HTTP 401"),
            ("exhausted", "HTTP 402"),
            ("oversized", "HTTP 502"),
        ] {
            let _endpoint = test_endpoint::Override::set(format!("{}/{route}", server.uri()));
            let error = search("anything", 5, 5_000, &context)
                .await
                .expect_err("the response is not a result list");
            assert!(error.content(), "{route} must allow a fallback");
            let message = error.error.to_string();
            assert!(message.ends_with(status), "{message}");
            assert!(!message.contains(KEY), "{message}");

            let next = WebSearchTool
                .execute(json!({"query": route}), &context)
                .await
                .expect_err("the policy stops the fallback provider")
                .to_string();
            assert!(next.contains("duckduckgo"), "{route}: {next}");
        }
        let requests = server.received_requests().await.expect("recorded requests");
        assert_eq!(requests.len(), 8, "no redirect was followed");
    }
}
