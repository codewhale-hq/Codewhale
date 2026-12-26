use super::*;

#[tokio::test]
async fn child_mcp_catalog_supplies_object_schema_only_for_missing_inputs() {
    let declared = json!({
        "type": "object",
        "properties": { "path": { "type": "string" } },
        "required": ["path"]
    });
    let mut pool = McpPool::new(McpConfig::default()).with_backend(McpBackend::Rust);
    let mut connection = test_connection(Box::new(ScriptedValueTransport {
        sent: Arc::new(Mutex::new(Vec::new())),
        responses: VecDeque::new(),
    }));
    connection.name = "utils".to_string();
    for tool in [
        json!({ "name": "absent" }),
        json!({ "name": "null", "inputSchema": null }),
        json!({ "name": "declared", "inputSchema": declared }),
    ] {
        connection.tools.push(serde_json::from_value(tool).unwrap());
    }
    pool.connections.insert("utils".to_string(), connection);
    let dir = tempfile::tempdir().unwrap();
    let shared = Arc::new(tokio::sync::Mutex::new(pool));
    let registry = crate::tools::ToolRegistryBuilder::new()
        .with_mcp_tools(Arc::clone(&shared))
        .await
        .build(crate::tools::spec::ToolContext::new(dir.path()));
    let catalog = registry.to_api_tools();
    let schema = |name: &str| {
        &catalog
            .iter()
            .find(|tool| tool.name == name)
            .unwrap()
            .input_schema
    };
    for name in ["mcp_utils_absent", "mcp_utils_null"] {
        assert_eq!(schema(name)["type"], "object");
    }
    assert_eq!(schema("mcp_utils_declared"), &declared);
    assert!(
        shared.lock().await.connections["utils"].tools[0]
            .input_schema
            .is_null()
    );
}

/// A schema-less MCP tool (`inputSchema` absent from the server manifest)
/// deserializes to JSON null via `#[serde(default)]` on
/// `McpTool::input_schema`, and both `schema_sanitize::sanitize` and
/// `schema_canonicalize::canonicalize_schema` no-op on a null root.
/// The Chat Completions Exact lane clones the
/// schema verbatim, and a null would otherwise reach generic
/// OpenAI-compatible providers as `"parameters": null`.
#[test]
fn schemaless_mcp_tools_never_ship_a_null_parameters_schema() {
    let mut pool = McpPool::new(McpConfig::default()).with_backend(McpBackend::Rust);
    let mut connection = test_connection(Box::new(ScriptedValueTransport {
        sent: Arc::new(Mutex::new(Vec::new())),
        responses: VecDeque::new(),
    }));
    connection.name = "utils".to_string();
    connection.tools.push(McpTool {
        name: "no_schema".to_string(),
        description: None,
        // What `#[serde(default)]` yields when the server manifest omits
        // `inputSchema` entirely.
        input_schema: Value::Null,
        annotations: None,
        meta: None,
    });
    pool.connections.insert("utils".to_string(), connection);

    let catalog = pool.to_api_tools();
    let tool = catalog
        .iter()
        .find(|tool| tool.name == "mcp_utils_no_schema")
        .expect("schema-less tool must be advertised to the model");
    assert_eq!(
        tool.input_schema,
        json!({"type": "object"}),
        "the pool must replace a null input schema with an empty-object schema: {:?}",
        tool.input_schema
    );

    // The default Chat Completions route is the Exact projection, which
    // clones the schema verbatim: what the pool advertised is what ships as
    // `function.parameters`.
    let projection = codewhale_models::tool_projection::project_tool_schema(
        codewhale_models::tool_projection::RouteToolProjection::Exact {
            strict_honored: false,
        },
        &tool.input_schema,
        None,
    );
    let codewhale_models::tool_projection::ToolSchemaProjection::Exact { parameters, .. } =
        projection
    else {
        panic!("the Exact route must not omit the tool: {projection:?}");
    };
    assert!(
        parameters.is_object(),
        "the Chat Completions Exact lane must ship an object schema, got: {parameters}"
    );
}

/// The empty-object baseline must not overfire: a tool that declares a real
/// schema keeps exactly what sanitize and canonicalize produce from it, so
/// this pin also guards against any normalization regression introduced
/// alongside the null replacement.
#[test]
fn null_replacement_does_not_fire_on_declared_schemas() {
    let mut pool = McpPool::new(McpConfig::default()).with_backend(McpBackend::Rust);
    let mut connection = test_connection(Box::new(ScriptedValueTransport {
        sent: Arc::new(Mutex::new(Vec::new())),
        responses: VecDeque::new(),
    }));
    connection.name = "utils".to_string();
    let declared_schema = json!({
        "properties": {
            "path": {
                "description": "Absolute file path",
                "type": "string"
            }
        },
        "required": ["path"],
        "type": "object"
    });
    connection.tools.push(McpTool {
        name: "read_file".to_string(),
        description: None,
        input_schema: declared_schema.clone(),
        annotations: None,
        meta: None,
    });
    pool.connections.insert("utils".to_string(), connection);

    let catalog = pool.to_api_tools();
    let tool = catalog
        .iter()
        .find(|tool| tool.name == "mcp_utils_read_file")
        .expect("declared tool must be advertised to the model");
    assert_eq!(
        tool.input_schema, declared_schema,
        "a declared schema must pass through the pool unchanged apart from sanitize/canonicalize: {:?}",
        tool.input_schema
    );
}
