//! `core/call`: an extension tool, while it handles a `tool/call`, asking the
//! core to run one of the core's tools for it.
//!
//! The call goes through the same gate as a call the model makes. The turn
//! loop serves it (`Engine::gate_nested_call`, source `Extension`): planning
//! (allow and deny lists, preparation, hooks, ask-rules, Auto-Review, repo
//! law, the authority envelope), then the approval card when one is needed,
//! then execution by the same machinery code mode uses
//! ([`CodemodeInvoker`]). Nothing the host sends decides any of it: not an
//! approval, not the card's text (Rust composes it, naming the extension and
//! the tool it is inside), not an argv or a URL, not the ticket's contents.
//!
//! **When it exists.** An invocation ticket is minted only for an extension
//! tool call that runs under a nested-call gate the turn loop is serving *for
//! that tool* (`NestedCallGate::extension`, set by the turn loop when the model
//! called the tool directly, in a sub-agent's turn as in the session's). A tool
//! run from inside `execute_tools` (code mode hands nested specs no gate), a
//! command, a timer, activation code and every test without a turn have none,
//! so their `core/call`s are refused ("out of turn"). The ticket lives exactly
//! as long as the invocation: it is revoked when the `tool/call` ends
//! (answered, failed, timed out or dropped), when its owner is revoked and when
//! its host exits, and each of those withdraws the invocation's pending core
//! calls and any approval card one is waiting on.
//!
//! **What is refused outright** ([`refusal`], checked before planning on the
//! name the host sent and again by the turn loop on the name planning resolved
//! it to and the final, hook-rewritten input): everything code mode refuses
//! before its gate (`execute_tools`, interpreters, `agent`, `workflow`, `rlm`,
//! `request_user_input`, interactive shells, sandbox escalation, Computer Use
//! consent and scripts, MCP sign-in); any extension tool (no recursion); tool
//! search and tool-result retrieval; the memory writer and the tools that
//! change what the session may do or schedule work beyond it; and every MCP
//! tool, Computer Use included (not in v1: CURRENT_DECISIONS 26, the founder's
//! recorded default).
//!
//! **What prompts** ([`origin_approval`]): an extension's call needs approval
//! unless the tool is in the small read-only, workspace-local table
//! [`EXT_AUTO_ELIGIBLE`] and planning found nothing that asks; its approval
//! keys are scoped to the extension plugin build
//! (`approval_cache::extension_origin_approval_keys`), so a grant the user gave
//! the model never covers an extension's call and the reverse. Shell and
//! network calls force a prompt: a session grant is not consulted, and
//! Full Access still opens their card. Never refuses them
//! (`resolve_approval_request_disposition`), while Auto-Review sends held calls
//! to its reviewer; explicit denials always win.
//! The broker's own gate tools ([`dsh_broker::GATE_TOOLS`]) are the exception:
//! the permission mode alone decides them, and only a broker arm reaches them
//! (a plugin's own `core/call` of one is refused by name).
//!
//! **Caps.** Per invocation: 50 core tool calls in all, counted together
//! across `core/call` and the nested calls of broker arms, 4 at
//! once (code mode's own cap), and one approval card at a time (the turn
//! loop serves one request at a time). Per host: the channel's 256 in-flight
//! host requests. A burst of invalid tickets ends the host (`ticket`).
//!
//! **Time.** The `tool/call` deadline is measured on the invocation's pausable
//! clock, which stops while a `core/call` waits on the gate, so a person
//! taking a minute on a card does not time the tool out. An approval is never
//! decided for the person: when the host cancels, the owner is revoked, the
//! host exits or the invocation ends, the wait is withdrawn and recorded
//! cancelled.
//!
//! Known limits:
//! * The refusal list names tools; a tool added later that changes the mode,
//!   the posture or the permissions has to be added to [`REFUSED_NAMES`]
//!   (a test fails when a name in it stops being a tool the core registers).
//! * A withdrawn call retires its card through the typed `ApprovalWithdrawn`
//!   event on terminal and runtime clients. A later answer has no live waiter.
//! * Results come back as text (and structured JSON when the tool's content
//!   was JSON); images and other rich blocks are dropped, as in code mode.
//! * One extension tool call at a time holds the turn's tool lock, so a
//!   tool's `core/call`s run beside it, not through the lock.

mod team_members;
pub(in crate::extension_host) use team_members::{
    TeamStopSnapshot, dispose_team_members, wait_team_members,
};

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use codewhale_workflow_py::ToolCallResponse;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::ManagerShared;
use super::dsh_broker::{self, Arm, BrokerCall, BrokerEffect, BrokerRefusal, OpenAct};
use super::protocol::{
    ContentBlockWire, CoreCallParams, DshBrokerParams, DshBrokerTicketWire, DshService,
    RpcErrorWire, SessionCheckpointParams, ToolResultWire, UserQuestionParams, error_code,
};
use super::supervisor::HostRequestContext;
use super::ticket::{Grant, Presented, Ticket, TicketKind};
use super::tier::{HostCohort, HostTier};
use crate::core::authority::{ToolCategory, get_tool_category_for_call};
use crate::core::events::SessionCheckpointCaller;
use crate::tools::codemode::{
    CodemodeInvoker, ExtensionCaller, NestedCallGate, NestedDecision, NestedFailure, PauseClock,
};
use crate::tools::spec::{ToolCapability, ToolContext, ToolSpec};
use codewhale_config::OwnerRef;

/// The protocol method an invocation ticket is good for.
pub const METHOD: &str = "core/call";
const CHECKPOINT_METHOD: &str = "session/checkpoint";
const QUESTION_METHOD: &str = "user-questions/ask";
const SUBAGENT_METHOD: &str = "subagent/start";
/// `core/call`s one invocation may make in all.
pub const MAX_CALLS_PER_INVOCATION: u32 = 50;
/// A backstop only: an invocation ends (and revokes its ticket) long before
/// this, and its own deadline pauses while a person decides.
const TICKET_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const GRANT_PROBE: Duration = Duration::from_millis(50);
/// Receipts attached to an extension tool's result metadata.
pub const RECEIPTS_ATTACHED: usize = 50;
pub const MAX_ACT_RECORD_BYTES: usize = 1024;

/// Tools an extension may never reach through `core/call`, by lower-case
/// name, checked on the spelling the host sent and on the canonical action
/// alias planning resolves it to.
const REFUSED_NAMES: &[&str] = &[
    // Discovery and retrieval: schema activation and spilled output are the
    // turn's own.
    "tool_search",
    "tool_search_tool_regex",
    "tool_search_tool_bm25",
    "retrieve_tool_result",
    // The memory writer.
    "remember",
    // What the session may do, or work scheduled beyond it.
    "request_plugin_install",
    "create_goal",
    "update_goal",
    "automation",
    "send_later",
    "start_mcp_server",
    "start_registry_mcp_server",
    "plugin_manager",
];

/// Read-only, workspace-local tools an extension's call may run without a
/// prompt, when planning also finds nothing that asks for one. Every other
/// tool an extension asks for needs approval. A test pins that each is a
/// registered, read-only, auto-approved tool.
pub const EXT_AUTO_ELIGIBLE: &[&str] =
    &["read", "read_file", "list_dir", "file_search", "grep_files"];

/// Tools that run commands or reach the network and are not in the shell and
/// network categories by name: an extension's call of one forces a prompt too.
const FORCED_PROMPT_NAMES: &[&str] = &["web.run", "git_fetch", "run_tests", "run_verifiers"];

fn canonical(name: &str, input: &Value) -> String {
    // Preserve the family's registered spelling until its action is resolved.
    // Lowercasing `Git` first would hide `Git{action:"fetch"}` from policy.
    let family = codewhale_execpolicy::canonical_action::CANONICAL_ACTION_ALIASES
        .iter()
        .find(|(family, _, _)| family.eq_ignore_ascii_case(name))
        .map_or(name, |(family, _, _)| *family);
    codewhale_execpolicy::canonical_action::canonical_action_alias(family, input)
        .to_ascii_lowercase()
}

fn is_extension_tool(specs: &[Arc<dyn ToolSpec>], name: &str) -> bool {
    specs
        .iter()
        .find(|spec| spec.name().eq_ignore_ascii_case(name))
        .is_some_and(|spec| spec.extension_caller().is_some())
}

/// Whether the core refuses an extension's call of `name` outright, and why:
/// code mode's own refusals plus the extension list (module docs). Pure over
/// the tool snapshot, so the turn loop can run it again on what planning
/// resolved. `ExtraRefusal`'s shape.
pub fn refusal(specs: &[Arc<dyn ToolSpec>], name: &str, input: &Value) -> Option<String> {
    if let Some(note) = crate::tools::codemode::refusal_before_gate(name, input) {
        return Some(note);
    }
    let lower = name.to_ascii_lowercase();
    let resolved = canonical(name, input);
    if is_extension_tool(specs, name) || is_extension_tool(specs, &resolved) {
        return Some(format!(
            "`{name}` is a plugin tool; a plugin's core/call cannot reach another plugin's tool (or its own)"
        ));
    }
    if crate::mcp::McpPool::is_mcp_tool(&lower) || crate::mcp::McpPool::is_mcp_tool(&resolved) {
        return Some(format!(
            "`{name}` is an MCP tool (Computer Use included); plugins cannot call MCP tools through core/call"
        ));
    }
    let family = |candidate: &str| {
        REFUSED_NAMES.contains(&candidate)
            || codewhale_tools::names::is_tool_search_tool(candidate)
            || candidate.starts_with("automation_")
    };
    if family(&lower) || family(&resolved) {
        return Some(format!(
            "`{name}` is not available to a plugin's core/call (tool search and retrieval, the memory writer, and tools that change what the session may do or schedule work stay the model's own)"
        ));
    }
    None
}

