use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::{Map, Value};

use super::components;
use super::connectors::{Connectors, Dialect};
use super::hooks;
use super::metadata::{NameRule, report_unknown_fields, take_metadata};
use super::settings::{read_settings, report_settings};
use super::{Bundle, ImportNote, ImportedPlugin, is_empty_value, parse_manifest_object, quoted};
use crate::agent_plugin::{
    CODEWHALE_NAMESPACE, CodewhalePluginExtension, KIMI_PLUGIN_JSON_NAME,
    LEGACY_METADATA_MANIFESTS, MCP_JSON_NAME, PLUGIN_JSON_NAME,
};
use crate::manifest::{
    CURRENT_SCHEMA_VERSION, PluginCapabilities, PluginManifest, PluginMeta, PluginPathSpec,
    PluginWhen,
};
use codewhale_mcp::config::McpServerConfig;

const CLAUDE_MANIFEST: &str = LEGACY_METADATA_MANIFESTS[0];
const GITHUB_MANIFEST: &str = LEGACY_METADATA_MANIFESTS[2];
const CODEX_MANIFEST: &str = LEGACY_METADATA_MANIFESTS[3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrimaryKind {
    Codewhale,
    AgentPlugins,
    Kimi,
    Unmarked,
}

struct ReadManifest {
    manifest: PluginManifest,
    kind: PrimaryKind,
}

pub(crate) fn read_agent_plugin(text: &str, root: &Path) -> Result<ImportedPlugin, String> {
    let mut bundle = Bundle::new(root);
    let primary = parse_manifest_object(text, PLUGIN_JSON_NAME).and_then(|fields| {
        if names_agent_plugin_schema(&fields) {
            agent_plugin(&mut bundle, fields)
        } else {
            claude_plugin(&mut bundle, fields, PLUGIN_JSON_NAME).map(|manifest| ReadManifest {
                manifest,
                kind: PrimaryKind::Unmarked,
            })
        }
    });
    combine(bundle, primary, PLUGIN_JSON_NAME)
}

pub(crate) fn read_claude_plugin(
    text: &str,
    root: &Path,
    location: &str,
) -> Result<ImportedPlugin, String> {
    let mut bundle = Bundle::new(root);
    let fields = parse_manifest_object(text, location)?;
    let manifest = claude_plugin(&mut bundle, fields, location)?;
    Ok(bundle.finish(manifest))
}

pub(crate) fn read_kimi_plugin(text: &str, root: &Path) -> Result<ImportedPlugin, String> {
    let mut bundle = Bundle::new(root);
    let primary = parse_manifest_object(text, KIMI_PLUGIN_JSON_NAME)
        .and_then(|fields| kimi_plugin(&mut bundle, fields))
        .map(|manifest| ReadManifest {
            manifest,
            kind: PrimaryKind::Kimi,
        });
    combine(bundle, primary, KIMI_PLUGIN_JSON_NAME)
}

fn names_agent_plugin_schema(fields: &Map<String, Value>) -> bool {
    fields
        .get("$schema")
        .and_then(Value::as_str)
        .is_some_and(|schema| !schema.trim().is_empty() && !schema.contains("claude"))
}

fn combine(
    mut bundle: Bundle<'_>,
    primary: Result<ReadManifest, String>,
    primary_label: &str,
) -> Result<ImportedPlugin, String> {
    let second = LEGACY_METADATA_MANIFESTS
        .into_iter()
        .find(|location| bundle.root.join(location).is_file());
    let Some(location) = second else {
        let primary = primary?;
        match primary.kind {
            PrimaryKind::AgentPlugins => components::report_undeclared_folders(&mut bundle),
            PrimaryKind::Unmarked
                if is_bare(&primary.manifest)
                    && !bundle.notes.iter().any(ImportNote::is_left_out) =>
            {
                return Err(format!(
                    "{primary_label} names no `$schema` and no part that Codewhale can use, so it does not look like a plugin manifest"
                ));
            }
            _ => {}
        }
        return Ok(bundle.finish(primary.manifest));
    };
    let primary = match primary {
        Ok(primary) if primary.kind == PrimaryKind::Codewhale => {
            return Ok(bundle.finish(primary.manifest));
        }
        primary => primary,
    };
    let read_second = |bundle: &mut Bundle<'_>| match bundle.read_json(location) {
        Ok(Some(Value::Object(fields))) => claude_plugin(bundle, fields, location),
        Ok(_) => Err(format!("{location} must be a JSON object")),
        Err(error) => Err(format!("{location} cannot be read: {error}")),
    };
    match primary {
        Ok(mut primary) => {
            let mut connectors = Connectors::from_manifest(
                primary.manifest.mcp_servers.take(),
                connectors_file(primary_label),
            );
            match read_second(&mut bundle) {
                Ok(second) => {
                    merge(
                        &mut bundle,
                        &mut primary.manifest,
                        second,
                        &mut connectors,
                        location,
                    );
                }
                Err(error) => bundle.leave_out(
                    format!("`{location}`"),
                    format!("only `{primary_label}` was used, because {error}"),
                ),
            }
            primary.manifest.mcp_servers = connectors.into_servers();
            adopt_connector_hosts(&mut primary.manifest);
            Ok(bundle.finish(primary.manifest))
        }
        Err(primary_error) => {
            bundle.notes.clear();
            bundle.hooks.clear();
            bundle.settings.clear();
            bundle.is_foreign = true;
            let manifest =
                read_second(&mut bundle).map_err(|error| format!("{primary_error}; {error}"))?;
            bundle.notice(
                format!("`{primary_label}`"),
                format!("`{location}` was used instead, because {primary_error}"),
            );
            Ok(bundle.finish(manifest))
        }
    }
}

