use super::tests::{approve_project_mcp_for_test, mark_workspace_trusted};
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
            json!({"servers": {name: {"command": "node"}, "good": {"command": "node"}}})
                .to_string(),
        )
        .expect("write config");
        let config = load_config(&path).expect("one bad name keeps the rest");
        assert_eq!(
            config.servers.keys().collect::<Vec<_>>(),
            vec!["good"],
            "{name:?}"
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
        assert!(error.contains("MCP server name must"), "{error}");
    }

    let mut pool = McpPool::new(McpConfig::default());
    pool.insert_test_connection("safe", &["good_tool", "bad name", "line\nbreak"], None);
    pool.insert_test_connection("bad server", &["good_tool"], None);
    let tools: Vec<String> = pool.all_tools().into_iter().map(|(name, _)| name).collect();
    assert_eq!(tools, vec!["mcp_safe_good_tool"]);
    assert_eq!(pool.all_operator_tools().len(), 1);
    assert_eq!(pool.connected_servers(), vec!["safe"]);
}

#[tokio::test]
async fn a_skipped_mcp_server_is_named_with_its_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("mcp.json");
    let servers = json!({
        "Brave Search": {"command": "node"},
        "line\nbreak": {"command": "node", "disabled": true},
        "good": {"command": "node", "disabled": true},
    });
    fs::write(&path, json!({ "servers": servers }).to_string()).expect("write config");
    let file = codewhale_config::quote_os_path(&path);

    let mut pool = McpPool::from_config_path(&path).expect("pool");
    assert_eq!(pool.server_names(), vec!["good"]);
    let warnings = pool.skipped_server_warnings();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(
        warnings[0].starts_with(&format!("Skipped MCP server \"Brave Search\" in {file}: ")),
        "{warnings:?}"
    );
    assert!(
        warnings[1].contains(r#""line\nbreak""#) && !warnings[1].contains('\n'),
        "{warnings:?}"
    );

    let errors = pool.connect_all().await;
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].0, "\"Brave Search\"");
    assert_eq!(errors[0].1.to_string(), warnings[0]);
    let Err(error) = pool.get_or_connect("Brave Search").await else {
        panic!("a skipped server must not connect");
    };
    assert_eq!(error.to_string(), warnings[0]);

    let snapshot = pool.manager_snapshot(&path, false, &HashMap::new());
    let rows: Vec<_> = snapshot
        .servers
        .iter()
        .map(|row| (row.name.as_str(), row.enabled, row.error.as_deref()))
        .collect();
    assert_eq!(
        rows[..2],
        [
            ("\"Brave Search\"", true, Some(warnings[0].as_str())),
            ("\"line\\nbreak\"", false, Some(warnings[1].as_str())),
        ]
    );
    assert_eq!(rows.len(), 3);
    let configured = manager_snapshot_from_config(&path, false).expect("snapshot");
    assert_eq!(configured.servers.len(), 3);

    std::thread::sleep(Duration::from_millis(10));
    let edited = json!({"servers": {
        "good": {"command": "node", "disabled": true},
        "a:b": {"command": "node"},
    }});
    fs::write(&path, edited.to_string()).expect("rewrite config");
    assert!(pool.reload_if_config_changed().await.expect("reload"));
    let warnings = pool.skipped_server_warnings();
    assert!(
        warnings.len() == 1 && warnings[0].contains("\"a:b\""),
        "{warnings:?}"
    );
}

#[test]
fn a_bad_mcp_entry_does_not_block_other_config_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("mcp.json");
    let servers = json!({
        "Brave Search": {"command": "node"},
        "a:b": {"command": "node"},
    });
    fs::write(&path, json!({ "servers": servers }).to_string()).expect("write config");
    let add = |name: &str| {
        add_server_config(
            &path,
            name.to_string(),
            Some("node".to_string()),
            None,
            Vec::new(),
            None,
        )
    };

    add("good").expect("add beside bad entries");
    set_server_enabled(&path, "a:b", false).expect("disable a bad entry");
    remove_server_config(&path, "Brave Search").expect("remove a bad entry");

    for name in ["also bad", "a:b"] {
        let error = add(name).expect_err("a bad name is not added");
        assert!(
            error.to_string().contains("Invalid MCP server name"),
            "{error}"
        );
    }
    let error = mutate_config(&path, None, |config| {
        let copy = config.servers["good"].clone();
        config.servers.insert("new bad".to_string(), copy);
        Ok(())
    })
    .expect_err("a mutation cannot introduce a bad name");
    assert!(error.to_string().contains("\"new bad\""), "{error}");

    let config = load_config(&path).expect("load config");
    assert_eq!(config.servers.keys().collect::<Vec<_>>(), vec!["good"]);
    let written = fs::read_to_string(&path).expect("read config");
    assert!(written.contains("a:b") && !written.contains("Brave Search"));
    assert!(!written.contains("also bad") && !written.contains("new bad"));
}

#[test]
fn a_bad_project_mcp_name_leaves_the_other_servers_loaded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let global = dir.path().join("global-mcp.json");
    let workspace = dir.path().join("workspace");
    let project = workspace.join(".codewhale");
    fs::create_dir_all(&project).expect("project dir");
    let _trust = mark_workspace_trusted(&workspace);
    let user_servers = json!({"servers": {"global": {"command": "node"}}});
    fs::write(&global, user_servers.to_string()).expect("write user config");
    let project_servers = json!({"servers": {
        "project": {"command": "node"},
        "@scope/server": {"command": "node"},
    }});
    fs::write(project.join("mcp.json"), project_servers.to_string()).expect("write project config");
    approve_project_mcp_for_test(&workspace);

    let pool = McpPool::from_config_path_with_workspace(&global, &workspace).expect("pool");
    let mut names = pool.server_names();
    names.sort();
    assert_eq!(names, vec!["global", "project"]);
    let warnings = pool.skipped_server_warnings();
    assert!(
        warnings.len() == 1
            && warnings[0].contains("\"@scope/server\"")
            && warnings[0].contains(".codewhale"),
        "{warnings:?}"
    );
}
