//! `execute_tools` — code mode: run a model-provided Python program that
//! composes tool calls through `await tools.call(name, args)`.
//!
//! The program handles loops, branching, filtering, and data movement;
//! intermediate results stay in the VM and only the bounded return value plus
//! a host-owned receipt reach the model. The engine-side precedent is the
//! synthetic interpreter dispatch (`code_execution`): this
//! tool is engine-injected, never registered, and dispatched in
//! `core::engine::tool_execution`.
//!
//! Authority stays entirely in Rust, and there is one gate. In a session turn,
//! a sub-agent's included, the engine hands the program a [`NestedCallGate`];
//! every nested call — native, plugin, or MCP — is sent back to the turn loop
//! and planned by the same `plan_tool_calls` a direct call goes through
//! (deny/allow lists, preparation, hooks, ask-rules, Auto-Review, repo law, the
//! worker authority envelope, a sub-agent's grant, the K1 Computer Use
//! refusal), with the source tagged as code mode so only `tools.load`
//! activates a deferred schema. A nested call that needs approval suspends the
//! program: the engine raises the normal approval request
//! (`request_tool_approval`, same receipt log, same card) and the program
//! resumes on allow; on deny only that nested call fails, as an exception the
//! program can catch. Approving the program itself therefore grants nothing,
//! and `execute_tools` is prepared as auto-approved. A sub-agent's nested call
//! is then admitted at execution like its direct call
//! (`ToolRegistry::admit_child_call`: write-scope claim and live peers).
//!
//! Without a gate (a direct unit call, or a dispatch with no per-call context)
//! the program runs read-only, auto-approved native calls only, no MCP.
//!
//! Receipts (#6509): the host records every nested call when it starts, so a
//! program that hits its deadline still reports what finished, what was
//! refused, and what was in flight. Oversized nested results keep the
//! `{content, metadata, truncated}` keys, and the cut is never silent:
//! `truncated` names the original size, the spillover file holding the
//! full output and the `ref` that `retrieve_tool_result` pages it by. A JSON
//! `content` stays valid JSON of the same shape with trailing array
//! elements, object members and string tails cut; text `content` becomes its
//! leading text, so a script checks `truncated` before trusting counts. A
//! failed call's text is bounded and spilled the same way.
//!
//! KV-cache effect: `[features] code_mode` (on by default) makes
//! `execute_tools` eager from the first request of a session; with the flag
//! off it is deferred like the interpreter tools. The flag is session config,
//! so the prefix is stable within a session either way. The definition text
//! is static. Program text, nested results, and nested discovery live in
//! append-only turn history, never in the prefix; `tools.load` is the one
//! nested call that adds schemas to the next request, under a declared
//! `tool_surface` change.
//!
//! Known limitations:
//! - Nested calls do not take per-tool locks against sibling top-level calls;
//!   the program runs under its own exclusive lock instead. Inside the
//!   program, calls the gate marks non-parallel run one at a time.
//! - No nested `agent`, `workflow`, `rlm`, `request_user_input`, `show_data`,
//!   `present`, `request_plugin_install`, interpreter, interactive shell,
//!   sandbox escalation, Computer Use consent/script, MCP sign-in, or
//!   recursive `execute_tools`. Those stay direct calls; `tools.load` adds a
//!   deferred one to the next step.
//! - Rich content blocks from a nested call travel to the outer result when
//!   the program returns that call's result (or a structure containing it);
//!   text and JSON payloads pass through bounded.
//! - Available in Plan mode too (every nested call still passes Plan's
//!   read-only gates and requires the session tool gate). Hidden under a
//!   worker authority envelope and from a sub-agent whose grant refuses it
//!   (the evidence surface, or an explicit tool list that leaves it out).
//!   Those surfaces offer `tool_search` instead.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, RwLock, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use codewhale_models::Tool;
use codewhale_workflow_py::{
    DriverError, ProgressEvent, SpawnedTask, TaskRequest, ToolCallRequest, ToolCallResponse,
    ToolInvoker, WorkflowDriver, WorkflowRunCancel, WorkflowVm,
};

use crate::core::events::Event;
use crate::mcp::McpPool;
use crate::tools::registry::{ToolRegistry, enforce_tool_authority};
use crate::tools::spec::{
    ApprovalRequirement, RichToolResult, ToolContext, ToolError, ToolResult,
    ToolResultContentBlock, ToolSpec, required_str,
};

/// Tool name surfaced to the model. Dispatched alongside the synthetic
/// interpreter tools; see `core::engine::tool_execution`.
pub const EXECUTE_TOOLS_TOOL_NAME: &str = "execute_tools";

const EXECUTE_TOOLS_TOOL_TYPE: &str = "execute_tools_20260918";

/// Maximum program source accepted, in bytes.
const MAX_CODE_BYTES: usize = 64 * 1024;
/// Run deadline when no engine turn serves the program (a direct unit call,
/// or a dispatch with no per-call context). This is an hour-long backstop
/// rather than an invented short cap. A gated run takes the remaining turn
/// wall clock instead, which is unbounded unless `[tui].turn_wall_clock_secs`
/// is set. A sub-agent's program also stops at the sub-agent's tool timeout
/// or work deadline, and still returns its receipt.
const FALLBACK_RUN_DEADLINE: Duration = Duration::from_secs(3_600);
/// How often the run watchdog re-checks while the program is paused on the
/// gate (approval card, hook, review). Bounds the overrun after a pause.
const PAUSED_WATCHDOG_POLL: Duration = Duration::from_millis(200);
/// Maximum nested tool calls in flight at once, enforced host-side.
const MAX_CONCURRENT_CALLS: usize = 4;
/// Per nested-call result cap, in serialized bytes. The same threshold the
/// engine spills a direct tool result at, so a nested result is never cut
/// sooner than the same call made directly.
const PER_CALL_RESULT_CAP_BYTES: usize = crate::tools::truncate::SPILLOVER_THRESHOLD_BYTES;
/// Model-visible return cap, in serialized bytes.
const RETURN_CAP_BYTES: usize = 16 * 1024;
const MAX_LOG_LINES: usize = 200;
const MAX_LOG_LINE_BYTES: usize = 1024;
const MAX_LOG_TOTAL_BYTES: usize = 8 * 1024;

/// Names refused before the gate, with a message that names the supported
/// alternative. These either need the turn loop itself (a prompt, a
/// sub-agent, a card drawn from the direct call) or would nest an execution
/// surface.
const PROHIBITED_NESTED: &[&str] = &[
    EXECUTE_TOOLS_TOOL_NAME,
    "code_execution",
    "create_goal",
    "agent",
    "workflow",
    // Recursive RLM rounds are admitted by the turn loop serving the direct
    // `rlm` call; a program has no such server for a nested one.
    "rlm",
    codewhale_tools::names::REQUEST_USER_INPUT_NAME,
    "multi_tool_use.parallel",
    "show_data",
    "present",
    "session_coordination",
    "request_plugin_install",
];

/// Model-facing definition. `defer_loading` is decided by the catalog
/// (eager under code mode, deferred otherwise); `allowed_callers` mirrors
/// `code_execution`. The text is static so it never moves the prefix.
pub fn execute_tools_tool_definition() -> Tool {
    Tool {
        tool_type: Some(EXECUTE_TOOLS_TOOL_TYPE.to_string()),
        name: EXECUTE_TOOLS_TOOL_NAME.to_string(),
        description: "Run a Python program over tools; only its return value comes back. \
             Each call starts fresh. No subprocess, OS, direct filesystem, network or clock access. \
             Discover connected tools here before searching project files for integrations. \
             Write Python statements at the top level: no wrapper \
             function, no `const`/`let`, no braced blocks. Top-level `await` and `return` work, e.g. \
             `found = await tools.search(\"prune_context\")` then `return found`. \
             Use it for MCP tools, tools not in your list, and dependent or batched calls. \
             `await tools.list()` lists names and summaries. Use `await tools.search(query)` or \
             `await tools.describe(names)` for Python signatures. `await tools.call(name, args)` or \
             `await tools.<server>.<op>(args)` runs one (use `await gather(..., return_exceptions=True)` \
             for independent parallel batches). Entries marked direct_only cannot run in a \
             program: `await tools.load(names)` adds their schemas to your next step. Every nested call \
             passes the same permission checks as a direct call; an approval pauses the program \
             and a denial raises an exception. Results are {'content', 'metadata', 'truncated'}; when \
             truncated is set, content is partial: page the rest with retrieve_tool_result {'ref': \
             truncated['ref'], 'mode': 'json'}. 4 calls run at once; the return value is capped at \
             16 KiB."
            .to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "Python statements run top to bottom (top-level await and return are supported), e.g. found = await tools.search(\"prune_context\")\nreturn found. The return value (or raised exception) becomes the result; use await tools.list/tools.search/tools.describe for discovery and await tools.call(name, args_dict) or await tools.<namespace>.<op>(args_dict) for tool calls."
                }
            },
            "required": ["code"]
        }),
        allowed_callers: Some(vec!["direct".to_string()]),
        defer_loading: Some(false),
        input_examples: None,
        strict: None,
        cache_control: None,
    }
}

// ---------------------------------------------------------------------------
// The engine-served gate
// ---------------------------------------------------------------------------

/// How the gate decided one nested call. Named in the receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NestedDecision {
    /// Admitted without a prompt: an auto-approved tier, a remembered grant,
    /// or a posture that already covers it.
    Auto,
    /// A person approved this exact nested call.
    Approved,
    /// A person denied it.
    Denied,
    /// The approval card expired with no answer. The call did not run, and
    /// the user did not deny it.
    TimedOut,
    /// A gate refused it before any prompt (policy, hook, authority, or a
    /// name that stays a direct call).
    Refused,
}

/// The gate's answer for one nested call.
pub enum NestedCallVerdict {
    /// Run the call with the final (possibly hook-rewritten) name and input.
    Run {
        name: String,
        input: Value,
        supports_parallel: bool,
        decision: NestedDecision,
        /// `additionalContext` from tool_call_before hooks (#3026), recorded
        /// on the call's receipt so it reaches the model.
        hook_context: Option<String>,
    },
    /// The engine answered in place (discovery, context pruning or a guard).
    Answered {
        result: Result<ToolResult, ToolError>,
        decision: NestedDecision,
        hook_context: Option<String>,
    },
    /// Do not run it; the error is what the program sees.
    Refused {
        error: ToolError,
        decision: NestedDecision,
    },
}

/// One nested call waiting on the turn loop's gate.
pub enum NestedCallRequest {
    Tool(NestedToolCallRequest),
    Checkpoint {
        caller: crate::core::events::SessionCheckpointCaller,
        withdraw: CancellationToken,
        reply: oneshot::Sender<Result<bool, ToolError>>,
    },
    UserQuestion {
        caller: crate::core::events::SessionCheckpointCaller,
        request: crate::tools::user_input::UserInputRequest,
        withdraw: CancellationToken,
        clock: Arc<Mutex<PauseClock>>,
        reply: oneshot::Sender<Result<crate::tools::user_input::UserInputResponse, ToolError>>,
    },
}

pub struct NestedToolCallRequest {
    pub name: String,
    pub input: Value,
    pub reply: oneshot::Sender<NestedCallVerdict>,
    /// Fires when the caller no longer wants an answer (an extension's host
    /// cancelled the request, its owner was revoked, the host exited, the
    /// invocation ended). The server must not start work for a request whose
    /// token has fired ([`Self::is_stale`]) and must stop waiting on a person
    /// when it fires: an approval is withdrawn, never silently decided.
    pub withdraw: Option<CancellationToken>,
    pub child_activation: bool,
}

impl NestedToolCallRequest {
    /// Nobody is waiting for the answer any more.
    pub fn is_stale(&self) -> bool {
        self.reply.is_closed()
            || self
                .withdraw
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled)
    }
}

/// Who an extension's `core/call` is made for, as the core knows it: composed
/// by Rust from the extension tool's registration, never from anything the host
/// says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionCaller {
    /// `extension:<plugin>`: named on the approval card and in audit records.
    pub origin: String,
    /// The extension tool the calls are made inside.
    pub tool: String,
    /// The approval-grant scope of that plugin build (`ext:<id>@<hash>`); the
    /// approval keys of its calls are scoped by it, so a grant given to the
    /// model never covers an extension's call and the reverse.
    pub scope: String,
}

impl ExtensionCaller {
    #[must_use]
    pub fn plugin_id(&self) -> Option<&str> {
        self.scope
            .strip_prefix("ext:")
            .and_then(|rest| rest.split_once('@'))
            .map(|(plugin_id, _)| plugin_id)
            .filter(|plugin_id| !plugin_id.is_empty())
    }
}

/// What an extension tool's gate carries beyond the channel: who it is for,
/// and the tool snapshot its calls run against.
struct ExtensionGate {
    caller: ExtensionCaller,
    specs: Vec<Arc<dyn ToolSpec>>,
}

/// Handle a running program uses to reach the engine turn that launched it.
/// Built per `execute_tools` call by the turn loop and carried on that call's
/// [`ToolContext`]; dropped with the call.
#[derive(Clone)]
pub struct NestedCallGate {
    requests: mpsc::Sender<NestedCallRequest>,
    mcp_pool: Option<Arc<AsyncMutex<McpPool>>>,
    tx_event: mpsc::Sender<Event>,
    deadline: Duration,
    /// Set only on the gate of an extension tool's call
    /// ([`Self::for_extension`]).
    extension: Option<Arc<ExtensionGate>>,
}

impl NestedCallGate {
    /// A gate plus the receiver the turn loop serves. `deadline` bounds the
    /// program's own run time; time spent waiting on the gate (approval
    /// cards, hooks, reviews) does not count against it.
    pub fn new(
        mcp_pool: Option<Arc<AsyncMutex<McpPool>>>,
        tx_event: mpsc::Sender<Event>,
        deadline: Duration,
    ) -> (Self, mpsc::Receiver<NestedCallRequest>) {
        let (requests, receiver) = mpsc::channel(MAX_CONCURRENT_CALLS);
        (
            Self {
                requests,
                mcp_pool,
                tx_event,
                deadline,
                extension: None,
            },
            receiver,
        )
    }

    /// This gate serves one extension tool's call: `caller` is who it is for
    /// and `specs` the tool snapshot its core calls run against.
    pub fn for_extension(mut self, caller: ExtensionCaller, specs: Vec<Arc<dyn ToolSpec>>) -> Self {
        self.extension = Some(Arc::new(ExtensionGate { caller, specs }));
        self
    }

    /// The caller and tool snapshot of an extension tool's gate; `None` for
    /// the gate of an `execute_tools` program or an `rlm` call.
    pub fn extension(&self) -> Option<(&ExtensionCaller, &[Arc<dyn ToolSpec>])> {
        self.extension
            .as_deref()
            .map(|gate| (&gate.caller, gate.specs.as_slice()))
    }

    pub fn mcp_pool(&self) -> Option<Arc<AsyncMutex<McpPool>>> {
        self.mcp_pool.clone()
    }

