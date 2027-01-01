use std::borrow::Cow;

use codewhale_config::ProviderKind;
use codewhale_config::provider::CredentialAcquisition;
use codewhale_localization::MessageId;
use codewhale_runtime::config::provider_is_configured;

use super::{ProviderDashboardRow, ProviderListView, ProviderPickerView, suggested_provider_rank};
use crate::tui::app::App;

pub struct ActiveProvider {
    pub(super) provider: ProviderKind,
    pub(super) nothing_chosen: bool,
}

impl From<&App> for ActiveProvider {
    fn from(app: &App) -> Self {
        Self {
            provider: app.api_provider,
            nothing_chosen: app.nothing_chosen(),
        }
    }
}

#[cfg(test)]
impl From<ProviderKind> for ActiveProvider {
    fn from(provider: ProviderKind) -> Self {
        Self {
            provider,
            nothing_chosen: false,
        }
    }
}

pub(super) fn sort_rows(rows: &mut [ProviderDashboardRow]) {
    rows.sort_by(|a, b| {
        b.is_configured
            .cmp(&a.is_configured)
            .then_with(|| (b.is_configured && b.is_active).cmp(&(a.is_configured && a.is_active)))
            .then_with(|| {
                suggested_provider_rank(&a.provider_id)
                    .unwrap_or(usize::MAX)
                    .cmp(&suggested_provider_rank(&b.provider_id).unwrap_or(usize::MAX))
            })
            .then_with(|| {
                a.display_name
                    .to_ascii_lowercase()
                    .cmp(&b.display_name.to_ascii_lowercase())
            })
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
}

pub(super) fn first_view(rows: &[ProviderDashboardRow]) -> ProviderListView {
    if rows.iter().any(|row| {
        row.is_configured
            && row.provider.provider().credential_help().acquisition
                != CredentialAcquisition::LocalOptional
    }) {
        ProviderListView::Configured
    } else {
        ProviderListView::Catalog
    }
}

impl ProviderPickerView {
    #[must_use]
    pub(crate) fn first_connection(mut self, target: Option<ProviderKind>) -> Self {
        self.show_all_providers = true;
        if target.is_none() {
            self.view = ProviderListView::Catalog;
            self.toggle_row_selected = false;
        }
        if let Some(kind) = target
            && let Some(identity) = self.selected_identity()
            && identity.provider == kind
            && identity.key.as_str() == kind.as_str()
            && !self.route_config.provider_uses_custom_endpoint(&identity)
            && self.selected_route_allows_setup()
        {
            self.begin_setup();
        }
        self
    }

    #[must_use]
    pub(crate) fn with_local_scope(mut self, local: bool) -> Self {
        if local {
            self.show_local_routes();
        }
        self
    }

    pub(super) fn unmark_built_in_default(&mut self) {
        let Some(row) = self.rows.iter_mut().find(|row| row.is_active) else {
            return;
        };
        let saved = row
            .identity
            .as_ref()
            .and_then(|identity| self.route_config.provider_config_for(identity));
        row.is_configured = provider_is_configured(row.provider, false, false, saved, false);
        row.is_active = false;
        sort_rows(&mut self.rows);
        self.view = first_view(&self.rows);
        self.selected_idx = (0..self.rows.len())
            .find(|idx| self.row_visible(*idx))
            .unwrap_or(0);
    }

    pub(super) fn onboarding_title(&self) -> Cow<'static, str> {
        self.tr(if self.view == ProviderListView::Local {
            MessageId::ConnectionSetupLocalTitle
        } else {
            MessageId::OnboardProviderTitle
        })
    }
}

#[cfg(test)]
mod tests {
    use codewhale_config::ProviderKind;
    use codewhale_config::provider::CredentialAcquisition;
    use codewhale_localization::Locale;
    use codewhale_runtime::config::Config;

    use super::super::ProviderPickerView;
    use super::ActiveProvider;

    #[test]
    fn first_connection_opens_native_auth_only_for_the_requested_provider() {
        use super::super::Stage;

        let config = Config::default();
        let open = |kind: Option<ProviderKind>| {
            let active = ActiveProvider {
                provider: ProviderKind::Deepseek,
                nothing_chosen: true,
            };
            ProviderPickerView::new_for_onboarding(
                active,
                kind.map(|provider| provider.as_str().into()),
                &config,
                None,
            )
            .first_connection(kind)
        };
        let mut all = open(None);
        assert!(all.show_all_providers);
        assert!(all.last_row().is_none());
        assert_eq!(all.visible_row_count(), all.rows.len());
        all.update_query("xai".to_owned());
        assert!(all.visible_row_count() > 0 && all.visible_row_count() < all.rows.len());
        assert!(all.last_row().is_none());
        assert_eq!(all.stage, Stage::List);
        for (kind, stage) in [
            (ProviderKind::OpenaiCodex, Stage::ChatgptAuthChoice),
            (ProviderKind::Xai, Stage::SubscriptionAuthChoice),
        ] {
            let picker = open(Some(kind));
            assert!(picker.onboarding_mode);
            assert_eq!(
                picker.selected_identity().unwrap().key.as_str(),
                kind.as_str()
            );
            assert_eq!(picker.stage, stage);
        }
        let unrelated = open(None).first_connection(Some(ProviderKind::Xai));
        assert_eq!(unrelated.stage, Stage::List);
    }

    #[test]
    fn the_built_in_default_is_neither_active_nor_preselected_until_chosen() {
        let _lock = crate::test_support::lock_test_env();
        let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
        let config = Config::default();
        let active = |nothing_chosen| ActiveProvider {
            provider: ProviderKind::Deepseek,
            nothing_chosen,
        };
        let open = |nothing_chosen| ProviderPickerView::new(active(nothing_chosen), &config);
        let deepseek = |picker: &ProviderPickerView| {
            picker
                .rows
                .iter()
                .position(|row| row.provider == ProviderKind::Deepseek)
                .expect("DeepSeek row")
        };

        let chosen = open(false);
        let row = &chosen.rows[deepseek(&chosen)];
        assert!(row.is_active && row.is_configured);
        assert_eq!(chosen.selected_provider(), ProviderKind::Deepseek);

        let unchosen = open(true);
        let row = &unchosen.rows[deepseek(&unchosen)];
        assert!(!row.is_active && !row.is_configured);
        assert!(unchosen.rows.iter().all(|row| !row.is_active));
        assert_ne!(unchosen.selected_provider(), ProviderKind::Deepseek);
        assert_eq!(unchosen.selected_idx, 0);

        let asked_for =
            ProviderPickerView::new_for_setup(active(true), Some("deepseek".into()), &config, None);
        assert_eq!(asked_for.selected_provider(), ProviderKind::Deepseek);
    }

    #[test]
    fn the_local_list_has_no_hosted_provider_and_says_where_the_models_run() {
        let config = Config::default();
        let open = |local| {
            ProviderPickerView::new_for_onboarding(ProviderKind::Deepseek, None, &config, None)
                .with_locale(Locale::En)
                .with_local_scope(local)
        };
        let is_local = |provider: ProviderKind| {
            provider.provider().credential_help().acquisition
                == CredentialAcquisition::LocalOptional
        };

        let local = open(true);
        assert_eq!(local.onboarding_title(), "Choose a model on this computer");
        let rows = local.filtered_rows();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|(_, row)| is_local(row.provider)));
        assert!(is_local(local.selected_provider()));

        let all = open(false);
        assert_eq!(all.onboarding_title(), "Choose your model provider");
        let rows = all.filtered_rows();
        assert!(rows.iter().any(|(_, row)| is_local(row.provider)));
        assert!(rows.iter().any(|(_, row)| !is_local(row.provider)));
    }
}
