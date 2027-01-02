//! Remote-control bridge: `/rc` event draining, local-turn attachment, and
//! session start projection, extracted from the composition root.
//! The controller in `codewhale_app_server::remote_control`
//! owns connection state; this module only projects its events into the UI.

use super::*;

pub(crate) async fn drain_remote_control_events(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
) -> Result<bool> {
    // A connection can become ready while a local approval card still owns
    // the decision. Keep that card local; once it closes, bind the same
    // already-running typed turn on the next loop tick. If the turn ended in
    // the meantime this remains an ordinary idle attachment.
    let mut changed = leave_changed_conversation(app).await;
    changed |= try_attach_active_local_turn_to_remote(app).await;
    loop {
        let event = app
            .remote_control
            .try_next_event_for_profile_async(config.account_profile.as_deref())
            .await;
        let Some(event) = event else {
            break;
        };
        changed = true;
        match event {
            codewhale_app_server::remote_control::RemoteEvent::Notice(message) => {
                app.add_message(HistoryCell::System {
                    content: message.clone(),
                });

                show_remote_control_banner(app, message);
            }
            codewhale_app_server::remote_control::RemoteEvent::Connected {
                account_ref,
                runner_id,
                attachment,
                links,
                ..
            } => {
                if app.remote_control.has_left_conversation() {
                    continue;
                }
                app.remote_control
                    .upload_snapshot_async(&attachment.run_id, &app.api_messages)
                    .await;
                let active_local_turn = local_turn_is_active(app);
                let attached_active_turn = try_attach_active_local_turn_to_remote(app).await;
                let status = codewhale_app_server::remote_control::remote_control_banner(
                    &account_ref,
                    &runner_id,
                    links.run_url.as_deref(),
                );
                let mirror_note = if active_local_turn && !attached_active_turn {
                    "A local approval card still owns the current decision; the web joins this turn once it closes."
                } else {
                    "Web mirror connected. Both surfaces can prompt and decide; one turn runs at a time."
                };
                app.add_message(HistoryCell::System {
                    content: format!("{status}\n\n{mirror_note}"),
                });
                if let Some(run_url) = links.run_url.as_deref() {
                    app.add_message(HistoryCell::System {
                        content: codewhale_app_server::remote_control::remote_control_link_notice(
                            run_url,
                        ),
                    });
                }

                show_remote_control_banner(app, status);
            }
            codewhale_app_server::remote_control::RemoteEvent::Attachment {
                attachment, ..
            } => {
                // Reconnect responses carry the server's current cursor and
                // snapshot receipt. `try_next_event` applies that truth before
                // this handler, so this is either a no-op or one bounded retry.
                app.remote_control
                    .upload_snapshot_async(&attachment.run_id, &app.api_messages)
                    .await;
            }
            codewhale_app_server::remote_control::RemoteEvent::Authorize { .. }
            | codewhale_app_server::remote_control::RemoteEvent::RuntimeCursor { .. } => {
                // The controller has already retired the acknowledged prefix.
            }
            codewhale_app_server::remote_control::RemoteEvent::RuntimeChatHostReleased => {
                // Internal provider-config handoff; the controller has already
                // reopened the isolated host and queued its fresh catalog.
            }
            codewhale_app_server::remote_control::RemoteEvent::RuntimeChatProjection(_) => {
                // The controller journaled this isolated native event before
                // exposing it to the UI bridge. It is web-Chat output, not a
                // mutation of the current interactive TUI transcript.
            }
            codewhale_app_server::remote_control::RemoteEvent::FailedPreLease(error) => {
                let status = format!("WEB MIRROR · could not start · {error} · /rc to retry");
                report_remote_control_failure(app, status);
            }
            codewhale_app_server::remote_control::RemoteEvent::Failed(error) => {
                let status = format!(
                    "WEB MIRROR LOST · {error} · this terminal is unaffected; reconnecting waits briefly for the server lease to drain"
                );
                report_remote_control_failure(app, status);
            }
            codewhale_app_server::remote_control::RemoteEvent::Stopped => {
                app.retire_progress_notice(StatusToastKind::RemoteMirror);
                if !app.remote_control.has_left_conversation() {
                    app.show_command_result(
                        "Web mirror stopped.".to_string(),
                        StatusToastLevel::Info,
                    );
                }
            }
            codewhale_app_server::remote_control::RemoteEvent::OwnershipRestored { approvals } => {
                app.retire_progress_notice(StatusToastKind::RemoteMirror);
                if app.remote_control.has_left_conversation() {
                    continue;
                }
                app.show_command_result(
                    "The web mirror lease expired; pending approvals stay actionable here."
                        .to_string(),
                    StatusToastLevel::Warning,
                );
                // Mirror semantics: approval cards were never hidden from
                // this terminal, so there is nothing to re-show. The drained
                // list only tells us the web can no longer answer them.
                let _ = approvals;
            }
            codewhale_app_server::remote_control::RemoteEvent::Command {
                run_id,
                seq,
                command,
            } => {
                if app.remote_control.has_left_conversation()
                    && !matches!(
                        &command,
                        codewhale_app_server::remote_control::RemoteCommand::Control {
                            runtime_chat: Some(_),
                            ..
                        }
                    )
                {
                    app.remote_control.acknowledge(
                        &run_id,
                        seq,
                        &command,
                        "failed",
                        Some(codewhale_app_server::remote_control::LEFT_CONVERSATION.to_string()),
                    );
                    continue;
                }
                match app.remote_control.claim_command(&run_id, seq, &command) {
                    Ok(true) => {}
                    Ok(false) => {
                        // The native Runtime operation key makes Chat replay
                        // safe. Re-enter it and reissue the terminal command
                        // acknowledgement: the previous provider submission
                        // may be durable even though its acknowledgement POST
                        // was lost with a worker failure.
                        if let codewhale_app_server::remote_control::RemoteCommand::RuntimeChatPrompt(prompt) =
                            &command
                        {
                            match app.remote_control.apply_runtime_chat_prompt(prompt).await {
                                Ok(()) => app
                                    .remote_control
                                    .acknowledge(&run_id, seq, &command, "applied", None),
                                Err(error) => app.remote_control.acknowledge(
                                    &run_id,
                                    seq,
                                    &command,
                                    "failed",
                                    Some(error),
                                ),
                            }
                        }
                        continue;
                    }
                    Err(error) => {
                        app.remote_control.acknowledge(
                            &run_id,
                            seq,
                            &command,
                            "failed",
                            Some(error.clone()),
                        );
                        app.remote_control.stop_async().await;
                        app.retire_progress_notice(StatusToastKind::RemoteMirror);
                        app.show_command_result(error, StatusToastLevel::Error);
                        continue;
                    }
                }
                if matches!(
                    &command,
                    codewhale_app_server::remote_control::RemoteCommand::RuntimeChatPrompt(_)
                ) && local_turn_is_active(app)
                {
                    app.remote_control.acknowledge(
                        &run_id,
                        seq,
                        &command,
                        "failed",
                        Some(
                            "Finish or interrupt the active local turn before starting Runtime Chat."
                                .to_string(),
                        ),
                    );
                    continue;
                }
                match command.clone() {
                    codewhale_app_server::remote_control::RemoteCommand::RuntimeChatPrompt(
                        prompt,
                    ) => match app.remote_control.apply_runtime_chat_prompt(&prompt).await {
                        Ok(()) => app
                            .remote_control
                            .acknowledge(&run_id, seq, &command, "applied", None),
                        Err(error) => app.remote_control.acknowledge(
                            &run_id,
                            seq,
                            &command,
                            "failed",
                            Some(error),
                        ),
                    },
                    codewhale_app_server::remote_control::RemoteCommand::Prompt {
                        turn_id,
                        prompt,
                    } => {
                        let blocked = if app.pending_launch.is_some()
                            || app.pending_fresh_session.is_some()
                        {
                            Some(
                                "Wait for the terminal to confirm the new session before sending a prompt.",
                            )
                        } else if app.is_loading || app.dispatch_in_flight {
                            Some(
                                "A turn is already running; the next prompt starts when it finishes.",
                            )
                        } else {
                            None
                        };
                        if let Some(reason) = blocked {
                            app.remote_control.acknowledge(
                                &run_id,
                                seq,
                                &command,
                                "failed",
                                Some(reason.to_string()),
                            );
                            continue;
                        }
                        app.remote_control
                            .upload_snapshot_async(&run_id, &app.api_messages)
                            .await;
                        if let Err(error) = app
                            .remote_control
                            .activate_prompt_async(&run_id, &turn_id)
                            .await
                        {
                            app.remote_control.acknowledge(
                                &run_id,
                                seq,
                                &command,
                                "failed",
                                Some(error),
                            );
                            continue;
                        }
                        let message = QueuedMessage::new(prompt, None).without_owner_input();
                        app.remote_control.set_applying_remote_command(true);
                        let result = dispatch_user_message_with_recovery(
                            app,
                            config,
                            engine_handle,
                            message,
                            DispatchRecovery::Immediate,
                        )
                        .await;
                        app.remote_control.set_applying_remote_command(false);
                        match result {
                            Ok(()) if app.is_loading || app.dispatch_in_flight => {
                                app.remote_control
                                    .acknowledge(&run_id, seq, &command, "applied", None);
                            }
                            Ok(()) => {
                                app.remote_control
                                    .fail_active_dispatch_async(
                                        "The remote prompt was blocked before dispatch.",
                                    )
                                    .await;
                                app.remote_control.acknowledge(
                                    &run_id,
                                    seq,
                                    &command,
                                    "failed",
                                    Some(
                                        "The remote prompt was blocked before dispatch."
                                            .to_string(),
                                    ),
                                );
                            }
                            Err(error) => {
                                app.remote_control
                                    .fail_active_dispatch_async(&error.to_string())
                                    .await;
                                app.remote_control.acknowledge(
                                    &run_id,
                                    seq,
                                    &command,
                                    "failed",
                                    Some(error.to_string()),
                                );
                            }
                        }
                    }
                    codewhale_app_server::remote_control::RemoteCommand::Approval {
                        gate,
                        approved,
                    } => {
                        // Keep the gate pending until the engine takes the
                        // decision: a failed send leaves it retryable (U03-07).
                        let Some(tool_id) = app.remote_control.pending_approval_tool_id(&gate)
                        else {
                            app.remote_control.acknowledge(
                                &run_id,
                                seq,
                                &command,
                                "failed",
                                Some("This approval is no longer pending.".to_string()),
                            );
                            continue;
                        };
                        if approved && !app.remote_control.may_approve_remotely(&gate) {
                            app.remote_control.acknowledge(
                                &run_id,
                                seq,
                                &command,
                                "failed",
                                Some(
                                    "This request is too long to show in full here. Answer it on the computer it runs on."
                                        .to_string(),
                                ),
                            );
                            continue;
                        }
                        let result = if approved {
                            engine_handle.approve_tool_call(tool_id.clone()).await
                        } else {
                            engine_handle.deny_tool_call(tool_id.clone()).await
                        };
                        match result {
                            Ok(()) => {
                                note_human_decision_delivered(app, &tool_id);
                                let _ = app.remote_control.take_pending_approval(&gate);
                                app.retire_action_notices(Some(&tool_id));
                                // First decision wins: the web answered this
                                // gate, so dismiss exactly the matching card —
                                // never an unrelated approval that happens to
                                // be on top (concurrent approvals, fleet).
                                // The card may sit under another view
                                // (a child's card, a pager): remove it at
                                // any depth, and forget its pending entry.
                                if app.view_stack.remove_approval_for_gate(&gate) {
                                    app.needs_redraw = true;
                                }
                                crate::tui::pending_requests::resolve(app, &tool_id);
                                let (message_id, level) = if approved {
                                    (
                                        MessageId::NotificationWebApproved,
                                        StatusToastLevel::Success,
                                    )
                                } else {
                                    (MessageId::NotificationWebDenied, StatusToastLevel::Warning)
                                };
                                app.push_status_toast_record(
                                    StatusToast::new(app.tr(message_id), level, Some(5_000))
                                        .for_event(format!("web-decision:{tool_id}")),
                                );
                                app.remote_control
                                    .acknowledge(&run_id, seq, &command, "applied", None);
                            }
                            Err(error) => app.remote_control.acknowledge(
                                &run_id,
                                seq,
                                &command,
                                "failed",
                                Some(error.to_string()),
                            ),
                        }
                    }
                    codewhale_app_server::remote_control::RemoteCommand::Control {
                        runtime_chat: Some(scope),
                        turn_id: Some(turn_id),
                        ..
                    } => {
                        match app
                            .remote_control
                            .interrupt_runtime_chat(&run_id, &scope, &turn_id)
                            .await
                        {
                            Ok(()) => app
                                .remote_control
                                .acknowledge(&run_id, seq, &command, "applied", None),
                            Err(error) => app.remote_control.acknowledge(
                                &run_id,
                                seq,
                                &command,
                                "failed",
                                Some(error),
                            ),
                        }
                    }
                    codewhale_app_server::remote_control::RemoteCommand::Control {
                        turn_id,
                        ..
                    } => {
                        let exact_active_turn = turn_id.as_deref().is_some_and(|turn_id| {
                            app.remote_control.active_turn_matches(&run_id, turn_id)
                        });
                        if !exact_active_turn {
                            app.remote_control.acknowledge(
                                &run_id,
                                seq,
                                &command,
                                "failed",
                                Some("This turn no longer owns active Work.".to_string()),
                            );
                            continue;
                        }
                        engine_handle.cancel();
                        mark_active_turn_cancelled_locally(app);
                        app.remote_control
                            .acknowledge(&run_id, seq, &command, "applied", None);
                    }
                }
            }
        }
    }
    // A Connected event and the local approval decision may be drained in the
    // same UI iteration. Re-check after the event batch so the current turn is
    // attached without waiting for another key or frame.
    changed |= try_attach_active_local_turn_to_remote(app).await;
    changed |= leave_changed_conversation(app).await;
    Ok(changed)
}