fn connectors_file(primary_label: &str) -> &'static str {
    if primary_label == KIMI_PLUGIN_JSON_NAME {
        KIMI_PLUGIN_JSON_NAME
    } else {
        MCP_JSON_NAME
    }
}

fn is_bare(manifest: &PluginManifest) -> bool {
    manifest.skills.is_none()
        && manifest.commands.is_none()
        && manifest.agents.is_none()
        && manifest.hooks.is_none()
        && manifest.lsp.is_none()
        && manifest.native.is_none()
        && manifest.mcp_servers.is_none()
        && manifest.providers.is_empty()
}

fn merge(
    bundle: &mut Bundle<'_>,
    primary: &mut PluginManifest,
    second: PluginManifest,
    connectors: &mut Connectors,
    location: &str,
) {
    merge_paths(&mut primary.skills, second.skills);
    merge_paths(&mut primary.commands, second.commands);
    merge_paths(&mut primary.agents, second.agents);
    for (name, server) in second
        .mcp_servers
        .into_iter()
        .flatten()
        .collect::<BTreeMap<_, _>>()
    {
        connectors.add_from_second_manifest(bundle, name, server, location);
    }
}

fn merge_paths(primary: &mut Option<PluginPathSpec>, second: Option<PluginPathSpec>) {
    let Some(second) = second else {
        return;
    };
    let mut paths = primary
        .take()
        .into_iter()
        .chain([second])
        .flat_map(|spec| spec.path.into_iter().chain(spec.paths))
        .collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    *primary = components::path_spec(paths);
}

fn adopt_connector_hosts(manifest: &mut PluginManifest) {
    manifest.capabilities.network_hosts = connector_hosts(manifest.mcp_servers.as_ref());
}

