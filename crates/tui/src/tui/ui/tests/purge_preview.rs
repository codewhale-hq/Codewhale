use super::*;

use crate::tui::ui::approval_routing::resolve_stale_parent_request;
use codewhale_engine::purge::{
    PREVIEW_APPLY_LABEL, PREVIEW_CANCEL_LABEL, PREVIEW_REQUEST_ID_PREFIX, PairedPurgeChange,
    PurgeChange, PurgeMatch, PurgePreview, PurgeTarget, preview_confirmed, preview_request,
};
use codewhale_localization::{Locale, MessageId, tr};
use ratatui::{buffer::Buffer, layout::Rect};

fn preview() -> codewhale_engine::tools::user_input::UserInputRequest {
    let target = |message, role: &str, snippet: &str| PurgeTarget {
        message,
        role: role.to_string(),
        snippet: snippet.to_string(),
    };
    preview_request(PurgePreview {
        message_count: 8,
        changes: vec![
            PurgeChange::Remove(target(1, "user", "keep prompt")),
            PurgeChange::Offload(target(4, "assistant", "archive me")),
            PurgeChange::Replace {
                message: 2,
                block: 0,
                pattern: "read \\d+ files".to_string(),
                with: "read files".to_string(),
                matched: Some(PurgeMatch {
                    text: "read 12 files".to_string(),
                    occurrences: 1,
                }),
            },
            PurgeChange::Replace {
                message: 3,
                block: 0,
                pattern: "missing pattern".to_string(),
                with: "x".to_string(),
                matched: None,
            },
        ],
        paired: vec![
            PairedPurgeChange {
                target: target(6, "user", "paired removal result"),
                paired_with: 5,
                offloaded: false,
            },
            PairedPurgeChange {
                target: target(8, "user", "paired offload result"),
                paired_with: 7,
                offloaded: true,
            },
        ],
    })
}

fn preview_detail() -> &'static str {
    "Purge preview: 4 operation(s) on 8 message(s). Nothing changes until you confirm.\n\
     - remove message 1 (user, \"keep prompt\")\n\
     - offload message 4 (assistant, \"archive me\")\n\
     - replace message 2 block 0: /read \\d+ files/ → \"read files\" (matched: \"read 12 files\", 1 occurrence(s))\n\
     - replace message 3 block 0: /missing pattern/ → \"x\" (no match)\n\
     Also changed by tool-call pairing:\n\
     - also remove message 6 (paired with 5): (user, \"paired removal result\")\n\
     - also offload message 8 (paired with 7): (user, \"paired offload result\")"
}

fn localized(locale: Locale, id: MessageId, args: &[(&str, &str)]) -> String {
    let mut copy = tr(locale, id).into_owned();
    for (key, value) in args {
        copy = copy.replace(&format!("{{{key}}}"), value);
    }
    copy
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

fn settle_key_guard(app: &App) {
    app.view_stack
        .user_input_view()
        .expect("purge preview modal")
        .settle_key_guard();
}

fn choose_apply(app: &mut App) -> Vec<ViewEvent> {
    settle_key_guard(app);
    assert!(
        app.view_stack
            .handle_key(KeyEvent::from(KeyCode::Up))
            .is_empty()
    );
    app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter))
}

fn submitted_choice(events: &[ViewEvent]) -> Option<&str> {
    match events {
        [ViewEvent::UserInputSubmitted { response, .. }] => {
            Some(response.answers[0].value.as_str())
        }
        _ => None,
    }
}

fn click_apply_row(app: &mut App) -> Vec<ViewEvent> {
    let row = render_modal(app)
        .lines()
        .position(|line| line.contains(&format!("1) {PREVIEW_APPLY_LABEL}")))
        .expect("apply row painted");
    app.view_stack.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 20,
        row: u16::try_from(row).unwrap(),
        modifiers: KeyModifiers::NONE,
    })
}

