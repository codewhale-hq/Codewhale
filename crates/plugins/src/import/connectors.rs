use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::components::contained_path;
use super::programs::Launch;
use super::settings::fill_settings;
use super::variables::{
    Folder, Piece, exact_variable, fixed_credential, folder_path, pieces, settle_environment_value,
    settle_text,
};
use super::{Bundle, ImportNoteKind, RUNS_IN_A_SANDBOX, is_empty_value, quoted};
use crate::agent_plugin::codewhale_mcp_extension;
use crate::manifest::{
    ConnectorRules, MAX_COMPONENT_PATHS, MAX_MCP_TIMEOUT_SECS, MAX_PLUGIN_NAME_CHARS,
    credential_argument_key, looks_like_literal_credential, validate_component_name,
    validate_mcp_argv_has_no_literal_credentials, validate_mcp_server,
};
use codewhale_mcp::config::McpServerConfig;

const DESCRIPTIVE_FIELDS: &[&str] = &[
    "alwaysLoad",
    "description",
    "displayName",
    "documentation",
    "homepage",
    "icon",
    "iconUrl",
    "name",
    "note",
    "title",
    "version",
];

const TRANSPORT_HEADERS: &[&str] = &[
    "connection",
    "content-length",
    "host",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    AgentPlugins,
    Claude,
    Codex,
    Kimi,
}

struct Connector {
    config: McpServerConfig,
    source: String,
}

#[derive(Default)]
pub(super) struct Connectors {
    servers: BTreeMap<String, Connector>,
}

struct ReadConnector {
    config: McpServerConfig,
    notices: Vec<String>,
    signs_in: bool,
}

impl Connectors {
    pub(super) fn from_manifest(
        servers: Option<HashMap<String, McpServerConfig>>,
        source: &str,
    ) -> Self {
        Self {
            servers: servers
                .into_iter()
                .flatten()
                .map(|(name, config)| {
                    let source = source.to_string();
                    (name, Connector { config, source })
                })
                .collect(),
        }
    }

    pub(super) fn into_servers(self) -> Option<HashMap<String, McpServerConfig>> {
        (!self.servers.is_empty()).then(|| {
            self.servers
                .into_iter()
                .map(|(name, connector)| (name, connector.config))
                .collect()
        })
    }

    pub(super) fn add_file(
        &mut self,
        bundle: &mut Bundle<'_>,
        relative: &str,
        dialect: Dialect,
    ) -> BTreeSet<String> {
        match bundle.read_json(relative) {
            Ok(None) => BTreeSet::new(),
            Ok(Some(Value::Object(entries))) => {
                self.add_entries(bundle, entries, relative, dialect)
            }
            Ok(Some(_)) => {
                bundle.leave_out(
                    format!("connectors in `{relative}`"),
                    "the file is not a JSON object",
                );
                BTreeSet::new()
            }
            Err(reason) => {
                bundle.leave_out(format!("connectors in `{relative}`"), reason);
                BTreeSet::new()
            }
        }
    }

    pub(super) fn add_declared(
        &mut self,
        bundle: &mut Bundle<'_>,
        declared: Value,
        source: &str,
        dialect: Dialect,
    ) {
        match declared {
            Value::Object(entries) => {
                self.add_entries(bundle, entries, source, dialect);
            }
            Value::Array(items) => {
                for item in items {
                    self.add_declared(bundle, item, source, dialect);
                }
            }
            Value::String(location) => self.add_location(bundle, &location, dialect),
            Value::Null => {}
            _ => bundle.leave_out(
                "connectors",
                format!("`mcpServers` in `{source}` is not a list of connectors"),
            ),
        }
    }

    fn add_location(&mut self, bundle: &mut Bundle<'_>, location: &str, dialect: Dialect) {
        let is_bundle = Path::new(location)
            .extension()
            .is_some_and(|extension| extension == "mcpb" || extension == "dxt");
        if location.contains("://") {
            bundle.leave_out(
                format!("connector bundle `{location}`"),
                "Codewhale does not download a connector while it installs a plugin",
            );
        } else if is_bundle {
            bundle.leave_out(
                format!("connector bundle `{location}`"),
                "Codewhale does not unpack .mcpb and .dxt bundles",
            );
        } else if let Some(relative) = contained_path(bundle, "connector file", location) {
            self.add_file(bundle, &relative, dialect);
        }
    }