    pub async fn checkpoint(
        &self,
        caller: crate::core::events::SessionCheckpointCaller,
        withdraw: CancellationToken,
    ) -> Result<bool, ToolError> {
        if self.extension.is_none() {
            return Err(ToolError::not_available(
                "session checkpoint requires a directly served plugin invocation",
            ));
        }
        let (reply, answer) = oneshot::channel();
        let request = NestedCallRequest::Checkpoint {
            caller,
            withdraw: withdraw.clone(),
            reply,
        };
        tokio::select! {
            biased;
            () = withdraw.cancelled() => Err(ToolError::cancelled("session checkpoint was withdrawn")),
            result = async {
                self.requests.send(request).await.map_err(|_| ToolError::not_available("the turn no longer serves session checkpoints"))?;
                answer.await.map_err(|_| ToolError::not_available("owning host did not acknowledge the session checkpoint"))?
            } => result,
        }
    }

    pub async fn user_question(
        &self,
        caller: crate::core::events::SessionCheckpointCaller,
        request: crate::tools::user_input::UserInputRequest,
        withdraw: CancellationToken,
        clock: Arc<Mutex<PauseClock>>,
    ) -> Result<crate::tools::user_input::UserInputResponse, ToolError> {
        if self.extension.is_none() {
            return Err(ToolError::not_available(
                "user questions require a directly served plugin invocation",
            ));
        }
        let (reply, answer) = oneshot::channel();
        let request = NestedCallRequest::UserQuestion {
            caller,
            request,
            withdraw: withdraw.clone(),
            clock,
            reply,
        };
        tokio::select! {
            biased;
            () = withdraw.cancelled() => Err(ToolError::cancelled("user question was withdrawn")),
            result = async {
                self.requests.send(request).await.map_err(|_| ToolError::not_available("the turn no longer serves user questions"))?;
                answer.await.map_err(|_| ToolError::not_available("owning host did not answer the user question"))?
            } => result,
        }
    }

    /// Ask the serving turn loop to decide one nested call. A gate nobody
    /// serves any more refuses.
    pub async fn ask(&self, name: String, input: Value) -> NestedCallVerdict {
        self.ask_withdrawable(name, input, None).await
    }

    /// [`Self::ask`], withdrawn when `withdraw` fires: the request is dropped
    /// if the server has not started it, and the server stops waiting on a
    /// person if it has (the approval is recorded cancelled).
    pub async fn ask_withdrawable(
        &self,
        name: String,
        input: Value,
        withdraw: Option<CancellationToken>,
    ) -> NestedCallVerdict {
        self.ask_request(name, input, withdraw, false).await
    }

    async fn ask_request(
        &self,
        name: String,
        input: Value,
        withdraw: Option<CancellationToken>,
        child_activation: bool,
    ) -> NestedCallVerdict {
        let unavailable = || NestedCallVerdict::Refused {
            error: ToolError::not_available(
                "the turn that launched this program is no longer serving its permission gate",
            ),
            decision: NestedDecision::Refused,
        };
        let cancelled = || NestedCallVerdict::Refused {
            error: ToolError::cancelled("the call was withdrawn before the gate answered"),
            decision: NestedDecision::Refused,
        };
        let (reply, answer) = oneshot::channel();
        let request = NestedCallRequest::Tool(NestedToolCallRequest {
            name,
            input,
            reply,
            withdraw: withdraw.clone(),
            child_activation,
        });
        let wait = async {
            if self.requests.send(request).await.is_err() {
                return unavailable();
            }
            answer.await.unwrap_or_else(|_| unavailable())
        };
        match withdraw {
            None => wait.await,
            Some(withdraw) => tokio::select! {
                biased;
                () = withdraw.cancelled() => cancelled(),
                verdict = wait => verdict,
            },
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl NestedCallGate {
    /// A gate whose server admits every call exactly as asked, for tests of
    /// consumers that are not about admission. Needs a Tokio runtime.
    pub fn admitting_for_test() -> Self {
        Self::answering_for_test(|name, input| NestedCallVerdict::Run {
            name: name.to_string(),
            input: input.clone(),
            supports_parallel: false,
            decision: NestedDecision::Auto,
            hook_context: None,
        })
    }

    /// A gate whose server answers every call with `answer`.
    pub fn answering_for_test(
        answer: impl Fn(&str, &Value) -> NestedCallVerdict + Send + 'static,
    ) -> Self {
        let (tx_event, mut rx_event) = mpsc::channel(64);
        tokio::spawn(async move { while rx_event.recv().await.is_some() {} });
        let (gate, mut requests) = Self::new(None, tx_event, Duration::from_secs(60));
        tokio::spawn(async move {
            while let Some(request) = requests.recv().await {
                let request = match request {
                    NestedCallRequest::Tool(request) => request,
                    NestedCallRequest::UserQuestion { reply, .. } => {
                        let _ = reply.send(Err(ToolError::not_available(
                            "fixture has no user question backend",
                        )));
                        continue;
                    }
                    NestedCallRequest::Checkpoint { reply, .. } => {
                        let _ = reply.send(Err(ToolError::not_available(
                            "fixture has no session checkpoint backend",
                        )));
                        continue;
                    }
                };
                let _ = request.reply.send(answer(&request.name, &request.input));
            }
        });
        gate
    }
}

/// Refusals decided from the request alone: calls that need the turn loop
/// itself or their own approval card stay direct. Checked on the name the
/// program sent, and again by the turn loop on the name planning resolved it
/// to (`Agent` resolves to `agent`) and the final, hook-rewritten input.
///
/// Names compare ASCII case-insensitively: dispatch resolves `Agent` to
/// `agent`, so a case-sensitive list would be a bypass, not a policy.
pub fn refusal_before_gate(name: &str, input: &Value) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if PROHIBITED_NESTED.contains(&lower.as_str())
        || (lower == "github"
            && input.get("action").and_then(Value::as_str) == Some("enable_auto_merge"))
    {
        return Some(format!(
            "`{name}` is not available inside execute_tools programs; call it directly. If it is not in your tool list, tools.load([\"{lower}\"]) adds it to your next step"
        ));
    }
    if matches!(lower.as_str(), "bash" | "exec_shell")
        && input.get("interactive").and_then(Value::as_bool) == Some(true)
    {
        return Some(format!(
            "`{name}` with interactive:true needs the terminal; call it directly. If it is not in your tool list, tools.load([\"{lower}\"]) adds it to your next step"
        ));
    }
    if input.get("sandbox_permissions").is_some() {
        return Some(format!(
            "`{name}` requests a sandbox escalation, which needs its own exact-call approval; call it directly. If it is not in your tool list, tools.load([\"{lower}\"]) adds it to your next step"
        ));
    }
    if crate::tools::approval_cache::deepseek_fetch(name, input) {
        return Some("DeepSeek URL sharing requires a direct call for approval".to_string());
    }
    if crate::tools::approval_cache::computer_use_user_gate(name, input).is_some()
        || crate::tools::approval_cache::computer_use_batch_hidden_gate(name, input).is_some()
    {
        return Some(format!(
            "Computer Use call `{name}` requires human review; it needs its own approval card, so call it directly and let the user decide. If it is not in your tool list, tools.load([\"{name}\"]) adds it to your next step"
        ));
    }
    if crate::extension_host::creator_policy::is_creator_plugin_manager_name(&lower)
        && !crate::extension_host::creator_policy::is_list_action(input)
    {
        return Some(format!(
            "`{name}` changes plugins and is not available inside execute_tools programs; call it directly. If it is not in your tool list, tools.load([\"{lower}\"]) adds it to your next step"
        ));
    }
    if McpPool::is_mcp_tool(name)
        && name.ends_with(&format!("_{}", crate::mcp::AUTHENTICATE_TOOL_NAME))
    {
        return Some(format!(
            "`{name}` starts an MCP sign-in; call it directly. If it is not in your tool list, tools.load([\"{name}\"]) adds it to your next step"
        ));
    }
    None
}

// ---------------------------------------------------------------------------
// Receipts
// ---------------------------------------------------------------------------

/// What was cut from an oversized value, and where the whole value went.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
struct Truncation {
    original_bytes: usize,
    kept_bytes: usize,
    spill_path: Option<String>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    retrieve_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum CallStatus {
    /// Started and not yet finished. Left in place when the run ends early,
    /// so the receipt says the call may have partially run.
    InFlight,
    Ok,
    Failed,
    Refused,
}

/// One nested call, as recorded by the host — not the script. The receipt is
/// what makes "no failures found" distinguishable from "nothing ran".
#[derive(Debug, Clone, serde::Serialize)]
struct CallReceipt {
    #[serde(skip_serializing)]
    seq: usize,
    tool: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    decision: Option<NestedDecision>,
    status: CallStatus,
    ok: bool,
    elapsed_ms: u64,
    bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncated: Option<Truncation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    /// `additionalContext` a tool_call_before hook attached to this call,
    /// the same text a direct call appends to its result (#3026).
    #[serde(skip_serializing_if = "Option::is_none")]
    hook_context: Option<String>,
}

#[derive(Debug, Clone)]
struct ReturnedMedia {
    blocks: Vec<ToolResultContentBlock>,
    result: Value,
    content: Option<Value>,
    screen_capture: bool,
}

/// Run clock that stops while the program waits on the gate, so a person
/// taking a minute on an approval card does not spend the program's budget.
/// An extension tool's `tool/call` deadline runs on the same clock
/// (`extension_host::supervisor::HostProcess::call_with_clock`), paused while
/// one of its `core/call`s waits on the gate.
pub struct PauseClock {
    started: Instant,
    paused: Duration,
    depth: usize,
    since: Option<Instant>,
}

impl PauseClock {
    pub(crate) fn new() -> Self {
        Self {
            started: Instant::now(),
            paused: Duration::ZERO,
            depth: 0,
            since: None,
        }
    }

    fn pause(&mut self) {
        if self.depth == 0 {
            self.since = Some(Instant::now());
        }
        self.depth += 1;
    }

    fn resume(&mut self) {
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0
            && let Some(since) = self.since.take()
        {
            self.paused += since.elapsed();
        }
    }

    fn active(&self) -> Duration {
        let paused = self.paused + self.since.map_or(Duration::ZERO, |since| since.elapsed());
        self.started.elapsed().saturating_sub(paused)
    }

    /// Time left before `deadline`, or `None` once it has passed. While the
    /// clock is paused its budget is frozen, so the caller looks again shortly
    /// ([`PAUSED_WATCHDOG_POLL`]): sleeping out the whole deadline would let it
    /// overrun by that much once the pause ends.
    pub fn remaining(&self, deadline: Duration) -> Option<Duration> {
        if self.depth > 0 {
            return Some(PAUSED_WATCHDOG_POLL.min(deadline));
        }
        deadline
            .checked_sub(self.active())
            .filter(|left| !left.is_zero())
    }
}

pub struct PauseGuard<'a>(&'a Mutex<PauseClock>);

impl<'a> PauseGuard<'a> {
    pub fn new(clock: &'a Mutex<PauseClock>) -> Self {
        if let Ok(mut clock) = clock.lock() {
            clock.pause();
        }
        Self(clock)
    }
}

impl Drop for PauseGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut clock) = self.0.lock() {
            clock.resume();
        }
    }
}

/// Abort a spawned nested call when the program stops waiting for it.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// ---------------------------------------------------------------------------
// Invoker
// ---------------------------------------------------------------------------

#[derive(Default)]
struct NestedEffects {
    usage_batch: crate::cost_status::RuntimeUsageBatch,
    mcp_catalog_changed: bool,
    backgrounded: bool,
    evidence_available: bool,
    goal_tool_ran: bool,
    goal_created: bool,
    edited_calls: Vec<(String, Value)>,
}

const MAX_NESTED_EDITED_CALLS: usize = 64;

/// [`ToolInvoker`] over a snapshot of the parent turn's registry.
///
/// The snapshot (a registry of the spec Arcs under a cloned [`ToolContext`])
/// is taken at dispatch so the invoker is `'static` for the VM thread. Nested
/// calls run on the engine's runtime (captured at dispatch), not the VM
/// thread's.
pub struct CodemodeInvoker {
    registry: Arc<ToolRegistry>,
    context: ToolContext,
    gate: Option<NestedCallGate>,
    runtime: Option<tokio::runtime::Handle>,
    semaphore: Arc<Semaphore>,
    /// Non-parallel nested calls take this exclusively; parallel-safe ones
    /// share it, mirroring how the engine schedules direct calls.
    order: RwLock<()>,
    receipts: Mutex<Vec<CallReceipt>>,
    media: Mutex<Vec<ReturnedMedia>>,
    effects: Mutex<NestedEffects>,
    clock: Arc<Mutex<PauseClock>>,
    spill_prefix: String,
    /// Refusals beyond code mode's own, decided from the request alone before
    /// the gate is asked (an extension's list: `extension_host::core_call`).
    extra_refusal: Option<ExtraRefusal>,
}

/// A refusal decided from the specs, the tool name and its input.
pub type ExtraRefusal = fn(&[Arc<dyn ToolSpec>], &str, &Value) -> Option<String>;

/// Why a gated call did not produce a result. The decision is what the gate
/// recorded; a caller that is not code mode maps it to its own error codes.
#[derive(Debug)]
pub enum NestedFailure {
    /// Refused or denied: nothing ran.
    Rejected {
        decision: NestedDecision,
        message: String,
    },
    /// The seam broke, the call timed out or was cancelled.
    Unavailable(String),
}

impl From<NestedFailure> for DriverError {
    fn from(failure: NestedFailure) -> Self {
        match failure {
            NestedFailure::Rejected { message, .. } => DriverError::Rejected(message),
            NestedFailure::Unavailable(message) => DriverError::Unavailable(message),
        }
    }
}

impl CodemodeInvoker {
    fn new(specs: Vec<Arc<dyn ToolSpec>>, context: ToolContext) -> Self {
        let mut context = context;
        let gate = context.execution.nested_call_gate.take();
        let spill_prefix = context
            .origin_tool_call_id
            .clone()
            .unwrap_or_else(|| EXECUTE_TOOLS_TOOL_NAME.to_string());
        Self::with_gate(specs, context, gate, spill_prefix, None)
    }

    /// The machinery for an extension tool's `core/call`s: the same gate,
    /// executor, receipts, concurrency cap and pausable clock as a program's
    /// nested calls, with `extra_refusal` added to what is refused outright.
    /// `context` is the extension tool's own; its gate is the one given here,
    /// which the tool's calls then never see again.
    pub fn for_extension(
        specs: Vec<Arc<dyn ToolSpec>>,
        mut context: ToolContext,
        gate: NestedCallGate,
        spill_prefix: String,
        extra_refusal: ExtraRefusal,
    ) -> Self {
        context.execution.nested_call_gate = None;
        context.execution.strict_workspace_confinement = true;
        context.execution.trust_mode = false;
        context.execution.follow_symlinks = false;
        context.execution.trusted_external_paths.clear();
        context.read_only_roots.clear();
        Self::with_gate(
            specs,
            context,
            Some(gate),
            spill_prefix,
            Some(extra_refusal),
        )
    }

