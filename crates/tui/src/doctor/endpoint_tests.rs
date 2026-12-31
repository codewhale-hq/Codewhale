use crate::*;

#[test]
fn doctor_setup_route_record_flags_a_route_changed_after_setup() {
    let record =
        "provider=google, model=gemini-4-carbon, context_window=1048576 (catalog) auth=key saved";
    assert!(doctor_setup_route_record_is_stale(
        record,
        "deepseek",
        "deepseek-flash"
    ));
    assert!(!doctor_setup_route_record_is_stale(
        record,
        "google",
        "models/gemini-4-carbon"
    ));
    assert!(!doctor_setup_route_record_is_stale(
        "provider=deepseek, model=deepseek-flash; configured, not checked",
        "deepseek",
        "deepseek-flash"
    ));
    assert!(!doctor_setup_route_record_is_stale(
        "provider=deepseek, model=auto: deepseek-v4-flash, context_window=131072",
        "deepseek",
        "auto"
    ));
    assert!(!doctor_setup_route_record_is_stale(
        "provider=deepseek, model=auto: deepseek-v4-flash, context_window=131072",
        "deepseek",
        "deepseek-v4-flash"
    ));
    assert!(!doctor_setup_route_record_is_stale(
        "bundled/default",
        "deepseek",
        "deepseek-flash"
    ));
}

#[test]
fn doctor_route_source_respects_env_ignored_root_model_and_local_probe() {
    let mut env_cfg = Config::default();
    env_cfg.provider = Some("openai".to_string());
    env_cfg
        .providers
        .get_or_insert_with(Default::default)
        .openai
        .model = Some("gpt-5".to_string());
    env_cfg.environment_model_applied = true;
    let env_src = doctor_route_source(&env_cfg, Some("sandbox-strict"), false);
    assert_eq!(env_src.provider, "config `provider`");
    assert_eq!(env_src.model, "environment model override");

    let mut foreign_root = Config::default();
    foreign_root.provider = Some("openai".to_string());
    foreign_root.default_text_model = Some("deepseek-v4-pro".to_string());
    let foreign_src = doctor_route_source(&foreign_root, None, false);
    assert_eq!(foreign_src.model, "the provider default");

    let local_src = doctor_route_source(&Config::default(), None, true);
    assert_eq!(local_src.provider, "live local Ollama (--probe-local)");
    assert_eq!(local_src.model, "live local Ollama (--probe-local)");
}

#[test]
fn doctor_verdict_does_not_certify_stale_route_without_credentials() {
    use codewhale_config::{
        ConstitutionChoice, RuntimePostureSource, SetupState, SetupStep, StepEntry, StepStatus,
    };
    let mut state = SetupState::default();
    state.set_step(
        SetupStep::Language,
        StepEntry::new(StepStatus::Verified, true, "0.10.2"),
    );
    state.set_step(
        SetupStep::ProviderModel,
        StepEntry::new(StepStatus::Verified, true, "0.10.2")
            .with_result("provider=google, model=gemini-4-carbon"),
    );
    state.runtime_posture_source = RuntimePostureSource::Confirmed;
    state.constitution_choice = ConstitutionChoice::Bundled;
    let unavailable = DoctorVerdictFacts {
        onboarded: true,
        route_record_stale: true,
        route_credential_unavailable: true,
        ..DoctorVerdictFacts::default()
    };
    let verdict = doctor_verdict(&state, "openai", &unavailable);
    assert!(verdict.starts_with("Not ready"), "{verdict}");

    let stale_with_key = DoctorVerdictFacts {
        onboarded: true,
        route_record_stale: true,
        route_credential_unavailable: false,
        ..DoctorVerdictFacts::default()
    };
    let verdict2 = doctor_verdict(&state, "openai", &stale_with_key);
    assert!(verdict2.contains("not checked offline"), "{verdict2}");
    assert!(verdict2.contains("/setup provider"), "{verdict2}");
}

#[test]
fn doctor_api_target_reports_default_endpoint() {
    let config = Config::default();

    let target = doctor_api_target(&config);

    assert_eq!(target.provider, "deepseek");
    assert_eq!(
        target.base_url,
        codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEK_BASE_URL
    );
    assert_eq!(
        target.model,
        codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL
    );
    assert_eq!(target.resolution, DoctorModelResolution::Resolved);
}

