//! Deferred tool catalog and built-in advanced tool helpers.
//!
//! The streaming turn loop owns when tools are offered or executed. This module
//! owns the catalog-level policy around deferred loading, tool search, missing
//! tool suggestions, and the small set of built-in advanced tools that are not
//! registered by the normal runtime tool registry.

mod discovery;

use crate::tools::execution_envelope::{holds_bounded_verification, tool_call_denied_for};
use codewhale_tools::names::{
    PRUNE_CONTEXT_NAME, TERMINAL_CANCEL_NAME, TERMINAL_RESET_NAME, TERMINAL_RUN_NAME,
    TERMINAL_SEND_NAME, TERMINAL_WAIT_NAME, TOOL_SEARCH_NAME, is_tool_search_tool,
};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

#[cfg(test)]
use crate::mcp::McpPool;
use crate::model_profile::ToolSurfaceBudget;
use crate::tools::spec::{
    ToolContext, ToolError, ToolResult, optional_bool, optional_str, optional_u64, required_str,
};
use codewhale_config::AppMode;
use codewhale_execpolicy::tool_rules::{tool_denied, tool_matches_any_rule};
use codewhale_models::Tool;

use crate::core::session::ToolActivationCache;
use codewhale_dependencies::ExternalTool;
use codewhale_runtime::features::{Feature, Features};
use codewhale_runtime::regex_cache::compile_user_regex_case_insensitive;
pub const CODE_EXECUTION_TOOL_NAME: &str = "code_execution";
const CODE_EXECUTION_TOOL_TYPE: &str = "code_execution_20250825";
const CODE_EXECUTION_DESCRIPTION: &str = "Execute Python code with the local Python interpreter using this call's execution policy and return stdout/stderr/return_code as JSON.";
pub(super) use crate::tools::codemode::EXECUTE_TOOLS_TOOL_NAME;
const TOOL_RESULT_RETRIEVAL_NAME: &str = "retrieve_tool_result";
const TOOL_SEARCH_TYPE: &str = "tool_search_20251119";
const TOOL_SEARCH_DEFAULT_MAX_RESULTS: usize = 4;
const TOOL_SEARCH_MAX_RESULTS_LIMIT: usize = 8;

// Crate-visible so the hook gate tests the real eager names instead of a copy.
#[rustfmt::skip]
pub const DEFAULT_ACTIVE_NATIVE_TOOLS: &[&str] = &[
    // Core work controls are eager; specialized tools stay searchable.
    "read", "write", "edit", "list_dir", "file_search", "grep_files", "bash", "agent", "todo_write",
    "task_shell_wait",
    "retrieve_tool_result",
    // Starting a goal stays eager; follow-up goal controls auto-activate on demand.
    "create_goal",
    "present",
    // Skill loading stays eager so the ambient skill index remains directly
    // callable when offered.
    "load_skill",
];

pub const GOAL_FOLLOWUP_TOOLS: &[&str] = &["get_goal", "update_goal"];
pub const TASK_SHELL_WAIT_NAME: &str = "task_shell_wait";

const CORE_ACTION_TOOL_FALLBACKS: &[CoreActionToolFallback] = &[
    CoreActionToolFallback {
        name: "bash",
        description: "Run shell commands in the workspace.",
        unavailable_reason: "Not present in the current model-visible catalog. The session profile, feature availability, or a command tool allow/deny gate can remove shell access. Plan keeps the same primitive identity but centrally refuses execution.",
    },
    CoreActionToolFallback {
        name: "read",
        description: "Read workspace files.",
        unavailable_reason: "Not present in the current model-visible catalog. File reads are available in Plan and executable modes unless a command allow/deny gate removes them.",
    },
    CoreActionToolFallback {
        name: "write",
        description: "Create or replace workspace files.",
        unavailable_reason: "Not present in the current model-visible catalog. Plan mode has no file-writing authority; the user can change modes with /mode.",
    },
    CoreActionToolFallback {
        name: "edit",
        description: "Apply exact replacements to workspace files.",
        unavailable_reason: "Not present in the current model-visible catalog. Plan mode has no file-writing authority; the user can change modes with /mode.",
    },
];

#[derive(Debug, Clone, Copy)]
struct CoreActionToolFallback {
    name: &'static str,
    description: &'static str,
    unavailable_reason: &'static str,
}

/// Pre-computed lowercased haystack + name for each fallback; built once.
struct CachedFallback {
    fallback: CoreActionToolFallback,
    haystack: String,
    name_lower: String,
}

static CACHED_FALLBACKS: std::sync::OnceLock<Vec<CachedFallback>> = std::sync::OnceLock::new();

fn cached_fallbacks() -> &'static [CachedFallback] {
    CACHED_FALLBACKS.get_or_init(|| {
        CORE_ACTION_TOOL_FALLBACKS
            .iter()
            .map(|f| CachedFallback {
                fallback: *f,
                haystack: format!(
                    "{}\n{}\n{}",
                    f.name.to_lowercase(),
                    f.description.to_lowercase(),
                    f.unavailable_reason.to_lowercase(),
                ),
                name_lower: f.name.to_lowercase(),
            })
            .collect()
    })
}

/// Membership index over [`DEFAULT_ACTIVE_NATIVE_TOOLS`], built once for the
/// process lifetime. The array stays the source of truth for ordered
/// inspection; this set only accelerates the
/// hot membership check in [`should_default_defer_tool`], which runs once per
/// catalog tool on every catalog rebuild (i.e. per turn) — an O(n·m) linear
/// scan over the array collapses to O(1) hashed lookups.
static DEFAULT_ACTIVE_NATIVE_TOOLS_SET: std::sync::OnceLock<HashSet<&'static str>> =
    std::sync::OnceLock::new();

fn default_active_native_tools_set() -> &'static HashSet<&'static str> {
    DEFAULT_ACTIVE_NATIVE_TOOLS_SET
        .get_or_init(|| DEFAULT_ACTIVE_NATIVE_TOOLS.iter().copied().collect())
}

pub(super) fn is_wildcard_tool_rule(rule: &str) -> bool {
    rule.contains('*') || rule.contains('?')
}

pub(super) fn extend_always_load_from_exact_rules(
    always_load: &mut HashSet<String>,
    rules: &[String],
) {
    for rule in rules {
        let trimmed = rule.trim();
        if !trimmed.is_empty() && !is_wildcard_tool_rule(trimmed) {
            always_load.insert(trimmed.to_string());
        }
    }
}

pub(super) fn always_load_matches(always_load: &HashSet<String>, name: &str) -> bool {
    always_load.contains(name)
        || always_load.iter().any(|entry| {
            entry
                .strip_suffix('*')
                .is_some_and(|prefix| !prefix.is_empty() && name.starts_with(prefix))
        })
}

pub(super) fn should_default_defer_tool(name: &str, always_load: &HashSet<String>) -> bool {
    if always_load_matches(always_load, name) {
        return false;
    }

    // Membership-only test (no ordering dependency): the side set built from
    // DEFAULT_ACTIVE_NATIVE_TOOLS returns identical hit/miss results as the
    // former `.iter().any(...)` linear scan.
    !default_active_native_tools_set().contains(name)
}

pub fn apply_native_tool_deferral(catalog: &mut [Tool], always_load: &HashSet<String>) {
    for tool in catalog {
        tool.defer_loading = Some(should_default_defer_tool(&tool.name, always_load));
    }
}

pub(super) fn apply_mcp_tool_deferral(
    catalog: &mut [Tool],
    _mode: AppMode,
    always_load: &HashSet<String>,
) {
    for tool in catalog {
        if always_load_matches(always_load, &tool.name) {
            tool.defer_loading = Some(false);
            continue;
        }
        tool.defer_loading = Some(true);
    }
}

/// Build the model tool catalog from native and MCP tool lists.
///
/// **Catalog-head stability invariant.** The head of the catalog (all
/// non-deferred tools) must remain byte-identical across mode toggles
/// (Plan ↔ Agent ↔ YOLO) for tools that are common to both modes.
/// Deferred tool activations append to the tail and never reorder the
/// head. This invariant is critical for DeepSeek's KV prefix cache:
/// the tools array is part of the immutable prefix, and any byte-level
/// change in the head forces a full re-prefill on the next turn.
#[cfg(any(test, feature = "test-support"))]
pub(super) fn build_model_tool_catalog(
    native_tools: Vec<Tool>,
    mcp_tools: Vec<Tool>,
    mode: AppMode,
    always_load: &HashSet<String>,
) -> Vec<Tool> {
    build_model_tool_catalog_with_surface(
        native_tools,
        mcp_tools,
        mode,
        always_load,
        ToolSurfaceBudget::Standard,
    )
}

pub(super) fn build_model_tool_catalog_with_surface(
    mut native_tools: Vec<Tool>,
    mut mcp_tools: Vec<Tool>,
    mode: AppMode,
    always_load: &HashSet<String>,
    surface_budget: ToolSurfaceBudget,
) -> Vec<Tool> {
    apply_native_tool_deferral(&mut native_tools, always_load);
    apply_mcp_tool_deferral(&mut mcp_tools, mode, always_load);
    apply_tool_surface_budget(&mut native_tools, surface_budget, always_load);
    apply_tool_surface_budget(&mut mcp_tools, surface_budget, always_load);
    // Sort each partition by name for prefix-cache stability (#263). The
    // upstream `to_api_tools()` already sorts the registry's HashMap output;
    // this catalog is built from caller-supplied Vecs which the test harness
    // and (future) caller refactors may not pre-sort. Built-ins stay as a
    // contiguous prefix ahead of MCP tools so adding/removing an MCP tool
    // never shifts a built-in's position.
    native_tools.sort_by(|a, b| a.name.cmp(&b.name));
    mcp_tools.sort_by(|a, b| a.name.cmp(&b.name));
    native_tools.extend(mcp_tools);
    native_tools
}

// A second Registry authority used to live here: it appended a "call
// registry_sync before this tool" paragraph to a model-visible `exec_shell`
// description. The model-visible shell tool is `bash` — `exec_shell` is only a
// canonical *action* name (see `codewhale_execpolicy::canonical_action`) — so the hook never
// fired on a live catalog, and its own test pinned that it must not touch
// `bash`. The Registry instruction in `Engine::new` is the single prompt
// authority for this decision; a per-tool copy of it is not revived here.

const COMPACT_TOOL_SCHEMA_TOKEN_BUDGET: usize = 800;
const COMPACT_TOOL_DESCRIPTION_CHAR_LIMIT: usize = 240;
const COMPACT_SCHEMA_DESCRIPTION_CHAR_LIMIT: usize = 120;

pub(super) fn apply_tool_surface_budget(
    catalog: &mut [Tool],
    surface_budget: ToolSurfaceBudget,
    always_load: &HashSet<String>,
) {
    if !matches!(surface_budget, ToolSurfaceBudget::Compact) {
        return;
    }
    for tool in catalog {
        compact_tool_schema_detail(tool);
        if always_load_matches(always_load, &tool.name) {
            continue;
        }
        if matches!(
            tool.name.as_str(),
            "create_goal"
                | "present"
                | "list_dir"
                | "file_search"
                | "task_shell_wait"
                | "retrieve_tool_result"
        ) {
            tool.defer_loading = Some(true);
        }
    }
}

fn rendered_tool_tokens(tool: &Tool) -> usize {
    serde_json::to_string(tool).map_or(0, |json| {
        crate::compaction::estimate_text_tokens_conservative(&json)
    })
}

fn truncate_description_text(text: &mut String, limit: usize) {
    if text.chars().count() <= limit {
        return;
    }
    if limit == 0 {
        text.clear();
        return;
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    *text = out;
}

fn truncate_schema_descriptions(schema: &mut Value, limit: usize) {
    match schema {
        Value::Object(object) => {
            for (key, value) in object.iter_mut() {
                if key == "description" {
                    if let Value::String(text) = value {
                        truncate_description_text(text, limit);
                    }
                } else {
                    truncate_schema_descriptions(value, limit);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                truncate_schema_descriptions(item, limit);
            }
        }
        _ => {}
    }
}

fn remove_nonessential_schema_keys(schema: &mut Value) {
    match schema {
        Value::Object(object) => {
            for key in ["examples", "example", "$comment", "title", "default"] {
                object.remove(key);
            }
            for value in object.values_mut() {
                remove_nonessential_schema_keys(value);
            }
        }
        Value::Array(items) => {
            for item in items {
                remove_nonessential_schema_keys(item);
            }
        }
        _ => {}
    }
}

fn compact_tool_schema_detail(tool: &mut Tool) {
    if rendered_tool_tokens(tool) <= COMPACT_TOOL_SCHEMA_TOKEN_BUDGET {
        return;
    }
    truncate_description_text(&mut tool.description, COMPACT_TOOL_DESCRIPTION_CHAR_LIMIT);
    truncate_schema_descriptions(
        &mut tool.input_schema,
        COMPACT_SCHEMA_DESCRIPTION_CHAR_LIMIT,
    );
    if rendered_tool_tokens(tool) <= COMPACT_TOOL_SCHEMA_TOKEN_BUDGET {
        return;
    }
    truncate_schema_descriptions(&mut tool.input_schema, 0);
    if rendered_tool_tokens(tool) <= COMPACT_TOOL_SCHEMA_TOKEN_BUDGET {
        return;
    }
    remove_nonessential_schema_keys(&mut tool.input_schema);
}

/// Whether two tool-surface budgets currently produce the same catalog.
///
/// Runs [`apply_tool_surface_budget`] over `catalog` under both budgets and
/// compares the results. `/preview-request` publishes the Standard-vs-Full
/// answer as a derived field so the truthful "these are currently collapsed"
/// disclosure cannot drift from the code: the day the shaper narrows Standard
/// differently from Full, this starts returning `false` on its own.
pub(super) fn surface_budgets_produce_same_catalog(
    catalog: &[Tool],
    always_load: &HashSet<String>,
    left_budget: ToolSurfaceBudget,
    right_budget: ToolSurfaceBudget,
) -> bool {
    let mut left = catalog.to_vec();
    let mut right = catalog.to_vec();
    apply_tool_surface_budget(&mut left, left_budget, always_load);
    apply_tool_surface_budget(&mut right, right_budget, always_load);
    serde_json::to_string(&left).ok() == serde_json::to_string(&right).ok()
}

/// How the harness exposes tool-calling to the model, resolved per turn.
///
/// Mirrors Codex's `ToolMode`: the model's own metadata wins, `[features]`
/// flags override the default, and anything else is [`ToolMode::Direct`].
/// There is no user-facing mode to enter — the catalog shape is the whole
/// mechanism. Code mode exposes the VM with at most one named batch shortcut. (A `CodeModeOnly` restriction needs dispatch enforcement and is a
/// later slice, not a third variant here.)
///
/// KV-cache effect: the inputs are session config (plus future per-model
/// metadata), so the resolved mode is prefix-stable within a session; a flag
/// flip refreshes the prefix under an explicit config-change reason like any
/// other catalog reshape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolMode {
    /// Composition by choice: `execute_tools` is deferred and `tool_search` stays offered.
    Direct,
    /// Composition by default: `execute_tools` is eager alongside direct tools.
    CodeMode,
}

/// Resolve the turn's tool mode: model hint first, `[features] code_mode`
/// second, [`ToolMode::Direct`] otherwise. The engine passes `None` for the
/// hint until per-model metadata is wired.
pub fn requested_tool_mode(model_hint: Option<ToolMode>, features: &Features) -> ToolMode {
    model_hint.unwrap_or_else(|| {
        if features.enabled(Feature::CodeMode) {
            ToolMode::CodeMode
        } else {
            ToolMode::Direct
        }
    })
}

pub fn ensure_advanced_tooling(
    catalog: &mut Vec<Tool>,
    mode: AppMode,
    always_load: &HashSet<String>,
    tool_mode: ToolMode,
) {
    let had_cache_control = catalog.iter().any(|tool| tool.cache_control.is_some());
    // code_execution depends on a locally-installed Python interpreter
    // (python3 / python / py -3). Before v0.8.31, the tool was always
    // advertised and would fail at execution time on Windows where
    // `python3` isn't on PATH — the model treated the tool as reliable
    // once it appeared in the catalog. We now probe at catalog-build
    // time and only advertise when an interpreter resolves. See
    // `codewhale_dependencies::resolve_python_interpreter` for the probe.
    if mode != AppMode::Plan
        && !catalog.iter().any(|t| t.name == CODE_EXECUTION_TOOL_NAME)
        && codewhale_dependencies::host_tool_available(CODE_EXECUTION_TOOL_NAME, || {
            codewhale_dependencies::resolve_python_interpreter().is_some()
        })
    {
        catalog.push(Tool {
            tool_type: Some(CODE_EXECUTION_TOOL_TYPE.to_string()),
            name: CODE_EXECUTION_TOOL_NAME.to_string(),
            description: CODE_EXECUTION_DESCRIPTION.to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "Python source code to execute." },
                    "sandbox_permissions": {
                        "type": "string",
                        "enum": ["workspace-write", "danger-full-access"],
                        "description": "Request a wider policy for this exact execution after a sandbox denial; requires justification and explicit user approval."
                    },
                    "justification": {
                        "type": "string",
                        "description": "Required with sandbox_permissions: why this exact code needs wider access."
                    }
                },
                "required": ["code"]
            }),
            allowed_callers: Some(vec!["direct".to_string()]),
            defer_loading: Some(should_default_defer_tool(
                CODE_EXECUTION_TOOL_NAME,
                always_load,
            )),
            input_examples: None,
            strict: None,
            cache_control: None,
        });
    }

    // execute_tools needs no dependency probe: its Python interpreter is compiled in.
    // Under CodeMode it is eager (including Plan, where every nested call
    // still takes Plan's gates); under Direct it stays deferred.
    if !catalog.iter().any(|t| t.name == EXECUTE_TOOLS_TOOL_NAME) {
        let mut tool = crate::tools::codemode::execute_tools_tool_definition();
        tool.defer_loading = Some(
            tool_mode == ToolMode::Direct && should_default_defer_tool(&tool.name, always_load),
        );
        catalog.push(tool);
    }

    if !catalog.iter().any(|t| t.name == TOOL_SEARCH_NAME) {
        catalog.push(tool_search_tool());
    }
    if !catalog.iter().any(|t| t.name == PRUNE_CONTEXT_NAME) {
        catalog.push(prune_context_tool());
    }
    if had_cache_control {
        crate::tools::registry::apply_tool_cache_breakpoint(catalog);
    }
}

