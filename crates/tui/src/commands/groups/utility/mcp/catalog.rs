use std::fmt::Write as _;

use codewhale_command_contract::facets::CommandPresentationContext;
use codewhale_engine::mcp::connector_catalog::{
    CatalogConnection, ConnectorAuth, ConnectorCatalog,
};

use super::review_page;
use crate::commands::CommandResult;
use crate::commands::groups::plugins::overview;

const MAX_ROWS: usize = 40;

pub(super) fn find<'a>(catalog: &'a ConnectorCatalog, id: &str) -> Option<&'a CatalogConnection> {
    let id = id.to_ascii_lowercase();
    catalog.connection(match id.as_str() {
        "hf" | "hugging-face" => "huggingface",
        "gh" => "github",
        id => id,
    })
}

pub(super) fn suggestions_text(
    presentation: &dyn CommandPresentationContext,
    catalog: &ConnectorCatalog,
) -> String {
    services_text(
        presentation,
        &catalog.suggested(),
        catalog.connections.len(),
        "<word>",
    )
}

pub(super) fn search_text(
    presentation: &dyn CommandPresentationContext,
    catalog: &ConnectorCatalog,
    query: &str,
) -> String {
    let found = catalog.search(query);
    if found.is_empty() {
        return overview::line(
            presentation,
            "mcp_catalog_no_match",
            &[("query", query), ("list_command", "/mcp recommendations")],
        );
    }
    services_text(
        presentation,
        &found,
        found.len(),
        &format!("{query} <word>"),
    )
}

fn services_text(
    presentation: &dyn CommandPresentationContext,
    services: &[&CatalogConnection],
    total: usize,
    search: &str,
) -> String {
    let mut text = overview::line(
        presentation,
        "mcp_catalog_heading",
        &[
            ("show_command", "/mcp recommendations <id>"),
            ("add_command", "/mcp add recommended <id>"),
        ],
    );
    let shown = services.len().min(MAX_ROWS);
    for connection in &services[..shown] {
        let _ = write!(
            text,
            "\n• {} — {}. {}\n  {}",
            connection.id,
            connection.name,
            connection.summary,
            standing(presentation, connection)
        );
    }
    if shown < total {
        text.push_str("\n\n");
        text.push_str(&overview::line(
            presentation,
            "mcp_catalog_shown",
            &[
                ("shown", &shown.to_string()),
                ("total", &total.to_string()),
                ("search_command", &format!("/mcp recommendations {search}")),
            ],
        ));
    }
    text
}

pub(super) fn review_service(
    presentation: &dyn CommandPresentationContext,
    connection: &CatalogConnection,
) -> CommandResult {
    let line =
        |key: &str, replacements: &[(&str, &str)]| overview::line(presentation, key, replacements);
    let mut purpose = vec![connection.summary.clone()];
    purpose.extend(connection.note.clone());
    purpose.push(line(
        "cmd_plugin_page_website",
        &[("url", connection.docs.as_str())],
    ));
    let mut access = vec![
        line(
            "cmd_plugin_page_connects_to",
            &[("hosts", connection.url.as_str())],
        ),
        standing(presentation, connection),
    ];
    if !connection.enabled_tools.is_empty() {
        access.push(line(
            "cmd_plugin_page_only_tools",
            &[("names", connection.enabled_tools.join(", ").as_str())],
        ));
    }
    access.push(line("cmd_plugin_page_tool_approval", &[]));
    review_page(
        presentation,
        &connection.name,
        &purpose,
        &access,
        None,
        format!("/mcp add recommended {} {}", connection.id, connection.url),
    )
}

fn standing(
    presentation: &dyn CommandPresentationContext,
    connection: &CatalogConnection,
) -> String {
    let sign_in = match connection.auth {
        ConnectorAuth::None => "mcp_catalog_no_sign_in",
        ConnectorAuth::Oauth => "mcp_catalog_sign_in",
        ConnectorAuth::Bearer => "mcp_catalog_token",
    };
    let checked = connection.checked_on().map_or_else(
        || overview::line(presentation, "mcp_catalog_not_checked", &[]),
        |date| {
            overview::line(
                presentation,
                "mcp_catalog_checked",
                &[("date", &date.to_string())],
            )
        },
    );
    format!("{} · {checked}", overview::line(presentation, sign_in, &[]))
}