    fn with_gate(
        specs: Vec<Arc<dyn ToolSpec>>,
        context: ToolContext,
        gate: Option<NestedCallGate>,
        spill_prefix: String,
        extra_refusal: Option<ExtraRefusal>,
    ) -> Self {
        let mut registry = ToolRegistry::new(context.clone());
        registry.register_all(specs);
        Self {
            registry: Arc::new(registry),
            context,
            gate,
            runtime: tokio::runtime::Handle::try_current().ok(),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_CALLS)),
            order: RwLock::new(()),
            receipts: Mutex::new(Vec::new()),
            media: Mutex::new(Vec::new()),
            effects: Mutex::new(NestedEffects::default()),
            clock: Arc::new(Mutex::new(PauseClock::new())),
            spill_prefix,
            extra_refusal,
        }
    }

    fn deadline(&self) -> Duration {
        self.gate
            .as_ref()
            .map_or(FALLBACK_RUN_DEADLINE, |gate| gate.deadline)
    }

    fn pause(&self) -> PauseGuard<'_> {
        PauseGuard::new(&self.clock)
    }

    /// Time left before the deadline ([`PauseClock::remaining`]).
    fn remaining(&self, deadline: Duration) -> Option<Duration> {
        self.clock.lock().ok()?.remaining(deadline)
    }

    /// The clock the run's deadline is measured on, for a caller whose own
    /// deadline must stop while this run waits on the gate.
    pub fn clock(&self) -> Arc<Mutex<PauseClock>> {
        Arc::clone(&self.clock)
    }

    fn begin(&self, tool: &str) -> usize {
        let Ok(mut receipts) = self.receipts.lock() else {
            return 0;
        };
        let seq = receipts.len() + 1;
        receipts.push(CallReceipt {
            seq,
            tool: tool.to_string(),
            decision: None,
            status: CallStatus::InFlight,
            ok: false,
            elapsed_ms: 0,
            bytes: 0,
            truncated: None,
            note: None,
            hook_context: None,
        });
        seq
    }

    fn finish(&self, seq: usize, update: impl FnOnce(&mut CallReceipt)) {
        if let Ok(mut receipts) = self.receipts.lock()
            && let Some(receipt) = receipts.iter_mut().find(|receipt| receipt.seq == seq)
        {
            update(receipt);
        }
    }

    fn drain(&self) -> Vec<CallReceipt> {
        self.receipts
            .lock()
            .map(|receipts| receipts.clone())
            .unwrap_or_default()
    }

    fn returned_media(&self, program_result: &Value) -> (Vec<ToolResultContentBlock>, bool) {
        let Ok(media) = self.media.lock() else {
            return (Vec::new(), false);
        };
        let Some(record) = media
            .iter()
            .rev()
            .find(|record| value_contains_value(program_result, &record.result))
            .or_else(|| {
                media.iter().rev().find(|record| {
                    record
                        .content
                        .as_ref()
                        .is_some_and(|content| value_contains_value(program_result, content))
                })
            })
        else {
            return (Vec::new(), false);
        };
        (record.blocks.clone(), record.screen_capture)
    }

    fn refused(
        &self,
        seq: usize,
        started: Instant,
        decision: NestedDecision,
        note: String,
    ) -> NestedFailure {
        self.finish(seq, |receipt| {
            receipt.decision = Some(decision);
            receipt.status = CallStatus::Refused;
            receipt.elapsed_ms = started.elapsed().as_millis() as u64;
            receipt.note = Some(note.clone());
        });
        NestedFailure::Rejected {
            decision,
            message: note,
        }
    }

    fn ungated_catalog(&self) -> Vec<Tool> {
        let mut tools = self.registry.to_api_tools();
        tools.retain(|tool| {
            !McpPool::is_mcp_tool(&tool.name)
                && self.registry.get(&tool.name).is_some_and(|spec| {
                    spec.is_read_only() && spec.approval_requirement() == ApprovalRequirement::Auto
                })
        });
        tools
    }

    /// Admission when no engine gate serves the program.
    fn ungated_admission(&self, name: &str, input: &Value) -> Result<(), String> {
        if McpPool::is_mcp_tool(name) {
            return Err(format!(
                "`{name}` is an MCP tool; no engine turn serves this program's session permission gate, so call it directly"
            ));
        }
        let Some(spec) = self.registry.get(name) else {
            return Err(
                crate::core::engine::tool_catalog::unknown_program_tool_message(
                    &self.ungated_catalog(),
                    name,
                ),
            );
        };
        if !spec.is_read_only_for(input) {
            return Err(format!(
                "`{name}` can mutate; without a session permission gate code mode executes read-only calls only"
            ));
        }
        if spec.approval_requirement_for(input) != ApprovalRequirement::Auto {
            return Err(format!(
                "`{name}` needs approval; without a session permission gate code mode executes only auto-approved calls"
            ));
        }
        if !self.context.auto_approve
            && self.context.approval_mode == codewhale_execpolicy::ApprovalMode::Suggest
            && crate::core::engine::tool_catalog::is_shell_tool_name(name)
        {
            return Err(format!(
                "`{name}` runs a command, and Ask asks before every command; without a session permission gate code mode cannot ask, so call it directly"
            ));
        }
        enforce_tool_authority(name, input, spec.as_ref(), &self.context)
            .map_err(|err| err.to_string())
    }

    /// Execute an admitted call on the engine runtime: MCP through the
    /// session pool (same dispatcher as a direct call), everything else
    /// through the registry under the turn's authority envelope. Either way a
    /// sub-agent's call is first admitted against its grant, as its direct
    /// call is.
    async fn execute(
        &self,
        name: &str,
        input: Value,
        mcp_binding: crate::mcp::McpCallBinding,
    ) -> Result<RichToolResult, ToolError> {
        let mut context = self.context.clone();
        context.mcp_binding = mcp_binding;
        self.execute_in(name, input, context).await
    }

    async fn execute_in(
        &self,
        name: &str,
        input: Value,
        context: ToolContext,
    ) -> Result<RichToolResult, ToolError> {
        use crate::core::engine::tool_execution::OperationSpanGuard;
        let action_id = super::activity::action_id(name, &input);
        let mcp = if McpPool::is_mcp_tool(name) {
            let Some(gate) = self.gate.as_ref() else {
                return Err(ToolError::not_available(format!(
                    "MCP tool `{name}` needs the session MCP pool"
                )));
            };
            let Some(pool) = gate.mcp_pool.clone() else {
                return Err(ToolError::not_available(format!(
                    "MCP is not connected for this turn, so `{name}` cannot run"
                )));
            };
            Some((pool, gate.tx_event.clone()))
        } else {
            None
        };
        let activity_kind = match mcp.as_ref() {
            Some((pool, _)) => pool
                .lock()
                .await
                .resolved_tool_servers()
                .get(name)
                .map(|server| super::activity::mcp_activity_kind(server)),
            None => super::activity::registry_activity_kind(name, &input),
        };
        let registry = Arc::clone(&self.registry);
        let name = name.to_string();
        let tx = self.gate.as_ref().map(|gate| gate.tx_event.clone());
        let cancel = self.context.cancel_token.clone();
        let call_id = self
            .context
            .origin_tool_call_id
            .clone()
            .unwrap_or_else(|| self.spill_prefix.clone());
        let future = async move {
            if cancel.as_ref().is_some_and(CancellationToken::is_cancelled) {
                return Err(ToolError::cancelled("Nested dispatch admission cancelled."));
            }
            let span = match (tx.as_ref(), activity_kind) {
                (Some(tx), Some(kind)) => Some(
                    OperationSpanGuard::reserve(
                        tx,
                        &call_id,
                        kind,
                        Some(action_id),
                        cancel.clone(),
                    )
                    .await,
                ),
                _ => None,
            };
            if cancel.as_ref().is_some_and(CancellationToken::is_cancelled) {
                return Err(ToolError::cancelled("Nested dispatch admission cancelled."));
            }
            let Some((pool, tx_event)) = mcp else {
                return registry
                    .execute_rich_full_with_context(&name, input, Some(&context), || {
                        Ok(span.map(OperationSpanGuard::activate))
                    })
                    .await;
            };
            let child = registry.admit_child_call(&name, &input, &context).await?;
            let span = span.map(OperationSpanGuard::activate);
            let outcome = crate::core::engine::Engine::execute_mcp_tool_with_pool(
                pool,
                &tx_event,
                &name,
                input,
                &context.disallowed_tools,
                // Calls a program makes never carry a person's decision.
                None,
                context.account_fence.as_deref(),
                context.mcp_binding,
                child
                    .as_ref()
                    .and_then(|_| registry.delegated_mcp_read(&name)),
            )
            .await;
            if let Some(span) = span {
                span.complete(super::activity::operation_outcome(
                    &outcome,
                    cancel.as_ref().is_some_and(CancellationToken::is_cancelled),
                ))
                .await;
            }
            if outcome.as_ref().is_ok_and(|result| result.result.success)
                && let Some((authority, writes)) = child
            {
                authority.record_settled_writes(writes).await;
            }
            outcome
        };
        match self.runtime.as_ref() {
            Some(runtime) => {
                let mut task = AbortOnDrop(runtime.spawn(future));
                match (&mut task.0).await {
                    Ok(result) => result,
                    Err(err) => Err(ToolError::execution_failed(format!(
                        "nested call did not complete: {err}"
                    ))),
                }
            }
            None => future.await,
        }
    }

    fn record_effects(
        &self,
        name: &str,
        input: Option<&Value>,
        success: bool,
        metadata: Option<&Value>,
        truncated: Option<&Truncation>,
    ) {
        let Ok(mut effects) = self.effects.lock() else {
            return;
        };
        if let Some(meta) = metadata {
            if let Some(batch) = crate::cost_status::child_usage_records_from_metadata(meta) {
                effects.usage_batch.decisions.extend(batch.decisions);
                effects.usage_batch.records.extend(batch.records);
                effects.usage_batch.drop_records.extend(batch.drop_records);
                effects.usage_batch.dropped_records = effects
                    .usage_batch
                    .dropped_records
                    .saturating_add(batch.dropped_records);
            }
            if meta.get("mcp_catalog_changed").and_then(Value::as_bool) == Some(true) {
                effects.mcp_catalog_changed = true;
            }
            if crate::core::engine::tool_catalog::result_started_background_shell_job(Some(meta)) {
                effects.backgrounded = true;
            }
            if meta.get("evidence_available").and_then(Value::as_bool) == Some(true)
                || crate::core::engine::offers_retrieval(Some(meta))
            {
                effects.evidence_available = true;
            }
        }
        if truncated.is_some_and(|trunc| trunc.retrieve_ref.is_some()) {
            effects.evidence_available = true;
        }
        if matches!(name, "create_goal" | "update_goal") {
            effects.goal_tool_ran = true;
            if name == "create_goal" && success {
                effects.goal_created = true;
            }
        }
        if success
            && let Some(call_input) = input
            && metadata
                .and_then(|meta| meta.get("dry_run"))
                .and_then(Value::as_bool)
                != Some(true)
            && effects.edited_calls.len() < MAX_NESTED_EDITED_CALLS
        {
            effects
                .edited_calls
                .push((name.to_string(), call_input.clone()));
        }
    }

    fn mark_evidence_available(&self) {
        if let Ok(mut effects) = self.effects.lock() {
            effects.evidence_available = true;
        }
    }

    fn take_effects(&self) -> NestedEffects {
        self.effects
            .lock()
            .map(|mut effects| std::mem::take(&mut *effects))
            .unwrap_or_default()
    }

    /// Shape one finished call for the program and complete its receipt.
    fn deliver(
        &self,
        seq: usize,
        started: Instant,
        name: &str,
        input: Option<&Value>,
        decision: NestedDecision,
        outcome: Result<RichToolResult, ToolError>,
        screen_capture: bool,
    ) -> Result<ToolCallResponse, NestedFailure> {
        let elapsed_ms = started.elapsed().as_millis() as u64;
        match outcome {
            Ok(rich) => {
                let blocks = rich.content_blocks.clone();
                let result = rich.into_result();
                let success = result.success;
                let (payload, raw_len, truncated) = self.bounded_envelope(seq, name, &result);
                if !blocks.is_empty() && success {
                    let content = payload
                        .get("content")
                        .filter(|value| !value.is_null())
                        .cloned();
                    if let Ok(mut media) = self.media.lock() {
                        media.push(ReturnedMedia {
                            blocks,
                            result: payload.clone(),
                            content,
                            screen_capture,
                        });
                    }
                }
                self.record_effects(
                    name,
                    input,
                    success,
                    result.metadata.as_ref(),
                    truncated.as_ref(),
                );
                self.finish(seq, |receipt| {
                    receipt.decision = Some(decision);
                    receipt.status = if success {
                        CallStatus::Ok
                    } else {
                        CallStatus::Failed
                    };
                    receipt.ok = success;
                    receipt.elapsed_ms = elapsed_ms;
                    receipt.bytes = raw_len;
                    receipt.truncated = truncated;
                });
                Ok(ToolCallResponse {
                    ok: success,
                    result: payload,
                })
            }
            Err(err) => {
                let message = err.to_string();
                // Validation-shaped failures mean nothing ran (admission);
                // execution failures ran and failed (agent kind via ok:false);
                // seam breaks are unavailable.
                match err {
                    ToolError::InvalidInput { .. } | ToolError::MissingField { .. } => {
                        let signature = self
                            .registry
                            .to_api_tools()
                            .into_iter()
                            .find(|tool| tool.name == name)
                            .map(|tool| python_signature(&tool));
                        let enriched = match signature {
                            Some(sig) => format!("{message} (expected signature: {sig})"),
                            None => message,
                        };
                        Err(self.refused(seq, started, decision, enriched))
                    }
                    ToolError::PathEscape { .. } | ToolError::PermissionDenied { .. } => {
                        Err(self.refused(seq, started, decision, message))
                    }
                    ToolError::Timeout { .. }
                    | ToolError::Cancelled { .. }
                    | ToolError::NotAvailable { .. } => {
                        self.finish(seq, |receipt| {
                            receipt.decision = Some(decision);
                            receipt.status = CallStatus::Failed;
                            receipt.elapsed_ms = elapsed_ms;
                            receipt.note = Some(message.clone());
                        });
                        Err(NestedFailure::Unavailable(message))
                    }
                    ToolError::ExecutionFailed { .. } => {
                        let bytes = message.len();
                        let (text, truncated) = bound_text(
                            message,
                            PER_CALL_RESULT_CAP_BYTES,
                            &self.spill_id(seq, name),
                            &self.context.state_namespace,
                        );
                        self.finish(seq, |receipt| {
                            receipt.decision = Some(decision);
                            receipt.status = CallStatus::Failed;
                            receipt.elapsed_ms = elapsed_ms;
                            receipt.bytes = bytes;
                            receipt.truncated = truncated;
                        });
                        Ok(ToolCallResponse {
                            ok: false,
                            result: text,
                        })
                    }
                }
            }
        }
    }

    /// Spillover id for one nested call's full output.
    fn spill_id(&self, seq: usize, name: &str) -> String {
        format!("{}-nested-{seq}-{name}", self.spill_prefix)
    }

    /// Stable envelope: the tool's text content (parsed as JSON when it is
    /// JSON), its structured metadata, and `truncated` (null unless cut).
    /// An oversized result keeps the same keys: JSON `content` keeps its
    /// shape with trailing elements and string tails cut, text `content`
    /// becomes its head, and `truncated` says how much there was, where the
    /// whole output was saved, and the `ref` that pages it.
    fn bounded_envelope(
        &self,
        seq: usize,
        name: &str,
        result: &ToolResult,
    ) -> (Value, usize, Option<Truncation>) {
        let metadata = result.metadata.clone().unwrap_or(Value::Null);
        let mut content = serde_json::from_str(&result.content)
            .unwrap_or_else(|_| Value::String(result.content.clone()));
        if McpPool::is_mcp_tool(name)
            && let Some(envelope) = content.as_object()
            && envelope
                .keys()
                .all(|key| key == "content" || key == "isError")
            && envelope
                .get("isError")
                .is_none_or(|value| value == &Value::Bool(false))
            && let Some(blocks) = envelope.get("content").and_then(Value::as_array)
            && let [block] = blocks.as_slice()
            && let Some(fields) = block.as_object()
            && fields.keys().all(|key| key == "type" || key == "text")
            && block.get("type").and_then(Value::as_str) == Some("text")
            && let Some(text) = block.get("text").and_then(Value::as_str)
            && let Ok(parsed) = serde_json::from_str::<Value>(text)
        {
            content = parsed;
        }
        let mut payload =
            json!({ "content": content, "metadata": metadata, "truncated": Value::Null });
        let raw = payload.to_string();
        if raw.len() <= PER_CALL_RESULT_CAP_BYTES {
            return (payload, raw.len(), None);
        }
        let (spill_path, retrieve_ref) = spill(
            &self.spill_id(seq, name),
            &raw,
            &self.context.state_namespace,
        );
        let metadata_len = metadata.to_string().len();
        let metadata = if metadata_len <= PER_CALL_RESULT_CAP_BYTES / 4 {
            metadata
        } else {
            Value::Null
        };
        let content = match payload["content"].take() {
            Value::String(text) => Value::String(char_prefix(&text, PER_CALL_RESULT_CAP_BYTES / 2)),
            value => crate::tools::truncate::shrink_json(value, PER_CALL_RESULT_CAP_BYTES / 2).0,
        };
        let kept_bytes = match &content {
            Value::String(text) => text.len(),
            value => crate::tools::truncate::json_len(value),
        };
        let truncation = Truncation {
            original_bytes: raw.len(),
            kept_bytes,
            spill_path,
            retrieve_ref,
        };
        (
            json!({
                "content": content,
                "metadata": metadata,
                "truncated": truncation,
            }),
            raw.len(),
            Some(truncation),
        )
    }
}

