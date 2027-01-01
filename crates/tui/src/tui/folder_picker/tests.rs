use super::*;
use tempfile::TempDir;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn fixture() -> (TempDir, FolderPickerView) {
    let root = TempDir::new().unwrap();
    for dir in [
        "home/work/api",
        "home/work/web",
        "home/work/.hidden",
        "home/notes",
    ] {
        std::fs::create_dir_all(root.path().join(dir)).unwrap();
    }
    std::fs::write(root.path().join("home/work/readme.md"), "x").unwrap();
    let home = root.path().join("home");
    let mut view = FolderPickerView::new(home.join("work"), Some(home), true, Locale::En);
    view.recent = Vec::new();
    view.rebuild();
    (root, view)
}

fn labels(view: &FolderPickerView) -> Vec<(RowKind, String)> {
    view.rows
        .iter()
        .map(|row| (row.kind, view.shown(&row.path)))
        .collect()
}

fn typed(view: &mut FolderPickerView, text: &str) {
    for ch in text.chars() {
        view.handle_key(key(KeyCode::Char(ch)));
    }
}

fn command(action: ViewAction) -> String {
    match action {
        ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
            action: CommandPaletteAction::ExecuteCommand { command },
        }) => command,
        other => panic!("expected a switch command, got {other:?}"),
    }
}

fn paint(view: &FolderPickerView, width: u16, height: u16) -> String {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n")
        .collect()
}

#[test]
fn browsing_lists_folders_and_walks_up_and_down() {
    let (_root, mut view) = fixture();
    let sep = MAIN_SEPARATOR;
    assert_eq!(
        labels(&view),
        [
            (RowKind::Parent, "~".to_string()),
            (RowKind::Find, String::new()),
            (RowKind::Threads, format!("~{sep}work")),
            (RowKind::Child, format!("~{sep}work{sep}api")),
            (RowKind::Child, format!("~{sep}work{sep}web")),
        ]
    );
    view.handle_key(key(KeyCode::Enter));
    assert_eq!(view.browse, view.home.clone().unwrap());
    assert_eq!(view.rows[view.selected].path, view.current);
    view.handle_key(key(KeyCode::Up));
    view.handle_key(key(KeyCode::Tab));
    assert!(view.browse.ends_with("notes"));
    assert_eq!(view.rows[0].kind, RowKind::Here);
    let expected = format!("/cd {}", view.browse.display());
    assert_eq!(command(view.handle_key(key(KeyCode::Enter))), expected);
}

#[test]
fn typing_a_path_completes_and_switches() {
    let (_root, mut view) = fixture();
    let sep = MAIN_SEPARATOR;
    typed(&mut view, "~/wo");
    assert_eq!(labels(&view), [(RowKind::Child, format!("~{sep}work"))]);
    view.handle_key(key(KeyCode::Tab));
    assert_eq!(view.query, format!("~{sep}work{sep}"));
    typed(&mut view, "A");
    let api = view.current.join("api");
    assert_eq!(
        command(view.handle_key(key(KeyCode::Enter))),
        format!("/cd {}", api.display())
    );

    view.edit(String::clear);
    typed(&mut view, "~/work/.h");
    assert!(view.rows[0].path.ends_with(".hidden"));
    view.edit(String::clear);
    typed(&mut view, "~/missing/");
    assert!(view.rows.is_empty());
    assert!(matches!(
        view.handle_key(key(KeyCode::Enter)),
        ViewAction::None
    ));
    view.edit(String::clear);
    typed(&mut view, "we");
    assert_eq!(view.rows.len(), 1);
    assert!(view.rows[0].path.ends_with("web"));
}

#[test]
fn mouse_selects_then_switches_and_opens_folders() {
    let (_root, mut view) = fixture();
    let text = paint(&view, 80, 20);
    assert!(
        text.contains("api") && text.contains("Change folder"),
        "{text}"
    );
    assert!(text.contains("comes with you"), "{text}");
    let hit = |view: &FolderPickerView, row: usize, enters: bool| {
        view.hits
            .borrow()
            .iter()
            .find(|hit| hit.row == row && hit.enters == enters)
            .map(|hit| hit.area)
            .unwrap()
    };
    let click = |area: Rect| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    };
    let web = hit(&view, 4, false);
    assert!(matches!(view.handle_mouse(click(web)), ViewAction::None));
    assert_eq!(view.selected, 4);
    paint(&view, 80, 20);
    assert_eq!(hit(&view, 4, false), web);
    assert!(command(view.handle_mouse(click(web))).ends_with("web"));
    let inside = hit(&view, 3, true);
    view.handle_mouse(click(inside));
    assert!(view.browse.ends_with("api"));
}

#[test]
fn small_terminals_keep_the_list() {
    let (_root, view) = fixture();
    for (width, height) in [(40, 12), (60, 16), (24, 8), (3, 2)] {
        let text = paint(&view, width, height);
        if width >= 24 {
            assert!(text.contains(".."), "{width}x{height}\n{text}");
        }
    }
}

