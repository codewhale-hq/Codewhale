use super::{Locale, MessageId, TaskPanelEntry, tr};

/// A shell entry's command, without the `shell: ` prefix; its id when the
/// command is empty.
pub(super) fn shell_command(entry: &TaskPanelEntry) -> String {
    let command = entry
        .prompt_summary
        .strip_prefix("shell: ")
        .unwrap_or(entry.prompt_summary.as_str())
        .trim();
    if command.is_empty() {
        entry.id.clone()
    } else {
        codewhale_app_server::exec_agent::summarize_tool_output(command).replace(['\n', '\r'], " ")
    }
}

/// How a finished shell ended, the same words its notice uses.
pub(super) fn finished_shell_outcome(locale: Locale, entry: &TaskPanelEntry) -> String {
    let exit = entry
        .exit_code
        .map(|code| tr(locale, MessageId::BackgroundExitCode).replace("{code}", &code.to_string()));
    match entry.status.as_str() {
        "completed" => {
            let took = entry
                .duration_ms
                .map(|ms| format!(" · {}", codewhale_engine::agent_roster::format_duration(ms)))
                .unwrap_or_default();
            format!(
                "{}{took}",
                exit.unwrap_or_else(|| tr(locale, MessageId::BackgroundOutcomeDone).into_owned())
            )
        }
        "failed" => {
            let failed = tr(locale, MessageId::BackgroundOutcomeFailed);
            exit.map_or_else(|| failed.to_string(), |exit| format!("{failed} · {exit}"))
        }
        "killed" => tr(locale, MessageId::BackgroundOutcomeKilled).into_owned(),
        "timed_out" => tr(locale, MessageId::BackgroundOutcomeTimedOut).into_owned(),
        other => other.to_string(),
    }
}
