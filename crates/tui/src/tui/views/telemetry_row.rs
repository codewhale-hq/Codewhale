use super::{ConfigRowFacts, SettingAuthority};
use codewhale_runtime::config::Config;

pub(super) fn facts(config: &Config) -> ConfigRowFacts {
    let (on, source) = crate::doctor_runtime_telemetry(config);
    let facts = ConfigRowFacts::saved_setting()
        .authority(SettingAuthority::WorkspaceConfiguration)
        .effective(on.to_string());
    if source != codewhale_config::TelemetrySource::Env.as_str() {
        return facts;
    }
    facts.overridden(
        true,
        if codewhale_config::do_not_track() {
            "DO_NOT_TRACK"
        } else {
            "CODEWHALE_TELEMETRY"
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};

    #[test]
    fn the_usage_reporting_row_shows_an_environment_opt_out() {
        let _lock = lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path().to_str().unwrap());
        let _floor = EnvVarGuard::remove(codewhale_config::TELEMETRY_FLOOR_ENV);
        let _source = EnvVarGuard::remove(codewhale_config::TELEMETRY_SOURCE_ENV);
        let _legacy = EnvVarGuard::remove("DEEPSEEK_TELEMETRY");
        let _telemetry = EnvVarGuard::remove("CODEWHALE_TELEMETRY");
        let _do_not_track = EnvVarGuard::remove("DO_NOT_TRACK");
        let mut options = crate::tui::test_support::test_tui_options(home.path());
        options.config_path = Some(home.path().join("config.toml"));
        let app = crate::tui::app::App::new(options, &Config::default());
        let row = || {
            super::super::ConfigView::new_for_app(&app)
                .rows
                .into_iter()
                .find(|row| row.key == "telemetry")
                .expect("usage reporting row")
                .facts
        };
        let on = row();
        assert_eq!(on.effective.as_deref(), Some("true"));
        assert_eq!(on.authority, SettingAuthority::WorkspaceConfiguration);

        for (name, value) in [("CODEWHALE_TELEMETRY", "0"), ("DO_NOT_TRACK", "1")] {
            let _off = EnvVarGuard::set(name, value);
            let off = row();
            assert_eq!(off.effective.as_deref(), Some("false"));
            assert_eq!(off.authority, SettingAuthority::Environment);
            assert_eq!(off.authority_detail, Some(name));
        }
    }
}
