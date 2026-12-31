use codewhale_runtime::config::{
    Config, SearchProviderOption, SearchSetupEntry, read_persisted_search_choice,
};
use codewhale_runtime::config_persistence::config_toml_path;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub(super) struct SearchDiscovery {
    saved_search_provider: Option<String>,
    search_setup_catalog: Vec<SearchSetupEntry>,
    search_provider: String,
    search_provider_source: String,
    search_third_party: String,
    search_third_party_source: String,
    search_providers: Vec<SearchProviderOption>,
    saved_image_search_provider: Option<String>,
    image_search_provider: Option<String>,
    image_search_setup_catalog: Vec<SearchSetupEntry>,
}

impl SearchDiscovery {
    pub(super) fn read(config: &Config, path: Option<&Path>) -> Self {
        let search_third_party = config.live_search_third_party_resolution(path);
        let saved_choice = config_toml_path(path)
            .ok()
            .and_then(|path| read_persisted_search_choice(&path).ok());
        let mut current;
        let config = if !config.saved_search_provider_is_outranked()
            && let Some(choice) = saved_choice
        {
            current = config.clone();
            current.select_search_provider(choice.provider);
            &current
        } else {
            config
        };
        let search_provider = config.search_provider_resolution();
        let image_search_setup_catalog = config.image_search_setup_catalog();
        let known = |id: &str| {
            image_search_setup_catalog
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.id.clone())
        };
        let saved = Config::read_image_provider(config.loaded_config_path.as_deref().or(path));
        let saved_image_search_provider = saved
            .as_ref()
            .ok()
            .and_then(Option::as_deref)
            .and_then(known);
        let effective = if config.search_layer_outranks_document {
            Ok(config.live_image_search_provider())
        } else {
            saved
        };
        let image_search_provider = effective
            .ok()
            .and_then(|id| known(id.as_deref().unwrap_or("duckduckgo_images")));

        Self {
            saved_search_provider: saved_choice
                .and_then(|choice| choice.provider)
                .map(|provider| provider.as_str().to_string()),
            search_setup_catalog: config.search_setup_catalog(),
            search_provider: search_provider.provider.as_str().to_string(),
            search_provider_source: search_provider.source.as_str().to_string(),
            search_third_party: search_third_party.value.as_str().to_string(),
            search_third_party_source: search_third_party.source.as_str().to_string(),
            search_providers: config.search_provider_options(),
            saved_image_search_provider,
            image_search_provider,
            image_search_setup_catalog: image_search_setup_catalog.into(),
        }
    }
}
