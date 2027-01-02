use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use codewhale_plugins::host_services::PluginCohort;
use codewhale_plugins::import::RUNS_IN_A_SANDBOX;
use codewhale_plugins::types::{LoadedPlugin, PluginDiagnostic};
use codewhale_sandbox::{CommandSpec, ExecEnv, SandboxManager, SandboxPolicy};

use crate::extension_host::supervisor::host_denied_read_paths;
use crate::extension_host::tier::HostCohort;
use crate::plugin_folders::PluginFolders;

const USES_BUBBLEWRAP: bool = cfg!(all(target_os = "linux", not(target_env = "ohos")));

const CACHE_FOLDERS: &[(&str, &str)] = &[
    ("BUN_INSTALL_CACHE_DIR", "bun"),
    ("DENO_DIR", "deno"),
    ("PIP_CACHE_DIR", "pip"),
    ("UV_CACHE_DIR", "uv"),
    ("UV_PYTHON_INSTALL_DIR", "uv-python"),
    ("XDG_CACHE_HOME", "xdg"),
    ("npm_config_cache", "npm"),
];

#[must_use]
pub fn missing() -> Option<&'static str> {
    static MISSING: OnceLock<bool> = OnceLock::new();
    let is_missing = *MISSING.get_or_init(|| {
        !RUNS_IN_A_SANDBOX
            || SandboxManager::with_bwrap_preference(USES_BUBBLEWRAP)
                .configured_sandbox()
                .is_none()
    });
    is_missing.then_some(if USES_BUBBLEWRAP {
        "bubblewrap is not installed"
    } else {
        "Codewhale has no OS sandbox on this system"
    })
}

#[must_use]
pub fn contains_connectors(plugin: &LoadedPlugin) -> bool {
    plugin.is_foreign
}

#[must_use]
pub fn notes(plugin: &LoadedPlugin) -> Vec<PluginDiagnostic> {
    notes_without(plugin, missing())
}

fn notes_without(plugin: &LoadedPlugin, missing: Option<&str>) -> Vec<PluginDiagnostic> {
    let Some(reason) = missing else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    if !plugin.imported_hooks.is_empty() {
        notes.push(PluginDiagnostic::warning(
            "hooks-off",
            format!(
                "hooks: They are off on this computer, because a plugin's hooks run only inside an OS sandbox and {reason}."
            ),
            None,
        ));
    }
    if contains_connectors(plugin) && plugin.inventory.stdio_mcp_servers > 0 {
        notes.push(PluginDiagnostic::warning(
            "connectors-off",
            format!(
                "connectors: Local servers are off because this plugin requires an OS sandbox and {reason}."
            ),
            None,
        ));
    }
    notes
}

pub(crate) struct Containment<'a> {
    pub(crate) folders: &'a PluginFolders,
    pub(crate) codewhale_home: &'a Path,
    pub(crate) network_access: bool,
}

impl Containment<'_> {
    pub(crate) fn wrap(&self, program: &str, args: Vec<String>) -> Result<ExecEnv, String> {
        if let Some(reason) = missing() {
            return Err(reason.to_string());
        }
        let data = self.folders.data();
        let scratch = data.join("tmp");
        self.folders.prepare_data_folder(&scratch)?;
        let scratch = scratch.to_string_lossy();
        let project = self.folders.project().to_path_buf();
        let mut spec = CommandSpec::program(program, args, project.clone(), Duration::ZERO)
            .with_workspace_root(project)
            .with_policy(SandboxPolicy::WorkspaceWrite {
                writable_roots: vec![data.to_path_buf()],
                network_access: self.network_access,
                exclude_tmpdir: true,
                exclude_slash_tmp: true,
            });
        for name in ["TMPDIR", "TMP", "TEMP"] {
            spec = spec.with_env_var(name, &scratch);
        }
        if self.network_access {
            for (name, folder) in CACHE_FOLDERS {
                let folder = data.join("cache").join(folder);
                spec = spec.with_env_var(name, &folder.to_string_lossy());
            }
        }
        let mut manager = SandboxManager::with_bwrap_preference(USES_BUBBLEWRAP);
        let (denied, exceptions) = self.unreadable_paths()?;
        manager.set_denied_read_subpaths(denied);
        manager.set_denied_read_exceptions(exceptions);
        let prepared = manager.try_prepare(&spec)?;
        if prepared.is_sandboxed() {
            Ok(prepared)
        } else {
            Err("the OS sandbox could not be applied".to_string())
        }
    }

    fn unreadable_paths(&self) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
        let home = self.codewhale_home;
        let data = self.folders.data();
        let (mut denied, exceptions) = host_denied_read_paths(
            &HostCohort::Plugin(PluginCohort::Reviewed),
            home,
            USES_BUBBLEWRAP,
        );
        denied.retain(|path| !data.starts_with(path) || home.starts_with(path));
        hide_neighbours(&home.join("extension-host"), data, &mut denied)
            .map_err(|error| format!("could not isolate plugin state: {error}"))?;
        Ok((denied, exceptions))
    }
}

