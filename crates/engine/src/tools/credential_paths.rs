use std::fs;
use std::path::{Path, PathBuf};

fn canonical_path_for_credential_guard(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    if let Ok(resolved) = fs::canonicalize(&absolute) {
        return resolved;
    }
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = absolute.as_path();
    while let Some(parent) = cursor.parent() {
        if let Some(name) = cursor.file_name() {
            suffix.push(name.to_os_string());
        }
        if let Ok(mut resolved) = fs::canonicalize(parent) {
            for name in suffix.iter().rev() {
                resolved.push(name);
            }
            return resolved;
        }
        cursor = parent;
    }
    absolute
}

fn config_backup_path_for_credential_guard(config_path: &Path) -> PathBuf {
    let mut file_name = config_path
        .file_name()
        .map(std::ffi::OsString::from)
        .unwrap_or_else(|| std::ffi::OsString::from(codewhale_config::CONFIG_FILE_NAME));
    file_name.push(".bak");
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(file_name)
}

#[cfg(test)]
thread_local! {
    pub(super) static RESOLVED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) struct CredentialPaths {
    files: Vec<PathBuf>,
    secret_dirs: Vec<PathBuf>,
}

impl CredentialPaths {
    pub(super) fn resolve() -> Self {
        #[cfg(test)]
        RESOLVED.with(|count| count.set(count.get() + 1));
        let mut paths = Self {
            files: Vec::with_capacity(8),
            secret_dirs: Vec::with_capacity(3),
        };
        if let Ok(active_config) = codewhale_config::resolve_config_path(None) {
            paths.push_config(&active_config);
        }

        // `CODEWHALE_HOME` relocates the *runtime* home; it is not a licence to read
        // the user's real `~/.codewhale/config.toml`. `codewhale_home()` returns the
        // override when one is set, so relying on it alone left the ambient store
        // unguarded whenever that variable pointed elsewhere. Keep the ambient root
        // in the set alongside the override, mirroring the deliberately
        // unconditional `~/.codewhale/secrets` entry in `sandbox::read_guard`
        // (read_guard.rs:481-487). `legacy_deepseek_home()` is already ambient by
        // construction (paths/src/lib.rs:183-185), so it needs no counterpart.
        let mut roots: Vec<PathBuf> = Vec::with_capacity(3);
        roots.extend(codewhale_config::codewhale_home().ok());
        roots.extend(codewhale_config::legacy_deepseek_home().ok());
        roots.extend(
            codewhale_paths::user_home().map(|home| home.join(codewhale_config::CODEWHALE_APP_DIR)),
        );
        for root in roots {
            paths.push_config(&root.join(codewhale_config::CONFIG_FILE_NAME));
            paths
                .secret_dirs
                .push(canonical_path_for_credential_guard(&root.join("secrets")));
        }
        paths
    }

    fn push_config(&mut self, config_path: &Path) {
        let config_path = canonical_path_for_credential_guard(config_path);
        self.files.push(canonical_path_for_credential_guard(
            &config_backup_path_for_credential_guard(&config_path),
        ));
        self.files.push(config_path);
    }

    pub(super) fn contains(&self, path: &Path) -> bool {
        let candidate = canonical_path_for_credential_guard(path);
        self.files
            .iter()
            .any(|file| codewhale_sandbox::read_guard::paths_match(&candidate, file))
            || self
                .secret_dirs
                .iter()
                .any(|dir| codewhale_sandbox::read_guard::path_is_within(&candidate, dir))
    }
}

/// Return whether `read_file` must refuse a CodeWhale-owned credential file.
///
/// This is deliberately scoped to the active config, the two conventional
/// config locations (including one-time backups), and CodeWhale's file-backed
/// secret-store directories. Other dotfiles remain readable. Model-bound
/// redaction is still required because shell tools can read these files and
/// arbitrary commands can print credentials without reading a file at all.
pub fn is_codewhale_credential_path(path: &Path) -> bool {
    CredentialPaths::resolve().contains(path)
}

#[cfg(test)]
#[path = "credential_paths_tests.rs"]
mod tests;
