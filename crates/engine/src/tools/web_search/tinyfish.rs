use std::time::Duration;

use serde_json::Value;

use super::{QueryFilters, WebSearchEntry, first_non_empty_string, host_provider, host_request};
use crate::tools::spec::{ToolContext, ToolError};
use crate::tools::web::adapter::{AdapterResult, read_bounded_response};
use crate::tools::web::contract::{DegradedReason, QueryKnob};

pub const ENDPOINT: &str = "https://api.search.tinyfish.ai/";
pub const NOT_CONFIGURED: &str = "TinyFish search is not configured: it requires an API key. Set `[search] api_key` in config.toml or the TINYFISH_API_KEY env var.";
/// TinySearch rejects longer queries with HTTP 400.
pub const MAX_QUERY_CHARS: usize = 2000;
const MAX_RESPONSE: usize = 1024 * 1024;

pub fn search_key(context: &ToolContext) -> Option<String> {
    let key = |value: &str| Some(value.trim().to_string()).filter(|key| !key.is_empty());
    context.search_api_key.as_deref().and_then(key).or_else(|| {
        std::env::var("TINYFISH_API_KEY")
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
    filters: QueryFilters<'_>,
    max_results: usize,
    timeout_ms: u64,
    context: &ToolContext,
) -> AdapterResult<Vec<WebSearchEntry>> {
    let key = search_key(context).ok_or_else(|| ToolError::invalid_input(NOT_CONFIGURED))?;
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(ToolError::invalid_input(format!(
            "TinyFish search accepts queries of up to {MAX_QUERY_CHARS} characters."
        ))
        .into());
    }
    let client = crate::platform_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .map_err(|error| {
            ToolError::execution_failed(format!("Failed to build HTTP client: {error}"))
        })?;
    let pairs =
        match host_request("tinyfish", query, filters, max_results, context, timeout_ms).await? {
            Some(plan) => plan.pairs,
            None => query_pairs(query, filters),
        };
    let url = reqwest::Url::parse_with_params(&endpoint(), pairs)
        .map_err(|error| ToolError::invalid_input(format!("Invalid TinyFish endpoint: {error}")))?;
    let response = client
        .get(url)
        .header("X-API-Key", &key)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| {
            ToolError::execution_failed(format!(
                "TinyFish search request failed: {}",
                error.without_url()
            ))
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(ToolError::execution_failed(format!(
            "TinyFish search failed: HTTP {}",
            status.as_u16()
        ))
        .into());
    }
    let body = read_bounded_response(response, context, MAX_RESPONSE).await?;
    let parsed: Value = serde_json::from_str(&body).map_err(|error| {
        ToolError::execution_failed(format!("Failed to parse TinyFish response: {error}"))
    })?;
    let hosted = host_provider(
        "tinyfish",
        &parsed,
        max_results,
        Some(key.as_str()),
        context,
        timeout_ms,
    )
    .await?;
    Ok(hosted.unwrap_or_else(|| parse_results(&parsed, max_results)))
}

fn window_minutes(window: &str) -> Option<&'static str> {
    match window {
        "day" => Some("1440"),
        "week" => Some("10080"),
        "month" => Some("44640"),
        "year" => Some("525600"),
        _ => None,
    }
}

pub(super) fn valid_plan(
    pairs: &[(String, String)],
    query: &str,
    filters: QueryFilters<'_>,
) -> bool {
    pairs == query_pairs(query, filters)
}

fn supported_language(filters: QueryFilters<'_>) -> Option<String> {
    filters.language().filter(|language| language.len() == 2)
}

pub(super) fn locale_report(filters: QueryFilters<'_>) -> (Vec<DegradedReason>, Option<String>) {
    let Some(locale) = filters.locale else {
        return (Vec::new(), None);
    };
    let sent = match (supported_language(filters), filters.region()) {
        (Some(_), Some(_)) if locale.split(['-', '_']).count() == 2 => return (Vec::new(), None),
        (Some(_), None) if !locale.contains(['-', '_']) => return (Vec::new(), None),
        (Some(language), Some(region)) => format!("language {language} and region {region}"),
        (Some(language), None) => format!("language {language}"),
        (None, Some(region)) => format!("region {region}"),
        (None, None) => {
            return (
                vec![DegradedReason::KnobIgnored {
                    knob: QueryKnob::Locale,
                }],
                None,
            );
        }
    };
    (
        Vec::new(),
        Some(format!(
            "TinyFish received only the {sent} from the locale; it accepts a two-letter language and a two-letter country, so the rest was not sent."
        )),
    )
}

