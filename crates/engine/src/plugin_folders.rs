use std::path::{Component, Path, PathBuf};

use codewhale_config::PluginAuthority;
use codewhale_mcp::config::McpServerConfig;
use codewhale_plugins::host_services::cohort_of;
use codewhale_plugins::import::{Folder, fill_folders, folder_path, mentions_folder};
use codewhale_plugins::types::LoadedPlugin;

use crate::extension_host::supervisor::owner_data_dir;

#[derive(Debug, Clone)]
pub struct PluginFolders {
    root: PathBuf,
    data: PathBuf,
    project: PathBuf,
}

impl PluginFolders {
    #[must_use]
    pub fn for_plugin(plugin: &LoadedPlugin, authority: &PluginAuthority) -> Option<Self> {
        if authority
            .source_manifest
            .file_name()
            .is_some_and(|name| name == codewhale_plugins::agent_plugin::PLUGIN_TOML_NAME)
        {
            return None;
        }
        let home = authority.state_path.parent()?.parent()?;
        Some(Self {
            root: plugin.staged_root.clone()?,
            data: owner_data_dir(
                home,
                cohort_of(plugin.approved_by.as_ref()),
                plugin.id.as_str(),
                plugin.name(),
            ),
            project: authority.workspace.clone(),
        })
    }

