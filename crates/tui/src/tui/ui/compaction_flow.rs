//! Compaction UI state: manual/automatic compaction queueing, settlement,
//! receipts, and cancel behavior (docs/architecture/TUI_MODULARIZATION.md slice 7). The engine
//! owns the actual summarization; this module projects its lifecycle into the
//! UI and never awaits the bounded engine mailbox from the event loop.

use super::*;
use crate::tui::history::NoticeCell;

/// Queue a live compaction update without waiting on the engine mailbox.
///
/// Config edits are valid while a turn is streaming, but awaiting a bounded
/// engine mailbox from the UI event loop can make the whole TUI appear frozen
/// when the turn is busy. A dropped refresh is safe: the next turn rebuilds
/// its compaction config from `App`, and the status message tells the user
/// whether the update was queued or deferred.
///
/// The model and its compaction budget are one route update: both mailbox
/// slots are reserved before either op is sent, so a full mailbox defers the
/// whole update instead of applying the model without its budget (U03-05).
pub(crate) fn try_apply_model_and_compaction_update(
    engine_handle: &EngineHandle,
    compaction: codewhale_engine::compaction::CompactionConfig,
    mode: AppMode,
    route_limits: Option<codewhale_config::route::RouteLimits>,
) -> bool {
    let Ok(model_permit) = engine_handle.tx_op.clone().try_reserve_owned() else {
        return false;
    };
    let Ok(compaction_permit) = engine_handle.tx_op.clone().try_reserve_owned() else {
        return false;
    };
    engine_handle.send_reserved_op(
        model_permit,
        Op::SetModel {
            model: compaction.model.clone(),
            mode,
            route_limits,
        },
    );
    engine_handle.send_reserved_op(compaction_permit, Op::SetCompaction { config: compaction });
    true
}

pub(crate) fn set_explicit_compaction_status(
    app: &mut App,
    text: String,
    level: StatusToastLevel,
    sticky: bool,
) {
    if sticky {
        app.set_sticky_status(text, level, Some(App::STICKY_ERROR_TTL_MS));
    } else {
        app.push_status_toast(text, level, Some(5_000));
    }
}

pub(super) const COMPACTION_PROGRESS: &str = "manual-compaction-progress";

fn show_compaction_progress(app: &mut App, message: String, queued: bool) {
    app.retire_event_notices(COMPACTION_PROGRESS);
    let notice = if queued {
        StatusToast::standing(message, StatusToastLevel::Info, COMPACTION_PROGRESS)
    } else {
        StatusToast::new(message, StatusToastLevel::Info, Some(5_000))
            .for_event(COMPACTION_PROGRESS)
    };
    app.push_status_toast_record(notice);
}

/// Queue manual compaction without ever awaiting the bounded engine mailbox
/// from the terminal event loop.
///
/// During an active turn, a successful send is intentionally deferred until
/// the engine returns to its outer operation loop. Full and closed mailboxes
/// are rejected immediately with an actionable receipt, so `/compact` cannot
/// freeze keyboard input or rendering.
pub(crate) fn try_queue_manual_compaction(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
    focus: Option<String>,
) {
    if app.is_compacting || app.manual_compaction_queued {
        let text = app
            .tr(MessageId::ContextCompactionAlreadyRunning)
            .into_owned();
        set_explicit_compaction_status(app, text, StatusToastLevel::Warning, false);
        return;
    }

    let route = match validated_app_runtime_route(app, config) {
        Ok(route) => route,
        Err(error) => {
            let text = app
                .tr(MessageId::ContextCompactionRouteInvalid)
                .replace("{error}", &error.to_string());
            add_compaction_receipt(app, &text);
            set_explicit_compaction_status(app, text, StatusToastLevel::Error, true);
            return;
        }
    };
    let mut compaction = compaction_for_validated_route(app, &route);
    compaction.focus = focus.clone();
    let request_id = format!("compact_{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let op = Op::CompactContext {
        id: request_id.clone(),
        route: Box::new(route.into_resolved()),
        compaction: Box::new(compaction),
    };

    match engine_handle.try_send(op) {
        Ok(()) => {
            app.manual_compaction_queued = true;
            app.manual_compaction_id = Some(request_id);
            let queued = app.is_loading;
            let id = if queued {
                MessageId::ContextCompactionQueued
            } else {
                MessageId::ContextManualCompacting
            };
            let text = app.tr(id).into_owned();
            show_compaction_progress(app, text, queued);
        }
        Err(error) => {
            let full = error
                .downcast_ref::<tokio::sync::mpsc::error::TrySendError<Op>>()
                .is_some_and(|send_error| {
                    matches!(send_error, tokio::sync::mpsc::error::TrySendError::Full(_))
                });
            if full {
                // A saturated mailbox is a timing accident of the active turn,
                // not a user error. Queue client-side and let the event loop
                // retry once the engine drains a slot; the user sees the same
                // queued receipt as the ordinary behind-a-turn path.
                app.manual_compaction_queued = true;
                app.manual_compaction_id = Some(request_id);
                app.deferred_manual_compaction = Some(focus);
                let text = app.tr(MessageId::ContextCompactionQueued).into_owned();
                show_compaction_progress(app, text, true);
            } else {
                let text = app.tr(MessageId::ContextCompactionQueueClosed).into_owned();
                add_compaction_receipt(app, &text);
                set_explicit_compaction_status(app, text, StatusToastLevel::Error, true);
            }
        }
    }
}

