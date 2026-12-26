use std::path::PathBuf;

use codewhale_config::ConfigToml;

fn managed_path(value: &str) -> Option<PathBuf> {
    if let Some(rest) = value.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with(['/', '\\']))
    {
        return Some(codewhale_paths::user_home()?.join(rest.trim_start_matches(['/', '\\'])));
    }
    Some(PathBuf::from(value))
}

fn applicable_path(user: &ConfigToml) -> Option<Option<PathBuf>> {
    let explicit = [
        "CODEWHALE_MANAGED_CONFIG_PATH",
        "DEEPSEEK_MANAGED_CONFIG_PATH",
    ]
    .into_iter()
    .filter_map(std::env::var_os)
    .find(|path| path.to_str().is_none_or(|path| !path.trim().is_empty()));
    if let Some(path) = explicit {
        return managed_path(path.to_str()?).map(Some);
    }
    #[cfg(unix)]
    let default = PathBuf::from("/etc/deepseek/managed_config.toml");
    #[cfg(not(unix))]
    let default = {
        let home = codewhale_paths::user_home()?;
        let primary = home.join(".codewhale/managed_config.toml");
        if primary.try_exists().ok()? {
            primary
        } else {
            home.join(".deepseek/managed_config.toml")
        }
    };
    let configured = match user.extras.get("managed_config_path") {
        Some(value) => value.as_str()?,
        None => "",
    };
    match std::fs::symlink_metadata(&default) {
        Ok(_) if configured.trim().is_empty() || managed_path(configured)? == default => {
            Some(Some(default))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if configured.trim().is_empty() {
                Some(None)
            } else {
                managed_path(configured).map(Some)
            }
        }
        _ => None,
    }
}

pub(crate) fn config(user: &ConfigToml) -> Option<Option<ConfigToml>> {
    let Some(path) = applicable_path(user)? else {
        return Some(None);
    };
    let raw = codewhale_config::read_checked_config_file(&path).ok()?;
    codewhale_config::parse_config_toml(&raw).ok().map(Some)
}

/// Whether the managed configuration that applies to `user` turns usage
/// reporting off, or cannot be read.
#[must_use]
pub fn managed_telemetry_off(user: &ConfigToml) -> bool {
    config(user)
        .is_none_or(|managed| managed.is_some_and(|managed| managed.telemetry == Some(false)))
}

/// Whether the managed configuration or the profile selected at startup turns
/// usage reporting off for this run.
#[must_use]
pub fn telemetry_off_for_run(user: &ConfigToml, profile: Option<&str>) -> bool {
    let named = profile.and_then(|profile| {
        user.extras
            .get("profiles")?
            .get(profile)?
            .get("managed_config_path")
            .cloned()
    });
    let managed_off = match named {
        Some(path) => {
            let mut selected = user.clone();
            selected
                .extras
                .insert("managed_config_path".to_string(), path);
            managed_telemetry_off(&selected)
        }
        None => managed_telemetry_off(user),
    };
    managed_off || profile.is_some_and(|profile| user.telemetry_off_in_profile(profile))
}