async fn leave_changed_conversation(app: &mut App) -> bool {
    app.remote_control
        .follow_conversation(app.current_session_id.as_deref());
    let told = app.remote_control.take_left_notice();
    if told {
        app.retire_progress_notice(StatusToastKind::RemoteMirror);
        let notice = app
            .tr(MessageId::RemoteControlLeftConversation)
            .replace("{command}", "/rc");
        app.add_message(HistoryCell::System {
            content: notice.clone(),
        });
        app.show_command_result(notice, StatusToastLevel::Warning);
    }
    let turn_running = local_turn_is_active(app);
    app.remote_control
        .settle_left_conversation(turn_running)
        .await;
    told
}

fn local_turn_is_active(app: &App) -> bool {
    app.is_loading
        || app.dispatch_in_flight
        || matches!(app.runtime_turn_status.as_deref(), Some("in_progress"))
}

/// Attach `/rc` to the current local turn only after the server has supplied
/// a real run id and no pre-attachment approval card still owns the decision.
async fn try_attach_active_local_turn_to_remote(app: &mut App) -> bool {
    if !local_turn_is_active(app) {
        // A dispatch can fail before its typed TurnStarted receipt. In that
        // case there is no turn to hand off and the connected attachment is
        // simply idle, so do not strand a synthetic active lease.
        return app
            .remote_control
            .release_unstarted_local_turn_async()
            .await;
    }
    if app.remote_control.runtime_chat_blocks_local_dispatch() {
        return false;
    }
    if app
        .view_stack
        .contains_kind(crate::tui::views::ModalKind::Approval)
    {
        return false;
    }
    // `runtime_turn_id` intentionally survives the end of a turn for saved
    // receipts. It is authoritative for this handoff only while the matching
    // typed status is still in progress; a new dispatch otherwise parks until
    // its own TurnStarted arrives instead of binding the previous turn id.
    let turn_id = if matches!(app.runtime_turn_status.as_deref(), Some("in_progress")) {
        app.runtime_turn_id.clone()
    } else {
        None
    };
    app.remote_control
        .attach_current_local_turn_async(turn_id.as_deref())
        .await
}

