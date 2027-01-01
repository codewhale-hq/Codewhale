use super::*;
use crate::tui::composer_ui::{EscapeAction, TabDispatch, dispatch_tab_key, next_escape_action};
use std::time::Duration;

fn app() -> App {
    let mut app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options(PathBuf::from(".")),
    );
    app.view_stack = crate::tui::views::ViewStack::new();
    app.footer_hint_uses.clear();
    app.prediction = Prediction::new(true);
    app.tick_prediction();
    app
}

fn sent(app: &mut App, prompts: &[&str]) {
    let workspace = app.workspace.clone();
    for prompt in prompts {
        app.prediction.remember(&workspace, prompt);
    }
}

fn typed(app: &mut App, text: &str) {
    for ch in text.chars() {
        app.insert_char(ch);
        app.tick_prediction();
    }
}

fn answered(app: &mut App, text: &str) {
    let (send, reply) = oneshot::channel();
    app.prediction.request = Some(Request {
        origin: Origin::of(app),
        reply,
        task: tokio::spawn(std::future::pending::<()>()).abort_handle(),
    });
    send.send(text.to_string()).unwrap();
}

#[tokio::test]
async fn typing_along_consumes_the_suggestion_and_anything_else_drops_it() {
    let mut app = app();
    answered(&mut app, "Run the tests");
    app.tick_prediction();
    assert_eq!(app.ghost(), Some("Run the tests"));
    typed(&mut app, "Run");
    assert_eq!(app.ghost(), Some(" the tests"));
    assert_eq!(
        dispatch_tab_key(&mut app, &[], &[]),
        TabDispatch::Completion
    );
    assert_eq!(app.input, "Run the tests");
    assert_eq!(app.cursor_position, 13);
    assert_eq!(dispatch_tab_key(&mut app, &[], &[]), TabDispatch::Ignored);

    app.clear_input();
    app.prediction.offer("Run the tests");
    typed(&mut app, "x");
    app.delete_char();
    app.tick_prediction();
    assert_eq!(app.ghost(), None);
}

#[tokio::test]
async fn a_submitted_prefix_or_complete_prompt_retires_the_offer() {
    for draft in ["Run", "Run the tests"] {
        let mut app = app();
        app.max_input_history = 0;
        answered(&mut app, "Run the tests");
        app.tick_prediction();
        typed(&mut app, draft);
        assert_eq!(app.submit_input().as_deref(), Some(draft));
        app.tick_prediction();
        assert!(app.ghost().is_none());
        assert!(app.prediction.offered().is_none());
    }
}

#[tokio::test]
async fn enter_never_sends_a_suggestion_and_escape_dismisses_it() {
    let mut app = app();
    app.prediction.offer("Run the tests");
    assert!(!app.composer_shows_send());
    assert_eq!(app.handle_composer_enter(true, Instant::now()), None);
    assert_eq!(next_escape_action(&app, false), EscapeAction::DismissGhost);
    app.dismiss_ghost();
    assert_eq!(app.ghost(), None);
    assert_eq!(next_escape_action(&app, false), EscapeAction::Noop);
}

#[tokio::test]
async fn another_conversation_model_or_workspace_retires_the_suggestion_and_its_request() {
    let changes: [fn(&mut App); 4] = [
        |app| app.model = "other-model".into(),
        |app| app.workspace = PathBuf::from("/elsewhere"),
        |app| {
            app.provider_identity = None;
            app.current_session_id = Some("other".into());
        },
        |app| app.guidance_leaves_conversation(),
    ];
    for change in changes {
        let mut app = app();
        app.current_session_id = Some("here".into());
        answered(&mut app, "Run the tests");
        app.tick_prediction();
        assert!(app.ghost().is_some());
        let task = tokio::spawn(std::future::pending::<()>());
        app.prediction.request = Some(Request {
            origin: Origin::of(&app),
            reply: oneshot::channel().1,
            task: task.abort_handle(),
        });
        change(&mut app);
        assert!(
            !app.accept_ghost(Instant::now()),
            "Tab before the next tick"
        );
        assert!(app.input.is_empty());
        app.tick_prediction();
        assert_eq!(app.prediction.offered(), None);
        assert!(task.await.unwrap_err().is_cancelled());
    }
}

