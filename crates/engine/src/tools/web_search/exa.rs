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
        client.post(API).header("x-api-key",token).json(&json!({"query":query.query,"numResults":query.max_results,"contents":{"highlights":true}}))
    } else {
        client.post(MCP).header("accept","application/json, text/event-stream").json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"web_search_exa","arguments":{"query":query.query,"numResults":query.max_results.min(10)}}}))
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
}
