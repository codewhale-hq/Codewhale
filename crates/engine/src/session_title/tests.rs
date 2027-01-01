use super::*;
use codewhale_models::Role;

fn user(text: &str) -> Message {
    Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    }
}

fn title(prompt: &str) -> Option<String> {
    title_from_prompt(prompt)
}

#[test]
fn task_phrases_replace_long_prompt_excerpts() {
    for (prompt, expected) in [
        ("fix authentication refresh", "Fix authentication refresh"),
        (
            "Hey! Can you please review Fleet scheduling because workers stall?",
            "Review Fleet scheduling",
        ),
        (
            "Hi there, could you please improve terminal rendering when the window is unfocused",
            "Improve terminal rendering",
        ),
        (
            "Take over Codewhale 0.10.7 immediately. You are the lead engineer.",
            "Take over Codewhale 0.10.7 immediately",
        ),
        (
            "You are a senior Rust engineer. Investigate Windows startup.",
            "Investigate Windows startup",
        ),
        (
            "# Refactor session storage\n\n- step one\n- step two",
            "Refactor session storage",
        ),
        ("I'd like you to add dark mode", "Add dark mode"),
        ("npm install fails on CI", "npm install fails on CI"),
        (
            "/goal Fix the diagnostic display",
            "Fix the diagnostic display",
        ),
        ("/skill review", "/skill review"),
    ] {
        assert_eq!(title(prompt).as_deref(), Some(expected), "{prompt}");
    }
}

#[test]
fn titles_keep_the_language_of_the_request() {
    for (prompt, expected) in [
        (
            "你好，请帮我修复登录页面的刷新问题",
            "修复登录页面的刷新问题",
        ),
        ("請幫我檢查會話儲存。謝謝", "檢查會話儲存"),
        ("認証の更新を修正してください", "認証の更新を修正"),
        (
            "안녕하세요 세션 저장소를 정리해 주세요",
            "세션 저장소를 정리",
        ),
        (
            "Por favor corrige el inicio de sesión",
            "Corrige el inicio de sesión",
        ),
        (
            "bitte repariere den Anmeldefehler",
            "Repariere den Anmeldefehler",
        ),
        (
            "пожалуйста исправь обновление сессии",
            "Исправь обновление сессии",
        ),
    ] {
        assert_eq!(title(prompt).as_deref(), Some(expected), "{prompt}");
    }
}

#[test]
fn pasted_material_paths_and_secrets_stay_out_of_titles() {
    for (prompt, expected) in [
        (
            "Explain this crash\n```\nthread main panicked at secret_module\n```",
            "Explain this crash",
        ),
        (
            "<pasted_content id=\"1\">\nprivate notes here\n</pasted_content>\nSummarize the notes",
            "Summarize the notes",
        ),
        (
            "<pasted_content id=\"2\">\nTake over the release. You are the lead.\n</pasted_content>",
            "Take over the release",
        ),
        (
            "Fix the parser in /Users/hunter/private/project/src/parser.rs",
            "Fix the parser in parser.rs",
        ),
        ("Review @crates/tui/src/app.rs:120", "Review app.rs"),
        (
            "Look into https://github.com/codewhale-hq/Codewhale/issues/7900?token=abc",
            "Look into Codewhale#7900",
        ),
        (
            "Deploy with sk-proj-abcdefghijklmnop1234567890 to staging",
            "Deploy with to staging",
        ),
        (
            "The password is swordfish for staging",
            "The password for staging",
        ),
        (
            "The password is hunter2 for staging",
            "The password for staging",
        ),
        (
            "Email the report to person@example.com today",
            "Email the report to today",
        ),
        ("Rotate token AbCd1234EfGh5678IjKl now", "Rotate token now"),
    ] {
        let title = title(prompt).expect(prompt);
        assert_eq!(title, expected, "{prompt}");
    }
}

#[test]
fn long_requests_fit_the_width_without_splitting_text() {
    for prompt in [
        "Rework every single extraordinarily overcomplicated configuration migration pathway today",
        "重新设计整个终端界面的会话管理功能并确保所有语言环境下都能正确显示标题内容和状态信息",
        "👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻👩🏽‍💻 cafe\u{301}",
        "पुनर्लेखनपुनर्लेखनपुनर्लेखनपुनर्लेखनपुनर्लेखनपुनर्लेखनपुनर्लेखनपुनर्लेखन",
    ] {
        let title = title(prompt).expect(prompt);
        assert!(title.width() <= DERIVED_TITLE_MAX_WIDTH, "{title}");
        let clean = sanitize_session_title(prompt);
        let kept = title.trim_end_matches('…');
        let boundaries: Vec<usize> = clean
            .grapheme_indices(true)
            .map(|(at, _)| at)
            .chain([clean.len()])
            .collect();
        if let Some(at) = clean.find(kept) {
            assert!(boundaries.contains(&(at + kept.len())), "{title}");
        }
    }
}

#[test]
fn a_greeting_is_refined_once_and_then_the_name_is_stable() {
    let mut messages = vec![user("hi")];
    let opening = derived_session_title(&messages).unwrap();
    assert_eq!(opening, "Hi");
    assert!(is_provisional_title(&opening));

    messages.push(user("Fix the login refresh"));
    let refined = derived_session_title(&messages).unwrap();
    assert_eq!(refined, "Fix the login refresh");
    assert!(title_should_refine(&opening, &refined));

    messages.push(user("Now rewrite the settings page"));
    assert_eq!(derived_session_title(&messages).unwrap(), refined);
    assert!(!title_should_refine(&refined, "Rewrite the settings page"));
}

#[test]
fn only_the_old_cut_shape_is_shortened() {
    let old = "Can you please look into the login refresh bug ...";
    assert_eq!(old.chars().count(), 50);
    assert_eq!(
        shortened_legacy_title(old).as_deref(),
        Some("Look into the login refresh bug")
    );
    assert_eq!(shortened_legacy_title("My own name..."), None);
    assert_eq!(shortened_legacy_title("Fix the login refresh"), None);
}

#[test]
fn automatic_titles_skip_runtime_notices_and_toolbox_descriptions() {
    let mut messages = vec![
        user(
            "Standing instructions were trimmed or skipped before this session started:\n- Project instructions",
        ),
        user(r#"{"type":"current_deferred_toolbox","active_deferred_tools":["session_search"]}"#),
    ];
    assert_eq!(derived_session_title(&messages), None);
    messages.push(user(
        "<turn_meta>Current local date</turn_meta>\nPlease review Fleet scheduling",
    ));
    assert_eq!(
        derived_session_title(&messages).as_deref(),
        Some("Review Fleet scheduling")
    );
}
