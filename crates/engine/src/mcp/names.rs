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
    is_safe_mcp_name(name)
        && !name.starts_with("codewhale-account_")
        && (reviewed_plugin || !name.starts_with("plugin-"))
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
        "use 1-{MAX_MCP_NAME_BYTES} ASCII letters, digits, '.', '_' or '-', start with a letter, digit or '_', and do not use the reserved 'plugin-' or 'codewhale-account_' prefix"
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
            super::account_connector::refuse_new_entry(name, server)?;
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

pub(crate) fn instruction_summary(text: &str) -> Option<&str> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next()?;
    if first != "---" {
        return Some(first);
    }
    for line in lines.by_ref() {
        if line == "---" {
            break;
        }
        if let Some(summary) = line
            .strip_prefix("description:")
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            return Some(summary);
        }
    }
    lines.find(|line| !line.starts_with('#') && *line != "---")
}

pub fn model_server_label(server: &str) -> std::borrow::Cow<'_, str> {
    match split_qualified_plugin_server_name(server) {
        Some((super::COMPUTER_USE_PLUGIN_NAME, "computer")) => "Computer Use".into(),
        Some((plugin, name)) => format!("{plugin}/{name}").into(),
        None => server.into(),
    }
}

pub(crate) fn computer_use_prefix() -> &'static str {
    static PREFIX: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PREFIX.get_or_init(|| {
        let server = qualified_plugin_server_name(super::COMPUTER_USE_PLUGIN_NAME, "computer");
        super::McpPool::mcp_model_tool_name(&server, "")
    })
}

fn valid_operation(op: &&str) -> bool {
    !op.is_empty() && op.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub fn computer_use_operation(name: &str) -> Option<&str> {
    name.strip_prefix(computer_use_prefix())
        .filter(valid_operation)
}

const COMPUTER_USE_WIRE: &str = "computer_use-";
const ACCOUNT_WIRE: &str = "acct-mcp-";

fn account_prefix() -> &'static str {
    static PREFIX: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PREFIX.get_or_init(|| {
        let server = qualified_plugin_server_name("codewhale-account-plugins", "codewhale-plugins");
        super::McpPool::mcp_model_tool_name(&server, "")
    })
}

pub(crate) fn provider_alias(name: &str) -> Option<String> {
    if let Some(op) = computer_use_operation(name) {
        return Some(format!("{COMPUTER_USE_WIRE}{op}"));
    }
    let op = name
        .strip_prefix(account_prefix())
        .filter(|op| is_safe_mcp_name(op))?;
    let encoded = crate::client::wire::encode_delimited_tool_name(op);
    Some(format!("{ACCOUNT_WIRE}{encoded}"))
}

fn resolve_computer_use_alias(name: &str) -> Option<String> {
    name.strip_prefix(COMPUTER_USE_WIRE)
        .filter(valid_operation)
        .map(|op| format!("{}{op}", computer_use_prefix()))
}

fn resolve_account_alias(name: &str) -> Option<String> {
    let suffix = name.strip_prefix(ACCOUNT_WIRE)?;
    let op = crate::client::wire::decode_delimited_tool_name(suffix);
    (is_safe_mcp_name(&op)
        && crate::client::wire::encode_delimited_tool_name(&op).eq_ignore_ascii_case(suffix))
    .then(|| format!("{}{op}", account_prefix()))
}

pub(crate) fn resolve_provider_alias(name: &str) -> Option<String> {
    resolve_computer_use_alias(name).or_else(|| resolve_account_alias(name))
}

/// A double hyphen in a program is literal. A provider uses it to encode
/// one hyphen. Pick the same server before and after its tools are loaded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SearchNames {
    Provider,
    Program,
}

pub(crate) fn exact_mcp_query(surface: SearchNames, query: &str, regex: bool) -> Option<String> {
    let term = query.trim();
    if !term.contains('-') {
        return None;
    }
    let name = if regex {
        term.strip_prefix('^')?
            .strip_suffix('$')?
            .replace(r"\-", "-")
    } else {
        term.to_owned()
    };
    if name.starts_with(ACCOUNT_WIRE) {
        return resolve_account_alias(&name);
    }
    // At least one byte on each side of a possible separator. A server
    // prefix on its own is a keyword search. Names can begin with '_'.
    let (_, operation) = name.strip_prefix("mcp_")?.get(1..)?.split_once('_')?;
    if operation.is_empty() || !valid_wire_name(&name) {
        return None;
    }
    if surface == SearchNames::Program {
        return Some(name);
    }
    let canonical = crate::client::wire::from_api_tool_name(&name);
    (canonical != name
        && crate::client::wire::encode_delimited_tool_name(&canonical).eq_ignore_ascii_case(&name))
    .then_some(canonical)
}

