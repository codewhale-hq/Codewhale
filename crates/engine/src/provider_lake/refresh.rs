use super::*;
use codewhale_config::catalog::CatalogRefreshError;

pub(crate) static OLLAMA_REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn ollama_turn(identity: &ProviderIdentity) -> Option<tokio::sync::MutexGuard<'static, ()>> {
    if identity.provider == ProviderKind::Ollama {
        Some(OLLAMA_REFRESH.lock().await)
    } else {
        None
    }
}

pub async fn update_provider_catalog(
    config: &Config,
    identity: &ProviderIdentity,
) -> CatalogUpdateReceipt {
    let _turn = ollama_turn(identity).await;
    refresh_catalog(config, identity, false).await
}

pub async fn update_provider_catalog_in_background(
    config: &Config,
    identity: &ProviderIdentity,
) -> CatalogUpdateReceipt {
    let _turn = ollama_turn(identity).await;
    refresh_catalog(config, identity, true).await
}

pub(crate) fn catalog_failure_is_temporary(reason: CatalogRefreshError) -> bool {
    matches!(
        reason,
        CatalogRefreshError::Network | CatalogRefreshError::RateLimited
    )
}

pub fn catalog_retry_due(config: &Config, identity: &ProviderIdentity) -> bool {
    match crate::provider_catalog_live::status_for_route(
        identity.provider,
        identity.key.as_str(),
        &config.base_url_for_route(identity),
    ) {
        CatalogStatus::Stale { .. } => true,
        CatalogStatus::Failed { reason } => catalog_failure_is_temporary(reason),
        CatalogStatus::Fresh | CatalogStatus::Unknown => false,
    }
}

