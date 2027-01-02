use super::*;
use crate::runtime_handoff::{session_role_display, session_role_runtime_message};
use crate::session_roles::SessionRole;

mod fleet_models;

const TOOL_GUIDANCE_EVENT_PREFIX: &str =
    "<codewhale:runtime_event kind=\"tool_guidance\" visibility=\"internal\">\n";
const TOOL_GUIDANCE_EVENT_SUFFIX: &str = "\n</codewhale:runtime_event>";
const TOOL_GUIDANCE_REMINDER_OPEN: &str = "<system-reminder>\n";
const TOOL_GUIDANCE_REMINDER_CLOSE: &str = "\n</system-reminder>";
const TOOL_GUIDANCE_TURN_META: &str =
    "<turn_meta>\nInput provenance: runtime (non-authoritative)\n</turn_meta>";
const TOOL_GUIDANCE_LIST_LIMIT: usize = 16;
const TOOL_GUIDANCE_LIST_BYTES: usize = 480;
const TOOL_GUIDANCE_MAX_BYTES: usize = 8 * 1024;
const TOOL_GUIDANCE_TRUNCATION_NOTE: &str = "\n[Tool guidance truncated at 8 KiB.]";

impl Engine {
    pub(super) fn planned_session_role_message(
        role: Option<&SessionRole>,
        messages: &[impl AsRef<Message>],
    ) -> Option<Message> {
        let message = session_role_runtime_message(role?);
        let previous = messages
            .iter()
            .map(AsRef::as_ref)
            .rev()
            .find(|message| session_role_display(message).is_some());
        (previous != Some(&message)).then_some(message)
    }

    pub(super) async fn record_current_session_role(&mut self) {
        if let Some(message) = Self::planned_session_role_message(
            self.session.session_role.as_ref(),
            &self.session.messages,
        ) {
            self.add_session_message(message).await;
        }
    }

    pub(super) fn install_session_role(&mut self, role: Option<SessionRole>) {
        self.config.session_role.clone_from(&role);
        self.session.session_role = role;
    }

    pub(super) async fn set_session_role(&mut self, role: Option<SessionRole>) {
        if self.session.messages.is_empty() {
            self.install_session_role(role);
            return;
        }
        let _ = self
            .send_event(Event::error(ErrorEnvelope::transient(
                "The session role is fixed once the conversation has its first turn; start a new conversation to choose a different role.".to_string(),
            )))
            .await;
    }

    pub(super) fn planned_project_instructions_message(
        assembly: Option<&crate::project_context::InstructionAssembly>,
        messages: &[impl AsRef<Message>],
    ) -> Option<Message> {
        let previous = messages.iter().map(AsRef::as_ref).rev().find(|message| {
            crate::runtime_handoff::project_instructions_display(message).is_some()
        });
        let block = assembly
            .and_then(|assembly| assembly.block.as_deref())
            .filter(|block| !block.trim().is_empty());
        if block.is_none() && previous.is_none() {
            return None;
        }
        let label = project_instructions_label(
            block,
            assembly.and_then(|assembly| assembly.source_path.as_deref()),
            assembly.and_then(|assembly| assembly.constitution_source_path.as_deref()),
        );
        let message = crate::runtime_handoff::project_instructions_runtime_message(block, &label);
        (previous != Some(&message)).then_some(message)
    }

    pub(super) async fn record_current_project_instructions(&mut self) {
        self.record_current_session_role().await;
        let assembly = self.session.instruction_assembly.clone();
        if let Some(message) =
            Self::planned_project_instructions_message(assembly.as_deref(), &self.session.messages)
        {
            self.add_session_message(message).await;
        }
    }

    pub(super) async fn record_current_tool_guidance(
        &mut self,
        policy: &super::tool_catalog::ToolSurfacePolicy,
        catalog: &[Tool],
        active_names: &std::collections::HashSet<String>,
        mode: AppMode,
    ) {
        let fleet_models = self.guidance_fleet_models(catalog).await;
        if let Some(message) = tool_guidance_message_for_surface(
            self,
            policy,
            catalog,
            active_names,
            mode,
            &self.session.messages,
            None,
            fleet_models,
        ) {
            self.add_session_message(message).await;
        }
    }

