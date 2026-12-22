use crate::tui::app::App;

pub(super) fn consume_window_reroot_event(
    app: &mut App,
    journal_entries_before: usize,
    rebranch: codewhale_runtime::session_tree::Rebranch,
) -> Option<(&'static str, &'static str)> {
    if app.api_messages.is_empty() {
        return None;
    }
    let cause = app.window_reroot_cause.take();
    let reason = if rebranch.replaced_from_root() {
        Some("first_message_changed")
    } else if rebranch.previous_active == 0 && journal_entries_before > 0 {
        Some("active_path_empty")
    } else {
        None
    };
    reason.map(|reason| (reason, cause.unwrap_or("unattributed")))
}

pub(super) fn record_window_reroot(
    session_id: Option<&str>,
    reason: &str,
    cause: &str,
    previous_window: usize,
    window: usize,
    journal_entries: usize,
) {
    let details = serde_json::json!({
        "session_id": session_id,
        "reason": reason,
        "cause": cause,
        "previous_window": previous_window,
        "window": window,
        "journal_entries": journal_entries,
    });
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || {
            codewhale_runtime::audit::log_sensitive_event("session.window.rerooted", details);
        });
    }
}
