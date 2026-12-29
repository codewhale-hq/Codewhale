use futures_util::StreamExt;

use codewhale_config::catalog::{
    CatalogOffering, CatalogSource, ProviderCatalogDelta, base_url_fingerprint, now_unix,
};
use serde::Deserialize;

pub const SHOW_PROBE_LIMIT: usize = 8;

/// What `/api/show` reports about one tag. Both fields are optional because
/// older daemons omit `capabilities` and some architectures omit a context
/// length; a missing fact is unknown, never a "no".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OllamaTagProfile {
    pub capabilities: Option<Vec<String>>,
    pub context_length: Option<u64>,
}

impl OllamaTagProfile {
    pub fn has_capability(&self, name: &str) -> Option<bool> {
        self.capabilities
            .as_ref()
            .map(|caps| caps.iter().any(|cap| cap.eq_ignore_ascii_case(name)))
    }
}

/// Name heuristic for tags that cannot chat: embedding and reranking models.
/// Used only when the daemon did not report capabilities.
pub fn looks_like_non_chat_tag(tag: &str) -> bool {
    let lower = tag.to_ascii_lowercase();
    ["embed", "bge", "rerank", "minilm"]
        .iter()
        .any(|needle| lower.contains(needle))
}

#[derive(Debug, Deserialize)]
struct OllamaShowResponse {
    #[serde(default)]
    capabilities: Option<Vec<String>>,
    #[serde(default)]
    model_info: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Parse `POST /api/show` JSON into the facts model choice ranks on.
pub fn parse_ollama_show_response(payload: &str) -> anyhow::Result<OllamaTagProfile> {
    let parsed: OllamaShowResponse = serde_json::from_str(payload)
        .map_err(|err| anyhow::anyhow!("Failed to parse Ollama /api/show JSON: {err}"))?;
    let context_length = parsed.model_info.as_ref().and_then(|info| {
        info.iter()
            .filter(|(key, _)| key.ends_with(".context_length"))
            .find_map(|(_, value)| value.as_u64())
    });
    Ok(OllamaTagProfile {
        capabilities: parsed.capabilities,
        context_length,
    })
}

/// Strip a trailing `/v1` (with optional slash) so we can hit native `/api/tags`.
pub fn ollama_native_origin(v1_base: &str) -> String {
    let trimmed = v1_base.trim().trim_end_matches('/');
    if let Some(origin) = trimmed.strip_suffix("/v1") {
        origin.to_string()
    } else {
        trimmed.to_string()
    }
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagModel>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagModel {
    #[serde(default)]
    name: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    capabilities: Option<Vec<String>>,
    #[serde(default)]
    details: Option<serde_json::Value>,
    #[serde(default)]
    context_length: Option<u64>,
}

/// Parse native Ollama `GET /api/tags` JSON into sorted unique tag ids.
#[cfg(any(test, feature = "test-support"))]
pub fn parse_ollama_tags_response(payload: &str) -> anyhow::Result<Vec<String>> {
    parse_ollama_tags_with_profiles(payload).map(|(tags, _)| tags)
}

pub fn parse_ollama_tags_with_profiles(
    payload: &str,
) -> anyhow::Result<(
    Vec<String>,
    std::collections::HashMap<String, OllamaTagProfile>,
)> {
    let parsed: OllamaTagsResponse = serde_json::from_str(payload)
        .map_err(|err| anyhow::anyhow!("Failed to parse Ollama /api/tags JSON: {err}"))?;
    anyhow::ensure!(
        parsed.models.len() <= super::PROVIDER_CATALOG_MAX_ROWS,
        "Ollama catalog exceeds the model row limit"
    );
    let mut profiles = std::collections::HashMap::new();
    for row in parsed.models {
        let tag = if row.name.trim().is_empty() {
            row.model.trim()
        } else {
            row.name.trim()
        };
        if !codewhale_runtime::catalog_cache::valid_catalog_model_id(tag) {
            continue;
        }
        let profile = OllamaTagProfile {
            capabilities: row.capabilities,
            context_length: row
                .details
                .as_ref()
                .and_then(|details| details.get("context_length"))
                .and_then(serde_json::Value::as_u64)
                .or(row.context_length),
        };
        if let Some(previous) = profiles.insert(tag.to_string(), profile.clone()) {
            anyhow::ensure!(
                previous == profile,
                "Ollama reported conflicting tag capabilities"
            );
        }
    }
    let mut tags: Vec<String> = profiles.keys().cloned().collect();
    tags.sort();
    Ok((tags, profiles))
}

pub fn merge_ollama_profiles(
    profiles: &mut std::collections::HashMap<String, OllamaTagProfile>,
    fetched: std::collections::HashMap<String, OllamaTagProfile>,
) {
    for (tag, profile) in fetched {
        profiles
            .entry(tag)
            .and_modify(|known| {
                if known.capabilities.is_none() {
                    known.capabilities = profile.capabilities.clone();
                }
                if profile.context_length.is_some() {
                    known.context_length = profile.context_length;
                }
            })
            .or_insert(profile);
    }
}

pub fn ollama_catalog_delta(
    provider: &str,
    endpoint_v1: &str,
    tags: &[String],
    profiles: &std::collections::HashMap<String, OllamaTagProfile>,
    running_body: Option<&str>,
) -> ProviderCatalogDelta {
    let running: std::collections::HashMap<String, u64> = running_body
        .and_then(|body| serde_json::from_str::<OllamaTagsResponse>(body).ok())
        .filter(|response| response.models.len() <= super::PROVIDER_CATALOG_MAX_ROWS)
        .into_iter()
        .flat_map(|response| response.models)
        .filter_map(|row| {
            let context = row.context_length.filter(|value| *value > 0)?;
            let context = u32::try_from(context).ok().map(u64::from)?;
            let tag = if row.name.trim().is_empty() {
                row.model.trim()
            } else {
                row.name.trim()
            };
            (!tag.is_empty()).then(|| (tag.to_string(), context))
        })
        .collect();
    let unknown = OllamaTagProfile::default();
    let chat_tags: Vec<String> = tags
        .iter()
        .filter(|tag| codewhale_runtime::catalog_cache::valid_catalog_model_id(tag))
        .filter(|tag| {
            let profile = profiles.get(*tag).unwrap_or(&unknown);
            match profile.has_capability("completion") {
                Some(known) => known,
                None => !looks_like_non_chat_tag(tag),
            }
        })
        .cloned()
        .collect();
    let preferred = choose_chat_tag(&chat_tags, profiles);
    let fingerprint = base_url_fingerprint(endpoint_v1);
    let fetched_at = now_unix();
    let source = CatalogSource::Live {
        base_url_fingerprint: fingerprint.clone(),
        fetched_at,
    };
    let offerings = chat_tags
        .iter()
        .map(|tag| {
            let profile = profiles.get(tag).unwrap_or(&unknown);
            let running_context = running.get(tag).copied();
            let profile_context = profile
                .context_length
                .filter(|value| *value > 0)
                .and_then(|value| u32::try_from(value).ok())
                .map(u64::from);
            let context = running_context.or(profile_context);
            let mut fact_sources = std::collections::BTreeMap::new();
            if running_context.is_some() {
                fact_sources.insert("limit.context.ps".to_string(), source.clone());
            }
            let limit = context.map(|context| codewhale_config::models_dev::ModelsDevLimit {
                context: Some(context),
                input: profile_context,
                output: None,
            });
            CatalogOffering {
                provider: provider.to_string(),
                wire_model_id: tag.clone(),
                endpoint_key: "chat".into(),
                default_for_provider: preferred.as_deref() == Some(tag.as_str()),
                tool_call: profile.has_capability("tools"),
                reasoning: profile.has_capability("thinking"),
                fact_sources,
                limit,
                source: source.clone(),
                ..Default::default()
            }
        })
        .collect();
    ProviderCatalogDelta {
        provider: provider.to_string(),
        base_url_fingerprint: fingerprint,
        fetched_at,
        offerings,
    }
}

#[cfg(not(any(test, all(feature = "test-thread-scoped-state", debug_assertions))))]
pub const MODEL_LOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(not(any(test, all(feature = "test-thread-scoped-state", debug_assertions))))]
pub async fn load_model(origin: &str, tag: &str) -> bool {
    let Ok(client) = crate::platform_client_builder()
        .timeout(MODEL_LOAD_TIMEOUT)
        .build()
    else {
        return false;
    };
    client
        .post(format!("{origin}/api/generate"))
        .json(&serde_json::json!({ "model": tag }))
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
}

/// An unprofiled tag cannot become an executable catalog default.
pub async fn fetch_tag_profiles<F, Fut>(
    tags: &[String],
    profiles: &std::collections::HashMap<String, OllamaTagProfile>,
    mut fetch: F,
) -> std::collections::HashMap<String, OllamaTagProfile>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<OllamaTagProfile>>,
{
    let candidates: Vec<String> = tags
        .iter()
        .filter(|tag| {
            profiles
                .get(*tag)
                .is_none_or(|profile| profile.capabilities.is_none())
        })
        .cloned()
        .collect();
    let probes = futures_util::stream::iter(candidates.into_iter().map(|tag| {
        let future = fetch(tag.clone());
        async move {
            let result = future.await;
            (tag, result)
        }
    }));
    probes
        .buffer_unordered(SHOW_PROBE_LIMIT)
        .filter_map(|(tag, result)| futures_util::future::ready(match result {
            Ok(profile) => Some((tag, profile)),
            Err(err) => {
                tracing::debug!(target: "local_ollama", error = %err, tag = %tag, "POST /api/show probe failed");
                None
            }
        }))
        .collect()
        .await
}

fn looks_like_coder_tag(tag: &str) -> bool {
    let lower = tag.to_ascii_lowercase();
    lower.contains("coder") || lower.contains("code")
}

/// Pick the tag to use when no model is named.
///
/// A tag is a chat candidate when `/api/show` lists `completion`, or — when
/// the daemon reported no capabilities — when its name is not an embedding or
/// reranker. Among candidates: coder or tool-capable models first, then the
/// largest reported context, then alphabetical order for stability.
pub fn choose_chat_tag(
    tags: &[String],
    profiles: &std::collections::HashMap<String, OllamaTagProfile>,
) -> Option<String> {
    let unknown = OllamaTagProfile::default();
    tags.iter()
        .filter_map(|tag| {
            let profile = profiles.get(tag).unwrap_or(&unknown);
            let chat = match profile.has_capability("completion") {
                Some(known) => known,
                None => !looks_like_non_chat_tag(tag),
            };
            if !chat {
                return None;
            }
            let preferred =
                looks_like_coder_tag(tag) || profile.has_capability("tools").unwrap_or(false);
            Some((
                preferred,
                profile.context_length.unwrap_or(0),
                std::cmp::Reverse(tag.as_str()),
                tag,
            ))
        })
        .max_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)))
        .map(|(_, _, _, tag)| tag.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn parse_ollama_tags_response_reads_name_field() {
        let body = r#"{"models":[{"name":"qwen2.5:0.5b","model":"qwen2.5:0.5b","size":0}]}"#;
        let tags = parse_ollama_tags_response(body).expect("parse");
        assert_eq!(tags, vec!["qwen2.5:0.5b".to_string()]);
    }

    #[test]
    fn parse_ollama_tags_response_sorts_and_dedups() {
        let body = r#"{"models":[
            {"name":"zeta:tag"},
            {"name":"alpha:tag"},
            {"name":"alpha:tag"}
        ]}"#;
        let tags = parse_ollama_tags_response(body).expect("parse");
        assert_eq!(tags, vec!["alpha:tag".to_string(), "zeta:tag".to_string()]);
    }

    #[test]
    fn ollama_native_origin_strips_v1() {
        assert_eq!(
            ollama_native_origin("http://localhost:11434/v1"),
            "http://localhost:11434"
        );
        assert_eq!(
            ollama_native_origin("http://127.0.0.1:11434/v1/"),
            "http://127.0.0.1:11434"
        );
    }

    fn tags(names: &[&str]) -> Vec<String> {
        let mut tags: Vec<String> = names.iter().map(|name| (*name).to_string()).collect();
        tags.sort();
        tags
    }

    #[test]
    fn chat_tag_never_picks_an_embedding_model() {
        // With no /api/show facts the name decides.
        let tags = tags(&["qwen2.5-coder:7b", "qwen3:4b", "nomic-embed-text:latest"]);
        let chosen = choose_chat_tag(&tags, &HashMap::new());
        assert_eq!(chosen.as_deref(), Some("qwen2.5-coder:7b"));
    }

    #[test]
    fn embed_only_catalog_has_no_chat_tag() {
        let tags = tags(&[
            "nomic-embed-text:latest",
            "bge-m3:latest",
            "all-minilm:l6-v2",
            "qllama/bge-reranker-v2-m3:latest",
        ]);
        assert_eq!(choose_chat_tag(&tags, &HashMap::new()), None);
    }

    #[test]
    fn reported_capabilities_outrank_the_name_heuristic() {
        let tags = tags(&["alpha:1b", "mystery:latest", "zeta:8b"]);
        let mut profiles = HashMap::new();
        // An embedding model with an innocent name is excluded by its facts.
        profiles.insert(
            "alpha:1b".to_string(),
            OllamaTagProfile {
                capabilities: Some(vec!["embedding".into()]),
                context_length: Some(8_192),
            },
        );
        // Tool support is preferred over a larger context without it.
        profiles.insert(
            "mystery:latest".to_string(),
            OllamaTagProfile {
                capabilities: Some(vec!["completion".into(), "tools".into()]),
                context_length: Some(32_768),
            },
        );
        profiles.insert(
            "zeta:8b".to_string(),
            OllamaTagProfile {
                capabilities: Some(vec!["completion".into()]),
                context_length: Some(131_072),
            },
        );
        assert_eq!(
            choose_chat_tag(&tags, &profiles).as_deref(),
            Some("mystery:latest")
        );
    }

    #[test]
    fn larger_context_then_name_breaks_ties_among_equals() {
        let tags = tags(&["b-model:7b", "a-model:7b", "c-model:7b"]);
        let mut profiles = HashMap::new();
        profiles.insert(
            "c-model:7b".to_string(),
            OllamaTagProfile {
                capabilities: Some(vec!["completion".into()]),
                context_length: Some(65_536),
            },
        );
        assert_eq!(
            choose_chat_tag(&tags, &profiles).as_deref(),
            Some("c-model:7b")
        );
        assert_eq!(
            choose_chat_tag(&tags, &HashMap::new()).as_deref(),
            Some("a-model:7b"),
            "without facts the first chat tag wins, as before"
        );
    }

    #[test]
    fn parse_ollama_show_response_reads_capabilities_and_context() {
        let body = r#"{
            "capabilities": ["completion", "tools"],
            "model_info": {"general.architecture": "qwen2", "qwen2.context_length": 32768}
        }"#;
        let profile = parse_ollama_show_response(body).expect("parse");
        assert_eq!(
            profile.capabilities,
            Some(vec!["completion".to_string(), "tools".to_string()])
        );
        assert_eq!(profile.context_length, Some(32_768));
        let legacy = parse_ollama_show_response(r#"{"modelfile":""}"#).expect("parse");
        assert_eq!(legacy, OllamaTagProfile::default());
    }

    #[test]
    fn ollama_catalog_delta_preserves_show_context_and_tolerates_missing_caps() {
        let mut profiles = HashMap::new();
        profiles.insert(
            "qwen3:32b".to_string(),
            OllamaTagProfile {
                capabilities: Some(vec!["completion".into(), "tools".into(), "thinking".into()]),
                context_length: Some(131_072),
            },
        );
        profiles.insert(
            "legacy-llama:8b".to_string(),
            OllamaTagProfile {
                capabilities: None,
                context_length: Some(32_768),
            },
        );
        profiles.insert(
            "nomic-embed-text:latest".to_string(),
            OllamaTagProfile {
                capabilities: None,
                context_length: None,
            },
        );
        let tags = vec![
            "legacy-llama:8b".to_string(),
            "nomic-embed-text:latest".to_string(),
            "qwen3:32b".to_string(),
        ];

        let without_ps = ollama_catalog_delta(
            "ollama",
            "http://127.0.0.1:11434/v1",
            &tags,
            &profiles,
            None,
        );
        assert_eq!(without_ps.offerings.len(), 2);
        let qwen = without_ps
            .offerings
            .iter()
            .find(|row| row.wire_model_id == "qwen3:32b")
            .expect("qwen3 offering");
        assert_eq!(
            qwen.limit.as_ref().and_then(|limit| limit.context),
            Some(131_072)
        );
        assert_eq!(
            qwen.limit.as_ref().and_then(|limit| limit.input),
            Some(131_072)
        );
        assert!(!qwen.fact_sources.contains_key("limit.context.ps"));
        let legacy = without_ps
            .offerings
            .iter()
            .find(|row| row.wire_model_id == "legacy-llama:8b")
            .expect("legacy offering kept without capabilities");
        assert_eq!(
            legacy.limit.as_ref().and_then(|limit| limit.context),
            Some(32_768)
        );

        let running = r#"{"models":[{"name":"qwen3:32b","context_length":16384}]}"#;
        let with_ps = ollama_catalog_delta(
            "ollama",
            "http://127.0.0.1:11434/v1",
            &tags,
            &profiles,
            Some(running),
        );
        let qwen_ps = with_ps
            .offerings
            .iter()
            .find(|row| row.wire_model_id == "qwen3:32b")
            .expect("qwen3 ps offering");
        assert_eq!(
            qwen_ps.limit.as_ref().and_then(|limit| limit.context),
            Some(16_384)
        );
        assert_eq!(
            qwen_ps.limit.as_ref().and_then(|limit| limit.input),
            Some(131_072)
        );
        assert!(qwen_ps.fact_sources.contains_key("limit.context.ps"));
    }
}
