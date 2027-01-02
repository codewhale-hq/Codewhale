use super::*;
use crate::mcp::{
    ReviewedPluginMcpSource, mcp_server_name_is_valid, qualified_plugin_server_name,
    split_qualified_plugin_server_name,
};
use std::borrow::Cow;

pub(super) fn eligible(server: &McpServerConfig) -> bool {
    let Some(source) = server.reviewed_plugin_source() else {
        return server.reviewed_plugin.is_none();
    };
    let Some(url) = server.url.as_deref() else {
        return false;
    };
    server.is_enabled()
        && !server.runtime_added
        && !server.allow_private_network
        && server.command.is_none()
        && server.args.is_empty()
        && server.cwd.is_none()
        && server.env.is_empty()
        && server.headers.is_empty()
        && server.env_headers.is_empty()
        && server.bearer_token_env_var.is_none()
        && server.scopes.is_empty()
        && server.oauth.is_none()
        && server.oauth_resource.is_none()
        && source.native_mcp.is_none()
        && !url.contains('$')
        && source
            .validate_remote_endpoint(source.plugin_name(), url)
            .is_ok()
}

fn qualified(source: &ReviewedPluginMcpSource, name: &str) -> bool {
    mcp_server_name_is_valid(name, true)
        && split_qualified_plugin_server_name(name).is_some_and(|(plugin, local)| {
            plugin == source.plugin_name()
                && !local.is_empty()
                && qualified_plugin_server_name(plugin, local) == name
        })
}

pub(super) fn accepts(name: &str, server: &McpServerConfig) -> bool {
    eligible(server)
        && server
            .reviewed_plugin_source()
            .is_none_or(|source| qualified(source, name))
}

pub(super) fn check_login(name: &str, server: &McpServerConfig) -> Result<()> {
    if server.reviewed_plugin.is_some() {
        anyhow::ensure!(
            accepts(name, server) && server_supports_oauth_login(server),
            "OAuth is disabled for plugin-contributed MCP servers without a reviewed URL and host-owned authentication"
        );
        storage_name(name, server)?;
    }
    Ok(())
}

pub(super) fn storage_name<'a>(name: &'a str, server: &McpServerConfig) -> Result<Cow<'a, str>> {
    anyhow::ensure!(
        accepts(name, server),
        "OAuth storage is disabled for this plugin-contributed MCP server"
    );
    credential_name(
        name,
        server.url.as_deref().context("MCP OAuth URL absent")?,
        server.reviewed_plugin_source(),
    )
}

pub(super) fn credential_name<'a>(
    name: &'a str,
    url: &str,
    source: Option<&ReviewedPluginMcpSource>,
) -> Result<Cow<'a, str>> {
    let Some(source) = source else {
        anyhow::ensure!(
            !name.starts_with("plugin-oauth:"),
            "Reserved MCP OAuth name"
        );
        return Ok(Cow::Borrowed(name));
    };
    anyhow::ensure!(
        qualified(source, name),
        "MCP plugin server identity changed"
    );
    source.validate_remote_endpoint(name, url)?;
    source.validate_before_use(name, "authorize")?;
    let authority = &source.authority;
    let bytes = serde_json::to_vec(&(
        "codewhale-plugin-oauth-v1",
        authority,
        &authority.managed_policy_source,
        name,
        url,
    ))?;
    let digest = codewhale_runtime::hashing::sha256_hex(bytes);
    Ok(Cow::Owned(format!("plugin-oauth:{digest}")))
}
