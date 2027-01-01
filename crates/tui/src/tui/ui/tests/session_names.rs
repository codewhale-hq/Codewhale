use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};
use crate::tui::test_support::{test_app_with_options, test_tui_options};

fn user_message(text: &str) -> Message {
    Message {
        role: codewhale_models::Role::User,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    }
}

fn empty_app(home: &Path) -> App {
    let mut app = test_app_with_options(test_tui_options(home));
    app.set_current_session_id(Some(uuid::Uuid::new_v4().to_string()));
    app
}

#[test]
fn a_greeting_title_is_refined_once_and_renames_win() {
    let _env = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let manager = SessionManager::default_location().unwrap();
    let mut app = empty_app(home.path());
    let mut titles = Vec::new();
    let mut log = Vec::new();
    for text in [
        "hello",
        "Please fix the login refresh",
        "Now rewrite settings",
    ] {
        log.push(user_message(text));
        app.api_messages = codewhale_runtime::prompt_zones::AppendLog::from_messages(log.clone());
        titles.push(
            build_session_snapshot(&mut app, &manager)
                .unwrap()
                .metadata
                .title,
        );
    }
    assert_eq!(
        titles,
        ["Hello", "Fix the login refresh", "Fix the login refresh"]
    );
    let metadata = app.current_session_metadata.as_mut().unwrap();
    metadata.title = "hello".into();
    metadata.title_is_custom = true;
    let kept = build_session_snapshot(&mut app, &manager).unwrap();
    assert_eq!(kept.metadata.title, "hello");
}
