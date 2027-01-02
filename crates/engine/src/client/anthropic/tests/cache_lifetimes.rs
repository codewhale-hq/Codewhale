use super::*;

fn request() -> MessageRequest {
    let long = json!({"type":"ephemeral", "ttl":"1h"});
    let short = json!({"type":"ephemeral", "ttl":"5m"});
    serde_json::from_value(json!({
        "model": "claude-sonnet-4-6",
        "max_tokens": 128,
        "tools": [{"name":"read_file", "description":"Read a file", "input_schema":{"type":"object","properties":{}}, "cache_control":long}],
        "system": [{"type":"text","text":"stable","cache_control":long}],
        "messages": [{"role":"user","content":[{"type":"text","text":"question","cache_control":short}]}]
    })).unwrap()
}

fn chat(request: &MessageRequest, base_url: &str) -> Value {
    crate::client::chat::build_chat_wire_body(
        request,
        ProviderKind::Openrouter,
        base_url,
        true,
        None,
    )
    .unwrap()
    .body
}

#[test]
fn typed_cache_lifetimes_reach_only_supported_wire_routes() {
    let mut request = request();
    let native = test_client().build_anthropic_body(&request, true);
    assert_eq!(native["tools"][0]["cache_control"]["ttl"], "1h");
    assert_eq!(native["system"][0]["cache_control"]["ttl"], "1h");
    assert_eq!(
        native["messages"][0]["content"][0]["cache_control"]["ttl"],
        "5m"
    );
    let custom = anthropic_test_client(Some("https://relay.example/v1"))
        .build_anthropic_body(&request, true);
    assert!(!custom.to_string().contains("\"ttl\""));

    request.model = format!("anthropic/{}", request.model);
    let routed = chat(&request, "https://openrouter.ai/api/v1");
    assert_eq!(routed["tools"][0]["cache_control"]["ttl"], "1h");
    assert_eq!(
        routed["messages"][0]["content"][0]["cache_control"]["ttl"],
        "1h"
    );
    assert_eq!(
        routed["messages"][1]["content"][0]["cache_control"]["ttl"],
        "5m"
    );
    let relay = chat(&request, "https://relay.example/v1");
    assert!(!relay.to_string().contains("cache_control"));
    assert_eq!(relay["messages"][1]["content"], "question");
}

#[test]
fn default_markers_never_precede_a_longer_lifetime() {
    let mut request = request();
    request.tools.as_mut().unwrap()[0].cache_control = None;
    let native = test_client().build_anthropic_body(&request, true);
    assert!(native["tools"][0].get("cache_control").is_none());
    assert_eq!(native["system"][0]["cache_control"]["ttl"], "1h");
    assert_eq!(
        native["messages"][0]["content"][0]["cache_control"]["ttl"],
        "5m"
    );
    assert_eq!(
        json!(CacheControl::ephemeral()),
        json!({"type":"ephemeral"})
    );
}
