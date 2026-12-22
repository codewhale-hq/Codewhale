use serde_json::{Value, json};

/// Maximum `cache_control` breakpoints Anthropic accepts per request.
pub(super) const MAX_CACHE_BREAKPOINTS: usize = 4;

fn last_with_role(messages: &[Value], role: &str) -> Option<usize> {
    messages
        .iter()
        .rposition(|message| message.get("role").and_then(Value::as_str) == Some(role))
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
/// Caller-provided breakpoints are preserved, but the total is capped at
/// [`MAX_CACHE_BREAKPOINTS`] by dropping the earliest markers first (the
/// latest markers cover the longest prefixes).
pub(super) fn apply_anthropic_cache_breakpoints(body: &mut Value) {
    // Place breakpoint 1: prefer the last tool; otherwise last system block.
    let mut placed_prefix = false;
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut)
        && let Some(last) = tools.last_mut()
    {
        last["cache_control"] = json!({ "type": "ephemeral" });
        placed_prefix = true;
    }
    if !placed_prefix
        && let Some(system) = body.get_mut("system").and_then(Value::as_array_mut)
        && let Some(last) = system.last_mut()
    {
        last["cache_control"] = json!({ "type": "ephemeral" });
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
        apply_anthropic_cache_breakpoints(&mut first);
        assert_eq!(marked(&first), [(0, 0), (2, 1)]);

        let messages = second["messages"].as_array_mut().unwrap();
        messages.push(message("assistant", 15));
        messages.push(message("user", 15));
        apply_anthropic_cache_breakpoints(&mut second);
        assert_eq!(marked(&second), [(2, 1), (4, 14)]);
        for tool in second["tools"].as_array().unwrap() {
            assert!(tool.get("cache_control").is_some(), "{second}");
        }
    }

    #[test]
    fn a_first_request_marks_only_its_user_turn() {
        let mut body = json!({ "messages": [message("user", 3)] });
        apply_anthropic_cache_breakpoints(&mut body);
        assert_eq!(marked(&body), [(0, 2)]);
    }
}
