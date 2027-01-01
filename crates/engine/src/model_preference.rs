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
    unset_launch_model(config)
}

fn unset_launch_model(config: &Config) -> Result<String, String> {
    let saved = config.default_model();
    let Ok(identity) = config.active_provider_identity() else {
        return Ok(saved);
    };
    implicit_change(config, &identity).unwrap_or(Ok(saved))
}

pub(crate) fn implicit_change(
    config: &Config,
    identity: &ProviderIdentity,
) -> Option<Result<String, String>> {
    if config.environment_model_applied
        || config.project_model.is_some()
        || (config.active_provider_identity().as_ref().ok() == Some(identity)
            && config.default_model().eq_ignore_ascii_case("auto"))
        || preference(config, identity) != ModelPreference::Recommended
    {
        return None;
    }
    match default_listing(config, identity) {
        DefaultListing::Usable => None,
        DefaultListing::Replaced(model) => Some(Ok(model)),
        DefaultListing::Gone(model) => Some(Err(gone_message(identity, &model))),
    }
}

pub fn unavailable_launch_recommendation(config: &Config) -> Option<String> {
    let identity = config.active_provider_identity().ok()?;
    if preference(config, &identity) != ModelPreference::Recommended
        || try_launch_model(config).is_ok()
    {
        return None;
    }
    unavailable_recommendation(config, &identity)
}

pub fn unavailable_recommendation(config: &Config, identity: &ProviderIdentity) -> Option<String> {
    match default_listing(config, identity) {
        DefaultListing::Gone(model) => Some(model),
        _ => None,
    }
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
    let choice = preference(&saved, identity);
    if !uses_policy(&saved, identity) {
        let Some(model) = implicit_change(&saved, identity) else {
            return Ok(None);
        };
        return resolve_concrete_route(config, identity, Some(&model?)).map(Some);
    }
    resolve_route(config, identity, &choice).map(Some)
}

