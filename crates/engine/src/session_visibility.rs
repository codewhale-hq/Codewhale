use std::collections::HashSet;
use std::io;

use crate::session_manager::{
    SessionManager, SessionMetadata, SessionPublication, SessionWriteOwner,
};

pub const INTERACTIVE_SESSION_MODE: &str = "agent";

#[must_use]
pub fn is_non_interactive_mode(mode: Option<&str>) -> bool {
    matches!(mode, Some("exec" | "stream-json"))
}

#[must_use]
pub fn is_hidden_from_default_lists(metadata: &SessionMetadata) -> bool {
    is_non_interactive_mode(metadata.mode.as_deref())
}

pub fn visible_sessions(manager: &SessionManager) -> io::Result<Vec<SessionMetadata>> {
    Ok(manager
        .list_sessions()?
        .into_iter()
        .filter(|session| !is_hidden_from_default_lists(session))
        .collect())
}

#[must_use]
pub fn visible_sessions_lenient(manager: &SessionManager) -> Vec<SessionMetadata> {
    manager
        .list_sessions_lenient()
        .into_iter()
        .filter(|session| !is_hidden_from_default_lists(session))
        .collect()
}

pub fn visible_sessions_with_recovery(
    manager: &SessionManager,
) -> io::Result<(Vec<SessionMetadata>, HashSet<String>, Option<String>)> {
    manager
        .list_sessions_with_recovery()
        .map(visible_recovery_rows)
}

pub fn visible_session_headers(
    manager: &SessionManager,
) -> io::Result<(Vec<SessionMetadata>, HashSet<String>, Option<String>)> {
    manager.list_session_headers().map(visible_recovery_rows)
}

fn visible_recovery_rows(
    (mut sessions, recovery, warning): (Vec<SessionMetadata>, HashSet<String>, Option<String>),
) -> (Vec<SessionMetadata>, HashSet<String>, Option<String>) {
    sessions.retain(|session| !is_hidden_from_default_lists(session));
    (sessions, recovery, warning)
}

pub fn retain_title_matches(sessions: &mut Vec<SessionMetadata>, query: &str) {
    let query_lower = query.to_lowercase();
    sessions.retain(|session| session.title.to_lowercase().contains(&query_lower));
}

pub fn search_visible_sessions(
    manager: &SessionManager,
    query: &str,
) -> io::Result<Vec<SessionMetadata>> {
    Ok(manager
        .search_sessions(query)?
        .into_iter()
        .filter(|session| !is_hidden_from_default_lists(session))
        .collect())
}

pub fn promote_interactive_session(
    manager: &SessionManager,
    id: &str,
) -> io::Result<Option<SessionPublication>> {
    let mut session = match manager.load_session(id) {
        Ok(session) => session,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !is_hidden_from_default_lists(&session.metadata) {
        return Ok(None);
    }
    session.capture_publication(SessionWriteOwner::control())?;
    session.metadata.mode = Some(INTERACTIVE_SESSION_MODE.to_string());
    manager
        .publish_session_preserving_lifecycle(&session)
        .map(Some)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use codewhale_models::{ContentBlock, Message, Role};

    use super::*;
    use crate::session_manager::create_saved_session_with_mode;

    fn test_session(
        id: &str,
        title: &str,
        workspace: &Path,
        mode: Option<&str>,
    ) -> crate::session_manager::SavedSession {
        let messages = vec![Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: format!("prompt for {title}"),
                cache_control: None,
            }],
        }];
        let mut session =
            create_saved_session_with_mode(&messages, "deepseek-chat", workspace, 16, None, mode);
        session.metadata.id = id.to_string();
        session
    }

    fn manager_for(tmp: &tempfile::TempDir) -> SessionManager {
        std::fs::create_dir_all(tmp.path().join("workspace")).expect("workspace");
        SessionManager::new(tmp.path().join("sessions")).expect("session manager")
    }

    #[test]
    fn exec_and_stream_json_modes_are_hidden_while_legacy_and_interactive_stay_visible() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let workspace = tmp.path().join("workspace");

        let exec = test_session("exec-1", "Exec run", &workspace, Some("exec"));
        let stream = test_session("stream-1", "Stream run", &workspace, Some("stream-json"));
        let legacy = test_session("legacy-1", "Legacy run", &workspace, None);
        let interactive = test_session("agent-1", "Interactive run", &workspace, Some("agent"));

        assert!(is_hidden_from_default_lists(&exec.metadata));
        assert!(is_hidden_from_default_lists(&stream.metadata));
        assert!(!is_hidden_from_default_lists(&legacy.metadata));
        assert!(!is_hidden_from_default_lists(&interactive.metadata));
    }

    #[test]
    fn direct_id_resolution_reaches_hidden_sessions_and_interactive_promotion_restores_them() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let manager = manager_for(&tmp);
        let workspace = tmp.path().join("workspace");
        let hidden = test_session("exec-hidden-1", "Scripted run", &workspace, Some("exec"));
        manager.save_session(&hidden).expect("save exec session");
        let visible = test_session("visible-1", "Human run", &workspace, Some("agent"));
        manager
            .save_session(&visible)
            .expect("save visible session");

        let listed: Vec<String> = visible_sessions(&manager)
            .expect("visible sessions")
            .into_iter()
            .map(|session| session.id)
            .collect();
        assert_eq!(listed, vec!["visible-1".to_string()]);
        assert_eq!(
            visible_sessions_lenient(&manager)
                .into_iter()
                .map(|session| session.id)
                .collect::<Vec<_>>(),
            vec!["visible-1".to_string()]
        );
        assert_eq!(
            search_visible_sessions(&manager, "Scripted")
                .expect("search")
                .len(),
            0
        );
        let (recovered, _, _) = visible_sessions_with_recovery(&manager).expect("recovery list");
        assert_eq!(
            recovered
                .into_iter()
                .map(|session| session.id)
                .collect::<Vec<_>>(),
            vec!["visible-1".to_string()]
        );

        assert_eq!(
            manager
                .resolve_recoverable_session_id_prefix("exec-hidden")
                .expect("prefix resolves hidden session"),
            "exec-hidden-1"
        );
        let (recovery, lease) = manager
            .attach_session_by_prefix("exec-hidden")
            .expect("direct resume still loads the hidden session");
        assert_eq!(recovery.session.metadata.id, "exec-hidden-1");

        assert!(
            promote_interactive_session(&manager, "exec-hidden-1")
                .expect("promote")
                .is_some()
        );
        drop(lease);
        assert!(
            promote_interactive_session(&manager, "exec-hidden-1")
                .expect("idempotent")
                .is_none()
        );
        let promoted = manager
            .load_session("exec-hidden-1")
            .expect("reload promoted");
        assert_eq!(promoted.metadata.mode.as_deref(), Some("agent"));
        assert!(!is_hidden_from_default_lists(&promoted.metadata));
        let mut listed: Vec<String> = visible_sessions(&manager)
            .expect("visible sessions")
            .into_iter()
            .map(|session| session.id)
            .collect();
        listed.sort();
        assert_eq!(
            listed,
            vec!["exec-hidden-1".to_string(), "visible-1".to_string()]
        );
    }

    #[test]
    fn promotion_ignores_sessions_outside_this_store() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let manager = manager_for(&tmp);
        assert!(
            promote_interactive_session(&manager, "missing-session")
                .expect("missing no-op")
                .is_none()
        );
    }
}
