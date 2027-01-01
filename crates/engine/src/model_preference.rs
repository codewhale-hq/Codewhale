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
    if saved.is_none()
        && config.provider.is_none()
        && config.legacy_model.is_none()
        && config.default_text_model.as_deref()
            == Some(codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL)
        && entry.is_none_or(|e| e.model_policy.is_none())
    {
        return ModelPreference::Recommended;
    }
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

pub fn try_launch_model(config: &Config) -> Result<String, String> {
    if let Ok(identity) = config.active_provider_identity()
        && uses_policy(config, &identity)
    {
        return resolve_preference(config, &identity, &preference(config, &identity));
    }
    Ok(config.default_model())
}

pub fn preference_path(selected: Option<&std::path::Path>) -> anyhow::Result<std::path::PathBuf> {
    let path = persistence::config_toml_path(selected)?;
    if codewhale_config::config_path_is_workspace_scoped(&path) {
        return codewhale_runtime::config::home_config_path()
            .ok_or_else(|| anyhow::anyhow!("Cannot resolve the user configuration."));
    }
    Ok(path)
}

pub fn new_session_route(
    config: &Config,
    identity: &ProviderIdentity,
) -> Result<Option<ResolvedRuntimeRoute>, String> {
    if config.environment_model_applied || config.project_model.is_some() {
        return Ok(None);
    }
    let path =
        preference_path(config.loaded_config_path.as_deref()).map_err(|error| error.to_string())?;
    let saved = codewhale_config::ConfigStore::load(Some(path))
        .and_then(|store| crate::route_preferences::saved_config(&store))
        .map_err(|e| e.to_string())?;
    if !uses_policy(&saved, identity) {
        return Ok(None);
    }
    resolve_route(config, identity, &preference(&saved, identity)).map(Some)
}

pub fn launch_model(config: &Config) -> String {
    if let Ok(identity) = config.active_provider_identity()
        && uses_policy(config, &identity)
    {
        return crate::model_inventory::provider_default_model(config, &identity);
    }
    config.default_model()
}

pub fn uses_policy(config: &Config, identity: &ProviderIdentity) -> bool {
    config
        .provider_config_for(identity)
        .is_some_and(|entry| entry.model_policy.is_some())
        && !((config.environment_model_applied || config.project_model.is_some())
            && config
                .active_provider_identity()
                .is_ok_and(|active| active == *identity))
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

pub fn selection_family(model: &str, declared: Option<&str>) -> String {
    let inferred = family_for(model);
    if matches!(
        inferred.as_str(),
        "sonnet" | "haiku" | "opus" | "astra" | "terra" | "sol"
    ) {
        return inferred;
    }
    declared
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or(inferred, str::to_owned)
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
                    if !selection_family(&id, declared).eq_ignore_ascii_case(family) {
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
    let path =
        preference_path(config.loaded_config_path.as_deref()).map_err(|error| error.to_string())?;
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
    next.scope_to_provider_identity(identity)?;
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
    persist_choice(path, identity, Some(choice))
}

pub fn persist_recommended_if_unset(
    path: &std::path::Path,
    identity: &ProviderIdentity,
) -> anyhow::Result<()> {
    persist_choice(path, identity, None).map(|_| ())
}

fn persist_choice(
    path: &std::path::Path,
    identity: &ProviderIdentity,
    choice: Option<&ModelPreference>,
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
            if let Some(choice) = choice {
                write_choice(doc, identity, choice)?;
            } else if preference(&config, identity) == ModelPreference::Recommended {
                write_choice(doc, identity, &ModelPreference::Recommended)?;
            }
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
            PortablePreference::Recommended {} => Self::Recommended,
            PortablePreference::LatestFamily { model_family } => Self::LatestFamily(model_family),
            PortablePreference::Pinned { model } => Self::Pinned(model),
        }
    }
}