pub(crate) fn show_remote_control_banner(app: &mut App, status: String) {
    app.retire_progress_notice(StatusToastKind::RemoteMirror);
    let mut banner = StatusToast::new(status, StatusToastLevel::Warning, None);
    banner.kind = StatusToastKind::RemoteMirror;
    app.push_status_toast_record(banner);
}

fn report_remote_control_failure(app: &mut App, error: String) {
    let error = codewhale_config::persistence::redact_secrets(&error);
    tracing::warn!(%error, "remote-control failure");
    app.add_message(HistoryCell::System {
        content: error.clone(),
    });
    app.show_owned_command_result(
        StatusToastKind::RemoteMirror,
        error,
        StatusToastLevel::Error,
    );
}

fn report_remote_control_start_failure(app: &mut App, error: String) {
    app.remote_control.record_start_failure(&error);
    if app.remote_control.status() == codewhale_app_server::remote_control::Status::Failed {
        report_remote_control_failure(app, error);
    } else {
        app.push_status_toast(
            codewhale_config::persistence::redact_secrets(&error),
            StatusToastLevel::Error,
            Some(12_000),
        );
    }
}

fn storage_notice_marker(session_id: &str) -> Option<std::path::PathBuf> {
    let plain = !session_id.is_empty()
        && session_id.len() <= 128
        && session_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    let home = codewhale_config::codewhale_home().ok()?;
    plain.then(|| home.join("remote-control/told").join(session_id))
}

