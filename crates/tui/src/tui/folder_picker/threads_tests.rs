use super::*;
use serde_json::json;
use std::time::Duration;
use tempfile::TempDir;

fn write(path: &Path, lines: &[Value], age: u64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(path, text).unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age))
        .unwrap();
}

fn codex_path(home: &Path, name: &str) -> PathBuf {
    home.join(".codex/sessions/2026/12/31")
        .join(format!("rollout-{name}.jsonl"))
}

fn meta(cwd: &Path) -> Value {
    json!({"type": "session_meta", "payload": {"id": "x", "cwd": cwd, "instructions": "HIDDEN"}})
}

fn item(role: &str, text: &str) -> Value {
    let kind = if role == "assistant" {
        "output_text"
    } else {
        "input_text"
    };
    json!({"type": "response_item", "payload": {
        "type": "message", "role": role, "content": [{"type": kind, "text": text}]
    }})
}

fn event(kind: &str, text: &str) -> Value {
    json!({"type": "event_msg", "payload": {"type": kind, "message": text}})
}

fn claude(kind: &str, cwd: &Path, content: Value) -> Value {
    json!({"type": kind, "cwd": cwd, "message": {"role": kind, "content": content}})
}

fn setup() -> (TempDir, PathBuf) {
    let root = TempDir::new().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    (root, project)
}

fn find(home: &Path, folder: &Path) -> FoundThreads {
    HistorySources::in_home(Some(home)).threads_in(folder, &AtomicBool::new(false))
}

fn texts(text: &ThreadText) -> Vec<(Speaker, &str)> {
    text.messages
        .iter()
        .map(|message| (message.speaker, message.text.as_str()))
        .collect()
}

#[test]
fn threads_cover_both_tools_for_one_folder_newest_first() {
    let (root, project) = setup();
    let home = root.path();
    let other = home.join("other");
    std::fs::create_dir(&other).unwrap();
    write(
        &codex_path(home, "a"),
        &[
            meta(&project),
            item("developer", "HIDDEN"),
            item("user", "<environment_context>HIDDEN</environment_context>"),
            item("user", "Fix the login"),
            event("user_message", "Fix the login"),
            json!({"type": "response_item", "payload": {"type": "reasoning", "summary": "HIDDEN"}}),
            json!({"type": "response_item", "payload": {"type": "function_call", "arguments": "HIDDEN"}}),
            item("assistant", "Done"),
            event("agent_message", "Done"),
        ],
        20,
    );
    write(
        &codex_path(home, "other"),
        &[meta(&other), event("user_message", "Elsewhere")],
        1,
    );
    write(
        &home.join(".claude/projects/project/session.jsonl"),
        &[
            json!({"type": "summary", "summary": "HIDDEN"}),
            claude(
                "user",
                &project,
                json!("<command-name>/clear</command-name>"),
            ),
            claude("user", &project, json!("Write a test")),
            claude(
                "assistant",
                &project,
                json!([
                    {"type": "thinking", "thinking": "HIDDEN"},
                    {"type": "tool_use", "input": {"command": "HIDDEN"}},
                    {"type": "text", "text": "Written"}
                ]),
            ),
            claude(
                "user",
                &project,
                json!([{"type": "tool_result", "content": "HIDDEN"}]),
            ),
        ],
        10,
    );

    let found = find(home, &project);
    assert!(!found.partial && !found.unreadable);
    assert_eq!(
        found
            .threads
            .iter()
            .map(|thread| (thread.tool, thread.title.as_str()))
            .collect::<Vec<_>>(),
        [
            (Tool::Claude, "Write a test"),
            (Tool::Codex, "Fix the login")
        ]
    );
    let cancel = AtomicBool::new(false);
    assert_eq!(
        texts(&found.threads[0].read(&cancel)),
        [
            (Speaker::User, "Write a test"),
            (Speaker::Assistant, "Written")
        ]
    );
    assert_eq!(
        texts(&found.threads[1].read(&cancel)),
        [
            (Speaker::User, "Fix the login"),
            (Speaker::Assistant, "Done")
        ]
    );
}