#[test]
fn doctor_api_target_falls_back_to_configured_model_when_resolution_fails() {
    // `custom` with no custom provider table cannot resolve an identity;
    // doctor must fall back to the raw configured model and say so
    // instead of presenting an unresolved value as the engine's route.
    let config = {
        let __cw_config_init_12_0 = Some("custom".to_string());
        let mut __cw_config_init_12_value: Config = Default::default();
        __cw_config_init_12_value.provider = __cw_config_init_12_0;
        __cw_config_init_12_value
    };

    let target = doctor_api_target(&config);

    assert_eq!(target.resolution, DoctorModelResolution::ConfiguredOnly);
    assert_eq!(target.model, config.default_model());
}

#[test]
fn doctor_api_target_routes_deepseek_cn_alias_to_beta_endpoint() {
    let config = {
        let __cw_config_init_13_0 = Some("deepseek-cn".to_string());
        let mut __cw_config_init_13_value: Config = Default::default();
        __cw_config_init_13_value.provider = __cw_config_init_13_0;
        __cw_config_init_13_value
    };

    let target = doctor_api_target(&config);

    assert_eq!(target.provider, "deepseek-cn");
    assert_eq!(
        target.base_url,
        codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEKCN_BASE_URL
    );
    assert_eq!(
        target.base_url,
        codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEK_BASE_URL
    );
    assert_eq!(
        target.model,
        codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL
    );
    assert_eq!(target.resolution, DoctorModelResolution::Resolved);
}

#[test]
fn strict_tool_mode_doctor_reports_disabled_by_default() {
    let config = Config::default();

    let status = doctor_strict_tool_mode_status(&config);

    assert!(!status.enabled);
    assert_eq!(status.status, "disabled");
    assert!(!status.function_strict_sent);
    assert!(status.recommended_base_url.is_none());
}

#[test]
fn doctor_known_base_urls_are_ascii_case_insensitive() {
    assert!(doctor_xiaomi_mimo_base_url_uses_token_plan(
        "HTTPS://TOKEN-PLAN-CN.XIAOMIMIMO.COM/V1/"
    ));
    assert_eq!(
        known_deepseek_base_url_kind("HTTPS://API.DEEPSEEK.COM/BETA/"),
        Some(DeepSeekBaseUrlKind::Beta)
    );
    assert_eq!(
        known_deepseek_base_url_kind("HTTPS://API.DEEPSEEK.COM/V1/"),
        Some(DeepSeekBaseUrlKind::NonBeta)
    );
}

#[test]
fn strict_tool_mode_doctor_accepts_default_beta_endpoint() {
    let config = {
        let __cw_config_init_14_0 = Some(true);
        let mut __cw_config_init_14_value: Config = Default::default();
        __cw_config_init_14_value.strict_tool_mode = __cw_config_init_14_0;
        __cw_config_init_14_value
    };

    let status = doctor_strict_tool_mode_status(&config);

    assert!(status.enabled);
    assert_eq!(status.status, "ready");
    assert!(status.function_strict_sent);
    assert!(status.message.contains("beta endpoint"));
    assert!(status.recommended_base_url.is_none());
}

#[test]
fn strict_tool_mode_doctor_warns_for_non_beta_deepseek_endpoint() {
    let config = {
        let __cw_config_init_15_0 = Some(true);
        let mut __cw_config_init_15_value: Config = Default::default();
        __cw_config_init_15_value.strict_tool_mode = __cw_config_init_15_0;
        __cw_config_init_15_value
    }
    .with_legacy_root(None, Some("https://api.deepseek.com".to_string()));

    let status = doctor_strict_tool_mode_status(&config);

    assert_eq!(status.status, "fallback_non_beta");
    assert!(!status.function_strict_sent);
    assert_eq!(
        status.recommended_base_url.as_deref(),
        Some(codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEK_BASE_URL)
    );
    assert_eq!(
        doctor_strict_tool_mode_report_json(&status)["recommended_base_url"],
        "https://api.deepseek.com"
    );
}

#[test]
fn strict_tool_mode_doctor_accepts_deepseek_cn_alias_default_endpoint() {
    let config = {
        let __cw_config_init_16_0 = Some("deepseek-cn".to_string());
        let __cw_config_init_16_1 = Some(true);
        let mut __cw_config_init_16_value: Config = Default::default();
        __cw_config_init_16_value.provider = __cw_config_init_16_0;
        __cw_config_init_16_value.strict_tool_mode = __cw_config_init_16_1;
        __cw_config_init_16_value
    };

    let status = doctor_strict_tool_mode_status(&config);

    assert_eq!(status.status, "ready");
    assert!(status.function_strict_sent);
    assert!(status.message.contains("beta endpoint"));
    assert!(status.recommended_base_url.is_none());
}