const ENGLISH_FIXED_COPY: &[&str] = &[
    "Purge preview: 4 operation(s) on 8 message(s). Nothing changes until you confirm.",
    "operation(s)",
    "Nothing changes until you confirm.",
    "- remove message",
    "- offload message",
    "- also remove message",
    "- also offload message",
    "Also changed by tool-call pairing:",
    " (paired with ",
    "matched:",
    "no match",
    "- replace message",
    "occurrence(s)",
];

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
    assert!(detail.contains("- remove message 1"), "{detail}");
    assert_eq!(pending.questions[0].options[0].label, PREVIEW_APPLY_LABEL);

    let events = choose_apply(&mut app);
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

    let events = choose_apply(&mut app);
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
    let detail = question.detail.as_deref().unwrap_or_default();
    for fixed_english in ENGLISH_FIXED_COPY {
        assert!(
            !detail.contains(fixed_english),
            "detail kept the English copy {fixed_english:?}: {detail}"
        );
    }
    for dynamic in [
        "user",
        "keep prompt",
        "assistant",
        "archive me",
        "read 12 files",
        "missing pattern",
        "paired removal result",
        "paired offload result",
    ] {
        assert!(
            detail.contains(dynamic),
            "detail dropped the dynamic part {dynamic:?}: {detail}"
        );
    }
    for expected in [
        localized(
            Locale::ZhHans,
            MessageId::PurgePreviewSummary,
            &[("ops", "4"), ("messages", "8")],
        ),
        localized(
            Locale::ZhHans,
            MessageId::PurgePreviewRemove,
            &[("id", "1"), ("role", "user"), ("snippet", "keep prompt")],
        ),
        localized(
            Locale::ZhHans,
            MessageId::PurgePreviewOffload,
            &[
                ("id", "4"),
                ("role", "assistant"),
                ("snippet", "archive me"),
            ],
        ),
        format!(
            "{} {}",
            localized(
                Locale::ZhHans,
                MessageId::PurgePreviewReplace,
                &[
                    ("id", "2"),
                    ("block", "0"),
                    ("pattern", "read \\d+ files"),
                    ("with", "read files"),
                ],
            ),
            localized(
                Locale::ZhHans,
                MessageId::PurgePreviewReplaceMatched,
                &[("matched", "read 12 files"), ("count", "1")],
            ),
        ),
        format!(
            "{} {}",
            localized(
                Locale::ZhHans,
                MessageId::PurgePreviewReplace,
                &[
                    ("id", "3"),
                    ("block", "0"),
                    ("pattern", "missing pattern"),
                    ("with", "x"),
                ],
            ),
            tr(Locale::ZhHans, MessageId::PurgePreviewReplaceNoMatch),
        ),
        localized(Locale::ZhHans, MessageId::PurgePreviewPairedHeader, &[]),
        localized(
            Locale::ZhHans,
            MessageId::PurgePreviewPairedRemove,
            &[
                ("id", "6"),
                ("paired", "5"),
                ("role", "user"),
                ("snippet", "paired removal result"),
            ],
        ),
        localized(
            Locale::ZhHans,
            MessageId::PurgePreviewPairedOffload,
            &[
                ("id", "8"),
                ("paired", "7"),
                ("role", "user"),
                ("snippet", "paired offload result"),
            ],
        ),
    ] {
        assert!(
            detail.contains(expected.as_str()),
            "detail is missing the localized copy {expected:?}: {detail}"
        );
    }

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

    let question = &app
        .view_stack
        .user_input_view()
        .expect("purge preview modal")
        .request()
        .questions[0];
    assert_eq!(
        question.detail.as_deref(),
        Some(preview_detail()),
        "the english preview must stay byte-identical"
    );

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
fn every_shipped_locale_localizes_the_preview_detail() {
    for locale in Locale::shipped_complete() {
        let mut app = create_test_app();
        app.ui_locale = *locale;
        let id = format!("{PREVIEW_REQUEST_ID_PREFIX}detail-{}", locale.tag());
        present_user_input_request(&mut app, id, preview());

        let detail = app
            .view_stack
            .user_input_view()
            .expect("purge preview modal")
            .request()
            .questions[0]
            .detail
            .clone()
            .unwrap_or_default();
        if *locale == Locale::En {
            assert_eq!(detail, preview_detail());
            continue;
        }
        for english in ENGLISH_FIXED_COPY {
            assert!(
                !detail.contains(english),
                "{} kept the English copy {english:?}: {detail}",
                locale.tag()
            );
        }
        for dynamic in [
            "user",
            "keep prompt",
            "assistant",
            "archive me",
            "read 12 files",
            "missing pattern",
            "paired removal result",
            "paired offload result",
        ] {
            assert!(
                detail.contains(dynamic),
                "{} dropped the dynamic part {dynamic:?}: {detail}",
                locale.tag()
            );
        }
        for expected in [
            localized(
                *locale,
                MessageId::PurgePreviewSummary,
                &[("ops", "4"), ("messages", "8")],
            ),
            localized(
                *locale,
                MessageId::PurgePreviewRemove,
                &[("id", "1"), ("role", "user"), ("snippet", "keep prompt")],
            ),
            localized(
                *locale,
                MessageId::PurgePreviewOffload,
                &[
                    ("id", "4"),
                    ("role", "assistant"),
                    ("snippet", "archive me"),
                ],
            ),
            format!(
                "{} {}",
                localized(
                    *locale,
                    MessageId::PurgePreviewReplace,
                    &[
                        ("id", "2"),
                        ("block", "0"),
                        ("pattern", "read \\d+ files"),
                        ("with", "read files"),
                    ],
                ),
                localized(
                    *locale,
                    MessageId::PurgePreviewReplaceMatched,
                    &[("matched", "read 12 files"), ("count", "1")],
                ),
            ),
            format!(
                "{} {}",
                localized(
                    *locale,
                    MessageId::PurgePreviewReplace,
                    &[
                        ("id", "3"),
                        ("block", "0"),
                        ("pattern", "missing pattern"),
                        ("with", "x"),
                    ],
                ),
                tr(*locale, MessageId::PurgePreviewReplaceNoMatch),
            ),
            localized(*locale, MessageId::PurgePreviewPairedHeader, &[]),
            localized(
                *locale,
                MessageId::PurgePreviewPairedRemove,
                &[
                    ("id", "6"),
                    ("paired", "5"),
                    ("role", "user"),
                    ("snippet", "paired removal result"),
                ],
            ),
            localized(
                *locale,
                MessageId::PurgePreviewPairedOffload,
                &[
                    ("id", "8"),
                    ("paired", "7"),
                    ("role", "user"),
                    ("snippet", "paired offload result"),
                ],
            ),
        ] {
            assert!(
                detail.contains(expected.as_str()),
                "{} is missing the localized copy {expected:?}: {detail}",
                locale.tag()
            );
        }
    }
}