/// Retry a manual compaction that was deferred by a full engine mailbox.
///
/// Called once per event-loop iteration. Silent by design: the queued receipt
/// was already written when the request was deferred, a still-full mailbox
/// just waits for the next iteration, and a compaction that started or
/// settled in the meantime supersedes the request entirely (handled by
/// `apply_compaction_started`/`settle_compaction`).
pub(crate) fn flush_deferred_manual_compaction(
    app: &mut App,
    config: &Config,
    engine_handle: &EngineHandle,
) {
    if app.deferred_manual_compaction.is_none() || app.is_compacting {
        return;
    }
    let route = match validated_app_runtime_route(app, config) {
        Ok(route) => route,
        Err(error) => {
            app.retire_event_notices(COMPACTION_PROGRESS);
            app.deferred_manual_compaction = None;
            app.manual_compaction_queued = false;
            app.manual_compaction_id = None;
            let text = app
                .tr(MessageId::ContextCompactionRouteInvalid)
                .replace("{error}", &error.to_string());
            add_compaction_receipt(app, &text);
            set_explicit_compaction_status(app, text, StatusToastLevel::Error, true);
            return;
        }
    };
    let focus = app.deferred_manual_compaction.clone().unwrap_or_default();
    let Some(request_id) = app.manual_compaction_id.clone() else {
        app.retire_event_notices(COMPACTION_PROGRESS);
        app.deferred_manual_compaction = None;
        app.manual_compaction_queued = false;
        return;
    };
    let mut compaction = compaction_for_validated_route(app, &route);
    compaction.focus = focus;
    let op = Op::CompactContext {
        id: request_id,
        route: Box::new(route.into_resolved()),
        compaction: Box::new(compaction),
    };
    match engine_handle.try_send(op) {
        Ok(()) => {
            app.deferred_manual_compaction = None;
        }
        Err(error) => {
            let full = error
                .downcast_ref::<tokio::sync::mpsc::error::TrySendError<Op>>()
                .is_some_and(|send_error| {
                    matches!(send_error, tokio::sync::mpsc::error::TrySendError::Full(_))
                });
            if !full {
                app.retire_event_notices(COMPACTION_PROGRESS);
                app.deferred_manual_compaction = None;
                app.manual_compaction_queued = false;
                app.manual_compaction_id = None;
                let text = app.tr(MessageId::ContextCompactionQueueClosed).into_owned();
                add_compaction_receipt(app, &text);
                set_explicit_compaction_status(app, text, StatusToastLevel::Error, true);
            }
        }
    }
}

pub(crate) fn apply_compaction_started(app: &mut App, id: String, auto: bool) {
    app.clear_context_pressure_sticky_status();
    if !auto {
        app.manual_compaction_queued = false;
        if app.manual_compaction_id.as_deref() == Some(id.as_str()) {
            app.manual_compaction_id = None;
        }
    }
    // A compaction is running; a deferred manual request is now redundant.
    // Dropping it must also release the queued flag when the running pass is
    // automatic, or `/compact` would report "already in progress" forever.
    if app.deferred_manual_compaction.take().is_some() && auto {
        app.retire_event_notices(COMPACTION_PROGRESS);
        app.manual_compaction_queued = false;
        app.manual_compaction_id = None;
    }
    app.active_compaction = Some(ActiveCompaction { id, auto });
    app.is_compacting = true;
    app.shore.compaction_started = true;
    if !auto {
        let text = app.tr(MessageId::ContextManualCompacting).into_owned();
        show_compaction_progress(app, text, false);
    }
    let trigger = if auto { "auto" } else { "manual" };
    if let Err(error) = super::observer_hooks::execute_pre_compact_observer_hook(
        app,
        trigger,
        app.api_messages.len(),
        app.session.total_conversation_tokens,
    ) {
        tracing::warn!("pre_compact hook submission failed: {error}");
    }
}

