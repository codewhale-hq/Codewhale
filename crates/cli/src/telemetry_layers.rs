use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use codewhale_config::{ConfigStore, ConfigToml, ResolvedRuntimeOptions, TelemetrySource};
use codewhale_telemetry::{
    load_setup_state_for_decision, managed_telemetry_off, telemetry_off_for_run,
};

use super::{ConfigCommand, set_tui_env};

pub(crate) const STAYS_OFF: &str = "Saved. Usage reporting stays off here because the managed configuration or the selected profile turns it off.";

static OFF_FOR_RUN: AtomicBool = AtomicBool::new(false);

pub(crate) fn late_profile(argv: &[OsString]) -> Option<String> {
    let mut args = argv.iter().skip(1).take_while(|arg| *arg != "--");
    while let Some(arg) = args.next() {
        let Some(arg) = arg.to_str() else { continue };
        if let Some(profile) = arg.strip_prefix("--profile=") {
            return Some(profile.to_string());
        }
        if arg == "--profile" {
            return args.next()?.to_str().map(str::to_string);
        }
    }
    None
}

pub(crate) fn stays_off(config: &ConfigToml) -> bool {
    OFF_FOR_RUN.load(Ordering::Relaxed) || managed_telemetry_off(config)
}

pub(crate) fn for_run(
    config_path: Option<PathBuf>,
    profile: Option<&str>,
    flag: Option<bool>,
) -> Option<bool> {
    let Ok(store) = ConfigStore::load(config_path) else {
        return flag;
    };
    let off_for_run = telemetry_off_for_run(&store.config, profile);
    OFF_FOR_RUN.store(off_for_run, Ordering::Relaxed);
    if load_setup_state_for_decision().is_some_and(|state| state.telemetry_opted_out()) {
        return flag;
    }
    if off_for_run || store.config.telemetry == Some(false) {
        return Some(false);
    }
    flag
}

fn off_for_run(resolved: &ResolvedRuntimeOptions) -> bool {
    !resolved.telemetry && resolved.telemetry_source == TelemetrySource::Cli
}

pub(crate) fn export(flag: Option<bool>, resolved: &ResolvedRuntimeOptions) {
    set_tui_env("CODEWHALE_TELEMETRY", resolved.telemetry.to_string());
    let off_by_policy = off_for_run(resolved) && flag != Some(false);
    let floor =
        off_by_policy || flag == Some(false) || codewhale_config::telemetry_floor_in_force();
    set_tui_env(
        codewhale_config::TELEMETRY_FLOOR_ENV,
        if floor { "1" } else { "0" },
    );
    let source = if off_by_policy {
        TelemetrySource::Config
    } else {
        resolved.telemetry_source
    };
    set_tui_env(codewhale_config::TELEMETRY_SOURCE_ENV, source.as_str());
    if let Some(endpoint) = resolved.telemetry_endpoint.as_ref() {
        set_tui_env("CODEWHALE_TELEMETRY_ENDPOINT", endpoint);
    }
}

pub(crate) fn export_for_status(
    store: &ConfigStore,
    resolved: &ResolvedRuntimeOptions,
    command: &ConfigCommand,
) {
    let shows_status = match command {
        ConfigCommand::Telemetry { accept_notice, .. } => accept_notice.is_none(),
        ConfigCommand::Get { key, .. } => key == "telemetry",
        _ => false,
    };
    if shows_status && off_for_run(resolved) && store.config.telemetry != Some(false) {
        set_tui_env("CODEWHALE_TELEMETRY", "false");
    }
}

#[cfg(test)]
mod tests {
    use super::late_profile;

    #[test]
    fn late_profile_finds_the_flag_wherever_it_sits_before_the_separator() {
        for (argv, expected) in [
            (vec!["codewhale", "rc", "--profile", "quiet"], Some("quiet")),
            (vec!["codewhale", "rc", "--profile=quiet"], Some("quiet")),
            (vec!["codewhale", "--profile", "quiet", "rc"], Some("quiet")),
            (vec!["codewhale", "rc", "--", "--profile", "quiet"], None),
            (vec!["codewhale", "rc", "--profile"], None),
            (vec!["codewhale", "rc"], None),
        ] {
            let argv: Vec<std::ffi::OsString> = argv.into_iter().map(Into::into).collect();
            assert_eq!(late_profile(&argv).as_deref(), expected);
        }
    }
}
