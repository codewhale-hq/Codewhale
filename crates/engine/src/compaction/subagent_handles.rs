use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::OnceLock;

use codewhale_models::{ContentBlock, Message};
use regex::Regex;
use serde_json::Value;

const AGENT_TOOL: &str = "agent";
const HEADING: &str = "Sub-agent handles from condensed turns (host-recorded with the last status \
seen there; check live status with the agent tool before relying on one):";
const MAX_HANDLES: usize = 32;
const MAX_ID_CHARS: usize = 96;
const MAX_STATUS_CHARS: usize = 48;

#[derive(Default)]
struct Handles {
    order: Vec<String>,
    status: HashMap<String, Option<String>>,
}

impl Handles {
    fn note(&mut self, id: &str, status: Option<String>) {
        let id = id.trim();
        if id.is_empty()
            || id.chars().count() > MAX_ID_CHARS
            || id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        {
            return;
        }
        match self.status.get_mut(id) {
            Some(known) => {
                if status.is_some() {
                    *known = status;
                }
            }
            None => {
                self.order.push(id.to_string());
                self.status.insert(id.to_string(), status);
            }
        }
    }
}

pub(super) fn section(condensed: &[impl AsRef<Message>]) -> String {
    let condensed = codewhale_models::message_refs(condensed);
    let condensed = condensed.as_slice();
    let handles = collect(condensed);
    if handles.order.is_empty() {
        return String::new();
    }
    let mut text = format!("\n\n{HEADING}");
    for id in handles.order.iter().take(MAX_HANDLES) {
        match handles.status.get(id).cloned().flatten() {
            Some(status) => {
                let _ = write!(text, "\n- {id} status={status}");
            }
            None => {
                let _ = write!(text, "\n- {id}");
            }
        }
    }
    if handles.order.len() > MAX_HANDLES {
        let _ = write!(
            text,
            "\n- ... {} more; list them with the agent tool",
            handles.order.len() - MAX_HANDLES
        );
    }
    text
}

fn collect(messages: &[impl AsRef<Message>]) -> Handles {
    let messages = codewhale_models::message_refs(messages);
    let messages = messages.as_slice();
    let agent_calls: HashSet<&str> = messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::ToolUse { id, name, .. } if name == AGENT_TOOL => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut handles = Handles::default();
    for block in messages.iter().flat_map(|message| &message.content) {
        match block {
            ContentBlock::Text { text, .. } => carried_forward(text, &mut handles),
            ContentBlock::ToolUse { name, input, .. } if name == AGENT_TOOL => {
                visit_json(input, &mut handles, false);
            }
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                ..
            } if agent_calls.contains(tool_use_id.as_str()) => {
                match serde_json::from_str::<Value>(content) {
                    Ok(value) => visit_json(&value, &mut handles, true),
                    Err(_) => visit_text(content, &mut handles),
                }
            }
            _ => {}
        }
    }
    handles
}

fn carried_forward(text: &str, handles: &mut Handles) {
    let Some((_, rest)) = text.split_once(HEADING) else {
        return;
    };
    for line in rest.lines().skip(1) {
        let Some(entry) = line.strip_prefix("- ") else {
            break;
        };
        let (id, status) = match entry.split_once(" status=") {
            Some((id, status)) => (id, Some(status)),
            None => (entry, None),
        };
        if id.starts_with("...") {
            break;
        }
        handles.note(id, status.and_then(clean_status));
    }
}

fn visit_json(value: &Value, handles: &mut Handles, with_status: bool) {
    match value {
        Value::Object(map) => {
            if let Some(id) = map.get("agent_id").and_then(Value::as_str) {
                let status = with_status
                    .then(|| {
                        map.get("status")
                            .or_else(|| map.get("snapshot").and_then(|s| s.get("status")))
                            .and_then(status_text)
                    })
                    .flatten();
                handles.note(id, status);
            }
            if let Some(ids) = map.get("agent_ids").and_then(Value::as_array) {
                for id in ids.iter().filter_map(Value::as_str) {
                    handles.note(id, None);
                }
            }
            for nested in map.values() {
                visit_json(nested, handles, with_status);
            }
        }
        Value::Array(items) => {
            for item in items {
                visit_json(item, handles, with_status);
            }
        }
        _ => {}
    }
}

