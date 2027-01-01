use super::*;
use crate::tui::views::ActionHint;
use crate::tui::views::setup_window::{SetupRow, SetupText, SetupWindow, Tone};
use codewhale_engine::model_preference::{
    ModelPreference, preference, resolve_preference, selection_family,
};
use codewhale_runtime::config::ProviderIdentity;
use codewhale_runtime::safe_label::sanitize_persisted_route_label as safe;

#[derive(Default)]
pub(super) struct Saved {
    pub(super) startup: Option<(String, String)>,
    pub(super) by_provider: BTreeMap<String, ModelPreference>,
}

impl Saved {
    pub(super) fn load(
        runtime: &Config,
        rows: &[ModelPickerRow],
        active: Option<&ProviderIdentity>,
    ) -> Self {
        let Ok(path) = codewhale_engine::model_preference::preference_path(
            runtime.loaded_config_path.as_deref(),
        ) else {
            return Self::default();
        };
        let stored = codewhale_config::ConfigStore::load(Some(path))
            .and_then(|store| codewhale_engine::route_preferences::saved_config(&store));
        let config = match stored {
            Ok(config) => config,
            Err(error) => {
                tracing::debug!(%error, "could not read the saved model picker startup route");
                return Self::default();
            }
        };
        let mut saved = Self::default();
        let startup = config.active_provider_identity().ok();
        for identity in rows
            .iter()
            .filter_map(|row| row.admitted_identity.as_ref())
            .chain(active)
            .chain(startup.as_ref())
        {
            if !saved.by_provider.contains_key(identity.key.as_str())
                && runtime.verify_provider_identity(identity).is_ok()
            {
                saved
                    .by_provider
                    .insert(identity.key.to_string(), preference(&config, identity));
            }
        }
        if let Some(identity) = startup
            && let Some(choice) = saved.by_provider.get(identity.key.as_str())
        {
            let model = if config
                .provider_config_for(&identity)
                .is_some_and(|entry| entry.model_policy.is_some())
            {
                resolve_preference(runtime, &identity, choice).ok()
            } else {
                Some(config.default_model())
            };
            saved.startup = model.map(|id| (identity.key.to_string(), id));
        }
        saved
    }

    fn get(&self, identity: &ProviderIdentity) -> ModelPreference {
        self.by_provider
            .get(identity.key.as_str())
            .cloned()
            .unwrap_or(ModelPreference::Recommended)
    }
}

pub(super) struct Dialog {
    identity: ProviderIdentity,
    current: String,
    options: Vec<OptionRow>,
    selected: usize,
}

struct OptionRow {
    title: String,
    choice: Option<ModelPreference>,
    route_selection: Option<codewhale_engine::model_inventory::RouteSelection>,
    model: Option<String>,
}

fn label(locale: Locale, value: &ModelPreference) -> String {
    match value {
        ModelPreference::Recommended => {
            tr(locale, MessageId::ModelPreferenceRecommended).into_owned()
        }
        ModelPreference::LatestFamily(family) => {
            format!(
                "{} · {}",
                tr(locale, MessageId::ModelPreferenceLatest),
                safe(family)
            )
        }
        ModelPreference::Pinned(_) | ModelPreference::Legacy(_) => {
            tr(locale, MessageId::ModelPreferenceSpecific).into_owned()
        }
    }
}

impl ModelPickerView {
    fn preview(&self, identity: &ProviderIdentity, choice: ModelPreference) -> OptionRow {
        let model = resolve_preference(&self.route_config, identity, &choice)
            .ok()
            .filter(|id| !matches!(&choice, ModelPreference::Pinned(model) if model != id));
        OptionRow {
            route_selection: model.as_ref().and_then(|id| {
                self.model_rows
                    .iter()
                    .find(|row| row.admitted_identity.as_ref() == Some(identity) && &row.id == id)
                    .and_then(|row| row.route_selection.clone())
            }),
            title: label(self.locale, &choice),
            choice: Some(choice),
            model,
        }
    }

    pub(super) fn open_preference(&mut self) -> ViewAction {
        let Some(identity) = self.resolved_admitted_identity() else {
            return self.explain_unselectable_selection();
        };
        self.preference_choices(identity, self.resolved_model());
        ViewAction::Redraw
    }

