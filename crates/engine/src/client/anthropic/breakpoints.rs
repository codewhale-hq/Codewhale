use serde_json::{Value, json};

/// Maximum `cache_control` breakpoints accepted by a request on the marker routes.
pub(super) use crate::client::wire::MAX_CACHE_BREAKPOINTS;

fn last_with_role(messages: &[Value], role: &str) -> Option<usize> {
    messages
        .iter()
        .rposition(|message| message.get("role").and_then(Value::as_str) == Some(role))
}

fn mark_last_system_block(body: &mut Value, convert_text: bool) {
    let Some(system) = body.get_mut("system") else {
        return;
    };
    if let Some(blocks) = system.as_array_mut() {
        if let Some(last) = blocks.last_mut().and_then(Value::as_object_mut) {
            last.insert("cache_control".into(), json!({ "type": "ephemeral" }));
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
/// [`MAX_CACHE_BREAKPOINTS`] by dropping the earliest markers first (the
/// latest markers cover the longest prefixes).
pub(super) fn apply_anthropic_cache_breakpoints(body: &mut Value, mark_system: bool) {
    // Place breakpoint 1: prefer the last tool; otherwise last system block.
    let mut placed_prefix = false;
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut)
        && let Some(last) = tools.last_mut()
    {
        last["cache_control"] = json!({ "type": "ephemeral" });
        placed_prefix = true;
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
                last_block["cache_control"] = json!({ "type": "ephemeral" });
            }
        }
    }

    // Cap at MAX_CACHE_BREAKPOINTS in render order (tools → system →
    // messages), dropping the earliest extras.
    let mut marked: Vec<*mut Value> = Vec::new();
    let collect = |value: Option<&mut Value>| {
        let Some(array) = value.and_then(Value::as_array_mut) else {
            return Vec::new();
        };
        array
            .iter_mut()
            .filter(|item| item.get("cache_control").is_some())
            .map(|item| item as *mut Value)
            .collect::<Vec<_>>()
    };
    marked.extend(collect(body.get_mut("tools")));
    marked.extend(collect(body.get_mut("system")));
    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        for message in messages.iter_mut() {
            if let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) {
                marked.extend(
                    blocks
                        .iter_mut()
                        .filter(|block| block.get("cache_control").is_some())
                        .map(|block| block as *mut Value),
                );
            }
        }
    }
    if marked.len() > MAX_CACHE_BREAKPOINTS {
        let excess = marked.len() - MAX_CACHE_BREAKPOINTS;
        for pointer in marked.into_iter().take(excess) {
            // SAFETY: the pointers were collected from `body`, which is
            // exclusively borrowed for the duration of this function, and
            // each pointer targets a distinct JSON node.
            unsafe {
                if let Some(map) = (*pointer).as_object_mut() {
                    map.remove("cache_control");
                }
            }
        }
    }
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
    fn a_wide_tool_step_still_marks_where_the_previous_request_cached() {
        let mut first = json!({
            "tools": [{ "name": "eager", "cache_control": { "type": "ephemeral" } }, { "name": "last" }],
            "messages": [message("user", 1), message("assistant", 1), message("user", 2)],
        });
        let mut second = first.clone();
        apply_anthropic_cache_breakpoints(&mut first, false);
        assert_eq!(marked(&first), [(0, 0), (2, 1)]);

        let messages = second["messages"].as_array_mut().unwrap();
        messages.push(message("assistant", 15));
        messages.push(message("user", 15));
        apply_anthropic_cache_breakpoints(&mut second, false);
        assert_eq!(marked(&second), [(2, 1), (4, 14)]);
        for tool in second["tools"].as_array().unwrap() {
            assert!(tool.get("cache_control").is_some(), "{second}");
        }
    }

    #[test]
    fn a_first_request_marks_only_its_user_turn() {
        let mut body = json!({ "messages": [message("user", 3)] });
        apply_anthropic_cache_breakpoints(&mut body, false);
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
        apply_anthropic_cache_breakpoints(&mut body, true);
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
        apply_anthropic_cache_breakpoints(&mut custom, false);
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
        apply_anthropic_cache_breakpoints(&mut body, true);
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
        apply_anthropic_cache_breakpoints(&mut custom, false);
        assert_eq!(
            custom.pointer("/system").and_then(Value::as_str),
            Some("be helpful")
        );
    }
}
