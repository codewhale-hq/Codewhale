use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail, ensure};
use codewhale_account_cli::CloudArgs;
use codewhale_account_cli::settings_sync::{
    ComputerSettings, ComputerView, HeldBack, SyncedField, SyncedModel, SyncedSettings, UsableHere,
    is_plain_model, remember_picked_model, run_with_settings,
};
use codewhale_config::settings_schema::DEFAULT_TUI_THEME;
use codewhale_config::{ConfigStore, ModelSource, ProviderKind};
use codewhale_runtime::config::{BaseUrlEnvReceipt, Config, normalize_base_url};
use codewhale_runtime::config_persistence::config_toml_path;
use codewhale_runtime::settings::{PinnedModel, Settings};

use crate::route_preferences;

const SHIPPED_DEFAULT_THEMES: [&str; 5] = ["dark", "system", "terminal", "shoreline", "underwater"];
const SHIPPED_DEFAULT_MODELS: [&str; 5] = [
    "deepseek-reasoner",
    "deepseek-v3.2",
    "deepseek-v4-pro",
    "deepseek-v4-flash",
    "deepseek-flash",
];

pub fn run(args: CloudArgs, profile: Option<&str>, config: &mut ConfigStore) -> Result<()> {
    let computer = ThisComputer {
        config_path: config.path().to_path_buf(),
    };
    run_with_settings(args, profile, config, &computer)
}

pub fn remember_saved_model(config_path: Option<&Path>) {
    let remembered = ThisComputer::new(config_path).and_then(|computer| {
        if !codewhale_runtime::config::is_home_config_path(&computer.config_path) {
            return Ok(());
        }
        let (provider, model, _) = route_preferences::selected_route(&computer.config_path)?;
        remember_picked_model(&computer, SyncedModel { provider, model })
    });
    if let Err(error) = remembered {
        tracing::debug!(%error, "the picked model was not noted for settings sync");
    }
}

pub struct ThisComputer {
    config_path: PathBuf,
}

impl ThisComputer {
    pub fn new(config_path: Option<&Path>) -> Result<Self> {
        Ok(Self {
            config_path: config_toml_path(config_path)?,
        })
    }

    fn saved_settings() -> Result<Settings> {
        let settings = Settings::load_persisted_read_only()?;
        ensure!(
            settings.load_error.is_none(),
            "The settings file on this computer cannot be read, so nothing was changed. Fix it and try again."
        );
        Ok(settings)
    }

    fn routes(&self) -> Result<Config> {
        ensure!(
            !codewhale_config::config_path_is_workspace_scoped(&self.config_path),
            "Settings that belong to one project are not synced. Nothing was changed."
        );
        let store = ConfigStore::load(Some(self.config_path.clone()))?;
        let mut config = route_preferences::saved_config(&store)?;
        config.base_url_env_receipt = config
            .active_provider_identity()
            .map_or(BaseUrlEnvReceipt::NoOwner, |identity| {
                BaseUrlEnvReceipt::Route(identity.provider, identity.key.to_string())
            });
        Ok(config)
    }
}

fn theme_name(value: &str) -> Option<String> {
    let mut probe = Settings::default();
    probe.set("theme", value).ok()?;
    (!probe.theme.contains(':')).then_some(probe.theme)
}

fn saved_language() -> Option<&'static str> {
    let saved = std::fs::read_to_string(Settings::read_path().ok()?).ok()?;
    let saved: toml::Table = toml::from_str(&saved).ok()?;
    shared_language(saved.get("locale")?.as_str()?)
}

fn is_shipped_model(config: &Config, model: &str, source: ModelSource) -> bool {
    if source == ModelSource::ProviderDefault {
        return true;
    }
    let first_launch_line = config.provider.is_none()
        && config
            .default_text_model
            .as_deref()
            .map(str::trim)
            .is_some_and(|line| SHIPPED_DEFAULT_MODELS.contains(&line));
    if source == ModelSource::RootDefaultTextModel && first_launch_line {
        return true;
    }
    let mut unset = config.clone();
    unset.default_text_model = None;
    unset.legacy_model = None;
    let cleared = config
        .active_provider_identity()
        .is_ok_and(|identity| unset.set_provider_model_override(&identity, None).is_ok());
    cleared && unset.default_model() == model
}

