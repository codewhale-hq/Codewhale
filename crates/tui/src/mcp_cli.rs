use anyhow::{Context, Result, bail};
use base64::Engine as _;
use codewhale_engine::mcp::account_connector::{
    self, AccountConnectorsListing, AccountConnectorsState, SERVER,
};
use codewhale_engine::mcp::{McpPool, McpServerSnapshot};
use codewhale_mcp::config::McpConfig;
use codewhale_net::network_policy::NetworkPolicyDecider;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

mod add;
mod catalog;
pub(crate) use add::{McpAddArgs, add_mcp_server};
#[cfg(test)]
pub(crate) use catalog::entry as catalog_entry;
pub(crate) use catalog::{CatalogView, list_catalog};

#[derive(clap::Args, Debug, Clone)]
pub(crate) struct McpLoginArgs {
    #[arg(help = "Server name")]
    name: String,
    #[arg(
        long = "scope",
        value_delimiter = ',',
        help = "Request a scope. Repeat or separate with commas. Defaults to config or discovery."
    )]
    scopes: Vec<String>,
    #[arg(long, help = "Print the authorization URL without launching a browser")]
    no_browser: bool,
    #[arg(
        long,
        requires = "no_browser",
        help = "Read a pre-registered client secret once from a pipe for this login"
    )]
    client_secret_stdin: bool,
    #[arg(
        long,
        requires = "no_browser",
        conflicts_with = "client_secret_stdin",
        help = "Read a client credentials, workload or enterprise login as JSON from a pipe"
    )]
    grant_stdin: bool,
}

impl McpLoginArgs {
    pub(crate) async fn run(
        self,
        config: &codewhale_runtime::config::Config,
        cfg: &McpConfig,
        network_policy: Option<&NetworkPolicyDecider>,
    ) -> Result<()> {
        use codewhale_engine::mcp::oauth;
        let name = self.name;
        let server = cfg
            .servers
            .get(&name)
            .with_context(|| format!("MCP server '{name}' not found"))?;
        let scopes = (!self.scopes.is_empty()).then_some(self.scopes);
        let port = config.mcp_oauth_callback_port;
        let callback = config.mcp_oauth_callback_url.as_deref();
        if self.client_secret_stdin || self.grant_stdin {
            use std::io::IsTerminal;
            anyhow::ensure!(
                !std::io::stdin().is_terminal(),
                "Pipe the MCP login input on stdin"
            );
            let limit = if self.grant_stdin { 65536usize } else { 8192 };
            let input = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
                let mut input = String::new();
                std::io::stdin()
                    .lock()
                    .take((limit + 1) as u64)
                    .read_to_string(&mut input)?;
                Ok(input)
            })
            .await??;
            anyhow::ensure!(input.len() <= limit, "MCP login input is too long");
            if self.grant_stdin {
                oauth::login_with_grant(&name, server, scopes, network_policy, &input).await?;
            } else {
                let secret = input
                    .strip_suffix("\r\n")
                    .or_else(|| input.strip_suffix('\n'))
                    .unwrap_or(&input);
                oauth::login_with_client_secret(
                    &name,
                    server,
                    scopes,
                    port,
                    callback,
                    network_policy,
                    secret,
                )
                .await?;
            }
        } else if self.no_browser {
            oauth::begin_oauth_login_for_server_tool(
                &name,
                server,
                scopes,
                port,
                callback,
                network_policy,
            )
            .await?
            .finish_without_browser(|url| println!("{url}"))
            .await?;
        } else {
            oauth::perform_oauth_login_for_server(
                &name,
                server,
                scopes,
                port,
                callback,
                network_policy,
            )
            .await?;
        }
        println!("Stored OAuth credentials for MCP server '{name}'.");
        Ok(())
    }
}

pub(crate) fn skipped_mcp_servers(
    config_path: &Path,
    workspace: &Path,
    plugins: &codewhale_plugins::PluginRegistry,
    configured: &McpConfig,
) -> Vec<McpServerSnapshot> {
    codewhale_engine::mcp::manager_snapshot_from_config_with_workspace_and_plugins(
        config_path,
        workspace,
        false,
        plugins,
    )
    .map(|snapshot| {
        snapshot
            .servers
            .into_iter()
            .filter(|row| !configured.servers.contains_key(&row.name))
            .collect()
    })
    .unwrap_or_default()
}

