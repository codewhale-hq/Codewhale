use crate::provider_toml::CONFIG_FILE_NAME;
use crate::state_dirs::codewhale_home;
use anyhow::Result;
use std::path::PathBuf;

pub fn default_config_path() -> Result<PathBuf> {
    Ok(codewhale_home()?.join(CONFIG_FILE_NAME))
}
