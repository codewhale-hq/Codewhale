//! Shared writer for `/fleet add` and save-in-role from `/fleet workers` (#5915).
//!
//! Both surfaces write through `codewhale_engine::fleet::members` to the same
//! selected Fleet file, after checking the live provider and catalog. A save
//! from a worker row carries the Fleet source it was opened against so a
//! concurrent edit cannot be overwritten.

use codewhale_localization::{MessageId, tr};
use codewhale_runtime::config::Config;

use crate::commands::{fleet_catalog_rejection, fleet_provider_rejection};
use crate::tui::app::{App, StatusToastLevel};

/// Outcome of a Fleet membership write.
#[derive(Debug)]
pub(super) enum FleetAddOutcome {
    Written(String),
    Unchanged(String),
    Rejected(String),
}

impl FleetAddOutcome {
    pub(super) fn receipt(&self) -> &str {
        match self {
            Self::Written(text) | Self::Unchanged(text) | Self::Rejected(text) => text,
        }
    }
}

/// Apply one `AppAction::FleetAddModel` or save-in-role write and return the
/// localized outcome. `expected_source` is `None` for ordinary commands and
/// the read Fleet file text for a save-in-role.
pub(super) async fn apply_fleet_add_model(
    app: &mut App,
    config: &Config,
    provider: &str,
    model: &str,
    roles: &[String],
    expected_source: Option<&str>,
) -> FleetAddOutcome {
    use codewhale_engine::fleet::members::{FleetModelChange, change_receipt};

    let locale = app.ui_locale;
    let rejection = fleet_provider_rejection(app, config, provider)
        .or_else(|| fleet_catalog_rejection(locale, provider, model));
    match rejection {
        Some(rejection) => FleetAddOutcome::Rejected(rejection),
        None => {
            let workspace = app.workspace.clone();
            let route = (provider.to_owned(), model.to_owned());
            let roles = roles.to_vec();
            let expected_source = expected_source.map(str::to_owned);
            let result = codewhale_runtime::runtime_control::owner_work(move || {
                let (provider, model) = route;
                let expected = expected_source.as_deref();
                Ok(if roles.len() == 1 && expected.is_some() {
                    codewhale_engine::fleet::members::save_worker_model_in_role(
                        &workspace, &provider, &model, &roles[0], expected,
                    )
                } else {
                    codewhale_engine::fleet::members::add_fleet_model_checked(
                        &workspace, &provider, &model, &roles, expected,
                    )
                })
            })
            .await;
            match result {
                Err(error) => FleetAddOutcome::Rejected(
                    tr(locale, MessageId::FleetAddFailed).replace("{error}", &error.to_string()),
                ),
                Ok(Ok(change)) => {
                    let unchanged = matches!(change, FleetModelChange::Unchanged { .. });
                    if !unchanged {
                        app.fleet_roster_stale = true;
                    }
                    let receipt = change_receipt(locale, provider, model, &change);
                    if unchanged {
                        FleetAddOutcome::Unchanged(receipt)
                    } else {
                        FleetAddOutcome::Written(receipt)
                    }
                }
                Ok(Err(error)) => FleetAddOutcome::Rejected(
                    tr(locale, MessageId::FleetAddFailed)
                        .replace("{error}", &error.message(locale)),
                ),
            }
        }
    }
}