/// Clear the compaction-in-flight state for a terminal lifecycle event.
///
/// An exact id match clears normally. A terminal event with NO tracked
/// compaction is still authoritative (the started event can be lost to a
/// dropped drain or session switch): without this, `is_compacting`/
/// `manual_compaction_queued` stayed latched and every later `/compact` was
/// silently rejected as "already in progress". A stale event while a NEWER
/// compaction is live must not clear it (or report anything) — that live
/// pass gets its own terminal event. Returns whether the event settled.
pub(crate) fn settle_compaction(app: &mut App, id: &str, auto: bool) -> bool {
    if app
        .active_compaction
        .as_ref()
        .is_some_and(|active| active.id != id || active.auto != auto)
    {
        return false;
    }
    if app.active_compaction.is_none() && app.settled_compaction.as_deref() == Some(id) {
        return false;
    }
    app.settled_compaction = Some(id.to_owned());
    app.active_compaction = None;
    app.is_compacting = false;
    if !auto || app.deferred_manual_compaction.is_some() {
        app.retire_event_notices(COMPACTION_PROGRESS);
    }
    if !auto {
        app.manual_compaction_queued = false;
        app.manual_compaction_id = None;
    }
    // A settled pass makes a still-deferred manual request redundant (the
    // context was just compacted). Dropping it releases the queued flag so a
    // later `/compact` is not rejected as "already in progress".
    if app.deferred_manual_compaction.take().is_some() {
        app.manual_compaction_queued = false;
        app.manual_compaction_id = None;
    }
    true
}

/// Durable transcript receipt for a compaction outcome.
///
/// Outcome feedback used to be toast-only, and the engine emits
/// `TurnComplete` immediately after the compaction event — both land in the
/// same UI drain batch, so the turn's "done" status replaced the completion
/// toast before a single frame was drawn. `/compact` looked like a no-op
/// even when the summary committed (the v0.9.6 release blocker).
pub(crate) fn add_compaction_receipt(app: &mut App, message: &str) {
    append_compaction_receipt(
        app,
        HistoryCell::System {
            content: message.to_string(),
        },
    );
}

// Active entries follow committed history. Append to the same tail so an
// outcome cannot jump ahead of a reply or change its virtual cell index.
fn append_compaction_receipt(app: &mut App, receipt: HistoryCell) {
    if let Some(active) = app.active_cell.as_mut() {
        active.push_untracked(receipt);
        app.bump_active_cell_revision();
    } else {
        app.add_message(receipt);
    }
}

pub(crate) fn apply_compaction_completed(
    app: &mut App,
    id: &str,
    auto: bool,
    message: String,
    messages_before: Option<usize>,
    messages_after: Option<usize>,
    summary_prompt: Option<String>,
) {
    let missed_start = app.active_compaction.is_none();
    if missed_start
        && (0..app.virtual_cell_count()).rev().any(|index| {
            matches!(app.cell_at_virtual_index(index), Some(HistoryCell::Notice(notice)) if notice.compaction_id() == Some(id))
        })
    {
        return;
    }
    if settle_compaction(app, id, auto) {
        if !auto && messages_before.is_some() && messages_after.is_none() {
            add_compaction_receipt(app, &message);
            set_explicit_compaction_status(app, message, StatusToastLevel::Info, false);
            return;
        }
        app.shore.compaction_started |= missed_start;
        // The billed prompt receipt described the pre-compaction context;
        // after the rewrite the local estimate is the honest signal until
        // the next model call bills the new, smaller prompt (#5577).
        app.last_billed_input_tokens = None;
        let keep = codewhale_engine::compaction::inspect_compaction_keep(&app.api_messages);
        let path = if summary_prompt
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty())
        {
            codewhale_engine::compaction::CompactionPath::Summary
        } else {
            codewhale_engine::compaction::CompactionPath::PruneOnly
        };
        let after = messages_after.unwrap_or(app.api_messages.len());
        let before = messages_before.unwrap_or(after);
        app.last_compaction = Some(codewhale_engine::compaction::LastCompactionSnapshot {
            auto,
            coverage: codewhale_engine::compaction::CompactionCoverage {
                path,
                last_round_messages: keep.last_round_messages,
                last_round_tool_results: keep.last_round_tool_results,
                last_round_assistant: keep.last_round_assistant,
                dropped_messages: before.saturating_sub(after),
                anchors_chars: codewhale_engine::compaction::pinned_anchors_text(Some(
                    &app.workspace,
                ))
                .map(|text| text.chars().count())
                .unwrap_or(0),
                // Only the summary path builds a replacement history, so only
                // it spent a verbatim budget (#5956).
                retained_user_message_tokens: match path {
                    codewhale_engine::compaction::CompactionPath::Summary => {
                        app.compaction_retained_user_message_tokens
                    }
                    codewhale_engine::compaction::CompactionPath::PruneOnly => 0,
                },
                operator_instructions_applied: matches!(
                    path,
                    codewhale_engine::compaction::CompactionPath::Summary
                ) && app.compaction_summary_instructions.is_some(),
            },
            messages_before: before,
            messages_after: after,
        });
        append_compaction_receipt(
            app,
            HistoryCell::Notice(NoticeCell::made_room(id, message, summary_prompt)),
        );
    }
}