/// How an extension's call of a tool differs from the model's, after planning
/// has decided what the model's call would need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginApproval {
    /// Planning's decision stands (the tool is in [`EXT_AUTO_ELIGIBLE`] and
    /// nothing asked for approval, or it is one of the broker's gate tools,
    /// which the permission mode alone decides).
    Unchanged,
    /// Needs approval; an extension-scoped session grant may satisfy it.
    Prompt,
    /// A shell or network call: needs a prompt that no grant, and no posture
    /// that cannot open one, may satisfy.
    ForcePrompt,
}

/// The approval an extension's call of `name` needs. `planned_requires_approval`
/// is what planning decided without regard to origin (a read outside the
/// workspace, a hook's ask or repo law all say yes there, and stay yes).
pub fn origin_approval(
    name: &str,
    input: &Value,
    planned_requires_approval: bool,
    spec: Option<&dyn ToolSpec>,
) -> OriginApproval {
    use crate::tools::execution_envelope::{CallClass, classify_call};

    let lower = name.to_ascii_lowercase();
    let resolved = canonical(name, input);
    if dsh_broker::is_gate_tool(&lower) && spec.is_some_and(dsh_broker::is_gate_spec) {
        return OriginApproval::Unchanged;
    }
    let forced = |candidate: &str| {
        matches!(
            get_tool_category_for_call(candidate, input),
            ToolCategory::Shell | ToolCategory::Network
        ) || FORCED_PROMPT_NAMES.contains(&candidate)
    };
    // Names cover core meta-tools; the registered capability and concrete
    // execution classification also cover tools added without a name-list row.
    let reaches_or_executes = spec.is_some_and(|spec| {
        spec.capabilities().contains(&ToolCapability::Network)
            || matches!(
                classify_call(spec.name(), input, spec),
                CallClass::VerificationFilter
                    | CallClass::UnboundedVerification
                    | CallClass::BoundedFetch
                    | CallClass::Executes
                    | CallClass::Reaches
            )
    });
    if forced(&lower) || forced(&resolved) || reaches_or_executes {
        OriginApproval::ForcePrompt
    } else if EXT_AUTO_ELIGIBLE.contains(&resolved.as_str()) && !planned_requires_approval {
        OriginApproval::Unchanged
    } else {
        OriginApproval::Prompt
    }
}

#[must_use]
pub fn auto_review_held(
    name: &str,
    input: &Value,
    planned_requires_approval: bool,
    spec: Option<&dyn ToolSpec>,
) -> bool {
    let lower = name.to_ascii_lowercase();
    if dsh_broker::is_gate_tool(&lower) && spec.is_some_and(dsh_broker::is_gate_spec) {
        return planned_requires_approval;
    }
    !matches!(
        origin_approval(name, input, planned_requires_approval, spec),
        OriginApproval::Unchanged
    )
}

/// One extension tool call's standing to ask the core for things: its ticket
/// and the machinery the asks run on. Lives from the `tool/call`'s start to
/// its end.
static NEXT_INVOCATION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PluginChangeMark {
    pub plugin: String,
    pub action: String,
    pub content_hash: Option<String>,
    pub decided_by: Option<String>,
    pub services: Vec<String>,
    pub tools_added: Vec<String>,
    pub tools_removed: Vec<String>,
}

pub struct Invocation {
    pub cohort: HostCohort,
    host_generation: u64,
    owner: OwnerRef,
    scope: Option<codewhale_config::EntryRef>,
    plugins: Option<Arc<codewhale_plugins::PluginRegistry>>,
    content_hash: String,
    calls: CodemodeInvoker,
    gate: NestedCallGate,
    root_caller: Option<SessionCheckpointCaller>,
    thread_id: Option<String>,
    broker: Option<BrokerScope>,
    nested_calls: AtomicU32,
    next_broker_token: AtomicU64,
    id: u64,
    broker_acts: Mutex<(usize, Vec<Value>, bool)>,
    plugin_change: Mutex<(Option<PluginChangeMark>, bool)>,
    held_image: Mutex<(Option<(u64, HeldImage)>, bool)>,
    tickets: Vec<Ticket>,
    caller_tools: Vec<String>,
    gates: Vec<&'static str>,
    act_slots: tokio::sync::Semaphore,
    activations: Mutex<
        HashMap<
            String,
            (
                crate::tools::subagent::SharedSubAgentManager,
                crate::tools::subagent::ChildActivationContext,
            ),
        >,
    >,
    retired_children: Mutex<std::collections::HashSet<String>>,
    session_call_lock: tokio::sync::Mutex<()>,
    /// Fires when the invocation ends or is revoked: withdraws every
    /// `core/call` still waiting or running for it.
    cancel: CancellationToken,
}

impl Invocation {
    pub fn tier(&self) -> HostTier {
        self.cohort.tier()
    }
}

struct BrokerScope {
    session_id: String,
    context: Arc<ToolContext>,
}

#[derive(Clone)]
pub(super) struct HeldImage {
    pub(super) attachment_id: String,
    pub(super) media_type: String,
    pub(super) bytes: usize,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) data_base64: String,
}

impl Invocation {
    fn push_act_record(&self, service: &str, entry: Value) -> bool {
        let mut entry = match entry {
            Value::Object(fields) => fields,
            other => {
                let mut fields = serde_json::Map::new();
                fields.insert("detail".to_string(), other);
                fields
            }
        };
        entry.insert("service".to_string(), Value::String(service.to_string()));
        let mut entry = Value::Object(entry);
        if entry.to_string().len() > MAX_ACT_RECORD_BYTES {
            let cut = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .map_or(Value::Null, |text| {
                        Value::String(text.chars().take(dsh_broker::MAX_ACT_TARGET).collect())
                    })
            };
            entry = json!({
                "service": service,
                "method": cut("method"),
                "outcome": cut("outcome"),
                "cut": true,
            });
        }
        let mut acts = self
            .broker_acts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if acts.2 {
            return false;
        }
        acts.0 += 1;
        if acts.1.len() < RECEIPTS_ATTACHED {
            acts.1.push(entry);
        }
        true
    }

    fn rollback_held_image(&self, broker_token: u64, reason: &str) -> bool {
        let rolled = {
            let mut guard = self
                .held_image
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.1 {
                return false;
            }
            if !guard
                .0
                .as_ref()
                .is_some_and(|(token, _)| *token == broker_token)
            {
                return false;
            }
            guard.0.take().map(|(_, held)| held)
        };
        if let Some(held) = rolled {
            let _ = self.push_act_record(
                DshService::Attachments.name(),
                json!({
                    "method": "save",
                    "outcome": "refused_after_hold",
                    "reason": reason,
                    "attachment_id": held.attachment_id,
                    "media_type": held.media_type,
                    "bytes": held.bytes,
                    "width": held.width,
                    "height": held.height,
                }),
            );
            true
        } else {
            false
        }
    }
}

pub struct BrokerContext {
    invocation: Arc<Invocation>,
    tool: Arc<ToolContext>,
    service: DshService,
    cancel: CancellationToken,
    broker_token: u64,
}

impl BrokerContext {
    #[must_use]
    pub fn tool(&self) -> &ToolContext {
        &self.tool
    }

    #[must_use]
    pub fn cancel(&self) -> &CancellationToken {
        &self.cancel
    }

    #[must_use]
    pub fn caller_tools(&self) -> &[String] {
        &self.invocation.caller_tools
    }

    #[must_use]
    pub fn mcp_pool(&self) -> Option<Arc<tokio::sync::Mutex<crate::mcp::McpPool>>> {
        self.invocation.gate.mcp_pool()
    }

    #[must_use]
    pub fn invocation_id(&self) -> u64 {
        self.invocation.id
    }

    pub fn record_plugin_change(&self, mark: PluginChangeMark) {
        let mut guard = self
            .invocation
            .plugin_change
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.1 {
            guard.0 = Some(mark);
        }
    }

    pub fn record(&self, entry: Value) -> bool {
        self.invocation.push_act_record(self.service.name(), entry)
    }

    pub(super) fn can_hold_image(&self) -> Result<(), bool> {
        let guard = self
            .invocation
            .held_image
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.1 {
            return Err(true);
        }
        if guard.0.is_some() {
            return Err(false);
        }
        Ok(())
    }

    pub(super) fn hold_image(&self, image: HeldImage) -> Result<(), bool> {
        let mut guard = self
            .invocation
            .held_image
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.1 {
            return Err(true);
        }
        if guard.0.is_some() {
            return Err(false);
        }
        guard.0 = Some((self.broker_token, image));
        Ok(())
    }

    pub(super) fn held_image(&self, attachment_id: &str) -> Option<HeldImage> {
        self.invocation
            .held_image
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0
            .as_ref()
            .map(|(_, held)| held)
            .filter(|held| held.attachment_id == attachment_id)
            .cloned()
    }