fn prune_context_tool() -> Tool {
    Tool {
        tool_type: None,
        name: PRUNE_CONTEXT_NAME.to_string(),
        description: "Inspect conversation message IDs or offload/remove stale earlier outputs to free context window space before compaction. Applying rewrites history, so the next request loses provider cache reuse after the earliest changed message. Active-turn messages are protected; offloaded messages remain recoverable via retrieve_tool_result.".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["inspect", "apply"],
                    "description": "Use 'inspect' to list message IDs and token sizes, or 'apply' with 'ops' to offload or remove stale earlier messages."
                },
                "ops": {
                    "type": "array",
                    "description": "For apply, group all ops on 1-based inspect IDs in one call per batch. Re-inspect afterward as IDs shift.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "op": {
                                "type": "string",
                                "enum": ["offload", "remove"]
                            },
                            "msg": {
                                "type": "integer",
                                "minimum": 1
                            }
                        },
                        "required": ["op", "msg"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
        allowed_callers: Some(vec!["direct".to_string()]),
        defer_loading: Some(true),
        input_examples: None,
        strict: None,
        cache_control: None,
    }
}

pub fn self_compact_tool() -> Tool {
    Tool {
        tool_type: None,
        name: codewhale_tools::names::SELF_COMPACT_TOOL_NAME.to_string(),
        description: "Compress earlier conversation into a handoff checkpoint at a coherent milestone and optionally attach a short note-to-self for the summarizer. The note is a model handoff intent, not a user instruction, and does not create a separate memory store. Best-effort: the engine's automatic and emergency compaction remain in force. Redundant calls while a compaction is in progress are rejected.".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "note": {
                    "type": "string",
                    "maxLength": 400,
                    "description": "Short note-to-self for the handoff summary; distinct from user instructions."
                }
            },
            "additionalProperties": false
        }),
        allowed_callers: Some(vec!["direct".to_string()]),
        defer_loading: Some(false),
        input_examples: None,
        strict: None,
        cache_control: None,
    }
}

fn tool_search_tool() -> Tool {
    Tool {
        tool_type: Some(TOOL_SEARCH_TYPE.to_string()),
        name: TOOL_SEARCH_NAME.to_string(),
        description: "Search deferred tool definitions, including tools from connected MCP servers, and return matching references; matches load into your next step. Calling a deferred tool by name also loads it.".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Search query for tool discovery." },
                "match": {
                    "type": "string",
                    "enum": ["bm25", "regex"],
                    "default": "bm25",
                    "description": "Matching algorithm: bm25 for natural-language matching, regex for a regular expression over tool names/descriptions/schema."
                },
                "max_results": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": TOOL_SEARCH_MAX_RESULTS_LIMIT,
                    "default": TOOL_SEARCH_DEFAULT_MAX_RESULTS,
                    "description": "Maximum number of matching tool references to return."
                }
            },
            "required": ["query"]
        }),
        allowed_callers: Some(vec!["direct".to_string()]),
        defer_loading: Some(false),
        input_examples: None,
        strict: None,
        cache_control: None,
    }
}

pub(super) fn settle_discovery_surface(
    catalog: &mut Vec<Tool>,
    restore_tool_search: bool,
    had_cache_control: bool,
) {
    if composition_eager(catalog) {
        catalog.retain(|tool| !is_tool_search_tool(&tool.name));
    } else if restore_tool_search && !catalog.iter().any(|tool| tool.name == TOOL_SEARCH_NAME) {
        catalog.push(tool_search_tool());
    }
    if had_cache_control {
        crate::tools::registry::apply_tool_cache_breakpoint(catalog);
    }
}

pub(super) fn unique_named_batch(catalog: &[Tool]) -> Option<usize> {
    let mut batches = catalog.iter().enumerate().filter(|(_, tool)| {
        crate::mcp::McpPool::is_mcp_tool(&tool.name)
            && crate::mcp::named_batch_members(&tool.input_schema).is_some()
    });
    let (index, tool) = batches.next()?;
    (batches.next().is_none()
        && tool.name.len() <= 128
        && program_target(catalog, &crate::mcp::names::program_name(&tool.name)).is_ok()
        && tool
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && tool.description.len() <= 2048
        && tool.input_schema.to_string().len() + tool.description.len() <= 8192)
        .then_some(index)
}

pub(super) fn composition_eager(catalog: &[Tool]) -> bool {
    catalog
        .iter()
        .any(|t| t.name == EXECUTE_TOOLS_TOOL_NAME && !t.defer_loading.unwrap_or(false))
}

pub(super) fn configure_composition_entry(
    catalog: &mut [Tool],
    name: Option<&str>,
    members: &[String],
) -> bool {
    if !composition_eager(catalog) {
        return false;
    }
    let mut definition = crate::tools::codemode::execute_tools_tool_definition();
    if !members.is_empty()
        && let Some(batch) = catalog.iter().find(|tool| Some(tool.name.as_str()) == name)
        && let Some((field, _)) = crate::mcp::named_batch_members(&batch.input_schema)
        && program_target(catalog, &crate::mcp::names::program_name(&batch.name)).is_ok()
    {
        let deferred = batch.defer_loading.unwrap_or(false);
        let bounds = &batch.input_schema["properties"][field];
        let batch_label = crate::mcp::names::program_name(&batch.name);
        let (arguments_description, batch_description) = if deferred {
            (
                format!(
                    "Step arguments follow `{}`; inspect its schema with tools.describe before the first batch.",
                    batch_label
                ),
                format!("Named step batch for `{batch_label}`."),
            )
        } else {
            (
                "Use the named batch schema shown in this request; only these step tools are offered here.".to_string(),
                batch.description.clone(),
            )
        };
        let arguments = json!({"type":"object", "description":arguments_description,
            "required":[field], "properties":{(field):{"type":"array","minItems":bounds["minItems"].as_u64().unwrap_or(1),"maxItems":bounds["maxItems"],
                "items":{"type":"object","required":["tool"],"properties":{"arguments":{"type":"object"},
                    "tool":{"type":"string","enum":members}}}}}});
        definition.description.push_str(" For a known sequence, pass batch instead of code. It runs that server's named steps in one gated call and returns a bounded result. Group known steps, including setup and their verification, in one batch. Use code if later actions depend on reading an intermediate result.");
        definition.input_schema["properties"]["batch"] = json!({
            "type":"object", "description":batch_description,
            "required":["tool","arguments"], "additionalProperties":false,
            "properties":{
                "tool":{"type":"string","enum":[batch_label]},
                "arguments": arguments
            }
        });
        definition
            .input_schema
            .as_object_mut()
            .expect("object schema")
            .remove("required");
        definition.input_schema["oneOf"] = json!([{"required":["code"]},{"required":["batch"]}]);
    }
    if let Some(tool) = catalog
        .iter_mut()
        .find(|t| t.name == EXECUTE_TOOLS_TOOL_NAME)
    {
        let mut changed = false;
        if tool.description != definition.description {
            tool.description = definition.description;
            changed = true;
        }
        if tool.input_schema != definition.input_schema {
            tool.input_schema = definition.input_schema;
            changed = true;
        }
        changed
    } else {
        false
    }
}

pub(super) fn offered_batch(catalog: &[Tool]) -> Option<&Value> {
    catalog
        .iter()
        .find(|tool| tool.name == EXECUTE_TOOLS_TOOL_NAME)?
        .input_schema
        .pointer("/properties/batch/properties")
}

pub(super) fn offered_batch_allows(catalog: &[Tool], name: &str, input: &Value) -> bool {
    let Some(schema) = offered_batch(catalog).filter(|schema| {
        schema
            .pointer("/tool/enum/0")
            .and_then(Value::as_str)
            .and_then(|label| program_target(catalog, label).ok())
            .is_some_and(|target| target == name)
    }) else {
        return false;
    };
    let Some((field, members)) = schema
        .get("arguments")
        .and_then(crate::mcp::named_batch_members)
    else {
        return false;
    };
    let bounds = &schema["arguments"]["properties"][field];
    let min = bounds["minItems"].as_u64().unwrap_or(1).max(1);
    let max = bounds["maxItems"].as_u64().unwrap_or(0);
    input
        .get(field)
        .and_then(Value::as_array)
        .is_some_and(|steps| {
            (min..=max).contains(&(steps.len() as u64))
                && steps
                    .iter()
                    .all(|step| step.get("tool").is_some_and(|tool| members.contains(tool)))
        })
}

pub fn initial_active_tools(catalog: &[Tool]) -> HashSet<String> {
    let mut active = HashSet::new();
    for tool in catalog {
        if !tool.defer_loading.unwrap_or(false) {
            active.insert(tool.name.clone());
        }
    }
    if active.is_empty()
        && !catalog.is_empty()
        && let Some(first) = catalog.first()
    {
        active.insert(first.name.clone());
    }
    active
}

/// Remove schemas evicted from the conversation cache without hiding tools
/// that the current catalog now exposes eagerly.
///
/// A cached tool can become eager after an explicit `tools_always_load`
/// change or another policy update. Cache revalidation correctly forgets the
/// old deferred entry, but the eager catalog entry must remain active.
pub fn remove_evicted_cache_activations(
    catalog: &[Tool],
    active: &mut HashSet<String>,
    evicted: impl IntoIterator<Item = String>,
) {
    for name in evicted {
        let is_eager_now = catalog
            .iter()
            .any(|tool| tool.name == name && !tool.defer_loading.unwrap_or(false));
        if !is_eager_now {
            active.remove(&name);
        }
    }
}

fn activate_deferred_tools(
    catalog: &[Tool],
    active: &mut HashSet<String>,
    cache: &mut ToolActivationCache,
    names: &[&str],
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
) -> Result<bool, ToolError> {
    let mut to_activate = Vec::new();
    for name in names {
        let is_deferred = catalog
            .iter()
            .any(|tool| tool.name == *name && tool.defer_loading.unwrap_or(false));
        if !is_deferred {
            continue;
        }
        if active.contains(*name) {
            cache.record_use(name);
            continue;
        }
        to_activate.push((*name).to_string());
    }
    if to_activate.is_empty() {
        return Ok(false);
    }
    let active_before = active.clone();
    let delta = cache.activate_measured(catalog, &to_activate, measure)?;
    remove_evicted_cache_activations(catalog, active, delta.evicted.iter().cloned());
    active.extend(delta.admitted.iter().cloned());
    for name in &delta.admitted {
        cache.record_use(name);
    }
    Ok(*active != active_before)
}

pub(crate) fn result_started_background_shell_job(metadata: Option<&Value>) -> bool {
    let Some(metadata) = metadata else {
        return false;
    };
    if metadata.get("backgrounded").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    let running_task = metadata
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|status| status.eq_ignore_ascii_case("running"))
        && metadata
            .get("task_id")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty());
    if running_task {
        return true;
    }
    if metadata
        .get("poll_with")
        .and_then(Value::as_array)
        .is_some_and(|tools| {
            tools
                .iter()
                .any(|tool| tool.as_str() == Some(TASK_SHELL_WAIT_NAME))
        })
    {
        return true;
    }
    metadata
        .get("shell_jobs")
        .and_then(Value::as_array)
        .is_some_and(|jobs| {
            jobs.iter().any(|job| {
                job.get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|status| status.eq_ignore_ascii_case("running"))
            })
        })
}

/// Make result-dependent deferred schemas visible on the next provider step
/// when a tool result publishes retrievable evidence or starts a background
/// shell job.
pub fn activate_result_dependencies(
    catalog: &[Tool],
    active: &mut HashSet<String>,
    cache: &mut ToolActivationCache,
    result: &ToolResult,
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
) -> Result<bool, ToolError> {
    let mut names = Vec::new();
    let needs_retrieval = result
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("evidence_available"))
        .and_then(Value::as_bool)
        == Some(true)
        || super::context::offers_retrieval(result.metadata.as_ref());
    if needs_retrieval {
        names.push(TOOL_RESULT_RETRIEVAL_NAME);
    }
    if result_started_background_shell_job(result.metadata.as_ref()) {
        names.push(TASK_SHELL_WAIT_NAME);
    }
    if names.is_empty() {
        return Ok(false);
    }
    activate_deferred_tools(catalog, active, cache, &names, measure)
}

pub fn activate_goal_followup_tools(
    catalog: &[Tool],
    active: &mut HashSet<String>,
    cache: &mut ToolActivationCache,
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
) -> Result<bool, ToolError> {
    activate_deferred_tools(catalog, active, cache, GOAL_FOLLOWUP_TOOLS, measure)
}

