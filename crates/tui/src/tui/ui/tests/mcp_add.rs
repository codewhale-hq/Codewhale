use super::*;
use crate::tui::app::McpUiAction;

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

#[tokio::test]
async fn mcp_add_refuses_existing_name_and_keeps_entry() {
    let _env = crate::test_support::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("mcp.json");
    std::fs::write(&path, SEEDED_CONFIG).expect("seed mcp config");

    let mut app = create_test_app();
    app.mcp_config_path = path.clone();
    app.workspace = temp.path().to_path_buf();
    let mock = mock_engine_handle();
    let config = Config::default();
    for action in [
        McpUiAction::AddStdio {
            name: "keep".to_string(),
            command: "other".to_string(),
            args: Vec::new(),
        },
        McpUiAction::AddHttp {
            name: "keep".to_string(),
            url: "http://127.0.0.1:9/mcp".to_string(),
            transport: None,
        },
    ] {
        handle_mcp_ui_action(&mut app, &mock.handle, &config, action).await;
        assert_eq!(
            std::fs::read(&path).expect("read config"),
            SEEDED_CONFIG,
            "refused /mcp add must leave the file byte-identical"
        );
    }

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

    let messages: Vec<&str> = app
        .history
        .iter()
        .filter_map(|cell| match cell {
            HistoryCell::System { content } if content.contains("already exists") => {
                Some(content.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(messages.len(), 2, "{:?}", app.history);
    for message in messages {
        assert!(message.contains("Edit its entry"), "{message}");
        assert!(
            !message.to_ascii_lowercase().contains("remove"),
            "{message}"
        );
    }
}