async fn storage_notice_shown(app: &App) -> bool {
    let Some(marker) = app
        .current_session_id
        .as_deref()
        .and_then(storage_notice_marker)
    else {
        return false;
    };
    tokio::fs::try_exists(marker).await.unwrap_or(false)
}

pub(crate) async fn start_remote_control_session(app: &mut App, config: &Config) {
    if matches!(
        app.remote_control.status(),
        codewhale_app_server::remote_control::Status::Connecting
            | codewhale_app_server::remote_control::Status::Connected
            | codewhale_app_server::remote_control::Status::Stopping
    ) {
        let status = if app.remote_control.has_left_conversation() {
            app.tr(MessageId::RemoteControlStillStopping)
                .replace("{command}", "/rc")
        } else {
            app.remote_control.status_line()
        };
        app.show_command_result(status, StatusToastLevel::Info);
        return;
    }
    if storage_notice_shown(app).await {
        connect_remote_control_session(app, config).await;
        return;
    }
    app.view_stack.push(
        crate::tui::launch_resume_confirm::LaunchResumeConfirmView::remote_control(
            app.ui_locale,
            app.current_session_id.clone(),
        ),
    );
    app.needs_redraw = true;
}

pub(crate) async fn accept_remote_control(app: &mut App, config: &Config, asked: Option<String>) {
    if asked != app.current_session_id {
        start_remote_control_session(app, config).await;
        return;
    }
    record_storage_notice(app).await;
    connect_remote_control_session(app, config).await;
}