pub(crate) fn no_such_server(name: &str) -> anyhow::Error {
    if name == SERVER {
        return anyhow::anyhow!(
            "The connectors on your Codewhale account use your Codewhale sign-in. Run `codewhale login` or `codewhale logout` instead."
        );
    }
    anyhow::anyhow!("MCP server '{name}' not found")
}

fn account_note(listing: &AccountConnectorsListing) -> (&'static str, String) {
    match listing.state {
        AccountConnectorsState::Ready => {
            ("ready", "the connectors on your Codewhale account".into())
        }
        AccountConnectorsState::SignedOut => (
            "not connected",
            "start Codewhale with CODEWHALE_DEVICE_ENROLLMENT=1, then use /login and review this project with /mcp".into(),
        ),
        AccountConnectorsState::Off => (
            "off",
            format!("run `codewhale mcp enable {SERVER}` to restore approved connectors"),
        ),
        AccountConnectorsState::Unavailable => {
            ("unavailable", listing.reason.clone().unwrap_or_default())
        }
    }
}

pub(crate) async fn list_mcp_servers(
    config: &codewhale_runtime::config::Config,
    workspace: &Path,
    plugins: &codewhale_plugins::PluginRegistry,
    network_policy: Option<&NetworkPolicyDecider>,
    json: bool,
) -> Result<()> {
    let config_path = &config.mcp_config_path();
    let account = account_connector::listing(
        account_connector::auth_context(config, workspace).as_ref(),
        account_connector::switched_on(config_path),
    );
    let (state, note) = account_note(&account);
    let cfg = codewhale_engine::mcp::load_config_with_workspace_and_plugins(
        config_path,
        workspace,
        plugins,
    )?;
    let skipped = skipped_mcp_servers(config_path, workspace, plugins, &cfg);
    let mut json_rows = vec![serde_json::json!({
        "name": SERVER,
        "enabled": account.state != AccountConnectorsState::Off,
        "required": false,
        "auth": null,
        "target": null,
        "account": account,
    })];
    if !json {
        println!("Codewhale account:");
        println!("  - {SERVER} [{state}] {note}");
    }
    if cfg.servers.is_empty() && skipped.is_empty() {
        if json {
            println!("{}", serde_json::to_string_pretty(&json_rows)?);
        } else {
            println!(
                "No MCP servers configured in {} or {}",
                config_path.display(),
                codewhale_engine::mcp::workspace_mcp_config_path(workspace).display()
            );
        }
        return Ok(());
    }
    let duplicate_computer_use = codewhale_engine::mcp::duplicate_computer_use_servers(&cfg);
    let mut show_ids_hint = false;
    if !json {
        println!("MCP servers ({}):", cfg.servers.len());
    }
    for (name, server) in cfg.servers {
        let enabled = server.enabled && !server.disabled;
        let status = if enabled { "enabled" } else { "disabled" };
        let auth_status =
            codewhale_engine::mcp::oauth::auth_status_for_server(&name, &server, network_policy)
                .await;
        let auth_label = if auth_status == codewhale_engine::mcp::oauth::McpAuthStatus::Unsupported
        {
            None
        } else {
            Some(
                auth_status
                    .to_string()
                    .to_ascii_lowercase()
                    .replace(' ', "-"),
            )
        };
        let cmd_str = crate::mcp_server_listing(
            server.command.as_deref(),
            &server.args,
            server.url.as_deref(),
        );
        if json {
            json_rows.push(serde_json::json!({
                "name": name,
                "enabled": enabled,
                "required": server.required,
                "auth": auth_label,
                "target": cmd_str,
            }));
        } else {
            let auth = auth_label
                .as_deref()
                .map_or_else(String::new, |label| format!(" auth={label}"));
            let required = if server.required { " required" } else { "" };
            let label = codewhale_engine::mcp::model_server_label(&name);
            show_ids_hint |= label != name;
            println!("  - {label} [{status}{required}{auth}] {cmd_str}");
        }
    }
    if json {
        let entries = codewhale_engine::mcp::skipped_mcp_entries(config_path, workspace, plugins)?;
        json_rows.extend(entries.into_iter().map(|entry| {
            serde_json::json!({
                "name": entry.name,
                "enabled": false,
                "required": entry.required,
                "auth": null,
                "target": null,
                "skipped": entry.warning,
            })
        }));
        println!("{}", serde_json::to_string_pretty(&json_rows)?);
    } else {
        if show_ids_hint {
            println!(
                "Use `codewhale mcp list --json` for the server IDs accepted by CLI commands."
            );
        }
        for reason in skipped.into_iter().filter_map(|row| row.error) {
            println!("  warning: {reason}");
        }
        for (name, _) in &duplicate_computer_use {
            println!("{}", crate::duplicate_computer_use_warning(name));
        }
    }
    Ok(())
}