pub fn activate_background_shell_tools(
    catalog: &[Tool],
    active: &mut HashSet<String>,
    cache: &mut ToolActivationCache,
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
) -> Result<bool, ToolError> {
    activate_deferred_tools(catalog, active, cache, &[TASK_SHELL_WAIT_NAME], measure)
}

fn active_tool_list_from_catalog(catalog: &[Tool], active: &HashSet<String>) -> Vec<Tool> {
    // Two-pass for prefix-cache stability (#263). Always-loaded tools come
    // first in their stable catalog order; tools that started life deferred
    // and were activated mid-conversation by ToolSearch get appended at the
    // tail. Otherwise activating a deferred tool shifts every later tool's
    // byte offset and busts the cached prefix from that point onwards.
    let preserve_cache_control = catalog.iter().any(|tool| tool.cache_control.is_some());
    let catalog_len = catalog.len();
    let mut head: Vec<Tool> = Vec::with_capacity(catalog_len);
    let mut tail: Vec<Tool> = Vec::with_capacity(catalog_len);
    for tool in catalog {
        if !active.contains(&tool.name) {
            continue;
        }
        if tool.defer_loading.unwrap_or(false) {
            tail.push(tool.clone());
        } else {
            head.push(tool.clone());
        }
    }
    if preserve_cache_control {
        for tool in &mut tail {
            tool.cache_control = None;
        }
        crate::tools::registry::apply_tool_cache_breakpoint(&mut head);
    }
    head.extend(tail);
    head
}

pub(super) fn active_tools_for_step(catalog: &[Tool], active: &HashSet<String>) -> Vec<Tool> {
    active_tool_list_from_catalog(catalog, active)
}

/// One turn's executable and model-visible tool contract.
///
/// The catalog is also the prompt's only availability taxonomy: stable prompt
/// prose deliberately does not enumerate tool names. Keeping the concrete
/// registry, searchable catalog, initial request subset, and command gates in
/// one value prevents preview, dispatch, and execution from reconstructing
/// different surfaces from mutable engine configuration.
pub(super) struct ToolSurfacePolicy {
    /// Runtime registry that executes native and plugin tools.
    pub(super) registry: crate::tools::ToolRegistry,
    /// Complete turn catalog before applying the current mode, including deferred entries.
    pub(super) catalog: Vec<Tool>,
    /// Names active at the start of the turn.
    pub(super) active_names: HashSet<String>,
    /// Exact initial `tools` field. `None` means no field is sent.
    pub(super) active: Option<Vec<Tool>>,
    pub(super) mode: AppMode,
    pub(super) strict_tool_mode: bool,
    allowed_tools: Option<Vec<String>>,
    disallowed_tools: Option<Vec<String>>,
    holds_bounded_verification: bool,
    pub(super) extension_tool_names: HashSet<String>,
    /// Hard per-turn cap on admitted tool calls (#4415). The turn loop copies
    /// this limit into its own admission counter at turn start; `None` means
    /// unlimited (the default), which keeps the admission gate inert.
    pub(super) max_tool_calls: Option<u32>,
}

impl ToolSurfacePolicy {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        registry: crate::tools::ToolRegistry,
        tools: Option<Vec<Tool>>,
        mode: AppMode,
        always_load: &HashSet<String>,
        strict_tool_mode: bool,
        allowed_tools: Option<Vec<String>>,
        disallowed_tools: Option<Vec<String>>,
        max_tool_calls: Option<u32>,
        tool_mode: ToolMode,
    ) -> Self {
        let holds_bounded_verification = holds_bounded_verification(registry.context());
        let mut catalog = tools.unwrap_or_default();
        if !registry
            .context()
            .lsp_manager
            .as_ref()
            .is_some_and(|manager| manager.config().enabled)
        {
            catalog.retain(|tool| tool.name != "lsp");
        }
        if !catalog.is_empty() {
            ensure_advanced_tooling(&mut catalog, mode, always_load, tool_mode);
        }
        if registry.context().tool_authority.is_some() {
            catalog.retain(|tool| tool.name != EXECUTE_TOOLS_TOOL_NAME);
        }
        let had_cache_control = catalog.iter().any(|tool| tool.cache_control.is_some());

        // Synthetic tools are injected before narrowing. Doing this after the
        // retain would re-advertise tool_search/code execution despite an
        // explicit command gate.
        catalog.retain(|tool| {
            !tool_denied(disallowed_tools.as_deref(), &tool.name)
                && (tool_allowed(allowed_tools.as_deref(), &tool.name)
                    || retrieval_available_beside_an_allowlist(
                        allowed_tools.as_deref(),
                        disallowed_tools.as_deref(),
                        &tool.name,
                    ))
        });
        for tool in &mut catalog {
            if let Some(actions) = tool
                .input_schema
                .pointer_mut("/properties/action/enum")
                .and_then(Value::as_array_mut)
            {
                actions.retain(|action| {
                    !tool_call_denied_for(
                        disallowed_tools.as_deref(),
                        &tool.name,
                        &json!({"action": action}),
                        holds_bounded_verification,
                    )
                });
            }
        }
        catalog.retain(|tool| {
            tool.input_schema
                .pointer("/properties/action/enum")
                .and_then(Value::as_array)
                .is_none_or(|actions| !actions.is_empty())
        });
        if let Some(allowed) = allowed_tools.as_deref() {
            let mut exact = HashSet::new();
            extend_always_load_from_exact_rules(&mut exact, allowed);
            if !exact.is_empty() {
                for tool in &mut catalog {
                    if always_load_matches(&exact, &tool.name) {
                        tool.defer_loading = Some(false);
                    }
                }
            }
        }
        let implicit_retrieval =
            !tool_allowed(allowed_tools.as_deref(), TOOL_RESULT_RETRIEVAL_NAME);
        if implicit_retrieval
            && let Some(tool) = catalog
                .iter_mut()
                .find(|tool| tool.name == TOOL_RESULT_RETRIEVAL_NAME)
        {
            tool.defer_loading = Some(true);
        }
        settle_discovery_surface(&mut catalog, false, had_cache_control);
        let mut active_names = initial_active_tools(&catalog);
        if implicit_retrieval && active_names.remove(TOOL_RESULT_RETRIEVAL_NAME) {
            if let Some(first) = catalog
                .iter()
                .find(|tool| tool.name != TOOL_RESULT_RETRIEVAL_NAME)
            {
                active_names.insert(first.name.clone());
            } else {
                catalog.clear();
            }
        }
        let active = active_tools_for_request(
            &mode_visible_catalog(&catalog, mode),
            &active_names,
            strict_tool_mode,
        );

        Self {
            registry,
            catalog,
            active_names,
            active,
            mode,
            strict_tool_mode,
            allowed_tools,
            disallowed_tools,
            holds_bounded_verification,
            extension_tool_names: HashSet::new(),
            max_tool_calls,
        }
    }

    pub(super) fn restore_cached_names(
        &self,
        active: &mut HashSet<String>,
        cache: &ToolActivationCache,
    ) {
        active.extend(
            cache
                .names()
                .filter(|name| tool_allowed(self.allowed_tools.as_deref(), name))
                .map(str::to_owned),
        );
    }

    pub(super) fn with_extension_tool_names(mut self, names: HashSet<String>) -> Self {
        self.extension_tool_names = names;
        self
    }

    pub(super) fn allows_tool(&self, name: &str) -> bool {
        !self.denies_tool(name) && self.passes_allow_list(name)
    }

    pub(super) fn passes_allow_list(&self, name: &str) -> bool {
        tool_allowed(self.allowed_tools.as_deref(), name)
            || retrieval_available_beside_an_allowlist(
                self.allowed_tools.as_deref(),
                self.disallowed_tools.as_deref(),
                name,
            )
    }

    /// A configured-server handshake may only serve this captured turn's
    /// MCP namespace. Do not replace the command-scoped ceiling with config.
    pub(super) fn mcp_discovery_filter(&self) -> impl Fn(&str) -> bool + Send + 'static + use<> {
        let denied = self.disallowed_tools.clone().unwrap_or_default();
        let allowed = self.allowed_tools.as_ref().map(|rules| {
            rules
                .iter()
                .map(|rule| rule.to_ascii_lowercase())
                .collect::<Vec<_>>()
        });
        move |server| {
            !crate::mcp::McpPool::server_denied_by(&denied, server)
                && allowed
                    .as_ref()
                    .is_none_or(|rules| crate::mcp::tool_selection_covers_server(rules, server))
        }
    }

    pub(super) fn denies_tool(&self, name: &str) -> bool {
        tool_denied(self.disallowed_tools.as_deref(), name)
    }

    pub(super) fn denies_call(&self, name: &str, input: &Value) -> bool {
        tool_call_denied_for(
            self.disallowed_tools.as_deref(),
            name,
            input,
            self.holds_bounded_verification,
        )
    }
}

pub(super) fn tool_allowed(allowed_tools: Option<&[String]>, tool_name: &str) -> bool {
    let Some(allowed_tools) = allowed_tools else {
        return true;
    };
    tool_matches_any_rule(allowed_tools, tool_name)
}

/// Retrieval stays off the initial `tools` field but must survive an allow-list
/// narrowing, or a result that names a saved copy advertises a route the turn
/// cannot call.
///
/// This is deliberately not a branch inside [`tool_allowed`]: that answer is
/// "does this name match the allow-list", and an empty allow-list means no
/// tools, which `exec` relies on. Keeping the tool in the catalog lets
/// [`activate_result_dependencies`] admit it later, only after a result really
/// publishes retrievable evidence, and an explicit deny still removes it.
fn retrieval_available_beside_an_allowlist(
    allowed_tools: Option<&[String]>,
    disallowed_tools: Option<&[String]>,
    tool_name: &str,
) -> bool {
    tool_name == TOOL_RESULT_RETRIEVAL_NAME
        && disallowed_tools.is_none_or(|rules| !tool_denied(Some(rules), tool_name))
        && allowed_tools.is_some_and(|rules| !rules.is_empty())
}

/// Whether an explicit tool allowlist is provably limited to the native file
/// and shell primitives. Unknown names and wildcards remain conservative
/// because a configured MCP server may own them.
pub fn allowlist_is_native_file_and_shell_only(allowed_tools: Option<&[String]>) -> bool {
    let Some(rules) = allowed_tools else {
        return false;
    };
    const NATIVE_NAMES: &[&str] = &[
        "bash",
        "exec_shell",
        "read",
        "read_file",
        "write",
        "write_file",
        "edit",
        "edit_file",
        "file",
    ];
    rules.iter().all(|rule| {
        let rule = rule.trim();
        !rule.is_empty()
            && !rule.ends_with('*')
            && NATIVE_NAMES.contains(&rule.to_ascii_lowercase().as_str())
    })
}

pub(super) fn mode_visible_catalog(
    catalog: &[Tool],
    mode: AppMode,
) -> std::borrow::Cow<'_, [Tool]> {
    if mode != AppMode::Plan {
        return std::borrow::Cow::Borrowed(catalog);
    }
    let visible: Vec<_> = catalog
        .iter()
        .filter(|tool| {
            !is_shell_tool_name(&tool.name)
                && !super::turn_loop::mode_blocks_command_execution(mode, &tool.name)
        })
        .cloned()
        .collect();
    std::borrow::Cow::Owned(visible)
}

/// The `tools` field of one outbound request, from a catalog and the set of
/// currently-active tool names.
///
/// Shared by [`ToolSurfacePolicy`] and the per-step rebuild inside the turn
/// loop, so activating a deferred tool mid-turn goes through one code path.
pub fn active_tools_for_request(
    catalog: &[Tool],
    active: &HashSet<String>,
    strict_tool_mode: bool,
) -> Option<Vec<Tool>> {
    if catalog.is_empty() {
        return None;
    }
    let mut tools = active_tools_for_step(catalog, active);
    if strict_tool_mode {
        prepare_tools_for_strict_mode(&mut tools);
    }
    Some(tools)
}

pub fn default_tool_choice(strict_tool_mode: bool) -> Value {
    if strict_tool_mode {
        json!("required")
    } else {
        json!({"type": "auto"})
    }
}

const DEFERRED_TOOL_BASELINE_CACHE_ENTRIES: usize = 4;
type DeferredToolBaselineEntry = (String, Option<crate::llm_client::ToolWireMeasurement>);
static DEFERRED_TOOL_BASELINES: std::sync::OnceLock<
    std::sync::Mutex<Vec<DeferredToolBaselineEntry>>,
> = std::sync::OnceLock::new();

pub fn measure_deferred_tools(
    client: &dyn crate::core::model_client::ModelClient,
    model: &str,
    reasoning_effort: Option<&str>,
    strict_tool_mode: bool,
    catalog: &[Tool],
    names: &[String],
) -> Result<crate::core::session::ToolActivationMeasurement, ToolError> {
    let eager = catalog
        .iter()
        .filter(|tool| !tool.defer_loading.unwrap_or(false))
        .map(|tool| tool.name.clone())
        .collect::<HashSet<_>>();
    let server_tool_error = || {
        ToolError::not_available(
            "Unable to measure the provider tool surface; toolbox admission was not changed",
        )
    };
    let prepare = |active: &HashSet<String>| {
        let tools = active_tools_for_request(catalog, active, strict_tool_mode);
        let tool_choice = tools
            .as_ref()
            .map(|_| default_tool_choice(strict_tool_mode));
        codewhale_core::request::prepare_primary_turn_request(
            codewhale_core::request::PrimaryTurnRequest {
                model: model.to_string(),
                messages: Vec::new(),
                max_tokens: client.effective_max_output_tokens(model),
                system: None,
                tools,
                tool_choice,
                reasoning_effort: reasoning_effort.map(str::to_string),
            },
        )
    };
    let baseline_tools = active_tools_for_request(catalog, &eager, strict_tool_mode);
    let baseline_digest = codewhale_runtime::hashing::sha256_hex(
        serde_json::to_vec(&baseline_tools).unwrap_or_default(),
    );
    let baseline_key = format!(
        "{:p}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        client as *const dyn crate::core::model_client::ModelClient as *const (),
        client.provider_name(),
        client.billing_base_url().unwrap_or(""),
        client.effective_max_output_tokens(model),
        model,
        reasoning_effort.unwrap_or(""),
        strict_tool_mode,
        baseline_digest
    );
    let baseline = {
        let cache = DEFERRED_TOOL_BASELINES.get_or_init(Default::default);
        let cached = cache.lock().ok().and_then(|entries| {
            entries
                .iter()
                .find(|(key, _)| key == &baseline_key)
                .map(|(_, value)| value.clone())
        });
        match cached {
            Some(measured) => measured,
            None => {
                let measured = client
                    .measure_outbound_tools(prepare(&eager))
                    .map_err(|_| server_tool_error())?;
                if let Ok(mut entries) = cache.lock() {
                    if entries.len() >= DEFERRED_TOOL_BASELINE_CACHE_ENTRIES {
                        entries.remove(0);
                    }
                    entries.push((baseline_key, measured.clone()));
                }
                measured
            }
        }
    };
    let mut active = eager;
    active.extend(names.iter().cloned());
    let measured = client
        .measure_outbound_tools(prepare(&active))
        .map_err(|_| server_tool_error())?;
    Ok(crate::core::session::ToolActivationMeasurement {
        schema_bytes: baseline
            .as_ref()
            .zip(measured.as_ref())
            .map(|(base, all)| all.tool_schema_bytes.saturating_sub(base.tool_schema_bytes)),
        unavailable: measured.map_or_else(Vec::new, |wire| {
            names
                .iter()
                .filter(|name| {
                    wire.omitted_tool_names.iter().any(|omitted| {
                        omitted == *name
                            || crate::client::wire::from_api_tool_name(omitted) == **name
                    })
                })
                .cloned()
                .collect()
        }),
    })
}

