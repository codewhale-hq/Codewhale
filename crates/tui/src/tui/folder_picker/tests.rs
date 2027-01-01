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
    let web = hit(&view, 2, false);
    assert!(matches!(view.handle_mouse(click(web)), ViewAction::None));
    assert_eq!(view.selected, 2);
    assert!(command(view.handle_mouse(click(web))).ends_with("web"));
    let inside = hit(&view, 1, true);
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

    let started = std::time::Instant::now();
    let sessions = manager.list_sessions().unwrap();
    let listed = started.elapsed();
    let started = std::time::Instant::now();
    let recent = recent_folders(&folders[0]);
    let recents = started.elapsed();
    println!("4000 sessions: list {listed:?}, recent folders {recents:?}");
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