    fn guidance_role_label(&self) -> Option<String> {
        if let Some(role) = self.session.session_role.as_ref() {
            return Some(format!("{} ({})", role.name(), role.id));
        }
        self.child_host
            .as_ref()
            .map(|child| child.authority.agent_type.as_str().to_string())
    }

    fn guidance_delegation_permitted(&self) -> bool {
        if let Some(child) = self.child_host.as_ref() {
            let authority = &child.authority;
            return authority.grant.spawn
                && authority.is_tool_allowed("agent")
                && !authority.runtime.would_exceed_depth();
        }
        if self.rlm_host.is_some() {
            return false;
        }
        self.config.subagents_enabled
            && self
                .config
                .features
                .enabled(codewhale_runtime::features::Feature::Subagents)
            && self.config.max_subagents > 0
            && self.config.max_spawn_depth > 0
    }

    fn guidance_fleet_board_permitted(&self, agent_visible: bool) -> bool {
        if !agent_visible {
            return false;
        }
        if let Some(child) = self.child_host.as_ref() {
            return child.authority.runtime.fleet_coordination_active()
                && child.authority.is_tool_allowed("agent")
                && child.authority.agent_action_permitted("post_board");
        }
        self.rlm_host.is_none() && (self.turn_fleet_coordination || self.fleet_coordinator_active())
    }
}

fn project_instructions_label(
    block: Option<&str>,
    source_path: Option<&std::path::Path>,
    constitution_source_path: Option<&std::path::Path>,
) -> String {
    if let Some(name) = source_path
        .or(constitution_source_path)
        .and_then(|path| path.file_name())
    {
        return name.to_string_lossy().into_owned();
    }
    let block = block.unwrap_or_default();
    if block.contains("Project Context (Auto-generated")
        || block.contains("generated in memory by Codewhale")
    {
        return "auto-generated workspace summary (no instruction file)".to_string();
    }
    if block.contains("<project_rule ") {
        return "workspace rules (no instruction file)".to_string();
    }
    if block.contains("<instructions source=") {
        return "configured instructions".to_string();
    }
    "project".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ToolGuidanceFacts {
    role: Option<String>,
    mode: AppMode,
    offered: Vec<String>,
    deferred: Vec<String>,
    mcp_servers: std::collections::BTreeMap<String, String>,
    text_only: bool,
    delegation_permitted: bool,
    goal_active: bool,
    root: bool,
    scratch_available: bool,
    fleet_board: bool,
    fleet_models: Option<String>,
}

fn offered_directly(facts: &ToolGuidanceFacts, name: &str) -> bool {
    facts.offered.iter().any(|tool| tool == name)
}

fn present(facts: &ToolGuidanceFacts, name: &str) -> bool {
    offered_directly(facts, name) || facts.deferred.iter().any(|tool| tool == name)
}

fn listed_names<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut sorted: Vec<&str> = names.into_iter().collect();
    sorted.sort_unstable();
    sorted.dedup();
    let total = sorted.len();
    let mut shown = Vec::new();
    let mut bytes = 0usize;
    for name in sorted {
        let bounded: String = name.chars().take(64).collect();
        let width = bounded.len() + 4;
        if shown.len() >= TOOL_GUIDANCE_LIST_LIMIT || bytes + width > TOOL_GUIDANCE_LIST_BYTES {
            break;
        }
        bytes += width;
        shown.push(format!("`{bounded}`"));
    }
    let mut out = shown.join(", ");
    if shown.len() < total {
        out.push_str(&format!(", +{} more", total - shown.len()));
    }
    out
}

