use codewhale_runtime::config::Config;
use codewhale_runtime::features::{FEATURES, Stage};

use super::{ConfigRow, ConfigRowFacts, ConfigScope};
use crate::tui::tideline::SettingAuthority;

pub(super) fn experimental_config_rows(config: &Config) -> Vec<ConfigRow> {
    let features = config.features();
    let configured = config.features.as_ref().map(|table| &table.entries);
    let mut rows = Vec::new();

    for spec in FEATURES
        .iter()
        .filter(|spec| matches!(spec.stage, Stage::Experimental | Stage::Beta))
    {
        let effective = features.enabled(spec.id);
        let configured_value = configured
            .and_then(|entries| entries.get(spec.key))
            .copied();
        rows.push(ConfigRow {
            key: format!("features.{}", spec.key),
            value: experimental_feature_value(
                effective,
                spec.default_enabled,
                configured_value.is_some(),
            ),
            editable: false,
            scope: ConfigScope::Saved,
            facts: ConfigRowFacts::read_only_setting(SettingAuthority::WorkspaceConfiguration),
        });
    }

    rows.push(ConfigRow {
        key: "goal_command".to_string(),
        value:
            "/goal sets session objectives with optional token budgets; state shows in Work context"
                .to_string(),
        editable: false,
        scope: ConfigScope::Saved,
        facts: ConfigRowFacts::diagnostic(SettingAuthority::Session),
    });
    rows.push(ConfigRow {
        // Workflow orchestration is its own section, not a Fleet concern.
        key: "workflow".to_string(),
        value:
            "/workflow runs scripted fan-out/fan-in operations with run cards and cancel support"
                .to_string(),
        editable: false,
        scope: ConfigScope::Saved,
        facts: ConfigRowFacts::diagnostic(SettingAuthority::Session),
    });

    rows
}

fn experimental_feature_value(effective: bool, default_enabled: bool, configured: bool) -> String {
    let state = if effective { "enabled" } else { "disabled" };
    let default_state = if default_enabled {
        "enabled"
    } else {
        "disabled"
    };
    if configured {
        format!("{state} (configured; default {default_state})")
    } else {
        format!("{state} (default {default_state})")
    }
}
