use super::*;

pub(super) const MCP: &str = "https://mcp.exa.ai/mcp";
pub(super) const API: &str = "https://api.exa.ai/search";

pub(super) fn key() -> Option<String> {
    std::env::var("EXA_API_KEY")
        .ok()
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())
}

pub(super) async fn search(
    provider: SearchProvider,
    query: &SearchQuery,
    timeout: Duration,
    context: &ToolContext,
) -> AdapterResult<BackendSearch> {
    let endpoint = if provider == SearchProvider::ExaApi {
        API
    } else {
        MCP
    };
    search_at(endpoint, provider, query, timeout, context).await
}

async fn search_at(
    endpoint: &str,
    provider: SearchProvider,
    query: &SearchQuery,
    timeout: Duration,
    context: &ToolContext,
) -> AdapterResult<BackendSearch> {
    if !crate::tools::web::fetch::network_authorized(context)
        || context.search_provider != provider
        || !context.third_party_search.admits(provider)
    {
        return Err(ToolError::permission_denied(
            "Exa requires permission for the selected search provider",
        )
        .into());
    }
    let keyed = provider == SearchProvider::ExaApi;
    check_policy(
        context.network_policy.as_ref(),
        if keyed { "api.exa.ai" } else { "mcp.exa.ai" },
    )?;
    let client = crate::platform_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| ToolError::execution_failed("Could not initialize Exa search"))?;
    let request = if keyed {
        let token = key().ok_or_else(|| ToolError::invalid_input("Set EXA_API_KEY for Exa API"))?;
        client.post(endpoint).header("x-api-key",token).json(&json!({"query":query.query,"numResults":query.max_results,"contents":{"highlights":true}}))
    } else {
        client.post(endpoint).header("accept","application/json, text/event-stream").json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"web_search_exa","arguments":{"query":query.query,"numResults":query.max_results.min(10)}}}))
    };
    let response = request.send().await.map_err(|_| {
        ToolError::execution_failed("Exa request failed. Check connectivity and retry.")
    })?;
    let status = response.status().as_u16();
    if status == 429 {
        return Err(rate_limit().into());
    }
    if !response.status().is_success() {
        return Err(ToolError::execution_failed(format!(
            "Exa HTTP {status}. Check /search-provider."
        ))
        .into());
    }
    let body = adapter::read_bounded_response(response, context, 1024 * 1024).await?;
    let backend = if keyed {
        BackendId::ExaApi
    } else {
        BackendId::Exa
    };
    let mut results = parse(&body, keyed)?;
    results.truncate(usize::from(query.max_results));
    Ok(BackendSearch {
        backend,
        source: backend.as_str().into(),
        backend_detail: None,
        results,
        degraded: vec![],
        note: None,
    })
}

fn malformed() -> ToolError {
    ToolError::execution_failed("Exa returned malformed results")
}
fn rate_limit() -> ToolError {
    ToolError::execution_failed("Exa rate limit (HTTP 429). Retry later.")
}
fn parse(body: &str, keyed: bool) -> Result<Vec<SearchResult>, ToolError> {
    let response: Value = serde_json::from_str(body)
        .ok()
        .or_else(|| {
            body.lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|obj| obj["id"] == 1)
        })
        .ok_or_else(malformed)?;
    if keyed {
        return entries(&response["results"]);
    }
    if response["id"] != 1 || response["jsonrpc"] != "2.0" {
        return Err(malformed());
    }
    let result = &response["result"];
    if !response["error"].is_null() || result["isError"] == true {
        let lower = body.to_ascii_lowercase();
        if lower.contains("rate limit") || lower.contains("429") {
            return Err(rate_limit());
        }
        return Err(ToolError::execution_failed(
            "Exa MCP tool failed. Retry later or choose /search-provider.",
        ));
    }
    if let Some(data) = result.pointer("/structuredContent/results") {
        return entries(data);
    }
    let mut rows = vec![];
    for block in result["content"].as_array().ok_or_else(malformed)? {
        if block["type"] != "text" {
            return Err(malformed());
        }
        let text = block["text"].as_str().ok_or_else(malformed)?.trim();
        if text.is_empty()
            || text.eq_ignore_ascii_case("no results found")
            || text.eq_ignore_ascii_case("no results found.")
        {
            continue;
        }
        if let Ok(data) = serde_json::from_str::<Value>(text) {
            rows.extend(
                data.get("results")
                    .unwrap_or(&data)
                    .as_array()
                    .ok_or_else(malformed)?
                    .iter()
                    .cloned(),
            );
            continue;
        }
        let normalized = text.replace("\r\n", "\n");
        for item in normalized
            .strip_prefix("Title:")
            .ok_or_else(malformed)?
            .split("\nTitle:")
        {
            let (head, snippet) = item.split_once("\nText:").unwrap_or((item, ""));
            let mut lines = head.lines();
            let title = lines.next().ok_or_else(malformed)?.trim();
            let url = lines
                .find_map(|line| line.strip_prefix("URL:"))
                .ok_or_else(malformed)?
                .trim();
            let date = head
                .lines()
                .find_map(|line| line.strip_prefix("Published Date:"))
                .map(str::trim);
            rows.push(json!({"title":title,"url":url,"text":snippet.trim(),"publishedDate":date}));
        }
    }
    entries(&Value::Array(rows))
}

