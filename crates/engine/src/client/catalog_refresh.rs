use codewhale_config::ProviderKind;
use codewhale_runtime::config::{Config, ProviderIdentity, base_url_uses_local_host};

use super::CodewhaleClient;

fn is_local_server(provider: ProviderKind, base_url: &str) -> bool {
    matches!(
        provider,
        ProviderKind::Ollama | ProviderKind::Vllm | ProviderKind::Sglang
    ) || base_url_uses_local_host(base_url)
}

fn background_refresh_allowed(is_active: bool, provider: ProviderKind, base_url: &str) -> bool {
    is_active || !is_local_server(provider, base_url)
}

impl CodewhaleClient {
    /// Best-effort background refresh of the active provider's own `/v1/models`
    /// catalog, replacing that provider's exact lake partition (#3385).
    ///
    /// Unlike `models_dev_live::spawn_background_refresh_if_enabled` (which fetches
    /// the cross-provider public model list), this calls the provider's own
    /// `/v1/models` endpoint and merges the results into the existing live
    /// snapshot via `provider_catalog_live`, preserving other providers while
    /// allowing this provider's successful roster to retire removed ids.
    ///
    /// Activated for model-list authorities that are not satisfied by the
    /// cross-provider Models.dev snapshot: OpenRouter, OrcaRouter, named live gateways,
    /// and Baseten's account-scoped endpoint (no static snapshot can serve a
    /// per-credential roster). Custom OpenAI-compatible hosts are included
    /// too: a private relay is not in the Models.dev snapshot, so without a
    /// probe its `/model` picker stays empty even though the chat route
    /// already talks to the same endpoint (#6289 widened).
    /// The refresh is non-fatal: on failure, persisted prior rows and static
    /// seeds remain available with a typed failed receipt.
    pub fn spawn_active_provider_catalog_refresh(config: &Config) {
        // Unit tests probe a loopback fixture only under an explicit opt-in;
        // never a developer's provider.
        #[cfg(any(
            test,
            feature = "test-support",
            all(feature = "test-thread-scoped-state", debug_assertions)
        ))]
        if !Self::startup_probe_allowed_for_route(&config.active_route_base_url()) {
            return;
        }
        let Ok(identity) = config.active_provider_identity() else {
            return;
        };
        let provider = identity.provider;
        // Custom hosts include Baseten (its `/models` dialect is detected
        // at fetch time) and every other custom host. A private route is
        // the only place its roster exists, and a failed probe stays
        // non-fatal.
        if !crate::provider_catalog_live::provider_owns_live_catalog(
            provider,
            &config.active_route_base_url(),
        ) {
            return;
        }

        #[cfg(any(
            test,
            feature = "test-support",
            all(feature = "test-thread-scoped-state", debug_assertions)
        ))]
        let env_ticket = crate::test_support::env_scope_ticket();
        let config = config.clone();
        tokio::spawn(async move {
            #[cfg(any(
                test,
                feature = "test-support",
                all(feature = "test-thread-scoped-state", debug_assertions)
            ))]
            let _membership = crate::test_support::join_env_scope(env_ticket);
            let _ = crate::provider_lake::update_provider_catalog_in_background(&config, &identity)
                .await;
        });
    }

    /// Best-effort refresh of every configured route that owns its own
    /// `/v1/models` roster, so opening `/model` finds each relay already probed
    /// instead of a route still waiting for a provider switch.
    ///
    /// [`Self::spawn_active_provider_catalog_refresh`] keeps its own faster path
    /// for the active route (it also publishes that route's persisted scope
    /// before the probe). This is the wider sweep behind it, for the hosted
    /// relays a session is *not* currently on. A local server that is not in
    /// use is left alone until the picker opens
    /// ([`Self::spawn_local_provider_catalog_refresh`]).
    ///
    /// Each route is probed through the background form of the refresh the
    /// explicit `models --update` command uses, so the TTL, the typed receipt,
    /// the credential-change guard and the superseded-refresh ticket are shared
    /// rather than reimplemented. Failures stay non-fatal: a route that cannot
    /// answer keeps its persisted and configured rows.
    pub fn spawn_configured_provider_catalog_refresh(config: &Config) {
        let active = config.active_provider_identity().ok();
        Self::spawn_catalog_refreshes(config, |identity, base_url| {
            active.as_ref() != Some(identity)
                && background_refresh_allowed(false, identity.provider, base_url)
        });
    }

    pub fn spawn_unavailable_provider_catalog_retry(config: &Config) {
        let active = config.active_provider_identity().ok();
        Self::spawn_catalog_refreshes(config, |identity, base_url| {
            let is_active = active.as_ref() == Some(identity);
            background_refresh_allowed(is_active, identity.provider, base_url)
                && crate::provider_lake::catalog_retry_due(config, identity)
        });
    }

    #[must_use]
    pub fn catalog_refresh_timing(config: &Config, identity: &ProviderIdentity) -> &'static str {
        let is_active = config.active_provider_identity().ok().as_ref() == Some(identity);
        if background_refresh_allowed(
            is_active,
            identity.provider,
            &config.base_url_for_route(identity),
        ) {
            "automatic"
        } else if crate::provider_lake::configured_providers(config).contains(identity) {
            "on_open"
        } else {
            "manual"
        }
    }

    pub fn spawn_local_provider_catalog_refresh(config: &Config) {
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        Self::spawn_catalog_refreshes(config, |identity, base_url| {
            is_local_server(identity.provider, base_url)
                && (identity.provider != ProviderKind::Ollama
                    || crate::provider_lake::refresh::OLLAMA_REFRESH
                        .try_lock()
                        .is_ok())
        });
    }

    fn spawn_catalog_refreshes(config: &Config, wanted: impl Fn(&ProviderIdentity, &str) -> bool) {
        for identity in crate::provider_lake::configured_providers(config) {
            let base_url = config.base_url_for_route(&identity);
            if !wanted(&identity, &base_url) {
                continue;
            }
            if !crate::provider_catalog_live::provider_owns_live_catalog(
                identity.provider,
                &base_url,
            ) {
                continue;
            }
            #[cfg(any(
                test,
                feature = "test-support",
                all(feature = "test-thread-scoped-state", debug_assertions)
            ))]
            if !Self::startup_probe_allowed_for_route(&base_url) {
                continue;
            }
            #[cfg(any(
                test,
                feature = "test-support",
                all(feature = "test-thread-scoped-state", debug_assertions)
            ))]
            let env_ticket = crate::test_support::env_scope_ticket();
            let route_config = config.clone();
            tokio::spawn(async move {
                #[cfg(any(
                    test,
                    feature = "test-support",
                    all(feature = "test-thread-scoped-state", debug_assertions)
                ))]
                let _membership = crate::test_support::join_env_scope(env_ticket);
                let _ = crate::provider_lake::update_provider_catalog_in_background(
                    &route_config,
                    &identity,
                )
                .await;
            });
        }
    }

    #[cfg(any(
        test,
        feature = "test-support",
        all(feature = "test-thread-scoped-state", debug_assertions)
    ))]
    fn startup_probe_allowed_for_route(base_url: &str) -> bool {
        std::env::var_os("CODEWHALE_TEST_LOOPBACK_CATALOG_PROBE").is_some()
            && Self::loopback_route_base_url(base_url)
    }

    #[cfg(any(
        test,
        feature = "test-support",
        all(feature = "test-thread-scoped-state", debug_assertions)
    ))]
    fn loopback_route_base_url(base_url: &str) -> bool {
        reqwest::Url::parse(base_url).ok().is_some_and(|url| {
            url.host_str().is_some_and(|host| {
                host.eq_ignore_ascii_case("localhost")
                    || host
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|address| address.is_loopback())
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_are_told_when_a_model_list_may_be_refreshed() {
        let _env = crate::test_support::lock_test_env();
        let mut config = Config::default();
        let ollama = config.test_identity_for_kind(ProviderKind::Ollama);
        let vllm = config.test_identity_for_kind(ProviderKind::Vllm);
        let hosted = config.test_identity_for_kind(ProviderKind::Openrouter);
        let timing = CodewhaleClient::catalog_refresh_timing;
        assert_eq!(timing(&config, &hosted), "automatic");
        assert_eq!(timing(&config, &ollama), "manual");
        config
            .providers
            .get_or_insert_with(Default::default)
            .ollama
            .base_url = Some("http://127.0.0.1:11434/v1".to_string());
        assert_eq!(timing(&config, &ollama), "on_open");
        assert_eq!(timing(&config, &vllm), "manual");
        config.provider = Some("ollama".to_string());
        assert_eq!(timing(&config, &ollama), "automatic");
    }

    #[test]
    fn a_local_server_is_refreshed_in_the_background_only_while_active() {
        let relay = "https://relay.example/v1";
        let loopback = "http://127.0.0.1:8080/v1";
        for (provider, base_url, when_inactive) in [
            (ProviderKind::Custom, relay, true),
            (ProviderKind::Openrouter, relay, true),
            (ProviderKind::Custom, loopback, false),
            (ProviderKind::Custom, "http://[::1]:8080/v1", false),
            (ProviderKind::Ollama, "http://192.168.1.20:11434/v1", false),
            (ProviderKind::Vllm, relay, false),
            (ProviderKind::Sglang, relay, false),
        ] {
            assert!(background_refresh_allowed(true, provider, base_url));
            assert_eq!(
                background_refresh_allowed(false, provider, base_url),
                when_inactive,
                "{provider:?} {base_url}"
            );
        }
    }
}
