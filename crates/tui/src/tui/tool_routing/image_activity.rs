use super::WebSearchPresentation;
use serde_json::Value;

fn route(id: Option<&str>) -> &'static str {
    match id {
        Some("duckduckgo_images") => "DuckDuckGo Images",
        Some("deepseek_search") => "DeepSeek Search API",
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
    let provider = route(
        recovery
            .and_then(|r| r["provider"].as_str())
            .or_else(|| rows.first()?.get("source")?.as_str()),
    );
    let mut failed = 0;
    let mut unsent = 0;
    let mut completed = 0;
    let mut refs: usize = 0;
    let mut domains: Vec<String> = Vec::new();
    let mut failure = recovery
        .and_then(|r| r.get("failure"))
        .filter(|v| v.is_object());
    for row in rows {
        if let Some(reason) = row.get("failure").filter(|f| f.is_object()) {
            failure.get_or_insert(reason);
        }
        match row["status"].as_str() {
            Some("failed") => failed += 1,
            Some("unsent") => unsent += 1,
            _ => completed += 1,
        }
        for item in row["results"].as_array().into_iter().flatten() {
            if item["ref_id"].as_str().is_some_and(|s| !s.is_empty()) {
                refs += 1;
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
    let mut source = provider.to_owned();
    if !domains.is_empty() {
        source.push_str(" · ");
        source.push_str(&domains.join(", "));
    }
    if let Some(text) = presentation.source.take() {
        source.push_str(&format!(" · pages via {text}"));
    }
    presentation.source = Some(source);
    presentation.ref_count += refs;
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
