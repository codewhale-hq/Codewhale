//! What the launch card knows about saved sessions.

use super::{LAUNCH_RECENT_INLINE_LIMIT, LaunchRecentSession};

#[derive(Debug, Clone)]
pub(super) struct LaunchRecent {
    /// Capped for the card.
    pub sessions: Vec<LaunchRecentSession>,
    /// The full count behind `sessions`, for the see-all row.
    pub total: usize,
    /// Whether this workspace has any session, so the card never claims "no
    /// recent sessions" while `/resume` has some.
    pub any_scoped: bool,
    /// Sessions with messages across every workspace.
    pub saved: usize,
    /// Whether Accept Edits writes here without asking.
    pub edits_in_place: bool,
}

/// Load the startup card's recent-work list: the workspace's own sessions,
/// most recent first (`list_sessions` already sorts that way), skipping
/// archived sessions and — unlike the resume picker, which lists them —
/// empty auto-created shells.
pub(super) fn load(workspace: &std::path::Path) -> LaunchRecent {
    let manager = codewhale_engine::session_manager::SessionManager::default_location().ok();
    let sessions = manager
        .as_ref()
        .map(codewhale_engine::visible_sessions_lenient)
        .unwrap_or_default();
    let any_scoped = sessions.iter().any(|session| {
        !session.archived
            && codewhale_engine::session_manager::workspace_scope_matches(
                &session.workspace,
                workspace,
            )
    });
    let saved = sessions
        .iter()
        .filter(|session| {
            !codewhale_engine::session_manager::is_empty_auto_created_session(session)
        })
        .count();
    let mut seen = std::collections::HashSet::new();
    let mut scoped: Vec<LaunchRecentSession> = sessions
        .into_iter()
        .filter(|session| {
            !session.archived
                && session.spawn_depth == 0
                && !codewhale_engine::session_manager::is_empty_auto_created_session(session)
                && codewhale_engine::session_manager::workspace_scope_matches(
                    &session.workspace,
                    workspace,
                )
                && seen.insert(session.id.clone())
        })
        .map(|session| LaunchRecentSession {
            interrupted: false,
            id: session.id,
            title: session.title,
            updated_at: session.updated_at,
            message_count: session.message_count,
        })
        .collect();
    let total = scoped.len();
    scoped.truncate(LAUNCH_RECENT_INLINE_LIMIT);
    if let Some(manager) = manager.as_ref() {
        for session in &mut scoped {
            session.interrupted = manager.session_has_checkpoint(&session.id)
                && manager.session_from_prior_instance(&session.id)
                && !manager.is_session_live_anywhere(&session.id);
        }
    }
    LaunchRecent {
        sessions: scoped,
        total,
        any_scoped,
        saved,
        edits_in_place: codewhale_engine::core::authority::workspace_is_git_work_tree(workspace),
    }
}
