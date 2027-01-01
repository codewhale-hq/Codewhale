use super::{ProviderKind, push_unique_model};

pub(crate) fn authoritative_models(
    provider: ProviderKind,
    base_url: &str,
    cached: Option<&codewhale_config::catalog::CachedProviderCatalog>,
) -> Option<Vec<String>> {
    let entry = cached.filter(|entry| {
        entry.fetched_at > 0
            && crate::provider_catalog_live::cached_roster_is_authoritative(
                provider, base_url, entry,
            )
    })?;
    let mut models = Vec::with_capacity(entry.offerings.len());
    for row in &entry.offerings {
        if provider == ProviderKind::OpencodeGo
            && row.model_type.is_some()
            && (row.model_type.as_deref() != Some("chat") || row.endpoint_key == "unproven")
        {
            continue;
        }
        push_unique_model(&mut models, &row.wire_model_id);
    }
    Some(models)
}
