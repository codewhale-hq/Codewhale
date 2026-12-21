use super::super::{is_subagent_tool_name, normalize_arguments};
use super::document::EXT;
use serde_json::{Value, json};

pub(super) fn action(id: &str, name: &str, input: &Value) -> Value {
    let name = if name.is_empty() {
        "unknown_tool"
    } else {
        name
    };
    let mut action = json!({
        "action_id": id, "type": "tool", "name": name,
        "arguments": normalize_arguments(input)
    });
    if let Some(canonical) = canonical(name, input) {
        action["canonical"] = canonical;
    }
    action
}

fn canonical(name: &str, arguments: &Value) -> Option<Value> {
    let string = |key| arguments[key].as_str().filter(|s| !s.is_empty());
    let action = string("action");
    let (kind, mut payload) = match (name.to_ascii_lowercase().as_str(), action) {
        ("shell" | "bash", None | Some("exec" | "execute" | "run")) => {
            ("shell_command", json!({"command": string("command")?}))
        }
        ("file", Some("read")) | ("read" | "read_file", _) => {
            ("file_read", json!({"path": string("path")?}))
        }
        ("file", Some("write")) | ("write" | "write_file", _) => {
            ("file_write", json!({"path": string("path")?}))
        }
        ("file", Some("edit")) | ("edit" | "edit_file", _) => (
            "file_write",
            json!({"path": string("path")?, "operation": "edit"}),
        ),
        ("grep" | "grep_files", _) => (
            "file_search",
            json!({"query": string("pattern").or_else(|| string("query"))?}),
        ),
        ("web", Some("search")) | ("web_search", _) => (
            "search",
            json!({"query": string("query").or_else(|| string("q"))?, "source": "web"}),
        ),
        _ => return None,
    };
    if kind == "shell_command"
        && let Some(cwd) = string("cwd")
    {
        payload["cwd"] = json!(cwd);
    }
    if kind == "file_read"
        && let Some(line) = arguments["offset"].as_u64().filter(|&line| line > 0)
    {
        payload["line_start"] = json!(line);
    }
    Some(json!({"type": kind, (kind): payload}))
}

pub(super) fn subagents(ids: &[String]) -> Option<Value> {
    let link = |id: &str| json!({"type": "subagent", "subagent": {"trajectory_id": id}});
    match ids {
        [] => None,
        [id] => Some(link(id)),
        _ => Some(json!({"type": "multi", "multi": {
            "actions": ids.iter().map(|id| link(id)).collect::<Vec<_>>()
        }})),
    }
}

pub(super) fn is_spawn(action: &Value) -> bool {
    action["name"].as_str().is_some_and(is_subagent_tool_name)
        && matches!(
            action["arguments"]["action"].as_str(),
            None | Some("" | "spawn" | "run" | "start")
        )
}

pub(super) fn record_truncation(
    part: &mut Value,
    metadata: Option<&Value>,
    original_bytes_known: bool,
) {
    let mut info = json!({});
    if original_bytes_known
        && let Some(bytes) = metadata.and_then(|m| m["original_byte_count"].as_u64())
    {
        info["original_bytes"] = json!(bytes);
    }
    if metadata.is_some_and(|m| {
        m["retained_head_bytes"].as_u64().is_some() && m["retained_tail_bytes"].as_u64().is_some()
    }) {
        info["strategy"] = json!("head_tail");
    }
    part["modified_fields"]["text"]["truncation"] = info;
}

pub(super) fn add_execution_id(action: &mut Value, id: &str) {
    if !id.is_empty() {
        action["extensions"][EXT]["execution_id"] = json!(id);
    }
}
