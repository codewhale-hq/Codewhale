use crate::route_runtime::{ResolvedRuntimeRoute, resolve_concrete_route};
use codewhale_config::{ModelPolicy, ProviderKind};
use codewhale_runtime::config::{Config, ProviderIdentity};
use codewhale_runtime::config_persistence as persistence;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelPreference {
    Recommended,
    LatestFamily(String),
    Pinned(String),
    Legacy(String),
}

pub fn preference(config: &Config, identity: &ProviderIdentity) -> ModelPreference {
    let entry = config.provider_config_for(identity);
    let saved = entry.and_then(|e| e.model.clone());
    match entry.and_then(|e| e.model_policy) {
        Some(ModelPolicy::Recommended) => ModelPreference::Recommended,
        Some(ModelPolicy::LatestFamily) => ModelPreference::LatestFamily(
            entry
                .and_then(|e| e.model_family.clone())
                .unwrap_or_default(),
        ),
        Some(ModelPolicy::Pinned) => ModelPreference::Pinned(saved.unwrap_or_default()),
        None => saved
            .or_else(|| {
                config
                    .active_provider_identity()
                    .is_ok_and(|active| active == *identity)
                    .then(|| {
                        config
                            .default_text_model
                            .clone()
                            .or_else(|| config.legacy_model.clone())
                    })
                    .flatten()
            })
            .filter(|m| {
                !m.is_empty()
                    && (config.literal_auto_for(identity) || !m.eq_ignore_ascii_case("auto"))
            })
            .map_or(ModelPreference::Recommended, ModelPreference::Legacy),
    }
}

pub fn family_for(model: &str) -> String {
    let name = model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase();
    let words: Vec<_> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| {
            !word.is_empty()
                && word
                    .strip_prefix('v')
                    .unwrap_or(word)
                    .parse::<u64>()
                    .is_err()
        })
        .collect();
    for word in &words {
        if matches!(
            *word,
            "sonnet" | "haiku" | "opus" | "astra" | "terra" | "sol"
        ) {
            return (*word).to_owned();
        }
    }
    words.join("-")
}

fn version(model: &str) -> Vec<u64> {
    model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|v| v.parse().ok())
        .collect()
}

pub(crate) fn resolve_route(
    config: &Config,
    identity: &ProviderIdentity,
    choice: &ModelPreference,
) -> Result<ResolvedRuntimeRoute, String> {
    config.verify_provider_identity(identity)?;
    let mut scoped = config.clone();
    scoped.scope_to_provider_identity(identity)?;
    let provider = identity.provider;
    let key = identity.key.as_str();
    let base = scoped.active_route_base_url();
    let model = match choice {
        ModelPreference::Pinned(model) | ModelPreference::Legacy(model) => {
            if model.trim().is_empty() || model.chars().any(char::is_control) {
                return Err("Choose a specific model.".into());
            }
            return resolve_concrete_route(config, identity, Some(model));
        }
        ModelPreference::Recommended => {
            scoped.default_text_model = None;
            scoped.legacy_model = None;
            scoped
                .set_provider_model_override(identity, None)
                .map_err(|e| e.to_string())?;
            if provider == ProviderKind::OpenaiCodex {
                crate::codex_model_cache::model_roster_for(&scoped)
                    .model_ids()
                    .into_iter()
                    .next()
            } else {
                None
            }
        }
        ModelPreference::LatestFamily(family) => {
            let family = family.trim();
            if family.is_empty() {
                return Err("Choose a model family.".into());
            }
            let models = crate::provider_lake::configured_catalog_models_for_route(
                &scoped, provider, key, &base,
            );
            let best = models
                .into_iter()
                .filter_map(|id| {
                    let offering = crate::provider_lake::configured_catalog_offering_for_route(
                        &scoped, provider, key, &base, &id,
                    );
                    let declared = offering.as_ref().and_then(|o| o.family.as_deref());
                    if !declared.is_some_and(|f| f.eq_ignore_ascii_case(family))
                        && !family_for(&id).eq_ignore_ascii_case(family)
                    {
                        return None;
                    }
                    Some((offering.and_then(|o| o.release_date), version(&id), id))
                })
                .max()
                .ok_or_else(|| format!("No available {family} model for {key}."))?;
            Some(best.2)
        }
    };
    resolve_concrete_route(&scoped, identity, model.as_deref())
}