pub(crate) fn apply_compaction_failed(app: &mut App, id: &str, auto: bool, message: String) {
    if settle_compaction(app, id, auto) {
        add_compaction_receipt(app, &message);
        // A pass the user asked for keeps its sticky footer error. An
        // automatic pass is the engine's own recovery: the transcript receipt
        // records it, and when the turn then fails its error line is the
        // headline. Echoing the same failure in the footer made one failure
        // read as three (experience mark 2).
        if !auto {
            set_explicit_compaction_status(app, message, StatusToastLevel::Error, true);
        }
    }
}

pub(crate) fn apply_compaction_cancelled(app: &mut App, id: &str, auto: bool, message: String) {
    if settle_compaction(app, id, auto) {
        add_compaction_receipt(app, &message);
        set_explicit_compaction_status(app, message, StatusToastLevel::Info, false);
    }
}

/// Esc/Ctrl+C during a compact that is serving an in-flight turn must stop
/// the turn. Compact-only (manual `/compact` with no model request) still
/// cancels just the pass.
#[must_use]
pub(crate) fn compact_interrupt_should_stop_turn(app: &App) -> bool {
    (app.is_compacting || app.manual_compaction_queued)
        && (app.is_loading || matches!(app.runtime_turn_status.as_deref(), Some("in_progress")))
}

/// Cancel the exact queued or running pass without cancelling an unrelated
/// model turn. A locally deferred request has never entered the engine, so it
/// can settle synchronously with no provider call; all dispatched requests
/// wait for the authoritative typed terminal event.
pub(crate) fn try_cancel_compaction(app: &mut App, engine_handle: &EngineHandle) -> bool {
    if !app.is_compacting && !app.manual_compaction_queued {
        return false;
    }

    if !app.is_compacting && app.deferred_manual_compaction.take().is_some() {
        app.retire_event_notices(COMPACTION_PROGRESS);
        app.manual_compaction_queued = false;
        app.manual_compaction_id = None;
        let message = "Making room stopped before it started".to_string();
        add_compaction_receipt(app, &message);
        set_explicit_compaction_status(app, message, StatusToastLevel::Info, false);
        return true;
    }

    let id = app
        .active_compaction
        .as_ref()
        .map(|active| active.id.clone())
        .or_else(|| app.manual_compaction_id.clone());
    let Some(id) = id else {
        return false;
    };

    match engine_handle.cancel_compaction(id) {
        Ok(()) => {
            set_explicit_compaction_status(
                app,
                "Stopping making room…".to_string(),
                StatusToastLevel::Info,
                false,
            );
        }
        Err(error) => {
            let message = format!("Could not stop making room: {error}");
            add_compaction_receipt(app, &message);
            set_explicit_compaction_status(app, message, StatusToastLevel::Error, true);
        }
    }
    true
}

pub(crate) fn try_cancel_purge(app: &mut App, engine_handle: &EngineHandle) -> bool {
    if !app.is_purging {
        return false;
    }
    engine_handle.cancel();
    true
}

