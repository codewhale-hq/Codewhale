use std::path::Path;

use serde::Serialize;

use super::{PluginStateFile, harden_plugin_state_file, write_state_with_hardener};

pub(super) fn save_state(path: &Path, state: &PluginStateFile) -> Result<(), String> {
    save_state_with_hardener(path, state, harden_plugin_state_file)
}

pub fn save_state_with_hardener<T: Serialize>(
    path: &Path,
    state: &T,
    harden_temporary: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    save_state_with_size_check(path, state, harden_temporary, |_| Ok(()))
}

pub(crate) fn save_state_with_size_check<T: Serialize>(
    path: &Path,
    state: &T,
    harden_temporary: impl FnOnce(&Path) -> Result<(), String>,
    check_size: impl FnOnce(u64) -> Result<(), String>,
) -> Result<(), String> {
    let serialize = || {
        let mut body = serde_json::to_string_pretty(state)
            .map_err(|error| format!("failed to serialize {}: {error}", path.display()))?;
        body.push('\n');
        check_size(body.len() as u64)?;
        Ok(body)
    };
    write_state_with_hardener(path, serialize, harden_temporary)
}
