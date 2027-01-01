//! Config commands: config, settings, mode switches, trust, logout

use crate::tui::app::StatusToastLevel;
use crate::tui::app::{App, AppAction, AppModeUi, SettingSelection, VimMode};
use anyhow::Result;
use codewhale_command_contract::config::{CommandWorkflowSummary, ConfigMessage, ConfigReply};
use codewhale_config::AppMode;
use codewhale_config::ProviderKind;
use codewhale_config::descriptors::defaults::DEFAULT_XIAOMI_MIMO_BASE_URL;
use codewhale_config::notifications::{
    NotificationConfigUpdate, NotificationSetting, NotificationsConfig, QuietHours,
};
use codewhale_engine::reasoning_preference::ReasoningEffort;
use codewhale_execpolicy::ApprovalMode;
use codewhale_localization::{MessageId, resolve_locale, tr};
use codewhale_runtime::config::{
    Config, DEFAULT_STREAM_CHUNK_TIMEOUT_SECS, DEFAULT_SUBAGENT_API_TIMEOUT_SECS,
    DEFAULT_SUBAGENT_HEARTBEAT_TIMEOUT_SECS, MAX_STREAM_CHUNK_TIMEOUT_SECS,
    MAX_SUBAGENT_API_TIMEOUT_SECS, MAX_SUBAGENT_HEARTBEAT_TIMEOUT_SECS, MAX_SUBAGENTS,
    MIN_STREAM_CHUNK_TIMEOUT_SECS, MIN_SUBAGENT_API_TIMEOUT_SECS,
    MIN_SUBAGENT_HEARTBEAT_TIMEOUT_SECS, SearchProvider, SearchProviderSource, SearchThirdParty,
    SearchThirdPartySource, SubagentsConfig, XIAOMI_MIMO_PAY_AS_YOU_GO_BASE_URL,
    normalize_custom_model_id, validate_route,
};
use codewhale_runtime::config_persistence::{
    persist_root_bool_key, persist_root_string_key, persist_subagents_bool_key,
    persist_subagents_integer_key, persist_table_string_key, persist_table_value_key,
    persist_unset_root_key,
};
use codewhale_runtime::settings::Settings;
use std::path::PathBuf;

/// Reject a preset bundle *before* anything is written, returning the message
/// to show, or `None` when every field can be applied.
///
/// The bundle is persisted in one transaction and then mirrored field by field
/// into the live session. A per-field refusal during that mirror pass therefore
/// arrives *after* the file has already been rewritten — the user gets an error
/// and a saved file, which is the partial apply this preflight exists to make
/// impossible. Both refusals a field can raise are knowable up front:
///
/// 1. A live-route key while a turn is running (#2982).
/// 2. A value the setter would reject, checked against a throwaway `Settings`
///    so the real file is never touched by the check.
fn preset_preflight(app: &App, fields: &[(&str, &str)]) -> Option<String> {
    for (key, value) in fields {
        if app.is_loading
            && let Some(subject) = live_route_setting_subject(&key.to_lowercase())
        {
            return Some(app.setting_locked_message(subject));
        }
        if let Err(e) = Settings::default().set(key, value) {
            return Some(format!("Failed to apply preset field {key}={value}: {e}"));
        }
    }
    None
}

/// Apply a bundled settings preset, e.g. `/config preset calm [--save]` (#3478).
///
/// The preset is applied to the live session through the same per-key setter a
/// single `/config <key> <value>` uses, so app state mirroring and (with
/// `--save`) persistence stay consistent. The preset name is validated before
/// any field is touched.
/// Typed effective `[workflow]`/`[goal]` facts (the config facet projects these).
/// Build a config reply carrying an `AppAction` converted to the contract action.
fn config_action_reply(message: impl Into<ConfigMessage>, action: AppAction) -> ConfigReply {
    ConfigReply {
        message: Some(message.into()),
        action: crate::commands::config_host::app_action_to_config_action(action),
        is_error: false,
    }
}

pub(in crate::commands) fn workflow_summary(app: &App) -> CommandWorkflowSummary {
    let refreshed = codewhale_engine::tools::workflow::session_workflow_config(&app.workspace);
    let cfg = refreshed.as_ref().unwrap_or(&app.workflow_config);
    CommandWorkflowSummary {
        automatic: cfg.automatic,
        auto_start_read_only: cfg.auto_start_read_only,
        require_approval_for_writes: cfg.require_approval_for_writes,
        max_children: cfg.max_children,
        max_concurrent: cfg.max_concurrent,
        max_depth: cfg.max_depth,
        goal_max_continuations: app.goal_max_continuations,
        goal_enforce_token_budget: app.goal_enforce_token_budget,
    }
}

pub(crate) fn apply_preset(app: &mut App, name: &str, persist: bool) -> ConfigReply {
    if name.is_empty() || name.starts_with('-') {
        return ConfigReply::message(
            "Usage: /config preset <name> [--save]. Available presets: calm.",
        );
    }

    let Some(fields) = codewhale_runtime::settings::preset_fields(name) else {
        return ConfigReply::error(format!("Unknown preset '{name}'. Available presets: calm."));
    };

    if let Some(refusal) = preset_preflight(app, fields) {
        return ConfigReply::error(refusal);
    }

    // Persist the whole bundle atomically when requested (one load/apply/save),
    // now that every field is known to be applicable.
    if persist {
        // `Settings::transact` is what makes "one load/apply/save" true against
        // the *other* writers in this process, not just against a second preset
        // apply: an unsynchronized load/save pair here would write back a
        // pre-image that reverts a concurrent mode/thinking/posture write.
        if let Err(e) = Settings::transact(|settings| settings.apply_preset(name)) {
            return ConfigReply::error(format!("Failed to save settings: {e}"));
        }
    }

    // Mirror the bundle into the live session via the per-key setter (the
    // persisted write, if any, already happened atomically above, so this pass
    // is session-only).
    let mut applied = Vec::with_capacity(fields.len());
    for (key, value) in fields {
        let result = set_config_value(app, key, value, false);
        if result.is_error {
            let message = result
                .message
                .unwrap_or_else(|| ConfigMessage::literal("unknown apply error"));
            return ConfigReply {
                message: Some(ConfigMessage::concat(vec![
                    ConfigMessage::literal(format!(
                        "Error: Failed to apply preset field {key}={value}: "
                    )),
                    message,
                ])),
                action: None,
                is_error: true,
            };
        }
        if let Some(canonical) = Settings::canonical_key(key) {
            if persist {
                app.session_setting_overrides.remove(canonical);
            } else {
                app.session_setting_overrides
                    .insert(canonical.into(), (*value).into());
            }
        }
        applied.push(format!("{key}={value}"));
    }

    let suffix = if persist {
        " (saved)"
    } else {
        " (session only — add --save to persist)"
    };
    ConfigReply::message(format!(
        "Applied '{name}' transcript preset{suffix}: {}. Thinking stays visible and tool runs stay expandable.",
        applied.join(", ")
    ))
}

/// Show the current value of a single setting.
fn config_context_window_override(app: &App) -> Option<u32> {
    let mut config = codewhale_plugins::providers::load_config(
        app.config_path.clone(),
        app.config_profile.as_deref(),
    )
    .ok()?;
    let identity = app.admitted_provider_identity().ok()?;
    config.scope_to_provider_identity(identity).ok()?;
    config.context_window_for_provider_config(identity)
}

pub(crate) fn observed_preference(app: &App, key: &str) -> Option<String> {
    fn density_display(d: crate::tui::app::ComposerDensity) -> &'static str {
        match d {
            crate::tui::app::ComposerDensity::Compact => "compact",
            crate::tui::app::ComposerDensity::Comfortable => "comfortable",
            crate::tui::app::ComposerDensity::Spacious => "spacious",
        }
    }
    fn spacing_display(s: crate::tui::app::TranscriptSpacing) -> &'static str {
        match s {
            crate::tui::app::TranscriptSpacing::Compact => "compact",
            crate::tui::app::TranscriptSpacing::Spacious => "spacious",
        }
    }
    match key {
        "auto_compact" | "compact" => {
            Some(if app.auto_compact { "true" } else { "false" }.to_string())
        }
        "calm_mode" | "calm" => Some(if app.calm_mode { "true" } else { "false" }.to_string()),
        "pet_mode" => Some(app.pet_watch.enabled.to_string()),
        "low_motion" | "motion" => Some(if app.low_motion { "true" } else { "false" }.to_string()),
        "fancy_animations" | "fancy" | "animations" => Some(
            if app.fancy_animations {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        "bracketed_paste" | "paste" => Some(
            if app.use_bracketed_paste {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        "paste_burst_detection" | "paste_burst" => Some(
            if app.use_paste_burst_detection {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        "show_thinking" | "thinking" => {
            Some(if app.show_thinking { "true" } else { "false" }.to_string())
        }
        "thinking_default_expanded" | "thinking_expanded" => Some(
            if app.thinking_default_expanded {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        "thinking_preview_lines" | "thinking_preview" => {
            Some(app.thinking_preview_lines.to_string())
        }
        "help_expand_groups" | "help_expanded" => Some(
            if app.help_expand_groups {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        "contextual_tips" => Some(app.guidance.enabled().to_string()),
        "pin_last_prompt" | "pin_prompt" => {
            Some(if app.pin_last_prompt { "true" } else { "false" }.to_string())
        }
        "thinking_highlight" | "reasoning_highlight" => Some(
            if app.thinking_highlight {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        "show_tool_details" | "tool_details" => Some(
            if app.show_tool_details {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        "inline_diffs" | "inline_diff" | "diffs" => {
            Some(app.inline_diff_mode.as_setting().to_string())
        }
        "inline_diff_external_paths" | "inline_diff_external" | "external_paths" => {
            Some(app.inline_diff_external_paths.to_string())
        }
        "max_history" | "history" => Some(app.max_input_history.to_string()),
        "work_surface_placement" | "work_surface" | "work_rail" => {
            Some(app.work_surface.placement.as_setting().to_string())
        }
        "work_surface_compact" => Some(app.work_surface.compact.to_string()),
        "rail_panel" | "rail" => Some(app.work_surface.panel.as_setting().to_string()),
        "work_surface_top_height" | "work_top_height" => {
            Some(app.work_surface.top_height.to_string())
        }
        "work_surface_side_width" | "work_side_width" => {
            Some(app.work_surface.side_width.to_string())
        }
        "tool_collapse" | "tool_collapse_mode" | "collapse" => {
            Some(app.tool_collapse_mode.as_setting().to_string())
        }
        "context_panel" | "context" | "session_panel" => {
            Some(if app.context_panel { "true" } else { "false" }.to_string())
        }
        "sessions_rail" | "sessions_panel" | "session_rail" => {
            Some(if app.sessions_rail { "true" } else { "false" }.to_string())
        }
        "chrome_density" => Some(app.chrome_density.as_str().to_owned()),
        "composer_density" | "composer" => Some(density_display(app.composer_density).to_string()),
        "composer_border" | "border" => {
            Some(if app.composer_border { "true" } else { "false" }.to_string())
        }
        "history_suggestions" => Some(app.prediction.history_enabled().to_string()),
        "composer_multiline_mode" | "multiline_mode" | "multiline" => Some(
            if app.composer_multiline_mode {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        "composer_vim_mode" | "vim_mode" | "vim" => Some(
            if app.composer.vim_enabled {
                "vim"
            } else {
                "normal"
            }
            .to_string(),
        ),
        "transcript_spacing" | "spacing" => {
            Some(spacing_display(app.transcript_spacing).to_string())
        }
        "status_indicator" | "indicator" => Some(app.status_indicator.clone()),
        "synchronized_output" | "sync_output" | "sync" => Some(
            if app.synchronized_output_enabled {
                "on"
            } else {
                "off"
            }
            .to_string(),
        ),
        "cost_currency" | "currency" => Some(
            match app.cost_currency {
                codewhale_config::pricing::CostCurrency::Usd => "usd",
                codewhale_config::pricing::CostCurrency::Cny => "cny",
            }
            .to_string(),
        ),
        "focus_texture" => Some(format!("{:?}", app.focus_texture).to_ascii_lowercase()),
        "auto_compact_threshold_percent" => {
            Some(format!("{:.0}", app.auto_compact_threshold_percent))
        }
        "mention_menu_limit" => Some(app.mention_menu_limit.to_string()),
        "mention_menu_behavior" => Some(app.mention_menu_behavior.clone()),
        "mention_walk_depth" => Some(app.mention_walk_depth.to_string()),
        _ => None,
    }
}

pub(crate) fn show_single_setting(app: &App, key: &str) -> ConfigReply {
    let key = key.to_lowercase();
    if let Some(subagent_key) = key.strip_prefix("subagents.") {
        return show_subagents_setting(app, subagent_key);
    }
    if let Some(notifications_key) = key.strip_prefix("notifications.") {
        return show_notifications_setting(app, notifications_key);
    }
    fn locale_display(l: codewhale_localization::Locale) -> &'static str {
        match l {
            codewhale_localization::Locale::En => "en",
            codewhale_localization::Locale::ZhHans => "zh-Hans",
            codewhale_localization::Locale::ZhHant => "zh-Hant",
            codewhale_localization::Locale::Ja => "ja",
            codewhale_localization::Locale::PtBr => "pt-BR",
            codewhale_localization::Locale::Es419 => "es-419",
            codewhale_localization::Locale::Vi => "vi",
            codewhale_localization::Locale::Ko => "ko",
            codewhale_localization::Locale::Ca => "ca",
            codewhale_localization::Locale::De => "de",
            codewhale_localization::Locale::Fr => "fr",
            codewhale_localization::Locale::Id => "id",
            codewhale_localization::Locale::Hi => "hi",
            codewhale_localization::Locale::Ru => "ru",
            codewhale_localization::Locale::Uk => "uk",
        }
    }
    if let Some(value) = observed_preference(app, &key) {
        return ConfigReply::message(format!("{key} = {value}"));
    }
    let value = match key.as_str() {
        "model" => {
            if app.auto_model {
                let mut label = "auto (auto-select model per turn)".to_string();
                if let Some(effective) = app.last_effective_model.as_deref()
                    && effective != "auto"
                {
                    label.push_str(&format!("; last: {effective}"));
                }
                Some(label)
            } else {
                Some(app.model.clone())
            }
        }
        "provider" => Some(app.provider_identity_for_persistence().to_string()),
        "approval_mode" | "approval" => Some(app.approval_mode.permission_chip_label().to_string()),
        "allow_shell" | "shell" | "exec_shell" => Some(app.allow_shell.to_string()),
        "base_url" => {
            let config = match codewhale_plugins::providers::load_config(
                app.config_path.clone(),
                app.config_profile.as_deref(),
            ) {
                Ok(config) => config,
                Err(err) => {
                    return ConfigReply::error(format!("Failed to load config: {err}"));
                }
            };
            Some(config.active_route_base_url())
        }
        // `/config title` reports the config-level default, not a session's
        // `/title` override. The latter is intentionally a separate setting
        // and is reported by bare `/title`.
        "title" | "window_title" | "tab_title" => Some(
            app.title_default
                .clone()
                .unwrap_or_else(|| "(unset)".to_string()),
        ),
        "provider_url" | "provider_base_url" | "endpoint" => {
            let config = match codewhale_plugins::providers::load_config(
                app.config_path.clone(),
                app.config_profile.as_deref(),
            ) {
                Ok(mut config) => {
                    config.provider = Some(app.provider_identity_for_persistence().to_string());
                    config
                }
                Err(err) => {
                    return ConfigReply::error(format!("Failed to load config: {err}"));
                }
            };
            Some(config.active_route_base_url())
        }
        "context_window" | "context_window_tokens" => Some(format!(
            "{} (effective {} from {})",
            config_context_window_override(app)
                .map_or_else(|| "not set".to_string(), |tokens| tokens.to_string()),
            app.effective_context_window(),
            app.effective_context_window_source().display_label(),
        )),
        "stream_chunk_timeout_secs" => Some(app.stream_chunk_timeout_secs.to_string()),
        "posture_bar" => Some(app.posture_bar.as_setting().to_string()),
        "metrics_line" => Some(app.metrics_line.as_setting().to_string()),
        "locale" | "language" => Some(locale_display(app.ui_locale).to_string()),
        "theme" | "ui_theme" => Some(
            if app
                .theme_name
                .starts_with(codewhale_palette::USER_THEME_PREFIX)
            {
                app.theme_name.clone()
            } else {
                codewhale_palette::theme_label_for_mode(app.ui_theme.mode).to_string()
            },
        ),
        "background_color" | "background" | "bg" => {
            codewhale_palette::hex_rgb_string(app.ui_theme.surface_bg)
                .or_else(|| Some("(default)".to_string()))
        }
        "mode" | "default_mode" => Some(app.mode.as_setting().to_string()),
        // Read the persisted value rather than reporting a hard-coded default:
        // these settings are consumed at startup, so `App` has no live copy,
        // and printing "false" unconditionally would misreport a user who has
        // one on.
        "session_auto_resume" | "auto_resume" | "agent_view_on_start" | "agent_view" => Some(
            codewhale_runtime::settings::Settings::load_persisted()
                .ok()
                .and_then(|settings| settings.value(&key))
                .unwrap_or_else(|| "false".to_string()),
        ),
        "archive_idle" => match Settings::load_persisted_read_only() {
            Ok(settings) => Some(settings.archive_idle),
            Err(error) => return config_lookup_failed(app.ui_locale, &key, error),
        },
        "default_model" => match saved_deepseek_default_model(app) {
            Ok(model) => Some(model),
            Err(error) => return ConfigReply::error(error),
        },
        "reasoning_effort" | "effort" => Some(
            app.reasoning_effort
                .as_setting_for_provider(app.api_provider)
                .to_string(),
        ),
        "workspace_follow_symlinks" | "follow_symlinks" => match Settings::load() {
            Ok(settings) => Some(format!(
                "{} (restart required for engine tools)",
                settings.workspace_follow_symlinks
            )),
            Err(err) => return config_lookup_failed(app.ui_locale, &key, err),
        },
        "search" | "search.provider" | "search_provider" => match load_command_config(app) {
            Ok(config) => Some(search_provider_display(&config, app)),
            Err(err) => return config_lookup_failed(app.ui_locale, &key, err),
        },
        "search.third_party" | "search_third_party" => match load_command_config(app) {
            Ok(config) => Some(search_third_party_display(app, &config)),
            Err(err) => return config_lookup_failed(app.ui_locale, &key, err),
        },
        "telemetry" => match load_command_config(app) {
            Ok(config) => Some(
                codewhale_engine::telemetry_notice::saved_preference_enabled(&config).to_string(),
            ),
            Err(err) => return config_lookup_failed(app.ui_locale, &key, err),
        },
        "prompt_suggestion" => match load_command_config(app) {
            Ok(config) => Some(prompt_suggestion_display(&config)),
            Err(err) => return config_lookup_failed(app.ui_locale, &key, err),
        },
        "auto_review.reviewer_model" => Some(match app.auto_review_reviewer_model.clone() {
            Some(model) => model,
            None => match load_command_config(app) {
                Ok(config) => config
                    .auto_review
                    .and_then(|cfg| cfg.reviewer_model)
                    .unwrap_or_else(|| "auto (default)".to_string()),
                Err(err) => return config_lookup_failed(app.ui_locale, &key, err),
            },
        }),
        "notifications" => Some(notifications_summary_value(&app.notification_settings)),
        _ => {
            // Any spelling `/set` accepts; internal flags, actions and
            // receipts in the schema are not settings a user can look up.
            let known = Settings::canonical_key(&key).is_some();
            if known {
                Some("(see /settings for current value)".to_string())
            } else {
                None
            }
        }
    };
    match value {
        Some(v) => ConfigReply::message(format!("{key} = {v}")),
        None => ConfigReply::error(unknown_setting_message(&key)),
    }
}

fn config_lookup_failed(
    locale: codewhale_localization::Locale,
    key: &str,
    err: impl std::fmt::Display,
) -> ConfigReply {
    ConfigReply::error(
        tr(locale, MessageId::ConfigLookupFailed)
            .replace("{key}", key)
            .replace("{error}", &format!("{err:#}")),
    )
}

/// Error for `/config <key>` when `key` is not a known setting: name the
/// closest real key when there is one, and point at the full list.
fn unknown_setting_message(key: &str) -> String {
    // Suggest only keys `/set` accepts, the same set `known` checks above
    // (#6563).
    let nearest = codewhale_runtime::config_keys::nearest_key(
        key,
        codewhale_runtime::config_keys::settings_toml_keys(),
    );
    match nearest {
        Some(candidate) => format!(
            "Unknown setting '{key}'. Did you mean `/config {candidate}`? Run `/settings text` to list every setting."
        ),
        None => format!("Unknown setting '{key}'. Run `/settings text` to list every setting."),
    }
}

/// Typed settings facts for `/settings text` (the command renders them).
pub fn show_settings(
    _app: &mut App,
) -> Result<codewhale_command_contract::config::CommandSettingsReport, String> {
    let settings = Settings::load().map_err(|e| format!("Failed to load settings: {e}"))?;
    Ok(settings.command_report())
}

fn select_pet_mode(app: &mut App, enabled: bool, persist: bool) -> ConfigReply {
    crate::tui::pet_watch::set_enabled(app, enabled);
    if persist {
        app.startup_defaults
            .spawn(crate::tui::startup_defaults::StartupDefaults::pet_mode(
                enabled,
            ));
    }
    ConfigReply::message(tr(
        app.ui_locale,
        if enabled {
            MessageId::PetModeOn
        } else {
            MessageId::PetModeOff
        },
    ))
}

fn resolve_provider_url_value(provider: ProviderKind, value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("provider_url cannot be empty".to_string());
    }

    if provider == ProviderKind::XiaomiMimo {
        match trimmed.to_ascii_lowercase().as_str() {
            "token" | "token-plan" | "token_plan" | "token-plan-sgp" | "sgp" => {
                return Ok(DEFAULT_XIAOMI_MIMO_BASE_URL.to_string());
            }
            "payg" | "pay-go" | "paygo" | "pay-as-you-go" | "pay_as_you_go" | "api" => {
                return Ok(XIAOMI_MIMO_PAY_AS_YOU_GO_BASE_URL.to_string());
            }
            _ => {}
        }
    }

    if trimmed.contains("://") {
        Ok(trimmed.to_string())
    } else if provider == ProviderKind::XiaomiMimo {
        Err("provider_url for Xiaomi MiMo must be token-plan, pay-as-you-go, or a URL".to_string())
    } else {
        Err("provider_url must be a URL".to_string())
    }
}

fn parse_config_bool(value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" | "enabled" => Ok(true),
        "off" | "false" | "no" | "0" | "disabled" => Ok(false),
        _ => Err(format!(
            "Failed to parse boolean '{value}': expected on/off, true/false, yes/no."
        )),
    }
}

fn approval_mode_config_value(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::Auto => "auto",
        ApprovalMode::Bypass => "bypass",
        ApprovalMode::Suggest => "on-request",
        ApprovalMode::AcceptEdits => "accept-edits",
        ApprovalMode::Never => "never",
    }
}

pub(crate) fn config_editability_audit(
    app: &App,
) -> Result<codewhale_command_contract::config::CommandConfigAuditReport, String> {
    let config = load_command_config(app)?;
    let config_path =
        codewhale_runtime::config_persistence::config_toml_path(app.config_path.as_deref())
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| "(unresolved)".to_string());

    let mut provider_config = config.clone();
    provider_config.provider = Some(app.provider_identity_for_persistence().to_string());
    let model = if app.auto_model {
        "auto".to_string()
    } else {
        app.model.clone()
    };
    let saved_permission_posture = Settings::load()
        .ok()
        .and_then(|settings| settings.permission_posture)
        .unwrap_or_else(|| "(unset)".to_string());
    let configured_approval_policy = config
        .approval_policy
        .clone()
        .unwrap_or_else(|| "(unset)".to_string());
    let effective_permissions = if app.mode == AppMode::Plan {
        "Read Only"
    } else {
        app.approval_mode.permission_chip_label()
    };

    let rows = [
        (
            "provider",
            app.provider_identity_for_persistence().to_string(),
            "session",
            "/config provider <name>",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Switches the active provider now; edit provider in config.toml for startup default.",
            ),
        ),
        (
            "model",
            model,
            "session",
            "/config model <id|auto>",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Switches the active model now; use default_text_model in config.toml for startup default.",
            ),
        ),
        (
            "effective_permissions",
            effective_permissions.to_string(),
            "runtime",
            "Shift+Tab",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Shows the effective Work permission posture; Plan remains Read Only.",
            ),
        ),
        (
            "permission_posture",
            saved_permission_posture,
            "TUI settings",
            "Shift+Tab",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Saved in settings.toml and ignored when config/requirements manage approval policy.",
            ),
        ),
        (
            "approval_policy",
            configured_approval_policy,
            "persisted config",
            "/config approval_mode <auto|on-request|never> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Top-level managed policy; Full Access is not a valid value here.",
            ),
        ),
        (
            "allow_shell",
            app.allow_shell.to_string(),
            "runtime+persisted",
            "/config allow_shell <true|false> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Writes top-level allow_shell and applies to subsequent turns.",
            ),
        ),
        (
            "stream_chunk_timeout_secs",
            app.stream_chunk_timeout_secs.to_string(),
            "runtime+persisted",
            "/config stream_chunk_timeout_secs <0|1..3600> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Writes [stream].chunk_timeout_secs and updates the running stream timeout.",
            ),
        ),
        (
            "posture_bar",
            app.posture_bar.as_setting().to_string(),
            "runtime+persisted",
            "/config posture_bar <full|compact|hidden> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Writes [tui].posture_bar; hidden gives the row to the transcript, compact keeps the posture chips only.",
            ),
        ),
        (
            "metrics_line",
            app.metrics_line.as_setting().to_string(),
            "runtime+persisted",
            "/config metrics_line <full|compact|hidden> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Writes [tui].metrics_line; hidden gives the row to the transcript, compact drops secondary counts and help while keeping selected TTFT/rate readings when they fit. Choose readings with /statusline.",
            ),
        ),
        (
            "subagents.enabled",
            subagents_config_display_value(&config, "enabled"),
            "runtime+persisted",
            "/config subagents on|off --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Writes [subagents].enabled and updates subsequent sub-agent launches.",
            ),
        ),
        (
            "subagents.max_concurrent",
            subagents_config_display_value(&config, "max_concurrent"),
            "runtime+persisted",
            "/config subagents max_concurrent <n> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Clamped with Config::max_subagents and written to [subagents].max_concurrent.",
            ),
        ),
        (
            "subagents.max_depth",
            subagents_config_display_value(&config, "max_depth"),
            "runtime+persisted",
            "/config subagents max_depth <n> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Clamped to the configured spawn-depth ceiling.",
            ),
        ),
        (
            "subagents.launch_concurrency",
            subagents_config_display_value(&config, "launch_concurrency"),
            "runtime+persisted",
            "/config subagents launch_concurrency <n> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Clamped to the resolved sub-agent concurrency cap.",
            ),
        ),
        (
            "subagents.api_timeout_secs",
            subagents_config_display_value(&config, "api_timeout_secs"),
            "runtime+persisted",
            "/config subagents api_timeout_secs <seconds> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "0 means the compiled default; non-zero values are clamped to the documented range.",
            ),
        ),
        (
            "subagents.heartbeat_timeout_secs",
            subagents_config_display_value(&config, "heartbeat_timeout_secs"),
            "runtime+persisted",
            "/config subagents heartbeat_timeout_secs <seconds> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "0 means the compiled default; non-zero values are clamped to the documented range.",
            ),
        ),
        (
            "base_url",
            config.active_route_base_url(),
            "persisted restart",
            "/config base_url <url> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Writes top-level base_url; model clients read it on startup.",
            ),
        ),
        (
            "providers.<active>.base_url",
            provider_config.active_route_base_url(),
            "persisted restart",
            "/config provider_url <url> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Writes the active provider table; model clients read it on startup.",
            ),
        ),
        (
            "providers.<active>.context_window",
            config_context_window_override(app)
                .map_or_else(|| "(unset)".to_string(), |tokens| tokens.to_string()),
            "persisted restart",
            "edit [providers.<active>] context_window = <tokens>",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Overrides compaction, context-pressure, header, and preflight input budgets; use 262144 to cap a 1M route to 256K.",
            ),
        ),
        (
            "effective_context_window",
            format!(
                "{} ({})",
                app.effective_context_window(),
                app.effective_context_window_source().display_label(),
            ),
            "runtime",
            "/config context_window",
            codewhale_command_contract::config::ConfigMessage::literal(
                "The shared resolved window used by every active-route budget surface.",
            ),
        ),
        (
            "mcp_config_path",
            app.mcp_config_path.display().to_string(),
            "persisted live reload",
            "/config mcp_config_path <path> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Run /mcp reload to rebuild the live model-visible tool pool.",
            ),
        ),
        (
            "workspace_follow_symlinks",
            app.workspace_follow_symlinks.to_string(),
            "partial restart",
            "/config workspace_follow_symlinks <true|false> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Updates TUI file completion now; engine tools require restart.",
            ),
        ),
        (
            "search.provider",
            search_provider_display(&config, app),
            "runtime+persisted",
            "/config search.provider <name> --save",
            codewhale_command_contract::config::ConfigMessage::keyed(
                "config_audit_search_provider",
            ),
        ),
        (
            "search.third_party",
            search_third_party_display(app, &config),
            "persisted live",
            "/config search.third_party <ask|on|off>",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Saves your search preference. Profile and managed restrictions still apply.",
            ),
        ),
        (
            "prompt_suggestion",
            prompt_suggestion_display(&config),
            "runtime+persisted",
            "/config prompt_suggestion <true|false> --save",
            codewhale_command_contract::config::ConfigMessage::keyed(
                "config_audit_prompt_suggestion",
            ),
        ),
        (
            "auto_review.reviewer_model",
            app.auto_review_reviewer_model
                .clone()
                .or_else(|| {
                    config
                        .auto_review
                        .as_ref()
                        .and_then(|cfg| cfg.reviewer_model.clone())
                })
                .unwrap_or_else(|| "auto (default)".to_string()),
            "runtime+persisted",
            "/config auto_review.reviewer_model <model|default> --save",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Applies to subsequent Auto-Review turns; pass default to restore catalog selection.",
            ),
        ),
        (
            "notifications",
            notifications_summary(&config),
            "runtime+persisted",
            "/config notifications <method|threshold_secs|quiet|completion_sound> <value> --save",
            codewhale_command_contract::config::ConfigMessage::keyed("config_audit_notifications"),
        ),
        (
            "instructions",
            file_only_status(config.instructions.as_ref().map(|v| !v.is_empty())),
            "file-only restart",
            "edit config.toml",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Prompt layers are loaded before the first turn.",
            ),
        ),
        (
            "hooks",
            file_only_status(config.hooks.as_ref().map(|_| true)),
            "file-only",
            "edit config.toml",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Hook definitions are structured TOML, not a scalar runtime setting.",
            ),
        ),
        (
            "network",
            file_only_status(config.network.as_ref().map(|_| true)),
            "file-only",
            "edit config.toml",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Network policy is evaluated by tool dispatch and should be reviewed as TOML.",
            ),
        ),
        (
            "tools",
            file_only_status(config.tools.as_ref().map(|_| true)),
            "file-only restart",
            "edit config.toml",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Tool catalog policy is built before model/tool negotiation.",
            ),
        ),
        (
            "memory",
            file_only_status(config.memory.as_ref().map(|_| true)),
            "file-only restart",
            "edit config.toml",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Memory loading changes prompt context and is resolved at startup.",
            ),
        ),
        (
            "runtime_api",
            file_only_status(config.runtime_api.as_ref().map(|_| true)),
            "file-only restart",
            "edit config.toml",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Serve/API tuning belongs to the runtime server startup path.",
            ),
        ),
        (
            "vision_model",
            file_only_status(config.vision_model.as_ref().map(|_| true)),
            "file-only restart",
            "edit config.toml",
            codewhale_command_contract::config::ConfigMessage::literal(
                "Image-analysis provider clients are configured outside the scalar /config editor.",
            ),
        ),
    ];

    Ok(
        codewhale_command_contract::config::CommandConfigAuditReport {
            config_path,
            rows: rows
                .into_iter()
                .map(|(key, current, editability, command, note)| {
                    codewhale_command_contract::config::CommandConfigAuditRow {
                        key: key.to_string(),
                        current,
                        editability: editability.to_string(),
                        command: command.to_string(),
                        note,
                    }
                })
                .collect(),
        },
    )
}