#[test]
fn localized_locale_submits_canonical_labels_and_passes_engine_validation() {
    let mut app = create_test_app();
    app.ui_locale = Locale::ZhHans;
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}localized-confirm");
    present_user_input_request(&mut app, id, preview());

    let view = app
        .view_stack
        .user_input_view()
        .expect("purge preview modal");
    let question = &view.request().questions[0];
    assert_eq!(
        question.options[0].label,
        tr(Locale::ZhHans, MessageId::PurgePreviewApplyLabel)
    );
    assert_eq!(
        question.options[1].label,
        tr(Locale::ZhHans, MessageId::PurgePreviewCancelLabel)
    );

    let apply_answers = view.answers_for_selection(0);
    assert_eq!(apply_answers[0].label, PREVIEW_APPLY_LABEL);
    assert_eq!(apply_answers[0].value, PREVIEW_APPLY_LABEL);
    preview()
        .validate_response(&codewhale_engine::tools::user_input::UserInputResponse {
            answers: apply_answers,
        })
        .expect("first apply submission passes canonical engine validation");

    let cancel_answers = view.answers_for_selection(1);
    assert_eq!(cancel_answers[0].label, PREVIEW_CANCEL_LABEL);
    assert_eq!(cancel_answers[0].value, PREVIEW_CANCEL_LABEL);
    preview()
        .validate_response(&codewhale_engine::tools::user_input::UserInputResponse {
            answers: cancel_answers,
        })
        .expect("first cancel submission passes canonical engine validation");
}

