use super::{McpServerConfigExt, qualified_plugin_server_name, split_qualified_plugin_server_name};
use codewhale_mcp::config::McpServerConfig;
use codewhale_runtime::credentials::AuthContext;

#[derive(Debug, serde::Serialize)]
pub struct PluginBearerReview {
    pub binding: String,
    pub plugin_id: String,
    pub content_hash: String,
    pub capability_hash: String,
    pub state_generation: u64,
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease: Option<String>,
    #[serde(skip)]
    pub(crate) owner: uuid::Uuid,
}

pub(super) fn binding(
    context: &dyn AuthContext,
    server: &str,
    entry: &McpServerConfig,
) -> Option<String> {
    identity(context, server, entry).map(|(binding, _)| binding)
}

fn desktop_target(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|target| match target.scheme() {
        "https" => true,
        "http" => matches!(target.host_str(), Some("127.0.0.1" | "[::1]")),
        _ => false,
    })
}

fn identity(
    context: &dyn AuthContext,
    server: &str,
    entry: &McpServerConfig,
) -> Option<(String, uuid::Uuid)> {
    let source = entry.reviewed_plugin_source()?;
    let authority = &source.authority;
    let env = entry.bearer_token_env_var.as_deref()?;
    let url = entry.url.as_deref()?;
    let (plugin, name) = split_qualified_plugin_server_name(server)?;
    if plugin != authority.plugin_name
        || name.is_empty()
        || qualified_plugin_server_name(plugin, name) != server
        || !authority.plugin_id.as_str().starts_with("user/")
        || !entry.is_enabled()
        || entry.runtime_added
        || entry.command.is_some()
        || entry.transport.is_some()
        || !entry.env.is_empty()
        || !entry.env_headers.is_empty()
        || !entry.headers.is_empty()
        || entry.oauth.is_some()
        || entry.oauth_resource.is_some()
        || !entry.scopes.is_empty()
        || source.native_mcp.is_some()
        || env.trim().is_empty()
        || source.host_environment.get_os(env.as_ref()).is_some()
        || url.contains('$')
    {
        return None;
    }
    source.validate_remote_endpoint(server, url).ok()?;
    if !desktop_target(url) {
        return None;
    }
    let owner = context.plugin_mcp_owner(&authority.workspace)?;
    let bytes = serde_json::to_vec(&(
        "codewhale-plugin-bearer-v1",
        owner,
        authority,
        &authority.managed_policy_source,
        server,
        url,
        env,
    ))
    .ok()?;
    Some((codewhale_runtime::hashing::sha256_hex(bytes), owner))
}

pub fn review(
    context: &dyn AuthContext,
    server: &str,
    entry: &McpServerConfig,
) -> Option<PluginBearerReview> {
    let (binding, owner) = identity(context, server, entry)?;
    let source = entry.reviewed_plugin_source()?;
    source.validate_before_use(server, "authorize").ok()?;
    let authority = &source.authority;
    let lease = context.plugin_mcp_lease(server, &binding);
    Some(PluginBearerReview {
        binding,
        plugin_id: authority.plugin_id.as_str().to_owned(),
        content_hash: authority.content_hash.clone(),
        capability_hash: authority.capability_hash.clone(),
        state_generation: authority.state_generation,
        active: lease.is_some(),
        lease,
        owner,
    })
}

#[cfg(test)]
mod tests {
    use super::desktop_target;

    #[test]
    fn temporary_bearer_matches_desktop_http_targets() {
        assert!(desktop_target("https://example.invalid/mcp"));
        assert!(desktop_target("http://127.0.0.1:8000/mcp"));
        assert!(desktop_target("http://[::1]:8000/mcp"));
        assert!(!desktop_target("http://localhost/mcp"));
        assert!(!desktop_target("http://127.0.0.2/mcp"));
        assert!(!desktop_target("http://example.invalid/mcp"));
    }
}
