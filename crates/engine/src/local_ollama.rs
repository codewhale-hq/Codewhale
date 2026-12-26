//! Live local Ollama catalog facts for a chosen Ollama route.

use codewhale_config::ProviderKind;
use codewhale_config::catalog::{CatalogRefreshError, CatalogStatus};
use codewhale_runtime::config::{Config, ProviderIdentity};

pub const NOT_ANSWERING: &str =
    "Ollama isn't running, or it did not answer. Start Ollama, then try again.";
pub const NO_CHAT_MODEL: &str =
    "Ollama has no chat model installed. Add one with `ollama pull <model>`, then try again.";

pub fn missing_model_reason(status: &CatalogStatus) -> &'static str {
    match status {
        CatalogStatus::Fresh
        | CatalogStatus::Failed {
            reason: CatalogRefreshError::EmptyList,
        } => NO_CHAT_MODEL,
        _ => NOT_ANSWERING,
    }
}

#[must_use]
pub fn missing_default_reason(config: &Config, identity: &ProviderIdentity) -> String {
    if identity.provider == ProviderKind::Ollama
        && let Err(reason) =
            crate::route_runtime::resolve_runtime_route_for_identity(config, identity, None)
    {
        return reason;
    }
    "The active provider has no available default model; refresh its catalog or select an explicit model.".to_string()
}

pub async fn check_unchosen(config: &Config) -> Option<Result<(Config, String), String>> {
    if crate::route_choice::startup_route_configured(config)
        || config.active_route_api_key_read_only().is_ok()
    {
        return None;
    }
    let mut local = config.clone();
    local.provider = Some(ProviderKind::Ollama.as_str().to_string());
    local.default_text_model = None;
    let identity = match local.active_provider_identity() {
        Ok(identity) => identity,
        Err(error) => return Some(Err(error)),
    };
    refresh_local_ollama_catalog(&local, &identity).await;
    Some(
        crate::route_runtime::resolve_runtime_route_for_identity(&local, &identity, None).map(
            |route| {
                local.default_text_model = Some(route.model.clone());
                (local, route.model)
            },
        ),
    )
}

pub async fn refresh_local_ollama_catalog(config: &Config, identity: &ProviderIdentity) {
    #[cfg(any(
        test,
        feature = "test-support",
        all(feature = "test-thread-scoped-state", debug_assertions)
    ))]
    let _ = (config, identity);
    #[cfg(not(any(
        test,
        feature = "test-support",
        all(feature = "test-thread-scoped-state", debug_assertions)
    )))]
    {
        if identity.provider != ProviderKind::Ollama {
            return;
        }
        let queued_at = codewhale_config::catalog::now_unix();
        let refresh_guard = crate::provider_lake::refresh::OLLAMA_REFRESH.lock().await;
        let handle = tokio::runtime::Handle::current();
        let config = config.clone();
        let identity = identity.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _refresh_guard = refresh_guard;
            let base_url = config.base_url_for_route(&identity);
            if !fetched_since(&identity, &base_url, queued_at) {
                handle.block_on(crate::provider_lake::refresh::refresh_catalog(
                    &config, &identity, false,
                ));
            }
        })
        .await;
    }
}

#[cfg(not(any(
    test,
    feature = "test-support",
    all(feature = "test-thread-scoped-state", debug_assertions)
)))]
fn fetched_since(identity: &ProviderIdentity, base_url: &str, queued_at: u64) -> bool {
    let now = codewhale_config::catalog::now_unix();
    let recent = crate::provider_catalog_live::with_cached_entry_for_route(
        identity.provider,
        identity.key.as_str(),
        base_url,
        |entry| {
            entry.is_fresh(now)
                && matches!(entry.status, CatalogStatus::Fresh)
                && entry.fetched_at >= queued_at
                && entry.fetched_at <= now
                && entry.offerings.iter().any(|row| row.default_for_provider)
        },
    )
    .ok()
    .flatten()
    .unwrap_or(false);
    recent
        && crate::provider_lake::runtime_catalog_resolver_for_identity(
            identity.provider,
            Some(identity.key.as_str()),
            base_url,
            CatalogStatus::Fresh,
        )
        .endpoint_catalog_authoritative
}

pub async fn refresh_unverified_local_context(
    config: &Config,
    identity: &ProviderIdentity,
    model: &str,
) {
    if identity.provider != ProviderKind::Ollama {
        return;
    }
    let base_url = config.base_url_for_route(identity);
    let known = || {
        let provider = identity.provider;
        let key = identity.key.as_str().to_string();
        let base_url = base_url.clone();
        let model = model.to_string();
        async move {
            tokio::task::spawn_blocking(move || {
                crate::provider_lake::catalog_offering_for_route(provider, &key, &base_url, &model)
                    .and_then(|row| row.limit)
                    .and_then(|limit| limit.context)
                    .is_some()
            })
            .await
            .unwrap_or(false)
        }
    };
    let refresh = || {
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            refresh_local_ollama_catalog(config, identity),
        )
    };
    if known().await {
        return;
    }
    let _ = refresh().await;
    #[cfg(not(any(
        test,
        feature = "test-support",
        all(feature = "test-thread-scoped-state", debug_assertions)
    )))]
    if !known().await
        && crate::client::ollama_catalog::load_model(
            &crate::client::ollama_catalog::ollama_native_origin(&base_url),
            model,
        )
        .await
    {
        let _ = refresh().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_model_says_whether_ollama_answered() {
        assert_eq!(missing_model_reason(&CatalogStatus::Fresh), NO_CHAT_MODEL);
        assert_eq!(
            missing_model_reason(&CatalogStatus::Failed {
                reason: CatalogRefreshError::EmptyList
            }),
            NO_CHAT_MODEL
        );
        for status in [
            CatalogStatus::Unknown,
            CatalogStatus::Stale { age_secs: 600 },
            CatalogStatus::Failed {
                reason: CatalogRefreshError::Network,
            },
        ] {
            assert_eq!(missing_model_reason(&status), NOT_ANSWERING);
        }
    }
}
