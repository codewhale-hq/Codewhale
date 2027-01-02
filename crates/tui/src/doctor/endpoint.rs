use codewhale_runtime::config::Config;

use crate::{ApiKeySource, resolve_credential_diagnostic};

/// Build the `capability` section for the machine-readable doctor report.
///
/// Returns a JSON value with the resolved provider, resolved model, context
/// window, max output, thinking support, cache telemetry support, and request
/// payload mode.
pub(crate) fn provider_capability_report(config: &Config) -> serde_json::Value {
    use serde_json::json;

    let identity = match config.active_provider_identity() {
        Ok(identity) => identity,
        Err(_) => {
            return json!({"provider": config.provider, "ready": false, "route_error": "provider_identity_unavailable", "auth": {"availability": "unavailable", "source": "unknown"}});
        }
    };
    let provider = identity.provider;
    let configured_model = config.default_model();
    let route_result = codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
        config,
        &identity,
        Some(&configured_model),
    );
    let route_error = route_result
        .is_err()
        .then_some("route_resolution_failed_details_omitted");
    let route = route_result.ok();
    let resolved_model = route
        .as_ref()
        .map_or(configured_model.as_str(), |route| route.model.as_str());
    // Wire-aware so a custom provider's `wire = "responses" | "anthropic"`
    // reports the payload mode the client will actually speak instead of the
    // static Chat default.
    let cap = codewhale_engine::provider_lake::provider_capability_with_wire(
        provider,
        resolved_model,
        config.provider_wire_dialect(&identity),
    );
    let route_profile = route.as_ref().map(|route| {
        codewhale_engine::model_profile::resolved_capability_profile_for_route(
            provider,
            resolved_model,
            route.candidate.capabilities(),
            route.candidate.limits(),
        )
    });
    let context_window = route
        .as_ref()
        .map_or(cap.context_window, |route| route.context_window.tokens);
    let context_window_source = route.as_ref().map_or(
        codewhale_engine::route_runtime::ContextWindowSource::Fallback.label(),
        |route| route.context_window.source.label(),
    );
    // `null` when neither the resolved route nor the compatibility matrix
    // publishes an output ceiling — doctor must not invent one.
    let max_output = route_profile
        .as_ref()
        .and_then(|profile| profile.max_output)
        .or(cap.max_output);
    // The K3 family (bare K3 ids and the K3.1 spellings) is always-thinking
    // on the exact membership endpoint; the membership K3.1 spellings carry
    // no global catalog reasoning flag, so without this force the doctor
    // would report `thinking_supported: false` for a route that rejects
    // disabled thinking.
    let is_kimi_code_k3_family = route.as_ref().is_some_and(|route| {
        let base_url = &route.candidate.endpoint().base_url;
        let wire_model = route.candidate.wire_model_id().as_str();
        codewhale_runtime::config::is_exact_kimi_code_k3_route(provider, base_url, wire_model)
            || codewhale_runtime::config::is_kimi_code_k31_route(provider, base_url, wire_model)
    });
    let thinking_supported = is_kimi_code_k3_family
        || route_profile
            .as_ref()
            .map_or(cap.thinking_supported, |profile| {
                profile.supports_reasoning()
            });
    let cache_telemetry_supported = route_profile
        .as_ref()
        .map_or(cap.cache_telemetry_supported, |profile| {
            profile.prompt_caching.is_supported()
        });
    let request_payload_mode = route_profile
        .as_ref()
        .map_or(cap.request_payload_mode, |profile| {
            profile.request_payload_mode
        });
    let alias_deprecation = config.active_deepseek_alias_deprecation();

    json!({
        "resolved_provider": identity.key.as_str(),
        "resolved_model": resolved_model,
        "context_window": context_window,
        "context_window_source": context_window_source,
        "max_output": max_output,
        "thinking_supported": thinking_supported,
        "cache_telemetry_supported": cache_telemetry_supported,
        "request_payload_mode": serde_json::to_value(request_payload_mode).unwrap_or_default(),
        "route_error": route_error,
        "alias_deprecation": alias_deprecation,
    })
}