pub(super) fn query_pairs(query: &str, filters: QueryFilters<'_>) -> Vec<(String, String)> {
    let mut pairs = vec![("query".to_string(), query.to_string())];
    if let Some(minutes) = filters.window().and_then(window_minutes) {
        pairs.push(("recency_minutes".to_string(), minutes.to_string()));
    }
    if let Some(language) = supported_language(filters) {
        pairs.push(("language".to_string(), language));
    }
    if let Some(region) = filters.region() {
        pairs.push(("location".to_string(), region));
    }
    pairs
}

pub(super) fn parse_results(parsed: &Value, max_results: usize) -> Vec<WebSearchEntry> {
    parsed
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(WebSearchEntry {
                title: first_non_empty_string(item, &["title"])?,
                url: first_non_empty_string(item, &["url"])?,
                snippet: first_non_empty_string(item, &["snippet"]),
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
    use crate::tools::web::contract::{Recency, SearchQuery};
    use crate::tools::web_search::WebSearchTool;
    use codewhale_net::network_policy::{DecisionToml, NetworkPolicy, NetworkPolicyDecider};
    use codewhale_runtime::config::SearchProvider;
    use serde_json::json;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const KEY: &str = "synthetic-tinyfish-key";

    fn context(root: &std::path::Path) -> ToolContext {
        let mut context = ToolContext::new(root.to_path_buf());
        context.search_provider = SearchProvider::TinyFish;
        context.search_api_key = Some(KEY.to_string());
        context
    }

    fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn query_carries_rounded_recency_and_locale_but_no_count() {
        assert_eq!(
            query_pairs("rust tui & ratatui", QueryFilters::default()),
            pairs(&[("query", "rust tui & ratatui")])
        );
        let query = SearchQuery::new(
            "whale song".to_string(),
            5,
            Some(Recency::Day),
            Vec::new(),
            Some("ja-JP".to_string()),
        );
        assert_eq!(
            query_pairs(&query.query, QueryFilters::of(&query)),
            pairs(&[
                ("query", "whale song"),
                ("recency_minutes", "1440"),
                ("language", "ja"),
                ("location", "JP"),
            ])
        );
        let query = SearchQuery::new(
            "balita".to_string(),
            5,
            None,
            Vec::new(),
            Some("fil-PH".to_string()),
        );
        assert_eq!(
            query_pairs(&query.query, QueryFilters::of(&query)),
            pairs(&[("query", "balita"), ("location", "PH")])
        );
        for (window, minutes) in [
            ("day", "1440"),
            ("week", "10080"),
            ("month", "44640"),
            ("year", "525600"),
        ] {
            assert_eq!(window_minutes(window), Some(minutes));
        }
        assert_eq!(window_minutes("5"), None);
    }

    #[test]
    fn a_host_plan_may_only_send_what_query_pairs_sends() {
        let query = SearchQuery::new(
            "whale song".to_string(),
            5,
            Some(Recency::Days(10)),
            Vec::new(),
            Some("de_DE".to_string()),
        );
        let filters = QueryFilters::of(&query);
        let expected = query_pairs(&query.query, filters);
        assert!(valid_plan(&expected, "whale song", filters));
        assert!(!valid_plan(&expected, "another query", filters));
        assert!(!valid_plan(&[], "whale song", filters));
        assert!(!valid_plan(
            &expected,
            "whale song",
            QueryFilters::default()
        ));
        for (key, wrong) in [
            ("recency_minutes", "1440"),
            ("language", "es"),
            ("location", "US"),
        ] {
            let mut tampered = expected.clone();
            let index = tampered
                .iter()
                .position(|(name, _)| name == key)
                .expect(key);
            wrong.clone_into(&mut tampered[index].1);
            assert!(!valid_plan(&tampered, "whale song", filters), "{key}");
            tampered.remove(index);
            assert!(!valid_plan(&tampered, "whale song", filters), "{key}");
        }
        for extra in [
            ("page", "1"),
            ("api_key", KEY),
            ("query", "whale song"),
            ("recency_minutes", "60"),
            ("include_domains", "example.com"),
        ] {
            let mut tampered = expected.clone();
            tampered.push((extra.0.to_string(), extra.1.to_string()));
            assert!(!valid_plan(&tampered, "whale song", filters), "{extra:?}");
        }
        let mut reordered = expected.clone();
        reordered.rotate_left(1);
        assert!(
            !valid_plan(&reordered, "whale song", filters),
            "the query must come first"
        );
    }

    #[test]
    fn reads_results_and_drops_rows_without_a_title_or_url() {
        let body = json!({
            "query": "ratatui",
            "results": [
                {
                    "position": 1,
                    "site_name": "ratatui.rs",
                    "title": "Ratatui",
                    "url": "https://ratatui.rs/",
                    "snippet": " Cook up terminal user interfaces in Rust. "
                },
                {"position": 2, "title": "Missing url", "snippet": "dropped"},
                "not an object",
                {"position": 3, "title": "Bare", "url": "https://example.com/bare", "snippet": ""},
                {"position": 4, "title": "Fourth", "url": "https://example.com/fourth", "snippet": "beyond max_results"}
            ],
            "total_results": 4,
            "page": 0
        });

        let results = parse_results(&body, 2);

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Ratatui");
        assert_eq!(results[0].url, "https://ratatui.rs/");
        assert_eq!(
            results[0].snippet.as_deref(),
            Some("Cook up terminal user interfaces in Rust.")
        );
        assert_eq!(results[1].url, "https://example.com/bare");
        assert_eq!(results[1].snippet, None);

        assert!(parse_results(&json!({"results": []}), 5).is_empty());
        assert!(
            parse_results(
                &json!({"data": {"results": [{"url": "u", "title": "t"}]}}),
                5
            )
            .is_empty()
        );
        assert!(parse_results(&json!({"results": null}), 5).is_empty());
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn an_overlong_query_is_refused_before_any_request() {
        let _lock = lock_test_env();
        let server = MockServer::start().await;
        let _endpoint = test_endpoint::Override::set(format!("{}/", server.uri()));
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path());

        let error = search(
            &"a".repeat(MAX_QUERY_CHARS + 1),
            QueryFilters::default(),
            5,
            1_000,
            &context,
        )
        .await
        .expect_err("the API caps queries at 2000 characters");
        assert!(matches!(error.error, ToolError::InvalidInput { .. }));

        context.third_party_search.set(ThirdPartySearch::Allowed);
        let message = WebSearchTool
            .execute(json!({"query": "a".repeat(MAX_QUERY_CHARS + 1)}), &context)
            .await
            .expect_err("the search ends without another provider")
            .to_string();
        assert!(message.contains("2000 characters"), "{message}");
        assert!(!message.contains("duckduckgo"), "{message}");
        assert!(
            server
                .received_requests()
                .await
                .expect("recorded requests")
                .is_empty()
        );
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn missing_key_fails_closed_with_a_named_error() {
        let _lock = lock_test_env();
        let _key = EnvVarGuard::remove("TINYFISH_API_KEY");
        let dir = tempfile::tempdir().expect("tempdir");
        let mut context = context(dir.path());
        context.search_api_key = None;

        let error = search("anything", QueryFilters::default(), 5, 1_000, &context)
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
        let _endpoint = test_endpoint::Override::set(format!("{}/", server.uri()));
        Mock::given(method("GET"))
            .and(path("/"))
            .and(header("x-api-key", KEY))
            .and(query_param("query", "whale song"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results": [
                {"position": 1, "site_name": "example.com", "title": "Whale song", "url": "https://example.com/whales", "snippet": "Low notes."}
            ]})))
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
    async fn the_receipt_reports_only_the_locale_parts_that_were_sent() {
        let _lock = lock_test_env();
        let server = MockServer::start().await;
        let _endpoint = test_endpoint::Override::set(format!("{}/", server.uri()));
        Mock::given(method("GET"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results": [
                {"title": "Balita", "url": "https://example.com/balita", "snippet": "Ngayon."}
            ]})))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path());
        context.third_party_search.set(ThirdPartySearch::Allowed);

        for (locale, sent, honored, noted) in [
            ("fil", pairs(&[]), false, None),
            (
                "fil-PH",
                pairs(&[("location", "PH")]),
                true,
                Some("only the region PH from"),
            ),
            ("en", pairs(&[("language", "en")]), true, None),
            (
                "zh-Hant-TW",
                pairs(&[("language", "zh")]),
                true,
                Some("only the language zh from"),
            ),
            (
                "es-419",
                pairs(&[("language", "es")]),
                true,
                Some("only the language es from"),
            ),
            (
                "ca-ES-valencia",
                pairs(&[("language", "ca"), ("location", "ES")]),
                true,
                Some("only the language ca and region ES from"),
            ),
            (
                "ja-JP",
                pairs(&[("language", "ja"), ("location", "JP")]),
                true,
                None,
            ),
        ] {
            let query = format!("balita {locale}");
            let found = WebSearchTool
                .execute(json!({"query": query, "locale": locale}), &context)
                .await
                .expect("the search succeeds");
            let value: Value = serde_json::from_str(&found.content).expect("a JSON response");
            let requests = server.received_requests().await.expect("recorded requests");
            let request = requests.last().expect("a request");
            let mut expected = pairs(&[("query", query.as_str())]);
            expected.extend(sent);
            assert_eq!(
                request
                    .url
                    .query_pairs()
                    .into_owned()
                    .collect::<Vec<(String, String)>>(),
                expected
            );

            let receipt = &value["receipt"];
            assert_eq!(receipt["backend"], "tinyfish", "{locale}");
            assert_eq!(receipt["honored"]["locale"], honored, "{locale}");
            let ignored = serde_json::to_value(DegradedReason::KnobIgnored {
                knob: QueryKnob::Locale,
            })
            .expect("a serializable reason");
            assert_eq!(
                receipt["degraded"]
                    .as_array()
                    .is_some_and(|reasons| reasons.contains(&ignored)),
                !honored,
                "{locale}: {receipt}"
            );
            let message = value["message"].as_str().expect("a message");
            assert_eq!(
                message.contains("TinyFish received only"),
                noted.is_some(),
                "{locale}: {message}"
            );
            assert!(message.contains(noted.unwrap_or_default()), "{message}");
        }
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
                "oversized",
                ResponseTemplate::new(502).set_body_string("x".repeat(MAX_RESPONSE + 1)),
            ),
            (
                "binary",
                ResponseTemplate::new(502).set_body_bytes(vec![0_u8; 16]),
            ),
            ("echo", ResponseTemplate::new(401).set_body_string(KEY)),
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
                allow: vec!["api.search.tinyfish.ai".to_string()],
                audit: false,
                ..NetworkPolicy::default()
            },
            None,
        ));

        for (route, status) in [
            ("redirect", "HTTP 307"),
            ("oversized", "HTTP 502"),
            ("binary", "HTTP 502"),
            ("echo", "HTTP 401"),
        ] {
            let _endpoint = test_endpoint::Override::set(format!("{}/{route}", server.uri()));
            let error = search("anything", QueryFilters::default(), 5, 5_000, &context)
                .await
                .expect_err("the response is not a result list");
            assert!(error.content(), "{route} must allow a fallback");
            let message = error.error.to_string();
            assert!(message.ends_with(status), "{message}");

            let next = WebSearchTool
                .execute(json!({"query": route}), &context)
                .await
                .expect_err("the policy stops the fallback provider")
                .to_string();
            assert!(next.contains("duckduckgo"), "{route}: {next}");
        }
        let requests = server.received_requests().await.expect("recorded requests");
        assert_eq!(requests.len(), 8, "no redirect was followed");
        assert!(
            requests
                .iter()
                .all(|request| request.url.path() != "/elsewhere")
        );
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn an_oversized_success_is_refused_without_a_fallback() {
        let _lock = lock_test_env();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(MAX_RESPONSE + 1)))
            .mount(&server)
            .await;
        let _endpoint = test_endpoint::Override::set(server.uri());
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path());

        let error = search("anything", QueryFilters::default(), 5, 5_000, &context)
            .await
            .expect_err("the body is over the limit");
        assert!(!error.content());
        let message = error.error.to_string();
        assert!(message.contains("exceeds the 1048576 byte"), "{message}");
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn a_failed_connection_names_neither_the_query_nor_the_key() {
        let _lock = lock_test_env();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        drop(listener);
        let _endpoint = test_endpoint::Override::set(format!("http://{address}/"));
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path());

        let message = search("privatequery", QueryFilters::default(), 5, 5_000, &context)
            .await
            .expect_err("nothing is listening")
            .error
            .to_string();
        assert!(
            message.contains("TinyFish search request failed"),
            "{message}"
        );
        assert!(!message.contains("privatequery"), "{message}");
        assert!(!message.contains(KEY), "{message}");
    }
}