pub(crate) async fn refresh_catalog(
    config: &Config,
    identity: &ProviderIdentity,
    background: bool,
) -> CatalogUpdateReceipt {
    if config.verify_provider_identity(identity).is_err() {
        let mut receipt = cached_receipt(config, identity);
        receipt.outcome = "skipped";
        receipt.error = Some("provider_identity_changed");
        return receipt;
    }
    let Ok((_, observation_generation)) =
        crate::provider_catalog_live::inventory_scope(config, identity)
    else {
        let mut receipt = cached_receipt(config, identity);
        receipt.outcome = "failed";
        receipt.error = receipt.error.or(Some("inventory_scope_unavailable"));
        return receipt;
    };
    if identity.provider == ProviderKind::OpenaiCodex {
        let mut route_config = config.clone();
        if route_config.scope_to_provider_identity(identity).is_err() {
            let mut receipt = cached_receipt(config, identity);
            receipt.outcome = "skipped";
            receipt.error = Some("provider_identity_changed");
            return receipt;
        }
        return match codex_model_cache::update_from_chatgpt(&route_config).await {
            Ok(roster) => {
                let mut receipt = codex_roster_receipt(identity, &roster);
                receipt.outcome = "updated";
                receipt
            }
            Err(error) => {
                let mut receipt = codex_receipt(&route_config, identity);
                receipt.outcome = "failed";
                receipt.error = Some(error);
                receipt
            }
        };
    }
    let Some(_refresh) = crate::provider_catalog_live::try_inventory_refresh(identity) else {
        let mut receipt = cached_receipt(config, identity);
        receipt.outcome = "skipped";
        receipt.error = Some("refresh_pending");
        return receipt;
    };
    let mut route_config = config.clone();
    if route_config.scope_to_provider_identity(identity).is_err() {
        let mut receipt = cached_receipt(config, identity);
        receipt.outcome = "skipped";
        receipt.error = Some("provider_identity_changed");
        return receipt;
    }
    let base_url = route_config.active_route_base_url();
    let fingerprint = base_url_fingerprint(&base_url);
    let mut receipt = cached_receipt(&route_config, identity);
    if crate::client::model_listing_unavailable(identity.provider, &base_url) {
        receipt.outcome = "skipped";
        receipt.error = Some("provider_model_listing_unavailable");
        return receipt;
    }
    if identity.provider == ProviderKind::Antigravity {
        receipt.outcome = "skipped";
        receipt.error = Some("provider_retired");
        return receipt;
    }
    if codewhale_runtime::config::explicit_cli_api_key_override().is_some()
        && config.active_provider_identity().ok().as_ref() != Some(identity)
    {
        receipt.outcome = "skipped";
        receipt.error = Some("cli_key_is_scoped_to_active_provider");
        return receipt;
    }
    if live_catalog_unavailable(&route_config, identity) {
        receipt.outcome = "skipped";
        receipt.error = Some("oauth_catalog_unavailable");
        return receipt;
    }
    let account_owner = route_config.account_model_access.read().clone();
    let prepared =
        crate::client::CodewhaleClient::prepare_catalog_route(&route_config, identity).await;
    let credential = prepared
        .as_ref()
        .ok()
        .and_then(|config| config.active_route_api_key_read_only().ok());
    let client =
        prepared.and_then(|config| crate::client::CodewhaleClient::for_catalog_refresh(&config));
    let client = match client {
        Ok(client) => client,
        Err(_) => {
            receipt.outcome = "skipped";
            receipt.error = Some("credentials_or_route_unavailable");
            return receipt;
        }
    };
    if receipt.error.is_some() {
        receipt.outcome = "failed";
        return receipt;
    }
    let Some(ticket) = crate::provider_catalog_live::begin_inventory_refresh(
        identity,
        &base_url,
        observation_generation,
    ) else {
        receipt.outcome = "skipped";
        receipt.error = Some("refresh_superseded");
        return receipt;
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        client.fetch_catalog_delta(),
    )
    .await
    .unwrap_or(Err(codewhale_config::catalog::CatalogRefreshError::Network));
    // Resolve from the original route, not the materialized client clone: the
    // shared session or secure credential may have changed during the request.
    if route_config.active_route_api_key_read_only().ok() != credential {
        receipt.outcome = "skipped";
        receipt.error = Some("refresh_credentials_changed");
        return receipt;
    }
    let owner = |access: &codewhale_runtime::config::AccountModelAccess| {
        (
            access.session_id.clone(),
            access.profile.clone(),
            access.credential.expose_secret().to_string(),
        )
    };
    let account_unchanged = {
        let access = route_config.account_model_access.read();
        access.as_ref().map(owner) == account_owner.as_ref().map(owner)
    };
    if !account_unchanged {
        receipt.outcome = "skipped";
        receipt.error = Some("refresh_credentials_changed");
        return receipt;
    }
    match result {
        Ok(mut delta) => {
            if delta.base_url_fingerprint != fingerprint {
                receipt.outcome = "failed";
                receipt.error = Some("catalog_endpoint_mismatch");
                return receipt;
            }
            delta.provider = identity.key.to_string();
            match crate::provider_catalog_live::record_success_if_current(&ticket, delta) {
                None => {
                    receipt.outcome = "skipped";
                    receipt.error = Some("refresh_superseded");
                    return receipt;
                }
                Some(CatalogStatus::Fresh) => receipt.outcome = "updated",
                Some(CatalogStatus::Failed { reason }) => {
                    receipt.outcome = "failed";
                    receipt.error = Some(reason.label());
                }
                Some(_) => {
                    receipt.outcome = "failed";
                    receipt.error = Some("cache_write_failed");
                }
            }
        }
        Err(reason) => {
            let still_current = background
                && identity.provider != ProviderKind::Ollama
                && catalog_failure_is_temporary(reason)
                && crate::provider_catalog_live::status_for_route(
                    identity.provider,
                    identity.key.as_str(),
                    &base_url,
                ) == CatalogStatus::Fresh;
            if !still_current {
                crate::provider_catalog_live::record_failure_if_current(
                    &ticket,
                    identity.key.as_str(),
                    &fingerprint,
                    reason,
                );
            }
            receipt.outcome = "failed";
            receipt.error = Some(reason.label());
        }
    }
    let outcome = receipt.outcome;
    let failure = receipt.error;
    receipt = cached_receipt(&route_config, identity);
    receipt.outcome = outcome;
    if outcome == "failed" {
        receipt.error = failure.or(receipt.error);
    }
    receipt
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_runtime::config::{ProviderConfig, ProvidersConfig};
    use std::time::Duration;

    #[tokio::test]
    async fn an_ollama_refresh_waits_for_the_one_already_running() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        crate::provider_catalog_live::reset_cache_for_test();
        let server = wiremock::MockServer::start().await;
        let mut config: Config = Default::default();
        config.provider = Some("ollama".to_string());
        config.providers = Some(ProvidersConfig {
            ollama: ProviderConfig {
                base_url: Some(format!("{}/v1", server.uri())),
                ..Default::default()
            },
            ..Default::default()
        });
        let identity = config.active_provider_identity().unwrap();
        for background in [false, true] {
            let running = OLLAMA_REFRESH.lock().await;
            let refresh = async {
                if background {
                    update_provider_catalog_in_background(&config, &identity).await
                } else {
                    update_provider_catalog(&config, &identity).await
                }
            };
            tokio::pin!(refresh);
            assert!(
                tokio::time::timeout(Duration::from_millis(50), &mut refresh)
                    .await
                    .is_err()
            );
            assert!(server.received_requests().await.unwrap().is_empty());
            drop(running);
            let receipt = refresh.await;
            assert_ne!(receipt.error, Some("refresh_pending"));
            assert!(!server.received_requests().await.unwrap().is_empty());
            server.reset().await;
        }
    }

    #[tokio::test]
    async fn an_ollama_that_stops_answering_is_not_kept_as_current() {
        let _env = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        crate::provider_catalog_live::reset_cache_for_test();
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::path("/api/tags"))
            .respond_with(
                wiremock::ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"models":[{"name":"fixture:tag"}]})),
            )
            .mount(&server)
            .await;
        let mut config: Config = Default::default();
        config.provider = Some("ollama".to_string());
        config.providers = Some(ProvidersConfig {
            ollama: ProviderConfig {
                base_url: Some(format!("{}/v1", server.uri())),
                ..Default::default()
            },
            ..Default::default()
        });
        let identity = config.active_provider_identity().unwrap();
        let answered = update_provider_catalog_in_background(&config, &identity).await;
        assert_eq!(answered.status, CatalogStatus::Fresh);
        server.reset().await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(503))
            .mount(&server)
            .await;
        let stopped = update_provider_catalog_in_background(&config, &identity).await;
        assert!(matches!(stopped.status, CatalogStatus::Failed { .. }));
        assert!(catalog_retry_due(&config, &identity));
        crate::provider_catalog_live::reset_cache_for_test();
    }
}