    #[must_use]
    pub fn new(root: PathBuf, data: PathBuf, project: PathBuf) -> Self {
        Self {
            root,
            data,
            project,
        }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn data(&self) -> &Path {
        &self.data
    }

    #[must_use]
    pub fn project(&self) -> &Path {
        &self.project
    }

    fn folder(&self, folder: Folder) -> &Path {
        match folder {
            Folder::Plugin => &self.root,
            Folder::Data => &self.data,
            Folder::Project => &self.project,
        }
    }

    #[must_use]
    pub fn variables(&self) -> [(&'static str, String); 5] {
        [
            ("PLUGIN_ROOT", child_text(&self.root)),
            ("PLUGIN_DATA", child_text(&self.data)),
            ("CLAUDE_PLUGIN_ROOT", child_text(&self.root)),
            ("CLAUDE_PLUGIN_DATA", child_text(&self.data)),
            ("CLAUDE_PROJECT_DIR", child_text(&self.project)),
        ]
    }

    #[must_use]
    pub fn fill(&self, text: &str) -> String {
        match folder_path(text) {
            Some((folder, path)) if !path.contains("${") => path
                .split('/')
                .filter(|part| !part.is_empty())
                .fold(self.folder(folder).to_path_buf(), |folder, part| {
                    folder.join(part)
                })
                .to_string_lossy()
                .into_owned(),
            _ => fill_folders(text, |folder| child_text(self.folder(folder))),
        }
    }

    #[must_use]
    pub fn fill_args(&self, program: &str, args: &[String]) -> Vec<String> {
        let script = shell_script_index(program, args);
        args.iter()
            .enumerate()
            .map(|(index, arg)| {
                if script == Some(index) {
                    self.fill_shell_text(arg)
                } else {
                    self.fill(arg)
                }
            })
            .collect()
    }

    fn fill_shell_text(&self, text: &str) -> String {
        fill_folders(text, |folder| {
            let path = child_text(self.folder(folder));
            let is_plain = path
                .chars()
                .all(|ch| ch.is_alphanumeric() || "/._-".contains(ch));
            if is_plain {
                path
            } else {
                folder.token().to_string()
            }
        })
    }

    pub fn fill_server(&self, server: &mut McpServerConfig) -> bool {
        let runs_bundled_files = server
            .command
            .iter()
            .chain(&server.args)
            .any(|text| mentions_folder(text, Folder::Plugin));
        if let Some(command) = &mut server.command {
            *command = self.fill(command);
            server.args = self.fill_args(command, &server.args);
        }
        for value in server.env.values_mut() {
            *value = fill_folders(value, |folder| child_text(self.folder(folder)));
        }
        if let Some(cwd) = server.cwd.as_mut()
            && let Some(text) = cwd.to_str()
        {
            *cwd = PathBuf::from(self.fill(text));
        }
        for (name, path) in self.variables() {
            server.env.insert(name.to_string(), path);
        }
        runs_bundled_files
    }

    #[must_use]
    pub fn holds_data(&self, path: &Path) -> bool {
        path.starts_with(&self.data)
            && !path
                .components()
                .any(|component| matches!(component, Component::ParentDir))
    }

    pub fn prepare_data(&self) -> Result<(), String> {
        codewhale_plugins::registry::ensure_private_plugin_state_directory(&self.data)
    }

    pub fn prepare_data_folder(&self, folder: &Path) -> Result<(), String> {
        self.prepare_data()?;
        if !self.holds_data(folder) {
            return Err("the folder is outside the plugin's data".to_string());
        }
        if folder == self.data {
            return Ok(());
        }
        let relative = folder
            .strip_prefix(&self.data)
            .map_err(|_| "the folder is outside the plugin's data".to_owned())?;
        codewhale_util::files::ensure_private_subdirectory(&self.data, relative)
            .map_err(|error| format!("the plugin's data folder is not usable: {error}"))
    }
}

fn shell_script_index(program: &str, args: &[String]) -> Option<usize> {
    let program = Path::new(program).file_stem()?.to_str()?;
    if !matches!(program, "bash" | "dash" | "ksh" | "sh" | "zsh") {
        return None;
    }
    let mut index = 0;
    while let Some(flags) = args.get(index).and_then(|arg| arg.strip_prefix(['-', '+'])) {
        if flags.starts_with('-') {
            index += 1;
            continue;
        }
        let takes_a_name = usize::from(flags.ends_with(['o', 'O']));
        if flags.contains('c') {
            return Some(index + 1 + takes_a_name);
        }
        index += 1 + takes_a_name;
    }
    None
}

fn child_text(path: &Path) -> String {
    crate::mcp::strip_windows_verbatim_for_child(path)
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(root: &Path) -> PluginFolders {
        PluginFolders {
            root: root.join("stage"),
            data: root.join("data"),
            project: root.join("project"),
        }
    }

    #[test]
    fn a_connector_gets_the_folders_and_keeps_every_other_variable() {
        let tmp = tempfile::tempdir().unwrap();
        let folders = folders(tmp.path());
        let mut server: McpServerConfig = serde_json::from_value(serde_json::json!({
            "command": "${PLUGIN_ROOT}/bin/serve",
            "args": ["--db=${PLUGIN_DATA}/a.db", "${PLUGIN_ROOT}/conf/a.json"],
            "env": {
                "CONFIG": "${PLUGIN_ROOT}/b.json",
                "PLUGIN_DATA": "/elsewhere",
                "TOKEN": "${DEMO_TOKEN}"
            },
            "cwd": "${PLUGIN_DATA}/work"
        }))
        .unwrap();

        assert!(folders.fill_server(&mut server));

        let text = |path: PathBuf| path.display().to_string();
        assert_eq!(
            server.command,
            Some(text(folders.root.join("bin").join("serve")))
        );
        assert_eq!(
            server.args,
            [
                format!("--db={}/a.db", folders.data.display()),
                text(folders.root.join("conf").join("a.json")),
            ]
        );
        assert_eq!(server.cwd, Some(folders.data.join("work")));
        for (name, value) in [
            ("CONFIG", format!("{}/b.json", folders.root.display())),
            ("TOKEN", "${DEMO_TOKEN}".to_string()),
            ("PLUGIN_DATA", text(folders.data.clone())),
            ("CLAUDE_PLUGIN_ROOT", text(folders.root.clone())),
            ("CLAUDE_PROJECT_DIR", text(folders.project.clone())),
        ] {
            assert_eq!(server.env[name], value, "{name}");
        }
    }

    #[test]
    fn a_connector_that_names_no_bundled_file_says_so() {
        let tmp = tempfile::tempdir().unwrap();
        let mut server: McpServerConfig = serde_json::from_value(serde_json::json!({
            "command": "npx",
            "args": ["-y", "some-server", "--cache", "${PLUGIN_DATA}/cache"]
        }))
        .unwrap();
        assert!(!folders(tmp.path()).fill_server(&mut server));
    }

    #[test]
    fn a_folder_name_cannot_add_a_command_to_a_shell_script() {
        let folders = PluginFolders {
            root: PathBuf::from("/stage"),
            data: PathBuf::from("/data"),
            project: PathBuf::from("/work/a$(touch x)"),
        };
        let script = "cd ${CLAUDE_PROJECT_DIR} && ${CLAUDE_PLUGIN_ROOT}/run";
        let safe = "cd ${CLAUDE_PROJECT_DIR} && /stage/run";
        let filled = "cd /work/a$(touch x) && /stage/run";
        for (program, args, expected) in [
            ("sh", &["-c"][..], safe),
            ("/bin/bash", &["-lc"], safe),
            ("bash", &["--norc", "-o", "pipefail", "-c"], safe),
            ("bash", &["-eo", "pipefail", "-c"], safe),
            ("bash", &["-ceo", "pipefail"], safe),
            ("bash", &["run.sh", "-c"], filled),
            ("node", &["-c"], filled),
        ] {
            let args = args
                .iter()
                .copied()
                .chain([script])
                .map(str::to_string)
                .collect::<Vec<_>>();
            let given = folders.fill_args(program, &args);
            assert_eq!(given.last().unwrap(), expected, "{program} {args:?}");
        }
    }

    #[test]
    fn a_data_folder_is_private_and_cannot_leave_the_data() {
        let tmp = tempfile::tempdir().unwrap();
        let folders = folders(tmp.path());
        folders
            .prepare_data_folder(&folders.data.join("cache/a"))
            .unwrap();
        assert!(folders.data.join("cache/a").is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&folders.data)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
            std::os::unix::fs::symlink(tmp.path(), folders.data.join("out")).unwrap();
            assert!(
                folders
                    .prepare_data_folder(&folders.data.join("out/away"))
                    .is_err()
            );
        }
        for outside in [folders.data.join("../stage"), folders.root.clone()] {
            assert!(folders.prepare_data_folder(&outside).is_err());
        }
    }
}