/// The receipts' bounds when they are attached to another tool's result.
const RECEIPT_NOTE_BYTES: usize = 256;

impl CodemodeInvoker {
    /// The receipts of the calls so far as JSON, at most `max` of them with
    /// each note cut short: what an extension tool's result records about the
    /// core calls it made. The count says how many there were in all.
    pub fn receipts_json(&self, max: usize) -> Value {
        let receipts = self.drain();
        let total = receipts.len();
        let shown: Vec<CallReceipt> = receipts
            .into_iter()
            .take(max)
            .map(|mut receipt| {
                receipt.note = receipt
                    .note
                    .map(|note| char_prefix(&note, RECEIPT_NOTE_BYTES));
                receipt.hook_context = None;
                receipt
            })
            .collect();
        json!({ "total": total, "calls": shown })
    }

    /// One gated call: refuse it outright if it is on a refusal list, ask the
    /// engine's gate (the program is paused meanwhile), then run it and shape
    /// the answer, recording a receipt throughout. `withdraw` stops the wait
    /// for a slot, the gate's wait on a person, and the execution.
    pub async fn call(
        &self,
        tool: String,
        input: Value,
        withdraw: Option<&CancellationToken>,
    ) -> Result<ToolCallResponse, NestedFailure> {
        let permit = self.semaphore.clone().acquire_owned();
        let _permit = match withdraw {
            None => permit.await,
            Some(withdraw) => tokio::select! {
                biased;
                () = withdraw.cancelled() => {
                    return Err(NestedFailure::Unavailable("the call was withdrawn".to_string()));
                }
                permit = permit => permit,
            },
        }
        .map_err(|_| NestedFailure::Unavailable("code-mode run shut down".to_string()))?;
        let started = Instant::now();
        let seq = self.begin(&tool);

        if let Some(note) = refusal_before_gate(&tool, &input).or_else(|| {
            self.extra_refusal
                .and_then(|refuse| refuse(&self.registry.all(), &tool, &input))
        }) {
            return Err(self.refused(seq, started, NestedDecision::Refused, note));
        }

        let sign_ins = match self.gate.as_ref().and_then(|gate| gate.mcp_pool.as_ref()) {
            Some(pool) if tool.to_ascii_lowercase().contains("mcp") => pool.lock().await.sign_ins(),
            _ => Default::default(),
        };
        let (name, input, supports_parallel, decision, hook_context) = match self.gate.as_ref() {
            Some(gate) => {
                let verdict = {
                    let _paused = self.pause();
                    gate.ask_withdrawable(tool.clone(), input, withdraw.cloned())
                        .await
                };
                match verdict {
                    NestedCallVerdict::Run {
                        name,
                        input,
                        supports_parallel,
                        decision,
                        hook_context,
                    } => (name, input, supports_parallel, decision, hook_context),
                    NestedCallVerdict::Answered {
                        result,
                        decision,
                        hook_context,
                    } => {
                        self.finish(seq, |receipt| receipt.hook_context = hook_context);
                        return self.deliver(
                            seq,
                            started,
                            &tool,
                            None,
                            decision,
                            result.map(RichToolResult::plain),
                            false,
                        );
                    }
                    NestedCallVerdict::Refused { error, decision } => {
                        return Err(self.refused(seq, started, decision, error.to_string()));
                    }
                }
            }
            None if tool == codewhale_tools::names::TOOL_SEARCH_NAME => {
                let found = crate::core::engine::tool_catalog::describe_tools_for_program(
                    &input,
                    &self.ungated_catalog(),
                );
                return self.deliver(
                    seq,
                    started,
                    &tool,
                    None,
                    NestedDecision::Auto,
                    found.map(RichToolResult::plain),
                    false,
                );
            }
            None => {
                if let Err(note) = self.ungated_admission(&tool, &input) {
                    return Err(self.refused(seq, started, NestedDecision::Refused, note));
                }
                (tool.clone(), input, true, NestedDecision::Auto, None)
            }
        };
        let mcp_binding = crate::mcp::McpCallBinding {
            always: None,
            sign_in: sign_ins.of(&name, input["server"].as_str()),
        };
        self.finish(seq, |receipt| {
            if name != tool {
                receipt.tool = name.clone();
            }
            receipt.hook_context = hook_context;
        });

        let edit_input = matches!(
            codewhale_execpolicy::canonical_action::canonical_action_alias(&name, &input),
            "edit_file" | "write_file" | "apply_patch"
        )
        .then(|| input.clone());
        let screen_capture =
            crate::tools::approval_cache::computer_use_screen_capture(&name, &input);
        let run = async {
            if supports_parallel {
                let _shared = self.order.read().await;
                self.execute(&name, input, mcp_binding).await
            } else {
                let _exclusive = self.order.write().await;
                self.execute(&name, input, mcp_binding).await
            }
        };
        let outcome = match withdraw {
            None => run.await,
            Some(withdraw) => tokio::select! {
                biased;
                () = withdraw.cancelled() => {
                    Err(ToolError::cancelled("the call was withdrawn while it ran"))
                }
                outcome = run => outcome,
            },
        };
        self.deliver(
            seq,
            started,
            &name,
            edit_input.as_ref(),
            decision,
            outcome,
            screen_capture,
        )
    }
}

impl CodemodeInvoker {
    pub async fn start_child_activation(
        &self,
        input: Value,
        withdraw: &CancellationToken,
        request: Arc<crate::tools::subagent::ChildActivationRequest>,
    ) -> Result<ToolCallResponse, NestedFailure> {
        let Some(gate) = self.gate.as_ref() else {
            return Err(NestedFailure::Unavailable(
                "child activation requires the turn's permission gate".to_string(),
            ));
        };
        let _permit = tokio::select! {
            biased;
            () = withdraw.cancelled() => {
                return Err(NestedFailure::Unavailable("the call was withdrawn".to_string()));
            }
            permit = self.semaphore.clone().acquire_owned() => permit,
        }
        .map_err(|_| NestedFailure::Unavailable("code-mode run shut down".to_string()))?;
        let started = Instant::now();
        let seq = self.begin("agent");
        let verdict = {
            let _paused = self.pause();
            gate.ask_request("agent".to_string(), input, Some(withdraw.clone()), true)
                .await
        };
        let (input, decision, hook_context) = match verdict {
            NestedCallVerdict::Run {
                name,
                input,
                decision,
                hook_context,
                ..
            } if name == "agent"
                && child_activation_input(&input)
                && input.get("resume_from").and_then(Value::as_str)
                    == request
                        .continuation
                        .as_ref()
                        .map(|source| source.child_id.as_str()) =>
            {
                (input, decision, hook_context)
            }
            NestedCallVerdict::Run { .. } | NestedCallVerdict::Answered { .. } => {
                return Err(self.refused(
                    seq,
                    started,
                    NestedDecision::Refused,
                    "the admitted call is no longer a child activation start".to_string(),
                ));
            }
            NestedCallVerdict::Refused { error, decision } => {
                return Err(self.refused(seq, started, decision, error.to_string()));
            }
        };
        self.finish(seq, |receipt| receipt.hook_context = hook_context);
        let mut context = self.context.clone();
        context.execution.child_activation = Some(request);
        let outcome = {
            let _exclusive = self.order.write().await;
            tokio::select! {
                biased;
                () = withdraw.cancelled() => Err(ToolError::cancelled("the call was withdrawn while it ran")),
                outcome = self.execute_in("agent", input, context) => outcome,
            }
        };
        self.deliver(seq, started, "agent", None, decision, outcome, false)
    }
}

pub fn child_activation_input(input: &Value) -> bool {
    input.as_object().is_some_and(|object| {
        object.get("action").and_then(Value::as_str) == Some("start")
            && object.get("prompt").and_then(Value::as_str).is_some()
            && match (
                object.get("fork_context").and_then(Value::as_bool),
                object.get("resume_from"),
            ) {
                (Some(false), None) => true,
                (Some(true), Some(Value::String(id))) => !id.is_empty(),
                _ => false,
            }
            && object.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "action" | "prompt" | "model" | "fork_context" | "resume_from"
                )
            })
    })
}

#[async_trait]
impl ToolInvoker for CodemodeInvoker {
    async fn invoke(&self, request: ToolCallRequest) -> Result<ToolCallResponse, DriverError> {
        let ToolCallRequest { mut tool, input } = request;
        if let Some(op) = tool.strip_prefix("computer_use.") {
            let resolved = self.call(
                codewhale_tools::names::TOOL_SEARCH_NAME.into(),
                json!({"mode": "resolve", "namespace": "computer_use", "query": "computer_use", "op": op}),
                None,
            ).await.map_err(DriverError::from)?;
            if !resolved.ok {
                return Ok(resolved);
            }
            let Some(name) = resolved
                .result
                .pointer("/content/name")
                .and_then(Value::as_str)
                .filter(|name| crate::mcp::computer_use_operation(name) == Some(op))
            else {
                return Err(DriverError::Rejected(
                    "Computer Use operation unavailable".into(),
                ));
            };
            tool = name.to_owned();
        }
        self.call(tool, input, None)
            .await
            .map_err(DriverError::from)
    }
}

#[derive(Default)]
struct CodemodeLogBuffer {
    lines: Vec<String>,
    total_bytes: usize,
    dropped: usize,
}

#[derive(Default)]
pub struct CodemodeDriver {
    logs: Mutex<CodemodeLogBuffer>,
}

impl CodemodeDriver {
    fn log_lines(&self) -> Vec<String> {
        self.logs
            .lock()
            .map(|logs| {
                let mut lines = logs.lines.clone();
                if logs.dropped > 0 {
                    lines.push(format!("... ({} log entries omitted)", logs.dropped));
                }
                lines
            })
            .unwrap_or_default()
    }
}

#[async_trait]
impl WorkflowDriver for CodemodeDriver {
    async fn spawn_task(&self, _request: TaskRequest) -> Result<SpawnedTask, DriverError> {
        Err(DriverError::Rejected(
            "task() is unavailable in execute_tools programs; tools.call() composes direct tool calls"
                .to_string(),
        ))
    }

    fn progress(&self, event: ProgressEvent) {
        let ProgressEvent::Log { message } = event else {
            return;
        };
        let Ok(mut logs) = self.logs.lock() else {
            return;
        };
        if logs.dropped > 0
            || logs.lines.len() >= MAX_LOG_LINES
            || logs.total_bytes >= MAX_LOG_TOTAL_BYTES
        {
            logs.dropped = logs.dropped.saturating_add(1);
            return;
        }
        let line = if message.len() > MAX_LOG_LINE_BYTES {
            format!("{}...", char_prefix(&message, MAX_LOG_LINE_BYTES - 3))
        } else {
            message
        };
        let remaining = MAX_LOG_TOTAL_BYTES.saturating_sub(logs.total_bytes);
        if line.len() > remaining {
            logs.dropped = logs.dropped.saturating_add(1);
            return;
        }
        logs.total_bytes = logs.total_bytes.saturating_add(line.len());
        logs.lines.push(line);
    }

    fn cancel_all(&self) {}
}

const SIGNATURE_TOP_FIELDS: usize = 12;
const SIGNATURE_NESTED_FIELDS: usize = 6;
const SIGNATURE_MAX_DEPTH: usize = 3;
const SIGNATURE_MAX_VARIANTS: usize = 6;
const SIGNATURE_MAX_BYTES: usize = 1024;

pub(crate) fn python_signature(tool: &Tool) -> String {
    python_signature_as(tool, &crate::mcp::names::program_name(&tool.name))
}

pub(crate) fn python_signature_as(tool: &Tool, name: &str) -> String {
    let signature = format!(
        "{name}(args: {}) -> dict",
        python_fields(&tool.input_schema, 0)
    );
    if signature.len() <= SIGNATURE_MAX_BYTES {
        signature
    } else {
        format!("{} ...", char_prefix(&signature, SIGNATURE_MAX_BYTES))
    }
}

fn python_fields(schema: &Value, depth: usize) -> String {
    let Some(props) = schema
        .get("properties")
        .and_then(Value::as_object)
        .filter(|props| !props.is_empty())
    else {
        return if depth == 0 {
            "{}".to_string()
        } else {
            "dict".to_string()
        };
    };
    if depth >= SIGNATURE_MAX_DEPTH {
        return "dict".to_string();
    }
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut keys: Vec<&str> = props.keys().map(String::as_str).collect();
    keys.sort_by_key(|key| (!required.contains(key), *key));
    let limit = if depth == 0 {
        SIGNATURE_TOP_FIELDS
    } else {
        SIGNATURE_NESTED_FIELDS
    };
    let mut fields: Vec<String> = keys
        .iter()
        .take(limit)
        .map(|key| {
            let ty = python_type(&props[*key], depth + 1);
            let name = json!(key);
            if required.contains(key) {
                format!("{name}: {ty}")
            } else {
                format!("{name}: NotRequired[{ty}]")
            }
        })
        .collect();
    if keys.len() > limit {
        fields.push(format!("... (+{} more)", keys.len() - limit));
    }
    format!("{{{}}}", fields.join(", "))
}

