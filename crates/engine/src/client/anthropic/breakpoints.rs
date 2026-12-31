use serde_json::{Value, json};

#[cfg(test)]
pub(super) use crate::client::wire::MAX_CACHE_BREAKPOINTS;
use crate::client::wire::{cache_route_url, cap_cache_breakpoints, mark_cache_boundary};

fn last_with_role(messages: &[Value], role: &str) -> Option<usize> {
    messages
        .iter()
        .rposition(|message| message.get("role").and_then(Value::as_str) == Some(role))
}

fn mark_messages_boundary(block: &mut Value, native: bool) -> bool {
    if native {
        return mark_cache_boundary(block);
    }
    let Some(fields) = block.as_object_mut() else {
        return false;
    };
    fields.insert("cache_control".into(), json!({"type":"ephemeral"}));
    true
}

fn mark_last_system_block(body: &mut Value, convert_text: bool) {
    let Some(system) = body.get_mut("system") else {
        return;
    };
    if let Some(blocks) = system.as_array_mut() {
        if let Some(last) = blocks.last_mut() {
            mark_messages_boundary(last, convert_text);
        }
        return;
    }
    if convert_text
        && let Some(text) = system
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    {
        *system = json!([{
            "type": "text",
            "text": text,
            "cache_control": { "type": "ephemeral" },
        }]);
    }
}

