use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use clap::Args;
use codewhale_engine::mcp::connector_catalog::{
    self, CatalogAdd, CatalogConnection, ConnectorAuth,
};
use codewhale_mcp::config::{McpServerConfig, McpServerOAuthConfig};
use codewhale_net::network_policy::NetworkPolicyDecider;
use codewhale_runtime::config::Config;

#[derive(Args, Debug, Clone)]
pub(crate) struct McpAddArgs {
    #[arg(
        required_unless_present = "from_catalog",
        help = "Server name (with --from-catalog, defaults to the catalog id)"
    )]
    name: Option<String>,
    /// Command to launch stdio server
    #[arg(long, conflicts_with = "remote")]
    command: Option<String>,
    /// URL for streamable HTTP/SSE server
    #[arg(long, group = "remote")]
    url: Option<String>,
    #[arg(
        long,
        group = "remote",
        value_name = "ID",
        help = "Add a service from `codewhale mcp catalog` by its reviewed address"
    )]
    from_catalog: Option<String>,
    /// Explicit URL transport override. Use "sse" for legacy SSE endpoints.
    #[arg(long, requires = "url", conflicts_with = "from_catalog")]
    transport: Option<String>,
    /// Environment variable containing a bearer token for URL-based servers
    #[arg(long, requires = "remote")]
    bearer_token_env_var: Option<String>,
    /// Pre-registered OAuth client ID, bound to --oauth-issuer
    #[arg(long, requires_all = ["remote", "oauth_issuer"])]
    oauth_client_id: Option<String>,
    #[arg(
        long,
        requires = "remote",
        help = "Exact authorization issuer bound to this OAuth client"
    )]
    oauth_issuer: Option<String>,
    #[arg(
        long,
        requires = "remote",
        help = "HTTPS URL of a hosted OAuth client metadata document"
    )]
    oauth_client_metadata_url: Option<String>,
    /// Exact OAuth resource pin checked against server discovery
    #[arg(long, requires = "remote")]
    oauth_resource: Option<String>,
    /// OAuth scope to request during login. Repeat or comma-separate.
    #[arg(long = "scope", requires = "remote", value_delimiter = ',')]
    scopes: Vec<String>,
    /// Arguments for command-based servers
    #[arg(
        long = "arg",
        allow_hyphen_values = true,
        conflicts_with = "from_catalog"
    )]
    pub(crate) args: Vec<String>,
}

impl McpAddArgs {
    fn has_sign_in_settings(&self) -> bool {
        self.bearer_token_env_var.is_some()
            || self.oauth_client_id.is_some()
            || self.oauth_issuer.is_some()
            || self.oauth_client_metadata_url.is_some()
            || self.oauth_resource.is_some()
            || !self.scopes.is_empty()
    }

    fn apply_sign_in(&self, server: &mut McpServerConfig) {
        server
            .bearer_token_env_var
            .clone_from(&self.bearer_token_env_var);
        server.scopes.clone_from(&self.scopes);
        server.oauth_resource.clone_from(&self.oauth_resource);
        let oauth = McpServerOAuthConfig {
            client_id: self.oauth_client_id.clone(),
            issuer: self.oauth_issuer.clone(),
            client_metadata_url: self.oauth_client_metadata_url.clone(),
            ..Default::default()
        };
        server.oauth = (oauth != McpServerOAuthConfig::default()).then_some(oauth);
    }
}