#[test]
fn every_shipped_locale_renders_localized_copy_and_submits_canonical_answers() {
    for locale in Locale::shipped_complete() {
        for cancel in [false, true] {
            let mut app = create_test_app();
            app.ui_locale = *locale;
            let id = format!(
                "{PREVIEW_REQUEST_ID_PREFIX}locale-{}-{cancel}",
                locale.tag()
            );
            present_user_input_request(&mut app, id.clone(), preview());

            let rendered = without_cjk_spacing(&render_modal(&app));
            let localized = if cancel {
                tr(*locale, MessageId::PurgePreviewCancelLabel)
            } else {
                tr(*locale, MessageId::PurgePreviewApplyLabel)
            };
            assert!(
                rendered.contains(without_cjk_spacing(localized.as_ref()).as_str()),
                "{} missing {localized:?} in:\n{rendered}",
                locale.tag()
            );
            assert!(
                !rendered.contains(PREVIEW_APPLY_LABEL) || *locale == Locale::En,
                "{} leaked canonical Apply label:\n{rendered}",
                locale.tag()
            );

            let events = if cancel {
                app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter))
            } else {
                choose_apply(&mut app)
            };
            let [ViewEvent::UserInputSubmitted { tool_id, response }] = events.as_slice() else {
                panic!("{} expected submission, got {events:?}", locale.tag());
            };
            assert_eq!(tool_id, &id, "{}", locale.tag());
            assert_eq!(
                response.answers[0].value,
                if cancel {
                    PREVIEW_CANCEL_LABEL
                } else {
                    PREVIEW_APPLY_LABEL
                },
                "{}",
                locale.tag()
            );
            assert_eq!(response.answers[0].label, response.answers[0].value);
            assert!(preview_confirmed(response) == !cancel, "{}", locale.tag());
            preview()
                .validate_response(response)
                .unwrap_or_else(|error| panic!("{}: {error:?}", locale.tag()));
        }
    }
}

#[tokio::test]
async fn purge_preview_localized_submission_reaches_engine_as_canonical_response() {
    let mut app = create_test_app();
    app.ui_locale = Locale::ZhHans;
    let mut mock = mock_engine_handle();
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}localized-confirm");
    present_user_input_request(&mut app, id.clone(), preview());

    let view = app
        .view_stack
        .user_input_view()
        .expect("purge preview modal");
    let answers = view.answers_for_selection(0);
    let events = choose_apply(&mut app);
    let [ViewEvent::UserInputSubmitted { tool_id, response }] = events.as_slice() else {
        panic!("expected localized confirmation, got {events:?}");
    };
    assert_eq!(response.answers[0].value, PREVIEW_APPLY_LABEL);
    assert_eq!(
        response,
        &codewhale_engine::tools::user_input::UserInputResponse { answers }
    );
    let (tool_id, response) = (tool_id.clone(), response.clone());
    let handle = mock.handle.clone();

    let (_, received) = tokio::join!(
        apply_user_input_submitted(&mut app, &handle, tool_id, response),
        mock.recv_user_input_submission(),
    );
    let (received_id, received_response) = received.expect("engine received the confirmation");
    assert_eq!(received_id, id);
    preview()
        .validate_response(&received_response)
        .expect("engine validation accepts canonical confirmation");
    assert_eq!(
        received_response.answers[0].value.as_str(),
        PREVIEW_APPLY_LABEL
    );
    assert!(app.pending_user_input_prompt.is_none());
}

