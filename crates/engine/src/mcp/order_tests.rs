use super::*;
use serde_json::{Value, json};

fn test_server_config() -> McpServerConfig {
    serde_json::from_value(json!({"command": "mock"})).expect("server config")
}

fn ordered_catalog_pool(order: &[&str]) -> McpPool {
    let mut config = McpConfig::default();
    for name in order {
        config
            .servers
            .insert((*name).to_string(), test_server_config());
    }
    let mut pool = McpPool::new(config).with_backend(McpBackend::Rust);
    for name in order {
        pool.insert_test_connection(name, &["zeta_tool", "alpha_tool"], None);
        let connection = pool.connections.get_mut(*name).expect("connection");
        for suffix in ["b", "a"] {
            connection.resources.push(McpResource {
                uri: format!("mem://{name}/{suffix}"),
                name: suffix.to_string(),
                description: None,
                mime_type: None,
            });
        }
        connection.resource_templates.push(McpResourceTemplate {
            uri_template: format!("mem://{name}/{{id}}"),
            name: "tpl".to_string(),
            description: None,
            mime_type: None,
        });
        for prompt in ["zeta", "alpha"] {
            connection.prompts.push(McpPrompt {
                name: prompt.to_string(),
                description: None,
                arguments: Vec::new(),
            });
        }
    }
    pool
}

#[tokio::test]
async fn mcp_tool_catalog_and_listings_are_ordered_independently_of_map_order() {
    let forward = ordered_catalog_pool(&["alpha", "zeta"]);
    let reverse = ordered_catalog_pool(&["zeta", "alpha"]);

    let tool_names = |pool: &McpPool| -> Vec<String> {
        pool.to_api_tools()
            .into_iter()
            .map(|tool| tool.name)
            .collect()
    };
    let forward_tools = tool_names(&forward);
    let reverse_tools = tool_names(&reverse);
    assert_eq!(forward_tools, reverse_tools);
    let mut sorted = forward_tools.clone();
    sorted.sort();
    assert_eq!(forward_tools, sorted);

    assert_eq!(forward.connected_servers(), vec!["alpha", "zeta"]);
    assert_eq!(forward.connected_servers(), reverse.connected_servers());
    assert_eq!(forward.enabled_server_names(), vec!["alpha", "zeta"]);
    assert_eq!(
        forward.enabled_server_names(),
        reverse.enabled_server_names()
    );
    assert_eq!(forward.server_names(), vec!["alpha", "zeta"]);
    assert_eq!(
        forward
            .all_tools()
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        reverse
            .all_tools()
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
    );
    let resource_names: Vec<String> = forward
        .all_resources()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        resource_names,
        vec!["mcp_alpha_a", "mcp_alpha_b", "mcp_zeta_a", "mcp_zeta_b"]
    );
    assert_eq!(
        resource_names,
        reverse
            .all_resources()
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
    );
    let templates: Vec<String> = forward
        .all_resource_templates()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(templates, vec!["mcp_alpha_tpl", "mcp_zeta_tpl"]);
    let prompts: Vec<String> = forward
        .all_prompts()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        prompts,
        vec![
            "mcp_alpha_alpha",
            "mcp_alpha_zeta",
            "mcp_zeta_alpha",
            "mcp_zeta_zeta"
        ]
    );
    assert_eq!(
        prompts,
        reverse
            .all_prompts()
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
    );

    let mut forward_pool = forward;
    let mut reverse_pool = reverse;
    let forward_resources = forward_pool
        .call_tool("list_mcp_resources", json!({}))
        .await
        .expect("resources");
    let reverse_resources = reverse_pool
        .call_tool("list_mcp_resources", json!({}))
        .await
        .expect("resources");
    assert_eq!(forward_resources, reverse_resources);
    let uris: Vec<&str> = forward_resources["resources"]
        .as_array()
        .expect("resources array")
        .iter()
        .filter_map(|item| item.get("uri").and_then(Value::as_str))
        .collect();
    assert_eq!(
        uris,
        vec![
            "mem://alpha/a",
            "mem://alpha/b",
            "mem://zeta/a",
            "mem://zeta/b"
        ]
    );
    let forward_templates = forward_pool
        .call_tool("list_mcp_resource_templates", json!({}))
        .await
        .expect("templates");
    let reverse_templates = reverse_pool
        .call_tool("list_mcp_resource_templates", json!({}))
        .await
        .expect("templates");
    assert_eq!(forward_templates, reverse_templates);
    let templates: Vec<&str> = forward_templates["templates"]
        .as_array()
        .expect("templates array")
        .iter()
        .filter_map(|item| item.get("uri_template").and_then(Value::as_str))
        .collect();
    assert_eq!(templates, vec!["mem://alpha/{id}", "mem://zeta/{id}"]);
}