fn entries(data: &Value) -> Result<Vec<SearchResult>, ToolError> {
    data.as_array()
        .ok_or_else(malformed)?
        .iter()
        .take(50)
        .enumerate()
        .map(|(index, item)| {
            let url = first_non_empty_string(item, &["url"]).ok_or_else(malformed)?;
            let parsed = reqwest::Url::parse(&url).map_err(|_| malformed())?;
            if !matches!(parsed.scheme(), "http" | "https")
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || url.len() > 8192
                || url.chars().any(char::is_control)
            {
                return Err(malformed());
            }
            let title = first_non_empty_string(item, &["title"]).ok_or_else(malformed)?;
            let snippet =
                first_non_empty_string(item, &["text", "summary", "snippet"]).or_else(|| {
                    item["highlights"].as_array().map(|rows| {
                        rows.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                });
            Ok(SearchResult::new(
                index + 1,
                title.chars().take(512).collect(),
                url,
                snippet.map(|s| s.chars().take(4096).collect()),
                first_non_empty_string(item, &["publishedDate"])
                    .map(|s| s.chars().take(64).collect()),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::web::consent::ThirdPartySearch;
    use codewhale_net::network_policy::{Decision, NetworkPolicy, NetworkPolicyDecider};
    use wiremock::matchers::{body_json, header, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn attributed_mcp_text_and_api_highlights() {
        let payload = json!({"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"Title: Sea\nURL: https://example.org/sea\nText: Long\nexcerpt"}]}});
        let rows = parse(&format!("event: message\ndata: {payload}\n\n"), false).unwrap();
        assert_eq!(rows[0].domain, "example.org");
        assert_eq!(rows[0].snippet.as_deref(), Some("Long\nexcerpt"));
        let api = json!({"results":[{"title":"Sea","url":"https://example.org/sea","highlights":["A","B"]}]});
        assert_eq!(
            parse(&api.to_string(), true).unwrap()[0].snippet.as_deref(),
            Some("A B")
        );
    }

    #[test]
    fn mcp_empty_malformed_and_tool_errors_are_distinct() {
        let packet = |result: Value| json!({"jsonrpc":"2.0","id":1,"result":result}).to_string();
        assert!(
            parse(&packet(json!({"content":[]})), false)
                .unwrap()
                .is_empty()
        );
        for (result, message) in [
            (
                json!({"content":[{"type":"text","text":"invalid"}]}),
                "malformed",
            ),
            (
                json!({"isError":true,"content":[{"text":"secret"}]}),
                "tool failed",
            ),
            (
                json!({"isError":true,"content":[{"text":"rate limit 429 secret"}]}),
                "429",
            ),
        ] {
            let error = parse(&packet(result), false).unwrap_err().to_string();
            assert!(
                error.contains(message) && !error.contains("secret"),
                "{error}"
            );
        }
    }

    const KEY: &str = "synthetic-exa-key";

    fn context(provider: SearchProvider) -> ToolContext {
        let mut context = ToolContext::new(std::path::PathBuf::from("."));
        context.search_provider = provider;
        context
    }

    async fn ask(
        server: &MockServer,
        provider: SearchProvider,
        context: &ToolContext,
    ) -> Result<BackendSearch, String> {
        let query = SearchQuery::new("tide tables".into(), 2, None, vec![], None);
        search_at(
            &server.uri(),
            provider,
            &query,
            Duration::from_secs(5),
            context,
        )
        .await
        .map_err(|error| ToolError::from(error).to_string())
    }

    fn packet(result: Value) -> Value {
        json!({"jsonrpc":"2.0","id":1,"result":result})
    }

    #[tokio::test]
    async fn keyless_search_waits_for_consent_then_returns_attributed_results_without_a_key() {
        let _env = crate::test_support::lock_test_env();
        let _key = crate::test_support::EnvVarGuard::set("EXA_API_KEY", KEY);
        let server = MockServer::start().await;
        let found = packet(json!({"structuredContent":{"results":[
            {"title":"Tides","url":"https://example.org/tides","text":"High at noon","publishedDate":"2026-12-01"},
            {"title":"Harbor","url":"https://example.net/harbor","highlights":["Low","at dusk"]},
            {"title":"Extra","url":"https://example.com/extra"}
        ]}}));
        Mock::given(method("POST"))
            .and(body_json(json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"web_search_exa","arguments":{"query":"tide tables","numResults":2}}
            })))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!(
                "event: message\ndata: {found}\n\n"
            )))
            .expect(1)
            .mount(&server)
            .await;
        let context = context(SearchProvider::Exa);
        for decision in [ThirdPartySearch::Withheld, ThirdPartySearch::Declined] {
            context.third_party_search.set(decision);
            let error = ask(&server, SearchProvider::Exa, &context).await;
            assert!(error.unwrap_err().contains("permission"));
        }
        assert!(server.received_requests().await.unwrap().is_empty());

        context.third_party_search.set(ThirdPartySearch::Allowed);
        let found = ask(&server, SearchProvider::Exa, &context).await.unwrap();
        assert_eq!(found.backend, BackendId::Exa);
        assert_eq!(found.source, "exa");
        let rows = found
            .results
            .iter()
            .map(|row| {
                (
                    row.url.as_str(),
                    row.domain.as_str(),
                    row.snippet.as_deref(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                (
                    "https://example.org/tides",
                    "example.org",
                    Some("High at noon")
                ),
                (
                    "https://example.net/harbor",
                    "example.net",
                    Some("Low at dusk")
                ),
            ]
        );
        let requests = server.received_requests().await.unwrap();
        assert!(requests[0].headers.get("x-api-key").is_none());
        assert!(requests[0].headers.get("authorization").is_none());
        assert!(!String::from_utf8_lossy(&requests[0].body).contains(KEY));
    }

    #[tokio::test]
    async fn keyless_failures_are_distinct_and_never_retry_as_a_paid_call() {
        let _env = crate::test_support::lock_test_env();
        let _key = crate::test_support::EnvVarGuard::set("EXA_API_KEY", KEY);
        let context = context(SearchProvider::Exa);
        for (response, expected) in [
            (
                ResponseTemplate::new(200).set_body_json(packet(json!({"content":[]}))),
                None,
            ),
            (ResponseTemplate::new(429).set_body_string(KEY), Some("429")),
            (
                ResponseTemplate::new(200).set_body_json(packet(
                    json!({"isError":true,"content":[{"type":"text","text":KEY}]}),
                )),
                Some("MCP tool failed"),
            ),
            (
                ResponseTemplate::new(200).set_body_json(packet(
                    json!({"isError":true,"content":[{"type":"text","text":"Rate limit reached"}]}),
                )),
                Some("rate limit"),
            ),
            (
                ResponseTemplate::new(200).set_body_string("<html>"),
                Some("malformed"),
            ),
            (
                ResponseTemplate::new(503).set_body_string(KEY),
                Some("HTTP 503"),
            ),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(response)
                .expect(1)
                .mount(&server)
                .await;
            let result = ask(&server, SearchProvider::Exa, &context).await;
            match expected {
                None => assert!(result.unwrap().results.is_empty()),
                Some(expected) => {
                    let error = result.map(|_| ()).unwrap_err();
                    assert!(error.contains(expected), "{expected}: {error}");
                    assert!(!error.contains(KEY), "{error}");
                }
            }
            let requests = server.received_requests().await.unwrap();
            assert_eq!(requests.len(), 1);
            assert!(requests[0].headers.get("x-api-key").is_none());
        }
    }

    #[tokio::test]
    async fn keyed_search_sends_the_key_once_and_hides_it_from_refusals() {
        let _env = crate::test_support::lock_test_env();
        let _key = crate::test_support::EnvVarGuard::set("EXA_API_KEY", KEY);
        let context = context(SearchProvider::ExaApi);
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("x-api-key", KEY))
            .and(body_json(
                json!({"query":"tide tables","numResults":2,"contents":{"highlights":true}}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"results":[{"title":"Tides","url":"https://example.org/tides","highlights":["High"]}]}),
            ))
            .expect(1)
            .mount(&server)
            .await;
        let found = ask(&server, SearchProvider::ExaApi, &context)
            .await
            .unwrap();
        assert_eq!(found.backend, BackendId::ExaApi);
        assert_eq!(found.results[0].snippet.as_deref(), Some("High"));

        for (response, expected) in [
            (ResponseTemplate::new(401).set_body_string(KEY), "HTTP 401"),
            (
                ResponseTemplate::new(307).insert_header("location", "https://example.org/"),
                "HTTP 307",
            ),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(response)
                .expect(1)
                .mount(&server)
                .await;
            let error = ask(&server, SearchProvider::ExaApi, &context)
                .await
                .map(|_| ())
                .unwrap_err();
            assert!(error.contains(expected) && !error.contains(KEY), "{error}");
        }
    }

    #[tokio::test]
    async fn a_denied_host_or_another_selected_provider_sends_nothing() {
        let server = MockServer::start().await;
        let denied = context(SearchProvider::Exa).with_network_policy(NetworkPolicyDecider::new(
            NetworkPolicy {
                default: Decision::Deny.into(),
                allow: vec!["api.exa.ai".into()],
                deny: vec![],
                proxy: vec![],
                proxy_fake_ip_cidrs: vec![],
                audit: false,
            },
            None,
        ));
        assert!(ask(&server, SearchProvider::Exa, &denied).await.is_err());
        let other = context(SearchProvider::Tavily);
        assert!(ask(&server, SearchProvider::Exa, &other).await.is_err());
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}