#[test]
fn strict_tool_mode_doctor_marks_custom_endpoint_as_forwarded() {
    let config = {
        let __cw_config_init_17_0 = Some("vllm".to_string());
        let __cw_config_init_17_1 = Some(true);
        let mut __cw_config_init_17_value: Config = Default::default();
        __cw_config_init_17_value.provider = __cw_config_init_17_0;
        __cw_config_init_17_value.strict_tool_mode = __cw_config_init_17_1;
        __cw_config_init_17_value
    };

    let status = doctor_strict_tool_mode_status(&config);

    assert_eq!(status.status, "custom_endpoint");
    assert!(status.function_strict_sent);
    assert!(status.message.contains("custom endpoint"));
}

#[test]
fn doctor_tls_status_reports_verification_enabled_by_default() {
    let status = doctor_tls_status(&Config::default());

    assert!(status.certificate_verification);
    assert!(!status.insecure_skip_tls_verify);
    assert_eq!(status.provider, "deepseek");
    assert!(status.message.contains("enabled"));
}

#[test]
fn doctor_tls_status_warns_when_active_provider_skips_verification() {
    let mut providers = codewhale_runtime::config::ProvidersConfig::default();
    providers.openai.insecure_skip_tls_verify = Some(true);
    let config = {
        let __cw_config_init_18_0 = Some("openai".to_string());
        let __cw_config_init_18_1 = Some(providers);
        let mut __cw_config_init_18_value: Config = Default::default();
        __cw_config_init_18_value.provider = __cw_config_init_18_0;
        __cw_config_init_18_value.providers = __cw_config_init_18_1;
        __cw_config_init_18_value
    };

    let status = doctor_tls_status(&config);

    assert!(status.certificate_verification);
    assert!(status.insecure_skip_tls_verify);
    assert_eq!(status.provider, "openai");
    assert!(status.message.contains("cannot be disabled"));
    assert!(status.message.contains("SSL_CERT_FILE"));
}

#[test]
fn provider_capability_report_exposes_alias_deprecation_for_deepseek_chat() {
    let mut config = {
        let __cw_config_init_19_0 = Some("deepseek-chat".to_string());
        let mut __cw_config_init_19_value: Config = Default::default();
        __cw_config_init_19_value.default_text_model = __cw_config_init_19_0;
        __cw_config_init_19_value
    };
    codewhale_runtime::config::normalize_model_config_for_test(&mut config);

    let report = provider_capability_report(&config);

    assert_eq!(report["resolved_model"], "deepseek-flash");
    assert_eq!(report["context_window"], 1_000_000);
    assert_eq!(report["thinking_supported"], true);
    assert_eq!(report["alias_deprecation"]["alias"], "deepseek-chat");
    assert_eq!(report["alias_deprecation"]["replacement"], "deepseek-flash");
    assert_eq!(
        report["alias_deprecation"]["retirement_utc"],
        "2026-07-24T15:59:00Z"
    );
}

#[test]
fn provider_capability_report_preserves_custom_deepseek_alias_namespace() {
    let mut config = {
        let __cw_config_init_20_0 = Some("deepseek-chat".to_string());
        let mut __cw_config_init_20_value: Config = Default::default();
        __cw_config_init_20_value.default_text_model = __cw_config_init_20_0;
        __cw_config_init_20_value
    }
    .with_legacy_root(None, Some("https://models.example/v1".to_string()));
    codewhale_runtime::config::normalize_model_config_for_test(&mut config);

    let report = provider_capability_report(&config);

    assert_eq!(report["resolved_model"], "deepseek-chat");
    assert!(report["alias_deprecation"].is_null());
}

#[test]
fn provider_capability_report_leaves_canonical_flash_alias_metadata_null() {
    let config = {
        let __cw_config_init_21_0 = Some("deepseek-v4-flash".to_string());
        let mut __cw_config_init_21_value: Config = Default::default();
        __cw_config_init_21_value.default_text_model = __cw_config_init_21_0;
        __cw_config_init_21_value
    };

    let report = provider_capability_report(&config);

    assert_eq!(report["resolved_model"], "deepseek-v4-flash");
    assert!(report["alias_deprecation"].is_null());
}