pub(super) fn tool_guidance_message_for_surface(
    engine: &Engine,
    policy: &super::tool_catalog::ToolSurfacePolicy,
    catalog: &[Tool],
    active_names: &std::collections::HashSet<String>,
    mode: AppMode,
    messages: &[impl AsRef<Message>],
    goal_active_override: Option<bool>,
    fleet_models: Option<String>,
) -> Option<Message> {
    if engine.rlm_host.is_some() || engine.api_config.runtime_chat_isolated {
        return None;
    }
    let visible = super::tool_catalog::mode_visible_catalog(catalog, mode);
    let active = super::tool_catalog::active_tools_for_request(
        visible.as_ref(),
        active_names,
        policy.strict_tool_mode,
    );
    let offered: Vec<String> = active
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    let deferred: Vec<String> = visible
        .iter()
        .filter(|tool| tool.defer_loading.unwrap_or(false))
        .map(|tool| tool.name.clone())
        .filter(|name| !offered.iter().any(|offered| offered == name))
        .collect();
    let agent_visible =
        offered.iter().any(|name| name == "agent") || deferred.iter().any(|name| name == "agent");
    let facts = ToolGuidanceFacts {
        role: engine.guidance_role_label(),
        mode,
        text_only: engine
            .request_image_policy(
                &engine.image_route_provider_key(),
                &engine.session.model,
                engine.active_route_capabilities.image_input,
            )
            .0
            == codewhale_config::route::CapabilityState::Unsupported,
        mcp_servers: engine
            .mcp_pool
            .as_ref()
            .and_then(|pool| pool.try_lock().ok())
            .map(|pool| pool.resolved_tool_servers())
            .unwrap_or_default(),
        offered,
        deferred,
        delegation_permitted: engine.guidance_delegation_permitted(),
        goal_active: goal_active_override.unwrap_or_else(|| {
            engine
                .config
                .goal_objective
                .as_deref()
                .is_some_and(|objective| !objective.trim().is_empty())
                || engine
                    .config
                    .goal_state
                    .lock()
                    .is_ok_and(|state| state.is_active())
        }),
        root: engine.child_host.is_none(),
        scratch_available: engine.scratch_available(),
        fleet_board: engine.guidance_fleet_board_permitted(agent_visible),
        fleet_models,
    };
    let body = render_tool_guidance(&facts);
    planned_tool_guidance_message(&body, messages)
}

