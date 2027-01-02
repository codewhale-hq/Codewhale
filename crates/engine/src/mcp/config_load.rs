use super::names::{mcp_server_name_rule, shown_mcp_name};
use super::*;

pub const MISSING_MCP_CONFIG_PATH: &str = "No home directory could be found for the MCP configuration. Set CODEWHALE_HOME or an absolute mcp_config_path, then restart Codewhale";

pub(super) fn validate_mcp_config_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        anyhow::bail!(MISSING_MCP_CONFIG_PATH);
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        anyhow::bail!("MCP config path cannot contain '..' components");
    }
    Ok(())
}

pub fn validate_session_mcp_config_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    anyhow::ensure!(path.is_absolute(), "mcp_config_path must be absolute");
    validate_mcp_config_path(path)
}

/// Refuse to write a workspace's `.codewhale/mcp.json` through a link: when
/// the file lives under a `<workspace>/.codewhale`, no component from the
/// workspace down may be a link. The user's own home config (`~/.codewhale`) is
/// exempt, because users relocate it on purpose. Writers only: reading a linked
/// file is still allowed, as before.
pub(super) fn reject_linked_workspace_state_path(path: &Path) -> Result<()> {
    let Some(root) = path
        .ancestors()
        .find(|ancestor| ancestor.file_name() == Some(std::ffi::OsStr::new(".codewhale")))
        .and_then(Path::parent)
    else {
        return Ok(());
    };
    if codewhale_util::files::workspace_is_user_home(root) {
        return Ok(());
    }
    codewhale_util::files::reject_linked_path(root, path)
        .with_context(|| format!("MCP config {} is not safe to write", path.display()))
}

#[derive(Debug, Clone)]
pub(super) struct McpSkippedServer {
    pub(super) name: String,
    path: PathBuf,
    server: McpServerConfig,
}

impl PartialEq for McpSkippedServer {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.path == other.path
    }
}

impl McpSkippedServer {
    fn display_name(&self) -> String {
        shown_mcp_name(&self.name)
    }

    fn warning(&self) -> String {
        format!(
            "Skipped MCP server {} in {}: rename it there; {}",
            self.display_name(),
            codewhale_config::quote_os_path(&self.path),
            mcp_server_name_rule()
        )
    }
}

pub struct SkippedMcpEntry {
    pub name: String,
    pub required: bool,
    pub warning: String,
}

pub fn skipped_mcp_entries(
    global_path: &Path,
    workspace: &Path,
    plugins: &codewhale_plugins::PluginRegistry,
) -> Result<Vec<SkippedMcpEntry>> {
    let (_, mut skipped) = load_workspace_config_with_skipped(global_path, workspace, plugins)?;
    skipped.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(skipped
        .into_iter()
        .map(|entry| SkippedMcpEntry {
            warning: entry.warning(),
            required: entry.server.required,
            name: entry.name,
        })
        .collect())
}

fn take_invalid_servers(config: &mut McpConfig, path: &Path) -> Vec<McpSkippedServer> {
    let mut skipped: Vec<McpSkippedServer> = config
        .servers
        .extract_if(|name, server| {
            !mcp_server_name_is_valid(name, server.reviewed_plugin.is_some())
        })
        .map(|(name, server)| McpSkippedServer {
            name,
            path: path.to_path_buf(),
            server,
        })
        .collect();
    skipped.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in &skipped {
        tracing::warn!(target: "mcp", "{}", entry.warning());
    }
    skipped
}

pub fn load_config(path: &Path) -> Result<McpConfig> {
    load_config_with_skipped(path).map(|(config, _)| config)
}

pub(super) fn load_config_with_skipped(path: &Path) -> Result<(McpConfig, Vec<McpSkippedServer>)> {
    validate_mcp_config_path(path)?;
    let Some(contents) = read_mcp_config_file(path)? else {
        return Ok((McpConfig::default(), Vec::new()));
    };
    let mut config: McpConfig = serde_json::from_str(&contents).map_err(|_| {
        anyhow::anyhow!(
            "Failed to parse MCP config {}; file contents were omitted",
            codewhale_config::quote_os_path(path)
        )
    })?;
    let skipped = take_invalid_servers(&mut config, path);
    Ok((config, skipped))
}

pub fn load_config_with_workspace(global_path: &Path, workspace: &Path) -> Result<McpConfig> {
    let plugins = codewhale_plugins::PluginRegistry::empty(workspace);
    load_config_with_workspace_and_plugins(global_path, workspace, &plugins)
}