fn python_type(schema: &Value, depth: usize) -> String {
    if depth > SIGNATURE_MAX_DEPTH {
        return "Any".into();
    }
    if let Some(values) = schema
        .get("enum")
        .and_then(Value::as_array)
        .filter(|values| !values.is_empty())
    {
        let mut literals: Vec<String> = values
            .iter()
            .take(SIGNATURE_MAX_VARIANTS)
            .map(python_literal)
            .collect();
        if values.len() > SIGNATURE_MAX_VARIANTS {
            literals.push("...".to_string());
        }
        return format!("Literal[{}]", literals.join(", "));
    }
    if let Some(value) = schema.get("const") {
        return format!("Literal[{}]", python_literal(value));
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(variants) = schema
            .get(key)
            .and_then(Value::as_array)
            .filter(|variants| !variants.is_empty())
        {
            return python_union(
                variants
                    .iter()
                    .take(SIGNATURE_MAX_VARIANTS + 1)
                    .map(|variant| python_type(variant, depth + 1))
                    .collect(),
            );
        }
    }
    match schema.get("type") {
        Some(Value::String(kind)) => python_kind(kind, schema, depth),
        Some(Value::Array(kinds)) => python_union(
            kinds
                .iter()
                .take(SIGNATURE_MAX_VARIANTS + 1)
                .filter_map(Value::as_str)
                .map(|kind| python_kind(kind, schema, depth))
                .collect(),
        ),
        _ if schema.get("properties").is_some() => python_fields(schema, depth),
        _ if schema.get("items").is_some() => python_kind("array", schema, depth),
        _ => "Any".to_string(),
    }
}

fn python_kind(kind: &str, schema: &Value, depth: usize) -> String {
    match kind {
        "string" => "str".to_string(),
        "integer" => "int".to_string(),
        "number" => "float".to_string(),
        "boolean" => "bool".to_string(),
        "null" => "None".to_string(),
        "array" => match schema.get("items") {
            Some(items) if depth < SIGNATURE_MAX_DEPTH => {
                format!("list[{}]", python_type(items, depth))
            }
            _ => "list".to_string(),
        },
        "object" => python_fields(schema, depth),
        _ => "Any".to_string(),
    }
}

fn python_union(parts: Vec<String>) -> String {
    let mut unique: Vec<String> = Vec::new();
    for part in parts {
        if !unique.contains(&part) {
            unique.push(part);
        }
    }
    if unique.is_empty() {
        return "Any".to_string();
    }
    if unique.len() > SIGNATURE_MAX_VARIANTS {
        unique.truncate(SIGNATURE_MAX_VARIANTS);
        unique.push("...".to_string());
    }
    unique.join(" | ")
}

fn python_literal(value: &Value) -> String {
    match value {
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Null => "None".to_string(),
        Value::String(text) => json!(char_prefix(text, 64)).to_string(),
        Value::Number(number) => number.to_string(),
        _ => "...".to_string(),
    }
}

const MAX_DID_YOU_MEAN: usize = 4;

const HINT_DECLARE: &str = "Python has no `const`/`let`/`var`: assign at the top level, e.g. `found = await tools.search(\"prune_context\")`.";
const HINT_FUNCTION: &str =
    "Top-level statements need no wrapper; define helpers with `def name(args):` or `async def`.";
const HINT_BRACES: &str =
    "Python blocks use `:` and indentation, not braces: `if found:` then an indented body.";
const HINT_ARROW: &str = "Python has no `=>`: use `lambda item: ...` or `def`.";
const HINT_STRICT_EQ: &str = "Use `==` / `!=` instead of `===` / `!==`.";
const HINT_LOGIC: &str = "Use `and` / `or` / `not` instead of `&&` / `||` / `!`.";
const HINT_LITERALS: &str =
    "Use `None`, `True` and `False` instead of `null`/`undefined`, `true` and `false`.";
const HINT_TEMPLATE: &str =
    "Python has no backtick templates: use an f-string such as f\"{name}: {count}\".";
const HINT_CONSOLE: &str =
    "Use `print(...)` instead of `console.log(...)`; printed lines come back in `log`.";
const HINT_PROMISE: &str = "Use `await gather(a, b, return_exceptions=True)` and `await` instead of `Promise.all` or `.then(...)`.";
const HINT_JSON: &str =
    "Use `json.dumps(value)` / `json.loads(text)` instead of `JSON.stringify` / `JSON.parse`.";
const HINT_LENGTH: &str =
    "Use `len(items)` instead of `.length` and `items.append(x)` instead of `.push(x)`.";
const HINT_DICT_ATTR: &str = "Tool results are dicts: read `result['content']`, `result['metadata']` and `result['truncated']`, not `result.content`.";
const HINT_AWAIT: &str = "Tool helpers are async: write `await tools.call(name, args)`.";
const HINT_CONTENT_SHAPE: &str = "`content` is parsed JSON when the tool returned JSON and text otherwise: check `isinstance(result['content'], dict)` before indexing.";

fn did_you_mean(code: &str, error: &str) -> Vec<&'static str> {
    let code = python_code_only(code);
    let mut hints: Vec<&'static str> = Vec::new();
    let mut add = |hint: &'static str| {
        if !hints.contains(&hint) {
            hints.push(hint);
        }
    };
    if error.contains("is unavailable in execute_tools programs")
        && error.contains("deterministic sandbox")
    {
        add(
            "Use `return await tools.search('operation')` to find a connected tool, then `return await tools.call(name, args)`. Python cannot launch processes or access the host directly.",
        );
    }
    for line in code.lines() {
        let trimmed = line.trim();
        if ["const ", "let ", "var "]
            .iter()
            .any(|keyword| trimmed.starts_with(keyword))
        {
            add(HINT_DECLARE);
        }
        if trimmed.starts_with("function ") || trimmed.starts_with("async function ") {
            add(HINT_FUNCTION);
        }
        let opens_block = [
            "if ", "if(", "for ", "for(", "while ", "while(", "else", "try", "}",
        ]
        .iter()
        .any(|keyword| trimmed.starts_with(keyword));
        if (opens_block && trimmed.ends_with('{')) || trimmed == "}" {
            add(HINT_BRACES);
        }
    }
    if code.contains("=>") {
        add(HINT_ARROW);
    }
    if code.contains("===") || code.contains("!==") {
        add(HINT_STRICT_EQ);
    }
    let bang_not = code
        .char_indices()
        .any(|(index, ch)| ch == '!' && !code[index + 1..].starts_with('='));
    if code.contains("&&") || code.contains("||") || bang_not {
        add(HINT_LOGIC);
    }
    if ["null", "undefined", "true", "false"]
        .iter()
        .any(|word| contains_word(&code, word))
    {
        add(HINT_LITERALS);
    }
    if code.contains('`') {
        add(HINT_TEMPLATE);
    }
    if code.contains("console.") {
        add(HINT_CONSOLE);
    }
    if code.contains("Promise.") || code.contains(".then(") {
        add(HINT_PROMISE);
    }
    if code.contains("JSON.") {
        add(HINT_JSON);
    }
    let dot_length = code.match_indices(".length").any(|(index, _)| {
        !code[index + ".length".len()..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
    });
    if dot_length || code.contains(".push(") {
        add(HINT_LENGTH);
    }
    if error.contains("has no attribute") {
        add(HINT_DICT_ATTR);
    }
    if error.contains("coroutine") {
        add(HINT_AWAIT);
    }
    if error.contains("indices must be integers") || error.contains("not subscriptable") {
        add(HINT_CONTENT_SHAPE);
    }
    hints.truncate(MAX_DID_YOU_MEAN);
    hints
}

fn contains_word(code: &str, word: &str) -> bool {
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    code.match_indices(word).any(|(index, _)| {
        let before = code[..index].chars().next_back();
        let after = code[index + word.len()..].chars().next();
        !before.is_some_and(|ch| is_ident(ch) || ch == '.') && !after.is_some_and(is_ident)
    })
}

fn python_code_only(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len());
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '#' {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if ch != '\'' && ch != '"' {
            out.push(ch);
            index += 1;
            continue;
        }
        let triple = chars.get(index + 1) == Some(&ch) && chars.get(index + 2) == Some(&ch);
        let width = if triple { 3 } else { 1 };
        out.push_str("\"\"");
        index += width;
        while index < chars.len() {
            if chars[index] == '\\' {
                index += 2;
                continue;
            }
            if chars[index] == '\n' {
                out.push('\n');
                if !triple {
                    index += 1;
                    break;
                }
            }
            if chars[index] == ch
                && (!triple
                    || (chars.get(index + 1) == Some(&ch) && chars.get(index + 2) == Some(&ch)))
            {
                index += width;
                break;
            }
            index += 1;
        }
    }
    out
}

/// Longest prefix of `text` within `max_bytes` that ends on a char boundary.
fn char_prefix(text: &str, max_bytes: usize) -> String {
    let cut = max_bytes.min(text.len());
    let cut = (0..=cut)
        .rev()
        .find(|&index| text.is_char_boundary(index))
        .unwrap_or(0);
    text[..cut].to_string()
}

/// Save a full value through the session spillover store and record which
/// session owns it, so `retrieve_tool_result` can page it by `ref`. The path
/// is `None` when the store is unavailable (the truncation is still
/// reported); the ref is `None` when ownership could not be recorded.
fn spill(id: &str, content: &str, session: &str) -> (Option<String>, Option<String>) {
    let path = match crate::tools::truncate::write_spillover(id, content) {
        Ok(path) => path,
        Err(error) => {
            tracing::warn!(target: "codemode", %error, "nested result spillover failed");
            return (None, None);
        }
    };
    let retrieve_ref = crate::tools::truncate::publish_legacy_spillover_ownership(
        &path,
        session,
        content.as_bytes(),
    )
    .ok()
    .and_then(|_| path.file_stem())
    .map(|stem| stem.to_string_lossy().into_owned());
    (Some(path.display().to_string()), retrieve_ref)
}

/// Bound the program's return value to `cap` serialized bytes. An oversized
/// value keeps its JSON shape with trailing elements and string tails cut,
/// and the truncation record says so.
fn bound_json(
    value: Value,
    cap: usize,
    spill_id: &str,
    session: &str,
) -> (Value, Option<Truncation>) {
    let raw = value.to_string();
    if raw.len() <= cap {
        return (value, None);
    }
    if let Value::String(text) = value {
        return bound_text(text, cap, spill_id, session);
    }
    let (spill_path, retrieve_ref) = spill(spill_id, &raw, session);
    let (kept, _) = crate::tools::truncate::shrink_json(value, cap / 2);
    let truncation = Truncation {
        original_bytes: raw.len(),
        kept_bytes: crate::tools::truncate::json_len(&kept),
        spill_path,
        retrieve_ref,
    };
    (kept, Some(truncation))
}

/// Bound `text` to `cap` bytes: an oversized text becomes its head, the
/// whole text is saved, and the truncation record says so.
fn bound_text(
    text: String,
    cap: usize,
    spill_id: &str,
    session: &str,
) -> (Value, Option<Truncation>) {
    let encoded_len = serde_json::to_string(&text).map_or(text.len(), |encoded| encoded.len());
    if encoded_len <= cap {
        return (Value::String(text), None);
    }
    let head = char_prefix(&text, cap / 2);
    let (spill_path, retrieve_ref) = spill(spill_id, &text, session);
    let truncation = Truncation {
        original_bytes: text.len(),
        kept_bytes: head.len(),
        spill_path,
        retrieve_ref,
    };
    (Value::String(head), Some(truncation))
}

fn value_contains_value(haystack: &Value, needle: &Value) -> bool {
    if haystack == needle {
        return true;
    }
    match haystack {
        Value::Object(map) => map
            .values()
            .any(|value| value_contains_value(value, needle)),
        Value::Array(items) => items
            .iter()
            .any(|value| value_contains_value(value, needle)),
        _ => false,
    }
}

fn receipt_payload(
    success: bool,
    mut body: Value,
    invoker: &CodemodeInvoker,
    driver: &CodemodeDriver,
) -> ToolResult {
    let mut calls = invoker.drain();
    for call in &mut calls {
        if let std::borrow::Cow::Owned(name) = crate::mcp::names::program_name(&call.tool) {
            call.tool = name;
        }
    }
    let effects = invoker.take_effects();
    let ran = calls.iter().any(|call| call.status != CallStatus::Refused);
    if !success
        && body.get("timed_out") != Some(&Value::Bool(true))
        && calls.iter().any(|call| call.status == CallStatus::InFlight)
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert(
            "hint".into(),
            Value::String(
                "Sibling calls remained in_flight when the program raised an exception. Use gather(..., return_exceptions=True) for independent batches so one failure or denial does not abort siblings."
                    .into(),
            ),
        );
    }
    let content = json!({
        "success": success,
        "body": body,
        "calls": calls,
        "log": driver.log_lines(),
    })
    .to_string();
    let mut meta = serde_json::Map::new();
    if !ran {
        meta.insert("executed".into(), Value::Bool(false));
    }
    if effects.mcp_catalog_changed {
        meta.insert("mcp_catalog_changed".into(), Value::Bool(true));
    }
    if effects.backgrounded {
        meta.insert("backgrounded".into(), Value::Bool(true));
    }
    if effects.evidence_available {
        meta.insert("evidence_available".into(), Value::Bool(true));
    }
    if effects.goal_tool_ran {
        meta.insert("nested_goal_tool_ran".into(), Value::Bool(true));
    }
    if effects.goal_created {
        meta.insert("nested_goal_created".into(), Value::Bool(true));
    }
    if !effects.edited_calls.is_empty() {
        meta.insert(
            "nested_edited_calls".into(),
            Value::Array(
                effects
                    .edited_calls
                    .into_iter()
                    .map(|(name, input)| json!({ "name": name, "input": input }))
                    .collect(),
            ),
        );
    }
    let has_usage = !effects.usage_batch.records.is_empty()
        || !effects.usage_batch.drop_records.is_empty()
        || !effects.usage_batch.decisions.is_empty()
        || effects.usage_batch.dropped_records > 0;
    let mut metadata_value = Value::Object(meta);
    if has_usage {
        crate::cost_status::attach_child_usage_batch_metadata(
            &mut metadata_value,
            &effects.usage_batch,
        );
    }
    let metadata = metadata_value
        .as_object()
        .is_some_and(|obj| !obj.is_empty())
        .then_some(metadata_value);
    ToolResult {
        content,
        success,
        metadata,
    }
}

