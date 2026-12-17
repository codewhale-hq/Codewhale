use super::*;

pub fn save_workspace_project_receipt(
    workspace: &Path,
    key: &str,
    digest: &str,
) -> Result<PathBuf> {
    save_workspace_project_receipts(workspace, &[(key, digest)])
}

pub fn save_workspace_project_receipts(
    workspace: &Path,
    receipts: &[(&str, &str)],
) -> Result<PathBuf> {
    let config_path = try_default_config_path()?;
    ensure_parent_dir(&config_path)?;
    let project_key = workspace_config_key(workspace);
    crate::config_persistence::mutate_config_document(&config_path, |doc| {
        for &(key, digest) in receipts {
            crate::config_persistence::set_document_value(
                doc,
                &["projects", project_key.as_str(), key],
                digest,
            )?;
        }
        Ok(())
    })?;
    Ok(config_path)
}
