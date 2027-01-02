use super::launch_recent::LaunchRecent;
use super::*;
use chrono::Utc;
use ratatui::layout::Rect;
use std::time::{Duration, Instant};

fn recent_load(count: usize) -> LaunchRecent {
    let sessions = (0..count.min(LAUNCH_RECENT_INLINE_LIMIT))
        .map(|index| LaunchRecentSession {
            id: format!("sess-{index}"),
            title: format!("Session {index}"),
            updated_at: Utc::now(),
            message_count: 1,
            interrupted: false,
        })
        .collect();
    LaunchRecent {
        sessions,
        total: count,
        any_scoped: count > 0,
        saved: count,
        edits_in_place: false,
    }
}

fn wait_for_load(state: &mut LaunchState) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if state.poll_recent_load() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn hidden_launch_card_skips_the_recent_read() {
    let state = LaunchState::new(false, std::path::Path::new("."));
    assert!(!state.recent_loading);
    assert!(state.recent.is_empty());
    assert_eq!(state.total_workspace_sessions, 0);
    assert_eq!(state.saved_sessions, 0);
    assert!(state.recent_receiver.is_none());
}

#[test]
fn recent_read_runs_in_background_and_keeps_the_loading_state() {
    let (arrived_tx, arrived_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let mut state = LaunchState::new(false, std::path::Path::new("."));
    let started = Instant::now();
    state.begin_recent_load_with(move || {
        arrived_tx.send(()).expect("arrival signal");
        let _ = release_rx.recv();
        recent_load(500)
    });
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(state.recent_loading);
    arrived_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("read started");
    assert!(!state.poll_recent_load());
    assert!(state.recent_loading, "loading state stays until install");
    release_tx.send(()).expect("release read");
    assert!(wait_for_load(&mut state));
    assert!(!state.recent_loading);
    assert_eq!(state.recent.len(), LAUNCH_RECENT_INLINE_LIMIT);
    assert_eq!(state.total_workspace_sessions, 500);
    assert_eq!(state.saved_sessions, 500);
    assert!(state.has_scoped_sessions);
}

#[test]
fn zero_and_five_hundred_session_loads_land_after_the_background_read() {
    for count in [0, 500] {
        let mut state = LaunchState::new(false, std::path::Path::new("."));
        state.begin_recent_load_with(move || recent_load(count));
        assert!(wait_for_load(&mut state), "{count} sessions");
        assert!(!state.recent_loading);
        assert_eq!(state.recent.len(), count.min(LAUNCH_RECENT_INLINE_LIMIT));
        assert_eq!(state.total_workspace_sessions, count);
        assert_eq!(state.has_scoped_sessions, count > 0);
    }
}

#[test]
fn a_late_recent_list_never_replaces_a_newer_one() {
    let mut state = LaunchState::new(false, std::path::Path::new("."));
    let (slow_tx, slow_rx) = std::sync::mpsc::channel();
    state.begin_recent_load_with(move || {
        let _ = slow_rx.recv();
        recent_load(7)
    });
    state.begin_recent_load_with(|| recent_load(500));
    assert!(wait_for_load(&mut state));
    assert_eq!(state.total_workspace_sessions, 500);
    let _ = slow_tx.send(());
    std::thread::sleep(Duration::from_millis(20));
    assert!(!state.poll_recent_load());
    assert_eq!(state.total_workspace_sessions, 500);
    assert_eq!(state.recent.len(), LAUNCH_RECENT_INLINE_LIMIT);
}

#[test]
fn empty_session_list_waits_until_new_session_is_no_longer_selected() {
    let mut state = LaunchState::new(false, std::path::Path::new("."));
    state.visible = true;
    state.row_hitboxes = vec![(LaunchRowId::NewSession, Rect::new(0, 0, 80, 1))];
    state.menu_selected = Some(0);
    state.recent_loading = true;
    let (tx, rx) = std::sync::mpsc::channel();
    state.recent_receiver = Some(rx);
    tx.send(RecentLoadMessage {
        generation: state.recent_generation,
        load: recent_load(0),
    })
    .unwrap();
    assert!(!state.poll_recent_load());
    assert!(state.recent_loading);
    assert_eq!(state.menu_selected, Some(0));
    state.menu_selected = None;
    assert!(state.poll_recent_load());
    assert!(!state.recent_loading);
    assert!(state.deferred_recent_load.is_none());
}

#[test]
fn a_late_recent_list_never_moves_the_selection() {
    let area = Rect::new(0, 0, 80, 1);
    let mut state = LaunchState::new(false, std::path::Path::new("."));
    state.visible = true;
    state.row_hitboxes = vec![
        (LaunchRowId::NewSession, area),
        (LaunchRowId::McpManager, area),
    ];
    state.menu_selected = Some(1);
    state.begin_recent_load_with(|| recent_load(3));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(!state.poll_recent_load());
        if state.deferred_recent_load.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "late list never deferred");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(state.menu_selected, Some(1));
    assert_eq!(state.total_workspace_sessions, 0);
    // Moving back to a row whose identity survives the list installs it.
    state.menu_selected = Some(0);
    assert!(state.poll_recent_load());
    assert_eq!(state.menu_selected, Some(0));
    assert_eq!(state.total_workspace_sessions, 3);
}