pub fn load_config_with_workspace_and_plugins(
    global_path: &Path,
    workspace: &Path,
    plugins: &codewhale_plugins::PluginRegistry,
) -> Result<McpConfig> {
    let (mut config, _) = load_workspace_config_with_skipped(global_path, workspace, plugins)?;
    config.servers.remove(account_connector::SERVER);
    Ok(config)
}

pub(super) fn load_workspace_config_with_skipped(
    global_path: &Path,
    workspace: &Path,
    plugins: &codewhale_plugins::PluginRegistry,
) -> Result<(McpConfig, Vec<McpSkippedServer>)> {
    validate_session_mcp_config_path(global_path)?;
    let (mut merged, mut skipped) = if global_path.as_os_str().is_empty() {
        (McpConfig::default(), Vec::new())
    } else {
        load_config_with_skipped(global_path)?
    };
    merged
        .servers
        .retain(|name, server| !is_desktop_browser_server(name, server));
    let workspace = checked_workspace_path(workspace)?;
    let project_path = checked_workspace_mcp_config_path(&workspace)?;
    if config_is_inside_workspace(global_path, &workspace) {
        merged.delegated_operations.clear();
    }
    if !project_path.exists() || paths_refer_to_same_config(global_path, &project_path) {
        return Ok((merge_plugin_mcp_servers(merged, plugins)?, skipped));
    }
    // Workspace-local MCP can spawn stdio servers, so it is only honored after
    // the user has trusted this workspace and approved the exact file contents
    // in user-owned config. Do not accept project-local legacy trust markers
    // here: a repository could carry those files itself and silently
    // reintroduce the project-scope `mcp_config_path` risk denied in #417.
    let Ok(reviewed) = project_authority::approved_project_mcp(&workspace) else {
        return Ok((merge_plugin_mcp_servers(merged, plugins)?, skipped));
    };

    let mut project: McpConfig = serde_json::from_str(&reviewed.contents).map_err(|_| {
        anyhow::anyhow!(
            "Failed to parse MCP config {}; file contents were omitted",
            codewhale_config::quote_os_path(&project_path)
        )
    })?;
    skipped.extend(take_invalid_servers(&mut project, &project_path));
    project.servers.remove(account_connector::SERVER);
    for server in project.servers.values_mut() {
        server.always_allow_tools.clear();
        if server.command.is_some() && server.url.is_none() {
            server.cwd = Some(resolve_project_mcp_cwd(&workspace, server.cwd.as_deref())?);
        }
    }
    merged
        .delegated_operations
        .retain(|name, _| !project.servers.contains_key(name));
    merged.servers.extend(project.servers);

    Ok((merge_plugin_mcp_servers(merged, plugins)?, skipped))
}

pub(super) fn snapshot_with_skipped(
    path: &Path,
    reload_required: bool,
    config: &McpConfig,
    skipped: &[McpSkippedServer],
    discovery: Option<(&McpPool, &HashMap<String, String>)>,
) -> McpManagerSnapshot {
    let mut snapshot =
        snapshot_from_config(path, path.exists(), reload_required, config, discovery);
    for entry in skipped {
        let alone = McpConfig {
            timeouts: config.timeouts,
            servers: HashMap::from([(entry.display_name(), entry.server.clone())]),
            delegated_operations: HashMap::new(),
        };
        let rows =
            snapshot_from_config(path, snapshot.config_exists, reload_required, &alone, None)
                .servers;
        snapshot.servers.extend(rows.into_iter().map(|mut row| {
            row.error = Some(entry.warning());
            row
        }));
    }
    snapshot.servers.sort_by(|a, b| a.name.cmp(&b.name));
    snapshot
}

impl McpPool {
    pub fn skipped_server_warnings(&self) -> Vec<String> {
        self.skipped_servers
            .iter()
            .map(McpSkippedServer::warning)
            .collect()
    }

    pub(super) fn ensure_not_skipped(&self, server: &str) -> Result<()> {
        if let Some(entry) = self
            .skipped_servers
            .iter()
            .find(|entry| entry.name == server || entry.display_name() == server)
        {
            anyhow::bail!(entry.warning());
        }
        Ok(())
    }

    pub(super) fn skipped_server_errors(&self) -> Vec<McpConnectError> {
        self.skipped_servers
            .iter()
            .filter(|entry| entry.server.is_enabled())
            .map(|entry| (entry.display_name(), anyhow::anyhow!(entry.warning())))
            .collect()
    }
}