fn valid_wire_name(name: &str) -> bool {
    name.bytes()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
}

pub(crate) fn computer_use_query(query: &str) -> bool {
    matches!(
        query.trim().to_ascii_lowercase().as_str(),
        "cu" | "computer use" | "computer_use" | "computer-use"
    )
}

pub(crate) fn computer_use_search(query: &str, regex: bool) -> bool {
    let query = query.trim().to_ascii_lowercase();
    if !regex {
        return computer_use_query(&query) || resolve_computer_use_alias(&query).is_some();
    }
    query
        .strip_prefix('^')
        .and_then(|q| q.strip_suffix('$'))
        .and_then(|name| resolve_computer_use_alias(&name.replace(r"\-", "-")))
        .is_some()
}

pub(crate) fn computer_use_rank(op: &str) -> usize {
    let preferred = [
        "request_access",
        "list_apps",
        "get_app_state",
        "browser",
        "click",
    ];
    preferred
        .iter()
        .position(|name| *name == op)
        .unwrap_or(preferred.len())
}

pub(crate) fn program_alias_conflicts<'a>(
    op: &str,
    mut names: impl Iterator<Item = &'a str>,
) -> bool {
    let alternatives = [
        format!("mcp_computer_use_{op}"),
        format!("computer_use_{op}"),
        format!("computer_use.{op}"),
    ];
    names.any(|name| {
        alternatives
            .iter()
            .any(|other| other.eq_ignore_ascii_case(name))
    })
}

pub(crate) fn program_name_in<'a, 'b>(
    name: &'a str,
    names: impl Iterator<Item = &'b str>,
) -> std::borrow::Cow<'a, str> {
    if computer_use_operation(name).is_some_and(|op| program_alias_conflicts(op, names)) {
        return name.into();
    }
    program_name(name)
}