/// The vendor reversed the planned retirement; Pro remains its own route.
#[test]
fn provider_capability_report_preserves_v4_pro_without_retirement() {
    let mut config = {
        let __cw_config_init_22_0 = Some("deepseek-v4-pro".to_string());
        let mut __cw_config_init_22_value: Config = Default::default();
        __cw_config_init_22_value.default_text_model = __cw_config_init_22_0;
        __cw_config_init_22_value
    }
    .with_legacy_root(
        None,
        Some(codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEK_BASE_URL.to_string()),
    );
    codewhale_runtime::config::normalize_model_config_for_test(&mut config);
    let report = provider_capability_report(&config);
    assert_eq!(report["resolved_model"], "deepseek-v4-pro");
    assert!(report["alias_deprecation"].is_null());
    assert!(
        codewhale_engine::provider_lake::provider_capability(
            codewhale_config::ProviderKind::Deepseek,
            "deepseek-v4-pro"
        )
        .alias_deprecation
        .is_none()
    );
}

/// A custom endpoint owns the same model strings; DeepSeek's retirement is
/// not a claim CodeWhale may make about someone else's host.
#[test]
fn provider_capability_report_leaves_custom_v4_pro_namespace_untouched() {
    let mut config = {
        let __cw_config_init_23_0 = Some("deepseek-v4-pro".to_string());
        let mut __cw_config_init_23_value: Config = Default::default();
        __cw_config_init_23_value.default_text_model = __cw_config_init_23_0;
        __cw_config_init_23_value
    }
    .with_legacy_root(None, Some("https://models.example/v1".to_string()));
    codewhale_runtime::config::normalize_model_config_for_test(&mut config);

    let report = provider_capability_report(&config);

    assert_eq!(report["resolved_model"], "deepseek-v4-pro");
    assert!(report["alias_deprecation"].is_null());
}

#[test]
fn doctor_route_report_exposes_tokenhub_openai_compatible_route_without_secret() {
    let mut providers = codewhale_runtime::config::ProvidersConfig::default();
    providers.openai.api_key = Some("tokenhub-secret-value".to_string());
    providers.openai.base_url = Some("https://tokenhub.tencentmaas.com/v1".to_string());
    providers.openai.model = Some("deepseek-ai/DeepSeek-V4-Pro".to_string());
    let config = {
        let __cw_config_init_24_0 = Some("openai".to_string());
        let __cw_config_init_24_1 = Some(providers);
        let mut __cw_config_init_24_value: Config = Default::default();
        __cw_config_init_24_value.provider = __cw_config_init_24_0;
        __cw_config_init_24_value.providers = __cw_config_init_24_1;
        __cw_config_init_24_value
    };

    let report = doctor_route_report(&config);
    let serialized = report.to_string();

    assert_eq!(report["provider"], "openai");
    assert_eq!(report["provider_source"], "config");
    assert_eq!(report["provider_config_table"], "providers.openai");
    assert_eq!(report["model"], "deepseek-ai/DeepSeek-V4-Pro");
    assert_eq!(report["wire_protocol"], "chat_completions");
    assert_eq!(
        report["base_url"]["redacted"],
        "https://tokenhub.tencentmaas.com"
    );
    assert_eq!(report["base_url"]["class"], "custom");
    assert_eq!(report["auth"]["scheme"], "bearer");
    assert_eq!(report["auth"]["source"], "config_declared");
    assert!(
        report["base_url"]["fingerprint"]
            .as_str()
            .is_some_and(|value| value.starts_with("<redacted:"))
    );
    assert!(!serialized.contains("tokenhub-secret-value"));
}