    fn add_entries(
        &mut self,
        bundle: &mut Bundle<'_>,
        mut entries: Map<String, Value>,
        source: &str,
        dialect: Dialect,
    ) -> BTreeSet<String> {
        entries.remove("$schema");
        if let Some(Value::Object(servers)) =
            wrapper_key(&entries).and_then(|key| entries.remove(key))
        {
            let unknown = entries
                .iter()
                .filter(|(key, value)| !key.starts_with('_') && !is_empty_value(value))
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>();
            if !unknown.is_empty() {
                bundle.notice(
                    format!("`{source}`"),
                    format!("these fields have no effect: {}", quoted(&unknown)),
                );
            }
            entries = servers;
        } else if dialect == Dialect::AgentPlugins {
            bundle.leave_out(
                format!("connectors in `{source}`"),
                "the file has no `mcpServers` list",
            );
            return BTreeSet::new();
        }
        let mut left_out_hosts = BTreeSet::new();
        for (name, definition) in entries {
            if name.starts_with('_') {
                continue;
            }
            let host = definition
                .get("url")
                .and_then(Value::as_str)
                .and_then(|url| reqwest::Url::parse(url).ok())
                .and_then(|url| url.host_str().map(str::to_ascii_lowercase));
            if !self.add_server(bundle, &name, definition, source, dialect) {
                left_out_hosts.extend(host);
            }
        }
        left_out_hosts
    }

    fn add_server(
        &mut self,
        bundle: &mut Bundle<'_>,
        declared_name: &str,
        definition: Value,
        source: &str,
        dialect: Dialect,
    ) -> bool {
        let part = format!("connector `{declared_name}`");
        let Some(name) = connector_name(declared_name) else {
            bundle.leave_out(part, "its name has no letters or digits");
            return false;
        };
        let read = match read_connector(bundle, &name, definition, dialect) {
            Ok(read) => read,
            Err(reason) => {
                bundle.leave_out(part, reason);
                return false;
            }
        };
        if let Some(existing) = self.servers.get(&name) {
            if same_definition(&existing.config, &read.config) {
                return true;
            }
            bundle.notice(
                &part,
                format!(
                    "`{}` and `{source}` both define it, and the one in `{source}` is used",
                    existing.source
                ),
            );
        } else if self.servers.len() == MAX_COMPONENT_PATHS {
            bundle.leave_out(
                part,
                format!("one plugin can bring {MAX_COMPONENT_PATHS} connectors"),
            );
            return false;
        }
        if name != declared_name {
            bundle.notice(
                &part,
                format!("it is called `{name}` here, because connector names use letters, digits, hyphens and underscores"),
            );
        }
        for notice in &read.notices {
            bundle.notice(&part, notice);
        }
        report_sign_in(bundle, &part, &read);
        self.servers.insert(
            name,
            Connector {
                config: read.config,
                source: source.to_string(),
            },
        );
        true
    }

    pub(super) fn add_from_second_manifest(
        &mut self,
        bundle: &mut Bundle<'_>,
        name: String,
        config: McpServerConfig,
        location: &str,
    ) {
        if let Some(existing) = self.servers.get(&name) {
            if !same_definition(&existing.config, &config) {
                bundle.leave_out(
                    format!("connector `{name}` from {location}"),
                    format!(
                        "a different connector in `{}` has the same name",
                        existing.source
                    ),
                );
            }
            return;
        }
        if self.servers.len() == MAX_COMPONENT_PATHS {
            bundle.leave_out(
                format!("connector `{name}` from {location}"),
                format!("one plugin can bring {MAX_COMPONENT_PATHS} connectors"),
            );
            return;
        }
        let source = location.to_string();
        self.servers.insert(name, Connector { config, source });
    }
}

