use super::*;
use serde_json::json;
use std::time::Duration;
use tempfile::TempDir;

fn write(path: &Path, text: &str, age: u64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age))
        .unwrap();
}

fn folder(home: &Path, name: &str) -> PathBuf {
    let path = home.join(name);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn codex(home: &Path, name: &str, cwd: &Path, age: u64) {
    let line = json!({
        "type": "session_meta",
        "payload": {"id": name, "cwd": cwd, "instructions": "PRIVATE PROMPT"}
    });
    write(
        &home
            .join(".codex/sessions/2026/12/31")
            .join(format!("rollout-{name}.jsonl")),
        &format!("{line}\n"),
        age,
    );
}

fn claude(home: &Path, name: &str, cwd: &Path, age: u64) {
    let summary = json!({"type": "summary", "summary": "PRIVATE TITLE"});
    let user = json!({"type": "user", "cwd": cwd, "message": {"content": "PRIVATE PROMPT"}});
    write(
        &home
            .join(".claude/projects")
            .join(name)
            .join("session.jsonl"),
        &format!("{summary}\nnot json\n{user}\n"),
        age,
    );
}

fn scan(sources: HistorySources, current: &Path, cancelled: bool) -> FoundProjects {
    sources
        .spawn(
            current.to_path_buf(),
            Arc::new(AtomicBool::new(cancelled)),
            std::convert::identity,
        )
        .unwrap()
        .join()
        .unwrap()
}

fn find(home: &Path, current: &Path) -> FoundProjects {
    scan(HistorySources::in_home(Some(home)), current, false)
}

#[test]
fn projects_come_from_both_tools_newest_first_without_duplicates() {
    let root = TempDir::new().unwrap();
    let home = root.path();
    let (api, web, docs, old, here) = (
        folder(home, "api"),
        folder(home, "web"),
        folder(home, "docs"),
        folder(home, "old"),
        folder(home, "here"),
    );
    codex(home, "a", &api, 30);
    codex(home, "here", &here, 1);
    codex(home, "missing", &home.join("gone"), 2);
    claude(home, "web", &web, 10);
    claude(home, "api", &home.join("web/../api"), 20);
    write(
        &home.join(".codex/archived_sessions/rollout-old.jsonl"),
        &format!(
            "{}\n",
            json!({"type": "session_meta", "payload": {"cwd": old}})
        ),
        40,
    );
    write(
        &home.join(".claude.json"),
        &json!({"projects": {
            (docs.to_str().unwrap()): {"history": ["PRIVATE PROMPT"]},
            (api.to_str().unwrap()): {},
            "relative/folder": {}
        }})
        .to_string(),
        0,
    );

    assert_eq!(
        find(home, &here),
        FoundProjects {
            paths: vec![web, api, old, docs],
            unreadable: false
        }
    );
}

#[cfg(unix)]
#[test]
fn linked_folders_are_one_project_and_unsafe_paths_are_left_out() {
    let root = TempDir::new().unwrap();
    let home = root.path();
    let api = folder(home, "api");
    let link = home.join("link");
    std::os::unix::fs::symlink(&api, &link).unwrap();
    codex(home, "link", &link, 1);
    codex(home, "api", &api, 2);
    codex(home, "line", &folder(home, "bad\nname"), 3);
    codex(home, "space", &folder(home, "trailing "), 4);

    assert_eq!(find(home, home).paths, [api]);
}

#[test]
fn missing_history_is_empty_and_damaged_history_is_reported() {
    let root = TempDir::new().unwrap();
    let home = root.path();
    assert_eq!(find(home, home), FoundProjects::default());

    let api = folder(home, "api");
    codex(home, "api", &api, 1);
    write(&home.join(".claude.json"), "{broken", 1);
    assert_eq!(
        find(home, home),
        FoundProjects {
            paths: vec![api],
            unreadable: true
        }
    );
}

#[test]
fn a_cancelled_search_reads_no_folders() {
    let root = TempDir::new().unwrap();
    let home = root.path();
    codex(home, "api", &folder(home, "api"), 1);
    let found = scan(HistorySources::in_home(Some(home)), home, true);
    assert_eq!(found, FoundProjects::default());
}

#[test]
fn history_folders_follow_their_environment_settings() {
    let _env = crate::test_support::lock_test_env();
    let root = TempDir::new().unwrap();
    let home = folder(root.path(), "home");
    let elsewhere = folder(root.path(), "elsewhere");
    let _codex =
        crate::test_support::EnvVarGuard::set("CODEX_HOME", elsewhere.join("codex").as_os_str());
    let _claude = crate::test_support::EnvVarGuard::set(
        "CLAUDE_CONFIG_DIR",
        elsewhere.join("claude").as_os_str(),
    );
    let sources = HistorySources::from_env(Some(&home));
    assert_eq!(sources.codex, Some(elsewhere.join("codex")));
    assert_eq!(sources.claude, Some(elsewhere.join("claude")));
    assert_eq!(
        sources.claude_state,
        Some(elsewhere.join("claude").join(".claude.json"))
    );

    let _codex = crate::test_support::EnvVarGuard::set("CODEX_HOME", "relative");
    let sources = HistorySources::from_env(Some(&home));
    assert_eq!(sources.codex, None);
    assert!(scan(sources, &home, false).unreadable);
}
