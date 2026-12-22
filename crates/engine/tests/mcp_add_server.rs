use std::path::{Path, PathBuf};

const SEEDED_CONFIG: &[u8] = br#"{
  "servers": {
    "keep": {
      "command": "original",
      "args": ["--stdio"],
      "env": {
        "API_KEY": "secret"
      },
      "headers": {
        "X-Team": "core"
      },
      "enabled_tools": ["search"],
      "disabled_tools": ["write"],
      "enabled": false,
      "disabled": true
    }
  }
}
"#;

fn seed(path: &Path) -> Vec<u8> {
    std::fs::write(path, SEEDED_CONFIG).expect("seed mcp config");
    SEEDED_CONFIG.to_vec()
}

#[test]
fn add_refuses_existing_name_and_leaves_entry_and_file_untouched() {
    let temp = tempfile::tempdir().expect("tempdir");
    let path: PathBuf = temp.path().join("mcp.json");
    let before = seed(&path);

    let err = codewhale_engine::mcp::add_server_config(
        &path,
        "keep".to_string(),
        Some("other".to_string()),
        None,
        Vec::new(),
        None,
    )
    .expect_err("duplicate mcp add must be refused");
    let message = format!("{err:#}");
    assert!(message.contains("already exists"), "{message}");
    assert!(message.contains("Edit its entry"), "{message}");
    assert!(
        !message.to_ascii_lowercase().contains("remove"),
        "refusal must not tell the user to remove the entry first: {message}"
    );

    assert_eq!(
        std::fs::read(&path).expect("read config"),
        before,
        "refused add must leave the file byte-identical"
    );
    let cfg = codewhale_engine::mcp::load_config(&path).expect("load config");
    let keep = cfg.servers.get("keep").expect("existing server kept");
    assert_eq!(keep.command.as_deref(), Some("original"));
    assert_eq!(keep.args, vec!["--stdio".to_string()]);
    assert!(!keep.enabled);
    assert!(keep.disabled);
    assert_eq!(keep.env.get("API_KEY").map(String::as_str), Some("secret"));
    assert_eq!(keep.headers.get("X-Team").map(String::as_str), Some("core"));
    assert_eq!(keep.enabled_tools, vec!["search".to_string()]);
    assert_eq!(keep.disabled_tools, vec!["write".to_string()]);
}

#[test]
fn add_still_creates_a_fresh_server_alongside_existing_entries() {
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("mcp.json");
    seed(&path);

    codewhale_engine::mcp::add_server_config(
        &path,
        "fresh".to_string(),
        Some("other".to_string()),
        None,
        Vec::new(),
        None,
    )
    .expect("fresh mcp add must succeed");

    let cfg = codewhale_engine::mcp::load_config(&path).expect("load config");
    let fresh = cfg.servers.get("fresh").expect("fresh server stored");
    assert_eq!(fresh.command.as_deref(), Some("other"));
    assert!(fresh.enabled);
    let keep = cfg.servers.get("keep").expect("existing server kept");
    assert_eq!(keep.command.as_deref(), Some("original"));
    assert!(!keep.enabled);
}

#[test]
fn add_new_server_config_refuses_existing_name_inside_write_lock() {
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("mcp.json");
    let before = seed(&path);
    let server = codewhale_mcp::config::McpServerConfig {
        command: Some("other".to_string()),
        args: Vec::new(),
        env: std::collections::HashMap::new(),
        cwd: None,
        url: None,
        transport: None,
        connect_timeout: None,
        execute_timeout: None,
        read_timeout: None,
        disabled: false,
        enabled: true,
        required: false,
        lazy: false,
        enabled_tools: Vec::new(),
        disabled_tools: Vec::new(),
        always_allow_tools: Vec::new(),
        headers: std::collections::HashMap::new(),
        env_headers: std::collections::HashMap::new(),
        bearer_token_env_var: None,
        scopes: Vec::new(),
        oauth: None,
        oauth_resource: None,
        reviewed_plugin: None,
        runtime_added: false,
        allow_private_network: false,
    };

    let err = codewhale_engine::mcp::add_new_server_config(&path, "keep", &server)
        .expect_err("duplicate add must be refused");
    assert!(format!("{err:#}").contains("already exists"), "{err:#}");
    assert_eq!(std::fs::read(&path).expect("read config"), before);
}
