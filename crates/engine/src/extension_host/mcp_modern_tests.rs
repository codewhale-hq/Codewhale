use super::*;

fn version_refusal(id: &Value) -> Value {
    json!({
        "jsonrpc": "2.0", "id": id,
        "error": {
            "code": -32022, "message": "Version unavailable",
            "data": { "supported": ["2026-07-28"], "requested": "2026-07-28" }
        }
    })
}

fn form() -> Value {
    json!({
        "method":"elicitation/create",
        "params":{
            "message":"Allow this action?",
            "requestedSchema":{"type":"object","properties":{"approved":{"type":"boolean"}}}
        }
    })
}

const STATE: &str = "  { opaque }\n\u{0}🟠  ";

pub(super) async fn answer(socket: &mut TcpStream, frame: &Value, first: bool) {
    if first {
        reply(
            socket,
            "400 Bad Request",
            "application/json",
            version_refusal(&frame["id"]).to_string().as_bytes(),
            false,
        )
        .await;
        return;
    }
    let params = &frame["params"];
    let result = match frame["method"].as_str().unwrap() {
        "server/discover" => json!({
            "resultType":"complete","ttlMs":0,"cacheScope":"private",
            "supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}
        }),
        "tools/list" => json!({
            "resultType":"complete","ttlMs":30000,"cacheScope":"private",
            "tools":[
                {"name":"broken","inputSchema":{"type":"object","properties":{"field":{"type":"string","x-mcp-header":"X Y"}}}},
                {"name":"report","inputSchema":{"type":"object","properties":{
                    "channel":{"type":"string","x-mcp-header":"Method"},
                    "page":{"type":"integer","x-mcp-header":"Page"},
                    "filters":{"type":"object","properties":{
                        "open":{"type":"boolean","x-mcp-header":"Open"},
                        "label":{"type":"string","x-mcp-header":"Label"}
                    }}
                }}}
            ]
        }),
        "tools/call"
            if params.get("inputResponses").is_none() && params["arguments"]["page"] == 2 =>
        {
            json!({
                "resultType":"input_required","requestState":STATE,
                "inputRequests":{"confirm":form()}
            })
        }
        "tools/call" => json!({"content":[{"type":"text","text":"done"}]}),
        _ => panic!("unexpected MCP request"),
    };
    let response = json!({"jsonrpc":"2.0","id":frame["id"],"result":result});
    reply(
        socket,
        "200 OK",
        "application/json",
        response.to_string().as_bytes(),
        false,
    )
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn modern_discovery_and_tool_continuations_redeem_new_grants_and_keep_state_per_call() {
    let _env = crate::test_support::lock_test_env();
    let _proxies: Vec<_> = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ]
    .into_iter()
    .map(crate::test_support::EnvVarGuard::remove)
    .collect();
    let _policy = TestPolicyGuard::extension_host(true);
    let Some(node) = node_for_tests("mcp_modern_continuations") else {
        return;
    };
    let fixture = FixturePlugins::new(&[]).await;
    let manager = fixture.manager(node);
    let _manager = TestManagerGuard::install(Arc::clone(&manager));
    let peer = peer(Mode::ModernContinuation).await;
    let mut pool = McpPool::new(McpConfig {
        servers: [("reports".to_string(), config(&peer).await)].into(),
        ..Default::default()
    })
    .with_backend(McpBackend::Host);
    let connection = pool.get_or_connect("reports").await.unwrap();
    assert_eq!(connection.tools().len(), 1);
    assert_eq!(connection.tools()[0].name, "report");
    let args = json!({"channel":"inbox", "page":2, "filters":{"open":false,"label":null}});
    let result = connection
        .call_tool("report", args.clone(), 5)
        .await
        .unwrap();
    assert_eq!(result["content"][0]["text"], "done");
    assert!(result.get("resultType").is_none());
    connection
        .call_tool("report", json!({"page":3}), 5)
        .await
        .unwrap();
    let frames = peer.frames.lock().unwrap().clone();
    let headers = peer.headers.lock().unwrap().clone();
    assert_eq!(frames.len(), 6);
    assert_eq!(frames.len(), headers.len());
    assert_eq!(frames[0]["method"], "server/discover");
    assert_eq!(frames[1]["method"], "server/discover");
    assert_ne!(frames[0]["id"], frames[1]["id"]);
    assert_eq!(frames[0]["params"], frames[1]["params"]);
    assert_eq!(frames[2]["method"], "tools/list");
    assert_ne!(frames[3]["id"], frames[4]["id"]);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame["params"]["_meta"], modern_metadata());
        assert!(!headers[index].contains("mcp-session-id:"));
        if index == 4 {
            assert_eq!(frame["params"]["requestState"], STATE);
            assert_eq!(
                frame["params"]["inputResponses"],
                json!({"confirm":{"action":"decline"}})
            );
        } else {
            assert!(frame["params"].get("inputResponses").is_none());
            assert!(frame["params"].get("requestState").is_none());
        }
        let head = headers[index].to_ascii_lowercase();
        if matches!(index, 3 | 4) {
            assert_eq!(frame["params"]["arguments"], args);
            for header in [
                "mcp-param-method: inbox",
                "mcp-param-open: false",
                "mcp-param-page: 2",
                "mcp-method: tools/call",
            ] {
                assert!(head.lines().any(|line| line == header), "missing {header}");
            }
        } else {
            assert!(!head.contains("mcp-param-method:"));
        }
        assert!(!head.contains("mcp-param-label:"));
    }
    pool.shutdown_all().await;
    manager.shutdown().await;
}

