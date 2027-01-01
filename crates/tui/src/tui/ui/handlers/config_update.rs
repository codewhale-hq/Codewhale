use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_config_updated(
    terminal: &mut AppTerminal,
    app: &mut App,
    config: &mut Config,
    engine_handle: &mut EngineHandle,
    key: String,
    value: String,
    persist: bool,
) -> Result<bool> {
    if key == crate::tui::views::goal_preference::KEY {
        let saved = crate::tui::views::goal_preference::update(app, &value, persist);
        refresh_config_view_after_commit(app, &key, !saved);
        return Ok(false);
    }
    let result = prepare_config_update_result(
        commands::set_config_value(app, &key, &value, persist),
        persist,
    );
    let telemetry_toast = (key == "telemetry")
        .then(|| {
            result.message.clone().map(|message| {
                let level = if result.is_error {
                    StatusToastLevel::Error
                } else {
                    StatusToastLevel::Success
                };
                (message, level)
            })
        })
        .flatten();
    let normalized_value = value.trim().to_ascii_lowercase().replace([' ', '_'], "-");
    let cleared_root_approval = !result.is_error
        && persist
        && key == "approval_policy"
        && matches!(
            normalized_value.as_str(),
            "default" | "tui-default" | "use-tui-default"
        );
    // Theme / background changes require a full terminal repaint because
    // ratatui's incremental diff cannot see colors remapped by the backend.
    if matches!(
        key.as_str(),
        "theme" | "ui_theme" | "background_color" | "background" | "bg"
    ) {
        app.force_next_full_repaint = true;
    }
    let rejected = result.is_error;
    if apply_command_result(terminal, app, engine_handle, config, result).await? {
        return Ok(true);
    }

    let focus_key = if cleared_root_approval {
        "permission_posture"
    } else {
        &key
    };
    refresh_config_view_after_commit(app, focus_key, rejected);
    if let Some((message, level)) = telemetry_toast {
        // The modal stays open, so a transcript-only command receipt would be
        // invisible. Keep the durable disk truth in the rebuilt row and show
        // the localized result above it.
        app.push_status_toast(message, level, Some(12_000));
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_theme_selection_updated(
    terminal: &mut AppTerminal,
    app: &mut App,
    config: &mut Config,
    engine_handle: &mut EngineHandle,
    theme: String,
    persist: bool,
) -> Result<bool> {
    let result = prepare_config_update_result(
        commands::set_config_value(app, "theme", &theme, persist),
        persist,
    );
    // The theme owns the shell paint and must bypass ratatui's incremental
    // cell diff, including an Esc rollback.
    app.force_next_full_repaint = true;
    if apply_command_result(terminal, app, engine_handle, config, result).await? {
        return Ok(true);
    }
    refresh_config_view_if_open(app, "theme");
    Ok(false)
}
