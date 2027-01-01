use super::*;
use crossterm::event::KeyModifiers;
use std::path::Path;
use tempfile::TempDir;

use super::super::projects::HistorySources;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn paint(preview: &ThreadPreview, width: u16, height: u16, locale: Locale) -> String {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    preview.render(area, &mut buf, locale);
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n")
        .collect()
}

fn session(home: &Path, name: &str, cwd: &Path, replies: usize) {
    let dir = home.join(".codex/sessions/2026/12/31");
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = format!(
        "{}\n{}\n",
        serde_json::json!({"type": "session_meta", "payload": {"cwd": cwd}}),
        serde_json::json!({"type": "event_msg", "payload": {"type": "user_message", "message": name}})
    );
    for index in 0..replies {
        let line = serde_json::json!({"type": "event_msg", "payload": {
            "type": "agent_message", "message": format!("reply {index}")
        }});
        text.push_str(&format!("{line}\n"));
    }
    std::fs::write(dir.join(format!("rollout-{name}.jsonl")), text).unwrap();
}

fn listed(replies: usize) -> (TempDir, ThreadPreview) {
    let root = TempDir::new().unwrap();
    session(root.path(), "alpha", root.path(), replies);
    session(root.path(), "bravo", root.path(), replies);
    let mut preview = ThreadPreview::new(root.path().to_path_buf(), "~".to_string());
    let (folder, cancel) = preview.request();
    let found = HistorySources::in_home(Some(root.path())).threads_in(&folder, &cancel);
    preview.list(&cancel, found);
    (root, preview)
}

fn open(preview: &mut ThreadPreview, step: Step) {
    let Step::Read { thread, cancel } = step else {
        panic!("expected a conversation to open");
    };
    let text = thread.read(&cancel);
    preview.show(&cancel, text);
}

#[test]
fn the_keyboard_opens_scrolls_and_leaves() {
    let (_root, mut preview) = listed(40);
    let text = paint(&preview, 80, 20, Locale::En);
    assert!(
        text.contains("alpha") && text.contains("bravo") && text.contains("Codex"),
        "{text}"
    );
    preview.handle_key(key(KeyCode::Down));
    assert_eq!(preview.selected, 1);
    let step = preview.handle_key(key(KeyCode::Enter));
    assert!(paint(&preview, 80, 20, Locale::En).contains("Reading the conversation"));
    open(&mut preview, step);
    let text = paint(&preview, 80, 20, Locale::En);
    assert!(
        text.contains("Read-only preview") && text.contains("You"),
        "{text}"
    );
    assert!(!text.contains("reply 39"), "{text}");
    preview.handle_key(key(KeyCode::End));
    assert!(paint(&preview, 80, 20, Locale::En).contains("reply 39"));
    preview.handle_key(key(KeyCode::Home));
    preview.handle_key(key(KeyCode::Up));
    assert!(paint(&preview, 80, 20, Locale::En).contains("Read-only preview"));
    assert!(matches!(
        preview.handle_key(key(KeyCode::Enter)),
        Step::Stay
    ));
    assert!(matches!(preview.handle_key(key(KeyCode::Esc)), Step::Stay));
    assert!(preview.open.is_none());
    assert_eq!(preview.selected, 1);
    assert!(matches!(preview.handle_key(key(KeyCode::Esc)), Step::Leave));
}

#[test]
fn the_mouse_selects_opens_and_scrolls() {
    let (_root, mut preview) = listed(40);
    paint(&preview, 60, 16, Locale::En);
    let (area, index) = preview.hits.borrow()[1];
    let mouse = |kind| MouseEvent {
        kind,
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    };
    let click = mouse(MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(preview.handle_mouse(click), Step::Stay));
    assert_eq!(preview.selected, index);
    let step = preview.handle_mouse(click);
    open(&mut preview, step);
    paint(&preview, 60, 16, Locale::En);
    preview.handle_mouse(mouse(MouseEventKind::ScrollDown));
    assert_eq!(preview.open.as_ref().unwrap().top.get(), WHEEL_ROWS);
}

#[test]
fn leaving_cancels_reads_and_late_results_are_dropped() {
    let (_root, mut preview) = listed(1);
    let Step::Read { thread, cancel } = preview.handle_key(key(KeyCode::Enter)) else {
        panic!("expected a conversation to open");
    };
    preview.handle_key(key(KeyCode::Esc));
    assert!(cancel.load(Ordering::Relaxed));
    preview.handle_key(key(KeyCode::Enter));
    preview.show(&cancel, thread.read(&AtomicBool::new(false)));
    assert!(preview.open.as_ref().unwrap().text.is_none());
    let (_, listing) = preview.request();
    drop(preview);
    assert!(listing.load(Ordering::Relaxed));
}

#[test]
fn every_locale_and_small_terminal_renders() {
    for locale in Locale::shipped_complete() {
        for (width, height) in [(3, 2), (24, 8), (40, 12), (60, 16), (100, 32)] {
            let (root, mut preview) = listed(2);
            paint(&preview, width, height, *locale);
            let step = preview.handle_key(key(KeyCode::Enter));
            open(&mut preview, step);
            paint(&preview, width, height, *locale);
            paint(
                &ThreadPreview::new(root.path().to_path_buf(), String::new()),
                width,
                height,
                *locale,
            );
        }
    }
    let (_root, preview) = listed(0);
    assert!(paint(&preview, 40, 12, Locale::En).contains("alpha"));
}

#[test]
fn an_empty_folder_says_so() {
    let root = TempDir::new().unwrap();
    let mut preview = ThreadPreview::new(root.path().to_path_buf(), String::new());
    assert!(paint(&preview, 80, 20, Locale::En).contains("Looking for conversations"));
    let (_, cancel) = preview.request();
    preview.list(&cancel, FoundThreads::default());
    assert!(paint(&preview, 80, 20, Locale::En).contains("No Codex or Claude Code conversations"));
    assert!(matches!(
        preview.handle_key(key(KeyCode::Enter)),
        Step::Stay
    ));
}