pub(crate) fn report_connect_error(name: &str, err: &anyhow::Error) {
    eprintln!(
        "Failed to connect {}: {err:#}",
        codewhale_engine::mcp::model_server_label(name)
    );
    if codewhale_engine::mcp::oauth::error_looks_auth_required(err) {
        eprintln!(
            "  {}",
            codewhale_engine::mcp::oauth::auth_required_login_hint(name)
        );
    }
}

pub(crate) fn operator_tool_label<'a>(
    qualified: &'a str,
    operation: &str,
) -> std::borrow::Cow<'a, str> {
    if let Some(server) = qualified
        .strip_prefix("mcp_")
        .and_then(|name| name.strip_suffix(operation))
        .and_then(|prefix| prefix.strip_suffix('_'))
        && codewhale_engine::mcp::split_qualified_plugin_server_name(server).is_some()
    {
        return format!(
            "{} · {operation}",
            codewhale_engine::mcp::model_server_label(server)
        )
        .into();
    }
    qualified.into()
}

pub(crate) async fn parse_mcp_call_arguments<R: Read>(
    arguments: Option<&str>,
    args_file: Option<&Path>,
    mut stdin_reader: R,
) -> Result<Value> {
    if arguments.is_some() && args_file.is_some() {
        bail!("Specify either positional ARGUMENTS or --args-file, not both");
    }

    let raw = if let Some(path) = args_file {
        if path == Path::new("-") {
            let mut buf = String::new();
            stdin_reader
                .read_to_string(&mut buf)
                .context("Failed to read MCP tool arguments from stdin")?;
            buf
        } else {
            tokio::fs::read_to_string(path).await.with_context(|| {
                format!("Failed to read MCP tool arguments from {}", path.display())
            })?
        }
    } else if let Some(inline) = arguments {
        inline.to_string()
    } else {
        return Ok(serde_json::json!({}));
    };

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(serde_json::json!({}));
    }

    let parsed: Value =
        serde_json::from_str(trimmed).context("MCP tool arguments must be valid JSON")?;
    if !parsed.is_object() {
        bail!("MCP tool arguments must be a JSON object");
    }
    Ok(parsed)
}

