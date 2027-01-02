use std::path::Path;
use std::process::Command;

use codewhale_config::hooks::ImportedShellHook;

use crate::plugin_folders::PluginFolders;
use crate::plugin_sandbox::{self, Containment};

pub(super) fn command(imported: &ImportedShellHook, project: &Path) -> Result<Command, String> {
    if let Some(reason) = plugin_sandbox::missing() {
        return Err(format!(
            "a plugin's hooks run only inside an OS sandbox, and {reason}"
        ));
    }
    let folders = PluginFolders::new(
        imported.plugin_root.clone(),
        imported.plugin_data.clone(),
        project.to_path_buf(),
    );
    let (program, args) = match &imported.hook.args {
        Some(args) => {
            let program = folders.fill(&imported.hook.command);
            let args = folders.fill_args(&program, args);
            (program, args)
        }
        None => (
            "sh".to_string(),
            vec!["-c".to_string(), imported.hook.command.clone()],
        ),
    };
    let containment = Containment {
        folders: &folders,
        codewhale_home: &imported.codewhale_home,
        network_access: false,
    };
    let prepared = containment.wrap(&program, args)?;
    let environment = folders
        .variables()
        .into_iter()
        .map(|(name, path)| (name.to_string(), path))
        .chain(imported.settings.iter().cloned())
        .chain(prepared.env.clone());
    let mut command = Command::new(prepared.program());
    command
        .args(prepared.args())
        .current_dir(&prepared.cwd)
        .env_clear()
        .envs(codewhale_runtime::child_env::sanitized_plugin_mcp_env_from(
            imported.environment.0.iter().cloned(),
            environment,
        ));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    Ok(command)
}
