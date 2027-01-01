use super::{bank_live_turn_time, push_turn_interrupted_record};
use crate::tui::history::HistoryCell;
use std::time::{Duration, Instant};

fn app() -> (tempfile::TempDir, crate::tui::app::App) {
    let temp = tempfile::tempdir().expect("tempdir");
    let app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options(temp.path()),
    );
    (temp, app)
}

#[test]
fn interrupt_record_is_a_durable_system_cell_with_work_time() {
    let _home = crate::test_support::SealedHome::new();
    let (_temp, mut app) = app();
    let before = app.history.len();
    push_turn_interrupted_record(&mut app, Duration::from_secs(75));
    push_turn_interrupted_record(&mut app, Duration::ZERO);
    assert_eq!(app.history.len(), before + 2);
    let HistoryCell::System { content } = &app.history[before] else {
        panic!("expected HistoryCell::System");
    };
    assert!(content.contains("1m 15s"), "{content}");
    let HistoryCell::System { content } = &app.history[before + 1] else {
        panic!("expected HistoryCell::System");
    };
    assert!(!content.contains("{duration}"), "{content}");
    let receipt = content.clone();
    app.report_engine_status(receipt.clone());
    assert!(!app.status_toasts.iter().any(|toast| toast.text == receipt));
    let update = format!("{receipt} The session goal stays active.");
    app.report_engine_status(update.clone());
    assert!(app.status_toasts.iter().any(|toast| toast.text == update));
}

#[test]
fn an_interruption_receipt_retires_only_generic_cancel_feedback() {
    use super::{StatusToastKind, StatusToastLevel};
    let _home = crate::test_support::SealedHome::new();
    let (_temp, mut app) = app();
    for kind in [StatusToastKind::Ordinary, StatusToastKind::CommandReceipt] {
        app.show_turn_cancellation(kind);
        assert!(
            app.status_toasts
                .iter()
                .any(|t| t.text == "Request cancelled")
        );
        app.show_event_notice(
            "Request cancelled; prompt restored to composer",
            StatusToastLevel::Warning,
        );
        push_turn_interrupted_record(&mut app, Duration::ZERO);
        assert!(
            !app.status_toasts
                .iter()
                .any(|t| t.text == "Request cancelled")
        );
        assert!(
            app.status_toasts
                .iter()
                .any(|t| t.text.contains("prompt restored"))
        );
    }
}

#[test]
fn banking_the_live_turn_keeps_the_worked_total_from_dropping() {
    let _home = crate::test_support::SealedHome::new();
    let (_temp, mut app) = app();
    app.cumulative_turn_duration = Duration::from_secs(30);
    app.turn_started_at = Instant::now().checked_sub(Duration::from_secs(10));
    app.active_turn_user_index = Some(0);
    bank_live_turn_time(&mut app);
    assert!(app.turn_started_at.is_none());
    assert!(app.cumulative_turn_duration >= Duration::from_secs(40));
    assert!(app.turn_work_durations.contains_key(&0));
    let banked = app.cumulative_turn_duration;
    bank_live_turn_time(&mut app);
    assert_eq!(app.cumulative_turn_duration, banked);
}