fn shared_language(value: &str) -> Option<&'static str> {
    codewhale_localization::normalize_configured_locale(value).filter(|tag| *tag != "auto")
}

fn model_problem(config: &Config, entry: &SyncedModel) -> Option<HeldBack> {
    let Some(kind) = ProviderKind::parse_config_identity(&entry.provider)
        .filter(|kind| kind.as_str() == entry.provider)
    else {
        return Some(HeldBack::CustomProvider);
    };
    if matches!(
        kind,
        ProviderKind::Custom
            | ProviderKind::Ollama
            | ProviderKind::Sglang
            | ProviderKind::Vllm
            | ProviderKind::Codewhale
            | ProviderKind::Antigravity
    ) || !is_plain_model(entry)
    {
        return Some(HeldBack::UnavailableModel);
    }
    has_custom_route(config, kind).then_some(HeldBack::CustomProvider)
}

fn has_custom_route(config: &Config, kind: ProviderKind) -> bool {
    let Ok(identity) = config.builtin_provider_identity(kind) else {
        return true;
    };
    if config
        .http_headers
        .as_ref()
        .is_some_and(|headers| !headers.is_empty())
        || config.provider_uses_custom_endpoint(&identity)
    {
        return true;
    }
    config.provider_config_for(&identity).is_some_and(|entry| {
        entry
            .http_headers
            .as_ref()
            .is_some_and(|headers| !headers.is_empty())
            || entry.path_suffix.is_some()
            || entry.insecure_skip_tls_verify == Some(true)
            || entry.allow_insecure_http == Some(true)
            || entry.base_url.as_deref().is_some_and(|base| {
                normalize_base_url(base) != normalize_base_url(kind.provider().default_base_url())
            })
    })
}

fn synced(pin: &PinnedModel) -> SyncedModel {
    SyncedModel {
        provider: pin.provider.clone(),
        model: pin.model.clone(),
    }
}

impl ComputerSettings for ThisComputer {
    fn state_path(&self) -> Result<PathBuf> {
        Ok(Settings::path()?.with_extension("sync.json"))
    }

    fn read(&self) -> Result<ComputerView> {
        let settings = Self::saved_settings()?;
        let config = self.routes()?;
        let mut view = ComputerView::default();

        view.settings.theme = theme_name(&settings.theme);
        match view.settings.theme.as_deref() {
            Some(DEFAULT_TUI_THEME) => view.unchosen.push(SyncedField::Theme),
            Some(theme) if SHIPPED_DEFAULT_THEMES.contains(&theme) => {
                view.unproven.push(SyncedField::Theme);
            }
            Some(_) => {}
            None => view
                .held_back
                .push((SyncedField::Theme, HeldBack::CustomTheme)),
        }
        view.settings.language = saved_language().map(str::to_string);

        match route_preferences::selected_route(&self.config_path) {
            Ok((provider, model, source)) => {
                view.provider = Some(provider.clone());
                let entry = SyncedModel { provider, model };
                if let Some(problem) = model_problem(&config, &entry) {
                    view.held_back.push((SyncedField::DefaultModel, problem));
                } else {
                    if is_shipped_model(&config, &entry.model, source) {
                        view.unchosen.push(SyncedField::DefaultModel);
                    } else {
                        view.unproven.push(SyncedField::DefaultModel);
                    }
                    view.settings.default_model = Some(entry);
                }
            }
            Err(_) => view
                .held_back
                .push((SyncedField::DefaultModel, HeldBack::CustomProvider)),
        }

        let mut pins = Vec::new();
        for pin in settings.pinned_models.iter().map(synced) {
            match model_problem(&config, &pin) {
                None => pins.push(pin),
                Some(problem) => {
                    let held = (SyncedField::PinnedModels, problem);
                    if !view.held_back.contains(&held) {
                        view.held_back.push(held);
                    }
                }
            }
        }
        if pins.is_empty() {
            view.unchosen.push(SyncedField::PinnedModels);
        }
        view.settings.pinned_models = Some(pins);
        Ok(view)
    }