#[tokio::test]
async fn purge_choice_joins_the_transcript_in_the_language_it_was_shown() {
    for (locale, cancel, label) in [
        (Locale::ZhHans, false, MessageId::PurgePreviewApplyLabel),
        (Locale::Fr, true, MessageId::PurgePreviewCancelLabel),
        (Locale::En, false, MessageId::PurgePreviewApplyLabel),
    ] {
        let mut app = create_test_app();
        app.ui_locale = locale;
        let mut mock = mock_engine_handle();
        let id = format!("{PREVIEW_REQUEST_ID_PREFIX}transcript");
        present_user_input_request(&mut app, id, preview());
        let events = if cancel {
            app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter))
        } else {
            choose_apply(&mut app)
        };
        let [ViewEvent::UserInputSubmitted { tool_id, response }] = events.as_slice() else {
            panic!("expected submission, got {events:?}");
        };
        let handle = mock.handle.clone();
        let (_, received) = tokio::join!(
            apply_user_input_submitted(&mut app, &handle, tool_id.clone(), response.clone()),
            mock.recv_user_input_submission(),
        );
        assert_eq!(
            preview_confirmed(&received.expect("engine received the choice").1),
            !cancel
        );
        let answers: Vec<&str> = app
            .history
            .iter()
            .filter_map(|cell| match cell {
                HistoryCell::Answer { content } => Some(content.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            answers,
            vec![tr(locale, label).as_ref()],
            "{}",
            locale.tag()
        );
    }
}

#[test]
fn purge_preview_offers_only_apply_and_cancel() {
    let mut app = create_test_app();
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}two-choices");
    present_user_input_request(&mut app, id, preview());
    assert!(
        !render_modal(&app).contains(tr(Locale::En, MessageId::UserInputOtherDescription).as_ref())
    );
}

#[test]
fn escape_and_ctrl_c_stop_a_purge_that_is_still_planning() {
    let mut app = create_test_app();
    app.is_purging = true;
    assert_eq!(next_escape_action(&app, false), EscapeAction::CancelRequest);
    assert_eq!(ctrl_c_disposition(&app), CtrlCDisposition::CancelTurn);

    let mock = mock_engine_handle();
    let mut streaming_text = String::new();
    let mut clock =
        codewhale_tui_kit::streaming::StreamDisplayClock::new(std::time::Duration::from_millis(33));
    assert!(escape_cancel_request(
        &mut app,
        &mock.handle,
        &mut streaming_text,
        &mut clock
    ));
    assert!(mock.handle.is_cancelled());
    assert!(app.is_purging, "the engine's own event settles the purge");
    assert!(!app.suppress_stream_events_until_turn_complete);
}

#[test]
fn purge_preview_starts_on_cancel() {
    let mut app = create_test_app();
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}default-choice");
    present_user_input_request(&mut app, id, preview());

    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(submitted_choice(&events), Some(PREVIEW_CANCEL_LABEL));
}

#[test]
fn keys_typed_as_the_purge_preview_appears_never_apply_it() {
    let mut app = create_test_app();
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}typed-ahead");
    present_user_input_request(&mut app, id, preview());

    for code in [KeyCode::Char('k'), KeyCode::Char('1'), KeyCode::Char('n')] {
        let events = app.view_stack.handle_key(KeyEvent::from(code));
        assert!(events.is_empty(), "{code:?}: {events:?}");
    }
    assert!(click_apply_row(&mut app).is_empty());
    app.view_stack.handle_key(KeyEvent::from(KeyCode::Up));
    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
    assert!(
        matches!(events.as_slice(), [ViewEvent::StatusToast { .. }]),
        "{events:?}"
    );
    assert_eq!(app.view_stack.top_kind(), Some(ModalKind::UserInput));

    let events = choose_apply(&mut app);
    assert_eq!(submitted_choice(&events), Some(PREVIEW_APPLY_LABEL));
}

#[test]
fn typing_over_a_settled_purge_preview_does_not_apply_it() {
    let mut app = create_test_app();
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}typing");
    present_user_input_request(&mut app, id, preview());
    settle_key_guard(&app);

    for ch in "ok1".chars() {
        let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Char(ch)));
        assert!(events.is_empty(), "{ch}: {events:?}");
    }
    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(submitted_choice(&events), Some(PREVIEW_CANCEL_LABEL));
}