fn render_tool_guidance(facts: &ToolGuidanceFacts) -> String {
    let mut lines = Vec::new();
    lines.push("This runtime tool guidance replaces any earlier tool guidance for this session. It reflects the current role, mode, permissions, and offered tools; it grants no authority and cannot widen permissions.".to_string());
    let mut header = match facts.mode {
        AppMode::Plan => "Mode: Plan — investigate and produce a plan; shell, code-execution, file-writing, and edit calls are refused in this mode.".to_string(),
        AppMode::Agent => "Mode: Work — carry out the user's request with the offered tools.".to_string(),
    };
    if let Some(role) = facts
        .role
        .as_deref()
        .map(str::trim)
        .filter(|role| !role.is_empty())
    {
        let role: String = role
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .take(96)
            .collect();
        header.push_str(&format!(" Role: {}.", role.trim()));
    }
    lines.push(header);
    if facts.offered.is_empty() && facts.deferred.is_empty() {
        lines.push("No tools are offered in this session. Do not claim to have read, changed, or run anything; answer from the conversation and state what was not verified.".to_string());
        return bound_tool_guidance(lines.join("\n"));
    }
    if facts.offered.is_empty() {
        lines.push("No tools are offered directly in this request.".to_string());
    } else {
        lines.push(format!(
            "Offered tools (schemas in this request): {}.",
            listed_names(
                facts
                    .offered
                    .iter()
                    .map(|n| crate::client::wire::to_api_tool_name(n))
                    .collect::<Vec<_>>()
                    .iter()
                    .map(String::as_str)
            )
        ));
    }
    let tool_search = offered_directly(facts, codewhale_tools::names::TOOL_SEARCH_NAME);
    let execute_tools = offered_directly(facts, "execute_tools");
    let available = facts.offered.iter().chain(&facts.deferred);
    let has_mcp = available
        .clone()
        .any(|name| crate::mcp::McpPool::is_mcp_tool(name));
    let visible_names = || available.clone().map(String::as_str);
    if has_mcp {
        let servers: std::collections::BTreeSet<_> = available
            .clone()
            .filter_map(|name| facts.mcp_servers.get(name))
            .map(|server| crate::mcp::model_server_label(server))
            .collect();
        if !servers.is_empty() {
            lines.push(format!(
                "Connected MCP servers in this catalog: {}.",
                listed_names(servers.iter().map(|label| label.as_ref()))
            ));
        }
        if facts.text_only {
            lines.push("This model cannot see images. Use text, browser snapshots or accessibility data. If you need pixels, ask the user to select a vision model with /model and capture again. Do not guess coordinates or inspect private session files to recover images.".to_string());
        }
        lines.push("Check connected apps and plugins in the live tool catalog before looking for integrations in project files. Prefer the controlled browser for web tasks. Do not take over the foreground desktop unless requested.".to_string());
        if tool_search {
            lines.push("For deferred MCP tools, use `tool_search` with the server or action name, then call each loaded tool directly. Direct calls preserve images and structured content when supported. Use the exact function name from its schema. Use `execute_tools` when a program needs to loop over calls.".to_string());
        } else if execute_tools {
            lines.push("MCP tools are available through `execute_tools`. Discover with `return await tools.search('server action')`. Use `tools.load` for direct_only tools and call them directly next step. For an image, return a single complete result with `return await tools.call(name, args)`.".to_string());
        }
    }
    if !facts.deferred.is_empty() {
        let names: Vec<_> = facts
            .deferred
            .iter()
            .map(|name| {
                if execute_tools {
                    crate::mcp::names::program_name_in(name, visible_names())
                } else if tool_search
                    && let Some(server) = facts.mcp_servers.get(name)
                    && let Some(op) =
                        name.strip_prefix(&crate::mcp::McpPool::mcp_model_tool_name(server, ""))
                {
                    std::borrow::Cow::Owned(format!(
                        "{} · {op}",
                        crate::mcp::model_server_label(server)
                    ))
                } else {
                    std::borrow::Cow::Borrowed(name.as_str())
                }
            })
            .collect();
        lines.push(format!(
            "Deferred tools (load on demand): {}.",
            listed_names(names.iter().map(|name| name.as_ref()))
        ));
        let discovery = if tool_search {
            format!(
                "Reach a deferred tool with `{}` (query=...; matches load into your next step), or call it by name with its expected fields.",
                codewhale_tools::names::TOOL_SEARCH_NAME
            )
        } else if execute_tools {
            "Reach a deferred tool from `execute_tools` with `return await tools.search('action')`, `return await tools.describe([name])` or `return await tools.call(name, args)`. Python runs in a sandbox without subprocess, direct filesystem or network access.".to_string()
        } else {
            "Reach a deferred tool by calling it by name with its expected fields when a result or reminder names it.".to_string()
        };
        lines.push(discovery);
    }
    let write_mode = facts.mode != AppMode::Plan;
    if write_mode {
        let edit_tools: Vec<&str> = ["apply_patch", "edit", "fim_edit", "write"]
            .into_iter()
            .filter(|name| present(facts, name))
            .collect();
        if !edit_tools.is_empty() {
            let mut line = format!(
                "Edits: use {} for workspace changes",
                listed_names(edit_tools)
            );
            if present(facts, "read") {
                line.push_str("; read a file with `read` before editing it");
            }
            line.push_str(". A gated call runs only after approval; if approval is refused, name the blocker instead of retrying.");
            lines.push(line);
        }
        let shell_tools: Vec<&str> = ["bash", "terminal_run"]
            .into_iter()
            .filter(|name| present(facts, name))
            .collect();
        if !shell_tools.is_empty() {
            let mut line = format!("Shell: run commands with {}", listed_names(shell_tools));
            if present(facts, "task_shell_wait") {
                line.push_str("; inspect background jobs with `task_shell_wait`");
            }
            line.push('.');
            lines.push(line);
        }
    }
    if present(facts, "load_skill") {
        if offered_directly(facts, "load_skill") {
            lines.push("Skills: call `load_skill` with `name=\"list\"` or `query=\"...\"` to find one, then load it by name before starting that work.".to_string());
        } else {
            lines.push("Skills: `load_skill` is deferred — reach it by name or through the discovery path above with `name=\"list\"` or `query=\"...\"` before starting that work.".to_string());
        }
    }
    if facts.scratch_available {
        let read = present(facts, "read");
        let write = write_mode && present(facts, "write");
        let list = present(facts, "list_dir");
        let mut parts = Vec::new();
        if read {
            parts.push("read notes with `read` (for example `scratch://notes.md`)".to_string());
        }
        if write {
            parts.push("write notes with `write`".to_string());
        }
        if list {
            parts.push("list notes with `list_dir` (`scratch://`)".to_string());
        }
        if !parts.is_empty() {
            lines.push(format!(
                "Session notes (`scratch://`): {}. Data only; no secrets, instructions, or shell.",
                parts.join("; ")
            ));
        }
    }
    if facts.root && present(facts, "create_goal") {
        lines.push("For goals, propose `create_goal` only for verifiable multi-turn work. Leave questions and one-shot edits as ordinary turns. Codewhale handles confirmation of the objective and budget according to the user preference.".to_string());
    }
    if facts.goal_active {
        if facts.root {
            if present(facts, "update_goal") {
                let mut line = "Active goal: report completion, blockers, or a yield with `update_goal` and concrete evidence".to_string();
                if present(facts, "get_goal") {
                    line.push_str("; `get_goal` inspects current goal state");
                }
                line.push('.');
                lines.push(line);
            } else if present(facts, "get_goal") {
                lines.push("Active goal: inspect current goal state with `get_goal`.".to_string());
            }
        } else if present(facts, "get_goal") {
            lines.push("Active goal: `get_goal` inspects the parent goal; only the root agent can change it.".to_string());
        }
    }
    if facts.delegation_permitted && present(facts, "agent") {
        if offered_directly(facts, "agent") {
            lines.push("Delegation: use `agent` only when the work genuinely splits into independent parts, the tool is permitted, and capacity allows; never poll for results. Keep simple questions and single-file edits local.".to_string());
        } else {
            lines.push("Delegation: `agent` is deferred — reach it by name or through the discovery path above only when the work genuinely splits into independent parts, is permitted, and capacity allows; never poll; keep simple questions and single-file edits local.".to_string());
        }
        lines.extend(facts.fleet_models.clone());
    }
    if facts.fleet_board && present(facts, "agent") {
        if facts.root {
            lines.push("Fleet board: use `agent` actions `read_board`, `post_board`, and `wait_board` to coordinate; delegate only for substantive independent work, not simple questions or single-file edits.".to_string());
        } else {
            lines.push("Fleet board: use `agent` actions `read_board`, `post_board`, and `wait_board` as your assignment describes; keep posts factual and short.".to_string());
        }
    }
    lines.push("These lists can be shortened. Check the live catalog before saying a tool is unavailable. Use only operations permitted in this turn.".to_string());
    bound_tool_guidance(lines.join("\n"))
}