#[tokio::test]
async fn a_draft_cancels_the_request_and_blocks_a_new_one() {
    let mut app = app();
    let task = tokio::spawn(std::future::pending::<()>());
    app.prediction.request = Some(Request {
        origin: Origin::of(&app),
        reply: oneshot::channel().1,
        task: task.abort_handle(),
    });
    typed(&mut app, "h");
    assert!(task.await.unwrap_err().is_cancelled());
    app.request_prediction(SuggestionLaunch {
        api_key: "fixture".into(),
        base_url: "http://127.0.0.1:9".into(),
        model: "fixture".into(),
        openrouter_vendor: None,
    });
    assert!(app.prediction.request.is_none());
}

#[tokio::test]
async fn turning_the_setting_off_withdraws_the_offer_and_the_request() {
    let mut app = app();
    answered(&mut app, "Run the tests");
    app.tick_prediction();
    let task = tokio::spawn(std::future::pending::<()>());
    app.prediction.request = Some(Request {
        origin: Origin::of(&app),
        reply: oneshot::channel().1,
        task: task.abort_handle(),
    });
    app.prediction.withdraw_model_suggestion();
    assert_eq!(app.ghost(), None);
    assert!(task.await.unwrap_err().is_cancelled());
    app.prediction.offer("/fleet Review these changes");
    app.prediction.withdraw_model_suggestion();
    assert!(app.ghost().is_some());
}

#[test]
fn past_prompts_complete_the_draft_newest_first() {
    let mut app = app();
    sent(
        &mut app,
        &["fix the parser", "fix the lexer", "/clear now", "fix\nboth"],
    );
    typed(&mut app, "fi");
    assert_eq!(app.ghost(), None);
    typed(&mut app, "x the ");
    assert_eq!(app.ghost(), Some("lexer"));
    assert_eq!(next_escape_action(&app, false), EscapeAction::DismissGhost);
    app.dismiss_ghost();
    typed(&mut app, "l");
    assert_eq!(app.ghost(), None);
    app.clear_input();
    app.tick_prediction();
    typed(&mut app, "fix the p");
    assert_eq!(app.ghost(), Some("arser"));
    app.move_cursor_left();
    assert_eq!(app.ghost(), None);
}

#[test]
fn completions_stay_in_their_workspace_and_obey_the_setting() {
    let mut app = app();
    sent(&mut app, &["fix the parser"]);
    app.input_history = vec!["fix the parser".into()];
    app.workspace = PathBuf::from("/elsewhere");
    app.tick_prediction();
    typed(&mut app, "fix");
    assert_eq!(app.ghost(), None);

    app.prediction.set_history_enabled(false);
    sent(&mut app, &["fix the lexer"]);
    app.prediction.set_history_enabled(true);
    app.tick_prediction();
    assert_eq!(app.ghost(), None);
}

#[test]
fn saved_prompts_load_behind_the_ones_sent_while_reading() {
    let mut app = app();
    let (send, saved) = oneshot::channel();
    app.prediction.history = WorkspacePrompts {
        workspace: Some(app.workspace.clone()),
        saved: Some(saved),
        ..WorkspacePrompts::default()
    };
    app.input_history = vec!["fix the parser".into(), "fix the elsewhere".into()];
    sent(&mut app, &["fix the lexer"]);
    app.tick_prediction();
    assert_eq!(app.prediction.history.prompts, ["fix the lexer"]);
    send.send(HashSet::from([prompt_key(
        &app.workspace,
        "fix the parser",
    )]))
    .unwrap();
    app.tick_prediction();
    assert_eq!(
        app.prediction.history.prompts,
        ["fix the parser", "fix the lexer"]
    );
}

#[test]
fn commands_secrets_and_controls_are_never_offered() {
    for prompt in [
        "/logout",
        "!rm -rf build",
        "two\nlines",
        "abc",
        "use sk-abcdefghijklmnopqrstuvwxyz012345 please",
    ] {
        assert!(!completable(prompt), "{prompt:?}");
    }
    assert!(completable("explain the failing test in 中文"));
}

