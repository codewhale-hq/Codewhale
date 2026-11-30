//! Live local Ollama catalog facts and unconfigured first-run adoption.
//!
//! Virgin sessions default to the DeepSeek costume (`deepseek-flash`). When a
//! real local daemon answers `GET /api/tags` (or the OpenAI-compat
//! `GET /v1/models` roster), the painted route must switch to a tag that
//! actually exists. Discovery never replaces an explicit provider/model,
//! including a configured route whose credentials need repair.

use crate::client::ollama_catalog::{
    OllamaTagProfile, fetch_tag_profile, fetch_tag_profiles, fetch_text, ollama_catalog_delta,
    ollama_native_origin, parse_ollama_tags_with_profiles,
};
use codewhale_config::ProviderKind;
use codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL;
use codewhale_runtime::config::Config;

/// Result of a successful local Ollama tags/models probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLocalOllamaCatalog {
    pub endpoint_v1: String,
    pub tags: Vec<String>,
    pub ticket: crate::provider_catalog_live::ProviderCatalogRefreshTicket,
    /// The tag adoption may switch to: a model that can hold a conversation.
    /// `None` when every live tag is an embedding/reranker model — adopting
    /// one of those would make every first message fail.
    pub chat_tag: Option<String>,
}

impl LiveLocalOllamaCatalog {
    /// The chat-capable tag to adopt, if the catalog has one.
    pub fn preferred_tag(&self) -> Option<&str> {
        self.chat_tag.as_deref()
    }
}

/// True when this session should adopt a live local catalog into chrome.
///
/// An unconfigured first run paints DeepSeek by default; a live local
/// roster can replace that default. Explicit routes are left alone,
/// and so is a provider picker the person has already started using: the
/// probe answers late, and switching provider under them would close the
/// picker mid-choice or mid-key.
#[must_use]
pub fn should_adopt_live_local_ollama(
    startup_route_configured: bool,
    provider: ProviderKind,
    picker_interacted: bool,
    onboarding_needs_key: bool,
) -> bool {
    if startup_route_configured {
        return false;
    }
    if provider == ProviderKind::Ollama {
        // Already on Ollama — route_runtime + #5795 own the tag; don't fight it.
        return false;
    }
    if picker_interacted {
        return false;
    }
    onboarding_needs_key
}

#[must_use]
pub fn startup_route_configured(config: &Config) -> bool {
    // First launch writes `default_text_model = DEFAULT_TEXT_MODEL` into
    // the generated config.toml; that line is the template, not a choice,
    // so it must not turn off local discovery on a later launch.
    let generated_default_model = config.provider.is_none()
        && config.default_text_model.as_deref() == Some(DEFAULT_TEXT_MODEL);
    config.provider.is_some()
        || (config.default_text_model.is_some() && !generated_default_model)
        || config.legacy_model.is_some()
        || codewhale_runtime::config::explicit_launch_provider_override().is_some()
        || codewhale_runtime::config::explicit_launch_model_override().is_some()
        || config
            .active_provider_identity()
            .ok()
            .as_ref()
            .and_then(|identity| config.provider_config_for(identity))
            .is_some_and(|entry| entry.model.is_some())
        || config.active_route_endpoint_configured()
}

pub async fn adopt_live_local_ollama_for_run(
    config: &mut Config,
    read_only: bool,
) -> Option<String> {
    let provider = config.active_provider_identity().ok()?.provider;
    if !should_adopt_live_local_ollama(startup_route_configured(config), provider, false, true) {
        return None;
    }
    let has_key = if read_only {
        config.active_route_api_key_read_only().is_ok()
    } else {
        crate::provider_readiness::has_api_key(config)
    };
    if has_key {
        return None;
    }
    let catalog = spawn_local_ollama_adoption_probe(config, true)?
        .await
        .ok()??;
    let tag = catalog.preferred_tag()?.to_string();
    config.provider = Some(ProviderKind::Ollama.as_str().to_string());
    config.default_text_model = Some(tag.clone());
    Some(tag)
}