async fn record_storage_notice(app: &mut App) {
    let session_id = app
        .current_session_id
        .get_or_insert_with(|| uuid::Uuid::new_v4().to_string());
    if let Some(marker) = storage_notice_marker(session_id) {
        let saved = async {
            if let Some(folder) = marker.parent() {
                tokio::fs::create_dir_all(folder).await?;
            }
            tokio::fs::write(&marker, b"").await
        };
        if let Err(error) = saved.await {
            tracing::warn!(%error, "remote-control storage notice was not recorded");
        }
    }
}

async fn connect_remote_control_session(app: &mut App, config: &Config) {
    let session_id = app
        .current_session_id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    app.current_session_id = Some(session_id.clone());
    // The target is the folder, not the session: repeated `/rc` runs in the
    // same folder reuse one enrollment grant instead of minting a new one.
    let target_ref = codewhale_app_server::remote_control::target_ref(&app.workspace);
    let workspace_label = app
        .workspace
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or("Codewhale session")
        .to_string();
    let git_remote = codewhale_engine::git_status::observed_git_repo(&app.workspace);
    let runtime_commit = option_env!("CODEWHALE_BUILD_COMMIT")
        .unwrap_or("")
        .to_string();
    // The crash-recoverable delivery journal is mandatory outside tests: it is
    // what lets an interrupted session prove which terminal/approval events
    // never reached the account before handing the session back.
    let journal_dir = match codewhale_config::codewhale_home() {
        Ok(home) => home.join("remote-control"),
        Err(_) => {
            let error =
                "Remote control needs a writable Codewhale home directory for its delivery journal."
                    .to_string();
            report_remote_control_start_failure(app, error);
            return;
        }
    };
    if let Err(error) = app
        .remote_control
        .prepare_remote_control_session_journal_async(&journal_dir, &target_ref, &session_id)
        .await
    {
        report_remote_control_start_failure(app, error);
        return;
    }
    if let Err(error) = app
        .remote_control
        .configure_runtime_chat_async(
            config.clone(),
            std::sync::Arc::clone(&app.plugin_registry),
            journal_dir.join("runtime-chat"),
            target_ref.clone(),
            session_id.clone(),
        )
        .await
    {
        report_remote_control_start_failure(app, error);
        return;
    }
    match app
        .remote_control
        .start_for_profile_async(
            codewhale_app_server::remote_control::RemoteStart {
                workspace_label,
                target_ref,
                session_id,
                runtime_version: env!("CARGO_PKG_VERSION").to_string(),
                runtime_commit,
                journal_dir: Some(journal_dir),
                git_remote,
                host: codewhale_app_server::remote_control::RemoteHost::Terminal,
            },
            config.account_profile.as_deref(),
        )
        .await
    {
        Ok(()) => {
            let status = app.remote_control.status_line();

            show_remote_control_banner(app, status);
        }
        Err(error) => {
            report_remote_control_start_failure(app, error);
        }
    }
}

