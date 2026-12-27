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
pub(super) fn apply_fleet_add_model(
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
            let result = if roles.len() == 1 && expected_source.is_some() {
                codewhale_engine::fleet::members::save_worker_model_in_role(
                    &app.workspace,
                    provider,
                    model,
                    &roles[0],
                    expected_source,
                )
            } else {
                codewhale_engine::fleet::members::add_fleet_model_checked(
                    &app.workspace,
                    provider,
                    model,
                    roles,
                    expected_source,
                )
            };
            match result {
                Ok(change) => {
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
                Err(error) => FleetAddOutcome::Rejected(
                    tr(locale, MessageId::FleetAddFailed)
                        .replace("{error}", &error.message(locale)),
                ),
            }
        }
    }
}

pub(super) fn apply(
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
    let expected_source = match resolve_selected_fleet(&app.workspace) {
        Ok(Some(selected)) => {
            std::fs::read_to_string(&selected.path).map_err(|error| FleetStoreError::Io {
                path: selected.path.display().to_string(),
                message: error.to_string(),
            })
        }
        Ok(None) => Err(FleetStoreError::Invalid(
            tr(locale, MessageId::FleetModelErrorNoSelection).into_owned(),
        )),
        Err(error) => Err(error),
    };
    let expected_source = match expected_source {
        Ok(source) => source,
        Err(error) => {
            let receipt = tr(locale, MessageId::FleetAddFailed)
                .replace("{error}", &FleetModelError::Store(error).message(locale));
            app.push_status_toast(
                format!("Save in role failed for {agent_id}: {receipt}"),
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
    );
    let receipt = outcome.receipt().to_string();
    let (level, label) = match outcome {
        FleetAddOutcome::Written(_) => (
            StatusToastLevel::Success,
            format!("Saved in role · {receipt}"),
        ),
        FleetAddOutcome::Unchanged(_) => {
            (StatusToastLevel::Info, format!("Save in role · {receipt}"))
        }
        FleetAddOutcome::Rejected(_) => (
            StatusToastLevel::Error,
            format!("Save in role failed for {agent_id}: {receipt}"),
        ),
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

    #[test]
    fn save_in_role_persists_reloads_and_rejects_stale_sources_and_overwritten_roles() {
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
        );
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
        );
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
        );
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
        );
        let FleetAddOutcome::Rejected(message) = &rejected else {
            panic!("expected a rejected conflicting role pin, got {rejected:?}");
        };
        assert!(message.contains("already pinned"), "{message}");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), current);
    }

    #[test]
    fn save_in_role_preserves_same_model_name_on_two_providers_and_rejects_unconfigured() {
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
            );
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
        );
        assert!(
            matches!(rejected, FleetAddOutcome::Rejected(_)),
            "{rejected:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), source);
    }
}