/// Reusable scratch for one `tool_search` catalog scan.
///
/// Each deferred tool needs a lowercased `name\ndescription\ninput_schema` blob
/// that is compared once and dropped. Building it with `format!` also copied all
/// three pieces a second time into the concatenation, and the bm25 scorer then
/// re-lowered `tool.name` once per query term for a value that does not vary
/// across terms. Reusing one set of buffers across the scan removes the
/// concatenation copy and the per-term lowering, and keeps the buffers' capacity
/// instead of reallocating per tool (#6213 T5).
///
/// This is the same precomputed-index idiom `CachedFallback` already uses for
/// the static core-action fallbacks in this file; it is not a new pattern.
///
/// Lowercasing deliberately stays `str::to_lowercase`, matching the original
/// exactly. A per-`char` fold would allocate less but is not the same function —
/// it differs on Greek final sigma — and this path runs a handful of times per
/// turn beside a multi-second provider call, so it is not worth a semantic
/// change.
#[derive(Default)]
struct ToolSearchScratch {
    /// `tool.name`, lowercased. Loop-invariant across query terms, so the bm25
    /// scorer reads this instead of re-lowering the name once per term.
    name_lower: String,
    name_tokens: Vec<String>,
    /// Compact JSON of `tool.input_schema`, before lowercasing.
    schema_json: String,
    /// The match target: `name\ndescription\nschema`, all lowercased.
    hay: String,
    hay_tokens: HashSet<String>,
}

impl ToolSearchScratch {
    fn load(&mut self, tool: &Tool) {
        self.name_lower.clear();
        self.name_lower.push_str(&tool.name.to_lowercase());
        self.name_tokens = split_identifier_tokens(&tool.name);
        self.load_hay(tool);

        self.hay_tokens.clear();
        self.hay_tokens.extend(self.name_tokens.iter().cloned());
        self.hay_tokens
            .extend(split_identifier_tokens(&tool.description));
        self.hay_tokens
            .extend(split_identifier_tokens(&self.schema_json));
    }

    fn load_hay(&mut self, tool: &Tool) {
        use std::fmt::Write as _;

        self.schema_json.clear();
        // `Value`'s `Display` is what `to_string()` calls, so this is the same
        // text without materializing an owned copy first. Infallible for a
        // `String` sink; a formatting error could only shorten the schema,
        // which weakens matching and never breaks correctness.
        let _ = write!(self.schema_json, "{}", tool.input_schema);

        self.hay.clear();
        self.hay.push_str(&self.name_lower);
        self.hay.push('\n');
        self.hay.push_str(&tool.description.to_lowercase());
        self.hay.push('\n');
        self.hay.push_str(&self.schema_json.to_lowercase());
    }
}

pub(crate) fn split_identifier_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut start: Option<usize> = None;
    let flush = |slice: &[char], out: &mut Vec<String>| {
        if slice.is_empty() {
            return;
        }
        let token: String = slice.iter().collect::<String>().to_lowercase();
        if !token.is_empty() {
            out.push(token);
        }
    };
    for i in 0..chars.len() {
        let ch = chars[i];
        if !ch.is_alphanumeric() {
            if let Some(s) = start.take() {
                flush(&chars[s..i], &mut tokens);
            }
            continue;
        }
        if let Some(s) = start {
            let prev = chars[i - 1];
            let next = chars.get(i + 1).copied();
            let camel_boundary = (prev.is_lowercase() && ch.is_uppercase())
                || (prev.is_uppercase()
                    && ch.is_uppercase()
                    && next.is_some_and(char::is_lowercase))
                || (prev.is_ascii_digit() && ch.is_alphabetic())
                || (prev.is_alphabetic() && ch.is_ascii_digit());
            if camel_boundary {
                flush(&chars[s..i], &mut tokens);
                start = Some(i);
            }
        } else {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        flush(&chars[s..], &mut tokens);
    }
    tokens
}

fn token_matches(token: &str, term: &str) -> bool {
    token == term
        || (term.len() >= 3 && token.strip_suffix('s') == Some(term))
        || (token.len() >= 3 && term.strip_suffix('s') == Some(token))
}

fn compile_tool_search_regex(query: &str) -> Result<regex::Regex, ToolError> {
    compile_user_regex_case_insensitive(query)
        .map_err(|err| ToolError::invalid_input(format!("Invalid regex query: {err}")))
}

fn catalog_contains_tool(catalog: &[Tool], name: &str) -> bool {
    catalog.iter().any(|tool| tool.name == name)
}

fn unavailable_core_action_tools_with_regex(
    catalog: &[Tool],
    query: &str,
    max_results: usize,
) -> Result<Vec<CoreActionToolFallback>, ToolError> {
    if max_results == 0 {
        return Ok(Vec::new());
    }
    let regex = compile_tool_search_regex(query)?;
    Ok(cached_fallbacks()
        .iter()
        .filter(|cf| !catalog_contains_tool(catalog, cf.fallback.name))
        .filter(|cf| regex.is_match(&cf.name_lower) || regex.is_match(&cf.haystack))
        .take(max_results)
        .map(|cf| cf.fallback)
        .collect())
}

fn unavailable_core_action_tools_with_bm25_like(
    catalog: &[Tool],
    query: &str,
    max_results: usize,
) -> Vec<CoreActionToolFallback> {
    if max_results == 0 {
        return Vec::new();
    }
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|term| term.trim().to_lowercase())
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }

    let mut scored: Vec<(i64, CoreActionToolFallback)> = Vec::new();
    for cf in cached_fallbacks() {
        if catalog_contains_tool(catalog, cf.fallback.name) {
            continue;
        }
        let hay = &cf.haystack;
        let name = &cf.name_lower;
        let mut score = 0i64;
        for term in &terms {
            if hay.contains(term) {
                score += 1;
            }
            if name.contains(term) {
                score += 2;
            }
        }
        if score > 0 {
            scored.push((score, cf.fallback));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(b.1.name)));
    scored
        .into_iter()
        .take(max_results)
        .map(|(_, fallback)| fallback)
        .collect()
}

fn is_eager_wire_tool(
    tool: &Tool,
    active_tools: &HashSet<String>,
    cache: Option<&ToolActivationCache>,
) -> bool {
    !tool.defer_loading.unwrap_or(false)
        || (active_tools.contains(&tool.name)
            && cache.is_some_and(|cache| !cache.names().any(|cached| cached == tool.name)))
}

fn discover_tools_with_regex(
    catalog: &[Tool],
    query: &str,
    max_results: usize,
    active_tools: &HashSet<String>,
    cache: Option<&ToolActivationCache>,
) -> Result<Vec<String>, ToolError> {
    discover_tools_with_regex_in(
        catalog
            .iter()
            .filter(|tool| !is_eager_wire_tool(tool, active_tools, cache)),
        query,
        max_results,
    )
}

fn discover_tools_with_regex_in<'a>(
    tools: impl Iterator<Item = &'a Tool>,
    query: &str,
    max_results: usize,
) -> Result<Vec<String>, ToolError> {
    let regex = compile_tool_search_regex(query)?;

    let mut matches = Vec::new();
    let mut scratch = ToolSearchScratch::default();
    for tool in tools {
        scratch.name_lower.clear();
        scratch.name_lower.push_str(&tool.name.to_lowercase());
        if regex.is_match(&scratch.name_lower)
            || crate::mcp::names::provider_alias(&tool.name)
                .is_some_and(|name| regex.is_match(&name.to_lowercase()))
            || {
                scratch.load_hay(tool);
                regex.is_match(&scratch.hay)
            }
        {
            matches.push(tool.name.clone());
        }
        if matches.len() >= max_results {
            break;
        }
    }
    Ok(matches)
}

const TOOL_SEARCH_SYNONYM_GROUPS: &[(&[&str], &[&str])] = &[
    (
        &["session", "history", "archive", "recall"],
        &["session", "context_archive_search"],
    ),
    (&["patch", "hunk", "diff"], &["apply_patch"]),
    (&["review", "audit", "critique"], &["review"]),
    (
        &["schedule", "scheduled", "cron", "recurring", "automation"],
        &["cron", "automation"],
    ),
    (&["github", "issues", "pull", "pr"], &["github"]),
    (
        &[
            "pdf",
            "image",
            "images",
            "screenshot",
            "screenshots",
            "photo",
            "picture",
            "audio",
            "video",
            "media",
        ],
        &["read", "read_media", "media"],
    ),
    (
        &[
            "git", "diff", "commit", "branch", "blame", "status", "stash", "merge", "log",
        ],
        &["git"],
    ),
    (
        &[
            "test", "tests", "lint", "check", "build", "verify", "verifier", "cargo", "pytest",
        ],
        &["run", "verify"],
    ),
    (
        &[
            "shell",
            "pty",
            "terminal",
            "tty",
            "bg",
            "background",
            "interactive",
            "process",
        ],
        &[
            "bash",
            "terminal_run",
            "terminal_wait",
            "terminal_send",
            "terminal_cancel",
            "task_shell_wait",
        ],
    ),
    (
        &[
            "subagent", "delegate", "worker", "spawn", "child", "parallel",
        ],
        &["agent", "workflow"],
    ),
    (
        &["memory", "note", "notes", "remember", "recall", "save"],
        &["remember", "memory_search"],
    ),
    (
        &[
            "web", "url", "http", "https", "fetch", "browse", "internet", "search",
        ],
        &["web"],
    ),
    (
        &[
            "lsp",
            "definition",
            "defined",
            "references",
            "diagnostics",
            "symbol",
            "symbols",
            "hover",
            "typecheck",
        ],
        &["lsp"],
    ),
    (&["yesterday"], &["session_search"]),
    (
        &["todo", "checklist", "plan", "task", "tasks"],
        &["todo_write", "tasks"],
    ),
];

fn expand_bm25_synonyms(terms: &[String]) -> Vec<&'static str> {
    let mut expanded = Vec::new();
    for term in terms {
        let normalized = term.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '.');
        if normalized.is_empty() {
            continue;
        }
        for (triggers, targets) in TOOL_SEARCH_SYNONYM_GROUPS {
            if triggers.contains(&normalized) {
                for target in *targets {
                    if !terms.iter().any(|existing| existing == target)
                        && !expanded.contains(target)
                    {
                        expanded.push(*target);
                    }
                }
            }
        }
    }
    expanded
}

fn name_has_token(name_lower: &str, token: &str) -> bool {
    name_lower
        .split(['_', '-', '.', '/', ':'])
        .any(|part| part == token)
}

fn collect_query_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for raw in query.split_whitespace() {
        let lower = raw.trim().to_lowercase();
        if !lower.is_empty() && !terms.contains(&lower) {
            terms.push(lower);
        }
        for tok in split_identifier_tokens(raw) {
            if !terms.contains(&tok) {
                terms.push(tok);
            }
        }
    }
    terms
}