pub fn resolve_preference(
    config: &Config,
    identity: &ProviderIdentity,
    choice: &ModelPreference,
) -> Result<String, String> {
    resolve_route(config, identity, choice).map(|route| route.model)
}

pub fn save_preference(
    config: &mut Config,
    identity: &ProviderIdentity,
    choice: ModelPreference,
) -> Result<(), String> {
    let path = codewhale_runtime::config::home_config_path()
        .ok_or("Cannot resolve the user configuration.")?;
    let next = with_preference(config, identity, &choice)?;
    persist(&path, identity, &choice).map_err(|e| e.to_string())?;
    *config = next;
    Ok(())
}

pub(crate) fn with_preference(
    config: &Config,
    identity: &ProviderIdentity,
    choice: &ModelPreference,
) -> Result<Config, String> {
    let mut next = config.clone();
    let entry = next
        .provider_config_for_mut(identity)
        .map_err(|e| e.to_string())?;
    let (policy, family, model) = fields(choice)?;
    entry.model_policy = Some(policy);
    entry.model_family = family.map(str::to_owned);
    entry.model = model.map(str::to_owned);
    Ok(next)
}

fn fields(choice: &ModelPreference) -> Result<(ModelPolicy, Option<&str>, Option<&str>), String> {
    let valid = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
    match choice {
        ModelPreference::Pinned(id) if valid(id) => Ok((ModelPolicy::Pinned, None, Some(id))),
        ModelPreference::LatestFamily(name) if valid(name) => {
            Ok((ModelPolicy::LatestFamily, Some(name), None))
        }
        ModelPreference::Recommended => Ok((ModelPolicy::Recommended, None, None)),
        _ => Err("Choose a valid model preference.".into()),
    }
}

pub fn persist(
    path: &std::path::Path,
    identity: &ProviderIdentity,
    choice: &ModelPreference,
) -> anyhow::Result<codewhale_config::ConfigDocumentUndo> {
    let ((), undo) =
        codewhale_config::mutate_config_document_undoable_with_migration(path, |doc, moved| {
            persistence::migrate_legacy_route_preferences(path, doc)?;
            let mut config =
                codewhale_runtime::config::parse_config_after_locked_migration_diagnosed(
                    "Could not parse destination route",
                    &doc.to_string(),
                    moved,
                )?;
            codewhale_plugins::providers::apply_startup_providers(&mut config)?;
            config
                .verify_provider_identity(identity)
                .map_err(anyhow::Error::msg)?;
            write_choice(doc, identity, choice)?;
            persistence::set_document_value(
                doc,
                &["provider"],
                identity.persisted_id().unwrap_or(identity.key.as_str()),
            )?;
            crate::route_preferences::reconcile_root_model_aliases(doc, &config, identity)
        })?;
    Ok(undo)
}

pub(crate) fn write_choice(
    doc: &mut toml_edit::DocumentMut,
    identity: &ProviderIdentity,
    choice: &ModelPreference,
) -> anyhow::Result<()> {
    let key = identity.config_table_key()?;
    let (policy, family, model) = fields(choice).map_err(anyhow::Error::msg)?;
    let mode = match policy {
        ModelPolicy::Recommended => "recommended",
        ModelPolicy::Pinned => "pinned",
        ModelPolicy::LatestFamily => "latest_family",
    };
    persistence::set_document_value(doc, &["providers", key, "model_policy"], mode)?;
    for (leaf, value) in [("model_family", family), ("model", model)] {
        let slot = ["providers", key, leaf];
        if let Some(value) = value {
            persistence::set_document_value(doc, &slot, value)?;
        } else {
            persistence::unset_document_value(doc, &slot)?;
        }
    }
    Ok(())
}

use codewhale_account_cli::settings_sync::PortablePreference;

impl From<PortablePreference> for ModelPreference {
    fn from(value: PortablePreference) -> Self {
        match value {
            PortablePreference::Recommended => Self::Recommended,
            PortablePreference::LatestFamily { model_family } => Self::LatestFamily(model_family),
            PortablePreference::Pinned { model } => Self::Pinned(model),
        }
    }
}

impl ModelPreference {
    pub fn portable(&self) -> Option<PortablePreference> {
        Some(match self {
            Self::Legacy(_) => return None,
            Self::Recommended => PortablePreference::Recommended,
            Self::LatestFamily(family) => PortablePreference::LatestFamily {
                model_family: family.clone(),
            },
            Self::Pinned(id) => PortablePreference::Pinned { model: id.clone() },
        })
    }
}
