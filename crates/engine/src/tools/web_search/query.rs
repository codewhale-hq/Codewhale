use super::*;
pub(super) fn extract_search_query(input: &Value) -> Result<String, ToolError> {
    for key in ["query", "q"] {
        if let Some(value) = input.get(key) {
            let Some(query) = value.as_str() else {
                return Err(ToolError::invalid_input(format!(
                    "Field '{key}' must be a string"
                )));
            };
            let query = query.trim();
            if !query.is_empty() {
                return Ok(query.to_string());
            }
        }
    }

    for item in search_query_items(input) {
        for key in ["q", "query"] {
            if let Some(value) = item.get(key) {
                let Some(query) = value.as_str() else {
                    return Err(ToolError::invalid_input(format!(
                        "Field 'search_query[].{key}' must be a string"
                    )));
                };
                let query = query.trim();
                if !query.is_empty() {
                    return Ok(query.to_string());
                }
            }
        }
    }

    Err(ToolError::missing_field("query"))
}

pub(super) fn optional_search_max_results(input: &Value) -> u64 {
    if let Some(value) = input.get("max_results").and_then(Value::as_u64) {
        return value;
    }
    search_query_items(input)
        .filter_map(|item| item.get("max_results").and_then(Value::as_u64))
        .next()
        .unwrap_or(DEFAULT_SEARCH_RESULTS as u64)
}

pub(super) fn search_query_from_input(input: &Value) -> Result<SearchQuery, ToolError> {
    let count = search_query_items(input).count();
    if count > 1 || (count != 0 && (input.get("query").is_some() || input.get("q").is_some())) {
        return Err(ToolError::invalid_input(
            "web_search accepts one query. Use web.run for multiple search items.",
        ));
    }
    if search_option(input, "max_results").is_some_and(|n| !matches!(n.as_u64(), Some(1..=50))) {
        return Err(ToolError::invalid_input(
            "Local search limit is 1–50 results. At most ten are displayed.",
        ));
    }
    let query = extract_search_query(input)?;
    if query.is_empty() {
        return Err(ToolError::invalid_input("Query cannot be empty"));
    }
    let max_results = usize::try_from(optional_search_max_results(input))
        .unwrap_or(DEFAULT_SEARCH_RESULTS)
        .clamp(1, usize::from(MAX_SEARCH_RESULTS));
    let recency = search_option(input, "recency")
        .map(parse_recency)
        .transpose()?;
    let domains = match search_option(input, "domains") {
        Some(value) => value
            .as_array()
            .ok_or_else(|| ToolError::invalid_input("Field 'domains' must be an array"))?
            .iter()
            .map(|value| {
                value.as_str().map(str::to_string).ok_or_else(|| {
                    ToolError::invalid_input("Every 'domains' entry must be a string")
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        None => Vec::new(),
    };
    let locale = search_option(input, "locale")
        .map(|value| {
            value
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| ToolError::invalid_input("Field 'locale' must be a string"))
        })
        .transpose()?;

    Ok(SearchQuery::new(
        query,
        max_results,
        recency,
        domains,
        locale,
    ))
}

fn search_option<'a>(input: &'a Value, key: &str) -> Option<&'a Value> {
    input
        .get(key)
        .or_else(|| search_query_items(input).find_map(|item| item.get(key)))
}

fn parse_recency(value: &Value) -> Result<Recency, ToolError> {
    if let Some(days) = value.as_u64() {
        let days = u16::try_from(days)
            .ok()
            .filter(|days| (1..=3650).contains(days))
            .ok_or_else(|| {
                ToolError::invalid_input("Field 'recency' must be between 1 and 3650 days")
            })?;
        return Ok(Recency::Days(days));
    }
    match value.as_str() {
        Some("day") => Ok(Recency::Day),
        Some("week") => Ok(Recency::Week),
        Some("month") => Ok(Recency::Month),
        Some("year") => Ok(Recency::Year),
        _ => Err(ToolError::invalid_input(
            "Field 'recency' must be day, week, month, year, or an integer day count",
        )),
    }
}

fn search_query_items(input: &Value) -> impl Iterator<Item = &Value> {
    input
        .get("search_query")
        .and_then(Value::as_array)
        .into_iter()
        .flat_map(|items| items.iter())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::web::contract::{CapabilityState, QueryCapabilities};

    #[test]
    fn rejects_mixed_queries_and_out_of_range_count_before_dispatch() {
        for input in [
            json!({"query":"x","search_query":[{"q":"y"}]}),
            json!({"search_query":[{"q":"x"},{"q":"y","domains":["b.example"]}]}),
        ] {
            assert!(
                search_query_from_input(&input)
                    .unwrap_err()
                    .to_string()
                    .contains("web.run")
            );
        }
        for count in [0, 51] {
            assert!(search_query_from_input(&json!({"query":"x","max_results":count})).is_err());
        }
    }

    #[test]
    fn receipt_separates_retrieval_display_and_rounded_windows() {
        for (days, window) in [(10, "month"), (400, "year")] {
            for count in [10, 11, 25, 50] {
                let query = search_query_from_input(
                    &json!({"query":"x","max_results":count,"recency":days}),
                )
                .unwrap();
                let raw = BackendSearch {
                    backend: BackendId::Tavily,
                    source: "tavily".into(),
                    backend_detail: None,
                    results: (1..=count)
                        .map(|i| {
                            SearchResult::new(
                                i,
                                "Result".into(),
                                format!("https://example.org/{i}"),
                                None,
                                None,
                            )
                        })
                        .collect(),
                    degraded: vec![],
                    note: None,
                };
                let response = finalize_search_response(
                    query,
                    QueryCapabilities {
                        recency: CapabilityState::Supported,
                        ..QueryCapabilities::count_only()
                    },
                    raw,
                    Instant::now(),
                );
                assert_eq!(response.count, 10);
                assert_eq!(response.receipt.retrieved, count);
                assert_eq!(response.receipt.shown, 10);
                assert_eq!(usize::from(response.receipt.requested.max_results), count);
                assert!(!response.receipt.honored.recency);
                assert!(
                    response
                        .receipt
                        .degraded
                        .contains(&DegradedReason::ApproximateRecency {
                            requested_days: days,
                            effective_window: window.to_owned()
                        })
                );
            }
        }
    }
}