/// Resolve the OpenAI-compat Ollama base URL (`…/v1`) from config defaults.
pub fn ollama_v1_base_url(config: &Config) -> String {
    config
        .resolve_provider_pin_identity("ollama")
        .ok()
        .filter(|identity| identity.provider == ProviderKind::Ollama)
        .map(|identity| config.base_url_for_route(&identity))
        .unwrap_or_default()
}

fn record_ollama_tags_into_lake(
    ticket: &crate::provider_catalog_live::ProviderCatalogRefreshTicket,
    endpoint_v1: &str,
    tags: &[String],
    profiles: &std::collections::HashMap<String, OllamaTagProfile>,
    running_body: Option<&str>,
) -> Option<String> {
    let delta = ollama_catalog_delta("ollama", endpoint_v1, tags, profiles, running_body);
    let chat_tag = delta
        .offerings
        .iter()
        .find(|offering| offering.default_for_provider)
        .map(|offering| offering.wire_model_id.clone());
    if matches!(
        crate::provider_catalog_live::record_success_if_current(ticket, delta),
        Some(codewhale_config::catalog::CatalogStatus::Fresh)
    ) {
        chat_tag
    } else {
        None
    }
}

/// Probe local Ollama for a live catalog. Prefers native `/api/tags`, falls
/// back to OpenAI-compat `/v1/models`. Returns `None` when nothing useful
/// answered — never invents a tag.
pub async fn probe_live_local_ollama_catalog(config: &Config) -> Option<LiveLocalOllamaCatalog> {
    let endpoint_v1 = ollama_v1_base_url(config);
    let origin = ollama_native_origin(&endpoint_v1);
    let identity = config
        .builtin_provider_identity(ProviderKind::Ollama)
        .ok()?;
    let ticket =
        crate::provider_catalog_live::begin_scoped_refresh(config, &identity, &endpoint_v1).ok()?;
    let tags_url = format!("{origin}/api/tags");
    let (tags, mut profiles) = match fetch_text(&tags_url).await {
        Ok(body) => match parse_ollama_tags_with_profiles(&body) {
            Ok((tags, profiles)) if !tags.is_empty() => (tags, profiles),
            Ok((tags, profiles)) => {
                record_ollama_tags_into_lake(&ticket, &endpoint_v1, &tags, &profiles, None);
                return Some(LiveLocalOllamaCatalog {
                    endpoint_v1,
                    tags,
                    ticket,
                    chat_tag: None,
                });
            }
            Err(err) => {
                tracing::debug!(target: "local_ollama", error = %err, "GET /api/tags returned unusable body");
                (Vec::new(), std::collections::HashMap::new())
            }
        },
        Err(err) => {
            tracing::debug!(target: "local_ollama", error = %err, url = %tags_url, "GET /api/tags probe failed");
            (Vec::new(), std::collections::HashMap::new())
        }
    };
    let tags = if tags.is_empty() {
        let models_url = format!("{}/models", endpoint_v1.trim_end_matches('/'));
        match fetch_text(&models_url).await {
            Ok(body) => match crate::client::parse_models_response(&body) {
                Ok(models) if !models.is_empty() => {
                    models.into_iter().map(|model| model.id).collect()
                }
                Ok(_) => {
                    record_ollama_tags_into_lake(&ticket, &endpoint_v1, &[], &profiles, None);
                    return Some(LiveLocalOllamaCatalog {
                        endpoint_v1,
                        tags: Vec::new(),
                        ticket,
                        chat_tag: None,
                    });
                }
                Err(_) => return None,
            },
            Err(_) => return None,
        }
    } else {
        tags
    };
    let fetched = tokio::time::timeout(
        crate::client::NON_STREAMING_HTTP_TIMEOUT,
        fetch_tag_profiles(&tags, &profiles, |tag| {
            let origin = &origin;
            async move { fetch_tag_profile(origin, &tag).await }
        }),
    )
    .await
    .ok()?;
    for (tag, profile) in fetched {
        profiles
            .entry(tag)
            .and_modify(|known| {
                if known.capabilities.is_none() {
                    known.capabilities = profile.capabilities.clone();
                }
                if known.context_length.is_none() {
                    known.context_length = profile.context_length;
                }
            })
            .or_insert(profile);
    }
    if tags.iter().any(|tag| {
        profiles
            .get(tag)
            .is_none_or(|profile| profile.capabilities.is_none())
    }) {
        let delta = ollama_catalog_delta("ollama", &endpoint_v1, &tags, &profiles, None);
        let chat_tag = delta
            .offerings
            .iter()
            .find(|offering| offering.default_for_provider)
            .map(|offering| offering.wire_model_id.clone())?;
        return Some(LiveLocalOllamaCatalog {
            endpoint_v1,
            tags,
            ticket,
            chat_tag: Some(chat_tag),
        });
    }
    let running_body = fetch_text(&format!("{origin}/api/ps")).await.ok();
    let chat_tag = record_ollama_tags_into_lake(
        &ticket,
        &endpoint_v1,
        &tags,
        &profiles,
        running_body.as_deref(),
    );
    Some(LiveLocalOllamaCatalog {
        endpoint_v1,
        tags,
        ticket,
        chat_tag,
    })
}