#[test]
fn doctor_route_report_exposes_siliconflow_cn_provider_route() {
    let mut providers = codewhale_runtime::config::ProvidersConfig::default();
    providers.siliconflow_cn.api_key = Some("sf-cn-secret-value".to_string());
    providers.siliconflow_cn.base_url =
        Some(codewhale_config::descriptors::defaults::DEFAULT_SILICONFLOW_CN_BASE_URL.to_string());
    providers.siliconflow_cn.model =
        Some(codewhale_config::descriptors::defaults::DEFAULT_SILICONFLOW_MODEL.to_string());
    let config = {
        let __cw_config_init_25_0 = Some("siliconflow-CN".to_string());
        let __cw_config_init_25_1 = Some(providers);
        let mut __cw_config_init_25_value: Config = Default::default();
        __cw_config_init_25_value.provider = __cw_config_init_25_0;
        __cw_config_init_25_value.providers = __cw_config_init_25_1;
        __cw_config_init_25_value
    };

    let report = doctor_route_report(&config);
    let serialized = report.to_string();

    assert_eq!(report["provider"], "siliconflow-CN");
    assert_eq!(report["provider_config_table"], "providers.siliconflow_cn");
    assert_eq!(
        report["model"],
        codewhale_config::descriptors::defaults::DEFAULT_SILICONFLOW_MODEL
    );
    assert_eq!(
        report["base_url"]["redacted"],
        codewhale_config::structural_url_authority(
            codewhale_config::descriptors::defaults::DEFAULT_SILICONFLOW_CN_BASE_URL
        )
    );
    assert_eq!(report["base_url"]["class"], "default");
    assert_eq!(
        doctor_base_url_class(
            codewhale_config::ProviderKind::Stepfun,
            "https://api.stepfun.ai/step_plan/v1"
        ),
        "official"
    );
    assert_eq!(
        doctor_base_url_class(
            codewhale_config::ProviderKind::Stepfun,
            "https://relay.example.test/v1"
        ),
        "custom"
    );
    assert_eq!(report["auth"]["scheme"], "bearer");
    assert_eq!(report["auth"]["source"], "config_declared");
    assert!(!serialized.contains("sf-cn-secret-value"));
}