#[test]
fn menus_mentions_and_a_raw_paste_keep_tab() {
    let mut app = app();
    app.prediction.offer("/fleet Review these changes");
    typed(&mut app, "/fl");
    assert_eq!(app.ghost(), None);
    app.clear_input();

    sent(&mut app, &["read @src/main.rs again"]);
    typed(&mut app, "read @src");
    assert_eq!(app.ghost(), None);
    app.clear_input();

    app.prediction.offer("Run the tests");
    let now = Instant::now();
    app.paste_burst.extend_window(now);
    assert!(!app.accept_ghost(now + Duration::from_millis(5)));
    assert!(app.accept_ghost(now + Duration::from_secs(1)));
}

#[test]
fn the_accept_key_is_taught_twice() {
    let mut app = app();
    for _ in 0..2 {
        app.prediction.offer("Run the tests");
        assert!(app.teaches_ghost());
        assert!(app.accept_ghost(Instant::now()));
        app.clear_input();
    }
    app.prediction.offer("Run the tests");
    assert!(!app.teaches_ghost());
}

#[tokio::test]
async fn paid_suggestions_retire_before_tab_or_dispatch_on_a_worker_or_queued_follow_up() {
    use crate::tui::{agent_focus::AgentFocus, app::QueuedMessage};
    let changes: [fn(&mut App); 3] = [
        |app| app.agent_focus = Some(AgentFocus::new("a".into(), "worker".into())),
        |app| {
            app.queued_messages
                .push_back(QueuedMessage::new("next".into(), None))
        },
        |app| app.queued_draft = Some(QueuedMessage::new("editing".into(), None)),
    ];
    for change in changes {
        let mut app = app();
        answered(&mut app, "Run the tests");
        app.tick_prediction();
        assert!(app.ghost().is_some());
        let task = tokio::spawn(std::future::pending::<()>());
        app.prediction.request = Some(Request {
            origin: Origin::of(&app),
            reply: oneshot::channel().1,
            task: task.abort_handle(),
        });
        change(&mut app);
        assert!(!app.accept_ghost(Instant::now()));
        app.tick_prediction();
        assert!(app.input.is_empty());
        assert!(app.prediction.offered().is_none());
        assert!(task.await.unwrap_err().is_cancelled());
        app.request_prediction(SuggestionLaunch {
            api_key: "fixture".into(),
            base_url: "http://127.0.0.1:9".into(),
            model: "fixture".into(),
            openrouter_vendor: None,
        });
        assert!(app.prediction.request.is_none());
    }
}

#[tokio::test]
async fn raw_input_blocks_paid_requests_before_the_composer_flushes() {
    for burst in [false, true] {
        let mut app = app();
        answered(&mut app, "Run the tests");
        app.tick_prediction();
        assert_eq!(app.ghost(), Some("Run the tests"));
        let task = tokio::spawn(std::future::pending::<()>());
        let (_sender, reply) = oneshot::channel();
        app.prediction.request = Some(Request {
            origin: Origin::of(&app),
            reply,
            task: task.abort_handle(),
        });
        let now = Instant::now();
        let _ = app.paste_burst.on_plain_char('R', now);
        if burst {
            let _ = app.paste_burst.on_plain_char('u', now);
            app.paste_burst.append_char_to_buffer('u', now);
        }
        assert!(app.paste_burst.is_active());
        assert_eq!(app.paste_burst.is_buffering(), burst);
        assert!(!app.accept_ghost(now));
        app.tick_prediction();
        assert!(app.input.is_empty());
        assert!(app.prediction.request.is_none());
        assert!(task.await.unwrap_err().is_cancelled());
        app.request_prediction(SuggestionLaunch {
            api_key: "fixture".into(),
            base_url: "http://127.0.0.1:9".into(),
            model: "fixture".into(),
            openrouter_vendor: None,
        });
        assert!(app.prediction.request.is_none());
        let input = app.paste_burst.flush_before_modified_input().unwrap();
        app.insert_str(&input);
        app.tick_prediction();
        if burst {
            assert_eq!(app.input, "Ru");
            assert!(app.prediction.offered().is_none());
        } else {
            assert_eq!(app.input, "R");
            assert_eq!(app.ghost(), Some("un the tests"));
        }
    }
}
