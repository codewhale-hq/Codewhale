//! An optional folder of npm answers, named by `CODEWHALE_PLUGIN_NPM_CACHE`.
//!
//! With the registry allowed it is filled; without it, a package whose whole
//! dependency closure is already there can still be converted. A tarball read
//! from it passes the same integrity check as a download.
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;

use anyhow::Result;
use sha2::{Digest, Sha256};

pub(super) const CACHE_ENV: &str = "CODEWHALE_PLUGIN_NPM_CACHE";

#[derive(Clone)]
pub(super) struct NpmCache {
    root: PathBuf,
}

impl NpmCache {
    pub(super) fn configured() -> Option<Self> {
        let root = PathBuf::from(std::env::var_os(CACHE_ENV)?);
        root.is_absolute().then_some(Self { root })
    }

    #[cfg(test)]
    pub(super) fn at(root: &std::path::Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn path(&self, kind: &str, key: &str) -> PathBuf {
        let digest = Sha256::digest(key.as_bytes());
        let name = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        self.root.join(kind).join(name)
    }

    pub(super) fn read(&self, kind: &str, key: &str, limit: usize) -> Option<Vec<u8>> {
        let file = codewhale_util::bundle_file::open_bundle_file(&self.path(kind, key)).ok()?;
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() <= limit).then_some(bytes)
    }

    pub(super) fn write(&self, kind: &str, key: &str, bytes: &[u8]) -> Result<()> {
        let path = self.path(kind, key);
        let folder = path.parent().unwrap_or(&self.root);
        fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(bytes)?;
        file.persist(&path)?;
        Ok(())
    }
}