fn discover_tools_with_bm25_like_in<'a>(
    tools: impl Iterator<Item = &'a Tool>,
    query: &str,
    max_results: usize,
) -> Vec<String> {
    let terms = collect_query_terms(query);
    if terms.is_empty() {
        return Vec::new();
    }

    let synonym_targets = expand_bm25_synonyms(&terms);
    let mut scored: Vec<(i64, String)> = Vec::new();
    let mut scratch = ToolSearchScratch::default();
    for tool in tools {
        scratch.load(tool);
        let body_weight = if crate::mcp::McpPool::is_mcp_tool(&tool.name) {
            3
        } else {
            10
        };
        let mut score = 0i64;
        for term in &terms {
            // Loop-invariant: lowered once by `load`, not once per term.
            if scratch.name_lower == *term {
                score += 40;
            } else if scratch
                .name_tokens
                .iter()
                .any(|tok| token_matches(tok, term))
            {
                score += 25;
            } else if term.len() >= 3 && scratch.name_lower.contains(term) {
                score += 12;
            }
            if scratch
                .hay_tokens
                .iter()
                .any(|tok| token_matches(tok, term))
            {
                score += body_weight;
            } else if term.len() >= 3 && scratch.hay.contains(term) {
                score += (body_weight / 2).max(1);
            }
        }
        for target in &synonym_targets {
            if scratch.name_lower == *target {
                score += 12;
            } else if scratch
                .name_tokens
                .iter()
                .any(|tok| token_matches(tok, target))
                || name_has_token(&scratch.name_lower, target)
            {
                score += 5;
            }
        }
        if score > 0 {
            scored.push((score, tool.name.clone()));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let floor = scored.first().map_or(0, |(top, _)| top / 4);
    scored
        .into_iter()
        .take_while(|(score, _)| *score >= floor)
        .take(max_results)
        .map(|(_, name)| name)
        .collect()
}

fn manual_computer_server(name: &str) -> bool {
    ["mcp_cu_", "mcp_computer_use_", "mcp_computer-use_"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn discover_tools_with_bm25_like(
    catalog: &[Tool],
    query: &str,
    max_results: usize,
    active_tools: &HashSet<String>,
    cache: Option<&ToolActivationCache>,
) -> Vec<String> {
    let mut available = catalog
        .iter()
        .filter(|tool| !is_eager_wire_tool(tool, active_tools, cache));
    if let Some(exact) =
        crate::mcp::names::resolve_provider_alias(&query.trim().to_ascii_lowercase())
    {
        return available
            .any(|tool| tool.name == exact)
            .then_some(exact)
            .into_iter()
            .collect();
    }
    if crate::mcp::names::computer_use_query(query) {
        let mut results = available
            .clone()
            .filter_map(|tool| {
                let op = crate::mcp::computer_use_operation(&tool.name)?;
                Some((crate::mcp::names::computer_use_rank(op), tool.name.as_str()))
            })
            .collect::<Vec<_>>();
        if results.is_empty() {
            return discover_tools_with_bm25_like_in(
                available.filter(|tool| manual_computer_server(&tool.name)),
                query,
                max_results,
            );
        }
        results.sort_unstable();
        return results
            .into_iter()
            .take(max_results)
            .map(|(_, name)| name.to_owned())
            .collect();
    }
    discover_tools_with_bm25_like_in(available, query, max_results)
}

pub(crate) fn suggest_tools_for_codemode(
    catalog: &[Tool],
    requested: &str,
    limit: usize,
) -> Vec<String> {
    const GENERIC_TOKENS: &[&str] = &[
        "a", "an", "and", "for", "get", "in", "is", "mcp", "not", "of", "on", "or", "run", "set",
        "the", "to", "tool", "tools", "use",
    ];
    let trimmed = requested.trim();
    let requested_lower = trimmed.to_ascii_lowercase();
    if requested_lower.is_empty() || limit == 0 {
        return Vec::new();
    }
    let query_tokens = split_identifier_tokens(trimmed);
    let informative_tokens: Vec<&String> = query_tokens
        .iter()
        .filter(|tok| !GENERIC_TOKENS.contains(&tok.as_str()))
        .collect();
    let only_generic = informative_tokens.is_empty();
    let active_tokens: Vec<&String> = if only_generic {
        query_tokens.iter().collect()
    } else {
        informative_tokens
    };
    let mut scored: Vec<(i64, usize, String)> = Vec::new();
    for tool in catalog {
        if !discoverable_in_program(tool) {
            continue;
        }
        let candidate = tool.name.to_ascii_lowercase();
        let candidate_tokens = split_identifier_tokens(&tool.name);
        let mut overlap = 0i64;
        let mut matched_tokens = 0usize;
        for q in &active_tokens {
            if candidate_tokens.iter().any(|tok| token_matches(tok, q)) {
                overlap += 20;
                matched_tokens += 1;
            } else if q.len() >= 4 && candidate.contains(q.as_str()) {
                overlap += 8;
                matched_tokens += 1;
            }
        }
        let min_substr = requested_lower.len() >= 3 && candidate.len() >= 3;
        let prefix_match = min_substr
            && (candidate.starts_with(&requested_lower) || requested_lower.starts_with(&candidate));
        let contains_match = min_substr
            && (candidate.contains(&requested_lower) || requested_lower.contains(&candidate));
        let distance = codewhale_config::suggest::edit_distance(&candidate, &requested_lower);
        let max_len = requested_lower.len().max(candidate.len());
        let close_typo = distance <= 3 && distance.saturating_mul(2) <= max_len;
        let enough_token_overlap = if only_generic {
            matched_tokens >= 2 && matched_tokens == active_tokens.len()
        } else {
            matched_tokens > 0
                && (active_tokens.len() <= 1
                    || matched_tokens >= 2
                    || matched_tokens.saturating_mul(2) >= active_tokens.len())
        };
        if !enough_token_overlap && !prefix_match && !contains_match && !close_typo {
            continue;
        }
        let mut score = overlap;
        if prefix_match {
            score += 25;
        }
        if contains_match {
            score += 15;
        }
        if close_typo {
            score += (4 - distance as i64) * 5;
        }
        scored.push((score, distance, tool.name.clone()));
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    scored.dedup_by(|a, b| a.2 == b.2);
    if let Some(&(top_score, _, _)) = scored.first()
        && top_score >= 40
    {
        scored.retain(|(score, _, _)| score.saturating_mul(2) > top_score);
    }
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, name)| name)
        .collect()
}

fn suggest_tool_names(catalog: &[Tool], requested: &str, limit: usize) -> Vec<String> {
    let requested = requested.trim();
    if requested.is_empty() || limit == 0 || catalog.iter().any(|tool| tool.name == requested) {
        return Vec::new();
    }
    fn spelling(name: &str) -> impl Iterator<Item = u8> + '_ {
        name.bytes()
            .filter(|byte| !matches!(*byte, b'_' | b'-' | b' '))
            .map(|byte| byte.to_ascii_lowercase())
    }
    if spelling(requested).next().is_none() {
        return Vec::new();
    }
    let requested = requested.to_ascii_lowercase();
    let mut variants = catalog
        .iter()
        .filter(|tool| spelling(&tool.name).eq(spelling(&requested)))
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    if !variants.is_empty() {
        variants.sort_unstable();
        variants.dedup();
        variants.truncate(limit);
        return variants;
    }

    let mut candidates: Vec<(u8, usize, String)> = Vec::new();
    for tool in catalog {
        let candidate = tool.name.to_ascii_lowercase();
        let prefix_match = candidate.starts_with(&requested) || requested.starts_with(&candidate);
        let contains_match = candidate.contains(&requested) || requested.contains(&candidate);
        let distance = codewhale_config::suggest::edit_distance(&candidate, &requested);
        let close_typo = distance <= 3;

        if !(prefix_match || contains_match || close_typo) {
            continue;
        }

        let rank = if prefix_match {
            0
        } else if contains_match {
            1
        } else {
            2
        };
        candidates.push((rank, distance, tool.name.clone()));
    }

    candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    candidates.dedup_by(|a, b| a.2 == b.2);
    candidates
        .into_iter()
        .take(limit)
        .map(|(_, _, name)| name)
        .collect()
}

/// Catalog tools the engine injects itself rather than registering, plus the
/// legacy tool-search spellings. Exposed so the read-only request projection
/// can label their provenance as `synthetic` from the same source of truth as
/// `is_synthetic_catalog_tool` test coverage instead of guessing.
///
/// MCP-contributed names are deliberately *not* here: those resolve through the
/// real pool, and stay unknown when the pool did not resolve them.
/// `multi_tool_use.parallel` is not here either — it is a legacy name the model
/// may emit, never a catalog entry, so it can never appear in a transmitted
/// tool array and has no catalog provenance to report.
pub(super) fn default_synthetic_catalog_tool_names() -> Vec<String> {
    let mut names: Vec<String> = vec![
        TOOL_SEARCH_NAME.to_string(),
        PRUNE_CONTEXT_NAME.to_string(),
        codewhale_tools::names::SELF_COMPACT_TOOL_NAME.to_string(),
        CODE_EXECUTION_TOOL_NAME.to_string(),
        EXECUTE_TOOLS_TOOL_NAME.to_string(),
    ];
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
fn is_synthetic_catalog_tool(name: &str) -> bool {
    is_tool_search_tool(name)
        || matches!(
            name,
            PRUNE_CONTEXT_NAME
                | codewhale_tools::names::SELF_COMPACT_TOOL_NAME
                | CODE_EXECUTION_TOOL_NAME
                | EXECUTE_TOOLS_TOOL_NAME
        )
        || McpPool::is_mcp_tool(name)
}

#[cfg(test)]
pub(super) fn tool_catalog_consistency_issues(
    catalog: &[Tool],
    registry: &crate::tools::ToolRegistry,
) -> Vec<String> {
    let catalog_names = catalog
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<HashSet<_>>();
    let registry_api_tools = registry.to_api_tools();
    let registry_model_visible_names = registry_api_tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<HashSet<_>>();
    let mut issues = Vec::new();

    for tool in catalog {
        if is_synthetic_catalog_tool(&tool.name) {
            continue;
        }
        if !registry.contains(&tool.name) {
            issues.push(format!(
                "catalog advertises '{}' but no registered handler exists",
                tool.name
            ));
        }
    }

    for name in DEFAULT_ACTIVE_NATIVE_TOOLS {
        if registry_model_visible_names.contains(name) && !catalog_names.contains(name) {
            issues.push(format!(
                "registered core tool '{name}' is missing from the model/search catalog"
            ));
        }
    }

    issues.sort();
    issues
}

pub(super) fn missing_tool_error_message(tool_name: &str, catalog: &[Tool]) -> String {
    // Dogfood A5 (#4092): models mid-checklist sometimes emit each list entry
    // as its own tool call named `item`/`todo`/... . Fuzzy suggestions are
    // actively misleading there ("Did you mean: note, tts?"); name the actual
    // fix instead.
    if matches!(
        tool_name,
        "item" | "items" | "todo" | "todos" | "checklist" | "checklist_item" | "plan_item"
    ) {
        return format!(
            "Tool '{tool_name}' is not available in the current tool catalog. \
             Checklist entries are not separate tool calls — write the whole list \
             in one `todo_write` call with a `todos` array of \
             {{content, status}} objects."
        );
    }
    let suggestions = suggest_tool_names(catalog, tool_name, 3);
    let shell_hint = if is_shell_tool_name(tool_name) {
        Some(shell_tool_allow_shell_hint())
    } else {
        None
    };
    // #5123-class: `exec_shell` was replaced by lowercase `bash`. Name it first —
    // otherwise the error misdiagnoses a retired-name call as an allow_shell
    // permission problem and sends the model fixing the wrong thing.
    if tool_name == "exec_shell" {
        return format!(
            "Tool '{tool_name}' is not available in the current tool catalog. \
             `exec_shell` was replaced by `bash` — call `bash` with a `command` (or `background: true` for background jobs) instead. \
             If `bash` is also absent: {shell_hint}.",
            shell_hint = shell_tool_allow_shell_hint()
        );
    }
    let discovery = if composition_eager(catalog) {
        Some("tools.search in execute_tools")
    } else if catalog.iter().any(|tool| tool.name == TOOL_SEARCH_NAME) {
        Some(TOOL_SEARCH_NAME)
    } else {
        None
    };
    if matches!(
        tool_name,
        "exec_shell_wait" | "exec_shell_interact" | "exec_shell_cancel"
    ) {
        let terminals = discovery.map_or_else(String::new, |discovery| {
            format!(
                ", or use {discovery} to discover persistent terminal controls (`{TERMINAL_RUN_NAME}`, `{TERMINAL_WAIT_NAME}`, `{TERMINAL_SEND_NAME}`, `{TERMINAL_CANCEL_NAME}`)"
            )
        });
        return format!(
            "Tool '{tool_name}' is not available in the current tool catalog. \
             Use `bash` (with `background: true` for background work) and `task_shell_wait` for background jobs{terminals}."
        );
    }
    let merged_into = match tool_name {
        "memory_get" => Some(("memory_search", "id")),
        "session_get" => Some(("session_search", "session_id")),
        "context_archive_get" => Some(("context_archive_search", "id")),
        _ => None,
    };
    if let Some((replacement, argument)) = merged_into {
        return format!(
            "Tool '{tool_name}' is not available in the current tool catalog. \
             `{tool_name}` was merged into `{replacement}`: call `{replacement}` with `{argument}` instead."
        );
    }
    if suggestions.is_empty() {
        let search = discovery.map_or_else(String::new, |discovery| {
            format!(", or use {discovery} with a short query")
        });
        if let Some(shell_hint) = shell_hint {
            return format!(
                "Tool '{tool_name}' is not available in the current tool catalog. \
                 {shell_hint}{search}."
            );
        }
        return format!(
            "Tool '{tool_name}' is not available in the current tool catalog. \
             Verify mode/feature flags{search}."
        );
    }

    let suggestion_text = format!("Did you mean: {}?", suggestions.join(", "));
    let search = discovery.map_or_else(String::new, |discovery| {
        format!(" You can also use {discovery} to discover tools.")
    });
    if let Some(shell_hint) = shell_hint {
        return format!(
            "Tool '{tool_name}' is not available in the current tool catalog. \
             {suggestion_text} {shell_hint}.{search}"
        );
    }

    format!(
        "Tool '{tool_name}' is not available in the current tool catalog. \
         {suggestion_text}{search}"
    )
}

fn shell_tool_allow_shell_hint() -> &'static str {
    "Work mode normally exposes shell tools with approval gating. \
     Check for `shell_tool = false` under `[features]` or a profile restriction. \
     If only top-level `allow_shell = false` blocks access, the user can run \
     `/config allow_shell true` for this session or add `--save` for future sessions"
}

pub(crate) fn is_shell_tool_name(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "bash"
            | "Bash"
            | "exec_shell"
            | "exec_shell_wait"
            | "exec_shell_interact"
            | "exec_shell_cancel"
            | "task_shell_start"
            | "task_shell_wait"
            | TERMINAL_RUN_NAME
            | TERMINAL_WAIT_NAME
            | TERMINAL_SEND_NAME
            | TERMINAL_CANCEL_NAME
            | TERMINAL_RESET_NAME
    )
}

pub(super) fn maybe_hydrate_requested_deferred_tool(
    tool_name: &str,
    tool_input: &Value,
    catalog: &[Tool],
    active_tools_at_batch_start: &HashSet<String>,
    hydrated_tools_this_batch: &mut HashSet<String>,
) -> Option<ToolResult> {
    let def = catalog.iter().find(|def| def.name == tool_name)?;

    if !def.defer_loading.unwrap_or(false) || active_tools_at_batch_start.contains(tool_name) {
        return None;
    }

    hydrated_tools_this_batch.insert(tool_name.to_string());
    if deferred_first_call_matches_schema(def, tool_input) {
        // Progressive disclosure keeps unused schemas out of the prefix; it
        // must not cost a well-formed call its turn. Every authority gate has
        // already run for this call, so executing it grants nothing new, and
        // the tool still activates at the tail for later requests.
        return None;
    }
    Some(deferred_tool_schema_hydration_result(def, tool_input))
}

/// Whether a call to a tool whose schema the model has not yet been shown is
/// shaped like that schema: an object carrying every required field and, when
/// the schema declares properties, no field outside them. Known limitation:
/// field types are left to the tool's own input validation, which reports a
/// wrong type as an ordinary tool error after the schema has been activated.
pub fn deferred_first_call_matches_schema(tool: &Tool, tool_input: &Value) -> bool {
    let Some(input) = tool_input.as_object() else {
        return false;
    };
    let expected = schema_fields(&tool.input_schema);
    let required = schema_required_fields(&tool.input_schema);
    required.iter().all(|field| input.contains_key(field))
        && (expected.is_empty() && input.is_empty()
            || !expected.is_empty()
                && input
                    .keys()
                    .all(|key| expected.iter().any(|field| &field.name == key)))
}

#[cfg(test)]
pub(super) fn preflight_requested_deferred_tool(
    tool_name: &str,
    tool_input: &Value,
    catalog: &[Tool],
    active_tools: &mut HashSet<String>,
) -> Option<ToolResult> {
    let active_tools_at_batch_start = active_tools.clone();
    let mut hydrated_tools_this_batch = HashSet::new();
    let result = maybe_hydrate_requested_deferred_tool(
        tool_name,
        tool_input,
        catalog,
        &active_tools_at_batch_start,
        &mut hydrated_tools_this_batch,
    );
    active_tools.extend(hydrated_tools_this_batch);
    result
}

pub fn deferred_tool_schema_hydration_result(tool: &Tool, tool_input: &Value) -> ToolResult {
    let expected = schema_fields(&tool.input_schema);
    let required = schema_required_fields(&tool.input_schema);
    let received = received_field_names(tool_input);
    let missing = required
        .iter()
        .filter(|field| !received.contains(field))
        .cloned()
        .collect::<Vec<_>>();
    let unexpected = received
        .iter()
        .filter(|field| !expected.iter().any(|expected| &expected.name == *field))
        .cloned()
        .collect::<Vec<_>>();
    let corrections = likely_field_corrections(&received, &expected, &tool.name);

    let mut lines = vec![
        format!(
            "Tool `{}` was deferred and has now been loaded.",
            crate::client::wire::to_api_tool_name(&tool.name)
        ),
        String::new(),
        "The tool was not executed. Retry with the loaded schema.".to_string(),
        String::new(),
        "Expected fields:".to_string(),
    ];
    if expected.is_empty() {
        lines.push("  (none)".to_string());
    } else {
        for field in &expected {
            let required_marker = if required.contains(&field.name) {
                " required"
            } else {
                ""
            };
            match field.description.as_deref() {
                Some(description) => lines.push(format!(
                    "  {}: {}{} — {}",
                    field.name, field.kind, required_marker, description
                )),
                None => lines.push(format!(
                    "  {}: {}{}",
                    field.name, field.kind, required_marker
                )),
            }
        }
    }
    lines.push(String::new());
    lines.push("Received fields:".to_string());
    if received.is_empty() {
        lines.push("  (none)".to_string());
    } else {
        lines.push(format!("  {}", received.join(", ")));
    }
    if !missing.is_empty() {
        lines.push(String::new());
        lines.push("Missing required fields:".to_string());
        lines.push(format!("  {}", missing.join(", ")));
    }
    if !unexpected.is_empty() {
        lines.push(String::new());
        lines.push("Unexpected fields:".to_string());
        lines.push(format!("  {}", unexpected.join(", ")));
    }
    if !corrections.is_empty() {
        lines.push(String::new());
        lines.push("Likely corrections:".to_string());
        for correction in &corrections {
            lines.push(format!("  {correction}"));
        }
    }

    ToolResult::error(lines.join("\n")).with_metadata(json!({
        "event": "tool.schema_hydrated",
        "tool": tool.name,
        "executed": false,
        "retry_required": true,
        "reason": "deferred_tool_first_use",
        "deferred_tool_loaded": true,
        "tool_name": tool.name,
        "expected_fields": expected.iter().map(|field| field.name.clone()).collect::<Vec<_>>(),
        "received_fields": received,
        "missing_required_fields": missing,
        "unexpected_fields": unexpected,
        "likely_corrections": corrections,
    }))
}

#[derive(Debug, Clone)]
struct SchemaField {
    name: String,
    kind: String,
    description: Option<String>,
}

fn schema_fields(schema: &Value) -> Vec<SchemaField> {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut fields = properties
        .iter()
        .map(|(name, spec)| SchemaField {
            name: name.clone(),
            kind: schema_type_label(spec),
            description: concise_schema_description(spec),
        })
        .collect::<Vec<_>>();
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    fields
}

fn concise_schema_description(spec: &Value) -> Option<String> {
    const MAX_DESC_CHARS: usize = 160;
    let raw = spec.get("description").and_then(Value::as_str)?;
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() <= MAX_DESC_CHARS {
        return Some(collapsed);
    }
    let truncated: String = collapsed.chars().take(MAX_DESC_CHARS - 1).collect();
    Some(format!("{truncated}…"))
}

fn schema_required_fields(schema: &Value) -> Vec<String> {
    let mut required = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect::<Vec<_>>();
    required.sort();
    required
}

fn schema_type_label(spec: &Value) -> String {
    schema_type_label_at_depth(spec, 0)
}

fn schema_type_label_at_depth(spec: &Value, depth: usize) -> String {
    const MAX_NESTED_DEPTH: usize = 2;
    const MAX_NESTED_FIELDS: usize = 6;
    if let Some(values) = spec.get("enum").and_then(Value::as_array) {
        let labels = values
            .iter()
            .filter_map(|value| match value {
                Value::String(text) => Some(text.clone()),
                Value::Number(num) => Some(num.to_string()),
                Value::Bool(flag) => Some(flag.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !labels.is_empty() {
            let kind = spec.get("type").and_then(Value::as_str).unwrap_or("enum");
            return format!("{kind} ({})", labels.join(" | "));
        }
    }
    if let Some(variants) = spec
        .get("oneOf")
        .or_else(|| spec.get("anyOf"))
        .and_then(Value::as_array)
        && depth < MAX_NESTED_DEPTH
    {
        let labels = variants
            .iter()
            .map(|variant| schema_type_label_at_depth(variant, depth + 1))
            .collect::<Vec<_>>();
        if !labels.is_empty() {
            return labels.join(" | ");
        }
    }
    let Some(kind) = spec.get("type").and_then(Value::as_str) else {
        if spec.get("properties").is_some() && depth < MAX_NESTED_DEPTH {
            return format_nested_object_shape(spec, depth, MAX_NESTED_FIELDS);
        }
        return "value".to_string();
    };
    if kind == "array"
        && depth < MAX_NESTED_DEPTH
        && let Some(items) = spec.get("items")
    {
        return format!("array<{}>", schema_type_label_at_depth(items, depth + 1));
    }
    if kind == "object" && depth < MAX_NESTED_DEPTH && spec.get("properties").is_some() {
        return format_nested_object_shape(spec, depth, MAX_NESTED_FIELDS);
    }
    kind.to_string()
}

fn format_nested_object_shape(spec: &Value, depth: usize, max_fields: usize) -> String {
    let Some(properties) = spec.get("properties").and_then(Value::as_object) else {
        return "object".to_string();
    };
    if properties.is_empty() {
        return "object".to_string();
    }
    let required = schema_required_fields(spec);
    let mut keys = properties.keys().collect::<Vec<_>>();
    keys.sort();
    let total = keys.len();
    let mut parts = keys
        .into_iter()
        .take(max_fields)
        .map(|key| {
            let child = schema_type_label_at_depth(&properties[key], depth + 1);
            if required.contains(key) {
                format!("{key}: {child} required")
            } else {
                format!("{key}: {child}")
            }
        })
        .collect::<Vec<_>>();
    if total > max_fields {
        parts.push(format!("+{} more", total - max_fields));
    }
    format!("object {{{}}}", parts.join(", "))
}

fn received_field_names(input: &Value) -> Vec<String> {
    let mut fields = input
        .as_object()
        .map(|object| object.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    fields.sort();
    fields
}

fn likely_field_corrections(
    received: &[String],
    expected: &[SchemaField],
    tool_name: &str,
) -> Vec<String> {
    let has_expected = |name: &str| expected.iter().any(|field| field.name == name);
    let has_received = |name: &str| received.iter().any(|field| field == name);
    let mut corrections = Vec::new();

    if has_received("old_string") && has_expected("search") {
        corrections.push("old_string -> search".to_string());
    } else if has_received("old_str") && has_expected("search") {
        corrections.push("old_str -> search".to_string());
    }
    if has_received("new_string") && has_expected("replace") {
        corrections.push("new_string -> replace".to_string());
    } else if has_received("new_str") && has_expected("replace") {
        corrections.push("new_str -> replace".to_string());
    } else if has_received("replacement") && has_expected("replace") {
        corrections.push("replacement -> replace".to_string());
    }
    if matches!(tool_name, "checklist_update" | "todo_update") && has_received("todos") {
        corrections.push(
            "Use todo_write to replace the full list, or retry checklist_update/todo_update with id and status."
                .to_string(),
        );
    }
    // RLM source fields are easy to misname (#2659). rlm_open takes exactly one
    // of file_path / content / url / session_object; nudge common wrong names
    // toward those. The unified `rlm` tool carries the same fields for
    // action=open, so it gets the same correction.
    if matches!(tool_name, "rlm_open" | "rlm") {
        for wrong in [
            "prompt",
            "resident_file",
            "text",
            "body",
            "path",
            "file",
            "source",
        ] {
            if has_received(wrong)
                && !has_received("file_path")
                && !has_received("content")
                && !has_received("url")
                && !has_received("session_object")
            {
                corrections.push(format!("{wrong} -> file_path (local file), content (inline text), url, or session_object"));
            }
        }
    }
    corrections
}

#[cfg(test)]
pub(super) fn execute_tool_search(
    _tool_name: &str,
    input: &serde_json::Value,
    catalog: &[Tool],
    active_tools: &mut HashSet<String>,
) -> Result<ToolResult, ToolError> {
    execute_tool_search_inner(
        None,
        input,
        catalog,
        AppMode::Agent,
        active_tools,
        None,
        &mut |_| Ok(Default::default()),
    )
}

/// Execute tool search while retaining activated schemas in the bounded
/// conversation cache. Kept separate from the test-only pure search helper so existing
/// pure catalog tests and compatibility callers do not need an engine session.
pub fn execute_tool_search_measured(
    _tool_name: &str,
    input: &serde_json::Value,
    catalog: &[Tool],
    active_tools: &mut HashSet<String>,
    cache: &mut crate::core::session::ToolActivationCache,
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
) -> Result<ToolResult, ToolError> {
    execute_tool_search_measured_for_mode(
        None,
        input,
        catalog,
        AppMode::Agent,
        active_tools,
        cache,
        measure,
    )
}

pub(super) fn execute_tool_search_measured_for_mode(
    registry: Option<&crate::tools::ToolRegistry>,
    input: &serde_json::Value,
    catalog: &[Tool],
    mode: AppMode,
    active_tools: &mut HashSet<String>,
    cache: &mut crate::core::session::ToolActivationCache,
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
) -> Result<ToolResult, ToolError> {
    execute_tool_search_inner(
        registry,
        input,
        catalog,
        mode,
        active_tools,
        Some(cache),
        measure,
    )
}

#[cfg(any(test, feature = "test-support"))]
pub fn execute_tool_search_with_cache(
    tool_name: &str,
    input: &serde_json::Value,
    catalog: &[Tool],
    active_tools: &mut HashSet<String>,
    cache: &mut crate::core::session::ToolActivationCache,
) -> Result<ToolResult, ToolError> {
    execute_tool_search_measured(
        tool_name,
        input,
        catalog,
        active_tools,
        cache,
        &mut |names| ToolActivationCache::test_measure(catalog, names),
    )
}

fn execute_tool_search_inner(
    registry: Option<&crate::tools::ToolRegistry>,
    input: &serde_json::Value,
    catalog: &[Tool],
    mode: AppMode,
    active_tools: &mut HashSet<String>,
    cache: Option<&mut crate::core::session::ToolActivationCache>,
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
) -> Result<ToolResult, ToolError> {
    let query = required_str(input, "query")?;
    let match_kind = optional_str(input, "match")?.unwrap_or("bm25");
    if !matches!(match_kind, "bm25" | "regex") {
        return Err(ToolError::invalid_input(format!(
            "Unsupported match algorithm '{match_kind}'. Expected one of: bm25, regex"
        )));
    }
    let max_results = usize::try_from(optional_u64(
        input,
        "max_results",
        TOOL_SEARCH_DEFAULT_MAX_RESULTS as u64,
    )?)
    .unwrap_or(TOOL_SEARCH_DEFAULT_MAX_RESULTS)
    .clamp(1, TOOL_SEARCH_MAX_RESULTS_LIMIT);
    let visible = mode_visible_catalog(catalog, mode);
    let wire_query = crate::mcp::names::exact_mcp_query(
        crate::mcp::names::SearchNames::Provider,
        query,
        match_kind == "regex",
    );
    let mut discovered = if let Some(target) = &wire_query {
        find_named_tool(visible.iter(), target)
            .map(|tool| tool.name.clone())
            .into_iter()
            .collect()
    } else if match_kind == "regex" {
        discover_tools_with_regex(&visible, query, max_results, active_tools, cache.as_deref())?
    } else {
        discover_tools_with_bm25_like(&visible, query, max_results, active_tools, cache.as_deref())
    };
    discovered.retain(|name| {
        catalog
            .iter()
            .find(|tool| &tool.name == name)
            .is_some_and(|tool| !is_eager_wire_tool(tool, active_tools, cache.as_deref()))
    });
    let remaining_results = max_results.saturating_sub(discovered.len());
    let cu_search = crate::mcp::names::computer_use_search(query, match_kind == "regex");
    let unavailable = if cu_search || wire_query.is_some() {
        Vec::new()
    } else if match_kind == "regex" {
        unavailable_core_action_tools_with_regex(catalog, query, remaining_results)?
    } else {
        unavailable_core_action_tools_with_bm25_like(catalog, query, remaining_results)
    };
    let unavailable_references = unavailable
        .iter()
        .map(|fallback| {
            json!({
                "type": "unavailable_tool_reference",
                "tool_name": fallback.name,
                "reason": fallback.unavailable_reason,
            })
        })
        .collect();
    let (mut payload, metadata) = admit_deferred_tools(
        Admission::Search,
        catalog,
        (mode == AppMode::Plan).then_some(&*visible),
        active_tools,
        cache,
        measure,
        discovered,
        unavailable_references,
    )?;
    if match_kind == "bm25" {
        let details = metadata["tool_references"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|name| visible.iter().find(|tool| tool.name == name))
            .map(|tool| {
                let mut detail = discovery::describe(tool, registry, Some(mode));
                detail["name"] = json!(crate::client::wire::to_api_tool_name(&tool.name));
                detail["purpose"] = json!(summarize_tool_description(&tool.description));
                detail
            })
            .collect::<Vec<_>>();
        if !details.is_empty() {
            payload["details"] = json!(details);
        } else if find_named_tool(
            visible.iter(),
            wire_query.as_deref().unwrap_or(query.trim()),
        )
        .is_some_and(|tool| active_tools.contains(&tool.name))
        {
            payload["note"] = json!("This tool is already active. Use its current schema.");
        } else if payload["unavailable_tool_references"]
            .as_array()
            .is_some_and(Vec::is_empty)
            || mode == AppMode::Plan
            || query.to_ascii_lowercase().contains("mcp")
        {
            payload["note"] = json!(discovery::missing(query, Some(mode)));
        }
    }
    if cu_search
        && metadata["tool_references"]
            .as_array()
            .is_some_and(Vec::is_empty)
        && payload["unavailable_tool_references"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        payload["note"] = json!(discovery::missing(query, Some(mode)));
    }
    Ok(admission_result(&payload, metadata))
}

#[derive(Clone, Copy)]
enum Admission {
    Search,
    ProgramLoad,
}

impl Admission {
    fn result_type(self) -> &'static str {
        match self {
            Self::Search => "tool_search_tool_search_result",
            Self::ProgramLoad => "tool_load_result",
        }
    }

    fn readmit(self) -> &'static str {
        match self {
            Self::Search => "Call tool_search with tool_search_input",
            Self::ProgramLoad => "Call tools.load with this name",
        }
    }

    fn readmission_reference(
        self,
        catalog: &[Tool],
        name: &str,
        reason: String,
        kind: &str,
    ) -> Value {
        let name = self.retry_name(name, catalog);
        let mut reference = json!({
            "type": kind,
            "tool_name": name,
            "reason": reason,
        });
        if matches!(self, Self::Search) {
            reference["tool_search_input"] = readmission_search_input(&name);
        }
        reference
    }

    fn retry_name<'a>(self, name: &'a str, catalog: &[Tool]) -> std::borrow::Cow<'a, str> {
        match self {
            Self::Search if name.starts_with("mcp_") => {
                crate::client::wire::to_api_tool_name(name).into()
            }
            Self::Search => name.into(),
            Self::ProgramLoad => crate::mcp::names::program_name_in(
                name,
                catalog.iter().map(|tool| tool.name.as_str()),
            ),
        }
    }
}

fn admit_deferred_tools(
    admission: Admission,
    catalog: &[Tool],
    visible: Option<&[Tool]>,
    active_tools: &mut HashSet<String>,
    cache: Option<&mut crate::core::session::ToolActivationCache>,
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
    mut discovered: Vec<String>,
    mut unavailable_references: Vec<Value>,
) -> Result<(Value, Value), ToolError> {
    let mut cache_rejected = Vec::new();
    let mut cache_held = Vec::new();
    let mut evicted = Vec::new();
    let mut toolbox = None;
    if let Some(cache) = cache {
        if discovered.is_empty() {
            toolbox = Some(json!({
                "active_deferred_tools": cache.names().filter(|name| visible.is_none_or(|visible| catalog_contains_tool(visible, name))).collect::<Vec<_>>(),
                "added_wire_schema_bytes": Value::Null,
                "soft_name_target": crate::core::session::TOOL_ACTIVATION_CACHE_MAX_NAMES,
                "soft_wire_byte_target": crate::core::session::TOOL_ACTIVATION_CACHE_MAX_SCHEMA_BYTES,
                "exceeds_soft_target": cache.names().count() > crate::core::session::TOOL_ACTIVATION_CACHE_MAX_NAMES,
                "authority": "Current deferred toolbox; admitted tools supersede earlier eviction or unavailable notices for the same name. Permission checks still apply to every call.",
            }));
        } else {
            let delta = cache.activate_measured(catalog, &discovered, measure)?;
            toolbox = Some(json!({
                "active_deferred_tools": cache.names().filter(|name| visible.is_none_or(|visible| catalog_contains_tool(visible, name))).collect::<Vec<_>>(),
                "added_wire_schema_bytes": delta.schema_bytes,
                "soft_name_target": crate::core::session::TOOL_ACTIVATION_CACHE_MAX_NAMES,
                "soft_wire_byte_target": crate::core::session::TOOL_ACTIVATION_CACHE_MAX_SCHEMA_BYTES,
                "exceeds_soft_target": delta.exceeds_soft_target,
                "authority": "Current deferred toolbox; admitted tools supersede earlier eviction or unavailable notices for the same name. Permission checks still apply to every call.",
            }));
            remove_evicted_cache_activations(catalog, active_tools, delta.evicted.iter().cloned());
            evicted = delta
                .evicted
                .into_iter()
                .filter(|name| {
                    !active_tools.contains(name)
                        && visible.is_none_or(|visible| catalog_contains_tool(visible, name))
                })
                .collect();
            cache_rejected = delta.rejected;
            cache_held = delta.held;
            discovered = delta.admitted;
            for name in discovered.iter().rev() {
                cache.record_use(name);
            }
        }
    }
    for name in &discovered {
        active_tools.insert(name.clone());
    }

    let references = discovered
        .iter()
        .map(|name| json!({"type": "tool_reference", "tool_name": crate::client::wire::to_api_tool_name(name)}))
        .collect::<Vec<_>>();
    unavailable_references.extend(cache_rejected.iter().map(|name| {
        json!({
            "type": "unavailable_tool_reference",
            "tool_name": admission.retry_name(name, catalog),
            "reason": format!("The provider cannot offer this tool schema, or its added wire schema exceeds {}KiB. It was not loaded. Use a smaller matching tool or a compatible route.", crate::core::session::TOOL_ACTIVATION_CACHE_MAX_SCHEMA_BYTES / 1024)
        })
    }));
    unavailable_references.extend(cache_held.iter().map(|name| {
        admission.readmission_reference(
            catalog,
            name,
            format!("Not loaded in this batch: with the matches loaded before it, this schema would pass the soft toolbox target ({}) for one search, or twice that for the whole toolbox. {} to load this match on its own.", toolbox_soft_targets(), admission.readmit()),
            "unavailable_tool_reference",
        )
    }));

    let mut payload = json!({
        "type": admission.result_type(),
        "tool_references": references,
        "unavailable_tool_references": unavailable_references.clone(),
    });
    let mut metadata = json!({
        "tool_references": discovered,
        "unavailable_tool_references": unavailable_references,
    });
    if let Some(toolbox) = toolbox {
        payload["toolbox"] = toolbox.clone();
        if let Some(active) = payload["toolbox"]["active_deferred_tools"].as_array_mut() {
            for item in active {
                if let Some(name) = item.as_str() {
                    *item = json!(crate::client::wire::to_api_tool_name(name));
                }
            }
        }
        metadata["toolbox"] = toolbox;
    }
    if !evicted.is_empty() {
        payload["evicted_tool_references"] = evicted
            .iter()
            .map(|name| {
                admission.readmission_reference(
            catalog,
                    name,
                    format!("Removed from the current deferred toolbox while making room under its soft targets ({}); MCP tools are removed before first-party tools. {} to load it again; a later admission supersedes this notice.", toolbox_soft_targets(), admission.readmit()),
                    "evicted_tool_reference",
                )
            })
            .collect();
        metadata["evicted_tool_references"] = json!(evicted);
    }
    Ok((payload, metadata))
}

fn admission_result(payload: &Value, metadata: Value) -> ToolResult {
    ToolResult {
        content: serde_json::to_string(payload).unwrap_or_else(|_| payload.to_string()),
        success: true,
        metadata: Some(metadata),
    }
}

pub(super) fn load_tools_for_program(
    input: &Value,
    catalog: &[Tool],
    mode: AppMode,
    active_tools: &mut HashSet<String>,
    cache: &mut crate::core::session::ToolActivationCache,
    measure: &mut crate::core::session::ToolActivationMeasurer<'_>,
) -> Result<ToolResult, ToolError> {
    let ProgramDiscovery::Load { names } = ProgramDiscovery::parse(input)? else {
        return Err(ToolError::invalid_input("expected a tools.load request"));
    };
    let visible = mode_visible_catalog(catalog, mode);
    let names = names
        .into_iter()
        .map(|name| program_target(&visible, name))
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen = HashSet::new();
    let mut deferred = Vec::new();
    let mut already_available = Vec::new();
    let mut unavailable = Vec::new();
    for name in &names {
        let name = name.as_ref();
        if !seen.insert(name) {
            continue;
        }
        match visible.iter().find(|tool| tool.name == name) {
            None => unavailable.push(json!({
                "type": "unavailable_tool_reference",
                "tool_name": name,
                "reason": unknown_program_tool_message(&visible, name),
            })),
            Some(tool) if is_eager_wire_tool(tool, active_tools, Some(&*cache)) => {
                already_available.push(name.to_string());
            }
            Some(_) => deferred.push(name.to_string()),
        }
    }
    let (mut payload, mut metadata) = admit_deferred_tools(
        Admission::ProgramLoad,
        catalog,
        (mode == AppMode::Plan).then_some(&*visible),
        active_tools,
        Some(cache),
        measure,
        deferred,
        unavailable,
    )?;
    payload["already_available"] = json!(
        already_available
            .iter()
            .map(|name| crate::client::wire::to_api_tool_name(name))
            .collect::<Vec<_>>()
    );
    metadata["already_available"] = json!(already_available);
    Ok(admission_result(&payload, metadata))
}

pub(super) fn is_program_load(input: &Value) -> bool {
    input.get("mode").and_then(Value::as_str) == Some("load")
}

pub(super) fn validate_discovery_input(input: &Value) -> Result<(), ToolError> {
    if input.get("mode").is_some() {
        return ProgramDiscovery::parse(input).map(|_| ());
    }
    let query = required_str(input, "query")?;
    match optional_str(input, "match")?.unwrap_or("bm25") {
        "bm25" => Ok(()),
        "regex" => compile_tool_search_regex(query).map(|_| ()),
        other => Err(ToolError::invalid_input(format!(
            "Unsupported match algorithm '{other}'. Expected one of: bm25, regex"
        ))),
    }
}

fn toolbox_soft_targets() -> String {
    format!(
        "{} deferred tools, {}KiB of added wire schemas",
        crate::core::session::TOOL_ACTIVATION_CACHE_MAX_NAMES,
        crate::core::session::TOOL_ACTIVATION_CACHE_MAX_SCHEMA_BYTES / 1024
    )
}

fn readmission_search_input(name: &str) -> Value {
    json!({
        "query": format!("^{}$", regex::escape(name)),
        "match": "regex",
        "max_results": 1,
    })
}

pub(crate) fn summarize_tool_description(description: &str) -> String {
    let first_line = description
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let collapsed = first_line.split_whitespace().collect::<Vec<_>>().join(" ");
    const MAX_SUMMARY_CHARS: usize = 140;
    if collapsed.chars().count() <= MAX_SUMMARY_CHARS {
        collapsed
    } else {
        let mut out: String = collapsed.chars().take(MAX_SUMMARY_CHARS).collect();
        out.push('…');
        out
    }
}

const PROGRAM_HELPER_NAMES: &[&str] = &["call", "list", "search", "describe", "load"];
const PROGRAM_LIST_DEFAULT_LIMIT: u64 = 200;
const PROGRAM_LIST_MAX_LIMIT: usize = 500;
const PROGRAM_SEARCH_DEFAULT_LIMIT: u64 = 10;
const PROGRAM_SEARCH_MAX_LIMIT: usize = 24;
const PROGRAM_SUGGESTION_LIMIT: usize = 3;
const PROGRAM_LOAD_MAX_NAMES: usize = 8;

fn tool_namespace(name: &str) -> Option<&str> {
    if crate::mcp::computer_use_operation(name).is_some() {
        return Some("computer_use");
    }
    name.strip_prefix("mcp_")
        .and_then(|rest| rest.split_once('_'))
        .or_else(|| name.split_once('.'))
        .map(|(namespace, _)| namespace)
        .filter(|namespace| !namespace.is_empty() && !PROGRAM_HELPER_NAMES.contains(namespace))
}

fn tool_matches_namespace(tool: &Tool, namespace: &str) -> bool {
    let namespace = namespace.to_ascii_lowercase();
    if namespace == "computer_use" {
        return crate::mcp::computer_use_operation(&tool.name).is_some();
    }
    let name = tool.name.to_ascii_lowercase();
    name == namespace
        || [
            format!("mcp_{namespace}_"),
            format!("{namespace}_"),
            format!("{namespace}."),
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn discoverable_in_program(tool: &Tool) -> bool {
    !is_tool_search_tool(&tool.name) && tool.name != EXECUTE_TOOLS_TOOL_NAME
}

fn program_label<'a>(catalog: &[Tool], tool: &'a Tool) -> std::borrow::Cow<'a, str> {
    crate::mcp::names::program_name_in(&tool.name, catalog.iter().map(|t| t.name.as_str()))
}

fn suggested_signatures(catalog: &[Tool], requested: &str) -> Vec<String> {
    suggest_tools_for_codemode(catalog, requested, PROGRAM_SUGGESTION_LIMIT)
        .iter()
        .filter_map(|name| catalog.iter().find(|tool| &tool.name == name))
        .map(|tool| {
            crate::tools::codemode::python_signature_as(tool, &program_label(catalog, tool))
        })
        .collect()
}

pub(crate) fn unknown_program_tool_message(catalog: &[Tool], requested: &str) -> String {
    let signatures = suggested_signatures(catalog, requested);
    if signatures.is_empty() {
        format!("unknown tool `{requested}`; find names with tools.list() or tools.search(query)")
    } else {
        format!(
            "unknown tool `{requested}`; did you mean: {}? Check tools.describe(names)",
            signatures.join("; ")
        )
    }
}

fn find_named_tool<'a>(
    tools: impl Iterator<Item = &'a Tool> + Clone,
    requested: &str,
) -> Option<&'a Tool> {
    if let Some(tool) = tools.clone().find(|tool| tool.name == requested) {
        return Some(tool);
    }
    let mut matches = tools.filter(|tool| tool.name.eq_ignore_ascii_case(requested));
    matches.next().filter(|_| matches.next().is_none())
}

