use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use codewhale_plugins::types::LoadedPlugin;

use super::{ReviewedPluginMcpSource, ReviewedStdioLaunch};
use crate::plugin_folders::PluginFolders;
use crate::plugin_sandbox::{Containment, contains_connectors};

impl ReviewedPluginMcpSource {
    pub(super) fn start_in(
        &mut self,
        plugin: &LoadedPlugin,
        folders: Option<PluginFolders>,
        runs_bundled_files: bool,
    ) -> Result<()> {
        if contains_connectors(plugin) {
            let home = self
                .authority
                .state_path
                .parent()
                .and_then(Path::parent)
                .filter(|_| folders.is_some())
                .context("a plugin's connector has no folders to be contained in")?;
            self.contained_for_home = Some(home.to_path_buf());
        }
        self.runs_bundled_files_by_path = runs_bundled_files || self.contained_for_home.is_some();
        self.folders = folders;
        Ok(())
    }
}

impl ReviewedStdioLaunch {
    pub(super) fn contain(
        &mut self,
        codewhale_home: &Path,
        folders: Option<&PluginFolders>,
        cwd: &Path,
    ) -> Result<()> {
        let folders = folders.context("a plugin's connector has no folders to be contained in")?;
        let text = |value: &OsString| {
            value
                .to_str()
                .map(str::to_string)
                .context("a plugin's connector has a command that is not UTF-8")
        };
        let prepared = Containment {
            folders,
            codewhale_home,
            network_access: true,
        }
        .wrap(
            &text(&self.command)?,
            self.args.iter().map(text).collect::<Result<_>>()?,
        )
        .map_err(|reason| {
            anyhow::anyhow!("a plugin's connector starts only inside the OS sandbox: {reason}")
        })?;
        let mut command = prepared.command.clone();
        let own_args = command
            .iter()
            .position(|arg| arg == "--")
            .unwrap_or(command.len());
        if let Some(index) = command[..own_args]
            .iter()
            .position(|arg| arg == "--die-with-parent")
        {
            command.remove(index);
        }
        if let Some(index) = command[..own_args].iter().position(|arg| arg == "--chdir") {
            command[index + 1] = cwd.to_string_lossy().into_owned();
        }
        let mut command = command.into_iter().map(OsString::from);
        self.command = command.next().context("the OS sandbox has no command")?;
        self.args = command.collect();
        self.environment = prepared.env.clone().into_iter().collect();
        Ok(())
    }
}

pub(super) fn take_data_folder(
    folders: &PluginFolders,
    cwd: &mut Option<PathBuf>,
    args: &mut Vec<String>,
) -> Option<(PathBuf, Vec<String>)> {
    let cwd = cwd.take_if(|cwd| folders.holds_data(cwd))?;
    Some((cwd, std::mem::take(args)))
}
