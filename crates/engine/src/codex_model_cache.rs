use chrono::Utc;
use codewhale_config::ProviderKind;
use codewhale_config::catalog::CatalogRefreshError;
use codewhale_runtime::codex_model_roster::{
    CatalogSnapshot, CodexModelCacheFreshness, CodexModelMetadata, CodexModelRoster,
    MAX_MODEL_CACHE_BYTES, cached_roster_for, invalidate_roster_cache, load_snapshot,
    snapshot_path,
};
use codewhale_runtime::config::Config;

#[must_use]
pub fn model_roster_for(config: &Config) -> CodexModelRoster {
    let mut roster = cached_roster_for(config);
    enrich_reasoning_from_catalog(&mut roster);
    roster
}

fn enrich_reasoning_from_catalog(roster: &mut CodexModelRoster) {
    for model in &mut roster.models {
        if model.reasoning == Some(false)
            || (model.reasoning.is_some() && !model.efforts.is_empty())
        {
            continue;
        }
        let Some(offering) =
            crate::provider_lake::catalog_offering_for_model(ProviderKind::Openai, &model.id)
        else {
            continue;
        };
        if model.reasoning.is_none() {
            model.reasoning = offering.reasoning;
        }
        if model.efforts.is_empty()
            && let Some(efforts) =
                crate::reasoning_preference::ReasoningEffort::catalog_effort_values_for_offering(
                    &offering,
                )
        {
            model.efforts = efforts
                .into_iter()
                .map(|effort| effort.as_setting().to_string())
                .collect();
        }
    }
}

fn prepare_chatgpt_refresh(
    config: &Config,
) -> Result<(std::path::PathBuf, crate::client::CodewhaleClient, Config), &'static str> {
    let mut selected = config.clone();
    let identity = selected
        .builtin_provider_identity(ProviderKind::OpenaiCodex)
        .map_err(|_| "chatgpt_plan_permission_required")?;
    selected
        .scope_to_provider_identity(&identity)
        .map_err(|_| "chatgpt_plan_permission_required")?;
    let path = snapshot_path(&selected).ok_or("chatgpt_plan_permission_required")?;
    let client =
        crate::client::CodewhaleClient::for_catalog_refresh(&selected).map_err(|error| {
            if snapshot_path(&selected).as_ref() == Some(&path) {
                record_sign_in_failure(&selected, &identity, &error)
            } else {
                "provider_identity_changed"
            }
        })?;
    Ok((path, client, selected))
}

fn record_sign_in_failure(
    config: &Config,
    identity: &codewhale_runtime::config::ProviderIdentity,
    error: &anyhow::Error,
) -> &'static str {
    tracing::warn!(
        target: "codex_model_cache",
        error = %format!("{error:#}"),
        "ChatGPT sign-in could not be used to refresh the model list"
    );
    let (reason, code) = if codewhale_runtime::oauth::oauth_failure_is_temporary(error) {
        (CatalogRefreshError::Network, "chatgpt_sign_in_unreachable")
    } else {
        (
            CatalogRefreshError::Unauthorized,
            "chatgpt_plan_credentials_unavailable",
        )
    };
    if let Ok(ticket) = crate::provider_catalog_live::begin_scoped_refresh(
        config,
        identity,
        &config.base_url_for_route(identity),
    ) {
        crate::provider_catalog_live::record_inventory_error(&ticket, Some(reason));
    }
    code
}

