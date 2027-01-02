use super::*;

impl ModelPickerView {
    pub(crate) fn for_agents(app: &App, config: &Config) -> Self {
        let mut picker = Self::new(app, config);
        picker.agents_only = true;
        picker.initial_identity = None;
        picker.view = ModelListView::Catalog;
        picker.checking_list = app.external_agents_rx.is_some();
        picker.selected_model_idx = 0;
        picker.model_rows.retain(|row| row.external_agent.is_some());
        picker.invalidate_rows();
        *picker.projection.get_mut() = None;
        picker.select_effort_for_current_model();
        picker
    }

    pub(crate) fn agents_only(&self) -> bool {
        self.agents_only
    }

    /// Rebuild model rows from a fresh app/config snapshot (readiness + catalog).
    pub fn re_resolve_from_app(&mut self, app: &App, config: &Config) {
        let highlighted = self
            .visible_model_rows()
            .get(self.selected_model_idx)
            .map(|row| {
                (
                    row_provider_identity(row).map(str::to_string),
                    row.id.clone(),
                )
            });
        let on_custom_row = highlighted.is_none() && self.custom_model_row().is_some();
        let highlighted = highlighted.or_else(|| {
            self.custom_model_row()
                .map(|(model, identity)| (Some(identity.key.to_string()), model))
        });
        self.provider_health = app.provider_health.clone();
        self.route_config = config.clone();
        self.nothing_chosen = app.nothing_chosen();
        self.checking_list = app.model_list.is_checking();
        self.initial_external_agent_id = app
            .external_agent
            .as_ref()
            .map(|session| session.agent_id.clone());
        self.pinned_models = picker_pins_for_app(app);
        self.personal_pins.clone_from(&app.pinned_models);
        self.invalidate_rows();
        self.model_rows = picker_model_rows_for_app(app, config);
        if self.agents_only {
            self.model_rows.retain(|row| row.external_agent.is_some());
            self.checking_list = app.external_agents_rx.is_some();
        }
        self.apply_fleet_route_rows(app, config);
        let current_is_listed = self.model_rows.iter().any(|row| {
            self.is_current_route(row) && model_row_visible_in_view(row, ModelListView::Configured)
        });
        self.show_custom_model_row =
            self.initial_external_agent_id.is_none() && !current_is_listed && !self.nothing_chosen;
        *self.projection.get_mut() = None;
        self.configured_providers =
            current_route::other_chosen_providers(config, self.initial_identity.as_ref());
        // Re-anchor to the same exact provider/model after pin sorting changes;
        // preserving only the numeric index can select a different model.
        let reanchored = highlighted.and_then(|(provider, model)| {
            self.visible_model_rows().iter().position(|row| {
                row.id == model && row_provider_identity(row).map(str::to_owned) == provider
            })
        });
        let visible_len = self.visible_model_rows().len();
        let has_custom_row = self.custom_model_row().is_some();
        let kept = reanchored.is_some() || on_custom_row && has_custom_row;
        self.selected_model_idx = if let Some(position) = reanchored {
            position
        } else if on_custom_row && has_custom_row {
            visible_len
        } else {
            let current = self
                .visible_model_rows()
                .iter()
                .position(|row| self.is_current_route(row));
            match current {
                Some(position) => position,
                None if has_custom_row && self.query.trim().is_empty() => visible_len,
                None => self.selected_model_idx.min(visible_len.saturating_sub(1)),
            }
        };
        if !kept {
            if self.focus == Pane::Context {
                self.focus = Pane::Model;
            }
            self.select_effort_for_current_model();
        }
        self.settle_focus();
        self.refresh_preferences();
    }

    fn is_current_route(&self, row: &ModelPickerRow) -> bool {
        !self.nothing_chosen
            && row.external_agent.is_none()
            && row.id == self.initial_model
            && model_row_matches_route(row, self.initial_provider, &self.initial_provider_identity)
    }

    pub(super) fn accepts_unlisted_model_id(&self, query: &str) -> bool {
        query.bytes().any(|byte| byte.is_ascii_digit())
            && codewhale_runtime::catalog_cache::valid_catalog_model_id(query)
            && self
                .initial_identity
                .as_ref()
                .is_some_and(|identity| self.provider_accepts_custom_model(identity, query))
    }
}