fn snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (index, &ch) in chars.iter().enumerate() {
        let word_start = ch.is_ascii_uppercase()
            && index.checked_sub(1).is_some_and(|before| {
                let prev = chars[before];
                prev.is_ascii_lowercase()
                    || prev.is_ascii_digit()
                    || (prev.is_ascii_uppercase()
                        && chars.get(index + 1).is_some_and(char::is_ascii_lowercase))
            });
        if word_start {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

fn program_target<'a>(
    catalog: &[Tool],
    name: &'a str,
) -> Result<std::borrow::Cow<'a, str>, ToolError> {
    let Some(op) = name.strip_prefix("computer_use.") else {
        return Ok(name.into());
    };
    let expected = format!("{}{op}", crate::mcp::names::computer_use_prefix());
    if crate::mcp::names::program_alias_conflicts(op, catalog.iter().map(|t| t.name.as_str())) {
        return Err(ToolError::invalid_input(
            "Ambiguous Computer Use operation. Inspect the connected servers in /mcp.",
        ));
    }
    if crate::mcp::computer_use_operation(&expected).is_none()
        || !catalog.iter().any(|tool| tool.name == expected)
    {
        return Err(ToolError::not_available(
            "This Computer Use operation is unavailable in this turn. Check /plugin and /mcp.",
        ));
    }
    Ok(expected.into())
}

