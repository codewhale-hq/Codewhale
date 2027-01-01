use std::fs;
use std::io::Read;
use std::path::Path;

use super::{
    PluginStateFile, STATE_SCHEMA_VERSION, open_existing_regular_file, open_state_lock,
    path_entry_exists, state_lock_path, validate_existing_plugin_state_parent,
};

pub(super) fn load_state(path: &Path) -> Result<PluginStateFile, String> {
    validate_existing_plugin_state_parent(path)?;
    let lock_path = state_lock_path(path);
    let lock_exists = path_entry_exists(&lock_path)?;
    if lock_exists {
        let lock_file = open_state_lock(&lock_path, false)?;
        let lock = fd_lock::RwLock::new(lock_file);
        let _guard = lock
            .read()
            .map_err(|e| format!("failed to read-lock plugin state: {e}"))?;
        return load_state_unlocked(path);
    }
    load_state_unlocked(path)
}

/// Maximum bytes read from the plugin state file.
const MAX_PLUGIN_STATE_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn load_state_unlocked(path: &Path) -> Result<PluginStateFile, String> {
    let Some(file) = open_existing_regular_file(path, false)? else {
        return Ok(PluginStateFile::default());
    };
    parse_state(path, &read_bytes(path, file)?)
}

fn read_bytes(path: &Path, file: fs::File) -> Result<Vec<u8>, String> {
    let mut raw = Vec::new();
    file.take(MAX_PLUGIN_STATE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    if raw.len() as u64 > MAX_PLUGIN_STATE_BYTES {
        return Err(format!(
            "plugin state {} exceeds the {} MiB limit",
            path.display(),
            MAX_PLUGIN_STATE_BYTES / (1024 * 1024)
        ));
    }
    Ok(raw)
}

fn parse_state(path: &Path, raw: &[u8]) -> Result<PluginStateFile, String> {
    let text =
        std::str::from_utf8(raw).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let state: PluginStateFile = serde_json::from_str(text)
        .map_err(|e| format!("failed to parse {}: {e}", path.display()))?;
    if state.schema_version != STATE_SCHEMA_VERSION {
        return Err(format!(
            "unsupported plugin state schema {}; expected {STATE_SCHEMA_VERSION}",
            state.schema_version
        ));
    }
    Ok(state)
}

/// Per-watcher copy of the last validated document. Every probe still checks
/// policy, file identity where required, and the current receipt under lock.
#[derive(Debug, Default)]
pub struct PluginStateReadCache {
    entry: Option<(Vec<u8>, PluginStateFile)>,
    #[cfg(test)]
    parse_count: usize,
}

impl PluginStateReadCache {
    pub(super) fn clear(&mut self) {
        self.entry = None;
    }

    pub(super) fn read(&mut self, path: &Path, file: fs::File) -> Result<&PluginStateFile, String> {
        // Take the pair before I/O so every error discards the previous state.
        let previous = self.entry.take();
        let raw = read_bytes(path, file)?;
        let state = match previous {
            Some((bytes, state)) if bytes == raw => state,
            _ => {
                #[cfg(test)]
                {
                    self.parse_count += 1;
                }
                parse_state(path, &raw)?
            }
        };
        Ok(&self.entry.insert((raw, state)).1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_state_from_file_cached_skips_parsing_identical_bytes_and_reparses_on_change() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state.json");
        let open = || fs::File::open(&path).unwrap();
        let enabled =
            br#"{"schema_version":1,"plugins":{"demo":{"generation":1,"enabled":true }}}"#;
        let disabled =
            br#"{"schema_version":1,"plugins":{"demo":{"generation":1,"enabled":false}}}"#;
        assert_eq!(enabled.len(), disabled.len());

        let mut cache = PluginStateReadCache::default();
        fs::write(&path, enabled).unwrap();
        for _ in 0..2 {
            let state = cache.read(&path, open()).unwrap();
            assert!(state.plugins.values().next().unwrap().enabled);
            assert_eq!(cache.parse_count, 1);
        }

        fs::write(&path, disabled).unwrap();
        let state = cache.read(&path, open()).unwrap();
        assert!(!state.plugins.values().next().unwrap().enabled);
        assert_eq!(cache.parse_count, 2);

        for invalid in [b"{not json".as_slice(), br#"{"schema_version":2}"#, &[0xff]] {
            fs::write(&path, invalid).unwrap();
            assert!(cache.read(&path, open()).is_err());
            assert!(cache.entry.is_none());
            fs::write(&path, disabled).unwrap();
            cache.read(&path, open()).unwrap();
        }
    }
}
