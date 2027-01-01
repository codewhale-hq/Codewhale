use std::time::Duration;

use serde_json::Value;

use super::{
    QueryFilters, SearchQuery, WebSearchEntry, domain_matches, first_non_empty_string,
    host_provider, host_request,
};
use crate::tools::spec::{ToolContext, ToolError};
use crate::tools::web::adapter::{AdapterResult, read_bounded_response};
use crate::tools::web::citations::normalize_http_url;
use crate::tools::web::contract::{DegradedReason, QueryKnob};

pub(super) const HOST: &str = "serpapi.com";
pub(super) const ENDPOINT: &str = "https://serpapi.com/search.json";
pub(super) const NOT_CONFIGURED: &str = "SerpApi search is not configured: it requires an API key. Set `[search] api_key` in config.toml or the SERPAPI_API_KEY env var.";
const MAX_RESPONSE: usize = 1024 * 1024;

pub(super) fn search_key(context: &ToolContext) -> Option<String> {
    let key = |value: &str| Some(value.trim().to_string()).filter(|key| !key.is_empty());
    context.search_api_key.as_deref().and_then(key).or_else(|| {
        std::env::var("SERPAPI_API_KEY")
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

fn google_locale(filters: QueryFilters<'_>) -> (Option<String>, Option<String>, bool) {
    let language = filters.language();
    let region = filters.region();
    match (language.as_deref(), region.as_deref()) {
        (Some("fil"), Some("PH")) => return (Some("fil-ph".into()), region, false),
        (Some("fil"), _) => return (Some("tl".into()), region, false),
        (Some("nb"), Some("SJ")) => return (Some("nb-sj".into()), region, false),
        (Some("nb"), _) => return (Some("nb-no".into()), region, false),
        (Some("zh"), _) => {}
        _ => return (language, region, false),
    }
    let mut parts = filters.locale.unwrap_or_default().split(['-', '_']).skip(1);
    let script = parts.next().unwrap_or_default().to_ascii_lowercase();
    let scripted = matches!(script.as_str(), "hans" | "hant");
    let region = if scripted {
        parts
            .next()
            .filter(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_alphabetic()))
            .map(str::to_ascii_uppercase)
    } else {
        region
    };
    let hl = match script.as_str() {
        "hant" | "tw" => "zh-tw",
        "hk" => "zh-hk",
        "mo" => "zh-mo",
        "sg" => "zh-sg",
        _ => "zh-cn",
    };
    (Some(hl.into()), region, scripted)
}

pub(super) fn query_pairs(query: &str, filters: QueryFilters<'_>) -> Vec<(String, String)> {
    let mut pairs = vec![
        ("q".into(), query.into()),
        ("engine".into(), "google".into()),
    ];
    if let Some(window) = filters.window() {
        pairs.push(("tbs".into(), format!("qdr:{}", &window[..1])));
    }
    let (language, region, _) = google_locale(filters);
    if let Some(language) = language {
        pairs.push(("hl".into(), language));
    }
    if let Some(region) = region {
        pairs.push(("gl".into(), region.to_ascii_lowercase()));
    }
    pairs
}

pub(super) fn locale_report(filters: QueryFilters<'_>) -> (Vec<DegradedReason>, Option<String>) {
    let Some(locale) = filters.locale else {
        return (Vec::new(), None);
    };
    let (language, region, scripted) = google_locale(filters);
    let parts_sent = 1 + usize::from(scripted) + usize::from(region.is_some());
    if language.is_some() && locale.split(['-', '_']).count() == parts_sent {
        return (Vec::new(), None);
    }
    let sent = match (language, region) {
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
        Some(format!("SerpApi received only the {sent} from the locale.")),
    )
}

pub(super) async fn search(
    query: &SearchQuery,
    filters: QueryFilters<'_>,
    timeout_ms: u64,
    context: &ToolContext,
) -> AdapterResult<Vec<WebSearchEntry>> {
    let key = search_key(context).ok_or_else(|| ToolError::invalid_input(NOT_CONFIGURED))?;
    let max_results = usize::from(query.max_results);
    let pairs = match host_request(
        "serpapi",
        &query.query,
        filters,
        max_results,
        context,
        timeout_ms,
    )
    .await?
    {
        Some(plan) => plan.pairs,
        None => query_pairs(&query.query, filters),
    };
    let mut url = reqwest::Url::parse_with_params(&endpoint(), pairs)
        .map_err(|_| ToolError::invalid_input("Invalid SerpApi endpoint"))?;
    url.query_pairs_mut().append_pair("api_key", &key);
    let client = crate::platform_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .map_err(|_| ToolError::execution_failed("Failed to build SerpApi HTTP client"))?;
    let response = client
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|_| ToolError::execution_failed("SerpApi search request failed"))?;
    if !response.status().is_success() {
        return Err(ToolError::execution_failed(format!(
            "SerpApi search failed: HTTP {}",
            response.status().as_u16()
        ))
        .into());
    }
    let body = read_bounded_response(response, context, MAX_RESPONSE)
        .await
        .map_err(|mut failure| {
            if failure.content() && matches!(failure.error, ToolError::ExecutionFailed { .. }) {
                failure.error = ToolError::execution_failed("Failed to read SerpApi response");
            }
            failure
        })?;
    let mut parsed: Value = serde_json::from_str(&body)
        .map_err(|_| ToolError::execution_failed("Failed to parse SerpApi response"))?;
    if parsed["search_metadata"]["status"] != "Success" {
        return Err(ToolError::execution_failed("SerpApi search did not succeed").into());
    }
    if parsed["search_information"]["organic_results_state"] == "Fully empty" {
        return Ok(Vec::new());
    }
    if !parsed["error"].is_null() {
        return Err(ToolError::execution_failed("SerpApi returned a search error").into());
    }
    let Some(organic) = parsed.get_mut("organic_results") else {
        return Ok(Vec::new());
    };
    let rows = organic
        .as_array_mut()
        .ok_or_else(|| ToolError::execution_failed("Invalid SerpApi organic results"))?;
    rows.retain_mut(|row| sanitize_result(row, &query.domains, &key));
    let organic = serde_json::json!({"organic_results":organic.take()});
    let hosted = host_provider(
        "serpapi",
        &organic,
        max_results,
        Some(&key),
        context,
        timeout_ms,
    )
    .await?;
    Ok(hosted.unwrap_or_else(|| parse_results(&organic, max_results)))
}

fn sanitize_result(row: &mut Value, domains: &[String], key: &str) -> bool {
    let Some(fields) = row.as_object_mut() else {
        return false;
    };
    fields.retain(|name, value| {
        matches!(name.as_str(), "title" | "link" | "snippet") && value.is_string()
    });
    if fields.values().filter_map(Value::as_str).any(|text| {
        text.contains(key) || urlencoding::decode(text).is_ok_and(|decoded| decoded.contains(key))
    }) {
        return false;
    }
    let Some(link) = fields.get_mut("link") else {
        return false;
    };
    let Some(url) = link.as_str().and_then(normalize_http_url) else {
        return false;
    };
    if !domain_matches(&url, domains) {
        return false;
    }
    *link = Value::String(url);
    true
}

pub(super) fn parse_results(parsed: &Value, max_results: usize) -> Vec<WebSearchEntry> {
    parsed["organic_results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(WebSearchEntry {
                title: first_non_empty_string(item, &["title"])?,
                url: first_non_empty_string(item, &["link"])?,
                snippet: first_non_empty_string(item, &["snippet"]),
            })
        })
        .take(max_results)
        .collect()
}

