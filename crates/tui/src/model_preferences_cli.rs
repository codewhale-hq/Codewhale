use super::{Config, ModelsArgs};
use anyhow::{Result, bail};
use codewhale_engine::model_preference::{
    ModelPreference, persist, preference, resolve_preference,
};

pub(super) fn run(config: &Config, args: ModelsArgs) -> Result<()> {
    let identity = match args.provider.as_deref() {
        Some(key) => config.resolve_provider_selection_identity(key),
        None => config.active_provider_identity(),
    }
    .map_err(anyhow::Error::msg)?;
    let path = codewhale_runtime::config_persistence::config_toml_path(
        config.loaded_config_path.as_deref(),
    )?;
    let action = args.preference.as_deref();
    let mut choice = match (action, args.family, args.pin) {
        (Some("show"), None, None) => {
            let store = codewhale_config::ConfigStore::load(Some(path.clone()))?;
            let saved = codewhale_engine::route_preferences::saved_config(&store)?;
            preference(&saved, &identity)
        }
        (Some("recommended"), None, None) => ModelPreference::Recommended,
        (Some("pinned"), None, Some(model)) => ModelPreference::Pinned(model),
        (Some("latest_family"), Some(family), None) => ModelPreference::LatestFamily(family),
        _ => bail!(
            "Choose --preference show, recommended, latest_family --family NAME or pinned --pin MODEL."
        ),
    };
    codewhale_engine::models_dev_live::maybe_load_persisted_cache();
    codewhale_engine::provider_catalog_live::maybe_load_persisted_cache_for_config(config);
    let resolved = resolve_preference(config, &identity, &choice);
    if action != Some("show") {
        let id = resolved.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
        if let ModelPreference::Pinned(raw) = &mut choice {
            if raw.trim().eq_ignore_ascii_case("auto") && !config.literal_auto_for(&identity) {
                bail!("Choose an exact model ID or use --preference recommended.");
            }
            raw.clone_from(id);
        }
        persist(&path, &identity, &choice)?;
    }
    let provider = identity.key.as_str();
    if args.json {
        let legacy = match &choice {
            ModelPreference::Legacy(model) => Some(model),
            _ => None,
        };
        println!(
            "{}",
            serde_json::json!({"provider":provider,"model_preference":choice.portable(),"legacy_model":legacy,"resolved_model":resolved.ok()})
        );
    } else {
        let label = match &choice {
            ModelPreference::Recommended => "Recommended".into(),
            ModelPreference::LatestFamily(name) => format!("Latest in {name}"),
            ModelPreference::Pinned(model) => format!("Specific model {model}"),
            ModelPreference::Legacy(model) => format!("Existing setting {model}"),
        };
        let resolved = resolved.unwrap_or_else(|error| format!("Unavailable ({error})"));
        println!(
            "{}",
            codewhale_runtime::safe_label::safe_error_text(&format!(
                "{provider} · {label} → {resolved}"
            ))
        );
    }
    Ok(())
}
