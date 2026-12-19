use super::*;

use crate::tui::ui::apply::{
    apply_user_input_cancelled, apply_user_input_submitted, present_user_input_request,
};
use crate::tui::ui::approval_routing::resolve_stale_parent_request;
use codewhale_engine::purge::{
    PREVIEW_APPLY_LABEL, PREVIEW_CANCEL_LABEL, PREVIEW_QUESTION_ID, PREVIEW_REQUEST_ID_PREFIX,
    preview_confirmed, preview_request,
};
use codewhale_localization::{Locale, MessageId, tr};
use ratatui::{buffer::Buffer, layout::Rect};

fn preview() -> codewhale_engine::tools::user_input::UserInputRequest {
    preview_request(
        "Purge preview: 1 operation(s) on 3 message(s). Nothing changes until you confirm.\n\
         - remove message 2 (assistant, \"remove me\")",
    )
}

fn render_modal(app: &App) -> String {
    let area = Rect::new(0, 0, 120, 60);
    let mut buf = Buffer::empty(area);
    app.view_stack.render(area, &mut buf);
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn without_cjk_spacing(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    for (idx, ch) in chars.iter().enumerate() {
        if *ch == ' ' && idx > 0 && idx + 1 < chars.len() {
            let prev_cjk = !chars[idx - 1].is_ascii();
            let next_cjk = !chars[idx + 1].is_ascii();
            if prev_cjk || next_cjk {
                continue;
            }
        }
        out.push(*ch);
    }
    out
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

#[tokio::test]
async fn purge_preview_request_survives_idle_stale_parent_routing() {
    for (is_loading, suppress) in [(false, false), (true, true)] {
        let mut app = create_test_app();
        app.is_loading = is_loading;
        app.is_purging = true;
        app.suppress_stream_events_until_turn_complete = suppress;
        let mut mock = mock_engine_handle();
        let id = format!("{PREVIEW_REQUEST_ID_PREFIX}idle-test");
        let event = EngineEvent::UserInputRequired {
            id: id.clone(),
            request: preview(),
        };

        let resolved = resolve_stale_parent_request(&mut app, &mock.handle, &event).await;
        assert!(
            !resolved,
            "purge preview must not be treated as stale parent"
        );
        let canceled = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            mock.recv_user_input_cancellation(),
        )
        .await;
        assert!(
            canceled.is_err(),
            "no cancellation should be sent to engine"
        );

        let EngineEvent::UserInputRequired { id, request } = event else {
            unreachable!("fixture is UserInputRequired");
        };
        present_user_input_request(&mut app, id.clone(), request);
        assert_eq!(app.view_stack.top_kind(), Some(ModalKind::UserInput));
        let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
        assert!(matches!(
            events.as_slice(),
            [ViewEvent::UserInputSubmitted { tool_id, .. }] if tool_id == &id
        ));
    }
}

#[test]
fn purge_preview_modal_localizes_fixed_copy_for_non_english_locale() {
    let mut app = create_test_app();
    app.ui_locale = Locale::ZhHans;
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}localized");
    present_user_input_request(&mut app, id, preview());

    let question = &app
        .view_stack
        .user_input_view()
        .expect("purge preview modal")
        .request()
        .questions[0];
    assert_eq!(
        question.header,
        tr(Locale::ZhHans, MessageId::PurgePreviewHeader)
    );
    assert_eq!(
        question.question,
        tr(Locale::ZhHans, MessageId::PurgePreviewQuestion)
    );
    assert_eq!(
        question.options[0].label,
        tr(Locale::ZhHans, MessageId::PurgePreviewApplyLabel)
    );
    assert_eq!(
        question.options[0].description,
        tr(Locale::ZhHans, MessageId::PurgePreviewApplyDescription)
    );
    assert_eq!(
        question.options[1].label,
        tr(Locale::ZhHans, MessageId::PurgePreviewCancelLabel)
    );
    assert_eq!(
        question.options[1].description,
        tr(Locale::ZhHans, MessageId::PurgePreviewCancelDescription)
    );
    assert!(
        question
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("- remove message 2")
    );

    let rendered = render_modal(&app);
    let rendered = without_cjk_spacing(&rendered);
    for expected in [
        tr(Locale::ZhHans, MessageId::PurgePreviewHeader),
        tr(Locale::ZhHans, MessageId::PurgePreviewQuestion),
        tr(Locale::ZhHans, MessageId::PurgePreviewApplyLabel),
        tr(Locale::ZhHans, MessageId::PurgePreviewApplyDescription),
        tr(Locale::ZhHans, MessageId::PurgePreviewCancelLabel),
        tr(Locale::ZhHans, MessageId::PurgePreviewCancelDescription),
    ] {
        assert!(
            rendered.contains(expected.as_ref()),
            "missing {expected:?} in:\n{rendered}"
        );
    }
    assert!(
        !rendered.contains("Apply these context purge operations?"),
        "{rendered}"
    );
    assert!(!rendered.contains(PREVIEW_APPLY_LABEL), "{rendered}");
    assert!(
        !rendered.contains("Keep the conversation history unchanged"),
        "{rendered}"
    );
}

