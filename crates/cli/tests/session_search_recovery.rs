use std::fs;
use std::process::Command;

use serde_json::json;

#[test]
fn session_search_keeps_interrupted_rows_before_applying_limit() {
    let root = tempfile::tempdir().expect("fixture");
    let sessions = root.path().join("sessions");
    let checkpoints = sessions.join("checkpoints");
    fs::create_dir_all(&checkpoints).expect("checkpoints");

    let write = |dir: &std::path::Path, id: &str, title: &str, updated: &str| {
        let record = json!({
            "metadata": {
                "id": id,
                "title": title,
                "model": "test",
                "mode": "agent",
                "created_at": "2026-12-12T12:00:00Z",
                "updated_at": updated,
                "message_count": 1,
                "total_tokens": 10,
                "workspace": root.path(),
            },
            "messages": [{"role": "user", "content": [{"type": "text", "text": title}]}],
            "system_prompt": null,
        });
        fs::write(dir.join(format!("{id}.json")), record.to_string()).expect("write session");
    };
    write(
        &checkpoints,
        "alpha",
        "Project Alpha",
        "2026-12-12T12:00:00Z",
    );
    write(&sessions, "beta", "Project Beta", "2026-12-12T12:00:00Z");
    write(&checkpoints, "beta", "Old title", "2026-12-12T13:00:00Z");
    write(&checkpoints, "newest", "Unrelated", "2026-12-12T14:00:00Z");

    let list = |args: &[&str]| {
        let output = Command::new(
            std::env::var_os("CARGO_BIN_EXE_codewhale")
                .filter(|value| !value.is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_BIN_EXE_codewhale"))),
        )
        .env_clear()
        .env("HOME", root.path())
        .env("USERPROFILE", root.path())
        .env("CODEWHALE_HOME", root.path())
        .env("CODEWHALE_SECRET_BACKEND", "file")
        .env("CODEWHALE_NO_UPDATE_CHECK", "1")
        .env("CODEWHALE_DISABLE_MODELS_DEV_FETCH", "1")
        .env("CODEWHALE_TELEMETRY", "0")
        .env("NO_COLOR", "1")
        .current_dir(root.path())
        .arg("sessions")
        .args(args)
        .output()
        .expect("run sessions");
        assert!(output.status.success(), "{:?}", output);
        String::from_utf8(output.stdout).expect("UTF-8 listing")
    };

    for args in [
        &["--search", "pRoJeCt"][..],
        &["list", "--search", "pRoJeCt"][..],
    ] {
        let output = list(args);
        let alpha = output
            .lines()
            .find(|line| line.contains("Project Alpha"))
            .expect("Alpha");
        let beta = output
            .lines()
            .find(|line| line.contains("Project Beta"))
            .expect("Beta");
        assert!(alpha.ends_with(" | interrupted"), "{output}");
        assert!(
            beta.contains("2026-12-12 13:00 UTC") && beta.ends_with(" | interrupted"),
            "{output}"
        );
        assert_eq!(output.matches("Project Beta").count(), 1, "{output}");
        assert!(
            !output.contains("Unrelated") && !output.contains("Old title"),
            "{output}"
        );
    }

    let output = list(&["--search", "Project", "--limit", "1"]);
    assert!(output.contains("Project Beta"), "{output}");
    assert!(
        !output.contains("Project Alpha") && !output.contains("Unrelated"),
        "{output}"
    );
    assert!(output.contains("1 more session(s)"), "{output}");
}