/// Fetch through the existing provider client. A registration change during
/// the request cannot publish an old account's models under a new account.
pub async fn update_from_chatgpt(config: &Config) -> Result<CodexModelRoster, &'static str> {
    let prepared = config.clone();
    #[cfg(any(test, feature = "test-support"))]
    let ticket = crate::test_support::env_scope_ticket();
    let (path, client, config, identity, observation, refresh_ticket, _refresh) =
        tokio::task::spawn_blocking(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _membership = crate::test_support::join_env_scope(ticket);
            let (path, client, config) = prepare_chatgpt_refresh(&prepared)?;
            let identity = config
                .active_provider_identity()
                .map_err(|_| "provider_identity_changed")?;
            let (_, generation) = crate::provider_catalog_live::inventory_scope(&config, &identity)
                .map_err(|_| "provider_identity_changed")?;
            let refresh = crate::provider_catalog_live::try_inventory_refresh(&identity)
                .ok_or("refresh_pending")?;
            let observation =
                crate::provider_readiness::inventory_observation_for_route(&config, &identity);
            let refresh_ticket = crate::provider_catalog_live::begin_inventory_refresh(
                &identity,
                &config.base_url_for_route(&identity),
                generation,
            )
            .ok_or("refresh_superseded")?;
            Ok::<_, &'static str>((
                path,
                client,
                config,
                identity,
                observation,
                refresh_ticket,
                refresh,
            ))
        })
        .await
        .map_err(|_| "chatgpt_plan_credentials_unavailable")??;
    let available = tokio::time::timeout(std::time::Duration::from_secs(20), client.list_models())
        .await
        .map_err(|_| {
            crate::provider_catalog_live::record_inventory_error(
                &refresh_ticket,
                Some(codewhale_config::catalog::CatalogRefreshError::Network),
            );
            "chatgpt_models_timeout"
        })?
        .map_err(|error| {
            crate::provider_catalog_live::record_inventory_error(
                &refresh_ticket,
                Some(list_failure(&error)),
            );
            "chatgpt_models_unavailable"
        })?;
    if available.iter().any(|model| {
        !codewhale_runtime::catalog_cache::valid_catalog_model_id(&model.id)
            || model
                .display_name
                .as_ref()
                .is_some_and(|name| name.len() > 512 || name.chars().any(char::is_control))
    }) {
        crate::provider_catalog_live::record_inventory_error(
            &refresh_ticket,
            Some(codewhale_config::catalog::CatalogRefreshError::InvalidResponse),
        );
        return Err("chatgpt_models_invalid_response");
    }
    let models = available
        .into_iter()
        .map(|model| CodexModelMetadata {
            id: model.id,
            display_name: model.display_name,
            context_window: model
                .context_window
                .filter(|window| (1..=16_000_000).contains(window)),
            image_input: model.image_input,
            reasoning: model.reasoning,
            efforts: model.efforts,
        })
        .collect();
    let snapshot = CatalogSnapshot {
        fetched_at: Utc::now(),
        models,
    };
    #[cfg(any(test, feature = "test-support"))]
    let ticket = crate::test_support::env_scope_ticket();
    let publication_ticket = refresh_ticket.clone();
    let result = tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = crate::test_support::join_env_scope(ticket);
        if snapshot_path(&config).as_ref() != Some(&path)
            || crate::provider_readiness::inventory_observation_for_route(&config, &identity)
                != observation
        {
            return Err("refresh_credentials_changed");
        }
        let encoded = serde_json::to_vec(&snapshot).map_err(|_| "cache_write_failed")?;
        if encoded.len() as u64 > MAX_MODEL_CACHE_BYTES {
            return Err("chatgpt_models_response_too_large");
        }
        crate::provider_catalog_live::with_current_route_ticket(
            &refresh_ticket,
            identity.provider,
            identity.key.as_str(),
            &config.base_url_for_route(&identity),
            || {
                codewhale_config::persistence::atomic_write(&path, &encoded)
                    .map_err(|_| "cache_write_failed")?;
                invalidate_roster_cache();
                Ok(load_snapshot(&path, Utc::now()))
            },
        )
        .ok_or("refresh_superseded")?
    })
    .await
    .map_err(|_| "cache_write_failed")?;
    crate::provider_catalog_live::record_inventory_error(
        &publication_ticket,
        result
            .as_ref()
            .err()
            .map(|_| codewhale_config::catalog::CatalogRefreshError::Network),
    );
    if let Ok(ref roster) = result {
        let missing_context_windows: Vec<&str> = roster
            .models
            .iter()
            .filter(|model| model.context_window.is_none())
            .map(|model| model.id.as_str())
            .collect();
        if !missing_context_windows.is_empty() {
            tracing::warn!(
                target: "codex_model_cache",
                missing_count = missing_context_windows.len(),
                total_count = roster.models.len(),
                models = ?missing_context_windows,
                "ChatGPT omitted context_window for some models. Those models will use their offline context defaults."
            );
        }
    }
    result
}

fn last_refresh_error(config: &Config) -> Option<CatalogRefreshError> {
    let identity = config
        .builtin_provider_identity(ProviderKind::OpenaiCodex)
        .ok()?;
    let (_, generation) = crate::provider_catalog_live::inventory_scope(config, &identity).ok()?;
    crate::provider_catalog_live::inventory_error(&identity, generation)
}

fn list_failure(error: &anyhow::Error) -> CatalogRefreshError {
    use crate::llm_client::LlmError;
    match error.downcast_ref::<LlmError>() {
        Some(LlmError::AuthenticationError(_)) => CatalogRefreshError::Unauthorized,
        Some(LlmError::AuthorizationError(_)) => CatalogRefreshError::Forbidden,
        _ => CatalogRefreshError::Network,
    }
}