/// Env opt-out for harnesses that must not see the developer's machine.
///
/// `spawn_local_ollama_adoption_probe` is already inert under `cfg(test)`, but
/// the PTY suites spawn the real binary, so that guard never reaches them. A
/// developer running Ollama on :11434 therefore gets the launch screen replaced
/// by a "Provider switched: deepseek -> ollama" notice, and the PTY tests that
/// wait for launch text fail on their machine while CI stays green. Sealing the
/// HOME is not enough, because this leak arrives over the loopback network
/// rather than through the filesystem.
pub const DISABLE_LOCAL_OLLAMA_PROBE_ENV: &str = "CODEWHALE_DISABLE_LOCAL_OLLAMA_PROBE";

fn local_ollama_probe_disabled() -> bool {
    std::env::var_os(DISABLE_LOCAL_OLLAMA_PROBE_ENV).is_some_and(|value| !value.is_empty())
}

/// Background probe used by the event loop (mirrors `spawn_startup_version_check`).
pub fn spawn_local_ollama_adoption_probe(
    config: &Config,
    should_probe: bool,
) -> Option<tokio::task::JoinHandle<Option<LiveLocalOllamaCatalog>>> {
    if !should_probe || local_ollama_probe_disabled() {
        return None;
    }
    #[cfg(any(
        test,
        feature = "test-support",
        all(feature = "test-thread-scoped-state", debug_assertions)
    ))]
    {
        let _ = config;
        None
    }
    #[cfg(not(any(
        test,
        feature = "test-support",
        all(feature = "test-thread-scoped-state", debug_assertions)
    )))]
    {
        let config = config.clone();
        Some(tokio::spawn(async move {
            probe_live_local_ollama_catalog(&config).await
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ollama_catalog::{
        choose_chat_tag, parse_ollama_show_response, parse_ollama_tags_response,
    };
    use crate::test_support::{EnvVarGuard, lock_test_env};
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
        // The installed-0.10.0 re-run adopted `nomic-embed-text:latest`
        // because it sorted first; with no /api/show facts the name decides.
        let tags = tags(&["qwen2.5-coder:7b", "qwen3:4b", "nomic-embed-text:latest"]);
        let chosen = choose_chat_tag(&tags, &HashMap::new());
        assert_eq!(chosen.as_deref(), Some("qwen2.5-coder:7b"));
    }

    #[test]
    fn embed_only_catalog_adopts_nothing() {
        let tags = tags(&[
            "nomic-embed-text:latest",
            "bge-m3:latest",
            "all-minilm:l6-v2",
            "qllama/bge-reranker-v2-m3:latest",
        ]);
        assert_eq!(choose_chat_tag(&tags, &HashMap::new()), None);
        let catalog = LiveLocalOllamaCatalog {
            endpoint_v1: "http://localhost:11434/v1".into(),
            ticket: crate::provider_catalog_live::begin_refresh_for_identity(
                ProviderKind::Ollama,
                "ollama",
                "http://localhost:11434/v1",
            ),
            chat_tag: choose_chat_tag(&tags, &HashMap::new()),
            tags,
        };
        assert_eq!(catalog.preferred_tag(), None);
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

    #[tokio::test]
    async fn probe_live_local_ollama_catalog_reads_api_tags() {
        let _lock = lock_test_env();
        let _live = crate::provider_lake::lock_live_snapshot();
        let home = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        crate::provider_catalog_live::reset_cache_for_test();
        crate::provider_lake::clear_live_snapshot();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            use std::io::{Read, Write};
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let body = br#"{"models":[{"name":"qwen2.5:0.5b","model":"qwen2.5:0.5b","capabilities":["completion"]}]}"#;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        });

        let endpoint = format!("http://{addr}/v1");
        let mut config = Config::default();
        config
            .provider_config_for_mut(&config.test_identity_for_kind(ProviderKind::Ollama))
            .unwrap()
            .base_url = Some(endpoint.clone());

        let catalog = probe_live_local_ollama_catalog(&config)
            .await
            .expect("tags probe should succeed");
        assert_eq!(catalog.endpoint_v1, endpoint);
        assert_eq!(catalog.tags, vec!["qwen2.5:0.5b".to_string()]);
        assert_eq!(catalog.preferred_tag(), Some("qwen2.5:0.5b"));

        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/api/tags"))
            .respond_with(
                wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "models": [
                        {"name": "confirmed:tag", "capabilities": ["completion"]},
                        {"name": "unknown:tag"}
                    ]
                })),
            )
            .mount(&server)
            .await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/api/show"))
            .respond_with(wiremock::ResponseTemplate::new(503))
            .mount(&server)
            .await;
        let partial_endpoint = format!("{}/v1", server.uri());
        config
            .provider_config_for_mut(&config.test_identity_for_kind(ProviderKind::Ollama))
            .unwrap()
            .base_url = Some(partial_endpoint.clone());
        let partial = probe_live_local_ollama_catalog(&config)
            .await
            .expect("confirmed tag is available for this session");
        assert_eq!(partial.preferred_tag(), Some("confirmed:tag"));
        assert!(
            crate::provider_catalog_live::cached_entry_for_route(
                ProviderKind::Ollama,
                "ollama",
                &partial_endpoint,
            )
            .unwrap()
            .is_none()
        );

        let server = wiremock::MockServer::start().await;
        let models: Vec<_> = (0..12)
            .map(|index| serde_json::json!({"name": format!("model-{index:02}:tag")}))
            .collect();
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/api/tags"))
            .respond_with(
                wiremock::ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"models": models})),
            )
            .mount(&server)
            .await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/api/show"))
            .respond_with(|request: &wiremock::Request| {
                let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
                let capability = if body["model"] == "model-00:tag" {
                    "embedding"
                } else {
                    "completion"
                };
                wiremock::ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"capabilities": [capability]}))
            })
            .mount(&server)
            .await;
        let endpoint = format!("{}/v1", server.uri());
        config
            .provider_config_for_mut(&config.test_identity_for_kind(ProviderKind::Ollama))
            .unwrap()
            .base_url = Some(endpoint.clone());
        let complete = probe_live_local_ollama_catalog(&config).await.unwrap();
        assert!(complete.preferred_tag().is_some());
        let cached = crate::provider_catalog_live::cached_entry_for_route(
            ProviderKind::Ollama,
            "ollama",
            &endpoint,
        )
        .unwrap()
        .unwrap();
        assert_eq!(cached.offerings.len(), 11);
        assert!(
            cached
                .offerings
                .iter()
                .all(|row| row.wire_model_id != "model-00:tag")
        );
    }
}
