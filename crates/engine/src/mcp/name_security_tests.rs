use super::*;
use serde_json::json;

#[test]
fn unsafe_mcp_server_and_tool_names_are_rejected_or_hidden() {
    assert!(is_safe_mcp_name("github"));
    assert!(is_safe_mcp_name("plugin-14-node-esm-multi-local"));
    assert!(is_safe_mcp_name("server.v2"));
    for bad in [
        "",
        "bad name",
        "line\nbreak",
        "tab\tname",
        "unicode\u{202e}name",
        "x/y",
        "-leading",
        ".leading",
    ] {
        assert!(!is_safe_mcp_name(bad), "{bad:?}");
    }
    assert!(!is_safe_mcp_name(&"a".repeat(MAX_MCP_NAME_BYTES + 1)));
    assert!(mcp_server_name_is_valid("plugin-5-real", true));
    assert!(!mcp_server_name_is_valid("plugin-5-spoof", false));

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("mcp.json");
    for name in ["bad name", "line\nbreak", "plugin-5-spoof"] {
        fs::write(
            &path,
            serde_json::json!({"servers": {name: {"command": "node"}}}).to_string(),
        )
        .expect("write config");
        let error = load_config(&path).expect_err("unsafe server name must be rejected");
        assert!(
            error.to_string().contains("Invalid MCP server name"),
            "{name:?}: {error}"
        );
    }

    let pool = McpPool::new(McpConfig::default());
    for name in ["bad name", "", "plugin-5-spoof"] {
        let error = pool
            .add_runtime_server_config(
                name.to_string(),
                serde_json::from_value(json!({"command": "node"})).expect("server config"),
            )
            .expect_err("unsafe dynamic server name must be rejected");
        assert!(error.contains("MCP server name must be"), "{error}");
    }

    let mut pool = McpPool::new(McpConfig::default());
    pool.insert_test_connection("safe", &["good_tool", "bad name", "line\nbreak"], None);
    pool.insert_test_connection("bad server", &["good_tool"], None);
    let tools: Vec<String> = pool.all_tools().into_iter().map(|(name, _)| name).collect();
    assert_eq!(tools, vec!["mcp_safe_good_tool"]);
    assert_eq!(pool.all_operator_tools().len(), 1);
    assert_eq!(pool.connected_servers(), vec!["safe"]);
}
