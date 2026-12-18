use super::*;
use crate::tui::views::PreferenceOverride;
use codewhale_config::notifications::NotificationSetting;
use codewhale_runtime::settings::Settings;

pub(super) async fn apply(
    app: &mut App,
    config: &mut Config,
    key: &str,
    target: PreferenceOverride,
) -> Result<commands::CommandResult> {
    anyhow::ensure!(
        key != "reasoning_effort"
            || !(app.is_loading
                || (app.fleet_reasoning_applied
                    && !matches!(&target, PreferenceOverride::Session(_)))),
        "the active reasoning owner changed"
    );
    let prior_auto_compact = app.auto_compact;
    let disk_key = key.to_owned();
    let config_path = app.config_path.clone();
    let profile = app.config_profile.clone();
    let (value, compact) = tokio::task::spawn_blocking(move || -> Result<_> {
        let notification = disk_key
            .strip_prefix("notifications.")
            .and_then(NotificationSetting::parse);
        if notification.is_some() || disk_key == "mcp_config_path" {
            let path =
                codewhale_runtime::config_persistence::config_toml_path(config_path.as_deref())?;
            if let PreferenceOverride::Config {
                profile: expected_profile,
                value,
            } = target
            {
                let segments = notification
                    .map_or_else(|| vec!["mcp_config_path"], NotificationSetting::segments);
                remove_config_leaf(
                    &path,
                    profile.as_deref(),
                    expected_profile.as_deref(),
                    &segments,
                    &value,
                )?;
            }
            let inherited =
                codewhale_plugins::providers::load_config(Some(path), profile.as_deref())?;
            let value = notification.map_or_else(
                || inherited.mcp_config_path().to_string_lossy().into_owned(),
                |setting| inherited.notifications_config().display(setting),
            );
            return Ok((value, None));
        }
        if let PreferenceOverride::Saved(expected) = target {
            Settings::remove_observed_override(&disk_key, expected.as_deref())?;
        }
        let settings = Settings::load_persisted_read_only()?;
        anyhow::ensure!(settings.load_error.is_none(), "settings.toml: invalid TOML");
        Ok((
            settings.value(&disk_key).unwrap_or_default(),
            Some((settings.auto_compact_explicit, settings.auto_compact)),
        ))
    })
    .await??;
    let mut result = if key == "reasoning_effort" {
        let (effort, preference) = App::inherited_reasoning_effort(
            config,
            (!value.is_empty()).then_some(value.as_str()),
            app.auto_model,
            app.api_provider,
            &app.active_route_base_url,
            &config.active_route_base_url(),
            &app.model,
        );
        app.reasoning_effort = effort;
        app.reasoning_effort_preference = preference;
        app.fleet_reasoning_applied = config.fleet_operator_reasoning_applied;
        app.invalidate_route_receipts_for_reasoning_change();
        app.update_model_compaction_budget();
        let mut updated = commands::CommandResult::ok();
        updated.action = Some(AppAction::UpdateCompaction(app.compaction_config()));
        updated
    } else if key == "notifications.sound_file" && value.is_empty() {
        let mut inherited = config.notifications_config();
        inherited.sound_file = None;
        config.notifications = Some(inherited);
        app.refresh_notification_settings(config);
        commands::CommandResult::ok()
    } else {
        commands::set_config_value(app, key, &value, false)
    };
    if !result.is_error {
        app.session_setting_overrides.remove(key);
        if let Some((explicit, enabled)) = compact
            && matches!(key, "auto_compact" | "auto_compact_threshold_percent")
        {
            app.auto_compact_user_configured = explicit
                || app.session_setting_overrides.contains_key("auto_compact")
                || app
                    .session_setting_overrides
                    .contains_key("auto_compact_threshold_percent");
            app.auto_compact = if app.session_setting_overrides.contains_key("auto_compact") {
                prior_auto_compact
            } else {
                enabled
            };
            app.update_model_compaction_budget();
            result.action = Some(AppAction::UpdateCompaction(app.compaction_config()));
        }
        if matches!(key, "theme" | "background_color") {
            app.force_next_full_repaint = true;
        }
    }
    Ok(result)
}

fn remove_config_leaf(
    path: &std::path::Path,
    profile: Option<&str>,
    expected_profile: Option<&str>,
    segments: &[&str],
    value: &str,
) -> Result<()> {
    codewhale_config::mutate_config_document(path, |doc| {
        let raw: toml::Value = toml::from_str(&doc.to_string())?;
        let owner = profile.filter(|p| {
            raw.get("profiles")
                .and_then(|t| t.get(*p))
                .and_then(|t| t.get(segments[0]))
                .is_some()
        });
        anyhow::ensure!(owner == expected_profile, "the configuration owner changed");
        let mut keys = Vec::new();
        if let Some(name) = owner {
            keys.extend(["profiles", name]);
        }
        keys.extend_from_slice(segments);
        let current = keys.iter().try_fold(&raw, |table, key| table.get(*key));
        anyhow::ensure!(
            current.is_some_and(|v| v.to_string() == value),
            "the saved configuration changed"
        );
        codewhale_config::unset_config_document_value(doc, &keys)?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_reset_restores_the_inherited_owner() {
        use codewhale_engine::reasoning_preference::ReasoningEffort;
        let mut config = Config::from_saved_document("reasoning_effort = 'high'", None).unwrap();
        let resolve = |config: &Config, saved: Option<&str>| {
            App::inherited_reasoning_effort(
                config,
                saved,
                true,
                codewhale_config::ProviderKind::Deepseek,
                "",
                "",
                "auto",
            )
        };
        assert_eq!(
            resolve(&config, Some("low")),
            (ReasoningEffort::Low, Some(ReasoningEffort::Low))
        );
        assert_eq!(
            resolve(&config, None),
            (ReasoningEffort::High, Some(ReasoningEffort::High))
        );
        config.fleet_operator_reasoning_applied = true;
        assert_eq!(
            resolve(&config, Some("low")),
            (ReasoningEffort::High, Some(ReasoningEffort::High))
        );
    }

    #[test]
    fn removing_a_profile_override_preserves_the_root_and_its_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[notifications]\nquiet = true\n[profiles.work.notifications]\nquiet = true\nthreshold_secs = 4 # keep\n").unwrap();
        let parts = NotificationSetting::Quiet.segments();
        assert!(remove_config_leaf(&path, Some("work"), None, &parts, "true").is_err());
        assert!(remove_config_leaf(&path, Some("work"), Some("work"), &parts, "false").is_err());
        remove_config_leaf(&path, Some("work"), Some("work"), &parts, "true").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let raw: toml::Value = toml::from_str(&text).unwrap();
        assert_eq!(raw["notifications"]["quiet"].as_bool(), Some(true));
        assert!(
            raw["profiles"]["work"]["notifications"]
                .get("quiet")
                .is_none()
        );
        assert!(text.contains("threshold_secs = 4 # keep"));
    }
}
