use super::*;

pub(crate) fn handle_shell_job_action(app: &mut App, action: crate::tui::app::ShellJobAction) {
    let Some(shell_manager) = app.runtime_services.shell_manager.clone() else {
        add_shell_job_message(app, "No shell session is active.".to_string());
        return;
    };

    let mut manager = match shell_manager.lock() {
        Ok(manager) => manager,
        Err(_) => {
            add_shell_job_message(
                app,
                "Shell tracking hit an internal error — restart Codewhale to recover.".to_string(),
            );
            return;
        }
    };
    let active_session_id = app.current_session_id.clone().unwrap_or_default();

    match action {
        crate::tui::app::ShellJobAction::List => {
            let jobs = manager.list_jobs_for_session(&active_session_id);
            let text = format_shell_job_list(&jobs);
            add_shell_job_message(app, text);
        }
        crate::tui::app::ShellJobAction::Show { id } => {
            match manager.inspect_job_for_session(&active_session_id, &id) {
                Ok(detail) => open_shell_job_pager(app, &detail),
                Err(err) => add_shell_job_message(app, format!("Command lookup failed: {err}")),
            }
        }
        crate::tui::app::ShellJobAction::SendStdin { id, input, close } => {
            match manager.write_stdin_for_session(&active_session_id, &id, &input, close) {
                Ok(()) => match manager.inspect_job_for_session(&active_session_id, &id) {
                    Ok(detail) => add_shell_job_message(
                        app,
                        format_shell_job_list(std::slice::from_ref(&detail.snapshot)),
                    ),
                    Err(err) => {
                        add_shell_job_message(
                            app,
                            format!("Command input sent; poll failed: {err}"),
                        );
                    }
                },
                Err(err) => add_shell_job_message(app, format!("Command input failed: {err}")),
            }
        }
        crate::tui::app::ShellJobAction::Cancel { id } => {
            match manager.kill_for_session(&active_session_id, &id) {
                Ok(result) => {
                    manager.mark_cancel_reported(&result);
                    add_shell_job_message(app, format_shell_poll(&result));
                }
                Err(err) => add_shell_job_message(app, format!("Command cancel failed: {err}")),
            }
        }
        crate::tui::app::ShellJobAction::CancelAll => {
            match manager.kill_running_for_session(&active_session_id) {
                Ok(results) => {
                    for result in &results {
                        manager.mark_cancel_reported(result);
                    }
                    let count = results.len();
                    if count == 0 {
                        add_shell_job_message(app, "No running commands to cancel.".to_string());
                    } else {
                        let tasks: Vec<String> = results
                            .iter()
                            .filter_map(|result| result.task_id.clone())
                            .collect();
                        add_shell_job_message(
                            app,
                            format!("Canceled {count} command(s): {}", tasks.join(", ")),
                        );
                    }
                }
                Err(err) => add_shell_job_message(app, format!("Command cancel-all failed: {err}")),
            }
        }
    }
}
