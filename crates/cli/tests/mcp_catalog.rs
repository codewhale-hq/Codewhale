use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

fn codewhale(root: &Path, service: &str, args: &[&str]) -> Output {
    let binary = std::env::var_os("CARGO_BIN_EXE_codewhale")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_codewhale")));
    let mut command = Command::new(binary);
    command
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("CODEWHALE_HOME", root.join("state"))
        .env("CODEWHALE_MCP_CONFIG", root.join("mcp.json"))
        .env("CODEWHALE_CLOUD_API_BASE", service)
        .env("CODEWHALE_SECRET_BACKEND", "file")
        .env("CODEWHALE_TELEMETRY", "off");
    for name in ["PATH", "SystemRoot", "WINDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.args(args).output().expect("run codewhale")
}

fn serve(document: &Value) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("catalog service");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let requests = Arc::clone(&seen);
    let body = document.to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("connection");
            let request: Vec<String> = BufReader::new(stream.try_clone().expect("reader"))
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect();
            requests.lock().unwrap().push(request.join("\n"));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .expect("answer");
        }
    });
    (base, seen)
}

fn stdout(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn the_catalog_is_read_once_and_a_service_is_added_by_its_listed_address() {
    let temp = tempfile::tempdir().expect("fixture root");
    let root = temp.path();
    fs::create_dir_all(root.join("state")).expect("state");
    fs::write(root.join("state/config.toml"), "telemetry = false\n").expect("config");
    let url = "https://mcp.tracker.example/mcp";
    let (service, seen) = serve(&json!({
        "schema": 1, "revision": "a".repeat(64),
        "source": {"repository": "https://example.com/marketplace", "commit": "b".repeat(40)},
        "connections": [
            {"id": "atlas", "name": "Atlas", "url": "https://mcp.atlas.example/mcp",
             "auth": "none", "status": "qualified", "checkedAt": "2026-12-27T17:41:35.573Z",
             "category": "travel", "summary": "Look up places.",
             "docs": "https://docs.atlas.example/", "enabledTools": ["find_place"],
             "featured": true},
            {"id": "ledger", "name": "Ledger", "url": "https://mcp.ledger.example/mcp",
             "auth": "bearer", "status": "documented", "category": "finance",
             "summary": "Read invoices.", "docs": "https://docs.ledger.example/",
             "featured": false},
            {"id": "tracker", "name": "Tracker", "url": url, "auth": "oauth",
             "status": "needs-sign-in", "category": "dev", "summary": "Find issues.",
             "docs": "https://docs.tracker.example/", "featured": true}
        ],
        "withheld": ["linear"]
    }));
    let run = |args: &[&str]| codewhale(root, &service, args);

    let listed = stdout(&run(&["mcp", "catalog"]));
    assert!(
        listed.starts_with(
            "Featured connectors (2 of 3):\n  \
             - atlas [travel, no sign-in, checked 2026-12-27] Atlas: Look up places.\n  \
             - tracker [dev, sign-in needed, not checked yet] Tracker: Find issues.\n\n"
        ),
        "{listed}"
    );
    assert!(
        listed.contains("The Codewhale service confirmed this list on "),
        "{listed}"
    );

    let added = stdout(&run(&["mcp", "add", "--from-catalog", "tracker"]));
    assert!(added.contains("codewhale mcp login tracker"), "{added}");
    let limited = stdout(&run(&["mcp", "add", "places", "--from-catalog", "atlas"]));
    assert!(
        limited.contains("these tools only: find_place"),
        "{limited}"
    );
    let written: Value =
        serde_json::from_slice(&fs::read(root.join("mcp.json")).expect("MCP config")).unwrap();
    assert_eq!(written["servers"]["tracker"]["url"], url);
    assert_eq!(
        written["servers"]["places"]["enabled_tools"],
        json!(["find_place"])
    );

    let everything = stdout(&run(&["mcp", "catalog", "--all"]));
    for line in [
        "Connectors (3):\n",
        "  - ledger [finance, access token needed, not checked yet] Ledger: Read invoices.\n",
        "  - tracker [dev, sign-in needed, not checked yet, set up as tracker] Tracker: ",
    ] {
        assert!(everything.contains(line), "{line}\n{everything}");
    }
    let found: Value =
        serde_json::from_str(&stdout(&run(&["mcp", "catalog", "places", "--json"]))).unwrap();
    let rows = found["connections"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{found}");
    assert_eq!(rows[0]["servers"], json!(["places"]));
    assert_eq!(found["withheld"], json!(["linear"]));

    let withheld = run(&["mcp", "add", "--from-catalog", "linear"]);
    assert!(!withheld.status.success(), "{withheld:?}");
    assert!(
        String::from_utf8_lossy(&withheld.stderr).contains("The connector catalog has no `linear`"),
        "{withheld:?}"
    );

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one read serves the hour: {seen:?}");
    assert!(
        seen[0].starts_with("GET /api/connectors/catalog HTTP/1.1"),
        "{seen:?}"
    );
    for private in ["authorization", "cookie"] {
        assert!(!seen[0].to_lowercase().contains(private), "{seen:?}");
    }
}