pub(crate) fn maybe_warn_context_pressure(app: &mut App) {
    let config = app.compaction_config();
    maybe_warn_context_pressure_for_config(app, &config);
}

pub(crate) fn maybe_warn_context_pressure_for_config(
    app: &mut App,
    config: &codewhale_engine::compaction::CompactionConfig,
) {
    if config.enabled {
        app.clear_context_pressure_sticky_status();
        return;
    }
    let max = config
        .effective_context_window
        .unwrap_or_else(|| app.effective_context_window());
    let Some((used, max, percent)) = context_usage_snapshot_for_window(app, max) else {
        app.clear_context_pressure_sticky_status();
        return;
    };

    let configured_threshold = app.auto_compact_threshold_percent.clamp(10.0, 100.0);
    let warning_threshold = CONTEXT_SUGGEST_COMPACT_THRESHOLD_PERCENT.min(configured_threshold);
    if percent < warning_threshold {
        app.clear_context_pressure_sticky_status();
        return;
    }
    let pressure_level = if percent >= CONTEXT_CRITICAL_THRESHOLD_PERCENT {
        codewhale_runtime::context_budget::PressureLevel::Critical
    } else if percent >= CONTEXT_WARNING_THRESHOLD_PERCENT {
        codewhale_runtime::context_budget::PressureLevel::High
    } else {
        codewhale_runtime::context_budget::PressureLevel::Medium
    };
    if app
        .context_pressure_warning_dismissed
        .is_some_and(|dismissed| pressure_level <= dismissed)
    {
        return;
    }

    // #5239: the meter drives real budgets off this window, so an unverified
    // one must say so next to the numbers that depend on it.
    let window_note = if app.effective_context_window_source().is_verified() {
        ""
    } else {
        ", unverified window"
    };

    let recommendation = "Making room automatically is off. Turn on auto_compact or use /compact.";

    if percent >= CONTEXT_CRITICAL_THRESHOLD_PERCENT {
        set_context_pressure_status(
            app,
            format!(
                "Context critical: {percent:.0}% ({used}/{max} tokens{window_note}). {recommendation}"
            ),
            pressure_level,
        );
        return;
    }

    let status_prefix = if percent >= CONTEXT_WARNING_THRESHOLD_PERCENT {
        "Context high"
    } else {
        "Context building"
    };
    set_context_pressure_status(
        app,
        format!(
            "{status_prefix}: {percent:.0}% ({used}/{max} tokens{window_note}). {recommendation}"
        ),
        pressure_level,
    );
}

fn set_context_pressure_status(
    app: &mut App,
    text: String,
    pressure_level: codewhale_runtime::context_budget::PressureLevel,
) {
    let can_replace = app.sticky_status.as_ref().is_none_or(|status| {
        matches!(
            status.kind,
            crate::tui::app::StatusToastKind::ContextPressure(_)
        )
    });
    if !can_replace {
        return;
    }
    // No TTL: this warning stays visible until compaction or explicit Esc
    // dismissal instead of being pushed out by later transcript activity.
    app.sticky_status = Some(crate::tui::app::StatusToast::context_pressure(
        text,
        pressure_level,
    ));
    app.needs_redraw = true;
}

#[cfg(test)]
mod config_update_tests {
    use super::*;
    use codewhale_engine::core::engine::mock_engine_handle;
    use codewhale_engine::core::ops::Op;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Ends {
        Done,
        Failed,
        Stopped,
    }