    fn usable(&self, account: &SyncedSettings) -> Result<UsableHere> {
        let settings = Self::saved_settings()?;
        let config = self.routes()?;
        let mut usable = UsableHere::default();
        if let Some(theme) = account.theme.as_deref() {
            match theme_name(theme) {
                None => usable
                    .held_back
                    .push((SyncedField::Theme, HeldBack::UnknownTheme)),
                Some(_) if settings.background_color.is_some() => usable
                    .held_back
                    .push((SyncedField::Theme, HeldBack::BackgroundColor)),
                Some(name) => usable.settings.theme = Some(name),
            }
        }
        if let Some(language) = account.language.as_deref() {
            match shared_language(language) {
                Some(tag) => usable.settings.language = Some(tag.to_string()),
                None => usable
                    .held_back
                    .push((SyncedField::Language, HeldBack::UnknownLanguage)),
            }
        }
        if let Some(entry) = account.default_model.as_ref() {
            match model_problem(&config, entry) {
                None => usable.settings.default_model = Some(entry.clone()),
                Some(problem) => usable.held_back.push((SyncedField::DefaultModel, problem)),
            }
        }
        if let Some(pins) = account.pinned_models.as_ref() {
            let mut kept = Vec::new();
            for pin in pins {
                match model_problem(&config, pin) {
                    None => kept.push(pin.clone()),
                    Some(problem) => {
                        let held = (SyncedField::PinnedModels, problem);
                        if !usable.held_back.contains(&held) {
                            usable.held_back.push(held);
                        }
                    }
                }
            }
            if !kept.is_empty() || pins.is_empty() {
                usable.settings.pinned_models = Some(kept);
            }
        }
        Ok(usable)
    }

    fn apply(&self, changes: &SyncedSettings) -> Result<()> {
        Self::saved_settings()?;
        let config = self.routes()?;
        let identity = changes
            .default_model
            .as_ref()
            .map(|entry| {
                if model_problem(&config, entry).is_some() {
                    bail!("That model cannot be used on this computer. Nothing was changed.");
                }
                let kind = ProviderKind::parse_config_identity(&entry.provider)
                    .ok_or_else(|| anyhow!("Unknown provider. Nothing was changed."))?;
                config
                    .builtin_provider_identity(kind)
                    .map_err(anyhow::Error::msg)
                    .map(|identity| (identity, entry.model.as_str()))
            })
            .transpose()?;
        Settings::transact_opt(|settings| {
            let mut changed = false;
            if let Some(theme) = changes.theme.as_deref() {
                ensure!(
                    settings.background_color.is_none(),
                    "This computer has its own background color, so the theme was not changed."
                );
                settings.set("theme", theme)?;
                changed = true;
            }
            if let Some(language) = changes.language.as_deref() {
                settings.set("locale", language)?;
                changed = true;
            }
            if let Some(pins) = changes.pinned_models.as_ref() {
                settings.pinned_models = merged_pins(&config, &settings.pinned_models, pins);
                changed = true;
            }
            Ok(changed.then_some(()))
        })?;
        if let Some((identity, model)) = identity {
            route_preferences::persist_provider_selection(
                Some(&self.config_path),
                &identity,
                Some(model),
            )?;
        }
        Ok(())
    }
}

fn merged_pins(config: &Config, here: &[PinnedModel], pins: &[SyncedModel]) -> Vec<PinnedModel> {
    let mut merged: Vec<PinnedModel> = pins
        .iter()
        .map(|pin| PinnedModel {
            provider: pin.provider.clone(),
            model: pin.model.clone(),
            label: here
                .iter()
                .find(|known| synced(known) == *pin)
                .and_then(|known| known.label.clone()),
        })
        .collect();
    merged.extend(
        here.iter()
            .filter(|pin| model_problem(config, &synced(pin)).is_some())
            .cloned(),
    );
    merged
}

#[cfg(test)]
mod tests;