pub(super) async fn apply(
    app: &mut App,
    config: &Config,
    provider: &str,
    model: &str,
    role: &str,
    agent_id: &str,
) {
    use codewhale_engine::fleet::members::FleetModelError;
    use codewhale_engine::fleet::store::{FleetStoreError, resolve_selected_fleet};

    let locale = app.ui_locale;
    let workspace = app.workspace.clone();
    #[cfg(test)]
    let ticket = crate::test_support::env_scope_ticket();
    let expected_source = tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = crate::test_support::join_env_scope(ticket);
        let selected = resolve_selected_fleet(&workspace)?.ok_or_else(|| {
            FleetStoreError::Invalid(tr(locale, MessageId::FleetModelErrorNoSelection).into_owned())
        })?;
        std::fs::read_to_string(&selected.path).map_err(|error| FleetStoreError::Io {
            path: selected.path.display().to_string(),
            message: error.to_string(),
        })
    })
    .await
    .unwrap_or_else(|error| Err(FleetStoreError::Invalid(error.to_string())));
    let expected_source = match expected_source {
        Ok(source) => source,
        Err(error) => {
            let receipt = tr(locale, MessageId::FleetAddFailed)
                .replace("{error}", &FleetModelError::Store(error).message(locale));
            app.push_status_toast(
                format!("{agent_id} · {receipt}"),
                StatusToastLevel::Error,
                Some(6_000),
            );
            app.needs_redraw = true;
            return;
        }
    };
    let outcome = apply_fleet_add_model(
        app,
        config,
        provider,
        model,
        &[role.to_string()],
        Some(&expected_source),
    )
    .await;
    let (level, label) = match outcome {
        FleetAddOutcome::Written(receipt) => (StatusToastLevel::Success, receipt),
        FleetAddOutcome::Unchanged(receipt) => (StatusToastLevel::Info, receipt),
        FleetAddOutcome::Rejected(receipt) => {
            (StatusToastLevel::Error, format!("{agent_id} · {receipt}"))
        }
    };
    app.push_status_toast(label, level, Some(6_000));
    app.needs_redraw = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::fleet::store::{
        FleetFile, FleetScope, load_fleet_at, resolve_selected_fleet, save_fleet, set_selected,
    };

    fn configured() -> Config {
        let mut config = Config::default();
        for provider in [
            codewhale_config::ProviderKind::Openrouter,
            codewhale_config::ProviderKind::Openai,
        ] {
            config
                .provider_config_for_mut(&config.test_identity_for_kind(provider))
                .unwrap()
                .api_key = Some("fixture-key".to_string());
        }
        let providers = config.providers.get_or_insert_with(Default::default);
        for name in ["route-a", "route-b"] {
            providers.custom.insert(
                name.to_string(),
                codewhale_runtime::config::ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    base_url: Some(format!("https://{name}.example.test/v1")),
                    api_key: Some("fixture-key".to_string()),
                    ..Default::default()
                },
            );
        }
        config
    }

    fn workspace_app() -> (
        tempfile::TempDir,
        crate::test_support::EnvVarGuard,
        std::path::PathBuf,
        App,
        Config,
    ) {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = temp.path().join("home");
        let guard = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.as_os_str());
        let workspace = temp.path().join("repo");
        std::fs::create_dir_all(&workspace).expect("workspace");
        crate::test_support::trust_workspace(&workspace);
        let config = configured();
        let app = App::new(
            crate::tui::test_support::test_tui_options(workspace.clone()),
            &config,
        );
        (temp, guard, workspace, app, config)
    }

    fn selected_fleet_path(workspace: &std::path::Path, name: &str) -> std::path::PathBuf {
        let fleet = FleetFile::new(name.to_string(), None).expect("fleet");
        let path = save_fleet(&fleet, FleetScope::Workspace, workspace).expect("save");
        set_selected(&fleet.name, FleetScope::Workspace, workspace).expect("select");
        path
    }

    #[tokio::test]
    async fn save_in_role_uses_the_selected_fleet_from_the_worker_view() {
        let _lock = crate::test_support::lock_test_env();
        let (_temp, _home, workspace, mut app, config) = workspace_app();
        let path = selected_fleet_path(&workspace, "Workers");
        app.ui_locale = codewhale_localization::Locale::Ja;
        apply(
            &mut app,
            &config,
            "openrouter",
            "qwen/qwen3.7-plus",
            "reviewer",
            "worker-1",
        )
        .await;
        let (fleet, _) = load_fleet_at(&path).expect("reload selected Fleet");
        let member = fleet.member("reviewer").expect("saved role");
        assert_eq!(member.provider.as_deref(), Some("openrouter"));
        assert_eq!(member.model.as_deref(), Some("qwen/qwen3.7-plus"));
        let receipt = tr(app.ui_locale, MessageId::FleetModelAddedAs)
            .replace("{roles}", "reviewer")
            .replace("{route}", "openrouter/qwen/qwen3.7-plus")
            .replace("{fleet}", "Workers");
        assert_eq!(app.status_toasts.back().unwrap().text, receipt);
        apply(
            &mut app,
            &config,
            "openrouter",
            "qwen/qwen3.7-plus",
            "reviewer",
            "worker-1",
        )
        .await;
        let receipt = tr(app.ui_locale, MessageId::FleetModelUnchanged)
            .replace(
                "{reason}",
                &tr(app.ui_locale, MessageId::FleetModelReasonAlreadyPresent),
            )
            .replace("{route}", "openrouter/qwen/qwen3.7-plus")
            .replace("{fleet}", "Workers");
        assert_eq!(app.status_toasts.back().unwrap().text, receipt);
        apply(
            &mut app,
            &config,
            "missing-provider",
            "missing-model",
            "reviewer",
            "worker-1",
        )
        .await;
        assert!(
            app.status_toasts
                .back()
                .unwrap()
                .text
                .starts_with("worker-1 · ")
        );
        assert!(app.fleet_roster_stale);
    }

    #[tokio::test]
    async fn save_in_role_persists_reloads_and_rejects_stale_sources_and_overwritten_roles() {
        let _lock = crate::test_support::lock_test_env();
        let (_temp, _home, workspace, mut app, config) = workspace_app();
        let path = selected_fleet_path(&workspace, "Workers");
        let source = std::fs::read_to_string(&path).expect("source");

        let outcome = apply_fleet_add_model(
            &mut app,
            &config,
            "openrouter",
            "qwen/qwen3.7-plus",
            &["reviewer".to_string()],
            Some(&source),
        )
        .await;
        assert!(
            matches!(outcome, FleetAddOutcome::Written(_)),
            "{outcome:?}"
        );
        assert!(app.fleet_roster_stale);
        let (fleet, _) = load_fleet_at(&path).expect("reload");
        let member = fleet.member("reviewer").expect("role member");
        assert_eq!(member.provider.as_deref(), Some("openrouter"));
        assert_eq!(member.model.as_deref(), Some("qwen/qwen3.7-plus"));

        let changed = format!("{source}\n# concurrent editor\n");
        std::fs::write(&path, &changed).expect("external edit");
        let rejected = apply_fleet_add_model(
            &mut app,
            &config,
            "openrouter",
            "qwen/qwen3.7-plus",
            &["explorer".to_string()],
            Some(&source),
        )
        .await;
        assert!(
            matches!(rejected, FleetAddOutcome::Rejected(_)),
            "{rejected:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), changed);

        let fresh = std::fs::read_to_string(&path).expect("fresh");
        let recovered = apply_fleet_add_model(
            &mut app,
            &config,
            "openrouter",
            "qwen/qwen3.7-plus",
            &["reviewer".to_string()],
            Some(&fresh),
        )
        .await;
        assert!(
            matches!(recovered, FleetAddOutcome::Written(_)),
            "{recovered:?}"
        );
        let current = std::fs::read_to_string(&path).expect("current");
        let rejected = apply_fleet_add_model(
            &mut app,
            &config,
            "openai",
            "gpt-5.6",
            &["reviewer".to_string()],
            Some(&current),
        )
        .await;
        let FleetAddOutcome::Rejected(message) = &rejected else {
            panic!("expected a rejected conflicting role pin, got {rejected:?}");
        };
        assert!(message.contains("already pinned"), "{message}");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), current);
    }

    #[tokio::test]
    async fn save_in_role_preserves_same_model_name_on_two_providers_and_rejects_unconfigured() {
        let _lock = crate::test_support::lock_test_env();
        let (_temp, _home, workspace, mut app, config) = workspace_app();
        let path = selected_fleet_path(&workspace, "Exact routes");
        for (provider, role) in [("route-a", "reviewer"), ("route-b", "explorer")] {
            let source = std::fs::read_to_string(&path).expect("source");
            let outcome = apply_fleet_add_model(
                &mut app,
                &config,
                provider,
                "shared-wire-model",
                &[role.to_string()],
                Some(&source),
            )
            .await;
            assert!(
                matches!(outcome, FleetAddOutcome::Written(_)),
                "{outcome:?}"
            );
        }
        let (fleet, _) = load_fleet_at(&path).expect("reload");
        assert_eq!(
            fleet.member("reviewer").unwrap().provider.as_deref(),
            Some("route-a")
        );
        assert_eq!(
            fleet.member("explorer").unwrap().provider.as_deref(),
            Some("route-b")
        );
        assert!(resolve_selected_fleet(&workspace).expect("ok").is_some());
        let source = std::fs::read_to_string(&path).expect("source");
        let rejected = apply_fleet_add_model(
            &mut app,
            &config,
            "unconfigured-provider",
            "shared-wire-model",
            &["planner".to_string()],
            Some(&source),
        )
        .await;
        assert!(
            matches!(rejected, FleetAddOutcome::Rejected(_)),
            "{rejected:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), source);
    }
}