pub(crate) fn program_name(name: &str) -> std::borrow::Cow<'_, str> {
    match computer_use_operation(name) {
        Some(op) => format!("computer_use.{op}").into(),
        None => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{qualified_plugin_server_name, split_qualified_plugin_server_name};

    #[test]
    fn account_mcp_tools_keep_their_connection_and_round_trip_on_the_wire() {
        use crate::client::wire::{
            encode_delimited_tool_name, from_api_tool_name, to_api_tool_name,
        };
        let mut names = std::collections::HashSet::new();
        for (op, offered) in [
            (
                "aws-knowledge-work__aws___get_regional_availability",
                "acct-mcp-aws--knowledge--work__aws___get_regional_availability",
            ),
            ("walk-open__whoami", "acct-mcp-walk--open__whoami"),
            ("walk-token__whoami", "acct-mcp-walk--token__whoami"),
            (
                "walk-token-alt__whoami",
                "acct-mcp-walk--token--alt__whoami",
            ),
            ("walk--token__whoami", "acct-mcp-walk----token__whoami"),
            ("walk.token__whoami", "acct-mcp-walk-x00002E-token__whoami"),
            (
                "walk-x00002E-token__whoami",
                "acct-mcp-walk--x00002E--token__whoami",
            ),
            ("_x00002E__a", "acct-mcp-_x00002E__a"),
        ] {
            let canonical =
                format!("mcp_plugin-25-codewhale-account-plugins-codewhale-plugins_{op}");
            let legacy = encode_delimited_tool_name(&canonical);
            assert!(legacy.len() > 64);
            assert_eq!(to_api_tool_name(&canonical), offered);
            assert!(offered.len() <= 64);
            assert!(names.insert(offered));
            assert_eq!(from_api_tool_name(offered), canonical);
            assert_eq!(from_api_tool_name(&legacy), canonical);
            assert_ne!(to_api_tool_name(offered), offered);
            assert_eq!(from_api_tool_name(&to_api_tool_name(offered)), offered);
            assert_eq!(super::program_name(&canonical), canonical.as_str());
        }
    }

    #[test]
    fn account_mcp_aliases_are_scoped_and_still_obey_provider_limits() {
        use crate::client::wire::{to_api_tool_name, tool_name_exceeds_limit};
        let full = format!("{}{}", super::account_prefix(), "x".repeat(55));
        assert_eq!(to_api_tool_name(&full).len(), 64);
        assert!(!tool_name_exceeds_limit(&full, 64));
        assert!(tool_name_exceeds_limit(&format!("{full}x"), 64));
        for name in [
            "mcp_account_walk-open__whoami",
            "mcp_plugin-25-codewhale-account-plugins-other_walk-open__whoami",
            "mcp_plugin-24-codewhale-account-plugins-codewhale-plugins_walk-open__whoami",
            "mcp_plugin-25-codewhale-account-plugins-codewhale-plugins_",
        ] {
            assert!(super::provider_alias(name).is_none());
        }
        for name in [
            "acct-mcp-",
            "acct-mcp-walk-open__whoami",
            "acct-mcp-.invalid",
            "acct-mcp-invalid.op",
            "acct-mcp-a-x00002D-b",
            "acct-mcp-a-x00002F-b",
            "acct-mcp-a-x00002E",
            "acct-mcp-a b",
        ] {
            assert!(super::resolve_provider_alias(name).is_none(), "{name}");
        }
    }

    #[test]
    fn account_mcp_search_preserves_runtime_names_and_the_computer_use_namespace() {
        use super::{SearchNames, computer_use_search, exact_mcp_query};
        let canonical = format!("{}walk-open__whoami", super::account_prefix());
        for (query, regex) in [
            ("acct-mcp-walk--open__whoami", false),
            ("^acct-mcp-walk--open__whoami$", true),
            (r"^acct\-mcp\-walk\-\-open__whoami$", true),
        ] {
            assert_eq!(
                exact_mcp_query(SearchNames::Provider, query, regex).as_ref(),
                Some(&canonical)
            );
            assert!(!computer_use_search(query, regex));
            assert_eq!(
                exact_mcp_query(SearchNames::Program, query, regex).as_ref(),
                Some(&canonical)
            );
        }
        let legacy = crate::client::wire::encode_delimited_tool_name(&canonical);
        assert_eq!(
            exact_mcp_query(SearchNames::Provider, &legacy, false).as_ref(),
            Some(&canonical)
        );
        assert_eq!(
            exact_mcp_query(SearchNames::Program, &legacy, false),
            Some(legacy)
        );
        assert!(exact_mcp_query(SearchNames::Provider, "^acct-mcp-.*$", true).is_none());
        assert!(
            exact_mcp_query(
                SearchNames::Provider,
                r"^account\-mcp\-walk\-\-open__whoami$",
                true
            )
            .is_none()
        );
        assert!(computer_use_search("computer_use-click", false));
    }

    #[tokio::test]
    async fn computer_use_batch_instructions_use_the_offered_program_name() {
        use crate::mcp::{McpBackend, McpConfig, McpPool};
        let server = qualified_plugin_server_name("computer-use", "computer");
        let mut pool = McpPool::new(McpConfig::default()).with_backend(McpBackend::Rust);
        pool.insert_test_connection(&server, &["run_actions", "click"], None);
        pool.connections.get_mut(&server).unwrap().tools[0].input_schema = serde_json::json!({
            "required":["steps"],"properties":{"steps":{"type":"array","maxItems":5,
                "items":{"required":["tool"],"properties":{"tool":{"type":"string","enum":["click"]},
                    "arguments":{"type":"object"}}}}}
        });
        let name = McpPool::mcp_model_tool_name(&server, "run_actions");
        assert!(!pool.resolved_tool_servers().contains_key(&name));
        let routes = McpPool::resolve_tool_server_map(
            ["run_actions", "click"]
                .into_iter()
                .map(|op| (server.as_str(), op)),
        );
        let (instructions, members) =
            pool.model_server_instructions_for(|_| true, Some(&name), &routes);
        assert_eq!(members, ["click"]);
        assert!(
            instructions[0]
                .1
                .contains(r#"batch={tool:"computer_use.run_actions""#)
        );
        assert!(!instructions[0].1.contains(&name));
    }

    #[test]
    fn computer_use_labels_and_descriptions_are_readable_without_changing_routing() {
        let server = qualified_plugin_server_name("computer-use", "computer");
        let label = super::model_server_label(&server);
        assert_eq!(label, "Computer Use");
        assert_eq!(super::model_server_label("manual"), "manual");
        assert_eq!(
            super::instruction_summary(
                "---\nname: computer-use\ndescription: Control apps.\n---\n# Computer Use"
            ),
            Some("Control apps.")
        );
        assert_eq!(
            super::instruction_summary("First line\nsecond line"),
            Some("First line")
        );
        assert_eq!(
            super::computer_use_operation("mcp_computer_use_request_access"),
            None
        );
    }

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