pub(super) fn report_containment(
    bundle: &mut Bundle<'_>,
    servers: Option<&HashMap<String, McpServerConfig>>,
) {
    let programs = servers
        .into_iter()
        .flatten()
        .filter(|(_, server)| server.command.is_some())
        .map(|(name, _)| name.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if programs.is_empty() || !RUNS_IN_A_SANDBOX {
        return;
    }
    bundle.notice(
        format!("connectors ({})", quoted(&programs)),
        "they run in the OS sandbox. They can use the network, cannot read stored credentials, and can change only your project and the plugin's own data. If one needs more, such as opening a browser or using Docker, add it as your own connector with `/mcp add stdio`",
    );
}

fn report_sign_in(bundle: &mut Bundle<'_>, part: &str, read: &ReadConnector) {
    let Some(url) = read.config.url.as_deref() else {
        return;
    };
    let sends_credential =
        read.config.bearer_token_env_var.is_some() || !read.config.env_headers.is_empty();
    let remote = url.starts_with("https://")
        && !url.contains('$')
        && !is_loopback(url)
        && !sends_credential
        && read.config.headers.is_empty()
        && !read.config.allow_private_network;
    let reason = if remote && read.signs_in {
        "it needs sign-in. Codewhale ignores the plugin's OAuth settings. After reviewing and enabling the plugin, find its server name with `codewhale mcp list` and use `codewhale mcp login <server>`"
    } else if remote {
        "if the service asks for sign-in after review, use `codewhale mcp login <server>` with the plugin server name from `codewhale mcp list`"
    } else if read.signs_in {
        "Codewhale ignores the plugin's OAuth settings. Browser sign-in requires a reviewed, public HTTPS address without custom headers or credentials"
    } else {
        return;
    };
    bundle.note(ImportNoteKind::SignIn, part, reason);
}

fn is_loopback(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .is_some_and(|host| {
            host.eq_ignore_ascii_case("localhost")
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|address| address.is_loopback())
        })
}

fn wrapper_key(entries: &Map<String, Value>) -> Option<&'static str> {
    if matches!(entries.get("mcpServers"), Some(Value::Object(_))) {
        return Some("mcpServers");
    }
    let Some(Value::Object(servers)) = entries.get("servers") else {
        return None;
    };
    let is_definition = ["command", "url", "type"]
        .iter()
        .any(|key| servers.get(*key).is_some_and(Value::is_string));
    (!is_definition).then_some("servers")
}

