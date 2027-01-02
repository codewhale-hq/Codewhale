use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use codewhale_engine::mcp::connector_catalog::{
    self, CatalogConnection, CatalogListing, ConnectorAuth, ConnectorCatalog,
};
use codewhale_runtime::config::Config;

pub(crate) struct CatalogView {
    query: String,
    all: bool,
    json: bool,
}

impl CatalogView {
    pub(crate) fn new(query: &[String], all: bool, json: bool) -> Self {
        Self {
            query: query.join(" ").trim().to_owned(),
            all: all || json,
            json,
        }
    }

    fn is_featured_only(&self) -> bool {
        self.query.is_empty() && !self.all
    }

    fn select(&self, catalog: &ConnectorCatalog) -> Vec<CatalogConnection> {
        if self.json && self.query.is_empty() {
            return catalog.connections.clone();
        }
        let shown = if self.is_featured_only() {
            catalog.suggested()
        } else {
            catalog.search(&self.query)
        };
        shown.into_iter().cloned().collect()
    }
}

pub(crate) async fn list_catalog(
    config: &Config,
    config_path: &Path,
    workspace: &Path,
    plugins: &codewhale_plugins::PluginRegistry,
    view: CatalogView,
) -> Result<()> {
    let mut held = connector_catalog::refreshed(config).await;
    let configured = codewhale_engine::mcp::load_config_with_workspace_and_plugins(
        config_path,
        workspace,
        plugins,
    )
    .unwrap_or_else(|error| {
        eprintln!("warning: cannot tell which connectors are set up: {error:#}");
        codewhale_mcp::config::McpConfig::default()
    });
    let total = held.catalog.connections.len();
    held.catalog.connections = view.select(&held.catalog);
    let listing = held.listing(&configured.servers);
    if view.json {
        println!("{}", serde_json::to_string_pretty(&listing)?);
    } else {
        print!("{}", catalog_text(&listing, &view, total));
    }
    Ok(())
}

pub(super) fn check_result(connection: &CatalogConnection) -> String {
    connection.checked_on().map_or_else(
        || "not checked yet".to_owned(),
        |date| format!("checked {date}"),
    )
}

fn catalog_text(listing: &CatalogListing, view: &CatalogView, total: usize) -> String {
    let shown = listing.connections.len();
    let query = &view.query;
    if shown == 0 {
        return format!(
            "No connector matches \"{query}\". Run `codewhale mcp catalog --all` to see all {total}.\n"
        );
    }
    let mut text = if view.is_featured_only() {
        format!("Featured connectors ({shown} of {total}):\n")
    } else if query.is_empty() {
        format!("Connectors ({total}):\n")
    } else {
        format!("Connectors that match \"{query}\" ({shown} of {total}):\n")
    };
    for row in &listing.connections {
        let connection = &row.connection;
        let sign_in = match connection.auth {
            ConnectorAuth::None => "no sign-in",
            ConnectorAuth::Oauth => "sign-in needed",
            ConnectorAuth::Bearer => "access token needed",
        };
        let set_up = if row.configured {
            let names: Vec<&str> = row.servers.iter().map(String::as_str).collect();
            format!(", set up as {}", names.join(" and "))
        } else {
            String::new()
        };
        let _ = writeln!(
            text,
            "  - {} [{}, {sign_in}, {}{set_up}] {}: {}",
            connection.id,
            connection.category,
            check_result(connection),
            connection.name,
            connection.summary
        );
    }
    let as_of = match (listing.confirmed_at, listing.source.committed_at) {
        (Some(at), _) => format!(
            "The Codewhale service confirmed this list on {} UTC.",
            at.format("%Y-%m-%d %H:%M")
        ),
        (None, Some(at)) => format!(
            "This list came with this version of Codewhale and is from {}.",
            at.date_naive()
        ),
        (None, None) => "This list came with this version of Codewhale.".to_owned(),
    };
    let _ = write!(
        text,
        "\nChecked: on that date a released Codewhale connected, listed the tools, read data, reconnected and signed out where there is a sign-in.\n{as_of}\n"
    );
    if view.is_featured_only() {
        text.push_str(
            "Search all of them with `codewhale mcp catalog <word>`, or list them with `--all`.\n",
        );
    }
    text.push_str("Add one with `codewhale mcp add --from-catalog <id>`.\n");
    text
}