#[test]
fn discovery_retry_requires_matching_version_and_request() {
    let request = json!({"method":"server/discover","id":"one"});
    let mut refusal = version_refusal(&request["id"]);
    assert_eq!(
        classify_discovery_refusal(&refusal, &request).unwrap(),
        DiscoveryRefusal::Retry
    );
    for other in [
        json!({"method":"tools/call","id":"one"}),
        json!({"method":"server/discover","id":"two"}),
    ] {
        assert!(classify_discovery_refusal(&refusal, &other).is_err());
    }
    for invalid in [json!([]), json!(["2099-01-01"]), json!([null]), Value::Null] {
        refusal["error"]["data"]["supported"] = invalid;
        assert!(classify_discovery_refusal(&refusal, &request).is_err());
    }
    refusal["error"]["data"]["supported"] = json!(["2025-06-18"]);
    assert_eq!(
        classify_discovery_refusal(&refusal, &request).unwrap(),
        DiscoveryRefusal::Legacy
    );
    refusal["error"]["data"]["requested"] = json!("2024-11-05");
    assert!(classify_discovery_refusal(&refusal, &request).is_err());
}

#[test]
fn round_state_and_form_answers_are_independent_and_never_imply_consent() {
    let original = json!({"name":"report", "arguments":{"page":2}});
    let state = input::retry_params(&original, &json!({"requestState": STATE})).unwrap();
    assert_eq!(state["requestState"], STATE);
    assert!(state.get("inputResponses").is_none());
    let forms = json!({"inputRequests":{"one":form(),"two":form()}});
    let answer = input::retry_params(&original, &forms).unwrap();
    assert!(answer.get("requestState").is_none());
    assert_eq!(
        answer["inputResponses"],
        json!({"one":{"action":"decline"},"two":{"action":"decline"}})
    );
    assert!(input::retry_params(&state, &forms).is_err());
    for invalid in [
        json!({}),
        json!({"requestState":21}),
        json!({"inputRequests":[]}),
        json!({"inputRequests":{"x":{"method":"sampling/createMessage"}}}),
        json!({"inputRequests":{"x":{"method":"roots/list"}}}),
        json!({"inputRequests":{"x":{"method":"elicitation/create","params":{"mode":"url"}}}}),
    ] {
        assert!(input::retry_params(&original, &invalid).is_err());
    }
}

fn tool(name: &str, schema: Value) -> crate::mcp::McpTool {
    serde_json::from_value(json!({"name":name,"inputSchema":schema})).unwrap()
}

#[test]
fn only_reachable_primitive_unique_header_declarations_are_admitted() {
    let field = json!({"type":"string","x-mcp-header":"Region"});
    let mut tools = vec![
        tool("valid", json!({"properties":{"region":field}})),
        tool("root", field.clone()),
        tool("array", json!({"properties":{"region":{"items":field}}})),
        tool("union", json!({"anyOf":[{"properties":{"region":field}}]})),
        tool("defs", json!({"$defs":{"named":field}})),
        tool(
            "empty",
            json!({"properties":{"x":{"type":"string","x-mcp-header":""}}}),
        ),
        tool(
            "bad",
            json!({"properties":{"x":{"type":"boolean","x-mcp-header":"X:y"}}}),
        ),
        tool(
            "float",
            json!({"properties":{"x":{"type":"number","x-mcp-header":"X"}}}),
        ),
        tool(
            "dupe",
            json!({"properties":{"x":field,"y":{"type":"string","x-mcp-header":"region"}}}),
        ),
    ];
    let headers = parameters::ToolHeaders::admit(&mut tools);
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "valid");
    let for_value = |value: &str| {
        headers.for_call(&json!({"name":"valid","arguments":{"region":value,"unmarked":"hidden"}}))
    };
    for (plain, encoded) in [
        ("us west", "us west"),
        ("", "=?base64??="),
        (" x ", "=?base64?IHgg?="),
        ("é", "=?base64?w6k=?="),
        ("a\r\nb", "=?base64?YQ0KYg==?="),
        ("=?base64?x?=", "=?base64?PT9iYXNlNjQ/eD89?="),
    ] {
        let fields = for_value(plain).unwrap();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields["mcp-param-region"], encoded);
        assert!(fields["mcp-param-region"].is_sensitive());
    }
    assert!(for_value(&"x".repeat(8193)).is_err());
    assert!(
        headers
            .for_call(&json!({"name":"other","arguments":{"region":"x"}}))
            .unwrap()
            .is_empty()
    );
}
