use super::{ConfigRow, ConfigRowFacts, ConfigScope, SettingAuthority};
use codewhale_runtime::{config::Config, settings::Settings};

pub(super) fn rows(settings: &Settings, config: &Config) -> [ConfigRow; 3] {
    let row = |key: &str, value: bool, facts| ConfigRow {
        key: key.to_string(),
        value: value.to_string(),
        editable: true,
        scope: ConfigScope::Saved,
        facts,
    };
    [
        row(
            "composer_multiline_mode",
            settings.composer_multiline_mode,
            ConfigRowFacts::saved_setting(),
        ),
        row(
            "history_suggestions",
            settings.history_suggestions,
            ConfigRowFacts::saved_setting(),
        ),
        row(
            "prompt_suggestion",
            config.prompt_suggestion_enabled(),
            ConfigRowFacts::saved_setting().authority(SettingAuthority::WorkspaceConfiguration),
        ),
    ]
}