#[test]
fn older_codex_files_without_events_still_show_messages() {
    let (root, project) = setup();
    write(
        &codex_path(root.path(), "a"),
        &[
            meta(&project),
            item("user", "# AGENTS.md instructions for project\nHIDDEN"),
            item("user", "Question"),
            item("assistant", "Answer"),
        ],
        1,
    );
    let found = find(root.path(), &project);
    assert_eq!(found.threads[0].title, "Question");
    assert_eq!(
        texts(&found.threads[0].read(&AtomicBool::new(false))),
        [(Speaker::User, "Question"), (Speaker::Assistant, "Answer")]
    );
}

#[test]
fn displayed_text_is_sanitized() {
    let (root, project) = setup();
    write(
        &codex_path(root.path(), "a"),
        &[
            meta(&project),
            event(
                "user_message",
                "\u{1b}[31mred\u{1b}[0m\u{7}\u{1b}]0;title\u{7} a\u{202e}b\r\npassword=fixture-value",
            ),
        ],
        1,
    );
    let found = find(root.path(), &project);
    let text = found.threads[0].read(&AtomicBool::new(false));
    for shown in [&found.threads[0].title, &text.messages[0].text] {
        assert!(
            shown.contains("red") && shown.contains("\\u202e"),
            "{shown:?}"
        );
        assert!(!shown.contains("title"), "{shown:?}");
        assert!(!shown.contains("fixture-value"), "{shown:?}");
        assert!(
            shown.chars().all(|ch| ch == '\n' || !ch.is_control()),
            "{shown:?}"
        );
    }
    assert!(!found.threads[0].title.contains('\n'));
}

#[test]
fn long_threads_are_bounded_and_say_so() {
    let (root, project) = setup();
    let mut lines = vec![meta(&project), event("user_message", "first")];
    lines.extend((0..MAX_MESSAGES).map(|index| event("agent_message", &format!("reply {index}"))));
    write(&codex_path(root.path(), "count"), &lines, 1);
    let big = "x".repeat(MAX_THREAD_BYTES as usize);
    write(
        &codex_path(root.path(), "bytes"),
        &[
            meta(&project),
            event("user_message", "start"),
            event("agent_message", &big),
            event("agent_message", "end"),
        ],
        2,
    );
    write(
        &codex_path(root.path(), "message"),
        &[
            meta(&project),
            event("user_message", &"y".repeat(MAX_MESSAGE_CHARS + 1)),
        ],
        3,
    );
    let found = find(root.path(), &project);
    let cancel = AtomicBool::new(false);
    let read: Vec<ThreadText> = found
        .threads
        .iter()
        .map(|thread| thread.read(&cancel))
        .collect();
    assert!(read.iter().all(|text| text.shortened && !text.unreadable));
    assert_eq!(read[0].messages.len(), MAX_MESSAGES);
    assert_eq!(read[0].messages[0].text, "reply 0");
    assert_eq!(texts(&read[1]), [(Speaker::Assistant, "end")]);
    assert_eq!(
        read[2].messages[0].text.chars().count(),
        MAX_MESSAGE_CHARS + 1
    );
}

