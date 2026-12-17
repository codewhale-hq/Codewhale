use super::*;

pub async fn run_models(
    config: &Config,
    update: bool,
    selected: Option<&str>,
    json: bool,
) -> anyhow::Result<()> {
    use codewhale_localization::{MessageId, resolve_locale, tr};
    let locale = resolve_locale(
        &codewhale_runtime::settings::Settings::load_persisted()
            .unwrap_or_default()
            .locale,
    );
    let identities = catalog_identities(config, selected, update)?;
    crate::models_dev_live::maybe_load_persisted_cache();
    if update {
        let mut receipts = Vec::new();
        if selected.is_none() {
            let result = crate::models_dev_live::refresh(true).await;
            let status = crate::models_dev_live::status();
            receipts.push(CatalogUpdateReceipt {
                provider: "models.dev".to_string(),
                source: "models.dev",
                outcome: if result.is_ok() { "updated" } else { "failed" },
                status: if result.is_ok() {
                    CatalogStatus::Fresh
                } else {
                    CatalogStatus::Unknown
                },
                fetched_at: status.fetched_at,
                observed_at: None,
                base_url_fingerprint: None,
                model_count: status.offering_count,
                error: result.err().map(|error| match error {
                    crate::models_dev_live::ModelsDevRefreshError::Disabled => "fetch_disabled",
                    crate::models_dev_live::ModelsDevRefreshError::Network(_) => "network",
                    crate::models_dev_live::ModelsDevRefreshError::HttpStatus(_) => "http_status",
                    crate::models_dev_live::ModelsDevRefreshError::InvalidResponse(_) => {
                        "invalid_response"
                    }
                    crate::models_dev_live::ModelsDevRefreshError::EmptyCatalog => "empty_catalog",
                    crate::models_dev_live::ModelsDevRefreshError::Io(_) => "cache_io",
                }),
            });
        }
        use futures_util::StreamExt;
        receipts.extend(
            futures_util::stream::iter(&identities)
                .map(|identity| update_provider_catalog(config, identity))
                .buffered(4)
                .collect::<Vec<_>>()
                .await,
        );
        let updated = receipts
            .iter()
            .filter(|receipt| receipt.outcome == "updated")
            .count();
        let loaded = receipts
            .iter()
            .filter(|receipt| receipt.outcome == "loaded")
            .count();
        let failed = receipts
            .iter()
            .filter(|receipt| receipt.outcome == "failed")
            .count();
        let skipped = receipts
            .iter()
            .filter(|receipt| receipt.outcome == "skipped")
            .count();
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "updated": updated, "loaded": loaded, "failed": failed, "skipped": skipped,
                    "catalogs": receipts,
                }))?
            );
        } else {
            println!(
                "{}",
                tr(locale, MessageId::ModelsUpdateSummary)
                    .replace("{updated}", &updated.to_string())
                    .replace("{loaded}", &loaded.to_string())
                    .replace("{failed}", &failed.to_string())
                    .replace("{skipped}", &skipped.to_string())
            );
            let now_secs = codewhale_config::catalog::now_unix();
            for receipt in &receipts {
                let freshness = format_receipt_freshness_fields(
                    receipt.fetched_at,
                    receipt.observed_at,
                    now_secs,
                );
                println!(
                    "{}\t{}\tmodels={}\t{}\tsource={}\tstatus={}{}",
                    receipt.provider,
                    receipt.outcome,
                    receipt.model_count,
                    freshness,
                    receipt.source,
                    serde_json::to_string(&receipt.status)?,
                    receipt
                        .error
                        .map_or_else(String::new, |error| format!("\terror={error}"))
                );
            }
        }
        if failed > 0 {
            anyhow::bail!("{}", tr(locale, MessageId::ModelsUpdatePartial));
        }
        return Ok(());
    }
    let identity = &identities[0];
    let mut route_config = config.clone();
    route_config
        .scope_to_provider_identity(identity)
        .map_err(anyhow::Error::msg)?;
    let chatgpt_roster = (json && identity.provider == ProviderKind::OpenaiCodex)
        .then(|| codex_model_cache::model_roster_for(&route_config));
    let models = chatgpt_roster.as_ref().map_or_else(
        || listed_models_for_route(&route_config, identity),
        |roster| roster.model_ids(),
    );
    let default_model = route_config.default_model();
    if json {
        let image_roster = chatgpt_roster.as_ref().filter(|_| {
            identity.key.as_str() == ProviderKind::OpenaiCodex.as_str()
                && !route_config.provider_uses_custom_endpoint(identity)
        });
        let rows: Vec<_> = models
            .iter()
            .map(|id| {
                let metadata = chatgpt_roster
                    .as_ref()
                    .and_then(|roster| roster.models.iter().find(|model| model.id == *id));
                crate::client::AvailableModel {
                    id: id.clone(),
                    display_name: metadata.and_then(|model| model.display_name.clone()),
                    owned_by: None,
                    created: None,
                    context_window: metadata.and_then(|model| model.context_window),
                    effective_context_window_percent: None,
                    image_input: image_roster.and_then(|roster| roster.fresh_image_input(id)),
                    reasoning: metadata.and_then(|model| model.reasoning),
                    efforts: metadata
                        .map(|model| model.efforts.clone())
                        .unwrap_or_default(),
                }
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else {
        println!(
            "{}",
            tr(locale, MessageId::ModelsListHeader)
                .replace("{provider}", identity.key.as_str())
                .replace("{model}", &default_model)
        );
        let receipt = if identity.provider == ProviderKind::OpenaiCodex {
            codex_receipt(&route_config, identity)
        } else {
            roster_receipt(&route_config, identity, models.len())
        };
        let now_secs = codewhale_config::catalog::now_unix();
        let freshness =
            format_receipt_freshness_fields(receipt.fetched_at, receipt.observed_at, now_secs);
        println!(
            "source={}\tstatus={}\t{}",
            receipt.source,
            serde_json::to_string(&receipt.status)?,
            freshness,
        );
        if receipt.model_count == 0 {
            println!("{}", tr(locale, MessageId::ModelsSourceFallback));
        }
        for model in models {
            println!("{} {model}", if model == default_model { "*" } else { " " });
        }
        println!("{}", tr(locale, MessageId::ModelsListHint));
    }
    Ok(())
}
