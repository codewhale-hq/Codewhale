use codewhale_runtime::config::{Config, ProviderIdentity, explicit_launch_provider_override};

use crate::tui::app::App;

fn names_a_provider(config: &Config) -> bool {
    config
        .provider
        .as_deref()
        .is_some_and(|named| named != codewhale_config::ProviderKind::default().as_str())
}

pub(crate) fn chosen_at_launch(config: &Config) -> Option<ProviderIdentity> {
    let provenance = config.route_provenance;
    let named = explicit_launch_provider_override().is_some()
        || provenance.provider_from_saved_selection
        || (names_a_provider(config) && !provenance.provider_from_env);
    (named && !provenance.provider_from_managed)
        .then(|| config.active_provider_identity().ok())
        .flatten()
}

impl App {
    pub(crate) fn record_provider_choice(&mut self) {
        self.provider_choice.clone_from(&self.provider_identity);
    }

    pub(crate) fn current_provider_is_chosen(&self) -> bool {
        self.provider_choice
            .as_ref()
            .zip(self.provider_identity.as_ref())
            .is_some_and(|(chosen, current)| {
                chosen.provider == current.provider && chosen.key == current.key
            })
    }
}

pub(crate) fn chosen_provider(app: &App, config: &Config) -> Option<String> {
    if !app.current_provider_is_chosen()
        || app.onboarding_needs_api_key
        || app.external_agent.is_some()
    {
        return None;
    }
    app.provider_identity
        .as_ref()
        .filter(|identity| codewhale_engine::provider_readiness::has_api_key_for(config, identity))
        .map(|identity| identity.key.to_string())
}

pub(crate) fn switch_failed_receipt(app: &App, config: &Config, requested: &str) -> String {
    let notice = crate::tui::notices::provider_switch_failed(
        app.ui_locale,
        requested,
        chosen_provider(app, config).as_deref(),
        String::new(),
    );
    if notice.body.is_empty() {
        notice.title
    } else {
        format!("{} · {}", notice.title, notice.body)
    }
}