pub(crate) async fn add_mcp_server(
    config: &Config,
    config_path: &Path,
    network_policy: Option<&NetworkPolicyDecider>,
    args: McpAddArgs,
) -> Result<()> {
    if let Some(id) = args.from_catalog.as_deref() {
        let held = connector_catalog::refreshed(config).await;
        let connection = held.catalog.connection(id).ok_or_else(|| {
            anyhow!("The connector catalog has no `{id}`. Run `codewhale mcp catalog` to see it.")
        })?;
        println!("{}", add_from_catalog(config_path, connection, &args)?);
        return Ok(());
    }
    let name = args
        .name
        .clone()
        .context("Provide a server name for `mcp add`.")?;
    if args.command.is_none() && args.url.is_none() {
        bail!("Provide either --command or --url for `mcp add`.");
    }
    if let Some(transport) = args.transport.as_deref()
        && !transport.trim().eq_ignore_ascii_case("sse")
    {
        bail!("Unsupported MCP transport '{transport}'. Supported values: sse");
    }
    let mut server: McpServerConfig = serde_json::from_value(serde_json::json!({
        "command": args.command,
        "args": args.args,
        "url": args.url,
        "transport": args.transport,
    }))?;
    args.apply_sign_in(&mut server);
    codewhale_engine::mcp::mutate_config(config_path, None, |cfg| {
        codewhale_engine::mcp::insert_new_server(cfg, config_path, name.clone(), server.clone())
    })?;
    println!("Added MCP server '{name}' in {}", config_path.display());
    if server.url.is_some()
        && server.bearer_token_env_var.is_none()
        && codewhale_engine::mcp::oauth::oauth_login_support(&server, network_policy)
            .await
            .is_ok_and(|support| support.is_some())
    {
        println!(
            "OAuth is available for '{name}'. Run `codewhale mcp login {name}` to authenticate."
        );
    }
    Ok(())
}

