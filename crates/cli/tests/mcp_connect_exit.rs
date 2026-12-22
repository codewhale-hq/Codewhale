use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn codewhale_binary() -> PathBuf {
    std::env::var_os("CARGO_BIN_EXE_codewhale")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_codewhale")))
}

#[test]
fn mcp_connect_without_a_name_fails_when_a_server_cannot_start() {
    let temp = tempfile::tempdir().expect("fixture root");
    let root = temp.path();
    let state = root.join("state");
    fs::create_dir_all(&state).expect("state");
    fs::write(state.join("config.toml"), "telemetry = false\n").expect("config");
    let mcp_config = root.join("mcp.json");
    let connect = |servers: serde_json::Value| {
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
        command
            .args(["mcp", "connect"])
            .output()
            .expect("run mcp connect")
    };

    let missing = root.join("no-such-mcp-server");
    let failed = connect(serde_json::json!({ "absent": { "command": missing, "args": [] } }));
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!failed.status.success(), "{stderr}");
    assert!(stderr.contains("Failed to connect absent"), "{stderr}");
    assert!(
        stderr.contains("one or more MCP servers failed to connect"),
        "{stderr}"
    );

    let empty = connect(serde_json::json!({}));
    assert!(
        empty.status.success(),
        "{}",
        String::from_utf8_lossy(&empty.stderr)
    );
}
