use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};
use crate::tui::test_support::{test_app_with_options, test_tui_options};
use codewhale_engine::session_manager::create_saved_session_with_id_and_mode;

fn user_message(text: &str) -> Message {
    Message {
        role: codewhale_models::Role::User,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    }
}

fn saves(home: &Path, app: &mut App) -> bool {
    let manager = SessionManager::default_location().unwrap();
    assert!(manager.sessions_dir().starts_with(home));
    let session = build_session_snapshot(app, &manager).unwrap();
    !is_unsaved_empty_session(app, &manager, &session)
}

fn empty_app(home: &Path) -> App {
    let mut app = test_app_with_options(test_tui_options(home));
    app.set_current_session_id(Some(uuid::Uuid::new_v4().to_string()));
    app
}

#[tokio::test]
async fn quitting_without_a_message_leaves_no_session() {
    let _env = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let mut app = empty_app(home.path());
    app.input = "half a thought".into();
    app.input = "/quit".into();
    super::super::session_state::persist_full_reset_snapshot(&mut app);
    assert!(
        !SessionManager::default_location()
            .unwrap()
            .session_document_exists(app.current_session_id.as_ref().unwrap())
    );
    app.input.clear();
    let (handle, actor) =
        persistence_actor::spawn_persistence_actor(SessionManager::default_location().unwrap());
    assert!(!persist_settled_session_on_shutdown(&mut app, &handle).unwrap());
    assert!(handle.try_send(PersistRequest::Shutdown));
    actor.await.unwrap();
    let manager = SessionManager::default_location().unwrap();
    assert!(manager.list_sessions().unwrap().is_empty());
}

#[test]
fn meaningful_and_existing_sessions_are_still_saved() {
    let _env = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.path());
    assert!(!saves(home.path(), &mut empty_app(home.path())));

    let cases: [fn(&mut App); 5] = [
        |app| app.input = "parked draft".into(),
        |app| app.window_title = Some("Release".into()),
        |app| {
            app.api_messages =
                codewhale_runtime::prompt_zones::AppendLog::from_messages(vec![user_message(
                    "Fix the login refresh",
                )]);
        },
        |app| app.goal.objective = Some("Ship it".into()),
        |app| {
            let id = app.current_session_id.clone().unwrap();
            let manager = SessionManager::default_location().unwrap();
            let mut session = create_saved_session_with_id_and_mode(
                id,
                &[],
                &app.model,
                &app.workspace,
                0,
                None,
                None,
            );
            session.metadata.archived = false;
            manager.save_session(&session).unwrap();
        },
    ];
    for (index, prepare) in cases.into_iter().enumerate() {
        let mut app = empty_app(home.path());
        prepare(&mut app);
        assert!(saves(home.path(), &mut app), "case {index}");
    }

    let mut named = empty_app(home.path());
    let manager = SessionManager::default_location().unwrap();
    build_session_snapshot(&mut named, &manager).unwrap();
    let metadata = named.current_session_metadata.as_mut().unwrap();
    metadata.title = "Release plan".into();
    metadata.title_is_custom = true;
    assert!(saves(home.path(), &mut named));
}