#[test]
fn damaged_missing_and_cancelled_history_is_handled() {
    let (root, project) = setup();
    assert_eq!(find(root.path(), &project), FoundThreads::default());

    let path = codex_path(root.path(), "a");
    write(&path, &[meta(&project), event("user_message", "Hello")], 1);
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("{broken\n{\"type\":\"event_msg\"");
    std::fs::write(&path, &text).unwrap();
    let found = find(root.path(), &project);
    let read = found.threads[0].read(&AtomicBool::new(false));
    assert!(read.unreadable);
    assert_eq!(texts(&read), [(Speaker::User, "Hello")]);
    assert_eq!(
        found.threads[0].read(&AtomicBool::new(true)),
        ThreadText::default()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

    std::fs::remove_file(&path).unwrap();
    assert!(found.threads[0].read(&AtomicBool::new(false)).unreadable);

    write(&path, &[meta(&project)], 1);
    let cancelled =
        HistorySources::in_home(Some(root.path())).threads_in(&project, &AtomicBool::new(true));
    assert!(cancelled.threads.is_empty());
}

#[cfg(unix)]
#[test]
fn symbolic_links_in_history_are_never_followed() {
    use std::os::unix::fs::symlink;

    let (root, project) = setup();
    let real = root.path().join("real");
    let session = codex_path(&real, "a");
    write(
        &session,
        &[meta(&project), event("user_message", "Hello")],
        1,
    );

    let file = root.path().join("file");
    let linked = codex_path(&file, "a");
    std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
    symlink(&session, &linked).unwrap();

    let folder = root.path().join("folder");
    std::fs::create_dir_all(folder.join(".codex")).unwrap();
    symlink(real.join(".codex/sessions"), folder.join(".codex/sessions")).unwrap();

    let tool = root.path().join("tool");
    std::fs::create_dir(&tool).unwrap();
    symlink(real.join(".codex"), tool.join(".codex")).unwrap();

    for home in [&file, &folder, &tool] {
        let found = find(home, &project);
        assert!(found.threads.is_empty(), "{}", home.display());
        assert!(found.unreadable, "{}", home.display());
    }

    let found = find(&real, &project);
    assert_eq!(found.threads.len(), 1);
    let moved = root.path().join("moved.jsonl");
    std::fs::rename(&session, &moved).unwrap();
    symlink(&moved, &session).unwrap();
    let read = found.threads[0].read(&AtomicBool::new(false));
    assert!(read.unreadable && read.messages.is_empty());
}

#[test]
fn opening_a_listed_conversation_rechecks_its_folder_and_title_but_allows_appends() {
    let (root, project) = setup();
    let path = codex_path(root.path(), "same");
    let first = [meta(&project), event("user_message", "Original")];
    write(&path, &first, 1);
    let listed = find(root.path(), &project);
    let thread = &listed.threads[0];
    let cancel = AtomicBool::new(false);
    let elsewhere = root.path().join("elsewhere");
    write(
        &path,
        &[meta(&elsewhere), event("user_message", "Original")],
        1,
    );
    let changed = thread.read(&cancel);
    assert!(changed.unreadable);
    assert!(changed.messages.is_empty());
    write(
        &path,
        &[meta(&project), event("user_message", "Different")],
        1,
    );
    let changed = thread.read(&cancel);
    assert!(changed.unreadable);
    assert!(changed.messages.is_empty());
    let mut continued = first.to_vec();
    continued.push(event("agent_message", "Later reply"));
    write(&path, &continued, 0);
    let text = thread.read(&cancel);
    assert!(!text.unreadable);
    assert_eq!(
        texts(&text),
        [
            (Speaker::User, "Original"),
            (Speaker::Assistant, "Later reply")
        ]
    );
}

#[test]
fn preview_work_limits_cover_multiple_history_roots() {
    let (root, project) = setup();
    let cancel = AtomicBool::new(false);
    let mut scan = Scan {
        cancel: &cancel,
        entries_left: 4,
        files_left: 1,
    };
    let mut files = Vec::new();
    let mut found = FoundThreads::default();
    for name in ["sessions", "archived_sessions"] {
        let path = Path::new(name);
        write(
            &root.path().join(path).join("rollout.jsonl"),
            &[meta(&project)],
            1,
        );
        list(root.path(), path, 0, &mut scan, &mut files, &mut found);
    }
    assert_eq!(files.len(), 1);
    assert_eq!(scan.files_left, 0);
    assert_eq!(scan.entries_left, 3);
    assert!(found.partial);
    assert!(!found.unreadable);
}