#[cfg(test)]
pub(crate) fn entry(id: &str, change: serde_json::Value) -> CatalogConnection {
    let mut name = id.to_owned();
    name[..1].make_ascii_uppercase();
    let mut entry = serde_json::json!({
        "id": id, "name": name, "url": format!("https://mcp.{id}.example/mcp"),
        "auth": "oauth", "status": "needs-sign-in", "category": "dev",
        "summary": "Find and update issues.", "docs": "https://docs.example/mcp"
    });
    for (key, value) in change.as_object().unwrap() {
        entry[key] = value.clone();
    }
    serde_json::from_value(entry).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::mcp::connector_catalog::{
        CatalogOrigin, CatalogSource, ListedConnection,
    };

    fn view(query: &str, all: bool, json: bool) -> CatalogView {
        CatalogView::new(&[query.to_owned()], all, json)
    }

    fn source() -> CatalogSource {
        CatalogSource {
            repository: "https://example.com/marketplace".to_owned(),
            commit: "b".repeat(40),
            committed_at: "2026-12-26T10:00:00Z".parse().ok(),
        }
    }

    #[test]
    fn the_list_says_what_was_checked_what_signs_in_and_what_is_set_up() {
        let row = |connection: CatalogConnection, servers: &[&str]| ListedConnection {
            connection,
            configured: !servers.is_empty(),
            servers: servers.iter().map(ToString::to_string).collect(),
        };
        let checked = serde_json::json!({
            "auth": "none", "status": "qualified", "checkedAt": "2026-12-27T17:41:35.573Z",
            "category": "docs", "summary": "Search web pages."
        });
        let mut listing = CatalogListing {
            schema: 1,
            revision: "a".repeat(64),
            source: source(),
            origin: CatalogOrigin::Bundled,
            confirmed_at: None,
            connections: vec![
                row(entry("exa", checked), &[]),
                row(entry("forge", serde_json::json!({"auth": "bearer"})), &[]),
                row(entry("tracker", serde_json::json!({})), &["issues", "work"]),
            ],
            withheld: Default::default(),
        };
        let text = catalog_text(&listing, &view("", false, false), 90);
        for line in [
            "Featured connectors (3 of 90):\n",
            "  - exa [docs, no sign-in, checked 2026-12-27] Exa: Search web pages.\n",
            "  - forge [dev, access token needed, not checked yet] Forge: Find and update issues.\n",
            "  - tracker [dev, sign-in needed, not checked yet, set up as issues and work] Tracker: ",
            "This list came with this version of Codewhale and is from 2026-12-26.\n",
            "codewhale mcp catalog <word>",
            "codewhale mcp add --from-catalog <id>",
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
        listing.confirmed_at = "2026-12-28T09:05:59Z".parse().ok();
        let text = catalog_text(&listing, &view("data", false, false), 90);
        for line in [
            "Connectors that match \"data\" (3 of 90):\n",
            "The Codewhale service confirmed this list on 2026-12-28 09:05 UTC.",
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
        assert!(!text.contains("--all"), "{text}");

        listing.connections.clear();
        assert_eq!(
            catalog_text(&listing, &view("zzz", false, false), 90),
            "No connector matches \"zzz\". Run `codewhale mcp catalog --all` to see all 90.\n"
        );
    }

    #[test]
    fn a_plain_list_is_the_featured_services_and_json_is_everything() {
        let catalog = ConnectorCatalog {
            revision: "a".repeat(64),
            source: source(),
            connections: vec![
                entry("ledger", serde_json::json!({"category": "finance"})),
                entry("tracker", serde_json::json!({"featured": true})),
            ],
            withheld: Default::default(),
        };
        let shown = |view: CatalogView| -> Vec<String> {
            view.select(&catalog)
                .into_iter()
                .map(|connection| connection.id)
                .collect()
        };
        assert_eq!(shown(view("", false, false)), ["tracker"]);
        assert_eq!(shown(view("", true, false)), ["tracker", "ledger"]);
        assert_eq!(shown(view("", false, true)), ["ledger", "tracker"]);
        assert_eq!(shown(view("finance", false, false)), ["ledger"]);
        assert_eq!(shown(view("finance", false, true)), ["ledger"]);
    }
}
