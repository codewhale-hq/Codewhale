use super::event_loop::route_key_to_view_stack;
use super::*;
use crate::tui::onboarding::trust_directory::{TrustChoice, TrustQuestion, answer};

pub(crate) const TYPED_TOGETHER: Duration = Duration::from_millis(50);
const HELD_KEY_STARTS: Duration = Duration::from_millis(600);
const HELD_KEY_GAP: Duration = Duration::from_millis(150);

pub(crate) fn note_drawn(app: &mut App) {
    if trust_question_has_the_screen(app) && app.trust_question.controls_visible {
        app.trust_question
            .shown_since
            .get_or_insert_with(Instant::now);
    } else {
        app.trust_question = TrustQuestion::default();
    }
}

pub(crate) fn key_for_overlay(
    app: &mut App,
    key: KeyEvent,
    observed_at: Instant,
) -> Option<Vec<ViewEvent>> {
    app.trust_question = TrustQuestion::default();
    app.needs_redraw = true;
    route_key_to_view_stack(app, key, observed_at)
}

pub(crate) fn is_text(key: &KeyEvent) -> bool {
    key.kind != KeyEventKind::Release
        && matches!(key.code, KeyCode::Char(_) | KeyCode::Enter | KeyCode::Tab)
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
}

fn is_deliberate(app: &mut App, key: &KeyEvent, observed_at: Instant) -> bool {
    if key.kind == KeyEventKind::Release {
        return false;
    }
    let question = &mut app.trust_question;
    let held = question
        .last_text_at
        .is_some_and(|last| observed_at.saturating_duration_since(last) < HELD_KEY_GAP);
    if is_text(key) {
        question.last_text_at = Some(observed_at);
    }
    let Some(shown) = question.shown_since else {
        return false;
    };
    if matches!(
        key.code,
        KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
    ) {
        return observed_at >= shown;
    }
    key.kind == KeyEventKind::Press && !held && observed_at >= shown + HELD_KEY_STARTS
}

pub(crate) fn handle_key(
    app: &mut App,
    config: &Config,
    key: &KeyEvent,
    observed_at: Instant,
    text_follows: impl FnOnce() -> io::Result<bool>,
) -> io::Result<bool> {
    if !is_deliberate(app, key, observed_at) {
        return Ok(false);
    }
    let Some(choice) = answer(app, key) else {
        return Ok(false);
    };
    if text_follows()? {
        return Ok(false);
    }
    match choice {
        TrustChoice::Trust => {
            if let Err(err) = complete_trust_directory_onboarding(app, config) {
                app.show_onboarding_notice(
                    format!("Failed to trust workspace: {err}"),
                    StatusToastLevel::Error,
                );
            }
        }
        TrustChoice::ContinueUntrusted => continue_without_trusting_directory(app),
        TrustChoice::Quit => return Ok(true),
    }
    Ok(false)
}
