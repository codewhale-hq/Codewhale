use super::*;
use codewhale_engine::models_dev_live::{self, ModelsDevRefreshError, ModelsDevRefreshReport};
use codewhale_localization::Locale;
use tokio::sync::oneshot;

#[derive(Default)]
pub(crate) struct ModelListWatch {
    pub(crate) startup_recommendation: Option<(u64, u64)>,
    picker_revision: Option<(u64, u64)>,
    refresh: Option<oneshot::Receiver<ModelListRefresh>>,
    report_in_transcript: bool,
    migration_offered: std::collections::HashSet<std::path::PathBuf>,
    migration_check: Option<oneshot::Receiver<(std::path::PathBuf, bool)>>,
}

impl ModelListWatch {
    pub(crate) fn at_launch(config: &Config, fresh: bool) -> Self {
        use codewhale_engine::model_preference::{ModelPreference, preference};
        let watch = fresh
            && !config.environment_model_applied
            && config.project_model.is_none()
            && config.active_provider_identity().is_ok_and(|identity| {
                matches!(
                    preference(config, &identity),
                    ModelPreference::Recommended | ModelPreference::LatestFamily(_)
                )
            });
        Self {
            startup_recommendation: watch.then(codewhale_engine::provider_lake::catalog_revision),
            ..Self::default()
        }
    }

    pub(crate) fn is_checking(&self) -> bool {
        self.refresh.is_some()
    }
}

struct ModelListRefresh {
    list: Result<ModelsDevRefreshReport, ModelsDevRefreshError>,
    cloud: Option<String>,
}

pub(super) fn start_model_list_refresh(app: &mut App, config: &Config) {
    app.show_command_result(
        tr(app.ui_locale, MessageId::ModelListChecking).to_string(),
        StatusToastLevel::Info,
    );
    app.model_list.report_in_transcript = true;
    begin_refresh(app, config);
}

pub(super) fn refresh_from_picker(app: &mut App, config: &mut Config) {
    if app
        .view_stack
        .top_model_picker()
        .is_some_and(|picker| picker.agents_only())
    {
        crate::tui::external_agent::start_external_agent_discovery(app);
        return;
    }
    sync_config_provider_from_app(config, app);
    crate::tui::external_agent::start_external_agent_discovery(app);
    codewhale_engine::client::CodewhaleClient::spawn_local_provider_catalog_refresh(config);
    begin_refresh(app, config);
    refresh_open_model_picker(app, config, None);
    app.needs_redraw = true;
}

fn begin_refresh(app: &mut App, config: &Config) {
    if app.model_list.refresh.is_some() {
        return;
    }
    let (tx, rx) = oneshot::channel();
    app.model_list.refresh = Some(rx);
    let cloud_settings = config.cloud_facts_config().settings();
    codewhale_cloud_facts::configure(&cloud_settings);
    tokio::spawn(async move {
        let list = models_dev_live::refresh_report(true).await;
        let cloud = provider_refresh::refresh(&cloud_settings).await;
        let _ = tx.send(ModelListRefresh { list, cloud });
    });
}

pub(super) fn awaiting_first_message(app: &App) -> bool {
    app.model_list.startup_recommendation.is_some()
        && app.api_messages.is_empty()
        && app.pending_turn_route.is_none()
}