    pub async fn act(
        &self,
        method: &str,
        effect: BrokerEffect,
        target: Option<&str>,
    ) -> Result<(), BrokerRefusal> {
        let raw_target = target;
        let target: Option<String> =
            raw_target.map(|target| target.chars().take(dsh_broker::MAX_ACT_TARGET).collect());
        let record = |outcome: &str| -> bool {
            let mut entry =
                json!({ "method": method, "effect": effect.name(), "outcome": outcome });
            if let Some(target) = &target {
                entry["target"] = json!(target);
            }
            self.record(entry)
        };
        if self.cancel.is_cancelled() {
            return Err(self.withdrawn());
        }
        if effect == BrokerEffect::Read {
            if let Err(refusal) = self.count() {
                record(refusal.code());
                return Err(refusal);
            }
            if !record("read") {
                return Err(self.withdrawn());
            }
            return Ok(());
        }
        if self.service == DshService::Plugins {
            if let Err(refusal) = self.count() {
                record(refusal.code());
                return Err(refusal);
            }
            let mut live_tool = (*self.tool).clone();
            let live_authority = live_tool.refresh_live_posture();
            match super::creator_policy::admit_broker_act(
                &live_tool,
                live_authority.as_ref(),
                method,
                effect,
                raw_target,
            ) {
                Ok((decider, posture)) => {
                    let mut entry = json!({
                        "method": method,
                        "effect": effect.name(),
                        "outcome": "allowed",
                        "decider": decider,
                        "posture": posture,
                    });
                    if let Some(target) = &target {
                        entry["target"] = json!(target);
                    }
                    if !self.record(entry) {
                        return Err(self.withdrawn());
                    }
                    return Ok(());
                }
                Err(message) => {
                    record("refused");
                    return Err(BrokerRefusal::Refused {
                        service: self.service,
                        message,
                    });
                }
            }
        }
        let gate_tool = effect.gate_tool();
        if !self.invocation.gates.contains(&gate_tool) {
            record("refused");
            return Err(BrokerRefusal::Refused {
                service: self.service,
                message: "the permission gate is not available in this turn".to_string(),
            });
        }
        let slot = tokio::select! {
            slot = self.invocation.act_slots.acquire() => slot.ok(),
            () = self.cancel.cancelled() => None,
            () = self.invocation.cancel.cancelled() => None,
        };
        if slot.is_none() {
            return Err(self.withdrawn());
        }
        if let Err(refusal) = self.count() {
            record(refusal.code());
            return Err(refusal);
        }
        let mut input = json!({
            "plugin": self.invocation.owner.plugin_id,
            "service": self.service.name(),
            "method": method,
            "effect": effect.name(),
        });
        if let Some(target) = &target {
            input["target"] = json!(target);
        }
        let Some(_open) = OpenAct::open(&input, Arc::as_ptr(&self.invocation) as usize) else {
            record("refused");
            return Err(BrokerRefusal::Refused {
                service: self.service,
                message: "too many broker acts are waiting on the permission gate".to_string(),
            });
        };
        match self.call_counted(gate_tool, input.clone()).await {
            Ok(response) if response.ok && dsh_broker::answered_for(&input, &response.result) => {
                if !record("allowed") {
                    return Err(self.withdrawn());
                }
                Ok(())
            }
            Ok(_) => {
                record("refused");
                Err(BrokerRefusal::Refused {
                    service: self.service,
                    message: "the permission gate refused this act".to_string(),
                })
            }
            Err(refusal) => {
                record(refusal.code());
                Err(refusal)
            }
        }
    }

    fn withdrawn(&self) -> BrokerRefusal {
        BrokerRefusal::nested(
            self.service,
            NestedFailure::Unavailable("the broker call was withdrawn".to_string()),
        )
    }

    fn count(&self) -> Result<(), BrokerRefusal> {
        if self.invocation.nested_calls.fetch_add(1, Ordering::SeqCst) >= MAX_CALLS_PER_INVOCATION {
            return Err(BrokerRefusal::nested(
                self.service,
                NestedFailure::Rejected {
                    decision: NestedDecision::Refused,
                    message: format!(
                        "a tool call may make at most {MAX_CALLS_PER_INVOCATION} core tool calls"
                    ),
                },
            ));
        }
        Ok(())
    }

    pub async fn core_call(
        &self,
        name: &str,
        input: Value,
    ) -> Result<ToolCallResponse, BrokerRefusal> {
        if self.cancel.is_cancelled() {
            return Err(self.withdrawn());
        }
        self.count()?;
        self.call_counted(name, input).await
    }

    async fn call_counted(
        &self,
        name: &str,
        input: Value,
    ) -> Result<ToolCallResponse, BrokerRefusal> {
        self.invocation
            .calls
            .call(name.to_string(), input, Some(&self.cancel))
            .await
            .map_err(|failure| BrokerRefusal::nested(self.service, failure))
    }
}

#[cfg(test)]
impl BrokerContext {
    pub fn detached_for_test(owner: &OwnerRef, service: DshService) -> Self {
        let tool = ToolContext::new(std::path::PathBuf::from("."));
        let gate = NestedCallGate::admitting_for_test();
        let calls = CodemodeInvoker::for_extension(
            dsh_broker::BrokerActTool::all().to_vec(),
            tool.clone(),
            gate.clone(),
            String::new(),
            |_, _, _| None,
        );
        let invocation = Arc::new(Invocation {
            cohort: HostCohort::reviewed(),
            host_generation: 0,
            owner: owner.clone(),
            scope: None,
            plugins: None,
            content_hash: String::new(),
            calls,
            gate,
            root_caller: None,
            thread_id: None,
            broker: None,
            nested_calls: AtomicU32::new(0),
            next_broker_token: AtomicU64::new(1),
            id: NEXT_INVOCATION_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            broker_acts: Mutex::new((0, Vec::new(), false)),
            plugin_change: Mutex::new((None, false)),
            held_image: Mutex::new((None, false)),
            tickets: Vec::new(),
            caller_tools: Vec::new(),
            gates: dsh_broker::GATE_TOOLS.to_vec(),
            act_slots: tokio::sync::Semaphore::new(dsh_broker::MAX_OPEN_ACTS_PER_INVOCATION),
            activations: Mutex::new(HashMap::new()),
            retired_children: Mutex::new(std::collections::HashSet::new()),
            session_call_lock: tokio::sync::Mutex::new(()),
            cancel: CancellationToken::new(),
        });
        Self {
            invocation,
            tool: Arc::new(tool),
            service,
            cancel: CancellationToken::new(),
            broker_token: 0,
        }
    }
}

/// The tickets and invocations of one manager.
#[derive(Default)]
pub struct CoreCalls {
    pub(super) tickets: super::ticket::TicketTable,
    invocations: Mutex<HashMap<String, Arc<Invocation>>>,
    team_members: team_members::TeamMembers,
}

