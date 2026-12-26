use codewhale_runtime::config::{Config, ProviderIdentity};

use super::{
    DefaultSection, ModelPickerPurpose, ModelPickerRow, ModelPickerView, model_row_matches_route,
    row_provider_identity,
};
use crate::tui::app::App;

impl ModelPickerView {
    fn hides_unchosen_route(&self) -> bool {
        self.nothing_chosen && self.purpose == ModelPickerPurpose::Session
    }

    pub(super) fn row_is_current(&self, row: &ModelPickerRow) -> bool {
        self.initial_external_agent_id.is_none()
            && !self.hides_unchosen_route()
            && row.id == self.initial_model
            && model_row_matches_route(row, self.initial_provider, &self.initial_provider_identity)
    }
}

pub(super) fn other_chosen_providers(
    config: &Config,
    current: Option<&ProviderIdentity>,
) -> Vec<ProviderIdentity> {
    codewhale_engine::route_choice::chosen_providers(config)
        .into_iter()
        .filter(|identity| Some(identity) != current)
        .collect()
}

pub(super) fn hide_unchosen_route(rows: &mut [ModelPickerRow], app: &App) {
    if !app.nothing_chosen() {
        return;
    }
    let unchosen = app.provider_identity_for_persistence();
    for row in rows {
        if row_provider_identity(row) == Some(unchosen)
            && matches!(
                row.default_rank,
                Some((DefaultSection::Current | DefaultSection::Roster, _))
            )
        {
            row.default_rank = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use codewhale_config::ProviderKind;
    use codewhale_runtime::config::Config;

    use super::super::{ModelListView, ModelPickerView};
    use crate::tui::app::App;

    #[test]
    fn a_new_setup_lists_no_current_model_until_a_provider_is_chosen() {
        let config = Config::default();
        let workspace = tempfile::tempdir().unwrap();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(workspace.path()),
            &config,
        );
        app.set_provider_identity(ProviderKind::Deepseek, "deepseek");
        app.model = "deepseek-v4-pro".to_string();
        app.auto_model = false;
        app.pinned_models.clear();
        app.model_picker_memory = None;
        app.route_usage = Default::default();
        app.onboarding_needs_api_key = true;
        app.startup_route_configured = false;
        app.route_was_in_use = false;
        app.api_key_env_only = false;
        let lists_deepseek = |picker: &ModelPickerView| {
            picker
                .visible_model_rows()
                .iter()
                .any(|row| row.provider == Some(ProviderKind::Deepseek))
        };

        let marks_current = |picker: &ModelPickerView| {
            picker
                .model_rows
                .iter()
                .any(|row| row.id == "deepseek-v4-pro" && picker.row_is_current(row))
        };

        let mut picker = ModelPickerView::new(&app, &config);
        assert!(!lists_deepseek(&picker));
        assert!(picker.custom_model_row().is_none());
        assert!(!marks_current(&picker));
        picker.view = ModelListView::Catalog;
        *picker.projection.get_mut() = None;
        assert!(lists_deepseek(&picker));

        app.startup_route_configured = true;
        let picker = ModelPickerView::new(&app, &config);
        assert!(lists_deepseek(&picker));
        assert!(marks_current(&picker));
    }

    #[test]
    fn the_automatic_row_names_whoever_receives_the_request() {
        use codewhale_runtime::config::{AutoConfig, AutoRouterConfig};

        let workspace = tempfile::tempdir().unwrap();
        let app = App::new(
            crate::tui::test_support::test_tui_options(workspace.path()),
            &Config::default(),
        );
        for cross_provider in [false, true] {
            let router = AutoRouterConfig {
                provider: Some("zai".to_string()),
                model: Some("glm-5-turbo".to_string()),
                ..Default::default()
            };
            let mut config = Config::default();
            config.auto = Some(AutoConfig {
                cost_saving: None,
                cross_provider: Some(cross_provider),
                router: Some(router),
            });
            config.providers.get_or_insert_default().zai.api_key = Some("fixture-key".to_string());
            let hint = super::super::auto_picker_hint(&app, &config);
            assert!(hint.contains("glm-5-turbo"), "{hint}");
            assert!(!hint.contains("deepseek-flash"), "{hint}");
            assert!(!hint.contains("{provider}"), "{hint}");
        }
    }
}
