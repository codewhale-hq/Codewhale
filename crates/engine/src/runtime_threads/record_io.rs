use super::*;

pub(super) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_record(path, value, false)
}

pub(super) fn write_in_synced_dir<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_record(path, value, true)
}

fn write_record<T: Serialize>(path: &Path, value: &T, synced_dir: bool) -> Result<()> {
    let parent = path.parent().context("Runtime record has no parent")?;
    let sync_ancestor = !synced_dir || !parent.is_dir();
    if sync_ancestor {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory {}", parent.display()))?;
    }
    reject_symlinked_store_file(path)?;
    let payload = serde_json::to_string_pretty(value)?;
    let name = path
        .file_name()
        .ok_or_else(|| anyhow!("Runtime record has no basename"))?;
    codewhale_util::files::WorkspaceFile::open_resolved_root(parent, Path::new(name), false)
        .and_then(|file| file.replace(payload.as_bytes()))
        .with_context(|| format!("Failed to write {}", path.display()))?;
    #[cfg(unix)]
    if sync_ancestor {
        sync_parent(parent)?;
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn sync_parent(path: &Path) -> Result<()> {
    if let (Some(ancestor), Some(name)) = (path.parent(), path.file_name()) {
        codewhale_util::files::WorkspaceFile::open_resolved_root(ancestor, Path::new(name), false)?
            .sync_parent()?;
    }
    Ok(())
}