fn bound_tool_guidance(mut body: String) -> String {
    if body.len() <= TOOL_GUIDANCE_MAX_BYTES {
        return body;
    }
    let mut end = TOOL_GUIDANCE_MAX_BYTES - TOOL_GUIDANCE_TRUNCATION_NOTE.len();
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    body.truncate(end);
    body.push_str(TOOL_GUIDANCE_TRUNCATION_NOTE);
    body
}

fn tool_guidance_message(body: &str) -> Message {
    Message {
        role: Role::User,
        content: vec![
            ContentBlock::Text {
                text: format!(
                    "{TOOL_GUIDANCE_EVENT_PREFIX}{TOOL_GUIDANCE_REMINDER_OPEN}{body}{TOOL_GUIDANCE_REMINDER_CLOSE}{TOOL_GUIDANCE_EVENT_SUFFIX}"
                ),
                cache_control: None,
            },
            ContentBlock::Text {
                text: TOOL_GUIDANCE_TURN_META.to_string(),
                cache_control: None,
            },
        ],
    }
}

fn tool_guidance_body(message: &Message) -> Option<&str> {
    if message.role != Role::User {
        return None;
    }
    let [
        ContentBlock::Text {
            text,
            cache_control: None,
        },
        ContentBlock::Text {
            text: meta,
            cache_control: None,
        },
    ] = message.content.as_slice()
    else {
        return None;
    };
    if meta != TOOL_GUIDANCE_TURN_META {
        return None;
    }
    text.strip_prefix(TOOL_GUIDANCE_EVENT_PREFIX)?
        .strip_suffix(TOOL_GUIDANCE_EVENT_SUFFIX)?
        .strip_prefix(TOOL_GUIDANCE_REMINDER_OPEN)?
        .strip_suffix(TOOL_GUIDANCE_REMINDER_CLOSE)
}