pub fn launch_model(config: &Config) -> String {
    if let Ok(identity) = config.active_provider_identity()
        && uses_policy(config, &identity)
    {
        return crate::model_inventory::provider_default_model(config, &identity);
    }
    unset_launch_model(config).unwrap_or_default()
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

fn newest_listed(
    config: &Config,
    identity: &ProviderIdentity,
    base: &str,
    models: Vec<String>,
    wanted: impl Fn(&str, Option<&str>) -> bool,
) -> Option<String> {
    let (provider, key) = (identity.provider, identity.key.as_str());
    let found: Vec<_> = models
        .into_iter()
        .filter_map(|id| {
            let offering = crate::provider_lake::configured_catalog_offering_for_route(
                config, provider, key, base, &id,
            );
            let declared = offering.as_ref().and_then(|o| o.family.as_deref());
            wanted(&id, declared).then(|| (offering.and_then(|o| o.release_date), version(&id), id))
        })
        .collect();
    let all_dated = found.iter().all(|(date, ..)| date.is_some());
    found
        .into_iter()
        .max_by(|a, b| {
            let newer = if all_dated {
                a.0.cmp(&b.0)
            } else {
                std::cmp::Ordering::Equal
            };
            newer.then_with(|| (&a.1, &a.2).cmp(&(&b.1, &b.2)))
        })
        .map(|(_, _, id)| id)
}

enum DefaultListing {
    Usable,
    Replaced(String),
    Gone(String),
}

fn provider_listing(identity: &ProviderIdentity, base: &str) -> Option<Vec<String>> {
    let (provider, key) = (identity.provider, identity.key.as_str());
    if provider == ProviderKind::OpenaiCodex {
        return None;
    }
    let cached = crate::provider_catalog_live::cached_entry_for_route(provider, key, base)
        .ok()
        .flatten();
    crate::provider_lake::authoritative_models(provider, base, cached.as_ref())
}

fn default_scope(config: &Config, identity: &ProviderIdentity) -> Result<Config, String> {
    config.verify_provider_identity(identity)?;
    let mut scoped = config.clone();
    scoped.scope_to_provider_identity(identity)?;
    scoped.default_text_model = None;
    scoped.legacy_model = None;
    scoped
        .set_provider_model_override(identity, None)
        .map_err(|e| e.to_string())?;
    Ok(scoped)
}

fn default_listing(config: &Config, identity: &ProviderIdentity) -> DefaultListing {
    let Ok(scoped) = default_scope(config, identity) else {
        return DefaultListing::Usable;
    };
    let base = scoped.active_route_base_url();
    let Some(listed) = provider_listing(identity, &base) else {
        return DefaultListing::Usable;
    };
    let Ok(route) = resolve_concrete_route(&scoped, identity, None) else {
        return DefaultListing::Usable;
    };
    let default = route.model;
    if listed.contains(&default) {
        return DefaultListing::Usable;
    }
    let family = family_for(&default);
    let namespace = |id: &str| id.rsplit_once('/').map(|(owner, _)| owner.to_owned());
    newest_listed(&scoped, identity, &base, listed, |id, _| {
        family_for(id) == family && namespace(id) == namespace(&default)
    })
    .map_or(DefaultListing::Gone(default), DefaultListing::Replaced)
}

fn gone_message(identity: &ProviderIdentity, model: &str) -> String {
    let key = identity.key.as_str();
    format!(
        "{model} is no longer listed for {key}. Choose another model with /model or `codewhale models --provider {key} --preference pinned --pin MODEL`."
    )
}

fn version(model: &str) -> Vec<u64> {
    model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .split(|c: char| !c.is_ascii_digit())
        .filter(|digits| digits.len() < 6)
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
            scoped = default_scope(config, identity)?;
            if identity.provider == ProviderKind::OpenaiCodex {
                crate::codex_model_cache::model_roster_for(&scoped)
                    .model_ids()
                    .into_iter()
                    .next()
            } else {
                match default_listing(config, identity) {
                    DefaultListing::Usable => None,
                    DefaultListing::Replaced(model) => Some(model),
                    DefaultListing::Gone(model) => return Err(gone_message(identity, &model)),
                }
            }
        }
        ModelPreference::LatestFamily(family) => {
            let family = family.trim();
            if family.is_empty() {
                return Err("Choose a model family.".into());
            }
            let listed = provider_listing(identity, &base).unwrap_or_else(|| {
                crate::provider_lake::configured_catalog_models_for_route(
                    &scoped,
                    identity.provider,
                    key,
                    &base,
                )
            });
            let best = newest_listed(&scoped, identity, &base, listed, |id, declared| {
                selection_family(id, declared).eq_ignore_ascii_case(family)
            })
            .ok_or_else(|| format!("No available {family} model for {key}."))?;
            Some(best)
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

pub fn persist_live_route(
    path: &std::path::Path,
    identity: &ProviderIdentity,
    model: &str,
    automatic: bool,
) -> anyhow::Result<Option<String>> {
    let (followed, _) = persist_resolved(path, identity, |saved| {
        let choice = preference(saved, identity);
        match &choice {
            ModelPreference::Recommended | ModelPreference::LatestFamily(_) => {
                let now = resolve_preference(saved, identity, &choice);
                if automatic || now.as_ref().is_ok_and(|id| id == model) {
                    return Ok((Some(choice), Some(now.map_err(anyhow::Error::msg)?)));
                }
            }
            ModelPreference::Pinned(saved) | ModelPreference::Legacy(saved) if automatic => {
                anyhow::ensure!(
                    saved == model,
                    "The saved model changed. Select the provider again."
                );
                return Ok((None, None));
            }
            _ => {}
        }
        Ok((Some(ModelPreference::Pinned(model.to_owned())), None))
    })?;
    Ok(followed)
}

fn persist_choice(
    path: &std::path::Path,
    identity: &ProviderIdentity,
    choice: Option<&ModelPreference>,
) -> anyhow::Result<codewhale_config::ConfigDocumentUndo> {
    let ((), undo) = persist_resolved(path, identity, |config| {
        let choice = choice.cloned().or_else(|| {
            (preference(config, identity) == ModelPreference::Recommended)
                .then_some(ModelPreference::Recommended)
        });
        Ok((choice, ()))
    })?;
    Ok(undo)
}

fn persist_resolved<T>(
    path: &std::path::Path,
    identity: &ProviderIdentity,
    choose: impl FnOnce(&Config) -> anyhow::Result<(Option<ModelPreference>, T)>,
) -> anyhow::Result<(T, codewhale_config::ConfigDocumentUndo)> {
    codewhale_config::mutate_config_document_undoable_with_migration(path, |doc, moved| {
        persistence::migrate_legacy_route_preferences(path, doc)?;
        let mut config = codewhale_runtime::config::parse_config_after_locked_migration_diagnosed(
            "Could not parse destination route",
            &doc.to_string(),
            moved,
        )?;
        codewhale_plugins::providers::apply_startup_providers(&mut config)?;
        config
            .verify_provider_identity(identity)
            .map_err(anyhow::Error::msg)?;
        let (choice, value) = choose(&config)?;
        if let Some(choice) = choice {
            write_choice(doc, identity, &choice)?;
        }
        persistence::set_document_value(
            doc,
            &["provider"],
            identity.persisted_id().unwrap_or(identity.key.as_str()),
        )?;
        crate::route_preferences::reconcile_root_model_aliases(doc, &config, identity)?;
        Ok(value)
    })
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

    fn list_deepseek(base: &str, ids: &[&str]) {
        use codewhale_config::catalog as cat;
        crate::provider_catalog_live::record_success(cat::ProviderCatalogDelta {
            provider: "deepseek".into(),
            base_url_fingerprint: cat::base_url_fingerprint(base),
            fetched_at: cat::now_unix(),
            offerings: ids
                .iter()
                .map(|id| cat::CatalogOffering {
                    provider: "deepseek".into(),
                    wire_model_id: (*id).into(),
                    endpoint_key: "chat".into(),
                    ..Default::default()
                })
                .collect(),
        });
    }

    #[test]
    fn recommended_and_followed_models_stay_inside_the_provider_listing() {
        let _home = SealedHome::new();
        let _live = crate::provider_lake::lock_live_snapshot();
        crate::provider_catalog_live::reset_cache_for_test();
        let base = "http://127.0.0.1:9/ds";
        let config = codewhale_runtime::config::parse_config_base(&format!(
            "provider = 'deepseek'\n[providers.deepseek]\nbase_url = '{base}'\nmodel_policy = 'recommended'\n"
        ))
        .unwrap();
        let identity = config.active_provider_identity().unwrap();
        let now = |choice: &ModelPreference| resolve_preference(&config, &identity, choice);
        let default = now(&ModelPreference::Recommended).unwrap();
        let family = family_for(&default);
        assert_eq!(family, "deepseek-flash");
        let base = config.base_url_for_route(&identity);
        list_deepseek(&base, &["deepseek-v9.1-pro", &default]);
        assert_eq!(now(&ModelPreference::Recommended).unwrap(), default);
        list_deepseek(
            &base,
            &[
                "deepseek-v4-flash",
                "deepseek-v9.1-flash",
                "deepseek-v4-pro",
                "deepseek-v9.1-pro",
            ],
        );
        assert_eq!(
            now(&ModelPreference::Recommended).unwrap(),
            "deepseek-v9.1-flash"
        );
        assert_eq!(try_launch_model(&config).unwrap(), "deepseek-v9.1-flash");
        assert_eq!(
            now(&ModelPreference::LatestFamily("deepseek-pro".into())).unwrap(),
            "deepseek-v9.1-pro"
        );
        let pin = ModelPreference::Pinned("deepseek-v4-pro".into());
        assert_eq!(now(&pin).unwrap(), "deepseek-v4-pro");
        let unset = |model: &str| {
            codewhale_runtime::config::parse_config_base(&format!(
                "provider = 'deepseek'\n[providers.deepseek]\nbase_url = 'http://127.0.0.1:9/ds'\n{model}"
            ))
            .unwrap()
        };
        assert_eq!(launch_model(&unset("")), "deepseek-v9.1-flash");
        assert_eq!(try_launch_model(&unset("")).unwrap(), "deepseek-v9.1-flash");
        assert_eq!(
            launch_model(&unset("model = 'deepseek-v4-pro'")),
            "deepseek-v4-pro"
        );
        let mut with_local = config.clone();
        with_local.custom_models = Some(
            serde_json::from_value(serde_json::json!([
                {"provider": "deepseek", "base_url": base, "id": "deepseek-v99-flash"},
                {"provider": "deepseek", "base_url": base, "id": default},
            ]))
            .unwrap(),
        );
        for choice in [
            ModelPreference::Recommended,
            ModelPreference::LatestFamily("deepseek-flash".into()),
        ] {
            assert_eq!(
                resolve_preference(&with_local, &identity, &choice).unwrap(),
                "deepseek-v9.1-flash"
            );
        }
        for listed in [
            &["vendor/deepseek-v9.9-flash", "deepseek-v9.1-pro"][..],
            &["deepseek-v9.1-pro"],
            &[],
        ] {
            list_deepseek(&base, listed);
            let gone = now(&ModelPreference::Recommended).unwrap_err();
            assert!(
                gone.contains(&default) && gone.contains("no longer listed"),
                "{gone}"
            );
            for config in [&config, &unset("")] {
                assert!(try_launch_model(config).unwrap_err().contains(&default));
                assert_eq!(launch_model(config), "");
                assert_eq!(
                    unavailable_launch_recommendation(config).as_deref(),
                    Some(default.as_str())
                );
            }
            assert_eq!(now(&pin).unwrap(), "deepseek-v4-pro");
            let pinned = unset("model_policy = 'pinned'\nmodel = 'deepseek-v4-pro'");
            assert_eq!(launch_model(&pinned), "deepseek-v4-pro");
            assert_eq!(unavailable_launch_recommendation(&pinned), None);
        }
        crate::provider_catalog_live::reset_cache_for_test();
    }

    #[test]
    fn remembering_a_route_keeps_a_recommendation_unless_another_model_was_chosen() {
        let home = SealedHome::new();
        let path = home.codewhale_home().join("config.toml");
        std::fs::write(
            &path,
            "provider = 'openai'\n[providers.deepseek]\nmodel_policy = 'recommended'\n",
        )
        .unwrap();
        let read = || {
            codewhale_runtime::config::parse_config_base(&std::fs::read_to_string(&path).unwrap())
                .unwrap()
        };
        let identity = read()
            .builtin_provider_identity(ProviderKind::Deepseek)
            .unwrap();
        let live = resolve_preference(&read(), &identity, &ModelPreference::Recommended).unwrap();
        assert_eq!(
            persist_live_route(&path, &identity, &live, false).unwrap(),
            Some(live.clone())
        );
        assert_eq!(read().active_provider_identity().unwrap(), identity);
        assert_eq!(preference(&read(), &identity), ModelPreference::Recommended);
        assert_eq!(
            persist_live_route(&path, &identity, "earlier-recommendation", true).unwrap(),
            Some(live)
        );
        assert_eq!(preference(&read(), &identity), ModelPreference::Recommended);
        assert_eq!(
            persist_live_route(&path, &identity, "deepseek-v4-pro", false).unwrap(),
            None
        );
        let pin = ModelPreference::Pinned("deepseek-v4-pro".into());
        assert_eq!(preference(&read(), &identity), pin);
        assert_eq!(
            persist_live_route(&path, &identity, "deepseek-v4-pro", true).unwrap(),
            None
        );
        assert_eq!(preference(&read(), &identity), pin);
    }

    #[test]
    fn remembering_a_provider_after_a_roster_change_never_freezes_the_old_model() {
        let home = SealedHome::new();
        let _live = crate::provider_lake::lock_live_snapshot();
        crate::provider_catalog_live::reset_cache_for_test();
        let path = home.codewhale_home().join("config.toml");
        for policy in [
            "",
            "model_policy = 'recommended'",
            "model_policy = 'latest_family'\nmodel_family = 'deepseek-flash'",
        ] {
            let text = format!(
                "provider = 'deepseek'\n[providers.deepseek]\nbase_url = 'http://127.0.0.1:9/ds'\n{policy}\n"
            );
            std::fs::write(&path, &text).unwrap();
            let config = codewhale_runtime::config::parse_config_base(&text).unwrap();
            let identity = config.active_provider_identity().unwrap();
            let base = config.base_url_for_route(&identity);
            list_deepseek(&base, &["deepseek-v9.1-flash"]);
            let previous = try_launch_model(&config).unwrap();
            assert_eq!(previous, "deepseek-v9.1-flash");
            list_deepseek(&base, &["deepseek-v9.2-flash"]);
            let route =
                crate::route_runtime::resolve_runtime_route_for_identity(&config, &identity, None)
                    .unwrap();
            assert_eq!(route.model, "deepseek-v9.2-flash");
            let now = persist_live_route(&path, &identity, &previous, true).unwrap();
            assert_eq!(now.as_deref(), Some("deepseek-v9.2-flash"));
            let document = std::fs::read_to_string(&path).unwrap();
            assert!(!document.contains("deepseek-v9"), "{document}");
            let saved = codewhale_runtime::config::parse_config_base(&document).unwrap();
            assert_eq!(
                preference(&saved, &identity),
                preference(&config, &identity)
            );
            list_deepseek(&base, &[]);
            assert!(persist_live_route(&path, &identity, &previous, true).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), document);
            let pinned = ModelPreference::Pinned("deepseek-v4-pro".into());
            persist(&path, &identity, &pinned).unwrap();
            let exact = std::fs::read_to_string(&path).unwrap();
            assert!(persist_live_route(&path, &identity, &previous, true).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), exact);
        }
        crate::provider_catalog_live::reset_cache_for_test();
    }

    #[test]
    fn a_release_date_in_an_id_does_not_outrank_a_newer_version() {
        assert!(version("claude-sonnet-4-6") > version("claude-sonnet-4-20250514"));
        assert!(version("claude-sonnet-4-6") > version("claude-sonnet-4-5-20250929"));
        assert!(version("gpt-6.3-astra") > version("gpt-6.2-astra"));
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