    #[test]
    fn every_kind_of_compaction_leaves_one_entry_and_no_pending_notice() {
        let _env = crate::test_support::lock_test_env();
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
        for still in [false, true] {
            for auto in [false, true] {
                for ends in [Ends::Done, Ends::Failed, Ends::Stopped] {
                    let case = format!("still {still}, auto {auto}, {ends:?}");
                    let mut app = App::new(
                        crate::tui::test_support::test_tui_options(dir.path()),
                        &codewhale_runtime::config::Config::default(),
                    );
                    app.low_motion = still;
                    app.add_message(HistoryCell::User {
                        content: "keep this".into(),
                    });
                    app.add_message(HistoryCell::Assistant {
                        content: "and this".into(),
                        streaming: false,
                    });
                    let said = app.history.len();
                    if !auto {
                        app.manual_compaction_queued = true;
                        app.manual_compaction_id = Some("pass".into());
                        show_compaction_progress(&mut app, "queued".into(), true);
                    }
                    apply_compaction_started(&mut app, "pass".into(), auto);
                    assert_eq!(app.history.len(), said, "{case}");
                    for _ in 0..2 {
                        let text = "outcome".to_string();
                        match ends {
                            Ends::Done => apply_compaction_completed(
                                &mut app,
                                "pass",
                                auto,
                                text,
                                Some(9),
                                Some(3),
                                Some("what it kept".into()),
                            ),
                            Ends::Failed => apply_compaction_failed(&mut app, "pass", auto, text),
                            Ends::Stopped => {
                                apply_compaction_cancelled(&mut app, "pass", auto, text);
                            }
                        }
                    }
                    assert_eq!(app.history.len(), said + 1, "{case}");
                    let made_room = matches!(
                        app.history.last(),
                        Some(HistoryCell::Notice(notice))
                            if notice.kind == crate::tui::history::NoticeKind::MadeRoom
                    );
                    assert_eq!(made_room, ends == Ends::Done, "{case}");
                    assert!(
                        matches!(&app.history[0], HistoryCell::User { content } if content == "keep this")
                    );
                    assert!(!app.is_compacting && !app.manual_compaction_queued);
                    assert!(
                        app.status_toasts.iter().all(|toast| toast.text != "queued"),
                        "{case}"
                    );
                    if made_room {
                        assert!(
                            crate::tui::ui::open_details_pager_for_cell(&mut app, said),
                            "{case}"
                        );
                    }
                    apply_compaction_started(&mut app, "next".into(), auto);
                    apply_compaction_failed(&mut app, "next", auto, "later".into());
                    assert_eq!(app.history.len(), said + 2, "{case}");
                }
            }
        }
    }