pub(crate) async fn render_mcp_call_result(
    result: &Value,
    json_mode: bool,
    temp_dir: &Path,
) -> Result<(String, bool)> {
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    if json_mode {
        let rendered = serde_json::to_string_pretty(result)
            .context("Failed to serialize MCP tool result as JSON")?;
        return Ok((rendered, is_error));
    }

    let Some(blocks) = result.get("content").and_then(Value::as_array) else {
        let rendered =
            serde_json::to_string_pretty(result).context("Failed to serialize MCP tool result")?;
        return Ok((rendered, is_error));
    };

    let mut lines = Vec::new();
    for (idx, block) in blocks.iter().enumerate() {
        let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    lines.push(text.to_string());
                }
            }
            "image" | "audio" => {
                let mime = block
                    .get("mimeType")
                    .or_else(|| block.get("mime_type"))
                    .and_then(Value::as_str)
                    .unwrap_or("application/octet-stream");
                if let Some(encoded) = block.get("data").and_then(Value::as_str) {
                    let path = save_binary_attachment(temp_dir, kind, idx, mime, encoded).await?;
                    lines.push(format!("[saved {mime} -> {}]", path.display()));
                } else {
                    lines.push(format!("[{kind} {mime} (no data)]"));
                }
            }
            "resource" => {
                if let Some(resource) = block.get("resource") {
                    if let Some(text) = resource.get("text").and_then(Value::as_str) {
                        lines.push(text.to_string());
                    } else if let Some(blob) = resource.get("blob").and_then(Value::as_str) {
                        let mime = resource
                            .get("mimeType")
                            .or_else(|| resource.get("mime_type"))
                            .and_then(Value::as_str)
                            .unwrap_or("application/octet-stream");
                        let path =
                            save_binary_attachment(temp_dir, "resource", idx, mime, blob).await?;
                        lines.push(format!("[saved {mime} -> {}]", path.display()));
                    } else if let Some(uri) = resource.get("uri").and_then(Value::as_str) {
                        lines.push(format!("[resource {uri}]"));
                    }
                }
            }
            _ => {
                lines.push(serde_json::to_string_pretty(block)?);
            }
        }
    }

    if let Some(structured) = result.get("structuredContent")
        && lines.is_empty()
    {
        lines.push(serde_json::to_string_pretty(structured)?);
    }

    Ok((lines.join("\n"), is_error))
}

fn extension_for_mime(mime: &str) -> &'static str {
    let base = mime.split(';').next().unwrap_or("").trim();
    match base {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/ogg" => "ogg",
        "application/pdf" => "pdf",
        "application/json" => "json",
        "text/plain" => "txt",
        _ => "bin",
    }
}

async fn save_binary_attachment(
    temp_dir: &Path,
    kind: &str,
    index: usize,
    mime: &str,
    base64_data: &str,
) -> Result<PathBuf> {
    let compact: Vec<u8> = base64_data
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&compact)
        .with_context(|| format!("Failed to decode base64 {kind} attachment"))?;
    let out_dir = temp_dir.join("codewhale-mcp");
    tokio::fs::create_dir_all(&out_dir)
        .await
        .with_context(|| format!("Failed to create {}", out_dir.display()))?;
    let safe_kind: String = kind
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    let prefix = if safe_kind.is_empty() {
        "blob"
    } else {
        safe_kind.as_str()
    };
    let ext = extension_for_mime(mime);
    let filename = format!("{prefix}-{}-{index}.{ext}", uuid::Uuid::new_v4().simple());
    let path = out_dir.join(filename);
    tokio::fs::write(&path, &bytes)
        .await
        .with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(path)
}

pub(crate) enum Catalog {
    Resources(Option<String>),
    Prompts {
        name: Option<String>,
        arguments: Option<String>,
    },
}

pub(crate) async fn browse(
    config: &codewhale_runtime::config::Config,
    workspace: &Path,
    plugins: &codewhale_plugins::PluginRegistry,
    network_policy: Option<NetworkPolicyDecider>,
    server: &str,
    catalog: Catalog,
    json: bool,
) -> Result<()> {
    let mut pool = McpPool::from_config_path_with_workspace_and_plugins(
        &config.mcp_config_path(),
        workspace,
        std::sync::Arc::new(plugins.clone()),
    )?
    .for_config(config);
    if let Some(policy) = network_policy {
        pool = pool.with_network_policy(policy);
    }
    let mut output = fetch_catalog(&mut pool, server, catalog)
        .await
        .map_err(|error| {
            let text = if codewhale_engine::mcp::oauth::error_looks_auth_required(&error) {
                codewhale_engine::mcp::oauth::auth_required_login_hint(server)
            } else {
                codewhale_engine::mcp::format_mcp_error_for_display(&error)
            };
            anyhow::anyhow!(crate::plugin_cli_text(&text))
        })?;
    clean_catalog(&mut output);
    let rendered = if json {
        serde_json::to_string_pretty(&output)?
    } else {
        catalog_text(&output)
    };
    println!("{rendered}");
    Ok(())
}

fn prompt_arguments(input: Option<&str>) -> Result<Value> {
    let args: std::collections::BTreeMap<String, String> =
        serde_json::from_str(input.unwrap_or("{}"))
            .context("Prompt arguments must be a JSON object with string values")?;
    Ok(serde_json::to_value(args)?)
}