    fn preference_choices(&mut self, identity: ProviderIdentity, highlighted: String) {
        let saved = self.saved_preferences.get(&identity);
        let recommended = self.preview(&identity, ModelPreference::Recommended);
        let model = if highlighted == "auto" && !self.route_config.literal_auto_for(&identity) {
            recommended.model.clone().unwrap_or_default()
        } else {
            highlighted
        };
        let declared = codewhale_engine::provider_lake::configured_catalog_offering_for_route(
            &self.route_config,
            identity.provider,
            identity.key.as_str(),
            &self.route_config.base_url_for_route(&identity),
            &model,
        )
        .and_then(|offering| offering.family);
        let family = selection_family(&model, declared.as_deref());
        let options = vec![
            recommended,
            self.preview(&identity, ModelPreference::LatestFamily(family)),
            self.preview(&identity, ModelPreference::Pinned(model)),
        ];
        let selected = match &saved {
            ModelPreference::Pinned(_) | ModelPreference::Legacy(_) => 2,
            ModelPreference::LatestFamily(_) => 1,
            ModelPreference::Recommended => 0,
        };
        let now = resolve_preference(&self.route_config, &identity, &saved)
            .map(|id| safe(&id))
            .unwrap_or_else(|_| {
                tr(self.locale, MessageId::ModelPreferenceUnavailable).into_owned()
            });
        let current = format!("{} → {now}", label(self.locale, &saved));
        self.preference_dialog = Some(Dialog {
            identity,
            current,
            options,
            selected,
        });
        self.hits.get_mut().forget_actions();
    }

    pub(crate) fn migration_marker(&self) -> Option<std::path::PathBuf> {
        let identity = self.initial_identity.as_ref()?;
        let ModelPreference::Legacy(old) = self.saved_preferences.get(identity) else {
            return None;
        };
        let config = &self.route_config;
        let account = if identity.provider == ProviderKind::Codewhale {
            config
                .account_model_access
                .read()
                .as_ref()
                .filter(|access| access.profile == config.account_profile)
                .map(|access| access.session_id.clone())
                .or_else(|| config.account_profile.clone())
        } else {
            config
                .provider_config_for(identity)
                .and_then(|entry| entry.oauth_credential_generation.clone())
        };
        let key = codewhale_runtime::hashing::sha256_hex(
            serde_json::to_vec(&(
                identity.key.as_str(),
                identity.persisted_id(),
                config.base_url_for_route(identity),
                account,
                old,
            ))
            .ok()?,
        );
        Some(
            codewhale_runtime::config::home_config_path()?
                .parent()?
                .join("model-migrations")
                .join(key),
        )
    }

    pub(crate) fn offer_migration(&mut self) -> bool {
        if self.preference_dialog.is_some()
            || self.purpose != ModelPickerPurpose::Session
            || self.assignment_context.is_some()
            || self.initial_external_agent_id.is_some()
            || self.editing_default
            || self.in_page()
            || self.searching()
            || self.keys_selected.is_some()
            || self.focus != Pane::Model
        {
            return false;
        }
        let Some(identity) = self.initial_identity.clone() else {
            return false;
        };
        let ModelPreference::Legacy(old) = self.saved_preferences.get(&identity) else {
            return false;
        };
        if self
            .route_config
            .verify_provider_identity(&identity)
            .is_err()
        {
            return false;
        }
        let row = self
            .model_rows
            .iter()
            .find(|row| row.admitted_identity.as_ref() == Some(&identity) && row.id == old);
        let missing = if identity.provider == ProviderKind::OpenaiCodex {
            let roster = codex_model_cache::model_roster_for(&self.route_config);
            if roster.freshness != CodexModelCacheFreshness::Fresh || roster.models.is_empty() {
                return false;
            }
            roster.metadata_for(&old).is_none()
        } else if let Some(row) = row {
            row.not_listed.is_some()
        } else {
            use codewhale_engine::model_inventory::{InventoryEvidence, exact_route_inventory};
            exact_route_inventory(
                &self.route_config,
                &identity,
                &self.provider_health,
                std::slice::from_ref(&old),
            )
            .is_ok_and(|inventory| {
                inventory
                    .models
                    .iter()
                    .any(|route| route.model == old && route.evidence == InventoryEvidence::Absent)
            })
        };
        if !missing {
            if !row.is_some_and(|row| row.selectable) {
                return false;
            }
            self.preference_choices(identity, old);
            return true;
        }
        let provider = model_connection_name(identity.provider, identity.key.as_str())
            .or_else(|| {
                row.and_then(|row| row.not_listed.as_ref())
                    .map(|entry| entry.provider.as_str())
            })
            .unwrap_or(identity.key.as_str());
        let mut next = self.preview(&identity, ModelPreference::Recommended);
        let Some(model) = next.model.as_deref().filter(|id| *id != old.as_str()) else {
            return false;
        };
        let current = tr(self.locale, MessageId::ModelPreferenceMigration)
            .replace("{provider}", &safe(provider))
            .replace("{old}", &safe(&old))
            .replace("{model}", &safe(model));
        next.title = tr(self.locale, MessageId::ModelPreferenceUseRecommended).into_owned();
        self.preference_dialog = Some(Dialog {
            identity,
            current,
            selected: 0,
            options: vec![
                next,
                OptionRow {
                    title: tr(self.locale, MessageId::ModelPreferenceChooseAnother).into_owned(),
                    choice: None,
                    route_selection: None,
                    model: None,
                },
            ],
        });
        self.hits.get_mut().forget_actions();
        true
    }