fn retry_due(error: Option<CatalogRefreshError>, freshness: CodexModelCacheFreshness) -> bool {
    match error {
        Some(reason) => crate::provider_lake::catalog_failure_is_temporary(reason),
        None => freshness != CodexModelCacheFreshness::Fresh,
    }
}

fn roster_needs_refresh(roster: &CodexModelRoster) -> bool {
    roster.freshness != CodexModelCacheFreshness::Fresh
        || (!roster.models.is_empty()
            && roster
                .models
                .iter()
                .all(|model| model.context_window.is_none()))
}

pub fn spawn_refresh_if_stale(config: &Config) {
    spawn_refresh_when(config, |config| {
        last_refresh_error(config).is_some() || roster_needs_refresh(&model_roster_for(config))
    });
}

pub fn spawn_refresh_retry(config: &Config) {
    spawn_refresh_when(config, |config| {
        retry_due(
            last_refresh_error(config),
            model_roster_for(config).freshness,
        )
    });
}

fn spawn_refresh_when(config: &Config, due: fn(&Config) -> bool) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let config = config.clone();
    handle.spawn(async move {
        let probe = config.clone();
        let Ok(needs_refresh) = tokio::task::spawn_blocking(move || due(&probe)).await else {
            return;
        };
        if !needs_refresh {
            return;
        }
        match update_from_chatgpt(&config).await {
            Ok(roster) => tracing::debug!(
                target: "codex_model_cache",
                model_count = roster.models.len(),
                "ChatGPT plan roster refreshed"
            ),
            Err(err) => tracing::debug!(
                target: "codex_model_cache",
                error = %err,
                "ChatGPT plan roster refresh skipped"
            ),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_runtime::codex_model_roster::install_test_chatgpt_roster;

    #[test]
    fn a_rejected_sign_in_is_not_retried_between_sweeps() {
        use crate::llm_client::LlmError;
        use CodexModelCacheFreshness::{Fresh, Stale};
        for (status, retried) in [(401, false), (403, false), (503, true)] {
            let error = anyhow::Error::new(LlmError::from_http_response(status, "refused"));
            assert_eq!(
                retry_due(Some(list_failure(&error)), Stale),
                retried,
                "{status}"
            );
        }
        assert!(!retry_due(Some(CatalogRefreshError::Unauthorized), Stale));
        assert!(retry_due(Some(CatalogRefreshError::Network), Fresh));
        assert!(retry_due(None, Stale));
        assert!(!retry_due(None, Fresh));
    }

    #[test]
    fn own_roster_follows_selected_registration_and_disappears_after_sign_out() {
        let _env = crate::test_support::lock_test_env();
        let directory = tempfile::tempdir().unwrap();
        let directory_path = directory.path().canonicalize().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &directory_path);
        let mut account_a = Config::default();
        account_a.provider = Some(ProviderKind::Deepseek.as_str().to_string());
        codewhale_runtime::oauth::install_test_chatgpt_registration_for(
            &mut account_a,
            "account-a",
            "oaiapp_workspace_a",
        )
        .unwrap();
        let path_a = snapshot_path(&account_a).unwrap();
        let legacy_name = path_a.file_name().unwrap().to_string_lossy().replacen(
            "chatgpt-plan-v3-",
            "chatgpt-plan-",
            1,
        );
        let legacy_path = path_a.with_file_name(legacy_name);
        let legacy = CatalogSnapshot {
            fetched_at: Utc::now(),
            models: vec![CodexModelMetadata {
                id: "deepseek-flash".to_string(),
                display_name: None,
                context_window: None,
                image_input: None,
                reasoning: None,
                efforts: Vec::new(),
            }],
        };
        codewhale_config::persistence::atomic_write(
            &legacy_path,
            &serde_json::to_vec(&legacy).unwrap(),
        )
        .unwrap();
        assert!(model_roster_for(&account_a).models.is_empty());
        let (refresh_path, client, selected) = prepare_chatgpt_refresh(&account_a).unwrap();
        assert_eq!(refresh_path, path_a);
        assert_eq!(client.api_provider(), ProviderKind::OpenaiCodex);
        assert_eq!(client.base_url(), "https://api.openai.com/v1");
        assert_eq!(
            selected.active_provider_identity().unwrap().provider,
            ProviderKind::OpenaiCodex
        );
        assert_eq!(
            account_a.active_provider_identity().unwrap().provider,
            ProviderKind::Deepseek
        );
        let mut proxy = account_a.clone();
        let identity = proxy
            .builtin_provider_identity(ProviderKind::OpenaiCodex)
            .unwrap();
        proxy.provider_config_for_mut(&identity).unwrap().base_url =
            Some("https://relay.example/v1".to_string());
        assert!(prepare_chatgpt_refresh(&proxy).is_err());
        install_test_chatgpt_roster(&account_a, &["z-first", "a-second"]).unwrap();
        assert_eq!(
            model_roster_for(&account_a).model_ids(),
            ["z-first", "a-second"]
        );
        assert!(legacy_path.exists());

        let mut account_b = Config::default();
        codewhale_runtime::oauth::install_test_chatgpt_registration_for(
            &mut account_b,
            "account-b",
            "oaiapp_workspace_a",
        )
        .unwrap();
        assert_ne!(snapshot_path(&account_b).unwrap(), path_a);
        assert_eq!(
            model_roster_for(&account_b).freshness,
            CodexModelCacheFreshness::Missing
        );
        install_test_chatgpt_roster(&account_b, &["b-only"]).unwrap();
        assert_eq!(model_roster_for(&account_b).model_ids(), ["b-only"]);
        assert_eq!(
            model_roster_for(&account_a).model_ids(),
            ["z-first", "a-second"]
        );

        let mut workspace_b = Config::default();
        codewhale_runtime::oauth::install_test_chatgpt_registration_for(
            &mut workspace_b,
            "account-a",
            "oaiapp_workspace_b",
        )
        .unwrap();
        assert!(model_roster_for(&workspace_b).models.is_empty());
        let generation = account_a
            .provider_config_for(&account_a.test_identity_for_kind(ProviderKind::OpenaiCodex))
            .unwrap()
            .oauth_credential_generation
            .as_ref()
            .unwrap()
            .clone();
        let path = codewhale_config::chatgpt_oauth_generation_path(&generation).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(model_roster_for(&account_a).models.is_empty());
        assert!(path_a.exists());
        assert_eq!(model_roster_for(&account_b).model_ids(), ["b-only"]);
        assert!(roster_needs_refresh(&model_roster_for(&account_b)));
        codewhale_runtime::codex_model_roster::install_test_chatgpt_roster_with_metadata(
            &account_b,
            vec![CodexModelMetadata {
                id: "gpt-6.2-sol".to_string(),
                display_name: Some("GPT-6.2-Sol".to_string()),
                context_window: Some(500_000),
                image_input: None,
                reasoning: Some(true),
                efforts: vec!["low".to_string(), "high".to_string()],
            }],
        )
        .unwrap();
        assert!(!roster_needs_refresh(&model_roster_for(&account_b)));
    }

    #[test]
    fn a_failed_sign_in_marks_the_model_list_failed_and_names_the_kind_of_failure() {
        use anyhow::Context as _;
        use codewhale_config::catalog::CatalogRefreshError;
        let _env = crate::test_support::lock_test_env();
        let directory = tempfile::tempdir().unwrap();
        let directory_path = directory.path().canonicalize().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &directory_path);
        let mut config = Config::default();
        codewhale_runtime::oauth::install_test_chatgpt_registration_for(
            &mut config,
            "account-a",
            "oaiapp_workspace_a",
        )
        .unwrap();
        let identity = config.test_identity_for_kind(ProviderKind::OpenaiCodex);
        let recorded = || {
            let (_, generation) =
                crate::provider_catalog_live::inventory_scope(&config, &identity).unwrap();
            crate::provider_catalog_live::inventory_error(&identity, generation)
        };
        assert_eq!(recorded(), None);
        assert_eq!(
            record_sign_in_failure(&config, &identity, &anyhow::anyhow!("sign in again")),
            "chatgpt_plan_credentials_unavailable"
        );
        assert_eq!(recorded(), Some(CatalogRefreshError::Unauthorized));
        let unreachable = Err::<(), _>(
            codewhale_release::tls::reqwest_client()
                .get("http://[")
                .build()
                .unwrap_err(),
        )
        .context("OAuth token request failed")
        .unwrap_err();
        assert_eq!(
            record_sign_in_failure(&config, &identity, &unreachable),
            "chatgpt_sign_in_unreachable"
        );
        assert_eq!(recorded(), Some(CatalogRefreshError::Network));
    }
}
