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
