use super::WebSearchPresentation;
use codewhale_engine::tools::web::contract::MAX_SEARCH_RESULTS;
use serde_json::Value;

fn route(id: &str) -> &'static str {
    match id {
        "duckduckgo_images" => "DuckDuckGo Images",
        "deepseek_search" => "DeepSeek Search API",
        _ => "Image search",
    }
}

fn advice(failure: &Value) -> String {
    let code = failure["http_status"].as_u64();
    let mut steps = match code {
        Some(401) => "Check credentials. ".to_owned(),
        Some(402) => "Check provider balance. ".to_owned(),
        Some(403) => "Do not repeat this request unchanged. ".to_owned(),
        _ if failure["retryable"] == true => {
            let delay = failure["retry_after_seconds"]
                .as_u64()
                .map(|n| format!(" after {n}s"))
                .unwrap_or_default();
            format!("Retry failed queries only{delay}. ")
        }
        _ => String::new(),
    };
    steps.push_str("Change image provider in /search-provider, use web pages instead or skip.");
    steps
}

pub(super) fn project(
    value: &Value,
    recovery: Option<&Value>,
    presentation: &mut WebSearchPresentation,
) {
    let recovery = value
        .get("image_recovery")
        .filter(|v| v.is_object())
        .or(recovery);
    let rows = value["image_query"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if rows.is_empty() && recovery.is_none() {
        return;
    }
    presentation.images = true;
    let mut providers = Vec::new();
    if let Some(id) = recovery.and_then(|r| r["provider"].as_str()) {
        providers.push(route(id));
    }
    let mut failed = 0;
    let mut unsent = 0;
    let mut completed = 0;
    let mut refs: usize = 0;
    let mut domains: Vec<String> = Vec::new();
    let mut failure = recovery
        .and_then(|r| r.get("failure"))
        .filter(|v| v.is_object());
    for row in rows {
        if let Some(id) = row["source"].as_str() {
            let label = route(id);
            if !providers.contains(&label) {
                providers.push(label);
            }
        }
        if let Some(reason) = row.get("failure").filter(|f| f.is_object()) {
            failure.get_or_insert(reason);
        }
        match row["status"].as_str() {
            Some("failed") => failed += 1,
            Some("unsent") => unsent += 1,
            _ => completed += 1,
        }
        if row["status"] == "completed"
            && row["failure"].is_null()
            && row.get("results").is_none()
            && let Some(count) = row["count"].as_u64().and_then(|n| usize::try_from(n).ok())
            && count <= usize::from(MAX_SEARCH_RESULTS)
        {
            refs = refs.saturating_add(count);
        }
        for item in row["results"].as_array().into_iter().flatten() {
            if item["ref_id"].as_str().is_some_and(|s| !s.is_empty()) {
                refs = refs.saturating_add(1);
            }
            if domains.len() < 3
                && let Some(raw) = item["url"]
                    .as_str()
                    .or_else(|| item["original_url"].as_str())
                && let Ok(url) = url::Url::parse(raw)
                && matches!(url.scheme(), "http" | "https")
                && let Some(host) = url.host_str()
                && !domains.iter().any(|s| s == host)
            {
                domains.push(host.to_owned());
            }
        }
    }
    let incomplete = failed + unsent > 0 || recovery.is_some() || failure.is_some();
    presentation.image_failed = incomplete;
    let mut source = if providers.is_empty() {
        "Image search".to_owned()
    } else {
        providers.join(" + ")
    };
    if !domains.is_empty() {
        source.push_str(" · ");
        source.push_str(&domains.join(", "));
    }
    if let Some(text) = presentation.source.take()
        && !text.contains("://")
        && !text.contains(['?', '#', '@'])
    {
        source.push_str(&format!(" · pages via {text}"));
    }
    presentation.source = Some(source);
    presentation.ref_count = presentation.ref_count.saturating_add(refs);
    let count = format!(
        "{completed} completed · {failed} failed · {unsent} unsent · {refs} image citations"
    );
    if incomplete {
        let failure = failure.unwrap_or(&Value::Null);
        let status = failure["http_status"]
            .as_u64()
            .map(|code| format!("HTTP {code}"))
            .unwrap_or_else(|| "Incomplete".into());
        let detail = failure["reason"]
            .as_str()
            .filter(|_| failure["http_status"].is_null())
            .map(|s| {
                codewhale_ratatui::text::display_safe(s)
                    .chars()
                    .take(140)
                    .collect::<String>()
            })
            .unwrap_or_default();
        let mut warning = if rows.is_empty() {
            status
        } else {
            format!("{status} · {count}")
        };
        if let Some(web) = presentation.degraded.take() {
            warning.push_str(&format!(" · {web}"));
        }
        presentation.degraded = Some(warning);
        presentation.image_summary =
            Some(format!("{detail} {}", advice(failure)).trim().to_owned());
    } else {
        presentation.image_summary =
            Some(format!("{refs} image citations · {completed} completed"));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{RestoredToolResult, restored_tool_cell, web_search_presentation};
    use crate::tui::history::{HistoryCell, ToolCell, ToolStatus, TurnWorkCell};
    use codewhale_localization::Locale;
    use serde_json::json;

    #[test]
    fn recovered_batch_shows_both_providers_and_saved_citations_in_both_views() {
        let content = json!({
            "image_query":[
                {"source":"duckduckgo_images","status":"completed","count":1,
                 "results":[{"ref_id":"img_1","url":"https://shop.example/a?key=private"}]},
                {"source":"deepseek_search","status":"completed","count":8,"failure":null},
                {"source":"deepseek_search","status":"completed","count":2,"failure":null}
            ],
            "image_recovery_attempt":{"full_result_artifact":"private/path.json"}
        })
        .to_string();
        let cell = restored_tool_cell(
            "web.run",
            &json!({"image_query":[{"q":"blue shirt"},{"q":"red shirt"},{"q":"white shirt"}]}),
            Some(RestoredToolResult {
                execution: None,
                content: &content,
                is_error: Some(false),
            }),
            std::path::Path::new("."),
            Locale::En,
        );
        let HistoryCell::Tool(ToolCell::WebSearch(search)) = &cell else {
            panic!("missing search");
        };
        assert_eq!(search.status, ToolStatus::Success);
        assert_eq!(search.ref_count, 11);
        let expanded = search
            .lines_with_motion(120, true)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let collapsed = TurnWorkCell::alone(0, &cell, Default::default()).words();
        for text in [expanded, collapsed] {
            for label in [
                "DuckDuckGo Images",
                "DeepSeek Search API",
                "shop.example",
                "11 image citations",
            ] {
                assert_eq!(text.matches(label).count(), 1, "{text}");
            }
            assert!(!text.contains("private") && !text.contains("https://"));
        }
    }

    #[test]
    fn partial_compact_batch_keeps_provider_of_refusal_and_saved_citations() {
        let p = web_search_presentation(
            &json!({
                "image_query":[
                    {"source":"duckduckgo_images","status":"completed","count":8},
                    {"source":"deepseek_search","status":"failed","count":0},
                    {"source":"deepseek_search","status":"unsent","count":0}
                ],
                "image_recovery":{"provider":"deepseek_search","failure":{"http_status":402}},
                "full_result_artifact":"private/path.json"
            })
            .to_string(),
        );
        assert!(p.image_failed);
        assert_eq!(p.ref_count, 8);
        assert_eq!(
            p.source.as_deref(),
            Some("DeepSeek Search API + DuckDuckGo Images")
        );
        let warning = p.degraded.unwrap();
        assert!(warning.contains("HTTP 402") && warning.contains("8 image citations"));
    }

    #[test]
    fn image_counts_ignore_invalid_rows_and_never_override_inline_evidence() {
        let p = web_search_presentation(&json!({
            "search_query":[{"source":"https://private.example/a","results":[{"ref_id":"web_1"}]}],
            "image_query":[
                {"source":"https://private.example/b","status":"completed","count":u64::MAX},
                {"status":"completed","count":-1},
                {"status":"completed","count":super::MAX_SEARCH_RESULTS + 1},
                {"status":"completed","count":5,"results":[{"ref_id":"a"},{"ref_id":"b"},{"ref_id":""}]},
                {"status":"completed","count":3,"results":[]},
                {"status":"completed","count":3,"results":null},
                {"status":"failed","count":9},
                {"status":"unsent","count":9}
            ],
            "full_result_artifact":"private/path.json"
        }).to_string());
        assert_eq!(p.source.as_deref(), Some("Image search"));
        assert_eq!(p.ref_count, 3);
        assert!(p.degraded.unwrap().contains("2 image citations"));
    }

    #[test]
    fn mixed_batch_retains_refusal_even_without_an_error_flag() {
        let content=json!({
            "search_query":[{"source":"firecrawl","results":[{"ref_id":"web_1"}]}],
            "image_query":[
                {"source":"deepseek_search","status":"completed","results":[{"url":"https://shop.example/a?key=private","ref_id":"img_1","thumbnail":null,"image":"https://preview.example/temp","preview_lifetime_days":7}]},
                {"source":"deepseek_search","status":"failed","failure":{"http_status":403,"retryable":false}},
                {"source":"deepseek_search","status":"unsent"}
            ]
        }).to_string();
        let cell = restored_tool_cell(
            "web.run",
            &json!({"image_query":[{"q":"blue shirt"}]}),
            Some(RestoredToolResult {
                execution: None,
                content: &content,
                is_error: None,
            }),
            std::path::Path::new("."),
            Locale::En,
        );
        let HistoryCell::Tool(ToolCell::WebSearch(search)) = &cell else {
            panic!("missing search");
        };
        assert_eq!(search.status, ToolStatus::Failed);
        assert_eq!(search.ref_count, 2);
        let lines = TurnWorkCell::alone(0, &cell, Default::default()).words();
        for needle in [
            "HTTP 403",
            "DeepSeek Search API",
            "shop.example",
            "/search-provider",
            "1 unsent",
            "blue shirt",
        ] {
            assert!(lines.contains(needle), "{lines}");
        }
        assert!(!lines.contains("private") && !lines.contains("preview.example"));
        let advice = search.summary.as_deref().unwrap();
        assert!(advice.contains("skip") && !advice.contains("Retry"));
    }

    #[test]
    fn temporary_refusal_reports_delay_and_keeps_unsent_distinct() {
        let p=web_search_presentation(&json!({"image_query":[{"source":"duckduckgo_images","status":"failed","failure":{"http_status":429,"retryable":true,"retry_after_seconds":23}},{"source":"duckduckgo_images","status":"unsent"}]}).to_string());
        assert!(p.image_failed);
        assert_eq!(p.source.as_deref(), Some("DuckDuckGo Images"));
        assert!(p.image_summary.unwrap().contains("after 23s"));
        assert!(p.degraded.unwrap().contains("1 unsent"));
    }
}
