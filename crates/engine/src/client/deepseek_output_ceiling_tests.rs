use super::*;
use codewhale_runtime::config::{ProviderConfig, ProvidersConfig};

#[test]
fn deepseek_max_ceiling_is_consistent_for_admission_and_outbound_clamp() {
    let _lock = crate::test_support::lock_test_env();
    let _codewhale = crate::test_support::EnvVarGuard::remove("CODEWHALE_MAX_OUTPUT_TOKENS");
    let _deepseek = crate::test_support::EnvVarGuard::remove("DEEPSEEK_MAX_OUTPUT_TOKENS");
    let mut config = Config::default();
    config.provider = Some("deepseek".to_string());
    config.default_text_model = Some("deepseek-v4-pro".to_string());
    config.providers = Some(ProvidersConfig {
        deepseek: ProviderConfig {
            api_key: Some("deepseek-local-fixture".to_string()),
            base_url: Some("https://api.deepseek.com".to_string()),
            model: Some("deepseek-v4-pro".to_string()),
            ..ProviderConfig::default()
        },
        ..ProvidersConfig::default()
    });
    let client = CodewhaleClient::new(&config).expect("deepseek client");
    assert_eq!(
        client.effective_max_output_tokens_for_effort("deepseek-v4-pro", Some("max")),
        131_072
    );
    assert_eq!(
        client.effective_max_output_tokens("deepseek-v4-pro"),
        65_536
    );
    let route_limits = client.route_limits();
    let window = client.context_window_for_model("deepseek-v4-pro");
    for (requested, expected) in [
        (None, 131_072u32),
        (Some(100_000), 100_000),
        (Some(131_072), 131_072),
        (Some(16_000), 16_000),
    ] {
        let allowance = requested.and_then(std::num::NonZeroU32::new);
        let admitted = crate::route_budget::effective_max_output_tokens_for_turn_with_window(
            ProviderKind::Deepseek,
            "deepseek-v4-pro",
            route_limits,
            window,
            allowance,
            Some("max"),
        );
        let outbound = admitted
            .min(client.effective_max_output_tokens_for_effort("deepseek-v4-pro", Some("max")));
        assert_eq!(admitted, expected, "admission requested={requested:?}");
        assert_eq!(outbound, expected, "outbound requested={requested:?}");
    }
}