    pub(super) fn preference_window(&self, area: Rect) -> Option<(SetupWindow, Vec<KeyEvent>)> {
        let dialog = self.preference_dialog.as_ref()?;
        let words = |id| tr(self.locale, id);
        let mut window = SetupWindow::browse(words(MessageId::ModelPickerKeysStartup))
            .aside(safe(dialog.identity.key.as_str()))
            .with_max_width(102);
        window.text(SetupText::new(Tone::Normal, dialog.current.as_str()).between(1, 5));
        window.space();
        window.list(
            dialog
                .options
                .iter()
                .enumerate()
                .map(|(index, option)| {
                    let row = SetupRow::choice(index, &option.title, index == dialog.selected)
                        .hovered(self.hovered_key == Some(index));
                    if let Some(model) = &option.model {
                        row.status(Tone::Accent, safe(model))
                    } else if option.choice.is_some() {
                        row.status(Tone::Warning, words(MessageId::ModelPreferenceUnavailable))
                    } else {
                        row
                    }
                })
                .collect(),
        );
        if let Some((notice, _)) = &self.notice {
            window.text(SetupText::new(Tone::Warning, notice.as_str()).between(1, 3));
        } else if area.width < 72
            && let Some(model) = &dialog.options[dialog.selected].model
        {
            window.text(SetupText::new(Tone::Accent, format!("→ {}", safe(model))).between(1, 2));
        }
        if area.height >= 16 && dialog.options.len() == 3 {
            let hint = match dialog.options[dialog.selected].choice.as_ref()? {
                ModelPreference::Recommended => MessageId::ModelPreferenceRecommendedHint,
                ModelPreference::LatestFamily(_) => MessageId::ModelPreferenceLatestHint,
                ModelPreference::Pinned(_) | ModelPreference::Legacy(_) => {
                    MessageId::ModelPreferenceSpecificHint
                }
            };
            window.text(SetupText::new(Tone::Muted, words(hint)).between(1, 3));
        }
        window.actions(vec![
            ActionHint::new("Enter", words(MessageId::ProviderExternalActionChoose)),
            ActionHint::new("↑↓", words(MessageId::PickerActionMove)),
            ActionHint::new("Esc", words(MessageId::SetupActionBack)),
        ]);
        Some((
            window,
            [KeyCode::Enter, KeyCode::Down, KeyCode::Esc]
                .map(KeyEvent::from)
                .to_vec(),
        ))
    }

    pub(super) fn preference_key(&mut self, key: KeyEvent) -> ViewAction {
        let Some(dialog) = self.preference_dialog.as_mut() else {
            return ViewAction::None;
        };
        match key.code {
            KeyCode::Esc => self.preference_dialog = None,
            KeyCode::Enter => return self.choose_preference(),
            KeyCode::Up | KeyCode::BackTab => {
                dialog.selected =
                    (dialog.selected + dialog.options.len() - 1) % dialog.options.len()
            }
            KeyCode::Down | KeyCode::Tab => {
                dialog.selected = (dialog.selected + 1) % dialog.options.len()
            }
            _ => return ViewAction::None,
        }
        ViewAction::Redraw
    }

    pub(super) fn preference_click(&mut self, index: usize) -> ViewAction {
        if let Some(dialog) = self.preference_dialog.as_mut()
            && index < dialog.options.len()
        {
            dialog.selected = index;
            return self.choose_preference();
        }
        ViewAction::None
    }

    fn choose_preference(&mut self) -> ViewAction {
        let Some(dialog) = self.preference_dialog.as_ref() else {
            return ViewAction::None;
        };
        let identity = dialog.identity.clone();
        let option = &dialog.options[dialog.selected];
        let Some(choice) = option.choice.clone() else {
            self.preference_dialog = None;
            self.editing_default = true;
            self.browse_provider(&identity, None);
            return ViewAction::Redraw;
        };
        let Some(resolved) = option.model.clone() else {
            self.set_notice(
                tr(self.locale, MessageId::ModelPreferenceUnavailable).into_owned(),
                StatusToastLevel::Warning,
            );
            return ViewAction::Redraw;
        };
        ViewAction::EmitAndClose(ViewEvent::ModelPreferenceSelected {
            identity,
            choice,
            resolved,
            route_selection: option.route_selection.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_reads_the_selected_model_document() {
        let home = crate::test_support::SealedHome::new();
        let path = home.codewhale_home().join("alternate.toml");
        let body = "provider = 'deepseek'\n[providers.deepseek]\nmodel_policy = 'pinned'\nmodel = 'deepseek-v4-pro'\n";
        std::fs::write(&path, body).unwrap();
        let mut config =
            codewhale_runtime::config::parse_config_base("provider = 'deepseek'").unwrap();
        config.loaded_config_path = Some(path);
        let identity = config
            .builtin_provider_identity(ProviderKind::Deepseek)
            .unwrap();
        let saved = Saved::load(&config, &[], Some(&identity));
        assert_eq!(
            saved.get(&identity),
            ModelPreference::Pinned("deepseek-v4-pro".into())
        );
    }
}
