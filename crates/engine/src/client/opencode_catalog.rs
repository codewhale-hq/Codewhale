use super::{CatalogOffering, CatalogRefreshError, CatalogSource};
use codewhale_config::models_dev::ModelsDevLimit;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Deserialize)]
struct Inventory {
    data: Vec<Value>,
}

pub(crate) fn official_listing(base: &str) -> bool {
    codewhale_config::opencode_go_listing_base_url(base) == "https://opencode.ai/inference/go/v1"
}

fn supported(capability: &Value) -> Option<bool> {
    capability
        .as_bool()
        .or_else(|| capability["supported"].as_bool())
}

fn contains_secret(value: &Value, secret: &str) -> bool {
    match value {
        Value::String(text) => text.contains(secret),
        Value::Array(items) => items.iter().any(|item| contains_secret(item, secret)),
        Value::Object(fields) => fields
            .iter()
            .any(|(key, item)| key.contains(secret) || contains_secret(item, secret)),
        _ => false,
    }
}

fn chat_api(connection: &str, api: &Value) -> Option<(&'static str, String)> {
    let endpoints = api.as_object()?;
    if endpoints.len() != 1 {
        return None;
    }
    let (name, endpoint) = endpoints.iter().next()?;
    let key = match name.as_str() {
        "chat-completions" => "chat",
        "messages" => "messages",
        "responses" => "responses",
        "generate-content" => "generate-content",
        _ => return None,
    };
    let url = codewhale_config::opencode_go_dispatch_base_url(
        connection,
        endpoint["base_url"].as_str()?,
    )?;
    Some((key, url))
}

pub(super) fn parse(
    body: &str,
    provider: &str,
    base: &str,
    fingerprint: &str,
    fetched_at: u64,
    secrets: &[String],
) -> Result<Option<Vec<CatalogOffering>>, CatalogRefreshError> {
    let listing: Inventory =
        serde_json::from_str(body).map_err(|_| CatalogRefreshError::InvalidResponse)?;
    if listing.data.is_empty() {
        return Ok(Some(Vec::new()));
    }
    if !official_listing(base)
        && !listing
            .data
            .iter()
            .any(|row| row.get("type").is_some() || row.get("api").is_some())
    {
        return Ok(None);
    }
    let mut offerings = Vec::new();
    let mut seen = HashSet::new();
    for row in listing.data {
        let Some(id) = row["id"]
            .as_str()
            .filter(|id| codewhale_runtime::catalog_cache::valid_catalog_model_id(id))
        else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            return Err(CatalogRefreshError::InvalidResponse);
        }
        if secrets.iter().any(|secret| {
            !secret.is_empty()
                && (id.contains(secret)
                    || ["type", "name", "api", "modalities"].iter().any(|key| {
                        row.get(*key)
                            .is_some_and(|value| contains_secret(value, secret))
                    }))
        }) {
            return Err(CatalogRefreshError::InvalidResponse);
        }
        let model_type = row["type"].as_str().unwrap_or("unknown");
        let active = !matches!(
            row["status"].as_str(),
            Some("disabled" | "deprecated" | "retired")
        ) && row["disabled"].as_bool() != Some(true)
            && row["enabled"].as_bool() != Some(false);
        let route = if model_type == "chat" && active {
            chat_api(base, &row["api"])
        } else {
            None
        };
        let (endpoint, api) = match route {
            Some((key, url)) => (key, Some(url)),
            None => ("unproven", None),
        };
        let limit = ModelsDevLimit {
            context: row["limit"]["context"].as_u64().filter(|n| *n > 0),
            input: row["limit"]["input"].as_u64().filter(|n| *n > 0),
            output: row["limit"]["output"].as_u64().filter(|n| *n > 0),
        };
        offerings.push(CatalogOffering {
            provider: provider.to_owned(),
            wire_model_id: id.to_owned(),
            name: row["name"].as_str().map(str::to_owned),
            model_type: Some(model_type.to_owned()),
            modalities: serde_json::from_value(row["modalities"].clone()).ok(),
            endpoint_key: endpoint.to_owned(),
            provider_api: api,
            status: if active {
                None
            } else {
                Some("disabled".into())
            },
            limit: (limit != ModelsDevLimit::default()).then_some(limit),
            reasoning: supported(&row["capabilities"]["reasoning"]),
            tool_call: supported(&row["capabilities"]["tools"]),
            source: CatalogSource::Live {
                base_url_fingerprint: fingerprint.to_owned(),
                fetched_at,
            },
            ..Default::default()
        });
    }
    if offerings.is_empty() {
        return Err(CatalogRefreshError::InvalidResponse);
    }
    Ok(Some(offerings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_go_url_uses_normalized_https_authority_and_exact_path() {
        assert!(official_listing("https://opencode.ai:443/inference/go/v1/"));
        assert!(official_listing("https://OPENCODE.ai:443/zen/go/v1"));
        assert!(!official_listing("https://opencode.ai/inference/GO/v1"));
        assert!(!official_listing("https://opencode.ai:444/inference/go/v1"));
        assert!(!official_listing(
            "https://user@opencode.ai/inference/go/v1"
        ));
    }

    #[test]
    fn official_empty_or_untyped_listing_never_falls_back_to_legacy_roster() {
        let base = "https://opencode.ai/inference/go/v1";
        let empty = parse(r#"{"data":[]}"#, "opencode-go", base, "fingerprint", 1, &[])
            .unwrap()
            .unwrap();
        assert!(empty.is_empty());
        let untyped = parse(
            r#"{"data":[{"id":"step-5","object":"model"}]}"#,
            "opencode-go",
            base,
            "fingerprint",
            1,
            &[],
        )
        .unwrap()
        .unwrap();
        assert_eq!(untyped[0].endpoint_key, "unproven");
        assert!(untyped[0].provider_api.is_none());
    }
}
