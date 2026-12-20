use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};

pub(super) const EXT: &str = "io.codewhale";

pub(super) fn timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
}

pub(super) fn meta(document_type: &str) -> Value {
    json!({"type": "meta", "meta": {
        "schema_version": "ATIF-v2.0", "document_type": document_type,
        "create_time": timestamp()
    }})
}

pub(super) fn envelope(
    kind: &str,
    session: Option<&str>,
    trajectory: Option<&str>,
    payload: Value,
) -> Value {
    let mut row = json!({"type": kind, (kind): payload});
    if let Some(session) = session {
        row["session_id"] = json!(session);
    }
    if let Some(trajectory) = trajectory {
        row["trajectory_id"] = json!(trajectory);
    }
    row
}

pub(super) fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

pub(super) fn reasoning(text: &str) -> Value {
    json!({"type": "reasoning", "reasoning": {"text": text}})
}

pub(super) fn push_part(target: &mut Value, field: &str, part: Value) {
    let object = target.as_object_mut().expect("ATIF content container");
    let parts = object.entry(field).or_insert_with(|| json!([]));
    let parts = parts.as_array_mut().expect("ATIF content parts");
    if let Some(previous) = parts.last_mut()
        && previous["type"] == part["type"]
        && foldable(previous)
        && foldable(&part)
    {
        let strings = match part["type"].as_str() {
            Some("text") => Some((&mut previous["text"], &part["text"])),
            Some("reasoning")
                if previous["reasoning"].get("signature").is_none()
                    && part["reasoning"].get("signature").is_none() =>
            {
                Some((
                    &mut previous["reasoning"]["text"],
                    &part["reasoning"]["text"],
                ))
            }
            _ => None,
        };
        if let Some((old, new)) = strings
            && let (Value::String(old), Some(new)) = (old, new.as_str())
        {
            old.push_str(new);
            return;
        }
    }
    parts.push(part);
}

fn foldable(part: &Value) -> bool {
    ["modified_fields", "extensions"].into_iter().all(|field| {
        part.get(field)
            .is_none_or(|fields| fields.as_object().is_some_and(serde_json::Map::is_empty))
    })
}

pub(super) fn event_step(mut step: Value) -> Value {
    let fields = step.as_object_mut().expect("ATIF step object");
    for key in [
        "step_id",
        "event_ids",
        "original_trajectory_id",
        "original_trajectory_reason",
    ] {
        fields.remove(key);
    }
    if let Some(parts) = step.get_mut("content").and_then(Value::as_array_mut) {
        omit_part_types(parts);
    }
    if let Some(actions) = step.get_mut("actions").and_then(Value::as_array_mut) {
        for action in actions {
            *action = event_action(action.take());
        }
    }
    step
}

pub(super) fn event_action(mut action: Value) -> Value {
    action
        .as_object_mut()
        .expect("ATIF action object")
        .remove("event_ids");
    if let Some(parts) = action.get_mut("output").and_then(Value::as_array_mut) {
        omit_part_types(parts);
    }
    if let Some(canonical) = action.get_mut("canonical") {
        omit_canonical_types(canonical);
    }
    action
}

fn omit_part_types(parts: &mut [Value]) {
    for part in parts {
        part.as_object_mut()
            .expect("ATIF content part object")
            .remove("type");
    }
}

fn omit_canonical_types(canonical: &mut Value) {
    canonical
        .as_object_mut()
        .expect("ATIF canonical action object")
        .remove("type");
    if let Some(actions) = canonical
        .pointer_mut("/multi/actions")
        .and_then(Value::as_array_mut)
    {
        for action in actions {
            omit_canonical_types(action);
        }
    }
}

pub(super) fn push_id(value: &mut Value, id: String) {
    value
        .as_object_mut()
        .expect("ATIF step or action")
        .entry("event_ids")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .expect("ATIF event IDs array")
        .push(json!(id));
}

pub(super) fn metrics(metrics: &super::super::AtifMetrics) -> Value {
    let extra = metrics.extra.as_ref();
    let get = |field| {
        extra
            .and_then(|extra| extra.get(field))
            .and_then(Value::as_u64)
    };
    let mut result = token_metrics(
        metrics.prompt_tokens,
        metrics.completion_tokens,
        metrics.cached_tokens,
        get("cache_write_tokens"),
        get("reasoning_tokens"),
    );
    for (target, source) in [
        ("duration_ms", "request_ms"),
        ("time_to_first_token_ms", "first_token_ms"),
    ] {
        if let Some(value) = get(source) {
            result[target] = json!(value);
        }
    }
    if let Some(cost) = metrics
        .cost_usd
        .filter(|cost| cost.is_finite() && *cost >= 0.0)
    {
        result["cost_usd"] = json!(cost);
    }
    result
}

pub(super) fn token_metrics(
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    reasoning: Option<u64>,
) -> Value {
    let mut metrics = json!({});
    let cache = (cache_read.is_some() || cache_write.is_some()).then(|| {
        cache_read
            .unwrap_or_default()
            .saturating_add(cache_write.unwrap_or_default())
    });
    for (field, value) in [
        ("input_tokens", input.max(cache)),
        ("output_tokens", output.max(reasoning)),
        ("cache_read_tokens", cache_read),
        ("cache_write_tokens", cache_write),
        ("reasoning_tokens", reasoning),
    ] {
        if let Some(value) = value {
            metrics[field] = json!(value);
        }
    }
    metrics
}

pub(super) fn rollup(steps: &[Value], bounds: &Value) -> Value {
    let mut result = json!({"total_steps": steps.len()});
    let mut llm_calls = 0;
    let mut costs = 0.0;
    let mut complete_cost = true;
    let mut has_cost = false;
    for step in steps {
        let step_metrics = &step["metrics"];
        let inferred_call = step["source"] == "agent"
            && (step.get("stop_reason").is_some()
                || step["content"]
                    .as_array()
                    .is_some_and(|parts| parts.iter().any(|part| part["type"] != "action")));
        llm_calls += usize::from(!step_metrics.is_null() || inferred_call);
        if inferred_call && step_metrics.is_null() {
            complete_cost = false;
        }
        let action_metrics = step["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|action| action.get("metrics"));
        for metric in step.get("metrics").into_iter().chain(action_metrics) {
            for key in [
                "input_tokens",
                "output_tokens",
                "cache_read_tokens",
                "cache_write_tokens",
                "reasoning_tokens",
            ] {
                if let Some(value) = metric[key].as_u64() {
                    let total = format!("total_{key}");
                    result[&total] = json!(
                        result[&total]
                            .as_u64()
                            .unwrap_or_default()
                            .saturating_add(value)
                    );
                }
            }
            if let Some(cost) = metric["cost_usd"].as_f64() {
                costs += cost;
                has_cost = true;
            } else {
                complete_cost = false;
            }
        }
        llm_calls += step["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|action| action.get("metrics").is_some())
            .count();
    }
    result["total_llm_calls"] = json!(llm_calls);
    if complete_cost && has_cost && costs.is_finite() {
        result["total_cost_usd"] = json!(costs);
    }
    if let (Some(start), Some(end)) = (
        bounds["start_time"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok()),
        bounds["end_time"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok()),
    ) {
        result["total_duration_ms"] = json!((end - start).num_milliseconds().max(0));
    }
    result
}
