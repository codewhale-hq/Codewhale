use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn codewhale_binary() -> PathBuf {
    std::env::var_os("CARGO_BIN_EXE_codewhale")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_codewhale")))
}

fn codewhale(root: &Path, servers: serde_json::Value, args: &[&str]) -> Output {
    let state = root.join("state");
    fs::create_dir_all(&state).expect("state");
    fs::write(state.join("config.toml"), "telemetry = false\n").expect("config");
    let mcp_config = root.join("mcp.json");
    fs::write(
        &mcp_config,
        serde_json::json!({ "servers": servers }).to_string(),
    )
    .expect("MCP config");
    let mut command = Command::new(codewhale_binary());
    command
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("CODEWHALE_HOME", &state)
        .env("CODEWHALE_MCP_CONFIG", &mcp_config)
        .env("CODEWHALE_SECRET_BACKEND", "file")
        .env("CODEWHALE_TELEMETRY", "off");
    for name in ["PATH", "SystemRoot", "WINDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.args(args).output().expect("run codewhale")
}

#[test]
fn mcp_connect_without_a_name_fails_when_a_server_cannot_start() {
    let temp = tempfile::tempdir().expect("fixture root");
    let root = temp.path();

    let missing = root.join("no-such-mcp-server");
    let failed = codewhale(
        root,
        serde_json::json!({ "absent": { "command": missing, "args": [] } }),
        &["mcp", "connect"],
    );
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!failed.status.success(), "{stderr}");
    assert!(stderr.contains("Failed to connect absent"), "{stderr}");
    assert!(
        stderr.contains("one or more MCP servers failed to connect"),
        "{stderr}"
    );

    let empty = codewhale(root, serde_json::json!({}), &["mcp", "connect"]);
    assert!(
        empty.status.success(),
        "{}",
        String::from_utf8_lossy(&empty.stderr)
    );
}

#[test]
fn mcp_list_and_doctor_name_skipped_servers_with_their_file() {
    let temp = tempfile::tempdir().expect("fixture root");
    let root = temp.path();
    let skipped = "Skipped MCP server \"Brave Search\" in ";

    let only_skipped = serde_json::json!({ "Brave Search": { "command": "node" } });
    let listed = codewhale(root, only_skipped, &["mcp", "list"]);
    let stdout = String::from_utf8_lossy(&listed.stdout);
    assert!(listed.status.success(), "{listed:?}");
    assert!(!stdout.contains("No MCP servers configured"), "{stdout}");
    assert!(
        stdout.contains(skipped)
            && stdout.contains("mcp.json")
            && stdout.contains("rename it there"),
        "{stdout}"
    );

    let servers = serde_json::json!({
        "Brave Search": { "command": "node" },
        "good": { "command": "node" },
    });
    let listed = codewhale(root, servers.clone(), &["mcp", "list", "--json"]);
    let rows: serde_json::Value = serde_json::from_slice(&listed.stdout).expect("list JSON");
    assert_eq!(rows.as_array().map(Vec::len), Some(3), "{rows}");
    assert_eq!(rows[0]["name"], "codewhale-account");
    assert_eq!(rows[0]["account"]["state"], "signed_out");
    assert_eq!(rows[1]["name"], "good");
    assert_eq!(rows[2]["name"], "Brave Search");
    assert_eq!(rows[2]["enabled"], false);
    assert!(
        rows[2]["skipped"]
            .as_str()
            .is_some_and(|reason| reason.starts_with(skipped)),
        "{rows}"
    );

    let checked = codewhale(root, servers.clone(), &["doctor", "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&checked.stdout).expect("doctor JSON");
    assert!(
        report["mcp"]["skipped"][0]
            .as_str()
            .is_some_and(|reason| reason.starts_with(skipped)),
        "{}",
        report["mcp"]
    );

    for args in [&["doctor"][..], &["doctor", "--full"]] {
        let checked = codewhale(root, servers.clone(), args);
        let stdout = String::from_utf8_lossy(&checked.stdout);
        assert!(stdout.contains(skipped), "{args:?}: {stdout}");
    }
}
