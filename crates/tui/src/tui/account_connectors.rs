use codewhale_engine::mcp::account_connector::{AccountFollowUp, ConnectionNeed};
use codewhale_engine::tools::spec::{ToolError, ToolResult};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_ratatui::visible_text;

use crate::tui::app::{App, StatusToastLevel};
use crate::tui::history::HistoryCell;

const RECENT_CELLS: usize = 12;

fn follow_up_line(follow_up: &AccountFollowUp, locale: Locale) -> String {
    let asked = match follow_up.action {
        ConnectionNeed::SignIn => MessageId::AccountConnectorNeedsSignIn,
        ConnectionNeed::NewKey => MessageId::AccountConnectorNeedsKey,
        ConnectionNeed::Check => MessageId::AccountConnectorNeedsCheck,
    };
    let line =
        tr(locale, asked).replace("{connection}", &visible_text(&follow_up.connection, false));
    let mark = codewhale_tui_kit::glyphs::ATTENTION;
    match &follow_up.url {
        Some(url) => format!("{mark} {line} — {url}"),
        None => format!("{mark} {line}"),
    }
}

pub(crate) fn note_follow_up(
    app: &mut App,
    tool: &str,
    result: &Result<ToolResult, ToolError>,
) -> bool {
    let follow_up = result
        .as_ref()
        .ok()
        .and_then(|output| AccountFollowUp::of(tool, output.metadata.as_ref()));
    let Some(follow_up) = follow_up else {
        return false;
    };
    let line = follow_up_line(&follow_up, app.ui_locale);
    let said =
        |cell: &HistoryCell| matches!(cell, HistoryCell::System { content } if *content == line);
    if app.history.iter().rev().take(RECENT_CELLS).any(said) {
        return false;
    }
    app.push_status_toast(line.clone(), StatusToastLevel::Warning, Some(12_000));
    app.add_message(HistoryCell::System { content: line });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(action: &str, url: Option<&str>) -> Result<ToolResult, ToolError> {
        Ok(
            ToolResult::success("Nothing was sent.").with_metadata(json!({
                "account_connector": {
                    "status": "sign_in_required",
                    "invocation_id": "inv_1",
                    "connection": "Linear",
                    "connector_id": "linear",
                    "action": action,
                    "url": url,
                }
            })),
        )
    }

    const TOOL: &str = "mcp_codewhale-account_linear__list";

    #[test]
    fn a_connection_that_needs_its_owner_is_one_line_with_the_address() {
        let options = crate::tui::test_support::test_tui_options("/tmp/project");
        let mut app = crate::tui::test_support::test_app_with_options(options);
        let address = "https://app.example/connectors";
        assert!(note_follow_up(
            &mut app,
            TOOL,
            &answer("sign_in", Some(address))
        ));
        let shown = |app: &App| {
            app.history
                .iter()
                .filter_map(|cell| match cell {
                    HistoryCell::System { content } => Some(content.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shown(&app),
            ["◆ Linear: sign in again — https://app.example/connectors"]
        );
        assert!(!note_follow_up(
            &mut app,
            TOOL,
            &answer("sign_in", Some(address))
        ));
        assert!(note_follow_up(&mut app, TOOL, &answer("new_key", None)));
        assert_eq!(shown(&app).last().unwrap(), "◆ Linear: replace its key");
        let other = "mcp_other_linear__list";
        assert!(!note_follow_up(
            &mut app,
            other,
            &answer("check", Some(address))
        ));
        assert_eq!(shown(&app).len(), 2);
    }
}
