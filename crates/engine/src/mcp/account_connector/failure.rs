use codewhale_account_cli::connectors::ConnectorRefusal;
use reqwest::StatusCode;
use serde_json::Value;

const MESSAGE_CHARS: usize = 400;
const CODE_CHARS: usize = 80;

const SIGN_IN: &str = "Sign in to Codewhale again with `codewhale login` or from the app.";
const RECONNECT: &str = "Reconnect that service in the Codewhale app, then try again.";
const LATER: &str = "Try again in a few minutes.";
const SEARCH_AGAIN: &str = "Search for the tool again; the account's tools may have changed.";
const CHECK_FIRST: &str =
    "The call may still finish. Check it in the Codewhale app before trying again.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountConnectorError {
    message: String,
    code: Option<String>,
    next: Option<&'static str>,
}

impl std::fmt::Display for AccountConnectorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = self.message.trim_end_matches('.');
        f.write_str(message)?;
        if let Some(code) = &self.code {
            write!(f, " ({code})")?;
        }
        if self.code.is_some() || !message.ends_with(['!', '?', '…']) {
            f.write_str(".")?;
        }
        if let Some(next) = self.next {
            write!(f, " {next}")?;
        }
        Ok(())
    }
}

impl std::error::Error for AccountConnectorError {}

impl AccountConnectorError {
    fn plain(message: &str, next: Option<&'static str>) -> Self {
        Self {
            message: message.to_owned(),
            code: None,
            next,
        }
    }

    pub(crate) fn signed_out() -> Self {
        Self::plain(
            "Account connectors require an enrolled device and approval for this project, or an explicit runtime grant",
            Some(
                "For device setup, start Codewhale with CODEWHALE_DEVICE_ENROLLMENT=1, use /login and review this project in /mcp.",
            ),
        )
    }

    pub(crate) fn switched_off() -> Self {
        Self::plain(
            "Your account's connectors are turned off on this computer",
            Some("Turn them on with /mcp enable codewhale-account."),
        )
    }

    pub(crate) fn unknown_tool(name: &str) -> Self {
        Self {
            message: format!(
                "The account has no tool named {}",
                shown(name, CODE_CHARS).unwrap_or_default()
            ),
            code: None,
            next: Some(SEARCH_AGAIN),
        }
    }

    pub(crate) fn changed() -> Self {
        Self::plain(
            "The signed-in Codewhale account changed while this was running",
            Some("Try the call again."),
        )
    }

    pub(crate) fn unavailable(problem: &str) -> Self {
        Self {
            message: shown(problem, MESSAGE_CHARS)
                .unwrap_or_else(|| "Your account's connectors are not available".to_owned()),
            code: None,
            next: None,
        }
    }

    pub(super) fn may_pass(&self) -> bool {
        self.next == Some(LATER)
    }

    pub(super) fn explained_by(self, cause: &anyhow::Error) -> Self {
        match cause.downcast_ref::<Self>() {
            Some(cause) if cause.may_pass() => cause.clone(),
            Some(cause) => Self {
                next: cause.next.or(self.next),
                ..self
            },
            None => self,
        }
    }

    pub(super) fn was_turned_away(&self, status: StatusCode) -> bool {
        status == StatusCode::SERVICE_UNAVAILABLE && self.code.is_some()
    }

    pub(crate) fn withheld() -> Self {
        Self::plain(
            "This message did not come from the owner of these connectors, so they are not used in this turn",
            Some("Continue without them, or ask the owner to send the request."),
        )
    }

    pub(crate) fn redefined() -> Self {
        Self::plain(
            "This tool changed on the account after the call was checked, so it was not sent",
            Some("Call it again to have it checked as it is now."),
        )
    }

    pub(crate) fn already_sent() -> Self {
        Self::plain(
            "This call was already sent once, and one approval covers one call",
            Some(CHECK_FIRST),
        )
    }

    pub(crate) fn interrupted() -> Self {
        Self::plain(
            "The connection to Codewhale was interrupted",
            Some(CHECK_FIRST),
        )
    }

    pub(super) fn after_sending(error: anyhow::Error) -> Self {
        match error.downcast::<Self>() {
            Ok(known) => known.unsettled(),
            Err(_) => Self::interrupted(),
        }
    }

    pub(super) fn unsettled(self) -> Self {
        Self {
            next: Some(CHECK_FIRST),
            ..self
        }
    }

    pub(crate) fn misconfigured() -> Self {
        Self::plain(
            "Your account's connectors are built in and take no settings of their own",
            Some("Turn them off or on with /mcp disable or /mcp enable codewhale-account."),
        )
    }

    pub(crate) fn unchecked() -> Self {
        Self::plain(
            "This connector call was not checked for approval, so it was not sent",
            Some("Request this action in a session where you can review it."),
        )
    }

    pub(crate) fn needs_trust() -> Self {
        Self::plain(
            "This account connector needs approval for each call. The folder is not trusted for this caller or nobody is here to confirm.",
            Some("Review this call in an open, trusted session."),
        )
    }

    pub(crate) fn timed_out() -> Self {
        Self::plain("Codewhale did not answer in time", Some(CHECK_FIRST))
    }

