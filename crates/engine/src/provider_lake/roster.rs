use super::{CatalogSnapshot, ProviderKind, push_unique_model};

pub(super) fn publish_opencode_go(snapshot: &CatalogSnapshot) {
    let mut is_opencode_go = super::provider_parse_memo();
    codewhale_config::publish_opencode_go_roster(
        snapshot
            .offerings
            .iter()
            .filter(|row| {
                is_opencode_go(&row.provider) && row.status.as_deref() != Some("deprecated")
            })
            .filter_map(|row| {
                let npm = row
                    .transport
                    .as_ref()
                    .and_then(|transport| transport.npm.as_deref())
                    .or(row.provider_npm.as_deref());
                let key = codewhale_config::opencode_go_endpoint_key_for_npm(npm)?;
                Some((row.wire_model_id.clone(), key))
            }),
    );
}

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

#[cfg(test)]
mod tests {
    use super::super::*;
    use codewhale_config::route::{LogicalModelRef, RouteRequest};

    #[test]
    fn published_go_models_need_no_app_update() {
        let _live = lock_live_snapshot();
        clear_live_snapshot();
        let provider = ProviderKind::OpencodeGo;
        let listing = codewhale_config::models_dev::ModelsDevCatalog::parse_json(
            r#"{"models":{},"providers":{"opencode-go":{"id":"opencode-go","name":"OpenCode Go","models":{
                "hy4-flash":{"id":"hy4-flash","name":"Hy4.1 flash","provider":{"npm":"@ai-sdk/openai-compatible"}},
                "claude-haiku-5-5":{"id":"claude-haiku-5-5","provider":{"npm":"@ai-sdk/anthropic"}},
                "gpt-6-luna":{"id":"gpt-6-luna","provider":{"npm":"@ai-sdk/openai"}},
                "gemini-4-argon":{"id":"gemini-4-argon","provider":{"npm":"@ai-sdk/google"}},
                "new-wire":{"id":"new-wire","provider":{"npm":"@ai-sdk/not-known"}},
                "hy3":{"id":"hy3","status":"deprecated","provider":{"npm":"@ai-sdk/openai-compatible"}}
            }}}}"#,
        )
        .unwrap();
        let validate = codewhale_runtime::config::validate_route;
        assert!(validate(provider, "hy4-flash").is_err());

        set_live_snapshot(
            CatalogSnapshot {
                offerings: codewhale_config::catalog::bundled_offerings_from_models_dev(&listing),
            },
            LiveSource::ModelsDev,
        );

        let base = provider.provider().default_base_url();
        assert_eq!(
            catalog_models_for_route(provider, "opencode-go", base),
            [
                "claude-haiku-5-5",
                "gemini-4-argon",
                "gpt-6-luna",
                "hy4-flash"
            ]
        );
        let catalog =
            runtime_catalog_resolver_for_identity(provider, None, base, CatalogStatus::Unknown);
        for (model, key) in [
            ("hy4-flash", "chat"),
            ("claude-haiku-5-5", "messages"),
            ("gpt-6-luna", "responses"),
            ("gemini-4-argon", "generate-content"),
        ] {
            let row = catalog_offering_for_model(provider, model).unwrap();
            assert_eq!(row.endpoint_key, key, "{model}");
            assert!(validate(provider, model).is_ok(), "{model}");
            let route = catalog
                .resolver
                .resolve(&RouteRequest {
                    explicit_provider: Some(provider),
                    model_selector: Some(LogicalModelRef::from(model)),
                    ..RouteRequest::default()
                })
                .unwrap_or_else(|error| panic!("{model}: {error}"));
            assert_eq!(route.wire_model_id().as_str(), model);
        }
        assert!(validate(provider, "new-wire").is_err());

        clear_live_snapshot();
        assert!(validate(provider, "hy4-flash").is_err());
    }
}
