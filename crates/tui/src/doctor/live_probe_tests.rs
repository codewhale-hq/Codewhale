use super::report::{doctor_should_probe_api, doctor_should_probe_auth};
use crate::Config;

#[test]
fn local_provider_probe_requires_explicit_opt_in() {
    assert!(!doctor_should_probe_api(
        codewhale_config::ProviderKind::Ollama,
        "http://127.0.0.1:11434/v1",
        crate::doctor::DoctorProbeRequest::default(),
    ));
    assert!(doctor_should_probe_api(
        codewhale_config::ProviderKind::Ollama,
        "http://127.0.0.1:11434/v1",
        crate::doctor::DoctorProbeRequest {
            probe_local: true,
            ..crate::doctor::DoctorProbeRequest::default()
        },
    ));
}

#[test]
fn ollama_cloud_probe_uses_hosted_opt_in_not_local_opt_in() {
    let cloud = codewhale_config::provider::OLLAMA_CLOUD_BASE_URL;
    assert!(!doctor_should_probe_api(
        codewhale_config::ProviderKind::OllamaCloud,
        cloud,
        crate::doctor::DoctorProbeRequest::default(),
    ));
    assert!(doctor_should_probe_api(
        codewhale_config::ProviderKind::OllamaCloud,
        cloud,
        crate::doctor::DoctorProbeRequest {
            probe_api: true,
            ..crate::doctor::DoctorProbeRequest::default()
        },
    ));
    assert!(!doctor_should_probe_api(
        codewhale_config::ProviderKind::OllamaCloud,
        cloud,
        crate::doctor::DoctorProbeRequest {
            probe_local: true,
            ..crate::doctor::DoctorProbeRequest::default()
        },
    ));
}

#[test]
fn custom_loopback_probe_also_requires_explicit_opt_in() {
    assert!(!doctor_should_probe_api(
        codewhale_config::ProviderKind::Custom,
        "http://localhost:8000/v1",
        crate::doctor::DoctorProbeRequest::default(),
    ));
}

#[test]
fn oauth_routes_skip_live_probe_to_keep_doctor_non_mutating() {
    let codex = {
        let __cw_config_init_53_0 = Some("openai-codex".to_string());
        let mut __cw_config_init_53_value: Config = Config::default();
        __cw_config_init_53_value.provider = __cw_config_init_53_0;
        __cw_config_init_53_value
    };
    assert!(!doctor_should_probe_auth(&codex));

    let xai = {
        let __cw_config_init_54_0 = Some("xai".to_string());
        let __cw_config_init_54_1 = Some(codewhale_runtime::config::ProvidersConfig {
            xai: codewhale_runtime::config::ProviderConfig {
                auth_mode: Some("oauth".to_string()),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut __cw_config_init_54_value: Config = Config::default();
        __cw_config_init_54_value.provider = __cw_config_init_54_0;
        __cw_config_init_54_value.providers = __cw_config_init_54_1;
        __cw_config_init_54_value
    };
    assert!(!doctor_should_probe_auth(&xai));
    assert!(doctor_should_probe_auth(&Config::default()));
}