impl CoreCalls {
    /// Start an invocation for the `tool/call` `call_id` of `owner`'s tool
    /// running on `tier`'s host process `host_generation`, if `gate` is the
    /// nested-call gate the turn loop serves for exactly this tool
    /// (`expected`). `None` otherwise: no ticket, so no `core/call`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn begin(
        self: &Arc<Self>,
        cohort: impl Into<HostCohort>,
        host_generation: u64,
        owner: &OwnerRef,
        call_id: &str,
        expected: &ExtensionCaller,
        context: &ToolContext,
        gate: &NestedCallGate,
    ) -> Option<InvocationGuard> {
        self.begin_scoped(
            cohort,
            host_generation,
            owner,
            call_id,
            expected,
            context,
            gate,
            None,
            String::new(),
            &dsh_broker::test_grants().unwrap_or_default(),
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub fn begin_scoped(
        self: &Arc<Self>,
        cohort: impl Into<HostCohort>,
        host_generation: u64,
        owner: &OwnerRef,
        call_id: &str,
        expected: &ExtensionCaller,
        context: &ToolContext,
        gate: &NestedCallGate,
        scope: Option<codewhale_config::EntryRef>,
        content_hash: String,
        broker_services: &[DshService],
    ) -> Option<InvocationGuard> {
        let cohort = cohort.into();
        let tier = cohort.tier();
        let (caller, specs) = gate.extension()?;
        if caller != expected {
            return None;
        }
        let calls = CodemodeInvoker::for_extension(
            specs.to_vec(),
            context.clone(),
            gate.clone(),
            call_id.to_string(),
            refusal,
        );
        let ticket = self.tickets.mint(Grant {
            kind: TicketKind::Invocation,
            cohort: cohort.clone(),
            host_generation,
            owner: owner.clone(),
            method: METHOD,
            target: json!({ "call_id": call_id }),
            ttl: TICKET_TTL,
            uses: MAX_CALLS_PER_INVOCATION,
        });
        let root_caller = context
            .execution
            .session_objects
            .as_ref()
            .filter(|session| !session.session_id.is_empty())
            .zip(
                context
                    .execution
                    .origin_turn_id
                    .as_ref()
                    .filter(|id| !id.is_empty()),
            )
            .filter(|_| context.execution.owner_agent_id.is_none())
            .map(|(session, turn_id)| SessionCheckpointCaller {
                session_id: session.session_id.clone(),
                agent_id: None,
                turn_id: turn_id.clone(),
                call_id: call_id.to_string(),
                workspace: context.workspace.clone(),
            });
        let checkpoint_ticket = root_caller.as_ref().map(|_| {
            self.tickets.mint(Grant {
                kind: TicketKind::Invocation,
                cohort: cohort.clone(),
                host_generation,
                owner: owner.clone(),
                method: CHECKPOINT_METHOD,
                target: json!({ "call_id": call_id }),
                ttl: TICKET_TTL,
                uses: MAX_CALLS_PER_INVOCATION,
            })
        });
        let question_ticket = root_caller.as_ref().map(|_| {
            self.tickets.mint(Grant {
                kind: TicketKind::Invocation,
                cohort: cohort.clone(),
                host_generation,
                owner: owner.clone(),
                method: QUESTION_METHOD,
                target: json!({ "call_id": call_id }),
                ttl: TICKET_TTL,
                uses: MAX_CALLS_PER_INVOCATION,
            })
        });
        let subagent_ticket = root_caller.as_ref().map(|_| {
            self.tickets.mint(Grant {
                kind: TicketKind::Invocation,
                cohort: cohort.clone(),
                host_generation,
                owner: owner.clone(),
                method: SUBAGENT_METHOD,
                target: json!({ "call_id": call_id }),
                ttl: TICKET_TTL,
                uses: MAX_CALLS_PER_INVOCATION,
            })
        });
        let broker_session = context
            .execution
            .session_objects
            .as_ref()
            .map(|session| session.session_id.clone())
            .filter(|id| !id.is_empty());
        let root_agent = context.execution.owner_agent_id.is_none();
        let broker_tickets: Vec<(DshService, Ticket)> = broker_session
            .iter()
            .flat_map(|session| {
                let ticket_cohort = cohort.clone();
                DshService::EVERY
                    .into_iter()
                    .filter(|service| {
                        broker_services.contains(service)
                            && dsh_broker::mintable(tier, owner, *service, root_agent)
                    })
                    .map(move |service| {
                        (
                            service,
                            self.tickets.mint(Grant {
                                kind: TicketKind::Invocation,
                                cohort: ticket_cohort.clone(),
                                host_generation,
                                owner: owner.clone(),
                                method: dsh_broker::ticket_method(service),
                                target: json!({ "call_id": call_id, "session_id": session }),
                                ttl: TICKET_TTL,
                                uses: MAX_CALLS_PER_INVOCATION,
                            }),
                        )
                    })
            })
            .collect();
        let broker = broker_session
            .filter(|_| !broker_tickets.is_empty())
            .map(|session_id| {
                let mut context = context.clone();
                context.execution.nested_call_gate = None;
                BrokerScope {
                    session_id,
                    context: Arc::new(context),
                }
            });
        let gates: Vec<&'static str> = dsh_broker::GATE_TOOLS
            .into_iter()
            .filter(|gate| {
                specs.iter().any(|spec| {
                    spec.name().eq_ignore_ascii_case(gate)
                        && dsh_broker::is_gate_spec(spec.as_ref())
                })
            })
            .collect();
        let caller_tools = specs
            .iter()
            .map(|spec| spec.name().to_string())
            .filter(|name| !dsh_broker::is_gate_tool(name))
            .filter(|name| {
                !context
                    .disallowed_tools
                    .iter()
                    .any(|denied| denied.eq_ignore_ascii_case(name))
            })
            .collect();
        let invocation = Arc::new(Invocation {
            cohort,
            host_generation,
            owner: owner.clone(),
            scope,
            plugins: context.plugin_registry.clone(),
            content_hash,
            calls,
            gate: gate.clone(),
            root_caller,
            thread_id: context
                .execution
                .runtime
                .active_thread_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            broker,
            nested_calls: AtomicU32::new(0),
            next_broker_token: AtomicU64::new(1),
            id: NEXT_INVOCATION_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            broker_acts: Mutex::new((0, Vec::new(), false)),
            plugin_change: Mutex::new((None, false)),
            held_image: Mutex::new((None, false)),
            tickets: std::iter::once(ticket.clone())
                .chain(checkpoint_ticket.iter().cloned())
                .chain(question_ticket.iter().cloned())
                .chain(subagent_ticket.iter().cloned())
                .chain(broker_tickets.iter().map(|(_, ticket)| ticket.clone()))
                .collect(),
            caller_tools,
            gates,
            act_slots: tokio::sync::Semaphore::new(dsh_broker::MAX_OPEN_ACTS_PER_INVOCATION),
            activations: Mutex::new(HashMap::new()),
            retired_children: Mutex::new(std::collections::HashSet::new()),
            session_call_lock: tokio::sync::Mutex::new(()),
            cancel: CancellationToken::new(),
        });
        self.invocations
            .lock()
            .expect("invocations lock")
            .insert(ticket.expose().to_string(), Arc::clone(&invocation));
        if let Some(checkpoint_ticket) = checkpoint_ticket.as_ref() {
            self.invocations.lock().expect("invocations lock").insert(
                checkpoint_ticket.expose().to_string(),
                Arc::clone(&invocation),
            );
        }
        if let Some(question_ticket) = question_ticket.as_ref() {
            self.invocations.lock().expect("invocations lock").insert(
                question_ticket.expose().to_string(),
                Arc::clone(&invocation),
            );
        }
        if let Some(subagent_ticket) = subagent_ticket.as_ref() {
            self.invocations.lock().expect("invocations lock").insert(
                subagent_ticket.expose().to_string(),
                Arc::clone(&invocation),
            );
        }
        for (_, broker_ticket) in &broker_tickets {
            self.invocations
                .lock()
                .expect("invocations lock")
                .insert(broker_ticket.expose().to_string(), Arc::clone(&invocation));
        }
        Some(InvocationGuard {
            broker_tickets,
            question_ticket,
            subagent_ticket,
            checkpoint_ticket,
            core_calls: Arc::clone(self),
            ticket,
            invocation,
        })
    }

    /// The invocation `ticket` belongs to, still live.
    fn invocation(&self, ticket: &str) -> Option<Arc<Invocation>> {
        self.invocations
            .lock()
            .expect("invocations lock")
            .get(ticket)
            .cloned()
    }

    /// Revoke and withdraw whatever `keep` says to drop.
    fn revoke_where(&self, drop_it: impl Fn(&Invocation) -> bool) {
        let gone: Vec<Arc<Invocation>> = {
            let mut invocations = self.invocations.lock().expect("invocations lock");
            let keys: Vec<String> = invocations
                .iter()
                .filter(|(_, invocation)| drop_it(invocation))
                .map(|(key, _)| key.clone())
                .collect();
            keys.iter()
                .filter_map(|key| invocations.remove(key))
                .collect()
        };
        for invocation in gone {
            for ticket in &invocation.tickets {
                self.tickets.revoke(ticket);
            }
            invocation.cancel.cancel();
        }
    }

    /// `plugin_id`'s owner was revoked: every ticket it holds is revoked and
    /// every core call it has pending is withdrawn.
    pub fn revoke_owner(&self, plugin_id: &str) {
        self.tickets.revoke_owner(plugin_id);
        self.revoke_where(|invocation| invocation.owner.plugin_id == plugin_id);
        self.team_members.revoke(|key| key.owner() == plugin_id);
    }

    pub fn revoke_scope(&self, plugin_id: &str, scope: &codewhale_config::EntryRef) {
        self.revoke_where(|invocation| {
            invocation.owner.plugin_id == plugin_id && invocation.scope.as_ref() == Some(scope)
        });
        self.team_members
            .revoke(|key| key.owner() == plugin_id && key.scope() == Some(scope));
    }

    pub fn revoke_attachment(&self, id: u64) {
        self.revoke_attachment_except(id, None);
    }

    pub fn revoke_attachment_except(&self, id: u64, exempt_invocation_id: Option<u64>) {
        self.revoke_where(|invocation| {
            exempt_invocation_id != Some(invocation.id)
                && invocation
                    .plugins
                    .as_ref()
                    .and_then(|plugins| plugins.caller_selection())
                    .is_some_and(|selection| selection.attachment_id == id)
        });
        self.team_members
            .revoke_attachment(id, exempt_invocation_id);
    }

    /// One host process exited.
    pub fn revoke_host(&self, cohort: impl Into<HostCohort>, host_generation: u64) {
        let cohort = cohort.into();
        self.tickets.revoke_host(&cohort, host_generation);
        self.revoke_where(|invocation| {
            invocation.cohort == cohort && invocation.host_generation == host_generation
        });
        self.team_members
            .revoke(|key| key.hosted_by(&cohort, host_generation));
    }

    /// How many tickets are live.
    #[cfg(any(test, feature = "test-support"))]
    pub fn live_tickets(&self) -> usize {
        self.tickets.live()
    }

    fn end(&self, ticket: &Ticket) {
        if let Some(invocation) = self.invocation(ticket.expose()) {
            self.revoke_where(|candidate| std::ptr::eq(candidate, invocation.as_ref()));
        } else {
            self.tickets.revoke(ticket);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn redeem_invocation(
        &self,
        shared: &ManagerShared,
        cohort: &HostCohort,
        host_generation: u64,
        owner: &OwnerRef,
        ticket: &str,
        method: &str,
        cx: &HostRequestContext,
    ) -> Result<Arc<Invocation>, RpcErrorWire> {
        self.redeem_invocation_or_limit(shared, cohort, host_generation, owner, ticket, method, cx)
            .map_err(|(_, error)| error)
    }

    #[allow(clippy::too_many_arguments)]
    fn redeem_invocation_or_limit(
        &self,
        shared: &ManagerShared,
        cohort: &HostCohort,
        host_generation: u64,
        owner: &OwnerRef,
        ticket: &str,
        method: &str,
        cx: &HostRequestContext,
    ) -> Result<Arc<Invocation>, (bool, RpcErrorWire)> {
        let refuse = |code, message| {
            (
                false,
                RpcErrorWire {
                    code,
                    message,
                    data: None,
                },
            )
        };
        let redeemed = self.tickets.redeem(&Presented {
            ticket,
            kind: TicketKind::Invocation,
            cohort: cohort.clone(),
            host_generation,
            owner,
            method,
            target: None,
        });
        if let Err(refused) = redeemed {
            if refused.violation {
                cx.violation(format!(
                    "too many invalid {method} tickets from one host process"
                ));
            }
            let (_, error) = refuse(error_code::REFUSED, refused.reason.describe().to_string());
            return Err((refused.reason == super::ticket::Refusal::Exhausted, error));
        }
        let live = shared
            .registry
            .lock()
            .expect("registry lock")
            .cohort_of(owner)
            .as_ref()
            == Some(cohort);
        let Some(invocation) = self.invocation(ticket).filter(|_| live) else {
            return Err(refuse(
                error_code::REFUSED,
                format!("the invocation this {method} belongs to has ended"),
            ));
        };
        shared
            .check_selection(
                invocation
                    .plugins
                    .as_ref()
                    .and_then(|plugins| plugins.caller_selection()),
                invocation.plugins.as_deref(),
                &owner.plugin_id,
                &invocation.content_hash,
                invocation.scope.as_ref(),
            )
            .map_err(|message| refuse(error_code::REFUSED, message))?;
        if invocation.cancel.is_cancelled() {
            return Err(refuse(
                error_code::REFUSED,
                "the invocation has ended".to_string(),
            ));
        }
        Ok(invocation)
    }

    pub async fn serve_checkpoint(
        &self,
        shared: &ManagerShared,
        cohort: impl Into<HostCohort>,
        host_generation: u64,
        params: SessionCheckpointParams,
        cx: HostRequestContext,
    ) -> Result<Value, RpcErrorWire> {
        let cohort = cohort.into();
        let refuse = |code, message| RpcErrorWire {
            code,
            message,
            data: None,
        };
        let invocation = self.redeem_invocation(
            shared,
            &cohort,
            host_generation,
            &params.owner,
            &params.ticket,
            CHECKPOINT_METHOD,
            &cx,
        )?;
        let caller = invocation.root_caller.clone().ok_or_else(|| {
            refuse(
                error_code::NOT_AVAILABLE,
                "session checkpoint requires a live root invocation".into(),
            )
        })?;
        let withdraw = invocation.cancel.child_token();
        let _withdraw_guard = withdraw.clone().drop_guard();
        let outcome = tokio::select! {
            biased;
            () = cx.cancel.cancelled() => Err(crate::tools::spec::ToolError::cancelled("session checkpoint was cancelled by its host")),
            () = withdraw.cancelled() => Err(crate::tools::spec::ToolError::cancelled("session checkpoint invocation ended")),
            result = async {
                let _session_call = invocation.session_call_lock.lock().await;
                invocation.gate.checkpoint(caller, withdraw.clone()).await
            } => result,
        };
        if cx.cancel.is_cancelled() || invocation.cancel.is_cancelled() {
            return Err(refuse(
                error_code::CANCELLED,
                "session checkpoint invocation was withdrawn".into(),
            ));
        }
        if shared
            .registry
            .lock()
            .expect("registry lock")
            .cohort_of(&params.owner)
            .as_ref()
            != Some(&cohort)
        {
            return Err(refuse(
                error_code::REFUSED,
                "session checkpoint owner is no longer current".into(),
            ));
        }
        shared
            .check_selection(
                invocation
                    .plugins
                    .as_ref()
                    .and_then(|plugins| plugins.caller_selection()),
                invocation.plugins.as_deref(),
                &params.owner.plugin_id,
                &invocation.content_hash,
                invocation.scope.as_ref(),
            )
            .map_err(|message| refuse(error_code::REFUSED, message))?;
        outcome.map(Value::Bool).map_err(|error| {
            let code = if matches!(&error, crate::tools::spec::ToolError::Cancelled { .. }) {
                error_code::CANCELLED
            } else {
                error_code::NOT_AVAILABLE
            };
            refuse(code, error.to_string())
        })
    }

    pub async fn serve_question(
        &self,
        shared: &ManagerShared,
        cohort: impl Into<HostCohort>,
        host_generation: u64,
        params: UserQuestionParams,
        cx: HostRequestContext,
    ) -> Result<Value, RpcErrorWire> {
        let cohort = cohort.into();
        let refuse = |code, message| RpcErrorWire {
            code,
            message,
            data: None,
        };
        let invocation = self.redeem_invocation(
            shared,
            &cohort,
            host_generation,
            &params.owner,
            &params.ticket,
            QUESTION_METHOD,
            &cx,
        )?;
        let caller = invocation.root_caller.clone().ok_or_else(|| {
            refuse(
                error_code::NOT_AVAILABLE,
                "user question requires a live root invocation".into(),
            )
        })?;
        let request = crate::tools::user_input::UserInputRequest::for_plugin(params.questions)
            .map_err(|error| refuse(error_code::INVALID_PARAMS, error.to_string()))?;
        let withdraw = invocation.cancel.child_token();
        let _withdraw_guard = withdraw.clone().drop_guard();
        let outcome = tokio::select! {
            biased;
            () = cx.cancel.cancelled() => Err(crate::tools::spec::ToolError::cancelled("user question was cancelled by its host")),
            () = withdraw.cancelled() => Err(crate::tools::spec::ToolError::cancelled("user question invocation ended")),
            result = async {
                let _session_call = invocation.session_call_lock.lock().await;
                invocation.gate.user_question(caller, request, withdraw.clone(), invocation.calls.clock()).await
            } => result,
        };
        if cx.cancel.is_cancelled() || invocation.cancel.is_cancelled() {
            return Err(refuse(
                error_code::CANCELLED,
                "user question invocation was withdrawn".into(),
            ));
        }
        if shared
            .registry
            .lock()
            .expect("registry lock")
            .cohort_of(&params.owner)
            .as_ref()
            != Some(&cohort)
        {
            return Err(refuse(
                error_code::REFUSED,
                "user question owner is no longer current".into(),
            ));
        }
        shared
            .check_selection(
                invocation
                    .plugins
                    .as_ref()
                    .and_then(|plugins| plugins.caller_selection()),
                invocation.plugins.as_deref(),
                &params.owner.plugin_id,
                &invocation.content_hash,
                invocation.scope.as_ref(),
            )
            .map_err(|message| refuse(error_code::REFUSED, message))?;
        outcome
            .map(|response| serde_json::to_value(response).expect("user input response serializes"))
            .map_err(|error| {
                let question_code = error
                    .metadata()
                    .and_then(|metadata| metadata.get("user_question_error"))
                    .and_then(Value::as_str)
                    .filter(|code| matches!(*code, "NO_PROVIDER" | "ASK_CANCELLED"));
                let code = if matches!(&error, crate::tools::spec::ToolError::Cancelled { .. })
                    || question_code == Some("ASK_CANCELLED")
                {
                    error_code::CANCELLED
                } else {
                    error_code::NOT_AVAILABLE
                };
                let data = question_code.map(|code| json!({"user_question_error": code}));
                RpcErrorWire {
                    code,
                    message: error.to_string(),
                    data,
                }
            })
    }

    pub async fn serve_subagent(
        &self,
        shared: &ManagerShared,
        cohort: impl Into<HostCohort>,
        host_generation: u64,
        request: super::protocol::HostRequest,
        cx: HostRequestContext,
    ) -> Result<Value, RpcErrorWire> {
        let cohort = cohort.into();
        use super::protocol::HostRequest;
        use crate::tools::subagent::{
            ChildActivationRequest, dispose_child_activation, resolve_child_activation_output,
        };
        use codewhale_agent_contract::worker_profile::{
            ChildActivationDelivery, FrozenChildConfiguration,
        };
        let refuse = |code, message: String| RpcErrorWire {
            code,
            message,
            data: None,
        };
        let (owner, ticket, child_id) = match &request {
            HostRequest::SubagentStart(p) => (&p.owner, &p.ticket, &p.child_id),
            HostRequest::SubagentResult(p) | HostRequest::SubagentDispose(p) => {
                (&p.owner, &p.ticket, &p.child_id)
            }
            HostRequest::SubagentPrompt(p) => (&p.owner, &p.ticket, &p.child_id),
            _ => {
                return Err(refuse(
                    error_code::INVALID_PARAMS,
                    "not a subagent request".into(),
                ));
            }
        };
        let (owner, child_id) = (owner.clone(), child_id.clone());
        let invocation = self.redeem_invocation(
            shared,
            &cohort,
            host_generation,
            &owner,
            ticket,
            SUBAGENT_METHOD,
            &cx,
        )?;
        if invocation.root_caller.is_none() {
            return Err(refuse(
                error_code::NOT_AVAILABLE,
                "child agents require a live root invocation".into(),
            ));
        }
        let withdraw = invocation.cancel.child_token();
        let _withdraw_guard = withdraw.clone().drop_guard();
        let member = team_members::MemberKey::new(shared, &invocation, &child_id);
        let entry = |child_id: &str| {
            if let Some(key) = member.as_ref() {
                return self.team_members.get(key);
            }
            invocation
                .activations
                .lock()
                .expect("activations lock")
                .get(child_id)
                .cloned()
        };
        let mut continuation = None;
        let mut prompt_delivered = None;
        let request = match request {
            HostRequest::SubagentPrompt(params) if member.is_some() => {
                if !matches!(
                    params.mode.as_str(),
                    "queue" | "steer" | "followup" | "message"
                ) || params.prompt.trim().is_empty()
                {
                    return Err(refuse(
                        error_code::INVALID_PARAMS,
                        "invalid team member prompt".into(),
                    ));
                }
                let (manager, context) = entry(&child_id).ok_or_else(|| {
                    refuse(
                        error_code::NOT_AVAILABLE,
                        "team member is unavailable in this session".into(),
                    )
                })?;
                let manager_owned = manager.clone();
                let identity_owned = context.identity.clone();
                let prompt_owned = params.prompt.clone();
                let delivery = tokio::select! {
                    biased;
                    () = cx.cancel.cancelled() => return Err(refuse(error_code::CANCELLED, "child prompt was cancelled by its host".into())),
                    () = withdraw.cancelled() => return Err(refuse(error_code::CANCELLED, "child prompt invocation ended".into())),
                    delivery = codewhale_runtime::runtime_control::owner_work(move || {
                        let mut guard = manager_owned.blocking_write();
                        guard.try_followup_running_activation(&identity_owned, prompt_owned)
                    }) => delivery,
                };
                match delivery {
                    Ok(Some(receipt)) => {
                        if let Some(key) = member.as_ref() {
                            self.team_members.watch(key, invocation.id);
                        }
                        prompt_delivered = Some(json!({
                            "child_id": params.child_id,
                            "message_id": uuid::Uuid::new_v4().to_string(),
                            "status": receipt.status,
                            "queue_depth": receipt.queue_depth,
                            "woke": receipt.woke,
                        }));
                        HostRequest::SubagentPrompt(params)
                    }
                    Ok(None) => {
                        tokio::select! {
                            biased;
                            () = cx.cancel.cancelled() => return Err(refuse(error_code::CANCELLED, "member continuation was cancelled".into())),
                            () = withdraw.cancelled() => return Err(refuse(error_code::CANCELLED, "member continuation invocation ended".into())),
                            settled = context.settled() => settled.map_err(|error| refuse(error_code::NOT_AVAILABLE, error.to_string()))?,
                        };
                        continuation = Some(context.identity);
                        HostRequest::SubagentStart(super::protocol::SubagentStartParams {
                            owner: params.owner,
                            ticket: params.ticket,
                            child_id: params.child_id,
                            prompt: params.prompt,
                            model: None,
                            member_name: context.configuration.member_name,
                            persona: context.configuration.persona,
                            denied_tools: context.configuration.denied_tools,
                            delivery: "parent".into(),
                        })
                    }
                    Err(error) => {
                        return Err(refuse(error_code::NOT_AVAILABLE, error.to_string()));
                    }
                }
            }
            other => other,
        };
        let result = if let Some(value) = prompt_delivered {
            Ok(value)
        } else {
            match request {
                HostRequest::SubagentStart(params) => {
                    if params.child_id.is_empty()
                        || params.child_id.len() > 128
                        || !params
                            .child_id
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
                    {
                        return Err(refuse(
                            error_code::INVALID_PARAMS,
                            "child id must be 1-128 ASCII letters, digits, '-', '_', '.' or ':'"
                                .into(),
                        ));
                    }
                    if params.prompt.trim().is_empty() {
                        return Err(refuse(
                            error_code::INVALID_PARAMS,
                            "child prompt is empty".into(),
                        ));
                    }
                    if params.member_name.as_deref().is_some_and(|name| {
                        member.is_none()
                            || name.trim().is_empty()
                            || name.len() > 256
                            || name.chars().any(char::is_control)
                    }) {
                        return Err(refuse(
                            error_code::INVALID_PARAMS,
                            "invalid team member name".into(),
                        ));
                    }
                    let delivery = match params.delivery.as_str() {
                        "caller" => ChildActivationDelivery::Caller,
                        "parent" => ChildActivationDelivery::Parent,
                        _ => {
                            return Err(refuse(
                                error_code::INVALID_PARAMS,
                                "child delivery must be caller or parent".into(),
                            ));
                        }
                    };
                    if member.is_some()
                        && (delivery != ChildActivationDelivery::Parent
                            || params.model.is_some()
                            || params
                                .persona
                                .as_deref()
                                .is_none_or(|p| p.trim().is_empty())
                            || params.denied_tools.is_empty())
                    {
                        return Err(refuse(error_code::REFUSED, "team members require parent delivery, inherited routing, a persona and a tool policy".into()));
                    }
                    if continuation.is_none() && entry(&params.child_id).is_some() {
                        return Err(refuse(
                            error_code::REFUSED,
                            "child id is already active in this invocation".into(),
                        ));
                    }
                    let launch = Arc::new(ChildActivationRequest {
                        public_child_id: team_members::activation_public_id(
                            member.is_some(),
                            &params.child_id,
                        ),
                        continuation,
                        inherit_session_route: member.is_some(),
                        cancel: if member.is_some() {
                            CancellationToken::new()
                        } else {
                            invocation.cancel.child_token()
                        },
                        configuration: FrozenChildConfiguration {
                            member_name: params.member_name,
                            persona: params.persona,
                            denied_tools: params.denied_tools,
                            delivery,
                        },
                        launched: std::sync::Mutex::new(None),
                    });
                    let reservation = if let Some(key) = member.as_ref() {
                        Some(
                            self.team_members
                                .reserve(key, &invocation, Arc::clone(&launch))
                                .ok_or_else(|| {
                                    refuse(
                                        error_code::REFUSED,
                                        "member activation changed before dispatch".into(),
                                    )
                                })?,
                        )
                    } else {
                        None
                    };
                    let mut input = json!({
                        "action": "start",
                        "prompt": params.prompt,
                        "fork_context": false,
                    });
                    if let Some(model) = params.model {
                        input["model"] = json!(model);
                    }
                    if let Some(source) = launch.continuation.as_ref() {
                        input["fork_context"] = json!(true);
                        input["resume_from"] = json!(source.child_id);
                    }
                    let started = tokio::select! {
                        biased;
                        () = cx.cancel.cancelled() => Err(refuse(error_code::CANCELLED, "child start was cancelled by its host".into())),
                        () = withdraw.cancelled() => Err(refuse(error_code::CANCELLED, "child start invocation ended".into())),
                        started = invocation.calls.start_child_activation(input, &withdraw, Arc::clone(&launch)) => match started {
                            Ok(response) if response.ok => Ok(()),
                            Ok(response) => Err(refuse(error_code::REFUSED, response.result.as_str().map_or_else(|| response.result.to_string(), str::to_string))),
                            Err(NestedFailure::Rejected { decision, message }) => Err(refuse(
                                if decision == NestedDecision::Denied { error_code::DENIED } else { error_code::REFUSED },
                                message,
                            )),
                            Err(NestedFailure::Unavailable(message)) => Err(refuse(error_code::NOT_AVAILABLE, message)),
                        },
                    };
                    let launched = launch
                        .launched
                        .lock()
                        .expect("child activation lock")
                        .clone();
                    match (started, launched) {
                        (Ok(()), Some((manager, context))) => {
                            let accepted = tokio::select! {
                                biased;
                                () = cx.cancel.cancelled() => None,
                                () = withdraw.cancelled() => None,
                                accepted = context.accepted() => Some(accepted),
                            };
                            match accepted {
                                Some(Ok(admission)) => {
                                    if let Some(reservation) = reservation {
                                        if !reservation.commit() {
                                            launch
                                                .launched
                                                .lock()
                                                .expect("child activation lock")
                                                .take();
                                            let _ = dispose_child_activation(
                                                &manager,
                                                &context.identity,
                                            )
                                            .await;
                                            return Err(refuse(
                                                error_code::CANCELLED,
                                                "member activation was revoked".into(),
                                            ));
                                        }
                                    } else {
                                        invocation
                                            .activations
                                            .lock()
                                            .expect("activations lock")
                                            .insert(params.child_id.clone(), (manager, context));
                                        let watched = Arc::clone(&invocation);
                                        let watched_id = params.child_id.clone();
                                        tokio::spawn(async move {
                                            watched.cancel.cancelled().await;
                                            let entry = watched
                                                .activations
                                                .lock()
                                                .expect("activations lock")
                                                .remove(&watched_id);
                                            if let Some((manager, context)) = entry {
                                                let _ = dispose_child_activation(
                                                    &manager,
                                                    &context.identity,
                                                )
                                                .await;
                                            }
                                        });
                                    }
                                    Ok(json!({
                                        "child_id": params.child_id,
                                        "message_id": admission.submission_id,
                                    }))
                                }
                                other => {
                                    if let Some(reservation) = reservation {
                                        launch
                                            .launched
                                            .lock()
                                            .expect("child activation lock")
                                            .take();
                                        drop(reservation);
                                    }
                                    let _ =
                                        dispose_child_activation(&manager, &context.identity).await;
                                    Err(match other {
                                        Some(Err(error)) => refuse(
                                            error_code::NOT_AVAILABLE,
                                            format!(
                                                "child did not accept its first message: {error}"
                                            ),
                                        ),
                                        _ => refuse(
                                            error_code::CANCELLED,
                                            "child start was withdrawn".into(),
                                        ),
                                    })
                                }
                            }
                        }
                        (Ok(()), None) => Err(refuse(
                            error_code::NOT_AVAILABLE,
                            "the agent start did not record a child activation".into(),
                        )),
                        (Err(error), launched) => {
                            if let Some(reservation) = reservation {
                                launch
                                    .launched
                                    .lock()
                                    .expect("child activation lock")
                                    .take();
                                drop(reservation);
                            }
                            if let Some((manager, context)) = launched {
                                let _ = dispose_child_activation(&manager, &context.identity).await;
                            }
                            Err(error)
                        }
                    }
                }
                HostRequest::SubagentResult(_) => {
                    let (manager, context) = entry(&child_id).ok_or_else(|| {
                        refuse(
                            error_code::NOT_AVAILABLE,
                            "no live child activation with that id".into(),
                        )
                    })?;
                    let settled = tokio::select! {
                        biased;
                        () = cx.cancel.cancelled() => return Err(refuse(error_code::CANCELLED, "child result wait was cancelled".into())),
                        () = withdraw.cancelled() => return Err(refuse(error_code::CANCELLED, "child result invocation ended".into())),
                        settled = context.settled() => settled,
                    };
                    match settled {
                        Err(error) => Err(refuse(error_code::NOT_AVAILABLE, error.to_string())),
                        Ok(_) => {
                            match resolve_child_activation_output(&manager, &context.identity).await
                            {
                                Err(error) => {
                                    Err(refuse(error_code::NOT_AVAILABLE, error.to_string()))
                                }
                                Ok((blocks, stop_reason)) => {
                                    let total = blocks.len();
                                    let output: Vec<Value> = blocks
                                        .into_iter()
                                        .filter_map(|block| match block {
                                            codewhale_models::ContentBlock::Text {
                                                text, ..
                                            } => Some(json!({"type": "text", "text": text})),
                                            _ => None,
                                        })
                                        .collect();
                                    Ok(json!({
                                        "stop_reason": stop_reason,
                                        "output": output,
                                        "omitted_blocks": total - output.len(),
                                    }))
                                }
                            }
                        }
                    }
                }
                HostRequest::SubagentDispose(_) if member.is_some() => {
                    let mut retained = false;
                    if let Some(key) = member.as_ref()
                        && let Some((manager, context)) = self.team_members.get(key)
                    {
                        dispose_child_activation(&manager, &context.identity)
                            .await
                            .map_err(|error| {
                                refuse(error_code::NOT_AVAILABLE, error.to_string())
                            })?;
                        retained = invocation
                            .gate
                            .extension()
                            .is_some_and(|(caller, _)| caller.tool == "agent_teams_reassign_task");
                        if !retained {
                            self.team_members.retire(key, &context.identity);
                        }
                    }
                    Ok(json!({ "retained": retained }))
                }
                HostRequest::SubagentDispose(_) => {
                    invocation
                        .retired_children
                        .lock()
                        .expect("retired children lock")
                        .insert(child_id.clone());
                    let entry = invocation
                        .activations
                        .lock()
                        .expect("activations lock")
                        .remove(&child_id);
                    match entry {
                        None => Ok(json!({})),
                        Some((manager, context)) => {
                            dispose_child_activation(&manager, &context.identity)
                                .await
                                .map(|_| json!({}))
                                .map_err(|error| {
                                    refuse(error_code::NOT_AVAILABLE, error.to_string())
                                })
                        }
                    }
                }
                HostRequest::SubagentPrompt(params) => {
                    if params.child_id.is_empty()
                        || params.child_id.len() > 128
                        || !params
                            .child_id
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
                    {
                        return Err(refuse(
                            error_code::INVALID_PARAMS,
                            "child id must be 1-128 ASCII letters, digits, '-', '_', '.' or ':'"
                                .into(),
                        ));
                    }
                    if params.prompt.trim().is_empty() {
                        return Err(refuse(
                            error_code::INVALID_PARAMS,
                            "child prompt is empty".into(),
                        ));
                    }
                    if !matches!(
                        params.mode.as_str(),
                        "queue" | "steer" | "followup" | "message"
                    ) {
                        return Err(refuse(
                            error_code::INVALID_PARAMS,
                            "subagent prompt mode must be queue, steer, followup, or message"
                                .into(),
                        ));
                    }
                    if invocation
                        .retired_children
                        .lock()
                        .expect("retired children lock")
                        .contains(&params.child_id)
                    {
                        return Err(refuse(
                            error_code::REFUSED,
                            "child has been retired and cannot be resumed".into(),
                        ));
                    }
                    let (manager, context) = entry(&params.child_id).ok_or_else(|| {
                        refuse(
                            error_code::NOT_AVAILABLE,
                            "no live child activation with that id".into(),
                        )
                    })?;
                    let manager_owned = manager.clone();
                    let identity_owned = context.identity.clone();
                    let prompt_owned = params.prompt.clone();
                    let delivery = tokio::select! {
                        biased;
                        () = cx.cancel.cancelled() => return Err(refuse(error_code::CANCELLED, "child prompt was cancelled by its host".into())),
                        () = withdraw.cancelled() => return Err(refuse(error_code::CANCELLED, "child prompt invocation ended".into())),
                        delivery = codewhale_runtime::runtime_control::owner_work(move || {
                            let mut guard = manager_owned.blocking_write();
                            guard.followup_activation(&identity_owned, prompt_owned)
                        }) => delivery,
                    };
                    match delivery {
                        Ok(receipt) if member.is_some() && !receipt.woke => {
                            Err(refuse(error_code::NOT_AVAILABLE, receipt.note))
                        }
                        Ok(receipt) => Ok(json!({
                            "child_id": params.child_id,
                            "message_id": uuid::Uuid::new_v4().to_string(),
                            "status": receipt.status,
                            "queue_depth": receipt.queue_depth,
                            "woke": receipt.woke,
                        })),
                        Err(error) => {
                            let message = error.to_string();
                            if message.contains("cannot resume") {
                                invocation
                                    .retired_children
                                    .lock()
                                    .expect("retired children lock")
                                    .insert(params.child_id);
                                Err(refuse(error_code::REFUSED, message))
                            } else {
                                Err(refuse(error_code::NOT_AVAILABLE, message))
                            }
                        }
                    }
                }
                _ => unreachable!("subagent request variants are matched above"),
            }
        };
        shared
            .check_selection(
                invocation
                    .plugins
                    .as_ref()
                    .and_then(|plugins| plugins.caller_selection()),
                invocation.plugins.as_deref(),
                &owner.plugin_id,
                &invocation.content_hash,
                invocation.scope.as_ref(),
            )
            .map_err(|message| refuse(error_code::REFUSED, message))?;
        result
    }

    pub async fn serve_broker(
        &self,
        shared: &ManagerShared,
        cohort: impl Into<HostCohort>,
        host_generation: u64,
        params: DshBrokerParams,
        cx: HostRequestContext,
    ) -> Result<Value, RpcErrorWire> {
        self.serve_broker_in(
            dsh_broker::TABLE,
            shared,
            cohort,
            host_generation,
            params,
            cx,
        )
        .await
    }

    pub(super) async fn serve_broker_in(
        &self,
        table: &[(DshService, Arm)],
        shared: &ManagerShared,
        cohort: impl Into<HostCohort>,
        host_generation: u64,
        params: DshBrokerParams,
        cx: HostRequestContext,
    ) -> Result<Value, RpcErrorWire> {
        let cohort = cohort.into();
        let refused = |message: String| {
            dsh_broker::coded(
                RpcErrorWire {
                    code: error_code::REFUSED,
                    message,
                    data: None,
                },
                dsh_broker::TICKET_REFUSED,
            )
        };
        let cancelled = |message: &str| {
            dsh_broker::coded(
                RpcErrorWire {
                    code: error_code::CANCELLED,
                    message: message.to_string(),
                    data: None,
                },
                dsh_broker::CANCELLED,
            )
        };
        let service = DshService::parse(&params.service)
            .ok_or_else(|| BrokerRefusal::UnknownService(params.service.clone()).wire())?;
        let invocation = self
            .redeem_invocation_or_limit(
                shared,
                &cohort,
                host_generation,
                &params.owner,
                &params.ticket,
                dsh_broker::ticket_method(service),
                &cx,
            )
            .map_err(|(limit, mut error)| {
                if limit {
                    error.message = format!(
                        "this tool call's limit for the {} service is used up",
                        service.name()
                    );
                    dsh_broker::coded(error, dsh_broker::LIMIT)
                } else {
                    dsh_broker::coded(error, dsh_broker::TICKET_REFUSED)
                }
            })?;
        let (session_id, tool) = invocation
            .broker
            .as_ref()
            .map(|scope| (scope.session_id.clone(), Arc::clone(&scope.context)))
            .ok_or_else(|| refused("dsh/broker requires an invocation in a session".into()))?;
        if service.builtin_only() && tool.execution.owner_agent_id.is_some() {
            return Err(BrokerRefusal::NotGranted(service).wire());
        }
        if !shared.broker_granted(&params.owner, service).await {
            return Err(BrokerRefusal::NotGranted(service).wire());
        }
        let arm = dsh_broker::arm_in(table, service)
            .ok_or_else(|| BrokerRefusal::NotAvailable(service).wire())?;
        let withdraw = invocation.cancel.child_token();
        let _withdraw_guard = withdraw.clone().drop_guard();
        let broker_token = invocation.next_broker_token.fetch_add(1, Ordering::Relaxed);
        struct HeldImageRollback {
            invocation: Arc<Invocation>,
            broker_token: u64,
            armed: bool,
        }
        impl HeldImageRollback {
            fn commit(&mut self) {
                self.armed = false;
            }
            fn rollback(&mut self, reason: &str) {
                if self.armed {
                    self.armed = false;
                    self.invocation
                        .rollback_held_image(self.broker_token, reason);
                }
            }
        }
        impl Drop for HeldImageRollback {
            fn drop(&mut self) {
                if self.armed {
                    self.invocation
                        .rollback_held_image(self.broker_token, "aborted");
                }
            }
        }
        let mut rollback = HeldImageRollback {
            invocation: Arc::clone(&invocation),
            broker_token,
            armed: true,
        };
        let arm_cancel = withdraw.child_token();
        let call = BrokerCall {
            owner: params.owner.clone(),
            session_id,
            service,
            method: params.method,
            input: params.input,
            context: BrokerContext {
                invocation: Arc::clone(&invocation),
                tool,
                service,
                cancel: arm_cancel.clone(),
                broker_token,
            },
        };
        let withdrawn = async {
            loop {
                tokio::time::sleep(GRANT_PROBE).await;
                if !shared.broker_granted(&params.owner, service).await {
                    break;
                }
            }
        };
        let arm_future = arm(call);
        tokio::pin!(arm_future);
        let outcome = match tokio::select! {
            biased;
            () = cx.cancel.cancelled() => Err(("cancelled", cancelled("dsh/broker was cancelled by its host"))),
            () = withdraw.cancelled() => Err(("invocation_ended", cancelled("dsh/broker invocation ended"))),
            () = withdrawn => Err(("grant_revoked", BrokerRefusal::NotGranted(service).wire())),
            outcome = &mut arm_future => Ok(outcome),
        } {
            Ok(outcome) => outcome,
            Err((reason, wire)) => {
                if matches!(service, DshService::Plugins) {
                    arm_cancel.cancel();
                    let _ = tokio::time::timeout(Duration::from_secs(5), &mut arm_future).await;
                }
                rollback.rollback(reason);
                return Err(wire);
            }
        };
        if cx.cancel.is_cancelled() {
            rollback.rollback("cancelled");
            return Err(cancelled("dsh/broker was cancelled by its host"));
        }
        if withdraw.is_cancelled() {
            rollback.rollback("invocation_ended");
            return Err(cancelled("dsh/broker invocation ended"));
        }
        if shared
            .registry
            .lock()
            .expect("registry lock")
            .cohort_of(&params.owner)
            .as_ref()
            != Some(&cohort)
        {
            rollback.rollback("owner_stale");
            return Err(refused("dsh/broker owner is no longer current".into()));
        }
        if let Err(err) = shared.check_selection(
            invocation
                .plugins
                .as_ref()
                .and_then(|plugins| plugins.caller_selection()),
            invocation.plugins.as_deref(),
            &params.owner.plugin_id,
            &invocation.content_hash,
            invocation.scope.as_ref(),
        ) {
            rollback.rollback("selection_changed");
            return Err(refused(err));
        }
        if !shared.broker_granted(&params.owner, service).await {
            rollback.rollback("grant_revoked");
            return Err(BrokerRefusal::NotGranted(service).wire());
        }
        match outcome {
            Ok(value) => {
                rollback.commit();
                Ok(value)
            }
            Err(err) => {
                rollback.rollback("refused");
                Err(err.wire())
            }
        }
    }

    /// Redeem `params` presented by `tier`'s host process `host_generation`
    /// and run the call. An invalid presentation is a refusal, and a burst of
    /// them a violation `cx` reports.
    pub async fn serve(
        &self,
        shared: &ManagerShared,
        cohort: impl Into<HostCohort>,
        host_generation: u64,
        params: CoreCallParams,
        cx: HostRequestContext,
    ) -> Result<Value, RpcErrorWire> {
        let cohort = cohort.into();
        let refuse = |code: i64, message: String| RpcErrorWire {
            code,
            message,
            data: None,
        };
        let invocation = self.redeem_invocation(
            shared,
            &cohort,
            host_generation,
            &params.owner,
            &params.ticket,
            METHOD,
            &cx,
        )?;
        if dsh_broker::is_gate_tool(&params.name) {
            return Err(refuse(
                error_code::REFUSED,
                format!(
                    "`{}` is the host broker's permission gate; only the broker reaches it",
                    params.name
                ),
            ));
        }
        if invocation.nested_calls.fetch_add(1, Ordering::SeqCst) >= MAX_CALLS_PER_INVOCATION {
            return Err(refuse(
                error_code::REFUSED,
                super::ticket::Refusal::Exhausted.describe().to_string(),
            ));
        }
        // Withdrawn when the host cancels this request, its owner is revoked,
        // the host exits (`cx.cancel`), or the invocation ends.
        let withdraw = invocation.cancel.child_token();
        {
            let (withdraw, host) = (withdraw.clone(), cx.cancel.clone());
            tokio::spawn(async move {
                tokio::select! {
                    () = host.cancelled() => withdraw.cancel(),
                    () = withdraw.cancelled() => {}
                }
            });
        }
        let outcome = invocation
            .calls
            .call(params.name, params.input, Some(&withdraw))
            .await;
        shared
            .check_selection(
                invocation
                    .plugins
                    .as_ref()
                    .and_then(|plugins| plugins.caller_selection()),
                invocation.plugins.as_deref(),
                &params.owner.plugin_id,
                &invocation.content_hash,
                invocation.scope.as_ref(),
            )
            .map_err(|message| refuse(error_code::REFUSED, message))?;
        let result = match outcome {
            Ok(response) => Ok(wire_from_response(response)),
            Err(NestedFailure::Rejected { decision, message }) => Err(refuse(
                if decision == NestedDecision::Denied {
                    error_code::DENIED
                } else {
                    error_code::REFUSED
                },
                message,
            )),
            Err(NestedFailure::Unavailable(message)) => Err(refuse(
                if withdraw.is_cancelled() {
                    error_code::CANCELLED
                } else {
                    error_code::NOT_AVAILABLE
                },
                message,
            )),
        };
        // Stop the forwarder when the call is over.
        withdraw.cancel();
        result.map(|wire| serde_json::to_value(wire).expect("wire results serialize"))
    }
}

/// An extension tool's answer to its `core/call`: the tool's text (and its
/// structured JSON when the content was JSON), bounded as code mode bounds it.
pub fn wire_from_response(response: ToolCallResponse) -> ToolResultWire {
    if !response.ok {
        let text = match response.result {
            Value::String(text) => text,
            Value::Object(ref map) => match map.get("content") {
                Some(Value::String(text)) => text.clone(),
                Some(other) if !other.is_null() => other.to_string(),
                _ => response.result.to_string(),
            },
            other => other.to_string(),
        };
        return ToolResultWire {
            content: vec![ContentBlockWire::Text { text }],
            is_error: true,
            structured: None,
        };
    }
    let content = response
        .result
        .get("content")
        .cloned()
        .unwrap_or(Value::Null);
    let (mut text, structured) = match content {
        Value::String(text) => (text, None),
        other => (other.to_string(), Some(other)),
    };
    if let Some(cut) = response
        .result
        .get("truncated")
        .filter(|truncated| !truncated.is_null())
    {
        let number = |key: &str| cut.get(key).and_then(Value::as_u64).unwrap_or(0);
        text.push_str(&format!(
            "\n[output truncated: {} bytes in all, the first {} are shown]",
            number("original_bytes"),
            number("kept_bytes")
        ));
    }
    ToolResultWire {
        content: vec![ContentBlockWire::Text { text }],
        is_error: false,
        structured,
    }
}

/// Holds an invocation open. Dropping it (the `tool/call` ended or its future
/// was dropped) revokes its tickets and withdraws whatever is still pending.
pub struct InvocationGuard {
    core_calls: Arc<CoreCalls>,
    ticket: Ticket,
    checkpoint_ticket: Option<Ticket>,
    question_ticket: Option<Ticket>,
    subagent_ticket: Option<Ticket>,
    broker_tickets: Vec<(DshService, Ticket)>,
    invocation: Arc<Invocation>,
}

impl InvocationGuard {
    /// The ticket id to put in this call's `tool/call` (and nowhere else).
    pub fn ticket(&self) -> &str {
        self.ticket.expose()
    }

    pub fn checkpoint_ticket(&self) -> Option<&str> {
        self.checkpoint_ticket.as_ref().map(Ticket::expose)
    }

    pub fn question_ticket(&self) -> Option<&str> {
        self.question_ticket.as_ref().map(Ticket::expose)
    }

    pub fn subagent_ticket(&self) -> Option<&str> {
        self.subagent_ticket.as_ref().map(Ticket::expose)
    }

    pub fn broker_tickets(&self) -> Option<Vec<DshBrokerTicketWire>> {
        (!self.broker_tickets.is_empty()).then(|| {
            self.broker_tickets
                .iter()
                .map(|(service, ticket)| DshBrokerTicketWire {
                    service: service.name().to_string(),
                    ticket: ticket.expose().to_string(),
                })
                .collect()
        })
    }

    pub fn caller_tools(&self) -> Option<Vec<String>> {
        self.subagent_ticket
            .as_ref()
            .map(|_| self.invocation.caller_tools.clone())
    }

    /// The clock the `tool/call` deadline runs on: paused while one of this
    /// invocation's core calls waits on the gate.
    pub fn clock(&self) -> Arc<Mutex<PauseClock>> {
        self.invocation.calls.clock()
    }

    /// The receipts of the core calls made so far, bounded, for the tool's
    /// result metadata; `None` when it made none.
    pub fn receipts(&self) -> Option<Value> {
        self.snapshot(false)
    }

    pub(super) fn seal_held_image(&self) -> Option<HeldImage> {
        let mut guard = self
            .invocation
            .held_image
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.1 = true;
        let held = guard.0.take().map(|(_, held)| held);
        self.invocation.cancel.cancel();
        held
    }

    pub(super) fn record_service_act(&self, service: DshService, entry: Value) -> bool {
        self.invocation.push_act_record(service.name(), entry)
    }

    pub fn seal_receipts(&self) -> Option<Value> {
        let _ = self.seal_held_image();
        self.snapshot(true)
    }

    pub fn seal_plugin_change(&self) -> Option<PluginChangeMark> {
        let mut guard = self
            .invocation
            .plugin_change
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.1 = true;
        guard.0.clone()
    }

    fn snapshot(&self, seal: bool) -> Option<Value> {
        let (total, acts) = {
            let mut guard = self
                .invocation
                .broker_acts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if seal {
                guard.2 = true;
            }
            (guard.0, guard.1.clone())
        };
        if seal {
            self.invocation.cancel.cancel();
        }
        let mut receipts = self.invocation.calls.receipts_json(RECEIPTS_ATTACHED);
        if total > 0 {
            receipts["broker_acts"] = json!({ "total": total, "acts": acts });
        }
        (receipts["total"].as_u64().unwrap_or(0) > 0 || total > 0).then_some(receipts)
    }
}

impl Drop for InvocationGuard {
    fn drop(&mut self) {
        self.core_calls.end(&self.ticket);
        self.core_calls.team_members.withdraw(self.invocation.id);
    }
}

#[cfg(test)]
mod seal_tests {
    use super::*;
    use crate::tools::codemode::{NestedCallRequest, NestedCallVerdict};
    use crate::tools::spec::ToolResult;

    #[tokio::test]
    async fn a_successful_gate_answer_after_sealing_cannot_record_or_perform_an_act() {
        let owner = OwnerRef {
            plugin_id: "sealed-gate".into(),
            generation: 1,
            owner_token: "fixture".into(),
        };
        let caller = ExtensionCaller {
            origin: "extension:sealed-gate".into(),
            tool: "sealed_tool".into(),
            scope: "ext:sealed-gate@hash".into(),
        };
        let context = ToolContext::new(std::path::PathBuf::from("."));
        let (events, _events) = tokio::sync::mpsc::channel(8);
        let (gate, mut requests) = NestedCallGate::new(None, events, Duration::from_secs(5));
        let gate = gate.for_extension(caller.clone(), dsh_broker::BrokerActTool::all().to_vec());
        let calls = Arc::new(CoreCalls::default());
        let guard = calls
            .begin(
                HostCohort::reviewed(),
                1,
                &owner,
                "call",
                &caller,
                &context,
                &gate,
            )
            .expect("invocation");
        let broker = BrokerContext {
            invocation: Arc::clone(&guard.invocation),
            tool: Arc::new(context),
            service: DshService::Remote,
            cancel: CancellationToken::new(),
            broker_token: 0,
        };
        assert!(broker.record(json!({"method": "before", "outcome": "read"})));
        let performed = std::sync::atomic::AtomicBool::new(false);
        let (result, sealed) = tokio::join!(
            async {
                broker
                    .act("write", BrokerEffect::Write, Some("late"))
                    .await?;
                performed.store(true, Ordering::SeqCst);
                Ok::<(), BrokerRefusal>(())
            },
            async {
                let Some(NestedCallRequest::Tool(request)) = requests.recv().await else {
                    panic!("the act must reach its gate before sealing");
                };
                let sealed = guard.seal_receipts().expect("the earlier record survives");
                assert!(!broker.cancel.is_cancelled());
                assert!(
                    request
                        .reply
                        .send(NestedCallVerdict::Answered {
                            result: Ok(ToolResult::success(request.input.to_string())),
                            decision: crate::tools::codemode::NestedDecision::Auto,
                            hook_context: None,
                        })
                        .is_ok(),
                    "the gate response is still delivered"
                );
                sealed
            }
        );
        assert!(
            result.is_err(),
            "a successful late answer must be refused: {result:?}"
        );
        assert!(!performed.load(Ordering::SeqCst));
        assert!(!broker.record(json!({"method": "late", "outcome": "allowed"})));
        assert_eq!(sealed["broker_acts"]["total"], 1);
        assert_eq!(
            guard.receipts().unwrap()["broker_acts"],
            sealed["broker_acts"]
        );
    }
}
