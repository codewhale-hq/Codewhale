use super::*;
use crate::tui::underwater::LaunchAction;

fn switch_blocked(app: &App) -> Option<MessageId> {
    if !app.session_transition_blocked() {
        return None;
    }
    let jobs = app
        .task_panel
        .iter()
        .any(|task| matches!(task.status.as_str(), "queued" | "running"));
    Some(if app.is_loading || app.dispatch_in_flight {
        MessageId::OneSeaSwitchBusy
    } else if jobs {
        MessageId::OneSeaSwitchJobs
    } else {
        MessageId::OneSeaSwitchSettling
    })
}

fn untouched(app: &App) -> bool {
    app.cloud_thread.is_none()
        && app.api_messages.is_empty()
        && super::frame::count_user_history_cells(app) == 0
}

fn new_conversation(app: &mut App) -> Option<commands::CommandResult> {
    if untouched(app) {
        app.launch.dismiss();
        app.show_command_result(app.tr(MessageId::OneSeaAlreadyNew), StatusToastLevel::Info);
        return None;
    }
    if !app.queued_messages.is_empty() || app.queued_draft.is_some() {
        app.show_command_result(
            app.tr(MessageId::OneSeaSwitchQueued),
            StatusToastLevel::Warning,
        );
        return None;
    }
    let Ok(receipt) = commands::contract::prepare_fresh_session(app, None) else {
        app.show_command_result(
            app.tr(MessageId::OneSeaSwitchSettling),
            StatusToastLevel::Warning,
        );
        return None;
    };
    app.launch.dismiss();
    Some(commands::CommandResult::action(AppAction::NewSession {
        sync: receipt.sync,
        force: false,
        draft: Some(app.input.clone()),
        role_id: None,
    }))
}