/// Enforce the prefix-zone breakpoint policy (#3014):
/// 1. the last tool in the catalog (or, with no tools, the last system
///    block) — caches the immutable prefix;
/// 2. the last content block of the most recent user turn — caches the
///    append-only history;
/// 3. the last content block of the user turn before the newest assistant
///    message, which is where the previous request wrote its entry. Anthropic
///    looks back only 20 blocks from a breakpoint, so a step with many
///    parallel tool calls would otherwise miss the whole cached history.
///
/// On native Anthropic routes the last system block is also marked so a tool
/// catalog change does not invalidate the system prefix. Caller-provided
/// breakpoints are preserved, but the total is capped at
/// [`crate::client::wire::MAX_CACHE_BREAKPOINTS`] by dropping the earliest markers first (the
/// latest markers cover the longest prefixes).
pub(super) fn apply_anthropic_cache_breakpoints(body: &mut Value, base_url: &str) {
    let mark_system = cache_route_url(base_url).is_some_and(|url| {
        url.host_str()
            .is_some_and(|host| host.trim_end_matches('.').ends_with(".anthropic.com"))
    });
    // Place breakpoint 1: prefer the last tool; otherwise last system block.
    let mut placed_prefix = false;
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut)
        && let Some(last) = tools.last_mut()
    {
        placed_prefix = mark_messages_boundary(last, mark_system);
    }
    if mark_system || !placed_prefix {
        mark_last_system_block(body, mark_system);
    }

    // Place breakpoint 2 on the latest user message and breakpoint 3 where the
    // previous request placed its own.
    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        let latest = last_with_role(messages, "user");
        let previous = latest
            .and_then(|latest| last_with_role(&messages[..latest], "assistant"))
            .and_then(|assistant| last_with_role(&messages[..assistant], "user"));
        for index in [previous, latest].into_iter().flatten() {
            if let Some(last_block) = messages[index]
                .get_mut("content")
                .and_then(Value::as_array_mut)
                .and_then(|blocks| blocks.last_mut())
            {
                mark_messages_boundary(last_block, mark_system);
            }
        }
    }

    cap_cache_breakpoints(body, mark_system);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: &str, blocks: usize) -> Value {
        let content: Vec<Value> = (0..blocks)
            .map(|index| json!({ "type": "text", "text": format!("{role} {index}") }))
            .collect();
        json!({ "role": role, "content": content })
    }

    fn marked(body: &Value) -> Vec<(usize, usize)> {
        let mut marked = Vec::new();
        for (index, message) in body["messages"].as_array().unwrap().iter().enumerate() {
            for (block, value) in message["content"].as_array().unwrap().iter().enumerate() {
                if value.get("cache_control").is_some() {
                    marked.push((index, block));
                }
            }
        }
        marked
    }

    #[test]
    fn native_system_cache_marker_uses_the_parsed_https_origin() {
        let plain =
            json!({"tools":[{"name":"read"}],"system":"shared","messages":[message("user",1)]});
        let mut custom = plain.clone();
        apply_anthropic_cache_breakpoints(&mut custom, "https://proxy.example/v1");
        assert_eq!(custom["system"], "shared");
        assert_eq!(custom["tools"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(marked(&custom), [(0, 0)]);
        for endpoint in [
            "http://api.anthropic.com",
            "https://api.anthropic.com:8443/v1",
            "https://api.anthropic.com:443@proxy.example/v1",
            "https://api.anthropic.com.example/v1",
            "https://user@api.anthropic.com/v1",
        ] {
            let mut body = plain.clone();
            apply_anthropic_cache_breakpoints(&mut body, endpoint);
            assert_eq!(body, custom, "{endpoint}");
        }
        for endpoint in [
            "HTTPS://API.ANTHROPIC.COM:443/v1",
            "https://api.anthropic.com./v1",
        ] {
            let mut body = plain.clone();
            apply_anthropic_cache_breakpoints(&mut body, endpoint);
            assert_eq!(
                body["system"][0]["cache_control"]["type"], "ephemeral",
                "{endpoint}"
            );
        }
    }

    #[test]
    fn native_markers_keep_explicit_cache_lifetimes() {
        let marker = json!({"type":"ephemeral","ttl":"1h"});
        let mut body = json!({
            "tools": [{"name":"read", "cache_control": marker}],
            "system": [{"type":"text","text":"x","cache_control":marker}],
            "messages":[message("user",1)]
        });
        body["messages"][0]["content"][0]["cache_control"] = marker.clone();
        let original = body.clone();
        apply_anthropic_cache_breakpoints(&mut body, "https://api.anthropic.com/v1");
        assert_eq!(body, original);
        apply_anthropic_cache_breakpoints(&mut body, "https://proxy.example/v1");
        assert_eq!(
            body["system"][0]["cache_control"],
            json!({"type":"ephemeral"})
        );
        assert_eq!(
            body["tools"][0]["cache_control"],
            json!({"type":"ephemeral"})
        );
        assert_eq!(
            body["messages"][0]["content"][0]["cache_control"],
            json!({"type":"ephemeral"})
        );
    }

    #[test]
    fn a_wide_tool_step_still_marks_where_the_previous_request_cached() {
        let mut first = json!({
            "tools": [{ "name": "eager", "cache_control": { "type": "ephemeral" } }, { "name": "last" }],
            "messages": [message("user", 1), message("assistant", 1), message("user", 2)],
        });
        let mut second = first.clone();
        apply_anthropic_cache_breakpoints(&mut first, "https://proxy.example/v1");
        assert_eq!(marked(&first), [(0, 0), (2, 1)]);

        let messages = second["messages"].as_array_mut().unwrap();
        messages.push(message("assistant", 15));
        messages.push(message("user", 15));
        apply_anthropic_cache_breakpoints(&mut second, "https://proxy.example/v1");
        assert_eq!(marked(&second), [(2, 1), (4, 14)]);
        for tool in second["tools"].as_array().unwrap() {
            assert!(tool.get("cache_control").is_some(), "{second}");
        }
    }

    #[test]
    fn a_first_request_marks_only_its_user_turn() {
        let mut body = json!({ "messages": [message("user", 3)] });
        apply_anthropic_cache_breakpoints(&mut body, "https://proxy.example/v1");
        assert_eq!(marked(&body), [(0, 2)]);
    }

    #[test]
    fn native_marker_adds_last_system_block_and_stays_within_four_with_deferred_tool() {
        let mut body = json!({
            "tools": [
                { "name": "eager", "cache_control": { "type": "ephemeral" } },
                { "name": "eager_last" },
                { "name": "deferred" },
            ],
            "system": [
                { "type": "text", "text": "base" },
                { "type": "text", "text": "tail" },
            ],
            "messages": [message("user", 1), message("assistant", 1), message("user", 2)],
        });
        apply_anthropic_cache_breakpoints(&mut body, "https://api.anthropic.com/v1");
        assert_eq!(
            body.pointer("/system/1/cache_control/type")
                .and_then(Value::as_str),
            Some("ephemeral")
        );
        assert_eq!(
            body.pointer("/tools/2/cache_control/type")
                .and_then(Value::as_str),
            Some("ephemeral")
        );
        assert!(body.pointer("/tools/0/cache_control").is_none());
        let mut total = 0;
        for array in [
            body["tools"].as_array().unwrap(),
            body["system"].as_array().unwrap(),
        ] {
            total += array
                .iter()
                .filter(|item| item.get("cache_control").is_some())
                .count();
        }
        total += marked(&body).len();
        assert_eq!(total, MAX_CACHE_BREAKPOINTS);

        let mut custom = json!({
            "tools": [{ "name": "read" }],
            "system": [{ "type": "text", "text": "base" }],
            "messages": [message("user", 1)],
        });
        apply_anthropic_cache_breakpoints(&mut custom, "https://proxy.example/v1");
        assert!(custom.pointer("/system/0/cache_control").is_none());
        assert_eq!(
            custom
                .pointer("/tools/0/cache_control/type")
                .and_then(Value::as_str),
            Some("ephemeral")
        );
    }

    #[test]
    fn native_marker_marks_a_text_system_block() {
        let mut body = json!({
            "system": "be helpful",
            "messages": [message("user", 1)],
        });
        apply_anthropic_cache_breakpoints(&mut body, "https://api.anthropic.com/v1");
        assert_eq!(
            body.pointer("/system/0/cache_control/type")
                .and_then(Value::as_str),
            Some("ephemeral")
        );
        assert_eq!(
            body.pointer("/system/0/text").and_then(Value::as_str),
            Some("be helpful")
        );
        assert_eq!(marked(&body), [(0, 0)]);

        let mut custom = json!({
            "system": "be helpful",
            "messages": [message("user", 1)],
        });
        apply_anthropic_cache_breakpoints(&mut custom, "https://proxy.example/v1");
        assert_eq!(
            custom.pointer("/system").and_then(Value::as_str),
            Some("be helpful")
        );
    }
}