    pub(super) fn from_transport(error: &reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::timed_out()
        } else if error.is_connect() {
            Self::plain("Codewhale could not be reached", Some(LATER))
        } else {
            Self::interrupted()
        }
    }

    pub(super) fn from_refusal(refusal: &ConnectorRefusal) -> Self {
        match refusal {
            ConnectorRefusal::SignedOut => Self::signed_out(),
            ConnectorRefusal::Changed => Self::changed(),
            ConnectorRefusal::Denied => Self::plain(&refusal.to_string(), Some(SIGN_IN)),
            ConnectorRefusal::Unreachable(_) => Self::plain(&refusal.to_string(), Some(LATER)),
        }
    }

    pub(super) fn from_grant_refusal() -> Self {
        Self::plain(
            "Codewhale took back this computer's access to the account's connectors",
            Some("It is given again with the owner's next message."),
        )
    }

    pub(super) fn from_http(status: StatusCode, body: &str) -> Self {
        let body = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
        let error = &body["error"];
        let message = [error, &error["message"], &body["message"]]
            .into_iter()
            .find_map(Value::as_str)
            .and_then(|text| shown(text, MESSAGE_CHARS))
            .unwrap_or_else(|| format!("Codewhale answered with HTTP {}", status.as_u16()));
        let code = code_of(&[
            &body["code"],
            &body["details"]["code"],
            &error["data"]["code"],
            &error["code"],
        ]);
        Self {
            next: next_step(code.as_deref(), Some(status)),
            message,
            code,
        }
    }

    pub(crate) fn from_rpc(error: &Value) -> Self {
        let code = code_of(&[&error["data"]["code"], &error["code"]]);
        Self {
            message: error["message"]
                .as_str()
                .and_then(|text| shown(text, MESSAGE_CHARS))
                .unwrap_or_else(|| "Codewhale refused the request".to_owned()),
            next: next_step(code.as_deref(), None),
            code,
        }
    }
}

fn code_of(candidates: &[&Value]) -> Option<String> {
    candidates.iter().find_map(|value| match value {
        Value::String(code) => shown(code, CODE_CHARS).filter(|code| {
            code.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        }),
        Value::Number(code) => Some(code.to_string()),
        _ => None,
    })
}

fn shown(text: &str, limit: usize) -> Option<String> {
    let words = text
        .split(|character: char| character.is_control() || character.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let safe = without_secrets(&words);
    let mut bounded: String = safe.chars().take(limit).collect();
    if safe.chars().count() > limit {
        bounded.push('…');
    }
    (!bounded.is_empty()).then_some(bounded)
}

fn without_secrets(text: &str) -> String {
    const KEY: &str = "cwc_key_";
    let mut safe = codewhale_sanitize::sanitize::sanitize_text(text);
    while let Some(start) = safe.find(KEY) {
        let length = safe[start..]
            .find(|character: char| {
                !character.is_ascii_alphanumeric() && !matches!(character, '_' | '-')
            })
            .unwrap_or(safe.len() - start);
        safe.replace_range(start..start + length, "[redacted]");
    }
    safe
}

fn next_step(code: Option<&str>, status: Option<StatusCode>) -> Option<&'static str> {
    let code = code.unwrap_or_default();
    if code.contains("reconnect") {
        return Some(RECONNECT);
    }
    if code == "-32603" {
        return Some(CHECK_FIRST);
    }
    if status
        .is_some_and(|status| status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error())
    {
        return Some(LATER);
    }
    if matches!(
        status,
        Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
    ) || code == "-32001"
    {
        return Some(SIGN_IN);
    }
    (code == "-32602").then_some(SEARCH_AGAIN)
}

pub(crate) fn explains(error: &anyhow::Error) -> bool {
    error.downcast_ref::<AccountConnectorError>().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_platforms_own_words_and_code_come_through_with_what_to_do_next() {
        for (error, expected) in [
            (
                AccountConnectorError::from_rpc(&json!({
                    "code": -32000,
                    "message": "Reconnect this app before using it.",
                    "data": {"code": "connector_oauth_reconnect_required"}
                })),
                "Reconnect this app before using it (connector_oauth_reconnect_required). \
                 Reconnect that service in the Codewhale app, then try again.",
            ),
            (
                AccountConnectorError::from_rpc(
                    &json!({"code": -32602, "message": "Unknown tool: crm__gone"}),
                ),
                "Unknown tool: crm__gone (-32602). \
                 Search for the tool again; the account's tools may have changed.",
            ),
            (
                AccountConnectorError::from_http(
                    StatusCode::SERVICE_UNAVAILABLE,
                    r#"{"error":"Plugins are unavailable.","code":"connector_registry_unavailable"}"#,
                ),
                "Plugins are unavailable (connector_registry_unavailable). \
                 Try again in a few minutes.",
            ),
            (
                AccountConnectorError::from_http(
                    StatusCode::FORBIDDEN,
                    r#"{"error":{"message":"Use your own session","code":"interactive_session_required"}}"#,
                ),
                "Use your own session (interactive_session_required). \
                 Sign in to Codewhale again with `codewhale login` or from the app.",
            ),
            (
                AccountConnectorError::from_http(StatusCode::BAD_GATEWAY, "<html>"),
                "Codewhale answered with HTTP 502. Try again in a few minutes.",
            ),
        ] {
            assert_eq!(error.to_string(), expected);
        }
    }

    #[test]
    fn a_message_is_bounded_and_carries_no_control_characters_or_secrets() {
        let secret = format!("cwc_key_{}_{}", "a".repeat(24), "B".repeat(43));
        let error = AccountConnectorError::from_rpc(&json!({
            "code": -32000,
            "message": format!("line\u{1b}[31m one\nBearer {secret} key={secret}, ({secret}) {}", "word ".repeat(200)),
            "data": {"code": "bad code\u{7}"}
        }));
        let text = error.to_string();
        assert!(!text.chars().any(char::is_control), "{text:?}");
        assert!(!text.contains(&secret), "{text}");
        assert!(text.chars().count() < 460, "{text}");
        assert!(text.contains("(-32000)"), "{text}");
    }
}