fn visit_text(text: &str, handles: &mut Handles) {
    static PATTERNS: OnceLock<[Regex; 2]> = OnceLock::new();
    let [summarized, keyed] = PATTERNS.get_or_init(|| {
        [
            Regex::new(r"(?m)^- (agent_[A-Za-z0-9_-]+) \([^)\n]*\) status=(\S+)").unwrap(),
            Regex::new(r#"agent_id\\?["']?\s*[:=]\s*\\?["']?([A-Za-z0-9_-]+)"#).unwrap(),
        ]
    });
    for captures in summarized.captures_iter(text) {
        handles.note(&captures[1], clean_status(&captures[2]));
    }
    for captures in keyed.captures_iter(text) {
        handles.note(&captures[1], None);
    }
}

fn status_text(status: &Value) -> Option<String> {
    match status {
        Value::String(text) => clean_status(text),
        Value::Object(map) => map.keys().next().and_then(|kind| clean_status(kind)),
        _ => None,
    }
}

fn clean_status(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_STATUS_CHARS)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_models::Role;

    fn call(id: &str, input: Value) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: id.to_string(),
                name: AGENT_TOOL.to_string(),
                input,
                execution_id: None,
                caller: None,
                thought_signature: None,
            }],
        }
    }

    fn result(id: &str, content: &str) -> Message {
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                execution: None,
                tool_use_id: id.to_string(),
                content: content.to_string(),
                execution_id: None,
                is_error: None,
                content_blocks: None,
            }],
        }
    }

    fn text(role: Role, text: &str) -> Message {
        Message {
            role,
            content: vec![ContentBlock::Text {
                text: text.to_string(),
                cache_control: None,
            }],
        }
    }

    #[test]
    fn spawned_subagent_ids_survive_two_compactions() {
        let condensed = vec![
            text(Role::User, "fan out the audit"),
            call(
                "call_1",
                serde_json::json!({"action": "start", "objective": "audit"}),
            ),
            result(
                "call_1",
                r#"{"agent_id":"agent_1a2b3c4d","agent_type":"worker","status":"running"}"#,
            ),
            call(
                "call_2",
                serde_json::json!({"action": "start", "objective": "docs"}),
            ),
            result(
                "call_2",
                "[sub-agent result summarized for parent context]\n- agent_docs (writer) status=completed\n  result: done",
            ),
            call(
                "call_3",
                serde_json::json!({"action": "wait", "agent_ids": ["agent_1a2b3c4d"]}),
            ),
            result(
                "call_3",
                r#"{"settled":[{"agent_id":"agent_1a2b3c4d","status":{"failed":"boom"}}]}"#,
            ),
            result("unrelated", r#"{"agent_id":"agent_from_other_tool"}"#),
            text(Role::Assistant, "agent_id=agent_prose_only is not a handle"),
        ];
        let first = section(&condensed);
        assert!(first.contains("- agent_1a2b3c4d status=failed"), "{first}");
        assert!(first.contains("- agent_docs status=completed"), "{first}");
        assert!(!first.contains("agent_from_other_tool"), "{first}");
        assert!(!first.contains("agent_prose_only"), "{first}");
        assert!(
            first.find("agent_1a2b3c4d").unwrap() < first.find("agent_docs").unwrap(),
            "first-seen order: {first}"
        );

        let checkpoint = crate::compaction::build_compaction_summary_block_text(
            "model prose that forgot every id",
            &first,
        );
        let second = section(&[text(Role::User, &checkpoint)]);
        assert_eq!(first, second);
    }

    #[test]
    fn no_agent_activity_adds_nothing_and_large_rosters_are_bounded() {
        assert!(section(&[text(Role::User, "hello")]).is_empty());
        let mut messages = Vec::new();
        for index in 0..(MAX_HANDLES + 3) {
            let id = format!("call_{index}");
            messages.push(call(&id, serde_json::json!({"action": "start"})));
            messages.push(result(
                &id,
                &format!(r#"{{"agent_id":"agent_{index:04}"}}"#),
            ));
        }
        let text = section(&messages);
        assert_eq!(text.matches("\n- agent_").count(), MAX_HANDLES);
        assert!(text.contains("... 3 more"), "{text}");
    }
}