pub(super) fn refresh_startup_recommendation(app: &mut App, config: &Config) -> bool {
    let Some(previous) = app.model_list.startup_recommendation else {
        return false;
    };
    let changed = codewhale_engine::provider_lake::catalog_revision();
    if changed == previous {
        return false;
    }
    if !app.api_messages.is_empty()
        || app.external_agent.is_some()
        || app.cloud_thread.is_some()
        || app.auto_model
        || app.admitted_provider_identity().ok() != config.active_provider_identity().as_ref().ok()
    {
        app.model_list.startup_recommendation = None;
        return false;
    }
    app.model_list.startup_recommendation = Some(changed);
    let Ok(selected) = crate::launch_resume::interactive_launch_model(config) else {
        return false;
    };
    let selected = selected.unwrap_or_default();
    if selected == app.model {
        return false;
    }
    let key = app.provider_identity_for_persistence().to_owned();
    if app.model.is_empty()
        && codewhale_engine::provider_catalog_live::pin_missing_from_fresh_roster(
            config, &key, &selected,
        ) != Some(false)
    {
        return false;
    }
    if selected.is_empty() {
        app.provider_models.remove(&key);
        app.show_command_result(
            format!("{} /model", app.tr(MessageId::ModelPickerTitle)),
            StatusToastLevel::Warning,
        );
    } else {
        app.provider_models.insert(key, selected.clone());
    }
    app.set_model_selection(selected);
    app.model_list.startup_recommendation = Some(changed);
    app.update_model_compaction_budget();
    true
}

pub(super) async fn poll_model_list(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
) -> bool {
    let changed = refresh_startup_recommendation(app, config);
    let finished = poll_model_list_refresh(app, config) || changed;
    if finished && sync_active_session_after_catalog_refresh(app, config) {
        apply_model_and_compaction_update(
            engine_handle,
            app.compaction_config(),
            app.mode,
            app.active_route_limits,
        )
        .await;
    }
    poll_open_model_picker(app, config) || finished
}

fn poll_model_list_refresh(app: &mut App, config: &Config) -> bool {
    let Some(rx) = app.model_list.refresh.as_mut() else {
        return false;
    };
    let refreshed = match rx.try_recv() {
        Ok(refreshed) => Some(refreshed),
        Err(oneshot::error::TryRecvError::Empty) => return false,
        Err(oneshot::error::TryRecvError::Closed) => None,
    };
    app.model_list.refresh = None;
    let (message, level, cloud) = match refreshed {
        Some(ModelListRefresh { list, cloud }) => (
            model_list_refresh_message(app.ui_locale, &list),
            if list.is_ok() {
                StatusToastLevel::Success
            } else {
                StatusToastLevel::Warning
            },
            cloud,
        ),
        None => (
            app.tr(MessageId::ModelListRefreshStopped).into_owned(),
            StatusToastLevel::Warning,
            None,
        ),
    };
    if std::mem::take(&mut app.model_list.report_in_transcript) {
        app.add_message(HistoryCell::System {
            content: message.clone(),
        });
        if let Some(cloud) = cloud {
            app.add_message(HistoryCell::System { content: cloud });
        }
    } else if let Some(cloud) = cloud {
        tracing::debug!(target: "model_list", %cloud, "provider facts refresh settled");
    }
    app.show_command_result(message.clone(), level);
    refresh_open_model_picker(app, config, Some((message, level)));
    true
}

pub(super) fn model_list_refresh_message(
    locale: Locale,
    result: &Result<ModelsDevRefreshReport, ModelsDevRefreshError>,
) -> String {
    match result {
        Ok(report) => tr(
            locale,
            if report.changed {
                MessageId::ModelListUpdated
            } else {
                MessageId::ModelListUnchanged
            },
        )
        .replace("{source}", &report.source),
        Err(ModelsDevRefreshError::Disabled) => tr(locale, MessageId::ModelListRefreshOff)
            .replace("{variable}", models_dev_live::ENV_DISABLE_FETCH),
        Err(err) => {
            tr(locale, MessageId::ModelListRefreshFailed).replace("{error}", &err.to_string())
        }
    }
}