pub(crate) fn doctor_route_report(config: &Config) -> serde_json::Value {
    use serde_json::json;

    let target = doctor_api_target(config);
    let identity = match config.active_provider_identity() {
        Ok(identity) => identity,
        Err(_) => {
            return json!({"provider": config.provider, "ready": false, "route_error": "provider_identity_unavailable", "auth": {"availability": "unavailable", "source": "unknown"}});
        }
    };
    let provider = identity.provider;
    let redacted_base_url = codewhale_config::structural_url_authority(&target.base_url);
    let route_result = codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
        config,
        &identity,
        Some(&target.model),
    );
    let route_error = route_result
        .is_err()
        .then_some("route_resolution_failed_details_omitted");
    let context_window = route_result
        .ok()
        .map(|route| {
        json!({
            "tokens": route.context_window.tokens,
            "source": route.context_window.source.label(),
        })
    })
    .unwrap_or_else(|| {
        json!({
            "tokens": codewhale_engine::provider_lake::provider_capability(provider, &target.model).context_window,
            "source": codewhale_engine::route_runtime::ContextWindowSource::Fallback.label(),
        })
    });

    let route_identity =
        codewhale_runtime::config::moonshot_k3_route_display_name(&target.base_url, &target.model);
    let credential = resolve_credential_diagnostic(config);

    json!({
        "provider": target.provider,
        "provider_source": doctor_provider_source(config),
        "provider_config_table": doctor_provider_config_table(&identity),
        "model": target.model,
        "route_identity": route_identity,
        "wire_protocol": doctor_wire_protocol(provider),
        "base_url": {
            "redacted": redacted_base_url,
            "class": doctor_base_url_class(provider, &target.base_url),
            "fingerprint": codewhale_util::utils::redacted_identifier_for_log(&target.base_url),
        },
        "auth": {
            "scheme": doctor_auth_scheme(config),
            "source": doctor_api_key_source_label(credential.source),
            "availability": credential.availability.label(),
        },
        "context_window": context_window,
        "route_error": route_error,
    })
}

pub(super) fn doctor_provider_config_table(
    identity: &codewhale_runtime::config::ProviderIdentity,
) -> String {
    format!(
        "providers.{}",
        identity.config_table_key().unwrap_or_else(|_| identity
            .compatibility()
            .map_or(identity.key.as_str(), |row| row.config_key))
    )
}

pub(super) struct DoctorRouteSource {
    pub(super) provider: String,
    pub(super) model: String,
}

pub(super) fn doctor_route_source(
    config: &Config,
    profile: Option<&str>,
    local_adopted: bool,
) -> DoctorRouteSource {
    if local_adopted {
        return DoctorRouteSource {
            provider: "live local Ollama (--probe-local)".to_string(),
            model: "live local Ollama (--probe-local)".to_string(),
        };
    }
    let profile_note = profile
        .map(str::trim)
        .filter(|profile| !profile.is_empty())
        .map(|profile| format!(" with profile `{profile}`"))
        .unwrap_or_default();
    let provider = if config.route_provenance.provider_from_managed {
        "managed configuration".to_string()
    } else if config.route_provenance.provider_from_env
        || codewhale_runtime::config::explicit_launch_provider_override().is_some()
    {
        "environment CODEWHALE_PROVIDER".to_string()
    } else if config.route_provenance.provider_from_saved_selection {
        "saved selection in settings.toml".to_string()
    } else if config
        .provider
        .as_ref()
        .is_some_and(|provider| !provider.trim().is_empty())
    {
        if config.route_provenance.provider_from_profile {
            format!("config `provider`{profile_note}")
        } else {
            "config `provider`".to_string()
        }
    } else {
        "the built-in default".to_string()
    };
    let model_profile_note = if config.route_provenance.model_from_profile {
        profile_note.as_str()
    } else {
        ""
    };
    let provider_model_table = config.active_provider_identity().ok().filter(|identity| {
        config
            .provider_config_for(identity)
            .and_then(|entry| entry.model.as_deref())
            .is_some_and(|model| !model.trim().is_empty())
    });
    let model = if config.route_provenance.model_from_managed {
        "managed configuration".to_string()
    } else if codewhale_runtime::config::explicit_launch_model_override().is_some() {
        "environment CODEWHALE_MODEL".to_string()
    } else if config.environment_model_applied {
        "environment model override".to_string()
    } else if config.route_provenance.model_from_saved_selection {
        "saved selection in settings.toml".to_string()
    } else if let Some(identity) = provider_model_table {
        format!(
            "config `[{}].model`{model_profile_note}",
            doctor_provider_config_table(&identity)
        )
    } else if config.default_model_uses_root_default_text_model() {
        format!("config `default_text_model`{model_profile_note}")
    } else {
        "the provider default".to_string()
    };
    DoctorRouteSource { provider, model }
}

