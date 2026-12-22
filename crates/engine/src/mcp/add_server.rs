use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;

use super::{McpServerConfig, mutate_config, validate_mcp_transport};

pub fn add_new_server_config(path: &Path, name: &str, server: &McpServerConfig) -> Result<()> {
    mutate_config(path, None, |cfg| {
        if cfg.servers.contains_key(name) {
            anyhow::bail!(
                "MCP server '{name}' already exists. Edit its entry in the MCP config file to change it, or choose a different name."
            );
        }
        cfg.servers.insert(name.to_string(), server.clone());
        Ok(())
    })
    .map(|_| ())
}

pub fn add_server_config(
    path: &Path,
    name: String,
    command: Option<String>,
    url: Option<String>,
    args: Vec<String>,
    transport: Option<String>,
) -> Result<()> {
    if command.is_none() && url.is_none() {
        anyhow::bail!("Provide either a command or URL for MCP server '{name}'.");
    }
    validate_mcp_transport(transport.as_deref())?;
    let server = McpServerConfig {
        command,
        args,
        env: HashMap::new(),
        cwd: None,
        url,
        transport,
        connect_timeout: None,
        execute_timeout: None,
        read_timeout: None,
        disabled: false,
        enabled: true,
        required: false,
        lazy: false,
        enabled_tools: Vec::new(),
        disabled_tools: Vec::new(),
        always_allow_tools: Vec::new(),
        headers: HashMap::new(),
        env_headers: HashMap::new(),
        bearer_token_env_var: None,
        scopes: Vec::new(),
        oauth: None,
        oauth_resource: None,
        reviewed_plugin: None,
        runtime_added: false,
        allow_private_network: false,
    };
    add_new_server_config(path, &name, &server)
}
