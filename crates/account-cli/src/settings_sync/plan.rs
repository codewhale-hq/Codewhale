use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    pub(super) to_computer: SyncedSettings,
    pub(super) to_account: SyncedSettings,
    pub(super) offered: Option<SyncedModel>,
    pub(super) disagree: Vec<SyncedField>,
    pub(super) left_out: Vec<SyncedField>,
}

impl Plan {
    pub(super) fn is_empty(&self) -> bool {
        self.to_computer.is_empty()
            && self.to_account.is_empty()
            && self.offered.is_none()
            && self.disagree.is_empty()
    }

    pub(super) fn pull(view: &ComputerView, usable: &UsableHere) -> Self {
        let mut plan = Self::default();
        for field in SyncedField::ALL {
            if usable.settings.has(field) && !usable.settings.same(field, &view.settings) {
                plan.to_computer.copy(field, &usable.settings);
            }
        }
        plan.offer_provider_change(view);
        plan
    }

    pub(super) fn push(
        view: &ComputerView,
        remote: &SyncedSettings,
        usable: &UsableHere,
        state: &SyncState,
    ) -> Self {
        let mut plan = Self::default();
        let chosen = chosen(view, state);
        for field in SyncedField::ALL {
            let known = if field == SyncedField::PinnedModels {
                &usable.settings
            } else {
                remote
            };
            if chosen.has(field) && !chosen.same(field, known) {
                plan.to_account.copy(field, &chosen);
            } else if !chosen.has(field) && worth_mentioning(view, known, field) {
                plan.left_out.push(field);
            }
        }
        plan
    }

    pub(super) fn merge(view: &ComputerView, usable: &UsableHere, state: &SyncState) -> Self {
        let mut plan = Self::default();
        let here = chosen(view, state);
        let there = &usable.settings;
        for field in SyncedField::ALL {
            let held = |list: &[HeldBackField]| list.iter().any(|(held, _)| *held == field);
            if !matches!(
                field,
                SyncedField::PinnedModels | SyncedField::ModelPreferences
            ) && (held(&view.held_back) || held(&usable.held_back))
            {
                continue;
            }
            if field == SyncedField::ModelPreferences {
                plan.merge_preferences(&here, there, state);
                continue;
            }
            if view.settings.same(field, there) {
                continue;
            }
            let settled = state.settled.contains(&field);
            let moved_here = !settled || !view.settings.same(field, &state.computer);
            let changed_there = there.has(field) && !(settled && there.same(field, &state.remote));
            let chosen_here = here.has(field) && moved_here;
            if changed_there && chosen_here {
                plan.disagree.push(field);
            } else if chosen_here {
                plan.to_account.copy(field, &here);
            } else if changed_there {
                plan.to_computer.copy(field, there);
            } else if !here.has(field) && worth_mentioning(view, there, field) {
                plan.left_out.push(field);
            }
        }
        plan.offer_provider_change(view);
        plan
    }

    fn merge_preferences(
        &mut self,
        here: &SyncedSettings,
        there: &SyncedSettings,
        state: &SyncState,
    ) {
        let field = SyncedField::ModelPreferences;
        let settled = state.settled.contains(&field);
        let empty = ModelPreferences::default();
        let local = here.model_preferences.as_ref().unwrap_or(&empty);
        let remote = there.model_preferences.as_ref().unwrap_or(&empty);
        let prior_local = state.computer.model_preferences.as_ref().unwrap_or(&empty);
        let prior_remote = state.remote.model_preferences.as_ref().unwrap_or(&empty);
        for key in local
            .keys()
            .chain(remote.keys().filter(|key| !local.contains_key(*key)))
        {
            let left = local.get(key);
            let right = remote.get(key);
            if left == right {
                continue;
            }
            let upload = left.filter(|_| !settled || left != prior_local.get(key));
            let download = right.filter(|_| !settled || right != prior_remote.get(key));
            let (dest, value) = match (upload, download) {
                (Some(_), Some(_)) => {
                    if !self.disagree.contains(&field) {
                        self.disagree.push(field);
                    }
                    continue;
                }
                (Some(value), None) => (&mut self.to_account, value),
                (None, Some(value)) => (&mut self.to_computer, value),
                (None, None) => continue,
            };
            dest.model_preferences
                .get_or_insert_with(Default::default)
                .insert(key.clone(), value.clone());
        }
    }

    fn offer_provider_change(&mut self, view: &ComputerView) {
        self.offered = self
            .to_computer
            .default_model
            .take_if(|model| view.provider.as_deref() != Some(model.provider.as_str()));
    }

    pub(super) fn document(&self, remote: &SyncedSettings, usable: &UsableHere) -> SyncedSettings {
        let mut document = remote.clone();
        for field in SyncedField::ALL {
            if self.to_account.has(field) {
                document.copy(field, &self.to_account);
            }
        }
        if let (true, Some(pins)) = (
            self.to_account.has(SyncedField::PinnedModels),
            document.pinned_models.as_mut(),
        ) {
            let known = usable.settings.pinned_models.as_deref().unwrap_or_default();
            for pin in remote.pinned_models.iter().flatten() {
                if !known.contains(pin) && !pins.contains(pin) {
                    pins.push(pin.clone());
                }
            }
        }
        if let Some(choices) = &self.to_account.model_preferences {
            let mut combined = remote.model_preferences.clone().unwrap_or_default();
            combined.extend(choices.clone());
            if document
                .default_model
                .as_ref()
                .is_some_and(|old| combined.contains_key(&old.provider))
            {
                document.default_model = None;
            }
            document.model_preferences = Some(combined);
        }
        document
    }

    pub(super) fn remote_view(&self, usable: &UsableHere) -> SyncedSettings {
        let mut view = usable.settings.clone();
        for field in SyncedField::ALL {
            if self.to_account.has(field) {
                if field == SyncedField::ModelPreferences {
                    if let Some(delta) = &self.to_account.model_preferences {
                        view.model_preferences
                            .get_or_insert_with(Default::default)
                            .extend(delta.clone());
                    }
                } else {
                    view.copy(field, &self.to_account);
                }
            }
        }
        view
    }
}

fn chosen(view: &ComputerView, state: &SyncState) -> SyncedSettings {
    let mut settings = view.settings.clone();
    let picked = state.picked_model.is_some() && state.picked_model == settings.default_model;
    for field in view.unchosen.iter().chain(&view.unproven) {
        if *field != SyncedField::DefaultModel || !picked {
            settings.clear(*field);
        }
    }
    settings
}

fn worth_mentioning(view: &ComputerView, known: &SyncedSettings, field: SyncedField) -> bool {
    view.settings.has(field)
        && !view.settings.same(field, known)
        && (view.unproven.contains(&field) || known.has(field))
}