pub(super) fn poll_open_model_picker(app: &mut App, config: &Config) -> bool {
    if app.view_stack.top_kind() != Some(ModalKind::ModelPicker)
        || app
            .view_stack
            .top_model_picker()
            .is_some_and(|picker| picker.agents_only())
    {
        app.model_list.picker_revision = None;
        app.model_list.migration_check = None;
        return false;
    }
    let checking = app.model_list.is_checking();
    let check_changed = app
        .view_stack
        .top_model_picker()
        .is_some_and(|picker| picker.show_list_check(checking));
    let revision = codewhale_engine::provider_lake::catalog_revision();
    let changed = match app.model_list.picker_revision.replace(revision) {
        None => {
            models_dev_live::spawn_picker_refresh(config.catalog_auto_refresh_enabled());
            codewhale_engine::client::CodewhaleClient::spawn_local_provider_catalog_refresh(config);
            check_changed
        }
        Some(previous) if previous == revision => return poll_migration(app) || check_changed,
        Some(_) => refresh_open_model_picker(app, config, None),
    };
    app.model_list.migration_check = None;
    if let Some(path) = app
        .view_stack
        .top_model_picker()
        .and_then(|picker| picker.migration_marker())
        && !app.model_list.migration_offered.contains(&path)
        && let Ok(runtime) = tokio::runtime::Handle::try_current()
    {
        let (tx, rx) = oneshot::channel();
        app.model_list.migration_check = Some(rx);
        runtime.spawn(async move {
            let offered = tokio::fs::try_exists(&path).await.unwrap_or(false);
            let _ = tx.send((path, offered));
        });
    }
    changed
}

fn poll_migration(app: &mut App) -> bool {
    let Some(check) = &mut app.model_list.migration_check else {
        return false;
    };
    let result = match check.try_recv() {
        Err(oneshot::error::TryRecvError::Empty) => return false,
        result => result,
    };
    app.model_list.migration_check = None;
    let Ok((path, false)) = result else {
        return false;
    };
    if !app.view_stack.top_model_picker().is_some_and(|picker| {
        picker.migration_marker().as_ref() == Some(&path) && picker.offer_migration()
    }) {
        return false;
    }
    app.model_list.migration_offered.insert(path.clone());
    tokio::spawn(async move {
        if let Err(error) = remember_offer(&path).await {
            tracing::debug!(%error, "could not remember the model preference offer");
        }
    });
    true
}