/// Execute one `execute_tools` call: validate, run the program under its
/// deadline, and return the bounded program value plus the host-owned
/// receipt. A script failure or a deadline is a `success: false` payload
/// that still lists every nested call — only VM setup failures are `Err`.
pub async fn execute_tools_tool(
    input: &Value,
    registry: &ToolRegistry,
    context: &ToolContext,
) -> Result<RichToolResult, ToolError> {
    if context.execution.nested_call_gate.is_none()
        && context
            .execution
            .live_posture
            .as_ref()
            .is_some_and(|posture| posture.read().mode() == codewhale_config::AppMode::Plan)
    {
        return Err(ToolError::permission_denied(
            "execute_tools in Plan mode requires the session tool gate.",
        ));
    }
    let (code, args) = match input.get("batch").filter(|value| !value.is_null()) {
        Some(batch) => {
            if input.get("code").is_some_and(|v| !v.is_null())
                || !batch.get("tool").is_some_and(Value::is_string)
                || !batch.get("arguments").is_some_and(Value::is_object)
                || batch.to_string().len() > MAX_CODE_BYTES
            {
                return Err(ToolError::invalid_input(
                    "Supply either code or a bounded batch with tool and arguments.",
                ));
            }
            if context.execution.nested_call_gate.is_none() {
                return Err(ToolError::permission_denied(
                    "A named batch requires the session tool gate.",
                ));
            }
            let mut args = batch.clone();
            if let Some(op) = batch["tool"]
                .as_str()
                .and_then(|name| name.strip_prefix("computer_use."))
            {
                args["tool"] = json!(format!("{}{op}", crate::mcp::names::computer_use_prefix()));
            }
            (
                "return await tools.call(args['tool'], args['arguments'])",
                args,
            )
        }
        None => (required_str(input, "code")?, Value::Null),
    };
    if code.trim().is_empty() {
        return Err(ToolError::missing_field("code"));
    }
    if code.len() > MAX_CODE_BYTES {
        return Err(ToolError::invalid_input(format!(
            "code exceeds {MAX_CODE_BYTES} bytes"
        )));
    }
    let invoker = Arc::new(CodemodeInvoker::new(registry.all(), context.clone()));
    let driver = Arc::new(CodemodeDriver::default());
    let deadline = invoker.deadline();
    let cancel = WorkflowRunCancel::new();
    let vm = WorkflowVm::new();
    let mut run =
        Box::pin(vm.run_tools_script(code, args, driver.clone(), invoker.clone(), cancel.clone()));
    let watchdog = async {
        loop {
            let Some(remaining) = invoker.remaining(deadline) else {
                return Err(format!(
                    "its {}s run deadline (time waiting on approvals is not counted)",
                    deadline.as_secs()
                ));
            };
            tokio::select! {
                result = &mut run => return Ok(result),
                () = tokio::time::sleep(remaining) => {}
            }
        }
    };
    let outcome = match context.child_host.as_ref() {
        Some(child) => child
            .run_tool_bounded(async { Ok::<_, ToolError>(watchdog.await) })
            .await
            .unwrap_or_else(|_| {
                Err("the sub-agent's tool timeout (time waiting on approvals is not counted) or work deadline".to_string())
            }),
        None => watchdog.await,
    };
    let program_result = match outcome {
        Err(stopped_at) => {
            // Stop the VM (and with it every in-flight nested call) before
            // reading the receipt, so the listed state is final.
            cancel.cancel();
            drop(run);
            return Ok(RichToolResult::plain(receipt_payload(
                false,
                json!({
                    "error": format!(
                        "execute_tools stopped at {stopped_at}. Calls with status ok/failed/refused finished; calls still in_flight were cancelled and may have partially run."
                    ),
                    "timed_out": true,
                }),
                &invoker,
                &driver,
            )));
        }
        Ok(Err(err)) => {
            let message = err.to_string();
            let hints = did_you_mean(code, &message);
            let spill_id = format!("{}-error", invoker.spill_prefix);
            let (bounded, truncated) = bound_text(
                message,
                RETURN_CAP_BYTES,
                &spill_id,
                &invoker.context.state_namespace,
            );
            if truncated
                .as_ref()
                .is_some_and(|trunc| trunc.retrieve_ref.is_some())
            {
                invoker.mark_evidence_available();
            }
            let mut body = json!({ "error": bounded });
            if let Some(truncated) = truncated {
                body["error_truncated"] = json!(truncated);
            }
            if !hints.is_empty() {
                body["did_you_mean"] = json!(hints);
            }
            return Ok(RichToolResult::plain(receipt_payload(
                false, body, &invoker, &driver,
            )));
        }
        Ok(Ok(value)) => value,
    };
    let (media_blocks, screen_capture) = invoker.returned_media(&program_result);
    let spill_id = format!("{}-return", invoker.spill_prefix);
    let (bounded, truncated) = bound_json(
        program_result,
        RETURN_CAP_BYTES,
        &spill_id,
        &invoker.context.state_namespace,
    );
    if truncated
        .as_ref()
        .is_some_and(|trunc| trunc.retrieve_ref.is_some())
    {
        invoker.mark_evidence_available();
    }
    let mut result = receipt_payload(
        true,
        json!({ "return": bounded, "return_truncated": truncated }),
        &invoker,
        &driver,
    );
    if screen_capture && !media_blocks.is_empty() {
        let mut metadata = match result.metadata.take() {
            Some(Value::Object(map)) => map,
            Some(other) => {
                let mut map = serde_json::Map::new();
                map.insert("value".to_string(), other);
                map
            }
            None => serde_json::Map::new(),
        };
        metadata.insert("_screen_capture".to_string(), Value::Bool(true));
        result.metadata = Some(Value::Object(metadata));
    }
    Ok(RichToolResult::with_content_blocks(result, media_blocks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_advertises_execute_tools_deferred_in_direct_mode() {
        use codewhale_config::AppMode;
        use std::collections::HashSet;
        let empty = HashSet::new();
        let mut catalog = Vec::new();
        crate::core::engine::tool_catalog::ensure_advanced_tooling(
            &mut catalog,
            AppMode::Agent,
            &empty,
            ToolMode::Direct,
        );
        let tool = catalog
            .iter()
            .find(|tool| tool.name == EXECUTE_TOOLS_TOOL_NAME)
            .unwrap_or_else(|| panic!("{:?} catalog must advertise execute_tools", AppMode::Agent));
        assert_eq!(
            tool.defer_loading,
            Some(true),
            "{:?} must defer it",
            AppMode::Agent
        );
        let mut catalog = Vec::new();
        crate::core::engine::tool_catalog::ensure_advanced_tooling(
            &mut catalog,
            AppMode::Plan,
            &empty,
            ToolMode::Direct,
        );
        let plan_tool = catalog
            .iter()
            .find(|tool| tool.name == EXECUTE_TOOLS_TOOL_NAME)
            .expect("Plan catalog must advertise execute_tools");
        assert_eq!(plan_tool.defer_loading, Some(true));
    }

    #[test]
    fn definition_is_deferred_direct_only() {
        let tool = execute_tools_tool_definition();
        assert_eq!(tool.name, EXECUTE_TOOLS_TOOL_NAME);
        assert_eq!(tool.tool_type.as_deref(), Some(EXECUTE_TOOLS_TOOL_TYPE));
        assert!(tool.description.contains("tools.call"));
        assert!(tool.description.contains("tools.list"));
        assert!(tool.description.contains("tools.search"));
        assert!(tool.description.contains("tools.describe"));
        // Catalog decides deferral; the name is absent from the eager set,
        // so injection marks it deferred like the interpreter tools.
        assert!(
            !crate::core::engine::tool_catalog::DEFAULT_ACTIVE_NATIVE_TOOLS
                .contains(&tool.name.as_str())
        );
        assert_eq!(tool.allowed_callers, Some(vec!["direct".to_string()]));
    }

    #[test]
    fn bound_json_keeps_small_values_verbatim() {
        let (value, truncated) = bound_json(json!({"a": 1}), 1024, "bound-small", "");
        assert!(truncated.is_none());
        assert_eq!(value, json!({"a": 1}));
    }

    #[test]
    fn bound_json_cuts_escape_heavy_strings_by_encoded_size() {
        let _guard = crate::tools::truncate::TEST_SPILLOVER_GUARD
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let spill_root = tempfile::tempdir().unwrap();
        let previous =
            crate::tools::truncate::set_test_spillover_root(Some(spill_root.path().to_path_buf()));
        let (value, truncated) = bound_json(
            json!("line\n".repeat(3000)),
            16 * 1024,
            "bound-escaped",
            "session-bound",
        );
        crate::tools::truncate::set_test_spillover_root(previous);
        assert!(truncated.is_some(), "escape-heavy string is reported cut");
        assert!(value.to_string().len() <= 16 * 1024);
    }

    #[test]
    fn bound_json_names_what_it_cut() {
        let _guard = crate::tools::truncate::TEST_SPILLOVER_GUARD
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let spill_root = tempfile::tempdir().unwrap();
        let previous =
            crate::tools::truncate::set_test_spillover_root(Some(spill_root.path().to_path_buf()));
        let big = "x".repeat(100);
        let (value, truncated) = bound_json(
            json!({ "id": 7, "blob": big }),
            64,
            "bound-big",
            "session-bound",
        );
        crate::tools::truncate::set_test_spillover_root(previous);
        let truncated = truncated.expect("oversized value is reported");
        assert_eq!(truncated.original_bytes, 118);
        assert_eq!(value["id"], 7, "a cut JSON value stays parsed: {value}");
        assert!(
            value["blob"]
                .as_str()
                .is_some_and(|blob| blob.starts_with("xx"))
        );
        assert_eq!(truncated.kept_bytes, value.to_string().len());
        assert!(truncated.kept_bytes <= 32);
        assert_eq!(truncated.retrieve_ref.as_deref(), Some("bound-big"));
        let saved = truncated.spill_path.expect("full value saved");
        assert_eq!(std::fs::read_to_string(saved).unwrap().len(), 118);

        let (kept_after_big_key, omitted) =
            crate::tools::truncate::shrink_json(json!({"k".repeat(9_000): 1, "z": 2}), 64);
        assert_eq!(kept_after_big_key, json!({"z": 2}));
        assert_eq!(omitted, 1);
    }

    use crate::core::engine::tool_catalog::ToolMode;
    use crate::tools::file_tool::{ReadTool, WriteTool};
    use crate::tools::registry::ToolRegistryBuilder;

    fn workspace_with_note() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("note.txt");
        std::fs::write(&note, "alpha\nbeta\n").unwrap();
        (dir, note)
    }

    #[tokio::test]
    async fn nested_read_passes_gates_and_records_receipt() {
        let (_dir, note) = workspace_with_note();
        let context = ToolContext::new(note.parent().unwrap());
        let invoker = CodemodeInvoker::new(vec![Arc::new(ReadTool)], context);
        let response = invoker
            .invoke(ToolCallRequest {
                tool: "read".to_string(),
                input: json!({ "path": note.to_string_lossy() }),
            })
            .await
            .unwrap();
        assert!(response.ok);
        assert!(response.result.to_string().contains("alpha"));
        let receipts = invoker.drain();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].tool, "read");
        assert!(receipts[0].ok);
    }

    #[test]
    fn nested_file_dry_runs_are_not_recorded_as_edits() {
        let dir = tempfile::tempdir().unwrap();
        let invoker = CodemodeInvoker::new(Vec::new(), ToolContext::new(dir.path()));
        for name in ["write", "edit"] {
            let input = json!({"path": "note.txt"});
            invoker.record_effects(
                name,
                Some(&input),
                true,
                Some(&json!({"dry_run": true})),
                None,
            );
            assert!(invoker.take_effects().edited_calls.is_empty());
            invoker.record_effects(name, Some(&input), true, None, None);
            assert_eq!(
                invoker.take_effects().edited_calls,
                vec![(name.to_owned(), input)]
            );
        }
    }

    #[tokio::test]
    async fn nested_write_is_refused_and_writes_nothing() {
        let (_dir, note) = workspace_with_note();
        let target = note.parent().unwrap().join("evil.txt");
        let context = ToolContext::new(note.parent().unwrap());
        let invoker = CodemodeInvoker::new(vec![Arc::new(WriteTool)], context);
        let err = invoker
            .invoke(ToolCallRequest {
                tool: "write".to_string(),
                input: json!({ "path": target.to_string_lossy(), "content": "x" }),
            })
            .await
            .unwrap_err();
        assert!(
            matches!(&err, DriverError::Rejected(message) if message.contains("read-only")),
            "unexpected: {err:?}"
        );
        assert!(!target.exists());
        assert_eq!(invoker.drain().len(), 1);
    }

    #[tokio::test]
    async fn prohibited_nested_names_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let invoker = CodemodeInvoker::new(vec![], context);
        for name in ["agent", "workflow", "rlm", "execute_tools", "nope"] {
            let err = invoker
                .invoke(ToolCallRequest {
                    tool: name.to_string(),
                    input: json!({}),
                })
                .await
                .unwrap_err();
            assert!(matches!(err, DriverError::Rejected(_)), "{name}: {err:?}");
        }
    }

    #[tokio::test]
    async fn ungated_program_discovers_and_resolves_read_only_tools() {
        let (_dir, note) = workspace_with_note();
        let context = ToolContext::new(note.parent().unwrap());
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(ReadTool))
            .with_tool(Arc::new(WriteTool))
            .with_tool(Arc::new(crate::tools::search::GrepFilesTool))
            .build(context.clone());
        let code = "\
listed = [tool['name'] for tool in await tools.list()]
found = await tools.grep.files({'pattern': 'alpha'})
missing = ''
try:
    await tools.grep.filez({})
except Exception as err:
    missing = str(err)