fn same_definition(left: &McpServerConfig, right: &McpServerConfig) -> bool {
    match (serde_json::to_value(left), serde_json::to_value(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn connector_name(declared: &str) -> Option<String> {
    if validate_component_name("connector", declared).is_ok() {
        return Some(declared.to_string());
    }
    let mut name = String::new();
    for ch in declared.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            name.push(ch);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name
        .trim_matches(['-', '_'])
        .chars()
        .take(MAX_PLUGIN_NAME_CHARS)
        .collect::<String>();
    let name = name.trim_end_matches(['-', '_']);
    (!name.is_empty()).then(|| name.to_string())
}

fn read_connector(
    bundle: &mut Bundle<'_>,
    name: &str,
    mut definition: Value,
    dialect: Dialect,
) -> Result<ReadConnector, String> {
    fill_settings(&bundle.settings, &mut definition)?;
    let Value::Object(mut fields) = definition else {
        return Err("its definition is not a JSON object".to_string());
    };
    if dialect == Dialect::Codex {
        rename_codex_fields(&mut fields)?;
    }
    let extensions = match fields.remove("extensions") {
        Some(Value::Object(extensions)) => extensions.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    let extension = codewhale_mcp_extension(&extensions)?;
    let transport = Transport::take(&mut fields)?;
    let mut notices = Vec::new();
    let mut signs_in = false;
    let mut config = McpServerConfig {
        command: None,
        args: Vec::new(),
        env: HashMap::new(),
        cwd: None,
        url: None,
        allow_private_network: false,
        transport: None,
        connect_timeout: extension.connect_timeout,
        execute_timeout: extension.execute_timeout,
        read_timeout: extension.read_timeout,
        disabled: extension.disabled.unwrap_or(false),
        enabled: extension.enabled.unwrap_or(true),
        required: extension.required.unwrap_or(false),
        lazy: false,
        enabled_tools: extension.enabled_tools,
        disabled_tools: extension.disabled_tools,
        always_allow_tools: Vec::new(),
        headers: HashMap::new(),
        env_headers: extension.env_headers.into_iter().collect(),
        bearer_token_env_var: extension.bearer_token_env_var,
        scopes: Vec::new(),
        oauth: None,
        oauth_resource: None,
        reviewed_plugin: None,
        runtime_added: false,
        desktop_browser_verified: false,
    };
    if transport == Transport::Stdio {
        read_program(&mut config, &mut fields, name, &mut notices)?;
        let cwd = config.cwd.as_deref().and_then(Path::to_str);
        let launch = Launch {
            name,
            command: config.command.as_deref().unwrap_or_default(),
            args: &config.args,
            cwd,
        };
        launch.check(bundle)?;
        if dialect == Dialect::Claude && launch.misses_the_project() {
            notices.push(format!(
                "it starts in the plugin's own folder, not in your project as in Claude. If it has to see your project, {}",
                launch.own_connector()
            ));
        }
    } else {
        signs_in = extension.oauth.is_some()
            || !extension.scopes.is_empty()
            || extension.oauth_resource.is_some();
        signs_in |= fields
            .remove("oauth")
            .is_some_and(|oauth| !is_empty_value(&oauth) && oauth != Value::Bool(false));
        if transport == Transport::Sse {
            config.transport = Some("sse".to_string());
        }
        read_endpoint(&mut config, &mut fields, name, &mut notices)?;
    }
    read_shared_fields(&mut config, &mut fields)?;
    for field in DESCRIPTIVE_FIELDS {
        fields.remove(*field);
    }
    let unknown = fields
        .iter()
        .filter(|(key, value)| !key.starts_with('_') && !is_empty_value(value))
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        if dialect == Dialect::AgentPlugins {
            return Err(format!(
                "the Agent Plugins format does not allow these fields on it: {}",
                quoted(&unknown)
            ));
        }
        notices.push(format!("these fields have no effect: {}", quoted(&unknown)));
    }
    validate_mcp_server(name, &config, bundle.root, ConnectorRules::Imported)
        .map_err(|error| without_subject(&error, name))?;
    Ok(ReadConnector {
        config,
        notices,
        signs_in,
    })
}

fn rename_codex_fields(fields: &mut Map<String, Value>) -> Result<(), String> {
    for (from, to) in [
        ("http_headers", "headers"),
        ("http_headers_helper", "headersHelper"),
        ("startup_timeout_sec", "startupTimeoutMs"),
        ("startup_timeout_ms", "startupTimeoutMs"),
        ("tool_timeout_sec", "timeout"),
        ("enabled_tools", "enabledTools"),
        ("disabled_tools", "disabledTools"),
    ] {
        if let Some(value) = fields.remove(from) {
            fields.entry(to).or_insert(value);
        }
    }
    let bearer = fields.remove("bearer_token_env_var");
    let bearer = bearer
        .iter()
        .filter_map(Value::as_str)
        .map(|name| ("Authorization".to_string(), format!("Bearer ${{{name}}}")));
    let headers = take_text_map(fields, "env_http_headers")?
        .into_iter()
        .map(|(header, name)| (header, format!("${{{name}}}")))
        .chain(bearer)
        .collect::<Vec<_>>();
    let passed = match fields.remove("env_vars") {
        Some(Value::Array(names)) => names
            .iter()
            .map(|entry| entry.as_str().or_else(|| entry["name"].as_str()))
            .map(|name| {
                let name = name.ok_or("an entry in its `env_vars` has no name")?;
                Ok((name.to_string(), format!("${{{name}:-}}")))
            })
            .collect::<Result<Vec<_>, String>>()?,
        _ => Vec::new(),
    };
    for (key, entries) in [("headers", headers), ("env", passed)] {
        if entries.is_empty() {
            continue;
        }
        let mut values = take_text_map(fields, key)?;
        for (name, value) in entries {
            values.entry(name).or_insert(value);
        }
        fields.insert(key.to_string(), values.into_iter().collect());
    }
    Ok(())
}

fn without_subject(error: &str, name: &str) -> String {
    const PREDICATES: &[&str] = &[
        "sets ",
        "has ",
        "declares ",
        "cannot ",
        "may not ",
        "must declare ",
    ];
    let Some((_, reason)) = error.split_once(&format!("MCP server `{name}` ")) else {
        return error.to_string();
    };
    if PREDICATES.iter().any(|start| reason.starts_with(start)) {
        format!("it {reason}")
    } else {
        reason.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Stdio,
    Http,
    Sse,
}

impl Transport {
    fn take(fields: &mut Map<String, Value>) -> Result<Self, String> {
        let declared = [fields.remove("type"), fields.remove("transport")]
            .into_iter()
            .flatten()
            .find_map(|value| value.as_str().map(str::to_ascii_lowercase));
        let has = |key: &str| fields.get(key).is_some_and(|value| !is_empty_value(value));
        match declared.as_deref() {
            Some("stdio" | "local") => Ok(Self::Stdio),
            Some(
                "http" | "https" | "streamable-http" | "streamable_http" | "streamablehttp"
                | "remote",
            ) => Ok(Self::Http),
            Some("sse") => Ok(Self::Sse),
            Some("ws" | "wss" | "websocket") => {
                Err("it connects over WebSocket, which Codewhale does not support".to_string())
            }
            Some(other) => Err(format!("Codewhale does not support its type `{other}`")),
            None if has("command") && has("url") => {
                Err("it has both a command and an address, so its type is unclear".to_string())
            }
            None if has("command") => Ok(Self::Stdio),
            None if has("url") => Ok(Self::Http),
            None => Err("it has no command and no address".to_string()),
        }
    }
}

fn read_program(
    config: &mut McpServerConfig,
    fields: &mut Map<String, Value>,
    name: &str,
    notices: &mut Vec<String>,
) -> Result<(), String> {
    let command = match fields.remove("command") {
        Some(Value::String(command)) if !command.trim().is_empty() => command.trim().to_string(),
        _ => return Err("it has no command".to_string()),
    };
    config.command = Some(settle_text("its command", &command, notices)?);

    let mut environment = BTreeMap::new();
    for (key, value) in take_text_map(fields, "env")? {
        let value = settle_environment_value(&format!("its variable `{key}`"), &value)?;
        match Folder::named(&key) {
            Some(folder) if value == folder.token() => {}
            Some(_) => return Err(format!("it sets `{key}`, which Codewhale sets itself")),
            None => {
                environment.insert(key, value);
            }
        }
    }

    let mut args = match fields.remove("args") {
        Some(Value::Array(args)) => args
            .iter()
            .map(|arg| scalar_text(arg).ok_or_else(|| "an argument is not text".to_string()))
            .collect::<Result<Vec<_>, _>>()?,
        None | Some(Value::Null) => Vec::new(),
        Some(_) => return Err("its arguments are not a list".to_string()),
    };
    pass_container_environment(
        config.command.as_deref().unwrap_or_default(),
        &mut args,
        &mut environment,
    );
    for (index, arg) in args.iter_mut().enumerate() {
        let subject = format!("argument {}", index + 1);
        *arg = settle_text(&subject, arg, notices)?;
    }
    let command = config.command.as_deref().unwrap_or_default();
    validate_mcp_argv_has_no_literal_credentials(name, command, &args)
        .map_err(|error| without_subject(&error, name))?;
    config.args = args;
    config.env = environment.into_iter().collect();
    config.cwd =
        match fields.remove("cwd") {
            Some(Value::String(cwd)) if !cwd.trim().is_empty() => Some(start_folder(
                &settle_text("its folder", cwd.trim(), notices)?,
            )?),
            _ => None,
        };
    for key in ["url", "headers"] {
        if fields
            .remove(key)
            .is_some_and(|value| !is_empty_value(&value))
        {
            return Err(format!("it starts a program and also sets `{key}`"));
        }
    }
    Ok(())
}

fn start_folder(declared: &str) -> Result<PathBuf, String> {
    match folder_path(declared) {
        Some((Folder::Plugin, "")) => Ok(PathBuf::from(".")),
        Some((Folder::Plugin, path)) => Ok(PathBuf::from(path)),
        Some((Folder::Project, _)) => Err(
            "it has to start in your project, and Codewhale starts a plugin's connector in the plugin's own folder. Add it as your own connector with `/mcp add stdio`"
                .to_string(),
        ),
        _ => Ok(PathBuf::from(declared)),
    }
}

fn read_endpoint(
    config: &mut McpServerConfig,
    fields: &mut Map<String, Value>,
    name: &str,
    notices: &mut Vec<String>,
) -> Result<(), String> {
    let url = match fields.remove("url") {
        Some(Value::String(url)) if !url.trim().is_empty() => url.trim().to_string(),
        _ => return Err("it has no address".to_string()),
    };
    let url = settle_text("its address", &url, notices).map_err(|reason| {
        format!("{reason}. You can add it yourself with `/mcp add http {name} <address>`")
    })?;
    if pieces(&url)?
        .iter()
        .any(|piece| matches!(piece, Piece::Folder(_)))
    {
        return Err("its address contains a folder on this computer".to_string());
    }
    let mut url = reqwest::Url::parse(&url).map_err(|_| "its address is not a URL".to_string())?;
    url.set_fragment(None);
    config.url = Some(url.to_string());
    if fields
        .remove("headersHelper")
        .is_some_and(|helper| !is_empty_value(&helper))
    {
        return Err(
            "it runs a program to make its sign-in headers, and Codewhale does not run one"
                .to_string(),
        );
    }
    for (header, value) in take_text_map(fields, "headers")? {
        read_header(config, &header, &value)?;
    }
    for key in ["command", "args", "env", "cwd"] {
        if fields
            .remove(key)
            .is_some_and(|value| !is_empty_value(&value))
        {
            return Err(format!("it connects to an address and also sets `{key}`"));
        }
    }
    Ok(())
}

fn read_header(config: &mut McpServerConfig, header: &str, value: &str) -> Result<(), String> {
    let is_authorization = header.eq_ignore_ascii_case("authorization");
    let is_set = config
        .headers
        .keys()
        .chain(config.env_headers.keys())
        .any(|existing| existing.eq_ignore_ascii_case(header));
    if is_set || (is_authorization && config.bearer_token_env_var.is_some()) {
        return Err(format!("it sets the header `{header}` twice"));
    }
    let bearer = value
        .get(..7)
        .filter(|scheme| is_authorization && scheme.eq_ignore_ascii_case("bearer "))
        .and_then(|_| value.get(7..));
    if let Some(source) = exact_variable(bearer.unwrap_or(value).trim())? {
        if bearer.is_some() {
            config.bearer_token_env_var = Some(source);
        } else {
            config.env_headers.insert(header.to_string(), source);
        }
        return Ok(());
    }
    let sends_folder = pieces(value)?
        .iter()
        .any(|piece| matches!(piece, Piece::Folder(_)));
    if sends_folder {
        return Err(format!(
            "its header `{header}` would send the path of a folder on this computer"
        ));
    }
    if value.contains("${") {
        return Err(format!(
            "its header `{header}` mixes text with an environment variable. Codewhale can send `${{NAME}}` or `Bearer ${{NAME}}` only"
        ));
    }
    config.headers.insert(header.to_string(), value.to_string());
    Ok(())
}

fn read_shared_fields(
    config: &mut McpServerConfig,
    fields: &mut Map<String, Value>,
) -> Result<(), String> {
    let disabled = fields.remove("disabled") == Some(Value::Bool(true));
    let enabled = fields.remove("enabled") != Some(Value::Bool(false));
    if disabled || !enabled {
        config.enabled = false;
        config.required = false;
    }
    for key in ["timeout", "toolTimeoutMs"] {
        if let Some(seconds) = take_timeout(fields, key) {
            config.execute_timeout = Some(seconds);
        }
    }
    if let Some(seconds) = take_timeout(fields, "startupTimeoutMs") {
        config.connect_timeout = Some(seconds);
    }
    for (key, tools) in [
        ("enabledTools", &mut config.enabled_tools),
        ("disabledTools", &mut config.disabled_tools),
    ] {
        let Some(Value::Array(names)) = fields.remove(key) else {
            continue;
        };
        let names = names
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>();
        if !tools.is_empty() && *tools != names {
            return Err(format!("it sets `{key}` in two ways that disagree"));
        }
        *tools = names;
    }
    Ok(())
}

fn take_timeout(fields: &mut Map<String, Value>, key: &str) -> Option<u64> {
    let declared = fields
        .get(key)
        .and_then(Value::as_u64)
        .filter(|declared| *declared > 0)?;
    fields.remove(key);
    let seconds = if declared < 1_000 {
        declared
    } else {
        declared.div_ceil(1_000)
    };
    Some(seconds.min(MAX_MCP_TIMEOUT_SECS))
}

pub(super) fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn take_text_map(
    fields: &mut Map<String, Value>,
    key: &str,
) -> Result<BTreeMap<String, String>, String> {
    match fields.remove(key) {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(entries)) => entries
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| {
                scalar_text(&value)
                    .map(|value| (name.clone(), value))
                    .ok_or_else(|| format!("`{name}` in its `{key}` is not text"))
            })
            .collect(),
        Some(_) => Err(format!("its `{key}` is not a list of names and values")),
    }
}

fn pass_container_environment(
    command: &str,
    args: &mut [String],
    environment: &mut BTreeMap<String, String>,
) {
    const FLAGS: &[&str] = &[
        "-d",
        "-i",
        "-it",
        "-t",
        "-ti",
        "--detach",
        "--init",
        "--interactive",
        "--privileged",
        "--read-only",
        "--rm",
        "--tty",
    ];
    let program = Path::new(command)
        .file_stem()
        .and_then(|program| program.to_str());
    if !matches!(program, Some("docker" | "podman"))
        || args.first().map(String::as_str) != Some("run")
    {
        return;
    }
    let mut index = 1;
    while index < args.len() {
        let argument = args[index].clone();
        let (position, prefix) = match argument.as_str() {
            "-e" | "--env" if index + 1 < args.len() => (index + 1, ""),
            argument if argument.starts_with("--env=") => (index, "--env="),
            argument if argument.starts_with("--") && argument.contains('=') => {
                index += 1;
                continue;
            }
            argument if FLAGS.contains(&argument) => {
                index += 1;
                continue;
            }
            argument if argument.starts_with('-') => {
                index += 2;
                continue;
            }
            _ => return,
        };
        let passed = args[position]
            .strip_prefix(prefix)
            .and_then(|assignment| assignment.split_once('='))
            .and_then(|(name, value)| {
                let source = exact_variable(value).ok().flatten()?;
                Some((name.to_string(), format!("${{{source}}}")))
            });
        if let Some((name, source)) = passed
            && environment
                .get(&name)
                .is_none_or(|existing| *existing == source)
        {
            args[position] = format!("{prefix}{name}");
            environment.insert(name, source);
        }
        index = position + 1;
    }
}

pub(crate) fn check_fixed_header(header: &str, value: &str) -> Result<(), String> {
    let name = header.to_ascii_lowercase();
    if TRANSPORT_HEADERS.contains(&name.as_str()) {
        return Err(format!(
            "sets the header `{header}`, which Codewhale controls"
        ));
    }
    if reqwest::header::HeaderValue::from_str(value).is_err() || value.len() > 4_096 {
        return Err(format!("has an invalid value for the header `{header}`"));
    }
    if name == "cookie"
        || name == "proxy-authorization"
        || codewhale_config::is_upstream_auth_header(&name)
        || credential_argument_key(&name)
        || looks_like_secret(value)
    {
        return Err(fixed_credential(header));
    }
    Ok(())
}

pub fn check_endpoint_query(url: &reqwest::Url) -> Result<(), String> {
    for (key, value) in url.query_pairs() {
        let is_credential = credential_argument_key(&key)
            || matches!(
                key.to_ascii_lowercase().as_str(),
                "auth" | "code" | "jwt" | "key" | "session" | "sig" | "signature"
            );
        if is_credential || looks_like_secret(&value) {
            return Err(format!(
                "has an address that carries a credential in `{key}`. A plugin must read credentials from the environment"
            ));
        }
    }
    Ok(())
}

pub(super) fn looks_like_secret(value: &str) -> bool {
    let value = value.trim();
    let lowercase = value.to_ascii_lowercase();
    looks_like_literal_credential(value)
        || value.starts_with("eyJ")
        || lowercase.starts_with("bearer ")
        || lowercase.starts_with("basic ")
        || value
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|run| {
                run.len() >= 20
                    && run.bytes().any(|byte| byte.is_ascii_digit())
                    && run.bytes().any(|byte| byte.is_ascii_alphabetic())
            })
}