pub(super) async fn apply_launch_action(
    terminal: &mut AppTerminal,
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    action: LaunchAction,
) -> Result<bool> {
    app.needs_redraw = true;
    if matches!(
        action,
        LaunchAction::NewSession
            | LaunchAction::ResumeSession(_)
            | LaunchAction::BrowseSessions
            | LaunchAction::ChangeFolder
    ) && let Some(reason) = switch_blocked(app)
    {
        let stop = crate::tui::shell_key_routing::display_chord("Esc");
        app.show_command_result(
            app.tr(reason).replace("{key}", &stop),
            StatusToastLevel::Warning,
        );
        return Ok(false);
    }
    match action {
        LaunchAction::None => {}
        LaunchAction::ConnectModel => {
            app.launch.dissolve_card(app.ambient_clock_ms);
            open_connection_question(app);
        }
        LaunchAction::AnswerQuestion => {
            crate::tui::underwater::reopen_pending_question(app);
        }
        LaunchAction::ReturnToSession => app.launch.dismiss(),
        LaunchAction::NewSession if app.launch.visible && untouched(app) => {
            confirm_launch(terminal, app, engine_handle, config).await?;
        }
        LaunchAction::NewSession => {
            if let Some(result) = new_conversation(app) {
                return apply_command_result(terminal, app, engine_handle, config, result).await;
            }
        }
        LaunchAction::ResumeSession(session_id) => {
            crate::tui::underwater::open_launch_resume_confirm(app, &session_id);
        }
        LaunchAction::ShowRecent => {
            app.launch.expand_recent();
        }
        LaunchAction::ChangeFolder => {
            crate::tui::folder_picker::open_from_app(app);
        }
        LaunchAction::BrowseSessions => {
            app.launch.dissolve_card(app.ambient_clock_ms);
            app.view_stack.push(
                SessionPickerView::new(&app.workspace, app.ui_locale)
                    .with_current_session(app.current_session_id.as_deref()),
            );
        }
        LaunchAction::McpManager => {
            app.launch.dissolve_card(app.ambient_clock_ms);
            open_mcp_extensions(app);
        }
        LaunchAction::Example(example) => {
            app.launch.dissolve_card(app.ambient_clock_ms);
            crate::tui::discovery::fill_composer(app, example.fill(app.ui_locale));
        }
        LaunchAction::Help => {
            toggle_help_view(app);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::test_support::{test_app_with_options, test_tui_options};

    fn app() -> App {
        let mut app = test_app_with_options(test_tui_options("."));
        app.launch.visible = false;
        app.onboarding_needs_api_key = false;
        app
    }

    fn started() -> App {
        let mut app = app();
        app.push_api_message(Message {
            role: codewhale_models::Role::User,
            content: vec![ContentBlock::Text {
                text: "first".into(),
                cache_control: None,
            }],
        });
        app
    }

    fn notice(app: &App) -> &str {
        &app.status_toasts.back().expect("a notice").text
    }

    #[test]
    fn every_blocked_switch_has_its_own_explanation() {
        let mut app = started();
        assert_eq!(switch_blocked(&app), None);
        app.is_loading = true;
        assert_eq!(switch_blocked(&app), Some(MessageId::OneSeaSwitchBusy));
        app.is_loading = false;
        app.is_compacting = true;
        assert_eq!(switch_blocked(&app), Some(MessageId::OneSeaSwitchSettling));
        app.is_compacting = false;
        app.task_panel.push(crate::tui::app::TaskPanelEntry {
            exit_code: None,
            id: "shell_1".into(),
            status: "running".into(),
            prompt_summary: "shell: build".into(),
            duration_ms: Some(500),
            kind: crate::tui::app::TaskPanelEntryKind::Shell,
            stale: false,
            elapsed_since_output_ms: None,
            owner_agent_id: None,
            owner_agent_name: None,
            current_tool: None,
            role: None,
            files_touched: 0,
        });
        assert_eq!(switch_blocked(&app), Some(MessageId::OneSeaSwitchJobs));
    }

    #[test]
    fn a_new_conversation_leaves_the_old_one_and_carries_the_draft() {
        let mut app = started();
        app.current_session_id = Some("old".into());
        app.input = "half a thought".into();
        let result = new_conversation(&mut app).expect("a session action");
        let Some(AppAction::NewSession {
            sync, force, draft, ..
        }) = result.action
        else {
            panic!("expected a new session");
        };
        assert!(sync.messages.is_empty());
        assert_ne!(sync.session_id.as_deref(), Some("old"));
        assert!(!force);
        assert_eq!(draft.as_deref(), Some("half a thought"));
    }

    #[tokio::test]
    async fn acknowledged_new_tab_clears_the_transcript_but_keeps_pasted_input() {
        let _home = crate::test_support::SealedHome::new();
        let workspace = tempfile::tempdir().unwrap();
        let mut app = App::new(test_tui_options(workspace.path()), &Config::default());
        app.launch.visible = false;
        app.current_session_id = Some("workbar-old".into());
        app.capture_session_fixture_source();
        app.add_message(HistoryCell::User {
            content: "old history".into(),
        });
        app.input = "pasted text".into();
        app.cursor_position = 3;
        app.oversized_paste_full_text = Some("large pasted text".repeat(500));
        app.last_billed_input_tokens = Some(42_000);
        let result = new_conversation(&mut app).expect("a session action");
        assert_eq!(app.current_session_id.as_deref(), Some("workbar-old"));
        assert_eq!(super::super::frame::count_user_history_cells(&app), 1);
        commands::acknowledge_new_session(&mut app, &result).await;
        assert_ne!(app.current_session_id.as_deref(), Some("workbar-old"));
        assert_eq!(super::super::frame::count_user_history_cells(&app), 0);
        assert!(app.api_messages.is_empty());
        assert_eq!(app.last_billed_input_tokens, None);
        assert_eq!(app.input, "pasted text");
        assert_eq!(app.cursor_position, 3);
        assert_eq!(
            app.oversized_paste_full_text,
            Some("large pasted text".repeat(500))
        );
    }

    #[test]
    fn an_empty_conversation_and_queued_work_answer_with_a_notice() {
        let mut empty = app();
        assert!(new_conversation(&mut empty).is_none());
        assert_eq!(notice(&empty), empty.tr(MessageId::OneSeaAlreadyNew));

        let mut queued = started();
        queued.queue_message(crate::tui::app::QueuedMessage::new("later".into(), None));
        assert!(new_conversation(&mut queued).is_none());
        assert_eq!(notice(&queued), queued.tr(MessageId::OneSeaSwitchQueued));
        assert_eq!(queued.queued_messages.len(), 1);
    }
}