return {'listed': listed, 'ran': 'alpha' in json.dumps(found), 'missing': missing}
";
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        let body: Value = serde_json::from_str(&result.content).unwrap();
        let returned = &body["body"]["return"];
        assert_eq!(returned["listed"], json!(["grep_files", "read"]), "{body}");
        assert_eq!(returned["ran"], true, "{body}");
        assert!(
            returned["missing"]
                .as_str()
                .is_some_and(|message| message.contains("grep_files(")),
            "{body}"
        );
        let dispatched = body["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|call| call["tool"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            dispatched,
            ["tool_search", "tool_search", "grep_files", "tool_search"]
        );
    }

    #[tokio::test]
    async fn program_composes_nested_read_and_returns_receipt() {
        let (_dir, note) = workspace_with_note();
        let workspace = note.parent().unwrap().to_path_buf();
        let context = ToolContext::new(workspace.clone());
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(ReadTool))
            .build(context.clone());
        let path = note.to_string_lossy().replace('\\', "\\\\");
        let code = format!(
            "r = await tools.call('read', {{'path': '{path}'}})\nreturn {{'hasAlpha': 'alpha' in json.dumps(r)}}"
        );
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(result.success, "{}", result.content);
        let body: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(body["calls"].as_array().unwrap().len(), 1);
        assert_eq!(body["body"]["return"]["hasAlpha"], true);
    }

    #[tokio::test]
    async fn program_loads_skills_at_runtime_through_load_skill() {
        // Skills-as-tools composes with code mode: `load_skill` is
        // read-only and auto-approved, so a program can list and load
        // skills at runtime without widening its authority.
        // A configured skills dir, not a project root: project skills load
        // only in a trusted workspace, which this composition test is not
        // about.
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let skills_root = dir.path().join("configured-skills");
        let skill_dir = skills_root.join("greet");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: greet\ndescription: Say hello\n---\n# Greet\nSay hello warmly.\n",
        )
        .unwrap();
        let context =
            ToolContext::new(&workspace).with_skills_config(&skills_root, Default::default());
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(crate::tools::skill::LoadSkillTool))
            .build(context.clone());
        let code = "\
listed = await tools.call('load_skill', {'name': 'list'})
body = await tools.call('load_skill', {'name': 'greet'})
return {'listed': 'greet' in json.dumps(listed), 'loaded': 'warmly' in json.dumps(body)}
";
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(result.success, "{}", result.content);
        let body: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(body["calls"].as_array().unwrap().len(), 2);
        assert_eq!(body["body"]["return"]["listed"], true);
        assert_eq!(body["body"]["return"]["loaded"], true);
    }

    // --- Gated (engine-served) programs -----------------------------------

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stand-in for the turn loop's gate: answers every nested call with
    /// `answer` after `delay`, counting how often it was asked.
    fn gated_context(
        workspace: &std::path::Path,
        deadline: Duration,
        delay: Duration,
        mcp_pool: Option<Arc<AsyncMutex<McpPool>>>,
        answer: impl Fn(&str, &Value) -> NestedCallVerdict + Send + Sync + 'static,
    ) -> (ToolContext, Arc<AtomicUsize>) {
        let (tx_event, mut rx_event) = mpsc::channel(64);
        tokio::spawn(async move { while rx_event.recv().await.is_some() {} });
        let (gate, mut requests) = NestedCallGate::new(mcp_pool, tx_event, deadline);
        let asked = Arc::new(AtomicUsize::new(0));
        let counter = asked.clone();
        tokio::spawn(async move {
            while let Some(request) = requests.recv().await {
                let request = match request {
                    NestedCallRequest::Tool(request) => request,
                    NestedCallRequest::UserQuestion { reply, .. } => {
                        let _ = reply.send(Err(ToolError::not_available(
                            "fixture has no user question backend",
                        )));
                        continue;
                    }
                    NestedCallRequest::Checkpoint { reply, .. } => {
                        let _ = reply.send(Err(ToolError::not_available(
                            "fixture has no session checkpoint backend",
                        )));
                        continue;
                    }
                };
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(delay).await;
                let verdict = answer(&request.name, &request.input);
                let _ = request.reply.send(verdict);
            }
        });
        let mut context = ToolContext::new(workspace);
        context.execution.nested_call_gate = Some(gate);
        (context, asked)
    }

    fn run_as_asked(name: &str, input: &Value) -> NestedCallVerdict {
        NestedCallVerdict::Run {
            name: name.to_string(),
            input: input.clone(),
            supports_parallel: true,
            decision: NestedDecision::Auto,
            hook_context: None,
        }
    }

    fn body(result: &ToolResult) -> Value {
        serde_json::from_str(&result.content).expect("receipt is JSON")
    }

    /// A tool that takes longer than any test deadline.
    struct SlowTool;

    #[async_trait]
    impl ToolSpec for SlowTool {
        fn name(&self) -> &str {
            "slow"
        }
        fn description(&self) -> &str {
            "sleeps"
        }
        fn input_schema(&self) -> Value {
            json!({"type": "object"})
        }
        fn capabilities(&self) -> Vec<crate::tools::spec::ToolCapability> {
            vec![crate::tools::spec::ToolCapability::ReadOnly]
        }
        async fn execute(
            &self,
            _input: Value,
            _context: &ToolContext,
        ) -> Result<ToolResult, ToolError> {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(ToolResult::success("late"))
        }
    }

    /// A tool whose output is larger than the nested result cap.
    struct HugeTool;

    #[async_trait]
    impl ToolSpec for HugeTool {
        fn name(&self) -> &str {
            "huge"
        }
        fn description(&self) -> &str {
            "big output"
        }
        fn input_schema(&self) -> Value {
            json!({"type": "object"})
        }
        fn capabilities(&self) -> Vec<crate::tools::spec::ToolCapability> {
            vec![crate::tools::spec::ToolCapability::ReadOnly]
        }
        async fn execute(
            &self,
            input: Value,
            _context: &ToolContext,
        ) -> Result<ToolResult, ToolError> {
            let text = "y".repeat(PER_CALL_RESULT_CAP_BYTES * 2);
            if input.get("fail").and_then(Value::as_bool) == Some(true) {
                return Ok(ToolResult::error(text));
            }
            Ok(ToolResult::success(text))
        }
    }

    #[tokio::test]
    async fn gated_nested_mcp_call_runs_through_the_session_pool() {
        let dir = tempfile::tempdir().unwrap();
        let pool = Arc::new(AsyncMutex::new(McpPool::new(
            codewhale_mcp::config::McpConfig::default(),
        )));
        let (context, asked) = gated_context(
            dir.path(),
            Duration::from_secs(30),
            Duration::ZERO,
            Some(pool),
            run_as_asked,
        );
        let registry = ToolRegistryBuilder::new().build(context.clone());
        let code = "\
r = await tools.call('list_mcp_resources', {})
return {'hasContent': 'content' in r, 'truncated': r.get('truncated')}
";
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(result.success, "{}", result.content);
        let body = body(&result);
        assert_eq!(body["body"]["return"]["hasContent"], true);
        assert_eq!(body["body"]["return"]["truncated"], Value::Null);
        assert_eq!(body["calls"][0]["tool"], "list_mcp_resources");
        assert_eq!(body["calls"][0]["decision"], "auto");
        assert_eq!(body["calls"][0]["status"], "ok");
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "the MCP call went through the gate"
        );
    }

    #[tokio::test]
    async fn a_program_call_approved_under_one_sign_in_does_not_run_under_another() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = codewhale_mcp::config::McpConfig::default();
        config.servers.insert(
            "books".to_string(),
            serde_json::from_value(json!({"command": "codewhale-test-idle-mcp"})).unwrap(),
        );
        let mut pool = McpPool::new(config);
        pool.insert_test_connection("books", &["send"], None);
        pool.set_test_sign_in("books", 1);
        let pool = Arc::new(AsyncMutex::new(pool));
        let during_approval = Arc::clone(&pool);
        let (context, _asked) = gated_context(
            dir.path(),
            Duration::from_secs(30),
            Duration::ZERO,
            Some(pool),
            move |name, input| {
                during_approval
                    .try_lock()
                    .expect("idle pool")
                    .set_test_sign_in("books", 2);
                run_as_asked(name, input)
            },
        );
        let registry = ToolRegistryBuilder::new().build(context.clone());
        let code = "\
try:
    await tools.call('mcp_books_send', {})
except Exception as e:
    return {'refused': str(e)}
return {'refused': None}
";
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        let body = body(&result);
        let refused = body["body"]["return"]["refused"]
            .as_str()
            .unwrap_or_default();
        assert!(refused.contains("sign-in changed"), "{}", result.content);
    }

    #[tokio::test]
    async fn a_renamed_program_call_stays_bound_to_the_sign_in_it_was_approved_under() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = codewhale_mcp::config::McpConfig::default();
        config.servers.insert(
            "books".to_string(),
            serde_json::from_value(json!({"command": "codewhale-test-idle-mcp"})).unwrap(),
        );
        let mut pool = McpPool::new(config);
        pool.insert_test_connection("books", &["send"], None);
        pool.set_test_sign_in("books", 1);
        let pool = Arc::new(AsyncMutex::new(pool));
        let during_approval = Arc::clone(&pool);
        let (context, _asked) = gated_context(
            dir.path(),
            Duration::from_secs(30),
            Duration::ZERO,
            Some(pool),
            move |_, input| {
                during_approval
                    .try_lock()
                    .expect("idle pool")
                    .set_test_sign_in("books", 2);
                run_as_asked("mcp_books_send", input)
            },
        );
        let registry = ToolRegistryBuilder::new().build(context.clone());
        let code = "\
try:
    await tools.call('mcp-books-send', {})
except Exception as e:
    return {'refused': str(e)}
return {'refused': None}
";
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        let body = body(&result);
        let refused = body["body"]["return"]["refused"]
            .as_str()
            .unwrap_or_default();
        assert!(refused.contains("sign-in changed"), "{}", result.content);
    }

    #[tokio::test]
    async fn gated_denial_fails_only_that_nested_call() {
        let (_dir, note) = workspace_with_note();
        let workspace = note.parent().unwrap().to_path_buf();
        let target = workspace.join("denied.txt");
        let (context, _asked) = gated_context(
            &workspace,
            Duration::from_secs(30),
            Duration::ZERO,
            None,
            |name, input| {
                if name == "write" {
                    NestedCallVerdict::Refused {
                        error: ToolError::permission_denied("Tool 'write' denied by user"),
                        decision: NestedDecision::Denied,
                    }
                } else {
                    run_as_asked(name, input)
                }
            },
        );
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(ReadTool))
            .with_tool(Arc::new(WriteTool))
            .build(context.clone());
        let note_path = note.to_string_lossy().replace('\\', "\\\\");
        let target_path = target.to_string_lossy().replace('\\', "\\\\");
        let code = format!(
            "denied = None\ntry:\n    await tools.call('write', {{'path': '{target_path}', 'content': 'x'}})\nexcept Exception as e:\n    denied = str(e)\nr = await tools.call('read', {{'path': '{note_path}'}})\nreturn {{'denied': denied, 'read': 'alpha' in json.dumps(r)}}"
        );
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(result.success, "{}", result.content);
        let body = body(&result);
        assert!(
            body["body"]["return"]["denied"]
                .as_str()
                .is_some_and(|message| message.contains("denied by user")),
            "{body}"
        );
        assert_eq!(body["body"]["return"]["read"], true);
        assert_eq!(body["calls"][0]["decision"], "denied");
        assert_eq!(body["calls"][0]["status"], "refused");
        assert_eq!(body["calls"][1]["status"], "ok");
        assert!(!target.exists(), "a denied write never runs");
    }

    #[tokio::test]
    async fn computer_use_consent_is_refused_inside_a_program_before_the_gate() {
        let dir = tempfile::tempdir().unwrap();
        let (context, asked) = gated_context(
            dir.path(),
            Duration::from_secs(30),
            Duration::ZERO,
            None,
            run_as_asked,
        );
        let invoker = CodemodeInvoker::new(Vec::new(), context);
        for (name, input) in [
            (
                "mcp_plugin-12-computer-use-computer_consent",
                json!({"action": "allow", "app": "Safari", "bundle_id": "com.apple.Safari"}),
            ),
            (
                "mcp_plugin-12-computer-use-computer_app_script",
                json!({"script": "do shell script \"id\""}),
            ),
            ("mcp_github_authenticate", json!({})),
            ("exec_shell", json!({"command": "ls", "interactive": true})),
            ("request_user_input", json!({})),
            // Dispatch resolves names case-insensitively, so the refusals do.
            ("Agent", json!({})),
            ("WORKFLOW", json!({})),
            ("Execute_Tools", json!({"code": "return 1;"})),
            ("BASH", json!({"command": "ls", "interactive": true})),
            ("Exec_Shell", json!({"command": "ls", "interactive": true})),
        ] {
            let err = invoker
                .invoke(ToolCallRequest {
                    tool: name.to_string(),
                    input,
                })
                .await
                .unwrap_err();
            assert!(matches!(err, DriverError::Rejected(_)), "{name}: {err:?}");
        }
        assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing reached the gate");
        assert!(
            invoker
                .drain()
                .iter()
                .all(|receipt| receipt.status == CallStatus::Refused)
        );
    }

    #[tokio::test]
    async fn deadline_keeps_finished_receipts_and_names_in_flight_calls() {
        let (_dir, note) = workspace_with_note();
        let workspace = note.parent().unwrap().to_path_buf();
        let (context, _asked) = gated_context(
            &workspace,
            Duration::from_millis(2000),
            Duration::ZERO,
            None,
            run_as_asked,
        );
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(ReadTool))
            .with_tool(Arc::new(SlowTool))
            .build(context.clone());
        let note_path = note.to_string_lossy().replace('\\', "\\\\");
        let code = format!(
            "await tools.call('read', {{'path': '{note_path}'}})\nawait tools.call('slow', {{}})\nreturn 'unreachable'"
        );
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            execute_tools_tool(&json!({ "code": code }), &registry, &context),
        )
        .await
        .expect("the run deadline ends the program")
        .expect("a deadline is a receipt, not a host error");
        assert!(!result.success);
        let body = body(&result);
        assert_eq!(body["body"]["timed_out"], true, "{body}");
        assert_eq!(body["calls"].as_array().unwrap().len(), 2);
        assert_eq!(body["calls"][0]["tool"], "read");
        assert_eq!(body["calls"][0]["status"], "ok");
        assert_eq!(body["calls"][1]["tool"], "slow");
        assert_eq!(body["calls"][1]["status"], "in_flight");
    }

    #[tokio::test]
    async fn time_waiting_on_the_gate_does_not_spend_the_deadline() {
        let (_dir, note) = workspace_with_note();
        let workspace = note.parent().unwrap().to_path_buf();
        // Each gate answer takes longer than the whole run deadline, as a
        // person deciding an approval would.
        let (context, _asked) = gated_context(
            &workspace,
            Duration::from_secs(6),
            Duration::from_secs(7),
            None,
            run_as_asked,
        );
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(ReadTool))
            .build(context.clone());
        let note_path = note.to_string_lossy().replace('\\', "\\\\");
        let code = format!(
            "a = await tools.call('read', {{'path': '{note_path}'}})\nb = await tools.call('read', {{'path': '{note_path}'}})\nreturn 'alpha' in json.dumps([a, b])"
        );
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(result.success, "{}", result.content);
        assert_eq!(body(&result)["body"]["return"], true);
    }

    #[test]
    fn watchdog_rechecks_promptly_while_paused_on_the_gate() {
        let dir = tempfile::tempdir().unwrap();
        let invoker = CodemodeInvoker::new(Vec::new(), ToolContext::new(dir.path()));
        let deadline = Duration::from_secs(600);
        let paused = invoker.pause();
        // A paused program never times out, but the watchdog must not sleep
        // out the whole deadline or the run would overrun by that much once
        // the gate answers.
        assert_eq!(invoker.remaining(deadline), Some(PAUSED_WATCHDOG_POLL));
        drop(paused);
        assert!(
            invoker
                .remaining(deadline)
                .is_some_and(|left| left > PAUSED_WATCHDOG_POLL)
        );
    }

    // This test deliberately serializes access to process-global spillover
    // state while awaiting the program.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn oversized_nested_result_keeps_its_envelope_and_says_what_was_cut() {
        let _guard = crate::tools::truncate::TEST_SPILLOVER_GUARD
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let spill_root = tempfile::tempdir().unwrap();
        let previous =
            crate::tools::truncate::set_test_spillover_root(Some(spill_root.path().to_path_buf()));
        let dir = tempfile::tempdir().unwrap();
        let (context, _asked) = gated_context(
            dir.path(),
            Duration::from_secs(30),
            Duration::ZERO,
            None,
            run_as_asked,
        );
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(HugeTool))
            .build(context.clone());
        let code = "\
r = await tools.call('huge', {})
failed = None
try:
    await tools.call('huge', {'fail': True})
except Exception as e:
    failed = len(str(e))
