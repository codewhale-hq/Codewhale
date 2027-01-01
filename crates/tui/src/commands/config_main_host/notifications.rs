use super::{
    App, AppAction, Config, ConfigMessage, ConfigReply, check_config_preference_owner,
    config_action_reply,
};
use codewhale_config::notifications::{
    NotificationConfigUpdate, NotificationSetting, NotificationsConfig, QuietHours,
};

pub(super) fn notifications_summary(config: &Config) -> String {
    notifications_summary_value(&config.notifications_config())
}

pub(super) fn notifications_summary_value(notifications: &NotificationsConfig) -> String {
    format!(
        "method={} threshold={}s sound={} quiet={} quiet_hours={}",
        notifications.method.as_str(),
        notifications.threshold_secs,
        notifications.display(NotificationSetting::Sound),
        notifications.quiet,
        notifications.display(NotificationSetting::QuietHours)
    )
}

pub(super) fn quiet_hours_state(hours: QuietHours, local_time: chrono::NaiveTime) -> ConfigMessage {
    let key = if hours.contains(local_time) {
        "config_notification_quiet_hours_active"
    } else {
        "config_notification_quiet_hours_scheduled"
    };
    ConfigMessage::keyed_with(
        key,
        vec![
            (
                "start".to_string(),
                ConfigMessage::literal(hours.start_label()),
            ),
            ("end".to_string(), ConfigMessage::literal(hours.end_label())),
        ],
    )
}

pub(crate) fn show_notifications_status(app: &App) -> ConfigReply {
    let mut lines = vec!["[notifications]".to_string()];
    lines.extend(NotificationSetting::ALL.into_iter().map(|setting| {
        format!(
            "{} = {}",
            setting.key(),
            app.notification_settings.display(setting)
        )
    }));
    let mut message = vec![ConfigMessage::literal(format!("{}\n", lines.join("\n")))];
    if let Some(hours) = app.notification_settings.quiet_hours {
        message.push(quiet_hours_state(hours, chrono::Local::now().time()));
        message.push(ConfigMessage::literal("\n"));
    }
    message.push(ConfigMessage::keyed("config_notifications_set_hint"));
    ConfigReply::message(ConfigMessage::concat(message))
}

pub(crate) fn show_notifications_setting(app: &App, key: &str) -> ConfigReply {
    let Some(setting) = NotificationSetting::parse(key) else {
        return invalid_notification_value(app, key, key, "/config notifications status");
    };
    ConfigReply::message(format!(
        "notifications.{} = {}",
        setting.key(),
        app.notification_settings.display(setting)
    ))
}

fn invalid_notification_value(_app: &App, key: &str, value: &str, choices: &str) -> ConfigReply {
    ConfigReply::error(ConfigMessage::keyed_with(
        "config_command_invalid_value",
        vec![
            (
                "key".to_string(),
                ConfigMessage::literal(format!("notifications.{key}")),
            ),
            ("value".to_string(), ConfigMessage::literal(value)),
            ("choices".to_string(), ConfigMessage::literal(choices)),
        ],
    ))
}

pub(crate) fn set_notifications_value(
    app: &mut App,
    key: &str,
    value: &str,
    persist: bool,
) -> ConfigReply {
    let Some(setting) = NotificationSetting::parse(key) else {
        return invalid_notification_value(app, key, value, "/config notifications status");
    };
    if let Err(reason) = check_config_preference_owner(app, "notifications") {
        return ConfigReply::error(reason);
    }
    let update = match NotificationConfigUpdate::parse(setting, value) {
        Ok(update) => update,
        Err(_) => return invalid_notification_value(app, setting.key(), value, setting.choices()),
    };
    let scope = if persist {
        let result =
            codewhale_runtime::config_persistence::config_toml_path(app.config_path.as_deref())
                .and_then(|path| {
                    update.persist_for_profile(&path, app.config_profile.as_deref())?;
                    Ok(path)
                });
        match result {
            Ok(path) => ConfigMessage::concat(vec![
                ConfigMessage::keyed("config_scope_saved"),
                ConfigMessage::literal(format!(" {}", path.display())),
            ]),
            Err(error) => {
                return ConfigReply::error(ConfigMessage::keyed_with(
                    "startup_default_not_saved",
                    vec![
                        (
                            "setting".to_string(),
                            ConfigMessage::literal(format!("notifications.{}", setting.key())),
                        ),
                        (
                            "error".to_string(),
                            ConfigMessage::literal(error.to_string()),
                        ),
                    ],
                ));
            }
        }
    } else {
        ConfigMessage::keyed("config_scope_session")
    };
    let full_key = format!("notifications.{}", setting.key());
    if persist {
        app.session_setting_overrides.remove(&full_key);
    } else {
        app.session_setting_overrides
            .insert(full_key, update.display());
    }
    config_action_reply(
        ConfigMessage::keyed_with(
            "config_notification_updated",
            vec![
                ("key".to_string(), ConfigMessage::literal(setting.key())),
                (
                    "value".to_string(),
                    ConfigMessage::literal(update.display()),
                ),
                ("scope".to_string(), scope),
            ],
        ),
        AppAction::UpdateNotification { update },
    )
}