fn resolve_program_tool(
    catalog: &[Tool],
    tools: &[&Tool],
    namespace: &str,
    op: &str,
) -> Result<String, ToolError> {
    if namespace == "computer_use" {
        return program_target(catalog, &format!("computer_use.{op}"))
            .map(|name| name.into_owned());
    }
    let spellings = |namespace: &str, op: &str| {
        [
            format!("mcp_{namespace}_{op}"),
            format!("{namespace}_{op}"),
            format!("{namespace}.{op}"),
        ]
    };
    let given = spellings(namespace, op);
    let (snake_namespace, snake_op) = (snake_case(namespace), snake_case(op));
    let snake = [
        spellings(namespace, &snake_op),
        spellings(&snake_namespace, op),
        spellings(&snake_namespace, &snake_op),
    ]
    .concat();
    let matching = |accepts: &dyn Fn(&str) -> bool| {
        tools
            .iter()
            .copied()
            .filter(|tool| accepts(&tool.name))
            .collect::<Vec<_>>()
    };
    let mut hits = matching(&|name: &str| given.iter().any(|candidate| candidate == name));
    if hits.is_empty() {
        hits = matching(&|name: &str| snake.iter().any(|candidate| candidate == name));
    }
    if hits.is_empty() {
        hits = matching(&|name: &str| {
            given
                .iter()
                .chain(&snake)
                .any(|candidate| candidate.eq_ignore_ascii_case(name))
        });
    }
    match hits.as_slice() {
        [tool] => Ok(tool.name.clone()),
        [] => Err(ToolError::invalid_input(unknown_program_tool_message(
            catalog,
            &format!("{namespace}_{op}"),
        ))),
        several => Err(ToolError::invalid_input(format!(
            "`{namespace}.{op}` matches more than one tool: {}; pass the exact name to tools.call(name, args)",
            several
                .iter()
                .map(|tool| crate::tools::codemode::python_signature_as(
                    tool,
                    &program_label(catalog, tool)
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ))),
    }
}

fn program_tool_entry(
    catalog: &[Tool],
    tool: &Tool,
    include_signature: bool,
    include_description: bool,
    include_schema: bool,
) -> Value {
    let label = program_label(catalog, tool);
    let mut entry = json!({
        "name": label,
        "namespace": tool_namespace(&tool.name),
        "summary": summarize_tool_description(&tool.description),
    });
    if include_signature {
        entry["signature"] = json!(crate::tools::codemode::python_signature_as(tool, &label));
    }
    if crate::tools::codemode::refusal_before_gate(&tool.name, &json!({})).is_some() {
        entry["direct_only"] = json!(true);
    }
    if include_description {
        entry["description"] = json!(tool.description);
    }
    if include_schema {
        entry["input_schema"] = tool.input_schema.clone();
    }
    entry
}

fn program_tools_result(tools: &[Value], total: usize) -> Result<ToolResult, ToolError> {
    ToolResult::json(&json!({
        "total": total,
        "truncated": tools.len() < total,
        "tools": tools,
    }))
    .map_err(|error| ToolError::execution_failed(error.to_string()))
}

pub(super) enum ProgramDiscovery<'a> {
    List {
        namespace: Option<&'a str>,
        limit: usize,
    },
    Describe {
        names: Vec<&'a str>,
    },
    Search {
        namespace: Option<&'a str>,
        query: &'a str,
        regex: bool,
        limit: usize,
    },
    Resolve {
        namespace: &'a str,
        op: &'a str,
    },
    Load {
        names: Vec<&'a str>,
    },
}

impl<'a> ProgramDiscovery<'a> {
    pub(super) fn parse(input: &'a Value) -> Result<Self, ToolError> {
        let namespace = optional_str(input, "namespace")?
            .map(str::trim)
            .filter(|namespace| !namespace.is_empty());
        let limit = |default: u64, max: usize| -> Result<usize, ToolError> {
            let requested = optional_u64(input, "max_results", default)?;
            Ok(usize::try_from(requested).unwrap_or(max).clamp(1, max))
        };
        let regex = |query: &str| -> Result<bool, ToolError> {
            match optional_str(input, "match")?.unwrap_or("bm25") {
                "bm25" => Ok(false),
                "regex" => compile_tool_search_regex(query).map(|_| true),
                other => Err(ToolError::invalid_input(format!(
                    "Unsupported match algorithm '{other}'. Expected one of: bm25, regex"
                ))),
            }
        };
        let names = || -> Result<Vec<&'a str>, ToolError> {
            input
                .get("names")
                .and_then(Value::as_array)
                .and_then(|names| names.iter().map(Value::as_str).collect())
                .ok_or_else(|| {
                    ToolError::invalid_input("names must be an array of tool name strings")
                })
        };
        match required_str(input, "mode")? {
            "list" => Ok(Self::List {
                namespace,
                limit: limit(PROGRAM_LIST_DEFAULT_LIMIT, PROGRAM_LIST_MAX_LIMIT)?,
            }),
            "describe" => Ok(Self::Describe { names: names()? }),
            "search" => {
                let query = optional_str(input, "query")?.unwrap_or_default();
                Ok(Self::Search {
                    namespace,
                    query,
                    regex: regex(query)?,
                    limit: limit(PROGRAM_SEARCH_DEFAULT_LIMIT, PROGRAM_SEARCH_MAX_LIMIT)?,
                })
            }
            "resolve" => Ok(Self::Resolve {
                namespace: required_str(input, "namespace")?,
                op: required_str(input, "op")?,
            }),
            "load" => {
                let names = names()?;
                if names.is_empty() || names.len() > PROGRAM_LOAD_MAX_NAMES {
                    return Err(ToolError::invalid_input(format!(
                        "tools.load takes 1 to {PROGRAM_LOAD_MAX_NAMES} names"
                    )));
                }
                Ok(Self::Load { names })
            }
            other => Err(ToolError::invalid_input(format!(
                "Unsupported discovery mode '{other}'. Expected one of: list, search, describe, resolve, load"
            ))),
        }
    }
}