#[test]
fn doctor_route_report_names_kimi_code_context_provenance() {
    let config = {
        let __cw_config_init_26_0 = Some("moonshot".to_string());
        let __cw_config_init_26_1 = Some(codewhale_runtime::config::ProvidersConfig {
            moonshot: codewhale_runtime::config::ProviderConfig {
                api_key: Some("kimi-plan-secret".to_string()),
                base_url: Some(
                    codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL.to_string(),
                ),
                model: Some(
                    codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL.to_string(),
                ),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut __cw_config_init_26_value: Config = Default::default();
        __cw_config_init_26_value.provider = __cw_config_init_26_0;
        __cw_config_init_26_value.providers = __cw_config_init_26_1;
        __cw_config_init_26_value
    };

    let report = doctor_route_report(&config);
    let serialized = report.to_string();

    assert_eq!(report["context_window"]["tokens"], 262_144);
    assert_eq!(
        report["context_window"]["source"],
        "static Kimi Code safe floor"
    );
    assert!(!serialized.contains("kimi-plan-secret"));
}

#[test]
fn provider_capability_report_uses_exact_kimi_code_route_facts() {
    let config = {
        let __cw_config_init_27_0 = Some("moonshot".to_string());
        let __cw_config_init_27_1 = Some(codewhale_runtime::config::ProvidersConfig {
            moonshot: codewhale_runtime::config::ProviderConfig {
                api_key: Some("kimi-plan-secret".to_string()),
                base_url: Some(
                    codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL.to_string(),
                ),
                model: Some(
                    codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL.to_string(),
                ),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut __cw_config_init_27_value: Config = Default::default();
        __cw_config_init_27_value.provider = __cw_config_init_27_0;
        __cw_config_init_27_value.providers = __cw_config_init_27_1;
        __cw_config_init_27_value
    };

    let report = provider_capability_report(&config);

    assert_eq!(
        report["resolved_model"],
        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL
    );
    assert_eq!(report["context_window"], 262_144);
    assert_eq!(
        report["context_window_source"],
        "static Kimi Code safe floor"
    );
    assert_eq!(report["thinking_supported"], true);
}

#[test]
fn provider_capability_report_honors_kimi_code_context_override() {
    let config = {
        let __cw_config_init_28_0 = Some("moonshot".to_string());
        let __cw_config_init_28_1 = Some(codewhale_runtime::config::ProvidersConfig {
            moonshot: codewhale_runtime::config::ProviderConfig {
                api_key: Some("kimi-plan-secret".to_string()),
                base_url: Some(
                    codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL.to_string(),
                ),
                model: Some(
                    codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL.to_string(),
                ),
                context_window: Some(1_048_576),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut __cw_config_init_28_value: Config = Default::default();
        __cw_config_init_28_value.provider = __cw_config_init_28_0;
        __cw_config_init_28_value.providers = __cw_config_init_28_1;
        __cw_config_init_28_value
    };

    let report = provider_capability_report(&config);

    assert_eq!(
        report["resolved_model"],
        codewhale_config::catalog::reviewed::constants::KIMI_CODE_K3_MODEL,
        "the configured window must preserve Kimi Code's bare wire id"
    );
    assert_eq!(report["context_window"], 1_048_576);
    assert_eq!(report["context_window_source"], "configured");
    assert_eq!(report["thinking_supported"], true);
}

#[test]
fn provider_capability_report_uses_direct_moonshot_k3_route_facts() {
    let config = {
        let __cw_config_init_29_0 = Some("moonshot".to_string());
        let __cw_config_init_29_1 = Some(codewhale_runtime::config::ProvidersConfig {
            moonshot: codewhale_runtime::config::ProviderConfig {
                api_key: Some("moonshot-secret".to_string()),
                base_url: Some(
                    codewhale_config::descriptors::defaults::DEFAULT_MOONSHOT_BASE_URL.to_string(),
                ),
                model: Some("kimi-k3".to_string()),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut __cw_config_init_29_value: Config = Default::default();
        __cw_config_init_29_value.provider = __cw_config_init_29_0;
        __cw_config_init_29_value.providers = __cw_config_init_29_1;
        __cw_config_init_29_value
    };

    let report = provider_capability_report(&config);

    assert_eq!(report["resolved_model"], "kimi-k3");
    assert_eq!(report["context_window"], 1_048_576);
    assert_eq!(report["context_window_source"], "catalog");
    assert_eq!(report["max_output"], 1_048_576);
    assert_eq!(report["thinking_supported"], true);
}

#[test]
fn doctor_search_provider_line_includes_firecrawl_default_source_and_switch_hint() {
    let _guard = crate::test_support::lock_test_env();
    // A Default pin means all three Tavily-resolution signals are absent.
    let prev_code = std::env::var_os("CODEWHALE_SEARCH_PROVIDER");
    let prev = std::env::var_os("DEEPSEEK_SEARCH_PROVIDER");
    let prev_tavily = std::env::var_os("TAVILY_API_KEY");
    unsafe {
        std::env::remove_var("CODEWHALE_SEARCH_PROVIDER");
        std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER");
        std::env::remove_var("TAVILY_API_KEY");
    }

    let line = doctor_search_provider_line(&Config::default());

    match prev_code {
        Some(value) => unsafe { std::env::set_var("CODEWHALE_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("CODEWHALE_SEARCH_PROVIDER") },
    }
    match prev {
        Some(value) => unsafe { std::env::set_var("DEEPSEEK_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER") },
    }
    match prev_tavily {
        Some(value) => unsafe { std::env::set_var("TAVILY_API_KEY", value) },
        None => unsafe { std::env::remove_var("TAVILY_API_KEY") },
    }
    assert!(line.contains("search_provider: firecrawl"));
    assert!(line.contains("source: default"));
    assert!(line.contains("[search] provider"));
    assert!(line.contains("provider = \"baidu\""));
    assert!(!line.contains("missing"), "got `{line}`");
}

#[test]
fn doctor_search_provider_line_reports_autodetected_tavily_key_without_missing_key() {
    let _guard = crate::test_support::lock_test_env();
    let prev_code = std::env::var_os("CODEWHALE_SEARCH_PROVIDER");
    let prev = std::env::var_os("DEEPSEEK_SEARCH_PROVIDER");
    let prev_tavily = std::env::var_os("TAVILY_API_KEY");
    unsafe {
        std::env::remove_var("CODEWHALE_SEARCH_PROVIDER");
        std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER");
        std::env::set_var("TAVILY_API_KEY", "tvly-test-doctor");
    }

    let config = Config::default();
    let line = doctor_search_provider_line(&config);
    let report = doctor_search_provider_json(&config);

    match prev_code {
        Some(value) => unsafe { std::env::set_var("CODEWHALE_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("CODEWHALE_SEARCH_PROVIDER") },
    }
    match prev {
        Some(value) => unsafe { std::env::set_var("DEEPSEEK_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER") },
    }
    match prev_tavily {
        Some(value) => unsafe { std::env::set_var("TAVILY_API_KEY", value) },
        None => unsafe { std::env::remove_var("TAVILY_API_KEY") },
    }

    assert_eq!(line, "search_provider: tavily (source: tavily key)");
    assert_eq!(report["provider"], "tavily");
    assert_eq!(report["source"], "tavily key");
    assert!(
        report.get("missing_key").is_none(),
        "missing-key is stdout-only: {report}"
    );
    // Autodetect is runtime-only; nothing was written to the config view.
    assert_eq!(
        config.search.as_ref().and_then(|search| search.provider),
        None
    );
}

#[test]
fn doctor_search_provider_line_reports_explicit_tavily_missing_key() {
    let _guard = crate::test_support::lock_test_env();
    let prev_code = std::env::var_os("CODEWHALE_SEARCH_PROVIDER");
    let prev = std::env::var_os("DEEPSEEK_SEARCH_PROVIDER");
    let prev_tavily = std::env::var_os("TAVILY_API_KEY");
    unsafe {
        std::env::remove_var("CODEWHALE_SEARCH_PROVIDER");
        std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER");
        std::env::remove_var("TAVILY_API_KEY");
    }
    let config = {
        let __cw_config_init_30_0 = Some(codewhale_runtime::config::SearchConfig {
            image_provider: None,
            provider: Some(codewhale_runtime::config::SearchProvider::Tavily),
            base_url: None,
            api_key: None,
            native: None,
            third_party: None,
        });
        let mut __cw_config_init_30_value: Config = Default::default();
        __cw_config_init_30_value.search = __cw_config_init_30_0;
        __cw_config_init_30_value
    };

    let line = doctor_search_provider_line(&config);

    // The env-override arm of the same rule.
    unsafe { std::env::set_var("CODEWHALE_SEARCH_PROVIDER", "tavily") };
    let env_line = doctor_search_provider_line(&Config::default());

    match prev_code {
        Some(value) => unsafe { std::env::set_var("CODEWHALE_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("CODEWHALE_SEARCH_PROVIDER") },
    }
    match prev {
        Some(value) => unsafe { std::env::set_var("DEEPSEEK_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER") },
    }
    match prev_tavily {
        Some(value) => unsafe { std::env::set_var("TAVILY_API_KEY", value) },
        None => unsafe { std::env::remove_var("TAVILY_API_KEY") },
    }

    assert_eq!(
        line,
        "search_provider: tavily (source: config); missing TAVILY_API_KEY or [search] api_key"
    );
    assert_eq!(
        env_line,
        "search_provider: tavily (source: env override); missing TAVILY_API_KEY or [search] api_key"
    );
    // Missing-key is stdout-only.
    assert!(
        doctor_search_provider_json(&config)
            .get("missing_key")
            .is_none()
    );
}

#[test]
fn doctor_search_provider_json_reports_config_source() {
    let _guard = crate::test_support::lock_test_env();
    let prev = std::env::var_os("DEEPSEEK_SEARCH_PROVIDER");
    unsafe { std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER") };
    let config = {
        let __cw_config_init_31_0 = Some(codewhale_runtime::config::SearchConfig {
            image_provider: None,
            provider: Some(codewhale_runtime::config::SearchProvider::DuckDuckGo),
            base_url: None,
            api_key: None,
            native: None,
            third_party: None,
        });
        let mut __cw_config_init_31_value: Config = Default::default();
        __cw_config_init_31_value.search = __cw_config_init_31_0;
        __cw_config_init_31_value
    };

    let report = doctor_search_provider_json(&config);

    match prev {
        Some(value) => unsafe { std::env::set_var("DEEPSEEK_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER") },
    }
    assert_eq!(report["provider"], "duckduckgo");
    assert_eq!(report["source"], "config");
    assert_eq!(report["reachability"], "not_checked");
    assert_eq!(report["reachability_reason"], "offline_json");
}

#[test]
fn doctor_search_provider_json_reports_env_override_source() {
    let _guard = crate::test_support::lock_test_env();
    let prev = std::env::var_os("DEEPSEEK_SEARCH_PROVIDER");
    unsafe { std::env::set_var("DEEPSEEK_SEARCH_PROVIDER", "tavily") };

    let report = doctor_search_provider_json(&Config::default());

    match prev {
        Some(value) => unsafe { std::env::set_var("DEEPSEEK_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER") },
    }
    assert_eq!(report["provider"], "tavily");
    assert_eq!(report["source"], "env override");
    assert_eq!(report["reachability"], "not_checked");
}

#[test]
fn doctor_search_provider_line_says_firecrawl_needs_no_key_until_one_is_set() {
    use crate::test_support::EnvVarGuard;
    let _guard = crate::test_support::lock_test_env();
    let _env = [
        "CODEWHALE_SEARCH_PROVIDER",
        "DEEPSEEK_SEARCH_PROVIDER",
        "TAVILY_API_KEY",
        "FIRECRAWL_API_KEY",
    ]
    .map(EnvVarGuard::remove);
    let with_config_key = |api_key: &str| {
        let __cw_config_init_32_0 = Some(codewhale_runtime::config::SearchConfig {
            image_provider: None,
            provider: Some(codewhale_runtime::config::SearchProvider::Firecrawl),
            base_url: None,
            api_key: Some(api_key.to_string()),
            native: None,
            third_party: None,
        });
        let mut __cw_config_init_32_value: Config = Default::default();
        __cw_config_init_32_value.search = __cw_config_init_32_0;
        __cw_config_init_32_value
    };

    let keyless = doctor_search_provider_line(&Config::default());
    let config_key = doctor_search_provider_line(&with_config_key("fc-test"));
    let env_key = {
        let _key = EnvVarGuard::set("FIRECRAWL_API_KEY", "fc-test");
        // web_search lets a blank `[search] api_key` shadow the env key.
        let shadowed = doctor_search_provider_line(&with_config_key(" "));
        assert!(shadowed.contains("without an API key"), "got `{shadowed}`");
        doctor_search_provider_line(&Config::default())
    };

    assert_eq!(
        keyless,
        "search_provider: firecrawl (source: default; set [search] provider = \"baidu\" | \"metaso\" | \"volcengine\" for China); works without an API key (limited quota; set FIRECRAWL_API_KEY or [search] api_key to raise it)"
    );
    assert_eq!(config_key, "search_provider: firecrawl (source: config)");
    assert!(!env_key.contains("without an API key"), "got `{env_key}`");
    assert!(
        doctor_search_provider_json(&Config::default())
            .get("keyless")
            .is_none(),
        "the note is stdout-only"
    );
}

#[test]
fn doctor_search_provider_line_omits_switch_hint_when_bing_is_configured() {
    let _guard = crate::test_support::lock_test_env();
    let prev = std::env::var_os("DEEPSEEK_SEARCH_PROVIDER");
    unsafe { std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER") };
    let config = {
        let __cw_config_init_33_0 = Some(codewhale_runtime::config::SearchConfig {
            image_provider: None,
            provider: Some(codewhale_runtime::config::SearchProvider::Bing),
            base_url: None,
            api_key: None,
            native: None,
            third_party: None,
        });
        let mut __cw_config_init_33_value: Config = Default::default();
        __cw_config_init_33_value.search = __cw_config_init_33_0;
        __cw_config_init_33_value
    };

    let line = doctor_search_provider_line(&config);

    match prev {
        Some(value) => unsafe { std::env::set_var("DEEPSEEK_SEARCH_PROVIDER", value) },
        None => unsafe { std::env::remove_var("DEEPSEEK_SEARCH_PROVIDER") },
    }
    assert!(line.contains("search_provider: bing"));
    assert!(line.contains("source: config"));
    assert!(!line.contains("[search] provider"));
}

#[test]
fn timeout_recovery_keeps_default_deepseek_users_on_default_endpoint() {
    let config = Config::default();

    let text = doctor_timeout_recovery_lines(&config).join("\n");

    assert!(text.contains("api.deepseek.com"));
    assert!(text.contains("custom DeepSeek-compatible endpoint"));
    assert!(!text.contains("provider = \"deepseek-cn\""));
    assert!(text.contains("codewhale doctor --json"));
}

#[test]
fn timeout_recovery_for_custom_provider_checks_openai_compatibility() {
    let config = {
        let __cw_config_init_34_0 = Some("vllm".to_string());
        let mut __cw_config_init_34_value: Config = Default::default();
        __cw_config_init_34_value.provider = __cw_config_init_34_0;
        __cw_config_init_34_value
    };

    let text = doctor_timeout_recovery_lines(&config).join("\n");

    assert!(text.contains("/v1/models"));
    assert!(text.contains("/v1/chat/completions"));
    assert!(!text.contains("api.deepseeki.com"));
    // #6889: a timeout may be a model that is still loading.
    assert!(text.contains("the model may still be loading"), "{text}");
}
