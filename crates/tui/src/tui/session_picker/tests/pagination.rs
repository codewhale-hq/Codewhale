use super::*;

#[test]
fn session_pages_cross_boundaries_in_both_directions_and_reset_on_filter() {
    use codewhale_tui_kit::list_nav::Motion;
    let prototype = test_session(1, "Matched title");
    let sessions: Vec<_> = (0..501)
        .rev()
        .map(|i| SessionMetadata {
            id: format!("session-{i:03}"),
            ..prototype.clone()
        })
        .collect();
    let mut view = picker_with(sessions, None);
    for mode in [
        SessionSortMode::Recent,
        SessionSortMode::Name,
        SessionSortMode::Size,
    ] {
        view.sort_mode = mode;
        view.set_search_for_test("Matched");
        assert_eq!(view.filtered.len(), MAX_PROJECTED_SESSIONS);
        for i in 0..501 {
            assert_eq!(
                view.selected_session().unwrap().id,
                format!("session-{i:03}")
            );
            assert!(view.apply_motion(Motion::Next));
        }
        assert_eq!(view.selected_session().unwrap().id, "session-000");
        assert!(view.apply_motion(Motion::Prev));
        assert_eq!(view.page_start, 500);
        assert_eq!(view.selected_session().unwrap().id, "session-500");
        assert!(view.apply_motion(Motion::Prev));
        assert_eq!(view.selected_session().unwrap().id, "session-499");
        assert!(view.apply_motion(Motion::PageNext));
        assert_eq!(view.selected_session().unwrap().id, "session-500");
        view.set_search_for_test("session-500");
        assert_eq!(view.page_start, 0);
        assert_eq!(view.filtered.len(), 1);
        view.set_search_for_test("");
        assert!(view.select_session_id("session-500"));
        assert_eq!(view.page_start, 500);
        view.toggle_all_workspaces();
        assert_eq!(view.page_start, 0);
    }
}

fn numbered(count: usize) -> Vec<SessionMetadata> {
    let prototype = test_session(1, "Matched title");
    (0..count)
        .map(|i| SessionMetadata {
            id: format!("session-{i:03}"),
            ..prototype.clone()
        })
        .collect()
}

#[test]
fn removing_the_selected_row_moves_to_its_neighbor_on_any_page() {
    for (removed, next, page) in [
        ("session-000", "session-001", 0),
        ("session-040", "session-041", 0),
        ("session-499", "session-500", 0),
        ("session-520", "session-521", 500),
        ("session-549", "session-548", 500),
    ] {
        let mut view = picker_with(numbered(550), None);
        view.apply_sort_and_filter();
        assert!(view.select_session_id(removed));
        view.sessions.retain(|row| row.id != removed);
        view.rebuild_list(Some(removed));
        assert_eq!(view.selected_session().unwrap().id, next);
        assert_eq!(view.page_start, page);
    }
    let mut view = picker_with(numbered(1), None);
    view.sessions.clear();
    view.rebuild_list(Some("session-000"));
    assert!(view.selected_session().is_none());
}

#[test]
fn an_empty_session_hidden_after_loading_leaves_the_cursor_in_place() {
    for index in [40, 520] {
        let mut view = picker_with(numbered(550), None);
        view.hide_empty_sessions = true;
        view.apply_sort_and_filter();
        let id = format!("session-{index:03}");
        assert!(view.select_session_id(&id));
        let mut empty = view.selected_session().unwrap().clone();
        empty.message_count = 0;
        empty.title = "New Session".into();
        assert!(codewhale_engine::session_manager::is_empty_auto_created_session(&empty));
        view.rename_mode = true;
        view.apply_hydrated_metadata(id.clone(), empty.clone());
        assert_eq!(view.selected_session().unwrap().id, id);
        view.rename_mode = false;
        view.apply_hydrated_metadata(id.clone(), empty);
        assert!(view.sessions.iter().all(|row| row.id != id));
        assert_eq!(
            view.selected_session().unwrap().id,
            format!("session-{:03}", index + 1)
        );
    }
}