#[test]
fn a_deliberate_digit_or_click_applies_the_purge_preview() {
    for click in [false, true] {
        let mut app = create_test_app();
        let id = format!("{PREVIEW_REQUEST_ID_PREFIX}deliberate-{click}");
        present_user_input_request(&mut app, id, preview());
        settle_key_guard(&app);
        let events = if click {
            click_apply_row(&mut app)
        } else {
            app.view_stack
                .handle_key(KeyEvent::from(KeyCode::Char('1')))
        };
        assert_eq!(submitted_choice(&events), Some(PREVIEW_APPLY_LABEL));
    }
}

#[test]
fn ctrl_c_cancels_an_open_purge_preview() {
    let mut app = create_test_app();
    let id = format!("{PREVIEW_REQUEST_ID_PREFIX}ctrl-c");
    present_user_input_request(&mut app, id.clone(), preview());

    let events = app
        .view_stack
        .handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(
        matches!(
            events.as_slice(),
            [ViewEvent::UserInputCancelled { tool_id }] if tool_id == &id
        ),
        "{events:?}"
    );
    assert!(app.view_stack.is_empty());
}

#[test]
fn other_questions_still_answer_at_once_and_ignore_ctrl_c() {
    let mut request = preview();
    request.questions[0].intent = None;
    let mut app = create_test_app();
    present_user_input_request(&mut app, "ordinary-question".to_string(), request);

    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(app.view_stack.handle_key(ctrl_c).is_empty());
    let events = app.view_stack.handle_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(submitted_choice(&events), Some(PREVIEW_APPLY_LABEL));
}

#[test]
fn ctrl_c_while_planning_stops_only_the_purge() {
    let mut app = create_test_app();
    app.is_purging = true;
    app.last_submitted_prompt = Some("earlier prompt".to_string());
    app.arm_quit();
    let mock = mock_engine_handle();
    let mut streaming_text = String::new();
    let mut clock =
        codewhale_tui_kit::streaming::StreamDisplayClock::new(std::time::Duration::from_millis(33));

    assert!(ctrl_c_cancel_turn(
        &mut app,
        &mock.handle,
        &mut streaming_text,
        &mut clock
    ));
    assert!(mock.handle.is_cancelled());
    assert!(app.is_purging, "the engine's own event settles the purge");
    assert!(!app.suppress_stream_events_until_turn_complete);
    assert!(app.input.is_empty());
    assert!(app.quit_armed_until.is_none());

    apply_purge_cancelled(&mut app, "Purge cancelled".to_string());
    assert!(!app.is_purging);
}

#[test]
fn only_the_completion_of_a_cancelled_purge_skips_the_turn_receipts() {
    use codewhale_engine::core::events::TurnOutcomeStatus;

    let completion = |turn_id: Option<&str>| EngineEvent::TurnComplete {
        error_source: None,
        source_accounting: true,
        turn_id: turn_id.map(str::to_string),
        submission_id: None,
        compaction_id: None,
        usage: codewhale_models::Usage::default(),
        parent_route_usage: codewhale_models::Usage::default(),
        routed_usage_dropped_records: 0,
        status: TurnOutcomeStatus::Completed,
        error: None,
        tool_catalog: None,
        base_url: None,
    };
    let cancelled = EngineEvent::PurgeCancelled {
        message: "Purge cancelled".to_string(),
    };
    let started = EngineEvent::PurgeStarted {
        message: "Preparing".to_string(),
    };
    let mut pending = false;

    assert!(!observe_cancelled_purge(&mut pending, &completion(None)));

    assert!(!observe_cancelled_purge(&mut pending, &cancelled));
    assert!(observe_cancelled_purge(&mut pending, &completion(None)));
    assert!(!observe_cancelled_purge(&mut pending, &completion(None)));

    observe_cancelled_purge(&mut pending, &cancelled);
    assert!(!observe_cancelled_purge(
        &mut pending,
        &completion(Some("turn-1"))
    ));
    assert!(!observe_cancelled_purge(&mut pending, &completion(None)));

    observe_cancelled_purge(&mut pending, &cancelled);
    observe_cancelled_purge(&mut pending, &started);
    assert!(!observe_cancelled_purge(&mut pending, &completion(None)));
}
