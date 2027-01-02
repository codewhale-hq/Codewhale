use std::path::Path;

use codewhale_engine::mcp::connector_catalog::{
    self, CatalogAdd, CatalogConnection, ConnectorAuth,
};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_runtime::config::Config;

pub(crate) async fn refresh_connector_catalog(config: &Config) {
    let held = connector_catalog::load().await;
    connector_catalog::spawn_refresh(config, &held);
}

pub(crate) fn add_catalog_connection(
    locale: Locale,
    config_path: &Path,
    connection: &CatalogConnection,
) -> anyhow::Result<(String, bool)> {
    let say = |id: MessageId, server: &str| {
        tr(locale, id)
            .replace("{name}", &connection.name)
            .replace("{server}", server)
    };
    let server = match connection.add_to(config_path, None, connection.server_config()?)? {
        CatalogAdd::AlreadyPresent(server) => {
            return Ok((say(MessageId::McpCatalogAlreadyAdded, &server), false));
        }
        CatalogAdd::Added(server) => server,
    };
    let mut lines =
        vec![say(MessageId::McpCatalogAdded, &server).replace("{url}", &connection.url)];
    if !connection.enabled_tools.is_empty() {
        lines.push(
            tr(locale, MessageId::CmdPluginPageOnlyTools)
                .replace("{names}", &connection.enabled_tools.join(", ")),
        );
    }
    match connection.auth {
        ConnectorAuth::None => {}
        ConnectorAuth::Oauth => lines.push(
            say(MessageId::McpRetryNeedsLogin, &server)
                .replace("{command}", &format!("/mcp login {server}")),
        ),
        ConnectorAuth::Bearer => {
            for setting in connection.token_settings() {
                let name = setting.label.as_ref().map_or_else(
                    || connection.name.clone(),
                    |label| format!("{} ({label})", connection.name),
                );
                lines.push(
                    tr(locale, MessageId::McpCatalogTokenNext)
                        .replace("{name}", &name)
                        .replace("{server}", &server)
                        .replace("{setting}", &setting.key)
                        .replace("{path}", &config_path.display().to_string())
                        .replace("{restart_command}", "/mcp restart"),
                );
                if let Some(prefix) = &setting.prefix {
                    lines.push(
                        tr(locale, MessageId::McpCatalogTokenPrefix).replace("{prefix}", prefix),
                    );
                }
            }
            if let Some(token) = &connection.token {
                lines
                    .push(tr(locale, MessageId::CmdPluginPageWebsite).replace("{url}", &token.url));
            }
        }
    }
    Ok((lines.join("\n"), true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_cli::catalog_entry as entry;

    #[test]
    fn an_added_service_names_its_tools_and_the_next_step() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.json");
        let add = |locale, entry: &CatalogConnection| {
            add_catalog_connection(locale, &path, entry).unwrap()
        };
        let tracker = entry(
            "tracker",
            serde_json::json!({"enabledTools": ["find_issue"]}),
        );
        let (text, added) = add(Locale::En, &tracker);
        assert!(added);
        for part in [
            "https://mcp.tracker.example/mcp",
            "find_issue",
            "/mcp login tracker",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        let (text, added) = add(Locale::En, &tracker);
        assert!(!added, "{text}");
        assert!(text.contains("Tracker"), "{text}");

        for (index, locale) in Locale::shipped_complete().iter().enumerate() {
            let forge = entry(
                &format!("forge-{index}"),
                serde_json::json!({"auth": "bearer"}),
            );
            let (text, _) = add(*locale, &forge);
            assert!(text.contains("bearer_token_env_var"), "{text}");
            let keyed = entry(
                &format!("keyed-{index}"),
                serde_json::json!({"auth": "bearer", "token": {
                    "url": "https://keyed.example/keys",
                    "headers": [{"name": "X-Api-Key", "scheme": "Token", "label": "API key"}]
                }}),
            );
            let (keyed, _) = add(*locale, &keyed);
            for part in [
                "(API key)",
                "env_headers.X-Api-Key",
                "\"Token \"",
                "https://keyed.example/keys",
            ] {
                assert!(keyed.contains(part), "{}: {part}\n{keyed}", locale.tag());
            }
            assert!(!keyed.contains(['{', '}']), "{}: {keyed}", locale.tag());
            assert!(text.contains("/mcp restart"), "{text}");
            assert!(!text.contains(['{', '}']), "{}: {text}", locale.tag());
        }
    }
}