async fn fetch_catalog(pool: &mut McpPool, server: &str, query: Catalog) -> Result<Value> {
    use serde_json::json;
    let mut output = json!({"server": server});
    let (mut result, field) = match query {
        Catalog::Resources(None) => (
            pool.call_tool_with_decision("list_mcp_resources", json!({"server":server}), None)
                .await?,
            "resources",
        ),
        Catalog::Resources(Some(uri)) => {
            let result = pool
                .call_tool_with_decision(
                    "mcp_read_resource",
                    json!({"server":server, "uri":uri}),
                    None,
                )
                .await?;
            output["uri"] = json!(uri);
            (result, "contents")
        }
        Catalog::Prompts {
            name: None,
            arguments,
        } => {
            if arguments.is_some() {
                bail!("A prompt name is required with --arguments");
            }
            if !pool.tool_allowed("mcp_get_prompt") {
                bail!("MCP prompts are disabled by policy");
            }
            let connection = pool.get_or_connect(server).await?;
            output["prompts"] = serde_json::to_value(connection.prompts())?;
            return Ok(output);
        }
        Catalog::Prompts {
            name: Some(name),
            arguments,
        } => {
            let arguments = prompt_arguments(arguments.as_deref())?;
            let result = pool
                .call_tool_with_decision(
                    "mcp_get_prompt",
                    json!({"server":server, "name":name, "arguments":arguments}),
                    None,
                )
                .await?;
            output["name"] = json!(name);
            if let Some(description) = result.get("description").and_then(Value::as_str) {
                output["description"] = json!(description);
            }
            (result, "messages")
        }
    };
    if !result.get(field).is_some_and(Value::is_array) {
        bail!("The MCP server did not return a {field} array");
    }
    output[field] = result[field].take();
    Ok(output)
}

fn clean_catalog(value: &mut Value) {
    match value {
        Value::String(text) => *text = codewhale_sanitize::redact::redact_secrets(text),
        Value::Array(items) => items.iter_mut().for_each(clean_catalog),
        Value::Object(object) => {
            object.remove("_meta");
            for (key, value) in object {
                if matches!(
                    key.to_ascii_lowercase().as_str(),
                    "authorization" | "access_token" | "refresh_token" | "api_key"
                ) {
                    *value = Value::String("[redacted]".into());
                } else {
                    clean_catalog(value);
                }
            }
        }
        _ => {}
    }
}

