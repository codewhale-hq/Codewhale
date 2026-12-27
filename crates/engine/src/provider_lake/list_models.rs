use super::*;
use crate::install_info::{InstallCatalog, ModelFacts, ModelInfo, ensure_model_list};

pub async fn run_models(
    config: &Config,
    update: bool,
    selected: Option<&str>,
    search: Option<&str>,
    json: bool,
) -> anyhow::Result<()> {
    if let Some(search) = search {
        return search_models(config, search, selected, json).await;
    }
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
                source: if status.source_label
                    == codewhale_config::models_dev::CODEWHALE_MODELS_CATALOG_URL
                {
                    "codewhale.net"
                } else {
                    "models.dev"
                },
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
                error: result.err().map(|error| error.code()),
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
        let base_url = route_config.active_route_base_url();
        let rows = models
            .iter()
            .map(|id| {
                let metadata = chatgpt_roster
                    .as_ref()
                    .and_then(|roster| roster.models.iter().find(|model| model.id == *id));
                let facts = configured_catalog_offering_for_route(
                    &route_config,
                    identity.provider,
                    identity.key.as_str(),
                    &base_url,
                    id,
                )
                .map(|offering| ModelFacts::from_offering(&offering))
                .unwrap_or_default();
                let row = crate::client::AvailableModel {
                    id: id.clone(),
                    display_name: metadata.and_then(|model| model.display_name.clone()),
                    owned_by: None,
                    created: None,
                    context_window: metadata.and_then(|model| model.context_window),
                    effective_context_window_percent: None,
                    image_input: image_roster.and_then(|roster| roster.image_input(id)),
                    reasoning: metadata.and_then(|model| model.reasoning),
                    efforts: metadata
                        .map(|model| model.efforts.clone())
                        .unwrap_or_default(),
                };
                let mut row = serde_json::to_value(row)?;
                if row.get("context_window").is_none() {
                    row["context_window"] = serde_json::json!(facts.context_window);
                }
                row["max_output_tokens"] = serde_json::json!(facts.max_output_tokens);
                row["price"] = serde_json::json!(facts.price);
                row["tool_support"] = serde_json::json!(facts.tool_support);
                Ok(row)
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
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

async fn search_models(
    config: &Config,
    query: &str,
    provider: Option<&str>,
    json: bool,
) -> anyhow::Result<()> {
    let rows = searched_model_rows(config, query, provider).await;
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    for row in &rows {
        println!("{}", search_line(row));
    }
    Ok(())
}

pub(crate) async fn searched_model_rows(
    config: &Config,
    query: &str,
    provider: Option<&str>,
) -> Vec<ModelInfo> {
    ensure_model_list(config).await;
    InstallCatalog::load(config)
        .search(config, query, provider, 0, None)
        .models
}

fn search_line(row: &ModelInfo) -> String {
    let count = |value: Option<u64>| value.map_or_else(|| "?".to_string(), |n| n.to_string());
    let price = row.facts.price.as_ref().map_or_else(
        || "?".to_string(),
        |price| {
            let rate =
                |value: Option<f64>| value.map_or_else(|| "?".to_string(), |n| n.to_string());
            format!(
                "{}/{} {}/M",
                rate(price.input_per_million),
                rate(price.output_per_million),
                price.currency
            )
        },
    );
    let tools = match row.facts.tool_support {
        Some(true) => "yes",
        Some(false) => "no",
        None => "?",
    };
    format!(
        "{}\tprice={price}\tcontext={}\toutput={}\ttools={tools}\troutable={}\t{}",
        row.id,
        count(row.facts.context_window),
        count(row.facts.max_output_tokens),
        if row.routable { "yes" } else { "no" },
        row.route_status,
    )
}