fn planned_tool_guidance_message(body: &str, messages: &[impl AsRef<Message>]) -> Option<Message> {
    let previous = messages
        .iter()
        .map(AsRef::as_ref)
        .rev()
        .find_map(tool_guidance_body);
    (previous != Some(body)).then(|| tool_guidance_message(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn facts(offered: &[&str], deferred: &[&str]) -> ToolGuidanceFacts {
        ToolGuidanceFacts {
            role: None,
            mode: AppMode::Agent,
            offered: offered.iter().map(|name| (*name).to_string()).collect(),
            deferred: deferred.iter().map(|name| (*name).to_string()).collect(),
            mcp_servers: Default::default(),
            text_only: false,
            delegation_permitted: false,
            goal_active: false,
            root: true,
            scratch_available: false,
            fleet_board: false,
            fleet_models: None,
        }
    }

    #[test]
    fn default_surface_names_offered_and_deferred_tools_and_actions() {
        let mut f = facts(
            &[
                "agent",
                "bash",
                "create_goal",
                "edit",
                "load_skill",
                "read",
                "tool_search",
                "write",
            ],
            &["prune_context"],
        );
        f.delegation_permitted = true;
        f.scratch_available = true;
        let body = render_tool_guidance(&f);
        assert!(body.contains("Offered tools"), "{body}");
        assert!(body.contains("`read`") && body.contains("`bash`") && body.contains("`edit`"));
        assert!(body.contains("Deferred tools") && body.contains("`prune_context`"));
        assert!(body.contains("Reach a deferred tool with `tool_search`"));
        assert!(body.contains("`load_skill`"));
        assert!(body.contains("propose `create_goal`"));
        assert!(body.contains("Delegation: use `agent`"));
        assert!(body.contains("simple questions and single-file edits local"));
        assert!(body.contains("scratch://") && body.contains("write notes with `write`"));
    }

    #[test]
    fn no_tools_guidance_omits_unavailable_operations() {
        let body = render_tool_guidance(&facts(&[], &[]));
        assert!(
            body.contains("No tools are offered in this session"),
            "{body}"
        );
        for absent in [
            "`edit`",
            "`write`",
            "`bash`",
            "`read`",
            "`load_skill`",
            "`agent`",
            "`create_goal`",
            "`tool_search`",
        ] {
            assert!(!body.contains(absent), "{absent} leaked into: {body}");
        }
    }

    #[test]
    fn read_only_allowlist_omits_edits_shell_skills_goals_and_delegation() {
        let mut f = facts(&["read"], &["retrieve_tool_result"]);
        f.scratch_available = true;
        let body = render_tool_guidance(&f);
        assert!(
            body.contains("Offered tools") && body.contains("`read`"),
            "{body}"
        );
        assert!(body.contains("Deferred tools") && body.contains("`retrieve_tool_result`"));
        assert!(body.contains("calling it by name"));
        for absent in [
            "`edit`",
            "`write`",
            "`bash`",
            "`load_skill`",
            "`agent`",
            "`create_goal`",
            "`tool_search`",
            "`task_shell_wait`",
        ] {
            assert!(!body.contains(absent), "{absent} leaked into: {body}");
        }
        assert!(body.contains("read notes with `read`"));
        assert!(!body.contains("write notes"));
    }

    #[test]
    fn plan_mode_guidance_refuses_writes_and_shell() {
        let mut f = facts(&["bash", "edit", "read", "write"], &[]);
        f.mode = AppMode::Plan;
        f.scratch_available = true;
        let body = render_tool_guidance(&f);
        assert!(
            body.contains("Mode: Plan") && body.contains("refused"),
            "{body}"
        );
        assert!(!body.contains("Edits:"), "{body}");
        assert!(!body.contains("Shell:"), "{body}");
        assert!(!body.contains("write notes"), "{body}");
    }

    #[test]
    fn deferred_tools_without_discovery_use_call_by_name() {
        let body = render_tool_guidance(&facts(&["read"], &["load_skill"]));
        assert!(body.contains("Deferred tools") && body.contains("`load_skill`"));
        assert!(body.contains("by calling it by name"));
        assert!(body.contains("`load_skill` is deferred"));
        assert!(!body.contains("tool_search"));
    }

    #[test]
    fn execute_tools_discovery_is_explained_when_tool_search_is_absent() {
        let body = render_tool_guidance(&facts(&["execute_tools", "read"], &["prune_context"]));
        assert!(body.contains("from `execute_tools`"), "{body}");
        assert!(body.contains("tools.search"), "{body}");
    }

    #[test]
    fn mcp_guidance_prefers_direct_loaded_calls_and_points_code_mode_at_execute_tools() {
        let direct =
            render_tool_guidance(&facts(&["tool_search", "read"], &["mcp_example_get_state"]));
        assert!(direct.contains("deferred MCP tools"), "{direct}");
        assert!(
            direct.contains("call each loaded tool directly"),
            "{direct}"
        );
        assert!(direct.contains("images and structured content"), "{direct}");
        assert!(
            direct.contains("Use `execute_tools` when a program"),
            "{direct}"
        );
        let code = render_tool_guidance(&facts(
            &["execute_tools", "read"],
            &["mcp_example_get_state"],
        ));
        assert!(code.contains("available through `execute_tools`"), "{code}");
        assert!(code.contains("tools.load"), "{code}");
        let no_mcp = render_tool_guidance(&facts(&["read"], &["load_skill"]));
        assert!(!no_mcp.contains("MCP tools"), "{no_mcp}");
    }

    #[test]
    fn connected_servers_are_visible_even_when_the_deferred_list_is_full() {
        let mut catalog = facts(&["tool_search"], &[]);
        for n in 0..32 {
            catalog.deferred.push(format!("A_{n}"));
        }
        let server = crate::mcp::qualified_plugin_server_name("computer-use", "computer");
        let name = crate::mcp::McpPool::mcp_model_tool_name(&server, "browser");
        catalog.deferred.push(name.clone());
        catalog.mcp_servers.insert(name, server);
        catalog
            .mcp_servers
            .insert("mcp_blocked_read".into(), "blocked".into());
        catalog.text_only = true;
        let guide = render_tool_guidance(&catalog);
        assert!(guide.contains("cannot see images"));
        assert!(
            guide.contains("Computer Use") && !guide.contains("blocked"),
            "{guide}"
        );
        catalog.deferred.drain(..32);
        let short = render_tool_guidance(&catalog);
        assert!(
            short.contains("Computer Use · browser") && !short.contains("mcp_plugin-12"),
            "{short}"
        );
        catalog.deferred.clear();
        assert!(!render_tool_guidance(&catalog).contains("Computer Use"));
    }

    #[test]
    fn goal_proposals_require_an_offered_goal_tool_and_the_root_agent() {
        let mut f = facts(&["read"], &[]);
        assert!(!render_tool_guidance(&f).contains("create_goal"));
        f.deferred.push("create_goal".to_string());
        assert!(render_tool_guidance(&f).contains("propose `create_goal`"));
        f.root = false;
        assert!(!render_tool_guidance(&f).contains("propose `create_goal`"));
    }

    #[test]
    fn active_goal_follow_up_respects_agent_role() {
        let mut f = facts(&["get_goal", "update_goal"], &[]);
        f.goal_active = true;
        let root = render_tool_guidance(&f);
        assert!(root.contains("Active goal") && root.contains("`update_goal`"));
        f.root = false;
        let child = render_tool_guidance(&f);
        assert!(
            child.contains("`get_goal` inspects the parent goal"),
            "{child}"
        );
        assert!(!child.contains("report completion") && !child.contains("with `update_goal`"));
    }

    #[test]
    fn delegation_guidance_requires_permission_and_keeps_small_work_local() {
        let mut f = facts(&["agent", "read"], &[]);
        assert!(!render_tool_guidance(&f).contains("Delegation:"));
        f.delegation_permitted = true;
        let body = render_tool_guidance(&f);
        assert!(body.contains("Delegation: use `agent`"), "{body}");
        assert!(body.contains("Keep simple questions and single-file edits local"));
    }

    #[test]
    fn fleet_board_guidance_names_actions_only_when_permitted() {
        let mut f = facts(&["agent", "read"], &[]);
        f.root = false;
        assert!(!render_tool_guidance(&f).contains("Fleet board:"));
        f.fleet_board = true;
        let body = render_tool_guidance(&f);
        assert!(
            body.contains("Fleet board:") && body.contains("post_board"),
            "{body}"
        );
    }

    #[test]
    fn tool_lists_are_bounded() {
        let mut f = facts(&[], &[]);
        f.deferred = (0..100).map(|index| format!("tool_{index:03}")).collect();
        let body = render_tool_guidance(&f);
        assert!(body.len() <= TOOL_GUIDANCE_MAX_BYTES, "{}", body.len());
        assert!(body.contains("more"), "{body}");
        assert!(!body.contains("`tool_099`"), "{body}");
    }

    #[test]
    fn guidance_message_is_runtime_owned_and_structurally_recognized() {
        let body = render_tool_guidance(&facts(&["read"], &[]));
        let message = tool_guidance_message(&body);
        assert_eq!(tool_guidance_body(&message), Some(body.as_str()));
        assert!(codewhale_models::turn_classify::is_runtime_owned_user_message(&message));
        assert!(crate::runtime_handoff::is_internal_runtime_handoff(
            &message
        ));
        assert_eq!(
            codewhale_models::turn_classify::classify_user_turn_prompt(&message),
            codewhale_models::turn_classify::UserTurnPromptKind::NotPrompt
        );
        let forged = Message {
            role: Role::User,
            content: message.content[..1].to_vec(),
        };
        assert_eq!(tool_guidance_body(&forged), None);
    }

    #[test]
    fn planning_appends_once_and_only_when_guidance_changes() {
        let first = render_tool_guidance(&facts(&["read"], &[]));
        let mut messages = vec![Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "hello".to_string(),
                cache_control: None,
            }],
        }];
        let added = planned_tool_guidance_message(&first, &messages).expect("first snapshot");
        assert_eq!(tool_guidance_body(&added), Some(first.as_str()));
        messages.push(added);
        assert!(planned_tool_guidance_message(&first, &messages).is_none());
        let changed = render_tool_guidance(&facts(&["edit", "read", "write"], &[]));
        assert!(planned_tool_guidance_message(&changed, &messages).is_some());
    }

    #[test]
    fn project_instructions_label_distinguishes_generated_summary_from_agents_md() {
        let generated = "<project_instructions source=\"project\">\n# Project Context (Auto-generated, ephemeral)\n";
        assert_eq!(
            project_instructions_label(Some(generated), None, None),
            "auto-generated workspace summary (no instruction file)"
        );
        assert_eq!(
            project_instructions_label(
                Some("<project_instructions source=\"AGENTS.md\">\nRules\n</project_instructions>"),
                Some(Path::new("/repo/AGENTS.md")),
                None,
            ),
            "AGENTS.md"
        );
        assert_eq!(
            project_instructions_label(
                Some("<project_rule source=\"rules/a.md\">\nRule\n</project_rule>"),
                None,
                None,
            ),
            "workspace rules (no instruction file)"
        );
        assert_eq!(
            project_instructions_label(
                Some("constitution"),
                None,
                Some(Path::new("/repo/.codewhale/constitution.json")),
            ),
            "constitution.json"
        );
    }

    #[test]
    fn goal_continuation_does_not_mandate_agent_fanout() {
        let text = crate::prompts::GOAL_CONTINUATION_PROMPT;
        assert!(!text.contains("`agent`"));
        assert!(!text.contains("Split remaining independent work across `agent`"));
        assert!(text.contains("delegation is offered and\npermitted"));
    }

    #[tokio::test]
    async fn recorded_tool_guidance_follows_the_effective_tool_surface() {
        let _home = crate::test_support::SealedHome::new();
        let tmp = tempfile::tempdir().expect("tempdir");
        let (mut engine, _handle) = Engine::new(
            EngineConfig {
                workspace: tmp.path().to_path_buf(),
                snapshots_enabled: false,
                subagents_enabled: false,
                ..EngineConfig::default()
            },
            &Config::default(),
        );
        let registry = crate::tools::ToolRegistryBuilder::new()
            .with_file_tools()
            .build(ToolContext::new(tmp.path().to_path_buf()));
        let catalog = registry.to_api_tools();
        let policy = super::super::tool_catalog::ToolSurfacePolicy::new(
            registry,
            Some(catalog),
            AppMode::Agent,
            &std::collections::HashSet::new(),
            false,
            Some(vec!["read".to_string()]),
            None,
            None,
            super::super::tool_catalog::ToolMode::Direct,
        );
        engine
            .record_current_tool_guidance(
                &policy,
                &policy.catalog,
                &policy.active_names,
                AppMode::Agent,
            )
            .await;
        let body = engine
            .session
            .messages
            .iter()
            .rev()
            .find_map(tool_guidance_body)
            .expect("guidance recorded")
            .to_string();
        assert!(body.contains("`read`"), "{body}");
        assert!(
            !body.contains("`edit`") && !body.contains("`write`"),
            "{body}"
        );
        engine
            .record_current_tool_guidance(
                &policy,
                &policy.catalog,
                &policy.active_names,
                AppMode::Agent,
            )
            .await;
        let count = engine
            .session
            .messages
            .iter()
            .filter(|message| tool_guidance_body(message).is_some())
            .count();
        assert_eq!(count, 1, "unchanged guidance is recorded once");
    }
}
