use super::*;

#[test]
fn to_api_tools_prepared_schemas_match_fresh_sanitization_byte_identically() {
    let config: McpServerConfig =
        serde_json::from_value(json!({ "command": "mock" })).expect("server config");
    let mut pool = McpPool::new(McpConfig {
        delegated_operations: Default::default(),
        servers: std::collections::HashMap::from([("alpha".to_string(), config.clone())]),
        timeouts: McpTimeouts::default(),
    });
    let mut conn = McpConnection::ready_for_tests("alpha", config);
    conn.tools = vec![
        McpTool {
            name: "complex".to_string(),
            description: Some("Complex schema".to_string()),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "z": { "type": "string" },
                    "a": { "type": "integer", "additionalProperties": false }
                }
            }),
            annotations: None,
            meta: None,
        },
        McpTool {
            name: "schemaless".to_string(),
            description: None,
            input_schema: serde_json::Value::Null,
            annotations: None,
            meta: None,
        },
    ];
    let original_raw: Vec<_> = conn.tools.iter().map(|t| t.input_schema.clone()).collect();
    conn.prepared_input_schemas = conn
        .tools
        .iter()
        .map(|tool| prepare_api_input_schema(&tool.input_schema))
        .collect();
    conn.catalog_generation = pool.current_catalog_generation();
    pool.connections.insert("alpha".to_string(), conn);

    let first = pool.to_api_tools();
    let expected: Vec<codewhale_models::Tool> = pool
        .connections
        .get("alpha")
        .unwrap()
        .tools
        .iter()
        .map(|tool| {
            let mut input_schema = tool.input_schema.clone();
            codewhale_models::schema_sanitize::sanitize(&mut input_schema);
            codewhale_models::schema_canonicalize::canonicalize_schema(&mut input_schema);
            if input_schema.is_null() {
                input_schema = json!({ "type": "object" });
            }
            codewhale_models::Tool {
                tool_type: None,
                name: McpPool::mcp_model_tool_name("alpha", &tool.name),
                description: tool.description.clone().unwrap_or_default(),
                input_schema,
                allowed_callers: Some(vec!["direct".to_string()]),
                defer_loading: Some(false),
                input_examples: None,
                strict: None,
                cache_control: None,
            }
        })
        .collect();
    assert_eq!(
        serde_json::to_vec(&first).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    // Original raw schemas stay untouched.
    let kept_raw: Vec<_> = pool
        .connections
        .get("alpha")
        .unwrap()
        .tools
        .iter()
        .map(|t| t.input_schema.clone())
        .collect();
    assert_eq!(kept_raw, original_raw);
    // Refreshing the tool list updates prepared schemas consistently.
    let conn = pool.connections.get_mut("alpha").unwrap();
    conn.tools[0].input_schema = json!({
        "type": "object",
        "properties": { "updated": { "type": "boolean" } }
    });
    conn.prepared_input_schemas = conn
        .tools
        .iter()
        .map(|tool| prepare_api_input_schema(&tool.input_schema))
        .collect();
    let refreshed = pool.to_api_tools();
    assert_ne!(
        serde_json::to_vec(&refreshed).unwrap(),
        serde_json::to_vec(&first).unwrap()
    );
    assert!(refreshed[0].input_schema["properties"]["updated"].is_object());
}