pub(super) fn doctor_setup_route_record_is_stale(
    record: &str,
    provider: &str,
    model: &str,
) -> bool {
    let mut recorded_provider: Option<&str> = None;
    let mut recorded_model: Option<&str> = None;
    for segment in record.split([',', ';']) {
        let part = segment.trim();
        if let Some(value) = part.strip_prefix("provider=") {
            recorded_provider = Some(value.split_whitespace().next().unwrap_or_default());
        } else if let Some(value) = part.strip_prefix("model=") {
            recorded_model = Some(value.trim());
        }
    }
    let model = model.trim().trim_start_matches("models/");
    let provider_stale = recorded_provider.is_some_and(|recorded| recorded != provider);
    let model_stale = recorded_model.is_some_and(|recorded| {
        if let Some(effective) = recorded.strip_prefix("auto:") {
            !model.eq_ignore_ascii_case("auto")
                && effective.trim().trim_start_matches("models/") != model
        } else {
            recorded.trim_start_matches("models/") != model
        }
    });
    provider_stale || model_stale
}

pub(super) fn doctor_provider_source(config: &Config) -> &'static str {
    if codewhale_runtime::config::explicit_launch_provider_override().is_some() {
        "env"
    } else if config
        .provider
        .as_ref()
        .is_some_and(|provider| !provider.trim().is_empty())
    {
        "config"
    } else {
        "default"
    }
}

pub(super) fn doctor_wire_protocol(provider: codewhale_config::ProviderKind) -> &'static str {
    let policy = provider.provider().wire_policy();
    match policy.fixed() {
        Some(codewhale_config::provider::WireFormat::ChatCompletions) => "chat_completions",
        Some(codewhale_config::provider::WireFormat::Responses) => "responses",
        Some(codewhale_config::provider::WireFormat::AnthropicMessages) => "anthropic_messages",
        Some(codewhale_config::provider::WireFormat::GenerateContent) => "generate_content",
        None => "model_aware",
    }
}

pub(super) fn doctor_base_url_class(
    provider: codewhale_config::ProviderKind,
    base_url: &str,
) -> &'static str {
    let normalized = base_url.trim_end_matches('/').to_ascii_lowercase();
    if normalized.starts_with("http://localhost")
        || normalized.starts_with("http://127.0.0.1")
        || normalized.starts_with("http://[::1]")
    {
        return "local";
    }
    if normalized
        == codewhale_config::descriptors::compatibility_for_kind(provider)
            .base_url
            .trim_end_matches('/')
            .to_ascii_lowercase()
    {
        "default"
    } else if codewhale_config::provider_base_url_is_official(provider, base_url) {
        "official"
    } else {
        "custom"
    }
}

pub(crate) fn doctor_auth_scheme(config: &Config) -> &'static str {
    let Ok(identity) = config.active_provider_identity() else {
        return "unavailable";
    };
    let provider = identity.provider;
    if codewhale_config::auth_mode_disables_api_key(
        config.auth_mode_for_provider(&identity).as_deref(),
    ) {
        "none"
    } else if provider == codewhale_config::ProviderKind::Anthropic
        && codewhale_config::credentials::auth_mode_is_claude_org(
            config.auth_mode_for_provider(&identity).as_deref(),
        )
    {
        "bearer"
    } else if provider == codewhale_config::ProviderKind::Anthropic {
        "x-api-key"
    } else if provider == codewhale_config::ProviderKind::XiaomiMimo
        && doctor_xiaomi_mimo_base_url_uses_token_plan(&config.base_url_for_route(&identity))
    {
        "api-key"
    } else if provider == codewhale_config::ProviderKind::XiaomiMimo {
        // The alternate MiMo scheme depends on a credential prefix. Ordinary
        // doctor does not read credentials merely to make this label precise.
        "unknown"
    } else if matches!(
        provider,
        codewhale_config::ProviderKind::Sglang
            | codewhale_config::ProviderKind::Vllm
            | codewhale_config::ProviderKind::Ollama
    ) {
        "optional_bearer"
    } else {
        "bearer"
    }
}

