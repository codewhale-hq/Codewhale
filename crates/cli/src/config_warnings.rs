//! Nonfatal warnings about the loaded config files, shared by `config doctor`
//! and the commands that start a session.

use codewhale_config::ConfigStore;

pub(crate) fn config_file_warnings(store: &ConfigStore) -> impl Iterator<Item = String> + '_ {
    store
        .permissions()
        .rule_warnings()
        .map(|warning| {
            format!(
                "unreachable permissions.toml rule #{}: {}",
                warning.rule_index + 1,
                warning.message
            )
        })
        .chain(codewhale_runtime::config_keys::unread_fleet_roles_warning(
            store.config.fleet.as_ref(),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_fleet_roles_warn_without_failing_config_doctor() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("config.toml");
        std::fs::write(
            &path,
            "[fleet.roles.auditor]\ntool_profile = \"read-only\"\n",
        )
        .expect("write config fixture");
        let store = ConfigStore::load(Some(path)).expect("retired roles still load");
        let warnings: Vec<_> = config_file_warnings(&store).collect();
        assert_eq!(warnings.len(), 1, "{warnings:#?}");
        assert!(warnings[0].contains("`[fleet.roles]` is ignored"));
        crate::run_config_doctor(&store).expect("retired roles warn, they do not fail");
    }
}