fn file_only_status(configured: Option<bool>) -> String {
    match configured {
        Some(true) => "configured".to_string(),
        Some(false) => "empty".to_string(),
        None => "unset".to_string(),
    }
}

mod search;
pub(crate) use search::set_search_provider;
use search::{search_provider_display, search_third_party_display, set_search_third_party};

fn prompt_suggestion_display(config: &Config) -> String {
    config.prompt_suggestion_enabled().to_string()
}

fn notifications_summary(config: &Config) -> String {
    notifications_summary_value(&config.notifications_config())
}

fn notifications_summary_value(notifications: &NotificationsConfig) -> String {
    format!(
        "method={} threshold={}s sound={} quiet={} quiet_hours={}",
        notifications.method.as_str(),
        notifications.threshold_secs,
        notifications.display(NotificationSetting::Sound),
        notifications.quiet,
        notifications.display(NotificationSetting::QuietHours)
    )
}

fn set_prompt_suggestion(app: &mut App, value: &str, persist: bool) -> ConfigReply {
    let enabled = match parse_config_bool(value) {
        Ok(enabled) => enabled,
        Err(_) => {
            return ConfigReply::error(ConfigMessage::keyed_with(
                "config_command_invalid_value",
                vec![
                    (
                        "key".to_string(),
                        ConfigMessage::literal("prompt_suggestion"),
                    ),
                    ("value".to_string(), ConfigMessage::literal(value)),
                    (
                        "choices".to_string(),
                        ConfigMessage::literal("on, off, true, false, yes, no"),
                    ),
                ],
            ));
        }
    };
    let scope = if persist {
        match persist_root_bool_key(app.config_path.as_deref(), "prompt_suggestion", enabled) {
            Ok(path) => ConfigMessage::concat(vec![
                ConfigMessage::keyed("config_scope_saved"),
                ConfigMessage::literal(format!(" {}", path.display())),
            ]),
            Err(err) => {
                return ConfigReply::error(ConfigMessage::keyed_with(
                    "startup_default_not_saved",
                    vec![
                        (
                            "setting".to_string(),
                            ConfigMessage::literal("prompt_suggestion"),
                        ),
                        ("error".to_string(), ConfigMessage::literal(err.to_string())),
                    ],
                ));
            }
        }
    } else {
        ConfigMessage::keyed("config_scope_session")
    };
    config_action_reply(
        ConfigMessage::keyed_with(
            "config_prompt_suggestion_updated",
            vec![
                (
                    "value".to_string(),
                    ConfigMessage::literal(enabled.to_string()),
                ),
                ("scope".to_string(), scope),
            ],
        ),
        AppAction::UpdatePromptSuggestion { enabled },
    )
}

fn set_auto_review_reviewer_model(app: &mut App, value: &str, persist: bool) -> ConfigReply {
    let trimmed = value.trim();
    let reviewer_model = if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "default" | "auto" | "unset" | "none" | "clear"
    ) {
        None
    } else {
        if let Err(err) = codewhale_runtime::config::validate_auto_review_reviewer_model(trimmed) {
            return ConfigReply::error(err.to_string());
        }
        Some(trimmed.to_string())
    };
    let scope = if persist {
        let result = match reviewer_model.as_deref() {
            Some(model) => persist_table_string_key(
                app.config_path.as_deref(),
                "auto_review",
                "reviewer_model",
                model,
            ),
            None => codewhale_runtime::config_persistence::persist_unset_table_key(
                app.config_path.as_deref(),
                "auto_review",
                "reviewer_model",
            ),
        };
        match result {
            Ok(path) => format!("saved to {}", path.display()),
            Err(err) => {
                return ConfigReply::error(format!(
                    "Failed to save auto_review.reviewer_model: {err}"
                ));
            }
        }
    } else {
        "session only".to_string()
    };
    let display_value = reviewer_model.as_deref().unwrap_or("auto (default)");
    config_action_reply(
        ConfigMessage::literal(format!(
            "auto_review.reviewer_model = {display_value} ({scope})"
        )),
        AppAction::SetAutoReviewReviewerModel { reviewer_model },
    )
}

fn quiet_hours_state(hours: QuietHours, local_time: chrono::NaiveTime) -> ConfigMessage {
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

fn check_config_preference_owner(app: &App, key: &str) -> Result<(), String> {
    use codewhale_runtime::config::PreferenceConfigSource;
    let config = load_command_config(app)?;
    let origin = match config.preference_sources.get(key) {
        Some(PreferenceConfigSource::Managed(path)) => codewhale_config::quote_os_path(path),
        Some(PreferenceConfigSource::Profile(name)) if key != "notifications" => {
            format!("[profiles.{name}]")
        }
        Some(PreferenceConfigSource::Environment(name)) => (*name).to_string(),
        _ => return Ok(()),
    };
    Err(format!(
        "{} · {origin}",
        tr(app.ui_locale, MessageId::ConfigActionReadOnly)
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

fn stream_chunk_timeout_value_label(raw: u64, resolved: u64) -> String {
    if raw == 0 {
        format!("0 (default {resolved})")
    } else {
        resolved.to_string()
    }
}

fn load_command_config(app: &App) -> Result<Config, String> {
    codewhale_plugins::providers::load_config(
        app.config_path.clone(),
        app.config_profile.as_deref(),
    )
    .map_err(|err| format!("Failed to load config: {err}"))
}

/// The compatibility default_model command describes saved DeepSeek config,
/// independent of the active provider and one-launch environment overrides.
fn saved_deepseek_default_model(app: &App) -> Result<String, String> {
    let path = codewhale_runtime::config_persistence::config_toml_path(app.config_path.as_deref())
        .map_err(|error| format!("Failed to resolve config: {error}"))?;
    let read = || -> anyhow::Result<String> {
        let store = codewhale_config::ConfigStore::load(Some(path.clone()))?;
        let mut config = Config::from_saved_document(
            store.original_body().unwrap_or(""),
            app.config_profile.as_deref(),
        )?;
        if app.config_profile.is_none() && codewhale_runtime::config::is_home_config_path(&path) {
            config.apply_saved_selection(&Settings::load_legacy_route_preferences_read_only()?);
        }
        let key = if app.admitted_provider_identity().is_ok_and(|identity| {
            identity.key.as_str() == codewhale_config::descriptors::LEGACY_DEEPSEEK_CN.id
        }) {
            codewhale_config::descriptors::LEGACY_DEEPSEEK_CN.id
        } else {
            ProviderKind::Deepseek.as_str()
        };
        let identity = config
            .resolve_provider_pin_identity(key)
            .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            identity.provider == ProviderKind::Deepseek,
            "The saved provider identity is shadowed by another route"
        );
        config
            .scope_to_provider_identity(&identity)
            .map_err(anyhow::Error::msg)?;
        Ok(config.default_model())
    };
    read().map_err(|error| format!("Failed to read saved model config: {error}"))
}

pub(crate) fn subagents_status(
    app: &App,
) -> Result<codewhale_command_contract::config::CommandSubagentsReport, String> {
    let config = load_command_config(app)?;
    let path = codewhale_runtime::config_persistence::config_toml_path(app.config_path.as_deref())
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "(unresolved)".to_string());
    let disabled_reason = config.subagents_disabled_reason();
    let identity = app
        .admitted_provider_identity()
        .and_then(|identity| config.verify_provider_identity(identity).map(|()| identity))
        .map_err(|error| error.to_string())?;
    let subagents = config.subagents.as_ref();
    let provider_subagents = config.subagent_provider_config(identity);
    let provider_label = identity
        .compatibility()
        .map_or(identity.key.as_str(), |row| row.label)
        .to_string();
    let limits = vec![
        codewhale_command_contract::config::CommandSubagentsLimit {
            key: "max_concurrent",
            raw: option_display(subagents.and_then(|cfg| cfg.max_concurrent)),
            global: config.max_subagents().to_string(),
            provider: config.max_subagents_for_provider(identity).to_string(),
        },
        codewhale_command_contract::config::CommandSubagentsLimit {
            key: "max_depth",
            raw: option_display(subagents.and_then(|cfg| cfg.max_depth)),
            global: config.subagent_max_spawn_depth().to_string(),
            provider: config
                .subagent_max_spawn_depth_for_provider(identity)
                .to_string(),
        },
        codewhale_command_contract::config::CommandSubagentsLimit {
            key: "launch_concurrency",
            raw: option_display(subagents.and_then(|cfg| cfg.launch_concurrency)),
            global: config.launch_concurrency().to_string(),
            provider: config.launch_concurrency_for_provider(identity).to_string(),
        },
        codewhale_command_contract::config::CommandSubagentsLimit {
            key: "api_timeout_secs",
            raw: option_display(subagents.and_then(|cfg| cfg.api_timeout_secs)),
            global: config.subagent_api_timeout_secs().to_string(),
            provider: config
                .subagent_api_timeout_secs_for_provider(identity)
                .to_string(),
        },
        codewhale_command_contract::config::CommandSubagentsLimit {
            key: "heartbeat_timeout_secs",
            raw: option_display(subagents.and_then(|cfg| cfg.heartbeat_timeout_secs)),
            global: config.subagent_heartbeat_timeout_secs().to_string(),
            provider: config
                .subagent_heartbeat_timeout_secs_for_provider(identity)
                .to_string(),
        },
    ];
    let provider_rows = provider_subagents.map(|provider| {
        vec![
            codewhale_command_contract::config::CommandSubagentsProviderRow {
                key: "enabled",
                value: provider
                    .enabled
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "inherits".to_string()),
            },
            codewhale_command_contract::config::CommandSubagentsProviderRow {
                key: "max_concurrent",
                value: option_display(provider.max_concurrent),
            },
            codewhale_command_contract::config::CommandSubagentsProviderRow {
                key: "max_depth",
                value: option_display(provider.max_depth),
            },
            codewhale_command_contract::config::CommandSubagentsProviderRow {
                key: "launch_concurrency",
                value: option_display(provider.launch_concurrency),
            },
            codewhale_command_contract::config::CommandSubagentsProviderRow {
                key: "max_admitted",
                value: option_display(provider.max_admitted),
            },
        ]
    });
    Ok(codewhale_command_contract::config::CommandSubagentsReport {
        disabled_reason: disabled_reason.map(str::to_string),
        config_path: path,
        provider_key: identity.key.as_str().to_string(),
        provider_label,
        explicit_enabled: subagents.and_then(|cfg| cfg.enabled),
        limits,
        provider_rows,
    })
}

pub(crate) fn show_subagents_setting(app: &App, key: &str) -> ConfigReply {
    let config = match load_command_config(app) {
        Ok(config) => config,
        Err(err) => return ConfigReply::error(err),
    };
    let Some(key) = canonical_subagents_key(key) else {
        return ConfigReply::error(format!(
            "Unknown subagents setting '{key}'. Use `/config subagents status`."
        ));
    };
    let identity = match app
        .admitted_provider_identity()
        .and_then(|identity| config.verify_provider_identity(identity).map(|()| identity))
    {
        Ok(identity) => identity,
        Err(error) => return ConfigReply::error(error),
    };
    let subagents = config.subagents.as_ref();
    let value = match key {
        "enabled" => subagents
            .and_then(|cfg| cfg.enabled)
            .map(|value| value.to_string())
            .unwrap_or_else(|| "default true".to_string()),
        "max_concurrent" => format!(
            "{} (resolved global {}; active provider {})",
            option_display(subagents.and_then(|cfg| cfg.max_concurrent)),
            config.max_subagents(),
            config.max_subagents_for_provider(identity)
        ),
        "max_depth" => format!(
            "{} (resolved global {}; active provider {})",
            option_display(subagents.and_then(|cfg| cfg.max_depth)),
            config.subagent_max_spawn_depth(),
            config.subagent_max_spawn_depth_for_provider(identity)
        ),
        "launch_concurrency" => format!(
            "{} (resolved global {}; active provider {})",
            option_display(subagents.and_then(|cfg| cfg.launch_concurrency)),
            config.launch_concurrency(),
            config.launch_concurrency_for_provider(identity)
        ),
        "api_timeout_secs" => format!(
            "{} (resolved global {}; active provider {})",
            option_display(subagents.and_then(|cfg| cfg.api_timeout_secs)),
            config.subagent_api_timeout_secs(),
            config.subagent_api_timeout_secs_for_provider(identity)
        ),
        "heartbeat_timeout_secs" => format!(
            "{} (resolved global {}; active provider {})",
            option_display(subagents.and_then(|cfg| cfg.heartbeat_timeout_secs)),
            config.subagent_heartbeat_timeout_secs(),
            config.subagent_heartbeat_timeout_secs_for_provider(identity)
        ),
        _ => unreachable!("canonical subagent key"),
    };
    ConfigReply::message(format!("subagents.{key} = {value}"))
}

fn option_display<T: std::fmt::Display>(value: Option<T>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "default".to_string())
}

fn canonical_subagents_key(key: &str) -> Option<&'static str> {
    let normalized = key.trim().to_ascii_lowercase();
    let key = normalized
        .strip_prefix("subagents.")
        .unwrap_or(normalized.as_str());
    match key {
        "enabled" | "enable" => Some("enabled"),
        "max_concurrent" | "max_subagents" | "concurrency" | "cap" => Some("max_concurrent"),
        "max_depth" | "depth" | "spawn_depth" => Some("max_depth"),
        "launch_concurrency" | "launches" | "launch" => Some("launch_concurrency"),
        "api_timeout_secs" | "api_timeout" | "step_timeout_secs" => Some("api_timeout_secs"),
        "heartbeat_timeout_secs" | "heartbeat_timeout" | "heartbeat" => {
            Some("heartbeat_timeout_secs")
        }
        _ => None,
    }
}

pub(crate) fn set_subagents_config_value(
    app: &mut App,
    key: &str,
    value: &str,
    persist: bool,
) -> ConfigReply {
    let Some(key) = canonical_subagents_key(key) else {
        return ConfigReply::error(format!(
            "Unknown subagents setting '{key}'. Use `/config subagents status`."
        ));
    };
    let mut config = match load_command_config(app) {
        Ok(config) => config,
        Err(err) => return ConfigReply::error(err),
    };
    let identity = match app.admitted_provider_identity().and_then(|identity| {
        config
            .verify_provider_identity(identity)
            .map(|()| identity.clone())
    }) {
        Ok(identity) => identity,
        Err(error) => return ConfigReply::error(error),
    };
    let current_max_subagents = config.max_subagents() as u64;
    let subagents = config
        .subagents
        .get_or_insert_with(SubagentsConfig::default);

    let mut note = None;
    let save_result = match key {
        "enabled" => {
            let enabled = match parse_config_bool(value) {
                Ok(enabled) => enabled,
                Err(err) => return ConfigReply::error(err),
            };
            subagents.enabled = Some(enabled);
            if persist {
                Some(persist_subagents_bool_key(
                    app.config_path.as_deref(),
                    "enabled",
                    enabled,
                ))
            } else {
                None
            }
        }
        "max_concurrent" => {
            let raw = match parse_subagents_u64(key, value) {
                Ok(raw) => raw,
                Err(err) => return ConfigReply::error(err),
            };
            let clamped = raw.min(MAX_SUBAGENTS as u64);
            if clamped != raw {
                note = Some(format!("clamped from {raw} to {clamped}"));
            }
            subagents.max_concurrent = Some(clamped as usize);
            if persist {
                Some(persist_subagents_integer_key(
                    app.config_path.as_deref(),
                    "max_concurrent",
                    clamped,
                ))
            } else {
                None
            }
        }
        "max_depth" => {
            let raw = match parse_subagents_u64(key, value) {
                Ok(raw) => raw,
                Err(err) => return ConfigReply::error(err),
            };
            let ceiling = u64::from(codewhale_config::MAX_SPAWN_DEPTH_CEILING);
            let clamped = raw.min(ceiling);
            if clamped != raw {
                note = Some(format!("clamped from {raw} to {clamped}"));
            }
            subagents.max_depth = Some(clamped as u32);
            if persist {
                Some(persist_subagents_integer_key(
                    app.config_path.as_deref(),
                    "max_depth",
                    clamped,
                ))
            } else {
                None
            }
        }
        "launch_concurrency" => {
            let raw = match parse_subagents_u64(key, value) {
                Ok(raw) => raw,
                Err(err) => return ConfigReply::error(err),
            };
            let clamped = raw.clamp(1, current_max_subagents);
            if clamped != raw {
                note = Some(format!("clamped from {raw} to {clamped}"));
            }
            subagents.launch_concurrency = Some(clamped as usize);
            if persist {
                Some(persist_subagents_integer_key(
                    app.config_path.as_deref(),
                    "launch_concurrency",
                    clamped,
                ))
            } else {
                None
            }
        }
        "api_timeout_secs" => {
            let raw = match parse_subagents_u64(key, value) {
                Ok(raw) => raw,
                Err(err) => return ConfigReply::error(err),
            };
            let stored = if raw == 0 {
                0
            } else {
                raw.clamp(MIN_SUBAGENT_API_TIMEOUT_SECS, MAX_SUBAGENT_API_TIMEOUT_SECS)
            };
            if stored != raw {
                note = Some(format!("clamped from {raw} to {stored}"));
            }
            subagents.api_timeout_secs = Some(stored);
            if persist {
                Some(persist_subagents_integer_key(
                    app.config_path.as_deref(),
                    "api_timeout_secs",
                    stored,
                ))
            } else {
                None
            }
        }
        "heartbeat_timeout_secs" => {
            let raw = match parse_subagents_u64(key, value) {
                Ok(raw) => raw,
                Err(err) => return ConfigReply::error(err),
            };
            let stored = if raw == 0 {
                0
            } else {
                raw.clamp(
                    MIN_SUBAGENT_HEARTBEAT_TIMEOUT_SECS,
                    MAX_SUBAGENT_HEARTBEAT_TIMEOUT_SECS,
                )
            };
            if stored != raw {
                note = Some(format!("clamped from {raw} to {stored}"));
            }
            subagents.heartbeat_timeout_secs = Some(stored);
            if persist {
                Some(persist_subagents_integer_key(
                    app.config_path.as_deref(),
                    "heartbeat_timeout_secs",
                    stored,
                ))
            } else {
                None
            }
        }
        _ => unreachable!("canonical subagent key"),
    };

    let save_suffix = if let Some(result) = save_result {
        match result {
            Ok(path) => format!("saved to {}", path.display()),
            Err(err) => return ConfigReply::error(format!("Failed to save: {err}")),
        }
    } else {
        "session only, add --save to persist".to_string()
    };

    if key == "max_concurrent" {
        app.max_subagents = config.max_subagents_for_provider(&identity);
    }
    let display_value = subagents_config_display_value(&config, key);
    let note = note.map(|note| format!("; {note}")).unwrap_or_default();
    config_action_reply(
        format!(
            "subagents.{key} = {display_value} ({save_suffix}; runtime updated for subsequent turns{note})"
        ),
        subagents_runtime_action(&identity, &config),
    )
}

fn parse_subagents_u64(key: &str, value: &str) -> Result<u64, String> {
    value
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("subagents.{key} must be a whole number"))
}

fn subagents_config_display_value(config: &Config, key: &str) -> String {
    let subagents = config.subagents.as_ref();
    match key {
        "enabled" => subagents
            .and_then(|cfg| cfg.enabled)
            .map(|value| value.to_string())
            .unwrap_or_else(|| "default true".to_string()),
        "max_concurrent" => {
            if subagents.and_then(|cfg| cfg.max_concurrent) == Some(0) {
                "0 (disabled)".to_string()
            } else {
                config.max_subagents().to_string()
            }
        }
        "max_depth" => {
            if subagents.and_then(|cfg| cfg.max_depth) == Some(0) {
                "0 (agent tool disabled)".to_string()
            } else {
                config.subagent_max_spawn_depth().to_string()
            }
        }
        "launch_concurrency" => config.launch_concurrency().to_string(),
        "api_timeout_secs" => {
            let raw = subagents.and_then(|cfg| cfg.api_timeout_secs);
            if raw == Some(0) {
                format!("0 (default {DEFAULT_SUBAGENT_API_TIMEOUT_SECS})")
            } else {
                config.subagent_api_timeout_secs().to_string()
            }
        }
        "heartbeat_timeout_secs" => {
            let raw = subagents.and_then(|cfg| cfg.heartbeat_timeout_secs);
            if raw == Some(0) {
                format!("0 (default {DEFAULT_SUBAGENT_HEARTBEAT_TIMEOUT_SECS})")
            } else {
                config.subagent_heartbeat_timeout_secs().to_string()
            }
        }
        _ => unreachable!("canonical subagent key"),
    }
}

fn subagents_runtime_action(
    identity: &codewhale_runtime::config::ProviderIdentity,
    config: &Config,
) -> AppAction {
    let max_subagents = config
        .max_subagents_for_provider(identity)
        .clamp(1, MAX_SUBAGENTS);
    AppAction::UpdateSubagentRuntimeConfig {
        enabled: config.subagents_enabled_for_provider(identity),
        max_subagents,
        launch_concurrency: config.launch_concurrency_for_provider(identity),
        max_spawn_depth: config.subagent_max_spawn_depth_for_provider(identity),
        api_timeout_secs: config.subagent_api_timeout_secs_for_provider(identity),
        heartbeat_timeout_secs: config.subagent_heartbeat_timeout_secs_for_provider(identity),
    }
}