pub(super) fn doctor_xiaomi_mimo_base_url_uses_token_plan(base_url: &str) -> bool {
    let normalized = base_url.trim_end_matches('/');
    [
        codewhale_runtime::config::XIAOMI_MIMO_TOKEN_PLAN_CN_BASE_URL,
        codewhale_runtime::config::XIAOMI_MIMO_TOKEN_PLAN_SGP_BASE_URL,
        codewhale_runtime::config::XIAOMI_MIMO_TOKEN_PLAN_AMS_BASE_URL,
    ]
    .iter()
    .any(|candidate| normalized.eq_ignore_ascii_case(candidate.trim_end_matches('/')))
}

pub(crate) fn doctor_api_key_source_label(source: ApiKeySource) -> &'static str {
    match source {
        ApiKeySource::ConfigDeclared => "config_declared",
        ApiKeySource::EnvDeclared => "env_declared",
        ApiKeySource::ExternalAuthDeclared => "external_auth_declared",
        ApiKeySource::SecretStoreUnprobed => "secret_store_unprobed",
        ApiKeySource::SecretStoreUnavailable => "secret_store_unavailable",
        ApiKeySource::OAuth => "oauth_unprobed",
        ApiKeySource::ExternalConsent => "external_consent",
        ApiKeySource::NoAuth => "none",
        ApiKeySource::LocalRuntime => "local_runtime",
        ApiKeySource::Unknown => "unknown",
    }
}

pub(super) fn doctor_search_provider_line(config: &Config) -> String {
    let search_provider = config.search_provider_resolution();
    let switch_hint = if matches!(
        (search_provider.provider, search_provider.source),
        (
            codewhale_runtime::config::SearchProvider::Firecrawl,
            codewhale_runtime::config::SearchProviderSource::Default
        )
    ) {
        "; set [search] provider = \"baidu\" | \"metaso\" | \"volcengine\" for China"
    } else {
        ""
    };
    // Missing-key is stdout-only (never JSON) and only applies when the
    // operator pinned Tavily: autodetect (`tavily key`) cannot reach this line
    // without a key signal, so it never reports a missing key.
    let missing_key = if search_provider.provider
        == codewhale_runtime::config::SearchProvider::Tavily
        && matches!(
            search_provider.source,
            codewhale_runtime::config::SearchProviderSource::Config
                | codewhale_runtime::config::SearchProviderSource::EnvOverride
        )
        && !search_provider_has_tavily_key(config)
    {
        "; missing TAVILY_API_KEY or [search] api_key"
    } else {
        ""
    };
    // Firecrawl search works without a key. Say so, or a default with no
    // credential reads as a broken setup. Stdout-only, like the missing-key note.
    let keyless = if search_provider.provider
        == codewhale_runtime::config::SearchProvider::Firecrawl
        && !search_provider_has_firecrawl_key(config)
    {
        "; works without an API key (limited quota; set FIRECRAWL_API_KEY or [search] api_key to raise it)"
    } else {
        ""
    };

    format!(
        "search_provider: {} (source: {}{}){}{}",
        search_provider.provider.as_str(),
        search_provider.source.as_str(),
        switch_hint,
        missing_key,
        keyless
    )
}

/// Whether `web_search` would send a Firecrawl key. Mirrors the adapter:
/// `[search] api_key` shadows `FIRECRAWL_API_KEY`, and a blank value is no key.
fn search_provider_has_firecrawl_key(config: &Config) -> bool {
    let env_key = std::env::var("FIRECRAWL_API_KEY").ok();
    config
        .active_search_key()
        .or(env_key.as_deref())
        .is_some_and(|key| !key.trim().is_empty())
}

