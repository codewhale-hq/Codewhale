use std::path::Path;

use codewhale_config::hooks::{
    Hook, HookConfigProblem, HookEnvironment, HooksConfig, ImportedShellHook,
};
use codewhale_plugins::PluginRegistry;
use codewhale_plugins::activation::PluginActivationCapability;
use codewhale_plugins::runtime::{ActivePlugin, active_plugins_with};

use crate::plugin_folders::PluginFolders;

pub(super) fn add_imported_hooks(config: &mut HooksConfig, plugins: &PluginRegistry) {
    let (active, _) = active_plugins_with(plugins, PluginActivationCapability::Hooks);
    let host = plugins.host_environment();
    let environment = host
        .as_ref()
        .map(|host| host.entries().to_vec())
        .unwrap_or_default();
    let environment = HookEnvironment(environment.into());
    for ActivePlugin {
        plugin, authority, ..
    } in active
    {
        if plugin.imported_hooks.is_empty() {
            continue;
        }
        let folders = PluginFolders::for_plugin(plugin, &authority);
        let home = authority.state_path.parent().and_then(Path::parent);
        let problem = crate::plugin_sandbox::missing()
            .or_else(|| folders.is_none().then_some("its folders are not known"));
        let (None, Some(folders), Some(home)) = (problem, folders, home) else {
            config.problems.push(HookConfigProblem {
                name: Some(plugin.name().to_string()),
                event: None,
                detail: format!(
                    "the hooks of plugin `{}` are off: {}",
                    plugin.name(),
                    problem.unwrap_or("Codewhale's own folder is not known")
                ),
                rejected: true,
            });
            continue;
        };
        let settings = plugin
            .settings
            .iter()
            .filter(|setting| !setting.is_secret)
            .filter_map(|setting| {
                let chosen = host
                    .as_ref()
                    .and_then(|host| host.var(&setting.variable).ok());
                Some((
                    setting.child_variable.clone(),
                    chosen.or(setting.default.clone())?,
                ))
            })
            .collect::<Vec<_>>();
        for imported in &plugin.imported_hooks {
            let mut hook = Hook::new(imported.fires_on, &imported.command_line())
                .with_timeout(imported.timeout_secs)
                .with_name(&format!("{}: {}", plugin.name(), imported.trigger()));
            hook.continue_on_error = !imported.blocks_on_failure;
            hook.plugin_authority = Some(authority.clone());
            hook.imported_shell = Some(ImportedShellHook {
                hook: imported.clone(),
                plugin_root: folders.root().to_path_buf(),
                plugin_data: folders.data().to_path_buf(),
                codewhale_home: home.to_path_buf(),
                settings: settings.clone(),
                environment: environment.clone(),
            });
            config.hooks.push(hook);
        }
    }
}