#[test]
fn purge_preview_modal_keeps_english_copy_for_english_locale() {
    let mut app = create_test_app();
    app.ui_locale = Locale::En;
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}english");
    present_user_input_request(&mut app, id, preview());

    let rendered = render_modal(&app);
    for expected in [
        "Purge preview",
        "Apply these context purge operations?",
        PREVIEW_APPLY_LABEL,
        "Apply the previewed operations to the conversation history",
        "Cancel",
        "Keep the conversation history unchanged",
    ] {
        assert!(
            rendered.contains(expected),
            "missing {expected:?} in:\n{rendered}"
        );
    }
}

#[test]
fn every_shipped_locale_round_trips_purge_preview_answers() {
    for locale in Locale::shipped_complete() {
        for cancel in [false, true] {
            let mut app = create_test_app();
            app.ui_locale = *locale;
            let id = format!(
                "{PREVIEW_REQUEST_ID_PREFIX}locale-{}-{cancel}",
                locale.tag()
            );
            present_user_input_request(&mut app, id.clone(), preview());
            let question = &app
                .view_stack
                .user_input_view()
                .expect("purge preview modal")
                .request()
                .questions[0];
            if *locale != Locale::En {
                assert_ne!(question.header, "Purge preview", "{}", locale.tag());
                assert_ne!(
                    question.question,
                    "Apply these context purge operations?",
                    "{}",
                    locale.tag()
                );
                assert_ne!(
                    question.options[0].label,
                    PREVIEW_APPLY_LABEL,
                    "{}",
                    locale.tag()
                );
                assert_ne!(
                    question.options[1].label,
                    PREVIEW_CANCEL_LABEL,
                    "{}",
                    locale.tag()
                );
                assert_ne!(
                    question.options[0].label,
                    question.options[1].label,
                    "{}",
                    locale.tag()
                );
            }
            if cancel {
                app.view_stack.handle_key(KeyEvent::from(KeyCode::Down));
            }
            let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
            let [ViewEvent::UserInputSubmitted { tool_id, response }] = events.as_slice() else {
                panic!("{} expected submission, got {events:?}", locale.tag());
            };
            assert_eq!(tool_id, &id, "{}", locale.tag());
            if *locale != Locale::En {
                let picked = if cancel {
                    tr(*locale, MessageId::PurgePreviewCancelLabel)
                } else {
                    tr(*locale, MessageId::PurgePreviewApplyLabel)
                };
                assert_eq!(
                    response.answers[0].value.as_str(),
                    picked.as_ref(),
                    "{}",
                    locale.tag()
                );
            }
            let displayed = codewhale_engine::purge::preview_request("preview");
            let mut displayed = displayed;
            displayed.questions[0].options[0].label =
                tr(*locale, MessageId::PurgePreviewApplyLabel).into_owned();
            displayed.questions[0].options[1].label =
                tr(*locale, MessageId::PurgePreviewCancelLabel).into_owned();
            displayed
                .validate_response(response)
                .unwrap_or_else(|error| panic!("{}: {error:?}", locale.tag()));
            assert_eq!(response.answers[0].id, PREVIEW_QUESTION_ID);
            let expected = if cancel {
                tr(*locale, MessageId::PurgePreviewCancelLabel)
            } else {
                tr(*locale, MessageId::PurgePreviewApplyLabel)
            };
            assert_eq!(
                response.answers[0].value.as_str(),
                expected.as_ref(),
                "{}",
                locale.tag()
            );
        }
    }
}

#[tokio::test]
async fn purge_preview_localized_confirmation_reaches_engine_for_canonicalization() {
    let mut app = create_test_app();
    app.ui_locale = Locale::ZhHans;
    let mut mock = mock_engine_handle();
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}localized-confirm");
    present_user_input_request(&mut app, id.clone(), preview());

    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
    let [ViewEvent::UserInputSubmitted { tool_id, response }] = events.as_slice() else {
        panic!("expected localized confirmation, got {events:?}");
    };
    assert_eq!(
        response.answers[0].value.as_str(),
        tr(Locale::ZhHans, MessageId::PurgePreviewApplyLabel).as_ref()
    );
    let (tool_id, response) = (tool_id.clone(), response.clone());
    let handle = mock.handle.clone();

    let (_, received) = tokio::join!(
        apply_user_input_submitted(&mut app, &handle, tool_id, response),
        mock.recv_user_input_submission(),
    );
    let (received_id, received_response) = received.expect("engine received the confirmation");
    assert_eq!(received_id, id);
    let displayed = codewhale_engine::purge::preview_request("preview");
    let mut displayed = displayed;
    displayed.questions[0].options[0].label =
        tr(Locale::ZhHans, MessageId::PurgePreviewApplyLabel).into_owned();
    displayed.questions[0].options[1].label =
        tr(Locale::ZhHans, MessageId::PurgePreviewCancelLabel).into_owned();
    displayed
        .validate_response(&received_response)
        .expect("engine validation accepts localized confirmation");
    assert_eq!(
        received_response.answers[0].value.as_str(),
        tr(Locale::ZhHans, MessageId::PurgePreviewApplyLabel).as_ref()
    );
    assert!(app.pending_user_input_prompt.is_none());
}