/// Whether *any* Tavily key is reachable: the dedicated env var, or a
/// non-empty generic `[search] api_key`. Deliberately not prefix-gated — an
/// explicit `provider = "tavily"` accepts any non-empty generic key.
fn search_provider_has_tavily_key(config: &Config) -> bool {
    codewhale_runtime::config::tavily_env_key().is_some()
        || config
            .active_search_key()
            .is_some_and(|key| !key.trim().is_empty())
}

pub(super) fn doctor_search_provider_json(config: &Config) -> serde_json::Value {
    use serde_json::json;

    let search_provider = config.search_provider_resolution();
    json!({
        "provider": search_provider.provider.as_str(),
        "source": search_provider.source.as_str(),
        "reachability": "not_checked",
        "reachability_reason": "offline_json",
    })
}

/// Whether the model in a [`DoctorApiTarget`] is the wire id the engine
/// resolver produced, or only the raw configured value because resolution
/// failed. Doctor never prints resolution error details — the JSON route
/// report already redacts them for the same reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DoctorModelResolution {
    Resolved,
    ConfiguredOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DoctorApiTarget {
    pub(super) provider: String,
    pub(crate) base_url: String,
    pub(super) model: String,
    pub(super) resolution: DoctorModelResolution,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DoctorStrictToolModeStatus {
    pub(super) enabled: bool,
    pub(super) status: &'static str,
    pub(super) function_strict_sent: bool,
    pub(super) message: String,
    pub(super) recommended_base_url: Option<String>,
}

pub(crate) fn doctor_api_target(config: &Config) -> DoctorApiTarget {
    let identity = config.active_provider_identity().ok();
    // Report the model through the same resolver the live client uses at
    // session launch (`client.rs` → `resolve_runtime_route`), so doctor's
    // answer matches what a session started now would actually serve —
    // saved provider models, alias normalization, and roster preference
    // included — instead of re-deriving a config default that can diverge
    // from the engine (DGF-01, dogfood 2026-08-02).
    let (model, resolution) = match identity
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("provider_identity_unavailable"))
        .and_then(|identity| {
            codewhale_engine::route_runtime::resolve_runtime_route_for_identity(
                config, identity, None,
            )
            .map_err(anyhow::Error::msg)
        }) {
        Ok(route) => (route.model.clone(), DoctorModelResolution::Resolved),
        Err(_) => (
            config.default_model(),
            DoctorModelResolution::ConfiguredOnly,
        ),
    };
    DoctorApiTarget {
        provider: identity.as_ref().map_or_else(
            || {
                config
                    .provider
                    .clone()
                    .unwrap_or_else(|| "unavailable".to_string())
            },
            |identity| identity.key.to_string(),
        ),
        base_url: identity
            .as_ref()
            .map_or_else(String::new, |identity| config.base_url_for_route(identity)),
        model,
        resolution,
    }
}

pub(super) fn doctor_strict_tool_mode_status(config: &Config) -> DoctorStrictToolModeStatus {
    if !config.strict_tool_mode.unwrap_or(false) {
        return DoctorStrictToolModeStatus {
            enabled: false,
            status: "disabled",
            function_strict_sent: false,
            message: "disabled".to_string(),
            recommended_base_url: None,
        };
    }

    let target = doctor_api_target(config);
    match known_deepseek_base_url_kind(&target.base_url) {
        Some(DeepSeekBaseUrlKind::Beta) => DoctorStrictToolModeStatus {
            enabled: true,
            status: "ready",
            function_strict_sent: true,
            message: "enabled; DeepSeek strict schemas use the beta endpoint".to_string(),
            recommended_base_url: None,
        },
        Some(DeepSeekBaseUrlKind::NonBeta) => {
            let recommended = recommended_strict_base_url(config, &target.base_url);
            DoctorStrictToolModeStatus {
                enabled: true,
                status: "fallback_non_beta",
                function_strict_sent: false,
                message:
                    "enabled, but function.strict is stripped for this non-beta DeepSeek endpoint"
                        .to_string(),
                recommended_base_url: Some(recommended.to_string()),
            }
        }
        None => DoctorStrictToolModeStatus {
            enabled: true,
            status: "custom_endpoint",
            function_strict_sent: true,
            message: "enabled; function.strict will be sent to this custom endpoint".to_string(),
            recommended_base_url: None,
        },
    }
}