fn with_history() -> (TempDir, FolderPickerView, PathBuf) {
    let (root, view) = fixture();
    let notes = root.path().join("home").join("notes");
    let sessions = root.path().join("home/.codex/sessions/2026/12/31");
    std::fs::create_dir_all(&sessions).unwrap();
    let line = serde_json::json!({
        "type": "session_meta",
        "payload": {"cwd": notes, "instructions": "PRIVATE PROMPT"}
    });
    std::fs::write(sessions.join("rollout-a.jsonl"), format!("{line}\n")).unwrap();
    (root, view, notes)
}

fn select_find(view: &mut FolderPickerView) {
    view.selected = view
        .rows
        .iter()
        .position(|row| row.kind == RowKind::Find)
        .unwrap();
}

#[test]
fn projects_are_found_on_request_and_open_only_after_a_selection() {
    let (_root, mut view, notes) = with_history();
    assert!(view.projects.is_none());
    assert!(view.rows.iter().all(|row| row.kind != RowKind::Project));

    select_find(&mut view);
    let text = paint(&view, 80, 20);
    assert!(text.contains("Nothing is opened"), "{text}");
    assert!(matches!(
        view.handle_key(key(KeyCode::Enter)),
        ViewAction::None
    ));
    assert_eq!(
        view.rows,
        [Row {
            kind: RowKind::Project,
            path: notes.clone()
        }]
    );
    assert_eq!(view.chosen(), None);
    let text = paint(&view, 80, 20);
    assert!(text.contains("notes") && text.contains("back"), "{text}");
    assert!(
        !text.contains("PRIVATE") && !text.contains("not trusted"),
        "{text}"
    );

    assert!(matches!(
        view.handle_key(key(KeyCode::Enter)),
        ViewAction::None
    ));
    assert_eq!(view.chosen(), Some(0));
    assert_eq!(
        command(view.handle_key(key(KeyCode::Enter))),
        format!("/cd {}", notes.display())
    );
}

#[test]
fn projects_filter_and_go_back_to_folders() {
    let (_root, mut view, _) = with_history();
    typed(&mut view, "find pro");
    assert_eq!(view.rows.len(), 1);
    view.handle_key(key(KeyCode::Enter));
    assert!(view.query.is_empty());
    typed(&mut view, "zzz");
    assert!(paint(&view, 60, 16).contains("No folder matches"));
    view.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    typed(&mut view, "~/NO");
    if MAIN_SEPARATOR == '/' {
        assert_eq!(view.rows.len(), 1);
    }

    assert!(matches!(
        view.handle_key(key(KeyCode::Esc)),
        ViewAction::None
    ));
    assert!(view.projects.is_none() && view.query.is_empty());
    assert_eq!(view.rows[view.selected].kind, RowKind::Find);
    assert!(matches!(
        view.handle_key(key(KeyCode::Esc)),
        ViewAction::Close
    ));
}

#[test]
fn projects_work_with_the_mouse_in_small_terminals() {
    for (width, height) in [(40, 12), (60, 16), (80, 24)] {
        let (_root, mut view, notes) = with_history();
        let hit = |view: &FolderPickerView, kind: RowKind| {
            let area = view
                .hits
                .borrow()
                .iter()
                .find(|hit| view.rows[hit.row].kind == kind && !hit.enters)
                .map(|hit| hit.area)
                .unwrap();
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: area.x,
                row: area.y,
                modifiers: KeyModifiers::NONE,
            }
        };
        let text = paint(&view, width, height);
        assert!(text.contains("Find projects"), "{width}x{height}\n{text}");
        let click = hit(&view, RowKind::Find);
        assert!(matches!(view.handle_mouse(click), ViewAction::None));
        let text = paint(&view, width, height);
        assert!(text.contains("notes"), "{width}x{height}\n{text}");
        let click = hit(&view, RowKind::Project);
        assert!(matches!(view.handle_mouse(click), ViewAction::None));
        assert_eq!(view.chosen(), Some(0));
        paint(&view, width, height);
        assert_eq!(hit(&view, RowKind::Project), click);
        assert_eq!(
            command(view.handle_mouse(click)),
            format!("/cd {}", notes.display())
        );
    }
}

