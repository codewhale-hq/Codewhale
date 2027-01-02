use super::{APP_ORIGIN_HOST, RemoteLinks, Url, Value};

/// Read the optional `runUrl` / `computerUrl` advertised on the runner lease.
/// Absent fields yield `None`; present-but-invalid values are dropped (never
/// displayed, never opened) rather than failing the attachment, because a
/// link is a convenience receipt and not part of the ownership contract.
pub(super) fn parse_remote_links(
    runner: &serde_json::Map<String, Value>,
    run_id: &str,
) -> RemoteLinks {
    let run_url = runner
        .get("runUrl")
        .and_then(Value::as_str)
        .and_then(|value| validate_run_url(value, run_id));
    let computer_url = runner
        .get("computerUrl")
        .and_then(Value::as_str)
        .and_then(validate_computer_url);
    RemoteLinks {
        run_url,
        computer_url,
    }
}

/// Parse a web link and accept it only on the Codewhale app origin (or, in
/// debug builds only, a loopback development origin) with no credentials,
/// port, or fragment — the same shape `validate_authorization_url` enforces.
fn app_link_url(value: &str) -> Option<Url> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return None;
    }
    let url = Url::parse(trimmed).ok()?;
    let production_origin =
        url.scheme() == "https" && url.host_str() == Some(APP_ORIGIN_HOST) && url.port().is_none();
    let debug_loopback = cfg!(debug_assertions)
        && url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    if !(production_origin || debug_loopback)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url)
}

/// `/session?run=<runId>` for exactly the attached run; anything else is
/// dropped so the terminal can never send the user to a different session.
fn validate_run_url(value: &str, run_id: &str) -> Option<String> {
    let url = app_link_url(value)?;
    let pairs = url.query_pairs().collect::<Vec<_>>();
    if url.path() != "/session" || pairs.len() != 1 || pairs[0].0 != "run" || pairs[0].1 != run_id {
        return None;
    }
    Some(url.to_string())
}

/// `/settings` (optionally `?section=…`) on the app origin.
fn validate_computer_url(value: &str) -> Option<String> {
    let url = app_link_url(value)?;
    let pairs = url.query_pairs().collect::<Vec<_>>();
    if url.path() != "/settings"
        || pairs.len() > 1
        || pairs.iter().any(|(key, _)| *key != "section")
    {
        return None;
    }
    Some(url.to_string())
}