#[cfg(test)]
mod storage_notice_tests {
    use super::*;
    use codewhale_app_server::remote_control::Status;

    #[tokio::test]
    async fn remote_control_asks_before_it_connects_and_once_per_conversation() {
        let _home = crate::test_support::SealedHome::new();
        let mut app = crate::tui::test_support::test_app_with_options(
            crate::tui::test_support::test_tui_options(std::path::PathBuf::from(".")),
        );
        app.current_session_id = Some("first-conversation".into());
        start_remote_control_session(&mut app, &Config::default()).await;
        assert_eq!(
            app.view_stack.top_kind(),
            Some(ModalKind::LaunchResumeConfirm)
        );
        assert_eq!(app.remote_control.status(), Status::Off);
        assert!(!storage_notice_shown(&app).await);

        let events = app.view_stack.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(events.is_empty(), "{events:?}");
        assert!(app.view_stack.top_kind().is_none());
        assert_eq!(app.remote_control.status(), Status::Off);
        assert!(!storage_notice_shown(&app).await);

        record_storage_notice(&mut app).await;
        assert!(storage_notice_shown(&app).await);
        app.current_session_id = Some("second-conversation".into());
        assert!(!storage_notice_shown(&app).await);
        app.current_session_id = Some("../escape".into());
        record_storage_notice(&mut app).await;
        assert!(!storage_notice_shown(&app).await);
        app.current_session_id = None;
        record_storage_notice(&mut app).await;
        assert!(app.current_session_id.is_some() && storage_notice_shown(&app).await);
    }
}
