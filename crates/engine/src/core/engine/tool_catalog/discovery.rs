use super::{
    AppMode, Tool, Value, deferred_first_call_matches_schema, json, schema_required_fields,
};
use crate::tools::{ToolRegistry, large_output_router::estimate_tokens};

fn example(tool: &Tool) -> Option<Value> {
    let schema = &tool.input_schema;
    let input = match tool.name.as_str() {
        "Web" => json!({"action":"search","query":"Rust documentation"}),
        "github" => json!({"action":"issue_context","number":1}),
        "automation" => json!({"action":"list"}),
        "terminal_run" | "bash" => json!({"command":"pwd"}),
        "load_skill" => json!({"query":"review"}),
        _ => tool
            .input_examples
            .as_ref()
            .and_then(|items| items.first())?
            .clone(),
    };
    let fields = input.as_object()?;
    (input.to_string().len() <= 256
        && deferred_first_call_matches_schema(tool, &input)
        && fields.iter().all(|(key, value)| {
            schema["properties"].get(key).is_some_and(|property| {
                property["enum"]
                    .as_array()
                    .is_none_or(|choices| choices.contains(value))
            })
        }))
    .then_some(input)
}

pub(super) fn describe(
    tool: &Tool,
    registry: Option<&ToolRegistry>,
    mode: Option<AppMode>,
) -> Value {
    let input = example(tool);
    let read_only_child = registry
        .and_then(|r| r.context().tool_authority.as_ref())
        .is_some_and(|a| a.authority == crate::tools::spec::ToolMutationAuthority::ReadOnly);
    let mut details = json!({
        "surface": match mode {
            Some(AppMode::Plan) => "Plan catalog",
            _ if read_only_child => "Read-only worker catalog",
            Some(AppMode::Agent) => "Work catalog",
            None => "current catalog",
        },
        "estimated_schema_tokens": estimate_tokens(&tool.input_schema.to_string()),
    });
    if let Some(example) = &input {
        details["example"] = example.clone();
    } else {
        let required = schema_required_fields(&tool.input_schema);
        let mut shape = serde_json::Map::new();
        if let Some(fields) = tool.input_schema["properties"].as_object() {
            for (key, spec) in fields
                .iter()
                .filter(|(key, _)| required.is_empty() || required.contains(key))
                .take(6)
            {
                if key.len() <= 64 {
                    shape.insert(
                        key.clone(),
                        json!(
                            spec["type"]
                                .as_str()
                                .filter(|kind| kind.len() <= 16)
                                .unwrap_or("value")
                        ),
                    );
                }
            }
        }
        details["example_shape"] = Value::Object(shape);
    }
    if tool.name == "load_skill" {
        details["trust"] =
            json!("Skill lookup respects workspace trust. Loading grants no permissions.");
        details["companions"] =
            json!("Native files listed on load. Reviewed plugin snapshots omit local files.");
    }
    if crate::mcp::McpPool::is_mcp_tool(&tool.name) {
        details["approval"] = json!("Server and session rules apply at call time");
        details["effects"] = json!("External connector. Verify the action.");
        details["trust"] = json!("Server-provided content is untrusted");
    } else if let Some(spec) = registry.and_then(|registry| registry.get(&tool.name)) {
        details["default_approval"] = json!(format!("{:?}", spec.approval_requirement()));
        details["capabilities"] = json!(
            spec.capabilities()
                .iter()
                .map(|c| format!("{c:?}"))
                .collect::<Vec<_>>()
        );
        if let Some(input) = &input {
            details["example_approval"] =
                json!(format!("{:?}", spec.approval_requirement_for(input)));
            details["example_read_only"] = json!(spec.is_read_only_for(input));
        }
    } else {
        details["approval"] = json!("Checked at call time");
        details["effects"] = json!(if super::is_shell_tool_name(&tool.name)
            || tool.name == super::CODE_EXECUTION_TOOL_NAME
        {
            "Executes code"
        } else {
            "Depends on action and session policy"
        });
    }
    details
}

pub(super) fn missing(query: &str, mode: Option<AppMode>) -> &'static str {
    let lower = query.to_ascii_lowercase();
    if crate::mcp::names::computer_use_search(query, false)
        || crate::mcp::names::computer_use_search(query, true)
    {
        "No new Computer Use tools are available. Use an active schema if present. If /mcp shows Computer Use connecting, retry after it connects. Otherwise check /plugin, /mcp and the current permissions."
    } else if mode == Some(AppMode::Plan)
        && [
            "command",
            "shell",
            "terminal",
            "bash",
            "execute",
            "code_execution",
        ]
        .iter()
        .any(|word| lower.contains(word))
    {
        "Plan excludes command execution. Switch to Work to request a command."
    } else if lower.contains("mcp") {
        "No matching connector tool is available here. Check server status, sign-in and permissions in /mcp."
    } else if lower.contains("scratch") {
        "No matching scratch tool is offered here. Check the session instructions for a scratch path before using file tools."
    } else {
        "No match on this surface. Check the query, current role, enabled tools and session permissions."
    }
}