    #[test]
    fn waiting_behind_a_turn_is_a_notice_and_never_a_second_entry() {
        let _env = crate::test_support::lock_test_env();
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(dir.path()),
            &codewhale_runtime::config::Config::default(),
        );
        show_compaction_progress(&mut app, "queued".into(), true);
        app.prune_expired_status_toasts(Instant::now() + Duration::from_secs(600));
        assert!(app.status_toasts.iter().any(|toast| toast.text == "queued"));
        app.manual_compaction_queued = true;
        app.manual_compaction_id = Some("pass".into());
        apply_compaction_started(&mut app, "pass".into(), false);
        assert!(app.status_toasts.iter().all(|toast| toast.text != "queued"));
        assert!(app.history.is_empty());
    }

    #[test]
    fn failed_and_cancelled_compactions_stay_after_the_active_answer_through_flush() {
        let _env = crate::test_support::lock_test_env();
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(dir.path()),
            &codewhale_runtime::config::Config::default(),
        );
        for (auto, message) in [(true, "Summary failed"), (false, "Compaction cancelled")] {
            let answer = app.history.len();
            let mut active = crate::tui::active_cell::ActiveCell::new();
            active.push_untracked(HistoryCell::Answer {
                content: "Keep both files".into(),
            });
            app.active_cell = Some(active);
            app.active_compaction = Some(ActiveCompaction {
                id: "pass".into(),
                auto,
            });
            app.is_compacting = true;
            let revision = app.active_cell_revision;
            if auto {
                apply_compaction_failed(&mut app, "pass", auto, message.into());
            } else {
                apply_compaction_cancelled(&mut app, "pass", auto, message.into());
            }
            assert_ne!(app.active_cell_revision, revision);
            assert_eq!(app.history.len(), answer);
            let check_order = |app: &App| {
                assert_eq!(app.virtual_cell_count(), answer + 2);
                assert!(matches!(
                    app.cell_at_virtual_index(answer),
                    Some(HistoryCell::Answer { content }) if content == "Keep both files"
                ));
                assert!(matches!(
                    app.cell_at_virtual_index(answer + 1),
                    Some(HistoryCell::System { content }) if content == message
                ));
            };
            check_order(&app);
            app.flush_active_cell();
            check_order(&app);
        }
    }

    #[test]
    fn unchanged_manual_compaction_settles_without_resetting_the_context_meter() {
        let _env = crate::test_support::lock_test_env();
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(dir.path()),
            &codewhale_runtime::config::Config::default(),
        );
        app.last_billed_input_tokens = Some(4477);
        app.manual_compaction_queued = true;
        app.manual_compaction_id = Some("small".into());
        let before = app.history.len();
        apply_compaction_completed(
            &mut app,
            "small",
            false,
            "Kept the original conversation.".into(),
            Some(16),
            None,
            None,
        );
        assert!(!app.manual_compaction_queued);
        assert!(app.manual_compaction_id.is_none());
        assert_eq!(app.last_billed_input_tokens, Some(4477));
        assert!(app.last_compaction.is_none());
        assert_eq!(app.history.len(), before + 1);
    }

    #[tokio::test]
    async fn live_compaction_update_queues_without_waiting_on_engine() {
        let mut mock = mock_engine_handle();
        let compaction = codewhale_engine::compaction::CompactionConfig {
            enabled: false,
            token_threshold: 123,
            model: "deepseek-v4-flash".to_string(),
            effective_context_window: Some(128_000),
            cache_summary: true,
            focus: None,
            runtime_cost_owner: None,
            workspace: None,
            image_input: codewhale_engine::model_profile::SupportState::Unknown,
            summary_instructions: None,
            retained_user_message_tokens:
                codewhale_runtime::config::DEFAULT_COMPACTION_RETAINED_USER_MESSAGE_TOKENS,
            strategy: codewhale_runtime::config::compaction_options::CompactionStrategy::Legacy,
            fold: codewhale_engine::compaction::fold::FoldConfig::default(),
        };

        assert!(try_apply_model_and_compaction_update(
            &mock.handle,
            compaction.clone(),
            AppMode::Agent,
            None,
        ));

        assert!(matches!(
            mock.rx_op.recv().await,
            Some(Op::SetModel {
                model,
                mode: AppMode::Agent,
                route_limits: None,
            }) if model == compaction.model
        ));
        assert!(matches!(
            mock.rx_op.recv().await,
            Some(Op::SetCompaction { config }) if config == compaction
        ));
    }

    /// U03-05: with room for only one op, neither half of the route update
    /// is queued; a model without its compaction budget is a half-applied
    /// route with nothing to roll it back.
    #[tokio::test]
    async fn live_compaction_update_is_all_or_nothing_when_one_slot_is_free() {
        let mut mock = mock_engine_handle();
        let mut fillers = 0;
        while mock.handle.tx_op.capacity() > 1 {
            mock.handle
                .try_send(Op::ListSubAgents)
                .expect("filler op fits");
            fillers += 1;
        }
        let compaction = codewhale_engine::compaction::CompactionConfig {
            model: "deepseek-v4-flash".to_string(),
            ..codewhale_engine::compaction::CompactionConfig::default()
        };

        assert!(!try_apply_model_and_compaction_update(
            &mock.handle,
            compaction,
            AppMode::Agent,
            None,
        ));

        for _ in 0..fillers {
            assert!(matches!(mock.rx_op.try_recv(), Ok(Op::ListSubAgents)));
        }
        assert!(
            mock.rx_op.try_recv().is_err(),
            "no half of the route update may be queued"
        );
    }

    #[cfg(unix)]
    #[test]
    fn compaction_started_submits_pre_compact_observer_hook() {
        use codewhale_config::hooks::{Hook, HookEvent, HooksConfig};
        use codewhale_engine::hooks::HookExecutor;
        use std::time::{Duration, Instant};

        let _env_lock = crate::test_support::lock_test_env();
        let dir = tempfile::tempdir().expect("tempdir");
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", dir.path());
        let marker = dir.path().join("pre_compact.json");
        let cmd = format!("cat > '{}'", marker.display());

        let mut app = App::new(
            crate::tui::test_support::test_tui_options(dir.path()),
            &codewhale_runtime::config::Config::default(),
        );
        app.session.total_conversation_tokens = 2048;
        app.hooks = HookExecutor::new(
            HooksConfig {
                enabled: true,
                hooks: vec![Hook::new(HookEvent::PreCompact, &cmd)],
                ..HooksConfig::default()
            },
            dir.path().to_path_buf(),
        );

        apply_compaction_started(&mut app, "cmp_1".to_string(), true);

        let deadline = Instant::now() + Duration::from_secs(3);
        let raw = loop {
            if let Ok(content) = std::fs::read_to_string(&marker)
                && !content.is_empty()
            {
                break content;
            }
            assert!(
                Instant::now() < deadline,
                "pre_compact hook did not write payload"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let payload: serde_json::Value = serde_json::from_str(&raw).expect("valid json payload");
        assert_eq!(payload["event"], "pre_compact");
        assert_eq!(payload["trigger"], "auto");
        assert_eq!(payload["token_count"], 2048);
    }
}
