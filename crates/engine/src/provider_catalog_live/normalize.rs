use super::*;

pub(super) fn normalize_provider_catalog_offerings(
    kind: ProviderKind,
    fingerprint: &str,
    offerings: &mut Vec<codewhale_config::catalog::CatalogOffering>,
) {
    if kind == ProviderKind::Openrouter
        && fingerprint
            == base_url_fingerprint(
                codewhale_config::descriptors::defaults::DEFAULT_OPENROUTER_BASE_URL,
            )
    {
        for row in offerings {
            if row.provider != kind.as_str()
                || row.wire_model_id != "deepseek/deepseek-v4.1-flash-1214"
            {
                continue;
            }
            if row.cost_source.is_none() {
                row.cost = Some(Default::default());
            }
            if row
                .limit
                .as_ref()
                .is_some_and(|limit| limit.output == Some(4096))
            {
                row.limit = None;
            }
        }
        return;
    }
    if kind != ProviderKind::Google
        || !codewhale_config::provider_published_pricing_base_urls(kind)
            .iter()
            .any(|url| base_url_fingerprint(url) == fingerprint)
    {
        return;
    }
    let mut seen = std::collections::HashSet::with_capacity(offerings.len());
    offerings.retain_mut(|row| {
        if let Some(bare) = normalize_google_wire_model_id(&row.wire_model_id) {
            row.wire_model_id = bare.to_string();
        }
        seen.insert(row.wire_model_id.clone())
    });
}