impl ModelPreference {
    pub fn portable(&self) -> Option<PortablePreference> {
        Some(match self {
            Self::Legacy(_) => return None,
            Self::Recommended => PortablePreference::Recommended {},
            Self::LatestFamily(family) => PortablePreference::LatestFamily {
                model_family: family.clone(),
            },
            Self::Pinned(id) => PortablePreference::Pinned { model: id.clone() },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SealedHome;

    #[test]
    fn selected_document_owns_model_saves_and_new_sessions() {
        let home = SealedHome::new();
        let global = home.codewhale_home().join("config.toml");
        let body = "provider = 'deepseek'\n[providers.deepseek]\nmodel_policy = 'pinned'\nmodel = 'deepseek-flash'\n";
        std::fs::write(&global, body).unwrap();
        let selected = home.codewhale_home().join("alternate.toml");
        let mut config =
            codewhale_runtime::config::parse_config_base("provider = 'deepseek'").unwrap();
        config.loaded_config_path = Some(selected.clone());
        let identity = config
            .builtin_provider_identity(ProviderKind::Deepseek)
            .unwrap();
        let pin = ModelPreference::Pinned("deepseek-v4-pro".into());
        save_preference(&mut config, &identity, pin.clone()).unwrap();
        assert_eq!(std::fs::read_to_string(&global).unwrap(), body);
        let store = codewhale_config::ConfigStore::load(Some(selected)).unwrap();
        let saved = crate::route_preferences::saved_config(&store).unwrap();
        assert_eq!(preference(&saved, &identity), pin);
        assert_eq!(try_launch_model(&saved).unwrap(), "deepseek-v4-pro");
        assert_eq!(
            new_session_route(&config, &identity)
                .unwrap()
                .unwrap()
                .model,
            "deepseek-v4-pro"
        );
        config.project_model = Some("deepseek-flash".into());
        assert!(new_session_route(&config, &identity).unwrap().is_none());
        config.project_model = None;
        config.environment_model_applied = true;
        assert!(new_session_route(&config, &identity).unwrap().is_none());
    }

    #[test]
    fn a_workspace_config_cannot_become_the_startup_model_document() {
        let home = SealedHome::new();
        let repo = home.codewhale_home().join("project");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let project = repo.join(".codewhale/config.toml");
        assert_eq!(
            preference_path(Some(&project)).unwrap(),
            home.codewhale_home().join("config.toml")
        );
        assert!(!project.exists());
    }

    #[test]
    fn recommended_tracks_the_account_and_only_new_sessions_follow_it() {
        let home = SealedHome::new();
        let canonical = home.codewhale_home().canonicalize().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &canonical);
        let mut config = Config::default();
        codewhale_runtime::oauth::install_test_chatgpt_registration(&mut config).unwrap();
        let identity = config
            .builtin_provider_identity(ProviderKind::OpenaiCodex)
            .unwrap();
        let install = |ids: &[&str]| {
            codewhale_runtime::codex_model_roster::install_test_chatgpt_roster(&config, ids)
                .unwrap();
        };
        install(&["gpt-6.2-astra", "gpt-5.6-terra"]);
        let mut active = config.clone();
        save_preference(&mut active, &identity, ModelPreference::Recommended).unwrap();
        assert_eq!(try_launch_model(&active).unwrap(), "gpt-6.2-astra");
        install(&["gpt-6.3-astra", "gpt-6.2-astra", "gpt-5.6-terra"]);
        assert_eq!(
            new_session_route(&active, &identity)
                .unwrap()
                .as_ref()
                .map(|route| route.model.as_str()),
            Some("gpt-6.3-astra")
        );
        let resumed = crate::route_runtime::resolve_runtime_route_for_identity(
            &active,
            &identity,
            Some("gpt-6.2-astra"),
        )
        .unwrap();
        assert_eq!(resumed.model, "gpt-6.2-astra");
        assert_eq!(
            resolve_preference(
                &active,
                &identity,
                &ModelPreference::LatestFamily("terra".into())
            )
            .unwrap(),
            "gpt-5.6-terra"
        );
        assert!(
            resolve_preference(
                &active,
                &identity,
                &ModelPreference::LatestFamily("missing".into())
            )
            .is_err()
        );
        assert!(
            active
                .provider_config_for(&identity)
                .unwrap()
                .model
                .is_none()
        );
    }

    #[test]
    fn maker_metadata_does_not_mix_model_families() {
        assert_eq!(
            selection_family("claude-sonnet-4-6", Some("Anthropic")),
            "sonnet"
        );
        assert_eq!(
            selection_family("claude-opus-4-8", Some("Anthropic")),
            "opus"
        );
        assert_eq!(
            selection_family("custom/brand-v3", Some("preview")),
            "preview"
        );
    }

    #[test]
    fn ambiguous_models_stay_local_until_the_user_chooses() {
        let home = SealedHome::new();
        let path = home.codewhale_home().join("config.toml");
        let body =
            "# preserve\nprovider = 'deepseek'\n[providers.deepseek]\nmodel = 'deepseek-v4-pro'\n";
        std::fs::write(&path, body).unwrap();
        let mut config = codewhale_runtime::config::parse_config_base(body).unwrap();
        let identity = config.active_provider_identity().unwrap();
        let original = preference(&config, &identity);
        assert_eq!(original, ModelPreference::Legacy("deepseek-v4-pro".into()));
        assert_eq!(original.portable(), None);
        assert!(new_session_route(&config, &identity).unwrap().is_none());
        for choice in [
            ModelPreference::LatestFamily("deepseek-pro".into()),
            ModelPreference::Pinned("deepseek-v4-pro".into()),
            ModelPreference::Recommended,
        ] {
            save_preference(&mut config, &identity, choice.clone()).unwrap();
            let doc = std::fs::read_to_string(&path).unwrap();
            assert!(doc.contains("# preserve"));
            let saved = codewhale_runtime::config::parse_config_base(&doc).unwrap();
            assert_eq!(preference(&saved, &identity), choice);
            assert_eq!(
                doc.contains("model_family"),
                matches!(choice, ModelPreference::LatestFamily(_))
            );
            assert_eq!(
                doc.contains("deepseek-v4-pro"),
                matches!(choice, ModelPreference::Pinned(_))
            );
        }
    }
}