fn hide_neighbours(folder: &Path, own: &Path, denied: &mut Vec<PathBuf>) -> std::io::Result<()> {
    codewhale_util::files::visit_confined_dir(folder, None, |entry| {
        if entry.undecodable_name.is_some() {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let path = folder.join(entry.name);
        if own == path {
            return Ok(());
        }
        if own.starts_with(&path) {
            hide_neighbours(&path, own, denied)?;
        } else if !denied.contains(&path) {
            denied.push(path);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use codewhale_plugins::discovery::{DiscoveryConfig, discover_with_config};

    use super::*;

    #[test]
    fn a_foreign_plugins_programs_stay_off_when_the_sandbox_is_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let hooks = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"true"}]}]}}"#;
        let servers = r#"{"mcpServers":{"local":{"command":"serve"}}}"#;
        for (path, text) in [
            (
                "foreign/.claude-plugin/plugin.json",
                r#"{"name":"foreign"}"#,
            ),
            ("foreign/hooks/hooks.json", hooks),
            ("foreign/.mcp.json", servers),
            ("remote/.claude-plugin/plugin.json", r#"{"name":"remote"}"#),
            (
                "remote/.mcp.json",
                r#"{"mcpServers":{"remote":{"url":"https://example.com/mcp"}}}"#,
            ),
            (
                "own/plugin.toml",
                "schema_version = 1\n[plugin]\nname = \"own\"\nversion = \"1.0.0\"\n[mcp_servers.local]\ncommand = \"serve\"\n",
            ),
        ] {
            let path = tmp.path().join("plugins").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let registry = discover_with_config(&DiscoveryConfig {
            workspace: tmp.path().join("project"),
            user_plugins_dir: tmp.path().join("plugins"),
            workspace_plugins_dir: tmp.path().join("workspace-plugins"),
            builtin_plugin_dirs: Vec::new(),
            state_path: tmp.path().join("plugins/state.json"),
        });
        let foreign = registry.get("foreign").unwrap();
        let codes = |plugin, missing| {
            notes_without(plugin, missing)
                .into_iter()
                .map(|note| note.code)
                .collect::<Vec<_>>()
        };

        assert!(contains_connectors(foreign));
        let absent = Some("Codewhale has no OS sandbox on this system");
        if codewhale_plugins::import::RUNS_IN_A_SANDBOX {
            assert_eq!(codes(foreign, absent), ["hooks-off", "connectors-off"]);
        } else {
            assert!(missing().is_some());
            assert_eq!(codes(foreign, missing()), ["connectors-off"]);
        }
        assert!(codes(foreign, None).is_empty());

        let remote = registry.get("remote").unwrap();
        assert_eq!(remote.inventory.stdio_mcp_servers, 0);
        assert!(codes(remote, absent).is_empty());

        let own = registry.get("own").unwrap();
        assert!(!contains_connectors(own));
        assert!(codes(own, Some("bubblewrap is not installed")).is_empty());
    }
}
