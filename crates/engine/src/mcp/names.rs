use anyhow::Result;

use super::McpConfig;

#[must_use]
pub fn mcp_name_is_command_safe(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

pub const MAX_MCP_NAME_BYTES: usize = 128;

#[must_use]
pub fn is_safe_mcp_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= MAX_MCP_NAME_BYTES
        && (first.is_ascii_alphanumeric() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

pub(crate) fn mcp_server_name_is_valid(name: &str, reviewed_plugin: bool) -> bool {
    is_safe_mcp_name(name) && (reviewed_plugin || !name.starts_with("plugin-"))
}

pub(super) fn shown_mcp_name(name: &str) -> String {
    let mut shown: String = name.chars().take(MAX_MCP_NAME_BYTES).collect();
    if shown.len() < name.len() {
        shown.push_str("...");
    }
    format!("{shown:?}")
}

pub(super) fn mcp_server_name_rule() -> String {
    format!(
        "use 1-{MAX_MCP_NAME_BYTES} ASCII letters, digits, '.', '_' or '-', start with a letter, digit or '_', and do not use the reserved 'plugin-' prefix"
    )
}

pub(super) fn ensure_server_name(name: &str, reviewed_plugin: bool) -> Result<()> {
    anyhow::ensure!(
        mcp_server_name_is_valid(name, reviewed_plugin),
        "Invalid MCP server name {}: {}",
        shown_mcp_name(name),
        mcp_server_name_rule()
    );
    Ok(())
}

pub(super) fn ensure_added_server_names(
    config: &McpConfig,
    before: &serde_json::Value,
) -> Result<()> {
    let existing = before.get("servers");
    for (name, server) in &config.servers {
        if existing.and_then(|servers| servers.get(name)).is_none() {
            ensure_server_name(name, server.reviewed_plugin.is_some())?;
        }
    }
    Ok(())
}

/// Split a qualified plugin server key back into `(plugin, server)`.
///
/// The length prefix written by [`qualified_plugin_server_name`] exists so
/// this split is unambiguous even when a plugin or server name contains `-`.
/// Display surfaces use it to show `codewhale-account-plugins/codewhale-plugins`
/// instead of the wire key `plugin-25-codewhale-account-plugins-codewhale-plugins`,
/// which reads as noise in a list and tells a person nothing.
#[must_use]
pub fn split_qualified_plugin_server_name(qualified: &str) -> Option<(&str, &str)> {
    let rest = qualified.strip_prefix("plugin-")?;
    let (len, rest) = rest.split_once('-')?;
    let len: usize = len.parse().ok()?;
    if !rest.is_char_boundary(len) {
        return None;
    }
    let (plugin, server) = rest.split_at(len);
    Some((plugin, server.strip_prefix('-')?))
}

pub fn qualified_plugin_server_name(plugin_name: &str, server_name: &str) -> String {
    format!("plugin-{}-{plugin_name}-{server_name}", plugin_name.len())
}

#[cfg(test)]
mod tests {
    use super::{qualified_plugin_server_name, split_qualified_plugin_server_name};

    /// The wire key round-trips even when both halves contain `-`, which is
    /// what the length prefix is for. The Extensions panel relies on this to
    /// show `plugin/server` instead of `plugin-25-plugin-server`.
    #[test]
    fn a_qualified_plugin_server_name_round_trips_through_its_split() {
        for (plugin, server) in [
            ("codewhale-account-plugins", "codewhale-plugins"),
            ("kimi-datasource", "data"),
            ("a", "b"),
            ("dash-heavy-name-here", "server-with-dashes"),
        ] {
            let qualified = qualified_plugin_server_name(plugin, server);
            assert_eq!(
                split_qualified_plugin_server_name(&qualified),
                Some((plugin, server)),
                "round trip failed for {qualified}"
            );
        }
    }

    #[test]
    fn a_name_that_is_not_a_plugin_key_does_not_split() {
        for plain in [
            "aws",
            "github",
            "plugin-",
            "plugin-x-a-b",
            "plugin-99-short",
        ] {
            assert_eq!(split_qualified_plugin_server_name(plain), None, "{plain}");
        }
    }
}