async fn remember_offer(path: &std::path::Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    match tokio::fs::File::create_new(path).await {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

pub(super) async fn save_default(
    app: &mut App,
    config: &Config,
    identity: codewhale_runtime::config::ProviderIdentity,
    choice: codewhale_engine::model_preference::ModelPreference,
    resolved: String,
    route_selection: Option<codewhale_engine::model_inventory::RouteSelection>,
) {
    use codewhale_engine::model_preference::{
        ModelPreference, resolve_preference, save_preference,
    };
    use codewhale_localization::MessageId;
    use codewhale_runtime::safe_label::sanitize_persisted_route_label as safe;
    if matches!(&choice, ModelPreference::Pinned(model) if config.project_model.as_ref() == Some(model))
    {
        app.finish_route_step(
            app.tr(MessageId::ProjectModelNotSavedAsDefault)
                .replace("{model}", &safe(&resolved)),
            StatusToastLevel::Warning,
        );
        return;
    }
    let mut next = config.clone();
    let shown = safe(&resolved);
    let unavailable = app.tr(MessageId::ModelPreferenceUnavailable).into_owned();
    #[cfg(test)]
    let ticket = crate::test_support::env_scope_ticket();
    let saved = tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = crate::test_support::join_env_scope(ticket);
        if let Some(selection) = route_selection {
            codewhale_engine::model_inventory::resolve_inventory_selection(
                &next, &identity, &resolved, &selection,
            )?;
        }
        if resolve_preference(&next, &identity, &choice)? != resolved {
            return Err(unavailable);
        }
        save_preference(&mut next, &identity, choice)
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|value| value);
    match saved {
        Ok(()) => {
            app.pending_route_save = None;
            let mut message = app
                .tr(MessageId::ModelPreferenceSaved)
                .replace("{model}", &shown);
            let level = if let Some(model) = config.project_model.as_deref() {
                message.push_str(" · ");
                message.push_str(
                    &app.tr(MessageId::ProjectConfigStillPinsModel)
                        .replace("{model}", &safe(model)),
                );
                StatusToastLevel::Warning
            } else {
                StatusToastLevel::Success
            };
            app.finish_route_step(message, level);
        }
        Err(error) => app.finish_route_step(
            app.tr(MessageId::RouteSaveFailed)
                .replace("{error}", &error),
            StatusToastLevel::Error,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{buffer::Buffer, layout::Rect};

    fn screen(app: &App) -> String {
        let area = Rect::new(0, 0, 140, 40);
        let mut buf = Buffer::empty(area);
        app.view_stack.render(area, &mut buf);
        buf.content.iter().map(|cell| cell.symbol()).collect()
    }

    fn open_picker(root: &Path) -> (App, Config) {
        let config = Config::default();
        let mut app = App::new(crate::tui::test_support::test_tui_options(root), &config);
        app.ui_locale = Locale::En;
        app.view_stack
            .push(crate::tui::model_picker::ModelPickerView::new(
                &app, &config,
            ));
        (app, config)
    }

    #[tokio::test]
    async fn migration_receipt_survives_reopening_and_keeps_legacy_choices_intact() {
        let _lock = crate::test_support::lock_test_env();
        let root = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let path = codewhale_runtime::config::home_config_path().unwrap();
        let body = "provider = 'deepseek'\n[providers.deepseek]\nmodel = 'deepseek-v4-pro'\n";
        tokio::fs::write(&path, body).await.unwrap();
        let (mut first, _) = open_picker(root.path());
        let marker = first
            .view_stack
            .top_model_picker()
            .unwrap()
            .migration_marker()
            .unwrap();
        assert!(marker.starts_with(root.path()));
        assert!(!marker.to_string_lossy().contains("deepseek"));
        remember_offer(&marker).await.unwrap();
        let (mut second, _) = open_picker(root.path());
        let reopened = second
            .view_stack
            .top_model_picker()
            .unwrap()
            .migration_marker()
            .unwrap();
        assert!(tokio::fs::try_exists(reopened).await.unwrap());
        assert_eq!(tokio::fs::read_to_string(&path).await.unwrap(), body);
        tokio::fs::write(&path, body.replace("v4-pro", "v4-flash"))
            .await
            .unwrap();
        let (mut third, _) = open_picker(root.path());
        let another = third
            .view_stack
            .top_model_picker()
            .unwrap()
            .migration_marker()
            .unwrap();
        assert_ne!(marker, another);
        assert!(!tokio::fs::try_exists(another).await.unwrap());
    }

    #[tokio::test]
    async fn saving_a_policy_rechecks_the_preview_without_changing_the_live_conversation() {
        use codewhale_engine::model_preference::{ModelPreference, preference, resolve_preference};
        let _lock = crate::test_support::lock_test_env();
        let root = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let (mut app, config) = open_picker(root.path());
        app.current_session_id = Some("open-thread".into());
        app.model = "session-only".into();
        let identity = config
            .builtin_provider_identity(codewhale_config::ProviderKind::Deepseek)
            .unwrap();
        let path = codewhale_runtime::config::home_config_path().unwrap();
        let original = std::fs::read(&path).ok();
        let choice = ModelPreference::Recommended;
        save_default(
            &mut app,
            &config,
            identity.clone(),
            choice.clone(),
            "outdated-preview".into(),
            None,
        )
        .await;
        assert_eq!(std::fs::read(&path).ok(), original);
        for choice in [ModelPreference::Pinned("deepseek-v4-pro".into()), choice] {
            let resolved = resolve_preference(&config, &identity, &choice).unwrap();
            save_default(
                &mut app,
                &config,
                identity.clone(),
                choice.clone(),
                resolved,
                None,
            )
            .await;
            let store = codewhale_config::ConfigStore::load(Some(path.clone())).unwrap();
            let saved = codewhale_engine::route_preferences::saved_config(&store).unwrap();
            assert!(
                saved
                    .provider_config_for(&identity)
                    .unwrap()
                    .model_policy
                    .is_some()
            );
            assert_eq!(preference(&saved, &identity), choice);
            assert_eq!(app.model, "session-only");
            assert_eq!(app.current_session_id.as_deref(), Some("open-thread"));
        }
    }

    #[test]
    fn a_list_check_updates_an_open_preference_before_it_is_saved() {
        use codewhale_config::catalog as cat;
        use codewhale_engine::provider_catalog_live as live;
        let _lock = crate::test_support::lock_test_env();
        let _snapshot = codewhale_engine::provider_lake::lock_live_snapshot();
        let root = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        live::reset_cache_for_test();
        let config = Config::default().with_legacy_root(Some("configured".into()), None);
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(root.path()),
            &config,
        );
        app.ui_locale = Locale::En;
        app.view_stack
            .push(crate::tui::model_picker::ModelPickerView::new(
                &app, &config,
            ));
        let identity = config.active_provider_identity().unwrap();
        app.view_stack
            .handle_key(KeyEvent::new(KeyCode::Char('D'), KeyModifiers::NONE));
        assert!(screen(&app).contains("Recommended — "), "{}", screen(&app));
        live::record_success(cat::ProviderCatalogDelta {
            provider: identity.key.to_string(),
            base_url_fingerprint: cat::base_url_fingerprint(&config.base_url_for_route(&identity)),
            fetched_at: cat::now_unix(),
            offerings: vec![cat::CatalogOffering {
                provider: identity.key.to_string(),
                wire_model_id: "deepseek-v9.1-flash".into(),
                endpoint_key: "chat".into(),
                ..Default::default()
            }],
        });
        assert!(refresh_open_model_picker(&mut app, &config, None));
        let events = app
            .view_stack
            .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        live::reset_cache_for_test();
        assert!(
            matches!(events.as_slice(), [ViewEvent::ModelPreferenceSelected {
            choice: codewhale_engine::model_preference::ModelPreference::Recommended,
            resolved,
            ..
        }] if resolved == "deepseek-v9.1-flash"),
            "{events:?}"
        );
    }

    #[test]
    fn a_followed_family_waits_for_a_listed_model_before_sending() {
        use codewhale_config::catalog as cat;
        use codewhale_engine::provider_catalog_live as live;
        let _lock = crate::test_support::lock_test_env();
        let _snapshot = codewhale_engine::provider_lake::lock_live_snapshot();
        let root = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        live::reset_cache_for_test();
        let body = "provider = 'deepseek'\n[providers.deepseek]\nmodel_policy = 'latest_family'\nmodel_family = 'deepseek-pro'\n";
        let config = codewhale_runtime::config::parse_config_base(body).unwrap();
        let identity = config.active_provider_identity().unwrap();
        live::inventory_scope(&config, &identity).unwrap();
        let list = |id: &str| {
            live::record_success(cat::ProviderCatalogDelta {
                provider: "deepseek".into(),
                base_url_fingerprint: cat::base_url_fingerprint(
                    &config.base_url_for_route(&identity),
                ),
                fetched_at: cat::now_unix(),
                offerings: vec![cat::CatalogOffering {
                    provider: "deepseek".into(),
                    wire_model_id: id.into(),
                    endpoint_key: "chat".into(),
                    ..Default::default()
                }],
            });
        };
        list("deepseek-v9.1-flash");
        assert_eq!(
            crate::launch_resume::interactive_launch_model(&config).unwrap(),
            None
        );
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(root.path()),
            &config,
        );
        let send = |app: &mut App| {
            prepare_user_dispatch(app, &config, QueuedMessage::new("hello".to_owned(), None))
        };
        assert!(send(&mut app).unwrap_err().to_string().contains("/model"));
        assert!(app.model.is_empty());
        list("deepseek-v9.1-pro");
        assert_eq!(send(&mut app).unwrap().app_model, "deepseek-v9.1-pro");
        live::reset_cache_for_test();
    }

    #[test]
    fn a_missing_recommendation_is_named_at_startup_and_offers_another_choice() {
        use codewhale_config::catalog as cat;
        use codewhale_engine::provider_catalog_live as live;
        let _lock = crate::test_support::lock_test_env();
        let _snapshot = codewhale_engine::provider_lake::lock_live_snapshot();
        let root = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let body = "provider = 'deepseek'\n[providers.deepseek]\nmodel_policy = 'recommended'\n";
        std::fs::write(codewhale_runtime::config::home_config_path().unwrap(), body).unwrap();
        live::reset_cache_for_test();
        let config = codewhale_runtime::config::parse_config_base(body).unwrap();
        let identity = config.active_provider_identity().unwrap();
        live::inventory_scope(&config, &identity).unwrap();
        let old = codewhale_engine::model_preference::launch_model(&config);
        let mut early = App::new(
            crate::tui::test_support::test_tui_options(root.path()),
            &config,
        );
        assert_eq!(early.model, old);
        live::record_success(cat::ProviderCatalogDelta {
            provider: "deepseek".into(),
            base_url_fingerprint: cat::base_url_fingerprint(&config.base_url_for_route(&identity)),
            fetched_at: cat::now_unix(),
            offerings: vec![cat::CatalogOffering {
                provider: "deepseek".into(),
                wire_model_id: "deepseek-v9.1-pro".into(),
                endpoint_key: "chat".into(),
                ..Default::default()
            }],
        });
        assert_eq!(
            crate::launch_resume::interactive_launch_model(&config).unwrap(),
            None
        );
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(root.path()),
            &config,
        );
        app.ui_locale = Locale::En;
        let notice = app
            .status_toasts
            .iter()
            .find(|notice| notice.text.contains(&old))
            .map(|notice| notice.text.clone());
        assert!(
            notice
                .as_deref()
                .is_some_and(|text| text.contains(&old) && text.contains("no longer listed")),
            "{notice:?}"
        );
        let send = |app: &mut App| {
            prepare_user_dispatch(app, &config, QueuedMessage::new("hello".to_owned(), None))
        };
        for fresh in [&mut app, &mut early] {
            let error = send(fresh).unwrap_err().to_string();
            assert!(error.contains("/model"), "{error}");
            assert!(fresh.model.is_empty());
            assert!(!fresh.provider_models.contains_key("deepseek"));
            assert!(fresh.api_messages.is_empty());
        }
        let mut picker = crate::tui::model_picker::ModelPickerView::new(&app, &config);
        assert!(picker.offer_migration());
        app.view_stack.push(picker);
        let text = screen(&app);
        let mut options = crate::tui::test_support::test_tui_options(root.path());
        options.resume_session_id = Some("prior".into());
        options.model = old.clone();
        let mut resumed = App::new(options, &config);
        assert_eq!(send(&mut resumed).unwrap().app_model, old);
        let pinned = codewhale_runtime::config::parse_config_base(&body.replace(
            "model_policy = 'recommended'",
            &format!("model_policy = 'pinned'\nmodel = '{old}'"),
        ))
        .unwrap();
        assert_eq!(
            crate::launch_resume::interactive_launch_model(&pinned).unwrap(),
            Some(old.clone())
        );
        app.set_model_selection("deepseek-v9.1-pro".into());
        assert_eq!(send(&mut app).unwrap().app_model, "deepseek-v9.1-pro");
        live::record_success(cat::ProviderCatalogDelta {
            provider: "deepseek".into(),
            base_url_fingerprint: cat::base_url_fingerprint(&config.base_url_for_route(&identity)),
            fetched_at: cat::now_unix(),
            offerings: vec![cat::CatalogOffering {
                provider: "deepseek".into(),
                wire_model_id: "deepseek-v9.1-flash".into(),
                endpoint_key: "chat".into(),
                ..Default::default()
            }],
        });
        assert_eq!(send(&mut early).unwrap().app_model, "deepseek-v9.1-flash");
        assert_eq!(send(&mut app).unwrap().app_model, "deepseek-v9.1-pro");
        live::reset_cache_for_test();
        for words in [old.as_str(), "no longer listed", "Choose another model"] {
            assert!(text.contains(words), "{text}");
        }
        assert!(!text.contains("Use recommended"), "{text}");
    }

    #[tokio::test]
    async fn ctrl_r_checks_for_new_models_and_shows_progress_and_the_result() {
        let _lock = crate::test_support::lock_test_env();
        let root = tempfile::tempdir().expect("home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let _offline =
            crate::test_support::EnvVarGuard::set(models_dev_live::ENV_DISABLE_FETCH, "1");
        for (list, shown) in [
            (
                Err(ModelsDevRefreshError::Network("fixture outage".to_string())),
                "outage",
            ),
            (
                Ok(ModelsDevRefreshReport {
                    offering_count: 1,
                    source: "fixture list".to_string(),
                    changed: false,
                }),
                "Checked fixture list.",
            ),
        ] {
            let (mut app, mut config) = open_picker(root.path());
            let events = app
                .view_stack
                .handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
            assert!(matches!(events.as_slice(), [ViewEvent::ModelPickerRefresh]));
            assert!(!app.model_list.is_checking());
            refresh_from_picker(&mut app, &mut config);
            assert!(app.model_list.is_checking(), "Ctrl+R starts a real check");
            let text = screen(&app);
            assert!(text.contains("Checking for new models"), "{text}");

            app.view_stack
                .handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            let text = screen(&app);
            assert!(text.contains("Checking for new models"), "{text}");

            let (tx, rx) = oneshot::channel();
            app.model_list.refresh = Some(rx);
            assert!(!poll_model_list_refresh(&mut app, &config));
            assert!(tx.send(ModelListRefresh { list, cloud: None }).is_ok());
            let lines = app.history.len();
            assert!(poll_model_list_refresh(&mut app, &config));
            let text = screen(&app);
            assert!(text.contains(shown), "{text}");
            assert!(!text.contains("Checking for new models"), "{text}");
            assert_eq!(app.history.len(), lines);
        }
    }

    #[tokio::test]
    async fn a_check_that_stops_early_says_so() {
        let _lock = crate::test_support::lock_test_env();
        let root = tempfile::tempdir().expect("home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        for in_transcript in [false, true] {
            let (mut app, config) = open_picker(root.path());
            let (tx, rx) = oneshot::channel();
            app.model_list.refresh = Some(rx);
            app.model_list.report_in_transcript = in_transcript;
            let lines = app.history.len();
            drop(tx);
            assert!(poll_model_list_refresh(&mut app, &config));
            assert!(!app.model_list.is_checking());
            let text = screen(&app);
            assert!(text.contains("check for new models stopped"), "{text}");
            assert_eq!(app.history.len(), lines + usize::from(in_transcript));
        }
    }

    #[tokio::test]
    async fn a_picker_opened_during_a_check_follows_it() {
        let _lock = crate::test_support::lock_test_env();
        let root = tempfile::tempdir().expect("home");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let _offline =
            crate::test_support::EnvVarGuard::set(models_dev_live::ENV_DISABLE_FETCH, "1");
        let (mut app, config) = open_picker(root.path());
        let (_tx, rx) = oneshot::channel();
        app.model_list.refresh = Some(rx);
        assert!(poll_open_model_picker(&mut app, &config));
        assert!(screen(&app).contains("Checking for new models"));
        app.model_list.refresh = None;
        assert!(poll_open_model_picker(&mut app, &config));
        assert!(!screen(&app).contains("Checking for new models"));
    }
}
