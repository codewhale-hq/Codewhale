use super::*;

#[test]
fn computer_use_cold_search_requires_an_explicit_name_and_permission() {
    let mut config = McpConfig::default();
    let server = qualified_plugin_server_name("computer-use", "computer");
    config.servers.insert(
        server.clone(),
        serde_json::from_value(json!({"command":"unused"})).unwrap(),
    );
    let reserved = McpPool::new(config).with_backend(McpBackend::Rust);
    assert!(
        reserved
            .configured_servers_for_search("CU", "bm25", |_| true)
            .unwrap()
            .is_empty()
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let plugin_base = dir.path().join("plugins/computer-use");
    fs::create_dir_all(plugin_base.join("mcp")).expect("plugin dirs");
    fs::write(
        plugin_base.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"computer-use\"\nversion = \"1.0.0\"\n",
    )
    .expect("plugin manifest");
    let (_, authority) = active_plugin_fixture(&plugin_base);
    let mut builtin = stdio_server(vec![
        plugin_base
            .join("mcp/server.mjs")
            .to_string_lossy()
            .to_string(),
    ]);
    builtin.reviewed_plugin = provenance_of(
        ReviewedPluginMcpSource::from_authority(
            authority,
            None,
            Arc::new(codewhale_plugins::HostEnvironment::default()),
        )
        .expect("reviewed source"),
    );

    let mut config = McpConfig::default();
    config.servers.insert(server.clone(), builtin);
    config
        .servers
        .insert("user-data".into(), stdio_server(vec!["unused".into()]));
    config.servers.insert(
        "Plugin-12-computer-use-computer".into(),
        stdio_server(vec!["unused".into()]),
    );
    let pool = McpPool::new(config).with_backend(McpBackend::Rust);
    for (query, kind) in [
        ("CU", "bm25"),
        ("Computer Use", "bm25"),
        ("computer_use-screenshot", "bm25"),
        ("^computer_use-screenshot$", "regex"),
        (r"^computer_use\-screenshot$", "regex"),
    ] {
        assert_eq!(
            pool.configured_servers_for_search(query, kind, |_| true)
                .unwrap(),
            std::slice::from_ref(&server)
        );
        assert!(
            pool.configured_servers_for_search(query, kind, |_| false)
                .unwrap()
                .is_empty()
        );
    }
    for query in [".*", "^computer_use-.*$", "^computer_use-click|unrelated$"] {
        assert!(
            pool.configured_servers_for_search(query, "regex", |_| true)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn cold_search_matches_only_the_authorized_server_for_an_encoded_tool() {
    let mut config = McpConfig::default();
    for name in ["order-api", "order--api", "order.api"] {
        config
            .servers
            .insert(name.into(), stdio_server(vec!["unused".into()]));
    }
    let pool = McpPool::new(config).with_backend(McpBackend::Rust);
    for (query, kind, expected) in [
        ("^mcp_order--api_get$", "regex", "order-api"),
        (r"^mcp_order\-\-api_get$", "regex", "order-api"),
        ("mcp_order--api_get", "bm25", "order-api"),
        ("mcp_order----api_get", "bm25", "order--api"),
        ("^mcp_order-x00002E-api_get$", "regex", "order.api"),
    ] {
        assert_eq!(
            pool.configured_servers_for_search(query, kind, |_| true)
                .unwrap(),
            [expected]
        );
        assert!(
            pool.configured_servers_for_search(query, kind, |server| server != expected)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn cold_search_preserves_program_names_and_honors_the_same_server_filter() {
    let mut config = McpConfig::default();
    for name in ["order-api", "order--api"] {
        config
            .servers
            .insert(name.into(), stdio_server(vec!["unused".into()]));
    }
    let pool = McpPool::new(config).with_backend(McpBackend::Rust);
    for (query, kind) in [
        ("^mcp_order--api_get$", "regex"),
        (r"^mcp_order\-\-api_get$", "regex"),
        ("mcp_order--api_get", "bm25"),
    ] {
        let surface = names::SearchNames::Program;
        assert_eq!(
            pool.configured_servers_for_search_in(surface, query, kind, |_| true)
                .unwrap(),
            ["order--api"]
        );
        assert!(
            pool.configured_servers_for_search_in(surface, query, kind, |name| name == "order-api")
                .unwrap()
                .is_empty()
        );
    }
    assert!(
        names::exact_mcp_query(names::SearchNames::Provider, "mcp_order--api", false).is_none()
    );
    assert_eq!(
        names::exact_mcp_query(names::SearchNames::Provider, "mcp__order--api_get", false)
            .as_deref(),
        Some("mcp__order-api_get")
    );
}

#[test]
fn configured_mcp_search_matches_real_names_and_bounds_the_admitted_set() {
    let mut config = McpConfig::default();
    for index in 0..12 {
        config.servers.insert(
            format!("server{index:02}"),
            serde_json::from_value(json!({"command":"unused"})).unwrap(),
        );
    }
    let pool = McpPool::new(config).with_backend(McpBackend::Rust);
    assert!(
        pool.configured_servers_for_search(".*", "regex", |_| true)
            .unwrap()
            .is_empty()
    );
    assert!(
        pool.configured_servers_for_search("unrelated search", "bm25", |_| true)
            .unwrap()
            .is_empty()
    );
    let names = pool
        .configured_servers_for_search("mcp_.*", "regex", |name| name >= "server04")
        .unwrap();
    assert_eq!(names.len(), 8);
    assert_eq!(names[0], "server04");
    assert_eq!(names[7], "server11");
    assert_eq!(
        pool.configured_servers_for_search("^mcp_server05_actual_method$", "regex", |_| true)
            .unwrap(),
        ["server05"]
    );
    assert!(
        pool.configured_servers_for_search("mcp_[", "regex", |_| true)
            .is_err()
    );
}

#[test]
fn configured_mcp_search_starts_only_the_servers_a_query_asks_for() {
    let mut config = McpConfig::default();
    for name in [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "zendesk",
    ] {
        config.servers.insert(
            name.into(),
            serde_json::from_value(json!({
                "command": "node",
                "args": ["/Users/me/projects/index.js", "TOKEN=ledger", "--ledger"],
            }))
            .unwrap(),
        );
    }
    config.servers.insert(
        "gh".into(),
        serde_json::from_value(json!({
            "command": "npx",
            "args": ["-y", "@modelcontextprotocol/server-github@1.2.3", "/Users/me/projects"],
        }))
        .unwrap(),
    );
    config.servers.insert(
        "remote".into(),
        serde_json::from_value(json!({
            "url": "https://mcp.sentry.dev/projects",
            "enabled_tools": ["list_incidents"],
        }))
        .unwrap(),
    );
    let mut pool = McpPool::new(config).with_backend(McpBackend::Rust);
    let found = |pool: &McpPool, query: &str| {
        pool.configured_servers_for_search(query, "bm25", |_| true)
            .unwrap()
    };
    assert_eq!(found(&pool, "mcp_zendesk_list_incidents"), ["zendesk"]);
    assert_eq!(found(&pool, "find github issues"), ["gh"]);
    assert_eq!(found(&pool, "GitHub issues"), ["gh"]);
    assert_eq!(found(&pool, "sentry"), ["remote"]);
    assert_eq!(found(&pool, "incident history"), ["remote"]);
    for query in [
        "search projects",
        "index files",
        "list users",
        "ledger token",
    ] {
        assert!(found(&pool, query).is_empty(), "{query}");
    }
    let all = found(&pool, "mcp zendesk");
    assert_eq!(all.len(), 8);
    assert_eq!(all[0], "zendesk");
    pool.insert_test_connection("zendesk", &["list_tickets"], None);
    assert!(found(&pool, "zendesk").is_empty());
}

#[test]
fn configured_mcp_search_excludes_disabled_and_namespace_denied_servers() {
    let mut config = McpConfig::default();
    config.servers.insert(
        "enabled".into(),
        serde_json::from_value(json!({"command":"unused"})).unwrap(),
    );
    config.servers.insert(
        "disabled".into(),
        serde_json::from_value(json!({"command":"unused", "enabled":false})).unwrap(),
    );
    config.servers.insert(
        "denied".into(),
        serde_json::from_value(json!({"command":"unused"})).unwrap(),
    );
    let pool = McpPool::new(config)
        .with_backend(McpBackend::Rust)
        .with_disallowed_tools(vec!["mcp_denied_*".into()]);
    assert_eq!(
        pool.configured_servers_for_search("mcp_.*", "regex", |_| true)
            .unwrap(),
        ["enabled"]
    );
    // The list named to the model passes the same gates, plus the turn's.
    assert_eq!(pool.discoverable_configured_servers(|_| true), ["enabled"]);
    assert!(
        pool.discoverable_configured_servers(|name| name != "enabled")
            .is_empty()
    );
}