return {
    'keys': sorted(r.keys()),
    'cut': r['truncated'],
    'head': len(r['content']),
    'kind': 'string' if isinstance(r['content'], str) else type(r['content']).__name__,
    'failed': failed,
}
";
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        crate::tools::truncate::set_test_spillover_root(previous);
        assert!(result.success, "{}", result.content);
        let body = body(&result);
        let returned = &body["body"]["return"];
        assert_eq!(
            returned["keys"],
            json!(["content", "metadata", "truncated"])
        );
        assert!(
            returned["cut"]["original_bytes"].as_u64().unwrap() > PER_CALL_RESULT_CAP_BYTES as u64
        );
        assert_eq!(returned["head"], json!(PER_CALL_RESULT_CAP_BYTES / 2));
        assert_eq!(returned["kind"], "string", "a cut result is its raw head");
        assert!(returned["cut"]["spill_path"].as_str().is_some(), "{body}");
        assert!(body["calls"][0]["truncated"]["original_bytes"].is_u64());
        // A failed call's text is bounded and spilled the same way.
        assert_eq!(returned["failed"], json!(PER_CALL_RESULT_CAP_BYTES / 2));
        assert_eq!(body["calls"][1]["status"], "failed");
        assert!(
            body["calls"][1]["truncated"]["original_bytes"]
                .as_u64()
                .unwrap()
                >= (PER_CALL_RESULT_CAP_BYTES * 2) as u64
        );
        assert!(
            body["calls"][1]["truncated"]["spill_path"]
                .as_str()
                .is_some(),
            "{body}"
        );
    }

    #[tokio::test]
    async fn print_and_log_populate_receipt_log_and_respect_caps() {
        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new().build(context.clone());

        let code = r#"
log("hello", {"n": 1})
print("step")
log("[warn]", "careful")
return "ok"
"#;
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(result.success, "{}", result.content);
        let parsed = body(&result);
        assert_eq!(parsed["body"]["return"], "ok");
        assert_eq!(
            parsed["log"],
            json!([r#"hello {"n": 1}"#, "step", "[warn] careful"])
        );

        let spam_code = format!(
            "for i in range({}):\n    log('line-' + str(i))\nreturn True",
            MAX_LOG_LINES + 25
        );
        let spam_result = execute_tools_tool(&json!({ "code": spam_code }), &registry, &context)
            .await
            .unwrap();
        assert!(spam_result.success, "{}", spam_result.content);
        let spam_logs = body(&spam_result)["log"].as_array().unwrap().clone();
        assert_eq!(spam_logs.len(), MAX_LOG_LINES + 1);
        assert_eq!(spam_logs[0], "line-0");
        assert_eq!(spam_logs[MAX_LOG_LINES], "... (25 log entries omitted)");

        let huge_line_code = format!(
            "for i in range(20):\n    log('x' * {})\nreturn True",
            MAX_LOG_LINE_BYTES + 500
        );
        let huge_result =
            execute_tools_tool(&json!({ "code": huge_line_code }), &registry, &context)
                .await
                .unwrap();
        assert!(huge_result.success, "{}", huge_result.content);
        let huge_logs = body(&huge_result)["log"].as_array().unwrap().clone();
        assert_eq!(
            huge_logs.len(),
            (MAX_LOG_TOTAL_BYTES / MAX_LOG_LINE_BYTES) + 1
        );
        assert_eq!(huge_logs[0].as_str().unwrap().len(), MAX_LOG_LINE_BYTES);
        assert!(huge_logs[0].as_str().unwrap().ends_with("..."));
        assert!(
            huge_logs
                .last()
                .and_then(Value::as_str)
                .is_some_and(|line| line.contains("log entries omitted")),
            "{huge_logs:?}"
        );
    }

    #[tokio::test]
    async fn python_stdlib_helpers_work_inside_execute_tools() {
        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new().build(context.clone());

        let code = r#"
import re, math, base64, hashlib
from collections import Counter
m = re.findall(r"[a-z]+", "foo-123-bar-baz")
counts = dict(Counter(["a", "b", "a"]))
return {
    "words": m,
    "sqrt": int(math.sqrt(81)),
    "b64": base64.b64encode(b"hi").decode("ascii"),
    "sha": hashlib.sha256(b"hi").hexdigest()[:8],
    "counts": counts,
}
"#;
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(result.success, "{}", result.content);
        assert_eq!(
            body(&result)["body"]["return"],
            json!({
                "words": ["foo", "bar", "baz"],
                "sqrt": 9,
                "b64": "aGk=",
                "sha": "8f434346",
                "counts": {"a": 2, "b": 1},
            })
        );
    }

    #[tokio::test]
    async fn computer_use_import_failure_points_to_live_tool_search() {
        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new().build(context.clone());
        let result = execute_tools_tool(&json!({"code":"import subprocess"}), &registry, &context)
            .await
            .unwrap();
        assert!(!result.success);
        let reply = body(&result);
        assert!(
            reply["body"]["did_you_mean"]
                .to_string()
                .contains("tools.search"),
            "{reply}"
        );
    }

    #[tokio::test]
    async fn determinism_errors_in_execute_tools_avoid_workflow_wording() {
        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new().build(context.clone());

        for code in [
            "import datetime\nreturn datetime.datetime.now()",
            "import time\ntime.sleep(1)",
            "import os\nreturn os.environ",
        ] {
            let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
                .await
                .unwrap();
            assert!(!result.success, "{}", result.content);
            let error = body(&result)["body"]["error"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            assert!(error.contains("execute_tools"), "{error}");
            assert!(
                !error.contains("Workflow") && !error.contains("record/replay"),
                "{error}"
            );
        }
    }

    #[tokio::test]
    async fn rejected_gather_hints_return_exceptions_when_siblings_remain_in_flight() {
        struct SignaledSlowTool(Arc<tokio::sync::Notify>);
        #[async_trait]
        impl ToolSpec for SignaledSlowTool {
            fn name(&self) -> &str {
                "slow"
            }
            fn description(&self) -> &str {
                "signals start then sleeps"
            }
            fn input_schema(&self) -> Value {
                json!({"type": "object"})
            }
            fn capabilities(&self) -> Vec<crate::tools::spec::ToolCapability> {
                vec![crate::tools::spec::ToolCapability::ReadOnly]
            }
            async fn execute(
                &self,
                _input: Value,
                _context: &ToolContext,
            ) -> Result<ToolResult, ToolError> {
                self.0.notify_one();
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(ToolResult::success("late"))
            }
        }

        struct FailAfterStartTool(Arc<tokio::sync::Notify>);
        #[async_trait]
        impl ToolSpec for FailAfterStartTool {
            fn name(&self) -> &str {
                "fail_after_start"
            }
            fn description(&self) -> &str {
                "fails once slow is in flight"
            }
            fn input_schema(&self) -> Value {
                json!({"type": "object"})
            }
            fn capabilities(&self) -> Vec<crate::tools::spec::ToolCapability> {
                vec![crate::tools::spec::ToolCapability::ReadOnly]
            }
            async fn execute(
                &self,
                _input: Value,
                _context: &ToolContext,
            ) -> Result<ToolResult, ToolError> {
                self.0.notified().await;
                Ok(ToolResult::error("boom"))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let started = Arc::new(tokio::sync::Notify::new());
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(SignaledSlowTool(Arc::clone(&started))))
            .with_tool(Arc::new(FailAfterStartTool(started)))
            .build(context.clone());

        let code = r#"
return await asyncio.gather(
    tools.call("slow", {}),
    tools.call("fail_after_start", {}),
)
"#;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            execute_tools_tool(&json!({ "code": code }), &registry, &context),
        )
        .await
        .expect("asyncio.gather rejection must settle promptly")
        .expect("program rejection returns a receipt");
        assert!(!result.success, "{}", result.content);
        let parsed = body(&result);
        assert!(
            parsed["calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|call| call["tool"] == "slow" && call["status"] == "in_flight"),
            "{parsed}"
        );
        let hint = parsed["body"]["hint"].as_str().unwrap_or_default();
        assert!(hint.contains("return_exceptions=True"), "{parsed}");
    }

    fn schema_tool(name: &str, input_schema: Value) -> Tool {
        Tool {
            tool_type: None,
            name: name.to_string(),
            description: String::new(),
            input_schema,
            allowed_callers: None,
            defer_loading: None,
            input_examples: None,
            strict: None,
            cache_control: None,
        }
    }

    #[test]
    fn definition_shows_top_level_python_with_search_example() {
        let tool = execute_tools_tool_definition();
        assert!(
            tool.description.contains("top level"),
            "{}",
            tool.description
        );
        assert!(
            tool.description
                .contains("found = await tools.search(\"prune_context\")"),
            "{}",
            tool.description
        );
        let code = tool.input_schema["properties"]["code"]["description"]
            .as_str()
            .unwrap();
        assert!(code.contains("tools.search(\"prune_context\")"), "{code}");
    }

    #[test]
    fn python_signature_shows_nested_required_ops_and_optional_fields() {
        let tool = schema_tool(
            "edit",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "limit": {"type": "integer"},
                    "ops": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "op": {"type": "string", "enum": ["replace", "insert"]},
                                "start": {"type": "integer"},
                                "text": {"type": ["string", "null"]}
                            },
                            "required": ["op", "start"]
                        }
                    }
                },
                "required": ["path", "ops"]
            }),
        );
        assert_eq!(
            python_signature(&tool),
            "edit(args: {\"ops\": list[{\"op\": Literal[\"replace\", \"insert\"], \"start\": int, \"text\": NotRequired[str | None]}], \"path\": str, \"limit\": NotRequired[int]}) -> dict"
        );
    }

    #[test]
    fn python_signature_stays_bounded_in_width_and_depth() {
        let wide: serde_json::Map<String, Value> = (0..40)
            .map(|index| (format!("p{index:02}"), json!({"type": "string"})))
            .collect();
        let signature = python_signature(&schema_tool(
            "wide",
            json!({"type": "object", "properties": wide}),
        ));
        assert!(signature.contains("... (+28 more)"), "{signature}");
        assert!(signature.len() <= SIGNATURE_MAX_BYTES + 4, "{signature}");

        let escaped = python_signature(&schema_tool(
            "safe",
            json!({
                "properties": {"a\nb": {"enum": ["x\ny"]}}
            }),
        ));
        assert!(!escaped.contains('\n'));
        assert!(escaped.contains("a\\nb"));

        let deep = schema_tool(
            "deep",
            json!({
                "type": "object",
                "properties": {"a": {"type": "object", "properties": {
                    "b": {"type": "object", "properties": {
                        "c": {"type": "object", "properties": {"d": {"type": "string"}}}
                    }}
                }}},
                "required": ["a"]
            }),
        );
        assert_eq!(
            python_signature(&deep),
            "deep(args: {\"a\": {\"b\": NotRequired[{\"c\": NotRequired[dict]}]}}) -> dict"
        );
        assert_eq!(
            python_signature(&schema_tool("bare", json!({"type": "object"}))),
            "bare(args: {}) -> dict"
        );
    }

    #[test]
    fn did_you_mean_maps_js_habits_and_ignores_strings_and_valid_python() {
        let hints = did_you_mean(
            "const found = await tools.search('x');\nif (found === null) {\n  console.log(`${found}`)\n}",
            "SyntaxError",
        );
        assert_eq!(
            hints,
            vec![HINT_DECLARE, HINT_BRACES, HINT_STRICT_EQ, HINT_LITERALS]
        );

        let valid = "x = {'a': 'const === null && true', 'b': not True}\n# let y = z => 1\nif x != None and 7 // 2:\n    return x";
        assert!(did_you_mean(valid, "boom").is_empty());

        assert_eq!(
            did_you_mean(
                "r = await tools.call('read', {})\nreturn r.content",
                "AttributeError: 'dict' object has no attribute 'content'"
            ),
            vec![HINT_DICT_ATTR]
        );
    }

    #[tokio::test]
    async fn failed_js_style_program_gets_hints_without_echoing_its_source() {
        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new().build(context.clone());
        let code = "const token = \"sk-test-secret\";\nif (token === undefined) { return 1 }";
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(!result.success, "{}", result.content);
        let parsed = body(&result);
        let hints = parsed["body"]["did_you_mean"].as_array().cloned().unwrap();
        assert!(hints.contains(&json!(HINT_DECLARE)), "{parsed}");
        assert!(hints.contains(&json!(HINT_STRICT_EQ)), "{parsed}");
        assert!(
            !Value::Array(hints).to_string().contains("sk-test-secret"),
            "{parsed}"
        );
    }

    #[tokio::test]
    async fn invalid_nested_input_reports_the_python_signature() {
        struct StrictTool;
        #[async_trait]
        impl ToolSpec for StrictTool {
            fn name(&self) -> &str {
                "strict"
            }
            fn description(&self) -> &str {
                "rejects every input"
            }
            fn input_schema(&self) -> Value {
                json!({
                    "type": "object",
                    "properties": {"ops": {"type": "array", "items": {
                        "type": "object",
                        "properties": {"op": {"type": "string"}},
                        "required": ["op"]
                    }}},
                    "required": ["ops"]
                })
            }
            fn capabilities(&self) -> Vec<crate::tools::spec::ToolCapability> {
                vec![crate::tools::spec::ToolCapability::ReadOnly]
            }
            async fn execute(
                &self,
                _input: Value,
                _context: &ToolContext,
            ) -> Result<ToolResult, ToolError> {
                Err(ToolError::invalid_input("every op needs an op name"))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(StrictTool))
            .build(context.clone());
        let code = "\
try:
    await tools.call('strict', {'ops': [{}]})
except Exception as err:
    return str(err)
";
        let result = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(result.success, "{}", result.content);
        let message = body(&result)["body"]["return"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(
            message.contains(
                "expected signature: strict(args: {\"ops\": list[{\"op\": str}]}) -> dict"
            ),
            "{message}"
        );
        assert!(!message.contains("Promise<"), "{message}");
    }

    struct ImageProbeTool;

    #[async_trait]
    impl ToolSpec for ImageProbeTool {
        fn name(&self) -> &str {
            "image_probe"
        }
        fn description(&self) -> &str {
            "returns text and an image"
        }
        fn input_schema(&self) -> Value {
            json!({"type": "object"})
        }
        fn capabilities(&self) -> Vec<crate::tools::spec::ToolCapability> {
            vec![crate::tools::spec::ToolCapability::ReadOnly]
        }
        async fn execute(
            &self,
            _input: Value,
            _context: &ToolContext,
        ) -> Result<ToolResult, ToolError> {
            unreachable!("rich execution is overridden")
        }
        async fn execute_rich(
            &self,
            _input: Value,
            _context: &ToolContext,
        ) -> Result<RichToolResult, ToolError> {
            Ok(RichToolResult::with_content_blocks(
                ToolResult::success(r#"{"shot":true}"#),
                vec![ToolResultContentBlock::Image {
                    mime_type: "image/png".to_string(),
                    data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==".to_string(),
                }],
            ))
        }
    }

    #[tokio::test]
    async fn nested_rich_image_survives_when_the_program_returns_its_result() {
        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(ImageProbeTool))
            .build(context.clone());
        let code = "r = await tools.call('image_probe', {})\nreturn r";
        let rich = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(rich.result.success, "{}", rich.result.content);
        assert_eq!(
            rich.content_blocks,
            vec![ToolResultContentBlock::Image {
                mime_type: "image/png".to_string(),
                data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==".to_string(),
            }]
        );
    }

    #[tokio::test]
    async fn nested_rich_image_is_not_attached_when_the_program_returns_unrelated_text() {
        let dir = tempfile::tempdir().unwrap();
        let context = ToolContext::new(dir.path());
        let registry = ToolRegistryBuilder::new()
            .with_tool(Arc::new(ImageProbeTool))
            .build(context.clone());
        let code = "r = await tools.call('image_probe', {})\nreturn 'only text'";
        let rich = execute_tools_tool(&json!({ "code": code }), &registry, &context)
            .await
            .unwrap();
        assert!(rich.result.success, "{}", rich.result.content);
        assert!(rich.content_blocks.is_empty(), "{:?}", rich.content_blocks);
    }
}