/// The subject a live-route key belongs to, or `None` if the key does not touch
/// the route the engine is currently acting on.
///
/// This is the single list the #2982 turn lock is enforced from. It exists
/// because the lock used to live in the *selectors* — the Tab cycle, the
/// pickers, the hotbar — while `/set <key> <value>` and `/config <key> <value>`
/// reached the same live state through a different door. A slash command is
/// reachable mid-turn (the composer accepts Shift+Enter and the slash menu while
/// `is_loading`), so during a running turn `/set model …` could swap the route
/// out from under the engine and persist it.
///
/// `default_mode` is deliberately absent: it is a restart default that
/// `set_config_value` explicitly does *not* apply to the live session, so
/// refusing it would lock a key that cannot affect the turn. `mode` and the
/// approval keys are absent too: the engine applies a posture change at its
/// next step boundary in the running turn.
fn live_route_setting_subject(key: &str) -> Option<MessageId> {
    match key {
        // `default_model` is not merely a startup default: for the DeepSeek
        // routes `set_config_value` installs it as the live model.
        "model" | "default_model" => Some(MessageId::SettingSubjectModel),
        "reasoning_effort" | "effort" => Some(MessageId::SettingSubjectThinking),
        "provider" => Some(MessageId::SettingSubjectProvider),
        _ => None,
    }
}

pub(crate) fn set_explicit_setting(
    app: &mut App,
    key: &str,
    value: &str,
    persist: bool,
) -> ConfigReply {
    if !persist && key.eq_ignore_ascii_case("archive_idle") {
        return ConfigReply::error(tr(app.ui_locale, MessageId::ConfigArchiveIdleSave));
    }
    let result = set_config_value(app, key, value, persist);
    if !result.is_error
        && let Some(canonical) = Settings::canonical_key(&key.to_ascii_lowercase())
            .or_else(|| matches!(key, "mcp_config_path" | "mcp").then_some("mcp_config_path"))
    {
        if persist {
            app.session_setting_overrides.remove(canonical);
            if canonical == "reasoning_effort" {
                app.fleet_reasoning_applied = false;
            }
        } else if !matches!(
            canonical,
            "default_mode" | "session_auto_resume" | "agent_view_on_start"
        ) {
            app.session_setting_overrides
                .insert(canonical.to_owned(), value.to_owned());
        }
    }
    result
}

