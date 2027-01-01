use super::*;
use crate::tui::views::ActionHint;
use crate::tui::views::setup_window::{SetupRow, SetupText, SetupWindow, Tone};
use codewhale_engine::model_inventory::{InventoryEvidence, exact_route_inventory};
use codewhale_engine::model_preference::{
    ModelPreference, preference, resolve_preference, selection_family,
};
use codewhale_runtime::config::ProviderIdentity;
use codewhale_runtime::safe_label::sanitize_persisted_route_label as safe;

#[derive(Default)]
pub(super) struct Saved {
    pub(super) startup: Option<(String, String)>,
    startup_identity: Option<ProviderIdentity>,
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
                codewhale_engine::model_preference::try_launch_model(&config).ok()
            };
            saved.startup = model.map(|id| (identity.key.to_string(), id));
            saved.startup_identity = Some(identity);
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

#[derive(Default)]
struct OptionRow {
    title: String,
    status: String,
    facts: Vec<String>,
    saved: bool,
    choice: Option<ModelPreference>,
    route_selection: Option<codewhale_engine::model_inventory::RouteSelection>,
    model: Option<String>,
}

const NARROW: u16 = 72;

fn family_name(family: &str, model: &str) -> String {
    let split = |c: char| !c.is_alphanumeric();
    family
        .split(split)
        .filter(|word| !word.is_empty())
        .map(|word| {
            model
                .split(split)
                .find(|shown| {
                    shown.eq_ignore_ascii_case(word) && shown.chars().any(char::is_uppercase)
                })
                .map_or_else(
                    || {
                        if let Some(maker) =
                            codewhale_config::catalog::maker::model_maker(Some(word))
                            && maker.id.eq_ignore_ascii_case(word)
                        {
                            maker.name.to_owned()
                        } else if word.len() <= 3 && !word.contains(['a', 'e', 'i', 'o', 'u', 'y'])
                        {
                            word.to_uppercase()
                        } else {
                            sentence_case(word)
                        }
                    },
                    str::to_owned,
                )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl ModelPickerView {
    fn model_facts_for(&self, identity: &ProviderIdentity, id: &str) -> EffectivePickerMetadata {
        self.model_rows
            .iter()
            .find(|row| row.admitted_identity.as_ref() == Some(identity) && row.id == id)
            .map_or_else(
                || {
                    effective_picker_metadata_for_identity(
                        &self.route_config,
                        Some(identity.provider),
                        Some(identity.key.as_str()),
                        id,
                    )
                },
                |row| row.metadata.clone(),
            )
    }

    fn model_name(&self, identity: &ProviderIdentity, id: &str) -> String {
        let name = self.model_facts_for(identity, id).display_name;
        safe(name.as_deref().unwrap_or(id))
    }

    fn preference_words(
        &self,
        identity: &ProviderIdentity,
        choice: &ModelPreference,
        resolved: Option<&str>,
    ) -> String {
        let words = |id| tr(self.locale, id);
        let name = resolved.map(|id| self.model_name(identity, id));
        match choice {
            ModelPreference::Recommended => match name {
                Some(name) => {
                    words(MessageId::ModelPreferenceRecommendedModel).replace("{model}", &name)
                }
                None => words(MessageId::ModelPreferenceRecommended).into_owned(),
            },
            ModelPreference::LatestFamily(family) => words(MessageId::ModelPreferenceLatest)
                .replace(
                    "{family}",
                    &safe(&family_name(family, name.as_deref().unwrap_or_default())),
                ),
            ModelPreference::Pinned(model) => {
                words(MessageId::ModelPreferencePinned).replace("{model}", &safe(model))
            }
            ModelPreference::Legacy(model) => safe(model),
        }
    }

    pub(super) fn saved_preference_words(&self) -> String {
        let saved = &self.saved_preferences;
        let Some(identity) = saved.startup_identity.as_ref() else {
            return String::new();
        };
        let choice = saved.get(identity);
        if matches!(choice, ModelPreference::Legacy(_)) {
            return String::new();
        }
        let resolved = saved.startup.as_ref().map(|(_, id)| id.as_str());
        self.preference_words(identity, &choice, resolved)
    }

    fn current_choice(&self, shown: &ProviderIdentity) -> String {
        let words = |id| tr(self.locale, id);
        let identity = self
            .saved_preferences
            .startup_identity
            .as_ref()
            .unwrap_or(shown);
        let saved = self.saved_preferences.get(identity);
        let now = resolve_preference(&self.route_config, identity, &saved).ok();
        let mut parts = vec![self.preference_words(identity, &saved, now.as_deref())];
        match (&saved, &now) {
            (_, None) => parts.push(words(MessageId::ModelPreferenceUnavailable).into_owned()),
            (ModelPreference::LatestFamily(_), Some(id)) => parts.push(
                words(MessageId::ModelPreferenceNow)
                    .replace("{model}", &self.model_name(identity, id)),
            ),
            (ModelPreference::Pinned(_), Some(id))
                if self.evidence(identity, id) == Some(InventoryEvidence::Absent) =>
            {
                parts.push(words(MessageId::ModelPickerRowNotListed).into_owned());
            }
            _ => {}
        }
        if identity != shown {
            parts.push(safe(&provider_filter_label(identity.key.as_str())));
        }
        words(MessageId::ModelPreferenceCurrent).replace("{choice}", &parts.join(" · "))
    }

    fn preview(&self, identity: &ProviderIdentity, choice: ModelPreference) -> OptionRow {
        let words = |id| tr(self.locale, id);
        let model = resolve_preference(&self.route_config, identity, &choice)
            .ok()
            .filter(|id| !matches!(&choice, ModelPreference::Pinned(model) if model != id));
        let row = model.as_ref().and_then(|id| {
            self.model_rows
                .iter()
                .find(|row| row.admitted_identity.as_ref() == Some(identity) && &row.id == id)
        });
        let blocked =
            row.filter(|row| matches!(choice, ModelPreference::Pinned(_)) && !row.selectable);
        let model = model.filter(|_| blocked.is_none());
        let mut facts = Vec::new();
        let mut status = String::new();
        if let Some(id) = &model {
            let metadata = self.model_facts_for(identity, id);
            let name = self.model_name(identity, id);
            if matches!(choice, ModelPreference::Pinned(_)) {
                status = safe(id);
            } else {
                if matches!(choice, ModelPreference::LatestFamily(_)) {
                    status = words(MessageId::ModelPreferenceNow).replace("{model}", &name);
                }
                if name != safe(id) {
                    facts.push(safe(id));
                }
            }
            facts.push(words(MessageId::ModelPreferenceProvider).replace(
                "{provider}",
                &safe(&provider_filter_label(identity.key.as_str())),
            ));
            facts.extend(
                metadata
                    .maker
                    .map(|maker| words(MessageId::OneSeaMadeByName).replace("{maker}", maker.name)),
            );
            facts.push(sentence_case(&words(self.availability(identity, id, row))));
        } else {
            status = sentence_case(&words(
                blocked
                    .and_then(|row| row.need)
                    .map_or(MessageId::ModelPreferenceUnavailable, RowNeed::row_words),
            ));
        }
        OptionRow {
            title: if matches!(choice, ModelPreference::Pinned(_)) {
                words(MessageId::ModelPreferenceSpecific).into_owned()
            } else {
                self.preference_words(identity, &choice, model.as_deref())
            },
            status,
            facts,
            saved: self
                .saved_preferences
                .startup_identity
                .as_ref()
                .is_none_or(|startup| startup == identity)
                && self.saved_preferences.get(identity) == choice,
            route_selection: row.and_then(|row| row.route_selection.clone()),
            choice: Some(choice),
            model,
        }
    }

    fn availability(
        &self,
        identity: &ProviderIdentity,
        id: &str,
        row: Option<&ModelPickerRow>,
    ) -> MessageId {
        if let Some(need) = row.and_then(|row| row.need) {
            return need.row_words();
        }
        match self.evidence(identity, id) {
            Some(InventoryEvidence::Advertised) => MessageId::ModelPreferenceListed,
            Some(InventoryEvidence::Absent) => MessageId::ModelPickerRowNotListed,
            _ if row.is_some_and(|row| row.not_listed.is_some()) => {
                MessageId::ModelPickerRowNotListed
            }
            _ => MessageId::ModelPreferenceUnchecked,
        }
    }

    fn evidence(&self, identity: &ProviderIdentity, id: &str) -> Option<InventoryEvidence> {
        exact_route_inventory(
            &self.route_config,
            identity,
            &self.provider_health,
            &[id.to_owned()],
        )
        .ok()?
        .models
        .into_iter()
        .find(|route| route.model == id)
        .map(|route| route.evidence)
    }

    pub(super) fn highlighted_is_unlisted(&self) -> bool {
        let rows = self.visible_model_rows();
        let custom = self.blocked_custom_row();
        rows.get(self.selected_model_idx)
            .or(custom.as_ref())
            .is_some_and(|row| row.need == Some(RowNeed::NotListed))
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
        let selected = if options[selected].model.is_some() {
            selected
        } else {
            options
                .iter()
                .position(|option| option.model.is_some())
                .unwrap_or(selected)
        };
        let current = if let ModelPreference::Legacy(old) = &saved {
            tr(self.locale, MessageId::ModelPreferenceLegacy).replace("{model}", &safe(old))
        } else {
            self.current_choice(&identity)
        };
        self.preference_dialog = Some(Dialog {
            identity,
            current,
            options,
            selected,
        });
        self.hits.get_mut().forget_actions();
    }

    pub(super) fn refresh_preferences(&mut self) {
        self.saved_preferences = Saved::load(
            &self.route_config,
            &self.model_rows,
            self.initial_identity.as_ref(),
        );
        let Some(shown) = self.preference_dialog.take() else {
            return;
        };
        let exact = shown
            .options
            .iter()
            .find_map(|option| match &option.choice {
                Some(ModelPreference::Pinned(model)) => Some(model.clone()),
                _ => None,
            });
        if let Some(model) = exact {
            self.preference_choices(shown.identity, model);
        } else {
            self.offer_migration();
        }
        if let Some(dialog) = self.preference_dialog.as_mut()
            && dialog.options.len() == shown.options.len()
        {
            dialog.selected = shown.selected;
        }
    }

    fn migration_candidate(&self, identity: &ProviderIdentity) -> Option<String> {
        match self
            .saved_preferences
            .by_provider
            .get(identity.key.as_str())?
        {
            ModelPreference::Legacy(old) => Some(old.clone()),
            ModelPreference::Recommended => {
                codewhale_engine::model_preference::unavailable_recommendation(
                    &self.route_config,
                    identity,
                )
            }
            ModelPreference::LatestFamily(_) | ModelPreference::Pinned(_) => None,
        }
    }

    pub(crate) fn migration_marker(&self) -> Option<std::path::PathBuf> {
        let identity = self.initial_identity.as_ref()?;
        let old = self.migration_candidate(identity)?;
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
        let Some(old) = self.migration_candidate(&identity) else {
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
        let missing = if self.saved_preferences.get(&identity) == ModelPreference::Recommended {
            true
        } else if identity.provider == ProviderKind::OpenaiCodex {
            let roster = codex_model_cache::model_roster_for(&self.route_config);
            if roster.freshness != CodexModelCacheFreshness::Fresh || roster.models.is_empty() {
                return false;
            }
            roster.metadata_for(&old).is_none()
        } else if let Some(row) = row {
            row.not_listed.is_some()
        } else {
            self.evidence(&identity, &old) == Some(InventoryEvidence::Absent)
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
        let another = OptionRow {
            title: tr(self.locale, MessageId::ModelPreferenceChooseAnother).into_owned(),
            ..OptionRow::default()
        };
        let replacement = next.model.clone().filter(|id| *id != old);
        let (message, options) = if let Some(model) = &replacement {
            next.title = tr(self.locale, MessageId::ModelPreferenceUseRecommended).into_owned();
            next.status = self.model_name(&identity, model);
            (MessageId::ModelPreferenceMigration, vec![next, another])
        } else {
            (MessageId::ModelPreferenceMissing, vec![another])
        };
        let current = tr(self.locale, message)
            .replace("{provider}", &safe(provider))
            .replace("{old}", &safe(&old))
            .replace(
                "{model}",
                &replacement
                    .map(|id| self.model_name(&identity, &id))
                    .unwrap_or_default(),
            );
        self.preference_dialog = Some(Dialog {
            identity,
            current,
            selected: 0,
            options,
        });
        self.hits.get_mut().forget_actions();
        true
    }

    pub(super) fn preference_window(&self, area: Rect) -> Option<(SetupWindow, Vec<KeyEvent>)> {
        let dialog = self.preference_dialog.as_ref()?;
        let words = |id| tr(self.locale, id);
        let mut window =
            SetupWindow::browse(words(MessageId::ModelPickerKeysStartup)).with_max_width(102);
        let wide = area.width >= NARROW;
        let choosing = dialog.options.len() == 3;
        let shown = &dialog.options[dialog.selected];
        let short = choosing && !wide && shown.model.is_some();
        if short {
            window.text(
                SetupText::new(
                    Tone::Accent,
                    safe(shown.model.as_deref().unwrap_or_default()),
                )
                .between(1, 2),
            );
        } else {
            window.text(SetupText::new(Tone::Normal, dialog.current.as_str()).between(1, 5));
        }
        window.space();
        window.list(
            dialog
                .options
                .iter()
                .enumerate()
                .map(|(index, option)| {
                    let mut row = SetupRow::choice(index, &option.title, index == dialog.selected)
                        .hovered(self.hovered_key == Some(index));
                    if choosing {
                        row = row.lead(if option.saved {
                            codewhale_tui_kit::glyphs::DONE
                        } else {
                            " "
                        });
                    }
                    if option.model.is_none() {
                        row.status(Tone::Warning, option.status.as_str())
                    } else if wide {
                        row.status(Tone::Accent, option.status.as_str())
                    } else if short && index == dialog.selected {
                        row
                    } else {
                        row.detail(option.status.as_str())
                    }
                })
                .collect(),
        );
        window.space();
        if let Some((notice, _)) = &self.notice {
            window.text(SetupText::new(Tone::Warning, notice.as_str()).between(1, 3));
        } else if !shown.facts.is_empty() {
            window.text(SetupText::new(Tone::Normal, shown.facts.join(" · ")).between(1, 3));
        }
        if choosing && let Some(choice) = &shown.choice {
            let hint = match choice {
                ModelPreference::Recommended => {
                    words(MessageId::ModelPreferenceRecommendedHint).into_owned()
                }
                ModelPreference::LatestFamily(family) => {
                    words(MessageId::ModelPreferenceLatestHint).replace(
                        "{family}",
                        &safe(&family_name(
                            family,
                            &shown
                                .model
                                .as_deref()
                                .map(|id| self.model_name(&dialog.identity, id))
                                .unwrap_or_default(),
                        )),
                    )
                }
                ModelPreference::Pinned(_) | ModelPreference::Legacy(_) => {
                    words(MessageId::ModelPreferenceSpecificHint).into_owned()
                }
            };
            let hint = format!("{hint} {}", words(MessageId::ModelPreferenceScope));
            window.text(SetupText::new(Tone::Muted, hint).until_tightest());
        }
        window.actions(vec![
            ActionHint::new("Enter", words(MessageId::ProviderExternalActionChoose)),
            ActionHint::new(
                if wide { "↑↓" } else { "Tab" },
                words(MessageId::PickerActionMove),
            ),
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
            self.editing_default = !self.initial_model.is_empty();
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
