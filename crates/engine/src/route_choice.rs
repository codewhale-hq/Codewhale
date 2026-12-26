use codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL;
use codewhale_runtime::config::{Config, ProviderIdentity, provider_is_configured};

#[must_use]
pub fn startup_route_configured(config: &Config) -> bool {
    // Older versions wrote `default_text_model = DEFAULT_TEXT_MODEL` into the
    // config.toml they created; that line is the template, not a choice.
    let generated_default_model = config.provider.is_none()
        && config.default_text_model.as_deref() == Some(DEFAULT_TEXT_MODEL);
    config.provider.is_some()
        || (config.default_text_model.is_some() && !generated_default_model)
        || config.legacy_model.is_some()
        || codewhale_runtime::config::explicit_launch_provider_override().is_some()
        || codewhale_runtime::config::explicit_launch_model_override().is_some()
        || config.auth_mode.is_some()
        || config.active_provider_identity().is_ok_and(|identity| {
            let entry = config.provider_config_for(&identity);
            provider_is_configured(identity.provider, false, false, entry, false)
        })
        || config.active_route_endpoint_configured()
}

#[must_use]
pub fn route_is_chosen(config: &Config) -> bool {
    startup_route_configured(config) || crate::provider_readiness::has_api_key(config)
}

#[must_use]
pub fn chosen_providers(config: &Config) -> Vec<ProviderIdentity> {
    let mut providers = crate::provider_lake::configured_providers(config);
    if !route_is_chosen(config)
        && let Ok(active) = config.active_provider_identity()
    {
        providers.retain(|identity| *identity != active);
    }
    providers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};

    #[test]
    fn nothing_chosen_lists_no_provider_and_a_key_or_saved_route_does() {
        let _lock = lock_test_env();
        let home = tempfile::tempdir().expect("home");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _backend = EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
        let _env: Vec<_> = [
            "CODEWHALE_PROVIDER",
            "DEEPSEEK_PROVIDER",
            "CODEWHALE_MODEL",
            "DEEPSEEK_MODEL",
            "CODEWHALE_BASE_URL",
            "DEEPSEEK_BASE_URL",
            "DEEPSEEK_API_KEY",
        ]
        .into_iter()
        .map(EnvVarGuard::remove)
        .collect();
        let active = |config: &Config| {
            let identity = config.active_provider_identity().expect("identity");
            chosen_providers(config).contains(&identity)
        };

        let empty = Config::default();
        assert!(!route_is_chosen(&empty));
        assert!(!active(&empty));

        let saved = Config::from_saved_document("provider = 'deepseek'\n", None).unwrap();
        assert!(route_is_chosen(&saved));
        assert!(active(&saved));

        let template = format!("default_text_model = '{DEFAULT_TEXT_MODEL}'\n");
        let untouched = Config::from_saved_document(&template, None).unwrap();
        assert!(!startup_route_configured(&untouched));
        for used in [
            format!("auth_mode = 'api_key'\n{template}"),
            format!("{template}[providers.deepseek]\nauth_mode = 'api_key'\n"),
        ] {
            let used = Config::from_saved_document(&used, None).unwrap();
            assert!(startup_route_configured(&used));
        }

        let _key = EnvVarGuard::set("DEEPSEEK_API_KEY", "fixture-key");
        assert!(route_is_chosen(&empty));
        assert!(active(&empty));
    }
}
