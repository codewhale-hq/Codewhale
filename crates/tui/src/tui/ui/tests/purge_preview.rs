use super::*;

use crate::tui::ui::apply::{
    apply_user_input_cancelled, apply_user_input_submitted, present_user_input_request,
};
use codewhale_engine::purge::{PREVIEW_APPLY_LABEL, preview_confirmed, preview_request};

fn preview() -> codewhale_engine::tools::user_input::UserInputRequest {
    preview_request(
        "Purge preview: 1 operation(s) on 3 message(s). Nothing changes until you confirm.\n\
         - remove message 2 (assistant, \"remove me\")",
    )
}

#[test]
fn purge_preview_opens_in_the_shared_user_input_modal() {
    let mut app = create_test_app();
    let id = "codewhale:purge-preview:display".to_string();
    present_user_input_request(&mut app, id.clone(), preview());

    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::UserInput));
    let (pending_id, pending) = app
        .pending_user_input_prompt
        .as_ref()
        .expect("purge preview is the pending user input");
    assert_eq!(pending_id, &id);
    let detail = pending.questions[0].detail.as_deref().unwrap_or_default();
    assert!(detail.contains("- remove message 2"), "{detail}");
    assert_eq!(pending.questions[0].options[0].label, PREVIEW_APPLY_LABEL);

    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
    assert!(
        matches!(
            events.as_slice(),
            [ViewEvent::UserInputSubmitted { tool_id, response }]
                if tool_id == &id
                    && response.answers.len() == 1
                    && response.answers[0].value == PREVIEW_APPLY_LABEL
        ),
        "{events:?}"
    );
}

#[test]
fn purge_preview_escape_emits_cancellation() {
    let mut app = create_test_app();
    let id = "codewhale:purge-preview:escape".to_string();
    present_user_input_request(&mut app, id.clone(), preview());

    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Esc));
    assert!(
        matches!(
            events.as_slice(),
            [ViewEvent::UserInputCancelled { tool_id }] if tool_id == &id
        ),
        "{events:?}"
    );
}

#[tokio::test]
async fn purge_preview_confirm_reaches_the_engine_as_user_input() {
    let mut app = create_test_app();
    let mut mock = mock_engine_handle();
    let id = "codewhale:purge-preview:confirm".to_string();
    present_user_input_request(&mut app, id.clone(), preview());

    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
    let [ViewEvent::UserInputSubmitted { tool_id, response }] = events.as_slice() else {
        panic!("expected confirmation submission, got {events:?}");
    };
    let (tool_id, response) = (tool_id.clone(), response.clone());
    let handle = mock.handle.clone();

    let (_, received) = tokio::join!(
        apply_user_input_submitted(&mut app, &handle, tool_id, response),
        mock.recv_user_input_submission(),
    );
    let (received_id, received_response) = received.expect("engine received the confirmation");
    assert_eq!(received_id, id);
    assert!(preview_confirmed(&received_response));
    assert!(app.pending_user_input_prompt.is_none());
    assert!(app.view_stack.is_empty());
}

#[tokio::test]
async fn purge_preview_cancel_reaches_the_engine_as_cancellation() {
    let mut app = create_test_app();
    let mut mock = mock_engine_handle();
    let id = "codewhale:purge-preview:cancel".to_string();
    present_user_input_request(&mut app, id.clone(), preview());

    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Esc));
    let [ViewEvent::UserInputCancelled { tool_id }] = events.as_slice() else {
        panic!("expected cancellation, got {events:?}");
    };
    let tool_id = tool_id.clone();
    let handle = mock.handle.clone();

    let (_, cancelled) = tokio::join!(
        apply_user_input_cancelled(&mut app, &handle, tool_id),
        mock.recv_user_input_cancellation(),
    );
    assert_eq!(cancelled.as_deref(), Some(id.as_str()));
    assert!(app.pending_user_input_prompt.is_none());
    assert!(app.view_stack.is_empty());
}