fn catalog_text(result: &Value) -> String {
    fn safe(value: &str) -> String {
        value
            .lines()
            .map(crate::plugin_cli_text)
            .collect::<Vec<_>>()
            .join("\n")
    }
    let mut lines = Vec::new();
    for field in ["resources", "prompts", "contents", "messages"] {
        let Some(items) = result.get(field).and_then(Value::as_array) else {
            continue;
        };
        if items.is_empty() {
            return format!("No {field}.");
        }
        for item in items {
            match field {
                "resources" | "prompts" => {
                    let key = if field == "resources" { "uri" } else { "name" };
                    let name = item[key].as_str().unwrap_or_default();
                    let description = item["description"].as_str().unwrap_or_default();
                    lines.push(if description.is_empty() {
                        crate::plugin_cli_text(name)
                    } else {
                        format!(
                            "{}  {}",
                            crate::plugin_cli_text(name),
                            crate::plugin_cli_text(description)
                        )
                    });
                }
                "contents" => {
                    lines.push(item["text"].as_str().map_or_else(
                        || {
                            format!(
                                "[{}]",
                                crate::plugin_cli_text(
                                    item["mimeType"].as_str().unwrap_or("binary")
                                )
                            )
                        },
                        safe,
                    ));
                }
                _ => {
                    let content = &item["content"];
                    let role = crate::plugin_cli_text(item["role"].as_str().unwrap_or("message"));
                    let body = content["text"].as_str().map_or_else(
                        || {
                            format!(
                                "[{}]",
                                crate::plugin_cli_text(
                                    content["type"].as_str().unwrap_or("attachment")
                                )
                            )
                        },
                        safe,
                    );
                    lines.push(format!("{role}  {body}"));
                }
            }
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn computer_use_operator_list_has_friendly_names_and_keeps_operation_boundaries() {
        assert_eq!(
            super::operator_tool_label(
                "mcp_plugin-12-computer-use-computer_list_apps",
                "list_apps"
            ),
            "Computer Use · list_apps"
        );
        assert_eq!(
            super::operator_tool_label("mcp_plugin-4-demo-cloud_sync_list_files", "list_files"),
            "demo/cloud_sync · list_files"
        );
        assert_eq!(
            super::operator_tool_label("mcp_plain_list_files", "list_files"),
            "mcp_plain_list_files"
        );
    }
    use super::*;
    use std::io::Cursor;

    #[test]
    fn browser_launch_is_default_and_can_be_declined_for_one_login() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(subcommand)]
            command: crate::McpCommand,
        }
        let crate::McpCommand::Login(automatic) = Cli::try_parse_from(["mcp", "login", "books"])
            .unwrap()
            .command
        else {
            panic!("expected login")
        };
        assert!(!automatic.no_browser);
        assert!(!automatic.client_secret_stdin);
        assert!(Cli::try_parse_from(["mcp", "login", "books", "--client-secret-stdin"]).is_err());
        let crate::McpCommand::Login(registered) = Cli::try_parse_from([
            "mcp",
            "login",
            "books",
            "--no-browser",
            "--client-secret-stdin",
        ])
        .unwrap()
        .command
        else {
            panic!("expected login")
        };
        assert!(registered.client_secret_stdin);
        let crate::McpCommand::Login(manual) = Cli::try_parse_from([
            "mcp",
            "login",
            "books",
            "--scope",
            "read,search",
            "--no-browser",
        ])
        .unwrap()
        .command
        else {
            panic!("expected login")
        };
        assert_eq!(manual.name, "books");
        assert!(manual.no_browser);
        assert_eq!(manual.scopes, ["read", "search"]);
    }

    #[test]
    fn resources_and_prompts_are_in_the_dispatcher_help_and_parse_exact_targets() {
        use crate::{Cli, Commands, McpCommand};
        use clap::Parser as _;
        let help = crate::forwarded_command("mcp")
            .expect("MCP dispatcher command")
            .render_long_help()
            .to_string();
        for command in ["resources", "prompts"] {
            assert!(
                help.lines()
                    .any(|line| line.split_whitespace().next() == Some(command)),
                "{help}"
            );
            assert!(Cli::try_parse_from(["codewhale", "mcp", command, "books", "--json"]).is_ok());
        }
        let cli = Cli::try_parse_from([
            "codewhale",
            "mcp",
            "resources",
            "books",
            "books://one",
            "--json",
        ])
        .unwrap();
        assert!(matches!(cli.command, Some(Commands::Mcp {
            command: McpCommand::Resources { server, uri: Some(uri), json: true }
        }) if server == "books" && uri == "books://one"));
        let cli = Cli::try_parse_from([
            "codewhale",
            "mcp",
            "prompts",
            "books",
            "quote",
            "--arguments",
            r#"{"title":"one"}"#,
            "--json",
        ])
        .unwrap();
        assert!(matches!(cli.command, Some(Commands::Mcp {
            command: McpCommand::Prompts { server, name: Some(name), arguments: Some(args), json: true }
        }) if server == "books" && name == "quote" && args == r#"{"title":"one"}"#));
        assert!(
            Cli::try_parse_from(["codewhale", "mcp", "prompts", "books", "--arguments", "{}"])
                .is_err()
        );
    }

    #[test]
    fn prompt_arguments_take_string_values_only() {
        assert_eq!(prompt_arguments(None).unwrap(), serde_json::json!({}));
        assert_eq!(
            prompt_arguments(Some(r#"{"item":"abc"}"#)).unwrap()["item"],
            "abc"
        );
        for text in ["null", "[]", r#"{"item":2}"#, r#"{"item":null}"#, "{"] {
            assert!(prompt_arguments(Some(text)).is_err(), "{text}");
        }
    }

    #[tokio::test]
    async fn catalog_queries_respect_the_pool_ceilings() {
        let mut pool = McpPool::new(McpConfig::default()).with_disallowed_tools(
            ["list_mcp_resources", "mcp_read_resource", "mcp_get_prompt"]
                .map(String::from)
                .to_vec(),
        );
        for catalog in [
            Catalog::Resources(None),
            Catalog::Resources(Some("books://one".into())),
            Catalog::Prompts {
                name: None,
                arguments: None,
            },
            Catalog::Prompts {
                name: Some("quote".into()),
                arguments: None,
            },
        ] {
            let error = fetch_catalog(&mut pool, "books", catalog)
                .await
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("disabled by policy") || error.contains("Unknown MCP tool"),
                "{error}"
            );
        }
    }

    #[test]
    fn human_catalog_output_contains_text_without_terminal_sequences_or_opaque_media() {
        let mut prompt = serde_json::json!({
            "server": "books", "name": "quote",
            "messages":[{"role":"user", "content":{"type":"text","text":"hello\u{1b}[31m", "_meta":{"secret":"private"}}}],
        });
        clean_catalog(&mut prompt);
        assert!(prompt["messages"][0]["content"].get("_meta").is_none());
        let text = catalog_text(&prompt);
        assert!(text.contains("hello") && !text.contains('\u{1b}'));
        let resource = serde_json::json!({"contents":[{"text":"first\nsecond"},{"mimeType":"image/png","blob":"opaque"}]});
        assert_eq!(catalog_text(&resource), "first\nsecond\n[image/png]");
        let list = serde_json::json!({"resources":[{"uri":"books://one","description":"First"}]});
        assert_eq!(catalog_text(&list), "books://one  First");
    }

    #[tokio::test]
    async fn parse_arguments_defaults_to_empty_object() {
        let parsed = parse_mcp_call_arguments(None, None, Cursor::new(Vec::<u8>::new()))
            .await
            .expect("default args");
        assert_eq!(parsed, serde_json::json!({}));
    }

    #[tokio::test]
    async fn parse_arguments_rejects_inline_and_file_together() {
        let err = parse_mcp_call_arguments(
            Some("{}"),
            Some(Path::new("-")),
            Cursor::new(Vec::<u8>::new()),
        )
        .await
        .expect_err("must reject both");
        assert!(err.to_string().contains("not both"), "{err}");
    }

    #[tokio::test]
    async fn parse_arguments_reads_stdin_and_file_and_rejects_non_object() {
        let from_stdin = parse_mcp_call_arguments(
            None,
            Some(Path::new("-")),
            Cursor::new(br#"{"query":"rust"}"#.to_vec()),
        )
        .await
        .expect("stdin json");
        assert_eq!(from_stdin, serde_json::json!({"query": "rust"}));

        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("args.json");
        std::fs::write(&file, r#"{"limit":5}"#).expect("write args");
        let from_file = parse_mcp_call_arguments(None, Some(&file), Cursor::new(Vec::<u8>::new()))
            .await
            .expect("file json");
        assert_eq!(from_file, serde_json::json!({"limit": 5}));

        let err = parse_mcp_call_arguments(Some("[1, 2]"), None, Cursor::new(Vec::<u8>::new()))
            .await
            .expect_err("non-object must fail");
        assert!(err.to_string().contains("JSON object"), "{err}");
    }

    #[tokio::test]
    async fn render_result_writes_binary_attachments_and_propagates_is_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let payload = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n");
        let result = serde_json::json!({
            "isError": true,
            "content": [
                { "type": "text", "text": "boom" },
                { "type": "image", "mimeType": "image/png", "data": payload }
            ]
        });

        let (rendered, is_error) = render_mcp_call_result(&result, false, dir.path())
            .await
            .expect("render");
        assert!(is_error);
        assert!(rendered.contains("boom"), "{rendered}");
        assert!(rendered.contains("[saved image/png -> "), "{rendered}");
        assert!(rendered.contains(".png]"), "{rendered}");

        let saved_dir = dir.path().join("codewhale-mcp");
        let entries: Vec<_> = std::fs::read_dir(&saved_dir)
            .expect("saved dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            std::fs::read(entries[0].path()).expect("read saved"),
            b"\x89PNG\r\n"
        );
    }
}