pub(super) fn doctor_strict_tool_mode_report_json(
    status: &DoctorStrictToolModeStatus,
) -> serde_json::Value {
    serde_json::json!({
        "enabled": status.enabled,
        "status": status.status,
        "function_strict_sent": status.function_strict_sent,
        "message": status.message,
        "recommended_base_url": status
            .recommended_base_url
            .as_deref()
            .map(codewhale_config::structural_url_authority),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DoctorTlsStatus {
    pub(super) certificate_verification: bool,
    pub(super) insecure_skip_tls_verify: bool,
    pub(super) provider: String,
    pub(super) message: String,
}

pub(super) fn doctor_tls_status(config: &Config) -> DoctorTlsStatus {
    let provider = config.active_provider_identity().map_or_else(
        |_| {
            config
                .provider
                .clone()
                .unwrap_or_else(|| "unavailable".to_string())
        },
        |identity| identity.key.to_string(),
    );
    let insecure_skip_tls_verify = config.insecure_skip_tls_verify();
    let message = if insecure_skip_tls_verify {
        format!(
            "TLS certificate verification cannot be disabled for provider {provider}; use SSL_CERT_FILE with a trusted custom CA bundle"
        )
    } else {
        "TLS certificate verification enabled".to_string()
    };
    DoctorTlsStatus {
        certificate_verification: true,
        insecure_skip_tls_verify,
        provider,
        message,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeepSeekBaseUrlKind {
    Beta,
    NonBeta,
}

pub(super) fn known_deepseek_base_url_kind(base_url: &str) -> Option<DeepSeekBaseUrlKind> {
    let normalized = base_url.trim_end_matches('/');
    if normalized.eq_ignore_ascii_case("https://api.deepseek.com/beta") {
        Some(DeepSeekBaseUrlKind::Beta)
    } else if normalized.eq_ignore_ascii_case("https://api.deepseek.com")
        || normalized.eq_ignore_ascii_case("https://api.deepseek.com/v1")
    {
        Some(DeepSeekBaseUrlKind::NonBeta)
    } else {
        None
    }
}

fn recommended_strict_base_url(_config: &Config, _base_url: &str) -> &'static str {
    codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEK_BASE_URL
}

pub(super) fn doctor_timeout_recovery_lines(config: &Config) -> Vec<String> {
    let target = doctor_api_target(config);
    let mut lines = vec![
        format!(
            "Connection timed out while reaching {}.",
            codewhale_config::structural_url_authority(&target.base_url)
        ),
        // #6889: some providers load a model on its first call, which can
        // take longer than this check waits.
        "If the key and endpoint are right, the model may still be loading: a first call to a model that has not been used recently can take a minute or two. Wait and run the check again."
            .to_string(),
    ];

    match config
        .active_provider_identity()
        .ok()
        .map(|identity| identity.provider)
    {
        Some(codewhale_config::ProviderKind::Deepseek)
            if target.base_url.contains("api.deepseek.com") =>
        {
            lines.push(
                "If this is a custom DeepSeek-compatible endpoint, set its HTTPS base URL in ~/.codewhale/config.toml and rerun `codewhale doctor`."
                    .to_string(),
            );
        }
        Some(codewhale_config::ProviderKind::Deepseek) => {
            lines.push(
                "If this is a custom DeepSeek-compatible endpoint, confirm it serves `/v1/models` and `/v1/chat/completions` over HTTPS."
                    .to_string(),
            );
        }
        _ => {
            lines.push(
                "Confirm the configured provider endpoint is reachable and OpenAI-compatible for `/v1/models` and `/v1/chat/completions`."
                    .to_string(),
            );
        }
    }

    lines.push(
        "Run `codewhale doctor --json` and include `base_url`, `default_text_model`, and `api_connectivity` when filing an issue."
            .to_string(),
    );
    lines
}