#[test]
fn conversations_are_read_only_after_choosing_the_row() {
    let (_root, mut view, notes) = with_history();
    let session = view
        .home
        .as_ref()
        .unwrap()
        .join(".codex/sessions/2026/12/31/rollout-a.jsonl");
    let mut text = std::fs::read_to_string(&session).unwrap();
    for (kind, message) in [("user_message", "Hello there"), ("agent_message", "Hi")] {
        let line = serde_json::json!({
            "type": "event_msg", "payload": {"type": kind, "message": message}
        });
        text.push_str(&format!("{line}\n"));
    }
    std::fs::write(&session, &text).unwrap();

    select_find(&mut view);
    view.handle_key(key(KeyCode::Enter));
    assert!(!paint(&view, 80, 20).contains("Hello there"));
    view.handle_key(key(KeyCode::Down));
    view.handle_key(key(KeyCode::Tab));
    assert_eq!(view.browse, notes);
    assert!(view.threads.is_none());
    view.selected = view
        .rows
        .iter()
        .position(|row| row.kind == RowKind::Threads)
        .unwrap();
    let shown = paint(&view, 80, 20);
    assert!(
        shown.contains("Nothing is saved") && !shown.contains("Hello there"),
        "{shown}"
    );

    assert!(matches!(
        view.handle_key(key(KeyCode::Enter)),
        ViewAction::None
    ));
    let shown = paint(&view, 80, 20);
    assert!(
        shown.contains("Hello there") && !shown.contains("PRIVATE"),
        "{shown}"
    );
    assert!(matches!(
        view.handle_key(key(KeyCode::Enter)),
        ViewAction::None
    ));
    let shown = paint(&view, 80, 20);
    assert!(
        shown.contains("You") && shown.contains("Hi") && !shown.contains("PRIVATE"),
        "{shown}"
    );
    assert!(view.handle_paste("ignored") && view.query.is_empty());
    view.handle_key(key(KeyCode::Esc));
    assert!(view.threads.is_some());
    assert!(matches!(
        view.handle_key(key(KeyCode::Esc)),
        ViewAction::None
    ));
    assert!(view.threads.is_none());
    assert_eq!(view.rows[view.selected].kind, RowKind::Threads);
    assert_eq!(std::fs::read_to_string(&session).unwrap(), text);
}

#[test]
fn leaving_or_closing_cancels_the_search_and_drops_late_results() {
    let (_root, mut view, notes) = with_history();
    let start = |view: &mut FolderPickerView| {
        let cancel = Arc::new(AtomicBool::new(false));
        view.projects = Some(ProjectSearch {
            cancel: Arc::clone(&cancel),
            found: None,
            picked: false,
        });
        view.edit(String::clear);
        cancel
    };
    let stale = start(&mut view);
    assert!(paint(&view, 40, 12).contains("Looking for projects"));
    view.handle_key(key(KeyCode::Esc));
    assert!(stale.load(Ordering::Relaxed));

    let current = start(&mut view);
    view.inbox.lock().unwrap().push(Loaded::Projects {
        cancel: stale,
        found: FoundProjects {
            paths: vec![notes],
            unreadable: false,
        },
    });
    view.tick();
    assert!(view.rows.is_empty());
    view.inbox.lock().unwrap().push(Loaded::Projects {
        cancel: Arc::clone(&current),
        found: FoundProjects {
            paths: Vec::new(),
            unreadable: true,
        },
    });
    view.tick();
    assert!(paint(&view, 60, 16).contains("Some history could not be read"));
    drop(view);
    assert!(current.load(Ordering::Relaxed));
}

#[test]
#[ignore = "writes several thousand session files"]
fn thousands_of_sessions_list_quickly_and_stay_untouched() {
    let _env = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let manager = codewhale_engine::session_manager::SessionManager::default_location().unwrap();
    let old = "Can you please look into the login refresh bug ...";
    let mut session = codewhale_engine::session_manager::create_saved_session_with_id_and_mode(
        "seed".to_string(),
        &[],
        "deepseek-v4-pro",
        root.path(),
        0,
        None,
        None,
    );
    session.metadata.title = old.to_string();
    session.metadata.message_count = 4;
    let folders: Vec<PathBuf> = (0..12)
        .map(|index| {
            let dir = root.path().join(format!("project-{index}"));
            std::fs::create_dir(&dir).unwrap();
            dir
        })
        .collect();
    let dir = manager.sessions_dir().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    for index in 0..4_000usize {
        session.metadata.id = format!("{index:08}-0000-4000-8000-000000000000");
        session.metadata.workspace = folders[index % folders.len()].clone();
        session.metadata.updated_at = chrono::Utc::now() - chrono::Duration::minutes(index as i64);
        let text = serde_json::to_string(&session).unwrap();
        std::fs::write(dir.join(format!("{}.json", session.metadata.id)), text).unwrap();
    }
    let sample = dir.join("00000007-0000-4000-8000-000000000000.json");
    let before = std::fs::read(&sample).unwrap();

    let sessions = manager.list_sessions().unwrap();
    let recent = recent_folders(&folders[0]);
    assert_eq!(sessions.len(), 4_000);
    assert!(
        sessions
            .iter()
            .all(|session| session.title == "Look into the login refresh bug")
    );
    assert_eq!(recent, folders[1..=MAX_RECENT]);
    assert_eq!(std::fs::read(&sample).unwrap(), before);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4_000);
}