fn add_from_catalog(
    config_path: &Path,
    connection: &CatalogConnection,
    args: &McpAddArgs,
) -> Result<String> {
    let mut server = connection.server_config()?;
    let settings = connection.token_settings();
    if args.bearer_token_env_var.is_some()
        && settings
            .iter()
            .any(|setting| setting.key != "bearer_token_env_var")
    {
        bail!(
            "{} does not read its token from a bearer header. Add it without `--bearer-token-env-var` to see which settings it needs.",
            connection.name
        );
    }
    args.apply_sign_in(&mut server);
    let (name, mut lines) = match connection.add_to(config_path, args.name.as_deref(), server)? {
        CatalogAdd::AlreadyPresent(name) if args.has_sign_in_settings() => bail!(
            "{} is already set up as MCP server '{name}'. Change its sign-in settings in {}, or run `codewhale mcp remove {name}` first.",
            connection.name,
            config_path.display()
        ),
        CatalogAdd::AlreadyPresent(name) => {
            let line = format!(
                "{} is already set up as MCP server '{name}'.",
                connection.name
            );
            (name, vec![line])
        }
        CatalogAdd::Added(name) => {
            let mut lines = vec![
                format!("Added MCP server '{name}' in {}", config_path.display()),
                format!(
                    "  {} at {} ({})",
                    connection.name,
                    connection.url,
                    super::catalog::check_result(connection)
                ),
            ];
            if !connection.enabled_tools.is_empty() {
                lines.push(format!(
                    "  Starts with these tools only: {}",
                    connection.enabled_tools.join(", ")
                ));
            }
            lines.extend(connection.note.as_ref().map(|note| format!("  {note}")));
            (name, lines)
        }
    };
    lines.push(match (connection.auth, &args.bearer_token_env_var) {
        (_, Some(variable)) => format!("Its access token is read from {variable}."),
        (ConnectorAuth::None, None) => "No sign-in is needed.".to_owned(),
        (ConnectorAuth::Oauth, None) => {
            format!("Sign in to use it: `codewhale mcp login {name}`")
        }
        (ConnectorAuth::Bearer, None) => settings
            .iter()
            .map(|setting| {
                let what = setting.label.as_deref().unwrap_or("access token");
                let prefix = setting.prefix.as_ref().map_or_else(String::new, |prefix| {
                    format!(" The variable's value starts with \"{prefix}\", then the token.")
                });
                format!(
                    "It needs a token ({what}): save it in an environment variable and set `{}` for '{name}' in {} to that variable's name.{prefix}",
                    setting.key,
                    config_path.display()
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    });
    if args.bearer_token_env_var.is_none()
        && let Some(token) = &connection.token
    {
        lines.push(format!("Get one at {}", token.url));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::super::catalog::entry;
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Add {
        #[command(flatten)]
        args: McpAddArgs,
    }

    fn parse(words: &[&str]) -> Result<McpAddArgs, clap::Error> {
        Add::try_parse_from(std::iter::once("add").chain(words.iter().copied()))
            .map(|parsed| parsed.args)
    }

    #[test]
    fn a_catalog_id_stands_in_for_the_name_and_the_address() {
        let bare = parse(&["--from-catalog", "linear"]).unwrap();
        assert_eq!(bare.name, None);
        assert_eq!(bare.from_catalog.as_deref(), Some("linear"));
        let named = parse(&["work", "--from-catalog", "linear", "--scope", "read"]).unwrap();
        assert_eq!(named.name.as_deref(), Some("work"));
        for refused in [
            &[
                "--from-catalog",
                "linear",
                "--url",
                "https://mcp.example.com",
            ][..],
            &["--from-catalog", "linear", "--command", "node"],
            &["--from-catalog", "linear", "--arg", "x"],
            &["--from-catalog", "linear", "--transport", "sse"],
            &["x", "--command", "node", "--url", "https://mcp.example.com"],
            &["x", "--command", "node", "--bearer-token-env-var", "TOKEN"],
            &["--url", "https://mcp.example.com"],
        ] {
            assert!(parse(refused).is_err(), "{refused:?}");
        }
        assert!(
            parse(&[
                "x",
                "--url",
                "https://e.example",
                "--bearer-token-env-var",
                "T"
            ])
            .is_ok()
        );
    }

    #[test]
    fn adding_from_the_catalog_says_what_comes_next() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.json");
        let add = |entry: &CatalogConnection, flags: &[&str]| {
            let mut words = vec!["--from-catalog", entry.id.as_str()];
            words.extend(flags);
            add_from_catalog(&path, entry, &parse(&words).unwrap())
        };
        let servers = || {
            let raw = std::fs::read(&path).unwrap();
            serde_json::from_slice::<serde_json::Value>(&raw).unwrap()["servers"].clone()
        };

        let tracker = entry("tracker", serde_json::json!({"note": "Read the scopes."}));
        let text = add(&tracker, &[]).unwrap();
        for line in [
            "Tracker at https://mcp.tracker.example/mcp (not checked yet)",
            "Read the scopes.",
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
        assert!(
            text.ends_with("Sign in to use it: `codewhale mcp login tracker`"),
            "{text}"
        );
        assert_eq!(servers()["tracker"]["url"], tracker.url);

        let shop = entry(
            "shop",
            serde_json::json!({
                "auth": "none", "status": "qualified", "checkedAt": "2026-12-27T17:41:18.335Z",
                "enabledTools": ["search_catalog", "get_product"]
            }),
        );
        let text = add(&shop, &[]).unwrap();
        for line in [
            "checked 2026-12-27",
            "Starts with these tools only: search_catalog, get_product",
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
        assert!(text.ends_with("No sign-in is needed."), "{text}");
        assert_eq!(
            servers()["shop"]["enabled_tools"],
            serde_json::json!(["search_catalog", "get_product"])
        );

        let forge = entry("forge", serde_json::json!({"auth": "bearer"}));
        let text = add(&forge, &[]).unwrap();
        assert!(text.contains("bearer_token_env_var"), "{text}");
        assert!(!text.contains("mcp login"), "{text}");
        let with_token = ["--bearer-token-env-var", "FORGE_TOKEN"];
        let again = add(&forge, &with_token).unwrap_err().to_string();
        assert!(again.contains("already set up"), "{again}");
        std::fs::remove_file(&path).unwrap();
        let text = add(&forge, &with_token).unwrap();
        assert!(
            text.ends_with("Its access token is read from FORGE_TOKEN."),
            "{text}"
        );
        assert_eq!(servers()["forge"]["bearer_token_env_var"], "FORGE_TOKEN");

        let keyed = entry(
            "keyed",
            serde_json::json!({"auth": "bearer", "token": {
                "url": "https://keyed.example/keys",
                "headers": [
                    {"name": "X-Api-Key", "label": "API key"},
                    {"name": "X-App-Key", "label": "App key", "scheme": "Token"}
                ]
            }}),
        );
        assert!(add(&keyed, &with_token).is_err());
        assert!(servers()["keyed"].is_null());
        let text = add(&keyed, &[]).unwrap();
        for part in [
            "(API key)",
            "`env_headers.X-Api-Key`",
            "`env_headers.X-App-Key`",
            "starts with \"Token \"",
            "Get one at https://keyed.example/keys",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(!text.contains("bearer_token_env_var"), "{text}");
        assert!(
            add(&forge, &[])
                .unwrap()
                .starts_with("Forge is already set up as MCP server 'forge'.")
        );
    }
}