/// Modify a setting at runtime
pub fn set_config_value(app: &mut App, key: &str, value: &str, persist: bool) -> ConfigReply {
    let key = key.to_lowercase();
    if let Some(subagent_key) = key.strip_prefix("subagents.") {
        return set_subagents_config_value(app, subagent_key, value, persist);
    }
    if let Some(notifications_key) = key.strip_prefix("notifications.") {
        return set_notifications_value(app, notifications_key, value, persist);
    }

    // Refuse before *anything* — before the disk write, and before the live
    // `App` mutation each arm performs. Placing the check at the top is what
    // makes it central: every caller of this function (`/set`, `/config k v`,
    // the preset mirror, the schema-driven config editor, the runtime
    // `ConfigUpdated` event) inherits it, and none of them can half-apply.
    if let Some(subject) = live_route_setting_subject(key.as_str())
        && app.is_loading
    {
        return ConfigReply::error(app.setting_locked_message(subject));
    }

    match key.as_str() {
        "pet_mode" => {
            let enabled = match parse_config_bool(value) {
                Ok(enabled) => enabled,
                Err(_) => {
                    return ConfigReply::error(ConfigMessage::keyed_with(
                        "config_command_invalid_value",
                        vec![
                            ("key".to_string(), ConfigMessage::literal(key.clone())),
                            ("value".to_string(), ConfigMessage::literal(value)),
                            ("choices".to_string(), ConfigMessage::literal("on/off")),
                        ],
                    ));
                }
            };
            // /whale and the settings editor share the ordered background writer.
            // A failed save is reported by the existing warning mailbox.
            return select_pet_mode(app, enabled, persist);
        }
        "contextual_tips" => {
            let enabled = match parse_config_bool(value) {
                Ok(enabled) => enabled,
                Err(_) => {
                    return ConfigReply::error(ConfigMessage::keyed_with(
                        "config_command_invalid_value",
                        vec![
                            ("key".to_string(), ConfigMessage::literal(key.clone())),
                            ("value".to_string(), ConfigMessage::literal(value)),
                            ("choices".to_string(), ConfigMessage::literal("on/off")),
                        ],
                    ));
                }
            };
            // Apply the opt-out even when the settings file cannot be read
            // or saved. Only the existing single-key transaction may claim
            // persistence; a failure leaves the live preference in effect.
            app.set_contextual_tips_enabled(enabled);
            if persist && let Err(error) = persist_single_setting(&key, &enabled.to_string()) {
                let toast = tr(app.ui_locale, MessageId::ContextualTipsNotSaved)
                    .replace("{error}", &error.to_string());
                app.push_status_toast(toast, crate::tui::app::StatusToastLevel::Error, Some(8_000));
                return ConfigReply::error(ConfigMessage::keyed_with(
                    "contextual_tips_not_saved",
                    vec![(
                        "error".to_string(),
                        ConfigMessage::literal(error.to_string()),
                    )],
                ));
            }
            let scope_key = if persist {
                "config_scope_saved"
            } else {
                "config_scope_session"
            };
            return ConfigReply::message(ConfigMessage::concat(vec![
                ConfigMessage::literal(format!("contextual_tips = {enabled} (")),
                ConfigMessage::keyed(scope_key),
                ConfigMessage::literal(")"),
            ]));
        }
        "telemetry" => {
            if !persist {
                return ConfigReply::error(
                    "Telemetry is a durable privacy preference. Change it in /settings or add --save.",
                );
            }
            let enabled = match parse_config_bool(value) {
                Ok(enabled) => enabled,
                Err(err) => return ConfigReply::error(err),
            };
            let applied = codewhale_engine::telemetry_notice::apply_persistent_preference(
                app.config_path.clone(),
                enabled,
            );
            let message = applied.message(app.ui_locale);
            return if applied.is_error() {
                ConfigReply {
                    message: Some(ConfigMessage::literal(message)),
                    action: None,
                    is_error: true,
                }
            } else {
                ConfigReply::message(message)
            };
        }
        "default_model" => {
            let value = value.trim();
            let value = if value.is_empty()
                || matches!(
                    value.to_ascii_lowercase().as_str(),
                    "none" | "default" | "(default)"
                ) {
                codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL
            } else {
                value
            };
            if matches!(app.api_provider, ProviderKind::Deepseek) {
                return set_config_value(app, "model", value, persist);
            }
            if !persist {
                return ConfigReply::error(format!(
                    "default_model is the DeepSeek startup fallback and cannot change the active {} session. Use /model for the current provider, or add --save to change only future DeepSeek sessions.",
                    app.api_provider.as_str()
                ));
            }
            let saved = match load_command_config(app) {
                Ok(config) => config,
                Err(err) => return ConfigReply::error(err),
            };
            let identity = match saved.builtin_provider_identity(ProviderKind::Deepseek) {
                Ok(identity) => identity,
                Err(error) => return ConfigReply::error(error),
            };
            let model = if value.eq_ignore_ascii_case("auto") {
                "auto".to_string()
            } else {
                // Route-aware, matching POST /v1/config: a custom DeepSeek
                // endpoint owns its model namespace, so an id declared for the
                // saved DeepSeek route validates verbatim before the catalog
                // normalization runs.
                if codewhale_runtime::config::configured_model_for_route(
                    &saved,
                    ProviderKind::Deepseek,
                    identity.key.as_str(),
                    &saved.base_url_for_route(&identity),
                    value.trim(),
                )
                .is_some()
                {
                    value.trim().to_string()
                } else {
                    let Ok(resolved) =
                        codewhale_config::route::resolve_model(ProviderKind::Deepseek, value, None)
                    else {
                        return ConfigReply::error(format!("Invalid DeepSeek model '{value}'."));
                    };
                    let model = resolved.wire_id;
                    if let Err(error) = validate_route(ProviderKind::Deepseek, &model) {
                        return ConfigReply::error(error);
                    }
                    model
                }
            };
            return match codewhale_runtime::config_persistence::persist_provider_model_key(
                app.config_path.as_deref(),
                &identity,
                &model,
            ) {
                Ok(path) => ConfigReply::message(format!(
                    "default_model = {model} (saved to {}); DeepSeek fallback only — active {}/{} is unchanged",
                    path.display(),
                    app.api_provider.as_str(),
                    app.model_display_label()
                )),
                Err(error) => ConfigReply::error(format!("Failed to save model: {error}")),
            };
        }
        "model" => {
            // Route-aware: a custom DeepSeek (or other) endpoint owns its model
            // namespace. Provider-only normalization would reject a non-DeepSeek
            // id that the live session is already allowed to use via `/model`.
            // OpenCode Go stays protocol-strict even on a custom host.
            let auto_select = !app.uses_literal_auto() && value.trim().eq_ignore_ascii_case("auto");
            let model = if auto_select {
                "auto".to_string()
            } else if app.api_provider == ProviderKind::OpencodeGo {
                let Ok(resolved) =
                    codewhale_config::route::resolve_model(app.api_provider, value, None)
                else {
                    return ConfigReply::error(format!(
                        "Invalid model '{value}' for provider {}.",
                        app.api_provider.as_str()
                    ));
                };
                let model = resolved.wire_id;
                if let Err(reason) = validate_route(app.api_provider, &model) {
                    return ConfigReply::error(reason);
                }
                model
            } else if app.accepts_custom_model_ids()
                || (app.api_provider != ProviderKind::OpenaiCodex
                    && app.configured_models.iter().any(|row| {
                        row.id == value.trim()
                            && row.matches_route(
                                app.provider_identity_for_persistence(),
                                &app.active_route_base_url,
                            )
                    }))
            {
                let Some(model) = normalize_custom_model_id(value) else {
                    return ConfigReply::error(format!(
                        "Invalid model '{value}' for provider {}.",
                        app.api_provider.as_str()
                    ));
                };
                model
            } else {
                let Ok(resolved) =
                    codewhale_config::route::resolve_model(app.api_provider, value, None)
                else {
                    return ConfigReply::error(format!(
                        "Invalid model '{value}' for provider {}.",
                        app.api_provider.as_str()
                    ));
                };
                let model = resolved.wire_id;
                if let Err(reason) = validate_route(app.api_provider, &model) {
                    return ConfigReply::error(reason);
                }
                model
            };
            let saved = if persist {
                match codewhale_engine::route_preferences::persist_provider_selection(
                    app.config_path.as_deref(),
                    match app.admitted_provider_identity() {
                        Ok(identity) => identity,
                        Err(error) => return ConfigReply::error(error),
                    },
                    Some(&model),
                ) {
                    Ok((path, _)) => {
                        codewhale_engine::account_settings::remember_saved_model(Some(&path));
                        Some(path)
                    }
                    Err(error) => {
                        return ConfigReply::error(format!("Failed to save model: {error}"));
                    }
                }
            } else {
                None
            };
            app.set_model_selection(model.clone());
            app.update_model_compaction_budget();
            app.last_billed_input_tokens = None;
            app.session.last_prompt_tokens = None;
            app.session.last_completion_tokens = None;
            crate::tui::ui::maybe_warn_context_pressure(app);
            let mut message = if auto_select {
                format!(
                    "model = auto (auto-select model per turn; thinking = {})",
                    app.reasoning_effort_display_label()
                )
            } else {
                format!("model = {model}")
            };
            if let Some(path) = saved {
                message.push_str(&format!(" (saved to {})", path.display()));
            }
            return config_action_reply(
                message,
                AppAction::UpdateCompaction(app.compaction_config()),
            );
        }
        "provider" => {
            let value = value.trim();
            let Some(row) = codewhale_config::descriptors::compatibility_for_selector(value) else {
                return ConfigReply::error(format!(
                    "Unknown provider '{value}'. Use: {}.",
                    ProviderKind::names_hint()
                ));
            };
            if app
                .provider_identity
                .as_ref()
                .is_some_and(|identity| identity.key.as_str() == row.id)
            {
                return ConfigReply::message(format!("provider = {}", row.id));
            }
            return config_action_reply(
                format!("provider = {}", row.id),
                AppAction::SwitchProvider {
                    provider: row.id.into(),
                    model: None,
                },
            );
        }
        "approval_mode" | "approval_policy" | "approval" => {
            let use_tui_default = matches!(
                value
                    .trim()
                    .to_ascii_lowercase()
                    .replace([' ', '_'], "-")
                    .as_str(),
                "default" | "tui-default" | "use-tui-default"
            );
            if use_tui_default {
                if !persist {
                    return ConfigReply::error(
                        "Removing the config approval override requires --save.",
                    );
                }
                let control = match load_command_config(app) {
                    Ok(config) => config.approval_policy_control(
                        app.config_path.as_deref(),
                        app.config_profile.as_deref(),
                        &app.workspace,
                    ),
                    Err(err) => return ConfigReply::error(err),
                };
                if !matches!(
                    control,
                    codewhale_runtime::config::ApprovalPolicyControl::RootConfig
                        | codewhale_runtime::config::ApprovalPolicyControl::Unset
                ) {
                    return ConfigReply::error(format!(
                        "Approval posture is controlled by {}; change that source first.",
                        control.label()
                    ));
                }
                return match persist_unset_root_key(app.config_path.as_deref(), "approval_policy") {
                    Ok(path) => {
                        let saved_mode = Settings::load_persisted()
                            .ok()
                            .and_then(|settings| settings.permission_posture)
                            .as_deref()
                            .and_then(ApprovalMode::from_config_value)
                            .unwrap_or(ApprovalMode::AcceptEdits);
                        app.set_agent_approval_posture(saved_mode);
                        app.clear_saved_approval_policy_lock();
                        config_action_reply(
                            format!(
                                "approval_policy removed from {}; new sessions use the TUI {} default",
                                path.display(),
                                saved_mode.permission_chip_label()
                            ),
                            AppAction::ApprovalPolicyPersisted { policy: None },
                        )
                    }
                    Err(err) => ConfigReply::error(format!("Failed to save: {err}")),
                };
            }
            let control = match load_command_config(app) {
                Ok(config) => config.approval_policy_control(
                    app.config_path.as_deref(),
                    app.config_profile.as_deref(),
                    &app.workspace,
                ),
                Err(err) => return ConfigReply::error(err),
            };
            let control_allows_change = if persist {
                control.editable_root()
            } else {
                matches!(
                    control,
                    codewhale_runtime::config::ApprovalPolicyControl::Unset
                )
            };
            if !control_allows_change {
                return ConfigReply::error(format!(
                    "Approval posture is controlled by {}; {}.",
                    control.label(),
                    if matches!(
                        control,
                        codewhale_runtime::config::ApprovalPolicyControl::RootConfig
                    ) {
                        "save a new config value or choose Use TUI permission default"
                    } else {
                        "change that source first"
                    }
                ));
            }
            let mode = ApprovalMode::from_config_value(value);
            return match mode {
                Some(ApprovalMode::Auto) if app.auto_review_disabled => ConfigReply::error(
                    "Auto-Review is disabled by managed configuration (`auto_review.disabled = true`)",
                ),
                Some(ApprovalMode::Bypass)
                    if persist
                        && matches!(
                            control,
                            codewhale_runtime::config::ApprovalPolicyControl::RootConfig
                        ) =>
                {
                    match app.adopt_root_approval_posture(ApprovalMode::Bypass) {
                        Ok(()) => config_action_reply(
                            "approval_mode = Full Access (saved as the TUI permission posture; removed the root approval_policy override)",
                            AppAction::ApprovalPolicyPersisted { policy: None },
                        ),
                        Err(reason) => {
                            ConfigReply::error(format!("Failed to save Full Access: {reason}"))
                        }
                    }
                }
                Some(ApprovalMode::Bypass) if persist => ConfigReply::error(
                    "Full Access is saved as the TUI permission posture, not as a top-level approval_policy. Remove the controlling policy first.",
                ),
                Some(m) => {
                    if persist {
                        let saved = approval_mode_config_value(m);
                        match persist_root_string_key(
                            app.config_path.as_deref(),
                            "approval_policy",
                            saved,
                        ) {
                            Ok(path) => {
                                app.set_agent_approval_posture(m);
                                app.mark_approval_policy_locked();
                                config_action_reply(
                                    format!(
                                        "approval_mode = {} (saved to {} as approval_policy = \"{}\")",
                                        m.permission_chip_label(),
                                        path.display(),
                                        saved
                                    ),
                                    AppAction::ApprovalPolicyPersisted {
                                        policy: Some(saved.to_string()),
                                    },
                                )
                            }
                            Err(err) => ConfigReply::error(format!("Failed to save: {err}")),
                        }
                    } else {
                        app.set_agent_approval_posture(m);
                        app.guidance.permission_set_for_session(m);
                        config_action_reply(
                            format!(
                                "approval_mode = {} (session only, add --save to persist)",
                                m.permission_chip_label()
                            ),
                            AppAction::ModeChanged(app.mode),
                        )
                    }
                }
                None => ConfigReply::error(
                    "Invalid approval_mode. Use: auto-review/auto, ask/suggest/on-request, full-access, never/deny",
                ),
            };
        }
        "allow_shell" | "shell" | "exec_shell" => {
            let control = match load_command_config(app) {
                Ok(config) => config.allow_shell_control(
                    app.config_path.as_deref(),
                    app.config_profile.as_deref(),
                    &app.workspace,
                ),
                Err(err) => return ConfigReply::error(err),
            };
            if !control.editable_root() {
                return ConfigReply::error(format!(
                    "Shell access is controlled by {}; change that source first.",
                    control.label()
                ));
            }
            let enabled = match parse_config_bool(value) {
                Ok(enabled) => enabled,
                Err(err) => return ConfigReply::error(err),
            };
            let suffix = if persist {
                match persist_root_bool_key(app.config_path.as_deref(), "allow_shell", enabled) {
                    Ok(path) => format!(
                        " ({})",
                        app.tr(MessageId::ConfigSavedTo)
                            .replace("{path}", &path.display().to_string())
                    ),
                    Err(err) => return ConfigReply::error(format!("Failed to save: {err}")),
                }
            } else {
                format!(" ({})", app.tr(MessageId::ConfigSessionOnlyHint))
            };
            app.set_agent_shell_access(enabled);
            let mode_hint = if enabled {
                app.tr(MessageId::ConfigAllowShellEnabledHint).replace(
                    "{chord}",
                    &crate::tui::shell_key_routing::display_chord(
                        crate::tui::shell_key_routing::binding(
                            crate::tui::shell_key_routing::ShellBindingId::PermissionCycle,
                        )
                        .footer_chord,
                    ),
                )
            } else {
                app.tr(MessageId::ConfigAllowShellDisabledHint)
                    .replace("{command}", "`/config allow_shell true`")
            };
            return ConfigReply::message(format!("allow_shell = {enabled}{suffix}. {mode_hint}"));
        }
        "mcp_config_path" | "mcp" => {
            if let Err(reason) = check_config_preference_owner(app, "mcp_config_path") {
                return ConfigReply::error(reason);
            }
            if value.trim().is_empty() {
                return ConfigReply::error("mcp_config_path cannot be empty");
            }
            let next_path = PathBuf::from(expand_tilde(value));
            if let Err(error) = codewhale_engine::mcp::validate_session_mcp_config_path(&next_path)
            {
                return ConfigReply::error(error.to_string());
            }
            let path_changed = next_path != app.mcp_config_path;
            let reload_note = if path_changed {
                "; run /mcp reload to rebuild the live tool pool"
            } else {
                ""
            };
            // Persist before touching live state (C01-08): a failed save
            // must leave the session exactly as it was, not report failure
            // over a path and reload flag that already moved.
            let saved_to = if persist {
                match persist_root_string_key(app.config_path.as_deref(), "mcp_config_path", value)
                {
                    Ok(path) => Some(path),
                    Err(err) => return ConfigReply::error(format!("Failed to save: {err}")),
                }
            } else {
                None
            };
            app.mcp_config_path = next_path;
            app.mcp_reload_required |= path_changed;
            let scope = saved_to.map_or_else(
                || "session only".to_owned(),
                |path| format!("saved to {}", path.display()),
            );
            return ConfigReply::message(format!(
                "mcp_config_path = {} ({scope}){reload_note}",
                app.mcp_config_path.display()
            ));
        }
        "title" | "window_title" | "tab_title" => {
            // Keep the config setter under the same terminal-control and
            // bidi/zero-width policy as `/title` and `/rename`. Persist the
            // normalized value too, so a restart cannot reintroduce bytes the
            // live session already discarded.
            let sanitized = codewhale_engine::session_manager::sanitize_session_title(value);
            let value = sanitized.trim();
            if value.is_empty() {
                return ConfigReply::error(
                    "title cannot be empty; use /title off to clear a session title",
                );
            }
            if value.chars().count() > 100 {
                return ConfigReply::error("Title too long (max 100 characters)");
            }
            let suffix = if persist {
                match persist_root_string_key(app.config_path.as_deref(), "title", value) {
                    Ok(path) => format!(" (saved to {})", path.display()),
                    Err(err) => return ConfigReply::error(format!("Failed to save: {err}")),
                }
            } else {
                " (session only, add --save to persist)".to_string()
            };
            app.title_default = Some(value.to_string());
            app.needs_redraw = true;
            return ConfigReply::message(format!(
                "title = {value}{suffix} — terminal window titles now read [\"{value}\"] … until /title overrides this session"
            ));
        }
        // `base_url` is the older spelling. It used to write a top-level key
        // that every DeepSeek-family route inherited; it now writes the
        // active route's own `[providers.<name>]` table like `provider_url`
        // (#6394).
        url_key @ ("base_url" | "provider_url" | "provider_base_url" | "endpoint") => {
            let value = match resolve_provider_url_value(app.api_provider, value) {
                Ok(value) => value,
                Err(err) => return ConfigReply::error(err),
            };
            if persist {
                match codewhale_runtime::config_persistence::persist_route_base_url(
                    app.config_path.as_deref(),
                    match app.admitted_provider_identity() {
                        Ok(identity) => identity,
                        Err(error) => return ConfigReply::error(error),
                    },
                    &value,
                ) {
                    Ok(path) => {
                        return ConfigReply::message(format!(
                            "{url_key} = {value} for {} (saved to {}; restart required)",
                            app.api_provider.as_str(),
                            path.display()
                        ));
                    }
                    Err(err) => return ConfigReply::error(format!("Failed to save: {err}")),
                }
            }
            return ConfigReply::error(format!(
                "{url_key} must be saved with --save; client base URL is loaded from config on startup. Restart and re-open your session after saving."
            ));
        }
        // The two bottom-chrome rows' size presets (`tui.posture_bar`,
        // `tui.metrics_line`, #5950). Live on the next frame; `--save`
        // writes the owning `[tui]` table. `/statusline` composes what is in a row;
        // this only decides whether and how much of it paints.
        row_key @ ("posture_bar" | "metrics_line") => {
            let Some(preset) = codewhale_runtime::config::ChromeRowPreset::from_setting(value)
            else {
                return ConfigReply::error(ConfigMessage::keyed_with(
                    "config_command_invalid_value",
                    vec![
                        ("key".to_string(), ConfigMessage::literal(row_key)),
                        ("value".to_string(), ConfigMessage::literal(value)),
                        (
                            "choices".to_string(),
                            ConfigMessage::literal(
                                codewhale_runtime::config::ChromeRowPreset::SETTINGS.join(", "),
                            ),
                        ),
                    ],
                ));
            };
            let value = preset.as_setting();
            let scope = if persist {
                let saved = codewhale_runtime::config_persistence::config_toml_path(
                    app.config_path.as_deref(),
                )
                .and_then(|path| {
                    codewhale_runtime::config_persistence::mutate_config_document(&path, |doc| {
                        // Profiles replace the whole TUI table on load. Edit its
                        // existing owner without creating an empty override that
                        // would reset the other inherited display settings.
                        let mut segments = Vec::new();
                        if let Some(profile) = app.config_profile.as_deref() {
                            let table = doc
                                .get("profiles")
                                .and_then(|v| v.get(profile))
                                .and_then(toml_edit::Item::as_table_like)
                                .ok_or_else(|| {
                                    anyhow::anyhow!("active profile is missing or malformed")
                                })?;
                            if table.contains_key("tui") {
                                segments.extend(["profiles", profile]);
                            }
                        }
                        segments.extend(["tui", row_key]);
                        codewhale_runtime::config_persistence::set_document_value(
                            doc, &segments, value,
                        )
                    })?;
                    Ok(path)
                });
                match saved {
                    Ok(path) => ConfigMessage::concat(vec![
                        ConfigMessage::keyed("config_scope_saved"),
                        ConfigMessage::literal(format!(" {}", path.display())),
                    ]),
                    Err(error) => {
                        return ConfigReply::error(ConfigMessage::keyed_with(
                            "startup_default_not_saved",
                            vec![
                                ("setting".to_string(), ConfigMessage::literal(row_key)),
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
            if row_key == "posture_bar" {
                app.posture_bar = preset;
            } else {
                app.metrics_line = preset;
            }
            app.needs_redraw = true;
            return ConfigReply::message(ConfigMessage::concat(vec![
                ConfigMessage::literal(format!("{row_key} = {value} (")),
                scope,
                ConfigMessage::literal(")"),
            ]));
        }
        "stream_chunk_timeout_secs" => {
            let raw = match value.trim().parse::<u64>() {
                Ok(value) => value,
                Err(_) => {
                    return ConfigReply::error("stream_chunk_timeout_secs must be a whole number");
                }
            };
            if raw != 0
                && !(MIN_STREAM_CHUNK_TIMEOUT_SECS..=MAX_STREAM_CHUNK_TIMEOUT_SECS).contains(&raw)
            {
                return ConfigReply::error(format!(
                    "stream_chunk_timeout_secs must be 0 or {MIN_STREAM_CHUNK_TIMEOUT_SECS}..={MAX_STREAM_CHUNK_TIMEOUT_SECS}"
                ));
            }
            let resolved = if raw == 0 {
                DEFAULT_STREAM_CHUNK_TIMEOUT_SECS
            } else {
                raw
            };
            let value_label = stream_chunk_timeout_value_label(raw, resolved);
            if persist {
                match persist_table_value_key(
                    app.config_path.as_deref(),
                    "stream",
                    "chunk_timeout_secs",
                    (raw as i64).into(), // validated above: at most 3600
                ) {
                    Ok(path) => {
                        // Live state moves only with the engine action and
                        // only after the save landed (C01-08).
                        app.stream_chunk_timeout_secs = resolved;
                        return config_action_reply(
                            format!(
                                "stream_chunk_timeout_secs = {value_label} (saved to {}; affects subsequent turns in this session)",
                                path.display()
                            ),
                            AppAction::UpdateStreamChunkTimeout(resolved),
                        );
                    }
                    Err(err) => return ConfigReply::error(format!("Failed to save: {err}")),
                }
            }
            app.stream_chunk_timeout_secs = resolved;
            return config_action_reply(
                format!(
                    "stream_chunk_timeout_secs = {value_label} (session only; affects subsequent turns in this session)"
                ),
                AppAction::UpdateStreamChunkTimeout(resolved),
            );
        }
        "search" | "search.provider" | "search_provider" => {
            return set_search_provider(app, value, persist);
        }
        "search.third_party" | "search_third_party" => {
            return set_search_third_party(app, value);
        }
        "prompt_suggestion" => return set_prompt_suggestion(app, value, persist),
        "auto_review.reviewer_model" => {
            return set_auto_review_reviewer_model(app, value, persist);
        }
        _ => {}
    }

    // This copy exists to validate the value and to project it onto live `App`
    // state. It is deliberately *not* what gets saved: see
    // [`persist_single_setting`].
    let mut settings = match Settings::load_persisted() {
        Ok(s) => s,
        Err(e) if !persist => {
            app.show_command_result(
                format!("Settings unavailable; applying session-only override ({e})"),
                StatusToastLevel::Warning,
            );
            Settings::default()
        }
        Err(e) => return ConfigReply::error(format!("Failed to load settings: {e}")),
    };

    if let Err(e) = settings.set(&key, value) {
        return ConfigReply::error(format!("{e}"));
    }
    // Runtime/environment constraints are an effective projection, not saved
    // preferences. Keep the persisted copy pristine so NO_ANIMATIONS or a
    // terminal quirk cannot become permanent during an unrelated edit.
    let mut effective_settings = settings.clone();
    effective_settings.apply_env_overrides();

    let mut action = None;
    match key.as_str() {
        "auto_compact" | "compact" => {
            app.auto_compact = settings.auto_compact;
            app.auto_compact_user_configured = true;
            action = Some(AppAction::UpdateCompaction(app.compaction_config()));
        }
        "auto_compact_threshold" | "auto_compact_threshold_percent" => {
            app.auto_compact = true;
            app.auto_compact_user_configured = true;
            app.auto_compact_threshold_percent = settings.auto_compact_threshold_percent;
            app.update_model_compaction_budget();
            action = Some(AppAction::UpdateCompaction(app.compaction_config()));
        }
        "calm_mode" | "calm" => {
            app.calm_mode = settings.calm_mode;
            app.mark_history_updated();
        }
        "whale_name" | "whale_color" | "whale_colour" => {
            app.pet_watch.apply_identity(
                settings.whale_name.as_deref(),
                settings.whale_color.as_deref(),
            );
            app.needs_redraw = true;
        }
        "low_motion" | "motion" => {
            app.low_motion = effective_settings.low_motion;
            app.needs_redraw = true;
        }
        "fancy_animations" | "fancy" | "animations" => {
            app.fancy_animations = effective_settings.fancy_animations;
            app.needs_redraw = true;
        }
        "focus_texture" | "texture" => {
            app.focus_texture =
                crate::tui::focus_texture::FocusTextureMode::parse(&settings.focus_texture)
                    .unwrap_or_default();
            app.needs_redraw = true;
        }
        "work_surface_placement" | "work_surface" | "work_rail" => {
            app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::parse(
                &settings.work_surface_placement,
            );
            app.work_surface.focused = false;
            app.work_surface.last_area = None;
            app.needs_redraw = true;
        }
        "work_surface_compact" => {
            app.work_surface.compact = settings.work_surface_compact;
            app.needs_redraw = true;
        }
        "rail_panel" | "rail" => {
            app.work_surface.panel =
                crate::tui::work_surface::RailPanel::parse(&settings.rail_panel);
            app.needs_redraw = true;
        }
        "work_surface_top_height" | "work_top_height" => {
            app.work_surface.top_height = settings.work_surface_top_height;
            app.needs_redraw = true;
        }
        "work_surface_side_width" | "work_side_width" => {
            app.work_surface.side_width = settings.work_surface_side_width;
            app.needs_redraw = true;
        }
        "bracketed_paste" | "paste" => {
            app.use_bracketed_paste = settings.bracketed_paste;
            app.needs_redraw = true;
        }
        "status_indicator" | "indicator" => {
            app.status_indicator = settings.status_indicator.clone();
            app.needs_redraw = true;
        }
        "synchronized_output" | "sync_output" | "sync" => {
            app.synchronized_output_enabled = effective_settings.synchronized_output_enabled();
            app.needs_redraw = true;
        }
        "show_thinking" | "thinking" => {
            app.show_thinking = settings.show_thinking;
            app.mark_history_updated();
        }
        "thinking_default_expanded" | "thinking_expanded" => {
            app.thinking_default_expanded = settings.thinking_default_expanded;
            app.mark_history_updated();
        }
        "thinking_preview_lines" | "thinking_preview" => {
            app.thinking_preview_lines = settings.thinking_preview_lines;
            app.mark_history_updated();
        }
        "help_expand_groups" | "help_expanded" => {
            app.help_expand_groups = settings.help_expand_groups;
            app.needs_redraw = true;
        }
        "pin_last_prompt" | "pin_prompt" => {
            app.pin_last_prompt = settings.pin_last_prompt;
            app.needs_redraw = true;
        }
        "thinking_highlight" | "reasoning_highlight" => {
            app.thinking_highlight = settings.thinking_highlight;
            app.mark_history_updated();
        }
        "show_tool_details" | "tool_details" => {
            app.show_tool_details = settings.show_tool_details;
            app.mark_history_updated();
        }
        "inline_diffs" | "inline_diff" | "diffs" => {
            app.inline_diff_mode =
                codewhale_runtime::settings::InlineDiffMode::parse(&settings.inline_diffs);
            app.mark_history_updated();
            app.needs_redraw = true;
        }
        "inline_diff_external_paths" | "inline_diff_external" | "external_paths" => {
            app.inline_diff_external_paths = settings.inline_diff_external_paths;
            app.mark_history_updated();
            app.needs_redraw = true;
        }
        "locale" | "language" => {
            app.ui_locale = resolve_locale(&settings.locale);
            app.mark_history_updated();
            app.needs_redraw = true;
        }
        "theme" | "ui_theme" | "background_color" | "background" | "bg" => {
            // Theme previews reload persisted settings for each cursor move.
            // Keep a session-only background overlay live unless this command
            // is itself updating (or clearing) the background.
            let background_color_override = if matches!(key.as_str(), "theme" | "ui_theme") {
                app.background_color_override
            } else {
                settings
                    .background_color
                    .as_deref()
                    .and_then(codewhale_palette::parse_hex_rgb_color)
            };
            let background_setting =
                background_color_override.and_then(codewhale_palette::hex_rgb_string);
            let (theme_name, theme_id, ui_theme) = match codewhale_palette::resolve_theme_setting(
                &settings.theme,
                background_setting.as_deref(),
            ) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return ConfigReply::error(format!("Failed to apply theme: {error}"));
                }
            };
            app.background_color_override = background_color_override;
            app.theme_id = theme_id;
            app.theme_name = theme_name;
            app.ui_theme = ui_theme;
            app.needs_redraw = true;
            crate::tui::theme_reload::sync(app);
        }
        "cost_currency" | "currency" => {
            app.cost_currency =
                codewhale_config::pricing::CostCurrency::from_setting(&settings.cost_currency)
                    .unwrap_or(codewhale_config::pricing::CostCurrency::Usd);
            app.needs_redraw = true;
        }
        key @ ("mini_window.keep_header"
        | "mini_window.keep_input"
        | "mini_window.keep_todo"
        | "mini_window.keep_sidebar"
        | "mini_window.keep_footer") => {
            let field = key.strip_prefix("mini_window.").unwrap_or(key);
            let value = match parse_config_bool(value) {
                Ok(value) => value,
                Err(err) => return ConfigReply::error(err),
            };
            // Persist first: a failed save leaves the live layout as it was
            // (C01-08).
            if persist
                && let Err(err) =
                    codewhale_runtime::config_persistence::persist_mini_window_bool_key(
                        app.config_path.as_deref(),
                        field,
                        value,
                    )
            {
                return ConfigReply::error(format!("Failed to persist: {err}"));
            }
            match field {
                "keep_header" => app.mini_window.keep_header = value,
                "keep_input" => app.mini_window.keep_input = value,
                "keep_todo" => app.mini_window.keep_todo = value,
                "keep_sidebar" => app.mini_window.keep_sidebar = value,
                "keep_footer" => app.mini_window.keep_footer = value,
                _ => unreachable!("mini_window field matched above"),
            }
            app.needs_redraw = true;
        }
        "chrome_density" => {
            app.chrome_density = settings.chrome_density;
            app.needs_redraw = true;
        }
        "composer_density" | "composer" => {
            app.composer_density =
                crate::tui::app::ComposerDensity::from_setting(&settings.composer_density);
            app.needs_redraw = true;
        }
        "composer_border" | "border" => {
            app.composer_border = settings.composer_border;
            app.needs_redraw = true;
        }
        "history_suggestions" => {
            app.prediction
                .set_history_enabled(settings.history_suggestions);
            app.needs_redraw = true;
        }
        "composer_multiline_mode" | "multiline_mode" | "multiline" => {
            app.composer_multiline_mode = settings.composer_multiline_mode;
            app.needs_redraw = true;
        }
        "composer_vim_mode" | "vim_mode" | "vim" => {
            app.composer.vim_enabled = settings.composer_vim_mode == "vim";
            app.composer.vim_mode = if app.composer.vim_enabled {
                VimMode::Normal
            } else {
                VimMode::Insert
            };
            app.composer.vim_pending_d = false;
            app.needs_redraw = true;
        }
        "paste_burst_detection" | "paste_burst" => {
            app.use_paste_burst_detection = settings.paste_burst_detection;
            if !app.use_paste_burst_detection {
                app.paste_burst.clear_after_explicit_paste();
            }
        }
        "mention_menu_limit" | "mention_limit" => {
            app.mention_menu_limit = settings.mention_menu_limit;
            app.composer.mention_completion_cache = None;
            app.composer.mention_discovery.invalidate();
            app.needs_redraw = true;
        }
        "mention_menu_behavior" | "mention_behavior" | "mention_menu" => {
            app.mention_menu_behavior = settings.mention_menu_behavior.clone();
            app.composer.mention_completion_cache = None;
            app.composer.mention_discovery.invalidate();
            app.needs_redraw = true;
        }
        "mention_walk_depth" | "mention_depth" | "completions_walk_depth" => {
            app.mention_walk_depth = settings.mention_walk_depth;
            app.composer.mention_completion_cache = None;
            app.composer.mention_discovery.invalidate();
            app.needs_redraw = true;
        }
        "workspace_follow_symlinks" | "follow_symlinks" => {
            // Persist first: a failed save leaves the live value as it was
            // (C01-08).
            if persist && let Err(e) = persist_single_setting(&key, value) {
                return ConfigReply::error(format!("Failed to save: {e}"));
            }
            app.workspace_follow_symlinks = settings.workspace_follow_symlinks;
            app.composer.mention_completion_cache = None;
            app.composer.mention_discovery.invalidate();
            app.needs_redraw = true;
            // Engine tools use EngineConfig which is fixed at startup
            return ConfigReply::message(if persist {
                format!(
                    "workspace_follow_symlinks = {} (saved; restart required for engine tools)",
                    settings.workspace_follow_symlinks
                )
            } else {
                format!(
                    "workspace_follow_symlinks = {} (session only for UI; restart required for engine tools)",
                    settings.workspace_follow_symlinks
                )
            });
        }
        "transcript_spacing" | "spacing" => {
            app.transcript_spacing =
                crate::tui::app::TranscriptSpacing::from_setting(&settings.transcript_spacing);
            app.mark_history_updated();
        }
        "tool_collapse" | "tool_collapse_mode" | "collapse" => {
            app.tool_collapse_mode =
                crate::tui::app::ToolCollapseMode::from_setting(&settings.tool_collapse_mode);
            app.expanded_tool_runs.clear();
            app.mark_history_updated();
        }
        // `default_mode` is a restart default, not a live mode switch. The
        // `/mode` command owns synchronized session transitions.
        "default_mode" => {}
        "mode" => {
            let mode = AppMode::from_setting(&settings.default_mode);
            app.set_mode(mode);
            action = Some(AppAction::ModeChanged(mode));
        }
        "max_history" | "history" => {
            app.max_input_history = settings.max_input_history;
        }
        "reasoning_effort" | "effort" => {
            app.reasoning_effort_preference = settings
                .reasoning_effort
                .as_deref()
                .map(ReasoningEffort::from_setting);
            app.reasoning_effort = app.reasoning_effort_preference.map_or_else(
                || {
                    if app.auto_model {
                        ReasoningEffort::Auto
                    } else {
                        ReasoningEffort::default()
                    }
                },
                |requested| {
                    if app.auto_model {
                        requested
                    } else {
                        requested.normalize_for_provider(app.api_provider)
                    }
                },
            );
            app.invalidate_route_receipts_for_reasoning_change();
            app.update_model_compaction_budget();
            action = Some(AppAction::UpdateCompaction(app.compaction_config()));
        }
        "context_panel" | "context" | "session_panel" => {
            app.context_panel = settings.context_panel;
            app.needs_redraw = true;
        }
        "sessions_rail" | "sessions_panel" | "session_rail" => {
            app.sessions_rail = settings.sessions_rail;
            app.needs_redraw = true;
        }
        _ => {}
    }

    let display_value = match key.as_str() {
        "default_mode" | "mode" => settings.default_mode.clone(),
        "cost_currency" | "currency" => settings.cost_currency.clone(),
        "theme" | "ui_theme" => settings.theme.clone(),
        "synchronized_output" | "sync_output" | "sync" => settings.synchronized_output.clone(),
        "background_color" | "background" | "bg" => settings
            .background_color
            .clone()
            .unwrap_or_else(|| "default".to_string()),
        "reasoning_effort" | "effort" => settings.reasoning_effort.as_deref().map_or_else(
            || "config/default".to_string(),
            |value| {
                ReasoningEffort::from_setting_for_provider(value, app.api_provider)
                    .as_setting_for_provider(app.api_provider)
                    .to_string()
            },
        ),
        "composer_vim_mode" | "vim_mode" | "vim" => settings.composer_vim_mode.clone(),
        "history_suggestions" => settings.history_suggestions.to_string(),
        "composer_multiline_mode" | "multiline_mode" | "multiline" => {
            settings.composer_multiline_mode.to_string()
        }
        "low_motion" | "motion" => settings.low_motion.to_string(),
        "fancy_animations" | "fancy" | "animations" => settings.fancy_animations.to_string(),
        _ => value.to_string(),
    };

    let message = if persist {
        if let Err(e) = persist_single_setting(&key, value) {
            // C01-08: the projection above already changed live state (and some arms validate
            // only while projecting, so saving first could persist a value that never applied).
            // Report exactly that partial effect, and keep the action so the engine matches the
            // UI instead of silently diverging from it.
            return ConfigReply {
                message: Some(ConfigMessage::literal(format!(
                    "Error: {key} = {display_value} applies to this session only; saving failed: {e}"
                ))),
                action: action.and_then(crate::commands::config_host::app_action_to_config_action),
                is_error: true,
            };
        }
        format!("{key} = {display_value} (saved)")
    } else {
        format!("{key} = {display_value} (session only, add --save to persist)")
    };
    ConfigReply {
        message: Some(ConfigMessage::literal(message)),
        action: action.and_then(crate::commands::config_host::app_action_to_config_action),
        is_error: false,
    }
}

fn persist_single_setting(key: &str, value: &str) -> anyhow::Result<()> {
    if Settings::canonical_key(key).is_some() {
        Settings::edit_persisted_key(key, Some(value)).map(|_| ())
    } else {
        Settings::transact(|settings| settings.set(key, value))
    }
}

pub fn switch_mode(app: &mut App, mode: AppMode) -> String {
    switch_mode_with_status(app, mode).0
}

/// Returns the user-facing sentence and whether live mode moved (the caller
/// emits `AppAction::ModeChanged` only for the latter).
///
/// The three outcomes read differently on purpose. Before the typed
/// [`SettingSelection`], a refusal and a same-mode selection that *did* persist
/// the startup default both came back as "Already in X mode." — so the one case
/// where `/mode` had written something looked exactly like the case where it had
/// written nothing.
fn switch_mode_with_status(app: &mut App, mode: AppMode) -> (String, bool) {
    match app.select_mode(mode) {
        SettingSelection::Changed => (
            format!(
                "Switched to {} mode.",
                mode.display_name_localized(app.ui_locale)
            ),
            true,
        ),
        SettingSelection::PersistedSame => (app.mode_startup_default_receipt(mode), false),
        SettingSelection::Refused => (
            app.setting_locked_message(MessageId::SettingSubjectMode),
            false,
        ),
    }
}

pub(crate) async fn set_workspace_trust(app: &mut App, trusted: bool, save: bool) -> Result<()> {
    use codewhale_engine::file_scope::FileScope;

    if !save {
        app.set_file_scope(FileScope::from_trust_mode(trusted));
        return Ok(());
    }
    // Revocation restricts live file access even if the saved decision cannot be updated.
    if !trusted {
        app.set_file_scope(FileScope::Project);
    }
    let workspace = app.workspace.clone();
    #[cfg(test)]
    let ticket = crate::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = crate::test_support::join_env_scope(ticket);
        codewhale_runtime::config::set_workspace_trust(&workspace, trusted)
    })
    .await??;
    app.set_file_scope(FileScope::from_trust_mode(trusted));
    Ok(())
}

pub(crate) fn expand_tilde(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = codewhale_paths::user_home()
    {
        return home.join(rest).to_string_lossy().into_owned();
    } else if raw == "~"
        && let Some(home) = codewhale_paths::user_home()
    {
        return home.to_string_lossy().into_owned();
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandResult;
    use crate::test_support::{EnvVarGuard, TestEnvLock, lock_test_env};
    use crate::tui::app::OnboardingState;
    use crate::tui::app::{App, TuiOptions};
    use codewhale_config::notifications::NotificationMethod;
    use codewhale_runtime::config::Config;
    use std::env;

    /// Invoke the portable `/logout` handler through a real capability envelope
    /// and convert the contract result back, mirroring the host registration.
    fn logout_command(app: &mut App) -> CommandResult {
        let result = crate::commands::groups::config::config::logout(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::LOGIN_CAPS),
            None,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }

    /// Invoke the portable `/trust` handler through a real capability envelope
    /// and convert the contract result back, mirroring the host registration.
    fn trust_command(app: &mut App, arg: Option<&str>) -> CommandResult {
        let result = crate::commands::groups::config::config::trust(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::TRUST_CAPS),
            arg,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }
    /// Invoke the portable `/mode` handler through the real MODE_POLICY
    /// envelope and convert the contract result back.
    fn mode_command(app: &mut App, arg: Option<&str>) -> CommandResult {
        let result = crate::commands::groups::config::config::mode(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::MODE_CAPS),
            arg,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }
    /// Invoke the portable `/workbar` handler through the real WORK_SURFACE
    /// envelope and convert the contract result back.
    fn workbar_command(app: &mut App, arg: Option<&str>) -> CommandResult {
        let result = crate::commands::groups::config::config::workbar(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::WORK_SURFACE_CAPS),
            arg,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }
    /// Invoke the portable `/whale` handler through the real PET envelope and
    /// convert the contract result back.
    fn whale_command(app: &mut App, arg: Option<&str>) -> CommandResult {
        let result = crate::commands::groups::config::config::whale(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::WHALE_CAPS),
            arg,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }
    /// Invoke the portable `/theme` handler through the real CONFIG envelope
    /// and convert the contract result back.
    fn theme_command(app: &mut App, arg: Option<&str>) -> CommandResult {
        let result = crate::commands::groups::config::config::theme(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::CONFIG_PRESENTATION_CAPS),
            arg,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }
    /// Invoke the portable `/config` handler through the real CONFIG envelope
    /// and convert the contract result back.
    fn config_command(app: &mut App, arg: Option<&str>) -> CommandResult {
        let result = crate::commands::groups::config::config::config(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::CONFIG_CAPS),
            arg,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }
    /// Invoke the portable `/settings` handler through the real CONFIG envelope.
    fn settings_command(app: &mut App, arg: Option<&str>) -> CommandResult {
        let result = crate::commands::groups::config::config::settings(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::CONFIG_PRESENTATION_CAPS),
            arg,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }
    /// Invoke the portable `/config` handler (editor routing) through the CONFIG
    /// envelope for the legacy `show_config` tests.
    fn show_config(app: &mut App, arg: Option<&str>) -> CommandResult {
        let result = crate::commands::groups::config::config::config(
            app.command_contexts_with_config(None)
                .contexts(crate::commands::groups::config::config::CONFIG_CAPS),
            arg,
        );
        CommandResult {
            message: result.message,
            action: result
                .action
                .map(crate::commands::config_host::config_action_to_app_action),
            is_error: result.is_error,
        }
    }
    fn set_config_value(app: &mut App, key: &str, value: &str, persist: bool) -> CommandResult {
        let locale = app.ui_locale;
        crate::commands::config_host::render_config_reply(
            super::set_config_value(app, key, value, persist),
            locale,
        )
    }

    fn show_single_setting(app: &App, key: &str) -> CommandResult {
        let locale = app.ui_locale;
        crate::commands::config_host::render_config_reply(
            super::show_single_setting(app, key),
            locale,
        )
    }
    use std::fs;
    use std::path::Path;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct EnvGuard {
        _vars: Vec<EnvVarGuard>,
        _lock: TestEnvLock,
    }

    impl EnvGuard {
        fn new(home: &Path) -> Self {
            let lock = lock_test_env();
            let config_path = home.join(".deepseek").join("config.toml");
            let vars = vec![
                EnvVarGuard::set("HOME", home),
                EnvVarGuard::set("USERPROFILE", home),
                EnvVarGuard::set("CODEWHALE_HOME", home.join(".codewhale")),
                EnvVarGuard::remove("CODEWHALE_CONFIG_PATH"),
                EnvVarGuard::set("DEEPSEEK_CONFIG_PATH", config_path),
                EnvVarGuard::remove("CODEWHALE_ALLOW_SHELL"),
                EnvVarGuard::remove("DEEPSEEK_ALLOW_SHELL"),
                EnvVarGuard::remove("DEEPSEEK_APPROVAL_POLICY"),
                EnvVarGuard::remove("NO_ANIMATIONS"),
                EnvVarGuard::remove("TERM_PROGRAM"),
                EnvVarGuard::remove("PTYXIS_VERSION"),
                EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER"),
                EnvVarGuard::remove("DEEPSEEK_SEARCH_PROVIDER"),
                EnvVarGuard::remove("TAVILY_API_KEY"),
            ];
            Self {
                _vars: vars,
                _lock: lock,
            }
        }
    }

    fn create_test_app_with_config(config: &Config) -> App {
        let options = TuiOptions {
            model: "test-model".to_string(),
            // Keep command tests independent from the developer's saved
            // `default_mode` setting: with `false`, App::new starts in the
            // saved mode, so a machine with `default_mode = "yolo"` flips
            // `allow_shell` on and breaks the allow_shell assertions.
            start_in_agent_mode: true,
            skip_onboarding: false,
            ..crate::tui::test_support::test_tui_options(PathBuf::from("."))
        };
        let mut app = App::new(options, config);
        // App::new folds in saved TUI settings from the developer machine.
        // Pin command tests back to DeepSeek semantics so model aliases are
        // not normalized through a provider selected in an interactive run.
        app.model = "test-model".to_string();
        app.auto_model = false;
        app.api_provider = codewhale_config::ProviderKind::Deepseek;
        app.model_ids_passthrough = false;
        app
    }

    fn create_test_app() -> App {
        create_test_app_with_config(&Config::default())
    }

    #[test]
    fn contextual_tips_disable_only_guidance_and_keep_session_cap() {
        use crate::tui::app::{StatusToast, StatusToastKind, StatusToastLevel};

        let temp = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(temp.path());
        let mut app = create_test_app();
        app.status_toasts.clear();
        app.guidance.spend();
        app.push_status_toast("warning receipt", StatusToastLevel::Warning, None);
        app.push_status_toast("error receipt", StatusToastLevel::Error, None);
        app.sticky_status = Some(StatusToast::context_pressure(
            "context warning",
            codewhale_runtime::context_budget::PressureLevel::High,
        ));

        let result = crate::commands::execute("/config contextual_tips off", &mut app);
        assert!(!result.is_error);
        assert!(!app.guidance.enabled());
        assert_eq!(
            app.status_toasts
                .iter()
                .map(|toast| toast.text.as_str())
                .collect::<Vec<_>>(),
            ["warning receipt", "error receipt"]
        );
        assert!(matches!(
            app.sticky_status.as_ref().unwrap().kind,
            StatusToastKind::ContextPressure(_)
        ));
        assert!(!app.guidance.available());

        assert!(!crate::commands::execute("/config contextual_tips on", &mut app).is_error);
        assert!(app.guidance.enabled());
        assert!(
            !app.guidance.available(),
            "reenabling must not reset the session cap"
        );
    }

    #[test]
    fn contextual_tips_command_persists_and_reports_failed_save() {
        let temp = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(temp.path());
        let mut app = create_test_app();
        Settings::transact(|settings| {
            settings.theme = "terminal".into();
            settings.footer_hint_uses.insert("planning_mode".into(), 2);
            Ok(())
        })
        .unwrap();

        let result = crate::commands::execute("/config contextual_tips off --save", &mut app);
        assert!(!result.is_error);
        let saved = Settings::load_persisted().unwrap();
        assert!(!saved.contextual_tips);
        assert_eq!(saved.theme, "terminal");
        assert_eq!(saved.footer_hint_uses.get("planning_mode"), Some(&2));
        assert!(
            !create_test_app().guidance.enabled(),
            "restart must load the saved opt-out"
        );

        assert!(!crate::commands::execute("/config contextual_tips on --save", &mut app).is_error);
        assert!(create_test_app().guidance.enabled());
        assert_eq!(
            Settings::load_persisted()
                .unwrap()
                .footer_hint_uses
                .get("planning_mode"),
            Some(&2)
        );
        let path = Settings::path().unwrap();
        let before = fs::read(&path).unwrap();
        assert!(
            crate::commands::execute("/config contextual_tips invalid --save", &mut app).is_error
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(app.guidance.enabled());

        let malformed = "contextual_tips = [private_fixture_payload\n";
        fs::write(&path, malformed).unwrap();
        let failed = crate::commands::execute("/config contextual_tips off --save", &mut app);
        assert!(failed.is_error);
        assert!(
            !app.guidance.enabled(),
            "failed persistence still honors the session opt-out"
        );
        assert_eq!(fs::read_to_string(path).unwrap(), malformed);
        let message = failed.message.unwrap();
        assert!(message.contains("could not be saved"), "{message}");
        assert!(
            !message.contains("private_fixture_payload"),
            "parse errors must not echo settings contents"
        );
        assert!(message.ends_with(&app.status_toasts.back().unwrap().text));
    }

    #[test]
    fn config_unknown_setting_suggests_nearest_key() {
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("auto_compcat"));
        assert!(result.is_error);
        let text = result.message.as_deref().unwrap_or_default();
        assert!(
            text.contains("Did you mean `/config auto_compact`?"),
            "{text}"
        );
        assert!(text.contains("/settings text"), "{text}");

        let result = config_command(&mut app, Some("zzqqxxyy"));
        assert!(result.is_error);
        let text = result.message.as_deref().unwrap_or_default();
        assert!(!text.contains("Did you mean"), "{text}");
        assert!(text.contains("/settings text"), "{text}");

        // Internal flags, actions and retired schema defs are not settings a
        // user can look up, and are never suggested.
        for internal in ["feature_intro_shown", "mcp_open", "fast_model"] {
            let result = config_command(&mut app, Some(internal));
            assert!(result.is_error, "{internal}: {:?}", result.message);
            let text = result.message.as_deref().unwrap_or_default();
            assert!(!text.contains(&format!("`/config {internal}`")), "{text}");
        }
    }

    #[test]
    fn config_workflow_and_goal_explain_the_effective_tables() {
        let mut app = create_test_app();
        for token in ["workflow", "goal"] {
            let result = config_command(&mut app, Some(token));
            assert!(
                result.action.is_none(),
                "{token} must not spend a model turn"
            );
            let text = result.message.as_deref().unwrap_or_default();
            assert!(
                text.contains("require_approval_for_writes"),
                "{token}: {text}"
            );
            assert!(text.contains("max_continuations"), "{token}: {text}");
        }
    }

    #[test]
    fn title_config_reports_the_default_not_the_session_override() {
        let config = {
            let __cw_config_init_0_0 =
                Some(" workspace\u{1b}]0;ignored\u{7}\u{202e}-default ".to_string());
            let mut __cw_config_init_0_value: Config = Config::default();
            __cw_config_init_0_value.title = __cw_config_init_0_0;
            __cw_config_init_0_value
        };
        let mut app = create_test_app_with_config(&config);
        assert_eq!(
            app.title_default.as_deref(),
            Some("workspace]0;ignored-default")
        );
        app.window_title = Some("session-override".to_string());

        let shown = show_single_setting(&app, "title");

        assert_eq!(
            shown.message.as_deref(),
            Some("title = workspace]0;ignored-default")
        );
    }

    #[test]
    fn title_config_normalizes_the_live_and_persisted_default() {
        let dir = tempfile::tempdir().expect("isolated config dir");
        let config_path = dir.path().join("config.toml");
        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());

        let result = set_config_value(
            &mut app,
            "title",
            " Ev\u{1b}]0;PWNED\u{7}il\u{202e} Beta ",
            true,
        );

        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.title_default.as_deref(), Some("Ev]0;PWNEDil Beta"));
        assert!(app.needs_redraw);
        let loaded = codewhale_plugins::providers::load_config(Some(config_path), None)
            .expect("reload saved config");
        assert_eq!(loaded.title.as_deref(), Some("Ev]0;PWNEDil Beta"));
    }

    /// The shipped preset must survive its own preflight, or `/config preset
    /// calm` would be refused for a reason the user cannot act on.
    #[test]
    fn the_shipped_preset_passes_its_own_preflight() {
        let app = create_test_app();
        let fields =
            codewhale_runtime::settings::preset_fields("calm").expect("the calm preset exists");
        assert_eq!(preset_preflight(&app, fields), None);
    }

    /// A field the setter would reject must be caught *before* the transaction
    /// opens. Previously the bundle was saved first and the per-field mirror
    /// pass then failed, leaving the user with an error message and a rewritten
    /// settings file.
    #[test]
    fn preset_preflight_refuses_an_invalid_field_before_any_write() {
        let app = create_test_app();
        let refusal = preset_preflight(&app, &[("calm_mode", "true"), ("low_motion", "banana")])
            .expect("an invalid value must be refused");
        assert!(
            refusal.contains("low_motion"),
            "the refusal must name the offending field, got {refusal:?}"
        );
    }

    /// A preset carrying a live-route key is refused whole while a turn runs,
    /// rather than saving the bundle and then failing on that one field.
    #[test]
    fn preset_preflight_refuses_a_live_route_field_while_a_turn_runs() {
        let mut app = create_test_app();
        app.is_loading = true;
        let bundle = [("calm_mode", "true"), ("reasoning_effort", "high")];
        let refusal =
            preset_preflight(&app, &bundle).expect("a live-route field must be refused mid-turn");
        assert!(
            refusal.contains("locked while a turn is running"),
            "got {refusal:?}"
        );

        app.is_loading = false;
        assert_eq!(
            preset_preflight(&app, &bundle),
            None,
            "the same bundle must apply once the turn ends"
        );
    }

    /// The refusal list is the contract for #2982 on the slash surfaces. Keep
    /// restart-only `default_mode` out of it, and mode and permissions, which
    /// the engine applies at its next step boundary mid-turn.
    #[test]
    fn live_route_key_list_covers_every_route_mutating_alias() {
        for key in [
            "model",
            "default_model",
            "reasoning_effort",
            "effort",
            "provider",
        ] {
            assert!(
                live_route_setting_subject(key).is_some(),
                "{key} mutates the active route and must be locked mid-turn"
            );
        }
        for key in [
            "default_mode",
            "mode",
            "approval_mode",
            "approval_policy",
            "approval",
            "theme",
            "calm_mode",
            "rail_panel",
        ] {
            assert!(
                live_route_setting_subject(key).is_none(),
                "{key} does not mutate the active route and must stay settable"
            );
        }
    }

    #[test]
    fn config_preset_calm_applies_bundle_to_session_and_keeps_evidence() {
        let mut app = create_test_app();
        app.calm_mode = false;
        app.show_thinking = true;
        app.show_tool_details = true;
        app.fancy_animations = true;

        let result = config_command(&mut app, Some("preset calm"));
        let message = result.message.unwrap_or_default();
        assert!(
            message.contains("calm"),
            "summary should name the preset: {message}"
        );

        assert!(app.calm_mode);
        assert!(!app.show_tool_details);
        assert!(app.low_motion);
        assert!(!app.fancy_animations);
        assert_eq!(
            app.tool_collapse_mode,
            crate::tui::app::ToolCollapseMode::Calm
        );
        assert_eq!(
            app.transcript_spacing,
            crate::tui::app::TranscriptSpacing::Compact
        );
        // Evidence preserved: thinking is not hidden by the preset.
        assert!(app.show_thinking, "calm preset must not hide thinking");
    }

    #[test]
    fn config_preset_unknown_name_reports_error() {
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("preset turbo"));
        let message = result.message.unwrap_or_default();
        assert!(
            message.to_lowercase().contains("unknown preset"),
            "expected unknown-preset error, got: {message}"
        );
    }

    #[test]
    fn config_preset_save_without_name_reports_usage() {
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("preset --save"));
        let message = result.message.unwrap_or_default();
        assert!(
            message.contains("Usage: /config preset"),
            "expected usage hint, got: {message}"
        );
        assert!(!result.is_error);
    }

    #[test]
    fn work_surface_config_applies_live_and_accepts_bottom() {
        let mut app = create_test_app();

        let result = set_config_value(&mut app, "work_surface_placement", "left", false);
        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(
            app.work_surface.placement,
            crate::tui::work_surface::WorkSurfacePlacement::Left
        );
        let shown = show_single_setting(&app, "work_surface_placement");
        assert_eq!(
            shown.message.as_deref(),
            Some("work_surface_placement = left")
        );

        let result = set_config_value(&mut app, "work_surface_placement", "bottom", false);
        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(
            app.work_surface.placement,
            crate::tui::work_surface::WorkSurfacePlacement::Bottom
        );
    }

    #[test]
    fn rail_command_on_restores_default_top_placement() {
        let mut app = create_test_app();
        app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::Off;

        let result = workbar_command(&mut app, Some("on"));

        assert!(!result.is_error);
        assert_eq!(
            app.work_surface.placement,
            crate::tui::work_surface::WorkSurfacePlacement::Top
        );
        let message = result.message.unwrap_or_default();
        assert!(message.contains("top placement"), "got: {message}");
    }

    #[test]
    fn whale_command_selects_the_main_view_without_taking_composer_focus() {
        let mut app = create_test_app();
        app.onboarding = crate::tui::app::OnboardingState::None;
        app.redaction_gate = false;
        app.input = "kept draft".into();
        app.pet_watch.detach_for_test();

        let on = whale_command(&mut app, None);
        assert!(!on.is_error);
        assert!(app.pet_watch.enabled);
        assert!(crate::tui::pet_watch::is_open(&app));
        assert_eq!(
            on.message.as_deref(),
            Some(&*tr(app.ui_locale, MessageId::PetModeOn))
        );
        assert!(app.view_stack.is_empty());
        // Repeating `on` leaves the composer in the same shell focus.
        assert!(!whale_command(&mut app, Some(" ON ")).is_error);
        assert!(app.pet_watch.enabled);
        assert!(crate::tui::pet_watch::is_open(&app));

        let off = whale_command(&mut app, Some("off"));
        assert!(!off.is_error);
        assert!(!app.pet_watch.enabled);
        assert!(!crate::tui::pet_watch::is_open(&app));
        assert!(app.view_stack.is_empty());
        assert_eq!(app.input, "kept draft");
        assert_eq!(
            off.message.as_deref(),
            Some(&*tr(app.ui_locale, MessageId::PetModeOff))
        );

        // Bare /whale toggles back on; removed verbs are refused with usage.
        assert!(!whale_command(&mut app, None).is_error);
        assert!(app.pet_watch.enabled);
        for removed in ["bogus", "status", "sound on", "export", "avatar"] {
            assert!(whale_command(&mut app, Some(removed)).is_error, "{removed}");
        }
        assert!(app.pet_watch.enabled);
    }

    #[test]
    fn whale_still_name_and_colour_reach_this_terminal_s_whale() {
        let mut app = create_test_app();
        app.pet_watch.detach_for_test();
        assert!(!whale_command(&mut app, Some("still")).is_error);
        assert!(app.pet_watch.still());
        assert!(!whale_command(&mut app, Some("name Moby")).is_error);
        assert_eq!(app.pet_watch.name(), Some("Moby"));
        assert!(!whale_command(&mut app, Some("color #7fb2e0")).is_error);
        assert_eq!(app.pet_watch.color(), Some([0x7f, 0xb2, 0xe0]));
        assert!(!whale_command(&mut app, Some("color default")).is_error);
        assert_eq!(app.pet_watch.color(), None);
        assert!(!whale_command(&mut app, Some("still")).is_error);
        assert!(!app.pet_watch.still());
    }

    #[test]
    fn pet_is_an_unlisted_alias_that_runs_whale() {
        let mut app = create_test_app();
        app.onboarding = crate::tui::app::OnboardingState::None;
        app.redaction_gate = false;
        app.pet_watch.detach_for_test();
        assert!(!crate::commands::execute("/pet", &mut app).is_error);
        assert!(app.pet_watch.enabled);
        assert!(!crate::commands::execute("/PET still", &mut app).is_error);
        assert!(app.pet_watch.still());
        assert!(!crate::commands::execute("/whale", &mut app).is_error);
        assert!(!app.pet_watch.enabled);
        let infos = crate::commands::command_infos();
        assert!(infos.iter().any(|info| info.name == "whale"));
        assert!(
            infos
                .iter()
                .all(|info| info.name != "pet" && !info.aliases.contains(&"pet")),
            "/pet is not listed"
        );
    }

    #[test]
    fn rail_command_reports_narrow_terminal_top_fallback() {
        let mut app = create_test_app();
        app.work_surface.placement = crate::tui::work_surface::WorkSurfacePlacement::Left;
        // A 60-column host is below the side-rail floor, so the effective
        // placement falls back to top; the status must say so rather than
        // claim a left workbar renders.
        let _ = crate::tui::work_surface::height(&mut app, 60, 24, u16::MAX);

        let result = workbar_command(&mut app, None);

        assert!(!result.is_error);
        let message = result.message.unwrap_or_default();
        assert!(message.contains("left placement"), "got: {message}");
        assert!(message.contains("showing top for now"), "got: {message}");
    }

    #[test]
    fn rail_command_off_never_claims_visibility() {
        let mut app = create_test_app();

        let result = workbar_command(&mut app, Some("off"));

        assert!(!result.is_error);
        assert_eq!(
            app.work_surface.placement,
            crate::tui::work_surface::WorkSurfacePlacement::Off
        );
        let message = result.message.unwrap_or_default();
        assert!(message.contains("Workbar is off"), "got: {message}");
        assert!(
            !message.contains("Workbar is visible"),
            "the readout must never claim a hidden surface renders: {message}"
        );
    }

    #[test]
    fn rail_command_rejects_retired_auto_mode() {
        let mut app = create_test_app();

        let result = workbar_command(&mut app, Some("auto"));

        assert!(result.is_error);
        assert!(
            result
                .message
                .as_deref()
                .unwrap_or_default()
                .contains("Usage: /workbar")
        );
    }

    #[test]
    fn test_mode_yolo_hints_shift_tab_and_zidong_aliases_auto() {
        for legacy in ["yolo", "bypass", "4"] {
            let mut app = create_test_app();
            let _ = mode_command(&mut app, Some("agent"));
            let before_approval = app.approval_mode;
            let before_trust = app.trust_mode;
            let before_shell = app.allow_shell;
            let result = mode_command(&mut app, Some(legacy));
            assert!(
                result
                    .message
                    .as_deref()
                    .unwrap_or_default()
                    .contains("Shift+Tab"),
                "expected Shift+Tab hint for /mode {legacy}, got {:?}",
                result.message
            );
            assert_eq!(result.action, None);
            assert!(!app.yolo);
            assert_eq!(app.approval_mode, before_approval);
            assert_eq!(app.trust_mode, before_trust);
            assert_eq!(app.allow_shell, before_shell);
        }

        let mut app = create_test_app();
        let zidong = crate::commands::execute("/zidong", &mut app);
        let auto = crate::commands::execute("/auto", &mut app);
        assert_eq!(zidong.action, auto.action);
        assert!(!app.yolo);
    }

    #[test]
    fn test_mode_switch_command_accepts_names_and_numbers() {
        let mut app = create_test_app();
        let _ = mode_command(&mut app, Some("agent"));
        assert_eq!(app.mode, AppMode::Agent);
        let result = mode_command(&mut app, Some("2"));
        assert_eq!(result.action, Some(AppAction::ModeChanged(AppMode::Plan)));
        assert_eq!(app.mode, AppMode::Plan);
        let result = mode_command(&mut app, Some("act"));
        assert_eq!(result.action, Some(AppAction::ModeChanged(AppMode::Agent)));
        assert_eq!(app.mode, AppMode::Agent);
        let result = crate::commands::execute("/jihua", &mut app);
        assert!(!result.is_error);
        assert_eq!(result.action, Some(AppAction::ModeChanged(AppMode::Plan)));
        assert_eq!(app.mode, AppMode::Plan);
        let _ = mode_command(&mut app, Some("plan"));
        assert_eq!(app.mode, AppMode::Plan);
        let result = mode_command(&mut app, Some("3"));
        assert_eq!(result.action, Some(AppAction::ModeChanged(AppMode::Agent)));
        assert_eq!(app.mode, AppMode::Agent);
        let result = mode_command(&mut app, Some("5"));
        assert!(result.is_error);
        assert_eq!(app.mode, AppMode::Agent);
        let result = mode_command(&mut app, Some("9"));
        assert!(result.is_error);
        assert_eq!(app.mode, AppMode::Agent);
        let result = mode_command(&mut app, Some("4"));
        assert!(result.action.is_none());
        assert_eq!(app.mode, AppMode::Agent);
        assert!(!app.yolo);
        assert!(
            result
                .message
                .as_deref()
                .is_some_and(|message| message.contains("Full Access is a permission posture")),
            "{:?}",
            result.message
        );
    }

    #[test]
    fn test_mode_without_arg_opens_picker() {
        let mut app = create_test_app();
        let result = mode_command(&mut app, None);
        assert!(result.message.is_none());
        assert!(matches!(result.action, Some(AppAction::OpenModePicker)));
    }

    #[test]
    fn test_mode_rejects_unknown_value() {
        let mut app = create_test_app();
        let prior = app.mode;
        let result = mode_command(&mut app, Some("fast"));
        assert!(!result.is_error);
        assert!(matches!(
            result.action,
            Some(AppAction::SetConversationMode { ref id }) if id == "fast"
        ));
        assert_eq!(app.mode, prior);

        let invalid = mode_command(&mut app, Some("fast mode"));
        assert!(invalid.is_error);
        assert!(invalid.message.unwrap().contains("Usage: /mode"));
    }

    #[test]
    fn test_mode_plan_artifact_subcommands_route_to_open_plan_artifact() {
        let mut app = create_test_app();
        let initial_mode = app.mode;
        for (input, expected) in [
            ("plan view", "view"),
            ("plan show", "view"),
            ("plan save", "save"),
            ("plan edit", "edit"),
            ("plan build", "build"),
            ("plan run", "build"),
        ] {
            let result = mode_command(&mut app, Some(input));
            assert!(!result.is_error, "{input}");
            assert_eq!(
                result.action,
                Some(AppAction::OpenPlanArtifact {
                    arg: Some(expected.to_string()),
                }),
                "{input}"
            );
            assert_eq!(app.mode, initial_mode, "{input}");
        }
        let invalid = mode_command(&mut app, Some("plan unknown"));
        assert!(invalid.is_error);
        assert!(invalid.action.is_none());
        assert!(
            invalid
                .message
                .unwrap()
                .contains("Usage: /mode plan [view|save|edit|build]")
        );
    }

    #[test]
    fn test_show_config_defaults_to_native() {
        let mut app = create_test_app();
        app.session.total_tokens = 1234;
        let result = show_config(&mut app, None);
        assert!(result.message.is_none());
        assert!(matches!(result.action, Some(AppAction::OpenConfigView)));
    }

    #[test]
    fn test_show_config_native_opens_config_view() {
        let mut app = create_test_app();
        let result = show_config(&mut app, Some("native"));
        assert!(result.message.is_none());
        assert!(matches!(result.action, Some(AppAction::OpenConfigView)));
    }

    #[test]
    fn test_show_config_tui_and_web_open_the_same_config_view() {
        let mut app = create_test_app();
        for arg in ["tui", "web", "TUI", " Web "] {
            let result = show_config(&mut app, Some(arg));
            assert!(result.message.is_none(), "{arg}");
            assert!(
                matches!(result.action, Some(AppAction::OpenConfigView)),
                "{arg}"
            );
        }
    }

    #[test]
    fn test_show_config_non_editor_token_is_a_key_lookup() {
        // `tui`/`web`/`native` open the config view; every other single token is
        // a `/config <key>` lookup (unknown keys fail as settings, not editors).
        let mut app = create_test_app();
        let result = show_config(&mut app, Some("zzqqxxyy"));
        assert!(result.is_error);
        assert!(result.message.unwrap().contains("Unknown setting"));
    }

    #[test]
    fn test_show_settings_loads_from_file() {
        let _lock = lock_test_env();
        let mut app = create_test_app();
        let report = show_settings(&mut app).expect("settings facts load");
        // Settings should load (may use defaults if file doesn't exist)
        assert!(!report.rows.is_empty());
        assert!(!report.config_file.is_empty());
    }

    #[test]
    fn settings_command_opens_typed_editor_and_preserves_text_mode() {
        let _lock = lock_test_env();
        let mut app = create_test_app();

        let modal = settings_command(&mut app, None);
        assert!(modal.message.is_none());
        assert!(matches!(modal.action, Some(AppAction::OpenConfigView)));

        let text = settings_command(&mut app, Some("text"));
        let message = text.message.as_deref().expect("settings diagnostic text");
        assert!(message.contains("Settings:"), "{message}");
        assert!(
            message.contains("model defaults:     config.toml"),
            "{message}"
        );
        assert!(!message.contains("provider_models:"), "{message}");
        assert!(message.contains("Config file:"), "{message}");
        assert!(text.action.is_none());
    }

    #[test]
    fn config_model_updates_app_state() {
        let mut app = create_test_app();
        let _old_model = app.model.clone();
        let result = config_command(&mut app, Some("model deepseek-v4-flash"));
        assert!(result.message.is_some());
        let msg = result.message.unwrap();
        assert!(msg.contains("model = deepseek-v4-flash"));
        assert_eq!(app.model, "deepseek-v4-flash");
        assert!(matches!(
            result.action,
            Some(AppAction::UpdateCompaction(_))
        ));
    }

    #[test]
    fn config_model_rejects_foreign_model_for_direct_provider() {
        let mut app = create_test_app();
        app.api_provider = ProviderKind::Zai;
        app.model = codewhale_config::catalog::reviewed::constants::ZAI_GLM_5_2_MODEL.to_string();

        let result = set_config_value(&mut app, "model", "deepseek-v4-pro", false);

        assert!(result.is_error);
        assert_eq!(
            app.model,
            codewhale_config::catalog::reviewed::constants::ZAI_GLM_5_2_MODEL
        );
        assert!(result.action.is_none());
        let message = result.message.as_deref().expect("rejection message");
        assert!(
            message.contains("not compatible with provider 'zai'")
                || message.contains("not served by direct provider zai"),
            "unexpected rejection message: {message}"
        );
        assert!(message.contains("deepseek-v4-pro"), "{message}");
    }

    #[test]
    fn config_model_auto_preserves_explicit_thinking() {
        let mut app = create_test_app();
        app.reasoning_effort = ReasoningEffort::Off;
        app.reasoning_effort_preference = Some(ReasoningEffort::Off);

        let result = config_command(&mut app, Some("model auto"));

        assert!(result.message.is_some());
        assert!(app.auto_model);
        assert_eq!(app.model, "auto");
        assert_eq!(app.reasoning_effort, ReasoningEffort::Off);
        assert!(
            result
                .message
                .as_deref()
                .is_some_and(|message| message.contains("thinking = off"))
        );
        assert!(app.last_effective_model.is_none());
        assert!(app.last_effective_reasoning_effort.is_none());
    }

    #[test]
    fn config_model_auto_releases_implicit_fixed_model_thinking() {
        let mut app = create_test_app();
        app.reasoning_effort = ReasoningEffort::Max;
        app.reasoning_effort_preference = None;

        let result = config_command(&mut app, Some("model auto"));

        assert!(result.message.is_some());
        assert!(app.auto_model);
        assert_eq!(app.reasoning_effort, ReasoningEffort::Auto);
        assert_eq!(app.reasoning_effort_preference, None);
        assert!(
            result
                .message
                .as_deref()
                .is_some_and(|message| message.contains("thinking = auto"))
        );
    }

    #[test]
    fn config_reasoning_effort_applies_while_model_routing_is_auto() {
        let mut app = create_test_app();
        app.set_model_selection("auto".to_string());
        app.reasoning_effort = ReasoningEffort::Auto;
        app.reasoning_effort_preference = None;

        let result = set_config_value(&mut app, "reasoning_effort", "low", false);

        assert!(!result.is_error);
        assert_eq!(app.reasoning_effort, ReasoningEffort::Low);
        assert_eq!(app.reasoning_effort_preference, Some(ReasoningEffort::Low));
        assert!(matches!(
            result.action,
            Some(AppAction::UpdateCompaction(_))
        ));
    }

    #[test]
    fn config_default_model_cannot_replace_a_non_deepseek_live_route() {
        let temp_root = tempfile::tempdir().expect("isolated configuration");
        let _guard = EnvGuard::new(temp_root.path());
        let config_path =
            codewhale_runtime::config_persistence::config_toml_path(None).expect("config path");
        fs::create_dir_all(config_path.parent().expect("config directory")).expect("mkdir");
        fs::write(
            &config_path,
            "provider = 'zai'\n[providers.zai]\nmodel = 'GLM-5.2'\n",
        )
        .expect("config");
        let mut app = create_test_app();
        app.api_provider = ProviderKind::Zai;
        app.model = codewhale_config::catalog::reviewed::constants::ZAI_GLM_5_2_MODEL.to_string();
        app.auto_model = false;

        let session_only = set_config_value(&mut app, "default_model", "deepseek-v4-flash", false);

        assert!(session_only.is_error);
        assert_eq!(
            app.model,
            codewhale_config::catalog::reviewed::constants::ZAI_GLM_5_2_MODEL
        );
        assert!(session_only.action.is_none());
        assert!(
            session_only
                .message
                .as_deref()
                .is_some_and(|message| message.contains("DeepSeek startup fallback"))
        );

        let saved = set_config_value(&mut app, "default_model", "deepseek-v4-flash", true);

        assert!(!saved.is_error);
        assert_eq!(
            app.model,
            codewhale_config::catalog::reviewed::constants::ZAI_GLM_5_2_MODEL
        );
        assert!(saved.action.is_none());
        assert!(
            saved
                .message
                .as_deref()
                .is_some_and(|message| message.contains("active zai/GLM-5.2 is unchanged"))
        );
        let persisted: toml::Value =
            toml::from_str(&fs::read_to_string(&config_path).expect("saved config")).expect("toml");
        assert_eq!(
            persisted["providers"]["deepseek"]["model"].as_str(),
            Some("deepseek-v4-flash")
        );
        assert_eq!(persisted["provider"].as_str(), Some("zai"));
        assert_eq!(
            saved_deepseek_default_model(&app).expect("saved value"),
            "deepseek-v4-flash"
        );
        assert!(
            Settings::load_persisted()
                .expect("settings")
                .default_model
                .is_none()
        );
    }

    #[test]
    fn saved_automatic_model_selection_round_trips_every_provider_route() {
        let temp_root = tempfile::tempdir().expect("isolated configuration");
        let _guard = EnvGuard::new(temp_root.path());
        let config_path = codewhale_runtime::config_persistence::config_toml_path(None).unwrap();
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        for (provider, selector, table, initial) in [
            (
                ProviderKind::Deepseek,
                "deepseek",
                "deepseek",
                "deepseek-v4-pro",
            ),
            (
                ProviderKind::Deepseek,
                "deepseek-cn",
                "deepseek_cn",
                "deepseek-v4-pro",
            ),
            (ProviderKind::Zai, "zai", "zai", "GLM-5.3"),
        ] {
            fs::write(
                &config_path,
                format!("provider = '{selector}'\n[providers.{table}]\nmodel = '{initial}'\n"),
            )
            .unwrap();
            let mut app = create_test_app();
            app.set_provider_identity(provider, selector);
            app.model = initial.to_string();
            app.auto_model = false;
            let result = set_config_value(&mut app, "model", "auto", true);
            assert!(!result.is_error, "{:?}", result.message);
            assert!(app.auto_model);
            assert!(
                result
                    .message
                    .as_deref()
                    .is_some_and(|m| m.contains("saved"))
            );
            let persisted: toml::Value =
                toml::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
            assert_eq!(
                persisted["providers"][table]["model"].as_str(),
                Some("auto")
            );
            let loaded =
                codewhale_plugins::providers::load_config(Some(config_path.clone()), None).unwrap();
            assert_eq!(
                loaded.default_model(),
                "auto",
                "{selector} must consume its saved choice"
            );
        }
    }

    #[test]
    fn config_default_model_save_accepts_models_declared_for_the_deepseek_route() {
        let temp_root = tempfile::tempdir().expect("isolated configuration");
        let _guard = EnvGuard::new(temp_root.path());
        // The declaration matches on the saved DeepSeek route's base URL; keep
        // ambient endpoint overrides out of the comparison.
        let _base_url_env = [
            EnvVarGuard::remove("CODEWHALE_BASE_URL"),
            EnvVarGuard::remove("DEEPSEEK_BASE_URL"),
        ];
        let config_path =
            codewhale_runtime::config_persistence::config_toml_path(None).expect("config path");
        fs::create_dir_all(config_path.parent().expect("config directory")).expect("mkdir");
        fs::write(
            &config_path,
            "provider = 'zai'\n[providers.zai]\nmodel = 'GLM-5.2'\n[providers.deepseek]\nbase_url = 'https://my-gateway.example/v1'\n[[custom_models]]\nprovider = 'deepseek'\nbase_url = 'https://my-gateway.example/v1'\nid = 'my-llm'\n",
        )
        .expect("config");

        let mut app = create_test_app();
        app.api_provider = ProviderKind::Zai;
        app.model = codewhale_config::catalog::reviewed::constants::ZAI_GLM_5_2_MODEL.to_string();
        app.auto_model = false;

        let result = set_config_value(&mut app, "default_model", "my-llm", true);

        assert!(!result.is_error, "{:?}", result.message);
        let persisted: toml::Value =
            toml::from_str(&fs::read_to_string(&config_path).expect("saved config")).expect("toml");
        assert_eq!(
            persisted["providers"]["deepseek"]["model"].as_str(),
            Some("my-llm")
        );
        // The same id on a different DeepSeek endpoint is not declared for the
        // saved route and must still be rejected by catalog normalization.
        fs::write(
            &config_path,
            "provider = 'zai'\n[providers.zai]\nmodel = 'GLM-5.2'\n[providers.deepseek]\nbase_url = 'https://other-gateway.example/v1'\n[[custom_models]]\nprovider = 'deepseek'\nbase_url = 'https://my-gateway.example/v1'\nid = 'my-llm'\n",
        )
        .expect("config");
        let rejected = set_config_value(&mut app, "default_model", "my-llm", true);
        assert!(rejected.is_error, "{:?}", rejected.message);
    }

    #[test]
    fn saved_model_display_uses_the_same_profile_root_precedence_as_startup() {
        let temp_root = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(temp_root.path());
        let path = codewhale_runtime::config_persistence::config_toml_path(None).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut app = create_test_app();
        app.config_path = Some(path.clone());
        app.config_profile = Some("pro".to_string());
        for field in ["default_text_model", "model"] {
            fs::write(&path, format!("route_preferences_version = 1\nprovider = 'deepseek'\n[providers.deepseek]\nmodel = 'deepseek-v4-flash'\n[profiles.pro]\n{field} = 'deepseek-v4-pro'\n")).unwrap();
            let configured =
                Config::from_saved_document(&fs::read_to_string(&path).unwrap(), Some("pro"))
                    .unwrap();
            assert_eq!(configured.default_model(), "deepseek-v4-pro");
            assert_eq!(
                saved_deepseek_default_model(&app).unwrap(),
                configured.default_model()
            );
        }
    }

    #[test]
    fn config_reasoning_effort_uses_codex_provider_labels() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-codex-effort-config-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let mut app = create_test_app();
        app.api_provider = ProviderKind::OpenaiCodex;
        app.reasoning_effort = ReasoningEffort::High;

        let result = set_config_value(&mut app, "reasoning_effort", "off", false);

        assert_eq!(app.reasoning_effort, ReasoningEffort::Low);
        assert_eq!(app.reasoning_effort_preference, Some(ReasoningEffort::Off));
        assert_eq!(
            result.message.as_deref(),
            Some("reasoning_effort = low (session only, add --save to persist)")
        );

        let result = set_config_value(&mut app, "reasoning_effort", "xhigh", false);

        // `xhigh` stopped collapsing into `Max` when the ladder gave it a rung.
        assert_eq!(app.reasoning_effort, ReasoningEffort::XHigh);
        assert_eq!(
            result.message.as_deref(),
            Some("reasoning_effort = xhigh (session only, add --save to persist)")
        );
    }

    #[test]
    fn config_fancy_animations_keeps_ghostty_full_motion() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-ghostty-fancy-config-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let _tmux = EnvVarGuard::remove("TMUX");
        let _sty = EnvVarGuard::remove("STY");
        let _tilix_id = EnvVarGuard::remove("TILIX_ID");
        let _terminator_uuid = EnvVarGuard::remove("TERMINATOR_UUID");
        // Neutralize the SSH markers: production intentionally caps motion
        // over SSH, and the suite routinely runs inside one.
        let _ssh_client = EnvVarGuard::remove("SSH_CLIENT");
        let _ssh_connection = EnvVarGuard::remove("SSH_CONNECTION");
        let _ssh_tty = EnvVarGuard::remove("SSH_TTY");
        let prev_term_program = env::var_os("TERM_PROGRAM");
        // Safety: test-only environment mutation guarded by EnvGuard's lock.
        unsafe {
            env::set_var("TERM_PROGRAM", "Ghostty");
        }

        let mut app = create_test_app();
        assert!(app.fancy_animations);
        assert!(!app.constrained_frame_rate);

        let result = set_config_value(&mut app, "fancy_animations", "true", false);

        assert!(!result.is_error);
        assert!(
            app.fancy_animations,
            "Ghostty must keep authored motion enabled"
        );
        assert_eq!(
            result.message.as_deref(),
            Some("fancy_animations = true (session only, add --save to persist)")
        );

        // Safety: cleanup under EnvGuard's lock.
        unsafe {
            match prev_term_program {
                Some(v) => env::set_var("TERM_PROGRAM", v),
                None => env::remove_var("TERM_PROGRAM"),
            }
        }
    }

    #[test]
    fn config_model_accepts_future_deepseek_model_id() {
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("model deepseek-v4"));
        assert!(result.message.is_some());
        let msg = result.message.unwrap();
        assert!(msg.contains("model = deepseek-v4"));
        assert_eq!(app.model, "deepseek-v4");
    }

    #[test]
    fn config_model_with_save_flag() {
        let temp_root = tempfile::tempdir().expect("isolated settings dir");
        let _guard = EnvGuard::new(temp_root.path());
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("model deepseek-v4-flash --save"));
        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.model, "deepseek-v4-flash");
        let config_path =
            codewhale_runtime::config_persistence::config_toml_path(app.config_path.as_deref())
                .expect("config path");
        let persisted: toml::Value =
            toml::from_str(&fs::read_to_string(config_path).expect("saved config")).expect("toml");
        assert_eq!(persisted["provider"].as_str(), Some("deepseek"));
        assert_eq!(
            persisted["providers"]["deepseek"]["model"].as_str(),
            Some("deepseek-v4-flash")
        );
        assert!(
            Settings::load_persisted()
                .expect("settings")
                .provider_models
                .is_none()
        );
    }

    #[test]
    fn failed_model_save_keeps_the_live_selection() {
        let temp_root = tempfile::tempdir().expect("isolated config");
        let _guard = EnvGuard::new(temp_root.path());
        let mut app = create_test_app();
        let previous = app.model.clone();
        let blocked_path = temp_root.path().join("config-directory");
        fs::create_dir(&blocked_path).expect("blocked config path");
        app.config_path = Some(blocked_path);

        let result = config_command(&mut app, Some("model deepseek-v4-flash --save"));

        assert!(result.is_error);
        assert!(result.action.is_none());
        assert_eq!(app.model, previous);
    }

    #[test]
    fn hosted_ollama_model_saves_keep_the_legacy_provider_slot() {
        use crate::tui::app::PendingRouteSave;
        use crate::tui::views::route_save_prompt::RouteSaveChoice;

        let temp_root = tempfile::tempdir().expect("isolated config");
        let _guard = EnvGuard::new(temp_root.path());
        let config_path = temp_root.path().join(".codewhale/config.toml");
        fs::create_dir_all(config_path.parent().expect("config parent")).expect("config home");
        fs::write(
            &config_path,
            "provider = \"ollama\"\n[providers.ollama]\nbase_url = \"https://ollama.com/v1\"\nmodel = \"original:cloud\"\napi_key_env = \"TEST_OLLAMA_KEY\"\n",
        )
        .expect("legacy hosted config");
        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        app.set_provider_identity_record(
            codewhale_plugins::providers::load_config(Some(config_path.clone()), None)
                .expect("captured hosted config")
                .active_provider_identity()
                .expect("captured hosted identity"),
        );
        app.active_route_base_url = "https://ollama.com/v1".to_string();
        app.model_ids_passthrough = true;

        for (index, model) in ["live:cloud", "pending:cloud", "command:cloud"]
            .into_iter()
            .enumerate()
        {
            app.model = model.to_string();
            match index {
                0 => {
                    let receipt = app
                        .try_save_live_route_as_startup_default()
                        .expect("remember live hosted route");
                    assert!(receipt.contains("ollama-cloud/live:cloud"), "{receipt}");
                }
                1 => {
                    app.pending_route_save = Some(PendingRouteSave {
                        provider_identity: "ollama-cloud".to_string(),
                        model: model.to_string(),
                        automatic: false,
                        fleet: None,
                    });
                    let receipt = app.apply_route_save_choice(RouteSaveChoice::SaveAsDefault);
                    assert!(receipt.starts_with("Remembered "), "{receipt}");
                }
                _ => {
                    let result = set_config_value(&mut app, "model", model, true);
                    assert!(!result.is_error, "{:?}", result.message);
                }
            }
            let saved: toml::Value =
                toml::from_str(&fs::read_to_string(&config_path).expect("saved config"))
                    .expect("valid config");
            assert_eq!(saved["provider"].as_str(), Some("ollama"));
            assert_eq!(saved["providers"]["ollama"]["model"].as_str(), Some(model));
            assert_eq!(
                saved["providers"]["ollama"]["base_url"].as_str(),
                Some("https://ollama.com/v1")
            );
            assert_eq!(
                saved["providers"]["ollama"]["api_key_env"].as_str(),
                Some("TEST_OLLAMA_KEY")
            );
            assert!(saved["providers"].get("ollama_cloud").is_none());
            assert!(saved["providers"].get("ollama-cloud").is_none());
            assert_eq!(app.provider_identity_for_persistence(), "ollama-cloud");
            assert_eq!(app.provider_id_for_persistence(), Some("ollama"));
        }
    }

    #[test]
    fn config_default_mode_normal_save_reports_normalized_value() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-default-mode-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let mut app = create_test_app();
        let result = config_command(&mut app, Some("default_mode normal --save"));
        let msg = result.message.unwrap();
        assert_eq!(msg, "default_mode = agent (saved)");
        assert_eq!(app.mode, AppMode::Agent);

        let settings_path = Settings::path().unwrap();
        let saved = fs::read_to_string(settings_path).unwrap();
        assert!(saved.contains("default_mode = \"agent\""));
    }

    #[test]
    fn config_command_cost_currency_save_persists_value() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-cost-currency-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let mut app = create_test_app();
        let result = config_command(&mut app, Some("cost_currency cny --save"));
        let msg = result.message.unwrap();

        assert_eq!(msg, "cost_currency = cny (saved)");
        assert_eq!(
            app.cost_currency,
            codewhale_config::pricing::CostCurrency::Cny
        );

        let settings_path = Settings::path().unwrap();
        let saved = fs::read_to_string(settings_path).unwrap();
        assert!(saved.contains("cost_currency = \"cny\""));
    }

    #[test]
    fn config_command_base_url_save_persists_value() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "deepseek-tui-base-url-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let mut app = create_test_app();
        let result = config_command(
            &mut app,
            Some("base_url https://example.internal.local/v1 --save"),
        );
        let msg = result.message.unwrap();
        let saved_path = codewhale_runtime::config_persistence::config_toml_path(None).unwrap();
        let saved = fs::read_to_string(&saved_path).unwrap();

        // The active DeepSeek route's own table, not a top-level key (#6394).
        assert_eq!(
            msg,
            format!(
                "base_url = https://example.internal.local/v1 for deepseek (saved to {}; restart required)",
                saved_path.display()
            )
        );
        let table: toml::Table = toml::from_str(&saved).unwrap();
        assert_eq!(
            table["providers"]["deepseek"]["base_url"].as_str(),
            Some("https://example.internal.local/v1")
        );
        assert!(table.get("base_url").is_none(), "{saved}");
    }

    #[test]
    fn config_command_provider_emits_switch_action() {
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("provider openrouter"));

        assert!(!result.is_error);
        assert_eq!(result.message.as_deref(), Some("provider = openrouter"));
        match result.action {
            Some(AppAction::SwitchProvider { provider, model }) => {
                assert_eq!(provider.as_str(), ProviderKind::Openrouter.as_str());
                assert_eq!(model, None);
            }
            other => panic!("expected SwitchProvider action, got {other:?}"),
        }
    }

    #[test]
    fn config_command_provider_rejects_unknown_provider() {
        let mut app = create_test_app();
        // "anthropic" became a real provider in #3014; probe with an id that
        // stays unknown.
        let result = config_command(&mut app, Some("provider not-a-provider"));
        assert!(result.is_error);
        let msg = result.message.unwrap();
        assert!(msg.contains("Unknown provider 'not-a-provider'"));
        assert!(msg.contains("openrouter"));
        assert!(msg.contains("xiaomi-mimo"));
    }

    #[test]
    fn config_command_allow_shell_enables_agent_shell_session_only() {
        let mut app = create_test_app();
        assert!(!app.allow_shell);

        let result = config_command(&mut app, Some("allow_shell true"));
        assert!(!result.is_error);
        assert!(app.allow_shell);
        let msg = result.message.unwrap();

        assert!(msg.contains("allow_shell = true"));
        assert!(msg.contains("session only"));
        assert!(msg.contains("Work mode"));
        assert!(msg.contains("approval gating"));
        assert!(msg.contains("next turn"));
        assert!(msg.contains("Full Access (Shift+Tab) also enables shell and auto-approves"));
    }

    #[test]
    fn config_command_allow_shell_save_persists_root_boolean() {
        let temp_root = tempfile::tempdir().expect("isolated config dir");
        let _guard = EnvGuard::new(temp_root.path());

        let config_path = temp_root.path().join("custom-config.toml");

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        let result = config_command(&mut app, Some("allow_shell true --save"));
        let msg = result.message.unwrap();
        let saved = fs::read_to_string(&config_path).unwrap();

        assert!(app.allow_shell);
        assert_eq!(
            msg,
            format!(
                "allow_shell = true (saved to {}). Work mode will expose shell on the next turn with approval gating. Full Access (Shift+Tab) also enables shell and auto-approves.",
                config_path.display()
            )
        );
        assert!(saved.contains("allow_shell = true"));
    }

    #[test]
    fn config_command_allow_shell_rejects_invalid_boolean() {
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("allow_shell maybe"));
        assert!(result.is_error);
        assert!(!app.allow_shell);
        let msg = result.message.unwrap();
        assert!(msg.contains("Failed to parse boolean 'maybe'"));
    }

    #[test]
    fn config_command_cannot_bypass_project_shell_constraint() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-project-shell-control-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let root_config = temp_root.join(".deepseek").join("config.toml");
        fs::write(&root_config, "# user root\n").unwrap();
        let workspace = temp_root.join("workspace");
        fs::create_dir_all(workspace.join(codewhale_config::CODEWHALE_APP_DIR)).unwrap();
        fs::write(
            workspace
                .join(codewhale_config::CODEWHALE_APP_DIR)
                .join("config.toml"),
            "allow_shell = false\n",
        )
        .unwrap();
        let mut app = create_test_app();
        app.config_path = Some(root_config.clone());
        app.workspace = workspace;
        app.set_agent_shell_access(false);

        let result = config_command(&mut app, Some("allow_shell true --save"));

        assert!(result.is_error, "{:?}", result.message);
        assert!(!app.allow_shell);
        assert!(
            result
                .message
                .as_deref()
                .is_some_and(|message| message.contains("project configuration"))
        );
        assert!(
            !fs::read_to_string(root_config)
                .unwrap()
                .contains("allow_shell")
        );
    }

    #[test]
    fn config_command_cannot_bypass_environment_shell_constraint() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-env-shell-control-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join(".deepseek").join("config.toml");
        fs::write(&config_path, "# root\n").unwrap();
        // Safety: EnvGuard holds the process-wide environment lock and restores
        // this variable on drop.
        unsafe { env::set_var("DEEPSEEK_ALLOW_SHELL", "false") };
        let config =
            codewhale_plugins::providers::load_config(Some(config_path.clone()), None).unwrap();
        let mut app = create_test_app_with_config(&config);
        app.config_path = Some(config_path);
        app.set_agent_shell_access(false);

        let result = config_command(&mut app, Some("allow_shell true"));

        assert!(result.is_error, "{:?}", result.message);
        assert!(!app.allow_shell);
        assert!(
            result
                .message
                .as_deref()
                .is_some_and(|message| message.contains("DEEPSEEK_ALLOW_SHELL"))
        );
    }

    #[test]
    fn config_command_cannot_bypass_project_or_environment_approval() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-external-approval-control-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let root_config = temp_root.join(".deepseek").join("config.toml");
        fs::write(&root_config, "# root\n").unwrap();
        let workspace = temp_root.join("workspace");
        fs::create_dir_all(workspace.join(codewhale_config::CODEWHALE_APP_DIR)).unwrap();
        fs::write(
            workspace
                .join(codewhale_config::CODEWHALE_APP_DIR)
                .join("config.toml"),
            "approval_policy = \"never\"\n",
        )
        .unwrap();
        let mut app = create_test_app();
        app.config_path = Some(root_config.clone());
        app.workspace = workspace;
        app.set_agent_approval_posture(ApprovalMode::Never);

        let project_result = config_command(&mut app, Some("approval_mode full-access"));
        assert!(project_result.is_error, "{:?}", project_result.message);
        assert_eq!(app.approval_mode, ApprovalMode::Never);

        // Move outside the project and make the environment the controlling
        // source for the second half of the regression.
        app.workspace = temp_root.join("clean-workspace");
        fs::create_dir_all(&app.workspace).unwrap();
        // Safety: EnvGuard holds the process-wide environment lock and restores
        // this variable on drop.
        unsafe { env::set_var("DEEPSEEK_APPROVAL_POLICY", "never") };
        let env_result = config_command(&mut app, Some("approval_mode auto"));
        assert!(env_result.is_error, "{:?}", env_result.message);
        assert_eq!(app.approval_mode, ApprovalMode::Never);
        assert!(
            env_result
                .message
                .as_deref()
                .is_some_and(|message| message.contains("DEEPSEEK_APPROVAL_POLICY"))
        );
    }

    #[test]
    fn config_command_shell_choice_survives_plan_round_trip() {
        let mut app = create_test_app();
        app.set_agent_approval_posture(ApprovalMode::Bypass);

        let result = config_command(&mut app, Some("allow_shell true"));

        assert!(!result.is_error, "{:?}", result.message);
        app.set_mode(AppMode::Plan);
        assert!(!app.allow_shell);
        app.set_mode(AppMode::Agent);
        assert!(app.allow_shell);
        assert_eq!(app.approval_mode, ApprovalMode::Bypass);
    }

    #[test]
    fn config_command_subagents_off_save_persists_and_updates_runtime() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-subagents-off-save-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let config_path = temp_root.join("custom-config.toml");

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        let result = config_command(&mut app, Some("subagents off --save"));
        let msg = result.message.unwrap();
        let saved = fs::read_to_string(&config_path).unwrap();

        assert!(!result.is_error);
        assert!(msg.contains("subagents.enabled = false"));
        assert!(msg.contains("saved to"));
        assert!(saved.contains("[subagents]"));
        assert!(saved.contains("enabled = false"));
        match result.action {
            Some(AppAction::UpdateSubagentRuntimeConfig { enabled, .. }) => {
                assert!(!enabled);
            }
            other => panic!("expected subagent runtime update, got {other:?}"),
        }
    }

    #[test]
    fn config_command_subagents_depth_save_clamps_to_ceiling() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-subagents-depth-save-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let config_path = temp_root.join("custom-config.toml");

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        let result = config_command(&mut app, Some("subagents max_depth 99 --save"));
        let msg = result.message.unwrap();
        let saved = fs::read_to_string(&config_path).unwrap();
        let ceiling = 99;

        assert!(!result.is_error);
        assert!(msg.contains(&format!("subagents.max_depth = {ceiling}")));
        assert!(!msg.contains("clamped"));
        assert!(saved.contains(&format!("max_depth = {ceiling}")));
        match result.action {
            Some(AppAction::UpdateSubagentRuntimeConfig {
                max_spawn_depth, ..
            }) => {
                assert_eq!(max_spawn_depth, ceiling);
            }
            other => panic!("expected subagent runtime update, got {other:?}"),
        }
    }

    #[test]
    fn config_command_subagents_status_shows_raw_and_resolved_values() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-subagents-status-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let config_path = temp_root.join("custom-config.toml");
        fs::write(
            &config_path,
            r#"
[subagents]
enabled = true
max_concurrent = 2
max_depth = 0
launch_concurrency = 5
api_timeout_secs = 0
heartbeat_timeout_secs = 1
"#,
        )
        .unwrap();

        let mut app = create_test_app();
        app.config_path = Some(config_path);
        let result = config_command(&mut app, Some("subagents status"));
        let msg = result.message.unwrap();

        assert!(!result.is_error);
        assert!(msg.contains("Sub-agents: disabled (subagents.max_depth=0)"));
        assert!(msg.contains("Active provider: deepseek"));
        assert!(
            msg.contains("subagents.max_concurrent = 2 (resolved global 2; active provider 2)")
        );
        assert!(
            msg.contains("subagents.launch_concurrency = 5 (resolved global 2; active provider 2)")
        );
        assert!(
            msg.contains(
                "subagents.api_timeout_secs = 0 (resolved global 600; active provider 600)"
            )
        );
        assert!(msg.contains(
            "subagents.heartbeat_timeout_secs = 1 (resolved global 630; active provider 630)"
        ));
        assert!(msg.contains("subagents.providers.deepseek = inherits global"));
    }

    #[test]
    fn config_command_audit_lists_editability_and_current_values() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-config-audit-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        // Hermetic: the audit reads Settings::load(); without this guard the
        // developer's real saved permission_posture leaks in and the
        // "(unset)" assertion below becomes machine-dependent.
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join("custom-config.toml");
        fs::write(
            &config_path,
            r#"
base_url = "https://api.from-config.local/v1"
instructions = ["~/global.md"]
prompt_suggestion = true

[subagents]
enabled = false
max_concurrent = 4

[search]
provider = "bing"

[notifications]
method = "osc9"
threshold_secs = 45
quiet = true
completion_sound = "off"
"#,
        )
        .unwrap();

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        app.approval_mode = ApprovalMode::Never;
        app.stream_chunk_timeout_secs = 45;

        let result = config_command(&mut app, Some("audit"));
        let msg = result.message.unwrap();

        assert!(!result.is_error);
        assert!(msg.contains("Config editability audit"));
        assert!(msg.contains(&format!("Config path: {}", config_path.display())));
        assert!(msg.contains("effective_permissions | Never | runtime"));
        assert!(msg.contains("permission_posture | (unset) | TUI settings"));
        assert!(msg.contains("approval_policy | (unset) | persisted config"));
        assert!(msg.contains("stream_chunk_timeout_secs | 45 | runtime+persisted"));
        assert!(msg.contains("subagents.enabled | false | runtime+persisted"));
        assert!(msg.contains("subagents.max_concurrent | 4 | runtime+persisted"));
        assert!(msg.contains("base_url | https://api.from-config.local/v1 | persisted restart"));
        assert!(msg.contains("providers.<active>.context_window | (unset) | persisted restart"));
        assert!(msg.contains("effective_context_window |"), "{msg}");
        assert!(msg.contains("| runtime | /config context_window"), "{msg}");
        assert!(msg.contains("instructions | configured | file-only restart"));
        assert!(msg.contains("network | unset | file-only"));
        assert!(
            msg.contains("search.provider | bing (source: config.toml) | runtime+persisted"),
            "{msg}"
        );
        assert!(
            msg.contains("prompt_suggestion | true | runtime+persisted"),
            "{msg}"
        );
        assert!(
            msg.contains(
                "notifications | method=osc9 threshold=45s sound=legacy quiet=true quiet_hours=off | runtime+persisted"
            ),
            "{msg}"
        );

        app.mode = AppMode::Plan;
        let plan_msg = config_command(&mut app, Some("audit"))
            .message
            .expect("Plan audit message");
        assert!(
            plan_msg.contains("effective_permissions | Read Only | runtime"),
            "{plan_msg}"
        );
    }

    #[test]
    fn config_command_shows_search_prompt_suggestion_and_notifications() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-config-discovery-show-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join("custom-config.toml");
        fs::write(
            &config_path,
            r#"
prompt_suggestion = true

[search]
provider = "tavily"

[notifications]
method = "bel"
threshold_secs = 12
quiet = false
completion_sound = "bell"
"#,
        )
        .unwrap();

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        // This fixture starts App with defaults; seed its current Config view
        // as the real constructor does before asking a live-session query.
        app.notification_settings =
            codewhale_plugins::providers::load_config(Some(config_path), None)
                .unwrap()
                .notifications_config();

        let search = config_command(&mut app, Some("search.provider"));
        assert!(!search.is_error, "{:?}", search.message);
        assert_eq!(
            search.message.as_deref(),
            Some("search.provider = tavily (source: config.toml)")
        );

        let suggestion = config_command(&mut app, Some("prompt_suggestion"));
        assert!(!suggestion.is_error, "{:?}", suggestion.message);
        assert_eq!(
            suggestion.message.as_deref(),
            Some("prompt_suggestion = true")
        );

        let notifications = config_command(&mut app, Some("notifications"));
        let notifications_msg = notifications.message.expect("notifications status");
        assert!(!notifications.is_error, "{notifications_msg}");
        assert!(
            notifications_msg.contains("method = bel"),
            "{notifications_msg}"
        );
        assert!(
            notifications_msg.contains("threshold_secs = 12"),
            "{notifications_msg}"
        );
        assert!(
            notifications_msg.contains("completion_sound = bell"),
            "{notifications_msg}"
        );
    }

    #[test]
    fn unparseable_config_reports_lookup_failure_not_unknown_setting() {
        let temp_root = tempfile::tempdir().expect("isolated config dir");
        let _guard = EnvGuard::new(temp_root.path());
        let config_path = temp_root.path().join("custom-config.toml");
        fs::write(&config_path, "search = [unterminated").unwrap();

        let mut app = create_test_app();
        app.config_path = Some(config_path);

        let result = show_single_setting(&app, "search");
        assert!(result.is_error, "{:?}", result.message);
        let message = result.message.expect("lookup failure message");
        assert!(message.contains("Failed to load config"), "{message}");
        assert!(!message.contains("Unknown setting"), "{message}");
    }

    #[test]
    fn allow_shell_reply_follows_the_ui_locale() {
        let temp_root = tempfile::tempdir().expect("isolated config dir");
        let _guard = EnvGuard::new(temp_root.path());
        let config_path = temp_root.path().join("custom-config.toml");
        fs::write(&config_path, "").unwrap();

        let mut app = create_test_app();
        app.config_path = Some(config_path);
        let mut replies = Vec::new();
        for locale in [
            codewhale_localization::Locale::En,
            codewhale_localization::Locale::ZhHans,
        ] {
            app.ui_locale = locale;
            for value in ["true", "false"] {
                let result = set_config_value(&mut app, "allow_shell", value, false);
                assert!(!result.is_error, "{:?}", result.message);
                replies.push(result.message.expect("allow_shell reply"));
            }
        }
        assert_ne!(replies[0], replies[2]);
        assert_ne!(replies[1], replies[3]);
    }

    #[test]
    fn config_command_shows_autodetected_tavily_key_source() {
        let temp_root = tempfile::tempdir().expect("isolated config dir");
        let _guard = EnvGuard::new(temp_root.path());
        let config_path = temp_root.path().join("custom-config.toml");
        fs::write(
            &config_path,
            r#"
[search]
api_key = "tvly-autodetected"
"#,
        )
        .unwrap();

        let mut app = create_test_app();
        app.config_path = Some(config_path);

        let search = config_command(&mut app, Some("search.provider"));
        assert!(!search.is_error, "{:?}", search.message);
        let message = search.message.expect("search provider display");
        assert_eq!(message, "search.provider = tavily (source: tavily key)");
        assert!(
            !message.contains("TAVILY_API_KEY"),
            "a generic `tvly-` key must not be reported as the env var: {message}"
        );
    }

    #[test]
    fn config_command_sets_search_prompt_suggestion_and_notifications() {
        let temp_root = tempfile::tempdir().expect("isolated config dir");
        let _guard = EnvGuard::new(temp_root.path());
        let config_path = temp_root.path().join("custom-config.toml");

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());

        let search = config_command(&mut app, Some("search.provider duckduckgo --save"));
        assert!(!search.is_error, "{:?}", search.message);
        match search.action {
            Some(AppAction::UpdateSearchProvider {
                provider: Some(provider),
                session_only: false,
            }) => {
                assert_eq!(provider, SearchProvider::DuckDuckGo);
            }
            other => panic!("expected UpdateSearchProvider, got {other:?}"),
        }

        let suggestion = config_command(&mut app, Some("prompt_suggestion true --save"));
        assert!(!suggestion.is_error, "{:?}", suggestion.message);
        match suggestion.action {
            Some(AppAction::UpdatePromptSuggestion { enabled }) => assert!(enabled),
            other => panic!("expected UpdatePromptSuggestion, got {other:?}"),
        }

        let notifications = config_command(&mut app, Some("notifications method osc9 --save"));
        assert!(!notifications.is_error, "{:?}", notifications.message);
        match notifications.action {
            Some(AppAction::UpdateNotification {
                update: NotificationConfigUpdate::Method(method),
            }) => assert_eq!(method, NotificationMethod::Osc9),
            other => panic!("expected UpdateNotification method, got {other:?}"),
        }

        let saved = fs::read_to_string(&config_path).unwrap();
        assert!(saved.contains("provider = \"duckduckgo\""), "{saved}");
        assert!(saved.contains("prompt_suggestion = true"), "{saved}");
        assert!(saved.contains("method = \"osc9\""), "{saved}");

        let loaded = codewhale_plugins::providers::load_config(Some(config_path), None)
            .expect("reloaded config");
        assert_eq!(loaded.search_provider(), SearchProvider::DuckDuckGo);
        assert!(loaded.prompt_suggestion_enabled());
        assert_eq!(
            loaded.notifications_config().method,
            NotificationMethod::Osc9
        );
    }

    #[test]
    fn search_provider_status_distinguishes_a_session_override_and_a_later_save() {
        let root = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(root.path());
        let path = root.path().join("config.toml");
        fs::write(&path, "[search]\nprovider = 'bing'\n").unwrap();
        let mut app = create_test_app();
        app.config_path = Some(path);
        let mut config = load_command_config(&app).unwrap();
        app.select_search_provider(&mut config, Some(SearchProvider::Exa), true);
        let status = config_command(&mut app, Some("search.provider"))
            .message
            .unwrap();
        assert!(
            status.contains("exa") && status.contains("SESSION") && status.contains("bing"),
            "{status}"
        );
        app.select_search_provider(&mut config, Some(SearchProvider::DuckDuckGo), false);
        assert!(app.search_override(&config).is_none());
        app.set_current_session_id(Some("next".into()));
        assert_eq!(
            app.search_config(&config).search_provider(),
            SearchProvider::DuckDuckGo
        );
    }

    #[test]
    fn config_command_reads_and_writes_search_third_party() {
        let temp_root = tempfile::tempdir().expect("isolated config dir");
        let _guard = EnvGuard::new(temp_root.path());
        let _firecrawl = EnvVarGuard::remove("FIRECRAWL_API_KEY");
        let _search_key = EnvVarGuard::remove("CODEWHALE_SEARCH_API_KEY");
        let config_path = temp_root.path().join("custom-config.toml");
        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());

        let shown = config_command(&mut app, Some("search.third_party"));
        assert!(!shown.is_error, "{:?}", shown.message);
        let message = shown.message.expect("search.third_party display");
        assert!(message.starts_with("search.third_party = ask"), "{message}");

        let pin = config_command(&mut app, Some("search.provider firecrawl --save"));
        assert!(!pin.is_error, "{:?}", pin.message);
        let off = config_command(&mut app, Some("search.third_party off"));
        assert!(!off.is_error, "{:?}", off.message);
        let message = off.message.expect("search.third_party reply");
        assert!(message.contains("search.third_party = off"), "{message}");
        let saved = fs::read_to_string(&config_path).unwrap();
        assert!(saved.contains("third_party = \"off\""), "{saved}");
        let shown = config_command(&mut app, Some("search_third_party"))
            .message
            .expect("display after save");
        assert!(
            shown.starts_with("search_third_party = off") && shown.contains("config.toml"),
            "{shown}"
        );

        let invalid = config_command(&mut app, Some("search.third_party sometimes"));
        assert!(invalid.is_error, "{:?}", invalid.message);
        assert!(
            fs::read_to_string(&config_path)
                .unwrap()
                .contains("third_party = \"off\"")
        );

        let ask = config_command(&mut app, Some("search.third_party ask"));
        assert!(!ask.is_error, "{:?}", ask.message);
        let saved = fs::read_to_string(&config_path).unwrap();
        assert!(saved.contains(r#"third_party = "ask""#), "{saved}");
        let loaded = load_command_config(&app).unwrap();
        assert_eq!(
            loaded
                .live_search_third_party_resolution(Some(&config_path))
                .value,
            SearchThirdParty::Ask
        );
        let any = config_command(&mut app, Some("search.provider any"));
        assert!(matches!(
            any.action,
            Some(AppAction::UpdateSearchProvider {
                provider: None,
                session_only: true
            })
        ));
        assert_eq!(fs::read_to_string(&config_path).unwrap(), saved);
        let any = config_command(&mut app, Some("search.provider any --save"));
        assert!(matches!(
            any.action,
            Some(AppAction::UpdateSearchProvider {
                provider: None,
                session_only: false
            })
        ));
        assert!(
            !fs::read_to_string(&config_path)
                .unwrap()
                .contains("provider =")
        );
        let reset = config_command(&mut app, Some("search.third_party reset"));
        assert!(!reset.is_error, "{:?}", reset.message);
        assert!(
            !fs::read_to_string(&config_path)
                .unwrap()
                .contains("third_party")
        );
    }

    #[test]
    fn quiet_hours_status_names_the_window_and_whether_it_is_active() {
        let hours = QuietHours::parse("22:00-07:00").unwrap().unwrap();
        let params = || {
            vec![
                ("start".to_string(), ConfigMessage::literal("22:00")),
                ("end".to_string(), ConfigMessage::literal("07:00")),
            ]
        };
        for (hour, key) in [
            (23, "config_notification_quiet_hours_active"),
            (6, "config_notification_quiet_hours_active"),
            (7, "config_notification_quiet_hours_scheduled"),
        ] {
            assert_eq!(
                quiet_hours_state(hours, chrono::NaiveTime::from_hms_opt(hour, 0, 0).unwrap()),
                ConfigMessage::keyed_with(key, params())
            );
        }

        let mut app = create_test_app();
        app.ui_locale = codewhale_localization::Locale::En;
        app.notification_settings.quiet_hours = Some(hours);
        let status = config_command(&mut app, Some("notifications status"))
            .message
            .unwrap();
        assert!(status.contains("quiet_hours = 22:00-07:00"), "{status}");
        assert!(
            status.contains("Quiet hours (22:00-07:00, local time)"),
            "{status}"
        );
        app.notification_settings.quiet_hours = None;
        let status = config_command(&mut app, Some("notifications status"))
            .message
            .unwrap();
        assert!(status.contains("quiet_hours = off"), "{status}");
        assert!(!status.contains("Quiet hours ("), "{status}");
    }

    #[test]
    fn session_only_notification_commands_emit_composable_field_deltas() {
        let temp_root = tempfile::tempdir().expect("isolated config dir");
        let _guard = EnvGuard::new(temp_root.path());
        let config_path = temp_root.path().join("custom-config.toml");
        fs::write(
            &config_path,
            "[notifications]\nmethod = \"bel\"\nthreshold_secs = 12\nquiet = false\n",
        )
        .expect("persisted notification config");

        let mut app = create_test_app();
        app.config_path = Some(config_path);
        let mut live = NotificationsConfig {
            threshold_secs: 12,
            ..NotificationsConfig::default()
        };

        for command in [
            "notifications method osc9",
            "notifications quiet true",
            "notifications quiet_hours 22:00-07:00",
        ] {
            let result = config_command(&mut app, Some(command));
            assert!(!result.is_error, "{:?}", result.message);
            let Some(AppAction::UpdateNotification { update }) = result.action else {
                panic!("expected notification field delta for {command}");
            };
            live.apply_update(update).unwrap();
        }

        assert_eq!(live.method, NotificationMethod::Osc9);
        assert!(live.quiet);
        assert_eq!(live.quiet_hours, QuietHours::parse("22:00-07:00").unwrap());
        assert_eq!(live.threshold_secs, 12);
    }

    #[test]
    fn config_command_rejects_invalid_search_and_notification_values() {
        let mut app = create_test_app();
        let search = config_command(&mut app, Some("search.provider not-a-backend"));
        assert!(search.is_error);
        let search_msg = search.message.unwrap();
        assert!(
            search_msg.contains("Can't use 'not-a-backend' for search.provider"),
            "{search_msg}"
        );
        assert!(search_msg.contains("firecrawl"), "{search_msg}");

        let notifications = config_command(&mut app, Some("notifications method semaphore"));
        assert!(notifications.is_error);
        let notifications_msg = notifications.message.unwrap();
        assert!(
            notifications_msg.contains("Can't use 'semaphore' for notifications.method"),
            "{notifications_msg}"
        );
        assert!(notifications_msg.contains("osc9"), "{notifications_msg}");
    }

    #[test]
    fn config_context_window_query_shows_override_and_effective_source() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-context-window-query-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join("custom-config.toml");
        fs::write(
            &config_path,
            r#"
provider = "moonshot"
[providers.moonshot]
model = "kimi-k3"
context_window = 262144
"#,
        )
        .unwrap();
        let mut app = create_test_app();
        app.config_path = Some(config_path);
        app.set_provider_identity_record(
            codewhale_runtime::config::Config::default()
                .resolve_provider_identity(ProviderKind::Moonshot.as_str())
                .expect("captured fixture provider"),
        );
        app.model = "kimi-k3".to_string();
        app.active_route_limits = Some(codewhale_config::route::RouteLimits {
            context_tokens: Some(262_144),
            ..Default::default()
        });
        app.active_context_window =
            Some(codewhale_engine::route_runtime::ContextWindowResolution {
                tokens: 262_144,
                source: codewhale_engine::route_runtime::ContextWindowSource::Configured,
            });
        app.active_context_window_source =
            codewhale_engine::route_runtime::ContextWindowSource::Configured;

        let result = config_command(&mut app, Some("context_window"));
        let message = result.message.expect("context window message");

        assert!(!result.is_error, "{message}");
        assert!(
            message.contains("262144 (effective 262144 from configured)"),
            "{message}"
        );
    }

    #[test]
    fn config_command_base_url_without_save_requires_save() {
        let _lock = lock_test_env();
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("base_url https://example.internal.local/v1"));
        assert!(result.is_error);
        let msg = result.message.unwrap();

        assert!(
            msg.contains("base_url must be saved with --save"),
            "got {msg}"
        );
    }

    #[test]
    fn config_command_base_url_reads_current_value_from_config() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "deepseek-tui-base-url-show-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let config_path = temp_root.join(".deepseek").join("config.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(
            &config_path,
            "base_url = \"https://api.from-config.local/v1\"\n",
        )
        .unwrap();

        let mut app = create_test_app();
        let result = config_command(&mut app, Some("base_url"));
        let msg = result.message.unwrap();

        assert_eq!(msg, "base_url = https://api.from-config.local/v1");
    }

    #[test]
    fn config_command_base_url_reads_current_value_from_app_config_path() {
        let temp_root = env::temp_dir().join(format!(
            "deepseek-tui-base-url-app-config-path-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();

        let config_path = temp_root.join("custom-config.toml");
        fs::write(
            &config_path,
            "base_url = \"https://api.from-app-path.local/v1\"\n",
        )
        .unwrap();

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        let result = config_command(&mut app, Some("base_url"));
        let msg = result.message.unwrap();

        assert_eq!(msg, "base_url = https://api.from-app-path.local/v1");
    }

    #[test]
    fn config_command_base_url_save_persists_to_app_config_path() {
        let temp_root = env::temp_dir().join(format!(
            "deepseek-tui-base-url-save-app-path-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();

        let config_path = temp_root.join("custom-config.toml");

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        let result = config_command(
            &mut app,
            Some("base_url https://example.session.local/v1 --save"),
        );
        let msg = result.message.unwrap();
        let saved = fs::read_to_string(&config_path).unwrap();

        assert_eq!(
            msg,
            format!(
                "base_url = https://example.session.local/v1 for deepseek (saved to {}; restart required)",
                config_path.display()
            )
        );
        let table: toml::Table = toml::from_str(&saved).unwrap();
        assert_eq!(
            table["providers"]["deepseek"]["base_url"].as_str(),
            Some("https://example.session.local/v1")
        );
    }

    #[test]
    fn config_command_stream_chunk_timeout_session_query_uses_live_value() {
        let _lock = lock_test_env();
        let mut app = create_test_app();

        let result = config_command(&mut app, Some("stream_chunk_timeout_secs 90"));
        assert!(!result.is_error);
        assert_eq!(app.stream_chunk_timeout_secs, 90);
        assert!(matches!(
            result.action,
            Some(AppAction::UpdateStreamChunkTimeout(90))
        ));

        let query = config_command(&mut app, Some("stream_chunk_timeout_secs"));
        assert_eq!(
            query.message.as_deref(),
            Some("stream_chunk_timeout_secs = 90")
        );
    }

    #[test]
    fn failed_save_leaves_live_config_state_untouched() {
        // C01-08: a `--save` that cannot write must not report failure over
        // live state that already moved.
        let temp = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(temp.path());
        let blocker = temp.path().join("not-a-directory");
        fs::write(&blocker, "a file where the config directory should be").unwrap();
        let mut app = create_test_app();
        app.config_path = Some(blocker.join("config.toml"));
        let mcp_before = app.mcp_config_path.clone();
        app.mcp_reload_required = false;
        let timeout_before = app.stream_chunk_timeout_secs;

        let result = set_config_value(&mut app, "mcp_config_path", "relative.json", false);
        assert!(result.is_error);
        assert_eq!(app.mcp_config_path, mcp_before);
        assert!(!app.mcp_reload_required);
        let result = set_config_value(&mut app, "mcp_config_path", "/elsewhere/mcp.json", true);
        assert!(result.is_error, "{:?}", result.message);
        assert_eq!(app.mcp_config_path, mcp_before);
        assert!(!app.mcp_reload_required);

        let next_timeout = if timeout_before == 120 { "121" } else { "120" };
        let result = set_config_value(&mut app, "stream_chunk_timeout_secs", next_timeout, true);
        assert!(result.is_error, "{:?}", result.message);
        assert!(
            result.action.is_none(),
            "no engine update for an unsaved value"
        );
        assert_eq!(app.stream_chunk_timeout_secs, timeout_before);
    }

    #[test]
    fn config_command_stream_chunk_timeout_save_overrides_canonical_value() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-stream-timeout-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let config_path = temp_root.join("custom-config.toml");
        fs::write(
            &config_path,
            "[stream]\nchunk_timeout_secs=45\n[tui]\nstream_chunk_timeout_secs=30\n",
        )
        .unwrap();
        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());

        let result = config_command(&mut app, Some("stream_chunk_timeout_secs 120 --save"));
        let msg = result.message.unwrap();
        let saved = fs::read_to_string(&config_path).unwrap();

        assert_eq!(
            msg,
            format!(
                "stream_chunk_timeout_secs = 120 (saved to {}; affects subsequent turns in this session)",
                config_path.display()
            )
        );
        let reopened: Config = toml::from_str(&saved).unwrap();
        assert_eq!(
            reopened.stream_chunk_timeout_secs(),
            120,
            "saved value must survive reopening when a canonical value already existed"
        );
        assert_eq!(
            reopened.tui.unwrap().stream_chunk_timeout_secs,
            Some(30),
            "legacy compatibility input is preserved"
        );
        assert_eq!(app.stream_chunk_timeout_secs, 120);
        assert!(matches!(
            result.action,
            Some(AppAction::UpdateStreamChunkTimeout(120))
        ));
    }

    /// The bottom-chrome row presets (#5950) apply on the next frame and
    /// `--save` writes the `[tui]` key; an unknown preset names the three.
    #[test]
    fn config_command_row_presets_apply_live_and_persist_to_tui_table() {
        use codewhale_runtime::config::ChromeRowPreset;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-row-presets-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join("custom-config.toml");
        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        assert_eq!(app.posture_bar, ChromeRowPreset::Full);
        assert_eq!(app.metrics_line, ChromeRowPreset::Compact);

        let live = config_command(&mut app, Some("posture_bar compact"));
        assert!(!live.is_error, "{live:?}");
        assert_eq!(app.posture_bar, ChromeRowPreset::Compact);
        assert_eq!(
            live.message.as_deref(),
            Some("posture_bar = compact (SESSION)")
        );
        assert_eq!(
            config_command(&mut app, Some("posture_bar"))
                .message
                .as_deref(),
            Some("posture_bar = compact")
        );

        let saved = config_command(&mut app, Some("metrics_line HIDDEN --save"));
        assert!(!saved.is_error, "{saved:?}");
        assert_eq!(app.metrics_line, ChromeRowPreset::Hidden);
        let body = fs::read_to_string(&config_path).unwrap();
        assert!(body.contains("[tui]"), "{body}");
        assert!(body.contains("metrics_line = \"hidden\""), "{body}");
        assert!(
            !body.contains("posture_bar"),
            "session-only value must not be saved: {body}"
        );

        let bad = config_command(&mut app, Some("metrics_line tiny"));
        assert!(bad.is_error);
        assert!(
            bad.message
                .as_deref()
                .is_some_and(|m| m.contains("metrics_line. Try: full, compact, hidden")),
            "{bad:?}"
        );
        assert_eq!(
            app.metrics_line,
            ChromeRowPreset::Hidden,
            "a bad value changes nothing"
        );
    }

    #[test]
    fn row_preset_save_failure_preserves_live_state_and_uses_current_locale() {
        let temp = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(temp.path());
        let path = temp.path().join("config.toml");
        // A directory in place of the file fails on every supported OS.
        fs::create_dir(&path).unwrap();
        let mut app = create_test_app();
        app.config_path = Some(path);
        app.ui_locale = codewhale_localization::Locale::ZhHans;
        let before = (app.posture_bar, app.metrics_line);
        for key in ["posture_bar", "metrics_line"] {
            let result = config_command(&mut app, Some(&format!("{key} hidden --save")));
            assert!(result.is_error, "{result:?}");
            assert!(result.message.unwrap().contains("未能保存"));
            assert_eq!((app.posture_bar, app.metrics_line), before);
            let invalid = config_command(&mut app, Some(&format!("{key} tiny")));
            assert!(invalid.is_error);
            assert_eq!(
                invalid.message,
                CommandResult::error(
                    tr(app.ui_locale, MessageId::ConfigCommandInvalidValue)
                        .replace("{key}", key)
                        .replace("{value}", "tiny")
                        .replace("{choices}", "full, compact, hidden")
                )
                .message
            );
        }
        // A session-only change needs no writable file and uses the new locale.
        let result = config_command(&mut app, Some("posture_bar compact"));
        assert!(!result.is_error);
        assert_eq!(
            result.message.as_deref(),
            Some("posture_bar = compact (会话)")
        );
    }

    #[test]
    fn row_preset_saved_in_active_profile_reloads_without_resetting_other_rows() {
        use codewhale_runtime::config::ChromeRowPreset;
        let temp = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(temp.path());
        let path = temp.path().join("selected.toml");
        for owns_tui in [false, true] {
            let mut body = "# Keep this comment\n[tui]\nposture_bar = \"full\"\nmetrics_line = \"hidden\"\n[profiles.\"work.team\"]\nmax_subagents = 4\n".to_string();
            if owns_tui {
                body.push_str("[profiles.\"work.team\".tui]\nposture_bar = \"hidden\"\nmetrics_line = \"compact\"\n");
            }
            fs::write(&path, body).unwrap();
            let config =
                codewhale_plugins::providers::load_config(Some(path.clone()), Some("work.team"))
                    .unwrap();
            let mut app = create_test_app_with_config(&config);
            app.config_path = Some(path.clone());
            app.config_profile = Some("work.team".to_string());
            let metrics_before = app.metrics_line;
            let result = config_command(&mut app, Some("posture_bar compact --save"));
            assert!(!result.is_error, "{result:?}");
            assert_eq!(app.posture_bar, ChromeRowPreset::Compact);
            let reloaded =
                codewhale_plugins::providers::load_config(Some(path.clone()), Some("work.team"))
                    .unwrap();
            let restarted = create_test_app_with_config(&reloaded);
            assert_eq!(restarted.posture_bar, app.posture_bar);
            assert_eq!(restarted.metrics_line, metrics_before);
            let saved = fs::read_to_string(&path).unwrap();
            assert!(saved.starts_with("# Keep this comment"));
            let document: toml::Value = toml::from_str(&saved).unwrap();
            assert_eq!(
                document["profiles"]["work.team"].get("tui").is_some(),
                owns_tui
            );
            if owns_tui {
                assert_eq!(document["tui"]["posture_bar"].as_str(), Some("full"));
            }
        }
    }

    #[test]
    fn config_command_stream_chunk_timeout_rejects_invalid_input() {
        let _lock = lock_test_env();
        let mut app = create_test_app();

        let text = config_command(&mut app, Some("stream_chunk_timeout_secs abc"));
        assert!(text.is_error);
        assert!(
            text.message
                .unwrap()
                .contains("stream_chunk_timeout_secs must be a whole number")
        );

        let high = config_command(&mut app, Some("stream_chunk_timeout_secs 3601"));
        assert!(high.is_error);
        assert!(
            high.message
                .unwrap()
                .contains("stream_chunk_timeout_secs must be 0 or 1..=3600")
        );
    }

    #[test]
    fn config_command_stream_chunk_timeout_zero_reports_effective_default() {
        let _lock = lock_test_env();
        let mut app = create_test_app();

        let result = config_command(&mut app, Some("stream_chunk_timeout_secs 0"));

        assert!(!result.is_error);
        assert_eq!(
            app.stream_chunk_timeout_secs,
            DEFAULT_STREAM_CHUNK_TIMEOUT_SECS
        );
        assert_eq!(
            result.message.as_deref(),
            Some(
                "stream_chunk_timeout_secs = 0 (default 900) (session only; affects subsequent turns in this session)"
            )
        );
        assert!(matches!(
            result.action,
            Some(AppAction::UpdateStreamChunkTimeout(
                DEFAULT_STREAM_CHUNK_TIMEOUT_SECS
            ))
        ));
    }

    #[test]
    fn config_command_provider_url_token_plan_persists_provider_base_url() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-provider-url-save-app-path-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();

        let config_path = temp_root.join("custom-config.toml");

        let mut app = create_test_app();
        app.set_provider_identity_record(
            codewhale_runtime::config::Config::default()
                .resolve_provider_identity(ProviderKind::XiaomiMimo.as_str())
                .expect("captured fixture provider"),
        );
        app.config_path = Some(config_path.clone());
        let result = config_command(&mut app, Some("provider_url token-plan --save"));
        let msg = result.message.unwrap();
        let saved = fs::read_to_string(&config_path).unwrap();

        assert_eq!(
            msg,
            format!(
                "provider_url = {} for xiaomi-mimo (saved to {}; restart required)",
                DEFAULT_XIAOMI_MIMO_BASE_URL,
                config_path.display()
            )
        );
        assert!(saved.contains("[providers.xiaomi_mimo]"));
        assert!(saved.contains(&format!("base_url = \"{DEFAULT_XIAOMI_MIMO_BASE_URL}\"")));
    }

    #[test]
    fn config_command_provider_url_without_save_requires_save() {
        let _lock = lock_test_env();
        let mut app = create_test_app();
        app.api_provider = ProviderKind::XiaomiMimo;
        let result = config_command(&mut app, Some("provider_url token-plan"));
        assert!(result.is_error);
        let msg = result.message.unwrap();

        assert!(
            msg.contains("provider_url must be saved with --save"),
            "got {msg}"
        );
    }

    #[test]
    fn theme_command_accepts_grayscale_arg() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-theme-command-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let mut app = create_test_app();
        let result = theme_command(&mut app, Some("grayscale"));

        assert_eq!(result.message.unwrap(), "theme = grayscale (saved)");
        assert_eq!(app.theme_id, codewhale_palette::ThemeId::Grayscale);
        assert_eq!(app.ui_theme.mode, codewhale_palette::PaletteMode::Grayscale);
        assert!(app.needs_redraw);
    }

    #[test]
    fn theme_command_underwater_alias_selects_the_underwater_theme() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-theme-underwater-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let mut app = create_test_app();
        for alias in ["underwater", "Deepsea", "deep-sea", "ombre"] {
            let result = theme_command(&mut app, Some(alias));
            assert!(!result.is_error, "{alias}: {:?}", result.message);
            assert_eq!(
                result.message.as_deref(),
                Some("theme = underwater (saved)"),
                "{alias}"
            );
            assert_eq!(
                app.theme_id,
                codewhale_palette::ThemeId::Underwater,
                "{alias}"
            );
            assert_eq!(app.ui_theme.name, "underwater", "{alias}");
            assert!(
                crate::tui::ocean::OceanRamp::for_theme(&app.ui_theme).is_some(),
                "{alias}: the underwater theme owns the painted field"
            );
        }
    }

    #[test]
    fn underwater_theme_selection_updates_live_state_and_persists_one_field() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-underwater-selection-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).expect("settings dir");
        let _guard = EnvGuard::new(&temp_root);
        fs::write(
            temp_root.join(".deepseek").join("settings.toml"),
            "theme = \"light\"\nmax_input_history = 77\n",
        )
        .expect("seed settings");

        let mut app = create_test_app();
        let result = set_config_value(&mut app, "theme", "underwater", true);

        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.theme_id, codewhale_palette::ThemeId::Underwater);
        let persisted = Settings::load_persisted().expect("persisted selection");
        assert_eq!(persisted.theme, "underwater");
        assert_eq!(
            persisted.max_input_history, 77,
            "the theme save must not overwrite unrelated settings"
        );
    }

    #[test]
    fn custom_theme_selection_keeps_the_raw_selector_in_live_app_state() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-custom-theme-selection-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let _guard = EnvGuard::new(&temp_root);
        let themes = temp_root.join(".codewhale").join("themes");
        fs::create_dir_all(&themes).expect("themes dir");
        fs::write(
            themes.join("midnight.json"),
            r##"{"schema_version":1,"base":"dark","colors":{"accent_primary":"#123456"}}"##,
        )
        .expect("theme overlay");

        let mut app = create_test_app();
        let result = set_config_value(&mut app, "theme", "custom:midnight", false);

        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.theme_name, "custom:midnight");
        assert_eq!(app.theme_id, codewhale_palette::ThemeId::Whale);
        assert_eq!(
            app.ui_theme.accent_primary,
            ratatui::style::Color::Rgb(0x12, 0x34, 0x56)
        );
    }

    #[test]
    fn invalid_theme_name_changes_nothing() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-theme-preflight-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).expect("settings dir");
        let _guard = EnvGuard::new(&temp_root);
        fs::write(
            temp_root.join(".deepseek").join("settings.toml"),
            "theme = \"light\"\n",
        )
        .expect("seed settings");

        let mut app = create_test_app();
        let original_theme = app.theme_id;
        let result = set_config_value(&mut app, "theme", "kelp", true);

        assert!(result.is_error);
        assert_eq!(app.theme_id, original_theme);
        let persisted = Settings::load_persisted().expect("unchanged persisted settings");
        assert_eq!(persisted.theme, "light");
    }

    #[test]
    fn explicit_default_background_override_survives_theme_preview() {
        let temp_root =
            crate::test_support::test_scratch_dir("codewhale-tui-background-override-test");
        fs::create_dir_all(temp_root.join(".deepseek")).expect("settings dir");
        let _guard = EnvGuard::new(&temp_root);
        fs::write(
            temp_root.join(".deepseek").join("settings.toml"),
            "theme = \"solarized-light\"\nbackground_color = \"#fdf6e3\"\n",
        )
        .expect("seed settings");

        let mut app = create_test_app();
        let explicit_base3 = ratatui::style::Color::Rgb(0xfd, 0xf6, 0xe3);
        assert_eq!(app.background_color_override, Some(explicit_base3));

        let result = set_config_value(&mut app, "theme", "dark", false);

        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.theme_id, codewhale_palette::ThemeId::Whale);
        assert_eq!(app.background_color_override, Some(explicit_base3));
        assert_eq!(app.ui_theme.surface_bg, explicit_base3);
        assert!(
            crate::tui::ocean::OceanRamp::for_theme(&app.ui_theme).is_none(),
            "only the underwater theme owns a painted field"
        );
    }

    #[test]
    fn underwater_theme_keeps_its_field_under_a_background_override() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-underwater-override-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).expect("settings dir");
        let _guard = EnvGuard::new(&temp_root);

        let mut app = create_test_app();
        let custom = ratatui::style::Color::Rgb(0x1a, 0x1b, 0x26);
        let background = set_config_value(&mut app, "background_color", "#1a1b26", false);
        assert!(!background.is_error, "{:?}", background.message);

        let preview = set_config_value(&mut app, "theme", "underwater", false);
        assert!(!preview.is_error, "{:?}", preview.message);
        assert_eq!(app.theme_id, codewhale_palette::ThemeId::Underwater);
        assert_eq!(app.background_color_override, Some(custom));
        assert_eq!(app.ui_theme.surface_bg, custom);
        assert!(
            crate::tui::ocean::OceanRamp::for_theme(&app.ui_theme).is_some(),
            "the underwater theme's field survives a background override"
        );
    }

    #[test]
    fn session_only_background_override_survives_theme_preview() {
        let temp_root =
            crate::test_support::test_scratch_dir("codewhale-tui-session-background-test");
        fs::create_dir_all(temp_root.join(".deepseek")).expect("settings dir");
        let _guard = EnvGuard::new(&temp_root);
        fs::write(
            temp_root.join(".deepseek").join("settings.toml"),
            "theme = \"solarized-light\"\n",
        )
        .expect("seed settings");

        let mut app = create_test_app();
        let custom = ratatui::style::Color::Rgb(0x1a, 0x1b, 0x26);
        let background = set_config_value(&mut app, "background_color", "#1a1b26", false);
        assert!(!background.is_error, "{:?}", background.message);
        assert_eq!(app.background_color_override, Some(custom));

        let preview = set_config_value(&mut app, "theme", "dark", false);
        assert!(!preview.is_error, "{:?}", preview.message);
        assert_eq!(app.background_color_override, Some(custom));
        assert_eq!(app.ui_theme.surface_bg, custom);

        let solarized_preview = set_config_value(&mut app, "theme", "solarized-light", false);
        assert!(
            !solarized_preview.is_error,
            "{:?}",
            solarized_preview.message
        );
        assert_eq!(app.background_color_override, Some(custom));
        assert_eq!(app.ui_theme.surface_bg, custom);
        assert!(crate::tui::ocean::OceanRamp::for_theme(&app.ui_theme).is_none());

        let saved_theme = set_config_value(&mut app, "theme", "dark", true);
        assert!(!saved_theme.is_error, "{:?}", saved_theme.message);
        assert_eq!(app.background_color_override, Some(custom));
        assert_eq!(app.ui_theme.surface_bg, custom);
        let persisted = Settings::load_persisted().expect("persisted settings");
        assert_eq!(persisted.theme, "dark");
        assert_eq!(
            persisted.background_color, None,
            "saving a theme must not persist the session-only background"
        );
    }

    #[test]
    fn set_theme_save_updates_live_app_and_persists() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "codewhale-tui-theme-save-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let mut app = create_test_app();
        let result = config_command(&mut app, Some("theme grayscale --save"));
        let msg = result.message.unwrap();

        assert_eq!(msg, "theme = grayscale (saved)");
        assert_eq!(app.ui_theme.mode, codewhale_palette::PaletteMode::Grayscale);

        let settings_path = Settings::path().unwrap();
        let saved = fs::read_to_string(settings_path).unwrap();
        assert!(saved.contains("theme = \"grayscale\""));
    }

    #[test]
    fn unrelated_save_does_not_persist_no_animations_runtime_overlay() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-no-animations-save-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).expect("settings dir");
        let _guard = EnvGuard::new(&temp_root);
        fs::write(
            temp_root.join(".deepseek").join("settings.toml"),
            "low_motion = false\nfancy_animations = true\ntheme = \"system\"\n",
        )
        .expect("seed settings");
        // Safety: test-only environment mutation is serialized by EnvGuard.
        unsafe {
            env::set_var("NO_ANIMATIONS", "1");
        }

        let mut app = create_test_app();
        assert!(app.low_motion, "runtime overlay should reduce motion");
        assert!(
            !app.fancy_animations,
            "runtime overlay should disable ocean animations"
        );

        let result = set_config_value(&mut app, "theme", "grayscale", true);
        assert!(!result.is_error, "{:?}", result.message);
        let saved = Settings::load_persisted().expect("persisted settings");
        assert_eq!(saved.theme, "grayscale");
        assert!(
            !saved.low_motion,
            "NO_ANIMATIONS must not become a saved preference"
        );
        assert!(
            saved.fancy_animations,
            "NO_ANIMATIONS must not overwrite the saved animation preference"
        );
        assert!(app.low_motion);
        assert!(!app.fancy_animations);
    }

    #[test]
    fn preset_save_does_not_persist_runtime_environment_overlays() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-preset-env-overlay-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).expect("settings dir");
        let _guard = EnvGuard::new(&temp_root);
        fs::write(
            temp_root.join(".deepseek").join("settings.toml"),
            "low_motion = false\nfancy_animations = true\nsynchronized_output = \"auto\"\n",
        )
        .expect("seed settings");
        // NO_ANIMATIONS exercises the reported path. Ptyxis supplies an
        // unrelated effective-only field, making an accidental
        // apply_env_overrides()+save observable even though the calm preset
        // intentionally selects reduced motion itself.
        unsafe {
            env::set_var("NO_ANIMATIONS", "1");
            env::set_var("PTYXIS_VERSION", "50.0");
        }

        let mut app = create_test_app();
        let result = config_command(&mut app, Some("preset calm --save"));
        assert!(!result.is_error, "{:?}", result.message);

        let saved = Settings::load_persisted().expect("persisted settings");
        assert!(saved.low_motion, "calm preset should save reduced motion");
        assert!(
            !saved.fancy_animations,
            "calm preset should save static ocean chrome"
        );
        assert_eq!(
            saved.synchronized_output, "auto",
            "Ptyxis runtime override must not leak into a preset save"
        );
    }

    #[test]
    fn config_approval_mode_valid_values() {
        let dir = tempfile::tempdir().expect("isolated config dir");
        let mut app = create_test_app();
        app.config_path = Some(dir.path().join("config.toml"));
        // Test auto
        let result = config_command(&mut app, Some("approval_mode auto"));
        assert!(result.message.is_some());
        assert_eq!(app.approval_mode, ApprovalMode::Auto);

        // Test suggest
        let result = config_command(&mut app, Some("approval_mode suggest"));
        assert!(result.message.is_some());
        assert_eq!(app.approval_mode, ApprovalMode::Suggest);

        // Test never
        let result = config_command(&mut app, Some("approval_mode never"));
        assert!(result.message.is_some());
        assert_eq!(app.approval_mode, ApprovalMode::Never);
    }

    #[test]
    fn config_key_and_value_split_on_any_whitespace() {
        let dir = tempfile::tempdir().expect("isolated config dir");
        let mut app = create_test_app();
        app.config_path = Some(dir.path().join("config.toml"));
        let result = config_command(&mut app, Some("approval_mode\tauto"));
        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.approval_mode, ApprovalMode::Auto);
        let result = config_command(&mut app, Some("approval_mode\u{3000}never"));
        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.approval_mode, ApprovalMode::Never);
    }

    #[test]
    fn config_approval_mode_save_persists_top_level_policy() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-approval-policy-save-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join("custom-config.toml");

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());
        let result = config_command(&mut app, Some("approval_mode suggest --save"));
        let msg = result.message.unwrap();
        let saved = fs::read_to_string(&config_path).unwrap();

        assert!(!result.is_error);
        assert_eq!(app.approval_mode, ApprovalMode::Suggest);
        assert_eq!(
            msg,
            format!(
                "approval_mode = Ask (saved to {} as approval_policy = \"on-request\")",
                config_path.display()
            )
        );
        assert!(saved.contains("approval_policy = \"on-request\""));

        let loaded =
            codewhale_plugins::providers::load_config(Some(config_path.clone()), None).unwrap();
        assert_eq!(loaded.approval_policy.as_deref(), Some("on-request"));

        let mut restarted = create_test_app_with_config(&loaded);
        restarted.config_path = Some(config_path.clone());
        assert!(restarted.approval_policy_locked());
        assert!(!restarted.approval_policy_requirements_managed());
        let changed = config_command(&mut restarted, Some("approval_mode auto --save"));
        assert!(!changed.is_error, "{:?}", changed.message);
        assert_eq!(
            changed.action,
            Some(AppAction::ApprovalPolicyPersisted {
                policy: Some("auto".to_string())
            })
        );
        assert_eq!(restarted.approval_mode, ApprovalMode::Auto);
        let reloaded = codewhale_plugins::providers::load_config(Some(config_path), None).unwrap();
        assert_eq!(reloaded.approval_policy.as_deref(), Some("auto"));
    }

    #[test]
    fn config_approval_policy_can_return_to_saved_tui_permission_default() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-approval-policy-tui-default-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join("custom-config.toml");
        fs::write(&config_path, "# keep\napproval_policy = \"auto\"\n").unwrap();
        fs::write(
            temp_root.join(".deepseek").join("settings.toml"),
            "permission_posture = \"full-access\"\n",
        )
        .unwrap();
        let loaded =
            codewhale_plugins::providers::load_config(Some(config_path.clone()), None).unwrap();
        let mut app = create_test_app_with_config(&loaded);
        app.config_path = Some(config_path.clone());

        let result = set_config_value(&mut app, "approval_policy", "use-tui-default", true);

        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.approval_mode, ApprovalMode::Bypass);
        assert!(!app.approval_policy_locked());
        assert_eq!(
            result.action,
            Some(AppAction::ApprovalPolicyPersisted { policy: None })
        );
        let saved = fs::read_to_string(config_path).unwrap();
        assert!(saved.contains("# keep"));
        assert!(!saved.contains("approval_policy"));
    }

    #[test]
    fn config_approval_policy_full_access_adopts_tui_posture_and_releases_root_override() {
        let temp_root = env::temp_dir().join(format!(
            "codewhale-approval-policy-full-access-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(temp_root.join(".deepseek")).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join("custom-config.toml");
        fs::write(&config_path, "# keep\napproval_policy = \"on-request\"\n").unwrap();
        fs::write(
            temp_root.join(".deepseek").join("settings.toml"),
            "permission_posture = \"ask\"\n",
        )
        .unwrap();
        let loaded =
            codewhale_plugins::providers::load_config(Some(config_path.clone()), None).unwrap();
        let mut app = create_test_app_with_config(&loaded);
        app.config_path = Some(config_path.clone());
        // The production constructor receives the path up front and marks a
        // user-owned root policy editable. This focused fixture attaches the
        // path after construction, so mirror that resolved ownership here.
        app.mark_approval_policy_locked();
        assert!(app.approval_policy_locked());

        let result = set_config_value(&mut app, "approval_policy", "full-access", true);

        assert!(!result.is_error, "{:?}", result.message);
        assert_eq!(app.approval_mode, ApprovalMode::Bypass);
        assert!(!app.approval_policy_locked());
        assert_eq!(
            result.action,
            Some(AppAction::ApprovalPolicyPersisted { policy: None })
        );
        let saved_config = fs::read_to_string(config_path).unwrap();
        assert!(saved_config.contains("# keep"));
        assert!(!saved_config.contains("approval_policy"));
        let saved_settings = Settings::load_persisted().expect("saved TUI settings");
        assert_eq!(
            saved_settings.permission_posture.as_deref(),
            Some("full-access")
        );
    }

    #[test]
    fn config_approval_mode_invalid_value() {
        let dir = tempfile::tempdir().expect("isolated config dir");
        let mut app = create_test_app();
        app.config_path = Some(dir.path().join("config.toml"));
        let result = config_command(&mut app, Some("approval_mode invalid"));
        assert!(result.message.is_some());
        let msg = result.message.unwrap();
        assert!(msg.contains("Invalid approval_mode"));
    }

    #[test]
    fn config_without_save_flag() {
        let _lock = lock_test_env();
        let mut app = create_test_app();
        let result = config_command(&mut app, Some("auto_compact true"));
        assert!(result.message.is_some());
        let msg = result.message.unwrap();
        assert!(msg.contains("(session only"));
    }

    #[test]
    fn config_threshold_enables_and_updates_live_auto_compaction() {
        let _lock = lock_test_env();
        let mut app = create_test_app();
        app.auto_compact = false;
        app.auto_compact_user_configured = false;

        let result = config_command(&mut app, Some("auto_compact_threshold_percent 65"));

        assert!(!result.is_error, "{:?}", result.message);
        assert!(app.auto_compact);
        assert!(app.auto_compact_user_configured);
        assert_eq!(app.auto_compact_threshold_percent, 65.0);
        assert_eq!(
            app.compact_threshold,
            codewhale_engine::route_budget::compaction_threshold_for_route_at_percent(
                app.api_provider,
                app.effective_model_for_budget(),
                app.active_route_limits,
                65.0,
            )
        );
        assert!(matches!(
            result.action,
            Some(AppAction::UpdateCompaction(_))
        ));
    }

    #[test]
    fn config_composer_border_updates_live_app() {
        let _lock = lock_test_env();
        let mut app = create_test_app();
        app.composer_border = true;

        let result = config_command(&mut app, Some("composer_border false"));

        assert!(result.message.is_some());
        assert!(!app.composer_border);
        assert!(app.needs_redraw);
    }

    #[test]
    fn config_composer_multiline_mode_updates_live_app() {
        let _lock = lock_test_env();
        let mut app = create_test_app();
        app.composer_multiline_mode = false;

        let result = config_command(&mut app, Some("composer_multiline_mode true"));

        assert!(!result.is_error, "{:?}", result.message);
        assert!(app.composer_multiline_mode);
        assert!(app.needs_redraw);
    }

    #[tokio::test]
    async fn trust_only_persists_with_save() {
        let tmp = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(tmp.path());
        let config_path = tmp.path().join("config.toml");
        let _config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", &config_path);
        let workspace = tmp.path().join("workspace");
        let commands = workspace.join(".claude/commands");
        let skills = workspace.join(".claude/skills/review-example");
        fs::create_dir_all(&commands).unwrap();
        fs::create_dir_all(&skills).unwrap();
        fs::write(commands.join("review-example.md"), "Review the example").unwrap();
        fs::write(
            skills.join("SKILL.md"),
            "---\nname: review-example\ndescription: Review the example\n---\nRead the example.",
        )
        .unwrap();
        let mut app = create_test_app();
        app.workspace = workspace.clone();
        app.trust_mode = false;
        for trusted in [false, true, false] {
            if trusted || app.trust_mode {
                let result = trust_command(
                    &mut app,
                    Some(if trusted { "on --save" } else { "off --save" }),
                );
                assert_eq!(
                    result.action,
                    Some(AppAction::SetWorkspaceTrust {
                        trusted,
                        save: true
                    })
                );
                set_workspace_trust(&mut app, trusted, true).await.unwrap();
            }
            let saved = fs::read(&config_path).ok();
            for session_trusted in [true, false] {
                let result =
                    trust_command(&mut app, Some(if session_trusted { "on" } else { "off" }));
                assert_eq!(
                    result.action,
                    Some(AppAction::SetWorkspaceTrust {
                        trusted: session_trusted,
                        save: false
                    })
                );
                set_workspace_trust(&mut app, session_trusted, false)
                    .await
                    .unwrap();
                assert_eq!(app.trust_mode, session_trusted);
                let status = trust_command(&mut app, None).message.unwrap();
                let expected = crate::commands::trust_note::trust_status_lines(
                    if trusted {
                        crate::commands::trust_note::FolderTrust::On
                    } else {
                        crate::commands::trust_note::FolderTrust::Off
                    },
                    codewhale_engine::file_scope::FileScopeState::resolve(
                        codewhale_engine::file_scope::FileScope::from_trust_mode(session_trusted),
                        None,
                    ),
                    app.ui_locale,
                );
                assert!(status.starts_with(&expected.join("\n")), "{status}");
                assert_eq!(
                    fs::read(&config_path).ok(),
                    saved,
                    "session toggle must not write config"
                );
                assert_eq!(
                    codewhale_runtime::config::is_workspace_trusted(&workspace),
                    trusted
                );
            }
            app.trust_mode = trusted;
            assert!(trust_command(&mut app, Some("on --typo")).is_error);
            assert_eq!(
                codewhale_runtime::config::is_workspace_trusted(&workspace),
                trusted
            );
            crate::commands::user_registry::with_registry_for_workspace(
                Some(&workspace),
                |registry| {
                    assert_eq!(registry.get("review-example").is_some(), trusted);
                },
            );
            assert_eq!(
                codewhale_skills::discover_in_workspace(&workspace)
                    .get("review-example")
                    .is_some(),
                trusted
            );
        }
        // A failed write must not grant trust in memory.
        fs::create_dir_all(tmp.path().join("bad-config")).unwrap();
        let _bad_config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", tmp.path().join("bad-config"));
        assert!(set_workspace_trust(&mut app, true, true).await.is_err());
        assert!(!app.trust_mode);
        app.trust_mode = true;
        assert!(set_workspace_trust(&mut app, false, true).await.is_err());
        assert!(!app.trust_mode);
    }

    #[test]
    fn test_trust_status_default_lists_state() {
        let tmp = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::new(tmp.path());
        let mut app = create_test_app();
        app.workspace = tmp.path().join("workspace");
        fs::create_dir_all(&app.workspace).unwrap();
        for (folder, folder_line) in [
            (false, MessageId::TrustFolderOff),
            (true, MessageId::TrustFolderOn),
        ] {
            codewhale_runtime::config::set_workspace_trust(&app.workspace, folder).unwrap();
            for (session, files_line) in [
                (false, MessageId::TrustFilesOff),
                (true, MessageId::TrustFilesOn),
            ] {
                app.trust_mode = session;
                let result = trust_command(&mut app, None);
                let msg = result.message.expect("status message");
                let mut lines = msg.lines();
                assert_eq!(lines.next(), Some(app.tr(folder_line).as_ref()), "{msg}");
                assert_eq!(lines.next(), Some(app.tr(files_line).as_ref()), "{msg}");
            }
        }
    }

    #[test]
    fn test_trust_add_requires_path() {
        let mut app = create_test_app();
        let result = trust_command(&mut app, Some("add"));
        let msg = result.message.expect("error message");
        assert!(msg.starts_with("Error:"), "got {msg:?}");
    }

    #[test]
    fn test_logout_starts_account_logout_without_clearing_api_key_state() {
        let temp_root = crate::test_support::test_scratch_dir("codewhale-tui-logout-test");
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);

        let config_path = temp_root.join(".deepseek").join("config.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(&config_path, "api_key = \"test-key\"\n").unwrap();

        let mut app = create_test_app();
        app.onboarding = OnboardingState::None;
        app.onboarding_needs_api_key = false;
        app.onboarding_missing_key_recovery = false;
        let result = logout_command(&mut app);
        assert!(!result.is_error);
        assert!(result.message.is_none());
        assert_eq!(app.onboarding, OnboardingState::None);
        assert!(!app.onboarding_needs_api_key);
        assert!(!app.onboarding_missing_key_recovery);
        assert_eq!(result.action, Some(AppAction::StartAccountLogout));

        let updated = fs::read_to_string(config_path).unwrap();
        assert_eq!(updated, "api_key = \"test-key\"\n");
    }

    #[test]
    fn logout_preserves_named_custom_provider_keys() {
        let temp_root = crate::test_support::test_scratch_dir("codewhale-custom-logout-test");
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join(".deepseek").join("config.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(
            &config_path,
            "[providers.custom-a]\napi_key = \"a-key\"\n\n[providers.custom-b]\napi_key = \"b-key\"\n",
        )
        .unwrap();
        let mut app = create_test_app();
        app.set_provider_identity(ProviderKind::Custom, "custom-a");

        let result = logout_command(&mut app);

        assert!(!result.is_error);
        assert!(result.message.is_none());
        assert_eq!(result.action, Some(AppAction::StartAccountLogout));
        assert_eq!(app.provider_identity_for_persistence(), "custom-a");
        let updated = fs::read_to_string(config_path).unwrap();
        assert_eq!(
            updated,
            "[providers.custom-a]\napi_key = \"a-key\"\n\n[providers.custom-b]\napi_key = \"b-key\"\n"
        );
    }

    #[test]
    fn named_custom_provider_url_write_fails_closed() {
        let mut app = create_test_app();
        app.set_provider_identity(ProviderKind::Custom, "custom-a");

        let result = config_command(
            &mut app,
            Some("provider_url http://127.0.0.1:18181/v1 --save"),
        );
        let message = result.message.expect("error message");

        assert!(result.is_error);
        assert!(result.action.is_none());
        assert!(
            message.contains("[providers.custom-a]") && message.contains("missing"),
            "{message}"
        );
    }

    #[test]
    fn config_command_auto_review_reviewer_model_gets_sets_unsets_and_rejects_invalid() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = env::temp_dir().join(format!(
            "codewhale-ar-reviewer-model-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&temp_root).unwrap();
        let _guard = EnvGuard::new(&temp_root);
        let config_path = temp_root.join(".codewhale").join("config.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(&config_path, "").unwrap();

        let mut app = create_test_app();
        app.config_path = Some(config_path.clone());

        let initial = config_command(&mut app, Some("auto_review.reviewer_model"));
        assert!(!initial.is_error);
        assert!(
            initial
                .message
                .as_deref()
                .unwrap_or_default()
                .contains("auto (default)")
        );

        let set_saved = config_command(
            &mut app,
            Some("auto_review.reviewer_model claude-sonnet-5-5 --save"),
        );
        assert!(!set_saved.is_error, "{:?}", set_saved.message);
        assert_eq!(
            set_saved.action,
            Some(AppAction::SetAutoReviewReviewerModel {
                reviewer_model: Some("claude-sonnet-5-5".to_string())
            })
        );
        let saved_toml = fs::read_to_string(&config_path).unwrap();
        assert!(
            saved_toml.contains("reviewer_model = \"claude-sonnet-5-5\""),
            "{saved_toml}"
        );
        app.auto_review_reviewer_model = Some("claude-sonnet-5-5".to_string());

        let invalid = config_command(&mut app, Some("auto_review.reviewer_model bad model"));
        assert!(invalid.is_error);
        assert!(invalid.action.is_none());

        let reset_saved =
            config_command(&mut app, Some("auto_review.reviewer_model default --save"));
        assert!(!reset_saved.is_error, "{:?}", reset_saved.message);
        assert_eq!(
            reset_saved.action,
            Some(AppAction::SetAutoReviewReviewerModel {
                reviewer_model: None
            })
        );
        let after_unset = fs::read_to_string(&config_path).unwrap();
        assert!(!after_unset.contains("reviewer_model"), "{after_unset}");
    }
}