/// Describe-only `tool_search` for `execute_tools` programs: no activation, so
/// the request's tool array and the session-pinned prefix stay exactly as they
/// were.
pub(crate) fn describe_tools_for_program(
    input: &serde_json::Value,
    catalog: &[Tool],
) -> Result<ToolResult, ToolError> {
    describe_tools_in_session(input, catalog, None, None)
}

pub(super) fn describe_tools_in_session(
    input: &Value,
    catalog: &[Tool],
    registry: Option<&crate::tools::ToolRegistry>,
    mode: Option<AppMode>,
) -> Result<ToolResult, ToolError> {
    let include_schema = optional_bool(input, "include_schema", false)?;
    let discoverable: Vec<&Tool> = catalog
        .iter()
        .filter(|tool| discoverable_in_program(tool))
        .collect();
    let scoped = |namespace: Option<&str>| {
        let mut tools = discoverable.clone();
        tools.retain(|tool| namespace.is_none_or(|ns| tool_matches_namespace(tool, ns)));
        tools.sort_by(|a, b| a.name.cmp(&b.name));
        tools
    };
    match ProgramDiscovery::parse(input)? {
        ProgramDiscovery::List { namespace, limit } => {
            let matched = scoped(namespace);
            let tools: Vec<Value> = matched
                .iter()
                .take(limit)
                .map(|tool| program_tool_entry(catalog, tool, false, false, include_schema))
                .collect();
            program_tools_result(&tools, matched.len())
        }
        ProgramDiscovery::Describe { names } => {
            let tools: Vec<Value> = names
                .into_iter()
                .map(|name| {
                    match program_target(catalog, name)
                        .ok()
                        .and_then(|target| find_named_tool(discoverable.iter().copied(), &target))
                    {
                        Some(tool) => program_tool_entry(catalog, tool, true, true, include_schema),
                        None => json!({
                            "name": name,
                            "missing": true,
                            "reason": discovery::missing(name, mode),
                            "suggestions": suggested_signatures(catalog, name),
                        }),
                    }
                })
                .collect();
            program_tools_result(&tools, tools.len())
        }
        ProgramDiscovery::Search {
            namespace,
            query,
            regex,
            limit,
        } => {
            let mut scoped = scoped(namespace);
            let cu_query =
                !regex && namespace.is_none() && crate::mcp::names::computer_use_query(query);
            let cu = cu_query
                && scoped
                    .iter()
                    .any(|tool| crate::mcp::computer_use_operation(&tool.name).is_some());
            if cu_query && !cu {
                scoped.retain(|tool| manual_computer_server(&tool.name));
            }
            if cu {
                scoped.retain(|tool| crate::mcp::computer_use_operation(&tool.name).is_some());
                scoped.sort_by_key(|tool| {
                    crate::mcp::computer_use_operation(&tool.name)
                        .map(crate::mcp::names::computer_use_rank)
                });
            }
            let exact = (!regex)
                .then(|| {
                    crate::mcp::names::resolve_provider_alias(query.trim()).or_else(|| {
                        crate::mcp::names::resolve_provider_alias(
                            &query.trim().to_ascii_lowercase(),
                        )
                    })
                })
                .flatten();
            let names = if let Some(name) = exact {
                find_named_tool(scoped.iter().copied(), &name)
                    .map(|tool| tool.name.clone())
                    .into_iter()
                    .collect()
            } else if query.trim().is_empty() || cu {
                scoped.iter().map(|tool| tool.name.clone()).collect()
            } else if regex {
                discover_tools_with_regex_in(scoped.iter().copied(), query, scoped.len())?
            } else {
                discover_tools_with_bm25_like_in(scoped.iter().copied(), query, scoped.len())
            };
            let tools: Vec<Value> = names
                .iter()
                .take(limit)
                .filter_map(|name| find_named_tool(scoped.iter().copied(), name))
                .map(|tool| {
                    let mut entry = program_tool_entry(catalog, tool, true, false, include_schema);
                    if !regex && !query.trim().is_empty() {
                        entry["details"] = discovery::describe(tool, registry, mode);
                    }
                    entry
                })
                .collect();
            if names.is_empty()
                && !query.trim().is_empty()
                && (!regex || crate::mcp::names::computer_use_search(query, true))
            {
                return ToolResult::json(&json!({
                    "tools": [], "total": 0, "truncated": false, "reason": discovery::missing(query, mode),
                })).map_err(|error| ToolError::execution_failed(error.to_string()));
            }
            program_tools_result(&tools, names.len())
        }
        ProgramDiscovery::Resolve { namespace, op } => {
            let name = resolve_program_tool(catalog, &discoverable, namespace, op)?;
            ToolResult::json(&json!({ "name": name }))
                .map_err(|error| ToolError::execution_failed(error.to_string()))
        }
        ProgramDiscovery::Load { .. } => Err(ToolError::not_available(
            "tools.load needs the session turn that serves this program; call the tool directly",
        )),
    }
}

/// Runs under the effective per-call policy, including an explicitly approved
/// elevation. Shared-launcher platform limits still apply; this is not a
/// persistent REPL. Code arrives on stdin so sandbox-private /tmp is harmless.
pub(super) async fn execute_code_execution_tool(
    input: &serde_json::Value,
    workspace: &Path,
    context: &ToolContext,
) -> Result<ToolResult, ToolError> {
    let code = required_str(input, "code")?;
    let interpreter = codewhale_dependencies::Python::resolve().ok_or_else(|| {
        ToolError::execution_failed("code_execution: Python interpreter became unavailable")
    })?;
    let (program, mut args) = codewhale_dependencies::split_interpreter_spec(&interpreter);
    args.push("-".to_string());
    let budget = Duration::from_secs(120);
    let mut cmd =
        crate::tools::shell::sandboxed_runner_command(context, &program, args, workspace, budget)?;
    // Match the UTF-8 decoder below, including Windows Python's piped output.
    cmd.env("PYTHONIOENCODING", "utf-8");
    let output = tokio::time::timeout(
        budget,
        codewhale_runtime::process_tree::contained_output_with_input(
            &mut cmd,
            code.as_bytes().to_vec(),
        ),
    )
    .await
    .map_err(|_| ToolError::Timeout {
        seconds: budget.as_secs(),
    })
    .and_then(|res| res.map_err(|e| ToolError::execution_failed(e.to_string())));
    let notice = cmd.sandbox_notice();
    let output =
        output.map_err(|error| crate::tools::shell::error_with_notice(error, notice.as_deref()))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let mut stderr = String::from_utf8_lossy(&output.stderr).to_string();
    stderr.push_str(notice.as_deref().unwrap_or(""));
    let return_code = output.status.code().unwrap_or(-1);
    let success = output.status.success();
    let payload = json!({
        "type": "code_execution_result",
        "stdout": stdout,
        "stderr": stderr,
        "return_code": return_code,
        "content": [],
    });

    Ok(ToolResult {
        content: serde_json::to_string(&payload).unwrap_or_else(|_| payload.to_string()),
        success,
        metadata: Some(payload),
    })
}

/// Mark strict intent on a complete active tool set.
///
/// Each tool is evaluated independently: compatible schemas are marked strict,
/// while incompatible schemas remain non-strict. Logical schemas are left
/// unchanged; the selected route shapes strict parameters at projection time.
/// Returns `true` only when every tool in the set can use strict mode.
pub fn prepare_tools_for_strict_mode(tools: &mut [Tool]) -> bool {
    let mut all_strict = true;
    for tool in tools {
        if codewhale_models::schema_sanitize::strict_schema_supported(&tool.input_schema) {
            tool.strict = Some(true);
        } else {
            tool.strict = None;
            all_strict = false;
        }
    }
    all_strict
}

#[cfg(test)]
#[path = "tool_catalog/tests.rs"]
mod synthetic_name_tests;

#[cfg(test)]
#[test]
fn computer_use_discovery_matches_offered_schema_names_and_keeps_internal_routes() {
    let prefix = crate::mcp::names::computer_use_prefix();
    let catalog:Vec<Tool>=["click","browser","list_apps","request_access","get_app_state"].into_iter().map(|op|{
        serde_json::from_value(json!({"type":"function","name":format!("{prefix}{op}"), "description":"Use an app","defer_loading":true,"input_schema":{"type":"object"}})).unwrap()
    }).collect();
    for query in ["CU", "computer use", "computer_use", "Computer-Use"] {
        let mut active = HashSet::new();
        let result = execute_tool_search(
            TOOL_SEARCH_NAME,
            &json!({"query":query,"max_results":4}),
            &catalog,
            &mut active,
        )
        .unwrap();
        let data: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(
            data["tool_references"][0]["tool_name"],
            "computer_use-request_access"
        );
        assert_eq!(data["details"][3]["name"], "computer_use-browser");
        assert!(active.contains(&format!("{prefix}browser")));
        assert!(
            result.metadata.unwrap()["tool_references"]
                .as_array()
                .unwrap()
                .iter()
                .all(|n| active.contains(n.as_str().unwrap()))
        );
    }
}

#[cfg(test)]
#[test]
fn plan_visibility_keeps_work_catalog_available() {
    use serde_json::json;
    let catalog: Vec<Tool> = ["bash", "Bash", "exec_shell", TERMINAL_RUN_NAME, "read"]
        .into_iter()
        .map(|name| {
            serde_json::from_value(json!({
                "type": "function",
                "name": name,
                "description": name,
                "defer_loading": name != "read",
                "input_schema": {"type": "object"}
            }))
            .expect("tool definition")
        })
        .collect();
    let plan = mode_visible_catalog(&catalog, AppMode::Plan);
    assert_eq!(
        plan.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["read"]
    );
    let mut active = HashSet::from(["bash".to_string(), "read".to_string()]);
    let request = active_tools_for_request(&plan, &active, true).expect("read remains available");
    assert_eq!(
        request.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["read"]
    );

    active.clear();
    let query = json!({"query":"(?m)^bash$", "match":"regex"});
    execute_tool_search(TOOL_SEARCH_NAME, &query, &plan, &mut active).expect("empty search");
    assert!(active.is_empty());

    let work = mode_visible_catalog(&catalog, AppMode::Agent);
    execute_tool_search(TOOL_SEARCH_NAME, &query, &work, &mut active).expect("Work search");
    assert!(active.contains("bash"));
    active.clear();
    let mut cache = ToolActivationCache::default();
    let mut measure = |names: &[String]| ToolActivationCache::test_measure(&catalog, names);
    execute_tool_search_measured_for_mode(
        None,
        &query,
        &catalog,
        AppMode::Agent,
        &mut active,
        &mut cache,
        &mut measure,
    )
    .expect("cache a Work tool");
    let result = execute_tool_search_measured_for_mode(
        None,
        &query,
        &catalog,
        AppMode::Plan,
        &mut active,
        &mut cache,
        &mut measure,
    )
    .expect("Plan search");
    assert!(cache.names().any(|name| name == "bash"));
    let receipt = result.metadata.expect("search receipt");
    assert_eq!(receipt["tool_references"], json!([]));
    assert_eq!(receipt["toolbox"]["active_deferred_tools"], json!([]));

    let request = active_tools_for_request(&work, &active, true).expect("Work tools");
    assert!(request.iter().any(|tool| tool.name == "bash"));
}

#[cfg(test)]
#[test]
fn plan_program_load_hides_shell_and_work_load_restores_it() {
    use serde_json::json;
    let catalog: Vec<Tool> = ["bash", "exec_shell", "read"]
        .into_iter()
        .map(|name| {
            serde_json::from_value(json!({
                "type": "function",
                "name": name,
                "description": name,
                "defer_loading": name != "read",
                "input_schema": {"type": "object"}
            }))
            .expect("tool definition")
        })
        .collect();
    let load = json!({"mode": "load", "names": ["bash", "exec_shell"]});
    let mut active = HashSet::from(["read".to_string()]);
    let mut cache = ToolActivationCache::default();
    let mut measure = |names: &[String]| ToolActivationCache::test_measure(&catalog, names);
    let plan = load_tools_for_program(
        &load,
        &catalog,
        AppMode::Plan,
        &mut active,
        &mut cache,
        &mut measure,
    )
    .expect("Plan load");
    let receipt = plan.metadata.expect("load receipt");
    assert_eq!(receipt["tool_references"], json!([]));
    assert_eq!(
        receipt["unavailable_tool_references"]
            .as_array()
            .expect("unavailable references")
            .len(),
        2
    );
    assert_eq!(active, HashSet::from(["read".to_string()]));
    assert_eq!(cache.names().count(), 0);

    let work = load_tools_for_program(
        &load,
        &catalog,
        AppMode::Agent,
        &mut active,
        &mut cache,
        &mut measure,
    )
    .expect("Work load");
    assert_eq!(
        work.metadata.expect("load receipt")["tool_references"],
        json!(["bash", "exec_shell"])
    );
    let request = active_tools_for_request(&catalog, &active, true).expect("Work tools");
    assert!(request.iter().any(|tool| tool.name == "bash"));

    let plan_after_work = load_tools_for_program(
        &load,
        &catalog,
        AppMode::Plan,
        &mut active,
        &mut cache,
        &mut measure,
    )
    .expect("Plan load after Work load");
    let plan_after_work_receipt = plan_after_work.metadata.expect("load receipt");
    assert_eq!(plan_after_work_receipt["tool_references"], json!([]));
    assert_eq!(
        plan_after_work_receipt["toolbox"]["active_deferred_tools"],
        json!([])
    );
    assert!(cache.names().any(|name| name == "bash"));

    let plan_visible = mode_visible_catalog(&catalog, AppMode::Plan);
    let listed =
        describe_tools_for_program(&json!({"mode": "list"}), &plan_visible).expect("Plan list");
    assert!(!listed.content.contains("bash"), "{}", listed.content);

    let searched =
        describe_tools_for_program(&json!({"mode": "search", "query": "bash"}), &plan_visible)
            .expect("Plan search");
    assert!(!searched.content.contains("bash"), "{}", searched.content);

    let described = describe_tools_for_program(
        &json!({"mode": "describe", "names": ["bash"]}),
        &plan_visible,
    )
    .expect("Plan describe");
    let described_json: Value =
        serde_json::from_str(&described.content).expect("Plan describe json");
    assert_eq!(described_json["tools"][0]["missing"], json!(true));
    assert_eq!(described_json["tools"][0]["suggestions"], json!([]));
}