fn connector_hosts(servers: Option<&HashMap<String, McpServerConfig>>) -> Vec<String> {
    servers
        .into_iter()
        .flat_map(HashMap::values)
        .filter_map(|server| server.url.as_deref())
        .filter_map(|url| reqwest::Url::parse(url).ok())
        .filter_map(|url| url.host_str().map(str::to_ascii_lowercase))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn declarative_manifest(plugin: PluginMeta) -> PluginManifest {
    PluginManifest {
        schema_version: CURRENT_SCHEMA_VERSION,
        plugin,
        skills: None,
        commands: None,
        agents: None,
        hooks: None,
        lsp: None,
        native: None,
        mcp_servers: None,
        capabilities: PluginCapabilities::default(),
        providers: BTreeMap::new(),
        when: None,
    }
}

fn agent_plugin(
    bundle: &mut Bundle<'_>,
    mut fields: Map<String, Value>,
) -> Result<ReadManifest, String> {
    let extension = match fields.remove("extensions") {
        Some(Value::Object(mut extensions)) => extensions
            .remove(CODEWHALE_NAMESPACE)
            .map(|value| {
                serde_json::from_value::<CodewhalePluginExtension>(value).map_err(|error| {
                    format!("plugin.json extensions[\"{CODEWHALE_NAMESPACE}\"] is invalid: {error}")
                })
            })
            .transpose()?,
        _ => None,
    };
    if let Some(name) = fields.get("name").and_then(Value::as_str)
        && !crate::agent_plugin::is_standard_plugin_name(name)
    {
        return Err(format!(
            "plugin.json name `{name}` breaks the Agent Plugins name rule (lowercase letters, digits, and single hyphens or dots between them)"
        ));
    }
    let metadata = take_metadata(bundle, &mut fields, PLUGIN_JSON_NAME, NameRule::Standard)?;
    let mut manifest = declarative_manifest(metadata);
    let kind = if extension.is_some() {
        PrimaryKind::Codewhale
    } else {
        PrimaryKind::AgentPlugins
    };
    bundle.is_foreign = extension.is_none();
    let declared_capabilities = extension
        .as_ref()
        .is_some_and(|extension| extension.capabilities.is_some());
    if let Some(extension) = extension {
        manifest.plugin.display_name = extension
            .display_name
            .or(manifest.plugin.display_name.take());
        manifest.plugin.icon = extension.icon.or(manifest.plugin.icon.take());
        manifest.skills = extension.skills;
        manifest.commands = extension.commands;
        manifest.agents = extension.agents;
        manifest.hooks = extension.hooks;
        manifest.lsp = extension.lsp;
        manifest.native = extension.native;
        manifest.providers = extension.providers;
        manifest.capabilities = extension.capabilities.unwrap_or_default();
        manifest.when = extension.when;
    }
    if manifest.skills.is_none() && bundle.root.join("skills").is_dir() {
        manifest.skills = components::path_spec(vec!["skills".to_string()]);
    }
    let mut connectors = Connectors::default();
    let left_out_hosts = connectors.add_file(bundle, MCP_JSON_NAME, Dialect::AgentPlugins);
    manifest.mcp_servers = connectors.into_servers();
    if declared_capabilities {
        let kept = connector_hosts(manifest.mcp_servers.as_ref());
        manifest
            .capabilities
            .network_hosts
            .retain(|host| kept.contains(host) || !left_out_hosts.contains(host));
    } else {
        adopt_connector_hosts(&mut manifest);
    }
    report_unknown_fields(bundle, &fields);
    Ok(ReadManifest { manifest, kind })
}

fn claude_plugin(
    bundle: &mut Bundle<'_>,
    mut fields: Map<String, Value>,
    location: &str,
) -> Result<PluginManifest, String> {
    let is_codex = location == CODEX_MANIFEST;
    if is_codex {
        read_codex_fields(bundle, &mut fields);
    }
    let dialect = if is_codex {
        Dialect::Codex
    } else {
        Dialect::Claude
    };
    let metadata = take_metadata(bundle, &mut fields, location, NameRule::Standard)?;
    let mut manifest = declarative_manifest(metadata);
    manifest.skills = components::skills(bundle, fields.remove("skills"), true);
    manifest.commands = components::commands(bundle, fields.remove("commands"));
    manifest.agents = components::agents(bundle, fields.remove("agents"));

    let plugin_name = manifest.plugin.name.clone();
    read_settings(bundle, &plugin_name, &mut fields);
    let mut connectors = Connectors::default();
    connectors.add_file(bundle, ".mcp.json", dialect);
    if location == GITHUB_MANIFEST {
        connectors.add_file(bundle, ".github/mcp.json", Dialect::Claude);
    }
    if let Some(declared) = fields.remove("mcpServers") {
        connectors.add_declared(bundle, declared, location, dialect);
    }
    manifest.mcp_servers = connectors.into_servers();
    adopt_connector_hosts(&mut manifest);

    hooks::hooks(bundle, fields.remove("hooks"));
    report_settings(bundle, &plugin_name, manifest.mcp_servers.as_ref());
    if location != CLAUDE_MANIFEST {
        components::report_portable_hooks(bundle);
    }
    components::report_unsupported_parts(bundle, &mut fields, location == CLAUDE_MANIFEST);
    report_unknown_fields(bundle, &fields);
    Ok(manifest)
}

fn read_codex_fields(bundle: &mut Bundle<'_>, fields: &mut Map<String, Value>) {
    if let Some(Value::Object(mut interface)) = fields.remove("interface") {
        for (from, to) in [
            ("displayName", "displayName"),
            ("shortDescription", "description"),
        ] {
            if let Some(value) = interface.remove(from) {
                fields.entry(to).or_insert(value);
            }
        }
    }
    let declares_apps = fields
        .remove("apps")
        .is_some_and(|apps| !is_empty_value(&apps));
    if declares_apps || bundle.root.join(".app.json").is_file() {
        bundle.leave_out(
            "connected apps",
            "they sign in through a ChatGPT account. Connect the same service in Codewhale with `/mcp`",
        );
    }
}

fn kimi_plugin(
    bundle: &mut Bundle<'_>,
    mut fields: Map<String, Value>,
) -> Result<PluginManifest, String> {
    let interface = match fields.remove("interface") {
        Some(Value::Object(interface)) => interface,
        _ => Map::new(),
    };
    if let Some(name) = interface.get("displayName") {
        fields.entry("displayName").or_insert_with(|| name.clone());
    }
    let when = kimi_platforms(&interface)?;
    let metadata = take_metadata(bundle, &mut fields, KIMI_PLUGIN_JSON_NAME, NameRule::Kimi)?;
    let mut manifest = declarative_manifest(metadata);
    manifest.when = when;
    manifest.skills = components::skills(bundle, fields.remove("skills"), false);
    if let Some(declared) = fields.remove("commands") {
        manifest.commands = components::commands(bundle, Some(declared));
    }
    manifest.agents = components::agents(bundle, fields.remove("agents"));
    let mut connectors = Connectors::default();
    if let Some(declared) = fields.remove("mcpServers") {
        connectors.add_declared(bundle, declared, KIMI_PLUGIN_JSON_NAME, Dialect::Kimi);
    }
    manifest.mcp_servers = connectors.into_servers();
    adopt_connector_hosts(&mut manifest);

    let instructions = [
        "systemPrompt",
        "systemPromptPath",
        "skillInstructions",
        "sessionStart",
    ]
    .into_iter()
    .filter(|key| {
        fields
            .remove(*key)
            .is_some_and(|value| !is_empty_value(&value))
    })
    .map(str::to_string)
    .collect::<Vec<_>>();
    if !instructions.is_empty() {
        bundle.leave_out(
            format!("standing instructions ({})", quoted(&instructions)),
            "Codewhale does not let a plugin add text to every conversation. Put what you want to keep in AGENTS.md",
        );
    }
    if fields
        .remove("hooks")
        .is_some_and(|hooks| !is_empty_value(&hooks))
    {
        bundle.leave_out("hooks", "Codewhale does not run hooks from a Kimi manifest");
    }
    report_unknown_fields(bundle, &fields);
    Ok(manifest)
}

fn kimi_platforms(interface: &Map<String, Value>) -> Result<Option<PluginWhen>, String> {
    const SUPPORTED: &[&str] = &[
        "windows", "linux", "macos", "freebsd", "openbsd", "netbsd", "android", "ios",
    ];
    if let Some(host_kind) = interface.get("hostKind").and_then(Value::as_str)
        && !host_kind.eq_ignore_ascii_case("local")
    {
        return Err(format!(
            "kimi.plugin.json is for a `{host_kind}` host, and Codewhale runs plugins on this computer only"
        ));
    }
    let Some(Value::Array(declared)) = interface.get("platforms") else {
        return Ok(None);
    };
    let platforms = declared
        .iter()
        .filter_map(Value::as_str)
        .map(|platform| platform.trim().to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    if platforms.is_empty() {
        return Ok(None);
    }
    let known = platforms
        .iter()
        .filter(|platform| SUPPORTED.contains(&platform.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    if known.is_empty() {
        return Err(format!(
            "kimi.plugin.json is for {}, which Codewhale does not run on",
            quoted(&platforms.into_iter().collect::<Vec<_>>())
        ));
    }
    Ok(Some(PluginWhen {
        os: Some(known),
        binaries: None,
    }))
}