#[cfg(test)]
pub(crate) mod test_endpoint {
    use std::sync::Mutex;

    static CURRENT: Mutex<Option<String>> = Mutex::new(None);

    pub(super) fn current() -> Option<String> {
        CURRENT.lock().unwrap().clone()
    }

    pub(crate) struct Override;

    impl Override {
        pub(crate) fn set(endpoint: String) -> Self {
            *CURRENT.lock().unwrap() = Some(endpoint);
            Self
        }
    }

    impl Drop for Override {
        fn drop(&mut self) {
            *CURRENT.lock().unwrap() = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use crate::tools::spec::ToolSpec;
    use crate::tools::web_run::WebRunTool;
    use crate::tools::web_search::WebSearchTool;
    use crate::tools::web_tool::WebTool;
    use codewhale_net::network_policy::{DecisionToml, NetworkPolicy, NetworkPolicyDecider};
    use codewhale_runtime::config::SearchProvider;
    use serde_json::json;
    use wiremock::matchers::{method, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const KEY: &str = "synthetic-serpapi-key";

    #[test]
    fn only_public_result_fields_reach_the_host_and_native_parsers() {
        let mut row = json!({
            "title": "Result",
            "link": "https://user:pass@example.org/page?token=hidden&lang=en#fragment",
            "snippet": {"text": "unexpected"},
            "data": {"message": "provider metadata"}
        });
        assert!(sanitize_result(&mut row, &[], KEY));
        assert_eq!(
            row,
            json!({"title":"Result","link":"https://example.org/page?lang=en"})
        );
        for name in ["title", "link", "snippet"] {
            let mut echo = row.clone();
            echo[name] = json!("https://example.org/synthetic%2Dserpapi%2Dkey");
            assert!(!sanitize_result(&mut echo, &[], KEY));
        }
    }

    #[test]
    fn google_language_aliases_preserve_script_and_country() {
        for (locale, hl, gl) in [
            ("fil-PH", "fil-ph", Some("ph")),
            ("fil", "tl", None),
            ("nb-NO", "nb-no", Some("no")),
            ("nb_SJ", "nb-sj", Some("sj")),
            ("nb", "nb-no", None),
            ("zh-CN", "zh-cn", Some("cn")),
            ("zh_TW", "zh-tw", Some("tw")),
            ("zh-HK", "zh-hk", Some("hk")),
            ("zh-Hans", "zh-cn", None),
            ("zh-Hant-HK", "zh-tw", Some("hk")),
        ] {
            let filters = QueryFilters {
                locale: Some(locale),
                ..QueryFilters::default()
            };
            let pairs = query_pairs("test", filters);
            let param = |key| {
                pairs
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.as_str())
            };
            assert_eq!(param("hl"), Some(hl), "{locale}");
            assert_eq!(param("gl"), gl, "{locale}");
            assert_eq!(locale_report(filters), (vec![], None));
        }
    }

    fn context(allow: bool) -> ToolContext {
        let mut context = ToolContext::new(".").with_network_policy(NetworkPolicyDecider::new(
            NetworkPolicy {
                default: DecisionToml::Deny,
                allow: if allow { vec![HOST.to_owned()] } else { vec![] },
                audit: false,
                ..NetworkPolicy::default()
            },
            None,
        ));
        context.search_provider = SearchProvider::SerpApi;
        context.search_api_key = Some(KEY.into());
        context
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn missing_key_invalid_input_and_network_denial_fail_closed() {
        let _lock = lock_test_env();
        let _key = EnvVarGuard::remove("SERPAPI_API_KEY");
        let server = MockServer::start().await;
        let _endpoint = test_endpoint::Override::set(server.uri());
        let mut allowed = context(true);
        let input = json!({"query":"rust crates"});
        let denied = WebSearchTool
            .execute(input.clone(), &context(false))
            .await
            .unwrap_err();
        assert!(denied.to_string().contains(HOST));
        for input in [json!({"query":" "}), json!({"query":"x","recency":0})] {
            assert!(WebSearchTool.execute(input, &allowed).await.is_err());
        }
        allowed.search_api_key = Some(" ".into());
        let missing = WebSearchTool.execute(input, &allowed).await.unwrap_err();
        assert!(missing.to_string().contains(NOT_CONFIGURED));
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn web_search_filters_rows_before_the_cap_and_records_the_backend() {
        let _lock = lock_test_env();
        let _key = EnvVarGuard::set("SERPAPI_API_KEY", "not-the-configured-key");
        let server = MockServer::start().await;
        let _endpoint = test_endpoint::Override::set(server.uri());
        Mock::given(method("GET"))
            .and(query_param("q", "Rust & 日本"))
            .and(query_param("api_key", KEY))
            .and(query_param("engine", "google"))
            .and(query_param("tbs", "qdr:m"))
            .and(query_param("hl", "ja"))
            .and(query_param("gl", "jp"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "search_metadata":{"status":"Success"},
                "ads":[{"title":"Ad","link":"https://example.org/ad"}],
                "organic_results":[
                    {"title":"Missing link"},null,{"title":" ","link":"https://example.org/blank"},
                    {"title":KEY,"link":"https://example.org/private"},
                    {"title":"Echo","link":format!("https://example.org/{KEY}")},
                    {"link":"https://other.example/","title":"Different domain"},
                    {"title":" Rust ","link":"https://example.org/first","snippet":" 日本語 "},
                    {"title":"Bare","link":"https://example.org/second","snippet":""},
                    {"title":"Past the limit","link":"https://example.org/third"}
                ]
            })))
            .expect(1)
            .mount(&server)
            .await;
        let allowed = context(true);
        let input = json!({"action":"search","query":"Rust & 日本","locale":"ja-JP","recency":10,"domains":["example.org"],"max_results":2});
        let result = WebTool::new("Web")
            .execute(input.clone(), &allowed)
            .await
            .unwrap();
        assert!(!result.content.contains(KEY));
        let response: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(response["receipt"]["backend"], "serpapi");
        assert_eq!(response["receipt"]["honored"]["recency"], false);
        assert!(
            response["receipt"]["degraded"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["kind"] == "approximate_recency"
                    && item["requested_days"] == 10
                    && item["effective_window"] == "month")
        );
        for knob in ["locale", "domains", "max_results"] {
            assert_eq!(response["receipt"]["honored"][knob], true, "{knob}");
        }
        assert_eq!(response["count"], 2);
        assert_eq!(response["results"][0]["title"], "Rust");
        assert_eq!(response["results"][0]["snippet"], "日本語");
        assert_eq!(response["results"][1]["url"], "https://example.org/second");
        assert!(response["results"][1]["snippet"].is_null());
        assert_eq!(response["results"][1]["rank"], 2);
        let mut blocked = context(false);
        blocked.state_namespace.clone_from(&allowed.state_namespace);
        let denied = WebTool::new("Web")
            .execute(input, &blocked)
            .await
            .unwrap_err();
        assert!(denied.to_string().contains(HOST));
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn successful_no_hits_are_not_provider_errors() {
        let _lock = lock_test_env();
        let server = MockServer::start().await;
        let _endpoint = test_endpoint::Override::set(server.uri());
        let context = context(true);
        let query = SearchQuery::new("unique search".into(), 3, None, vec![], None);
        for (body, empty) in [
            (
                json!({"search_metadata":{"status":"Success"},"organic_results":[]}),
                true,
            ),
            (
                json!({"search_metadata":{"status":"Success"},"search_information":{"organic_results_state":"Fully empty"},"error":"No results"}),
                true,
            ),
            (
                json!({"search_metadata":{"status":"Error"},"search_information":{"organic_results_state":"Fully empty"},"error":KEY}),
                false,
            ),
            (
                json!({"search_metadata":{"status":"Success"},"error":KEY}),
                false,
            ),
            (json!({"search_metadata":{"status":"Processing"}}), false),
            (
                json!({"search_metadata":{"status":"Success"},"organic_results":"oops"}),
                false,
            ),
            (json!({}), false),
        ] {
            let _mock = Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount_as_scoped(&server)
                .await;
            let result = search(&query, QueryFilters::of(&query), 5_000, &context).await;
            if empty {
                assert!(result.unwrap().is_empty());
            } else {
                let error = result.unwrap_err();
                assert!(error.content());
                assert!(!error.to_string().contains(KEY));
            }
        }
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn failures_are_private_and_never_follow_redirects() {
        let _lock = lock_test_env();
        let server = MockServer::start().await;
        let _endpoint = test_endpoint::Override::set(server.uri());
        let context = context(true);
        let query = SearchQuery::new("privatequery".into(), 2, None, vec![], None);
        for (response, fallback) in [
            (
                ResponseTemplate::new(307)
                    .insert_header("location", format!("{}/leak", server.uri()).as_str()),
                true,
            ),
            (ResponseTemplate::new(401).set_body_string(KEY), true),
            (ResponseTemplate::new(429).set_body_string(KEY), true),
            (ResponseTemplate::new(200).set_body_string(KEY), true),
            (
                ResponseTemplate::new(200).set_body_string("x".repeat(MAX_RESPONSE + 1)),
                false,
            ),
            (
                ResponseTemplate::new(200).set_delay(Duration::from_millis(500)),
                true,
            ),
        ] {
            let _mock = Mock::given(method("GET"))
                .respond_with(response)
                .mount_as_scoped(&server)
                .await;
            let error = search(&query, QueryFilters::of(&query), 200, &context)
                .await
                .unwrap_err();
            assert_eq!(error.content(), fallback);
            let message = error.to_string();
            for private in [KEY, "privatequery", "api_key="] {
                assert!(!message.contains(private));
            }
        }
        let requests = server.received_requests().await.unwrap();
        assert!(requests.iter().all(|request| request.url.path() == "/"));
    }

    #[tokio::test]
    #[ignore = "uses SERPAPI_API_KEY and makes paid requests to SerpApi"]
    async fn live_serpapi_google_search() {
        let invalid = context(true);
        let mut context = context(true);
        context.search_api_key = None;
        let key = std::env::var("SERPAPI_API_KEY").expect("set SERPAPI_API_KEY");
        assert!(!key.trim().is_empty());
        let query = SearchQuery::new(
            r#"site:example.invalid "codewhale-7d60b287738c54""#.into(),
            3,
            None,
            vec![],
            None,
        );
        let run = |context| {
            super::super::run_backend_search(
                SearchProvider::SerpApi,
                &query,
                std::time::Instant::now() + Duration::from_secs(30),
                context,
            )
        };
        let rejected = run(&invalid).await.unwrap_err().to_string();
        assert!(rejected.contains("HTTP 401"));
        assert!(!rejected.contains(KEY));
        assert!(run(&context).await.unwrap().results.is_empty());

        let web = WebTool::new("Web")
            .execute(
                json!({
                    "action":"search", "query":"site:doc.rust-lang.org ownership",
                    "domains":["rust-lang.org"], "max_results":2, "timeout_ms":60000
                }),
                &context,
            )
            .await
            .unwrap();
        let mut searches = vec![(web, 2)];
        for (query, locale, recency) in [
            ("東京 観光", "ja-JP", 30),
            ("台北 故宮", "zh-Hant-TW", 7),
            ("Balita Pilipinas", "fil-PH", 1),
            ("Oslo kommune", "nb-NO", 365),
        ] {
            let output = WebSearchTool
                .execute(
                    json!({"query":query,"locale":locale,"recency":recency,"max_results":1,"timeout_ms":60000}),
                    &context,
                )
                .await
                .unwrap();
            searches.push((output, 1));
        }
        let batch = WebRunTool
            .execute(
                json!({
                    "search_query":[{"q":"NASA Earth science","max_results":10,"timeout_ms":60000}]
                }),
                &context,
            )
            .await
            .unwrap();
        searches.push((batch, 10));
        for (output, cap) in searches {
            assert!(!output.content.contains(key.trim()));
            let value: Value = serde_json::from_str(&output.content).unwrap();
            let response = if cap == 10 {
                &value["search_query"][0]
            } else {
                &value
            };
            assert_eq!(response["receipt"]["backend"], "serpapi");
            assert_eq!(response["receipt"]["requested"]["max_results"], cap);
            let results = response["results"].as_array().unwrap();
            assert!((1..=cap).contains(&results.len()));
            assert_eq!(response["count"], results.len());
            if cap == 1 {
                assert_eq!(response["receipt"]["honored"]["locale"], true);
                assert_eq!(response["receipt"]["honored"]["recency"], true);
            }
            for (index, row) in results.iter().enumerate() {
                assert_eq!(row["rank"], index + 1);
                assert!(!row["ref_id"].as_str().unwrap().is_empty());
                assert!(!row["title"].as_str().unwrap().is_empty());
                assert!(normalize_http_url(row["url"].as_str().unwrap()).is_some());
                if cap == 2 {
                    assert!(row["domain"].as_str().unwrap().ends_with("rust-lang.org"));
                }
            }
            assert!(
                results
                    .iter()
                    .any(|row| row["snippet"].as_str().is_some_and(|s| !s.is_empty()))
            );
        }
    }
}
